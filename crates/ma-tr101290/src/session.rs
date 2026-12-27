//! Analyse de transport d'un fichier ouvert ([`TransportAnalysis`]) : contrôles TR 101 290
//! ([`TrObserver`]) et débits ([`BitrateObserver`]), lancés avec l'indexation ou à la demande,
//! relancés par une réanalyse qui remplace la précédente (D4), annulable et suivie.
//!
//! # Lancement
//!
//! - **avec l'indexation** ([`Launch::WithIndex`]) : [`TransportAnalysis::prepare`] commence
//!   l'analyse du genre (`begin_run`) et rend son observateur, à brancher sur la passe
//!   d'indexation (`TsFile::start_observed`) : une seule lecture du fichier ;
//! - **à la demande** ([`Launch::OnDemand`]) : rien à l'ouverture (états vides, aucune analyse
//!   en base) ; [`TransportAnalysis::analyze`] la lance.
//!
//! # Réanalyse
//!
//! [`TransportAnalysis::analyze`] valide les réglages ([`TrConfig::validate`]), commence une
//! analyse de chaque genre demandé (le commencement supprime l'analyse précédente du genre et ses
//! résultats, D4) et rend leurs identifiants, arrête le travail en cours de ces genres sans
//! l'attendre, puis lance un fil `ma-tr` : attente **annulable** de l'index complet
//! (`TsIndex::progress().complete`), sans sondage (fin de passe notifiée,
//! `TsIndex::wait_pass_end`, par tranches de [`WAIT_SLICE`] pour consulter l'annulation), puis
//! passe `ma_ts::observe` sur le lecteur
//! attaché ([`TransportAnalysis::attach`] : lectures directes comptées, jamais le cache de
//! navigation), avec les discontinuités déclarées de [`AnalysisOptions::discontinuities`] (la
//! liste partagée de l'index ; annulation consultée à chaque bloc et tous les
//! `PUBLISH_CHECK_PACKETS` créneaux). Le code d'observation est celui de la passe d'indexation.
//!
//! # Une seule analyse courante par genre (Review Focus 2)
//!
//! - les lancements (`analyze`, `cancel`) sont sérialisés par un verrou : la dernière analyse
//!   lancée est la dernière commencée, donc la courante de son genre ;
//! - une analyse remplacée ne peut plus rien écrire : l'écrivain jette tout lot d'une analyse
//!   qui n'est plus la courante de son genre (`Store::current_run`, `is_live`), et ses
//!   observateurs se détachent dès qu'ils le constatent ;
//! - chaque observateur lancé est enveloppé dans une **barrière** (`Gated`) qui partage avec
//!   l'analyse un « couloir » (`Lane`) : un couloir arrêté ferme son observateur au prochain
//!   événement (`abort(Cancelled)`), et la fin de passe (`finish`) et l'annulation s'excluent
//!   (une passe arrivée au bout reste `Complete`, une annulation gagnée reste `Cancelled`).
//!
//! # Annulation
//!
//! [`TransportAnalysis::cancel`] arrête les couloirs en cours et écrit lui-même
//! `end_run(Cancelled)` (validation attendue) : l'état est lisible dès son retour, sans attendre
//! que le fil termine sa lecture en cours. L'observateur, fermé ensuite par sa barrière, écrit ses
//! résultats partiels (gardés, C10). `abort` ne passe pas par `TrAnalyzer::finish` : une analyse
//! annulée peut garder des indicateurs `Pending` (résultat partiel accepté).

use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use ma_core::{Discontinuities, Indicator};
use ma_io::{IoError, ReadAt};
use ma_store::{
    BitrateStats, PcrInfoRow, RunId, RunInfo, RunKind, RunStatus, SLICE_TICKS, SeriesPoint, Store,
    StoreError, TrStateRow, TrSummaryRow,
};
use ma_ts::{IndexError, IndexOptions, PacketFormat, PacketObserver, ScanEvent, TsIndex, observe};

use crate::bitrate::BitrateObserver;
use crate::config::{TrConfig, TrConfigError};
use crate::observer::TrObserver;

/// Moment du lancement d'un greffon d'analyse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Launch {
    /// Greffé sur la passe d'indexation (une seule lecture du fichier).
    WithIndex,
    /// Lancé seulement par [`TransportAnalysis::analyze`].
    OnDemand,
}

/// Lancement par défaut des contrôles TR 101 290 : à la demande. Règle des 10 % (spec §6) : greffés
/// sur l'indexation, ils la ralentissent de 98 % sur `uhd_big` et de 22 % sur `mpts_long`
/// (`docs/09-mesures-m3.md` §1).
pub const DEFAULT_TR_LAUNCH: Launch = Launch::OnDemand;
/// Lancement par défaut des débits : à la demande. Règle des 10 % : greffés sur l'indexation, ils
/// la ralentissent de 43 % sur `uhd_big` et de 22 % sur `mpts_long` (`docs/09-mesures-m3.md` §1).
pub const DEFAULT_BITRATE_LAUNCH: Launch = Launch::OnDemand;

