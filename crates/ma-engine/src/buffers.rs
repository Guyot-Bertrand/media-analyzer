//! Passe des buffers d'une vidéo (M8f) : lancement, et ce qu'elle ajoute aux réponses de `timing.rs`.
//!
//! - **Lancement** : elle relit la vidéo ; elle est donc une passe de fichier, qui attend son tour derrière
//!   celles déjà demandées. Elle part, pour la vidéo choisie seulement, à la première ouverture de l'onglet
//!   (`TimingViewRequest::opened`), ou, si le réglage le dit, après l'indexation, quel que soit le décodage ;
//!   `analysis.launch` = `OnDemand` la fait alors attendre l'onglet. Un MP4 ou un fMP4 distant n'est jamais relu
//!   sans demande (`start_analysis`).
//! - **Une par vidéo** : finie, arrêtée ou en échec, elle ne repart que sur demande. Choisir une autre vidéo
//!   arrête la sienne, dont la courbe reste ; elle repart quand l'onglet revient sur cette vidéo.
//! - **Règles** : un changement de sous-famille ne la refait pas, car elle relirait le fichier sans demande : la
//!   vue dit que ses règles ne sont plus celles des réglages, et n'est pas verte.
//! - **Ordre** : jamais avant l'analyse du transport. Tant que celle-ci attend le mode de décodage, la passe
//!   attend aussi (`AnalysisWait::DecodeMode`) ; une demande n'attend pas.

use std::cmp::Reverse;
use std::sync::Arc;

use ma_core::{AxisTime, Codec};
use ma_open::{BmffMedia, Families, FineCurves, MAX_FINE, MediaFile};
use ma_store::{CurveId, CurveInfoRow, CurveSegmentRow, ReadLane, Store, curve_points_end};

use crate::api::{
    AnalysisKind, AnalysisWait, ApiError, Assumptions, BuffersLaunch, CpbTest, CurveInfo,
    CurveName, CurveUnit, JobId, JobKind, JobState, LaunchPolicy, NotReadyReason, PassState,
    PictureMark, Priority, RunState, Series, SeriesPoint, SeriesQuery, SeriesStats, SessionState,
    TimingSeries, UnsupportedReason,
};
use crate::convert;
use crate::engine::Core;
use crate::sched::JobSpec;
use crate::session::{Data, Session};
use crate::settings;
use crate::timing::{Pass, Results, WindowStats, db, no_points, points, reason, work};
use crate::transport::{Reflected, Tracker};

/// Secondes de courbe relues au plus pour [`eb_delay`] : le séjour le plus long qu'un T-STD admet, hors images
/// fixes.
const EB_WINDOWS: usize = 11;

/// Dernière passe demandée pour une vidéo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Launched {
    pub r: Reflected,
    pub families: Families,
    /// Le fichier a été réécrit : elle a échoué pour cela.
    pub stale: bool,
    /// Arrêtée par le choix d'une autre vidéo, pas par l'utilisateur.
    switched: bool,
    /// Arrêtée par l'utilisateur.
    stopped: bool,
}

impl Launched {
    /// À refaire quand sa vidéo est choisie de nouveau. Finie juste avant l'arrêt qu'un changement de vidéo lui
    /// destinait, son résultat reste bon.
    fn again(&self) -> bool {
        self.switched && self.r.state != RunState::Complete
    }
}

/// Où en est la passe d'une vidéo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Now {
    pub launched: Option<Launched>,
    pub state: PassState,
    pub wait: Option<AnalysisWait>,
    /// Tâche dont elle attend la fin.
    pub behind: Option<JobKind>,
}

impl Now {
    fn run(&self) -> Option<u32> {
        self.launched.and_then(|l| l.r.run)
    }

    pub fn done(&self) -> bool {
        self.state == PassState::Done
    }

    /// Elle ne calcule plus : tout ce qu'elle a fait est écrit.
    fn over(&self) -> bool {
        !matches!(self.state, PassState::Waiting | PassState::Running { .. })
    }
}

fn downloaded(media: &dyn MediaFile) -> bool {
    media.bmff().is_some_and(BmffMedia::downloaded)
}

// ------------------------------------------------------------------ lancement

