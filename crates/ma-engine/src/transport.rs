//! Analyses de transport (TR 101 290, débits) et contrôle de syntaxe : tâches qui les lancent et
//! les suivent, analyse reflétée par chaque réponse, lectures de leurs résultats.
//!
//! - **Tâche d'analyse** (`JobKind::Transport` : TR 101 290 et débits demandés ensemble, une
//!   seule passe ; `JobKind::SyntaxCheck`) : passe de fichier (`file_pass`), à clé
//!   (`"transport"`, `"syntax"`), retenue jusqu'à la fin de l'indexation si elle est demandée
//!   avant (`JobStep::WaitingForIndex`). Elle lance l'analyse (`TransportAnalysis::analyze` avec
//!   les réglages `[tr101290]` du moment, ou `SyntaxAnalysis::check_with`, conformité comprise), publie ses `runs`, puis la
//!   suit par tranches de [`TRACK_SLICE`] : progression (`bytes_done / bytes_total` de sa ligne
//!   `runs`), état gardé dans la session, compteurs du rapport gardés (`Engine::report_counts`)
//!   et `Event::ReportCounts`. Les lectures du suivi passent par la voie « analyses » de la base
//!   (`ReadLane::Analysis`) : jamais derrière une requête de l'écran différée sur la voie
//!   « requêtes ». L'annulation est consultée toutes les [`CANCEL_SLICE`] (et avant chaque relevé
//!   des compteurs) : `TransportAnalysis::cancel` ou `SyntaxAnalysis::cancel` (analyse `Cancelled`
//!   lisible au retour, résultats partiels gardés), puis arrêt des fils attendu au plus
//!   [`STOP_BUDGET`] : la passe libère son créneau une fois ses fils arrêtés (au-delà du budget,
//!   sur une lecture bloquée, elle le libère quand même, fils en cours d'arrêt). Une tâche de
//!   transport attend aussi, avant de lancer, que les fils de la passe qu'elle remplace soient
//!   arrêtés (`TransportAnalysis::wait_idle`) : jamais deux groupes de fils `ma-tr` vivants.
//! - **Fin** : quand les fils de l'analyse sont arrêtés, sa ligne `runs` est relue ; si elle n'est
//!   pas finale, la tâche attend la validation de tout ce qui a été écrit (`Store::flush` : un
//!   écrivain arrêté sur une erreur la fait finir `Failed`, par `convert::store_error`), relit, et
//!   une ligne encore en cours est un invariant rompu (`Internal`) : le suivi ne tourne jamais
//!   sans fin. Ligne finale : `Complete` ⇒ `Done` ; `Cancelled` (fermeture, analyse remplacée) ⇒
//!   `Cancelled` ; `Failed` ⇒ `Failed` (cause de `SyntaxAnalysis::failure`, voir
//!   `convert::check_error`, ou de `TransportAnalysis::failure`, voir `convert::transport_error` ;
//!   `Internal` sans cause connue).
//! - **Analyse reflétée** : la session garde, par genre, la dernière tâche lancée et le `RunId`
//!   rendu par son lancement ([`Reflected`]). Les requêtes lisent la base **par ce `RunId`**
//!   (jamais l'analyse courante de `ma-tr101290`) : `Store::run_info` n'est retenue que si sa
//!   ligne est celle de ce `RunId`. Avant cela (tâche en attente, ligne pas encore validée) :
//!   `AnalysisRef { run: 0 ou le nouveau RunId, state: Running, bytes_done: 0 }` et des listes
//!   vides, jamais les résultats de l'analyse précédente.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ma_core::{Indicator, IndicatorState};
use ma_open::{CheckOptions, Enabled, MediaFile, SyntaxAnalysis};
use ma_store::{MessageFilter, ReadLane, RunInfo, RunStatus, Store, TrStateRow};
use ma_tr101290::{TrConfig, TransportAnalysis};

use crate::api::{
    AnalysisKind, AnalysisRef, ApiError, BitrateSeries, BitrateStats, Event, IndicatorView, JobId,
    JobResult, JobState, JobStep, PcrInfo, RunRef, RunState, SessionState, SummaryRow, TrDashboard,
    TrHistogram, TrIndicatorCode, UnsupportedReason,
};
use crate::convert;
use crate::events::EventHub;
use crate::hooks::TrackHook;
use crate::report;
use crate::sched::{JobCtx, Scheduler};
use crate::session::{Data, Session};
use crate::structure;

/// Tranche du suivi d'une analyse : progression, état gardé, `Event::ReportCounts`.
pub const TRACK_SLICE: Duration = Duration::from_millis(250);
/// Période de consultation de l'annulation pendant le suivi.
pub const CANCEL_SLICE: Duration = Duration::from_millis(50);
/// Attente au plus de l'arrêt des fils d'une analyse annulée, comptée dès l'annulation vue :
/// avec [`CANCEL_SLICE`], la tâche finit `Cancelled` en moins de 500 ms (PERF.JOB.01).
pub const STOP_BUDGET: Duration = Duration::from_millis(400);

