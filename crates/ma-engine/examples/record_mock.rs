//! Enregistreur du mock de M6 (D8) : rejoue le scénario du contrat sur des fichiers du corpus
//! **généré** et écrit `contract/recordings/<nom>.json`. Lancé par `cargo xtask mock record`
//! (`--check` compare aux fichiers commités) ; le test `recordings` rejoue `ts_ref` par ce même
//! code.
//!
//! Scénario (identique pour chaque fichier) : réglages (décodage logiciel, analyses lancées
//! toujours, langue `fr`), ouverture jusqu'à `Ready`, fin de l'indexation et des analyses ; puis
//! `session`, `settings`, `jobs`, `analyses`, `structure` ; pour chaque vidéo `frames_window`
//! (toutes, RAP), `nav_targets` (images 0 et 10), `request_frame` (image 0, 640 × 360) et son
//! `Event::Frame`, `syntax_frame` et `frame_data` des images 0 et 1, `seq_stats`, `alignment` ;
//! puis `tr_dashboard`, `tr_histogram` (« 1.4 »), `bitrate_stats`, `bitrate_series`,
//! `report_page`, `report_counts`, `report_groups` et une requête en erreur (vidéo inconnue).
//!
//! Déterminisme : une réponse `Deferred` est résolue (`job_result`, après la fin de sa tâche) et
//! enregistrée `Ready` ; seuls les états finaux des événements sont gardés (sessions dans l'ordre,
//! indexation complète, fins des tâches hors requêtes par tâche, analyses disponibles, images par
//! ticket), regroupés dans cet ordre. Normalisation : session ⇒ 1, tâches renumérotées 1, 2, 3…
//! dans l'ordre de première apparition, chemin du fichier réduit à son nom ; texte par
//! [`to_text`].

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ma_core::Codec;
use ma_decode::{DecodeError, Decoder, DecoderFactory, ModePref};
use ma_engine::api::{
    API_VERSION, AlignmentRequest, AnalysesRequest, ApiError, BitrateSeriesRequest,
    BitrateStatsRequest, EngineRequest, Event, FrameDataRequest, FrameOutcome, FrameRequest,
    FramesWindowRequest, HwDecode, JobId, JobInfo, JobKind, JobState, JobsRequest, Language,
    LaunchPolicy, NavMode, NavTargetsRequest, OpenRequest, Reply, ReportCountsRequest,
    ReportFilter, ReportFrom, ReportGroupsRequest, ReportPageRequest, RequestFrameRequest,
    RunState, SeqStatsRequest, SessionId, SessionRequest, SetSettingsRequest, Settings,
    SettingsRequest, StructureRequest, SyntaxFrameRequest, TrDashboardRequest, TrHistogramRequest,
    TrIndicatorCode,
};
use ma_engine::events::EventReceiver;
use ma_engine::{Engine, EngineOptions, TestHooks};
use ma_open::FsResolver;
use ma_store::Workspace;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// Fichiers enregistrés (noms du manifeste du corpus généré).
pub const RECORDED: [&str; 4] = ["ts_ref", "tr_cc", "mpts_3prog", "es_h264"];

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

/// Enregistrement en cours d'un fichier.
pub struct Recorder {
    engine: Engine,
    rx: EventReceiver,
    _config: tempfile::TempDir,
    session: SessionId,
    /// Chemin absolu ouvert et son nom enregistré.
    path: String,
    file: String,
    calls: Vec<Value>,
    sessions: Vec<Event>,
    index: Option<Event>,
    /// Fins des tâches vues (toutes, requêtes différées comprises).
    finals: HashMap<JobId, JobInfo>,
    available: Vec<Event>,
    frames: BTreeMap<u64, Event>,
    /// Réponses rendues différées puis résolues (relevé du déterminisme).
    pub deferred: usize,
    /// Mode de preuve : avant chaque réponse bornée, la voie « requêtes » de la base est tenue
    /// [`STALL_MS`] (crochet `test_query`), si bien que la réponse est différée.
    stall: bool,
}

/// Durée pendant laquelle le mode de preuve tient la voie « requêtes » de la base.
const STALL_MS: u32 = 200;

impl Recorder {
    /// Démarre un moteur neuf (réglages et espace de travail temporaires).
    fn start(path: &Path, stall: bool) -> Recorder {
        let config = tempfile::tempdir().expect("dossier des réglages");
        let opts = EngineOptions {
            config_dir: Some(config.path().to_owned()),
            workspace: Some(Arc::new(
                Workspace::temporary().expect("espace de travail temporaire"),
            )),
            decoders: Arc::new(SoftwareFfmpeg(ma_ffmpeg::FfmpegFactory::default())),
            resolver: Arc::new(FsResolver),
            test: TestHooks::default(),
        };
        let (engine, rx) =
            Engine::start(opts).unwrap_or_else(|e| panic!("démarrage du moteur : {e:?}"));
        let file = path
            .file_name()
            .and_then(|n| n.to_str())
            .expect("nom de fichier UTF-8")
            .to_owned();
        Recorder {
            engine,
            rx,
            _config: config,
            session: SessionId(0),
            path: path.to_str().expect("chemin UTF-8").to_owned(),
            file,
            calls: Vec::new(),
            sessions: Vec::new(),
            index: None,
            finals: HashMap::new(),
            available: Vec::new(),
            frames: BTreeMap::new(),
            deferred: 0,
            stall,
        }
    }

