//! Ouverture du navigateur par défaut (`xdg-open`). Un échec n'est jamais fatal : une ligne dit
//! quoi ouvrir à la main.
//!
//! Jeton activé : l'URL qui le porte ne passe jamais sur une ligne de commande (celle de
//! `xdg-open` puis du navigateur se lit dans `/proc/<pid>/cmdline` par tout compte local). Le
//! navigateur reçoit le chemin d'une page de lancement (0600, dans un dossier 0700 de
//! `$XDG_RUNTIME_DIR/media-analyzer`, sinon du dossier des réglages) qui redirige vers l'URL
//! complète ; la page est réécrite à chaque lancement.

use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};

/// Chemin de la page de lancement de ce processus dans `dir` : `open-<pid>.html`. Un nom par
/// processus : deux `--browser` lancés à la suite ne s'écrasent pas la page.
#[must_use]
pub fn launch_page(dir: &Path) -> PathBuf {
    dir.join(format!("open-{}.html", std::process::id()))
}

/// Retire la page de lancement de ce processus (à l'arrêt) ; absente : sans effet.
pub fn remove_launch_page(dir: &Path) {
    let _ = std::fs::remove_file(launch_page(dir));
}

/// Ouvre une URL ou un fichier dans le navigateur (abstrait pour les tests : jamais `xdg-open`
/// en test).
pub trait Opener {
    /// Lance l'ouverture de `target` ; `Err` si elle n'a pas pu être lancée.
    ///
    /// # Errors
    /// Programme absent ou impossible à lancer.
    fn open(&self, target: &OsStr) -> std::io::Result<()>;
}

/// `xdg-open <cible>`, sans entrée ni sortie ; son code de sortie est lu par un fil détaché (un
/// échec imprime l'indication sur la sortie d'erreur, sans arrêter le lancement).
pub struct XdgOpen {
    program: OsString,
}

impl XdgOpen {
    /// `xdg-open`, cherché dans `PATH`.
    #[must_use]
    pub fn new() -> XdgOpen {
        XdgOpen::with_program("xdg-open")
    }

    /// Même appel avec un autre programme (tests).
    #[must_use]
    pub fn with_program(program: impl Into<OsString>) -> XdgOpen {
        XdgOpen {
            program: program.into(),
        }
    }
}

impl Default for XdgOpen {
    fn default() -> XdgOpen {
        XdgOpen::new()
    }
}

impl Opener for XdgOpen {
    fn open(&self, target: &OsStr) -> std::io::Result<()> {
        let mut child = Command::new(&self.program)
            .arg(target)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let shown = target.to_string_lossy().into_owned();
        std::thread::Builder::new()
            .name("xdg-open".into())
            .spawn(move || exited(&child.wait(), &shown, &mut std::io::stderr()))?;
        Ok(())
    }
}

/// Issue de `xdg-open` pour `target` : un échec écrit l'indication dans `err`.
fn exited(status: &std::io::Result<ExitStatus>, target: &str, err: &mut dyn Write) {
    let why = match status {
        Ok(s) if s.success() => return,
        Ok(s) => format!("xdg-open a échoué ({s})"),
        Err(e) => format!("xdg-open : {e}"),
    };
    let _ = writeln!(err, "{}", hint(&why, target));
}

/// Ligne imprimée quand le navigateur n'a pas pu être ouvert.
fn hint(why: &str, target: &str) -> String {
    format!("navigateur non ouvert ({why}) : ouvrir à la main {target}")
}

/// Dossier de la page de lancement : `$XDG_RUNTIME_DIR/media-analyzer`, sinon `config_dir`.
#[must_use]
pub fn page_dir(xdg_runtime: Option<OsString>, config_dir: &Path) -> PathBuf {
    xdg_runtime.filter(|v| !v.is_empty()).map_or_else(
        || config_dir.to_owned(),
        |r| PathBuf::from(r).join("media-analyzer"),
    )
}