/// Genres d'analyse, dans l'ordre de `Engine::analyses`.
pub(crate) const KINDS: [AnalysisKind; 6] = [
    AnalysisKind::Tr101290,
    AnalysisKind::Bitrate,
    AnalysisKind::Syntax,
    AnalysisKind::Manifest,
    AnalysisKind::Timing,
    AnalysisKind::Buffers,
];

/// Rang du genre dans `Data::analyses` ; `None` : une analyse par vidéo, gardée à part (`timing.rs`).
pub(crate) fn slot(kind: AnalysisKind) -> Option<usize> {
    match kind {
        AnalysisKind::Tr101290 => Some(0),
        AnalysisKind::Bitrate => Some(1),
        AnalysisKind::Syntax => Some(2),
        AnalysisKind::Manifest => Some(3),
        AnalysisKind::Timing | AnalysisKind::Buffers => None,
    }
}

/// Dernière analyse lancée d'un genre, gardée dans la session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Reflected {
    /// Tâche qui la lance.
    pub job: JobId,
    /// `RunId` rendu par le lancement ; `None` tant que la tâche ne l'a pas fait.
    pub run: Option<u32>,
    /// État relevé par la tâche à chaque tranche (sans lecture de la base par les requêtes).
    pub state: RunState,
    pub bytes_done: u64,
    pub bytes_total: u64,
}

impl Reflected {
    /// Analyse demandée à la tâche `job`, pas encore commencée.
    pub fn requested(job: JobId, bytes_total: u64) -> Reflected {
        Reflected {
            job,
            run: None,
            state: RunState::Running,
            bytes_done: 0,
            bytes_total,
        }
    }
}

/// Genres disponibles pour ce média : TS ⇒ `Tr101290`, `Bitrate`, `Syntax` ; ES brut, MP4 et fMP4 avec
/// vidéo ⇒ `Syntax` ; `Timing` et `Buffers` avec une vidéo.
pub(crate) fn available(media: &dyn MediaFile) -> Vec<AnalysisKind> {
    let mut kinds = Vec::with_capacity(5);
    if media.transport().is_some() {
        kinds.extend([AnalysisKind::Tr101290, AnalysisKind::Bitrate]);
    }
    if media.syntax_analysis().is_some() {
        kinds.push(AnalysisKind::Syntax);
    }
    if media.timing_analysis().is_some() && !media.videos().is_empty() {
        kinds.push(AnalysisKind::Timing);
    }
    if media.buffers_analysis().is_some() && !media.videos().is_empty() {
        kinds.push(AnalysisKind::Buffers);
    }
    kinds
}

/// Analyse reflétée d'un genre et état de sa tâche, relevés sur le fil appelant (mémoire
/// seulement), puis donnés à la requête.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Snapshot {
    kind: AnalysisKind,
    r: Reflected,
    /// `None` : tâche retirée (session fermée, ou fin lue et retirée au-delà de la borne).
    job_state: Option<JobState>,
    /// Vidéo choisie de la session.
    video: Option<u32>,
}

/// Analyse reflétée du genre `kind` de la session (verrou de la session tenu ; l'ordonnanceur
/// vient après dans l'ordre des verrous).
pub(crate) fn snapshot(sched: &Scheduler, d: &Data, kind: AnalysisKind) -> Option<Snapshot> {
    d.reflected(kind).map(|r| Snapshot {
        kind,
        r,
        job_state: sched.job_state(r.job),
        video: d.video,
    })
}

impl Snapshot {
    /// État d'une analyse pas encore commencée : celui de sa tâche (`Cancelled` si la tâche a été
    /// annulée avant de la lancer, ou retirée).
    fn unstarted(&self) -> RunState {
        match self.job_state {
            Some(JobState::Pending | JobState::Running) => RunState::Running,
            Some(JobState::Failed) => RunState::Failed,
            // Une tâche finie `Done` a commencé son analyse : jamais ici.
            Some(JobState::Done | JobState::Cancelled) | None => RunState::Cancelled,
        }
    }

    /// Analyse telle que la tâche l'a relevée (sans lire la base).
    pub fn memory(&self) -> AnalysisRef {
        let state = match self.r.run {
            Some(_) => self.r.state,
            None => self.unstarted(),
        };
        AnalysisRef {
            kind: self.kind,
            run: self.r.run.unwrap_or(0),
            state,
            bytes_done: self.r.bytes_done,
            bytes_total: self.r.bytes_total,
            job: Some(self.r.job),
        }
    }

