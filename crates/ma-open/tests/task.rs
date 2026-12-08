//! Ouverture hors du fil appelant (spec M2b §3.4) : état « ouverture en cours » observable,
//! fichier pris sans attendre (`OpenTask::take_ready`), abandon qui rend la main sans attendre
//! un `open(2)` bloqué (PERF.JOB.01) et supprime la base (SET.WORK.01, spec §2) ; fichier ouvert
//! (transport, syntaxe, fermeture, arrêt de l'indexation, format forcé, informations d'image).
//!
//! Bornes de temps : un appel qui ne doit pas attendre est comparé à un blocage d'au moins
//! 2 s et doit rendre la main en moins de 1 s (borne large, insensible à la charge) ;
//! `take_ready` en moins de 10 ms (groupe `serial-timing`).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use ma_core::{Alignment, AuSource, Codec, Progress};
use ma_io::{IoError, ReadAt, Source};
use ma_open::{
    AlignError, ES_TRACK, ForcedFormat, FormatKind, FormatReader, FrameInfo, FsResolver, Input,
    Location, MediaFile, OpenError, OpenOptions, OpenStatus, OpenTask, Opener, Registry, Resolver,
    TsReader, VideoTrack,
};
use ma_store::{RunKind, RunStatus, Store, StoreError, StoreOptions, Workspace};
use ma_testkit::{corpus_file, ffprobe_packets};
use ma_tr101290::{AnalysisOptions, Launch, TrConfig};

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

