//! Timing d'une vidéo (M8f) : lancement de son analyse, vue de l'onglet, séries, horodatages d'une image. La
//! passe des buffers et ses courbes, que la vue et les séries réunissent aux siennes : `buffers.rs`.
//!
//! - **Lancement** : l'analyse ne lit que l'index. Elle part donc dès l'index complet pour la vidéo choisie,
//!   quel que soit le décodage, média distant compris, sauf si `analysis.launch` = `OnDemand` : elle attend
//!   alors l'ouverture de l'onglet (`timing_view`). Le choix d'une autre vidéo lance la sienne ; celle d'avant
//!   garde ses résultats. Annulée ou en échec, elle ne repart que sur demande (`start_analysis`), ou si une de
//!   ses règles change : seuil, sous-famille, piste audio.
//! - **Une par vidéo** : la session garde, par vidéo, la dernière demandée ([`Launched`]). Tant qu'elle n'a pas
//!   commencé, les réponses n'ont aucun résultat, jamais ceux de la précédente.
//! - **Pendant l'analyse**, les courbes se lisent jusqu'au dernier bloc écrit ; tronçons, chiffres clés,
//!   épisodes et règles viennent à la fin.

use std::cell::Cell;
use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use ma_core::{AxisTime, STAMP_TOLERANCE, Worst};
use ma_io::IoError;
use ma_open::{CheckError, MediaFile, TimingAnalysis, TimingOptions};
use ma_store::{
    CurveId, CurveInfoRow, CurveSegmentRow, CurveSlice, CurveStats, EpisodeRow, ReadLane,
    RuleResultRow, RuleUnjudgedRow, RunStatus, Store, StoreError, TimingInfoRow, curve_points_end,
};
use ma_timing::{CadenceSource, StatsBuilder, TICKS};

use crate::api::{
    AnalysisKind, AnalysisWait, ApiError, AudioChoice, BreakCauseName, BreakView, BuffersRulesView,
    CadenceSourceName, CadenceView, CpbTest, CurveInfo, CurveName, CurveUnit, EpisodeGroup,
    EpisodeView, FrameIndex, JobId, JobKind, JobResult, JobState, JobStep, LaunchPolicy,
    MAX_LISTED_EPISODES, NoSlope, NotReadyReason, PassState, PictureTiming, Priority, RequestField,
    RunRef, RunState, Series, SeriesPoint, SeriesQuery, SeriesStats, SessionState, Severity,
    TimingReason, TimingRulesView, TimingSeries, TimingUnjudged, TimingView, UnsupportedReason,
    Verdict,
};
use crate::buffers;
use crate::convert;
use crate::engine::Core;
use crate::hooks::TrackHook;
use crate::sched::{JobCtx, JobSpec};
use crate::session::{Data, Session};
use crate::settings;
use crate::transport::{Reflected, TRACK_SLICE, Tracker, emit_report_counts, fraction};

/// Courbes d'une demande, au plus.
const MAX_CURVES: usize = 8;
/// Courbes de l'analyse, dans l'ordre de la vue.
const CURVES: [CurveName; 3] = [CurveName::Margin, CurveName::Cadence, CurveName::Av];
/// Largeur d'une tranche lue par [`Store::curve_scan`].
const SLICE: i64 = TICKS / 10;

/// Dernière analyse de timing demandée pour une vidéo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Launched {
    pub r: Reflected,
    /// Piste audio demandée ; `None` : la première du programme.
    pub audio: Option<u32>,
    pub options: TimingOptions,
    /// Le fichier a été réécrit : elle a échoué pour cela.
    pub stale: bool,
}

/// Où en est l'analyse d'une vidéo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Now {
    launched: Option<Launched>,
    state: PassState,
    wait: Option<AnalysisWait>,
}

impl Now {
    /// Analyse commencée : ses résultats sont à lire.
    fn run(&self) -> Option<u32> {
        self.launched.and_then(|l| l.r.run)
    }

    fn done(&self) -> bool {
        self.state == PassState::Done
    }
}

fn percent(r: &Reflected) -> u8 {
    let done = u128::from(r.bytes_done.min(r.bytes_total)) * 100;
    // 100 seulement une fois finie.
    let part = done.checked_div(r.bytes_total.into()).unwrap_or(0);
    u8::try_from(part.min(99)).unwrap_or(99)
}

pub(crate) fn timing_of(media: &dyn MediaFile) -> Result<Arc<TimingAnalysis>, ApiError> {
    media
        .timing_analysis()
        .ok_or_else(|| convert::unsupported(UnsupportedReason::NoVideo))
}

// ------------------------------------------------------------------ lancement

impl Core {
    /// Soumet l'analyse de `video` (verrou de la session tenu) ; elle remplace la précédente.
    ///
    /// # Errors
    /// `SessionClosed`, `NotReady { IndexIncomplete }` (indexation arrêtée), `Unsupported`.
    pub(crate) fn submit_timing(
        &self,
        session: &Arc<Session>,
        d: &mut Data,
        media: &Arc<dyn MediaFile>,
        (video, audio): (u32, Option<u32>),
    ) -> Result<JobId, ApiError> {
        if d.state == SessionState::Closed {
            return Err(ApiError::SessionClosed {
                session: session.id,
            });
        }
        if d.index_cancelled || d.index_failed {
            return Err(ApiError::NotReady {
                reason: NotReadyReason::IndexIncomplete,
            });
        }
        let ta = timing_of(media.as_ref())?;
        let options = settings::timing(&self.settings.get());
        let tracker = Tracker {
            hub: Arc::clone(&self.hub),
            session: Arc::clone(session),
            store: Arc::clone(media.store()),
            stopped_hook: None,
        };
        let spec = JobSpec {
            session: session.id,
            kind: JobKind::Timing,
            priority: Priority::Background,
            file_pass: self.serial_analyses,
            replaces: Some(format!("timing:{video}")),
            waits_for_index: !d.index_done,
        };
        let pass = Pass {
            kind: AnalysisKind::Timing,
            video,
            step: self.timing_step.clone(),
        };
        let failure = Arc::clone(&ta);
        let work = work(
            tracker,
            pass,
            move |cancel| ta.run(video, audio, options, cancel),
            move || failure.failure(video),
        );
        let job = self.sched.submit(spec, work);
        let launched = Launched {
            r: Reflected::requested(job, media.progress().bytes_total),
            audio,
            options,
            stale: false,
        };
        d.timings.insert(video, launched);
        Ok(job)
    }

    /// Lance l'analyse de `video` si rien ne l'a encore demandée.
    fn first_timing(
        &self,
        session: &Arc<Session>,
        d: &mut Data,
        media: &Arc<dyn MediaFile>,
        video: u32,
    ) {
        if !d.timings.contains_key(&video) {
            // Refusée : session fermée, index arrêté, ou format sans analyse ; la vue le dit.
            let _ = self.submit_timing(session, d, media, (video, None));
        }
    }

    /// Lancement automatique pour la vidéo choisie : à l'index complet, puis au choix d'une autre.
    pub(crate) fn auto_timing(
        &self,
        session: &Arc<Session>,
        d: &mut Data,
        media: &Arc<dyn MediaFile>,
    ) {
        let on_demand = self.settings.get().analysis.launch == LaunchPolicy::OnDemand;
        d.timing_auto = Some(if on_demand {
            Err(AnalysisWait::OnDemand)
        } else {
            Ok(())
        });
        if let Some(video) = d.video.filter(|_| !on_demand) {
            self.first_timing(session, d, media, video);
        }
    }

    /// Réglages peut-être changés : refait chaque analyse dont les règles ne sont plus celles du moment.
    pub(crate) fn timing_settings_changed(&self, session: &Arc<Session>) {
        let Some(media) = session.media() else {
            return;
        };
        let mut d = session.lock();
        // Lus sous le verrou : deux changements qui se croisent finissent sur les réglages du dernier.
        let options = settings::timing(&self.settings.get());
        let changed = d.timings.iter().filter(|(_, l)| l.options != options);
        let changed: Vec<_> = changed.map(|(&video, l)| (video, l.audio)).collect();
        for of in changed {
            // Session fermée ou index arrêté entre-temps : rien à refaire.
            let _ = self.submit_timing(session, &mut d, &media, of);
        }
    }