    /// Analyse dont la ligne `runs` n'est pas (encore) en base.
    fn not_in_base(&self) -> AnalysisRef {
        let state = match self.r.run {
            Some(_) => RunState::Running,
            None => self.unstarted(),
        };
        AnalysisRef {
            kind: self.kind,
            run: self.r.run.unwrap_or(0),
            state,
            bytes_done: 0,
            bytes_total: self.r.bytes_total,
            job: Some(self.r.job),
        }
    }

    /// Analyse lue en base (voie `lane`) : la ligne `runs` du genre n'est retenue que si c'est
    /// celle du `RunId` gardé. Rend aussi ce `RunId` si elle l'est (les résultats sont alors à
    /// lire).
    fn read(&self, store: &Store, lane: ReadLane) -> Result<(AnalysisRef, Option<u32>), ApiError> {
        let Some(run) = self.r.run else {
            return Ok((self.not_in_base(), None));
        };
        let info = store
            .run_info_on(lane, convert::run_kind(self.kind))
            .map_err(|e| convert::store_error(&e))?;
        Ok(match info {
            Some(info) if info.run == run => (
                AnalysisRef {
                    kind: self.kind,
                    run,
                    state: convert::run_state(info.status),
                    bytes_done: info.bytes_done,
                    bytes_total: info.bytes_total,
                    job: Some(self.r.job),
                },
                Some(run),
            ),
            _ => (self.not_in_base(), None),
        })
    }
}

/// Tableau de bord TR 101 290 de l'analyse reflétée : états (clés périmées filtrées, lignes sans
/// PID gardées) et résumés, des PID `pids` seulement s'il n'est pas vide (lignes sans PID alors
/// exclues, comme `Store::tr_summary`). Base et images des occurrences lues sur la voie `lane`
/// (`Query` pour l'écran, `Analysis` pour l'export d'une vue).
pub(crate) fn dashboard(
    media: &dyn MediaFile,
    snap: Option<Snapshot>,
    pids: &[u16],
    lane: ReadLane,
) -> Result<TrDashboard, ApiError> {
    let Some(snap) = snap else {
        return Ok(TrDashboard {
            analysis: None,
            states: Vec::new(),
            summary: Vec::new(),
            indicators: Vec::new(),
            outdated: false,
        });
    };
    let store = media.store();
    let (analysis, run) = snap.read(store, lane)?;
    let (all, summary) = match run {
        Some(run) => {
            let rows = store
                .tr_states_on(lane, run)
                .map_err(|e| convert::store_error(&e))?;
            let ts = media.ts_structure().map(|(s, _)| s);
            let mut locator = report::Locator::on(media, lane, snap.video);
            let summary = store
                .tr_summary_on(lane, run, pids)
                .map_err(|e| convert::store_error(&e))?
                .iter()
                .map(|r| convert::summary_row(r, &mut |o| locator.occurrence(o)))
                .collect::<Result<_, _>>()?;
            (structure::current_states(rows, ts.as_ref()), summary)
        }
        None => (Vec::new(), Vec::new()),
    };
    let kept: Vec<&TrStateRow> = all
        .iter()
        .filter(|r| pids.is_empty() || r.pid.is_some_and(|p| pids.contains(&p)))
        .collect();
    let indicators = indicator_views(&all, &kept, &summary, analysis.state);
    Ok(TrDashboard {
        analysis: Some(analysis),
        states: kept.into_iter().map(convert::indicator_row).collect(),
        summary,
        indicators,
        outdated: false,
    })
}

/// Les 13 indicateurs sur les PID de la requête réunis (`IndicatorView`) : pire état des lignes
/// gardées `kept` (`Disabled` si l'indicateur l'est dans `all`, même quand le filtre écarte sa
/// ligne sans PID ; sans ligne, donc jamais contrôlé : `None`, sans objet, si l'analyse `run` est
/// `Complete`, sinon `Pending`), occurrences des résumés `summary` réunies (total, plus petit et
/// plus grand numéro de paquet).
pub(crate) fn indicator_views(
    all: &[TrStateRow],
    kept: &[&TrStateRow],
    summary: &[SummaryRow],
    run: RunState,
) -> Vec<IndicatorView> {
    let complete = run == RunState::Complete;
    TrIndicatorCode::ALL
        .into_iter()
        .map(|code| {
            let ind = code.indicator();
            let disabled = all
                .iter()
                .any(|r| r.indicator == ind && r.state == IndicatorState::Disabled);
            let worst = kept
                .iter()
                .filter(|r| r.indicator == ind)
                .map(|r| r.state)
                .reduce(IndicatorState::worst);
            let state = if disabled {
                Some(IndicatorState::Disabled)
            } else {
                worst.or((!complete).then_some(IndicatorState::Pending))
            };
            let rows = summary.iter().filter(|r| r.indicator == code);
            IndicatorView {
                indicator: code,
                priority: code.priority(),
                state: state.map(convert::indicator_state),
                total: rows.clone().map(|r| r.total).sum(),
                first: rows.clone().map(|r| r.first).min_by_key(|o| o.packet),
                last: rows.map(|r| r.last).max_by_key(|o| o.packet),
            }
        })
        .collect()
}

