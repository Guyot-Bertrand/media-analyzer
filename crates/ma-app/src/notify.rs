//! Erreurs du lancement visibles hors d'un terminal.
//!
//! Lancé depuis le menu des applications, `media-analyzer` n'a pas de terminal : sa sortie
//! d'erreur n'est lue par personne. Chaque erreur du lancement est donc écrite sur la sortie
//! d'erreur et, quand celle-ci n'est pas un terminal, montrée aussi en notification du bureau
//! (`notify-send "Media Analyzer" "<message>"`, paquet `libnotify-bin` ou `libnotify`,
//! facultatif). Les arguments de `notify-send` sont visibles des autres comptes
//! (`/proc/<pid>/cmdline`) : une notification ne cite jamais le contenu d'un fichier (passage de
//! `launcher.toml`, jeton). Au mieux : `notify-send` absent ou en échec ne change rien, et le lancement
//! n'attend jamais la notification.

use std::ffi::OsString;
use std::io::IsTerminal as _;
use std::process::{Command, Stdio};

/// Titre des notifications.
pub const TITLE: &str = "Media Analyzer";

/// Montre un message à l'utilisateur hors du terminal (injecté en test).
pub trait Notifier: Sync {
    fn notify(&self, message: &str);
}

/// `notify-send -- "Media Analyzer" <message>` détaché : la commande est lancée et attendue par
/// un fil à part (jamais par le lancement) ; commande absente ou en échec : ignoré. `--` : un
/// message qui commence par `-` n'est pas lu comme une option.
pub struct NotifySend {
    program: OsString,
}

impl NotifySend {
    /// `notify-send`, cherché dans `PATH`.
    #[must_use]
    pub fn new() -> NotifySend {
        NotifySend::with_program("notify-send")
    }

    /// Même appel avec un autre programme (tests).
    #[must_use]
    pub fn with_program(program: impl Into<OsString>) -> NotifySend {
        NotifySend {
            program: program.into(),
        }
    }
}

impl Default for NotifySend {
    fn default() -> NotifySend {
        NotifySend::new()
    }
}

impl Notifier for NotifySend {
    fn notify(&self, message: &str) {
        let child = Command::new(&self.program)
            .arg("--")
            .arg(TITLE)
            .arg(message)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if let Ok(mut child) = child {
            // Attendue à part : pas de processus zombie, et le lancement n'attend pas.
            let _ = std::thread::Builder::new()
                .name("notify-send".into())
                .spawn(move || {
                    let _ = child.wait();
                });
        }
    }
}

/// Aucune notification (`MA_NO_NOTIFY`, tests du binaire).
pub struct Silent;

impl Notifier for Silent {
    fn notify(&self, _message: &str) {}
}

/// Notificateur du binaire : [`Silent`] si `MA_NO_NOTIFY` est posé, [`NotifySend`] sinon.
#[must_use]
pub fn from_env() -> Box<dyn Notifier> {
    notifier_for(std::env::var_os("MA_NO_NOTIFY").is_some())
}

/// [`from_env`] selon que `MA_NO_NOTIFY` est posé (`no_notify`).
fn notifier_for(no_notify: bool) -> Box<dyn Notifier> {
    if no_notify {
        Box::new(Silent)
    } else {
        Box::new(NotifySend::new())
    }
}

/// Où dire les erreurs du lancement : sortie d'erreur toujours, `notifier` en plus quand la sortie
/// d'erreur n'est pas un terminal.
pub struct Report<'a> {
    notifier: &'a dyn Notifier,
    terminal: bool,
}

