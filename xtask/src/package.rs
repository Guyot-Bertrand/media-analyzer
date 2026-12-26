//! `cargo xtask package [--format deb|rpm] [--out DIR]` : paquet `.deb` (cargo-deb) ou `.rpm`
//! (cargo-generate-rpm) du binaire `media-analyzer` (crate `ma-app`) et de l'interface.
//!
//! Étapes : format (`--format`, sinon `/etc/os-release`), outil d'empaquetage présent, feature
//! `FFmpeg` d'après la libavcodec du système (ou du `FFmpeg` intégré désigné par
//! `FFMPEG_PKG_CONFIG_PATH`, alors lié en statique : paquet Ubuntu 22.04), `npm ci` et
//! `npm run build` dans `app/`, binaire release avec
//! `MA_APP_DIR=/usr/share/media-analyzer/app` et sans les chemins de la machine de construction
//! ([`remap_config`]), paquet écrit dans `target/package/` (ou `--out`) sous son nom livré
//! ([`package_file_name`]) et chemin imprimé. Le contenu du paquet est décrit dans
//! `crates/ma-app/Cargo.toml` (`[package.metadata.deb]`, `[package.metadata.generate-rpm]`) et
//! `packaging/`.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::ui::{UiStep, run_step};

/// Dossier de l'interface installée, fixé dans le binaire à la compilation.
pub const APP_DIR: &str = "/usr/share/media-analyzer/app";

/// Copie du binaire débarrassée de ses symboles, mise dans le `.rpm` (relative à la racine du
/// dépôt, comme la source de l'asset dans `crates/ma-app/Cargo.toml`) : cargo-generate-rpm ne
/// retire pas les symboles, et le binaire de `target/release/` reste intact.
pub const STAGED_BINARY: &str = "target/package/stage/media-analyzer";

/// Format du paquet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Format {
    Deb,
    Rpm,
}

/// Arguments de `cargo xtask package`.
#[derive(Debug, Default, PartialEq, Eq, clap::Args)]
pub struct PackageArgs {
    /// Format du paquet (défaut : d'après `/etc/os-release`).
    #[arg(long, value_enum)]
    pub format: Option<Format>,
    /// Dossier où écrire le paquet (défaut : `target/package`).
    #[arg(long)]
    pub out: Option<PathBuf>,
}

/// Valeur d'une clé de `/etc/os-release` (guillemets retirés).
fn os_release_value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().find_map(|line| {
        let (k, v) = line.trim().split_once('=')?;
        (k == key).then(|| v.trim().trim_matches(['"', '\'']))
    })
}

/// Format du paquet d'après le contenu de `/etc/os-release` (`ID`, puis `ID_LIKE`) : Debian et
/// Ubuntu ⇒ deb, Fedora et RHEL ⇒ rpm ; sinon erreur qui demande `--format`.
pub fn format_from_os_release(text: &str) -> anyhow::Result<Format> {
    let ids = ["ID", "ID_LIKE"]
        .into_iter()
        .filter_map(|k| os_release_value(text, k))
        .flat_map(str::split_whitespace);
    for id in ids {
        match id {
            "debian" | "ubuntu" => return Ok(Format::Deb),
            "fedora" | "rhel" => return Ok(Format::Rpm),
            _ => {}
        }
    }
    anyhow::bail!(
        "distribution non reconnue dans /etc/os-release (ni Debian/Ubuntu ni Fedora/RHEL) : \
         préciser --format deb ou --format rpm"
    )
}

/// Révision du `.deb` : `1~ubuntu<VERSION_ID>` sur Ubuntu (`ID` exactement `ubuntu`, `VERSION_ID`
/// de `/etc/os-release`), chaque version ayant son paquet (bibliothèques
/// différentes) ; `1` ailleurs (Debian, dérivés, construction d'essai).
pub fn deb_revision(os_release: &str) -> String {
    match (
        os_release_value(os_release, "ID"),
        os_release_value(os_release, "VERSION_ID"),
    ) {
        (Some("ubuntu"), Some(v)) if !v.is_empty() => format!("1~ubuntu{v}"),
        _ => "1".to_owned(),
    }
}

/// Champ `release` du `.rpm` : `1.fc<N>` sur Fedora (`VERSION_ID` de `/etc/os-release`), le
/// paquet ne valant que pour cette version ; `1` ailleurs (construction d'essai).
pub fn rpm_release(os_release: &str) -> String {
    match (
        os_release_value(os_release, "ID"),
        os_release_value(os_release, "VERSION_ID"),
    ) {
        (Some("fedora"), Some(v)) if !v.is_empty() => format!("1.fc{v}"),
        _ => "1".to_owned(),
    }
}

/// Commande qui vérifie l'outil d'empaquetage et message d'installation s'il manque.
fn tool(format: Format) -> (&'static str, &'static str) {
    match format {
        Format::Deb => ("deb", "cargo install cargo-deb --locked"),
        Format::Rpm => ("generate-rpm", "cargo install cargo-generate-rpm --locked"),
    }
}

/// Valeur de `cargo build --config` qui retire du binaire livré les chemins de la machine de
/// construction (emplacements des paniques, `file!()`) : `--remap-path-prefix` du dossier
/// personnel `home` (registre de cargo, dépôts git des dépendances) vers `~`, puis de la racine
/// du dépôt `root` vers `.`. rustc applique le dernier préfixe qui convient : la racine, souvent
/// sous `home`, l'emporte. Clé `target.'cfg(all())'.rustflags` : cargo la joint aux `rustflags`
/// de `.cargo/config.toml` (éditeur de liens mold), là où `RUSTFLAGS` les remplacerait. Chemins
/// cités en chaînes TOML (espaces, guillemets).
pub fn remap_config(root: &Path, home: Option<&Path>) -> String {
    let flags: Vec<String> = home
        .into_iter()
        .map(|h| (h, "~"))
        .chain([(root, ".")])
        .map(|(from, to)| {
            let flag = format!("--remap-path-prefix={}={to}", from.display());
            toml::Value::String(flag).to_string()
        })
        .collect();
    format!("target.'cfg(all())'.rustflags = [{}]", flags.join(", "))
}

