//! Ouverture hors du fil appelant (spec M2b §3.4) : état « ouverture en cours » observable,
//! abandon qui rend la main sans attendre un `open(2)` bloqué (PERF.JOB.01), changement de
//! fichier qui supprime la base précédente (SET.WORK.01, spec §2).
//!
//! Bornes de temps : un appel qui ne doit pas attendre est comparé à un blocage d'au moins
//! 5 s et doit rendre la main en moins de 1 s (borne large, insensible à la charge).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use ma_core::{Alignment, AuSource, Progress};
use ma_io::{IoError, Source};
use ma_open::{
    AlignError, Current, FormatKind, FormatReader, FsResolver, Input, Location, MediaFile,
    OpenError, OpenStatus, Opener, Registry, Resolver, TsReader, VideoTrack,
};
use ma_store::{Store, StoreOptions, Workspace};
use ma_testkit::corpus_file;
use ma_tr101290::{AnalysisOptions, Launch};

/// Ce qui ne doit pas attendre rend la main en moins de 1 s.
const PROMPT: Duration = Duration::from_secs(1);
/// Durée d'un blocage simulé (bien plus longue que [`PROMPT`]).
const BLOCK: Duration = Duration::from_secs(10);
/// Attente maximale d'un état attendu.
const PATIENCE: Duration = Duration::from_secs(60);

fn workspace() -> Arc<Workspace> {
    Arc::new(Workspace::temporary().unwrap())
}

fn fs() -> Arc<dyn Resolver> {
    Arc::new(FsResolver)
}

fn opener(ws: &Arc<Workspace>, resolver: Arc<dyn Resolver>, opts: StoreOptions) -> Opener {
    Opener::new(Arc::new(Registry::mvp()), Arc::clone(ws), resolver, opts)
}

fn loc(name: &str) -> Location {
    Location::File(corpus_file(name))
}

/// Bases (`*.sqlite`) présentes dans le dossier de travail.
fn bases_in(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "sqlite"))
        .collect()
}

fn bases(ws: &Workspace) -> usize {
    bases_in(ws.dir()).len()
}

fn running_as_root() -> bool {
    std::fs::read_to_string("/proc/self/status").is_ok_and(|s| {
        s.lines()
            .any(|l| l.starts_with("Uid:") && l.split_whitespace().nth(1) == Some("0"))
    })
}