/// Réglages de l'analyse de transport d'un fichier.
#[derive(Debug, Clone)]
pub struct AnalysisOptions {
    /// Réglages des contrôles de l'analyse d'ouverture.
    pub config: TrConfig,
    pub tr: Launch,
    pub bitrate: Launch,
    /// Discontinuités déclarées hors bande (ressource segmentée) : le **même** `Arc` que celui
    /// de l'index (`ma_ts::IndexOptions::discontinuities`). Au premier paquet d'offset ≥ chacune,
    /// la continuité (1.4) de chaque PID repart sans erreur et le PCR suivant de chaque PID est
    /// lu comme s'il portait `discontinuity_indicator` (2.3a, 2.3b, 2.4). Défaut : liste vide.
    pub discontinuities: Arc<Discontinuities>,
    /// Limites qui touchent un segment reconstitué (offsets triés ; `ma_open` : début de chaque
    /// segment reconstitué et du 1er segment listé qui suit des segments reconstitués). Un
    /// défaut de continuité (1.4) au 1er paquet de chaque PID qui suit l'une d'elles, ou de PCR
    /// au 1er PCR de chaque PID, devient un avertissement marqué `reconstructed`
    /// (HLS.RECON.06). Seule la gravité change. Défaut : vide.
    pub soft_boundaries: Arc<[u64]>,
}

impl Default for AnalysisOptions {
    /// Réglages de la norme, lancements [`DEFAULT_TR_LAUNCH`] et [`DEFAULT_BITRATE_LAUNCH`].
    fn default() -> AnalysisOptions {
        AnalysisOptions {
            config: TrConfig::default(),
            tr: DEFAULT_TR_LAUNCH,
            bitrate: DEFAULT_BITRATE_LAUNCH,
            discontinuities: Discontinuities::empty(),
            soft_boundaries: Arc::from([]),
        }
    }
}

/// Tranche de l'attente de l'index complet (fin de passe notifiée) : l'annulation, la base et
/// l'échec des observateurs d'ouverture sont consultés entre deux tranches.
const WAIT_SLICE: Duration = Duration::from_millis(100);

/// Échec d'un lancement ([`TransportAnalysis::analyze`]).
#[derive(Debug, thiserror::Error)]
pub enum AnalyzeError {
    /// Réglages refusés ([`TrConfig::validate`]) : aucune analyse commencée.
    #[error(transparent)]
    Config(TrConfigError),
    /// Base de travail (`Discarded` après `close` du média…) ; `Io` si le fil ne peut pas être
    /// créé.
    #[error(transparent)]
    Store(StoreError),
}

/// Cause de l'échec (`RunStatus::Failed`) d'une analyse de transport
/// ([`TransportAnalysis::failure`]).
#[derive(Debug, thiserror::Error)]
pub enum TransportFailure {
    /// L'indexation s'est terminée sans index complet (réanalyse qui l'attendait).
    #[error("indexation inachevée")]
    Unindexed,
    /// Lecture du fichier (modifié, tronqué…).
    #[error(transparent)]
    Io(IoError),
    /// Base de travail (écrivain arrêté sur une erreur, base supprimée…).
    #[error(transparent)]
    Store(StoreError),
}

/// Cause gardée par un couloir (copiée à chaque lecture : `IndexError` n'est pas `Clone`).
#[derive(Debug)]
enum Failure {
    Unindexed,
    Pass(IndexError),
}

impl From<StoreError> for AnalyzeError {
    fn from(e: StoreError) -> AnalyzeError {
        AnalyzeError::Store(e)
    }
}

/// Durée d'une tranche de débit (`SLICE_TICKS` à 27 MHz) : 100 ms.
const SLICE: Duration = Duration::from_millis(100);

const _: () = assert!(SLICE_TICKS == 2_700_000);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

// ------------------------------------------------------------------ travail en cours

/// Compte du travail en cours (couloirs ouverts, fils `ma-tr` vivants) et attente de sa fin.
#[derive(Default)]
struct Busy {
    count: Mutex<usize>,
    idle: Condvar,
}

impl Busy {
    fn enter(&self) {
        *lock(&self.count) += 1;
    }

    fn leave(&self) {
        let mut n = lock(&self.count);
        *n = n.saturating_sub(1);
        if *n == 0 {
            self.idle.notify_all();
        }
    }

    fn wait(&self, timeout: Duration) -> bool {
        let n = lock(&self.count);
        let (n, _) = self
            .idle
            .wait_timeout_while(n, timeout, |n| *n > 0)
            .unwrap_or_else(PoisonError::into_inner);
        *n == 0
    }
}

/// Fil compté tant qu'il vit (panique comprise).
struct BusyGuard(Arc<Busy>);

impl Drop for BusyGuard {
    fn drop(&mut self) {
        self.0.leave();
    }
}

// ------------------------------------------------------------------ couloirs

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Passe en cours.
    Running,
    /// Arrêté (annulation, remplacement) : l'observateur sera fermé.
    Stopped,
    /// Fin de passe engagée : l'analyse finit `Complete`, l'annulation arrive trop tard.
    Finishing,
}

/// Analyse lancée d'un genre : partagée par l'analyse de transport et la barrière de son
/// observateur.
struct Lane {
    kind: RunKind,
    run: RunId,
    phase: Mutex<Phase>,
    /// Miroir de `Phase::Stopped`, lu à chaque événement sans verrou.
    stopped: AtomicBool,
    ended: AtomicBool,
    busy: Arc<Busy>,
    /// Première cause d'échec de l'analyse du couloir.
    failure: Mutex<Option<Failure>>,
}