/// Analyse reflétée et sa ligne en base : `(None, None)` sans analyse du genre (règle « pas
/// d'analyse »).
fn reflected(
    store: &Store,
    snap: Option<Snapshot>,
) -> Result<(Option<AnalysisRef>, Option<u32>), ApiError> {
    match snap {
        Some(snap) => snap
            .read(store, ReadLane::Query)
            .map(|(a, run)| (Some(a), run)),
        None => Ok((None, None)),
    }
}

/// Histogramme de `indicator` de l'analyse TR reflétée, sur l'étendue analysée du fichier
/// (`TransportAnalysis::span`) : sur `pid` et `pids` réunis (lus en une seule requête), ou sur
/// tous les PID si les deux sont vides.
pub(crate) fn histogram(
    media: &dyn MediaFile,
    snap: Option<Snapshot>,
    indicator: Indicator,
    pid: Option<u16>,
    pids: &[u16],
    points: u32,
) -> Result<TrHistogram, ApiError> {
    let span = media
        .transport()
        .ok_or_else(|| convert::unsupported(UnsupportedReason::NoTransport))?
        .span();
    let store = media.store();
    let (analysis, run) = reflected(store, snap)?;
    // PID demandés : `pid` et `pids` réunis ; aucun : tous.
    let wanted: BTreeSet<u16> = pid.into_iter().chain(pids.iter().copied()).collect();
    let wanted: Vec<u16> = wanted.into_iter().collect();
    let buckets = match run {
        Some(run) => store
            .tr_histogram_of(run, indicator, &wanted, points)
            .map_err(|e| convert::store_error(&e))?,
        None => Vec::new(),
    };
    Ok(TrHistogram {
        analysis,
        indicator: TrIndicatorCode::of(indicator),
        pid,
        pids: pids.to_vec(),
        offset_from: span.start,
        offset_to: span.end,
        buckets,
    })
}

/// Informations PCR du PID `pid` de l'analyse TR reflétée.
pub(crate) fn pcr(
    store: &Store,
    snap: Option<Snapshot>,
    pid: u16,
    points: u32,
) -> Result<PcrInfo, ApiError> {
    let (analysis, run) = reflected(store, snap)?;
    let rows = match run {
        Some(run) => store
            .pcr_info(run, pid, points)
            .map_err(|e| convert::store_error(&e))?
            .iter()
            .map(convert::pcr_row)
            .collect(),
        None => Vec::new(),
    };
    Ok(PcrInfo {
        analysis,
        pid,
        rows,
    })
}

/// Tranches de 100 ms d'une fenêtre de `window_ms` : arrondi supérieur, au moins une (règle de
/// `ma-tr101290`).
pub(crate) fn window_slices(window_ms: u32) -> u32 {
    window_ms.div_ceil(100).max(1)
}

/// Débits de l'analyse de débits reflétée ; extrêmes sur une fenêtre glissante de `window_ms`.
/// Base lue sur la voie `lane` (`Query` pour l'écran, `Analysis` pour l'export d'une vue).
pub(crate) fn bitrate_stats(
    store: &Store,
    snap: Option<Snapshot>,
    window_ms: u32,
    lane: ReadLane,
) -> Result<BitrateStats, ApiError> {
    let empty = |analysis| BitrateStats {
        analysis,
        total_packets: 0,
        mux_bps: None,
        pids: Vec::new(),
    };
    let Some(snap) = snap else {
        return Ok(empty(None));
    };
    let (analysis, run) = snap.read(store, lane)?;
    let Some(run) = run else {
        return Ok(empty(Some(analysis)));
    };
    let stats = store
        .bitrate_stats_on(lane, run, window_slices(window_ms))
        .map_err(|e| convert::store_error(&e))?;
    Ok(BitrateStats {
        analysis: Some(analysis),
        total_packets: stats.total_packets,
        mux_bps: stats.mux_bps,
        pids: stats.pids.iter().map(convert::pid_rate).collect(),
    })
}