    /// L'onglet est ouvert sur `video` : lance l'analyse qui l'attendait.
    pub(crate) fn timing_opened(
        &self,
        session: &Arc<Session>,
        media: &Arc<dyn MediaFile>,
        video: u32,
    ) {
        let mut d = session.lock();
        self.first_timing(session, &mut d, media, video);
    }

    /// État de l'analyse de `video` (mémoire seulement).
    fn timing_now(&self, session: &Session, video: u32) -> Now {
        let d = session.lock();
        let launched = d.timings.get(&video).copied();
        let off = |wait| Now {
            launched: None,
            state: PassState::Off,
            wait: Some(wait),
        };
        let started = launched.is_some_and(|l| l.r.run.is_some());
        if !started && (d.index_cancelled || d.index_failed) {
            return off(AnalysisWait::IndexIncomplete);
        }
        let Some(l) = launched else {
            return off(AnalysisWait::OnDemand);
        };
        Now {
            launched,
            state: self.pass_state(&l.r),
            wait: None,
        }
    }

    /// État d'une analyse demandée.
    pub(crate) fn pass_state(&self, r: &Reflected) -> PassState {
        let percent = percent(r);
        if r.run.is_some() {
            return match r.state {
                RunState::Running => PassState::Running { percent },
                RunState::Complete => PassState::Done,
                RunState::Cancelled => PassState::Cancelled { percent },
                RunState::Failed => PassState::Failed { percent },
            };
        }
        match self.sched.job_state(r.job) {
            Some(JobState::Pending | JobState::Running) => PassState::Waiting,
            Some(JobState::Failed) => PassState::Failed { percent: 0 },
            Some(JobState::Done | JobState::Cancelled) | None => {
                PassState::Cancelled { percent: 0 }
            }
        }
    }

    /// Lit une réponse sur les analyses du moment ; recommencée si une autre en a remplacé une entre-temps.
    fn timing_read<T>(
        &self,
        session: &Session,
        media: &dyn MediaFile,
        video: u32,
        cancel: &dyn Fn() -> bool,
        read: impl Fn(&Now, &buffers::Now) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        let both = || {
            let buffers = self.buffers_now(session, media, video);
            (self.timing_now(session, video), buffers)
        };
        let key = |now: &(Now, buffers::Now)| {
            let of = |r: &Reflected| (r.job, r.run);
            let timing = now.0.launched.map(|l| of(&l.r));
            (timing, now.1.launched.map(|l| of(&l.r)))
        };
        let mut now = both();
        loop {
            if cancel() {
                return Err(ApiError::Cancelled);
            }
            let value = read(&now.0, &now.1)?;
            let after = both();
            if key(&after) == key(&now) {
                return Ok(value);
            }
            now = after;
        }
    }
}

/// Analyse d'une vidéo que [`work`] suit.
pub(crate) struct Pass {
    /// `Timing` ou `Buffers`.
    pub kind: AnalysisKind,
    pub video: u32,
    pub step: Option<TrackHook>,
}

/// Travail d'une tâche `Timing` ou `Buffers`. `run` rend l'analyse, finie ; elle consulte l'annulation, sur le
/// fil de la tâche, plus souvent que toutes les 500 ms, et chaque consultation sert à relever son avancement.
/// `failure` : cause de son échec.
pub(crate) fn work(
    tracker: Tracker,
    Pass { kind, video, step }: Pass,
    run: impl FnOnce(&dyn Fn() -> bool) -> Result<u32, StoreError> + Send + 'static,
    failure: impl Fn() -> Option<CheckError> + Send + 'static,
) -> impl FnOnce(&JobCtx) -> Result<JobResult, ApiError> + Send + 'static {
    let run_kind = convert::run_kind(kind);
    move |ctx| {
        if ctx.cancel.is_cancelled() {
            return Err(ApiError::Cancelled);
        }
        let store = &tracker.store;
        let update = |f: &dyn Fn(&mut Reflected, &mut bool)| {
            let mut d = tracker.session.lock();
            if let Some((r, stale)) = d.launched_mut(kind, video, ctx.id) {
                f(r, stale);
            }
        };
        let info = |run| {
            let info = store.track_run_info_on(ReadLane::Analysis, run_kind, video);
            info.map(|i| i.filter(|i| i.run == run))
        };
        let last = Cell::new(None::<Instant>);
        let follow = || {
            let Some(run) = store.current_track_run(run_kind, video) else {
                return;
            };
            if last.replace(Some(Instant::now())).is_none() {
                update(&|r, _| r.run = Some(run));
                ctx.set_runs(vec![RunRef { kind, run }]);
            }
            // Sans ligne validée, ou illisible : le relevé suivant.
            if let Ok(Some(i)) = info(run) {
                update(&|r, _| (r.bytes_done, r.bytes_total) = (i.bytes_done, i.bytes_total));
                let done = fraction(i.bytes_done, i.bytes_total);
                ctx.progress(done, Some(JobStep::Reading));
            }
        };
        let cancelled = || {
            if let Some(step) = &step {
                step();
            }
            if ctx.cancel.is_cancelled() {
                return true;
            }
            if last.get().is_none_or(|t| t.elapsed() >= TRACK_SLICE) {
                follow();
            }
            false
        };
        let ended = run(&cancelled).and_then(|run| Ok((run, info(run)?)));
        let (run, end, stale) = match ended {
            Ok((run, Some(i))) => match i.status {
                RunStatus::Complete => (Some(run), Ok(i), false),
                RunStatus::Cancelled => (Some(run), Err(ApiError::Cancelled), false),
                RunStatus::Failed | RunStatus::Running => {
                    let cause = failure();
                    let stale = matches!(
                        cause,
                        Some(CheckError::Io(
                            IoError::Modified | IoError::Truncated { .. }
                        ))
                    );
                    let e = cause.map_or_else(convert::internal, |e| convert::check_error(&e));
                    (Some(run), Err(e), stale)
                }
            },
            // Remplacée.
            Ok((run, None)) => (Some(run), Err(ApiError::Cancelled), false),
            Err(e) => (None, Err(convert::store_error(&e)), false),
        };
        update(&|r, void| {
            r.run = run.or(r.run);
            *void = stale;
            r.state = match &end {
                Ok(i) => {
                    (r.bytes_done, r.bytes_total) = (i.bytes_done, i.bytes_total);
                    RunState::Complete
                }
                Err(ApiError::Cancelled) => RunState::Cancelled,
                Err(_) => RunState::Failed,
            };
        });
        emit_report_counts(&tracker.session, store, &tracker.hub);
        end.map(|_| JobResult::Unit)
    }
}

// ------------------------------------------------------------------ codes