impl Lane {
    fn new(kind: RunKind, run: RunId, busy: &Arc<Busy>) -> Arc<Lane> {
        busy.enter();
        Arc::new(Lane {
            kind,
            run,
            phase: Mutex::new(Phase::Running),
            stopped: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            busy: Arc::clone(busy),
            failure: Mutex::new(None),
        })
    }

    /// Garde la cause d'échec `f` (la première seulement).
    fn fail(&self, f: Failure) {
        lock(&self.failure).get_or_insert(f);
    }

    /// Garde l'erreur de base `e` rendue par l'observateur du couloir et la rend.
    fn keep(&self, e: StoreError) -> StoreError {
        let kept = IndexError::Store(e);
        let back = kept.reissue();
        self.fail(Failure::Pass(kept));
        match back {
            IndexError::Store(e) => e,
            // `reissue` garde la variante.
            IndexError::Io(_) | IndexError::Cancelled => StoreError::WriterStopped,
        }
    }

    /// Cause d'échec gardée (copie).
    fn failure(&self) -> Option<TransportFailure> {
        match lock(&self.failure).as_ref()? {
            Failure::Unindexed => Some(TransportFailure::Unindexed),
            Failure::Pass(e) => match e.reissue() {
                IndexError::Io(e) => Some(TransportFailure::Io(e)),
                IndexError::Store(e) => Some(TransportFailure::Store(e)),
                IndexError::Cancelled => None,
            },
        }
    }

    /// Arrête le couloir ; vrai s'il était en cours (ni arrêté, ni en fin de passe).
    fn stop(&self) -> bool {
        let mut phase = lock(&self.phase);
        if *phase != Phase::Running {
            return false;
        }
        *phase = Phase::Stopped;
        self.stopped.store(true, Ordering::SeqCst);
        true
    }

    fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    /// Engage la fin de passe ; faux si le couloir est arrêté.
    fn start_finish(&self) -> bool {
        let mut phase = lock(&self.phase);
        if *phase == Phase::Stopped {
            return false;
        }
        *phase = Phase::Finishing;
        true
    }

    /// L'observateur du couloir est fermé (une seule fois).
    fn end(&self) {
        if !self.ended.swap(true, Ordering::SeqCst) {
            self.busy.leave();
        }
    }
}

/// Passe d'indexation vue par les barrières des observateurs d'ouverture.
const PASS_RUNNING: u8 = 0;
const PASS_DONE: u8 = 1;
const PASS_FAILED: u8 = 2;
/// Passe annulée (`abort(Cancelled)`) : les réanalyses qui l'attendent finissent `Cancelled`.
const PASS_CANCELLED: u8 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GateState {
    Open,
    /// `finish` de l'observateur a échoué : seul `abort` lui est encore dû.
    Failing,
    Closed,
}

/// Barrière d'un observateur (voir la documentation du module).
struct Gated {
    inner: Box<dyn PacketObserver>,
    lane: Arc<Lane>,
    state: GateState,
    /// Passe d'indexation (observateurs d'ouverture seulement) : fin ou échec, pour l'attente des
    /// réanalyses.
    pass: Option<Arc<AtomicU8>>,
    /// La dernière erreur rendue vient de l'observateur : l'`abort` qui suit l'isole, la passe
    /// continue.
    isolated: bool,
}

impl Gated {
    fn boxed(
        inner: Box<dyn PacketObserver>,
        lane: Arc<Lane>,
        pass: Option<Arc<AtomicU8>>,
    ) -> Box<dyn PacketObserver> {
        Box::new(Gated {
            inner,
            lane,
            state: GateState::Open,
            pass,
            isolated: false,
        })
    }

    fn mark_pass(&self, to: u8) {
        if let Some(p) = &self.pass {
            let _ = p.compare_exchange(PASS_RUNNING, to, Ordering::SeqCst, Ordering::SeqCst);
        }
    }

    fn close(&mut self, status: RunStatus) {
        if self.state != GateState::Closed {
            self.state = GateState::Closed;
            self.inner.abort(status);
            self.lane.end();
        }
    }

    /// Ferme l'observateur si son couloir est arrêté ; vrai s'il reste ouvert.
    fn live(&mut self) -> bool {
        if self.state != GateState::Open {
            return false;
        }
        if self.lane.is_stopped() {
            self.close(RunStatus::Cancelled);
            return false;
        }
        true
    }
}

impl PacketObserver for Gated {
    fn event(&mut self, ev: &ScanEvent<'_>, arrival: Option<i64>) {
        if self.live() {
            self.inner.event(ev, arrival);
        }
    }

    fn reference_time(&mut self, time: Option<(u16, i64)>) {
        self.inner.reference_time(time);
    }

    fn checkpoint(&mut self, index: &TsIndex, done: u64) -> Result<(), StoreError> {
        if !self.live() {
            return Ok(());
        }
        let r = self.inner.checkpoint(index, done);
        self.isolated = r.is_err();
        r.map_err(|e| self.lane.keep(e))
    }

    fn publish(&mut self, index: &TsIndex, done: u64) -> Result<(), StoreError> {
        if !self.live() {
            return Ok(());
        }
        let r = self.inner.publish(index, done);
        self.isolated = r.is_err();
        r.map_err(|e| self.lane.keep(e))
    }