impl Core {
    /// Soumet la passe de `video` (verrou de la session tenu) ; elle remplace la précédente.
    ///
    /// # Errors
    /// `SessionClosed`, `NotReady { IndexIncomplete }` (indexation arrêtée), `Unsupported`.
    pub(crate) fn submit_buffers(
        &self,
        session: &Arc<Session>,
        d: &mut Data,
        media: &Arc<dyn MediaFile>,
        video: u32,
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
        let ba = media
            .buffers_analysis()
            .ok_or_else(|| convert::unsupported(UnsupportedReason::NoVideo))?;
        let families = settings::timing(&self.settings.get()).families;
        let tracker = Tracker {
            hub: Arc::clone(&self.hub),
            session: Arc::clone(session),
            store: Arc::clone(media.store()),
            stopped_hook: None,
        };
        let spec = JobSpec {
            session: session.id,
            kind: JobKind::Buffers,
            priority: Priority::Background,
            file_pass: true,
            replaces: Some("buffers".to_owned()),
            waits_for_index: !d.index_done,
        };
        let pass = Pass {
            kind: AnalysisKind::Buffers,
            video,
            step: self.buffers_step.clone(),
        };
        let failure = Arc::clone(&ba);
        let work = work(
            tracker,
            pass,
            move |cancel| ba.run(video, families, cancel, &|_| {}),
            move || failure.failure(video),
        );
        let job = self.sched.submit(spec, work);
        let launched = Launched {
            r: Reflected::requested(job, media.progress().bytes_total),
            families,
            stale: false,
            switched: false,
            stopped: false,
        };
        d.buffers.insert(video, launched);
        Ok(job)
    }

    /// La passe part-elle seule après l'indexation ? `Err` : ce qu'elle attend.
    pub(crate) fn buffers_start(&self, media: &dyn MediaFile) -> Result<(), AnalysisWait> {
        let settings = self.settings.get();
        let on_open = settings.timing.unwrap_or_default().buffers == BuffersLaunch::OnOpen;
        if downloaded(media) {
            Err(AnalysisWait::RemoteMedia)
        } else if on_open || settings.analysis.launch == LaunchPolicy::OnDemand {
            Err(AnalysisWait::OnDemand)
        } else {
            Ok(())
        }
    }

    /// La même décision, une fois que l'ordre des analyses la permet ; `None` : pas encore.
    pub(crate) fn buffers_decision(
        &self,
        d: &Data,
        start: Result<(), AnalysisWait>,
    ) -> Option<Result<(), AnalysisWait>> {
        let early = start.is_ok() && self.transport_undecided(d);
        (d.index_done && !early).then_some(start)
    }

    /// Lance la passe de la vidéo choisie si le réglage, ou l'onglet ouvert entre-temps, le demande, une fois
    /// l'indexation finie et le sort de l'analyse du transport décidé.
    pub(crate) fn auto_buffers(&self, session: &Arc<Session>) {
        let Some(media) = session.media() else {
            return;
        };
        let start = self.buffers_start(media.as_ref());
        let mut d = session.lock();
        let opened = d.video.is_some() && d.buffers_opened == d.video;
        let wanted = start.is_ok() || opened && start != Err(AnalysisWait::RemoteMedia);
        if let Some(video) = d
            .video
            .filter(|_| d.index_done && wanted && !self.transport_undecided(&d))
        {
            self.first_buffers(session, &mut d, &media, video);
        }
    }

    /// L'onglet est ouvert sur `video` : lance la passe qui l'attendait.
    pub(crate) fn buffers_opened(
        &self,
        session: &Arc<Session>,
        media: &Arc<dyn MediaFile>,
        video: u32,
    ) {
        if downloaded(media.as_ref()) {
            return;
        }
        let mut d = session.lock();
        if d.video != Some(video) {
            return;
        }
        if d.index_done && !self.transport_undecided(&d) {
            self.first_buffers(session, &mut d, media, video);
        } else {
            // Elle passera après les analyses que la fin de l'indexation, puis le mode de décodage, lancent.
            d.buffers_opened = Some(video);
        }
    }

    /// Lance la passe de `video`, sauf si elle a déjà eu lieu ou si l'utilisateur l'a arrêtée.
    fn first_buffers(
        &self,
        session: &Arc<Session>,
        d: &mut Data,
        media: &Arc<dyn MediaFile>,
        video: u32,
    ) {
        if d.buffers.get(&video).is_none_or(Launched::again) {
            // Refusée : session fermée, index arrêté, ou format sans analyse ; la vue le dit.
            let _ = self.submit_buffers(session, d, media, video);
        }
    }

