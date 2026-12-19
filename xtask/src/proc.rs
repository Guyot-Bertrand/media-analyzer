//! Processus enfants à durée limitée, chacun dans son propre groupe de processus.
//!
//! `cargo xtask measure` lance des étapes longues (construction, banc de la fenêtre sous Xvfb ou
//! sur l'écran réel). Chacune part dans son propre groupe (`process_group(0)`) : à l'expiration de
//! son délai, ou sur SIGINT/SIGTERM de xtask ([`install_stop_handler`]), le groupe entier reçoit
//! SIGTERM, puis SIGKILL après [`GRACE`] ; les restes du groupe sont arrêtés aussi quand son chef
//! a fini. Le délai est tenu ici, en Rust : GNU `timeout` se met dans son propre groupe et un
//! signal à xtask ne l'atteindrait pas. Signaux envoyés par `kill` (pas de dépendance à libc).

use std::os::unix::process::CommandExt as _;
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Délai entre SIGTERM et SIGKILL : de quoi laisser `wdio` arrêter `tauri-driver` et
/// l'application (gestionnaires de sortie de `app/tests/tauri/wdio.conf.ts`).
pub const GRACE: Duration = Duration::from_secs(15);
/// Intervalle de surveillance d'un enfant.
const POLL: Duration = Duration::from_millis(100);

/// Groupe en cours et demande d'arrêt reçue.
struct State {
    group: Option<u32>,
    stopped: bool,
}

static STATE: Mutex<State> = Mutex::new(State {
    group: None,
    stopped: false,
});

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// SIGINT et SIGTERM de xtask : [`request_stop`].
pub fn install_stop_handler() -> anyhow::Result<()> {
    ctrlc::set_handler(request_stop)?;
    Ok(())
}

/// Demande d'arrêt : SIGTERM au groupe en cours, que [`run_limited`] achève (SIGKILL après
/// [`GRACE`]) avant de rendre une erreur ; sans groupe en cours, xtask sort aussitôt (130).
pub fn request_stop() {
    let mut s = state();
    s.stopped = true;
    match s.group {
        Some(g) => {
            signal_group(g, "TERM");
        }
        None => std::process::exit(130),
    }
}