    fn finish(&mut self, index: &TsIndex, end: u64) -> Result<(), StoreError> {
        self.mark_pass(PASS_DONE);
        if self.state != GateState::Open {
            return Ok(());
        }
        if !self.lane.start_finish() {
            self.close(RunStatus::Cancelled);
            return Ok(());
        }
        let r = self.inner.finish(index, end).map_err(|e| self.lane.keep(e));
        if r.is_err() {
            self.isolated = true;
            self.state = GateState::Failing;
        } else {
            self.state = GateState::Closed;
            self.lane.end();
        }
        r
    }

    fn abort(&mut self, status: RunStatus) {
        if !self.isolated {
            // Passe interrompue (annulation, lecture, base) : l'index ne sera pas complet.
            self.mark_pass(if status == RunStatus::Cancelled {
                PASS_CANCELLED
            } else {
                PASS_FAILED
            });
        }
        self.close(status);
    }
}

impl Drop for Gated {
    /// Observateur jamais branché, ou lâché sans fin : son analyse finit `Failed`.
    fn drop(&mut self) {
        if !self.isolated {
            self.mark_pass(PASS_FAILED);
        }
        self.close(RunStatus::Failed);
    }
}

// ------------------------------------------------------------------ analyse de transport

/// Réanalyse lancée par un fil `ma-tr` : ses couloirs et le drapeau d'annulation de sa passe
/// (levé quand tous ses couloirs sont arrêtés).
struct Job {
    cancel: AtomicBool,
    lanes: Vec<Arc<Lane>>,
}

impl Job {
    fn settle(&self) {
        if self.lanes.iter().all(|l| l.is_stopped()) {
            self.cancel.store(true, Ordering::SeqCst);
        }
    }
}

/// Analyse courante d'un genre.
struct Current {
    lane: Arc<Lane>,
    /// `None` : analyse d'ouverture (passe d'indexation, arrêtée par la barrière seule).
    job: Option<Arc<Job>>,
}

impl Current {
    fn stop(&self) -> bool {
        let was_running = self.lane.stop();
        if let Some(job) = &self.job {
            job.settle();
        }
        was_running
    }
}

struct Control {
    config: TrConfig,
    current: [Option<Current>; 6],
}

/// Couloirs et observateurs enveloppés d'un lancement.
type Launched = Vec<(Arc<Lane>, Box<dyn PacketObserver>)>;

/// Index et lecteur attachés.
type Attached = (Arc<TsIndex>, Arc<dyn ReadAt>);

/// État partagé avec les fils `ma-tr` (jamais l'analyse elle-même : son `Drop` les arrête).
struct Shared {
    store: Arc<Store>,
    attached: Mutex<Option<Attached>>,
    /// Notifiée par [`TransportAnalysis::attach`].
    attached_cv: Condvar,
    pass: Arc<AtomicU8>,
    busy: Arc<Busy>,
    /// Réveils des attentes de l'index complet ([`TransportAnalysis::index_wakeups`]).
    wakeups: AtomicU64,
    /// Discontinuités déclarées (`AnalysisOptions::discontinuities`) : analyses d'ouverture et
    /// réanalyses.
    discontinuities: Arc<Discontinuities>,
    /// Limites reconstituées (`AnalysisOptions::soft_boundaries`).
    soft_boundaries: Arc<[u64]>,
}

/// Analyse de transport d'un fichier ouvert (voir la documentation du module).
pub struct TransportAnalysis {
    shared: Arc<Shared>,
    format: PacketFormat,
    start: u64,
    bytes_total: u64,
    ctl: Mutex<Control>,
}

impl std::fmt::Debug for TransportAnalysis {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TransportAnalysis")
            .field("format", &self.format)
            .field("start", &self.start)
            .field("bytes_total", &self.bytes_total)
            .finish_non_exhaustive()
    }
}

fn slot(kind: RunKind) -> usize {
    match kind {
        RunKind::Tr => 0,
        RunKind::Bitrate => 1,
        RunKind::Syntax => 2,
        RunKind::Manifest => 3,
        RunKind::Timing => 4,
        RunKind::Buffers => 5,
    }
}