    fn unfinished(&self, l: &Launched) -> bool {
        matches!(
            self.sched.job_state(l.r.job),
            Some(JobState::Pending | JobState::Running)
        )
    }

    /// L'utilisateur arrête la tâche `job` : si c'est une passe des buffers, elle ne repartira pas seule.
    pub(crate) fn buffers_stopped(d: &mut Data, job: JobId) {
        for l in d.buffers.values_mut().filter(|l| l.r.job == job) {
            (l.stopped, l.switched) = (true, false);
        }
    }

    /// `video` est choisie : la passe d'une autre s'arrête.
    pub(crate) fn leave_buffers(&self, d: &mut Data, video: u32) {
        d.buffers_opened = d.buffers_opened.filter(|v| *v == video);
        for (_, l) in d.buffers.iter_mut().filter(|(v, _)| **v != video) {
            // Son travail est fini dès que son état l'est, un peu avant sa tâche.
            if self.unfinished(l) && l.r.state == RunState::Running && !l.stopped {
                l.switched = true;
                // Finie entre-temps : rien à arrêter.
                let _ = self.sched.cancel(l.r.job);
            }
        }
    }

    /// L'analyse du transport attend le mode de décodage pour savoir si elle part : la passe attend avec elle, pour
    /// ne pas lui passer devant.
    fn transport_undecided(&self, d: &Data) -> bool {
        d.auto.is_none() && self.settings.get().analysis.launch != LaunchPolicy::OnDemand
    }

    /// État de la passe de `video` (mémoire seulement).
    pub(crate) fn buffers_now(&self, session: &Session, media: &dyn MediaFile, video: u32) -> Now {
        let start = self.buffers_start(media);
        let d = session.lock();
        let launched = d.buffers.get(&video).copied();
        let of = |state, wait, behind| Now {
            launched: None,
            state,
            wait,
            behind,
        };
        let started = launched.is_some_and(|l| l.r.run.is_some());
        if !started && (d.index_cancelled || d.index_failed) {
            return of(PassState::Off, Some(AnalysisWait::IndexIncomplete), None);
        }
        let Some(l) = launched else {
            let opened = d.buffers_opened == Some(video);
            return match start {
                Err(AnalysisWait::RemoteMedia) => {
                    of(PassState::Off, Some(AnalysisWait::RemoteMedia), None)
                }
                Err(wait) if !opened => of(PassState::Off, Some(wait), None),
                // Elle partira à la fin de l'indexation, ou une fois le mode de décodage connu.
                _ if d.video == Some(video) => {
                    let behind = (!d.index_done).then_some(JobKind::Index);
                    let mode = d.index_done && self.transport_undecided(&d);
                    of(
                        PassState::Waiting,
                        mode.then_some(AnalysisWait::DecodeMode),
                        behind,
                    )
                }
                _ => of(PassState::Off, Some(AnalysisWait::OnDemand), None),
            };
        };
        let state = self.pass_state(&l.r);
        let behind = (state == PassState::Waiting)
            .then(|| self.sched.waits_behind(l.r.job))
            .flatten();
        Now {
            launched,
            state,
            wait: None,
            behind,
        }
    }
}

// ------------------------------------------------------------------ vue

fn name(id: CurveId) -> Option<(CurveName, Option<CpbTest>)> {
    Some(match id {
        CurveId::Margin | CurveId::Cadence | CurveId::Av => return None,
        CurveId::Tb => (CurveName::Tb, None),
        CurveId::Mb => (CurveName::Mb, None),
        CurveId::Eb => (CurveName::Eb, None),
        CurveId::Cpb { vcl, index } => (CurveName::Cpb, Some(CpbTest { vcl, index })),
        CurveId::CpbEstimated => (CurveName::CpbEstimated, None),
        CurveId::Dpb => (CurveName::Dpb, None),
        CurveId::Vbv => (CurveName::Vbv, None),
    })
}

/// Rang d'une courbe dans la vue ; les CPB, du plus grave au plus sain : défauts, puis remplissage.
fn rank(i: &CurveInfoRow) -> (u8, Reverse<u64>, Reverse<i128>, bool, u8) {
    let at = match i.curve {
        CurveId::Margin | CurveId::Cadence | CurveId::Av => 0,
        CurveId::Tb => 1,
        CurveId::Mb => 2,
        CurveId::Eb => 3,
        CurveId::Cpb { .. } => 4,
        CurveId::CpbEstimated => 5,
        CurveId::Dpb => 6,
        CurveId::Vbv => 7,
    };
    let CurveId::Cpb { vcl, index } = i.curve else {
        return (at, Reverse(0), Reverse(0), false, 0);
    };
    let most = i.stats.as_ref().map_or(0, |s| i128::from(s.max));
    let size = i.limit.map_or(1, |l| i128::from(l.most.max(1)));
    (
        at,
        Reverse(i.faults),
        Reverse(most * 1_000_000 / size),
        vcl,
        index,
    )
}

