//! Outils communs des tests du moteur : lecteur factice sur `FakeSource`, moteurs de test,
//! attentes d'événements.
#![allow(
    dead_code,
    reason = "chaque fichier de test n'utilise qu'une partie des outils"
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use ma_core::{Alignment, AuReadError, AuSource, Codec, FrameEntry, Progress, PtsOrder};
use ma_decode::fake::{FakeFactory, FakeSource};
use ma_decode::{DecodeError, Decoder, DecoderFactory, ModePref};
use ma_engine::api::{Event, JobId, JobInfo, JobState, SessionId, SessionState};
use ma_engine::events::EventReceiver;
use ma_engine::{Engine, EngineOptions, TestHooks};
use ma_es::ParamSet;
use ma_open::{
    AlignError, EsReader, FormatKind, FormatReader, FrameInfo, FsResolver, Input, MediaFile,
    OpenError, OpenOptions, Registry, Resolver, TsReader, VideoTrack,
};
use ma_store::{Store, StoreError, TempWorkspace};
use tempfile::TempDir;

/// En-tête d'un fichier factice.
pub const FAKE_MAGIC: &[u8] = b"MAFAKE1";
/// Piste vidéo unique d'un média factice.
pub const FAKE_TRACK: u32 = 0x100;
/// Délai généreux des attentes d'événements.
pub const WAIT: Duration = Duration::from_secs(30);

/// Indexation simulée d'un média factice : `step_frames` images publiées toutes les `step_ms` ;
/// avec `fail_at`, elle s'arrête en erreur (`OpenError::Io(Modified)`) une fois ce nombre
/// d'images publiées ; avec `hold_at`, elle s'arrête une fois ce nombre d'images publiées et
/// attend son annulation (`cancel_index`, `close`) sans jamais finir ; avec `panic_at`,
/// `MediaFile::index_end` (lu par la seule tâche d'indexation) panique une fois ce nombre
/// d'images publiées ; avec `slow_progress_ms`, `MediaFile::progress` dure ce temps une fois
/// l'indexation complète (appel lent de `ma-open`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FakeIndexing {
    pub step_frames: u32,
    pub step_ms: u64,
    pub fail_at: Option<u32>,
    pub hold_at: Option<u32>,
    pub panic_at: Option<u32>,
    pub slow_progress_ms: Option<u64>,
}

impl Default for FakeIndexing {
    /// Tout publié d'un coup.
    fn default() -> Self {
        Self {
            step_frames: u32::MAX,
            step_ms: 1,
            fail_at: None,
            hold_at: None,
            panic_at: None,
            slow_progress_ms: None,
        }
    }
}

/// Écrit `dir/name` : en-tête `MAFAKE1`, nombre d'images de `src` (vérifié à l'ouverture) et
/// rythme d'indexation.
pub fn fake_file_with(dir: &Path, name: &str, src: &FakeSource, idx: FakeIndexing) -> PathBuf {
    let path = dir.join(name);
    let fail = idx.fail_at.map(|n| format!("fail_at={n}\n"));
    let hold = idx.hold_at.map(|n| format!("hold_at={n}\n"));
    let panic = idx.panic_at.map(|n| format!("panic_at={n}\n"));
    let slow = idx
        .slow_progress_ms
        .map(|n| format!("slow_progress_ms={n}\n"));
    let body = format!(
        "MAFAKE1\nframes={}\nstep_frames={}\nstep_ms={}\n{}{}{}{}",
        src.len(),
        idx.step_frames,
        idx.step_ms,
        fail.unwrap_or_default(),
        hold.unwrap_or_default(),
        panic.unwrap_or_default(),
        slow.unwrap_or_default()
    );
    std::fs::write(&path, body).expect("écriture du fichier factice");
    path
}

/// Fichier factice `fake.bin` (extension connue, détection par le contenu), tout publié d'un coup.
pub fn fake_file(dir: &Path, src: &FakeSource) -> PathBuf {
    fake_file_with(dir, "fake.bin", src, FakeIndexing::default())
}

/// Lecteur factice : reconnaît l'en-tête `MAFAKE1` et rend un [`FakeMedia`] sur la source donnée
/// au moteur (la même que celle de la fabrique de décodeurs), partagée sans copie (une source de
/// millions d'images n'est pas recopiée à chaque `source()`).
pub struct FakeReader {
    pub source: Arc<FakeSource>,
    /// Rangs de présentation demandés à `decode_idx_of` (voir [`Lookups`]).
    pub lookups: Option<Lookups>,
}