impl TransportAnalysis {
    /// Analyse de transport d'un fichier de format `format` dont la 1re synchro est à `start`
    /// et la taille `bytes_total`. Valide les réglages ([`TrConfig::validate`], aussi pour un
    /// lancement à la demande : ils deviennent la configuration courante), puis commence
    /// l'analyse de chaque greffon [`Launch::WithIndex`] (`begin_run`) et rend ses observateurs,
    /// à brancher sur la passe d'indexation ; puis [`TransportAnalysis::attach`].
    ///
    /// # Errors
    /// `Config` (réglages refusés : aucune analyse commencée) ; `Store` : celles de `begin_run`
    /// (`Discarded`, `WriterStopped`, `WriterFailed`).
    #[allow(clippy::type_complexity)] // signature de la fiche
    pub fn prepare(
        store: Arc<Store>,
        format: PacketFormat,
        start: u64,
        bytes_total: u64,
        opts: AnalysisOptions,
    ) -> Result<(Arc<TransportAnalysis>, Vec<Box<dyn PacketObserver>>), AnalyzeError> {
        let AnalysisOptions {
            config,
            tr,
            bitrate,
            discontinuities,
            soft_boundaries,
        } = opts;
        config.validate().map_err(AnalyzeError::Config)?;
        let shared = Arc::new(Shared {
            store,
            attached: Mutex::new(None),
            attached_cv: Condvar::new(),
            pass: Arc::new(AtomicU8::new(PASS_RUNNING)),
            busy: Arc::default(),
            wakeups: AtomicU64::new(0),
            discontinuities,
            soft_boundaries,
        });
        let ta = TransportAnalysis {
            shared,
            format,
            start,
            bytes_total,
            ctl: Mutex::new(Control {
                config: TrConfig::default(),
                current: [const { None }; 6],
            }),
        };
        let kinds: Vec<RunKind> = [(RunKind::Tr, tr), (RunKind::Bitrate, bitrate)]
            .into_iter()
            .filter(|(_, l)| *l == Launch::WithIndex)
            .map(|(k, _)| k)
            .collect();
        let launched = ta.launch(&kinds, &config, Some(&ta.shared.pass))?;
        let mut ctl = lock(&ta.ctl);
        ctl.config = config;
        let mut observers = Vec::with_capacity(launched.len());
        for (lane, obs) in launched {
            let k = slot(lane.kind);
            ctl.current[k] = Some(Current { lane, job: None });
            observers.push(obs);
        }
        drop(ctl);
        Ok((Arc::new(ta), observers))
    }

    /// Commence une analyse de chaque genre de `kinds` et rend son couloir et son observateur
    /// enveloppé. Sur une erreur, les observateurs déjà faits sont lâchés (`Failed`).
    fn launch(
        &self,
        kinds: &[RunKind],
        cfg: &TrConfig,
        pass: Option<&Arc<AtomicU8>>,
    ) -> Result<Launched, StoreError> {
        let store = &self.shared.store;
        let mut out = Vec::with_capacity(kinds.len());
        for &kind in kinds {
            let (run, inner): (RunId, Box<dyn PacketObserver>) = match kind {
                RunKind::Tr => {
                    let run = store.begin_run(kind, cfg.to_text(), self.bytes_total)?;
                    let obs = TrObserver::new(
                        Arc::clone(store),
                        run,
                        cfg.clone(),
                        self.format,
                        self.span(),
                    )
                    .with_discontinuities(&self.shared.discontinuities)
                    .with_soft_boundaries(&self.shared.soft_boundaries);
                    (run, Box::new(obs))
                }
                // La syntaxe vidéo n'est pas un greffon de transport (lancée par l'indexeur), ni
                // le contrôle du manifeste (tenu par le moteur).
                RunKind::Syntax | RunKind::Manifest | RunKind::Timing | RunKind::Buffers => {
                    continue;
                }
                RunKind::Bitrate => {
                    let run = store.begin_run(kind, String::new(), self.bytes_total)?;
                    (
                        run,
                        Box::new(BitrateObserver::new(Arc::clone(store), run, self.format)),
                    )
                }
            };
            let lane = Lane::new(kind, run, &self.shared.busy);
            let gated = Gated::boxed(inner, Arc::clone(&lane), pass.map(Arc::clone));
            out.push((lane, gated));
        }
        Ok(out)
    }

    /// Étendue analysée du fichier, de la 1re synchro à la fin : celle que découpent les tranches
    /// de l'histogramme TR 101 290 (`HIST_BUCKETS`).
    #[must_use]
    pub fn span(&self) -> Range<u64> {
        self.start..self.bytes_total
    }

    /// Index du fichier et lecteur des réanalyses (lectures directes comptées, jamais le cache
    /// de navigation : `TsFile::reader`). Une réanalyse demandée avant attend l'attachement.
    pub fn attach(&self, index: Arc<TsIndex>, src: Arc<dyn ReadAt>) {
        *lock(&self.shared.attached) = Some((index, src));
        self.shared.attached_cv.notify_all();
    }

    /// Réveils des attentes de l'index complet depuis la création (compteur de test : une
    /// attente se réveille à la fin de passe, ou toutes les [`WAIT_SLICE`]).
    #[doc(hidden)]
    #[must_use]
    pub fn index_wakeups(&self) -> u64 {
        self.shared.wakeups.load(Ordering::Relaxed)
    }

    /// Réglages des contrôles de l'analyse TR courante (ceux de la dernière lancée).
    #[must_use]
    pub fn config(&self) -> TrConfig {
        lock(&self.ctl).config.clone()
    }

