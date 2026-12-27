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

/// Groupes en cours (un seul, sauf pour `ui serve` : pont et Vite, et pour `fuzz --jobs`), demande d'arrêt reçue, et
/// étapes à défaire en cours ([`hold_exit`]).
struct State {
    groups: Vec<u32>,
    stopped: bool,
    holds: usize,
}

static STATE: Mutex<State> = Mutex::new(State {
    groups: Vec::new(),
    stopped: false,
    holds: 0,
});

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// SIGINT et SIGTERM de xtask : [`request_stop`].
/// Idempotent : posé une fois par `main` pour toute commande, les autres appels sont sans effet
/// (`ctrlc` refuse un second gestionnaire).
pub fn install_stop_handler() -> anyhow::Result<()> {
    static INSTALLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !INSTALLED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        ctrlc::set_handler(request_stop)?;
    }
    Ok(())
}

/// Demande d'arrêt : SIGTERM au groupe en cours, que [`run_limited`] achève (SIGKILL après
/// [`GRACE`]) avant de rendre une erreur ; sans groupe en cours, xtask sort aussitôt (130). Le
/// signal part sous le verrou : le chef n'est récolté qu'après le retrait du groupe (même verrou).
pub fn request_stop() {
    let mut s = state();
    s.stopped = true;
    match stop_action(!s.groups.is_empty(), s.holds) {
        StopAction::SignalGroup => {
            for g in &s.groups {
                signal_group(*g, Some(Signal::SIGTERM), &killpg);
            }
        }
        // Une étape à défaire est en cours (partage NFS monté) : la demande est gardée, les
        // lancements suivants sont refusés et l'appelant défait l'étape ([`cleanup_limited`]).
        StopAction::Defer => {}
        // Sous test, plusieurs tests partagent parfois un processus : jamais de sortie.
        StopAction::Exit if cfg!(test) => {}
        StopAction::Exit => std::process::exit(130),
    }
}