/// `sizes_estimated` : voir [`ma_open::BuffersAnalysis::sizes_estimated`].
fn info(i: &CurveInfoRow, done: bool, sizes_estimated: bool) -> Option<CurveInfo> {
    let (id, cpb) = name(i.curve)?;
    let limit = i.limit;
    Some(CurveInfo {
        id,
        available: i.stats.is_ok(),
        reason: i.stats.as_ref().err().filter(|_| done).map(|r| reason(r)),
        estimated: id == CurveName::CpbEstimated,
        max: limit.map(|l| l.most),
        unit: if id == CurveName::Dpb {
            CurveUnit::Pictures
        } else {
            CurveUnit::Bytes
        },
        cadence: None,
        max_least: limit.filter(|l| l.least < l.most).map(|l| l.least),
        cpb,
        faults: cpb.filter(|_| done && i.stats.is_ok()).map(|_| i.faults),
        sizes_estimated: (sizes_estimated && i.stats.is_ok() && cpb.is_some_and(|c| !c.vcl))
            .then_some(true),
        assumptions: limit.and_then(|l| l.assumed).map(|a| Assumptions {
            rate: a.rate,
            size: a.size,
            declared: a.declared,
            start_delay: a.start_delay,
            varies: a.varies,
        }),
    })
}

/// Ce que la passe ajoute à la vue.
#[derive(Default)]
pub(crate) struct Filled {
    pub curves: Vec<CurveInfo>,
    /// Règles et défauts seulement une fois finie.
    pub results: Results,
    /// Longueur de l'axe parcouru.
    pub end: i64,
}

impl Filled {
    /// `sizes_estimated` : voir [`ma_open::BuffersAnalysis::sizes_estimated`].
    pub fn read(
        store: &Store,
        lane: ReadLane,
        now: &Now,
        video: u32,
        sizes_estimated: bool,
    ) -> Result<Filled, ApiError> {
        let Some(run) = now.run() else {
            return Ok(Filled::default());
        };
        let results = if now.done() {
            Results::read(store, lane, run, video).map_err(db)?
        } else {
            Results::default()
        };
        let (rows, end) = tables((store, lane), now, run, video)?;
        Ok(Filled {
            curves: rows
                .iter()
                .filter_map(|i| info(i, now.done(), sizes_estimated))
                .collect(),
            results,
            end,
        })
    }
}

/// Courbes de la passe, dans l'ordre de la vue, et fin de la partie faite. Pendant qu'elle tourne : celles qui
/// ont déjà des points, sans chiffres.
fn tables(
    (store, lane): (&Store, ReadLane),
    now: &Now,
    run: u32,
    video: u32,
) -> Result<(Vec<CurveInfoRow>, i64), ApiError> {
    if now.over() {
        let mut rows = store.curve_infos_on(lane, run, video).map_err(db)?;
        // Arrêtée, elle ne sait pas encore pourquoi une courbe manque.
        rows.retain(|i| now.done() || i.stats.is_ok());
        rows.sort_by_key(rank);
        let segments = store.curve_segments_on(lane, run, video).map_err(db)?;
        return Ok((rows, segments.last().map_or(0, |s| s.end.0)));
    }
    let mut ends = Vec::new();
    let mut rows = Vec::new();
    for curve in store.curve_ids_on(lane, run, video).map_err(db)? {
        ends.extend(store.curve_end_on(lane, run, video, curve).map_err(db)?);
        rows.push(CurveInfoRow {
            curve,
            stats: Ok(ma_store::CurveStats {
                min: 0,
                max: 0,
                slope_ms_per_hour: None,
                max_step: 0,
                partial: false,
            }),
            limit: None,
            faults: 0,
        });
    }
    rows.sort_by_key(rank);
    Ok((rows, ends.iter().map(|e| e.0).min().unwrap_or(0)))
}