/// Échappe `s` pour un attribut ou un texte HTML.
#[must_use]
pub fn html_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// Écrit (ou réécrit) la page de lancement qui redirige vers `url` dans `dir` (créé en 0700) ;
/// fichier en 0600 dès sa création, nommé d'après le processus ([`launch_page`]). Rend son chemin.
///
/// # Errors
/// Dossier ou fichier impossible à créer.
pub fn write_launch_page(dir: &Path, url: &str) -> std::io::Result<PathBuf> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let path = launch_page(dir);
    // Supprimée puis recréée (`create_new`) : jamais d'écriture à travers un lien posé là, ni
    // d'ancien fichier aux droits plus larges.
    match std::fs::remove_file(&path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let attr = html_escape(url);
    // Chaîne JavaScript : JSON, `<` échappé (aucune fin de `<script>` possible).
    let js = serde_json::to_string(url)
        .map_err(std::io::Error::other)?
        .replace('<', "\\u003c");
    let html = format!(
        "<!doctype html>\n<html><head><meta charset=\"utf-8\">\n\
         <meta http-equiv=\"refresh\" content=\"0;url={attr}\">\n\
         <title>Media Analyzer</title></head>\n\
         <body><script>location.replace({js});</script>\n\
         <a href=\"{attr}\">Media Analyzer</a></body></html>\n"
    );
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)?;
    f.write_all(html.as_bytes())?;
    Ok(path)
}