/// Attend la fin de l'ouverture (bornée à [`PATIENCE`]) et prend son issue.
fn take(task: &OpenTask) -> Result<Arc<dyn MediaFile>, OpenError> {
    let status = task.wait(PATIENCE);
    assert_ne!(status, OpenStatus::Opening, "ouverture trop longue");
    task.take_ready().expect("issue prise une seule fois")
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
    fn frame_info(&self, video: u32, decode_idx: u32) -> Result<Option<FrameInfo>, StoreError> {
        self.inner.frame_info(video, decode_idx)
    }
    fn cancel_index(&self) {
        self.inner.cancel_index();
    }
    fn index_end(&self) -> Option<Result<(), OpenError>> {
        self.inner.index_end()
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
    let op = Opener::new(
        Arc::new(reg),
        Arc::clone(&ws),
        fs(),
        StoreOptions::default(),
    );
    let task = op.start(loc("ts_ref"));
    h.entered.recv_timeout(PATIENCE).unwrap();
    let blocked = bases_in(ws.dir());
    assert_eq!(
        blocked.len(),
        1,
        "la base existe pendant le blocage du lecteur"
    );
    assert_eq!(task.status(), OpenStatus::Opening);
    assert!(task.take_ready().is_none());

    let t0 = Instant::now();
    task.abandon();
    let next = op.start(loc("h264_720p_closed"));
    let took = t0.elapsed();
    assert!(
        took < PROMPT,
        "l'abandon a attendu le lecteur bloqué : {took:?}"
    );
    assert!(
        !blocked[0].exists(),
        "base de la tâche bloquée supprimée dès le retour de l'abandon"
    );
    let f = take(&next).unwrap();
    let new = f.store().path().to_owned();
    assert_ne!(new, blocked[0]);

    // Le lecteur bloqué finit plus tard : le média qu'il rend est fermé, jamais publié.
    h.release.send(()).unwrap();
    h.opened.recv_timeout(PATIENCE).unwrap();
    eventually("média tardif fermé", || h.closed.load(Ordering::SeqCst));
    assert_eq!(bases_in(ws.dir()), vec![new.clone()]);
    drop(next);
    assert_eq!(f.store().path(), new, "le fichier pris garde sa base");
    assert!(new.exists());
    f.close();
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

// ------------------------------------------------------------------ tâches

/// Résolveur dont `open` dure [`SLOW_OPEN`] (sans signal), puis ouvre le fichier.
struct Slow;

const SLOW_OPEN: Duration = Duration::from_secs(2);

impl Resolver for Slow {
    fn open(&self, loc: &Location) -> Result<Source, IoError> {
        std::thread::sleep(SLOW_OPEN);
        FsResolver.open(loc)
    }
}

/// `take_ready` n'attend jamais : `None` pendant l'ouverture (résolveur bloqué 2 s) en moins de
/// 10 ms ; une fois prête, le fichier une seule fois.
#[ma_trace::covers("PERF.JOB.01")]
#[test]
fn take_ready_never_waits() {
    let ws = workspace();
    let op = opener(&ws, Arc::new(Slow), StoreOptions::default());
    let task = op.start(loc("ts_ref"));
    for _ in 0..10 {
        let t0 = Instant::now();
        let r = task.take_ready();
        let took = t0.elapsed();
        assert!(r.is_none(), "rien de prêt pendant l'ouverture");
        assert!(
            took < Duration::from_millis(10),
            "take_ready a attendu : {took:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(task.wait(PATIENCE), OpenStatus::Ready);
    let f = task.take_ready().expect("prête").unwrap();
    assert!(matches!(f.format(), FormatKind::Ts { .. }));
    assert!(task.take_ready().is_none(), "rendu une seule fois");
    drop(task);
    assert_eq!(bases(&ws), 1, "la base du fichier pris est gardée");
    f.close();
    assert_eq!(bases(&ws), 0);
}

#[test]
fn task_opens_in_the_background_and_hands_over_the_file() {
    let ws = workspace();
    let op = opener(&ws, fs(), StoreOptions::default());
    let task = op.start(loc("ts_ref"));
    assert!(task.error().is_none());
    let f = take(&task).unwrap();
    drop(task);
    assert!(matches!(f.format(), FormatKind::Ts { .. }));
    let pid = f.wait_first_frame().unwrap();
    assert!(!f.source(pid).unwrap().is_empty());
    assert!(f.videos().iter().any(|v| v.id == pid));
    assert!(f.progress().bytes_total > 0);
    assert!(f.alignment(pid, 0).is_ok());
    assert_eq!(bases(&ws), 1, "la base du fichier pris est gardée");
    f.close();
    assert_eq!(bases(&ws), 0);

    let task = op.start(Location::File(PathBuf::from("/absent/fichier.ts")));
    let e = take(&task).err().unwrap();
    assert_eq!(e.message_id(), "open-not-found");
    // L'erreur reste lisible après avoir été rendue.
    assert_eq!(task.error().unwrap().message_id(), "open-not-found");
    assert!(task.take_ready().is_none());
}

/// Régression de l'enveloppe `Taken` (M4) : le fichier rendu par la tâche expose l'analyse de
/// transport, les arbres syntaxiques et le contrôle de syntaxe.
#[test]
fn opened_ts_exposes_transport_and_syntax() {
    let ws = workspace();
    let op = opener(&ws, fs(), StoreOptions::default());
    let task = op.start(loc("ts_ref"));
    let f = take(&task).unwrap();
    let video = f.wait_first_frame().unwrap();
    assert!(f.transport().is_some());
    assert!(f.syntax(video).is_some());
    assert!(f.syntax_analysis().is_some());
    assert!(f.ts_structure().is_some());
    f.close();
}

/// Fermeture pendant un contrôle de syntaxe : il finit `Cancelled`, jamais `Failed` (index
/// annulé ou base supprimée sous lui). Test de fumée : il ne fige pas l'ordre de `close` (les
/// fenêtres de course sont trop étroites pour qu'un mauvais ordre échoue à coup sûr) ; le
/// mappage est vérifié de façon déterministe par `check::tests::error_after_cancel_ends_cancelled`
/// et `error_after_discard_ends_cancelled`.
#[test]
fn close_never_leaves_a_syntax_check_failed() {
    let ws = workspace();
    let reg = Registry::mvp();
    for i in 0..20u32 {
        let name = if i % 2 == 0 { "ts_ref" } else { "es_h264" };
        let f = reg
            .open(loc(name), fs(), &ws, StoreOptions::default())
            .unwrap();
        let sa = f.syntax_analysis().unwrap();
        sa.check().unwrap();
        if i % 4 >= 2 {
            // Contrôle engagé plus loin (attente de l'index, lecture).
            std::thread::sleep(Duration::from_micros(u64::from(i % 7) * 300));
        }
        f.close();
        let status = sa.wait(PATIENCE);
        assert_eq!(status, Some(RunStatus::Cancelled), "{name}, essai {i}");
        assert!(sa.failure().is_none(), "{name}, essai {i}");
    }
    assert_eq!(bases(&ws), 0);
}

/// `cancel_index` arrête l'indexation sans fermer : l'index publié reste lisible, la base reste.
#[test]
fn cancel_index_keeps_the_published_index() {
    let ws = workspace();
    let f = Registry::mvp()
        .open(loc("ts_cbr25"), fs(), &ws, StoreOptions::default())
        .unwrap();
    let video = f.wait_first_frame().unwrap();
    f.cancel_index();
    let src = f.source(video).unwrap();
    eventually("indexation arrêtée", || {
        let before = f.progress().bytes_done;
        std::thread::sleep(Duration::from_millis(50));
        f.progress().bytes_done == before
    });
    let p = f.progress();
    assert!(!p.complete, "indexation allée au bout : {p:?}");
    assert!(p.bytes_done < p.bytes_total);
    assert!(!src.is_empty());
    let mut buf = Vec::new();
    src.read_au(0, &mut buf).unwrap();
    assert_ne!(buf, Vec::<u8>::new());
    assert!(f.frame_info(video, 0).unwrap().is_some());
    assert!(!f.store().is_discarded());
    f.close();
    assert!(f.store().is_discarded());
}

/// Format imposé : `Ts` exige un TS reconnu dans la tête ; `RawEs` est pris tel quel.
#[test]
fn forced_format_opens_a_ts_and_refuses_a_non_ts() {
    let reg = Registry::mvp();
    let (_, reader, kind) = reg.probe_as(loc("ts_ref"), fs(), ForcedFormat::Ts).unwrap();
    assert!(matches!(kind, FormatKind::Ts { .. }), "{kind:?}");
    assert_eq!(reg.names()[reader], "ts");
    assert!(matches!(
        reg.probe_as(loc("es_h264"), fs(), ForcedFormat::Ts),
        Err(OpenError::Unrecognized)
    ));
    let (_, reader, kind) = reg
        .probe_as(loc("es_h264_bin"), fs(), ForcedFormat::RawEs(Codec::H264))
        .unwrap();
    assert_eq!(kind, FormatKind::RawEs(Codec::H264));
    assert_eq!(reg.names()[reader], "raw-es");
    // Absent : l'erreur de la ressource, pas celle du format.
    assert!(matches!(
        reg.probe_as(
            Location::File(PathBuf::from("/absent/x.bin")),
            fs(),
            ForcedFormat::Ts
        ),
        Err(OpenError::NotFound)
    ));

    // Par l'`Opener` : un ES brut ouvert de force ; un TS refusé pour un ES.
    let ws = workspace();
    let op = opener(&ws, fs(), StoreOptions::default());
    let task = op.start_as(loc("es_h264_bin"), Some(ForcedFormat::RawEs(Codec::H264)));
    let f = take(&task).unwrap();
    assert_eq!(f.format(), FormatKind::RawEs(Codec::H264));
    f.close();
    let task = op.start_as(loc("es_h264"), Some(ForcedFormat::Ts));
    assert!(matches!(take(&task), Err(OpenError::Unrecognized)));
    let task = op.start_as(loc("ts_ref"), None);
    assert!(matches!(
        take(&task).unwrap().format(),
        FormatKind::Ts { .. }
    ));
}

/// Informations d'une image : PTS du flux (celui de `ffprobe`), paquet du début du PES (TS) ;
/// début de l'entrée, sans paquet ni PTS (ES brut).
#[test]
fn frame_info_gives_stream_pts_and_packet() {
    let ws = workspace();
    let reg = Registry::mvp();
    let path = corpus_file("ts_ref");
    let f = reg
        .open(loc("ts_ref"), fs(), &ws, StoreOptions::default())
        .unwrap();
    let video = f.wait_first_frame().unwrap();
    let FormatKind::Ts { format, start } = f.format() else {
        panic!("TS attendu");
    };
    let info = f.frame_info(video, 0).unwrap().unwrap();
    let probe = &ffprobe_packets(&path)[0];
    let n = info.packet.expect("numéro de paquet d'un TS");
    assert_eq!(info.offset, start + n * format.size() as u64);
    assert_eq!(Some(info.offset), probe.pos, "paquet du début du PES");
    assert_eq!(info.pts, probe.pts, "PTS du flux");
    assert_eq!(info.dts, probe.dts);
    assert_eq!(info.entry.decode_idx, 0);
    assert!(info.size > 0);
    assert!(!info.damaged && !info.pts_estimated);
    assert!(f.frame_info(video, u32::MAX).unwrap().is_none());
    assert!(f.frame_info(0x1FFF, 0).unwrap().is_none());
    f.close();

    let f = reg
        .open(loc("es_h264"), fs(), &ws, StoreOptions::default())
        .unwrap();
    let video = f.wait_first_frame().unwrap();
    assert_eq!(video, u32::from(ES_TRACK));
    let info = f.frame_info(video, 1).unwrap().unwrap();
    assert_eq!((info.packet, info.pts, info.dts), (None, None, None));
    let first = f.frame_info(video, 0).unwrap().unwrap();
    assert_eq!(first.offset, 0, "1re entrée au début du fichier");
    assert_eq!(info.offset, u64::from(first.size), "entrée suivante");
    assert_eq!(info.entry.decode_idx, 1);
    f.close();
}

/// Lecteur des passes de fond compté (enveloppe de `OpenOptions::background_reader`).
struct Counted {
    inner: Arc<dyn ReadAt>,
    reads: Arc<AtomicU64>,
}

impl ReadAt for Counted {
    fn len(&self) -> u64 {
        self.inner.len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        self.inner.read_at(offset, buf)
    }
}

/// Les passes de fond (contrôle de syntaxe d'un TS et d'un ES brut, réanalyse de transport)
/// lisent par l'enveloppe donnée ; l'indexation, jamais.
#[test]
fn background_passes_read_through_the_wrapper() {
    let reads = Arc::new(AtomicU64::new(0));
    let r = Arc::clone(&reads);
    let opts = OpenOptions {
        background_reader: Some(Arc::new(move |inner: Arc<dyn ReadAt>| {
            Arc::new(Counted {
                inner,
                reads: Arc::clone(&r),
            }) as Arc<dyn ReadAt>
        })),
        ..OpenOptions::default()
    };
    assert!(format!("{opts:?}").contains("background_reader: Some(..)"));
    assert!(format!("{:?}", OpenOptions::default()).contains("background_reader: None"));
    let reg = Registry::mvp_opts(opts);
    assert!(format!("{reg:?}").contains("ts"));
    let ws = workspace();
    let mut previous = 0;
    for name in ["ts_ref", "es_h264"] {
        let f = reg
            .open(loc(name), fs(), &ws, StoreOptions::default())
            .unwrap();
        f.wait_first_frame().unwrap();
        eventually("indexation finie", || f.progress().complete);
        let before = reads.load(Ordering::SeqCst);
        // Indexation finie, aucune passe de fond lancée : rien lu par l'enveloppe pendant
        // l'indexation de ce fichier.
        assert_eq!(before, previous, "{name} : indexation enveloppée");
        let sa = f.syntax_analysis().unwrap();
        sa.check().unwrap();
        assert_eq!(sa.wait(PATIENCE), Some(RunStatus::Complete), "{name}");
        let after_check = reads.load(Ordering::SeqCst);
        assert!(
            after_check > before,
            "{name} : contrôle hors de l'enveloppe"
        );
        if let Some(t) = f.transport() {
            t.analyze(&[RunKind::Tr], TrConfig::default()).unwrap();
            assert!(t.wait_idle(PATIENCE));
            assert!(
                reads.load(Ordering::SeqCst) > after_check,
                "réanalyse hors de l'enveloppe"
            );
        }
        f.close();
        previous = reads.load(Ordering::SeqCst);
    }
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
    let op = opener(&ws, fs(), StoreOptions::default());
    let task = op.start(loc("ts_ref"));
    let f = take(&task).unwrap();
    drop(task);
    f.close();
    assert_eq!(bases(&ws), 0);
    f.close(); // idempotent
    drop(f);
    drop(op);
    drop(ws);
    // Le dernier `Arc<Workspace>` part avec les fils (indexation annulée) : le verrou aussi.
    eventually("dossier de travail vidé", || {
        std::fs::read_dir(dir.path()).unwrap().next().is_none()
    });
}

/// Review Focus 3 : écrivain en retard (MPTS dense, disque lent) : fermer le fichier ne
/// l'attend pas.
#[test]
fn close_while_writer_is_backlogged_does_not_block() {
    let ws = workspace();
    let opts = StoreOptions {
        commit_delay: Duration::from_secs(5),
        ..StoreOptions::default()
    };
    let op = opener(&ws, fs(), opts);
    let task = op.start(loc("ts_tracks"));
    let f = take(&task).unwrap();
    let old = f.store().path().to_owned();
    let t0 = Instant::now();
    f.close();
    drop(task);
    let took = t0.elapsed();
    assert!(took < PROMPT, "close a attendu l'écrivain : {took:?}");
    assert!(!old.exists(), "base supprimée");
    let t0 = Instant::now();
    drop(f);
    assert!(t0.elapsed() < PROMPT, "Drop a attendu l'écrivain");
}

#[ma_trace::covers("STRUCT.OPEN.04")]
#[test]
fn opener_usable_after_failed_open() {
    let ws = workspace();
    let dir = tempfile::tempdir().unwrap();
    let text = dir.path().join("notes.ts");
    std::fs::write(&text, "Un fichier texte, ni TS ni ES.\n".repeat(500)).unwrap();

    let op = opener(&ws, fs(), StoreOptions::default());
    let task = op.start(Location::File(text));
    assert_eq!(task.wait(PATIENCE), OpenStatus::Failed);
    assert_eq!(task.error().unwrap().message_id(), "open-unrecognized");
    let e = task.take_ready().unwrap().err().unwrap();
    assert_eq!(e.message_id(), "open-unrecognized");
    assert_eq!(task.status(), OpenStatus::Failed, "l'erreur reste lisible");
    assert_eq!(bases(&ws), 0);

    let task = op.start(loc("ts_ref"));
    let f = take(&task).unwrap();
    assert!(task.error().is_none());
    f.close();
}

/// Réglages d'analyse refusés à l'ouverture d'un TS : erreur identifiée
/// (`open-analysis-settings`), base supprimée.
#[test]
fn invalid_analysis_settings_fail_the_open() {
    let ws = workspace();
    let mut config = TrConfig::default();
    config.pat_interval = Duration::ZERO;
    let reg = Registry::mvp_with(AnalysisOptions {
        config,
        tr: Launch::WithIndex,
        bitrate: Launch::OnDemand,
    });
    let task = Opener::new(
        Arc::new(reg),
        Arc::clone(&ws),
        fs(),
        StoreOptions::default(),
    )
    .start(loc("ts_ref"));
    let e = take(&task).err().unwrap();
    assert!(matches!(e, OpenError::AnalysisSettings(_)), "{e:?}");
    assert_eq!(e.message_id(), "open-analysis-settings");
    assert_eq!(bases(&ws), 0);
}

/// `SyntaxAnalysis::wait` sans contrôle lancé (analyse de l'indexation, `WithIndex`) n'attend
/// jamais l'écrivain : écrivain en retard, `wait(0)` rend la main aussitôt et `wait(t)` au plus
/// vers `t`.
#[test]
fn syntax_wait_is_bounded_with_a_backlogged_writer() {
    let ws = workspace();
    let opts = StoreOptions {
        commit_delay: Duration::from_secs(5),
        ..StoreOptions::default()
    };
    let reg = Registry::mvp_opts(OpenOptions {
        syntax: Launch::WithIndex,
        ..OpenOptions::default()
    });
    let f = reg.open(loc("ts_tracks"), fs(), &ws, opts).unwrap();
    f.wait_first_frame().unwrap();
    eventually("indexation finie", || f.progress().complete);
    let sa = f.syntax_analysis().unwrap();
    let t0 = Instant::now();
    let _ = sa.wait(Duration::ZERO);
    let took = t0.elapsed();
    assert!(took < Duration::from_millis(100), "wait(0) : {took:?}");
    let t0 = Instant::now();
    let _ = sa.wait(Duration::from_millis(200));
    let took = t0.elapsed();
    assert!(took < Duration::from_millis(500), "wait(200 ms) : {took:?}");
    // Une fois la fin validée, `Complete`.
    f.store().flush().unwrap();
    assert_eq!(sa.wait(Duration::ZERO), Some(RunStatus::Complete));
    f.close();
}

/// Fermeture pendant un contrôle de syntaxe et une analyse de transport, écrivain en retard :
/// `close` n'attend pas l'écrivain (les analyses sont arrêtées sans validation en base) ; le
/// contrôle finit `Cancelled`, les fils de transport s'arrêtent.
#[test]
fn close_during_analyses_does_not_wait_for_the_writer() {
    let ws = workspace();
    let opts = StoreOptions {
        commit_delay: Duration::from_secs(5),
        ..StoreOptions::default()
    };
    let f = Registry::mvp()
        .open(loc("ts_tracks"), fs(), &ws, opts)
        .unwrap();
    f.wait_first_frame().unwrap();
    let sa = f.syntax_analysis().unwrap();
    sa.check().unwrap();
    let t = f.transport().unwrap();
    t.analyze(&[RunKind::Tr, RunKind::Bitrate], TrConfig::default())
        .unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let t0 = Instant::now();
    f.close();
    let took = t0.elapsed();
    assert!(took < PROMPT, "close a attendu l'écrivain : {took:?}");
    assert_eq!(sa.wait(PATIENCE), Some(RunStatus::Cancelled));
    assert!(t.wait_idle(PATIENCE), "analyse de transport non arrêtée");
    assert!(f.store().is_discarded());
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

    let op = opener(&ws, fs(), StoreOptions::default());
    let task = op.start(loc("ts_ref"));
    let status = task.wait(PATIENCE);
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(status, OpenStatus::Failed);
    let e = task.error().unwrap();
    assert!(matches!(e, OpenError::Workspace(_)), "{e:?}");
    assert_eq!(e.message_id(), "open-workspace");
    assert_eq!(bases(&ws), 0);

    // Le dossier redevient inscriptible : un autre fichier s'ouvre.
    let task = op.start(loc("h264_720p_closed"));
    take(&task).unwrap().close();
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
    let e = task.take_ready().and_then(Result::err);
    assert!(
        matches!(
            e,
            Some(OpenError::Io(IoError::InvalidData("ma-open-panic")))
        ),
        "{e:?}"
    );
    assert_eq!(bases(&ws), 0, "base de l'ouverture interrompue supprimée");
}