    /// Valide `cfg` ([`TrConfig::validate`]), puis `begin_run` de chaque genre (les résultats
    /// précédents sont remplacés au lancement, D4), puis arrêt du travail en cours de ces genres
    /// (sans l'attendre : ses observateurs, déjà remplacés, se détachent sans rien écrire), puis
    /// fil « ma-tr » : attente annulable de l'index complet, puis `observe`. Rend l'analyse
    /// commencée de chaque genre, dans l'ordre de `kinds` : ce sont les analyses courantes de la
    /// base dès le retour.
    ///
    /// Seuls les genres de `kinds` sont arrêtés et relancés ; `cfg` devient la configuration
    /// courante si `kinds` contient [`RunKind::Tr`]. Un genre répété compte une fois ; `kinds`
    /// vide, ou réduit à [`RunKind::Syntax`] (qui n'est pas une analyse de transport) : rien
    /// (liste vide), après validation de `cfg`.
    ///
    /// # Errors
    /// `Config` (réglages refusés : aucune analyse commencée) ; `Store` : celles de `begin_run`
    /// (`Discarded` après `close` du média…), `Io` si le fil ne peut pas être créé (ses analyses
    /// finissent alors `Failed`).
    pub fn analyze(
        &self,
        kinds: &[RunKind],
        cfg: TrConfig,
    ) -> Result<Vec<(RunKind, RunId)>, AnalyzeError> {
        cfg.validate().map_err(AnalyzeError::Config)?;
        let mut wanted: Vec<RunKind> = Vec::with_capacity(2);
        for &k in kinds {
            if k != RunKind::Syntax && !wanted.contains(&k) {
                wanted.push(k);
            }
        }
        if wanted.is_empty() {
            return Ok(Vec::new());
        }
        let mut ctl = lock(&self.ctl);
        if self.shared.store.is_discarded() {
            return Err(StoreError::Discarded.into());
        }
        // Commencer d'abord : les observateurs remplacés se détachent sans rien écrire.
        let launched = self.launch(&wanted, &cfg, None)?;
        for &k in &wanted {
            if let Some(cur) = ctl.current[slot(k)].take() {
                cur.stop();
            }
        }
        if wanted.contains(&RunKind::Tr) {
            ctl.config = cfg;
        }
        let (lanes, observers): (Vec<_>, Vec<_>) = launched.into_iter().unzip();
        let runs: Vec<(RunKind, RunId)> = lanes.iter().map(|l| (l.kind, l.run)).collect();
        let job = Arc::new(Job {
            cancel: AtomicBool::new(false),
            lanes,
        });
        for lane in &job.lanes {
            ctl.current[slot(lane.kind)] = Some(Current {
                lane: Arc::clone(lane),
                job: Some(Arc::clone(&job)),
            });
        }
        drop(ctl);

        self.shared.busy.enter();
        let shared = Arc::clone(&self.shared);
        let thread_job = Arc::clone(&job);
        let start = self.start;
        let spawned = std::thread::Builder::new()
            .name("ma-tr".into())
            .spawn(move || run_job(&shared, &thread_job, observers, start));
        if let Err(e) = spawned {
            // Les observateurs sont lâchés avec la fermeture : leurs analyses finissent `Failed`.
            self.shared.busy.leave();
            for lane in &job.lanes {
                lane.stop();
            }
            job.settle();
            return Err(StoreError::Io(e).into());
        }
        Ok(runs)
    }

    /// Arrête le travail en cours sans rien écrire ni attendre (comme `Drop`) : les fils
    /// s'arrêtent au bloc suivant, leurs observateurs ferment leurs analyses `Cancelled`. Pour une
    /// fermeture (`MediaFile::close`, base supprimée ensuite) : [`TransportAnalysis::cancel`]
    /// attend l'écrivain (validation de `Cancelled`), ce qu'une fermeture ne doit jamais faire.
    /// Public parce que `ma-open` l'appelle à la fermeture ; `SyntaxAnalysis::stop`, de même rôle,
    /// est `pub(crate)` parce que son seul appelant est dans `ma-open`.
    pub fn stop(&self) {
        for cur in lock(&self.ctl).current.iter().flatten() {
            cur.stop();
        }
    }

    /// Annule le travail en cours : chaque analyse en cours passe à `Cancelled` (validation
    /// attendue : lisible au retour) ; ses résultats partiels restent. Les fils s'arrêtent au
    /// bloc suivant, sans être attendus ([`TransportAnalysis::wait_idle`]).
    pub fn cancel(&self) {
        let store = &self.shared.store;
        let mut wrote = false;
        let ctl = lock(&self.ctl);
        for cur in ctl.current.iter().flatten() {
            if cur.stop()
                && store.current_run(cur.lane.kind) == Some(cur.lane.run)
                && store.end_run(cur.lane.run, RunStatus::Cancelled).is_ok()
            {
                wrote = true;
            }
        }
        drop(ctl);
        if wrote {
            let _ = store.flush();
        }
    }

    /// Cause de l'échec (`RunStatus::Failed`) d'une analyse courante : lecture du fichier, base
    /// (une erreur rendue par l'écrivain, à la publication ou à la fin de passe), ou indexation
    /// finie sans index complet ; `None` si aucune n'a échoué (ou sans cause connue : observateur
    /// lâché sans fin).
    #[must_use]
    pub fn failure(&self) -> Option<TransportFailure> {
        lock(&self.ctl)
            .current
            .iter()
            .flatten()
            .find_map(|c| c.lane.failure())
    }

    /// Analyse courante validée du genre `kind` (`None` : jamais lancée).
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn run(&self, kind: RunKind) -> Result<Option<RunInfo>, StoreError> {
        self.shared.store.run_info(kind)
    }

    /// Attend la fin de tout le travail en cours (analyses d'ouverture, fils `ma-tr`) au plus
    /// `timeout` ; vrai s'il n'y en a plus.
    #[must_use]
    pub fn wait_idle(&self, timeout: Duration) -> bool {
        self.shared.busy.wait(timeout)
    }

    fn current(&self, kind: RunKind) -> Option<RunId> {
        self.shared.store.current_run(kind)
    }