/// Courbes que l'export refait image par image.
pub(crate) struct Resim {
    /// Dans l'ordre des colonnes ; celles qui n'ont aucun point restent vides.
    pub curves: Vec<CurveId>,
    /// Passe finie ou arrêtée ; `None` : aucune, ou elle calcule encore.
    pub run: Option<u32>,
    /// Fin de la partie faite.
    pub end: i64,
    /// La passe est finie : la refaire doit réussir.
    pub done: bool,
}

/// Rang d'une colonne : le chemin des octets, puis les autres modèles.
fn column(id: CurveId) -> (u8, bool, u8) {
    match id {
        CurveId::Margin | CurveId::Cadence | CurveId::Av | CurveId::Tb => (0, false, 0),
        CurveId::Mb => (1, false, 0),
        CurveId::Eb => (2, false, 0),
        CurveId::Cpb { vcl, index } => (3, vcl, index),
        CurveId::Vbv => (4, false, 0),
        CurveId::Dpb => (5, false, 0),
        CurveId::CpbEstimated => (6, false, 0),
    }
}

impl Resim {
    pub fn read(media: &dyn MediaFile, now: &Now, video: u32) -> Result<Resim, ApiError> {
        let run = now.run().filter(|_| now.over());
        let (rows, end) = match run {
            Some(run) => tables((media.store(), ReadLane::Analysis), now, run, video)?,
            None => (Vec::new(), 0),
        };
        // Un CPB sans courbe n'est celui d'aucun HRD : le flux n'en déclare pas.
        let real = |i: &&CurveInfoRow| i.stats.is_ok() || !matches!(i.curve, CurveId::Cpb { .. });
        let mut curves: Vec<_> = rows.iter().filter(real).map(|i| i.curve).collect();
        if curves.is_empty() {
            // Rien n'est encore su du flux : les buffers que son format et son codec ont toujours.
            let mpeg2 = media
                .videos()
                .iter()
                .any(|v| v.id == video && v.codec == Codec::Mpeg2);
            if media.ts_structure().is_some() {
                curves.extend([CurveId::Tb, CurveId::Mb, CurveId::Eb]);
            }
            curves.push(if mpeg2 { CurveId::Vbv } else { CurveId::Dpb });
        }
        curves.sort_by_key(|&id| column(id));
        Ok(Resim {
            curves,
            run: run.filter(|_| rows.iter().any(|i| i.stats.is_ok())),
            end,
            done: now.done(),
        })
    }
}

// ------------------------------------------------------------------ séries

/// Ajoute à `out` les courbes `curves` de la passe. Une fenêtre d'une seconde au plus a ses points exacts, sauf
/// pendant la passe.
pub(crate) fn series(
    media: &dyn MediaFile,
    now: &Now,
    q: &SeriesQuery,
    curves: &[CurveName],
    cancel: &dyn Fn() -> bool,
    out: &mut TimingSeries,
) -> Result<(), ApiError> {
    let (store, video) = (media.store(), q.video);
    let Some(run) = now.run() else {
        out.series
            .extend(curves.iter().map(|&c| no_points(c, None)));
        out.complete_to = Some(0);
        return Ok(());
    };
    let (rows, end) = tables((store, ReadLane::Query), now, run, video)?;
    if !now.done() {
        out.complete_to = Some(out.complete_to.map_or(end, |t| t.min(end)));
    }
    let segments = if now.over() {
        store.curve_segments(run, video).map_err(db)?
    } else {
        Vec::new()
    };
    let window = (q.from.max(0), q.to.min(end));
    let row = |curve| {
        let own = rows.iter().filter(|i| i.stats.is_ok());
        let mut own = own.filter_map(|i| name(i.curve).map(|n| (i.curve, n)));
        own.find(|(_, n)| {
            n.0 == curve && (curve != CurveName::Cpb || q.cpb.is_none() || n.1 == q.cpb)
        })
    };
    let found: Vec<_> = curves.iter().map(|&c| (c, row(c))).collect();
    let short = window.0 < window.1 && window.1 - window.0 <= MAX_FINE;
    let any = found.iter().any(|f| f.1.is_some());
    let fine = if short && any && now.over() {
        exact_window(media, (run, video), window, cancel)?
    } else {
        None
    };
    for (curve, row) in found {
        if cancel() {
            return Err(ApiError::Cancelled);
        }
        let Some((id, (_, cpb))) = row.filter(|_| window.0 < window.1) else {
            out.series
                .push(no_points(curve, q.cpb.filter(|_| curve == CurveName::Cpb)));
            continue;
        };
        let at = (AxisTime(window.0), AxisTime(window.1));
        // Une courbe que la relecture n'a pas pu refaire garde les tranches de la passe.
        let redone = fine.as_ref().filter(|f| !f.unsure.contains(&id));
        let (points, exact) = if let Some(f) = redone {
            let list = f.curves.iter().find(|c| c.0 == id);
            let list = list.map_or(&[][..], |c| &c.1);
            exact_points(list, f, &segments, window, q.points)
        } else {
            let slices = if now.over() {
                store.curve(run, video, id, at.0, at.1, q.points)
            } else {
                store.curve_live(run, video, id, at, q.points)
            };
            let last = curve_points_end(at, q.points).0;
            (points(&slices.map_err(db)?, &segments, window, last), false)
        };
        let mut w = WindowStats::new(None);
        let read = store.curve_scan(run, video, id, at, &mut |s| w.push(s));
        read.map_err(db)?;
        let partial = rows.iter().find(|i| i.curve == id);
        let partial = partial
            .and_then(|i| i.stats.as_ref().ok())
            .is_some_and(|s| s.partial);
        out.series.push(Series {
            curve,
            points,
            // Un buffer n'a pas de pente.
            stats: w.finish().map(|s| SeriesStats {
                no_slope: None,
                slope_ms_per_hour: None,
                partial: s.partial || partial,
                ..s
            }),
            cpb,
            exact,
        });
    }
    if let Some(f) = fine {
        let inside = f
            .pictures
            .iter()
            .filter(|p| (window.0..window.1).contains(&p.t));
        let mark = |p: &ma_open::PictureMark| PictureMark {
            t: p.t,
            decode_idx: p.decode_idx,
            kind: convert::picture(p.kind),
        };
        out.pictures = Some(inside.map(mark).collect());
    }
    Ok(())
}

