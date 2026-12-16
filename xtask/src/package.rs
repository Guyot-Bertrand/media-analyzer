//! `cargo xtask package [--format deb|rpm] [--out DIR]` : paquet `.deb` (cargo-deb) ou `.rpm`
//! (cargo-generate-rpm) du binaire `media-analyzer` (crate `ma-app`) et de l'interface.
//!
//! Étapes : format (`--format`, sinon `/etc/os-release`), outil d'empaquetage présent, feature
//! `FFmpeg` d'après la libavcodec du système, `npm ci` et `npm run build` dans `app/`, binaire
//! release avec `MA_APP_DIR=/usr/share/media-analyzer/app`, paquet écrit dans `target/package/`
//! (ou `--out`) et chemin imprimé. Le contenu du paquet est décrit dans `crates/ma-app/Cargo.toml`
//! (`[package.metadata.deb]`, `[package.metadata.generate-rpm]`) et `packaging/`.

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

/// Étapes de construction : interface, binaire release (feature `ma-ffmpeg/<feature>`, dossier
/// de l'interface installée), paquet écrit dans `out`. `release` : champ `release` du `.rpm` ;
/// `binary` : binaire construit, copié dans [`STAGED_BINARY`] puis débarrassé de ses symboles
/// pour le `.rpm` (cargo-deb le fait lui-même sur sa copie).
pub fn steps(
    root: &Path,
    format: Format,
    feature: &str,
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
    build.push(format!("ma-ffmpeg/{feature}"));
    let mut steps = vec![
        step("npm ci", "npm", strings(&["ci"]), &app),
        step("build app", "npm", strings(&["run", "build"]), &app),
        UiStep {
            env: vec![("MA_APP_DIR".to_owned(), APP_DIR.to_owned())],
            ..step("build media-analyzer", "cargo", build, root)
        },
    ];
    let out = out.display().to_string();
    match format {
        Format::Deb => {
            let mut args = strings(&["deb", "-p", "ma-app", "--no-build", "-o"]);
            args.push(out);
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
/// `amd64` (deb) ou `x86_64` (rpm), aarch64 ⇒ `arm64` ou `aarch64` ; une autre : erreur.
pub fn package_arch(format: Format, arch: &str) -> anyhow::Result<&'static str> {
    match (arch, format) {
        ("x86_64", Format::Deb) => Ok("amd64"),
        ("x86_64", Format::Rpm) => Ok("x86_64"),
        ("aarch64", Format::Deb) => Ok("arm64"),
        ("aarch64", Format::Rpm) => Ok("aarch64"),
        _ => anyhow::bail!("architecture {arch} non prise en charge (x86_64 ou aarch64)"),
    }
}

/// Nom du paquet attendu : `media-analyzer_<v>-1_<arch>.deb` ou
/// `media-analyzer-<v>-<release>.<arch>.rpm`.
pub fn package_file_name(format: Format, version: &str, release: &str, arch: &str) -> String {
    match format {
        Format::Deb => format!("media-analyzer_{version}-1_{arch}.deb"),
        Format::Rpm => format!("media-analyzer-{version}-{release}.{arch}.rpm"),
    }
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
    println!("==> FFmpeg : libavcodec {version} ⇒ feature {feature}");
    let release = rpm_release(&os_release);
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
    for step in steps(root, format, feature, &release, &binary, &out) {
        if !run_step(&step, &[]) {
            return Ok(false);
        }
    }
    let package = out.join(package_file_name(
        format,
        env!("CARGO_PKG_VERSION"),
        &release,
        arch,
    ));
    anyhow::ensure!(
        package.is_file(),
        "paquet attendu introuvable : {}",
        package.display()
    );
    println!("paquet : {}", package.display());
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packaging() -> PathBuf {
        crate::repo_root().join("packaging")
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
    fn rpm_release_names_the_fedora_version() {
        assert_eq!(rpm_release("ID=fedora\nVERSION_ID=41\n"), "1.fc41");
        assert_eq!(rpm_release("ID=\"fedora\"\nVERSION_ID=\"42\"\n"), "1.fc42");
        assert_eq!(rpm_release("ID=ubuntu\nVERSION_ID=\"24.04\"\n"), "1");
        assert_eq!(rpm_release(""), "1");
        assert_eq!(
            package_file_name(Format::Rpm, "0.6.0", "1.fc41", "x86_64"),
            "media-analyzer-0.6.0-1.fc41.x86_64.rpm"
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
        let deb = steps(root, Format::Deb, "ffmpeg6", "1", bin, out);
        let names: Vec<_> = deb.iter().map(|s| s.name).collect();
        assert_eq!(
            names,
            ["npm ci", "build app", "build media-analyzer", "cargo deb"]
        );
        assert_eq!(deb[0].cwd, root.join("app"));
        let build = &deb[2];
        assert_eq!(
            build.args,
            [
                "build",
                "--release",
                "-p",
                "ma-app",
                "--features",
                "ma-ffmpeg/ffmpeg6"
            ]
        );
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
                "/repo/target/package"
            ]
        );
        let rpm = steps(root, Format::Rpm, "ffmpeg7", "1.fc41", bin, out);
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

    #[test]
    fn unit_runs_serve() {
        let text = std::fs::read_to_string(packaging().join("media-analyzer.service")).unwrap();
        let lines: Vec<_> = text.lines().map(str::trim).collect();
        for l in [
            "Description=Media Analyzer",
            "[Service]",
            "ExecStart=/usr/bin/media-analyzer serve",
            "Restart=on-failure",
            "[Install]",
            "WantedBy=default.target",
        ] {
            assert!(lines.contains(&l), "« {l} » absent :\n{text}");
        }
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
            "usr/lib/systemd/user/media-analyzer.service",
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

    /// Adresse publique du dépôt, seule mention admise du compte GitHub dans les paquets.
    const REPO_URL: &str = "https://github.com/guyot-bertrand/media-analyzer";

    #[test]
    fn packaging_metadata_carries_no_personal_identity() {
        let root = crate::repo_root();
        let mut files = vec![root.join("crates/ma-app/Cargo.toml")];
        for e in std::fs::read_dir(root.join("packaging")).unwrap() {
            files.push(e.unwrap().path());
        }
        for f in files {
            let text = std::fs::read_to_string(&f)
                .unwrap()
                .to_lowercase()
                .replace(REPO_URL, "");
            for needle in ["guyot", "orange.fr"] {
                assert!(!text.contains(needle), "{needle} dans {}", f.display());
            }
        }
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
        assert_eq!(package_arch(Format::Deb, "aarch64").unwrap(), "arm64");
        assert_eq!(package_arch(Format::Rpm, "aarch64").unwrap(), "aarch64");
        let err = package_arch(Format::Deb, "riscv64")
            .unwrap_err()
            .to_string();
        assert!(err.contains("riscv64"), "{err}");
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
}