/// Vrai après une demande d'arrêt : plus rien ne doit être préparé.
pub fn stop_requested() -> bool {
    state().stopped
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

/// Retire `group` des groupes en cours.
fn forget_group(group: u32) {
    state().groups.retain(|g| *g != group);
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

/// Nombre de processus vivants (hors zombies) du groupe `group`, lus dans `/proc`. `/proc`
/// illisible : erreur, jamais « groupe vide ».
pub fn live_members(group: u32) -> std::io::Result<usize> {
    live_members_in(std::path::Path::new("/proc"), group)
}

/// [`live_members`] sur la racine `root` (un faux `/proc` sous test).
fn live_members_in(root: &std::path::Path, group: u32) -> std::io::Result<usize> {
    let dir = std::fs::read_dir(root)?;
    Ok(dir
        .filter_map(Result::ok)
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
        .count())
}

/// Dénombrement des membres vivants d'un groupe ([`live_members`], ou un substitut sous test).
type Members = dyn Fn(u32) -> std::io::Result<usize>;

/// Fin du chef ([`chief_ended`], ou un substitut sous test).
type ChiefEnd = dyn Fn(&Child) -> anyhow::Result<bool>;

/// SIGTERM au groupe, SIGKILL s'il a encore des membres vivants après `grace` ; vrai si le groupe
/// est vide à la fin. Le chef n'est pas récolté ici. `/proc` illisible : erreur.
fn stop_group(
    group: u32,
    grace: Duration,
    send: &Sender,
    members: &Members,
) -> anyhow::Result<bool> {
    signal_group(group, Some(Signal::SIGTERM), send);
    match wait_empty(group, grace, members) {
        Ok(true) => return Ok(true),
        Ok(false) => {}
        // `/proc` illisible : l'arrêt ne peut pas être constaté ; SIGKILL part quand même, et
        // l'erreur dit que des processus peuvent rester.
        Err(e) => {
            signal_group(group, Some(Signal::SIGKILL), send);
            return Err(anyhow::anyhow!(
                "{e} (processus du groupe {group} à vérifier)"
            ));
        }
    }
    signal_group(group, Some(Signal::SIGKILL), send);
    wait_empty(group, KILL_WAIT, members)
}

/// Attend au plus `limit` que le groupe n'ait plus de membre vivant ; `/proc` illisible : erreur.
fn wait_empty(group: u32, limit: Duration, members: &Members) -> anyhow::Result<bool> {
    let deadline = Instant::now() + limit;
    loop {
        if members(group).map_err(|e| anyhow::anyhow!("lecture de /proc impossible : {e}"))? == 0 {
            return Ok(true);
        }
        if Instant::now() >= deadline {
            return Ok(false);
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
pub type Ended = Option<ExitStatus>;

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
    run_group_with(name, cmd, limit, on_spawn, false, &REAL)
}

/// Service de longue durée (`ui serve` : pont, Vite) : comme [`run_group`], sans durée utile
/// (une semaine) ; `cancel` levé par l'appelant arrête le groupe sans erreur (`None`). Une demande
/// d'arrêt de xtask l'arrête comme les autres (erreur).
pub fn serve_group(
    name: &str,
    cmd: &mut Command,
    cancel: &std::sync::atomic::AtomicBool,
    on_spawn: impl FnOnce(&mut Child),
) -> anyhow::Result<Ended> {
    const WEEK: Duration = Duration::from_hours(7 * 24);
    let env = Env {
        cancel: Some(cancel),
        ..REAL
    };
    run_group_with(name, cmd, WEEK, on_spawn, false, &env)
}

/// Ce que `run_group_with` appelle hors de lui-même, remplaçable sous test : envoi des signaux,
/// attente du chef, lecture de `/proc`. `cancel` : arrêt demandé par l'appelant seul (sans
/// erreur : [`Ended`] vaut `None`).
struct Env<'a> {
    send: &'a Sender,
    ended: &'a ChiefEnd,
    members: &'a Members,
    cancel: Option<&'a std::sync::atomic::AtomicBool>,
}

const REAL: Env<'static> = Env {
    send: &killpg,
    ended: &chief_ended,
    members: &live_members,
    cancel: None,
};

/// `cleanup` : étape de nettoyage, lancée et menée à son terme (dans son délai) même après une
/// demande d'arrêt ; son groupe n'est pas inscrit, une demande d'arrêt ne l'interrompt pas.
/// `ended` et `members` : attente du chef et lecture de `/proc` (substituts sous test). Une erreur
/// de l'un ou de l'autre arrête quand même le groupe avant d'être rendue.
fn run_group_with(
    name: &str,
    cmd: &mut Command,
    limit: Duration,
    on_spawn: impl FnOnce(&mut Child),
    cleanup: bool,
    env: &Env,
) -> anyhow::Result<Ended> {
    let Env {
        send,
        ended,
        members,
        cancel,
    } = *env;
    cmd.process_group(0).stdin(Stdio::null());
    let mut s = state();
    anyhow::ensure!(cleanup || !s.stopped, "{name} : arrêt demandé, non lancé");
    let mut child = cmd
        .spawn()
        .map_err(|e| anyhow::anyhow!("{name} : lancement impossible : {e}"))?;
    let group = child.id();
    // Inscription sous le verrou : un signal reçu entre le lancement et l'inscription attend.
    if !cleanup {
        s.groups.push(group);
    }
    drop(s);
    on_spawn(&mut child);
    let deadline = Instant::now() + limit;
    let finished = loop {
        match ended(&child) {
            Ok(true) => break true,
            Ok(false) => {}
            Err(e) => {
                // Attente en échec : le groupe ne reste pas en vie, l'erreur est rendue.
                let _ = stop_group(group, GRACE, send, members);
                if !cleanup {
                    forget_group(group);
                }
                if matches!(ended(&child), Ok(true)) {
                    let _ = child.wait();
                }
                return Err(e);
            }
        }
        let cancelled = cancel.is_some_and(|c| c.load(std::sync::atomic::Ordering::SeqCst));
        if (!cleanup && state().stopped) || cancelled || Instant::now() >= deadline {
            break false;
        }
        std::thread::sleep(POLL);
    };
    // Groupe vidé avant la récolte du chef : son identifiant reste réservé jusque-là. Lecture de
    // `/proc` en échec : groupe arrêté par signaux au mieux, erreur rendue.
    let emptied = match if finished {
        members(group).map(|n| n == 0)
    } else {
        Ok(false)
    } {
        Ok(true) => Ok(true),
        Ok(false) => stop_group(group, GRACE, send, members),
        Err(e) => {
            let _ = stop_group(group, GRACE, send, members);
            Err(anyhow::anyhow!("lecture de /proc impossible : {e}"))
        }
    };
    let emptied = match emptied {
        Ok(v) => v,
        Err(e) => {
            if !cleanup {
                forget_group(group);
            }
            if matches!(ended(&child), Ok(true)) {
                let _ = child.wait();
            }
            return Err(anyhow::anyhow!("{name} : {e}"));
        }
    };
    let stopped = {
        let mut s = state();
        if !cleanup {
            s.groups.retain(|g| *g != group);
        }
        s.stopped && !cleanup
    };
    // Groupe resté plein : le chef n'est récolté que s'il a fini (jamais d'attente sans fin).
    let status = if emptied || ended(&child)? {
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
    if !finished && cancel.is_some_and(|c| c.load(std::sync::atomic::Ordering::SeqCst)) {
        return Ok(None);
    }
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
    let ended = run_group_with(name, cmd, limit, |_| {}, true, &REAL)?;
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
    let mut texts = readers.into_iter().map(|r| match r {
        Some(rx) => rx
            .recv_timeout(READ_WAIT)
            .map_err(|_| anyhow::anyhow!("{name} : sortie non lue en {READ_WAIT:?}")),
        None => Ok(Vec::new()),
    });
    let stdout = texts.next().unwrap_or_else(|| Ok(Vec::new()))?;
    let stderr = texts.next().unwrap_or_else(|| Ok(Vec::new()))?;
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
        assert_eq!(live_members(t.group().unwrap()).unwrap(), 0);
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
            while state().groups.is_empty() && Instant::now() < deadline {
                std::thread::sleep(POLL);
            }
            std::thread::sleep(Duration::from_millis(300));
            if !state().groups.is_empty() {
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
            false,
            &Env {
                send: refuse,
                ..REAL
            },
        )
        .unwrap_err();
        assert!(err.to_string().contains("impossible à arrêter"), "{err}");
        // Le groupe est bien resté vivant (chef, sous-shell, `sleep`) : le nettoyage de l'essai
        // l'arrête.
        assert_ne!(t.alive(), Vec::<i32>::new());
    }

    #[test]
    fn expired_pipe_read_is_an_error() {
        let t = Trial::new("pipe");
        // Le chef sort 0 ; un petit-enfant détaché (autre groupe) garde le tube de sortie ouvert.
        let mut cmd = Command::new("sh");
        cmd.args(["-c", &format!("setsid sleep {LIFE_S} >&1 & exit 0")])
            .env(MARK, t.mark());
        let err = output_limited("détaché", &mut cmd, Duration::from_secs(10)).unwrap_err();
        assert!(err.to_string().contains("détaché"), "{err}");
        assert!(err.to_string().contains("non lue"), "{err}");
    }

    #[test]
    fn chief_wait_error_still_stops_the_group() {
        let t = Trial::new("chiefwait");
        let broken: &ChiefEnd = &|_| Err(anyhow::anyhow!("attente cassée"));
        let err = run_group_with(
            "essai",
            &mut t.tree(LIFE_S),
            Duration::from_secs(LIFE_S.into()),
            |_| {},
            false,
            &Env {
                ended: broken,
                ..REAL
            },
        )
        .unwrap_err();
        assert!(err.to_string().contains("attente cassée"), "{err}");
        assert_eq!(t.alive(), Vec::<i32>::new());
        assert_eq!(state().groups, Vec::<u32>::new());
    }

    #[test]
    fn unreadable_proc_is_not_an_empty_group() {
        assert!(live_members_in(std::path::Path::new("/nonexistent"), 12_345).is_err());
        let unreadable: &Members = &|_| Err(std::io::Error::other("illisible"));
        assert!(wait_empty(12_345, Duration::from_millis(200), unreadable).is_err());
        let t = Trial::new("noproc");
        let err = run_group_with(
            "essai",
            &mut t.tree(0),
            Duration::from_secs(LIFE_S.into()),
            |_| {},
            false,
            &Env {
                members: unreadable,
                ..REAL
            },
        )
        .unwrap_err();
        assert!(err.to_string().contains("illisible"), "{err}");
    }

    #[test]
    fn cancelled_service_group_is_stopped_without_error() {
        let t = Trial::new("serve");
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let ended = std::thread::scope(|sc| {
            sc.spawn(|| {
                std::thread::sleep(Duration::from_millis(500));
                cancel.store(true, std::sync::atomic::Ordering::SeqCst);
            });
            serve_group("service", &mut t.tree(LIFE_S), &cancel, |_| {})
        })
        .unwrap();
        assert!(ended.is_none());
        assert_eq!(t.alive(), Vec::<i32>::new());
        assert_eq!(state().groups, Vec::<u32>::new());
    }

    #[test]
    fn sigint_during_a_group_step_stops_the_group() {
        // Gestionnaire posé comme le fait `main` ; vrai SIGINT à ce processus (un par test sous
        // nextest). Tout ce que lance l'essai est borné (`LIFE_S`) et tué par `Trial` en sortie.
        install_stop_handler().unwrap();
        install_stop_handler().unwrap();
        let t = Trial::new("sigint");
        let sender = std::thread::spawn(|| {
            let deadline = Instant::now() + Duration::from_secs(30);
            while state().groups.is_empty() && Instant::now() < deadline {
                std::thread::sleep(POLL);
            }
            std::thread::sleep(Duration::from_millis(300));
            let _ = nix::sys::signal::kill(Pid::this(), Signal::SIGINT);
        });
        let err = run_limited(
            "essai",
            &mut t.tree(LIFE_S),
            Duration::from_secs(LIFE_S.into()),
        )
        .unwrap_err();
        sender.join().unwrap();
        assert!(err.to_string().contains("arrêt demandé"), "{err}");
        assert_eq!(t.alive(), Vec::<i32>::new());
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