    /// États des indicateurs de l'analyse TR courante (vide sans analyse).
    ///
    /// Une clé d'état devenue périmée (un PID passé dans un autre programme, ou retiré d'une
    /// PMT) reste en base avec son dernier état : chaque ligne était vraie pendant sa période.
    /// Deux lignes d'un même (indicateur, PID) avec des programmes différents sont donc
    /// possibles ; le filtrage revient à l'interface.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn states(&self) -> Result<Vec<TrStateRow>, StoreError> {
        match self.current(RunKind::Tr) {
            Some(run) => self.shared.store.tr_states(run),
            None => Ok(Vec::new()),
        }
    }

    /// Résumés de l'analyse TR courante pour les PID `pids` (vide : tous).
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn summary(&self, pids: &[u16]) -> Result<Vec<TrSummaryRow>, StoreError> {
        match self.current(RunKind::Tr) {
            Some(run) => self.shared.store.tr_summary(run, pids),
            None => Ok(Vec::new()),
        }
    }

    /// Histogramme des occurrences de `ind` (sur `pid`, ou tous) de l'analyse TR courante,
    /// ramené à `points` sommes.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn histogram(
        &self,
        ind: Indicator,
        pid: Option<u16>,
        points: u32,
    ) -> Result<Vec<u64>, StoreError> {
        match self.current(RunKind::Tr) {
            Some(run) => self.shared.store.tr_histogram(run, ind, pid, points),
            None => Ok(Vec::new()),
        }
    }

    /// Informations PCR du PID `pid` de l'analyse TR courante, ramenées à `points` groupes.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn pcr_info(&self, pid: u16, points: u32) -> Result<Vec<PcrInfoRow>, StoreError> {
        match self.current(RunKind::Tr) {
            Some(run) => self.shared.store.pcr_info(run, pid, points),
            None => Ok(Vec::new()),
        }
    }

    /// Débits de l'analyse de débits courante ; extrêmes sur une fenêtre glissante de `window`
    /// (arrondie à la tranche de 100 ms supérieure, au moins une).
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn bitrate_stats(&self, window: Duration) -> Result<BitrateStats, StoreError> {
        match self.current(RunKind::Bitrate) {
            Some(run) => self.shared.store.bitrate_stats(run, window_slices(window)),
            None => Ok(BitrateStats {
                total_packets: 0,
                mux_bps: None,
                pids: Vec::new(),
            }),
        }
    }

    /// Série du graphe des débits courants pour `pids` (vide : tous), ramenée à `points` points
    /// (plafonné à `ma_store::MAX_SERIES_POINTS`, 4 096).
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn bitrate_series(
        &self,
        pids: &[u16],
        points: u32,
    ) -> Result<Vec<SeriesPoint>, StoreError> {
        match self.current(RunKind::Bitrate) {
            Some(run) => self.shared.store.bitrate_series(run, pids, points),
            None => Ok(Vec::new()),
        }
    }
}

impl Drop for TransportAnalysis {
    /// Arrête le travail en cours sans rien écrire : les fils `ma-tr` s'arrêtent au bloc suivant.
    fn drop(&mut self) {
        let ctl = self.ctl.get_mut().unwrap_or_else(PoisonError::into_inner);
        for cur in ctl.current.iter().flatten() {
            cur.stop();
        }
    }
}

