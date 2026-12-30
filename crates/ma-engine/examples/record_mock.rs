//! Enregistreur du mock de M6 (D8) : rejoue le scénario du contrat sur des fichiers du corpus
//! **généré** et écrit `contract/recordings/<nom>.json`. Lancé par `cargo xtask mock record`
//! (`--check` compare aux fichiers commités) ; le test `recordings_are_fresh` rejoue tous les
//! fichiers par ce même code (et `ts_ref`, `es_h264` sous charge, en différé).
//!
//! Scénario (identique pour chaque fichier) : `session` avant toute ouverture (état `Idle` que
//! l'interface relit au démarrage : écran d'accueil du mock), réglages (décodage logiciel, analyses
//! lancées toujours, langue `fr`), ouverture jusqu'à `Ready`, fin de l'indexation et des analyses ;
//! puis `session`, `settings`, `jobs`, `analyses`, `structure` ; pour chaque vidéo `frames_window`
//! (toutes, RAP), `nav_targets` (images 0 et 10), `request_frame` (image 0, 640 × 360) et son
//! `Event::Frame`, `syntax_frame` et `frame_data` des images 0 et 1, `seq_stats`, `video_sequences` et
//! `video_sheet` (1re séquence), `timing_view` (analyse finie), `timing_series` (tout l'axe, 60 points),
//! `timing_picture` (image 0), `alignment` ;
//! puis `tr_dashboard`, `tr_histogram` (« 1.4 »), `bitrate_stats`, `bitrate_series`,
//! `report_page`, `report_counts`, `report_groups`, `export_report` (CSV du rapport entier, dans
//! un dossier temporaire ; le fichier produit n'est pas enregistré) et sa fin, `export_view` (CSV
//! de la structure, même dossier, fichier non enregistré) et sa fin, et une requête en erreur
//! (vidéo inconnue). Puis (revue finale de M5) : `pcr_info` (PID du PCR du 1er programme, TS),
//! `report_target` sur la 1re ligne du rapport et, si elle a une image, `report_of_frame` ;
//! `goto_frame` (image 10), `select_video` (dernière piste), `request_thumbnails` (images 0 et 1,
//! 160 × 90) et `wait_frame` de chaque vignette ; `decode_mode` ; un **exemple de réponse
//! différée** gardé tel quel (`report_page` de 5 lignes, voie « requêtes » tenue [`STALL_MS`]) et
//! son `job_result` ; un export du rapport retenu après son compte (crochet de test), annulé par
//! `cancel_job`, fini `Cancelled` ; `set_settings` conditionnel (`expected` : les réglages lus) avec
//! `jump_gops = 9` (ramené à 4, message `settings-clamped`) et `lifecycle`.
//! Sur [`ON_DEMAND`] seulement, une suite : `close`, réglages `OnDemand`, réouverture, attente de
//! `Event::AnalysisAvailable` (décodage logiciel : les analyses restent à la demande),
//! `analyses`, `start_analysis` (syntaxe), fin de l'analyse, `analyses` et `jobs`.
//!
//! Déterminisme : une réponse `Deferred` est résolue (`job_result`, après la fin de sa tâche) et
//! enregistrée `Ready`, sauf l'exemple ci-dessus, différé à coup sûr ; seuls les états finaux des
//! événements sont gardés (sessions dans l'ordre, indexations complètes, dernier
//! `StructureChanged`, `ReportCounts` et `DecodeMode` de chaque session, attendus jusqu'à ce
//! qu'ils égalent `structure`, `report_counts` et `decode_mode`, fins des tâches hors requêtes par
//! tâche, analyses disponibles, messages du cycle de vie dans l'ordre, images par ticket),
//! regroupés dans cet ordre. `Resync` n'est pas enregistré : le provoquer demande de laisser
//! déborder la file (1 024 événements non lus), ce qui vide aussi les derniers états dont
//! l'enregistrement dépend ; son traitement est couvert par les tests du canal (`events.rs`) et
//! `report_counts_are_read_back_after_a_resync`. Normalisation : clés des objets triées (l'ordre ne
//! dépend ni des champs Rust ni de la fonction `preserve_order` de `serde_json`), sessions et
//! tâches renumérotées 1, 2, 3… dans l'ordre de première apparition dans le document trié,
//! chemins du fichier et des exports réduits à leur nom ; texte par [`to_text`].
//!
//! Scénario OTT [`HLS`] (M8a) : une fixture HLS d'une variante (`ts_ref` en 3 segments), servie
//! par un serveur HTTP local lancé ici (jamais Internet) ; `session`, réglages, `open_url` du
//! maître jusqu'à `Ready`, fin de l'indexation, des analyses et du contrôle du manifeste ; puis
//! `session`, `settings`, `jobs`, `analyses`, `structure`, `frames_window`, `frame_data` et
//! `request_frame` (image 0) de la piste vidéo, `variants`, `segments`, `segment_detail` (segment 1), `events`, `ott_marks`,
//! `manifest_text` (maître et variante), `segment_alignment`, `report_counts`, `decode_mode`,
//! l'exemple différé (`report_page` des messages TR 101 290 : leur ordre ne dépend pas du
//! contrôle, qui tourne en même temps que l'indexation), une valeur ramenée aux bornes et
//! `lifecycle`. L'URL du serveur (port variable) est enregistrée `http://server`.
//!
//! Scénario DASH [`DASH`] (M8d) : le scénario OTT sur `dash_multiperiod` (deux Period, vidéo et
//! audio, adressage par `SegmentTemplate`), servi de même ; en plus, `computed_segments` des
//! variantes 0 et 1 (10 lignes), `manifest_text` et `manifest_counts` du seul MPD. Son contrôle
//! vidéo n'est pas lancé, bien que les analyses le soient toujours : fMP4 distant, `analyses` en dit la
//! raison (`wait`).
//!
//! Scénario [`LOST`] (M8f-bis) : `h264_720p_nob` amputé en mémoire (capture commencée dans une image, début
//! d'une image I perdu, deux images perdues de suite), court : `session`, `structure`, `frames_window`
//! (toutes les images), `nav_targets`, `syntax_frame`, `frame_data` et `alignment` des images perdues,
//! `request_frame` d'une image perdue, d'une image que la perte rend non décodable et d'une saine, `report_page`,
//! puis `report_target` et `report_of_frame` de chaque message d'image perdue ; enfin l'exemple différé, une
//! valeur ramenée aux bornes et `lifecycle`.
//!
//! Scénario MP4 (M8b, [`MP4_RECORDED`]) : `mp4_h264_aac` (MP4) et `fmp4_ref` (fMP4), court comme
//! le scénario OTT : ouverture jusqu'à `Ready`, fin de l'indexation et des analyses ; `session`,
//! `settings`, `jobs`, `analyses`, `structure`, `frames_window` (10 images), `frame_data` des
//! images 0 et 1, `request_frame` (image 0) ; `mp4_summary`, `boxes` (premier niveau, `moov`),
//! `box_detail` du `mvhd`, `box_bytes` du `ftyp` (64 octets), `box_map` le long du `moov`,
//! `box_goto` dans le `moov`, `box_search` des `trak`, `box_groups` ; MP4 : `interleave` ;
//! fMP4 : `fragment_timeline` (deux premières secondes), `segments` (10 fragments),
//! `segment_detail` (fragment 1), boîtes de son `moof` et de sa `traf`, `box_detail` de son
//! `trun` (10 entrées) ; puis `report_counts`, `decode_mode`, l'exemple différé (`report_page`),
//! une valeur ramenée aux bornes et `lifecycle`.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use ma_core::Codec;
use ma_decode::{DecodeError, Decoder, DecoderFactory, ModePref};
use ma_engine::api::{
    API_VERSION, AlignmentRequest, AnalysesRequest, AnalysisKind, ApiError, BitrateSeriesRequest,
    BitrateStatsRequest, CancelJobRequest, CloseRequest, CurveName, DecodeModeRequest,
    EngineRequest, Event, ExportFormat, ExportReportRequest, ExportViewRequest, ExportedView,
    FrameDataRequest, FrameOutcome, FrameRequest, FramesWindowRequest, GotoFrameRequest, HwDecode,
    JobId, JobInfo, JobKind, JobResultRequest, JobState, JobsRequest, Language, LaunchPolicy,
    LifecycleRequest, NavMode, NavTargetsRequest, OpenRequest, PcrInfoRequest, Reply,
    ReportCountsRequest, ReportExport, ReportFilter, ReportFrom, ReportGroupsRequest,
    ReportOfFrameRequest, ReportPage, ReportPageRequest, ReportTargetRequest, RequestFrameRequest,
    RequestThumbnailsRequest, RunState, SelectVideoRequest, SeqStatsRequest, SeriesQuery,
    SessionId, SessionRequest, SetSettingsRequest, Settings, SettingsRequest, StartAnalysisRequest,
    Structure, StructureRequest, SyntaxFrameRequest, TimingPictureRequest, TimingSeriesRequest,
    TimingViewRequest, TrDashboardRequest, TrHistogramRequest, TrIndicatorCode,
    VideoSequencesRequest, VideoSheetRequest, ViewExport, WaitFrameRequest,
};
use ma_engine::api::{
    BoxBytesRequest, BoxDetailRequest, BoxPage, BoxScopeRef, BoxesRequest, Mp4SummaryRequest,
};
use ma_engine::api::{
    BoxGotoRequest, BoxGroupsRequest, BoxMapRequest, BoxSearchRequest, BoxTarget,
    FragmentTimelineRequest, InterleaveRequest,
};
use ma_engine::api::{
    ComputedSegmentsRequest, EventsRequest, ManifestCountsRequest, ManifestRef,
    ManifestTextRequest, OpenUrlRequest, OttMarksRequest, SegmentAlignmentRequest,
    SegmentDetailRequest, SegmentsRequest, VariantsRequest,
};
use ma_engine::events::EventReceiver;
use ma_engine::{Engine, EngineOptions, ExportPoint, TestHooks};
use ma_open::FsResolver;
use ma_store::Workspace;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// Fichiers enregistrés (noms du manifeste du corpus généré).
pub const RECORDED: [&str; 4] = ["ts_ref", "tr_cc", "mpts_3prog", "es_h264"];