/// `FFmpeg` de la construction du binaire livré.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ffmpeg<'a> {
    /// Feature de `ma-ffmpeg` ([`crate::ci::ffmpeg_feature`]).
    pub feature: &'a str,
    /// Dossier des `.pc` d'un `FFmpeg` intégré, lié en statique (paquet Ubuntu 22.04,
    /// [`crate::ci::FFMPEG_PC_VAR`]) ; `None` : `FFmpeg` du système, lié en dynamique.
    pub pkg_config_path: Option<&'a str>,
}

/// Étapes de construction : interface, binaire release (feature `ma-ffmpeg/<feature>`, `FFmpeg`
/// intégré lié en statique si `ffmpeg` en désigne un, dossier
/// de l'interface installée, chemins de `root` et de `home` retirés par [`remap_config`]),
/// paquet écrit dans `out`. `release` : révision du `.deb` ([`deb_revision`]) ou champ `release`
/// du `.rpm` ([`rpm_release`]) ; `binary` : binaire construit, copié dans [`STAGED_BINARY`] puis
/// débarrassé de ses symboles pour le `.rpm` (cargo-deb le fait lui-même sur sa copie).
pub fn steps(
    root: &Path,
    home: Option<&Path>,
    format: Format,
    ffmpeg: &Ffmpeg<'_>,
    release: &str,
    binary: &Path,
    out: &Path,
) -> Vec<UiStep> {
    let app = root.join("app");
    let strings = |a: &[&str]| a.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>();
    let step = |name, program, args: Vec<String>, cwd: &Path| UiStep {
        name,
        program,
        args,
        cwd: cwd.to_path_buf(),
        env: Vec::new(),
    };
    let mut build = strings(&["build", "--release", "-p", "ma-app", "--features"]);
    build.push(format!("ma-ffmpeg/{}", ffmpeg.feature));
    build.extend(["--config".to_owned(), remap_config(root, home)]);
    let mut steps = vec![
        step("npm ci", "npm", strings(&["ci"]), &app),
        step("build app", "npm", strings(&["run", "build"]), &app),
        UiStep {
            env: std::iter::once(("MA_APP_DIR".to_owned(), APP_DIR.to_owned()))
                .chain(crate::ci::ffmpeg_link_env(ffmpeg.pkg_config_path))
                .collect(),
            ..step("build media-analyzer", "cargo", build, root)
        },
    ];
    let out = out.display().to_string();
    match format {
        Format::Deb => {
            let mut args = strings(&["deb", "-p", "ma-app", "--no-build", "-o"]);
            args.push(out);
            args.extend(["--deb-revision".to_owned(), release.to_owned()]);
            steps.push(step("cargo deb", "cargo", args, root));
        }
        Format::Rpm => {
            let staged = root.join(STAGED_BINARY).display().to_string();
            let mut stage = strings(&["-D", "-m", "755"]);
            stage.extend([binary.display().to_string(), staged.clone()]);
            steps.push(step("stage media-analyzer", "install", stage, root));
            steps.push(step("strip", "strip", vec!["-s".to_owned(), staged], root));
            let mut args = strings(&["generate-rpm", "-p", "crates/ma-app", "-s"]);
            args.push(format!("release = \"{release}\""));
            args.extend(["-o".to_owned(), out]);
            steps.push(step("cargo generate-rpm", "cargo", args, root));
        }
    }
    steps
}

/// Architecture du paquet pour l'architecture Rust `arch` (`std::env::consts::ARCH`) : `x86_64` ⇒
/// `amd64` (deb) ou `x86_64` (rpm) ; toute autre : erreur.
pub fn package_arch(format: Format, arch: &str) -> anyhow::Result<&'static str> {
    match (arch, format) {
        ("x86_64", Format::Deb) => Ok("amd64"),
        ("x86_64", Format::Rpm) => Ok("x86_64"),
        _ => anyhow::bail!("architecture {arch} non prise en charge (x86_64 seulement)"),
    }
}

/// Nom du fichier écrit par l'outil d'empaquetage : `media-analyzer_<v>-<révision>_<arch>.deb`
/// (cargo-deb) ou `media-analyzer-<v>-<release>.<arch>.rpm` (cargo-generate-rpm).
pub fn built_file_name(format: Format, version: &str, release: &str, arch: &str) -> String {
    match format {
        Format::Deb => format!("media-analyzer_{version}-{release}_{arch}.deb"),
        Format::Rpm => format!("media-analyzer-{version}-{release}.{arch}.rpm"),
    }
}

/// Nom du paquet livré, en caractères `[A-Za-z0-9._-]` seulement : une page de version GitHub
/// renomme un fichier joint qui a d'autres caractères (le `~` de la révision Ubuntu). Révision
/// `1~ubuntu<V>` ⇒ `media-analyzer_<v>_ubuntu<V>_<arch>.deb` (la version Debian du paquet, elle,
/// garde le `~`) ; sinon le nom de l'outil ([`built_file_name`]).
pub fn package_file_name(format: Format, version: &str, release: &str, arch: &str) -> String {
    match (format, release.strip_prefix("1~")) {
        (Format::Deb, Some(distro)) => format!("media-analyzer_{version}_{distro}_{arch}.deb"),
        _ => built_file_name(format, version, release, arch),
    }
}

/// Chaînes que seuls les crochets de test (feature `test-hooks` de `ma-app`, `ma-desktop`,
/// `ma-bridge` et `ma-ts`) mettent dans le binaire : variables lues à l'exécution et commande
/// Tauri du dépôt simulé. Absentes d'un binaire livré (vérifié par [`test_hook_markers`]).
pub const TEST_HOOK_MARKERS: [&str; 5] = [
    "MA_TEST_DIALOG",
    "MA_TEST_LOG",
    "MA_TEST_HOLD_INDEX",
    "test_drop",
    "test_frame_stats",
];