/// Série du graphe des débits de l'analyse reflétée pour `pids` (vide : tous) ; chaque point
/// situé dans les images de la piste `video` si elle est donnée (image qui contient son premier
/// paquet, [`report::Locator::at`]).
pub(crate) fn bitrate_series(
    media: &dyn MediaFile,
    snap: Option<Snapshot>,
    pids: &[u16],
    points: u32,
    video: Option<u32>,
) -> Result<BitrateSeries, ApiError> {
    let store = media.store();
    let (analysis, run) = reflected(store, snap)?;
    let points = match run {
        Some(run) => {
            let rows = store
                .bitrate_series(run, pids, points)
                .map_err(|e| convert::store_error(&e))?;
            let mut locator = report::Locator::new(media, None);
            rows.iter()
                .map(|p| {
                    let (frame, pending) = match video {
                        Some(v) => locator.at(v, p.offset)?,
                        None => (None, false),
                    };
                    Ok(convert::series_point(p, frame, pending))
                })
                .collect::<Result<Vec<_>, ApiError>>()?
        }
        None => Vec::new(),
    };
    Ok(BitrateSeries { analysis, points })
}

/// Ce qu'une tâche d'analyse tient pour suivre son analyse.
pub(crate) struct Tracker {
    pub hub: Arc<EventHub>,
    pub session: Arc<Session>,
    pub store: Arc<Store>,
    /// Crochet de test `TestHooks::tracking_stopped`.
    pub stopped_hook: Option<TrackHook>,
}

impl Tracker {
    /// Analyse `run` du genre `kind` commencée par la tâche `job` (gardée si la tâche est encore
    /// la dernière lancée du genre).
    fn started(&self, job: JobId, kind: AnalysisKind, run: u32) {
        let mut d = self.session.lock();
        if let Some(r) = d.reflected_mut(kind, job) {
            r.run = Some(run);
        }
    }

    /// État relevé de l'analyse `run` (base, ou `state` sans ligne validée).
    fn update(&self, job: JobId, kind: AnalysisKind, run: u32, info: Option<&RunInfo>) {
        let mut d = self.session.lock();
        if let Some(r) = d.reflected_mut(kind, job).filter(|r| r.run == Some(run))
            && let Some(info) = info
        {
            r.state = convert::run_state(info.status);
            r.bytes_done = info.bytes_done;
            r.bytes_total = info.bytes_total;
        }
    }

    /// Analyses de la tâche `job` arrêtées sans fin relevée en base (annulation, erreur du
    /// suivi) : celles encore `Running` passent à `state`. Une analyse reflétée lancée depuis par
    /// une autre tâche (remplacement) n'est pas touchée.
    fn ended(&self, job: JobId, runs: &[RunRef], state: RunState) {
        let mut d = self.session.lock();
        for rr in runs {
            if let Some(r) = d
                .reflected_mut(rr.kind, job)
                .filter(|r| r.run == Some(rr.run))
                && r.state == RunState::Running
            {
                r.state = state;
            }
        }
    }

    /// Compteurs du rapport émis ([`emit_report_counts`]).
    fn report_counts(&self) {
        emit_report_counts(&self.session, &self.store, &self.hub);
    }

    /// Lignes `runs` validées des analyses `runs` (`None` : pas encore validée). Une analyse qui
    /// n'est plus la courante de son genre (remplacée hors de la tâche) arrête le suivi
    /// (`Cancelled`).
    fn infos(&self, runs: &[RunRef]) -> Result<Vec<Option<RunInfo>>, ApiError> {
        runs.iter()
            .map(|rr| {
                let kind = convert::run_kind(rr.kind);
                if self.store.current_run(kind) != Some(rr.run) {
                    return Err(ApiError::Cancelled);
                }
                let info = self
                    .store
                    .run_info_on(ReadLane::Analysis, kind)
                    .map_err(|e| convert::store_error(&e))?;
                Ok(info.filter(|i| i.run == rr.run))
            })
            .collect()
    }

    /// Suit les analyses `runs` de la tâche jusqu'à leur fin : `idle(t)` attend au plus `t`
    /// l'arrêt de leurs fils ; `cancel` les annule. Rend leurs états finaux.
    ///
    /// Sur toute sortie en erreur, les analyses reflétées de la tâche encore `Running` passent à
    /// `Cancelled` (annulation, analyse remplacée hors de la tâche) ou à `Failed` (cause portée
    /// par la fin de la tâche), puis les compteurs du rapport sont relevés comme à une fin
    /// normale : l'état reflété ne reste jamais `Running` après la fin de la tâche.
    fn follow(
        &self,
        ctx: &JobCtx,
        runs: &[RunRef],
        idle: impl FnMut(Duration) -> bool,
        cancel: impl FnOnce(),
    ) -> Result<Vec<RunStatus>, ApiError> {
        let tracked = self.track(ctx, runs, idle, cancel);
        if let Err(e) = &tracked {
            if matches!(e, ApiError::Cancelled) {
                self.ended(ctx.id, runs, RunState::Cancelled);
            } else {
                self.ended(ctx.id, runs, RunState::Failed);
                self.report_counts();
            }
        }
        tracked
    }

