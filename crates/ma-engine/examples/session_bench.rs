//! Banc du moteur (M5, Tâche 21) : les scénarios de `engine_bench` (`ma-ffmpeg`), passés par
//! l'API publique d'[`Engine`] comme le fera l'interface, analyses lancées par le moteur, et les
//! mesures propres au moteur (coût de l'API, canal d'événements, annulation, export).
//!
//! ```text
//! cargo build --release -p ma-engine --example session_bench --features ma-ffmpeg/ffmpeg6
//! MA_WORK_DIR=target/work target/release/examples/session_bench --file <ts> \
//!     [--mode auto|sw] [--view fit:1920x1080] [--analysis auto|never|loop|loop-syntax] \
//!     [--jump-gops <1..4>] [--nav-cache-frames <n>] [--gate-free <Mio>:<ms>] [--no-declared] \
//!     [--cancel index|transport|syntax|export:<ms>] [--export <n>] [--overhead] \
//!     [--events 10hz|none] [--nav-worst] [--thumbs] [--index-only] [--passes nav|idle] \
//!     [--timing <s>] [--auto-wait first|late] [--poll-ms <n>] [--variant <n>] --json <out>
//! ```
//!
//! Le moteur part d'un dossier de réglages temporaire (les réglages de l'utilisateur ne sont ni
//! lus ni écrits) ; ses bases vont dans l'espace partagé (`MA_WORK_DIR`). Réglages fixés avant
//! l'ouverture : `video.hw_decode` (`--mode sw` ⇒ `off`), `video.jump_gops`, `analysis.launch`
//! (`auto` et `loop` ⇒ `Auto`, `never` ⇒ `OnDemand`), langue `fr`.
//!
//! **Scénario de navigation** (par défaut), celui de `engine_bench --progressive` : 1re image
//! (`progressive.first_frame_ms`, de l'appel d'`open` à la réception du descripteur de l'image 0
//! demandée dès l'état `Ready`, en 320 × 180 comme `engine_bench`), fin de l'indexation
//! (`progressive.index_ms`, `session()` relu toutes les 1 ms), image 0 dans la vue (chauffe hors
//! mesure), 100 sauts (même graine), 200 pas avant depuis `total / 4`, 200 pas arrière depuis
//! `total / 2` ; le 1er pas de chaque sens est publié à part (`first_ms`). Chaque demande passe
//! par `request_frame` puis `wait_frame`, rappelé tant qu'il rend `None` (chaque appel attend au
//! plus `QUERY_BUDGET`) : la durée va de `request_frame` à la réception du descripteur. Le
//! numéro incrusté de chaque image est lu dans ses pixels (`frame_pixels`) et comparé à
//! l'attendu, hors de la durée mesurée : le banc s'arrête au premier écart.
//!
//! - `--analysis loop` : les analyses (TR 101 290 et débits, puis syntaxe) sont relancées par
//!   `start_analysis` dès que la dernière a fini, de la fin de l'indexation à la fin des
//!   scénarios (en VA-API, la 1re vient du lancement automatique). `never` : jamais lancées.
//!   `loop-syntax` : contrôle syntaxique seul (`start_analysis([Syntax])`, politique `OnDemand`,
//!   aucune passe transport), relancé dès qu'il finit.
//! - Pour chaque pas, `decoded` dit si la demande n'a pas été servie par le cache du navigateur
//!   (compteur `cache_hits` inchangé, lu par le crochet `Engine::test_frame_stats` hors de la
//!   durée mesurée) : D14 au pas à pas.
//! - `--nav-cache-frames <n>` (feature `bench` de `ma-engine`) : capacité du cache du navigateur
//!   imposée par `TestHooks::nav_cache_frames`, sans changer le défaut (candidat de D14).
//! - `--gate-free <Mio>:<ms>` (feature `bench`) : fenêtre libre d'un lecteur de fond après une
//!   attente à la barrière de navigation, imposée par `TestHooks::gate_free` (réglage du plancher
//!   de progression de D5).
//! - `--no-declared` (feature `bench`) : contrôles déclaré/mesuré MP4 coupés
//!   (`TestHooks::no_declared`, `DeclaredOptions::enabled = false`) : surcoût des contrôles M8c
//!   sur l'indexation, par paires avec et sans (`docs/20-mesures-m8c.md`).
//!
//! **Autres scénarios** (un par exécution) :
//! - `--thumbs` : 200 pas avant puis 200 pas arrière seuls ; puis les mêmes, avec, tous les 10
//!   pas, 8 vignettes (160 × 90) loin de la fenêtre de préchargement, attendues jusqu'à leur
//!   issue avant le pas suivant (une demande proche remplace la session de décodage du
//!   navigateur) : `after_thumbs` donne les pas qui suivent immédiatement les vignettes.
//! - `--cancel <genre>:<ms>` : annule une tâche `<ms>` après son lancement (`index` : après
//!   `open` ; `transport`, `syntax` : après `start_analysis`, index complet ; `export` : après
//!   `export_report` du rapport, `CANCEL_EXPORT_MESSAGES` messages écrits avant) ; `cancel_ms` va
//!   de `cancel_job` à la réception de l'`Event::Job` final (`Cancelled` attendu) par le lecteur
//!   d'événements ; résultats partiels relus ensuite.
//! - `--export <n>` : `n` messages écrits dans la base de la session (crochet `test_media`,
//!   sourdine coupée), puis export CSV et texte du rapport entier : durée, `VmHWM` ajouté (pic
//!   remis au niveau courant avant chaque export), taille du fichier.
//! - `--overhead` : 100 000 `nav_targets` et 10 000 `report_counts` session au repos, puis
//!   pendant une analyse (relancée si elle finit) : durées des appels en µs.
//! - `--events 10hz|none` : indexation puis analyses complètes (`analysis.launch = always`, aucune
//!   image demandée), lecteur d'événements qui vide le canal toutes les 100 ms, ou aucun lecteur :
//!   `events_pending_max` (relevé toutes les 10 ms sans lecteur, avant chaque lecture sinon).
//! - `--nav-worst` : `nav_targets` sur toutes les images de la piste, dans les trois modes
//!   (durée et plus longue marche, `last_nav_scan`) ; puis coût de 4 × `MAX_NAV_SCAN` lectures
//!   d'entrée sur la source de la piste (`decode_idx_of` et `entry`, en boucle sur la table) :
//!   majorant d'un `nav_targets` dont les quatre recherches atteignent leur plafond.
//! - `--index-only` : ouverture et indexation, sans image demandée : `index_ms` et `VmHWM`
//!   (PERF.INDEX.02 sans décodeur) ; `index_job_ms` : de l'appel d'`open` à la réception de
//!   l'`Event::Job` final de l'indexation (sans relecture de `session()`).
//! - `--poll-ms <n>` : intervalle de relecture de `session()` pendant l'ouverture (1 ms par
//!   défaut) : coût de la relecture pour l'indexation.
//! - `--variant <n>` (M8b, PERF.MP4.NAV.01) : `--file` est une playlist maître locale ; elle est
//!   ouverte (session du manifeste prête), puis sa variante `n` est analysée
//!   (`analyze_variant`) : les temps (`first_frame_ms`, `index_ms`) partent de cet appel, et le
//!   scénario suit sur la session de la variante. Les segments sont lus pendant l'indexation, et
//!   en cache ensuite (espace de travail) : les séries de navigation portent sur des segments en
//!   cache. Le numéro incrusté attendu vient de l'entrée du manifeste du corpus qui porte le nom
//!   du dossier de la playlist (`hls_cmaf/master.m3u8` ⇒ `hls_cmaf`).
//! - `--passes nav|idle` : coût de la barrière de navigation (D5) pour les passes de fond. Index
//!   complet, passe de transport (TR 101 290 et débits) puis passe de syntaxe, lancées par
//!   `start_analysis` l'une après l'autre ; chacune court au plus `PASS_WINDOW` (90 s,
//!   `--pass-window <s>` pour une autre durée), puis est annulée si elle n'a pas fini. `nav` : un
//!   fil parcourt la piste image par image (pas avant enchaînés depuis `total / 4`, comme le
//!   scénario de navigation) pendant toute la mesure, la barrière est donc tenue ; `idle` : aucune
//!   image demandée. Par passe : durée (si finie), octets lus
//!   (`analyses`) et débit, `cancel_ms` de l'annulation en pleine navigation (de `cancel_job` à
//!   l'`Event::Job` final) ; pas de la navigation pendant les passes (p50, p90, p99).
//! - `--timing <s>` (M8f, PERF.TIMING.01) : index complet, puis, l'une après l'autre, TR 101 290 seul, timing et
//!   buffers de la 1re vidéo, sans navigation ni autre passe (durée, débit) ; puis `timing_series`, réponse
//!   différée comprise : tout le fichier, et 40 fenêtres d'une seconde ; enfin le temps dans EB de l'image qui
//!   est à `<s>` secondes (`timing_picture`), et de 20 images réparties dans la piste.
//! - `--auto-wait first|late` (M8f) : ouverture comme dans l'application, onglet Timing ouvert (`timing_view`,
//!   `opened`) et lancement `Auto` : pour chaque analyse, instants (de l'appel d'`open`) de ses premiers octets lus
//!   et de sa fin. `late` : 1re image demandée 100 ms après la fin de l'index seulement ; le mode de décodage n'est
//!   pas connu plus tôt, et le contrôle vidéo prend le créneau.
//!
//! **Accès hors de l'API publique** (crochets `#[doc(hidden)]` déjà présents, hors du chemin
//! mesuré) : `test_frame_stats` (compteurs du cache, D14), `test_media` (messages écrits pour
//! `--export` et l'annulation de l'export ; source de la piste pour `--nav-worst`),
//! `last_nav_scan`. Toutes les durées publiées passent par l'API publique.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use ma_core::{Family, Message, MessageSink, MsgDef, Param, Severity as CoreSeverity};
use ma_decode::{PixelLayout, Planes, Size, Viewport};
use ma_engine::api::{
    AnalysisKind, ApiError, CurveName, DecodeModeName, DecodeNotice, Event, ExportFormat,
    FrameDescriptor, FrameRequest, FrameTicket, HwDecode, JobId, JobKind, JobResult, JobState,
    Language, LaunchPolicy, NavMode, PixelLayoutName, Reply, ReportExport, ReportFilter, RunState,
    SeriesQuery, SessionId, SessionState,
};
use ma_engine::events::EventReceiver;
use ma_engine::{Engine, EngineOptions, MAX_NAV_SCAN, QUERY_BUDGET, TestHooks};
use ma_ffmpeg::FfmpegFactory;
use ma_open::FsResolver;
use ma_testkit::{manifest, read_frame_code_bits};
use serde_json::{Value, json};