/// Rangs de présentation demandés à `decode_idx_of` de la piste d'un média factice : le fil
/// `ma-frames` le demande juste avant de transmettre une demande au service d'images (tests :
/// demande transmise, sans minutage ; valable tant que ce `send` est le seul appelant de
/// `decode_idx_of` pour l'image attendue).
pub type Lookups = Arc<Mutex<std::collections::HashSet<u32>>>;

fn field(text: &str, key: &str) -> Option<u64> {
    text.lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix('=')?.trim().parse().ok())
}

impl FormatReader for FakeReader {
    fn name(&self) -> &'static str {
        "fake"
    }

    fn detect(&self, head: &[u8]) -> Option<FormatKind> {
        head.starts_with(FAKE_MAGIC)
            .then_some(FormatKind::Other("fake"))
    }

    fn open(
        &self,
        input: Input,
        _kind: FormatKind,
        store: Arc<Store>,
    ) -> Result<Box<dyn MediaFile>, OpenError> {
        let text = String::from_utf8_lossy(&input.head).into_owned();
        let frames = field(&text, "frames").ok_or(OpenError::Unrecognized)?;
        assert_eq!(
            frames,
            u64::from(self.source.len()),
            "fichier factice écrit pour une autre source"
        );
        let idx = FakeIndexing {
            step_frames: field(&text, "step_frames")
                .and_then(|v| u32::try_from(v).ok())
                .unwrap_or(u32::MAX),
            step_ms: field(&text, "step_ms").unwrap_or(1),
            fail_at: field(&text, "fail_at").and_then(|v| u32::try_from(v).ok()),
            hold_at: field(&text, "hold_at").and_then(|v| u32::try_from(v).ok()),
            panic_at: field(&text, "panic_at").and_then(|v| u32::try_from(v).ok()),
            slow_progress_ms: field(&text, "slow_progress_ms"),
        };
        Ok(Box::new(FakeMedia::start(
            Arc::clone(&self.source),
            idx,
            store,
            self.lookups.clone(),
        )))
    }
}

/// Fin du fil d'indexation factice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FakeEnd {
    Complete,
    /// Arrêtée par `cancel_index` ou `close`.
    Stopped,
    /// Échec simulé (`fail_at`).
    Failed,
}

/// État partagé d'un média factice et de son fil d'indexation.
struct FakeState {
    published: AtomicU32,
    stop: AtomicBool,
    closed: AtomicBool,
    /// Fin du fil, écrite après sa dernière publication.
    end: Mutex<Option<FakeEnd>>,
    lock: Mutex<()>,
    changed: Condvar,
}

impl FakeState {
    fn notify(&self) {
        let _g = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        self.changed.notify_all();
    }
}

/// Média factice : une piste ([`FAKE_TRACK`]) dont les images sont publiées par un fil au rythme
/// de [`FakeIndexing`] ; base réelle de la session.
///
/// Sa source (`MediaFile::source`) est la `FakeSource` donnée au registre ([`fake_registry`]),
/// vue à travers ses images publiées : ses AU se lisent **sans délai**. Les comportements de
/// `FakeFactory` (`au_delay`, échecs du matériel…) sont ceux du **décodeur** : `au_delay` retarde
/// chaque envoi d'AU au décodeur factice (décodage lent), jamais la lecture de l'AU par la
/// source, ni la syntaxe ou les octets (`syntax_frame`, `syntax_bytes`), qui lisent la source.
pub struct FakeMedia {
    source: Arc<FakeSource>,
    lookups: Option<Lookups>,
    state: Arc<FakeState>,
    store: Arc<Store>,
    panic_at: Option<u32>,
    slow_progress: Option<Duration>,
}