/// Points exacts autour de `window`, aussi loin de chaque côté que la borne le permet ; `None` : le média ne se
/// relit plus, ou la passe a été remplacée entre-temps.
fn exact_window(
    media: &dyn MediaFile,
    of: (u32, u32),
    window: (i64, i64),
    cancel: &dyn Fn() -> bool,
) -> Result<Option<FineCurves>, ApiError> {
    let side = (MAX_FINE - (window.1 - window.0)) / 2;
    let from = (window.0 - side).max(0);
    fine(media, of, (from, window.1 + side), cancel)
}

fn fine(
    media: &dyn MediaFile,
    (run, video): (u32, u32),
    (from, to): (i64, i64),
    cancel: &dyn Fn() -> bool,
) -> Result<Option<FineCurves>, ApiError> {
    let Some(ba) = media.buffers_analysis() else {
        return Ok(None);
    };
    match ba.fine(run, video, AxisTime(from), AxisTime(to), cancel) {
        Ok(f) => Ok(Some(f)),
        Err(_) if cancel() => Err(ApiError::Cancelled),
        // Relecture impossible (fichier réécrit, secteur illisible) : les tranches de la base restent.
        Err(_) => Ok(None),
    }
}

/// Points de `list` dans la fenêtre, un de plus de chaque côté ; vrai : tous y sont, sinon réduits à `max`
/// points par leurs extrêmes.
fn exact_points(
    list: &[(i64, u64)],
    fine: &FineCurves,
    segments: &[CurveSegmentRow],
    (from, to): (i64, i64),
    max: u32,
) -> (Vec<SeriesPoint>, bool) {
    let start = list.partition_point(|p| p.0 < from).saturating_sub(1);
    let end = list.partition_point(|p| p.0 < to).saturating_add(1);
    let list = &list[start..end.min(list.len())];
    // Image qu'on décode à cet instant, sinon la suivante.
    let idx = |t: i64| {
        let next = fine.pictures.partition_point(|p| p.t < t);
        let p = fine.pictures.get(next).or(fine.pictures.last());
        p.map(|p| p.decode_idx)
    };
    let max = usize::try_from(max).unwrap_or(usize::MAX).max(1);
    let exact = list.len() <= max;
    let size = list.len().div_ceil(max).max(1);
    let segment = |t: i64| segments.partition_point(|s| s.start.0 <= t).max(1);
    let mut out: Vec<SeriesPoint> = Vec::with_capacity(list.len().min(max));
    let mut before = None::<usize>;
    for part in list.chunks(size) {
        let value = |v: u64| i64::try_from(v).unwrap_or(i64::MAX);
        let (t, end) = (part[0].0, part[part.len() - 1].0);
        // Le modèle repart à une rupture : rien ne relie ses deux côtés.
        if before.is_some_and(|b| b != segment(t)) {
            let at = segments.get(segment(t) - 1).map_or(t, |s| s.start.0);
            out.push(SeriesPoint {
                t: at,
                min: None,
                max: None,
                idx: None,
                broken: false,
            });
        }
        before = Some(segment(end));
        out.push(SeriesPoint {
            t,
            min: part.iter().map(|p| value(p.1)).min(),
            max: part.iter().map(|p| value(p.1)).max(),
            idx: idx(t),
            broken: segment(t) != segment(end),
        });
    }
    (out, exact)
}