/// Raison d'un code de la base.
pub(crate) fn reason(code: &str) -> TimingReason {
    use TimingReason as T;
    match code {
        "no-arrival" => T::NoArrival,
        "no-timestamps" => T::NoTimestamps,
        "too-few-pictures" => T::TooFewPictures,
        "variable-rate" => T::VariableRate,
        "no-audio" => T::NoAudio,
        "unknown-level" => T::UnknownLevel,
        "unknown-rate" => T::UnknownRate,
        "encrypted" => T::Encrypted,
        "loss" => T::Loss,
        "damaged" => T::Damaged,
        "before-access" => T::BeforeAccess,
        "access-late" => T::AccessLate,
        "before-pcr" => T::BeforePcr,
        "after-last-pcr" => T::AfterLastPcr,
        "pcr-absent" => T::PcrAbsent,
        "clock-break" => T::ClockBreak,
        "too-many-segments" => T::TooManySegments,
        "no-stamp" => T::NoStamp,
        "unknown-duration" => T::UnknownDuration,
        "unknown-byte" => T::UnknownByte,
        "second-field" => T::SecondField,
        "picture-24h" => T::Picture24h,
        "low-delay" => T::LowDelay,
        "trick-mode" => T::TrickMode,
        "backlog" => T::Backlog,
        "no-schedule" => T::NoSchedule,
        "before-buffering" => T::BeforeBuffering,
        "buffering-late" => T::BufferingLate,
        "hrd-delay" => T::HrdDelay,
        "decoding-unit" => T::DecodingUnit,
        "unknown-size" => T::UnknownSize,
        "stream-edge" => T::StreamEdge,
        "sequence-edge" => T::SequenceEdge,
        "unreadable" => T::Unreadable,
        "unknown-refs" => T::UnknownRefs,
        "mixed-delays" => T::MixedDelays,
        "removal-late" => T::RemovalLate,
        "level-limit" => T::LevelLimit,
        "nothing-declared" => T::NothingDeclared,
        "rate-too-high" => T::RateTooHigh,
        "buffer-too-large" => T::BufferTooLarge,
        "unknown-schedule" => T::UnknownSchedule,
        "several-cpbs" => T::SeveralCpbs,
        "no-clock" => T::NoClock,
        "extreme" => T::Extreme,
        "dpb-too-large" => T::DpbTooLarge,
        "no-rate" => T::NoRate,
        "unknown-profile" => T::UnknownProfile,
        "mpeg1" => T::Mpeg1,
        "maybe-still" => T::MaybeStill,
        "no-hrd" => T::NoHrd,
        "no-sei" => T::NoSei,
        "unknown-fill" => T::UnknownFill,
        "start-lost" => T::StartLost,
        "capture-start" => T::CaptureStart,
        "before-pmt" => T::BeforePmt,
        _ => T::Other,
    }
}

/// Toutes les raisons nommées.
#[cfg(test)]
pub(crate) const REASONS: [TimingReason; 56] = {
    use TimingReason as T;
    [
        T::NoArrival,
        T::NoTimestamps,
        T::TooFewPictures,
        T::VariableRate,
        T::NoAudio,
        T::UnknownLevel,
        T::UnknownRate,
        T::Encrypted,
        T::Loss,
        T::Damaged,
        T::BeforeAccess,
        T::AccessLate,
        T::BeforePcr,
        T::AfterLastPcr,
        T::PcrAbsent,
        T::ClockBreak,
        T::TooManySegments,
        T::NoStamp,
        T::UnknownDuration,
        T::UnknownByte,
        T::SecondField,
        T::Picture24h,
        T::LowDelay,
        T::TrickMode,
        T::Backlog,
        T::NoSchedule,
        T::BeforeBuffering,
        T::BufferingLate,
        T::HrdDelay,
        T::DecodingUnit,
        T::UnknownSize,
        T::StreamEdge,
        T::SequenceEdge,
        T::Unreadable,
        T::UnknownRefs,
        T::MixedDelays,
        T::RemovalLate,
        T::LevelLimit,
        T::NothingDeclared,
        T::RateTooHigh,
        T::BufferTooLarge,
        T::UnknownSchedule,
        T::SeveralCpbs,
        T::NoClock,
        T::Extreme,
        T::DpbTooLarge,
        T::NoRate,
        T::UnknownProfile,
        T::Mpeg1,
        T::MaybeStill,
        T::NoHrd,
        T::NoSei,
        T::UnknownFill,
        T::StartLost,
        T::CaptureStart,
        T::BeforePmt,
    ]
};

fn cause(code: &str) -> BreakCauseName {
    use BreakCauseName as B;
    match code {
        "pcr-discontinuity" => B::PcrDiscontinuity,
        "pcr-pid" => B::PcrPid,
        "pcr-anomaly" => B::PcrAnomaly,
        "pts-discontinuity" => B::PtsDiscontinuity,
        "loss" => B::Loss,
        "period" => B::Period,
        "init" => B::Init,
        _ => B::Other,
    }
}

fn source(code: &str) -> CadenceSourceName {
    match code {
        "declared" => CadenceSourceName::Declared,
        "recognised" => CadenceSourceName::Recognised,
        _ => CadenceSourceName::Measured,
    }
}

/// `cpb` : CPB de [`CurveName::Cpb`].
fn curve_id(name: CurveName, cpb: CpbTest) -> CurveId {
    match name {
        CurveName::Margin => CurveId::Margin,
        CurveName::Cadence => CurveId::Cadence,
        CurveName::Av => CurveId::Av,
        CurveName::Tb => CurveId::Tb,
        CurveName::Mb => CurveId::Mb,
        CurveName::Eb => CurveId::Eb,
        CurveName::Cpb => CurveId::Cpb {
            vcl: cpb.vcl,
            index: cpb.index,
        },
        CurveName::Dpb => CurveId::Dpb,
        CurveName::Vbv => CurveId::Vbv,
        CurveName::CpbEstimated => CurveId::CpbEstimated,
    }
}

/// Courbe de l'analyse de timing ; les autres sont de la passe des buffers.
fn drift(name: CurveName) -> bool {
    CURVES.contains(&name)
}

#[expect(clippy::needless_pass_by_value, reason = "passée à `map_err`")]
pub(crate) fn db(e: StoreError) -> ApiError {
    convert::store_error(&e)
}

// ------------------------------------------------------------------ vue

/// Résultats d'une analyse ; vides tant qu'elle n'est pas finie.
#[derive(Default)]
pub(crate) struct Results {
    pub infos: Vec<CurveInfoRow>,
    segments: Vec<CurveSegmentRow>,
    timing: Option<TimingInfoRow>,
    episodes: Vec<EpisodeRow>,
    rules: Vec<RuleResultRow>,
    unjudged: Vec<RuleUnjudgedRow>,
}

impl Results {
    pub(crate) fn read(
        store: &Store,
        lane: ReadLane,
        run: u32,
        video: u32,
    ) -> Result<Results, StoreError> {
        let (rules, unjudged) = store.rule_results_on(lane, run, video)?;
        Ok(Results {
            infos: store.curve_infos_on(lane, run, video)?,
            segments: store.curve_segments_on(lane, run, video)?,
            timing: store.timing_info_on(lane, run, video)?,
            episodes: store.episodes_on(lane, run, video)?,
            rules,
            unjudged,
        })
    }

    /// Cadence de référence de la vidéo.
    fn cadence(&self) -> Option<CadenceView> {
        let info = self.timing.as_ref()?;
        let (num, den, from) = info.cadence.as_ref()?;
        let mut rates = self.segments.iter().filter_map(|s| s.cadence.as_ref());
        Some(CadenceView {
            num: *num,
            den: *den,
            source: source(from),
            ppm: info.ppm,
            varies: rates.any(|r| (r.0, r.1) != (*num, *den)),
        })
    }

    fn curve(&self, id: CurveName) -> CurveInfo {
        let row = curve_id(id, CpbTest::default());
        let info = self.infos.iter().find(|i| i.curve == row);
        let stats = info.map(|i| &i.stats);
        CurveInfo {
            id,
            available: stats.is_some_and(Result::is_ok),
            reason: stats.and_then(|s| s.as_ref().err()).map(|r| reason(r)),
            estimated: false,
            max: None,
            unit: CurveUnit::Ticks,
            cadence: self.cadence().filter(|_| id != CurveName::Margin),
            max_least: None,
            cpb: None,
            faults: None,
            sizes_estimated: None,
            assumptions: None,
        }
    }
}

/// Images non jugées qui n'empêchent pas « conforme » : celles que la règle ne concerne pas, et les bords
/// normaux d'une capture si elle en a jugé d'autres. Le PTS obligatoire ne concerne que la première image de la
/// vidéo et celle qui suit une discontinuité : prise en cours de diffusion, une capture n'a souvent ni l'une ni
/// l'autre.
pub(crate) fn harmless(u: &TimingUnjudged) -> bool {
    let once = u.rule == ma_timing::messages::PTS_MISSING.def.id;
    u.exempt || (u.edge && (u.partial || once))
}