    /// Corps de [`Tracker::follow`].
    fn track(
        &self,
        ctx: &JobCtx,
        runs: &[RunRef],
        mut idle: impl FnMut(Duration) -> bool,
        cancel: impl FnOnce(),
    ) -> Result<Vec<RunStatus>, ApiError> {
        let ended = |infos: &[Option<RunInfo>]| {
            infos
                .iter()
                .all(|i| i.as_ref().is_some_and(|i| i.status != RunStatus::Running))
        };
        let mut last: Option<Instant> = None;
        loop {
            if ctx.cancel.is_cancelled() {
                return Err(stop(Instant::now(), &mut idle, cancel));
            }
            let stopped = idle(CANCEL_SLICE);
            let due = last.is_none_or(|t| t.elapsed() >= TRACK_SLICE);
            if !stopped && !due {
                continue;
            }
            if stopped && let Some(hook) = &self.stopped_hook {
                hook();
            }
            let mut infos = self.infos(runs)?;
            if stopped && !ended(&infos) {
                // Fils arrêtés, ligne finale pas encore validée : l'écrivain la valide, ou s'est
                // arrêté sur une erreur (ligne restée `Running` à jamais).
                self.store.flush().map_err(|e| convert::store_error(&e))?;
                infos = self.infos(runs)?;
                if !ended(&infos) {
                    return Err(convert::internal());
                }
            }
            for (rr, info) in runs.iter().zip(&infos) {
                self.update(ctx.id, rr.kind, rr.run, info.as_ref());
            }
            let (bytes_done, bytes_total) = infos
                .first()
                .and_then(Option::as_ref)
                .map_or((0, 0), |i| (i.bytes_done, i.bytes_total));
            ctx.progress(fraction(bytes_done, bytes_total), Some(JobStep::Reading));
            // Annulée pendant les lectures : pas de relevé des compteurs (lecture de plus).
            if !ctx.cancel.is_cancelled() {
                self.report_counts();
            }
            last = Some(Instant::now());
            if stopped {
                return Ok(infos
                    .into_iter()
                    .map(|i| i.map_or(RunStatus::Failed, |i| i.status))
                    .collect());
            }
        }
    }
}

/// Annulée : `cancel`, puis arrêt des fils attendu au plus [`STOP_BUDGET`] depuis `seen`.
fn stop(seen: Instant, idle: &mut impl FnMut(Duration) -> bool, cancel: impl FnOnce()) -> ApiError {
    cancel();
    let deadline = seen + STOP_BUDGET;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if idle(left.min(CANCEL_SLICE)) || left.is_zero() {
            break;
        }
    }
    ApiError::Cancelled
}

#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "fraction d'avancement, de 0 à 1"
)]
pub(crate) fn fraction(done: u64, total: u64) -> f32 {
    if total == 0 {
        0.0
    } else {
        (done as f64 / total as f64) as f32
    }
}

/// Analyses de la base vues par le contrat.
fn run_refs(runs: &[(ma_store::RunKind, u32)]) -> Vec<RunRef> {
    runs.iter()
        .map(|&(kind, run)| RunRef {
            kind: convert::analysis_kind(kind),
            run,
        })
        .collect()
}

/// Travail d'une tâche `Transport` : `kinds` (TR 101 290, débits) en une passe, réglages `cfg`
/// (voir la documentation du module).
pub(crate) fn transport_work(
    tracker: Tracker,
    ta: Arc<TransportAnalysis>,
    kinds: Vec<AnalysisKind>,
    cfg: TrConfig,
) -> impl FnOnce(&JobCtx) -> Result<JobResult, ApiError> + Send + 'static {
    move |ctx| {
        // Les fils de la passe remplacée s'arrêtent d'abord : jamais deux groupes vivants.
        while !ta.wait_idle(CANCEL_SLICE) {
            if ctx.cancel.is_cancelled() {
                return Err(ApiError::Cancelled);
            }
        }
        if ctx.cancel.is_cancelled() {
            return Err(ApiError::Cancelled);
        }
        let wanted: Vec<_> = kinds.iter().map(|k| convert::run_kind(*k)).collect();
        let runs = ta
            .analyze(&wanted, cfg)
            .map_err(|e| convert::analyze_error(&e))?;
        let runs = run_refs(&runs);
        for rr in &runs {
            tracker.started(ctx.id, rr.kind, rr.run);
        }
        ctx.set_runs(runs.clone());
        let statuses = tracker.follow(ctx, &runs, |t| ta.wait_idle(t), || ta.cancel())?;
        if statuses.contains(&RunStatus::Failed) {
            return Err(ta
                .failure()
                .map_or_else(convert::internal, |e| convert::transport_error(&e)));
        }
        if statuses.contains(&RunStatus::Cancelled) {
            return Err(ApiError::Cancelled);
        }
        Ok(JobResult::Unit)
    }
}

