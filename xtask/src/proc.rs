//! Processus enfants à durée limitée, chacun dans son propre groupe de processus.
//!
//! `cargo xtask measure` lance des étapes longues (construction, banc de la fenêtre sous Xvfb ou
//! sur l'écran réel). Chacune part dans son propre groupe (`process_group(0)`) : à l'expiration de
//! son délai, ou sur SIGINT/SIGTERM de xtask ([`install_stop_handler`]), le groupe entier reçoit
//! SIGTERM, puis SIGKILL après [`GRACE`] ; les restes du groupe sont arrêtés aussi quand son chef
//! a fini. Le délai est tenu ici, en Rust : GNU `timeout` se met dans son propre groupe et un
//! signal à xtask ne l'atteindrait pas.
//!
//! Signaux par `killpg(2)`, sans lancer de processus : ils partent même quand la limite de
//! processus de l'utilisateur est atteinte. Le chef n'est récolté qu'une fois le groupe vide (fin
//! vue par `waitid(WNOWAIT)`) : tant qu'il est zombie, l'identifiant du groupe ne peut pas être
//! réutilisé par un autre, et aucun signal ne vise un groupe étranger. Un groupe est vide quand
//! aucun processus vivant (hors zombie) de `/proc` n'en fait partie.

use nix::errno::Errno;
use nix::sys::signal::{Signal, killpg};
use nix::sys::wait::{Id, WaitPidFlag, waitid};
use nix::unistd::Pid;
use std::os::unix::process::CommandExt as _;
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Délai entre SIGTERM et SIGKILL : de quoi laisser `wdio` arrêter `tauri-driver` et
/// l'application (gestionnaires de sortie de `app/tests/tauri/wdio.conf.ts`).
pub const GRACE: Duration = Duration::from_secs(15);
/// Attente de la disparition du groupe après SIGKILL.
const KILL_WAIT: Duration = Duration::from_secs(5);
/// Attente des fils de lecture des tubes, une fois le groupe arrêté.
const READ_WAIT: Duration = Duration::from_secs(5);
/// Intervalle de surveillance d'un enfant.
const POLL: Duration = Duration::from_millis(100);

/// Groupe en cours, demande d'arrêt reçue, et étapes à défaire en cours ([`hold_exit`]).
struct State {
    group: Option<u32>,
    stopped: bool,
    holds: usize,
}