/// Ce que les règles n'ont pas jugé. `lacks` : copie locale incomplète, aucune n'a vu les images qui n'y sont
/// pas, en nombre inconnu.
fn left_of(results: &Results, lacks: bool) -> Vec<TimingUnjudged> {
    let mut unjudged: Vec<_> = results.unjudged.iter().map(unjudged).collect();
    for r in results.rules.iter().filter(|r| lacks && r.judged) {
        let known =
            |u: &TimingUnjudged| u.rule == r.rule && u.why == TimingReason::Loss && !harmless(u);
        if !unjudged.iter().any(known) {
            unjudged.push(TimingUnjudged {
                rule: r.rule.clone(),
                why: TimingReason::Loss,
                partial: true,
                edge: false,
                exempt: false,
                count: 0,
            });
        }
    }
    unjudged
}

/// Verdict de la vue. `done` : l'analyse de timing est finie ; `judged` : la passe des buffers aussi, selon les
/// règles du moment, ou aucune n'en est attendue, et le fichier n'a pas été réécrit.
fn concluded(verdict: Verdict, done: bool, judged: bool) -> Verdict {
    match verdict {
        _ if !done => Verdict::Pending,
        Verdict::Ok if !judged => Verdict::NotApplicable,
        v => v,
    }
}

/// Verdict de l'ensemble des règles des analyses finies (`TimingView::verdict`). Une estimation seule n'a rien
/// jugé : rien n'est déclaré.
fn verdict(
    episodes: &[EpisodeRow],
    rules: &[RuleResultRow],
    unjudged: &[TimingUnjudged],
) -> Verdict {
    let estimated = ma_buffer::messages::ESTIMATED_UNDERFLOW.def.id;
    let worst = |s| episodes.iter().any(|e| convert::severity(e.severity) == s);
    if worst(Severity::Error) {
        Verdict::Error
    } else if worst(Severity::Warning) {
        Verdict::Warning
    } else if rules.iter().any(|r| r.judged && r.rule != estimated) && unjudged.iter().all(harmless)
    {
        Verdict::Ok
    } else {
        Verdict::NotApplicable
    }
}

/// Vue de l'onglet pour `video`.
pub(crate) fn view(
    core: &Core,
    session: &Session,
    media: &dyn MediaFile,
    video: u32,
    cancel: &dyn Fn() -> bool,
) -> Result<TimingView, ApiError> {
    listed(
        core,
        session,
        media,
        (video, ReadLane::Query, false),
        cancel,
    )
    .map(|l| l.0)
}

/// Vue de `video`, lue sur la voie `lane`, et, si `all`, tous ses défauts gardés, dans l'ordre du temps : la vue n'en liste que
/// [`MAX_LISTED_EPISODES`].
pub(crate) fn listed(
    core: &Core,
    session: &Session,
    media: &dyn MediaFile,
    (video, lane, all): (u32, ReadLane, bool),
    cancel: &dyn Fn() -> bool,
) -> Result<(TimingView, Vec<EpisodeRow>), ApiError> {
    let tracks = timing_of(media)?.audio_tracks_on(lane, video).map_err(db)?;
    let store = media.store();
    let next = settings::timing(&core.settings.get());
    let lacks = session.lacks();
    core.timing_read(session, media, video, cancel, |now, passed| {
        let mut results = match now.run().filter(|_| now.done()) {
            Some(run) => Results::read(store, lane, run, video).map_err(db)?,
            None => Results::default(),
        };
        let mut curves: Vec<CurveInfo> = CURVES.map(|id| results.curve(id)).into();
        let mut duration = results.segments.last().map_or(0, |s| s.end.0);
        if let Some(run) = now.run().filter(|_| !now.done()) {
            for c in &mut curves {
                let id = curve_id(c.id, CpbTest::default());
                let end = store.curve_end_on(lane, run, video, id).map_err(db)?;
                c.available = end.is_some();
                duration = duration.max(end.map_or(0, |e| e.0));
            }
        }
        let asked = now.launched.and_then(|l| l.audio);
        let compared = match &results.timing {
            Some(info) => info.audio,
            None => asked.or(tracks.first().copied()),
        };
        let options = now.launched.map_or(next, |l| l.options);
        let sizes = media
            .buffers_analysis()
            .is_some_and(|b| b.sizes_estimated());
        let mut filled = buffers::Filled::read(store, lane, passed, video, sizes)?;
        curves.append(&mut filled.curves);
        // Un flux élémentaire n'a que l'axe des buffers.
        duration = duration.max(filled.end);
        let mut buffers = filled.results;
        if results.segments.is_empty() {
            results.segments = std::mem::take(&mut buffers.segments);
        }
        results.episodes.append(&mut buffers.episodes);
        results.rules.append(&mut buffers.rules);
        results.unjudged.append(&mut buffers.unjudged);
        // Une image qu'un contrôle ne juge pas a un message, mais n'est pas un défaut : `unjudged` la compte.
        let left = ma_buffer::messages::UNJUDGED.def.id;
        results.episodes.retain(|e| e.rule != left);
        let unjudged = left_of(&results, lacks);
        // Règles de la passe des buffers, si elles ne sont plus celles de la vue.
        let families = passed.launched.map(|l| l.families);
        let other = families.filter(|f| *f != options.families);
        let verdict = verdict(&results.episodes, &results.rules, &unjudged);
        let stale =
            now.launched.is_some_and(|l| l.stale) || passed.launched.is_some_and(|l| l.stale);
        // Les règles voulues de la passe ont-elles jugé ? Sans la famille « buffer », elle n'est pas attendue.
        let asked = options.families.buffer;
        let judged = !stale
            && if passed.done() {
                other.is_none()
            } else {
                !asked
            };
        let verdict = concluded(verdict, now.done(), judged);
        let mut every = Vec::new();
        if all {
            every.clone_from(&results.episodes);
            in_time(&mut every);
        }
        let groups = groups(&results.rules, &mut results.episodes);
        let view = TimingView {
            video,
            audio: (tracks.iter())
                .map(|&track| AudioChoice {
                    track,
                    compared: compared == Some(track),
                })
                .collect(),
            duration,
            breaks: results.segments.iter().skip(1).map(break_view).collect(),
            curves,
            episodes: results.episodes.iter().map(episode).collect(),
            episodes_total: results.rules.iter().map(|r| r.episodes).sum(),
            verdict,
            rules: TimingRulesView {
                threshold_ms: options.threshold_ms,
                timing: options.families.timing,
                buffer: options.families.buffer,
            },
            timing: now.state,
            buffers: passed.state,
            timing_wait: now.wait,
            buffers_wait: passed.wait,
            buffers_behind: passed.behind,
            buffers_rules: other.map(|f| BuffersRulesView {
                timing: f.timing,
                buffer: f.buffer,
            }),
            groups: (!groups.is_empty()).then_some(groups),
            unjudged,
            first_access: (results.timing.as_ref())
                .and_then(|i| i.first_access)
                .map(|a| a.0),
            no_access: results.timing.as_ref().is_some_and(|i| i.no_access),
            stale,
        };
        Ok((view, every))
    })
}

fn in_time(episodes: &mut [EpisodeRow]) {
    episodes.sort_by(|a, b| (a.start, a.first_idx, &a.rule).cmp(&(b.start, b.first_idx, &b.rule)));
}

/// Ce qu'il faut pour refaire les valeurs de `video` image par image.
pub(crate) struct Redo {
    /// Piste audio comparée ; `None` : la première du programme.
    pub audio: Option<u32>,
    pub threshold_ms: u32,
    pub buffers: buffers::Resim,
}