/// Marqueurs des crochets de test ([`TEST_HOOK_MARKERS`]) présents dans `binary` (octets).
#[must_use]
pub fn test_hook_markers(binary: &[u8]) -> Vec<&'static str> {
    TEST_HOOK_MARKERS
        .into_iter()
        .filter(|m| binary.windows(m.len()).any(|w| w == m.as_bytes()))
        .collect()
}

/// Exécute `cargo xtask package` ; renvoie `false` si une étape échoue.
pub fn run(root: &Path, args: &PackageArgs) -> anyhow::Result<bool> {
    let os_release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let format = match args.format {
        Some(f) => f,
        None => format_from_os_release(&os_release)?,
    };
    let (sub, install) = tool(format);
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let present = Command::new(&cargo)
        .args([sub, "--version"])
        .output()
        .is_ok_and(|o| o.status.success());
    anyhow::ensure!(present, "cargo {sub} absent : {install}");
    let (version, feature) = crate::ci::libavcodec_feature()?;
    let embedded = crate::ci::embedded_ffmpeg()?;
    match &embedded {
        Some(pc) => println!(
            "==> FFmpeg intégré ({}={pc}, liaison statique) : libavcodec {version} ⇒ feature {feature}",
            crate::ci::FFMPEG_PC_VAR
        ),
        None => println!("==> FFmpeg : libavcodec {version} ⇒ feature {feature}"),
    }
    let ffmpeg = Ffmpeg {
        feature,
        pkg_config_path: embedded.as_deref(),
    };
    let release = match format {
        Format::Deb => deb_revision(&os_release),
        Format::Rpm => rpm_release(&os_release),
    };
    let arch = package_arch(format, std::env::consts::ARCH)?;
    let out = match &args.out {
        Some(d) if d.is_absolute() => d.clone(),
        Some(d) => std::env::current_dir()?.join(d),
        None => root.join("target").join("package"),
    };
    std::fs::create_dir_all(&out)?;
    let binary = crate::ui::target_dir(root)
        .join("release")
        .join("media-analyzer");
    // Un dossier personnel `/` (comptes système) remplacerait tous les chemins absolus : ignoré.
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| h.is_absolute() && h.parent().is_some());
    for step in steps(
        root,
        home.as_deref(),
        format,
        &ffmpeg,
        &release,
        &binary,
        &out,
    ) {
        if !run_step(&step, &[]) {
            return Ok(false);
        }
        // Binaire livré sans crochets de test, quelle que soit la façon dont la feature y serait
        // arrivée (argument, dépendance, unification de features).
        if step.name == "build media-analyzer" {
            let found = test_hook_markers(&std::fs::read(&binary)?);
            if !found.is_empty() {
                eprintln!(
                    "{} contient des crochets de test ({}) : feature test-hooks activée",
                    binary.display(),
                    found.join(", ")
                );
                eprintln!("échec de l'étape : {}", step.name);
                return Ok(false);
            }
        }
    }
    let version = env!("CARGO_PKG_VERSION");
    let built = out.join(built_file_name(format, version, &release, arch));
    anyhow::ensure!(
        built.is_file(),
        "paquet attendu introuvable : {}",
        built.display()
    );
    let package = out.join(package_file_name(format, version, &release, arch));
    if package != built {
        std::fs::rename(&built, &package)?;
    }
    println!("paquet : {}", package.display());
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packaging() -> PathBuf {
        crate::repo_root().join("packaging")
    }

    /// Revue finale (m1) : chaque marqueur des crochets est trouvé, même au milieu d'octets
    /// quelconques ; rien sur un binaire qui n'en a pas.
    #[test]
    fn test_hook_markers_are_found_in_binary_bytes() {
        assert_eq!(
            test_hook_markers(b"\x7fELF\0\0 MA_TEST_ ma_test_log test-drop"),
            Vec::<&str>::new()
        );
        for m in TEST_HOOK_MARKERS {
            let mut bytes = b"\x7fELF\0\xff".to_vec();
            bytes.extend_from_slice(m.as_bytes());
            bytes.extend_from_slice(b"\0\xfe");
            assert_eq!(test_hook_markers(&bytes), [m]);
        }
    }

    /// Les marqueurs sont bien dans un binaire construit avec `test-hooks` : celui du banc
    /// bout en bout (`<target>/e2e/debug`, construit par `cargo xtask ci`) ; sauté s'il manque.
    #[test]
    fn test_hook_markers_are_in_the_e2e_binary() {
        let bin = crate::ui::target_dir(&crate::repo_root()).join("e2e/debug/media-analyzer");
        let Ok(bytes) = std::fs::read(&bin) else {
            eprintln!("sauté : {} absent", bin.display());
            return;
        };
        assert_eq!(
            test_hook_markers(&bytes),
            TEST_HOOK_MARKERS,
            "{}",
            bin.display()
        );
    }

    #[test]
    fn format_from_os_release_follows_id_then_id_like() {
        let ubuntu = "NAME=\"Ubuntu\"\nID=ubuntu\nID_LIKE=debian\nVERSION_ID=\"24.04\"\n";
        assert_eq!(format_from_os_release(ubuntu).unwrap(), Format::Deb);
        assert_eq!(format_from_os_release("ID=debian\n").unwrap(), Format::Deb);
        let mint = "ID=linuxmint\nID_LIKE=\"ubuntu debian\"\n";
        assert_eq!(format_from_os_release(mint).unwrap(), Format::Deb);
        let fedora = "NAME=\"Fedora Linux\"\nID=fedora\nVERSION_ID=41\n";
        assert_eq!(format_from_os_release(fedora).unwrap(), Format::Rpm);
        let alma = "ID=\"almalinux\"\nID_LIKE=\"rhel centos fedora\"\n";
        assert_eq!(format_from_os_release(alma).unwrap(), Format::Rpm);
        for unknown in [
            "ID=arch\n",
            "ID=opensuse-tumbleweed\nID_LIKE=\"opensuse suse\"\n",
            "",
        ] {
            let err = format_from_os_release(unknown).unwrap_err().to_string();
            assert!(err.contains("--format"), "{unknown:?} : {err}");
        }
    }

    #[test]
    fn deb_revision_names_the_ubuntu_version() {
        assert_eq!(
            deb_revision("ID=ubuntu\nVERSION_ID=\"26.04\"\n"),
            "1~ubuntu26.04"
        );
        assert_eq!(
            deb_revision("NAME=\"Ubuntu\"\nID=ubuntu\nVERSION_ID=\"24.04\"\n"),
            "1~ubuntu24.04"
        );
        assert_eq!(deb_revision("ID=debian\nVERSION_ID=\"13\"\n"), "1");
        assert_eq!(
            deb_revision("ID=linuxmint\nID_LIKE=\"ubuntu debian\"\nVERSION_ID=\"22\"\n"),
            "1"
        );
        assert_eq!(deb_revision("ID=ubuntu\nVERSION_ID=\"\"\n"), "1");
        assert_eq!(deb_revision(""), "1");
        assert_eq!(
            built_file_name(Format::Deb, "0.7.0", "1~ubuntu24.04", "amd64"),
            "media-analyzer_0.7.0-1~ubuntu24.04_amd64.deb"
        );
        assert_eq!(
            package_file_name(Format::Deb, "0.7.0", "1~ubuntu24.04", "amd64"),
            "media-analyzer_0.7.0_ubuntu24.04_amd64.deb"
        );
        assert_eq!(
            package_file_name(Format::Deb, "0.7.0", "1~ubuntu26.04", "amd64"),
            "media-analyzer_0.7.0_ubuntu26.04_amd64.deb"
        );
    }

    /// Noms livrés en `[A-Za-z0-9._-]` seulement : une version GitHub renomme les autres.
    #[test]
    fn delivered_names_use_only_safe_characters() {
        for (format, release, arch) in [
            (Format::Deb, "1~ubuntu24.04", "amd64"),
            (Format::Deb, "1~ubuntu26.04", "amd64"),
            (Format::Deb, "1", "amd64"),
            (Format::Rpm, "1.fc44", "x86_64"),
            (Format::Rpm, "1", "x86_64"),
        ] {
            let name = package_file_name(format, "0.7.0", release, arch);
            assert!(
                name.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
                "{name}"
            );
        }
    }

    #[test]
    fn rpm_release_names_the_fedora_version() {
        assert_eq!(rpm_release("ID=fedora\nVERSION_ID=41\n"), "1.fc41");
        assert_eq!(rpm_release("ID=\"fedora\"\nVERSION_ID=\"42\"\n"), "1.fc42");
        assert_eq!(rpm_release("ID=ubuntu\nVERSION_ID=\"24.04\"\n"), "1");
        assert_eq!(rpm_release(""), "1");
        assert_eq!(
            package_file_name(Format::Rpm, "0.6.0", "1.fc41", "x86_64"),
            built_file_name(Format::Rpm, "0.6.0", "1.fc41", "x86_64")
        );
        assert_eq!(
            package_file_name(Format::Rpm, "0.6.0", "1.fc41", "x86_64"),
            "media-analyzer-0.6.0-1.fc41.x86_64.rpm"
        );
        assert_eq!(
            package_file_name(Format::Rpm, "0.7.0", "1.fc44", "x86_64"),
            "media-analyzer-0.7.0-1.fc44.x86_64.rpm"
        );
        assert_eq!(
            package_file_name(Format::Deb, "0.6.0", "1", "amd64"),
            "media-analyzer_0.6.0-1_amd64.deb"
        );
    }

    #[test]
    fn missing_tool_names_the_install_command() {
        assert_eq!(tool(Format::Deb).1, "cargo install cargo-deb --locked");
        assert_eq!(
            tool(Format::Rpm).1,
            "cargo install cargo-generate-rpm --locked"
        );
    }

    #[test]
    fn steps_build_the_app_then_the_binary_then_the_package() {
        let root = Path::new("/repo");
        let bin = Path::new("/repo/target/release/media-analyzer");
        let out = Path::new("/repo/target/package");
        let home = Some(Path::new("/home/u"));
        let deb = steps(
            root,
            home,
            Format::Deb,
            &system("ffmpeg6"),
            "1~ubuntu26.04",
            bin,
            out,
        );
        let names: Vec<_> = deb.iter().map(|s| s.name).collect();
        assert_eq!(
            names,
            ["npm ci", "build app", "build media-analyzer", "cargo deb"]
        );
        assert_eq!(deb[0].cwd, root.join("app"));
        let build = &deb[2];
        assert_eq!(
            build.args[..6],
            [
                "build",
                "--release",
                "-p",
                "ma-app",
                "--features",
                "ma-ffmpeg/ffmpeg6"
            ]
        );
        assert_eq!(build.args[6..], ["--config", &remap_config(root, home)]);
        assert!(!build.args.iter().any(|a| a.contains("test-hooks")));
        assert_eq!(build.env, [("MA_APP_DIR".to_owned(), APP_DIR.to_owned())]);
        assert_eq!(
            deb[3].args,
            [
                "deb",
                "-p",
                "ma-app",
                "--no-build",
                "-o",
                "/repo/target/package",
                "--deb-revision",
                "1~ubuntu26.04"
            ]
        );
        let rpm = steps(
            root,
            home,
            Format::Rpm,
            &system("ffmpeg7"),
            "1.fc41",
            bin,
            out,
        );
        assert_eq!(rpm[2].args[5], "ma-ffmpeg/ffmpeg7");
        let staged = "/repo/target/package/stage/media-analyzer";
        assert_eq!(rpm[3].program, "install");
        assert_eq!(
            rpm[3].args,
            [
                "-D",
                "-m",
                "755",
                "/repo/target/release/media-analyzer",
                staged
            ]
        );
        assert_eq!(rpm[4].program, "strip");
        assert_eq!(rpm[4].args, ["-s", staged]);
        assert_eq!(
            rpm[5].args,
            [
                "generate-rpm",
                "-p",
                "crates/ma-app",
                "-s",
                "release = \"1.fc41\"",
                "-o",
                "/repo/target/package"
            ]
        );
    }

    /// `FFmpeg` du système, feature `feature`.
    fn system(feature: &str) -> Ffmpeg<'_> {
        Ffmpeg {
            feature,
            pkg_config_path: None,
        }
    }

    /// `FFmpeg` intégré (paquet Ubuntu 22.04) : seule l'étape « build media-analyzer » reçoit
    /// `FFMPEG_PKG_CONFIG_PATH` et `FFMPEG_LINK_MODE=static`, en plus de `MA_APP_DIR` ; sans
    /// `FFmpeg` intégré, aucune étape ne les a.
    #[test]
    fn embedded_ffmpeg_reaches_only_the_binary_build() {
        let (root, bin, out) = (Path::new("/r"), Path::new("/r/b"), Path::new("/o"));
        let pc = "/opt/ffmpeg/lib/pkgconfig";
        let embedded = Ffmpeg {
            feature: "ffmpeg8",
            pkg_config_path: Some(pc),
        };
        let has = |s: &UiStep, key: &str| s.env.iter().any(|(k, _)| k == key);
        for format in [Format::Deb, Format::Rpm] {
            let all = steps(root, None, format, &embedded, "1", bin, out);
            let build = all
                .iter()
                .find(|s| s.name == "build media-analyzer")
                .unwrap();
            assert_eq!(build.args[5], "ma-ffmpeg/ffmpeg8");
            assert_eq!(
                build.env,
                [
                    ("MA_APP_DIR".to_owned(), APP_DIR.to_owned()),
                    ("FFMPEG_PKG_CONFIG_PATH".to_owned(), pc.to_owned()),
                    ("FFMPEG_LINK_MODE".to_owned(), "static".to_owned())
                ],
                "{format:?}"
            );
            for s in all.iter().filter(|s| s.name != "build media-analyzer") {
                assert!(!has(s, "FFMPEG_PKG_CONFIG_PATH"), "{}", s.name);
                assert!(!has(s, "FFMPEG_LINK_MODE"), "{}", s.name);
            }
            let all = steps(root, None, format, &system("ffmpeg6"), "1", bin, out);
            for s in &all {
                assert!(!has(s, "FFMPEG_PKG_CONFIG_PATH"), "{}", s.name);
                assert!(!has(s, "FFMPEG_LINK_MODE"), "{}", s.name);
            }
        }
    }

    #[test]
    fn package_build_remaps_home_and_repo_paths() {
        let root = Path::new("/home/u/src/media analyzer");
        let home = Path::new("/home/u");
        let config = remap_config(root, Some(home));
        // Valeur TOML que cargo lit : la clé, puis les drapeaux dans l'ordre (racine en dernier,
        // elle l'emporte sur le dossier personnel qui la contient).
        let doc: toml::Table = config.parse().unwrap();
        let flags: Vec<&str> = doc["target"]["cfg(all())"]["rustflags"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(
            flags,
            [
                "--remap-path-prefix=/home/u=~",
                "--remap-path-prefix=/home/u/src/media analyzer=."
            ]
        );
        // Sans dossier personnel : la racine seule.
        let doc: toml::Table = remap_config(root, None).parse().unwrap();
        assert_eq!(
            doc["target"]["cfg(all())"]["rustflags"].as_array().unwrap(),
            &[toml::Value::String(
                "--remap-path-prefix=/home/u/src/media analyzer=.".to_owned()
            )]
        );
        // Guillemets et apostrophe cités en TOML, pas recopiés tels quels.
        let odd = Path::new("/tmp/l'a \"b\"");
        let doc: toml::Table = remap_config(odd, None).parse().unwrap();
        assert_eq!(
            doc["target"]["cfg(all())"]["rustflags"][0].as_str(),
            Some("--remap-path-prefix=/tmp/l'a \"b\"=.")
        );
        // L'étape de construction du binaire porte la valeur, les autres non.
        let bin = Path::new("/x/media-analyzer");
        for format in [Format::Deb, Format::Rpm] {
            let all = steps(
                root,
                Some(home),
                format,
                &system("ffmpeg6"),
                "1",
                bin,
                Path::new("/o"),
            );
            let with: Vec<_> = all
                .iter()
                .filter(|s| s.args.contains(&config))
                .map(|s| s.name)
                .collect();
            assert_eq!(with, ["build media-analyzer"], "{format:?}");
        }
    }

    /// Clés d'une entrée `.desktop` (groupe `[Desktop Entry]`).
    fn desktop_keys(text: &str) -> std::collections::HashMap<String, String> {
        text.lines()
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
            .collect()
    }

    #[test]
    fn packaging_files_exist_and_desktop_entry_is_complete() {
        let dir = packaging();
        for f in ["media-analyzer.svg", "README", "copyright"] {
            assert!(dir.join(f).is_file(), "packaging/{f} absent");
        }
        let text = std::fs::read_to_string(dir.join("media-analyzer.desktop")).unwrap();
        assert!(text.starts_with("[Desktop Entry]\n"), "{text}");
        let keys = desktop_keys(&text);
        for (k, v) in [
            ("Type", "Application"),
            // M6b : fenêtre ouverte sur le fichier choisi dans le gestionnaire de fichiers.
            ("Exec", "media-analyzer %f"),
            ("MimeType", "video/mp2t;video/MP2T;"),
            ("Terminal", "false"),
            ("Categories", "AudioVideo;Video;"),
            ("Icon", "media-analyzer"),
            ("Name", "Media Analyzer"),
        ] {
            assert_eq!(keys.get(k).map(String::as_str), Some(v), "clé {k}");
        }
        for k in ["Name[fr]", "Comment", "Comment[fr]"] {
            assert!(keys.get(k).is_some_and(|v| !v.is_empty()), "clé {k}");
        }
        // La fenêtre est le mode par défaut : plus de « dans le navigateur ».
        for k in ["Comment", "Comment[fr]"] {
            let v = &keys[k];
            assert!(
                !v.contains("browser") && !v.contains("navigateur"),
                "{k} : {v}"
            );
        }
        let svg = std::fs::read_to_string(dir.join("media-analyzer.svg")).unwrap();
        assert!(svg.contains("<svg") && svg.contains("viewBox"), "{svg}");
    }

    /// L'avis de la copie intégrée de `FFmpeg` (paquet 22.04) suit `packaging/ci/build-ffmpeg.sh` :
    /// même version, même archive, licence LGPL-2.1-or-later et son texte, script cité.
    #[test]
    fn copyright_names_the_embedded_ffmpeg() {
        let script = std::fs::read_to_string(packaging().join("ci/build-ffmpeg.sh")).unwrap();
        let version = script
            .lines()
            .find_map(|l| l.strip_prefix("version="))
            .expect("version= absente de build-ffmpeg.sh");
        let text = std::fs::read_to_string(packaging().join("copyright")).unwrap();
        for needle in [
            format!("FFmpeg {version} "),
            format!("https://ffmpeg.org/releases/ffmpeg-{version}.tar.xz"),
            "packaging/ci/build-ffmpeg.sh".to_owned(),
            "The combined work remains under GPL-3.0-or-later".to_owned(),
            "\n\nLicense: LGPL-2.1-or-later\n This library is free software".to_owned(),
            "/usr/share/common-licenses/LGPL-2.1".to_owned(),
        ] {
            assert!(
                text.contains(&needle),
                "« {needle} » absent de packaging/copyright"
            );
        }
        // Un seul paragraphe `Files:` (DEP-5 : le dernier qui correspond l'emporte) : l'œuvre
        // reste sous GPL-3.0-or-later, l'avis de FFmpeg est dans son `Comment`.
        let files: Vec<_> = text.lines().filter(|l| l.starts_with("Files:")).collect();
        assert_eq!(
            files,
            ["Files: *"],
            "paragraphes Files de packaging/copyright"
        );
        assert!(
            text.contains(
                "Files: *\nCopyright: 2026 Media Analyzer contributors\nLicense: GPL-3.0-or-later\n"
            ),
            "Files: * doit rester sous GPL-3.0-or-later"
        );
        // Hors commentaires : le script dit lui-même qu'il n'a ni l'une ni l'autre.
        for line in script.lines().map(|l| l.split('#').next().unwrap()) {
            assert!(
                !line.contains("--enable-gpl") && !line.contains("--enable-nonfree"),
                "build-ffmpeg.sh sort de la LGPL : {line}"
            );
        }
    }

    /// Plus de service de session : ni unité dans `packaging/`, ni unité dans les assets ; les
    /// deux paquets retirent l'activation laissée par une 0.7.0 (même commande de part et
    /// d'autre : `packaging/postinst` pour le deb, `post_install_script` pour le rpm).
    #[test]
    fn package_has_no_unit_and_removes_the_old_activation() {
        assert!(!packaging().join("media-analyzer.service").exists());
        let postinst = std::fs::read_to_string(packaging().join("postinst")).unwrap();
        let rpm = metadata("generate-rpm")["post_install_script"]
            .as_str()
            .unwrap()
            .to_owned();
        let wants = "rm -f /etc/systemd/user/default.target.wants/media-analyzer.service";
        for (what, script) in [("postinst", &postinst), ("%post", &rpm)] {
            assert!(
                script.contains("systemctl --global disable media-analyzer.service"),
                "{what}"
            );
            assert!(script.contains(wants), "{what}");
            // Jamais d'échec : chaque commande se termine par `|| true` / `|| :`.
            for l in script
                .lines()
                .filter(|l| l.contains("systemctl --global") || l.contains("rm -f"))
            {
                assert!(l.contains("|| true") || l.contains("|| :"), "{what} : {l}");
            }
        }
        assert!(postinst.starts_with("#!/bin/sh\n"));
        assert_eq!(
            metadata("deb")["maintainer-scripts"].as_str(),
            Some("../../packaging/")
        );
    }

    /// Sources des fichiers du paquet (`assets`) dans la section `metadata.<tool>` de
    /// `crates/ma-app/Cargo.toml`.
    fn metadata(tool: &str) -> toml::Value {
        let manifest = crate::repo_root().join("crates/ma-app/Cargo.toml");
        let doc: toml::Table = std::fs::read_to_string(manifest).unwrap().parse().unwrap();
        doc["package"]["metadata"][tool].clone()
    }

    /// Fichiers du paquet (`assets`) : source et destination.
    fn asset_pairs(tool: &str) -> Vec<(String, String)> {
        let str_of = |v: &toml::Value| v.as_str().unwrap().to_owned();
        metadata(tool)["assets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| match a {
                toml::Value::Array(v) => (str_of(&v[0]), str_of(&v[1])),
                toml::Value::Table(t) => (str_of(&t["source"]), str_of(&t["dest"])),
                other => panic!("asset inattendu : {other}"),
            })
            .collect()
    }

    fn assets(tool: &str) -> Vec<String> {
        asset_pairs(tool).into_iter().map(|(s, _)| s).collect()
    }

    /// Chemins installés, sans `/` initial : une destination en `/` reçoit le nom du fichier
    /// source, sauf pour un motif (dossier) ; pour le `.deb`, le `license-file` de cargo-deb
    /// devient `usr/share/doc/media-analyzer/copyright`.
    fn installed(tool: &str) -> std::collections::BTreeSet<String> {
        let mut out: std::collections::BTreeSet<String> = asset_pairs(tool)
            .into_iter()
            .map(|(src, dest)| {
                let dest = dest.trim_start_matches('/').to_owned();
                if dest.ends_with('/') && !src.contains('*') {
                    format!("{dest}{}", src.rsplit('/').next().unwrap())
                } else {
                    dest
                }
            })
            .collect();
        if tool == "deb" && metadata(tool).get("license-file").is_some() {
            out.insert("usr/share/doc/media-analyzer/copyright".to_owned());
        }
        out
    }

    #[test]
    fn package_destinations_match_the_spec() {
        let expected: std::collections::BTreeSet<String> = [
            "usr/bin/media-analyzer",
            "usr/share/media-analyzer/app/",
            "usr/share/applications/media-analyzer.desktop",
            "usr/share/icons/hicolor/scalable/apps/media-analyzer.svg",
            "usr/share/doc/media-analyzer/README",
            "usr/share/doc/media-analyzer/copyright",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        for tool in ["deb", "generate-rpm"] {
            assert_eq!(installed(tool), expected, "{tool}");
        }
    }

    /// Dossiers que le `.rpm` retire à sa désinstallation : arguments du `rmdir` de son
    /// `post_uninstall_script`, dans l'ordre, sans `/` initial.
    fn rpm_removed_dirs() -> Vec<String> {
        let script = metadata("generate-rpm")["post_uninstall_script"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(script.contains("if [ \"$1\" -eq 0 ]; then"), "{script}");
        let line = script
            .lines()
            .map(str::trim)
            .find(|l| l.starts_with("rmdir "))
            .unwrap_or_else(|| panic!("pas de rmdir :\n{script}"));
        assert!(
            line.starts_with("rmdir --ignore-fail-on-non-empty /") && line.ends_with("|| :"),
            "{line}"
        );
        line.split_whitespace()
            .filter(|w| w.starts_with('/'))
            .map(|w| w.trim_start_matches('/').to_owned())
            .collect()
    }

    /// Le `.rpm` retire à sa désinstallation les dossiers qui sont à lui (sous
    /// `usr/share/media-analyzer` et `usr/share/doc/media-analyzer`), du plus profond au plus
    /// haut : `dnf remove` ne laisse plus de dossiers vides. cargo-generate-rpm 0.21.1 ne sait pas
    /// les inscrire dans le paquet (`dir = true` échoue), d'où le `post_uninstall_script`. Ceux
    /// de l'interface viennent de `app/dist` (`assets/` de Vite au moins). Les dossiers du système
    /// (`usr/bin`…) ne sont pas touchés : ils appartiennent à d'autres paquets.
    #[test]
    fn rpm_post_uninstall_removes_its_directories() {
        const OWN: [&str; 2] = ["usr/share/media-analyzer", "usr/share/doc/media-analyzer"];
        let ui = "usr/share/media-analyzer/app";
        let mut expected = std::collections::BTreeSet::new();
        for path in installed("generate-rpm") {
            let path = path.trim_end_matches('/');
            // Le dossier de l'interface (motif) et chacun de ses ancêtres propres.
            let mut dirs: Vec<&Path> = Path::new(path).ancestors().skip(1).collect();
            if path == ui {
                dirs.push(Path::new(ui));
            }
            for d in dirs {
                let d = d.to_str().unwrap();
                if OWN
                    .iter()
                    .any(|own| d == *own || d.starts_with(&format!("{own}/")))
                {
                    expected.insert(d.to_owned());
                }
            }
        }
        expected.insert(format!("{ui}/assets"));
        let dist = crate::repo_root().join("app/dist");
        if dist.is_dir() {
            for e in walkdir::WalkDir::new(&dist).min_depth(1) {
                let e = e.unwrap();
                if e.file_type().is_dir() {
                    let rel = e.path().strip_prefix(&dist).unwrap().to_str().unwrap();
                    expected.insert(format!("{ui}/{rel}"));
                }
            }
        }
        let removed = rpm_removed_dirs();
        let set: std::collections::BTreeSet<String> = removed.iter().cloned().collect();
        assert_eq!(set, expected);
        assert_eq!(set.len(), removed.len(), "doublon : {removed:?}");
        // Un dossier vient après tous ses sous-dossiers (sinon il n'est pas encore vide).
        for (i, d) in removed.iter().enumerate() {
            for later in &removed[i + 1..] {
                assert!(
                    !later.starts_with(&format!("{d}/")),
                    "{later} après son parent {d}"
                );
            }
        }
        // Aucune entrée `dir = true` (cassée dans cargo-generate-rpm 0.21.1).
        for a in metadata("generate-rpm")["assets"].as_array().unwrap() {
            assert!(a.get("dir").is_none(), "{a}");
        }
    }

    /// Adresse publique du dépôt, seule mention admise du compte GitHub dans les paquets.
    const REPO_URL: &str = "https://github.com/guyot-bertrand/media-analyzer";

    /// Fichiers à contrôler : le manifeste de `ma-app` et tout `dir`, sous-dossiers compris.
    fn identity_files(manifest: &Path, dir: &Path) -> Vec<PathBuf> {
        let mut files = vec![manifest.to_path_buf()];
        for e in walkdir::WalkDir::new(dir).sort_by_file_name() {
            let e = e.unwrap();
            if e.file_type().is_file() {
                files.push(e.into_path());
            }
        }
        files
    }

    /// Mots d'une identité git à ne trouver nulle part (4 lettres au moins) : ceux du compte de
    /// [`REPO_URL`], ceux du nom, le compte et le domaine de l'adresse. Échec si le nom ou l'adresse
    /// manque : le contrôle serait incomplet sans le dire.
    fn identity_needles(name: &str, email: &str) -> Result<Vec<String>, String> {
        for (key, value) in [("user.name", name), ("user.email", email)] {
            if value.is_empty() {
                return Err(format!(
                    "contrôle d'identité des paquets impossible : git ne donne pas `{key}` \
                     (le régler avec `git config {key} …`)"
                ));
            }
        }
        let account = REPO_URL.rsplit('/').nth(1).unwrap_or_default();
        let words: std::collections::BTreeSet<String> = account
            .split('-')
            .chain(name.split_whitespace())
            .chain(email.split('@'))
            .map(str::to_lowercase)
            .filter(|w| w.chars().count() >= 4)
            .collect();
        Ok(words.into_iter().collect())
    }

    /// Identité de l'auteur des commits de cette machine (`git config`), jamais écrite dans le
    /// dépôt.
    fn git_identity_needles(root: &Path) -> Result<Vec<String>, String> {
        let get = |key: &str| {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(root)
                .args(["config", "--get", key])
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        };
        identity_needles(&get("user.name"), &get("user.email"))
    }

    /// Fichiers de `files` qui citent un mot de `needles` (hors adresse du dépôt).
    fn identity_leaks(files: &[PathBuf], needles: &[String]) -> Vec<String> {
        let mut leaks = Vec::new();
        for f in files {
            let bytes = std::fs::read(f).unwrap();
            let text = String::from_utf8_lossy(&bytes)
                .to_lowercase()
                .replace(REPO_URL, "");
            for needle in needles {
                if text.contains(needle.as_str()) {
                    leaks.push(format!("{needle} dans {}", f.display()));
                }
            }
        }
        leaks
    }

    #[test]
    fn packaging_metadata_carries_no_personal_identity() {
        let root = crate::repo_root();
        let files = identity_files(
            &root.join("crates/ma-app/Cargo.toml"),
            &root.join("packaging"),
        );
        assert!(files.len() > 5, "{files:?}");
        // Ce qui ne dépend pas de git d'abord : le contact publié est l'adresse factice.
        let contact = "Media Analyzer <media-analyzer@example.invalid>";
        assert_eq!(metadata("deb")["maintainer"].as_str(), Some(contact));
        let copyright = std::fs::read_to_string(root.join("packaging/copyright")).unwrap();
        assert!(copyright.contains(&format!("Upstream-Contact: {contact}\n")));
        let needles = git_identity_needles(&root).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(identity_leaks(&files, &needles), Vec::<String>::new());
    }

    /// Sans identité git, le contrôle échoue en le disant, au lieu de ne rien chercher ; les mots du
    /// compte du dépôt sont toujours cherchés.
    #[test]
    fn packaging_identity_check_is_never_silently_empty() {
        for (name, email, key) in [
            ("", "", "user.name"),
            ("Jo Dupont", "", "user.email"),
            ("", "jo@example.test", "user.name"),
        ] {
            let err = identity_needles(name, email).unwrap_err();
            assert!(err.contains(key), "{err}");
        }
        let account = REPO_URL.rsplit('/').nth(1).unwrap();
        let needles = identity_needles("X", "y@z").unwrap();
        for word in account.split('-') {
            assert!(needles.iter().any(|n| n == word), "{needles:?}");
        }
    }

    #[test]
    fn packaging_identity_check_is_recursive() {
        let tmp = std::env::temp_dir().join(format!("ma-xtask-identity-{}", std::process::id()));
        let nested = tmp.join("packaging/a/b");
        std::fs::create_dir_all(&nested).unwrap();
        let manifest = tmp.join("Cargo.toml");
        std::fs::write(&manifest, format!("url = \"{REPO_URL}\"\n")).unwrap();
        std::fs::write(tmp.join("packaging/top"), "rien\n").unwrap();
        let deep = nested.join("deep.txt");
        std::fs::write(&deep, "Mainteneur : Jo DUPONT <jo@example.test>\n").unwrap();
        let files = identity_files(&manifest, &tmp.join("packaging"));
        let needles = identity_needles("Jo Dupont", "jo@example.test").unwrap();
        let leaks = identity_leaks(&files, &needles);
        std::fs::remove_dir_all(&tmp).unwrap();
        assert!(files.contains(&deep), "{files:?}");
        assert_eq!(
            leaks,
            [
                format!("dupont dans {}", deep.display()),
                format!("example.test dans {}", deep.display())
            ]
        );
    }

    #[test]
    fn rpm_binary_is_a_stripped_copy_not_the_build_output() {
        let pairs = asset_pairs("generate-rpm");
        let bin = pairs
            .iter()
            .find(|(_, d)| d == "/usr/bin/media-analyzer")
            .unwrap();
        assert_eq!(bin.0, STAGED_BINARY);
    }

    #[test]
    fn package_arch_follows_the_build_machine() {
        assert_eq!(package_arch(Format::Deb, "x86_64").unwrap(), "amd64");
        assert_eq!(package_arch(Format::Rpm, "x86_64").unwrap(), "x86_64");
        for format in [Format::Deb, Format::Rpm] {
            let err = package_arch(format, "aarch64").unwrap_err().to_string();
            assert!(err.contains("x86_64"), "{err}");
            assert!(err.contains("aarch64"), "{err}");
        }
    }

    #[test]
    fn package_assets_exist_and_never_ship_the_pdf() {
        let krate = crate::repo_root().join("crates/ma-app");
        for tool in ["deb", "generate-rpm"] {
            let sources = assets(tool);
            assert!(
                sources.iter().any(|s| s.ends_with("app/dist/**/*")),
                "{tool} : interface absente"
            );
            for s in &sources {
                assert!(!s.to_lowercase().contains("pdf"), "{tool} : {s}");
                if s.starts_with("target/") || s.contains('*') {
                    continue;
                }
                assert!(krate.join(s).is_file(), "{tool} : {s} introuvable");
            }
        }
    }

    #[test]
    fn app_version_is_the_workspace_version() {
        let pkg = std::fs::read_to_string(crate::repo_root().join("app/package.json")).unwrap();
        let json: serde_json::Value = serde_json::from_str(&pkg).unwrap();
        assert_eq!(json["version"], env!("CARGO_PKG_VERSION"));
    }

    /// Cohérence des versions : chaque fichier de version (liste fermée
    /// [`crate::measure::VERSION_FILES`], celle que la garde de livraison laisse changer après une
    /// mesure) cite la version du workspace.
    #[test]
    fn version_files_carry_the_workspace_version() {
        let quoted = format!("\"{}\"", env!("CARGO_PKG_VERSION"));
        for f in crate::measure::VERSION_FILES {
            let text = std::fs::read_to_string(crate::repo_root().join(f)).unwrap();
            assert!(text.contains(&quoted), "{f} ne cite pas {quoted}");
        }
    }
}