/// Envoie `sig` au groupe `group` ; vrai si le groupe existe.
fn signal_group(group: u32, sig: &str) -> bool {
    // `kill -- -0` viserait le groupe de xtask, `kill -- -1` tous les processus de l'utilisateur :
    // jamais (un groupe lancé ici a toujours l'identifiant de son chef, supérieur à 1).
    if group <= 1 {
        return false;
    }
    Command::new("kill")
        .args([format!("-{sig}"), "--".to_owned(), format!("-{group}")])
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Vrai tant qu'un processus du groupe `group` existe.
pub fn group_alive(group: u32) -> bool {
    signal_group(group, "0")
}

/// SIGTERM au groupe, SIGKILL s'il survit à `grace` ; le chef (`child`) est récolté au passage
/// (un zombie compterait encore dans le groupe).
fn stop_group(group: u32, child: &mut Child, grace: Duration) {
    signal_group(group, "TERM");
    let deadline = Instant::now() + grace;
    while Instant::now() < deadline {
        let _ = child.try_wait();
        if !group_alive(group) {
            return;
        }
        std::thread::sleep(POLL);
    }
    signal_group(group, "KILL");
    let _ = child.wait();
}

/// Fin d'un enfant à durée limitée : son statut, ou `None` si son délai a expiré.
type Ended = Option<ExitStatus>;

/// Lance `cmd` dans son propre groupe et attend sa fin au plus `limit`. Expiration : groupe
/// arrêté, `Ok(None)`. Demande d'arrêt : groupe arrêté, erreur. Dans tous les cas, plus aucun
/// processus du groupe ne reste quand la fonction rend la main.
/// `on_spawn` reçoit l'enfant juste après son lancement (prise des tubes).
fn run_group(
    name: &str,
    cmd: &mut Command,
    limit: Duration,
    on_spawn: impl FnOnce(&mut Child),
) -> anyhow::Result<Ended> {
    cmd.process_group(0);
    let mut s = state();
    anyhow::ensure!(!s.stopped, "{name} : arrêt demandé, non lancé");
    let mut child = cmd
        .spawn()
        .map_err(|e| anyhow::anyhow!("{name} : lancement impossible : {e}"))?;
    let group = child.id();
    // Inscription sous le verrou : un signal reçu entre le lancement et l'inscription attend.
    s.group = Some(group);
    drop(s);
    on_spawn(&mut child);
    let deadline = Instant::now() + limit;
    let ended = loop {
        if let Some(st) = child.try_wait()? {
            break Some(st);
        }
        if state().stopped || Instant::now() >= deadline {
            break None;
        }
        std::thread::sleep(POLL);
    };
    if ended.is_none() || group_alive(group) {
        stop_group(group, &mut child, GRACE);
    }
    let stopped = {
        let mut s = state();
        s.group = None;
        s.stopped
    };
    anyhow::ensure!(
        !stopped,
        "{name} : arrêt demandé, groupe de processus arrêté"
    );
    if ended.is_none() {
        eprintln!("{name} : délai de {} s dépassé, arrêté", limit.as_secs());
    }
    Ok(ended)
}

/// [`run_group`] avec sortie et erreurs héritées : vrai si l'étape a réussi dans son délai.
pub fn run_limited(name: &str, cmd: &mut Command, limit: Duration) -> anyhow::Result<bool> {
    let ended = run_group(name, cmd, limit, |_| {})?;
    Ok(ended.is_some_and(|s| s.success()))
}

/// [`run_group`] avec sortie et erreurs capturées (commandes courtes : `git`, `lspci`). Délai
/// dépassé : erreur.
pub fn output_limited(name: &str, cmd: &mut Command, limit: Duration) -> anyhow::Result<Output> {
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    // Tubes lus pendant l'attente : un tube plein bloquerait l'enfant.
    let mut readers = Vec::new();
    let ended = run_group(name, cmd, limit, |child| {
        let out = child.stdout.take().map(drain);
        let err = child.stderr.take().map(drain);
        readers.extend([out, err]);
    })?;
    let mut texts = readers
        .into_iter()
        .map(|h| h.and_then(|h| h.join().ok()).unwrap_or_default());
    let (stdout, stderr) = (
        texts.next().unwrap_or_default(),
        texts.next().unwrap_or_default(),
    );
    let Some(status) = ended else {
        anyhow::bail!("{name} : délai de {} s dépassé", limit.as_secs());
    };
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

/// Lit `pipe` jusqu'au bout dans un fil à part.
fn drain(mut pipe: impl std::io::Read + Send + 'static) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut v = Vec::new();
        let _ = pipe.read_to_end(&mut v);
        v
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Durée de vie maximale de tout ce que lancent ces tests : chaque `sleep` est borné.
    const LIFE_S: u32 = 60;

    /// Processus d'un groupe encore vivants (`pgrep -g`).
    fn members(group: u32) -> String {
        let o = Command::new("pgrep")
            .args(["-g", &group.to_string(), "-a"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&o.stdout).into_owned()
    }

    /// Dossier d'un test et groupe qu'il a lancé : à la sortie, même sur un échec, le groupe reçoit
    /// SIGKILL et le dossier est retiré.
    struct Trial {
        dir: std::path::PathBuf,
    }

    impl Trial {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("ma-proc-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Trial { dir }
        }

        fn pid_file(&self) -> std::path::PathBuf {
            self.dir.join("g")
        }

        /// Groupe écrit par le chef ; `None` s'il n'a rien écrit.
        fn group(&self) -> Option<u32> {
            std::fs::read_to_string(self.pid_file())
                .ok()?
                .trim()
                .parse()
                .ok()
        }

        /// Deux processus en tout : un chef (`sh`, qui dort `chief_s`) et un enfant qui ignore
        /// SIGTERM et dort `LIFE_S` au plus (comme `npm` → `wdio` → Xvfb). Le chef écrit son
        /// groupe dans le dossier du test.
        fn tree(&self, chief_s: u32) -> Command {
            let mut c = Command::new("sh");
            c.arg("-c").arg(format!(
                "echo $$ > '{}'; (trap '' TERM; sleep {LIFE_S}) & sleep {chief_s}",
                self.pid_file().display()
            ));
            c
        }
    }

    impl Drop for Trial {
        fn drop(&mut self) {
            if let Some(g) = self.group() {
                signal_group(g, "KILL");
            }
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn deadline_stops_the_whole_group() {
        let t = Trial::new("deadline");
        let t0 = Instant::now();
        let ok = run_limited("essai", &mut t.tree(LIFE_S), Duration::from_secs(1)).unwrap();
        assert!(!ok);
        let g = t.group().unwrap();
        // Enfant qui ignore SIGTERM : achevé par SIGKILL après le délai de grâce.
        assert_eq!(members(g), "", "groupe {g} encore vivant");
        assert!(t0.elapsed() < Duration::from_secs(1) + GRACE + Duration::from_secs(5));
    }

    #[test]
    fn leftovers_of_a_finished_chief_are_stopped() {
        let t = Trial::new("left");
        let ok = run_limited("essai", &mut t.tree(0), Duration::from_secs(LIFE_S.into())).unwrap();
        assert!(ok);
        assert_eq!(members(t.group().unwrap()), "");
    }

    #[test]
    fn stop_request_stops_the_group_and_fails() {
        let t = Trial::new("stop");
        // Demande d'arrêt dès que le groupe est inscrit, attente bornée à 30 s.
        let stopper = std::thread::spawn(|| {
            let deadline = Instant::now() + Duration::from_secs(30);
            while state().group.is_none() && Instant::now() < deadline {
                std::thread::sleep(POLL);
            }
            std::thread::sleep(Duration::from_millis(300));
            if state().group.is_some() {
                request_stop();
            }
        });
        let err = run_limited(
            "essai",
            &mut t.tree(LIFE_S),
            Duration::from_secs(LIFE_S.into()),
        )
        .unwrap_err();
        stopper.join().unwrap();
        assert!(err.to_string().contains("arrêt demandé"), "{err}");
        assert_eq!(members(t.group().unwrap()), "");
        // Après une demande d'arrêt, plus rien ne se lance.
        assert!(run_limited("après", &mut Command::new("true"), Duration::from_secs(5)).is_err());
    }

    #[test]
    fn never_signals_its_own_group_or_every_process() {
        assert!(!signal_group(0, "0"));
        assert!(!signal_group(1, "0"));
    }

    #[test]
    fn output_is_captured_within_its_limit() {
        let o = output_limited(
            "echo",
            Command::new("sh").args(["-c", "echo dehors; echo erreur >&2"]),
            Duration::from_secs(10),
        )
        .unwrap();
        assert!(o.status.success());
        assert_eq!(
            (o.stdout.as_slice(), o.stderr.as_slice()),
            (&b"dehors\n"[..], &b"erreur\n"[..])
        );
        let err = output_limited(
            "lent",
            Command::new("sleep").arg(LIFE_S.to_string()),
            Duration::from_millis(300),
        )
        .unwrap_err();
        assert!(err.to_string().contains("délai"), "{err}");
    }
}