/// Fichier dont l'enregistrement montre aussi le lancement à la demande (`AnalysisAvailable`).
pub const ON_DEMAND: &str = "es_h264";

/// Fichiers du scénario MP4 (M8b) : MP4 non fragmenté et fMP4 (noms du corpus généré).
pub const MP4_RECORDED: [&str; 2] = ["mp4_h264_aac", "fmp4_ref"];

/// Enregistrement du scénario des images perdues (M8f-bis) : fichier fabriqué depuis [`LOST_BASE`].
pub const LOST: &str = "ts_lost";

/// Fichier du corpus généré que le scénario [`LOST`] ampute.
pub const LOST_BASE: &str = "h264_720p_nob";

/// Enregistrement du scénario OTT (M8a) : fixture HLS servie en local, hors du corpus.
pub const HLS: &str = "hls_ts";

/// Nom enregistré du manifeste du scénario OTT.
pub const HLS_FILE: &str = "master.m3u8";

/// Origine enregistrée du serveur local du scénario OTT (son port varie d'une fois à l'autre).
pub const HLS_SERVER: &str = "http://server";

/// Enregistrement du scénario DASH (M8d) : dossier du corpus généré, servi en local.
pub const DASH: &str = "dash_multiperiod";

/// Nom enregistré du manifeste du scénario DASH.
pub const DASH_FILE: &str = "manifest.mpd";

/// Attente maximale d'une étape du scénario (indexation, analyses, image).
const STEP_WAIT: Duration = Duration::from_secs(600);

/// Fabrique `FFmpeg` forcée en logiciel.
struct SoftwareFfmpeg(ma_ffmpeg::FfmpegFactory);

impl DecoderFactory for SoftwareFfmpeg {
    fn open(&self, codec: Codec, _pref: ModePref) -> Result<Box<dyn Decoder>, DecodeError> {
        self.0.open(codec, ModePref::SoftwareOnly)
    }
}

/// Valeur JSON de `v`, passée par le texte (un `f32` garde sa forme la plus courte).
fn json<T: Serialize>(v: &T) -> Value {
    let text = serde_json::to_string(v).expect("sérialisation");
    serde_json::from_str(&text).expect("relecture")
}

fn is_final(state: JobState) -> bool {
    matches!(
        state,
        JobState::Done | JobState::Cancelled | JobState::Failed
    )
}

/// Résultat différé (`JobResult::<Variante> { value }`) relu dans le type de la réponse prête.
#[derive(serde::Deserialize)]
struct Carried<T> {
    value: T,
}

/// Retenue d'un export à `ExportPoint::Counted` (crochet de test), pour que son annulation soit
/// vue à coup sûr : armée, le prochain export s'y arrête jusqu'à sa levée.
#[derive(Default)]
struct Hold {
    /// (armée, atteinte, levée).
    state: Mutex<(bool, bool, bool)>,
    changed: Condvar,
}