static STATE: Mutex<State> = Mutex::new(State {
    group: None,
    stopped: false,
    holds: 0,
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
/// [`GRACE`]) avant de rendre une erreur ; sans groupe en cours, xtask sort aussitôt (130). Le
/// signal part sous le verrou : le chef n'est récolté qu'après le retrait du groupe (même verrou).
pub fn request_stop() {
    let mut s = state();
    s.stopped = true;
    match (stop_action(s.group.is_some(), s.holds), s.group) {
        (StopAction::SignalGroup, Some(g)) => {
            signal_group(g, Some(Signal::SIGTERM), &killpg);
        }
        // Une étape à défaire est en cours (partage NFS monté) : la demande est gardée, les
        // lancements suivants sont refusés et l'appelant défait l'étape ([`cleanup_limited`]).
        (StopAction::Defer, _) | (StopAction::SignalGroup, None) => {}
        // Sous test, plusieurs tests partagent parfois un processus : jamais de sortie.
        (StopAction::Exit, _) if cfg!(test) => {}
        (StopAction::Exit, _) => std::process::exit(130),
    }
}

/// Suite d'une demande d'arrêt.
#[derive(Debug, PartialEq, Eq)]
enum StopAction {
    /// SIGTERM au groupe en cours.
    SignalGroup,
    /// Aucun groupe, une étape à défaire en cours : demande gardée, pas de sortie.
    Defer,
    /// Aucun groupe, rien à défaire : sortie immédiate (130).
    Exit,
}

fn stop_action(group: bool, holds: usize) -> StopAction {
    match (group, holds) {
        (true, _) => StopAction::SignalGroup,
        (false, 0) => StopAction::Exit,
        (false, _) => StopAction::Defer,
    }
}

/// Tant que la garde vit, SIGINT ou SIGTERM reçu entre deux étapes ne fait pas sortir xtask :
/// l'étape lancée ensuite est refusée (« arrêt demandé ») et l'appelant défait ce qu'il a mis en
/// place (démontage, conteneur) avant de rendre l'erreur.
#[must_use]
pub struct ExitHold(());

pub fn hold_exit() -> ExitHold {
    state().holds += 1;
    ExitHold(())
}

impl Drop for ExitHold {
    fn drop(&mut self) {
        let mut s = state();
        s.holds = s.holds.saturating_sub(1);
    }
}

/// Fin d'une étape lancée par [`status_limited`] : code de sortie, ou `None` si le délai est
/// dépassé (groupe arrêté).
pub fn status_limited(
    name: &str,
    cmd: &mut Command,
    limit: Duration,
) -> anyhow::Result<Option<std::process::ExitStatus>> {
    run_group(name, cmd, limit, |_| {})
}

/// Envoi d'un signal à un groupe (`killpg`, ou un substitut sous test).
type Sender = dyn Fn(Pid, Option<Signal>) -> nix::Result<()>;

/// Envoie `sig` (`None` : sonde) au groupe `group` ; vrai si le groupe peut encore avoir des
/// membres. `ESRCH` : groupe vide. Toute autre erreur (signal non parti) est dite et compte comme
/// « groupe vivant » : jamais un arrêt supposé fait.
fn signal_group(group: u32, sig: Option<Signal>, send: &Sender) -> bool {
    // `killpg(0)` viserait le groupe de xtask, `killpg(1)` le groupe d'init : jamais (un groupe
    // lancé ici a toujours l'identifiant de son chef, supérieur à 1).
    let Some(pid) = i32::try_from(group).ok().filter(|g| *g > 1) else {
        return false;
    };
    match send(Pid::from_raw(pid), sig) {
        Ok(()) => true,
        Err(Errno::ESRCH) => false,
        Err(e) => {
            eprintln!(
                "signal {} au groupe {group} non envoyé : {e}",
                sig.map_or("0", Signal::as_str)
            );
            true
        }
    }
}

/// Nombre de processus vivants (hors zombies) du groupe `group`, lus dans `/proc`.
pub fn live_members(group: u32) -> usize {
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return 0;
    };
    dir.filter_map(Result::ok)
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .bytes()
                .all(|b| b.is_ascii_digit())
        })
        .filter_map(|e| std::fs::read_to_string(e.path().join("stat")).ok())
        .filter(|stat| {
            // `pid (comm) état ppid pgrp …` : `comm` peut contenir des espaces et des parenthèses.
            let Some(rest) = stat.rfind(')').map(|i| &stat[i + 1..]) else {
                return false;
            };
            let mut f = rest.split_whitespace();
            let state = f.next();
            let pgrp = f.nth(1).and_then(|v| v.parse::<u32>().ok());
            pgrp == Some(group) && state != Some("Z") && state != Some("X")
        })
        .count()
}

/// SIGTERM au groupe, SIGKILL s'il a encore des membres vivants après `grace` ; vrai si le groupe
/// est vide à la fin. Le chef n'est pas récolté ici.
fn stop_group(group: u32, grace: Duration, send: &Sender) -> bool {
    signal_group(group, Some(Signal::SIGTERM), send);
    if wait_empty(group, grace) {
        return true;
    }
    signal_group(group, Some(Signal::SIGKILL), send);
    wait_empty(group, KILL_WAIT)
}