/// Intervalle de relecture de `session()` (`--poll-ms`, 1 ms par défaut).
static POLL_MS: AtomicU64 = AtomicU64::new(1);

/// Durée maximale d'une passe de fond mesurée par `--passes` avant son annulation.
const PASS_WINDOW: Duration = Duration::from_secs(90);

/// Durée maximale d'une passe (`--pass-window <s>`, `PASS_WINDOW` par défaut).
static PASS_WINDOW_S: AtomicU64 = AtomicU64::new(PASS_WINDOW.as_secs());

/// Graine fixe des sauts aléatoires (celle d'`engine_bench`).
const SEED: u64 = 0x4D41_5F42_454E_4348;
const JUMPS: usize = 100;
const STEPS: u32 = 200;
/// Taille de la 1re image (celle d'`engine_bench`).
const FIRST: Size = Size { w: 320, h: 180 };
/// Attente au plus d'une étape (ouverture, indexation, analyse, export, image).
const LONG_WAIT: Duration = Duration::from_secs(3_600);
/// Attente bornée d'un export (5 M de messages : une dizaine de secondes mesurées).
const EXPORT_WAIT: Duration = Duration::from_secs(600);
/// Plafond de `--gate-free` (Mio) : au-delà, la fenêtre libre ne borne plus rien.
const GATE_FREE_MAX_MIB: u64 = 1 << 20;
/// Plafond de `--gate-free` (ms) : une heure, bien au-delà de toute série.
const GATE_FREE_MAX_MS: u64 = 3_600_000;
/// Attente au plus d'une image.
const FRAME_WAIT: Duration = Duration::from_secs(120);
/// Messages écrits avant l'export annulé (`--cancel export`) : l'export dure plus d'1 s.
const CANCEL_EXPORT_MESSAGES: u64 = 1_000_000;
/// Appels de `--overhead`.
const OVERHEAD_NAV: usize = 100_000;
const OVERHEAD_COUNTS: usize = 10_000;
/// Vignettes de `--thumbs` : nombre, période en pas, distance à la vue, taille.
const THUMBS: u32 = 8;
const THUMB_EVERY: u32 = 10;
const THUMB_FAR: u32 = 2_000;
const THUMB_OUT: (u32, u32) = (160, 90);
/// Message écrit par `--export` (identifiant réel du catalogue : le texte est rendu par Fluent).
const SEEDED: MsgDef = MsgDef {
    id: "tr-cc-error",
    params: &["expected", "got"],
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Analysis {
    Auto,
    Never,
    Loop,
    /// Contrôle syntaxique seul, relancé dès qu'il finit (`OnDemand` : pas de passe transport).
    LoopSyntax,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CancelKind {
    Index,
    Transport,
    Syntax,
    Export,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Task {
    Nav,
    Thumbs,
    Cancel(CancelKind, u64),
    Export(u64),
    Overhead,
    Events { reader: bool },
    NavWorst,
    IndexOnly,
    Passes { nav: bool },
    Timing { at_s: u32 },
    AutoWait { late: bool },
}

struct Args {
    file: PathBuf,
    sw: bool,
    area: Size,
    analysis: Analysis,
    jump_gops: Option<u8>,
    nav_cache_frames: Option<usize>,
    gate_free: Option<(u64, Duration)>,
    /// `--no-declared` : contrôles déclaré/mesuré MP4 coupés (feature `bench`).
    no_declared: bool,
    task: Task,
    json: PathBuf,
    /// `--variant <n>` : variante analysée de la playlist maître `file`.
    variant: Option<u32>,
}

fn parse_size(s: &str) -> Result<Size, String> {
    let (w, h) = s.split_once('x').ok_or("taille attendue : LxH")?;
    Ok(Size {
        w: w.parse().map_err(|_| "largeur invalide")?,
        h: h.parse().map_err(|_| "hauteur invalide")?,
    })
}

fn parse_cancel(v: &str) -> Result<Task, String> {
    let (kind, ms) = v.split_once(':').ok_or("--cancel <genre>:<ms>")?;
    let kind = match kind {
        "index" => CancelKind::Index,
        "transport" => CancelKind::Transport,
        "syntax" => CancelKind::Syntax,
        "export" => CancelKind::Export,
        other => return Err(format!("genre d'annulation inconnu : {other}")),
    };
    Ok(Task::Cancel(
        kind,
        ms.parse().map_err(|_| "--cancel : durée invalide")?,
    ))
}

fn parse_gate_free(v: &str) -> Result<(u64, Duration), String> {
    let (mib, ms) = v.split_once(':').ok_or("--gate-free <Mio>:<ms>")?;
    let mib = mib
        .parse::<u64>()
        .map_err(|_| "--gate-free : Mio invalide")?;
    if mib > GATE_FREE_MAX_MIB {
        return Err(format!("--gate-free : au plus {GATE_FREE_MAX_MIB} Mio"));
    }
    let ms = ms.parse::<u64>().map_err(|_| "--gate-free : ms invalide")?;
    if ms > GATE_FREE_MAX_MS {
        return Err(format!("--gate-free : au plus {GATE_FREE_MAX_MS} ms"));
    }
    Ok((mib << 20, Duration::from_millis(ms)))
}

fn parse_passes(v: &str) -> Result<Task, String> {
    Ok(Task::Passes {
        nav: match v {
            "nav" => true,
            "idle" => false,
            other => return Err(format!("--passes nav|idle, pas {other}")),
        },
    })
}

fn parse_analysis(v: &str) -> Result<Analysis, String> {
    Ok(match v {
        "auto" => Analysis::Auto,
        "never" => Analysis::Never,
        "loop" => Analysis::Loop,
        "loop-syntax" => Analysis::LoopSyntax,
        other => {
            return Err(format!(
                "--analysis auto|never|loop|loop-syntax, pas {other}"
            ));
        }
    })
}

#[allow(clippy::too_many_lines)] // un bras par option, lu d'un trait
fn parse_args() -> Result<Args, String> {
    let mut it = std::env::args().skip(1);
    let (mut file, mut json, mut jump_gops, mut nav_cache_frames) = (None, None, None, None);
    let (mut gate_free, mut variant) = (None, None);
    let (mut sw, mut analysis, mut task) = (false, Analysis::Never, Task::Nav);
    let mut no_declared = false;
    let mut area = Size { w: 1920, h: 1080 };
    while let Some(flag) = it.next() {
        let mut value = || it.next().ok_or(format!("{flag} attend une valeur"));
        match flag.as_str() {
            "--file" => file = Some(PathBuf::from(value()?)),
            "--json" => json = Some(PathBuf::from(value()?)),
            "--mode" => {
                sw = match value()?.as_str() {
                    "auto" => false,
                    "sw" => true,
                    other => return Err(format!("mode inconnu : {other}")),
                };
            }
            "--view" => {
                let v = value()?;
                area = parse_size(v.strip_prefix("fit:").ok_or("--view fit:LxH")?)?;
            }
            "--analysis" => analysis = parse_analysis(&value()?)?,
            "--jump-gops" => {
                jump_gops = Some(value()?.parse().map_err(|_| "--jump-gops invalide")?);
            }
            "--nav-cache-frames" => {
                nav_cache_frames = Some(
                    value()?
                        .parse()
                        .map_err(|_| "--nav-cache-frames invalide")?,
                );
            }
            "--gate-free" => gate_free = Some(parse_gate_free(&value()?)?),
            "--no-declared" => no_declared = true,
            "--cancel" => task = parse_cancel(&value()?)?,
            "--export" => {
                task = Task::Export(
                    value()?
                        .replace('_', "")
                        .parse()
                        .map_err(|_| "--export <n>")?,
                );
            }
            "--overhead" => task = Task::Overhead,
            "--events" => {
                task = Task::Events {
                    reader: match value()?.as_str() {
                        "10hz" => true,
                        "none" => false,
                        other => return Err(format!("--events 10hz|none, pas {other}")),
                    },
                };
            }
            "--nav-worst" => task = Task::NavWorst,
            "--thumbs" => task = Task::Thumbs,
            "--index-only" => task = Task::IndexOnly,
            "--poll-ms" => {
                POLL_MS.store(
                    value()?.parse().map_err(|_| "--poll-ms invalide")?,
                    Ordering::SeqCst,
                );
            }
            "--timing" => {
                task = Task::Timing {
                    at_s: value()?.parse().map_err(|_| "--timing <s> invalide")?,
                };
            }
            "--auto-wait" => {
                task = Task::AutoWait {
                    late: match value()?.as_str() {
                        "first" => false,
                        "late" => true,
                        other => return Err(format!("--auto-wait first|late, pas {other}")),
                    },
                };
            }
            "--passes" => task = parse_passes(&value()?)?,
            "--variant" => {
                variant = Some(value()?.parse().map_err(|_| "--variant <n> invalide")?);
            }
            "--pass-window" => PASS_WINDOW_S.store(
                value()?.parse().map_err(|_| "--pass-window invalide")?,
                Ordering::SeqCst,
            ),
            other => return Err(format!("option inconnue : {other}")),
        }
    }
    if (nav_cache_frames.is_some() || gate_free.is_some() || no_declared)
        && !cfg!(feature = "bench")
    {
        return Err(
            "--nav-cache-frames, --gate-free et --no-declared demandent la feature `bench` de \
             ma-engine"
                .into(),
        );
    }
    Ok(Args {
        file: file.ok_or("--file requis")?,
        sw,
        area,
        analysis,
        jump_gops,
        nav_cache_frames,
        gate_free,
        no_declared,
        task,
        json: json.ok_or("--json requis")?,
        variant,
    })
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

fn us(d: Duration) -> f64 {
    d.as_secs_f64() * 1e6
}

/// `VmHWM` du processus, en Kio.
fn vm_hwm_kb() -> u64 {
    ma_testkit::vm_hwm() / 1024
}

/// Percentile en millièmes (500 = médiane), par rang le plus proche vers le haut (celui
/// d'`engine_bench`).
fn percentile(v: &[f64], permille: usize) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    let rank = (permille * s.len()).div_ceil(1000).max(1);
    s[rank.min(s.len()) - 1]
}

fn summary(v: &[f64]) -> Value {
    json!({
        "n": v.len(),
        "p50": percentile(v, 500),
        "p90": percentile(v, 900),
        "p99": percentile(v, 990),
        "max": percentile(v, 1000),
    })
}

/// xorshift64* (celui d'`engine_bench`).
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u32) -> u32 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        let r = self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33;
        u32::try_from(r % u64::from(n)).expect("reste < n")
    }
}