/// Travail d'une tâche `SyntaxCheck` (voir la documentation du module) ; `conformance` : sous-familles
/// jugées, `None` : syntaxe seule. La vidéo choisie à son départ passe la première.
pub(crate) fn syntax_work(
    tracker: Tracker,
    sa: Arc<SyntaxAnalysis>,
    conformance: Option<Enabled>,
) -> impl FnOnce(&JobCtx) -> Result<JobResult, ApiError> + Send + 'static {
    move |ctx| {
        if ctx.cancel.is_cancelled() {
            return Err(ApiError::Cancelled);
        }
        let options = CheckOptions {
            conformance,
            first: tracker.session.lock().video,
        };
        let run = sa
            .check_with(options)
            .map_err(|e| convert::store_error(&e))?;
        let runs = vec![RunRef {
            kind: AnalysisKind::Syntax,
            run,
        }];
        tracker.started(ctx.id, AnalysisKind::Syntax, run);
        ctx.set_runs(runs.clone());
        let statuses = tracker.follow(ctx, &runs, |t| sa.wait(t).is_some(), || sa.cancel())?;
        match statuses.first() {
            Some(RunStatus::Complete) => Ok(JobResult::Unit),
            Some(RunStatus::Failed) => Err(sa
                .failure()
                .map_or_else(convert::internal, |e| convert::check_error(&e))),
            _ => Err(ApiError::Cancelled),
        }
    }
}

/// Compteurs du rapport des analyses courantes, émis (`Event::ReportCounts`) sous le verrou de la
/// session (une session fermée n'émet plus rien) ; un échec de lecture n'arrête pas l'appelant
/// (suivi d'une analyse, tâche d'indexation). Leur accesseur, `Engine::report_counts`, les relit
/// en base.
///
/// Lecture (voie `Analysis`) et émission se font sous `Session::report_read` : de deux émetteurs
/// simultanés, le dernier à émettre a lu le dernier, jamais des compteurs plus anciens que ceux
/// déjà émis. Un accesseur lu entre deux tranches peut rendre des compteurs plus récents que
/// l'événement qui arrive ensuite ; la tranche suivante (ou la fin) rétablit l'accord.
pub(crate) fn emit_report_counts(session: &Session, store: &Store, hub: &EventHub) {
    read_then_emit(
        session,
        || {
            let runs = report::current_runs(store);
            store
                .message_counts_on(ReadLane::Analysis, &MessageFilter::default())
                .ok()
                .map(|c| report::counts_view(c, runs))
        },
        |counts| {
            hub.emit(Event::ReportCounts {
                session: session.id,
                counts,
            });
        },
    );
}