impl<'a> Report<'a> {
    /// `terminal` : la sortie d'erreur est un terminal (l'utilisateur la lit).
    #[must_use]
    pub fn new(notifier: &'a dyn Notifier, terminal: bool) -> Report<'a> {
        Report { notifier, terminal }
    }

    /// [`Report::new`] d'après la sortie d'erreur du processus.
    #[must_use]
    pub fn for_stderr(notifier: &'a dyn Notifier) -> Report<'a> {
        Report::new(notifier, std::io::stderr().is_terminal())
    }

    /// Sortie d'erreur seulement, jamais de notification : service de session (`serve`), dont la
    /// sortie va au journal et que systemd peut relancer plusieurs fois de suite.
    #[must_use]
    pub fn stderr_only(&self) -> Report<'a> {
        Report {
            notifier: self.notifier,
            terminal: true,
        }
    }

    /// Écrit `message` sur la sortie d'erreur et, hors terminal, le notifie. `message` ne doit
    /// citer aucun contenu de fichier (voir [`Report::error_with`]).
    pub fn error(&self, message: &str) {
        self.error_with(message, message);
    }

    /// Écrit `message` sur la sortie d'erreur et, hors terminal, notifie `notice` : les arguments
    /// de `notify-send` sont lisibles par les autres comptes (`/proc/<pid>/cmdline`), `notice` ne
    /// cite donc jamais le contenu d'un fichier.
    pub fn error_with(&self, message: &str, notice: &str) {
        eprintln!("{message}");
        if !self.terminal {
            self.notifier.notify(notice);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Notificateur de test : garde les messages reçus.
    #[derive(Default)]
    pub(crate) struct Recorder(pub Mutex<Vec<String>>);

    impl Notifier for Recorder {
        fn notify(&self, message: &str) {
            self.0.lock().unwrap().push(message.to_owned());
        }
    }

    impl Recorder {
        pub(crate) fn messages(&self) -> Vec<String> {
            self.0.lock().unwrap().clone()
        }
    }

    /// Programme factice `dir/name` : écrit ses arguments (un par ligne) dans `<chemin>.args`,
    /// puis sort avec `code`.
    pub(crate) fn fake_program(dir: &std::path::Path, name: &str, code: i32) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt as _;
        let p = dir.join(name);
        std::fs::write(
            &p,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$0.args.tmp\" && mv \"$0.args.tmp\" \"$0.args\"\nexit {code}\n"
            ),
        )
        .unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    /// Arguments reçus par [`fake_program`], attendus au plus 10 s.
    pub(crate) fn args_of(program: &std::path::Path) -> Vec<String> {
        let file = std::path::PathBuf::from(format!("{}.args", program.display()));
        for _ in 0..1000 {
            if let Ok(text) = std::fs::read_to_string(&file) {
                return text.lines().map(str::to_owned).collect();
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("{} n'a pas été lancé", program.display());
    }

    /// Revue finale : `--` avant le titre ; un message qui commence par `-` reste le message.
    #[test]
    fn notify_send_passes_title_and_message_after_double_dash() {
        let d = tempfile::tempdir().unwrap();
        let program = fake_program(d.path(), "notify-send", 0);
        NotifySend::with_program(&program).notify("-port 1 occupé");
        assert_eq!(args_of(&program), ["--", TITLE, "-port 1 occupé"]);
    }

    /// Au mieux : programme absent ou en échec, rien ne remonte et rien n'attend.
    #[test]
    fn notify_send_ignores_a_missing_or_failing_program() {
        let d = tempfile::tempdir().unwrap();
        NotifySend::with_program(d.path().join("absent")).notify("x");
        let failing = fake_program(d.path(), "failing", 3);
        NotifySend::with_program(&failing).notify("y");
        assert_eq!(args_of(&failing), ["--", TITLE, "y"]);
    }

    #[test]
    fn the_binary_is_silent_only_with_ma_no_notify() {
        // `Silent` ne fait rien ; `NotifySend::new()` vise `notify-send` (non lancé ici).
        notifier_for(true).notify("rien");
        Silent.notify("rien");
        assert_eq!(NotifySend::default().program, "notify-send");
        assert_eq!(NotifySend::new().program, "notify-send");
        let _boxed: Box<dyn Notifier> = notifier_for(false);
    }

    #[test]
    fn errors_are_notified_only_without_a_terminal() {
        let rec = Recorder::default();
        Report::new(&rec, false).error("port 1 occupé");
        assert_eq!(rec.messages(), ["port 1 occupé"]);
        let rec = Recorder::default();
        Report::new(&rec, true).error("port 1 occupé");
        Report::new(&rec, false)
            .stderr_only()
            .error("port 1 occupé");
        assert_eq!(rec.messages(), Vec::<String>::new());
    }
}