/// Attend au plus `limit` que le groupe n'ait plus de membre vivant.
fn wait_empty(group: u32, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    loop {
        if live_members(group) == 0 {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(POLL);
    }
}

/// Vrai si le chef `child` a fini, sans le récolter (`waitid(WNOWAIT)`).
fn chief_ended(child: &Child) -> anyhow::Result<bool> {
    let pid = Pid::from_raw(i32::try_from(child.id())?);
    let flags = WaitPidFlag::WEXITED | WaitPidFlag::WNOHANG | WaitPidFlag::WNOWAIT;
    match waitid(Id::Pid(pid), flags) {
        Ok(nix::sys::wait::WaitStatus::StillAlive) | Err(Errno::EINTR) => Ok(false),
        Ok(_) => Ok(true),
        Err(e) => Err(anyhow::anyhow!("waitid({pid}) : {e}")),
    }
}

/// Fin d'un enfant à durée limitée : son statut, ou `None` si son délai a expiré.
type Ended = Option<ExitStatus>;

/// Lance `cmd` dans son propre groupe, entrée vide, et attend sa fin au plus `limit`.
/// Expiration : groupe arrêté, `Ok(None)`. Demande d'arrêt : groupe arrêté, erreur. Groupe
/// impossible à vider (signaux refusés) : erreur qui le dit. `on_spawn` reçoit l'enfant juste
/// après son lancement (prise des tubes).
fn run_group(
    name: &str,
    cmd: &mut Command,
    limit: Duration,
    on_spawn: impl FnOnce(&mut Child),
) -> anyhow::Result<Ended> {
    run_group_with(name, cmd, limit, on_spawn, &killpg, false)
}

/// `cleanup` : étape de nettoyage, lancée et menée à son terme (dans son délai) même après une
/// demande d'arrêt ; son groupe n'est pas inscrit, une demande d'arrêt ne l'interrompt pas.
fn run_group_with(
    name: &str,
    cmd: &mut Command,
    limit: Duration,
    on_spawn: impl FnOnce(&mut Child),
    send: &Sender,
    cleanup: bool,
) -> anyhow::Result<Ended> {
    cmd.process_group(0).stdin(Stdio::null());
    let mut s = state();
    anyhow::ensure!(cleanup || !s.stopped, "{name} : arrêt demandé, non lancé");
    let mut child = cmd
        .spawn()
        .map_err(|e| anyhow::anyhow!("{name} : lancement impossible : {e}"))?;
    let group = child.id();
    // Inscription sous le verrou : un signal reçu entre le lancement et l'inscription attend.
    if !cleanup {
        s.group = Some(group);
    }
    drop(s);
    on_spawn(&mut child);
    let deadline = Instant::now() + limit;
    let finished = loop {
        if chief_ended(&child)? {
            break true;
        }
        if (!cleanup && state().stopped) || Instant::now() >= deadline {
            break false;
        }
        std::thread::sleep(POLL);
    };
    // Groupe vidé avant la récolte du chef : son identifiant reste réservé jusque-là.
    let emptied = (finished && live_members(group) == 0) || stop_group(group, GRACE, send);
    let stopped = {
        let mut s = state();
        if !cleanup {
            s.group = None;
        }
        s.stopped && !cleanup
    };
    // Groupe resté plein : le chef n'est récolté que s'il a fini (jamais d'attente sans fin).
    let status = if emptied || chief_ended(&child)? {
        Some(child.wait()?)
    } else {
        None
    };
    anyhow::ensure!(
        emptied,
        "{name} : groupe de processus {group} impossible à arrêter (signaux refusés) : \
         processus restants à arrêter à la main"
    );
    anyhow::ensure!(
        !stopped,
        "{name} : arrêt demandé, groupe de processus arrêté"
    );
    if !finished {
        eprintln!("{name} : délai de {} s dépassé, arrêté", limit.as_secs());
        return Ok(None);
    }
    Ok(status)
}

/// [`run_group`] avec sortie et erreurs héritées : vrai si l'étape a réussi dans son délai.
pub fn run_limited(name: &str, cmd: &mut Command, limit: Duration) -> anyhow::Result<bool> {
    let ended = run_group(name, cmd, limit, |_| {})?;
    Ok(ended.is_some_and(|s| s.success()))
}

/// Étape de nettoyage (démontage, arrêt d'un conteneur), sortie et erreurs héritées : lancée même
/// après une demande d'arrêt, groupe arrêté à l'expiration de `limit` ; vrai si elle a réussi
/// dans son délai.
pub fn cleanup_limited(name: &str, cmd: &mut Command, limit: Duration) -> anyhow::Result<bool> {
    let ended = run_group_with(name, cmd, limit, |_| {}, &killpg, true)?;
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
    // Groupe vide : les tubes sont fermés ; attente bornée quand même.
    let mut texts = readers.into_iter().map(|r| {
        r.and_then(|rx| rx.recv_timeout(READ_WAIT).ok())
            .unwrap_or_default()
    });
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

/// Lit `pipe` jusqu'au bout dans un fil à part ; le contenu arrive par le canal rendu.
fn drain(mut pipe: impl std::io::Read + Send + 'static) -> std::sync::mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut v = Vec::new();
        let _ = pipe.read_to_end(&mut v);
        let _ = tx.send(v);
    });
    rx
}