/// Analyses de `video` au moment de l'export ; `audio` : piste demandée, à défaut celle de l'analyse.
pub(crate) fn to_redo(
    core: &Core,
    session: &Session,
    media: &dyn MediaFile,
    (video, audio): (u32, Option<u32>),
    cancel: &dyn Fn() -> bool,
) -> Result<Redo, ApiError> {
    let next = settings::timing(&core.settings.get());
    core.timing_read(session, media, video, cancel, |now, passed| {
        Ok(Redo {
            audio: audio.or(now.launched.and_then(|l| l.audio)),
            threshold_ms: now.launched.map_or(next, |l| l.options).threshold_ms,
            buffers: buffers::Resim::read(media, passed, video)?,
        })
    })
}

/// Défauts par règle, et `episodes` réduits à ceux qui se listent, dans l'ordre du temps : au plus
/// [`MAX_LISTED_EPISODES`], partagés entre les règles ; chacune garde les premiers et le pire.
fn groups(rules: &[RuleResultRow], episodes: &mut Vec<EpisodeRow>) -> Vec<EpisodeGroup> {
    let mut by: BTreeMap<String, Vec<EpisodeRow>> = BTreeMap::new();
    for e in episodes.drain(..) {
        by.entry(e.rule.clone()).or_default().push(e);
    }
    // Part de chaque règle ; une règle qui n'a pas besoin de la sienne laisse le reste aux suivantes.
    let mut lists: Vec<_> = by.into_iter().collect();
    lists.sort_by_key(|(_, l)| l.len());
    let (mut left, mut waiting) = (MAX_LISTED_EPISODES, lists.len());
    let mut out = Vec::with_capacity(lists.len());
    for (rule, mut list) in lists {
        let share = left / waiting.max(1);
        let severity = convert::severity(list[0].severity);
        if list.len() > share {
            let how = worst_of(&rule);
            let key = |&i: &usize| (gravity(how, list[i].worst), Reverse(i));
            let worst = (0..list.len()).max_by_key(key);
            let worst = worst.filter(|&w| w >= share && share > 0);
            if let Some(w) = worst {
                list.swap(w, share - 1);
            }
            list.truncate(share);
        }
        (left, waiting) = (left - list.len(), waiting - 1);
        let total = rules
            .iter()
            .find(|r| r.rule == rule)
            .map_or(0, |r| r.episodes);
        out.push(EpisodeGroup {
            id: rule,
            severity,
            episodes: total.max(list.len() as u64),
            listed: u32::try_from(list.len()).unwrap_or(u32::MAX),
        });
        episodes.append(&mut list);
    }
    in_time(episodes);
    out.sort_by_key(|g| (rank(g.severity), Reverse(g.episodes)));
    out
}

/// Ce qui est pire pour la règle `id`.
fn worst_of(id: &str) -> Worst {
    (ma_timing::messages::RULES.iter().copied())
        .chain(ma_buffer::messages::all_rules())
        .find(|r| r.def.id == id)
        .map_or(Worst::First, |r| r.worst)
}

fn gravity(how: Worst, value: i64) -> i128 {
    match how {
        Worst::Lowest => -i128::from(value),
        Worst::Highest => value.into(),
        Worst::Farthest => i128::from(value).abs(),
        Worst::First => 0,
    }
}

fn rank(s: Severity) -> u8 {
    match s {
        Severity::Error => 0,
        Severity::Warning => 1,
        Severity::Info => 2,
    }
}

fn break_view(s: &CurveSegmentRow) -> BreakView {
    BreakView {
        at: s.start.0,
        cause: cause(&s.cause),
        first_idx: s.first_idx,
        cadence: s.cadence.as_ref().map(|(num, den, from)| CadenceView {
            num: *num,
            den: *den,
            source: source(from),
            ppm: None,
            varies: false,
        }),
    }
}

fn unjudged(u: &RuleUnjudgedRow) -> TimingUnjudged {
    let why = reason(&u.why);
    TimingUnjudged {
        rule: u.rule.clone(),
        why,
        partial: u.partial,
        edge: u.edge,
        exempt: matches!(why, TimingReason::LowDelay | TimingReason::TrickMode),
        count: u.count,
    }
}

fn episode(e: &EpisodeRow) -> EpisodeView {
    EpisodeView {
        id: e.rule.clone(),
        severity: convert::severity(e.severity),
        start: e.start.0,
        end: e.end.0,
        worst: e.worst,
        worst_idx: e.worst_idx,
        first_idx: e.first_idx,
        count: e.count,
        message: e.message,
        hint: format!("{}-hint", e.rule),
    }
}

// ------------------------------------------------------------------ séries

/// Demande recevable.
///
/// # Errors
/// `InvalidRequest`.
pub(crate) fn check(q: &SeriesQuery) -> Result<(), ApiError> {
    let field = if !(1..=ma_store::MAX_CURVE_POINTS).contains(&q.points) {
        RequestField::Points
    } else if q.curves.is_empty() || q.curves.len() > MAX_CURVES {
        RequestField::Curves
    } else if q.from >= q.to {
        RequestField::To
    } else {
        return Ok(());
    };
    Err(ApiError::InvalidRequest { field })
}

/// Séries demandées par `q`, recevable ([`check`]). Une autre piste audio que celle de l'analyse la relance.
pub(crate) fn series(
    core: &Core,
    session: &Arc<Session>,
    media: &Arc<dyn MediaFile>,
    q: &SeriesQuery,
    cancel: &dyn Fn() -> bool,
) -> Result<TimingSeries, ApiError> {
    let video = q.video;
    if let Some(audio) = q.audio {
        let tracks = timing_of(media.as_ref())?.audio_tracks(video);
        let tracks = tracks.map_err(db)?;
        if !tracks.contains(&audio) {
            return Err(ApiError::InvalidRequest {
                field: RequestField::Audio,
            });
        }
        let mut d = session.lock();
        let now = d.timings.get(&video);
        if now.is_some_and(|l| l.audio.or(tracks.first().copied()) != Some(audio)) {
            core.submit_timing(session, &mut d, media, (video, Some(audio)))?;
        }
    }
    let store = media.store();
    core.timing_read(session, media.as_ref(), video, cancel, |now, passed| {
        let mut out = TimingSeries {
            from: q.from,
            to: q.to,
            series: Vec::with_capacity(q.curves.len()),
            complete_to: None,
            pictures: None,
        };
        let (own, others): (Vec<_>, Vec<_>) = q.curves.iter().partition(|c| drift(**c));
        if !own.is_empty() {
            drift_series(store, now, (video, q), &own, cancel, &mut out)?;
        }
        if !others.is_empty() {
            buffers::series(media.as_ref(), passed, q, &others, cancel, &mut out)?;
        }
        // Dans l'ordre demandé.
        let at = |s: &Series| q.curves.iter().position(|c| *c == s.curve);
        out.series.sort_by_key(at);
        Ok(out)
    })
}