impl FakeMedia {
    fn start(
        source: Arc<FakeSource>,
        idx: FakeIndexing,
        store: Arc<Store>,
        lookups: Option<Lookups>,
    ) -> FakeMedia {
        let state = Arc::new(FakeState {
            published: AtomicU32::new(0),
            stop: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            end: Mutex::new(None),
            lock: Mutex::new(()),
            changed: Condvar::new(),
        });
        let total = source.len();
        let st = Arc::clone(&state);
        std::thread::Builder::new()
            .name("fake-index".into())
            .spawn(move || {
                let limit = idx.fail_at.map_or(total, |n| n.min(total));
                let end = loop {
                    if st.stop.load(Ordering::SeqCst) {
                        break FakeEnd::Stopped;
                    }
                    let now = st.published.load(Ordering::SeqCst);
                    if idx.hold_at.is_some_and(|h| now >= h) {
                        // Retenue : rien de plus avant l'annulation.
                        std::thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                    let next = now
                        .saturating_add(idx.step_frames)
                        .min(limit)
                        .min(idx.hold_at.unwrap_or(u32::MAX));
                    st.published.store(next, Ordering::SeqCst);
                    st.notify();
                    if next == total {
                        break FakeEnd::Complete;
                    }
                    if next == limit {
                        break FakeEnd::Failed;
                    }
                    std::thread::sleep(Duration::from_millis(idx.step_ms));
                };
                *st.end.lock().unwrap_or_else(PoisonError::into_inner) = Some(end);
                st.notify();
            })
            .expect("fil d'indexation factice");
        FakeMedia {
            source,
            lookups,
            state,
            store,
            panic_at: idx.panic_at,
            slow_progress: idx.slow_progress_ms.map(Duration::from_millis),
        }
    }

    fn published(&self) -> u32 {
        self.state.published.load(Ordering::SeqCst)
    }
}

/// Vue des images publiées d'une source factice.
struct Published {
    source: Arc<FakeSource>,
    state: Arc<FakeState>,
    lookups: Option<Lookups>,
}

impl AuSource for Published {
    fn codec(&self) -> Codec {
        self.source.codec()
    }

    fn codec_at(&self, decode_idx: u32) -> Codec {
        self.source.codec_at(decode_idx)
    }
    fn len(&self) -> u32 {
        self.state.published.load(Ordering::SeqCst)
    }

    fn entry(&self, decode_idx: u32) -> Option<FrameEntry> {
        (decode_idx < self.len())
            .then(|| self.source.entry(decode_idx))
            .flatten()
    }

    fn decode_idx_of(&self, pres_idx: u32) -> Option<u32> {
        if let Some(l) = &self.lookups {
            l.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(pres_idx);
        }
        self.source
            .decode_idx_of(pres_idx)
            .filter(|d| *d < self.len())
    }

    fn read_au(&self, decode_idx: u32, buf: &mut Vec<u8>) -> Result<(), AuReadError> {
        if decode_idx >= self.len() {
            return Err(AuReadError::Other {
                kind: std::io::ErrorKind::InvalidInput,
                detail: "AU non publiée".into(),
            });
        }
        self.source.read_au(decode_idx, buf)
    }

    fn pts_order(&self) -> PtsOrder {
        self.source.pts_order()
    }
}

impl MediaFile for FakeMedia {
    fn format(&self) -> FormatKind {
        FormatKind::Other("fake")
    }

    fn videos(&self) -> Vec<VideoTrack> {
        vec![VideoTrack {
            id: FAKE_TRACK,
            codec: self.source.codec(),
            program: None,
        }]
    }

    fn source(&self, video: u32) -> Option<Arc<dyn AuSource>> {
        (video == FAKE_TRACK).then(|| {
            Arc::new(Published {
                source: Arc::clone(&self.source),
                state: Arc::clone(&self.state),
                lookups: self.lookups.clone(),
            }) as Arc<dyn AuSource>
        })
    }

    fn progress(&self) -> Progress {
        let total = u64::from(self.source.len());
        let done = u64::from(self.published());
        if let Some(slow) = self.slow_progress.filter(|_| done == total) {
            std::thread::sleep(slow);
        }
        Progress {
            bytes_done: done,
            bytes_total: total,
            complete: done == total,
        }
    }