// État global au processus (`STATE`) : ces tests demandent nextest, un processus par test
// (`cargo nextest`, comme `cargo xtask ci`). Sous `cargo test`, une demande d'arrêt d'un test
// bloquerait les lancements des autres.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_exit_defers_the_stop_without_a_group() {
        // Sans groupe : sortie immédiate, sauf pendant une étape à défaire (partage NFS monté).
        assert_eq!(stop_action(false, 0), StopAction::Exit);
        assert_eq!(stop_action(false, 1), StopAction::Defer);
        assert_eq!(stop_action(true, 0), StopAction::SignalGroup);
        assert_eq!(stop_action(true, 2), StopAction::SignalGroup);
        let hold = hold_exit();
        assert_eq!(state().holds, 1);
        drop(hold);
        assert_eq!(state().holds, 0);
    }

    /// Durée de vie maximale de tout ce que lancent ces tests : chaque `sleep` est borné.
    const LIFE_S: u32 = 60;
    /// Variable posée sur les processus d'un essai : seuls eux sont tués au nettoyage.
    const MARK: &str = "MA_PROC_TRIAL";

    /// Dossier d'un essai et groupe qu'il a lancé (trois processus au plus : chef, sous-shell,
    /// `sleep`). À la sortie, même sur un
    /// échec, ses processus encore vivants (reconnus par la marque) reçoivent SIGKILL un à un, et le
    /// dossier est retiré : jamais un signal au groupe, dont l'identifiant a pu être réutilisé.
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

        fn mark(&self) -> String {
            self.dir.to_string_lossy().into_owned()
        }

        /// Groupe écrit par le chef ; `None` s'il n'a rien écrit.
        fn group(&self) -> Option<u32> {
            std::fs::read_to_string(self.dir.join("g"))
                .ok()?
                .trim()
                .parse()
                .ok()
        }

        /// Un chef (`sh`, qui dort `chief_s`) et un enfant qui ignore SIGTERM et dort `LIFE_S` au
        /// plus (comme `npm` → `wdio` → Xvfb). Le chef écrit son groupe dans le dossier.
        fn tree(&self, chief_s: u32) -> Command {
            let mut c = Command::new("sh");
            c.arg("-c")
                .arg(format!(
                    "echo $$ > '{}/g'; (trap '' TERM; sleep {LIFE_S}) & sleep {chief_s}",
                    self.dir.display()
                ))
                .env(MARK, self.mark());
            c
        }

        /// Processus vivants de l'essai (marque dans l'environnement).
        fn alive(&self) -> Vec<i32> {
            let needle = format!("{MARK}={}", self.mark());
            std::fs::read_dir("/proc")
                .unwrap()
                .filter_map(Result::ok)
                .filter_map(|e| e.file_name().to_str()?.parse::<i32>().ok())
                .filter(|pid| {
                    let env = std::fs::read(format!("/proc/{pid}/environ")).unwrap_or_default();
                    let stat =
                        std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
                    let zombie = stat
                        .rfind(')')
                        .and_then(|i| stat[i + 1..].split_whitespace().next())
                        == Some("Z");
                    !zombie && env.split(|b| *b == 0).any(|v| v == needle.as_bytes())
                })
                .collect()
        }
    }

    impl Drop for Trial {
        fn drop(&mut self) {
            for pid in self.alive() {
                let _ = nix::sys::signal::kill(Pid::from_raw(pid), Signal::SIGKILL);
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
        // Enfant qui ignore SIGTERM : achevé par SIGKILL après le délai de grâce.
        assert_eq!(t.alive(), Vec::<i32>::new());
        assert_eq!(live_members(t.group().unwrap()), 0);
        assert!(t0.elapsed() < Duration::from_secs(1) + GRACE + KILL_WAIT + Duration::from_secs(2));
    }

    #[test]
    fn leftovers_of_a_finished_chief_are_stopped() {
        let t = Trial::new("left");
        let ok = run_limited("essai", &mut t.tree(0), Duration::from_secs(LIFE_S.into())).unwrap();
        assert!(ok);
        assert_eq!(t.alive(), Vec::<i32>::new());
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
        assert_eq!(t.alive(), Vec::<i32>::new());
        // Après une demande d'arrêt, plus rien ne se lance.
        assert!(run_limited("après", &mut Command::new("true"), Duration::from_secs(5)).is_err());
    }

    #[test]
    fn cleanup_still_runs_after_a_stop_request() {
        request_stop();
        assert!(run_limited("après", &mut Command::new("true"), Duration::from_secs(5)).is_err());
        // Le nettoyage (démontage, arrêt d'un conteneur) se lance quand même, borné.
        assert!(
            cleanup_limited(
                "nettoyage",
                &mut Command::new("true"),
                Duration::from_secs(5)
            )
            .unwrap()
        );
        assert!(
            !cleanup_limited(
                "nettoyage",
                &mut Command::new("false"),
                Duration::from_secs(5)
            )
            .unwrap()
        );
        let t = Trial::new("cleanup");
        assert!(
            !cleanup_limited("nettoyage", &mut t.tree(LIFE_S), Duration::from_millis(500)).unwrap()
        );
        assert_eq!(t.alive(), Vec::<i32>::new());
    }

    #[test]
    fn refused_signals_are_reported_not_taken_for_an_empty_group() {
        // Signaux qui ne partent pas (comme un `kill` externe sans processus disponible).
        let refuse: &Sender = &|_, _| Err(Errno::EAGAIN);
        assert!(signal_group(12_345, Some(Signal::SIGTERM), refuse));
        assert!(!signal_group(12_345, None, &|_, _| Err(Errno::ESRCH)));
        let t = Trial::new("refused");
        let err = run_group_with(
            "essai",
            &mut t.tree(LIFE_S),
            Duration::from_millis(500),
            |_| {},
            refuse,
            false,
        )
        .unwrap_err();
        assert!(err.to_string().contains("impossible à arrêter"), "{err}");
        // Le groupe est bien resté vivant (chef, sous-shell, `sleep`) : le nettoyage de l'essai
        // l'arrête.
        assert_ne!(t.alive(), Vec::<i32>::new());
    }

    #[test]
    fn never_signals_its_own_group_or_init() {
        let send: &Sender = &|_, _| panic!("aucun signal ne doit partir");
        assert!(!signal_group(0, None, send));
        assert!(!signal_group(1, None, send));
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
