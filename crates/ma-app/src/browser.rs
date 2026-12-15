//! Ouverture du navigateur par défaut (`xdg-open`). Un échec n'est jamais fatal : l'URL est déjà
//! imprimée, une ligne dit de l'ouvrir à la main.

use std::io::Write;
use std::process::{Command, Stdio};

/// Ouvre une URL dans le navigateur (abstrait pour les tests : jamais `xdg-open` en test).
pub trait Opener {
    /// Lance l'ouverture ; `Err` si elle n'a pas pu être lancée.
    ///
    /// # Errors
    /// Programme absent ou impossible à lancer.
    fn open(&self, url: &str) -> std::io::Result<()>;
}

/// `xdg-open <url>`, sans entrée ni sortie ; son code de sortie est lu par un fil détaché (un
/// échec imprime l'indication sur la sortie d'erreur, sans arrêter le lancement).
pub struct XdgOpen;

impl Opener for XdgOpen {
    fn open(&self, url: &str) -> std::io::Result<()> {
        let mut child = Command::new("xdg-open")
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        std::thread::Builder::new()
            .name("xdg-open".into())
            .spawn(move || match child.wait() {
                Ok(status) if status.success() => {}
                Ok(status) => {
                    let why = format!("xdg-open a échoué ({status})");
                    let _ = writeln!(std::io::stderr(), "{}", hint(&why));
                }
                Err(e) => {
                    let _ = writeln!(std::io::stderr(), "{}", hint(&format!("xdg-open : {e}")));
                }
            })?;
        Ok(())
    }
}

/// Ligne imprimée quand le navigateur n'a pas pu être ouvert.
fn hint(why: &str) -> String {
    format!("navigateur non ouvert ({why}) : ouvrir l'URL ci-dessus à la main")
}

/// Ouvre `url` avec `opener` ; en cas d'échec, écrit une ligne d'indication dans `err`.
pub fn open_or_hint(opener: &dyn Opener, url: &str, err: &mut dyn Write) {
    if let Err(e) = opener.open(url) {
        let why = if e.kind() == std::io::ErrorKind::NotFound {
            "xdg-open introuvable".to_owned()
        } else {
            format!("xdg-open : {e}")
        };
        let _ = writeln!(err, "{}", hint(&why));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    struct Recorder(Mutex<Vec<String>>);

    impl Opener for Recorder {
        fn open(&self, url: &str) -> std::io::Result<()> {
            self.0.lock().unwrap().push(url.to_owned());
            Ok(())
        }
    }

    struct Missing;

    impl Opener for Missing {
        fn open(&self, _url: &str) -> std::io::Result<()> {
            Err(std::io::Error::from(std::io::ErrorKind::NotFound))
        }
    }

    #[test]
    fn opens_the_url() {
        let r = Recorder(Mutex::new(Vec::new()));
        let mut err = Vec::new();
        open_or_hint(&r, "http://127.0.0.1:1/media-analyzer/", &mut err);
        assert_eq!(*r.0.lock().unwrap(), ["http://127.0.0.1:1/media-analyzer/"]);
        assert_eq!(String::from_utf8(err).unwrap(), "");
    }

    #[test]
    fn a_missing_opener_prints_a_hint_and_does_not_fail() {
        let mut err = Vec::new();
        open_or_hint(&Missing, "http://127.0.0.1:1/media-analyzer/", &mut err);
        let err = String::from_utf8(err).unwrap();
        assert_eq!(
            err,
            "navigateur non ouvert (xdg-open introuvable) : ouvrir l'URL ci-dessus à la main\n"
        );
    }
}