/// Lit (`read`, rien si `None`) puis émet (`emit`, sous le verrou de la session, rien si elle
/// est fermée), le tout sous `Session::report_read` : de deux appels simultanés, le dernier à
/// émettre a lu le dernier.
fn read_then_emit<T>(session: &Session, read: impl FnOnce() -> Option<T>, emit: impl FnOnce(T)) {
    let _read = session.report_read();
    let Some(value) = read() else {
        return;
    };
    let d = session.lock();
    if d.state != SessionState::Closed {
        emit(value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::IndicatorStateName;

    fn state_row(indicator: Indicator, pid: Option<u16>, state: IndicatorState) -> TrStateRow {
        TrStateRow {
            indicator,
            pid,
            program: None,
            state,
            checks: 1,
            mean_bps: None,
        }
    }

    fn view(v: &[IndicatorView], code: TrIndicatorCode) -> &IndicatorView {
        v.iter().find(|x| x.indicator == code).expect("indicateur")
    }

    #[test]
    fn indicator_views_take_the_worst_state_and_say_when_nothing_applies() {
        let all = [
            state_row(Indicator::Continuity, Some(0x100), IndicatorState::Correct),
            state_row(Indicator::Continuity, Some(0x101), IndicatorState::Error),
            state_row(Indicator::Continuity, Some(0x102), IndicatorState::Pending),
            state_row(Indicator::Crc, None, IndicatorState::Disabled),
            state_row(Indicator::Pat, Some(0), IndicatorState::Correct),
        ];
        // Filtre sur 0x100 et 0x101 : pire état Error ; CRC désactivé malgré sa ligne écartée ;
        // PAT (ligne écartée) : `Pending` en cours, sans objet une fois finie.
        let kept: Vec<&TrStateRow> = all
            .iter()
            .filter(|r| r.pid.is_some_and(|p| (0x100..0x102).contains(&p)))
            .collect();
        // Analyse en cours, annulée ou en échec (`complete` faux) : jamais contrôlé, donc en
        // attente ; finie : sans objet.
        for (run, pat) in [
            (RunState::Running, Some(IndicatorStateName::Pending)),
            (RunState::Cancelled, Some(IndicatorStateName::Pending)),
            (RunState::Failed, Some(IndicatorStateName::Pending)),
            (RunState::Complete, None),
        ] {
            let v = indicator_views(&all, &kept, &[], run);
            assert_eq!(v.len(), 13);
            assert_eq!(
                view(&v, TrIndicatorCode::Continuity).state,
                Some(IndicatorStateName::Error)
            );
            assert_eq!(
                view(&v, TrIndicatorCode::Crc).state,
                Some(IndicatorStateName::Disabled)
            );
            assert_eq!(view(&v, TrIndicatorCode::Pat).state, pat);
        }
        // Seule la ligne « en cours » : en cours.
        let pending: Vec<&TrStateRow> = all.iter().filter(|r| r.pid == Some(0x102)).collect();
        let v = indicator_views(&all, &pending, &[], RunState::Complete);
        assert_eq!(
            view(&v, TrIndicatorCode::Continuity).state,
            Some(IndicatorStateName::Pending)
        );
    }

    /// Course des compteurs du rapport : un relevé A lit des compteurs, puis un relevé B lit
    /// des compteurs plus récents et voudrait émettre avant A. Sous `report_read`, B attend la
    /// fin de A : le dernier émis est le plus récent. Sans lui, A émettrait après B ses
    /// compteurs périmés. A attend la fin de B au plus 200 ms : jamais en échec à tort (B est
    /// bloqué, A émet à l'échéance) ; une émission hors section est vue sauf si B est retardé de
    /// plus de 200 ms.
    #[test]
    fn report_counts_reader_that_reads_last_emits_last() {
        use std::sync::mpsc;
        use std::sync::{Arc, Mutex};
        let session = Arc::new(Session::new(
            crate::api::SessionId(1),
            std::path::Path::new("/x.ts"),
        ));
        let emitted = Arc::new(Mutex::new(Vec::new()));
        let (a_read, a_has_read) = mpsc::channel::<()>();
        let (b_done, b_emitted) = mpsc::channel::<()>();
        let a = {
            let (session, emitted) = (Arc::clone(&session), Arc::clone(&emitted));
            std::thread::spawn(move || {
                read_then_emit(
                    &session,
                    || {
                        a_read.send(()).expect("A a lu");
                        // B a lu et émis plus récent pendant ce temps (hors section) : sinon,
                        // l'échéance.
                        let _ = b_emitted.recv_timeout(Duration::from_millis(200));
                        Some("ancien")
                    },
                    |v| emitted.lock().expect("émis").push(v),
                );
            })
        };
        a_has_read.recv().expect("A lit");
        let b = {
            let (session, emitted) = (Arc::clone(&session), Arc::clone(&emitted));
            std::thread::spawn(move || {
                read_then_emit(
                    &session,
                    || Some("récent"),
                    |v| emitted.lock().expect("émis").push(v),
                );
                let _ = b_done.send(());
            })
        };
        a.join().expect("A");
        b.join().expect("B");
        assert_eq!(*emitted.lock().expect("émis"), ["ancien", "récent"]);
    }

    #[test]
    fn window_is_rounded_up_to_whole_slices() {
        assert_eq!(window_slices(0), 1);
        assert_eq!(window_slices(1), 1);
        assert_eq!(window_slices(100), 1);
        assert_eq!(window_slices(101), 2);
        assert_eq!(window_slices(1_000), 10);
        assert_eq!(window_slices(u32::MAX), u32::MAX.div_ceil(100));
    }

    fn snap(run: Option<u32>, job_state: Option<JobState>) -> Snapshot {
        Snapshot {
            video: None,
            kind: AnalysisKind::Tr101290,
            r: Reflected {
                run,
                state: RunState::Complete,
                bytes_done: 7,
                ..Reflected::requested(JobId(3), 10)
            },
            job_state,
        }
    }

    #[test]
    fn unstarted_analysis_follows_its_job() {
        let pending = snap(None, Some(JobState::Pending)).memory();
        assert_eq!(
            (pending.run, pending.state, pending.job),
            (0, RunState::Running, Some(JobId(3)))
        );
        assert_eq!(
            snap(None, Some(JobState::Cancelled)).memory().state,
            RunState::Cancelled
        );
        assert_eq!(snap(None, None).memory().state, RunState::Cancelled);
        assert_eq!(
            snap(None, Some(JobState::Failed)).memory().state,
            RunState::Failed
        );
        // Commencée : l'état relevé par la tâche.
        let started = snap(Some(5), Some(JobState::Done)).memory();
        assert_eq!((started.run, started.state), (5, RunState::Complete));
        // Pas encore en base : `Running`, rien de parcouru.
        let fresh = snap(Some(5), Some(JobState::Running)).not_in_base();
        assert_eq!(
            (fresh.run, fresh.state, fresh.bytes_done),
            (5, RunState::Running, 0)
        );
    }
}