/// Courbes `curves` de l'analyse de timing.
fn drift_series(
    store: &Store,
    now: &Now,
    (video, q): (u32, &SeriesQuery),
    curves: &[CurveName],
    cancel: &dyn Fn() -> bool,
    out: &mut TimingSeries,
) -> Result<(), ApiError> {
    let curve_id = |c| curve_id(c, CpbTest::default());
    let Some(run) = now.run() else {
        out.series
            .extend(curves.iter().map(|&c| no_points(c, None)));
        out.complete_to = Some(0);
        return Ok(());
    };
    let done = now.done();
    let (segments, infos, end) = if done {
        let segments = store.curve_segments(run, video).map_err(db)?;
        let end = segments.last().map_or(0, |s| s.end.0);
        let infos = store.curve_infos(run, video).map_err(db)?;
        (segments, infos, end)
    } else {
        let ends = curves.iter().filter_map(|&c| {
            let end = store.curve_end(run, video, curve_id(c));
            end.transpose()
        });
        let ends: Vec<_> = ends.collect::<Result<_, _>>().map_err(db)?;
        let end = ends.iter().map(|e| e.0).min().unwrap_or(0);
        out.complete_to = Some(end);
        (Vec::new(), Vec::new(), end)
    };
    let window = (q.from.max(0), q.to.min(end));
    for &curve in curves {
        if cancel() {
            return Err(ApiError::Cancelled);
        }
        if window.0 >= window.1 {
            out.series.push(no_points(curve, None));
            continue;
        }
        let id = curve_id(curve);
        let at = (AxisTime(window.0), AxisTime(window.1));
        let slices = if done {
            store.curve(run, video, id, at.0, at.1, q.points)
        } else {
            store.curve_live(run, video, id, at, q.points)
        };
        let points = points(
            &slices.map_err(db)?,
            &segments,
            window,
            curve_points_end(at, q.points).0,
        );
        let whole = (done && window == (0, end))
            .then(|| infos.iter().find(|i| i.curve == id))
            .flatten()
            .and_then(|i| i.stats.as_ref().ok());
        let scan = || {
            let mut w = WindowStats::new(done.then_some((&segments, curve)));
            let read = store.curve_scan(run, video, id, at, &mut |s| w.push(s));
            read.map(|()| w).map_err(db)
        };
        let stats = match whole {
            // La raison d'une pente absente n'est pas rangée : elle vient des tranches.
            Some(s) if s.slope_ms_per_hour.is_none() => {
                let why = scan()?.no_slope().unwrap_or(NoSlope::Short);
                Some(whole_stats(s, Some(why)))
            }
            Some(s) => Some(whole_stats(s, None)),
            None => scan()?.finish(),
        };
        out.series.push(Series {
            curve,
            points,
            stats,
            cpb: None,
            exact: false,
        });
    }
    Ok(())
}

/// Série sans aucun point.
pub(crate) fn no_points(curve: CurveName, cpb: Option<CpbTest>) -> Series {
    Series {
        curve,
        points: Vec::new(),
        stats: None,
        cpb,
        exact: false,
    }
}

/// Chiffres du fichier entier, rangés par l'analyse.
pub(crate) fn whole_stats(s: &CurveStats, no_slope: Option<NoSlope>) -> SeriesStats {
    SeriesStats {
        min: s.min,
        max: s.max,
        slope_ms_per_hour: s.slope_ms_per_hour,
        no_slope,
        max_step: Some(s.max_step),
        partial: s.partial,
    }
}

/// Points montrés : tranches non vides, et un point nul là où la courbe s'interrompt, un au plus entre deux
/// voisins. `end` : fin du dernier point.
pub(crate) fn points(
    slices: &[CurveSlice],
    segments: &[CurveSegmentRow],
    (from, to): (i64, i64),
    end: i64,
) -> Vec<SeriesPoint> {
    let null = |t| SeriesPoint {
        t,
        min: None,
        max: None,
        idx: None,
        broken: false,
    };
    // Rupture à l'intérieur du point, même hors de la fenêtre : il en déborde à ses bords.
    let broken = |start: i64, end: i64| {
        let next = segments.partition_point(|s| s.start.0 <= start).max(1);
        segments.get(next).is_some_and(|s| s.start.0 < end)
    };
    let mut out: Vec<SeriesPoint> = Vec::with_capacity(slices.len());
    let breaks = segments.iter().skip(1).map(|s| s.start.0);
    let mut breaks = breaks.filter(|b| (from..to).contains(b)).peekable();
    // Début des tranches vides qui suivent le dernier point.
    let mut hole = None;
    for (i, s) in slices.iter().enumerate() {
        if s.is_empty() {
            hole = hole.or(Some(s.t));
            continue;
        }
        let mut cut = hole.take().filter(|h| s.t.saturating_sub(*h) > TICKS);
        while let Some(b) = breaks.next_if(|b| *b <= s.t) {
            cut = Some(cut.map_or(b, |c| c.min(b)));
        }
        if let Some(t) = cut.filter(|_| !out.is_empty()) {
            out.push(null(t));
        }
        out.push(SeriesPoint {
            t: s.t,
            min: Some(s.min),
            max: Some(s.max),
            idx: Some(s.first_idx),
            broken: broken(s.t, slices.get(i + 1).map_or(end, |next| next.t)),
        });
    }
    // Rupture à l'intérieur du dernier point.
    if let Some(b) = breaks.next().filter(|_| !out.is_empty()) {
        out.push(null(b));
    }
    out
}

/// Chiffres clés d'une partie de l'axe, tranche par tranche : ceux des tranches jugées, sinon ceux des
/// tranches montrées, sans pente ni marche.
pub(crate) struct WindowStats<'a> {
    /// `None` : tronçons pas encore connus, donc pas de pente.
    segments: Option<(&'a [CurveSegmentRow], CurveName)>,
    /// Tronçon en cours.
    at: Option<usize>,
    judged: Option<(i64, i64)>,
    shown: Option<(i64, i64)>,
    /// Une tranche ne se juge pas.
    left: bool,
    step: i64,
    slope: StatsBuilder,
    /// Comme `slope`, cadences mesurées comprises : dit si elles seules empêchent la pente.
    any: StatsBuilder,
}