    /// Lit un événement (au plus `wait`) et garde les états finaux.
    fn pump(&mut self, wait: Duration) {
        let Some(e) = self.rx.recv_timeout(wait) else {
            return;
        };
        match &e {
            Event::Session { .. } => self.sessions.push(e),
            Event::IndexProgress { index, .. } if index.complete => self.index = Some(e),
            Event::Job { job } if is_final(job.state) => {
                self.finals.insert(job.job, job.clone());
            }
            Event::AnalysisAvailable { .. } => self.available.push(e),
            Event::Frame { ticket, .. } => {
                self.frames.insert(ticket.0, e);
            }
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

    /// Indexation finie, analyses lancées et finies, leurs fins reçues.
    fn settled(&mut self) -> bool {
        let s = self.session;
        if !self.engine.session().file.is_some_and(|f| f.index.complete) || self.index.is_none() {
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
                || a.current.is_some_and(|c| {
                    c.state != RunState::Running
                        && c.job.is_some_and(|j| self.finals.contains_key(&j))
                })
        })
    }

    /// Le scénario du contrat (voir la documentation du module).
    fn scenario(&mut self) {
        let mut settings = Settings::default();
        settings.ui.language = Language::Fr;
        settings.video.hw_decode = HwDecode::Off;
        settings.analysis.launch = LaunchPolicy::Always;
        self.call(SetSettingsRequest { settings })
            .expect("réglages");
        let path = self.path.clone();
        self.session = self
            .call(OpenRequest { path, format: None })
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
        let mut videos: Vec<u32> = info
            .file
            .expect("fichier ouvert")
            .videos
            .iter()
            .map(|v| v.video)
            .collect();
        videos.sort_unstable();
        for video in videos {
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
        });
        let _ = self.reply(ReportPageRequest {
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
        let unknown = self.reply(FramesWindowRequest {
            session,
            video: 0xFFFF,
            mode: NavMode::All,
            pres_idx: 0,
            count: 64,
        });
        assert!(unknown.is_err(), "vidéo inconnue acceptée");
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
        let _ = self.reply(AlignmentRequest {
            session,
            video,
            pres_idx: 0,
        });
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
            .chain(self.index.clone())
            .chain(jobs)
            .chain(self.available.iter().cloned())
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
        let mut doc = Value::Object(doc);
        let mut jobs = HashMap::new();
        normalize(&mut doc, &self.path, &self.file, &mut jobs);
        to_text(&doc)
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

/// Texte d'un enregistrement : JSON indenté de 2 espaces, clés dans l'ordre du document (celui
/// des champs Rust), un tableau ou un objet de scalaires sur une seule ligne (les arbres de
/// syntaxe restent lisibles et les enregistrements sous 2 Mo), fin de ligne finale.
#[must_use]
pub fn to_text(doc: &Value) -> String {
    let mut out = String::new();
    write_value(&mut out, doc, 0);
    out.push('\n');
    out
}

/// Renumérote la tâche `id` (première apparition ⇒ numéro suivant).
fn renumber(id: &mut Value, jobs: &mut HashMap<u64, u64>) {
    if let Some(n) = id.as_u64() {
        let next = jobs.len() as u64 + 1;
        *id = Value::from(*jobs.entry(n).or_insert(next));
    }
}

/// Normalise en place, dans l'ordre du document : chemin absolu ⇒ nom du fichier, `session` ⇒ 1,
/// `job` et les listes `jobs` d'identifiants renumérotés.
fn normalize(v: &mut Value, path: &str, file: &str, jobs: &mut HashMap<u64, u64>) {
    match v {
        Value::String(s) if s == path => file.clone_into(s),
        Value::Array(items) => {
            for item in items {
                normalize(item, path, file, jobs);
            }
        }
        Value::Object(map) => {
            for (key, value) in map.iter_mut() {
                match (key.as_str(), &mut *value) {
                    ("session", Value::Number(_)) => *value = Value::from(1),
                    ("job", Value::Number(_)) => renumber(value, jobs),
                    ("jobs", Value::Array(ids)) if ids.iter().all(Value::is_u64) => {
                        for id in ids {
                            renumber(id, jobs);
                        }
                    }
                    _ => normalize(value, path, file, jobs),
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
    let deferred = r.deferred;
    (r.finish(), deferred)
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
            RECORDED.contains(&name.as_str()),
            "{name} n'est pas enregistré ({RECORDED:?})"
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
}