impl Hold {
    fn lock(&self) -> std::sync::MutexGuard<'_, (bool, bool, bool)> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Crochet `TestHooks::export_point`.
    fn at(&self, point: ExportPoint) {
        if point != ExportPoint::Counted {
            return;
        }
        let mut g = self.lock();
        if !g.0 {
            return;
        }
        g.0 = false;
        g.1 = true;
        self.changed.notify_all();
        let deadline = Instant::now() + STEP_WAIT;
        while !g.2 && Instant::now() < deadline {
            g = self
                .changed
                .wait_timeout(g, STEP_WAIT)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    fn arm(&self) {
        *self.lock() = (true, false, false);
    }

    fn wait_reached(&self) {
        let mut g = self.lock();
        let deadline = Instant::now() + STEP_WAIT;
        while !g.1 {
            assert!(Instant::now() < deadline, "export jamais retenu");
            g = self
                .changed
                .wait_timeout(g, STEP_WAIT)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    fn release(&self) {
        self.lock().2 = true;
        self.changed.notify_all();
    }
}

/// Enregistrement en cours d'un fichier.
pub struct Recorder {
    engine: Engine,
    rx: EventReceiver,
    _config: tempfile::TempDir,
    session: SessionId,
    /// Chemin absolu ouvert et son nom enregistré.
    path: String,
    file: String,
    /// Dossier des exports du scénario et chemins absolus de l'export du rapport et de celui de
    /// la vue (enregistrés par leur nom, [`EXPORT_FILE`], [`VIEW_FILE`]).
    _exports: tempfile::TempDir,
    export: String,
    view: String,
    calls: Vec<Value>,
    sessions: Vec<Event>,
    /// Indexations complètes, par session.
    index: Vec<Event>,
    /// Fins des tâches vues (toutes, requêtes différées comprises).
    finals: HashMap<JobId, JobInfo>,
    available: Vec<Event>,
    frames: BTreeMap<u64, Event>,
    /// Derniers états des clés fusionnées, par session (la clé du canal) : génération de la
    /// structure, compteurs du rapport, mode de décodage (piste du dernier service d'images).
    structure_changed: BTreeMap<u64, Event>,
    report_counts: BTreeMap<u64, Event>,
    decode_modes: BTreeMap<u64, Event>,
    /// Messages du cycle de vie, dans l'ordre.
    lifecycle: Vec<Event>,
    /// Retenue de l'export annulé du scénario.
    hold: Arc<Hold>,
    /// Réponses rendues différées puis résolues (relevé du déterminisme).
    pub deferred: usize,
    /// Origine du serveur local du scénario OTT, enregistrée [`HLS_SERVER`].
    server: Option<String>,
    /// Mode de preuve : avant chaque réponse bornée, la voie « requêtes » de la base est tenue
    /// [`STALL_MS`] (crochet `test_query`), si bien que la réponse est différée.
    stall: bool,
}

/// Nom du fichier de l'export du rapport du scénario.
const EXPORT_FILE: &str = "rapport.csv";
/// Nom du fichier de l'export de la vue du scénario.
const VIEW_FILE: &str = "structure.csv";

/// Durée pendant laquelle le mode de preuve tient la voie « requêtes » de la base.
const STALL_MS: u32 = 200;

impl Recorder {
    /// Démarre un moteur neuf (réglages et espace de travail temporaires).
    fn start(path: &Path, stall: bool) -> Recorder {
        let file = path
            .file_name()
            .and_then(|n| n.to_str())
            .expect("nom de fichier UTF-8")
            .to_owned();
        Recorder::start_as(path.to_str().expect("chemin UTF-8").to_owned(), file, stall)
    }

    /// Démarre un moteur neuf pour le contenu `path` (chemin ou URL), enregistré `file`.
    fn start_as(path: String, file: String, stall: bool) -> Recorder {
        let config = tempfile::tempdir().expect("dossier des réglages");
        let hold = Arc::new(Hold::default());
        let at = Arc::clone(&hold);
        let opts = EngineOptions {
            config_dir: Some(config.path().to_owned()),
            workspace: Some(Arc::new(
                Workspace::temporary().expect("espace de travail temporaire"),
            )),
            decoders: Arc::new(SoftwareFfmpeg(ma_ffmpeg::FfmpegFactory::default())),
            resolver: Arc::new(FsResolver),
            downloads_dir: None,
            versions: ma_engine::Versions::default(),
            test: TestHooks {
                export_point: Some(Arc::new(move |p| at.at(p))),
                serial_analyses: true,
                ..TestHooks::default()
            },
        };
        let (engine, rx) =
            Engine::start(opts).unwrap_or_else(|e| panic!("démarrage du moteur : {e:?}"));
        let exports = tempfile::tempdir().expect("dossier des exports");
        let in_exports = |name: &str| {
            exports
                .path()
                .join(name)
                .to_str()
                .expect("chemin UTF-8")
                .to_owned()
        };
        let (export, view) = (in_exports(EXPORT_FILE), in_exports(VIEW_FILE));
        Recorder {
            engine,
            rx,
            _config: config,
            session: SessionId(0),
            path,
            file,
            _exports: exports,
            export,
            view,
            calls: Vec::new(),
            sessions: Vec::new(),
            index: Vec::new(),
            finals: HashMap::new(),
            available: Vec::new(),
            frames: BTreeMap::new(),
            structure_changed: BTreeMap::new(),
            report_counts: BTreeMap::new(),
            decode_modes: BTreeMap::new(),
            lifecycle: Vec::new(),
            hold,
            deferred: 0,
            stall,
            server: None,
        }
    }

    /// Lit un événement (au plus `wait`) et garde les états finaux.
    fn pump(&mut self, wait: Duration) {
        let Some(e) = self.rx.recv_timeout(wait) else {
            return;
        };
        match &e {
            Event::Session { .. } => self.sessions.push(e),
            Event::IndexProgress { index, .. } if index.complete => self.index.push(e),
            Event::Job { job } if is_final(job.state) => {
                self.finals.insert(job.job, job.clone());
            }
            Event::AnalysisAvailable { .. } => self.available.push(e),
            Event::Frame { ticket, .. } => {
                self.frames.insert(ticket.0, e);
            }
            Event::StructureChanged { session, .. } => {
                self.structure_changed.insert(session.0, e);
            }
            Event::ReportCounts { session, .. } => {
                self.report_counts.insert(session.0, e);
            }
            Event::DecodeMode { session, .. } => {
                self.decode_modes.insert(session.0, e);
            }
            Event::Lifecycle { .. } => self.lifecycle.push(e),
            Event::Resync => panic!("file d'événements débordée pendant l'enregistrement"),
            _ => {}
        }
    }

    /// Lit les événements jusqu'à `done` (au plus [`STEP_WAIT`]).
    fn until(&mut self, what: &str, mut done: impl FnMut(&mut Recorder) -> bool) {
        let deadline = Instant::now() + STEP_WAIT;
        while !done(self) {
            assert!(
                Instant::now() < deadline,
                "{what} : pas fini en {STEP_WAIT:?}"
            );
            self.pump(Duration::from_millis(20));
        }
    }

    fn push(&mut self, method: &str, request: Value, outcome: Result<Value, ApiError>) {
        let mut call = serde_json::Map::new();
        call.insert("method".into(), Value::String(method.into()));
        call.insert("request".into(), request);
        match outcome {
            Ok(v) => call.insert("response".into(), v),
            Err(e) => call.insert("error".into(), json(&e)),
        };
        self.calls.push(Value::Object(call));
    }

    /// Appel d'une méthode à réponse directe, enregistré.
    fn call<R>(&mut self, req: R) -> Result<R::Response, ApiError>
    where
        R: EngineRequest + Serialize,
        R::Response: Serialize,
    {
        let request = json(&req);
        let out = req.call(&self.engine);
        self.push(
            R::METHOD,
            request,
            out.as_ref().map(json).map_err(Clone::clone),
        );
        out
    }

    /// Appel d'une méthode à réponse bornée ou différée, enregistré prêt.
    fn reply<R, T>(&mut self, req: R) -> Result<Reply<T>, ApiError>
    where
        R: EngineRequest<Response = Reply<T>> + Serialize,
        T: Serialize + DeserializeOwned,
    {
        let request = json(&req);
        let called = if self.stall {
            let (engine, session) = (&self.engine, self.session);
            std::thread::scope(|scope| {
                let (held, holding) = std::sync::mpsc::channel();
                scope.spawn(move || {
                    let _ = held.send(());
                    let _ = engine.test_query(session, STALL_MS);
                });
                let _ = holding.recv();
                // Laisse la requête de blocage prendre la voie.
                std::thread::sleep(Duration::from_millis(30));
                req.call(engine)
            })
        } else {
            req.call(&self.engine)
        };
        let out = match called {
            Ok(Reply::Deferred { session, job }) => {
                self.deferred += 1;
                self.until("requête différée", |r| r.finals.contains_key(&job));
                self.engine.job_result(session, job).map(|a| {
                    let text = serde_json::to_string(&a.value).expect("sérialisation");
                    let carried: Carried<T> =
                        serde_json::from_str(&text).expect("résultat de la méthode");
                    Reply::Ready {
                        session,
                        value: carried.value,
                    }
                })
            }
            other => other,
        };
        self.push(
            R::METHOD,
            request,
            out.as_ref().map(json).map_err(Clone::clone),
        );
        out
    }

    /// Indexation complète de la session courante reçue.
    fn indexed(&self) -> bool {
        let s = self.session;
        self.index
            .iter()
            .any(|e| matches!(e, Event::IndexProgress { session, .. } if *session == s))
    }

    /// Tâches de la session courante toutes finies.
    fn jobs_done(&self) -> bool {
        self.engine
            .jobs(self.session)
            .is_ok_and(|j| j.value.jobs.iter().all(|j| is_final(j.state)))
    }

    /// Indexation finie, analyses lancées et finies, leurs fins reçues ; ou laissées à la demande
    /// (contrôle vidéo d'un fMP4 distant), et annoncées. Les buffers attendent l'onglet Timing sans annonce.
    fn settled(&mut self) -> bool {
        let s = self.session;
        if !self.engine.session().file.is_some_and(|f| f.index.complete) || !self.indexed() {
            return false;
        }
        let Ok(jobs) = self.engine.jobs(s) else {
            return false;
        };
        if !jobs.value.jobs.iter().all(|j| is_final(j.state)) {
            return false;
        }
        let Ok(analyses) = self.engine.analyses(s) else {
            return false;
        };
        analyses.value.analyses.iter().all(|a| {
            !a.available
                || (a.wait.is_some()
                    && (a.kind == AnalysisKind::Buffers || !self.available.is_empty()))
                || a.current.is_some_and(|c| {
                    c.state != RunState::Running
                        && c.job.is_some_and(|j| self.finals.contains_key(&j))
                })
        })
    }

    /// Le scénario du contrat (voir la documentation du module).
    fn scenario(&mut self) {
        self.call(SessionRequest {})
            .expect("session avant l'ouverture");
        let mut settings = Settings::default();
        settings.ui.language = Language::Fr;
        settings.video.hw_decode = HwDecode::Off;
        settings.analysis.launch = LaunchPolicy::Always;
        self.call(SetSettingsRequest {
            settings,
            expected: None,
        })
        .expect("réglages");
        let path = self.path.clone();
        self.session = self
            .call(OpenRequest {
                path,
                format: None,
                remember: None,
            })
            .expect("ouverture");
        self.until("ouverture", |r| {
            r.sessions.iter().any(|e| {
                matches!(
                    e,
                    Event::Session {
                        state: ma_engine::api::SessionState::Ready,
                        ..
                    }
                )
            })
        });
        self.until("indexation et analyses", Recorder::settled);
        let session = self.session;
        let info = self.call(SessionRequest {}).expect("session");
        self.call(SettingsRequest {}).expect("réglages");
        self.call(JobsRequest { session }).expect("tâches");
        self.call(AnalysesRequest { session }).expect("analyses");
        let structure = self.reply(StructureRequest { session });
        let mut videos: Vec<u32> = info
            .file
            .expect("fichier ouvert")
            .videos
            .iter()
            .map(|v| v.video)
            .collect();
        videos.sort_unstable();
        for &video in &videos {
            self.video(video);
        }
        let _ = self.reply(TrDashboardRequest {
            session,
            pids: Vec::new(),
        });
        let _ = self.reply(TrHistogramRequest {
            session,
            indicator: TrIndicatorCode::Continuity,
            pid: None,
            pids: Vec::new(),
            points: 64,
        });
        let _ = self.reply(BitrateStatsRequest {
            session,
            window_ms: 1_000,
        });
        let _ = self.reply(BitrateSeriesRequest {
            session,
            pids: Vec::new(),
            points: 64,
            video: videos.first().copied(),
        });
        let page = self.reply(ReportPageRequest {
            session,
            filter: ReportFilter::default(),
            from: ReportFrom::Start,
            limit: 100,
        });
        let _ = self.reply(ReportCountsRequest {
            session,
            filter: ReportFilter::default(),
        });
        let _ = self.reply(ReportGroupsRequest {
            session,
            filter: ReportFilter::default(),
        });
        self.exports();
        let unknown = self.reply(FramesWindowRequest {
            session,
            video: 0xFFFF,
            mode: NavMode::All,
            pres_idx: 0,
            count: 64,
        });
        assert!(unknown.is_err(), "vidéo inconnue acceptée");
        self.extras(&videos, ready(structure).as_ref(), ready(page).as_ref());
    }

    /// Suite du scénario (revue finale de M5, couverture du contrat) : PCR, ligne du rapport
    /// vers son image et messages de l'image, saut, piste choisie, vignettes et leur attente,
    /// mode de décodage, une réponse différée gardée telle quelle et son `job_result`, un export
    /// annulé, une valeur ramenée aux bornes et le journal du cycle de vie ; puis les derniers
    /// états des clés fusionnées attendus.
    fn extras(&mut self, videos: &[u32], structure: Option<&Structure>, page: Option<&ReportPage>) {
        let session = self.session;
        if let Some(pid) = structure.and_then(|s| first_u64(&json(&s.root), "pcr_pid")) {
            let _ = self.reply(PcrInfoRequest {
                session,
                pid: u16::try_from(pid).expect("PID"),
                points: 16,
            });
        }
        if let Some(row) = page.and_then(|p| p.rows.first()) {
            let target = self.reply(ReportTargetRequest {
                session,
                seq: row.seq,
            });
            if let Ok(Reply::Ready {
                value: Some(frame), ..
            }) = target
            {
                let _ = self.reply(ReportOfFrameRequest {
                    session,
                    video: frame.video,
                    decode_idx: frame.decode_idx,
                    limit: 10,
                });
            }
        }
        let first = videos[0];
        let _ = self.call(GotoFrameRequest {
            session,
            video: first,
            pres_idx: 10,
        });
        let last = *videos.last().expect("une piste vidéo");
        self.call(SelectVideoRequest {
            session,
            video: last,
        })
        .expect("piste choisie");
        let tickets = self
            .call(RequestThumbnailsRequest {
                session,
                video: first,
                pres_idx: vec![0, 1],
                out_width: 160,
                out_height: 90,
            })
            .expect("vignettes")
            .value
            .tickets;
        for ticket in tickets {
            self.until("vignette", |r| r.frames.contains_key(&ticket.0));
            self.call(WaitFrameRequest {
                session,
                ticket,
                timeout_ms: 0,
            })
            .expect("vignette rendue");
        }
        self.call(DecodeModeRequest { session })
            .expect("mode de décodage");
        self.deferred_example();
        self.cancelled_export();
        // `jump_gops` hors bornes : ramené à 4, message `settings-clamped` au journal.
        // Écriture conditionnelle, comme celle de l'interface : sur les réglages lus.
        let read = self.engine.settings();
        let mut settings = read.clone();
        settings.video.jump_gops = 9;
        self.call(SetSettingsRequest {
            settings,
            expected: Some(read),
        })
        .expect("réglages");
        self.until("message du cycle de vie", |r| !r.lifecycle.is_empty());
        self.call(LifecycleRequest {}).expect("journal");
        self.until("derniers états", Recorder::merged_settled);
    }

    /// Réponse différée enregistrée telle quelle (la voie « requêtes » tenue [`STALL_MS`] : la
    /// page attend plus que `QUERY_BUDGET`), puis son résultat par `job_result`.
    fn deferred_example(&mut self) {
        self.deferred_example_of(ReportFilter::default());
    }

    /// [`Recorder::deferred_example`] sous `filter`.
    fn deferred_example_of(&mut self, filter: ReportFilter) {
        let session = self.session;
        let req = ReportPageRequest {
            session,
            filter,
            from: ReportFrom::Start,
            limit: 5,
        };
        let request = json(&req);
        let engine = &self.engine;
        let reply = std::thread::scope(|scope| {
            let (held, holding) = std::sync::mpsc::channel();
            scope.spawn(move || {
                let _ = held.send(());
                let _ = engine.test_query(session, STALL_MS);
            });
            let _ = holding.recv();
            std::thread::sleep(Duration::from_millis(30));
            req.call(engine)
        });
        let Ok(Reply::Deferred { job, .. }) = reply else {
            panic!("page non différée sous blocage de la voie : {reply:?}");
        };
        self.push(
            ReportPageRequest::METHOD,
            request,
            reply.as_ref().map(json).map_err(Clone::clone),
        );
        self.until("requête différée", |r| r.finals.contains_key(&job));
        self.call(JobResultRequest { session, job })
            .expect("résultat différé");
    }

    /// Export du rapport retenu après son compte, annulé par `cancel_job`, puis relâché : fin
    /// `Cancelled`, rien d'écrit.
    fn cancelled_export(&mut self) {
        let session = self.session;
        self.hold.arm();
        let export = ReportExport {
            path: self.export.clone(),
            format: ExportFormat::Csv,
            filter: ReportFilter::default(),
            lang: None,
        };
        let job = self
            .call(ExportReportRequest { session, export })
            .expect("export")
            .value
            .job;
        self.hold.wait_reached();
        self.call(CancelJobRequest { session, job })
            .expect("annulation");
        self.hold.release();
        self.until("export annulé", |r| r.finals.contains_key(&job));
        assert_eq!(
            self.finals[&job].state,
            JobState::Cancelled,
            "export annulé"
        );
    }

    /// Derniers états des clés fusionnées de la session courante reçus : compteurs du rapport
    /// et mode de décodage égaux à leurs lectures, génération de la structure aussi.
    fn merged_settled(&mut self) -> bool {
        let s = self.session;
        let Ok(Reply::Ready { value: counts, .. }) =
            self.engine.report_counts(s, ReportFilter::default())
        else {
            return false;
        };
        if !matches!(self.report_counts.get(&s.0),
            Some(Event::ReportCounts { counts: c, .. }) if *c == counts)
        {
            return false;
        }
        let Ok(mode) = self.engine.decode_mode(s) else {
            return false;
        };
        let mode_ok = match self.decode_modes.get(&s.0) {
            Some(Event::DecodeMode { mode: m, .. }) => *m == mode.value,
            // Aucune image demandée : aucun mode publié.
            None => mode.value == ma_engine::api::DecodeModeName::Unknown,
            Some(_) => false,
        };
        if !mode_ok {
            return false;
        }
        match self.engine.structure(s) {
            Ok(Reply::Ready { value, .. }) => match self.structure_changed.get(&s.0) {
                Some(Event::StructureChanged { generation, .. }) => *generation == value.generation,
                None => value.generation == 0,
                Some(_) => false,
            },
            _ => false,
        }
    }

    /// Exports du scénario : rapport entier, puis structure, en CSV ; chacun attendu jusqu'à sa
    /// fin `Done`.
    fn exports(&mut self) {
        let session = self.session;
        let export = ReportExport {
            path: self.export.clone(),
            format: ExportFormat::Csv,
            filter: ReportFilter::default(),
            lang: None,
        };
        let job = self
            .call(ExportReportRequest { session, export })
            .expect("export")
            .value
            .job;
        self.until("export", |r| r.finals.contains_key(&job));
        assert_eq!(self.finals[&job].state, JobState::Done, "export");
        let export = ViewExport {
            path: self.view.clone(),
            format: ExportFormat::Csv,
            view: ExportedView::Structure,
            lang: None,
        };
        let job = self
            .call(ExportViewRequest { session, export })
            .expect("export de la vue")
            .value
            .job;
        self.until("export de la vue", |r| r.finals.contains_key(&job));
        assert_eq!(self.finals[&job].state, JobState::Done, "export de la vue");
    }

    /// Suite de [`ON_DEMAND`] : réouverture en `OnDemand`, analyses disponibles, lancées à la
    /// demande.
    fn on_demand(&mut self) {
        let session = self.session;
        self.call(CloseRequest { session }).expect("fermeture");
        let mut settings = self.engine.settings();
        settings.analysis.launch = LaunchPolicy::OnDemand;
        self.call(SetSettingsRequest {
            settings,
            expected: None,
        })
        .expect("réglages");
        let path = self.path.clone();
        self.session = self
            .call(OpenRequest {
                path,
                format: None,
                remember: None,
            })
            .expect("réouverture");
        let session = self.session;
        self.until("analyses disponibles", |r| {
            r.available
                .iter()
                .any(|e| matches!(e, Event::AnalysisAvailable { session: s, .. } if *s == session))
        });
        self.until("indexation", |r| r.indexed() && r.jobs_done());
        self.call(AnalysesRequest { session }).expect("analyses");
        self.call(StartAnalysisRequest {
            session,
            kinds: vec![AnalysisKind::Syntax],
        })
        .expect("analyse à la demande");
        self.until("analyse à la demande", Recorder::settled);
        self.call(AnalysesRequest { session }).expect("analyses");
        self.call(JobsRequest { session }).expect("tâches");
        self.until("derniers états", Recorder::merged_settled);
    }

    /// Requêtes d'une piste vidéo.
    fn video(&mut self, video: u32) {
        let session = self.session;
        for mode in [NavMode::All, NavMode::Rap] {
            let _ = self.reply(FramesWindowRequest {
                session,
                video,
                mode,
                pres_idx: 0,
                count: 64,
            });
        }
        for pres_idx in [0, 10] {
            let _ = self.call(NavTargetsRequest {
                session,
                video,
                mode: NavMode::All,
                pres_idx,
            });
        }
        let request = FrameRequest {
            video,
            pres_idx: 0,
            region: None,
            out_width: 640,
            out_height: 360,
        };
        let ticket = self
            .call(RequestFrameRequest { session, request })
            .expect("demande d'image")
            .value;
        self.until("image 0", |r| r.frames.contains_key(&ticket.0));
        let ready = matches!(
            &self.frames[&ticket.0],
            Event::Frame {
                outcome: FrameOutcome::Ready { .. },
                ..
            }
        );
        assert!(ready, "image 0 de {video} non rendue");
        for decode_idx in [0, 1] {
            let _ = self.reply(SyntaxFrameRequest {
                session,
                video,
                decode_idx,
            });
            let _ = self.reply(FrameDataRequest {
                session,
                video,
                decode_idx,
            });
        }
        let _ = self.reply(SeqStatsRequest { session, video });
        let _ = self.reply(VideoSequencesRequest { session, video });
        let _ = self.reply(VideoSheetRequest {
            session,
            video,
            sequence: 0,
        });
        self.timing(video);
        let _ = self.reply(AlignmentRequest {
            session,
            video,
            pres_idx: 0,
        });
    }

    /// Onglet Timing ouvert sur une vidéo : vue des analyses finies (sa demande les lance, buffers de la vidéo
    /// choisie compris), courbes de tout l'axe, horodatages de la 1re image.
    fn timing(&mut self, video: u32) {
        let session = self.session;
        let _ = self.engine.timing_view(session, video, true);
        self.until("timing", Recorder::settled);
        let view = self.reply(TimingViewRequest {
            session,
            video,
            opened: true,
        });
        let to = ready(view).map_or(0, |v| v.duration).max(1);
        let _ = self.reply(TimingSeriesRequest {
            session,
            query: SeriesQuery {
                video,
                audio: None,
                curves: vec![CurveName::Margin, CurveName::Cadence, CurveName::Av],
                from: 0,
                to,
                points: 60,
                cpb: None,
            },
        });
        let _ = self.reply(TimingPictureRequest {
            session,
            video,
            decode_idx: 0,
            eb_delay: false,
        });
    }

    /// Contrôle du manifeste de la session courante fini.
    fn control_done(&self) -> bool {
        self.engine.analyses(self.session).is_ok_and(|a| {
            a.value
                .analyses
                .iter()
                .filter(|a| a.kind == AnalysisKind::Manifest)
                .all(|a| a.current.is_some_and(|c| c.state != RunState::Running))
        })
    }

    /// Requêtes OTT : variantes, segments, événements, marques, textes des `playlists`, alignement.
    fn ott_queries(&mut self, playlists: &[ManifestRef]) {
        let session = self.session;
        let _ = self.reply(VariantsRequest { session });
        let _ = self.reply(SegmentsRequest {
            session,
            from: 0,
            count: 10,
        });
        let _ = self.reply(SegmentDetailRequest {
            session,
            segment: 1,
        });
        let _ = self.reply(EventsRequest {
            session,
            from: 1,
            count: 50,
            segment: None,
            order: None,
            at_seq: None,
        });
        let _ = self.reply(OttMarksRequest {
            session,
            buckets: 100,
        });
        for &playlist in playlists {
            let _ = self.reply(ManifestTextRequest {
                session,
                playlist,
                original: None,
            });
        }
        let _ = self.reply(SegmentAlignmentRequest {
            session,
            from: 0,
            count: 10,
        });
    }

    /// Le scénario OTT sur le maître HLS `url`.
    fn scenario_hls(&mut self, url: &str) {
        self.scenario_ott(url, |r| {
            r.ott_queries(&[ManifestRef::Master, ManifestRef::Variant { variant: 0 }]);
        });
    }

    /// Le scénario OTT sur le MPD `url`, avec les segments calculés de deux variantes.
    fn scenario_dash(&mut self, url: &str) {
        self.scenario_ott(url, |r| {
            r.ott_queries(&[ManifestRef::Master]);
            let session = r.session;
            let _ = r.reply(ManifestCountsRequest {
                session,
                playlist: ManifestRef::Master,
            });
            for variant in [0, 1] {
                let _ = r.reply(ComputedSegmentsRequest {
                    session,
                    variant,
                    from: 0,
                    count: 10,
                    rendition: None,
                });
            }
        });
    }

    /// Le scénario OTT (voir la documentation du module) sur le manifeste `url`, dont les requêtes
    /// propres au format sont `queries`.
    fn scenario_ott(&mut self, url: &str, queries: impl FnOnce(&mut Self)) {
        self.call(SessionRequest {})
            .expect("session avant l'ouverture");
        let mut settings = Settings::default();
        settings.ui.language = Language::Fr;
        settings.video.hw_decode = HwDecode::Off;
        settings.analysis.launch = LaunchPolicy::Always;
        self.call(SetSettingsRequest {
            settings,
            expected: None,
        })
        .expect("réglages");
        self.session = self
            .call(OpenUrlRequest {
                url: url.to_owned(),
            })
            .expect("ouverture de l'URL");
        self.until("ouverture", |r| {
            r.sessions.iter().any(|e| {
                matches!(
                    e,
                    Event::Session {
                        state: ma_engine::api::SessionState::Ready,
                        ..
                    }
                )
            })
        });
        self.until("indexation et analyses", Recorder::settled);
        self.until("contrôle du manifeste", |r| r.control_done());
        let session = self.session;
        let info = self.call(SessionRequest {}).expect("session");
        self.call(SettingsRequest {}).expect("réglages");
        self.call(JobsRequest { session }).expect("tâches");
        self.call(AnalysesRequest { session }).expect("analyses");
        let _ = self.reply(StructureRequest { session });
        let video = info
            .file
            .expect("variante ouverte")
            .videos
            .first()
            .map(|v| v.video)
            .expect("une piste vidéo");
        // Piste vidéo de la variante : fenêtre d'images et données d'image (segment, événements),
        // sans arbres de syntaxe (déjà enregistrés sur `ts_ref`, taille des enregistrements).
        let _ = self.reply(FramesWindowRequest {
            session,
            video,
            mode: NavMode::All,
            pres_idx: 0,
            count: 64,
        });
        for decode_idx in [0, 1] {
            let _ = self.reply(FrameDataRequest {
                session,
                video,
                decode_idx,
            });
        }
        // Image 0 décodée depuis l'espace de travail (mode de décodage publié).
        let request = FrameRequest {
            video,
            pres_idx: 0,
            region: None,
            out_width: 640,
            out_height: 360,
        };
        let ticket = self
            .call(RequestFrameRequest { session, request })
            .expect("demande d'image")
            .value;
        self.until("image 0", |r| r.frames.contains_key(&ticket.0));
        queries(self);
        let _ = self.reply(ReportCountsRequest {
            session,
            filter: ReportFilter::default(),
        });
        self.call(DecodeModeRequest { session })
            .expect("mode de décodage");
        self.deferred_example_of(ReportFilter {
            families: vec![ma_engine::api::FamilyName::Tr101290],
            ..ReportFilter::default()
        });
        let read = self.engine.settings();
        let mut settings = read.clone();
        settings.video.jump_gops = 9;
        self.call(SetSettingsRequest {
            settings,
            expected: Some(read),
        })
        .expect("réglages");
        self.until("message du cycle de vie", |r| !r.lifecycle.is_empty());
        self.call(LifecycleRequest {}).expect("journal");
        self.until("derniers états", Recorder::merged_settled);
    }

    /// Page de boîtes rendue par `boxes` (prête), sinon `None`.
    fn box_page(&mut self, scope: BoxScopeRef, path: Vec<u32>) -> Option<BoxPage> {
        let session = self.session;
        match self.reply(BoxesRequest {
            session,
            scope,
            path,
            from: None,
        }) {
            Ok(Reply::Ready { value, .. }) => Some(value),
            _ => None,
        }
    }

    /// Requêtes MP4 du scénario MP4 : résumé, boîtes, détail, octets ; fMP4 : fragments.
    fn mp4_queries(&mut self, fragmented: bool) {
        let session = self.session;
        let _ = self.reply(Mp4SummaryRequest { session });
        let path_of = |page: &BoxPage, kind: &str| {
            page.boxes
                .iter()
                .find(|b| b.kind == kind)
                .map(|b| b.path.clone())
        };
        let file = BoxScopeRef::File;
        let top = self.box_page(file, Vec::new()).expect("premier niveau");
        if let Some(moov) = path_of(&top, "moov") {
            let inner = self.box_page(file, moov).expect("filles du moov");
            if let Some(mvhd) = path_of(&inner, "mvhd") {
                let _ = self.reply(BoxDetailRequest {
                    session,
                    scope: file,
                    path: mvhd,
                    from: 0,
                    count: 10,
                });
            }
        }
        if let Some(ftyp) = path_of(&top, "ftyp") {
            let _ = self.reply(BoxBytesRequest {
                session,
                scope: file,
                path: ftyp,
                from: 0,
                len: 64,
            });
        }
        // Onglet Boîtes (Tâche 17b) : carte le long du `moov`, « Aller à » son offset, recherche
        // des `trak`, groupes, entrelacement (MP4) ou frise (fMP4).
        if let Some(moov) = path_of(&top, "moov") {
            let offset = top.boxes[moov[0] as usize].offset;
            let _ = self.reply(BoxMapRequest {
                session,
                scope: file,
                path: moov,
            });
            let _ = self.reply(BoxGotoRequest {
                session,
                scope: file,
                target: BoxTarget::Offset { offset: offset + 9 },
            });
        }
        let _ = self.reply(BoxSearchRequest {
            session,
            scope: file,
            kind: Some("trak".to_owned()),
            with_message: false,
            from: 0,
        });
        let _ = self.reply(BoxGroupsRequest {
            session,
            scope: file,
            group: None,
        });
        if !fragmented {
            let _ = self.reply(InterleaveRequest { session });
            return;
        }
        let _ = self.reply(FragmentTimelineRequest {
            session,
            from_s: None,
            to_s: Some(2.0),
        });
        let _ = self.reply(SegmentsRequest {
            session,
            from: 0,
            count: 10,
        });
        let _ = self.reply(SegmentDetailRequest {
            session,
            segment: 1,
        });
        let seg = BoxScopeRef::Segment { index: 1 };
        let top = self.box_page(seg, Vec::new()).expect("boîtes du fragment");
        let Some(moof) = path_of(&top, "moof") else {
            return;
        };
        let moof_page = self.box_page(seg, moof).expect("filles du moof");
        let Some(traf) = path_of(&moof_page, "traf") else {
            return;
        };
        let traf_page = self.box_page(seg, traf).expect("filles de la traf");
        if let Some(trun) = path_of(&traf_page, "trun") {
            let _ = self.reply(BoxDetailRequest {
                session,
                scope: seg,
                path: trun,
                from: 0,
                count: 10,
            });
        }
    }

    /// Début des scénarios courts : session, réglages, ouverture, fin de l'indexation et des analyses, état et
    /// structure ; rend la première piste vidéo.
    fn opened(&mut self) -> u32 {
        self.call(SessionRequest {})
            .expect("session avant l'ouverture");
        let mut settings = Settings::default();
        settings.ui.language = Language::Fr;
        settings.video.hw_decode = HwDecode::Off;
        settings.analysis.launch = LaunchPolicy::Always;
        self.call(SetSettingsRequest {
            settings,
            expected: None,
        })
        .expect("réglages");
        let path = self.path.clone();
        self.session = self
            .call(OpenRequest {
                path,
                format: None,
                remember: None,
            })
            .expect("ouverture");
        self.until("ouverture", |r| {
            r.sessions.iter().any(|e| {
                matches!(
                    e,
                    Event::Session {
                        state: ma_engine::api::SessionState::Ready,
                        ..
                    }
                )
            })
        });
        self.until("indexation et analyses", Recorder::settled);
        let session = self.session;
        let info = self.call(SessionRequest {}).expect("session");
        self.call(SettingsRequest {}).expect("réglages");
        self.call(JobsRequest { session }).expect("tâches");
        self.call(AnalysesRequest { session }).expect("analyses");
        let _ = self.reply(StructureRequest { session });
        info.file
            .expect("fichier ouvert")
            .videos
            .first()
            .map(|v| v.video)
            .expect("une piste vidéo")
    }

    /// Fin des scénarios courts : mode de décodage, exemple différé, valeur ramenée aux bornes, cycle de vie.
    fn closing(&mut self) {
        let session = self.session;
        self.call(DecodeModeRequest { session })
            .expect("mode de décodage");
        self.deferred_example_of(ReportFilter::default());
        let read = self.engine.settings();
        let mut settings = read.clone();
        settings.video.jump_gops = 9;
        self.call(SetSettingsRequest {
            settings,
            expected: Some(read),
        })
        .expect("réglages");
        self.until("message du cycle de vie", |r| !r.lifecycle.is_empty());
        self.call(LifecycleRequest {}).expect("journal");
        self.until("derniers états", Recorder::merged_settled);
    }

    /// Le scénario des images perdues (voir la documentation du module).
    fn scenario_lost(&mut self) {
        let video = self.opened();
        let session = self.session;
        let window = self.reply(FramesWindowRequest {
            session,
            video,
            mode: NavMode::All,
            pres_idx: 0,
            count: 128,
        });
        let items = ready(window).expect("images").items;
        let lost: Vec<_> = items.iter().filter(|i| i.lost.is_some()).collect();
        assert_eq!(lost.len(), 4, "images perdues");
        for item in &lost {
            let (pres_idx, decode_idx) = (item.pres_idx, item.decode_idx);
            let _ = self.call(NavTargetsRequest {
                session,
                video,
                mode: NavMode::All,
                pres_idx,
            });
            let _ = self.reply(SyntaxFrameRequest {
                session,
                video,
                decode_idx,
            });
            let _ = self.reply(FrameDataRequest {
                session,
                video,
                decode_idx,
            });
            let _ = self.reply(AlignmentRequest {
                session,
                video,
                pres_idx,
            });
        }
        // Une saine, celle dont le début est perdu, et la première qui en dépend.
        let intra = lost[1].pres_idx;
        for pres_idx in [intra - 1, intra, intra + 1] {
            let request = FrameRequest {
                video,
                pres_idx,
                region: None,
                out_width: 640,
                out_height: 360,
            };
            let ticket = self
                .call(RequestFrameRequest { session, request })
                .expect("demande d'image")
                .value;
            self.until("image", |r| r.frames.contains_key(&ticket.0));
        }
        let page = self.reply(ReportPageRequest {
            session,
            filter: ReportFilter::default(),
            from: ReportFrom::Start,
            limit: 100,
        });
        let rows = ready(page).expect("rapport").rows;
        let said = ["ts-picture-", "ts-capture-starts-mid-picture"];
        for row in rows {
            if !said.iter().any(|id| row.description.id.starts_with(id)) {
                continue;
            }
            let seq = row.seq;
            let _ = self.reply(ReportTargetRequest { session, seq });
            let frame = row.frame.expect("image du message");
            let _ = self.reply(ReportOfFrameRequest {
                session,
                video: frame.video,
                decode_idx: frame.decode_idx,
                limit: 10,
            });
        }
        let _ = self.reply(ReportCountsRequest {
            session,
            filter: ReportFilter::default(),
        });
        self.closing();
    }

    /// Le scénario MP4 (voir la documentation du module).
    fn scenario_mp4(&mut self, fragmented: bool) {
        let video = self.opened();
        let session = self.session;
        let _ = self.reply(FramesWindowRequest {
            session,
            video,
            mode: NavMode::All,
            pres_idx: 0,
            count: 10,
        });
        for decode_idx in [0, 1] {
            let _ = self.reply(FrameDataRequest {
                session,
                video,
                decode_idx,
            });
        }
        self.timing(video);
        let request = FrameRequest {
            video,
            pres_idx: 0,
            region: None,
            out_width: 640,
            out_height: 360,
        };
        let ticket = self
            .call(RequestFrameRequest { session, request })
            .expect("demande d'image")
            .value;
        self.until("image 0", |r| r.frames.contains_key(&ticket.0));
        self.mp4_queries(fragmented);
        let _ = self.reply(ReportCountsRequest {
            session,
            filter: ReportFilter::default(),
        });
        self.closing();
    }

    /// Événements gardés, regroupés : sessions dans l'ordre, indexation complète, fins des
    /// tâches hors requêtes (par tâche), analyses disponibles, images (par ticket).
    fn events(&self) -> Vec<Value> {
        let mut jobs: Vec<&JobInfo> = self
            .finals
            .values()
            .filter(|j| j.kind != JobKind::Query)
            .collect();
        jobs.sort_by_key(|j| j.job);
        let jobs = jobs.into_iter().map(|j| Event::Job { job: j.clone() });
        self.sessions
            .iter()
            .cloned()
            .chain(self.index.iter().cloned())
            .chain(self.structure_changed.values().cloned())
            .chain(self.report_counts.values().cloned())
            .chain(self.decode_modes.values().cloned())
            .chain(jobs)
            .chain(self.available.iter().cloned())
            .chain(self.lifecycle.iter().cloned())
            .chain(self.frames.values().cloned())
            .map(|e| json(&e))
            .collect()
    }

    /// Document normalisé (voir la documentation du module).
    fn finish(self) -> String {
        let mut doc = serde_json::Map::new();
        doc.insert("api_version".into(), Value::from(API_VERSION));
        doc.insert("file".into(), Value::String(self.file.clone()));
        doc.insert("calls".into(), Value::Array(self.calls.clone()));
        doc.insert("events".into(), Value::Array(self.events()));
        let mut doc = canonical(Value::Object(doc));
        // Scénario OTT : l'URL ouverte garde son chemin, origine remplacée plus bas.
        let mut paths = vec![
            (self.export.as_str(), EXPORT_FILE),
            (self.view.as_str(), VIEW_FILE),
        ];
        if self.server.is_none() {
            paths.push((self.path.as_str(), self.file.as_str()));
        }
        normalize(&mut doc, &paths, &mut Ids::default());
        if let Some(origin) = &self.server {
            replace_origin(&mut doc, origin);
        }
        to_text(&doc)
    }
}

/// Valeur d'une réponse prête.
fn ready<T>(r: Result<Reply<T>, ApiError>) -> Option<T> {
    match r {
        Ok(Reply::Ready { value, .. }) => Some(value),
        _ => None,
    }
}

/// Premier entier de la clé `key` dans `v` (parcours en profondeur, ordre du document).
fn first_u64(v: &Value, key: &str) -> Option<u64> {
    match v {
        Value::Array(items) => items.iter().find_map(|i| first_u64(i, key)),
        Value::Object(map) => map.iter().find_map(|(k, x)| {
            if k == key {
                x.as_u64()
            } else {
                first_u64(x, key)
            }
        }),
        _ => None,
    }
}

fn scalar(v: &Value) -> bool {
    !matches!(v, Value::Array(_) | Value::Object(_))
}

/// Tableau ou objet dont tous les éléments sont des scalaires (écrit sur une ligne).
fn flat(v: &Value) -> bool {
    match v {
        Value::Array(items) => items.iter().all(scalar),
        Value::Object(map) => map.values().all(scalar),
        _ => true,
    }
}

fn scalar_text(v: &Value) -> String {
    serde_json::to_string(v).expect("sérialisation d'un scalaire")
}

fn write_value(out: &mut String, v: &Value, depth: usize) {
    let pad = |out: &mut String, depth: usize| out.push_str(&"  ".repeat(depth));
    match v {
        Value::Array(items) if items.is_empty() => out.push_str("[]"),
        Value::Object(map) if map.is_empty() => out.push_str("{}"),
        Value::Array(items) if flat(v) => {
            let parts: Vec<String> = items.iter().map(scalar_text).collect();
            out.push('[');
            out.push_str(&parts.join(", "));
            out.push(']');
        }
        Value::Object(map) if flat(v) => {
            let parts: Vec<String> = map
                .iter()
                .map(|(k, x)| {
                    format!(
                        "{}: {}",
                        scalar_text(&Value::String(k.clone())),
                        scalar_text(x)
                    )
                })
                .collect();
            out.push('{');
            out.push_str(&parts.join(", "));
            out.push('}');
        }
        Value::Array(items) => {
            out.push_str("[\n");
            for (i, item) in items.iter().enumerate() {
                pad(out, depth + 1);
                write_value(out, item, depth + 1);
                out.push_str(if i + 1 < items.len() { ",\n" } else { "\n" });
            }
            pad(out, depth);
            out.push(']');
        }
        Value::Object(map) => {
            out.push_str("{\n");
            for (i, (k, x)) in map.iter().enumerate() {
                pad(out, depth + 1);
                out.push_str(&scalar_text(&Value::String(k.clone())));
                out.push_str(": ");
                write_value(out, x, depth + 1);
                out.push_str(if i + 1 < map.len() { ",\n" } else { "\n" });
            }
            pad(out, depth);
            out.push('}');
        }
        _ => out.push_str(&scalar_text(v)),
    }
}

/// `v`, clés de chaque objet triées (ordre canonique, quelle que soit la `Map` de `serde_json`).
fn canonical(v: Value) -> Value {
    match v {
        Value::Array(items) => Value::Array(items.into_iter().map(canonical).collect()),
        Value::Object(map) => {
            let sorted: BTreeMap<String, Value> = map.into_iter().collect();
            Value::Object(sorted.into_iter().map(|(k, x)| (k, canonical(x))).collect())
        }
        other => other,
    }
}

/// Texte d'un enregistrement : JSON indenté de 2 espaces, clés triées, un tableau ou un objet de
/// scalaires sur une seule ligne (les arbres de syntaxe restent lisibles et les enregistrements
/// sous 2 Mo), fin de ligne finale.
#[must_use]
pub fn to_text(doc: &Value) -> String {
    let mut out = String::new();
    write_value(&mut out, &canonical(doc.clone()), 0);
    out.push('\n');
    out
}

/// Numéros donnés aux sessions et aux tâches, par première apparition.
#[derive(Default)]
struct Ids {
    sessions: HashMap<u64, u64>,
    jobs: HashMap<u64, u64>,
}

/// Renumérote `id` (première apparition ⇒ numéro suivant).
fn renumber(id: &mut Value, seen: &mut HashMap<u64, u64>) {
    if let Some(n) = id.as_u64() {
        let next = seen.len() as u64 + 1;
        *id = Value::from(*seen.entry(n).or_insert(next));
    }
}

/// Normalise en place, dans l'ordre du document trié : chemins absolus ⇒ noms (`paths` :
/// chemin, nom), `session` (et la réponse d'`open`), `job` et les listes `jobs` d'identifiants
/// renumérotés.
fn normalize(v: &mut Value, paths: &[(&str, &str)], ids: &mut Ids) {
    match v {
        Value::String(s) => {
            if let Some((_, name)) = paths.iter().find(|(p, _)| s == p) {
                (*name).clone_into(s);
            }
        }
        Value::Array(items) => {
            for item in items {
                normalize(item, paths, ids);
            }
        }
        Value::Object(map) => {
            let open = map
                .get("method")
                .and_then(Value::as_str)
                .is_some_and(|m| m == OpenRequest::METHOD || m == OpenUrlRequest::METHOD);
            for (key, value) in map.iter_mut() {
                match (key.as_str(), &mut *value) {
                    ("session", Value::Number(_)) => renumber(value, &mut ids.sessions),
                    ("response", Value::Number(_)) if open => renumber(value, &mut ids.sessions),
                    ("job", Value::Number(_)) => renumber(value, &mut ids.jobs),
                    ("jobs", Value::Array(list)) if list.iter().all(Value::is_u64) => {
                        for id in list {
                            renumber(id, &mut ids.jobs);
                        }
                    }
                    _ => normalize(value, paths, ids),
                }
            }
        }
        _ => {}
    }
}

/// Enregistre le scénario sur le fichier `path` ; rend le document et le nombre de réponses
/// différées résolues. `stall` : mode de preuve (réponses bornées différées, voir
/// [`Recorder`]) ; le document doit être le même.
#[must_use]
pub fn record(path: &Path, stall: bool) -> (String, usize) {
    let mut r = Recorder::start(path, stall);
    r.scenario();
    if r.file == ma_testkit::manifest(ON_DEMAND).file {
        r.on_demand();
    }
    let deferred = r.deferred;
    (r.finish(), deferred)
}

/// Enregistre le scénario MP4 (voir la documentation du module) sur le fichier `name` du
/// corpus généré ([`MP4_RECORDED`]).
#[must_use]
pub fn record_mp4(name: &str) -> String {
    let mut r = Recorder::start(&ma_testkit::corpus_file(name), false);
    r.scenario_mp4(name == "fmp4_ref");
    r.finish()
}

/// Flux du scénario [`LOST`] : la capture commence au milieu de l'image 5 ; le début de l'image 50 (I) est perdu,
/// son en-tête de PES restant ; les images 85 et 86 le sont entières.
fn lost_stream() -> Vec<u8> {
    use ma_testkit::cut::{cut_before, drop_packets, picture_map, split_heads};
    use ma_testkit::tstd_mux::VIDEO_PID;
    let ts = std::fs::read(ma_testkit::corpus_file(LOST_BASE)).expect("corpus généré");
    let ts = split_heads(&ts, VIDEO_PID);
    let map = picture_map(&ts, VIDEO_PID);
    let intra = &map[50];
    assert_eq!(intra.kind, 'I');
    let slice = intra.packets.iter().position(|&n| n == intra.first_slice);
    let mut gone = intra.packets[1..=slice.expect("début de tranche")].to_vec();
    let pair = map[85..87].iter().flat_map(|p| p.packets.iter().copied());
    gone.extend(pair);
    // Paquets d'avant la première perte : mêmes numéros dans le flux amputé.
    let first = &map[5].packets;
    cut_before(&drop_packets(&ts, &gone), first[first.len() / 2])
}

/// Enregistre le scénario des images perdues sur le flux amputé.
///
/// # Panics
/// Corpus généré absent.
#[must_use]
pub fn record_lost() -> String {
    let dir = tempfile::tempdir().expect("dossier du flux amputé");
    let path = dir.path().join(format!("{LOST}.ts"));
    std::fs::write(&path, lost_stream()).expect("flux amputé");
    let mut r = Recorder::start(&path, false);
    r.scenario_lost();
    r.finish()
}

/// Remplace l'origine `origin` (début de chaîne) par [`HLS_SERVER`] dans toutes les chaînes.
fn replace_origin(v: &mut Value, origin: &str) {
    match v {
        Value::String(s) => {
            if let Some(rest) = s.strip_prefix(origin) {
                *s = format!("{HLS_SERVER}{rest}");
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|i| replace_origin(i, origin)),
        Value::Object(map) => map.values_mut().for_each(|x| replace_origin(x, origin)),
        _ => {}
    }
}

/// Enregistre le scénario OTT : fixture HLS d'une variante (`ts_ref` en 3 segments, 1280 × 720)
/// servie par un serveur HTTP local le temps de l'enregistrement.
#[must_use]
pub fn record_hls() -> String {
    use ma_testkit::hls::{HlsFixture, HlsSpec};
    let mut spec = HlsSpec::new("ts_ref", 1, 3);
    spec.variants[0].resolution = Some((1280, 720));
    let fx = HlsFixture::build(&spec);
    let server = ma_testkit::http::TestServer::start(fx.dir().to_owned());
    let (mut r, url) = served(&server, fx.master(), HLS_FILE);
    r.scenario_hls(&url);
    r.finish()
}

/// Enregistre le scénario DASH : [`DASH`], servi par un serveur HTTP local le temps de
/// l'enregistrement.
///
/// # Panics
/// Corpus généré absent.
#[must_use]
pub fn record_dash() -> String {
    let mpd = ma_testkit::corpus_file(DASH);
    let dir = mpd.parent().expect("dossier du MPD").to_owned();
    let server = ma_testkit::http::TestServer::start(dir);
    let (mut r, url) = served(&server, DASH_FILE, DASH_FILE);
    r.scenario_dash(&url);
    r.finish()
}

/// Enregistreur du manifeste `path` de `server`, enregistré sous le nom `file`, et son URL.
fn served(server: &ma_testkit::http::TestServer, path: &str, file: &str) -> (Recorder, String) {
    let url = server.url(path);
    let mut origin = url.clone();
    origin.set_path("");
    let mut r = Recorder::start_as(url.as_str().to_owned(), file.to_owned(), false);
    r.server = Some(origin.as_str().trim_end_matches('/').to_owned());
    (r, url.as_str().to_owned())
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// `record_mock [--out <dossier>] [--only <nom>] [--stall]` (`--stall` : mode de preuve).
fn main() {
    let mut out = repo_root().join("contract/recordings");
    let mut only: Option<String> = None;
    let mut stall = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--out" => out = PathBuf::from(args.next().expect("--out <dossier>")),
            "--only" => only = Some(args.next().expect("--only <nom>")),
            "--stall" => stall = true,
            other => panic!("argument inconnu : {other} (--out <dossier>, --only <nom>, --stall)"),
        }
    }
    if let Some(name) = &only {
        assert!(
            RECORDED.contains(&name.as_str())
                || MP4_RECORDED.contains(&name.as_str())
                || [LOST, HLS, DASH].contains(&name.as_str()),
            "{name} n'est pas enregistré ({RECORDED:?}, {MP4_RECORDED:?}, {LOST}, {HLS}, {DASH})"
        );
    }
    std::fs::create_dir_all(&out).expect("dossier de sortie");
    for name in RECORDED {
        if only.as_deref().is_some_and(|o| o != name) {
            continue;
        }
        let (text, deferred) = record(&ma_testkit::corpus_file(name), stall);
        let dest = out.join(format!("{name}.json"));
        std::fs::write(&dest, &text).expect("écriture de l'enregistrement");
        println!(
            "{} : {} octets ({deferred} réponse(s) différée(s) résolue(s))",
            dest.display(),
            text.len()
        );
    }
    for name in MP4_RECORDED {
        if only.as_deref().is_some_and(|o| o != name) {
            continue;
        }
        let text = record_mp4(name);
        let dest = out.join(format!("{name}.json"));
        std::fs::write(&dest, &text).expect("écriture de l'enregistrement");
        println!("{} : {} octets", dest.display(), text.len());
    }
    for name in [LOST, HLS, DASH] {
        if only.as_deref().is_some_and(|o| o != name) {
            continue;
        }
        let text = match name {
            LOST => record_lost(),
            HLS => record_hls(),
            _ => record_dash(),
        };
        let dest = out.join(format!("{name}.json"));
        std::fs::write(&dest, &text).expect("écriture de l'enregistrement");
        println!("{} : {} octets", dest.display(), text.len());
    }
}