fn api(what: &str) -> impl Fn(ApiError) -> String + '_ {
    move |e| format!("{what} : {e:?}")
}

// ------------------------------------------------------------------------- événements

/// Ce que le lecteur d'événements a vu.
#[derive(Default)]
struct Seen {
    /// Fin de chaque tâche (état final, instant de réception).
    finals: HashMap<JobId, (JobState, Instant)>,
    /// Dernière progression vue de chaque tâche en cours.
    progress: HashMap<JobId, f32>,
    events: u64,
    resyncs: u32,
    fell_back: bool,
    analysis_available: bool,
    /// Réception de la fin de la tâche d'indexation.
    index_final: Option<Instant>,
}

/// Lecteur continu du canal (comme l'interface) : relève les fins de tâche et leur instant.
struct Reader {
    seen: Arc<(Mutex<Seen>, Condvar)>,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl Reader {
    fn start(rx: Arc<EventReceiver>) -> Reader {
        let seen = Arc::new((Mutex::new(Seen::default()), Condvar::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (s, st) = (Arc::clone(&seen), Arc::clone(&stop));
        let handle = thread::spawn(move || {
            while !st.load(Ordering::SeqCst) {
                let Some(e) = rx.recv_timeout(Duration::from_millis(50)) else {
                    continue;
                };
                let at = Instant::now();
                let mut g = s.0.lock().unwrap_or_else(PoisonError::into_inner);
                g.events += 1;
                match e {
                    Event::Job { job } => match job.state {
                        JobState::Pending | JobState::Running => {
                            if let Some(p) = job.progress {
                                g.progress.insert(job.job, p);
                            }
                        }
                        state => {
                            if job.kind == JobKind::Index {
                                g.index_final = Some(at);
                            }
                            g.finals.insert(job.job, (state, at));
                        }
                    },
                    Event::Resync => g.resyncs += 1,
                    Event::Decode {
                        notice: DecodeNotice::FellBackToSoftware { .. },
                        ..
                    } => g.fell_back = true,
                    Event::AnalysisAvailable { .. } => g.analysis_available = true,
                    _ => {}
                }
                drop(g);
                s.1.notify_all();
            }
        });
        Reader {
            seen,
            stop,
            handle: Some(handle),
        }
    }

    /// Fin de `job` (état, instant de réception), attendue au plus `timeout`. Un `Resync` reçu
    /// pendant l'attente peut avoir emporté l'événement de fin, et l'instant de fin n'est plus
    /// mesurable : erreur aussitôt, plutôt qu'attendre `timeout` pour rien.
    fn wait_final(&self, job: JobId, timeout: Duration) -> Result<(JobState, Instant), String> {
        let deadline = Instant::now() + timeout;
        let mut g = self.seen.0.lock().unwrap_or_else(PoisonError::into_inner);
        let resyncs = g.resyncs;
        loop {
            if let Some(f) = g.finals.get(&job) {
                return Ok(*f);
            }
            if g.resyncs != resyncs {
                return Err(format!(
                    "tâche {job:?} : Resync pendant l'attente, fin perdue"
                ));
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(format!("tâche {job:?} jamais finie"));
            }
            g = self
                .seen
                .1
                .wait_timeout(g, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    fn with<T>(&self, f: impl FnOnce(&Seen) -> T) -> T {
        f(&self.seen.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn stop(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

// ------------------------------------------------------------------------- moteur

struct Bench {
    engine: Arc<Engine>,
    rx: Arc<EventReceiver>,
    _config: tempfile::TempDir,
}

fn start(args: &Args, launch: LaunchPolicy, mute_after: Option<u32>) -> Result<Bench, String> {
    let config = tempfile::tempdir().map_err(|e| format!("dossier des réglages : {e}"))?;
    #[cfg_attr(not(feature = "bench"), allow(unused_mut))]
    let mut test = TestHooks::default();
    #[cfg(feature = "bench")]
    {
        test.nav_cache_frames = args.nav_cache_frames;
        test.gate_free = args.gate_free;
        test.no_declared = args.no_declared;
    }
    let (engine, rx) = Engine::start(EngineOptions {
        config_dir: Some(config.path().to_owned()),
        workspace: None,
        decoders: Arc::new(FfmpegFactory::default()),
        resolver: Arc::new(FsResolver),
        downloads_dir: None,
        versions: ma_engine::Versions::default(),
        test,
    })
    .map_err(|e| format!("démarrage du moteur : {e:?}"))?;
    let mut s = engine.settings();
    s.ui.language = Language::Fr;
    s.video.hw_decode = if args.sw {
        HwDecode::Off
    } else {
        HwDecode::Auto
    };
    if let Some(g) = args.jump_gops {
        s.video.jump_gops = g;
    }
    s.analysis.launch = launch;
    if let Some(m) = mute_after {
        s.report.mute_after = m;
    }
    let kept = engine.set_settings(s.clone()).map_err(api("réglages"))?;
    if kept != s {
        return Err(format!("réglages ramenés aux bornes : {kept:?}"));
    }
    Ok(Bench {
        engine: Arc::new(engine),
        rx: Arc::new(rx),
        _config: config,
    })
}

/// Session ouverte et indexée, avec ses temps.
struct Opened {
    sid: SessionId,
    video: u32,
    total: u32,
    open_ms: f64,
    first_frame_ms: Option<f64>,
    index_ms: f64,
    /// `VmHWM` relevé à la fin de l'indexation.
    vm_hwm_index_kb: u64,
    /// Taille de l'image décodée (après la 1re image).
    full: Option<Size>,
    /// Appel d'`open`.
    t0: Instant,
}

/// Relit `session()` toutes les 1 ms jusqu'à `done` (ou l'échec de la session).
fn poll_session(
    e: &Engine,
    timeout: Duration,
    mut done: impl FnMut(&ma_engine::api::Session) -> bool,
) -> Result<ma_engine::api::Session, String> {
    let deadline = Instant::now() + timeout;
    loop {
        let s = e.session();
        if done(&s) {
            return Ok(s);
        }
        if matches!(s.state, SessionState::Failed | SessionState::Closed) {
            return Err(format!("session {:?} : {:?}", s.state, s.error));
        }
        if Instant::now() >= deadline {
            return Err(format!("attente de la session : {s:?}"));
        }
        thread::sleep(Duration::from_millis(POLL_MS.load(Ordering::SeqCst)));
    }
}

/// Demande `req` et attend son descripteur (`wait_frame` rappelé tant qu'il rend `None`) ; rend
/// la durée et le ticket.
fn frame(
    e: &Engine,
    sid: SessionId,
    req: FrameRequest,
) -> Result<(Duration, FrameTicket, FrameDescriptor), String> {
    let t = Instant::now();
    let ticket = e
        .request_frame(sid, req)
        .map_err(api("request_frame"))?
        .value;
    loop {
        if let Some(d) = e
            .wait_frame(sid, ticket, QUERY_BUDGET)
            .map_err(|err| format!("image {} : {}", req.pres_idx, api("wait_frame")(err)))?
            .value
        {
            return Ok((t.elapsed(), ticket, d));
        }
        if t.elapsed() > FRAME_WAIT {
            return Err(format!("image {} jamais rendue", req.pres_idx));
        }
    }
}

/// Ouvre `args.file` (avec `--variant`, la playlist maître puis sa variante) ; avec
/// `first_frame`, demande l'image 0 dès `Ready` ; attend la fin de l'indexation.
fn open(b: &Bench, args: &Args, first_frame: bool) -> Result<Opened, String> {
    let e = &b.engine;
    let (t0, sid) = match args.variant {
        None => (Instant::now(), e.open(&args.file, None)),
        Some(n) => {
            let manifest = e.open(&args.file, None);
            poll_session(e, LONG_WAIT, |s| {
                s.session == Some(manifest) && s.state == SessionState::Ready
            })?;
            let t0 = Instant::now();
            let sid = e
                .analyze_variant(manifest, Some(n))
                .map_err(api("analyze_variant"))?;
            (t0, sid)
        }
    };
    let open_ms = ms(t0.elapsed());
    let s = poll_session(e, LONG_WAIT, |s| {
        s.session == Some(sid) && s.state == SessionState::Ready
    })?;
    let file = s.file.ok_or("session prête sans fichier")?;
    let video = file
        .video
        .or_else(|| file.videos.first().map(|v| v.video))
        .ok_or("aucune piste vidéo")?;
    let (mut first_frame_ms, mut full) = (None, None);
    if first_frame {
        let req = FrameRequest {
            video,
            pres_idx: 0,
            region: None,
            out_width: FIRST.w,
            out_height: FIRST.h,
        };
        let (_, _, d) = frame(e, sid, req)?;
        first_frame_ms = Some(ms(t0.elapsed()));
        full = Some(Size {
            w: d.full_width,
            h: d.full_height,
        });
    }
    let s = poll_session(e, LONG_WAIT, |s| {
        s.file.as_ref().is_some_and(|f| f.index.complete)
    })?;
    let index_ms = ms(t0.elapsed());
    let vm_hwm_index_kb = vm_hwm_kb();
    let total = s
        .file
        .as_ref()
        .and_then(|f| f.videos.iter().find(|v| v.video == video))
        .map(|v| v.published)
        .ok_or("piste disparue")?;
    Ok(Opened {
        sid,
        video,
        total,
        open_ms,
        first_frame_ms,
        index_ms,
        vm_hwm_index_kb,
        full,
        t0,
    })
}

fn opened_json(o: &Opened) -> Value {
    json!({
        "open_ms": o.open_ms,
        "first_frame_ms": o.first_frame_ms,
        "index_ms": o.index_ms,
        "vm_hwm_index_kb": o.vm_hwm_index_kb,
    })
}

/// Genres d'analyse disponibles (après la décision de lancement).
fn available(e: &Engine, sid: SessionId) -> Result<Vec<AnalysisKind>, String> {
    Ok(e.analyses(sid)
        .map_err(api("analyses"))?
        .value
        .analyses
        .iter()
        .filter(|a| a.available)
        .map(|a| a.kind)
        .collect())
}

/// Passe d'analyse en cours (`transport`, `syntax`) ou `none`.
fn running_phase(e: &Engine, sid: SessionId) -> Result<&'static str, String> {
    let jobs = e.jobs(sid).map_err(api("jobs"))?.value.jobs;
    let running = |k: JobKind| {
        jobs.iter()
            .any(|j| j.kind == k && j.state == JobState::Running)
    };
    Ok(if running(JobKind::Transport) {
        "transport"
    } else if running(JobKind::SyntaxCheck) {
        "syntax"
    } else {
        "none"
    })
}

/// Une tâche d'analyse est-elle en attente ou en cours ?
fn analysis_active(e: &Engine, sid: SessionId) -> Result<bool, String> {
    Ok(e.jobs(sid)
        .map_err(api("jobs"))?
        .value
        .jobs
        .iter()
        .any(|j| {
            matches!(j.kind, JobKind::Transport | JobKind::SyntaxCheck)
                && matches!(j.state, JobState::Pending | JobState::Running)
        }))
}

/// Analyses relancées dès que la dernière a fini (`--analysis loop`, et `--overhead`).
struct Looping {
    stop: Arc<AtomicBool>,
    launched: Arc<AtomicU32>,
    handle: thread::JoinHandle<Result<(), String>>,
}

impl Looping {
    /// Relance propre à `--analysis` : tout ce qui est disponible après la décision de lancement
    /// (`loop`), ou le contrôle syntaxique seul, aussitôt (`loop-syntax`).
    fn for_analysis(e: &Arc<Engine>, sid: SessionId, a: Analysis) -> Option<Looping> {
        match a {
            Analysis::Loop => Some(Looping::start(Arc::clone(e), sid, true, None)),
            Analysis::LoopSyntax => Some(Looping::start(
                Arc::clone(e),
                sid,
                false,
                Some(AnalysisKind::Syntax),
            )),
            Analysis::Auto | Analysis::Never => None,
        }
    }

    /// Avec `wait_decision`, la 1re relance attend la décision de lancement (politique `Auto` :
    /// le lancement automatique vient d'abord) ; sans, elle part aussitôt (`OnDemand`).
    /// `only` : ne relance que ce genre (sinon tous les genres disponibles).
    fn start(
        e: Arc<Engine>,
        sid: SessionId,
        wait_decision: bool,
        only: Option<AnalysisKind>,
    ) -> Looping {
        let stop = Arc::new(AtomicBool::new(false));
        let launched = Arc::new(AtomicU32::new(0));
        let (st, l) = (Arc::clone(&stop), Arc::clone(&launched));
        let handle = thread::spawn(move || {
            while !st.load(Ordering::SeqCst) {
                let decided = !wait_decision
                    || e.analyses(sid)
                        .map_err(api("analyses"))?
                        .value
                        .analyses
                        .iter()
                        .all(|a| a.auto.is_some());
                if decided && !analysis_active(&e, sid)? {
                    let kinds = match only {
                        Some(k) => vec![k],
                        None => available(&e, sid)?,
                    };
                    e.start_analysis(sid, kinds)
                        .map_err(api("start_analysis"))?;
                    l.fetch_add(1, Ordering::SeqCst);
                }
                thread::sleep(Duration::from_millis(10));
            }
            Ok(())
        });
        Looping {
            stop,
            launched,
            handle,
        }
    }

    fn stop(self) -> Result<u32, String> {
        self.stop.store(true, Ordering::SeqCst);
        self.handle
            .join()
            .map_err(|_| "fil des analyses paniqué".to_owned())??;
        Ok(self.launched.load(Ordering::SeqCst))
    }
}

/// Fins des tâches d'analyse de la session, par genre et état.
fn analysis_finals(e: &Engine, sid: SessionId, reader: &Reader) -> Result<Value, String> {
    let jobs = e.jobs(sid).map_err(api("jobs"))?.value.jobs;
    let kinds: HashMap<JobId, JobKind> = jobs.iter().map(|j| (j.job, j.kind)).collect();
    let mut count: HashMap<String, u32> = HashMap::new();
    reader.with(|s| {
        for (job, (state, _)) in &s.finals {
            if let Some(k) = kinds.get(job)
                && matches!(k, JobKind::Transport | JobKind::SyntaxCheck)
            {
                *count.entry(format!("{k:?}:{state:?}")).or_default() += 1;
            }
        }
    });
    Ok(json!(count))
}

// ------------------------------------------------------------------------- navigation

/// Résultat d'un scénario de demandes de la vue.
struct Scenario {
    name: &'static str,
    ms: Vec<f64>,
    first_ms: Option<f64>,
    /// Demandes non servies par le cache du navigateur (dans l'ordre, 1er pas compris).
    decoded: Vec<bool>,
    /// Passe d'analyse en cours juste après chaque demande (`transport`, `syntax`, `none`), relevée
    /// par `jobs()` hors de la durée mesurée (dans l'ordre, 1er pas compris).
    phase: Vec<&'static str>,
}

impl Scenario {
    fn json(&self) -> Value {
        let decoded_steady = self
            .decoded
            .iter()
            .skip(usize::from(self.first_ms.is_some()))
            .filter(|&&d| d)
            .count();
        json!({
            "name": self.name,
            "n": self.ms.len(),
            "p50_ms": percentile(&self.ms, 500),
            "p90_ms": percentile(&self.ms, 900),
            "p95_ms": percentile(&self.ms, 950),
            "p99_ms": percentile(&self.ms, 990),
            "max_ms": percentile(&self.ms, 1000),
            "over_15": self.ms.iter().filter(|&&v| v > 15.0).count(),
            "first_ms": self.first_ms,
            "decoded": decoded_steady,
            "decoded_flags": self.decoded,
            "phase": self.phase,
            "ms": self.ms,
        })
    }
}

struct Nav<'a> {
    e: &'a Engine,
    sid: SessionId,
    video: u32,
    full: Size,
    vp: Viewport,
    modulo: u32,
}

impl Nav<'_> {
    fn hits(&self) -> u64 {
        self.e
            .test_frame_stats(self.sid)
            .map_or(0, |(s, _)| s.cache_hits)
    }

    /// Demande `pres` dans la vue, vérifie son numéro ; rend (durée, décodée).
    fn fetch(&self, pres: u32) -> Result<(Duration, bool), String> {
        let before = self.hits();
        let req = FrameRequest {
            video: self.video,
            pres_idx: pres,
            region: None,
            out_width: self.vp.out.w,
            out_height: self.vp.out.h,
        };
        let (dt, ticket, d) = frame(self.e, self.sid, req)?;
        let decoded = self.hits() == before;
        self.check(pres, ticket, &d)?;
        Ok((dt, decoded))
    }

    /// Numéro incrusté de l'image rendue, comparé à l'attendu (hors de la durée mesurée).
    fn check(&self, pres: u32, ticket: FrameTicket, d: &FrameDescriptor) -> Result<(), String> {
        if d.pres_idx != pres || d.corrupt {
            return Err(format!("image {pres} : descripteur {d:?}"));
        }
        let px = self
            .e
            .frame_pixels(self.sid, ticket)
            .map_err(api("frame_pixels"))?
            .ok_or_else(|| format!("image {pres} : pixels non gardés"))?;
        let layout = match d.layout {
            PixelLayoutName::Planar8 => PixelLayout::Planar8,
            PixelLayoutName::Planar10 => PixelLayout::Planar10,
            PixelLayoutName::SemiPlanar8 => PixelLayout::SemiPlanar8,
            PixelLayoutName::SemiPlanar10 => PixelLayout::SemiPlanar10,
        };
        let luma = Planes {
            layout,
            size: Size {
                w: d.out_width,
                h: d.out_height,
            },
            planes: vec![px.planes().first().cloned().unwrap_or_default()],
            strides: vec![d.planes.first().map_or(0, |p| p.stride)],
        };
        let (code, mask) = read_frame_code_bits(&luma, self.vp.region, self.full)
            .ok_or_else(|| format!("image {pres} : numéro incrusté illisible"))?;
        let expected = (pres % self.modulo) & mask;
        if code != expected {
            return Err(format!(
                "image {pres} : numéro lu {code:#x}, attendu {expected:#x}"
            ));
        }
        Ok(())
    }

    fn run(&self, name: &'static str, positions: &[u32], split: bool) -> Result<Scenario, String> {
        let (mut v, mut decoded) = (Vec::with_capacity(positions.len()), Vec::new());
        let mut phase = Vec::new();
        for &p in positions {
            let (dt, dec) = self.fetch(p)?;
            v.push(ms(dt));
            decoded.push(dec);
            phase.push(running_phase(self.e, self.sid)?);
        }
        let first_ms = split.then(|| v.remove(0));
        Ok(Scenario {
            name,
            ms: v,
            first_ms,
            decoded,
            phase,
        })
    }
}

fn nav_for<'a>(
    b: &'a Bench,
    o: &Opened,
    area: Size,
    file: &Path,
    variant: Option<u32>,
) -> Result<Nav<'a>, String> {
    let full = o.full.ok_or("taille de l'image inconnue")?;
    // Variante d'une playlist maître : entrée du manifeste du nom de son dossier.
    let named = if variant.is_some() {
        file.parent().and_then(Path::file_name)
    } else {
        file.file_stem()
    };
    let name = named
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok(Nav {
        e: &b.engine,
        sid: o.sid,
        video: o.video,
        full,
        vp: Viewport::fit(full, area),
        modulo: code_period(&name),
    })
}

/// Période du numéro incrusté d'une entrée du corpus : `code_modulo`, ou le nombre d'images de la
/// source d'une répétition (feature `loop`, `ts_cbr25_loop` : `ts_cbr25` répété, numéros de 0 à
/// 249 à chaque tour), elle-même ou en amont (`mp4_long`, remultiplexé de `ts_cbr25_loop`).
fn code_period(name: &str) -> u32 {
    let m = manifest(name);
    let mut at = Some(m.clone());
    while let Some(e) = at {
        if e.features.iter().any(|f| f == "loop")
            && let Some(src) = e.derived_from.as_deref()
        {
            return manifest(src).frames.min(m.code_modulo);
        }
        at = e.derived_from.as_deref().map(manifest);
    }
    m.code_modulo
}

fn launch_for(a: Analysis) -> LaunchPolicy {
    match a {
        Analysis::Auto | Analysis::Loop => LaunchPolicy::Auto,
        Analysis::Never | Analysis::LoopSyntax => LaunchPolicy::OnDemand,
    }
}

fn common_json(b: &Bench, args: &Args, o: &Opened) -> Value {
    let mode = b
        .engine
        .decode_mode(o.sid)
        .map_or(DecodeModeName::Unknown, |a| a.value);
    json!({
        "file": args.file.display().to_string(),
        "variant": args.variant,
        "view": format!("fit:{}x{}", args.area.w, args.area.h),
        "requested_mode": if args.sw { "sw" } else { "auto" },
        "decode_mode": format!("{mode:?}"),
        "analysis_policy": format!("{:?}", args.analysis),
        "jump_gops": b.engine.settings().video.jump_gops,
        "nav_cache_frames": args.nav_cache_frames,
        "gate_free": args.gate_free.map(|(b, t)| json!({"mib": b >> 20, "ms": ms(t)})),
        "declared_checks": !args.no_declared,
        "frames": o.total,
        "frame_size": o.full.map(|f| [f.w, f.h]),
        "seed": SEED,
        "progressive": opened_json(o),
    })
}

fn task_nav(args: &Args) -> Result<Value, String> {
    let b = start(args, launch_for(args.analysis), None)?;
    let reader = Reader::start(Arc::clone(&b.rx));
    let o = open(&b, args, true)?;
    let nav = nav_for(&b, &o, args.area, &args.file, args.variant)?;
    let total = o.total;
    if total < 5 {
        return Err(format!("{total} image(s) : le banc en demande au moins 5"));
    }
    // Chauffe hors mesure (image 0 dans la vue).
    nav.fetch(0)?;
    let looping = Looping::for_analysis(&b.engine, o.sid, args.analysis);
    let mut rng = Rng(SEED);
    let jumps: Vec<u32> = (0..JUMPS).map(|_| rng.below(total)).collect();
    let steps = STEPS.min(total.saturating_sub(1) / 2);
    let fwd_from = (total / 4).min(total - 1 - steps);
    let back_from = (total / 2).max(steps).min(total - 1);
    let mut scenarios = vec![nav.run("jump", &jumps, false)?];
    nav.fetch(fwd_from)?;
    let fwd: Vec<u32> = (1..=steps).map(|i| fwd_from + i).collect();
    scenarios.push(nav.run("step_forward", &fwd, true)?);
    nav.fetch(back_from)?;
    let bwd: Vec<u32> = (1..=steps).map(|i| back_from - i).collect();
    scenarios.push(nav.run("step_backward", &bwd, true)?);
    let launched = match looping {
        Some(l) => Some(l.stop()?),
        None => None,
    };
    let finals = analysis_finals(&b.engine, o.sid, &reader)?;
    let mut j = common_json(&b, args, &o);
    j["scenarios"] = Value::Array(scenarios.iter().map(Scenario::json).collect());
    j["analysis"] = json!({
        "launched_by_loop": launched,
        "finals": finals,
        "auto": b
            .engine
            .analyses(o.sid)
            .ok()
            .map(|a| a.value.analyses.first().and_then(|x| x.auto)),
    });
    j["fell_back"] = json!(reader.with(|s| s.fell_back));
    j["rss_max_kib"] = json!(vm_hwm_kb());
    reader.stop();
    Ok(j)
}

// ------------------------------------------------------------------------- vignettes

/// Pas `positions` dans la vue ; avec `thumbs`, toutes les `THUMB_EVERY` demandes, `THUMBS`
/// vignettes loin de la vue, attendues jusqu'à leur issue avant le pas suivant. Rend le
/// scénario, les pas qui suivent immédiatement des vignettes, la durée de chaque lot de
/// vignettes et le nombre de vignettes en échec.
fn steps_with_thumbs(
    nav: &Nav<'_>,
    name: &'static str,
    positions: &[u32],
    thumbs: bool,
    total: u32,
) -> Result<(Scenario, Vec<f64>, Vec<f64>, u32), String> {
    let (mut v, mut decoded, mut after, mut lots) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut failed = 0;
    let mut just_thumbed = false;
    let mut phase = Vec::new();
    for (i, &p) in positions.iter().enumerate() {
        if thumbs && i > 0 && i % THUMB_EVERY as usize == 0 {
            let set: Vec<u32> = (0..THUMBS)
                .map(|k| (p + THUMB_FAR + k * 50) % total)
                .collect();
            let t = Instant::now();
            let tickets = nav
                .e
                .request_thumbnails(nav.sid, nav.video, set, THUMB_OUT.0, THUMB_OUT.1)
                .map_err(api("request_thumbnails"))?
                .value
                .tickets;
            for ticket in tickets {
                loop {
                    match nav.e.wait_frame(nav.sid, ticket, QUERY_BUDGET) {
                        Ok(a) if a.value.is_some() => break,
                        Ok(_) if t.elapsed() < FRAME_WAIT => {}
                        Ok(_) => return Err("vignette jamais rendue".into()),
                        Err(_) => {
                            failed += 1;
                            break;
                        }
                    }
                }
            }
            lots.push(ms(t.elapsed()));
            just_thumbed = true;
        }
        let (dt, dec) = nav.fetch(p)?;
        v.push(ms(dt));
        decoded.push(dec);
        phase.push(running_phase(nav.e, nav.sid)?);
        if just_thumbed {
            after.push(ms(dt));
            just_thumbed = false;
        }
    }
    let first_ms = Some(v.remove(0));
    Ok((
        Scenario {
            name,
            ms: v,
            first_ms,
            decoded,
            phase,
        },
        after,
        lots,
        failed,
    ))
}

fn task_thumbs(args: &Args) -> Result<Value, String> {
    let b = start(args, launch_for(args.analysis), None)?;
    let reader = Reader::start(Arc::clone(&b.rx));
    let o = open(&b, args, true)?;
    let nav = nav_for(&b, &o, args.area, &args.file, args.variant)?;
    let total = o.total;
    nav.fetch(0)?;
    let looping = Looping::for_analysis(&b.engine, o.sid, args.analysis);
    let steps = STEPS.min(total / 8);
    let mut out = Vec::new();
    let mut extra = serde_json::Map::new();
    let starts = [
        ("plain_forward", total / 4, true, false),
        ("thumbs_forward", total / 4 + 3 * steps, true, true),
        ("plain_backward", total / 2 + 2 * steps, false, false),
        ("thumbs_backward", total / 2 + 5 * steps, false, true),
    ];
    for (name, from, forward, thumbs) in starts {
        let from = from.min(total - 1);
        nav.fetch(from)?;
        let pos: Vec<u32> = (1..=steps)
            .map(|i| if forward { from + i } else { from - i })
            .collect();
        let (sc, after, lots, failed) = steps_with_thumbs(&nav, name, &pos, thumbs, total)?;
        out.push(sc.json());
        if thumbs {
            extra.insert(
                name.to_owned(),
                json!({"after_thumbs": summary(&after), "after_thumbs_ms": after,
                       "thumb_lots": summary(&lots), "thumb_failed": failed}),
            );
        }
    }
    let launched = looping.map(Looping::stop).transpose()?;
    let mut j = common_json(&b, args, &o);
    j["scenarios"] = Value::Array(out);
    j["thumbs"] = Value::Object(extra);
    j["thumb_params"] = json!({"count": THUMBS, "every": THUMB_EVERY, "far": THUMB_FAR,
                               "out": [THUMB_OUT.0, THUMB_OUT.1]});
    j["analysis"] = json!({"launched_by_loop": launched});
    reader.stop();
    Ok(j)
}

// ------------------------------------------------------------------------- annulation

/// Écrit `n` messages dans la base de la session (crochet `test_media`) ; rend la durée.
fn seed(e: &Engine, sid: SessionId, n: u64) -> Result<f64, String> {
    let media = e.test_media(sid).ok_or("média de la session absent")?;
    let len = media.progress().bytes_total.max(1);
    let store = media.store();
    let t = Instant::now();
    let mut sink = store.message_sink();
    for i in 0..n {
        let severity = [
            CoreSeverity::Error,
            CoreSeverity::Warning,
            CoreSeverity::Info,
        ][usize::try_from(i % 3).unwrap_or(0)];
        sink.push(
            Message::new(&SEEDED, severity, Family::Transport, "p1")
                .param("expected", Param::UInt(i % 16))
                .param("got", Param::UInt((i + 3) % 16))
                .at((i * 800) % len)
                .pid(0x100),
        );
    }
    sink.flush().map_err(|e| format!("puits : {e}"))?;
    store.flush().map_err(|e| format!("validation : {e}"))?;
    Ok(ms(t.elapsed()))
}

/// Compteurs du rapport (réponse différée attendue).
fn counts(e: &Engine, sid: SessionId) -> Result<Value, String> {
    let value = match e
        .report_counts(sid, ReportFilter::default())
        .map_err(api("report_counts"))?
    {
        Reply::Ready { value, .. } => value,
        Reply::Deferred { job, .. } => {
            let t = Instant::now();
            loop {
                match e.job_result(sid, job) {
                    Ok(a) => match a.value {
                        JobResult::ReportCounts { value } => break value,
                        other => return Err(format!("résultat inattendu : {other:?}")),
                    },
                    Err(ApiError::NotReady { .. }) if t.elapsed() < LONG_WAIT => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(err) => return Err(format!("report_counts différé : {err:?}")),
                }
            }
        }
    };
    Ok(
        json!({"errors": value.errors, "warnings": value.warnings, "infos": value.infos,
              "muted": value.muted, "runs": value.runs}),
    )
}

/// Tâche à annuler parmi celles de la session.
fn job_of(e: &Engine, sid: SessionId, kind: JobKind) -> Result<(JobId, Option<f32>), String> {
    e.jobs(sid)
        .map_err(api("jobs"))?
        .value
        .jobs
        .iter()
        .find(|j| j.kind == kind && matches!(j.state, JobState::Pending | JobState::Running))
        .map(|j| (j.job, j.progress))
        .ok_or_else(|| format!("aucune tâche {kind:?} en cours"))
}

#[allow(clippy::too_many_lines)] // un bras par genre de tâche, lu d'un trait
fn task_cancel(args: &Args, kind: CancelKind, after: u64) -> Result<Value, String> {
    let mute = (kind == CancelKind::Export).then_some(0);
    let bench = start(args, LaunchPolicy::OnDemand, mute)?;
    let reader = Reader::start(Arc::clone(&bench.rx));
    let e = &*bench.engine;
    let after = Duration::from_millis(after);
    let (sid, launched_at, job, progress, mut extra) = match kind {
        CancelKind::Index => {
            let t0 = Instant::now();
            let sid = e.open(&args.file, None);
            poll_session(e, LONG_WAIT, |s| s.state == SessionState::Ready)?;
            thread::sleep(after.saturating_sub(t0.elapsed()));
            let (job, progress) = job_of(e, sid, JobKind::Index)?;
            (sid, t0, job, progress, json!({}))
        }
        CancelKind::Transport | CancelKind::Syntax => {
            let o = open(&bench, args, false)?;
            let kinds = if kind == CancelKind::Syntax {
                vec![AnalysisKind::Syntax]
            } else {
                vec![AnalysisKind::Tr101290, AnalysisKind::Bitrate]
            };
            let t0 = Instant::now();
            let job = *e
                .start_analysis(o.sid, kinds)
                .map_err(api("start_analysis"))?
                .value
                .jobs
                .first()
                .ok_or("aucune tâche lancée")?;
            thread::sleep(after.saturating_sub(t0.elapsed()));
            let progress = e
                .jobs(o.sid)
                .map_err(api("jobs"))?
                .value
                .jobs
                .iter()
                .find(|j| j.job == job)
                .and_then(|j| j.progress);
            (o.sid, t0, job, progress, json!({"opened": opened_json(&o)}))
        }
        CancelKind::Export => {
            let o = open(&bench, args, false)?;
            let seed_ms = seed(e, o.sid, CANCEL_EXPORT_MESSAGES)?;
            let dir = out_dir(args)?;
            let path = dir.path().join("annule.csv");
            let t0 = Instant::now();
            let job = e
                .export_report(
                    o.sid,
                    ReportExport {
                        path: path.display().to_string(),
                        format: ExportFormat::Csv,
                        filter: ReportFilter::default(),
                        lang: None,
                    },
                )
                .map_err(api("export_report"))?
                .value
                .job;
            thread::sleep(after.saturating_sub(t0.elapsed()));
            let progress = reader.with(|s| s.progress.get(&job).copied());
            (
                o.sid,
                t0,
                job,
                progress,
                json!({"opened": opened_json(&o), "seeded": CANCEL_EXPORT_MESSAGES,
                       "seed_ms": seed_ms, "path": path.display().to_string(),
                       "_dir": dir.path().display().to_string()}),
            )
        }
    };
    let t = Instant::now();
    e.cancel_job(sid, job).map_err(api("cancel_job"))?;
    let return_ms = ms(t.elapsed());
    let (state, at) = reader.wait_final(job, Duration::from_secs(60))?;
    let cancel_ms = ms(at.duration_since(t));
    let launched_ms = ms(t.duration_since(launched_at));
    // Résultats partiels, relus après l'annulation.
    let partial = match kind {
        CancelKind::Index => {
            let s = e.session();
            let f = s.file.ok_or("fichier absent")?;
            json!({"published": f.videos.iter().map(|v| v.published).sum::<u32>(),
                   "bytes_done": f.index.bytes_done, "bytes_total": f.index.bytes_total,
                   "complete": f.index.complete, "cancelled": f.index.cancelled,
                   "goto_last": e.goto_frame(sid, f.videos.first().map_or(0, |v| v.video),
                       f.videos.first().map_or(0, |v| v.published.saturating_sub(1)))
                       .map(|a| format!("{:?}", a.value.target)).ok(),
                   "counts": counts(e, sid)?})
        }
        CancelKind::Transport | CancelKind::Syntax => {
            let a = e.analyses(sid).map_err(api("analyses"))?.value;
            json!({"analyses": a.analyses.iter().map(|x| json!({
                        "kind": format!("{:?}", x.kind),
                        "current": x.current.map(|c| json!({"run": c.run,
                            "state": format!("{:?}", c.state),
                            "bytes_done": c.bytes_done, "bytes_total": c.bytes_total})),
                    })).collect::<Vec<_>>(),
                   "counts": counts(e, sid)?})
        }
        CancelKind::Export => {
            let path = extra["path"].as_str().unwrap_or_default().to_owned();
            json!({"file_left": Path::new(&path).exists()})
        }
    };
    if let Some(o) = extra.as_object_mut() {
        o.remove("_dir");
    }
    reader.stop();
    Ok(json!({
        "file": args.file.display().to_string(),
        "kind": format!("{kind:?}"),
        "cancel_after_ms": launched_ms,
        "progress_at_cancel": progress,
        "cancel_return_ms": return_ms,
        "cancel_ms": cancel_ms,
        "final_state": format!("{state:?}"),
        "finished_before_cancel": at < t,
        "partial": partial,
        "extra": extra,
    }))
}

/// Dossier temporaire des exports, à côté du JSON (même disque que les bases).
fn out_dir(args: &Args) -> Result<tempfile::TempDir, String> {
    let parent = args
        .json
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    let parent = parent
        .canonicalize()
        .map_err(|e| format!("{}: {e}", parent.display()))?;
    tempfile::Builder::new()
        .prefix("session_bench-")
        .tempdir_in(parent)
        .map_err(|e| format!("dossier des exports : {e}"))
}

// ------------------------------------------------------------------------- export

fn task_export(args: &Args, n: u64) -> Result<Value, String> {
    let bench = start(args, LaunchPolicy::OnDemand, Some(0))?;
    let reader = Reader::start(Arc::clone(&bench.rx));
    let e = &*bench.engine;
    let o = open(&bench, args, false)?;
    let seed_ms = seed(e, o.sid, n)?;
    let total = counts(e, o.sid)?;
    let dir = out_dir(args)?;
    let mut res = serde_json::Map::new();
    for (name, format) in [("csv", ExportFormat::Csv), ("text", ExportFormat::Text)] {
        let path = dir.path().join(format!("rapport.{name}"));
        ma_testkit::reset_vm_hwm();
        let before = vm_hwm_kb();
        let t = Instant::now();
        let job = e
            .export_report(
                o.sid,
                ReportExport {
                    path: path.display().to_string(),
                    format,
                    filter: ReportFilter::default(),
                    lang: None,
                },
            )
            .map_err(api("export_report"))?
            .value
            .job;
        let (state, at) = reader.wait_final(job, EXPORT_WAIT)?;
        let export_ms = ms(at.duration_since(t));
        let grown = vm_hwm_kb().saturating_sub(before);
        if state != JobState::Done {
            return Err(format!("export {name} : {state:?}"));
        }
        let bytes = std::fs::metadata(&path).map_or(0, |m| m.len());
        let _ = std::fs::remove_file(&path);
        res.insert(
            name.to_owned(),
            json!({"export_ms": export_ms, "export_vm_hwm_kb": grown,
                   "vm_hwm_before_kb": before, "bytes": bytes}),
        );
    }
    reader.stop();
    Ok(json!({
        "file": args.file.display().to_string(),
        "messages": n,
        "seed_ms": seed_ms,
        "counts": total,
        "opened": opened_json(&o),
        "export": res,
    }))
}

// ------------------------------------------------------------------------- ordonnanceur

/// 100 000 `nav_targets` et 10 000 `report_counts` : durées des appels, en µs.
fn overhead_phase(e: &Engine, o: &Opened) -> Result<Value, String> {
    let mut nav = Vec::with_capacity(OVERHEAD_NAV);
    for i in 0..OVERHEAD_NAV {
        let p = u32::try_from((i as u64 * 7_919) % u64::from(o.total)).unwrap_or(0);
        let t = Instant::now();
        e.nav_targets(o.sid, o.video, NavMode::All, p)
            .map_err(api("nav_targets"))?;
        nav.push(us(t.elapsed()));
    }
    let (mut cnt, mut deferred) = (Vec::with_capacity(OVERHEAD_COUNTS), 0);
    for _ in 0..OVERHEAD_COUNTS {
        let t = Instant::now();
        let r = e
            .report_counts(o.sid, ReportFilter::default())
            .map_err(api("report_counts"))?;
        cnt.push(us(t.elapsed()));
        deferred += u32::from(matches!(r, Reply::Deferred { .. }));
    }
    Ok(
        json!({"nav_targets": summary(&nav), "report_counts": summary(&cnt),
              "report_counts_deferred": deferred}),
    )
}

fn task_overhead(args: &Args) -> Result<Value, String> {
    let b = start(args, LaunchPolicy::OnDemand, None)?;
    let reader = Reader::start(Arc::clone(&b.rx));
    let e = &*b.engine;
    let o = open(&b, args, false)?;
    let idle = overhead_phase(e, &o)?;
    let looping = Looping::start(Arc::clone(&b.engine), o.sid, false, None);
    let t = Instant::now();
    while !analysis_active(e, o.sid)? {
        if t.elapsed() > Duration::from_secs(60) {
            return Err("analyse jamais lancée".into());
        }
        thread::sleep(Duration::from_millis(1));
    }
    let t = Instant::now();
    let busy = overhead_phase(e, &o)?;
    let busy_s = t.elapsed().as_secs_f64();
    let active_at_end = analysis_active(e, o.sid)?;
    let launched = looping.stop()?;
    let finals = analysis_finals(e, o.sid, &reader)?;
    reader.stop();
    Ok(json!({
        "file": args.file.display().to_string(),
        "opened": opened_json(&o),
        "api_overhead_us": {"idle": idle, "analysis": busy},
        "analysis": {"phase_s": busy_s, "launched": launched, "active_at_end": active_at_end,
                     "finals": finals},
    }))
}

/// Indexation puis analyses complètes, lecteur à 10 Hz ou aucun lecteur.
fn task_events(args: &Args, with_reader: bool) -> Result<Value, String> {
    let b = start(args, LaunchPolicy::Always, None)?;
    let e = &*b.engine;
    let stop = Arc::new(AtomicBool::new(false));
    let max = Arc::new(AtomicUsize::new(0));
    let read = Arc::new(AtomicUsize::new(0));
    let resyncs = Arc::new(AtomicUsize::new(0));
    let handle = {
        let (stop, max, read, resyncs, rx) = (
            Arc::clone(&stop),
            Arc::clone(&max),
            Arc::clone(&read),
            Arc::clone(&resyncs),
            Arc::clone(&b.rx),
        );
        thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(if with_reader { 100 } else { 10 }));
                max.fetch_max(rx.pending(), Ordering::SeqCst);
                if with_reader {
                    while let Some(ev) = rx.try_recv() {
                        read.fetch_add(1, Ordering::SeqCst);
                        if ev == Event::Resync {
                            resyncs.fetch_add(1, Ordering::SeqCst);
                        }
                    }
                }
            }
        })
    };
    let t0 = Instant::now();
    let sid = e.open(&args.file, None);
    poll_session(e, LONG_WAIT, |s| {
        s.file.as_ref().is_some_and(|f| f.index.complete)
    })?;
    let index_ms = ms(t0.elapsed());
    // Analyses lancées (politique `Always`) puis finies.
    let (mut transport, mut syntax) = (None, None);
    loop {
        let jobs = e.jobs(sid).map_err(api("jobs"))?.value.jobs;
        for j in &jobs {
            match j.kind {
                JobKind::Transport => transport = Some(j.state),
                JobKind::SyntaxCheck => syntax = Some(j.state),
                _ => {}
            }
        }
        let done = |s: Option<JobState>| {
            s.is_some_and(|s| !matches!(s, JobState::Pending | JobState::Running))
        };
        if done(transport) && done(syntax) {
            break;
        }
        if t0.elapsed() > LONG_WAIT {
            return Err("analyses jamais finies".into());
        }
        thread::sleep(Duration::from_millis(50));
    }
    let total_ms = ms(t0.elapsed());
    stop.store(true, Ordering::SeqCst);
    handle.join().map_err(|_| "lecteur paniqué")?;
    let pending_at_end = b.rx.pending();
    let (mut left, mut left_resyncs) = (0, 0);
    while let Some(ev) = b.rx.try_recv() {
        left += 1;
        left_resyncs += usize::from(ev == Event::Resync);
    }
    Ok(json!({
        "file": args.file.display().to_string(),
        "reader": if with_reader { "10hz" } else { "none" },
        "index_ms": index_ms,
        "total_ms": total_ms,
        "transport": format!("{transport:?}"),
        "syntax": format!("{syntax:?}"),
        "events_pending_max": max.load(Ordering::SeqCst),
        "events_read": read.load(Ordering::SeqCst),
        "resyncs_read": resyncs.load(Ordering::SeqCst),
        "pending_at_end": pending_at_end,
        "left_in_queue": left,
        "left_resyncs": left_resyncs,
    }))
}

// ------------------------------------------------------------------------- nav_targets

fn task_nav_worst(args: &Args) -> Result<Value, String> {
    let bench = start(args, LaunchPolicy::OnDemand, None)?;
    let e = &*bench.engine;
    let o = open(&bench, args, false)?;
    let mut modes = serde_json::Map::new();
    for mode in [NavMode::All, NavMode::Rap, NavMode::Intra] {
        let (mut v, mut scan, mut worst) = (Vec::with_capacity(o.total as usize), 0, (0.0, 0));
        for p in 0..o.total {
            let started = Instant::now();
            e.nav_targets(o.sid, o.video, mode, p)
                .map_err(api("nav_targets"))?;
            let d = us(started.elapsed());
            scan = scan.max(ma_engine::last_nav_scan());
            if d > worst.0 {
                worst = (d, p);
            }
            v.push(d);
        }
        modes.insert(
            format!("{mode:?}"),
            json!({"us": summary(&v), "worst_pres": worst.1, "max_scan": scan}),
        );
    }
    // Majorant : 4 recherches au plafond, chaque entrée lue comme `frames::entry_at`.
    let media = e.test_media(o.sid).ok_or("média absent")?;
    let src = media.source(o.video).ok_or("source absente")?;
    let len = src.len();
    let reads = 4 * MAX_NAV_SCAN;
    let started = Instant::now();
    let mut found = 0_u32;
    for i in 0..reads {
        let p = i % len;
        if let Some(d) = src.decode_idx_of(p)
            && std::hint::black_box(src.entry(d)).is_some()
        {
            found += 1;
        }
    }
    let cap_ms = ms(started.elapsed());
    Ok(json!({
        "file": args.file.display().to_string(),
        "frames": o.total,
        "modes": modes,
        "cap": {"reads": reads, "entries_found": found, "ms": cap_ms,
                "ns_per_read": cap_ms * 1e6 / f64::from(reads), "max_nav_scan": MAX_NAV_SCAN},
    }))
}

fn task_index_only(args: &Args) -> Result<Value, String> {
    let b = start(args, LaunchPolicy::OnDemand, None)?;
    let reader = Reader::start(Arc::clone(&b.rx));
    let o = open(&b, args, false)?;
    let deadline = Instant::now() + Duration::from_secs(10);
    let index_final = loop {
        if let Some(at) = reader.with(|s| s.index_final) {
            break Some(at);
        }
        if Instant::now() >= deadline {
            break None;
        }
        thread::sleep(Duration::from_millis(5));
    };
    reader.stop();
    Ok(json!({
        "file": args.file.display().to_string(),
        "opened": opened_json(&o),
        "poll_ms": POLL_MS.load(Ordering::SeqCst),
        "declared_checks": !args.no_declared,
        "index_job_ms": index_final.map(|at| ms(at.duration_since(o.t0))),
        "vm_hwm_kb": vm_hwm_kb(),
    }))
}

// ------------------------------------------------------------------------- passes de fond

/// Octets lus et à lire par la passe en cours de `kind`.
fn pass_bytes(e: &Engine, sid: SessionId, kind: AnalysisKind) -> Result<(u64, u64), String> {
    let a = e.analyses(sid).map_err(api("analyses"))?.value;
    Ok(a.analyses
        .iter()
        .find(|x| x.kind == kind)
        .and_then(|x| x.current)
        .map_or((0, 0), |c| (c.bytes_done, c.bytes_total)))
}

fn pass_window() -> Duration {
    Duration::from_secs(PASS_WINDOW_S.load(Ordering::SeqCst))
}

/// Une passe (`kinds`, progression lue sur `probe`) lancée, attendue au plus `pass_window()`,
/// annulée sinon.
fn one_pass(
    e: &Engine,
    sid: SessionId,
    reader: &Reader,
    kinds: Vec<AnalysisKind>,
    probe: AnalysisKind,
) -> Result<Value, String> {
    let t0 = Instant::now();
    let job = *e
        .start_analysis(sid, kinds)
        .map_err(api("start_analysis"))?
        .value
        .jobs
        .first()
        .ok_or("aucune tâche lancée")?;
    let (state, ms_total, cancel_ms, cancel_return_ms) =
        if let Ok((state, at)) = reader.wait_final(job, pass_window()) {
            (state, Some(ms(at.duration_since(t0))), None, None)
        } else {
            let asked = Instant::now();
            e.cancel_job(sid, job).map_err(api("cancel_job"))?;
            let return_ms = ms(asked.elapsed());
            let (state, at) = reader.wait_final(job, Duration::from_secs(60))?;
            (
                state,
                None,
                Some(ms(at.duration_since(asked))),
                Some(return_ms),
            )
        };
    let elapsed = ms_total.unwrap_or_else(|| ms(t0.elapsed()));
    let (done_b, total_b) = pass_bytes(e, sid, probe)?;
    #[expect(clippy::cast_precision_loss, reason = "débit publié")]
    let mib = done_b as f64 / f64::from(1 << 20);
    Ok(json!({
        "kind": format!("{probe:?}"),
        "state": format!("{state:?}"),
        "ms": ms_total,
        "elapsed_ms": elapsed,
        "bytes_done": done_b,
        "bytes_total": total_b,
        "mib_per_s": mib / (elapsed / 1000.0),
        "cancel_ms": cancel_ms,
        "cancel_return_ms": cancel_return_ms,
    }))
}

fn task_passes(args: &Args, with_nav: bool) -> Result<Value, String> {
    let bench = start(args, LaunchPolicy::OnDemand, None)?;
    let reader = Reader::start(Arc::clone(&bench.rx));
    let o = open(&bench, args, true)?;
    let nav = nav_for(&bench, &o, args.area, &args.file, args.variant)?;
    let total = o.total;
    if total < 5 {
        return Err(format!("{total} image(s) : le banc en demande au moins 5"));
    }
    nav.fetch(0)?;
    let stop = AtomicBool::new(false);
    let (passes, steps) = thread::scope(|scope| {
        let navigator = with_nav.then(|| {
            let (nav, stop) = (&nav, &stop);
            scope.spawn(move || -> Result<Vec<f64>, String> {
                let from = total / 4;
                let span = total - from;
                let mut took = Vec::new();
                let mut i = 0;
                while !stop.load(Ordering::SeqCst) {
                    let (dt, _) = nav.fetch(from + i % span)?;
                    took.push(ms(dt));
                    i += 1;
                }
                Ok(took)
            })
        });
        let passes = (|| -> Result<Vec<Value>, String> {
            // La navigation a démarré (la barrière est tenue) avant le lancement des passes.
            thread::sleep(Duration::from_millis(500));
            Ok(vec![
                one_pass(
                    &bench.engine,
                    o.sid,
                    &reader,
                    vec![AnalysisKind::Tr101290, AnalysisKind::Bitrate],
                    AnalysisKind::Tr101290,
                )?,
                one_pass(
                    &bench.engine,
                    o.sid,
                    &reader,
                    vec![AnalysisKind::Syntax],
                    AnalysisKind::Syntax,
                )?,
            ])
        })();
        stop.store(true, Ordering::SeqCst);
        let steps = match navigator {
            Some(h) => Some(h.join().map_err(|_| "navigation : panique".to_owned())??),
            None => None,
        };
        Ok::<_, String>((passes?, steps))
    })?;
    let mut j = common_json(&bench, args, &o);
    j["passes_nav"] = json!(with_nav);
    j["pass_window_s"] = json!(pass_window().as_secs());
    j["passes"] = Value::Array(passes);
    j["nav_steps"] = steps.map_or(Value::Null, |v| {
        let n = v.len();
        let mut s = summary(&v);
        s["n"] = json!(n);
        s
    });
    j["rss_max_kib"] = json!(vm_hwm_kb());
    reader.stop();
    Ok(j)
}

// ------------------------------------------------------------------------- timing et buffers

/// Réponse d'une requête, différée ou non, et sa durée.
fn answered<T>(
    e: &Engine,
    sid: SessionId,
    ask: impl FnOnce() -> Result<Reply<T>, ApiError>,
    take: impl Fn(JobResult) -> Option<T>,
) -> Result<(T, Duration), String> {
    let t0 = Instant::now();
    let job = match ask().map_err(api("requête"))? {
        Reply::Ready { value, .. } => return Ok((value, t0.elapsed())),
        Reply::Deferred { job, .. } => job,
    };
    loop {
        match e.job_result(sid, job) {
            Ok(a) => {
                let value = take(a.value).ok_or("résultat inattendu")?;
                return Ok((value, t0.elapsed()));
            }
            Err(ApiError::NotReady { .. }) if t0.elapsed() < LONG_WAIT => {
                thread::sleep(Duration::from_millis(1));
            }
            Err(err) => return Err(format!("requête différée : {err:?}")),
        }
    }
}

fn task_timing(args: &Args, at_s: u32) -> Result<Value, String> {
    /// Ticks de l'axe par seconde.
    const SECOND: i64 = 27_000_000;
    let bench = start(args, LaunchPolicy::OnDemand, None)?;
    let reader = Reader::start(Arc::clone(&bench.rx));
    let o = open(&bench, args, false)?;
    let e = &*bench.engine;
    let mut passes = Vec::new();
    for kind in [
        AnalysisKind::Tr101290,
        AnalysisKind::Timing,
        AnalysisKind::Buffers,
    ] {
        passes.push(one_pass(e, o.sid, &reader, vec![kind], kind)?);
    }
    let view = answered(
        e,
        o.sid,
        || e.timing_view(o.sid, o.video, false),
        |r| match r {
            JobResult::TimingView { value } => Some(value),
            _ => None,
        },
    )?
    .0;
    let series = |curves: Vec<CurveName>, from: i64, to: i64| {
        let query = SeriesQuery {
            video: o.video,
            audio: None,
            curves,
            from,
            to,
            points: 1_400,
            cpb: None,
        };
        answered(
            e,
            o.sid,
            || e.timing_series(o.sid, query),
            |r| match r {
                JobResult::TimingSeries { value } => Some(value),
                _ => None,
            },
        )
    };
    let shown = [
        ("drift", vec![CurveName::Margin, CurveName::Cadence]),
        ("buffer", vec![CurveName::Tb, CurveName::Mb, CurveName::Eb]),
    ];
    let mut windows = Vec::new();
    for (name, curves) in shown {
        let whole = ms(series(curves.clone(), 0, view.duration.max(1))?.1);
        let mut took = Vec::new();
        for k in 0..40 {
            let from = (view.duration - SECOND).max(0) / 40 * k;
            took.push(ms(series(curves.clone(), from, from + SECOND)?.1));
        }
        windows.push(json!({"curves": name, "whole_ms": whole, "second": summary(&took)}));
    }
    let picture = |idx: u32| {
        answered(
            e,
            o.sid,
            || e.timing_picture(o.sid, o.video, idx, true),
            |r| match r {
                JobResult::TimingPicture { value } => Some(value),
                _ => None,
            },
        )
    };
    let seconds = u32::try_from(view.duration / SECOND).unwrap_or(u32::MAX);
    let wanted = u64::from(o.total) * u64::from(at_s) / u64::from(seconds.max(1));
    let idx = u32::try_from(wanted).unwrap_or(u32::MAX).min(o.total - 1);
    let (at, took) = picture(idx)?;
    let (mut others, mut known) = (Vec::new(), 0);
    for k in 0..20 {
        let (p, t) = picture(o.total / 20 * k)?;
        known += u32::from(p.eb_delay.is_some());
        others.push(ms(t));
    }
    reader.stop();
    Ok(json!({
        "file": args.file.display().to_string(),
        "opened": opened_json(&o),
        "passes": passes,
        "windows": windows,
        "eb_delay": {
            "decode_idx": idx,
            "at": at.at,
            "ticks": at.eb_delay,
            "ms": ms(took),
            "others": summary(&others),
            "others_known": known,
        },
        "vm_hwm_kb": vm_hwm_kb(),
    }))
}

/// Premiers octets lus d'une analyse, puis son état final et son instant (ms).
type Progress = (Option<f64>, Option<(String, f64)>);

fn task_auto_wait(args: &Args, late: bool) -> Result<Value, String> {
    let bench = start(args, LaunchPolicy::Auto, None)?;
    let reader = Reader::start(Arc::clone(&bench.rx));
    let o = open(&bench, args, !late)?;
    let e = &*bench.engine;
    if late {
        thread::sleep(Duration::from_millis(100));
        let req = FrameRequest {
            video: o.video,
            pres_idx: 0,
            region: None,
            out_width: FIRST.w,
            out_height: FIRST.h,
        };
        frame(e, o.sid, req)?;
    }
    let mut asked = None;
    let mut seen: HashMap<String, Progress> = HashMap::new();
    while o.t0.elapsed() < LONG_WAIT {
        if asked.is_none() && e.timing_view(o.sid, o.video, true).is_ok() {
            asked = Some(ms(o.t0.elapsed()));
        }
        let all = e.analyses(o.sid).map_err(api("analyses"))?.value.analyses;
        let now = ms(o.t0.elapsed());
        for a in all.iter().filter(|a| a.available) {
            let s = seen.entry(format!("{:?}", a.kind)).or_default();
            let Some(c) = a.current else { continue };
            if c.bytes_done > 0 && s.0.is_none() {
                s.0 = Some(now);
            }
            if c.state != RunState::Running && s.1.is_none() {
                s.1 = Some((format!("{:?}", c.state), now));
            }
        }
        let waiting = all.iter().any(|a| {
            // Encore à lancer, ou en cours ; une analyse à la demande ne se lance pas seule.
            a.available && a.wait.is_none() && seen[&format!("{:?}", a.kind)].1.is_none()
        });
        if asked.is_some() && !waiting {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    reader.stop();
    let kinds: Vec<Value> = seen
        .iter()
        .map(|(kind, (first, end))| {
            json!({"kind": kind, "first_bytes_ms": first,
                   "end_ms": end.as_ref().map(|e| e.1), "state": end.as_ref().map(|e| &e.0)})
        })
        .collect();
    Ok(json!({
        "file": args.file.display().to_string(),
        "opened": opened_json(&o),
        "tab_ms": asked,
        "analyses": kinds,
        "vm_hwm_kb": vm_hwm_kb(),
    }))
}

fn main() -> ExitCode {
    let result = parse_args().and_then(|args| {
        let j = match args.task {
            Task::Nav => task_nav(&args),
            Task::Thumbs => task_thumbs(&args),
            Task::Cancel(kind, after) => task_cancel(&args, kind, after),
            Task::Export(n) => task_export(&args, n),
            Task::Overhead => task_overhead(&args),
            Task::Events { reader } => task_events(&args, reader),
            Task::NavWorst => task_nav_worst(&args),
            Task::IndexOnly => task_index_only(&args),
            Task::Passes { nav } => task_passes(&args, nav),
            Task::Timing { at_s } => task_timing(&args, at_s),
            Task::AutoWait { late } => task_auto_wait(&args, late),
        }?;
        if let Some(dir) = args.json.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let text = serde_json::to_string_pretty(&j).map_err(|e| e.to_string())?;
        std::fs::write(&args.json, text + "\n").map_err(|e| format!("{}: {e}", args.json.display()))
    });
    ma_store::release_shared_workspace();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("session_bench : {e}");
            ExitCode::FAILURE
        }
    }
}