/// Attend que `cond` soit vraie (bornée à [`PATIENCE`]).
fn eventually(what: &str, mut cond: impl FnMut() -> bool) {
    let t0 = Instant::now();
    while !cond() {
        assert!(t0.elapsed() < PATIENCE, "{what} : délai dépassé");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Attend la fin de l'ouverture courante (bornée à [`PATIENCE`]).
fn settle(cur: &Current) -> OpenStatus {
    let t0 = Instant::now();
    loop {
        let s = cur.status();
        if s != OpenStatus::Opening {
            return s;
        }
        assert!(t0.elapsed() < PATIENCE, "ouverture trop longue");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Numéro `n` de la base `<instance>-<n>.sqlite` (rang de création dans l'espace).
fn store_number(path: &Path, ws: &Workspace) -> u32 {
    let name = path.file_name().unwrap().to_str().unwrap().to_owned();
    name.strip_prefix(&format!("{}-", ws.instance()))
        .and_then(|r| r.strip_suffix(".sqlite"))
        .and_then(|n| n.parse().ok())
        .unwrap_or_else(|| panic!("nom de base inattendu : {name}"))
}

// ------------------------------------------------------------------ résolveur bloqué

/// Résolveur dont `open` reste bloqué (comme un `open(2)` sur NFS pendant la période de grâce
/// d'un serveur qui redémarre) jusqu'à un signal ou au bout de [`BLOCK`], puis ouvre le fichier.
struct Blocked {
    release: Mutex<Receiver<()>>,
    returned: Mutex<Sender<()>>,
}

impl Blocked {
    /// Le résolveur, son déblocage et l'avis de son retour.
    fn new() -> (Arc<Blocked>, Sender<()>, Receiver<()>) {
        let (release, rx) = channel();
        let (tx, returned) = channel();
        let r = Arc::new(Blocked {
            release: Mutex::new(rx),
            returned: Mutex::new(tx),
        });
        (r, release, returned)
    }
}

impl Resolver for Blocked {
    fn open(&self, loc: &Location) -> Result<Source, IoError> {
        let _ = self
            .release
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .recv_timeout(BLOCK);
        let r = FsResolver.open(loc);
        let _ = self
            .returned
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(());
        r
    }
}

#[ma_trace::covers("PERF.JOB.01")]
#[test]
fn blocked_open_can_be_abandoned() {
    let ws = workspace();
    let (resolver, release, returned) = Blocked::new();
    let op = opener(&ws, resolver, StoreOptions::default());
    let task = op.start(loc("ts_ref"));
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(task.status(), OpenStatus::Opening);
    assert_eq!(
        task.wait(Duration::from_millis(50)),
        OpenStatus::Opening,
        "wait rend la main à l'échéance"
    );

    let t0 = Instant::now();
    task.abandon();
    let took = t0.elapsed();
    assert!(
        took < PROMPT,
        "abandon a attendu le fil bloqué : {took:?} (blocage de {BLOCK:?})"
    );
    assert_eq!(bases(&ws), 0);

    // Le résolveur se débloque : le fil d'ouverture constate l'abandon et ne crée aucune base.
    // Sa fin est observée : il ne tient plus l'espace de travail (seul `ws` reste).
    release.send(()).unwrap();
    returned.recv_timeout(PATIENCE).unwrap();
    drop(op);
    eventually("fin du fil d'ouverture", || Arc::strong_count(&ws) == 1);
    assert_eq!(bases(&ws), 0, "aucune base après le déblocage");
    // Aucune base n'a même été créée : la suivante porte le 1er numéro de l'espace.
    let s = ws.create_store(StoreOptions::default()).unwrap();
    assert_eq!(store_number(s.path(), &ws), 0, "{}", s.path().display());
}

// ------------------------------------------------------------------ lecteur bloqué

/// Média de test : délègue à un média TS ; `wait_first_frame` peut être bloquée ; note `close`.
struct Probe {
    inner: Box<dyn MediaFile>,
    closed: Arc<AtomicBool>,
    hold: Option<Mutex<Receiver<()>>>,
}

impl MediaFile for Probe {
    fn format(&self) -> FormatKind {
        self.inner.format()
    }
    fn videos(&self) -> Vec<VideoTrack> {
        self.inner.videos()
    }
    fn source(&self, video: u32) -> Option<Arc<dyn AuSource>> {
        self.inner.source(video)
    }
    fn progress(&self) -> Progress {
        self.inner.progress()
    }
    fn wait_first_frame(&self) -> Result<u32, OpenError> {
        if let Some(h) = &self.hold {
            let _ = h
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .recv_timeout(BLOCK);
        }
        self.inner.wait_first_frame()
    }
    fn alignment(&self, video: u32, pres_idx: u32) -> Result<Alignment, AlignError> {
        self.inner.alignment(video, pres_idx)
    }
    fn store(&self) -> &Arc<Store> {
        self.inner.store()
    }
    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.inner.close();
    }
}

/// Où le lecteur de test bloque.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stall {
    /// Dans `open` (la base est déjà créée par l'ouverture).
    Open,
    /// Dans `wait_first_frame` du média rendu.
    FirstFrame,
}

/// Lecteur TS de test, placé avant les lecteurs du MVP : bloque à l'endroit choisi jusqu'à un
/// signal (au plus [`BLOCK`]) ; avertit quand `open` est atteint et quand il rend le média.
struct Stalling {
    stall: Stall,
    /// Lecteur TS des ouvertures bloquées.
    ts: TsReader,
    entered: Mutex<Sender<()>>,
    release: Mutex<Option<Receiver<()>>>,
    opened: Mutex<Sender<()>>,
    /// Ouverture bloquée rendue en erreur.
    refused: Mutex<Sender<()>>,
    closed: Arc<AtomicBool>,
}

struct StallingHandles {
    entered: Receiver<()>,
    release: Sender<()>,
    opened: Receiver<()>,
    refused: Receiver<()>,
    closed: Arc<AtomicBool>,
}

fn stalling(stall: Stall) -> (Registry, StallingHandles) {
    stalling_with(stall, late_reader())
}

fn stalling_with(stall: Stall, ts: TsReader) -> (Registry, StallingHandles) {
    let (entered_tx, entered) = channel();
    let (release, release_rx) = channel();
    let (opened_tx, opened) = channel();
    let (refused_tx, refused) = channel();
    let closed = Arc::new(AtomicBool::new(false));
    let reader = Stalling {
        stall,
        ts,
        entered: Mutex::new(entered_tx),
        release: Mutex::new(Some(release_rx)),
        opened: Mutex::new(opened_tx),
        refused: Mutex::new(refused_tx),
        closed: Arc::clone(&closed),
    };
    let mut readers: Vec<Box<dyn FormatReader>> = vec![Box::new(reader)];
    readers.extend(Registry::mvp_readers());
    (
        Registry::with(readers),
        StallingHandles {
            entered,
            release,
            opened,
            refused,
            closed,
        },
    )
}

/// Lecteur TS des ouvertures bloquées : analyses de transport à la demande. Un lecteur qui finit
/// après l'abandon reçoit une base déjà supprimée ; avec les analyses lancées à l'ouverture,
/// `begin_run` y échoue (`Abandoned`) et aucun média tardif n'est rendu : ces tests vérifient au
/// contraire qu'un média tardif est fermé, jamais publié.
fn late_reader() -> TsReader {
    TsReader {
        analysis: AnalysisOptions {
            tr: Launch::OnDemand,
            bitrate: Launch::OnDemand,
            ..AnalysisOptions::default()
        },
        ..TsReader::default()
    }
}

impl FormatReader for Stalling {
    fn name(&self) -> &'static str {
        "test-stalling"
    }

    fn detect(&self, head: &[u8]) -> Option<FormatKind> {
        TsReader::default().detect(head)
    }

    fn open(
        &self,
        input: Input,
        kind: FormatKind,
        store: Arc<Store>,
    ) -> Result<Box<dyn MediaFile>, OpenError> {
        // Seule la 1re ouverture bloque ; les suivantes sont celles du lecteur TS.
        let Some(release) = self
            .release
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        else {
            return self.ts.open(input, kind, store);
        };
        let _ = self
            .entered
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(());
        if self.stall == Stall::Open {
            let _ = release.recv_timeout(BLOCK);
        }
        let inner = match self.ts.open(input, kind, store) {
            Ok(m) => m,
            Err(e) => {
                let _ = self
                    .refused
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .send(());
                return Err(e);
            }
        };
        let media = Probe {
            inner,
            closed: Arc::clone(&self.closed),
            hold: (self.stall == Stall::FirstFrame).then(|| Mutex::new(release)),
        };
        let _ = self
            .opened
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(());
        Ok(Box::new(media))
    }
}

#[ma_trace::covers("SET.WORK.01")]
#[test]
fn abandoning_while_blocked_deletes_the_base() {
    let ws = workspace();
    let (reg, h) = stalling(Stall::Open);
    let mut cur = Current::new(Opener::new(
        Arc::new(reg),
        Arc::clone(&ws),
        fs(),
        StoreOptions::default(),
    ));
    cur.switch(loc("ts_ref"));
    h.entered.recv_timeout(PATIENCE).unwrap();
    let blocked = bases_in(ws.dir());
    assert_eq!(
        blocked.len(),
        1,
        "la base existe pendant le blocage du lecteur"
    );
    assert_eq!(cur.status(), OpenStatus::Opening);

    let t0 = Instant::now();
    cur.switch(loc("h264_720p_closed"));
    let took = t0.elapsed();
    assert!(
        took < PROMPT,
        "switch a attendu le lecteur bloqué : {took:?}"
    );
    assert!(
        !blocked[0].exists(),
        "base de la tâche bloquée supprimée dès le retour de switch"
    );
    assert_eq!(settle(&cur), OpenStatus::Ready);
    let new = cur.file().unwrap().store().path().to_owned();
    assert_ne!(new, blocked[0]);

    // Le lecteur bloqué finit plus tard : le média qu'il rend est fermé, jamais publié.
    h.release.send(()).unwrap();
    h.opened.recv_timeout(PATIENCE).unwrap();
    eventually("média tardif fermé", || h.closed.load(Ordering::SeqCst));
    assert_eq!(bases_in(ws.dir()), vec![new.clone()]);
    assert_eq!(cur.file().unwrap().store().path(), new);
    cur.close();
    assert_eq!(bases(&ws), 0);
}

/// Lecteur TS à analyses lancées avec l'indexation (explicites : les réglages par défaut les lancent
/// à la demande depuis la Tâche 14, 09 §1) bloqué dans `open` puis abandonné : il reçoit une base
/// supprimée, `begin_run` y échoue et l'ouverture rend `Abandoned` ; aucun média n'est rendu, la
/// base est supprimée.
#[test]
fn abandoned_open_with_index_analyses_returns_no_media() {
    let ws = workspace();
    let with_index = TsReader {
        analysis: AnalysisOptions {
            tr: Launch::WithIndex,
            bitrate: Launch::WithIndex,
            ..AnalysisOptions::default()
        },
        ..TsReader::default()
    };
    let (reg, h) = stalling_with(Stall::Open, with_index);
    let op = Opener::new(
        Arc::new(reg),
        Arc::clone(&ws),
        fs(),
        StoreOptions::default(),
    );
    let task = op.start(loc("ts_ref"));
    h.entered.recv_timeout(PATIENCE).unwrap();
    assert_eq!(bases(&ws), 1);
    task.abandon();
    assert_eq!(bases(&ws), 0);
    h.release.send(()).unwrap();
    h.refused.recv_timeout(PATIENCE).unwrap();
    assert!(h.opened.try_recv().is_err(), "aucun média rendu");
    assert!(!h.closed.load(Ordering::SeqCst));
    assert_eq!(bases(&ws), 0);
}

#[test]
fn abandon_during_first_frame_wait_closes_the_file() {
    let ws = workspace();
    let (reg, h) = stalling(Stall::FirstFrame);
    let op = Opener::new(
        Arc::new(reg),
        Arc::clone(&ws),
        fs(),
        StoreOptions::default(),
    );
    let task = op.start(loc("ts_ref"));
    h.opened.recv_timeout(PATIENCE).unwrap();
    assert_eq!(task.status(), OpenStatus::Opening);
    assert_eq!(bases(&ws), 1);

    let t0 = Instant::now();
    task.abandon();
    assert!(t0.elapsed() < PROMPT);
    // La fermeture se fait sur le fil de l'ouverture, qui sort de son attente de la première
    // image après le retour d'`abandon` : on l'attend (bornée), sans relâcher l'exigence.
    eventually("abandon ferme le média ouvert", || {
        h.closed.load(Ordering::SeqCst)
    });
    eventually("base supprimée", || bases(&ws) == 0);
    // Le média fermé peut déjà avoir lâché son récepteur : l'envoi échoue alors, sans effet.
    let _ = h.release.send(());
}

#[test]
fn dropping_a_ready_task_closes_its_file() {
    let ws = workspace();
    let (reg, h) = stalling(Stall::FirstFrame);
    let op = Opener::new(
        Arc::new(reg),
        Arc::clone(&ws),
        fs(),
        StoreOptions::default(),
    );
    let task = op.start(loc("ts_ref"));
    h.release.send(()).unwrap();
    assert_eq!(task.wait(PATIENCE), OpenStatus::Ready);
    assert_eq!(bases(&ws), 1);
    drop(task);
    assert!(h.closed.load(Ordering::SeqCst), "média jamais pris : fermé");
    assert_eq!(bases(&ws), 0);
}

// ------------------------------------------------------------------ tâches et changement de fichier

#[test]
fn task_opens_in_the_background_and_hands_over_the_file() {
    let ws = workspace();
    let op = opener(&ws, fs(), StoreOptions::default());
    let task = op.start(loc("ts_ref"));
    assert!(task.error().is_none());
    let f = task.take().unwrap();
    assert!(matches!(f.format(), FormatKind::Ts { .. }));
    let pid = f.wait_first_frame().unwrap();
    assert!(!f.source(pid).unwrap().is_empty());
    assert!(f.videos().iter().any(|v| v.id == pid));
    assert!(f.progress().bytes_total > 0);
    assert!(f.alignment(pid, 0).is_ok());
    assert_eq!(bases(&ws), 1, "la base du fichier pris est gardée");
    f.close();
    assert_eq!(bases(&ws), 0);

    let e = op
        .start(Location::File(PathBuf::from("/absent/fichier.ts")))
        .take()
        .err()
        .unwrap();
    assert_eq!(e.message_id(), "open-not-found");
}

#[ma_trace::covers("SET.WORK.01")]
#[test]
fn switching_file_deletes_previous_base() {
    let ws = workspace();
    let mut cur = Current::new(opener(&ws, fs(), StoreOptions::default()));
    assert!(cur.file().is_none());
    cur.switch(loc("ts_ref"));
    assert_eq!(settle(&cur), OpenStatus::Ready);
    let p = cur.file().unwrap().store().path().to_owned();
    assert!(p.exists());
    assert_eq!(cur.status(), OpenStatus::Ready);

    cur.switch(loc("h264_720p_closed"));
    assert!(
        !p.exists(),
        "base précédente supprimée dès le retour de switch"
    );
    assert_eq!(settle(&cur), OpenStatus::Ready);
    let n = cur.file().unwrap().store().path().to_owned();
    assert!(n.exists());
    assert_eq!(bases_in(ws.dir()), vec![n]);
    assert!(cur.error().is_none());
}

/// Review Focus 3 : écrivain en retard (MPTS dense, disque lent).
#[test]
fn switch_while_writer_is_backlogged_does_not_block() {
    let ws = workspace();
    let opts = StoreOptions {
        commit_delay: Duration::from_secs(5),
        ..StoreOptions::default()
    };
    let mut cur = Current::new(opener(&ws, fs(), opts));
    cur.switch(loc("ts_tracks"));
    assert_eq!(settle(&cur), OpenStatus::Ready);
    let old = cur.file().unwrap().store().path().to_owned();

    let t0 = Instant::now();
    cur.switch(loc("ts_ref"));
    let took = t0.elapsed();
    assert!(took < PROMPT, "switch a attendu l'écrivain : {took:?}");
    assert!(!old.exists(), "ancienne base supprimée");
    assert_eq!(settle(&cur), OpenStatus::Ready);

    let t0 = Instant::now();
    drop(cur);
    assert!(t0.elapsed() < PROMPT, "Drop a attendu l'écrivain");
}

#[test]
fn close_leaves_the_workspace_empty() {
    let dir = tempfile::tempdir().unwrap();
    // 0700 : avec un umask 002, `tempdir()` donne 0775, refusé si le groupe n'est pas privé.
    std::fs::set_permissions(
        dir.path(),
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )
    .unwrap();
    let (ws, _) = Workspace::open(dir.path()).unwrap();
    let ws = Arc::new(ws);
    let mut cur = Current::new(opener(&ws, fs(), StoreOptions::default()));
    cur.switch(loc("ts_ref"));
    assert_eq!(settle(&cur), OpenStatus::Ready);
    cur.close();
    assert_eq!(cur.status(), OpenStatus::Abandoned, "plus rien d'ouvert");
    assert!(cur.file().is_none());
    assert_eq!(bases(&ws), 0);
    cur.close(); // idempotent
    drop(cur);
    drop(ws);
    // Le dernier `Arc<Workspace>` part avec les fils (indexation annulée) : le verrou aussi.
    eventually("dossier de travail vidé", || {
        std::fs::read_dir(dir.path()).unwrap().next().is_none()
    });
}

#[ma_trace::covers("STRUCT.OPEN.04")]
#[test]
fn application_usable_after_failed_open() {
    let ws = workspace();
    let dir = tempfile::tempdir().unwrap();
    let text = dir.path().join("notes.ts");
    std::fs::write(&text, "Un fichier texte, ni TS ni ES.\n".repeat(500)).unwrap();

    let mut cur = Current::new(opener(&ws, fs(), StoreOptions::default()));
    cur.switch(Location::File(text));
    assert_eq!(settle(&cur), OpenStatus::Failed);
    assert_eq!(cur.error().unwrap().message_id(), "open-unrecognized");
    assert!(cur.file().is_none());
    assert_eq!(cur.status(), OpenStatus::Failed, "l'erreur reste lisible");
    assert_eq!(bases(&ws), 0);

    cur.switch(loc("ts_ref"));
    assert_eq!(settle(&cur), OpenStatus::Ready);
    assert!(cur.error().is_none());
    assert!(cur.file().is_some());
}

/// Review Focus 1 : dossier de travail non inscriptible (home en lecture seule, quota).
#[test]
fn unwritable_workspace_fails_open_cleanly() {
    use std::os::unix::fs::PermissionsExt;
    if running_as_root() {
        eprintln!("exécuté en root : cas accès refusé non vérifiable");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    // 0700 : avec un umask 002, `tempdir()` donne 0775, refusé si le groupe n'est pas privé.
    std::fs::set_permissions(
        dir.path(),
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )
    .unwrap();
    let (ws, _) = Workspace::open(dir.path()).unwrap();
    let ws = Arc::new(ws);
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o555)).unwrap();

    let mut cur = Current::new(opener(&ws, fs(), StoreOptions::default()));
    cur.switch(loc("ts_ref"));
    let status = settle(&cur);
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(status, OpenStatus::Failed);
    let e = cur.error().unwrap();
    assert!(matches!(e, OpenError::Workspace(_)), "{e:?}");
    assert_eq!(e.message_id(), "open-workspace");
    assert_eq!(bases(&ws), 0);

    // Le dossier redevient inscriptible : un autre fichier s'ouvre.
    cur.switch(loc("h264_720p_closed"));
    assert_eq!(settle(&cur), OpenStatus::Ready);
    cur.close();
    assert_eq!(bases(&ws), 0);
}

/// Lecteur qui panique : la tâche ne reste pas « en cours » pour toujours, et l'échec n'est pas
/// présenté comme un abandon (personne n'a abandonné).
struct Panicking;

impl FormatReader for Panicking {
    fn name(&self) -> &'static str {
        "test-panicking"
    }

    fn detect(&self, head: &[u8]) -> Option<FormatKind> {
        TsReader::default().detect(head)
    }

    fn open(
        &self,
        _: Input,
        _: FormatKind,
        _: Arc<Store>,
    ) -> Result<Box<dyn MediaFile>, OpenError> {
        panic!("lecteur de test : panique volontaire");
    }
}

#[test]
fn panicking_reader_does_not_leave_the_task_opening() {
    let ws = workspace();
    let op = Opener::new(
        Arc::new(Registry::with(vec![Box::new(Panicking)])),
        Arc::clone(&ws),
        fs(),
        StoreOptions::default(),
    );
    let task = op.start(loc("ts_ref"));
    assert_eq!(task.wait(PATIENCE), OpenStatus::Failed);
    let e = task.take().err();
    assert!(
        matches!(
            e,
            Some(OpenError::Io(IoError::InvalidData("ma-open-panic")))
        ),
        "{e:?}"
    );
    assert_eq!(bases(&ws), 0, "base de l'ouverture interrompue supprimée");
}