/// Ouvre l'application dans le navigateur : `url` sans jeton telle quelle ; avec `token`, la
/// page de lancement écrite dans `page_dir` (jamais l'URL qui porte le jeton). Un échec écrit
/// une ligne d'indication dans `err`.
pub fn open_app(
    opener: &dyn Opener,
    url: &str,
    token: Option<&str>,
    page_dir: &Path,
    err: &mut dyn Write,
) {
    let target: OsString = match token {
        None => url.into(),
        Some(t) => match write_launch_page(page_dir, &format!("{url}?token={t}")) {
            Ok(p) => p.into_os_string(),
            Err(e) => {
                let _ = writeln!(
                    err,
                    "navigateur non ouvert (page de lancement {} : {e}) : ouvrir à la main \
                     l'URL imprimée ci-dessus (ligne « URL: »)",
                    launch_page(page_dir).display()
                );
                return;
            }
        },
    };
    if let Err(e) = opener.open(&target) {
        let why = if e.kind() == std::io::ErrorKind::NotFound {
            "xdg-open introuvable".to_owned()
        } else {
            format!("xdg-open : {e}")
        };
        let _ = writeln!(err, "{}", hint(&why, &target.to_string_lossy()));
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;
    use std::sync::Mutex;

    use super::*;

    struct Recorder(Mutex<Vec<OsString>>);

    impl Opener for Recorder {
        fn open(&self, target: &OsStr) -> std::io::Result<()> {
            self.0.lock().unwrap().push(target.to_owned());
            Ok(())
        }
    }

    struct Missing;

    impl Opener for Missing {
        fn open(&self, _target: &OsStr) -> std::io::Result<()> {
            Err(std::io::Error::from(std::io::ErrorKind::NotFound))
        }
    }

    const URL: &str = "http://127.0.0.1:1/media-analyzer/";

    /// `xdg-open` réel (programme factice) : la cible est son seul argument ; programme absent :
    /// `NotFound`, que `open_app` traduit en indication.
    #[test]
    fn xdg_open_runs_the_program_with_the_target() {
        use crate::notify::tests::{args_of, fake_program};
        let d = tempfile::tempdir().unwrap();
        let program = fake_program(d.path(), "xdg-open", 0);
        XdgOpen::with_program(&program)
            .open(OsStr::new(URL))
            .unwrap();
        assert_eq!(args_of(&program), [URL]);
        let failing = fake_program(d.path(), "failing", 4);
        XdgOpen::with_program(&failing)
            .open(OsStr::new(URL))
            .unwrap();
        assert_eq!(args_of(&failing), [URL]);
        let missing = XdgOpen::with_program(d.path().join("absent"));
        let e = missing.open(OsStr::new(URL)).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
        let mut err = Vec::new();
        open_app(&missing, URL, None, d.path(), &mut err);
        assert_eq!(
            String::from_utf8(err).unwrap(),
            format!("navigateur non ouvert (xdg-open introuvable) : ouvrir à la main {URL}\n")
        );
        assert_eq!(XdgOpen::default().program, "xdg-open");
    }

    /// Code de sortie de `xdg-open` : un échec dit quoi ouvrir à la main ; un succès, rien.
    #[test]
    fn xdg_open_failures_are_reported() {
        use std::os::unix::process::ExitStatusExt as _;
        let said = |status: std::io::Result<ExitStatus>| {
            let mut err = Vec::new();
            exited(&status, URL, &mut err);
            String::from_utf8(err).unwrap()
        };
        assert_eq!(said(Ok(ExitStatus::from_raw(0))), "");
        assert_eq!(
            said(Ok(ExitStatus::from_raw(3 << 8))),
            format!(
                "navigateur non ouvert (xdg-open a échoué (exit status: 3)) : ouvrir à la main \
                 {URL}\n"
            )
        );
        assert_eq!(
            said(Err(std::io::Error::other("perdu"))),
            format!("navigateur non ouvert (xdg-open : perdu) : ouvrir à la main {URL}\n")
        );
    }

    #[test]
    fn without_token_opens_the_url() {
        let d = tempfile::tempdir().unwrap();
        let r = Recorder(Mutex::new(Vec::new()));
        let mut err = Vec::new();
        open_app(&r, URL, None, d.path(), &mut err);
        assert_eq!(*r.0.lock().unwrap(), [OsString::from(URL)]);
        assert_eq!(String::from_utf8(err).unwrap(), "");
        // Aucune page écrite.
        assert!(!launch_page(d.path()).exists());
    }

    #[test]
    fn with_token_opens_a_private_launch_page_not_the_url() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("media-analyzer");
        let r = Recorder(Mutex::new(Vec::new()));
        let mut err = Vec::new();
        open_app(&r, URL, Some("abc"), &dir, &mut err);
        assert_eq!(String::from_utf8(err).unwrap(), "");
        let page = launch_page(&dir);
        assert_eq!(*r.0.lock().unwrap(), [page.clone().into_os_string()]);
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&page), 0o600);
        assert_eq!(mode(&dir), 0o700);
        let html = std::fs::read_to_string(&page).unwrap();
        assert!(
            html.contains("content=\"0;url=http://127.0.0.1:1/media-analyzer/?token=abc\""),
            "{html}"
        );
        assert!(
            html.contains("location.replace(\"http://127.0.0.1:1/media-analyzer/?token=abc\")"),
            "{html}"
        );
        // Réécrite au lancement suivant, droits gardés même si élargis entre-temps.
        std::fs::set_permissions(&page, std::fs::Permissions::from_mode(0o644)).unwrap();
        open_app(&r, URL, Some("def"), &dir, &mut Vec::new());
        assert_eq!(mode(&page), 0o600);
        assert!(
            std::fs::read_to_string(&page)
                .unwrap()
                .contains("token=def")
        );
    }

    #[test]
    fn launch_page_escapes_the_url() {
        let d = tempfile::tempdir().unwrap();
        let p = write_launch_page(d.path(), "http://x/?a=1&b=\"</script>'").unwrap();
        let html = std::fs::read_to_string(p).unwrap();
        assert!(
            html.contains("url=http://x/?a=1&amp;b=&quot;&lt;/script&gt;&#39;\""),
            "{html}"
        );
        assert!(
            html.contains(r#"location.replace("http://x/?a=1&b=\"\u003c/script>'")"#),
            "{html}"
        );
        assert_eq!(html.matches("</script>").count(), 1, "{html}");
    }

    #[test]
    fn page_dir_prefers_the_runtime_dir() {
        let cfg = Path::new("/cfg/media-analyzer");
        assert_eq!(
            page_dir(Some("/run/user/7".into()), cfg),
            Path::new("/run/user/7/media-analyzer")
        );
        assert_eq!(page_dir(None, cfg), cfg);
        assert_eq!(page_dir(Some(OsString::new()), cfg), cfg);
    }

    #[test]
    fn a_missing_opener_prints_a_hint_and_does_not_fail() {
        let d = tempfile::tempdir().unwrap();
        let mut err = Vec::new();
        open_app(&Missing, URL, None, d.path(), &mut err);
        let err = String::from_utf8(err).unwrap();
        assert_eq!(
            err,
            format!("navigateur non ouvert (xdg-open introuvable) : ouvrir à la main {URL}\n")
        );
    }
}