// ------------------------------------------------------------------ image

/// Temps que l'image `idx`, décodée vers `at`, passe dans EB : de l'entrée de son premier octet, le plus vieux
/// du buffer, à son retrait. La courbe se remonte jusqu'à ce que tout ce qui s'y trouvait juste avant le retrait
/// soit entré. `None` : passe pas finie, pas d'EB, retrait introuvable, ou séjour plus long que ce qui se relit.
pub(crate) fn eb_delay(
    media: &dyn MediaFile,
    now: &Now,
    (video, idx): (u32, u32),
    at: i64,
    cancel: &dyn Fn() -> bool,
) -> Result<Option<i64>, ApiError> {
    let Some(run) = now.run().filter(|_| now.done()) else {
        return Ok(None);
    };
    let store = media.store();
    let rows = store.curve_infos(run, video).map_err(db)?;
    if !rows
        .iter()
        .any(|i| i.curve == CurveId::Eb && i.stats.is_ok())
    {
        return Ok(None);
    }
    let segments = store.curve_segments(run, video).map_err(db)?;
    let begun = segments.partition_point(|s| s.start.0 <= at).checked_sub(1);
    let begun = begun.map_or(0, |i| segments[i].start.0);
    let mut end = at.saturating_add(1);
    let mut walk = None::<Walk>;
    for _ in 0..EB_WINDOWS {
        let from = end.saturating_sub(MAX_FINE).max(begun);
        if from > end {
            return Ok(None);
        }
        let Some(f) = fine(media, (run, video), (from, end), cancel)? else {
            return Ok(None);
        };
        let list = f.curves.iter().find(|c| c.0 == CurveId::Eb);
        let list = list.map_or(&[][..], |c| &c.1);
        let (w, list) = match &mut walk {
            Some(w) => (w, list),
            none => {
                let Some(mark) = f.pictures.iter().find(|p| p.decode_idx == idx) else {
                    return Ok(None);
                };
                let Some(step) = list
                    .windows(2)
                    .rposition(|w| w[0].0 == mark.t && w[1].0 == mark.t && w[1].1 < w[0].1)
                else {
                    return Ok(None);
                };
                (none.insert(Walk::new(list[step])), &list[..step])
            }
        };
        for p in list.iter().rev() {
            if let Some(entry) = w.back(*p) {
                return Ok(Some(w.removal - entry));
            }
        }
        if from <= begun {
            return Ok(None);
        }
        end = from - 1;
    }
    Ok(None)
}

/// Remontée d'une courbe depuis un retrait.
#[derive(Debug)]
struct Walk {
    removal: i64,
    /// Octets dont l'entrée n'est pas encore trouvée.
    need: u64,
    after: (i64, u64),
    /// Dernière montée vue : sa durée, ses octets.
    pace: Option<(i64, u64)>,
}

impl Walk {
    /// `before` : point juste avant le retrait.
    fn new(before: (i64, u64)) -> Walk {
        Walk {
            removal: before.0,
            need: before.1,
            after: before,
            pace: None,
        }
    }

    /// Point d'avant ; rend l'instant où est entré le plus vieux octet, s'il est entre les deux.
    fn back(&mut self, p: (i64, u64)) -> Option<i64> {
        let next = std::mem::replace(&mut self.after, p);
        // Une baisse est un retrait.
        let came = next.1.saturating_sub(p.1);
        if came == 0 || came < self.need {
            self.need -= came;
            if came > 0 {
                self.pace = Some((next.0 - p.0, came));
            }
            return None;
        }
        let share = |(time, bytes): (i64, u64)| {
            i128::from(time) * i128::from(self.need) / i128::from(bytes)
        };
        let span = share((next.0 - p.0, came));
        // Un temps mort avant la montée n'a pas de point : à l'allure de la suite, elle a commencé plus tard.
        let span = self.pace.map_or(span, |pace| share(pace).min(span));
        Some(next.0 - i64::try_from(span).unwrap_or(0))
    }
}