/// Tranches de 100 ms de `window`, arrondi supérieur, au moins une.
fn window_slices(window: Duration) -> u32 {
    let n = window.as_nanos().div_ceil(SLICE.as_nanos()).max(1);
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// Fil `ma-tr` : attente annulable de l'index complet, puis passe d'observation.
fn run_job(
    shared: &Arc<Shared>,
    job: &Arc<Job>,
    mut observers: Vec<Box<dyn PacketObserver>>,
    start: u64,
) {
    let _alive = BusyGuard(Arc::clone(&shared.busy));
    match wait_index(shared, job) {
        Ok((index, src)) => {
            // L'erreur (annulation, lecture, base) est rendue aux observateurs par `abort` ; sa
            // cause est gardée par les couloirs.
            let r = observe(
                src.as_ref(),
                start,
                &index,
                &mut observers,
                &IndexOptions {
                    discontinuities: Arc::clone(&shared.discontinuities),
                    ..IndexOptions::default()
                },
                &job.cancel,
                &mut |_| {},
            );
            if let Err(e) = r
                && !matches!(e, IndexError::Cancelled)
            {
                for lane in &job.lanes {
                    lane.fail(Failure::Pass(e.reissue()));
                }
            }
        }
        Err(status) => {
            if status == RunStatus::Failed {
                for lane in &job.lanes {
                    lane.fail(Failure::Unindexed);
                }
            }
            for o in &mut observers {
                o.abort(status);
            }
        }
    }
}

/// Attend un index attaché et complet ; `Err` : annulation ou base supprimée (`Cancelled`),
/// passe d'indexation annulée sans `discard` (`Cancelled` : vue par les barrières des
/// observateurs d'ouverture, ou `TsIndex::pass_cancelled`), passe d'indexation terminée sans
/// index complet pour une autre cause (`Failed` : `TsIndex::pass_ended` sans `complete`, avec ou
/// sans greffon d'ouverture), ou observateurs d'ouverture jamais branchés ni finis (`Failed`, vu
/// par leurs barrières).
///
/// Sans sondage : l'attente dort sur la fin de passe de l'index (`TsIndex::wait_pass_end`) ou sur
/// l'attachement, par tranches de [`WAIT_SLICE`] (annulation consultée entre deux, donc vue en
/// moins de 100 ms).
fn wait_index(shared: &Shared, job: &Job) -> Result<Attached, RunStatus> {
    loop {
        if job.cancel.load(Ordering::SeqCst) || shared.store.is_discarded() {
            return Err(RunStatus::Cancelled);
        }
        match shared.pass.load(Ordering::SeqCst) {
            PASS_FAILED => return Err(RunStatus::Failed),
            PASS_CANCELLED => return Err(RunStatus::Cancelled),
            _ => {}
        }
        let attached = lock(&shared.attached);
        let Some((index, src)) = attached.as_ref() else {
            let _unused = shared
                .attached_cv
                .wait_timeout(attached, WAIT_SLICE)
                .unwrap_or_else(PoisonError::into_inner);
            shared.wakeups.fetch_add(1, Ordering::Relaxed);
            continue;
        };
        let (index, src) = (Arc::clone(index), Arc::clone(src));
        drop(attached);
        // `pass_ended` est posé après `complete` : lu d'abord, il rend `complete` définitif.
        let ended = index.pass_ended();
        if index.progress().complete {
            return Ok((index, src));
        }
        if ended {
            // Annulation vue par l'index (avec ou sans greffon d'ouverture) ou par une
            // barrière (qui marque la passe avant `pass_ended` : relue ici, une annulation lue
            // trop tôt plus haut n'est pas prise pour un échec).
            return Err(
                if index.pass_cancelled() || shared.pass.load(Ordering::SeqCst) == PASS_CANCELLED {
                    RunStatus::Cancelled
                } else {
                    RunStatus::Failed
                },
            );
        }
        let _ = index.wait_pass_end(WAIT_SLICE);
        shared.wakeups.fetch_add(1, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_is_rounded_up_to_whole_slices() {
        assert_eq!(window_slices(Duration::ZERO), 1);
        assert_eq!(window_slices(Duration::from_millis(1)), 1);
        assert_eq!(window_slices(Duration::from_millis(100)), 1);
        assert_eq!(window_slices(Duration::from_millis(101)), 2);
        assert_eq!(window_slices(Duration::from_secs(1)), 10);
        assert_eq!(window_slices(Duration::MAX), u32::MAX);
    }

    /// Observateur qui compte ses `checkpoint` (`fail` : chacun échoue).
    struct Checkpoints {
        seen: Arc<Mutex<Vec<u64>>>,
        fail: bool,
    }

    impl PacketObserver for Checkpoints {
        fn event(&mut self, _: &ScanEvent<'_>, _: Option<i64>) {}

        fn checkpoint(&mut self, _: &TsIndex, done: u64) -> Result<(), StoreError> {
            lock(&self.seen).push(done);
            if self.fail {
                Err(StoreError::Discarded)
            } else {
                Ok(())
            }
        }

        fn publish(&mut self, _: &TsIndex, _: u64) -> Result<(), StoreError> {
            Ok(())
        }

        fn finish(&mut self, _: &TsIndex, _: u64) -> Result<(), StoreError> {
            Ok(())
        }

        fn abort(&mut self, _: RunStatus) {}
    }

    /// La barrière transmet `checkpoint` à l'observateur ouvert, rend son erreur (gardée par le
    /// couloir, l'observateur isolé par l'`abort` qui suit, et le suivant ne lui est plus transmis)
    /// et ne le transmet plus une fois le couloir arrêté.
    #[test]
    fn gate_forwards_checkpoint() {
        let index = TsIndex::for_test(PacketFormat::Ts188, 0);
        let busy = Arc::new(Busy::default());
        for fail in [false, true] {
            let seen = Arc::new(Mutex::new(Vec::new()));
            let lane = Lane::new(RunKind::Tr, 1, &busy);
            let inner = Checkpoints {
                seen: Arc::clone(&seen),
                fail,
            };
            let mut gated = Gated::boxed(Box::new(inner), Arc::clone(&lane), None);
            assert_eq!(gated.checkpoint(&index, 188).is_err(), fail);
            assert_eq!(lane.failure().is_some(), fail);
            if fail {
                // Isolé après son échec (`abort` de la liste des observateurs, comme
                // `Observers::checkpoint`) : le couloir encore ouvert ne le transmet plus.
                gated.abort(RunStatus::Failed);
                assert!(gated.checkpoint(&index, 282).is_ok());
                assert_eq!(*lock(&seen), [188]);
            }
            assert!(lane.stop());
            assert!(gated.checkpoint(&index, 376).is_ok());
            assert_eq!(*lock(&seen), [188]);
        }
    }

    #[test]
    fn busy_waits_for_every_leave() {
        let b = Busy::default();
        assert!(b.wait(Duration::ZERO));
        b.enter();
        b.enter();
        assert!(!b.wait(Duration::from_millis(1)));
        b.leave();
        assert!(!b.wait(Duration::from_millis(1)));
        b.leave();
        assert!(b.wait(Duration::ZERO));
        b.leave(); // jamais négatif
        assert!(b.wait(Duration::ZERO));
    }
}