    fn wait_first_frame(&self) -> Result<u32, OpenError> {
        let mut g = self
            .state
            .lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        loop {
            if self.state.closed.load(Ordering::SeqCst) {
                return Err(OpenError::Abandoned);
            }
            if self.published() > 0 {
                return Ok(FAKE_TRACK);
            }
            g = self
                .state
                .changed
                .wait_timeout(g, Duration::from_millis(10))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    fn alignment(&self, _video: u32, _pres_idx: u32) -> Result<Alignment, AlignError> {
        Err(AlignError::UnknownVideo)
    }

    fn store(&self) -> &Arc<Store> {
        &self.store
    }

    fn close(&self) {
        self.state.closed.store(true, Ordering::SeqCst);
        self.state.stop.store(true, Ordering::SeqCst);
        self.state.notify();
        self.store.discard();
    }

    fn frame_info(&self, video: u32, decode_idx: u32) -> Result<Option<FrameInfo>, StoreError> {
        if video != FAKE_TRACK || decode_idx >= self.published() {
            return Ok(None);
        }
        Ok(self.source.entry(decode_idx).map(|entry| FrameInfo {
            entry,
            offset: u64::from(decode_idx) * 4,
            packet: None,
            pts: None,
            dts: None,
            pts_estimated: false,
            size: 4,
            damaged: false,
            params: ParamSet::default(),
            fields: 1,
            captions: false,
            integrity: ma_core::Integrity::Whole,
            pts_source: ma_core::StampSource::Read,
            dts_estimated: None,
            reference: false,
            depends_on: None,
        }))
    }

    fn cancel_index(&self) {
        self.state.stop.store(true, Ordering::SeqCst);
    }

    fn index_end(&self) -> Option<Result<(), OpenError>> {
        assert!(
            self.panic_at.is_none_or(|n| self.published() < n),
            "panique simulée de la tâche d'indexation"
        );
        let end = *self
            .state
            .end
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        end.map(|e| match e {
            FakeEnd::Complete => Ok(()),
            FakeEnd::Stopped => Err(OpenError::Abandoned),
            FakeEnd::Failed => Err(OpenError::Io(ma_io::IoError::Modified)),
        })
    }
}

/// Moteur de test et ce qu'il faut garder en vie.
pub struct TestEngine {
    pub engine: Engine,
    pub rx: EventReceiver,
    /// Dossier des réglages.
    pub config: TempDir,
    /// Dossier des fichiers du test.
    pub files: TempDir,
    /// Espace de travail, supprimé après l'arrêt du moteur même si un de ses fils détachés le
    /// tient encore ; `None` : l'essai tient le sien.
    pub workspace: Option<TempWorkspace>,
}

impl std::ops::Deref for TestEngine {
    type Target = Engine;
    fn deref(&self) -> &Engine {
        &self.engine
    }
}

/// Fabrique `FFmpeg` forcée en logiciel.
struct SoftwareFfmpeg(ma_ffmpeg::FfmpegFactory);

impl DecoderFactory for SoftwareFfmpeg {
    fn open(&self, codec: Codec, _pref: ModePref) -> Result<Box<dyn Decoder>, DecodeError> {
        self.0.open(codec, ModePref::SoftwareOnly)
    }
}

/// Options d'un moteur de test : réglages dans `config`, espace `workspace`.
pub fn options(
    config: &Path,
    workspace: &TempWorkspace,
    decoders: Arc<dyn DecoderFactory>,
    resolver: Arc<dyn Resolver>,
    test: TestHooks,
) -> EngineOptions {
    EngineOptions {
        config_dir: Some(config.to_owned()),
        workspace: Some(Arc::clone(workspace)),
        decoders,
        resolver,
        test,
        downloads_dir: None,
        versions: ma_engine::Versions::default(),
    }
}

/// Moteur `FFmpeg` (logiciel) dont `f` ajuste les options (espace, dossier Téléchargements).
pub fn engine_with_options(f: impl FnOnce(&mut EngineOptions)) -> TestEngine {
    let config = TempDir::new().expect("dossier des réglages");
    let files = TempDir::new().expect("dossier des fichiers");
    let workspace = TempWorkspace::new().expect("espace de travail temporaire");
    let mut opts = options(
        config.path(),
        &workspace,
        Arc::new(SoftwareFfmpeg(ma_ffmpeg::FfmpegFactory::default())),
        Arc::new(FsResolver),
        TestHooks::default(),
    );
    f(&mut opts);
    let (engine, rx) =
        Engine::start(opts).unwrap_or_else(|e| panic!("démarrage du moteur : {e:?}"));
    TestEngine {
        engine,
        rx,
        config,
        files,
        workspace: Some(workspace),
    }
}

/// Moteur de test avec `decoders`, `resolver` et `test`.
pub fn engine_custom(
    decoders: Arc<dyn DecoderFactory>,
    resolver: Arc<dyn Resolver>,
    test: TestHooks,
) -> TestEngine {
    let config = TempDir::new().expect("dossier des réglages");
    let files = TempDir::new().expect("dossier des fichiers");
    let workspace = TempWorkspace::new().expect("espace de travail temporaire");
    let (engine, rx) = Engine::start(options(config.path(), &workspace, decoders, resolver, test))
        .unwrap_or_else(|e| panic!("démarrage du moteur : {e:?}"));
    TestEngine {
        engine,
        rx,
        config,
        files,
        workspace: Some(workspace),
    }
}

/// Analyses à la demande : aucune passe de fond ne se mêle aux lectures que compte un test.
pub fn analyses_on_demand(t: &Engine) {
    let mut st = t.settings();
    st.analysis.launch = ma_engine::api::LaunchPolicy::OnDemand;
    t.set_settings(st).expect("réglages");
}

/// Moteur `FFmpeg` (logiciel) avec les crochets `test`.
pub fn engine_with_hooks(test: TestHooks) -> TestEngine {
    engine_custom(
        Arc::new(SoftwareFfmpeg(ma_ffmpeg::FfmpegFactory::default())),
        Arc::new(FsResolver),
        test,
    )
}

/// Moteur `FFmpeg` (logiciel), sans crochet.
pub fn engine_with_ffmpeg() -> TestEngine {
    engine_with_hooks(TestHooks::default())
}

/// Registre du moteur avec le lecteur factice sur `src` devant les lecteurs du MVP (qui reçoivent
/// les options d'ouverture du moteur).
pub fn fake_registry(src: &FakeSource) -> ma_engine::RegistryFactory {
    fake_registry_watching(src, None)
}

/// [`fake_registry`], les demandes à `decode_idx_of` de la piste notées dans `lookups`.
pub fn fake_registry_watching(
    src: &FakeSource,
    lookups: Option<Lookups>,
) -> ma_engine::RegistryFactory {
    let src = Arc::new(src.clone());
    Arc::new(move |o: OpenOptions| {
        Registry::with(vec![
            Box::new(FakeReader {
                source: Arc::clone(&src),
                lookups: lookups.clone(),
            }),
            Box::new(TsReader {
                analysis: o.analysis.clone(),
                syntax: o.syntax,
                background_reader: o.background_reader.clone(),
            }),
            Box::new(EsReader {
                syntax: o.syntax,
                background_reader: o.background_reader,
            }),
        ])
    })
}

/// Moteur sur la source factice `src` : lecteur factice devant les lecteurs du MVP, fabrique
/// factice sur la même source (`hw` : décodage matériel disponible).
pub fn engine_with_fake(src: &FakeSource, hw: bool) -> TestEngine {
    engine_with_fake_hooks(src, hw, TestHooks::default())
}

/// Comme [`engine_with_fake`], avec d'autres crochets (`registry` remplacé).
pub fn engine_with_fake_hooks(src: &FakeSource, hw: bool, test: TestHooks) -> TestEngine {
    let mut factory = FakeFactory::new(src);
    factory.hw_available = hw;
    engine_custom(
        Arc::new(factory),
        Arc::new(FsResolver),
        TestHooks {
            registry: Some(fake_registry(src)),
            ..test
        },
    )
}

/// Moteur sur la source de `factory` (lecteur factice), avec cette fabrique telle quelle : délai
/// par AU (`au_delay`, décodeur seulement : voir [`FakeMedia`]), échec du matériel
/// (`hw_fail_after_receives`)…
pub fn engine_with_fake_factory(factory: FakeFactory) -> TestEngine {
    let registry = fake_registry(&factory.source);
    engine_custom(
        Arc::new(factory),
        Arc::new(FsResolver),
        TestHooks {
            registry: Some(registry),
            ..TestHooks::default()
        },
    )
}

/// Lit les événements jusqu'à `Session { state }` ; rend la session de l'événement. Échoue sur
/// un `Failed` inattendu ou au-delà de `timeout`.
pub fn wait_state(rx: &EventReceiver, state: SessionState, timeout: Duration) -> Option<SessionId> {
    let deadline = Instant::now() + timeout;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let e = rx
            .recv_timeout(left)
            .unwrap_or_else(|| panic!("pas d'état {state:?} en {timeout:?}"));
        if let Event::Session {
            session,
            state: got,
            error,
        } = e
        {
            if got == state {
                return session;
            }
            assert!(
                got != SessionState::Failed,
                "Failed inattendu ({error:?}) en attendant {state:?}"
            );
        }
    }
}

/// Lit les événements jusqu'à la fin de la tâche `job` ; rend son dernier état.
pub fn wait_job(rx: &EventReceiver, job: JobId, timeout: Duration) -> JobInfo {
    let deadline = Instant::now() + timeout;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let e = rx
            .recv_timeout(left)
            .unwrap_or_else(|| panic!("pas de fin de la tâche {job:?} en {timeout:?}"));
        if let Event::Job { job: info } = e
            && info.job == job
            && matches!(
                info.state,
                JobState::Done | JobState::Cancelled | JobState::Failed
            )
        {
            return info;
        }
    }
}

/// Attend la fin de l'indexation de la session courante (lue par `session()`).
pub fn wait_index(engine: &Engine, rx: &EventReceiver) {
    let deadline = Instant::now() + WAIT;
    loop {
        // Les événements ne sont pas attendus ici : on les vide pour ne pas les laisser déborder.
        while rx.try_recv().is_some() {}
        if engine.session().file.is_some_and(|f| f.index.complete) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "indexation non finie en {WAIT:?}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}