#[cfg(test)]
mod tests {
    use ma_core::PictureType;
    use ma_open::PictureMark;

    use super::*;

    #[test]
    fn oldest_byte_is_found_behind_removals() {
        // 100 octets entrent de 0 à 100, 60 sortent à 100, 60 entrent de 100 à 160 ; retrait à 160.
        let curve = [(0, 0), (100, 100), (100, 40), (160, 100)];
        let mut w = Walk::new(curve[3]);
        let entry = curve[..3].iter().rev().find_map(|p| w.back(*p));
        // Les 40 restants sont entrés de 60 à 100.
        assert_eq!(entry, Some(60));
        // Rien n'entre de 0 à 90 : les 20 premiers octets sont entrés à l'allure des suivants.
        let mut w = Walk::new((110, 40));
        assert_eq!(w.back((100, 20)), None);
        assert_eq!(w.back((0, 0)), Some(90));
        // Rien ne dit quand sont entrés les octets d'avant le premier point.
        let mut w = Walk::new((10, 50));
        assert_eq!(w.back((0, 45)), None);
    }

    #[test]
    fn exact_points_keep_both_sides_of_a_removal() {
        let list = [(0, 0), (10, 10), (10, 4), (20, 14), (30, 24), (40, 34)];
        let mark = |t, decode_idx| PictureMark {
            t,
            decode_idx,
            kind: PictureType::P,
        };
        let fine = FineCurves {
            curves: Vec::new(),
            pictures: vec![mark(10, 7), mark(30, 8)],
            unsure: Vec::new(),
        };
        let (all, exact) = exact_points(&list, &fine, &[], (5, 25), 100);
        assert!(exact);
        let of = |p: &SeriesPoint| (p.t, p.min.unwrap(), p.max.unwrap(), p.idx.unwrap());
        // Un point dépasse de chaque côté.
        let want = [
            (0, 0, 0, 7),
            (10, 10, 10, 7),
            (10, 4, 4, 7),
            (20, 14, 14, 8),
            (30, 24, 24, 8),
        ];
        assert_eq!(all.iter().map(of).collect::<Vec<_>>(), want);
        let (few, exact) = exact_points(&list, &fine, &[], (5, 25), 2);
        assert!(!exact && few.len() == 2);
        assert_eq!(of(&few[0]), (0, 0, 10, 7));
    }

    #[test]
    fn a_pass_done_before_its_cancel_is_kept() {
        let of = |switched, state| {
            let mut r = Reflected::requested(JobId(1), 0);
            r.state = state;
            Launched {
                r,
                families: Families::default(),
                stale: false,
                switched,
                stopped: false,
            }
            .again()
        };
        assert!(!of(true, RunState::Complete));
        assert!(of(true, RunState::Cancelled) && of(true, RunState::Running));
        assert!(!of(false, RunState::Cancelled));
    }

    /// Un CPB en défaut d'abord, puis le plus rempli.
    #[test]
    fn worst_cpb_test_first() {
        let row = |vcl, index, max, faults| CurveInfoRow {
            curve: CurveId::Cpb { vcl, index },
            stats: Ok(ma_store::CurveStats {
                min: 0,
                max,
                slope_ms_per_hour: None,
                max_step: 0,
                partial: false,
            }),
            limit: Some(ma_store::CurveLimit {
                least: 100,
                most: 100,
                assumed: None,
            }),
            faults,
        };
        let mut rows = [
            row(false, 0, 50, 0),
            row(false, 1, 90, 0),
            row(true, 0, 10, 2),
            row(true, 1, 50, 0),
        ];
        rows.sort_by_key(rank);
        // Chaque CPB dit ses propres défauts, une fois la passe finie.
        let faults = |done| {
            rows.each_ref()
                .map(|r| info(r, done, false).unwrap().faults)
        };
        assert_eq!(faults(true), [Some(2), Some(0), Some(0), Some(0)]);
        assert_eq!(faults(false), [None; 4]);
        let order = rows.map(|r| name(r.curve).unwrap().1.unwrap());
        let of = |vcl, index| CpbTest { vcl, index };
        assert_eq!(
            order,
            [of(true, 0), of(false, 1), of(false, 0), of(true, 1)]
        );
    }
}