impl<'a> WindowStats<'a> {
    pub(crate) fn new(segments: Option<(&'a Vec<CurveSegmentRow>, CurveName)>) -> WindowStats<'a> {
        WindowStats {
            segments: segments.map(|(s, c)| (&s[..], c)),
            at: None,
            judged: None,
            shown: None,
            left: false,
            step: 0,
            slope: StatsBuilder::new(),
            any: StatsBuilder::new(),
        }
    }

    pub(crate) fn push(&mut self, s: &CurveSlice) {
        let wider = |r: Option<(i64, i64)>| {
            Some(r.map_or((s.min, s.max), |r| (r.0.min(s.min), r.1.max(s.max))))
        };
        self.shown = wider(self.shown);
        if !s.judged {
            self.left = true;
            return;
        }
        self.judged = wider(self.judged);
        if s.step.unsigned_abs() > self.step.unsigned_abs() {
            self.step = s.step;
        }
        let Some((segments, curve)) = self.segments else {
            return;
        };
        let after = segments.partition_point(|x| x.start.0 <= s.t);
        let next = segments.get(after).map_or(i64::MAX, |x| x.start.0);
        // À cheval sur une rupture : ses extrêmes ne sont pas ceux d'un seul tronçon.
        if next < s.t.saturating_add(SLICE) {
            return;
        }
        let at = after.saturating_sub(1);
        if self.at != Some(at) {
            self.at = Some(at);
            let rate = segments.get(at).and_then(|x| x.cadence.as_ref());
            let measured = rate.is_some_and(|r| source(&r.2) == CadenceSourceName::Measured);
            self.slope
                .set_cadence(if curve == CurveName::Cadence && measured {
                    CadenceSource::Measured
                } else {
                    CadenceSource::Declared
                });
        }
        let middle = s.min.midpoint(s.max);
        let segment = u32::try_from(at).unwrap_or(u32::MAX);
        self.slope.push(segment, AxisTime(s.t), middle);
        self.any.push(segment, AxisTime(s.t), middle);
    }

    /// Pourquoi il n'y a pas de pente ; `None` : il y en a une.
    fn no_slope(&self) -> Option<NoSlope> {
        let has = |b: &StatsBuilder| {
            (b.clone().finish())
                .and_then(|s| s.slope_ms_per_hour)
                .is_some()
        };
        if self.segments.is_none() {
            Some(NoSlope::Unfinished)
        } else if self.judged.is_none() {
            Some(NoSlope::Unjudged)
        } else if has(&self.slope) {
            None
        } else if has(&self.any) {
            Some(NoSlope::Measured)
        } else {
            Some(NoSlope::Short)
        }
    }

    pub(crate) fn finish(self) -> Option<SeriesStats> {
        let shown = self.shown?;
        let (min, max) = self.judged.unwrap_or(shown);
        let no_slope = self.no_slope();
        Some(SeriesStats {
            min,
            max,
            slope_ms_per_hour: self.slope.finish().and_then(|s| s.slope_ms_per_hour),
            no_slope,
            max_step: self.judged.map(|_| self.step),
            partial: self.left,
        })
    }
}

// ------------------------------------------------------------------ image

/// Instant sur l'axe de l'image `idx` : celui de l'analyse, si elle est finie ; `None` pour une image perdue, qui
/// n'en a pas de lu. L'analyse ne laisse pas l'axe reculer avec les DTS : après un tel défaut, l'instant n'est pas sûr
/// dans ce tronçon.
fn axis_time(
    core: &Core,
    session: &Session,
    media: &dyn MediaFile,
    (video, idx): (u32, u32),
    cancel: &dyn Fn() -> bool,
) -> Result<Option<i64>, ApiError> {
    let (ta, store) = (timing_of(media)?, media.store());
    core.timing_read(session, media, video, cancel, |now, _| {
        // Règles coupées : rien ne dit si les DTS avancent.
        let checked = now.launched.is_some_and(|l| l.options.families.timing);
        let Some(run) = now.run().filter(|_| now.done() && checked) else {
            return Ok(None);
        };
        let segments = store.curve_segments(run, video).map_err(db)?;
        let at = segments.partition_point(|s| s.first_idx <= idx);
        let Some(segment) = at.checked_sub(1).and_then(|i| segments.get(i)) else {
            return Ok(None);
        };
        let back = store.episodes(run, video).map_err(db)?;
        let mut back = back
            .iter()
            .filter(|e| e.rule == ma_timing::messages::DTS_NOT_INCREASING.def.id);
        if back.any(|e| (segment.first_idx..=idx).contains(&e.first_idx)) {
            return Ok(None);
        }
        let info = store.timing_info(run, video).map_err(db)?;
        let cadence = info.and_then(|i| i.cadence).map(|(num, den, _)| (num, den));
        let from = ta.axis_offset(video, (segment.first_idx, idx), cadence, cancel);
        let from = from.map_err(|e| convert::check_error(&e))?;
        let at = from.map(|from| segment.start.0.saturating_add(from));
        Ok(at.filter(|at| (segment.start.0..=segment.end.0).contains(at)))
    })
}

/// Horodatages de l'image `decode_idx`, lus dans l'index ; `eb_delay` : aussi son temps dans EB, qui relit
/// quelques secondes du média.
pub(crate) fn picture(
    core: &Core,
    session: &Session,
    media: &dyn MediaFile,
    (video, decode_idx): (u32, u32),
    eb_delay: bool,
    cancel: &dyn Fn() -> bool,
) -> Result<PictureTiming, ApiError> {
    let times = timing_of(media)?.picture_times(video, decode_idx, cancel);
    let p = times
        .map_err(|e| match e {
            _ if cancel() => ApiError::Cancelled,
            CheckError::Unindexed => ApiError::NotReady {
                reason: {
                    let d = session.lock();
                    if d.index_cancelled || d.index_failed {
                        NotReadyReason::IndexIncomplete
                    } else {
                        NotReadyReason::NotCommitted
                    }
                },
            },
            e => convert::check_error(&e),
        })?
        .ok_or(ApiError::UnknownFrame {
            video,
            frame: FrameIndex::Decode { decode_idx },
        })?;
    let missing = || {
        p.margin.is_none().then_some(if p.dts.is_none() {
            TimingReason::NoTimestamps
        } else {
            TimingReason::NoArrival
        })
    };
    let at = if p.dts.is_some() {
        axis_time(core, session, media, (video, decode_idx), cancel)?
    } else {
        None
    };
    let eb_delay = match at.filter(|_| eb_delay) {
        Some(at) => core.timing_read(session, media, video, cancel, |_, passed| {
            buffers::eb_delay(media, passed, (video, decode_idx), at, cancel)
        })?,
        None => None,
    };
    // Aucun octet n'entre dans EB avant d'arriver.
    let since = p.dts.zip(p.arrival_first).map(|(dts, first)| dts - first);
    let eb_delay = eb_delay.map(|d: i64| since.filter(|s| *s > 0).map_or(d, |s| d.min(s)));
    Ok(PictureTiming {
        video,
        decode_idx,
        arrival_first: p.arrival_first,
        arrival_last: p.arrival_last,
        dts: p.dts,
        pts: p.pts,
        dts_derived: p.dts_derived,
        margin: p.margin,
        margin_reason: p.why.map(|w| reason(w.code())).or_else(missing),
        late: p.why.is_none() && p.margin.is_some_and(|m| m < -i64::from(STAMP_TOLERANCE)),
        pes: p.pes,
        size: p.size,
        at,
        eb_delay,
    })
}

#[cfg(test)]
mod tests {
    use ma_timing::{BreakCause, NotApplicable, UnjudgedWhy as W};

    use super::*;

    /// Chaque code rangé en base a son nom au contrat.
    #[test]
    fn every_code_has_a_name() {
        use BreakCause as B;
        use CadenceSourceName::{Declared, Measured, Recognised};
        use NotApplicable as N;
        let na = [
            N::NoArrival,
            N::NoTimestamps,
            N::TooFewPictures,
            N::VariableRate,
            N::NoAudio,
            N::UnknownLevel,
            N::UnknownRate,
            N::Encrypted,
        ];
        let whys = W::ALL.iter().map(|w| w.code());
        let others = ma_buffer::messages::OTHERS.iter().map(|r| r.code());
        let codes = na.map(N::code).into_iter().chain(whys).chain(others);
        for code in codes.chain(["no-hrd", "no-sei"]) {
            assert_ne!(reason(code), TimingReason::Other, "{code}");
        }
        for w in W::ALL {
            let of = unjudged(&RuleUnjudgedRow {
                rule: String::new(),
                why: w.code().to_owned(),
                edge: w.is_edge(),
                partial: true,
                count: 1,
            });
            assert_eq!(of.exempt, w.is_exempt(), "{w:?}");
        }
        for b in [
            B::PcrDiscontinuity,
            B::PcrPid,
            B::PcrAnomaly,
            B::PtsDiscontinuity,
            B::Loss,
            B::Period,
            B::Init,
        ] {
            assert_ne!(cause(b.code()), BreakCauseName::Other, "{b:?}");
        }
        let sources = [
            CadenceSource::Declared,
            CadenceSource::Recognised { ppm: 0 },
            CadenceSource::Measured,
        ];
        let names = sources.map(|s| source(s.code()));
        assert_eq!(names, [Declared, Recognised, Measured]);
    }

    /// Vert : quelque chose est jugé, et rien ne manque que des bords ou des règles sans objet.
    #[test]
    fn green_needs_a_judgement() {
        let rule = |judged| RuleResultRow {
            rule: "tim-margin-low".into(),
            judged,
            episodes: 0,
        };
        let left = |why: W, partial| {
            unjudged(&RuleUnjudgedRow {
                rule: "tim-margin-low".into(),
                why: why.code().into(),
                edge: why.is_edge(),
                partial,
                count: 3,
            })
        };
        // Une seule image concernée, au bord de la capture.
        let first = |why| TimingUnjudged {
            rule: "tim-pts-missing".into(),
            ..left(why, false)
        };
        let edge = left(W::AfterLastPcr, true);
        let cases = [
            (true, vec![], Verdict::Ok),
            (true, vec![edge.clone()], Verdict::Ok),
            (true, vec![left(W::LowDelay, false)], Verdict::Ok),
            (
                true,
                vec![edge, left(W::Loss, true)],
                Verdict::NotApplicable,
            ),
            // La règle n'a vu que des bords.
            (
                true,
                vec![left(W::BeforePcr, false)],
                Verdict::NotApplicable,
            ),
            (
                false,
                vec![left(W::BeforePcr, false)],
                Verdict::NotApplicable,
            ),
            (
                false,
                vec![left(W::LowDelay, false)],
                Verdict::NotApplicable,
            ),
            (false, vec![], Verdict::NotApplicable),
            (true, vec![first(W::BeforeAccess)], Verdict::Ok),
            (true, vec![first(W::Loss)], Verdict::NotApplicable),
            (
                true,
                vec![left(W::AccessLate, true)],
                Verdict::NotApplicable,
            ),
            (true, vec![first(W::AccessLate)], Verdict::NotApplicable),
            (false, vec![first(W::BeforeAccess)], Verdict::NotApplicable),
        ];
        for (judged, left, want) in cases {
            assert_eq!(
                verdict(&[], &[rule(judged)], &left),
                want,
                "{judged} {left:?}"
            );
        }
    }

    fn row(rule: &str, severity: ma_core::Severity, at: i64, worst: i64) -> EpisodeRow {
        EpisodeRow {
            seq: 0,
            rule: rule.into(),
            severity,
            segment: 0,
            first_idx: 0,
            last_idx: 0,
            start: AxisTime(at),
            end: AxisTime(at),
            worst,
            worst_idx: 0,
            count: 1,
            message: None,
        }
    }

    fn result(rule: &str, episodes: u64) -> RuleResultRow {
        RuleResultRow {
            rule: rule.into(),
            judged: true,
            episodes,
        }
    }

    /// Une information n'accuse pas ; une estimation, seule, ne rend rien vert.
    #[test]
    fn led_ignores_info() {
        let estimated = "buf-estimated-underflow";
        let info = [row(estimated, ma_core::Severity::Info, 0, 1)];
        let dpb = result("buf-dpb-overflow", 0);
        let both = [result(estimated, 1), dpb];
        assert_eq!(verdict(&info, &both, &[]), Verdict::Ok);
        assert_eq!(verdict(&info, &both[..1], &[]), Verdict::NotApplicable);
        assert_eq!(verdict(&[], &both[..1], &[]), Verdict::NotApplicable);
    }

    #[test]
    fn green_needs_both_analyses() {
        assert_eq!(concluded(Verdict::Ok, true, true), Verdict::Ok);
        assert_eq!(concluded(Verdict::Ok, true, false), Verdict::NotApplicable);
        assert_eq!(concluded(Verdict::Error, true, false), Verdict::Error);
        assert_eq!(concluded(Verdict::Ok, false, true), Verdict::Pending);
    }

    /// Des milliers de défauts : la liste reste bornée, garde ceux des règles rares et le pire de chacune ; les
    /// groupes les comptent tous.
    #[test]
    fn listed_episodes_are_bounded() {
        use ma_core::Severity::{Error, Warning};
        let mut list = Vec::new();
        for i in 0..1_000 {
            let high = if i == 990 { 5_000 } else { i };
            list.push(row("buf-mb-overflow", Error, i, high));
            list.push(row("buf-tb-overflow", Error, i, i));
            let low = if i == 995 { -7 } else { 30 };
            list.push(row("tim-margin-low", Warning, i, low));
        }
        list.push(row("buf-delay", Error, 999, 1));
        let rules = [
            result("buf-mb-overflow", 40_000),
            result("buf-tb-overflow", 1_000),
            result("tim-margin-low", 1_000),
            result("buf-delay", 1),
        ];
        let all = groups(&rules, &mut list);
        assert!(list.len() <= MAX_LISTED_EPISODES && list.len() > MAX_LISTED_EPISODES - 10);
        assert!(list.is_sorted_by_key(|e| e.start));
        let has = |rule: &str, worst| list.iter().any(|e| e.rule == rule && e.worst == worst);
        assert!(has("buf-mb-overflow", 5_000) && has("buf-delay", 1));
        assert!(has("tim-margin-low", -7));
        let of = |g: &EpisodeGroup| (g.id.clone(), g.episodes);
        assert_eq!(of(&all[0]), ("buf-mb-overflow".to_owned(), 40_000));
        assert_eq!(all[3].id, "tim-margin-low");
        let listed: u32 = all.iter().map(|g| g.listed).sum();
        assert_eq!(listed as usize, list.len());
    }

    fn segment(segment: u32, start: i64, from: &str) -> CurveSegmentRow {
        CurveSegmentRow {
            segment,
            start: AxisTime(start),
            end: AxisTime(start),
            cause: "loss".into(),
            first_idx: 0,
            cadence: Some((25, 1, from.into())),
        }
    }

    fn slice(k: i64, value: Option<i64>) -> CurveSlice {
        CurveSlice {
            t: k * SLICE,
            min: value.unwrap_or(i64::MAX),
            max: value.unwrap_or(i64::MIN),
            first_idx: 0,
            judged: true,
            step: 0,
        }
    }

    #[test]
    fn holes_and_breaks_cut_the_curve_once() {
        const NONE: [i64; 0] = [];
        let holes = |list: Vec<CurveSlice>, segments: &[CurveSegmentRow]| {
            let all = points(&list, segments, (0, 100 * SLICE), 100 * SLICE);
            assert!(all.is_sorted_by_key(|p| p.t));
            let nulls = all.iter().filter(|p| p.min.is_none());
            nulls.map(|p| p.t).collect::<Vec<_>>()
        };
        let with = |empty: std::ops::Range<i64>| {
            let of = |k| slice(k, (!empty.contains(&k)).then_some(k));
            (0..40).map(of).collect::<Vec<_>>()
        };
        assert_eq!(holes(with(10..20), &[]), NONE, "une seconde juste");
        assert_eq!(holes(with(10..21), &[]), [10 * SLICE]);
        assert_eq!(holes(with(0..15), &[]), NONE, "avant le premier point");
        assert_eq!(holes(with(25..40), &[]), NONE, "après le dernier");
        // Cent ruptures entre deux points : un seul point nul.
        let cuts: Vec<_> = (0..100)
            .map(|i| segment(i, 12 * SLICE + i64::from(i), "declared"))
            .collect();
        assert_eq!(holes(with(10..21), &cuts), [10 * SLICE]);
        assert_eq!(holes(with(0..0), &cuts), [12 * SLICE + 1]);
        assert_eq!(holes(with(12..40), &cuts), [12 * SLICE + 1]);
    }

    /// La pente d'une partie ignore les marches entre tronçons et les cadences mesurées.
    #[test]
    fn window_slope_follows_the_segments() {
        let run = |curve, from: &str, judged: bool| {
            let segments = vec![segment(0, 0, from), segment(1, 200 * SLICE + 5, from)];
            let mut w = WindowStats::new(Some((&segments, curve)));
            for k in 0..400 {
                let jump = if k > 200 { 1_000_000 } else { 0 };
                let mut s = slice(k, Some(k * 27 + jump));
                s.judged = judged;
                w.push(&s);
            }
            w.finish().expect("chiffres")
        };
        // 1 µs par 100 ms : 36 ms par heure.
        let s = run(CurveName::Margin, "measured", true);
        let slope = s.slope_ms_per_hour.expect("pente");
        assert!((slope - 36.0).abs() < 1e-6, "{slope}");
        assert_eq!((s.min, s.partial, s.max_step), (0, false, Some(0)));
        let s = run(CurveName::Cadence, "measured", true);
        assert_eq!(
            (s.slope_ms_per_hour, s.no_slope),
            (None, Some(NoSlope::Measured))
        );
        assert!(
            run(CurveName::Cadence, "declared", true)
                .slope_ms_per_hour
                .is_some()
        );
        let s = run(CurveName::Margin, "declared", false);
        assert_eq!(
            (s.no_slope, s.max_step, s.partial),
            (Some(NoSlope::Unjudged), None, true)
        );
        assert_eq!(s.min, 0);
        assert_eq!(WindowStats::new(None).finish(), None);
        // Des images non jugées dont les valeurs restent entre les extrêmes des autres.
        let mut w = WindowStats::new(None);
        for k in 0..10 {
            let mut s = slice(k, Some(k));
            s.judged = k != 5;
            w.push(&s);
        }
        let s = w.finish().expect("chiffres");
        assert_eq!((s.min, s.max, s.partial), (0, 9, true));
        assert_eq!(s.no_slope, Some(NoSlope::Unfinished));
    }
}
