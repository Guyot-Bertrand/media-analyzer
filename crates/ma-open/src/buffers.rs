//! Buffers d'une vidéo ouverte ([`BuffersAnalysis`]) : T-STD, CPB du HRD, DPB, VBV et CPB estimé, rangés
//! dans une analyse [`RunKind::Buffers`] de sa piste.
//!
//! L'analyse relit la vidéo une fois, dans l'ordre et par blocs ; sa mémoire ne dépend pas de la durée.
//! Une image y est au même instant de l'axe que dans [`crate::TimingAnalysis`].
//!
//! - TS : T-STD d'après les PCR, et les modèles que les SEI déclarent.
//! - MP4, MOV, fMP4, ES : pas d'instant d'arrivée, donc pas de T-STD ; un CPB est estimé si le flux n'en
//!   déclare pas. Un ES n'a pas d'horodatage : ses images suivent leur cadence déclarée.
//!
//! Une courbe absente dit pourquoi : `no-arrival`, `no-hrd`, `no-sei`, ou le code d'une
//! [`Reason`](ma_buffer::messages::Reason), la plus fréquente. Un contrôle dit de même les images qu'il ne
//! juge pas : il n'est « conforme » que s'il a jugé, sans autre lacune qu'un bord normal.

mod models;
mod out;
mod packets;
mod params;
mod pass;
#[cfg(test)]
mod tests;
mod tstd;

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::SyncSender;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use ma_buffer::messages::{self, Reason};
use ma_core::{AuReadError, AxisTime, Codec, Message, PictureType, TICKS_PER_SECOND};
use ma_io::IoError;
use ma_store::{
    CurveBatch, CurveId, CurveInfoRow, MessageFilter, PageFrom, PidSel, ReadLane, RuleUnjudgedRow,
    RunId, RunKind, RunReporter, RunStatus, StoreError,
};
use ma_timing::Families;
use ma_ts::TsIndex;

use crate::check::{CheckError, Stop, Target};
use crate::es_file::ES_TRACK;
use crate::timing::pictures::Pictures;
use crate::timing::walk::Ground;
use out::{Found, Group, Kind, Removals, Window};
use pass::{Job, Summary};

/// Plus longue fenêtre de [`BuffersAnalysis::fine`].
pub const MAX_FINE: i64 = TICKS_PER_SECOND;
/// Seuil des écarts du timing : il ne sert ici qu'à trouver les mêmes tronçons.
const THRESHOLD_MS: u32 = 40;
/// Tranche de l'attente de la fin de l'indexation, notifiée.
const WAIT_SLICE: Duration = Duration::from_millis(100);
/// Entre deux consultations de l'arrêt pendant que l'analyse travaille.
const POLL: Duration = Duration::from_millis(20);

/// Image d'une fenêtre fine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PictureMark {
    /// Instant de décodage sur l'axe commun, en ticks de 27 MHz.
    pub t: i64,
    pub decode_idx: u32,
    pub kind: PictureType,
}

/// Points exacts d'une fenêtre, bornes comprises.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FineCurves {
    /// (instant de l'axe, valeur) ; deux points au même instant : avant, puis après une marche.
    pub curves: Vec<(CurveId, Vec<(i64, u64)>)>,
    pub pictures: Vec<PictureMark>,
    /// Courbes sans aucun point ici : elles dépendent d'images trop loin après la fenêtre pour être lues.
    pub unsure: Vec<CurveId>,
}

/// Retrait d'une image, et le remplissage de chaque courbe demandée juste avant lui ; `None` : la courbe n'en
/// dit rien à cet instant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removal {
    pub mark: PictureMark,
    /// Dans l'ordre des courbes demandées, dans leur unité.
    pub levels: Vec<Option<u64>>,
}

/// Analyse des buffers d'un fichier ouvert (voir la documentation du module).
pub struct BuffersAnalysis {
    target: Target,
    /// Média fermé.
    closed: AtomicBool,
    failures: Mutex<HashMap<u32, CheckError>>,
    /// Place des images des vidéos analysées, pour les fenêtres fines.
    grounds: Mutex<HashMap<u32, Arc<Ground>>>,
}

impl std::fmt::Debug for BuffersAnalysis {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BuffersAnalysis").finish_non_exhaustive()
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl BuffersAnalysis {
    pub(crate) fn new(target: Target) -> BuffersAnalysis {
        BuffersAnalysis {
            target,
            closed: AtomicBool::new(false),
            failures: Mutex::default(),
            grounds: Mutex::default(),
        }
    }

    /// Analyse la vidéo `video` et rend l'analyse, finie : son issue est dans
    /// [`ma_store::Store::track_run_info_on`], la cause d'un échec dans [`BuffersAnalysis::failure`]. Le fil
    /// appelant attend la fin de l'indexation, puis celle du travail, fait par un autre fil. Elle remplace
    /// la précédente de cette vidéo, et s'arrête elle-même si une autre la remplace.
    ///
    /// `families` : une sous-famille coupée n'a ni message, ni bilan ; les courbes ne changent pas.
    ///
    /// `cancel` est consulté toutes les 20 ms environ ; s'il devient vrai, l'analyse finit `Cancelled`, et ses
    /// courbes, jusque là, restent. `progress` reçoit la part faite, de 0 à 1. Fichier réécrit, coupé, ou qui a
    /// grandi, depuis l'indexation : `Failed`, et plus aucun résultat.
    ///
    /// # Errors
    /// Celles de [`ma_store::Store::begin_track_run`] (`Discarded` après la fermeture du média…).
    pub fn run(
        &self,
        video: u32,
        families: Families,
        cancel: &dyn Fn() -> bool,
        progress: &dyn Fn(f32),
    ) -> Result<RunId, StoreError> {
        let store = self.target.store();
        let len = self.target.len();
        let run = store.begin_track_run(RunKind::Buffers, video, String::new(), len)?;
        lock(&self.failures).remove(&video);
        let mut reporter = RunReporter::for_track(Arc::clone(store), RunKind::Buffers, video, run);
        let gone = || self.closed.load(Ordering::SeqCst) || store.is_discarded();
        let work = || {
            let stopped = || {
                let replaced = store.current_track_run(RunKind::Buffers, video) != Some(run);
                if gone() || replaced || cancel() {
                    Err(Stop::Cancelled)
                } else {
                    Ok(())
                }
            };
            self.indexed(&stopped)?;
            let at = AtomicU64::new(0);
            let mut told = 0;
            Self::supervised(
                &stopped,
                |stop| self.analyse(run, (video, families), stop, &at),
                || {
                    let now = at.load(Ordering::Relaxed).min(len);
                    if now > told {
                        told = now;
                        reporter.progress(now)?;
                        #[allow(clippy::cast_precision_loss)] // une part, à montrer
                        progress(now as f32 / len.max(1) as f32);
                    }
                    Ok(())
                },
            )?;
            stopped()
        };
        let done = catch_unwind(AssertUnwindSafe(work))
            .unwrap_or(Err(Stop::Failed(CheckError::Panicked)))
            .and_then(|()| Ok(reporter.complete(len)?));
        match done {
            Ok(()) => progress(1.0),
            // La base supprimée sous une lecture : une fermeture, jamais un échec.
            Err(Stop::Failed(e)) if !gone() => {
                lock(&self.failures).insert(video, e);
                reporter.abort(RunStatus::Failed);
            }
            Err(_) => reporter.abort(RunStatus::Cancelled),
        }
        Ok(run)
    }

    /// Cause de l'échec de la dernière analyse de `video` ; `None` : elle n'a pas échoué.
    #[must_use]
    pub fn failure(&self, video: u32) -> Option<CheckError> {
        lock(&self.failures).get(&video).map(CheckError::reissue)
    }

    /// Détail exact de `from` à `to` (au plus [`MAX_FINE`], sinon coupé), refait depuis le dernier point de
    /// reprise de l'analyse `run`.
    ///
    /// # Errors
    /// `Discarded` : `run` n'est plus l'analyse courante de `video` ; `Cancelled` ; `Modified` ; `Truncated` ;
    /// une erreur de lecture.
    pub fn fine(
        &self,
        run: RunId,
        video: u32,
        from: AxisTime,
        to: AxisTime,
        cancel: &dyn Fn() -> bool,
    ) -> Result<FineCurves, AuReadError> {
        let from = from.0.max(0);
        let to = to.0.clamp(from, from.saturating_add(MAX_FINE));
        let window = Window::new(from, to);
        let done = self.resimulate(run, video, (window, from, ReadLane::Query), cancel);
        done.map(|w| FineCurves {
            curves: w.curves,
            pictures: w.pictures,
            unsure: w.unsure,
        })
    }

    /// Remplissage de `curves` au retrait de chaque image de `from` (compris) à `to` (exclu), en ordre de
    /// décodage, refait en une fois depuis le dernier point de reprise de l'analyse `run` ; envoyé à `each` au
    /// fil de la simulation. Si plus personne ne reçoit, elle s'arrête là, sans erreur.
    ///
    /// # Errors
    /// Celles de [`BuffersAnalysis::fine`].
    pub fn removals(
        &self,
        run: RunId,
        video: u32,
        curves: &[CurveId],
        (from, to): (AxisTime, AxisTime),
        cancel: &dyn Fn() -> bool,
        each: SyncSender<Vec<Removal>>,
    ) -> Result<(), AuReadError> {
        let from = from.0.max(0);
        if to.0 <= from {
            return Ok(());
        }
        let mut window = Window::new(from, to.0 - 1);
        window.removals = Some(Removals::new(curves, each));
        let done = self.resimulate(run, video, (window, from, ReadLane::Analysis), cancel);
        done.map(|_| ())
    }

    /// Refait `window` depuis le dernier point de reprise avant `start`.
    fn resimulate(
        &self,
        run: RunId,
        video: u32,
        (window, start, lane): (Window, i64, ReadLane),
        cancel: &dyn Fn() -> bool,
    ) -> Result<Window, AuReadError> {
        let store = self.target.store();
        let current = || store.current_track_run(RunKind::Buffers, video) == Some(run);
        let stopped = || {
            if cancel() || self.closed.load(Ordering::SeqCst) || !current() {
                Err(Stop::Cancelled)
            } else {
                Ok(())
            }
        };
        let work = || {
            stopped()?;
            let point = store.curve_checkpoint_on(lane, run, video, AxisTime(start))?;
            Self::supervised(
                &stopped,
                |stop| {
                    let ended =
                        self.with_job(None, (video, Families::default()), stop, &|_| {}, |job| {
                            job.fine(window, point.as_ref())
                        });
                    self.unchanged(video, stop)?;
                    ended
                },
                || Ok(()),
            )
        };
        let done = catch_unwind(AssertUnwindSafe(work));
        done.unwrap_or(Err(Stop::Failed(CheckError::Panicked)))
            .map_err(|stop| match stop {
                _ if store.is_discarded() || !current() => AuReadError::Discarded,
                Stop::Cancelled => AuReadError::Cancelled,
                Stop::Failed(CheckError::Io(e)) => ma_ts::io_read_error(e),
                Stop::Failed(CheckError::Store(e)) => ma_ts::store_read_error(&e),
                Stop::Failed(e) => AuReadError::Other {
                    kind: std::io::ErrorKind::Other,
                    detail: e.to_string(),
                },
            })
    }

    /// Fermeture du média : toute analyse s'arrête, sans être attendue.
    pub(crate) fn stop(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }

    /// Attend l'index complet.
    fn indexed(&self, stopped: &dyn Fn() -> Result<(), Stop>) -> Result<(), Stop> {
        loop {
            stopped()?;
            match self.target.indexed() {
                Some(true) => return Ok(()),
                Some(false) => {
                    let _ = self.target.wait_pass_end(WAIT_SLICE);
                }
                None => return Err(Stop::Failed(CheckError::Unindexed)),
            }
        }
    }

    /// Fait `work` dans son propre fil ; celui-ci consulte `stopped` et appelle `tick`. Le jeton donné à
    /// `work` se lève à l'arrêt, même par une panique : une lecture en cours s'arrête.
    fn supervised<T: Send>(
        stopped: &dyn Fn() -> Result<(), Stop>,
        work: impl FnOnce(&Arc<AtomicBool>) -> Result<T, Stop> + Send,
        mut tick: impl FnMut() -> Result<(), Stop>,
    ) -> Result<T, Stop> {
        let stop = Arc::new(AtomicBool::new(false));
        let waiting = std::thread::current();
        std::thread::scope(|s| {
            let raise = Raise(&stop);
            let worker = std::thread::Builder::new()
                .name("ma-buffers".to_owned())
                .spawn_scoped(s, || {
                    let done = work(&stop);
                    waiting.unpark();
                    done
                })
                .map_err(|e| Stop::Failed(CheckError::Io(IoError::Os(e))))?;
            while !worker.is_finished() {
                stopped()?;
                tick()?;
                std::thread::park_timeout(POLL);
            }
            drop(raise);
            worker
                .join()
                .map_err(|_| Stop::Failed(CheckError::Panicked))?
        })
    }

    /// Prépare une vidéo et donne la passe à `work`.
    fn with_job<T>(
        &self,
        run: Option<RunId>,
        (video, families): (u32, Families),
        stop: &Arc<AtomicBool>,
        progress: &dyn Fn(u64),
        work: impl FnOnce(&Job<'_>) -> Result<T, Stop>,
    ) -> Result<T, Stop> {
        let stopped = || {
            if stop.load(Ordering::SeqCst) {
                Err(Stop::Cancelled)
            } else {
                Ok(())
            }
        };
        let reader = self.target.pass_reader(stop);
        let ground;
        let known = match self.pictures(video) {
            Some(pictures) => {
                ground = self.ground(video, pictures, run.is_some(), &stopped)?;
                Some((pictures, &*ground))
            }
            None => None,
        };
        work(&Job {
            target: &self.target,
            video,
            families,
            run,
            known,
            reader: &reader,
            stopped: &stopped,
            progress,
        })
    }

    fn ground(
        &self,
        video: u32,
        pictures: Pictures<'_>,
        fresh: bool,
        stopped: &dyn Fn() -> Result<(), Stop>,
    ) -> Result<Arc<Ground>, Stop> {
        let kept = lock(&self.grounds).get(&video).cloned();
        if let Some(ground) = kept.filter(|_| !fresh) {
            return Ok(ground);
        }
        let ground = Arc::new(Ground::lay(pictures, THRESHOLD_MS, stopped)?);
        lock(&self.grounds).insert(video, Arc::clone(&ground));
        Ok(ground)
    }

    /// La taille d'origine des images n'est pas connue au bit près : un MP4 réécrit leur découpage et range leurs
    /// jeux à part. Le remplissage d'un CPB NAL, qui compte ces octets, n'est alors qu'estimé.
    #[must_use]
    pub fn sizes_estimated(&self) -> bool {
        matches!(self.target, Target::Bmff { .. })
    }

    /// Images d'une vidéo connue de l'index, hors d'un ES.
    fn pictures(&self, video: u32) -> Option<Pictures<'_>> {
        match &self.target {
            Target::Es { .. } => None,
            Target::Ts { sources, .. } => {
                let index: &TsIndex = sources.index();
                let pid = u16::try_from(video).ok()?;
                let known = index.videos().iter().any(|v| v.0 == pid);
                known.then_some(Pictures::Ts { index, pid })
            }
            Target::Bmff { file, .. } => {
                let index = &*file.index;
                let known = index.videos().iter().any(|v| v.0 == video);
                known.then_some(Pictures::Bmff {
                    index,
                    track: video,
                })
            }
        }
    }

    /// Le fichier est toujours celui de l'index, entier, et se lit encore.
    fn unchanged(&self, video: u32, stop: &AtomicBool) -> Result<(), Stop> {
        let checked = match &self.target {
            Target::Ts { sources, .. } => u16::try_from(video)
                .ok()
                .and_then(|pid| sources.source(pid))
                .map(|s| s.check_intact_until(stop)),
            Target::Es { source, .. } => Some(source.check_intact_until(stop)),
            Target::Bmff { file, .. } => file.source(video).map(|s| s.check_intact_until(stop)),
        };
        match checked {
            Some(Err(_)) if stop.load(Ordering::SeqCst) => Err(Stop::Cancelled),
            Some(checked) => Ok(checked?),
            None => Ok(()),
        }
    }

    /// Travail de l'analyse, dans son fil.
    fn analyse(
        &self,
        run: RunId,
        (video, families): (u32, Families),
        stop: &Arc<AtomicBool>,
        at: &AtomicU64,
    ) -> Result<(), Stop> {
        if self.encrypted(video)? {
            return self.say_encrypted(run, video, families);
        }
        if self.is_empty(video) {
            return Err(crate::check::missing(video, 0));
        }
        let progress = |now| at.store(now, Ordering::Relaxed);
        #[allow(clippy::redundant_closure_for_method_calls)]
        // `Job::whole` fixerait la durée de vie
        let done = self.with_job(Some(run), (video, families), stop, &progress, |job| {
            job.whole()
        });
        let cancelled = || stop.load(Ordering::SeqCst);
        let store = self.target.store();
        if !cancelled()
            && let Err(e) = self.unchanged(video, stop)
        {
            if let Stop::Failed(CheckError::Io(IoError::Modified | IoError::Truncated { .. })) = &e
            {
                // Rien de ce qui est lu ne parle du fichier de l'index.
                store.void_run(run)?;
                return Err(e);
            }
            // La première erreur est la plus précise, avant la passe comme pendant.
            done?.ended?;
            return Err(e);
        }
        let Summary {
            results,
            segments,
            said,
            ended,
        } = done?;
        let whole = ended.is_ok();
        let batch = CurveBatch {
            track: video,
            blocks: results.blocks,
            segments,
            infos: results.infos,
            // Une passe interrompue ne juge pas la vidéo.
            rules: if whole { results.rules } else { Vec::new() },
            unjudged: if whole { results.unjudged } else { Vec::new() },
            ..CurveBatch::default()
        };
        store.put_curves(run, batch)?;
        ended?;
        let mut said = said;
        said.retain(|m| families.buffer || m.sub_family != messages::UNJUDGED.sub);
        self.report(run, video, &results.found, &results.whys, said)
    }

    /// Messages, un par épisode.
    fn report(
        &self,
        run: RunId,
        video: u32,
        found: &[Found],
        whys: &[(Reason, ma_core::Episode)],
        said: Vec<Message>,
    ) -> Result<(), Stop> {
        let pictures = self.pictures(video);
        let mut sink = self.target.store().message_sink_in(run);
        let mut seq = 0;
        let place = |m: Message, idx: u32| -> Result<Message, Stop> {
            let m = m.frame(idx);
            let offset = match (&self.target, &pictures) {
                (Target::Es { source, .. }, _) => source
                    .index()
                    .au_on(ReadLane::Analysis, idx)?
                    .map(|au| au.start),
                (_, Some(p)) => p.offset(idx)?,
                _ => None,
            };
            Ok(self.owned(video, offset.map_or(m.clone(), |o| m.at(o))))
        };
        for f in found {
            let e = &f.episode;
            let stamp = match (f.kind, pictures) {
                (Kind::Stamps, Some(p)) => stamp(p, e)?,
                _ => 0,
            };
            let m = place(f.message(stamp), e.first_idx)?;
            sink.push_episode(m, video, seq, *e);
            seq += 1;
        }
        for (why, e) in whys {
            let m = place(messages::unjudged(*why, e.first_idx), e.first_idx)?;
            sink.push_episode(m, video, seq, *e);
            seq += 1;
        }
        for m in said {
            ma_core::MessageSink::push(&mut sink, self.owned(video, m));
        }
        Ok(sink.flush()?)
    }

    fn owned(&self, video: u32, m: Message) -> Message {
        match &self.target {
            Target::Ts { .. } => match u16::try_from(video) {
                Ok(pid) => m.pid(pid),
                Err(_) => m,
            },
            Target::Es { .. } => m,
            Target::Bmff { .. } => m.on_track(video),
        }
    }

    fn encrypted(&self, video: u32) -> Result<bool, Stop> {
        Ok(match &self.target {
            Target::Bmff { file, .. } => file.index.conf(video).is_some_and(|c| c.encrypted()),
            // Sans une image en clair, l'index n'a que son message.
            Target::Ts { .. } if self.is_empty(video) => self.scrambled(video)?,
            _ => false,
        })
    }

    /// L'index a vu des paquets embrouillés de cette vidéo.
    fn scrambled(&self, video: u32) -> Result<bool, Stop> {
        let Ok(pid) = u16::try_from(video) else {
            return Ok(false);
        };
        let filter = MessageFilter {
            ids: vec![ma_ts::SCRAMBLED.id.to_owned()],
            pids: vec![PidSel::Pid(pid)],
            ..MessageFilter::default()
        };
        let store = self.target.store();
        Ok(!store.messages(&filter, PageFrom::Start, 1)?.is_empty())
    }

    fn is_empty(&self, video: u32) -> bool {
        match &self.target {
            Target::Es { source, .. } => video != ES_TRACK || source.index().published() == 0,
            _ => self.pictures(video).is_none_or(|p| p.count() == 0),
        }
    }

    /// Aucune image ne se lit : aucun contrôle ne juge, et une seule cause le dit.
    fn say_encrypted(&self, run: RunId, video: u32, families: Families) -> Result<(), Stop> {
        let why = Reason::Encrypted;
        let count = self.pictures(video).map_or(0, |p| p.count());
        let ts = matches!(self.target, Target::Ts { .. });
        let mpeg2 = match self.pictures(video) {
            Some(Pictures::Ts { index, .. }) => {
                let codec = index.videos().into_iter().find(|v| u32::from(v.0) == video);
                codec.is_some_and(|v| v.1 == Codec::Mpeg2)
            }
            _ => false,
        };
        let own = if mpeg2 { CurveId::Vbv } else { CurveId::Dpb };
        let curves = if ts {
            vec![CurveId::Tb, CurveId::Mb, CurveId::Eb, own]
        } else {
            vec![own, CurveId::CpbEstimated]
        };
        let info = |curve| CurveInfoRow {
            curve,
            stats: Err(why.code().to_owned()),
            limit: None,
            faults: 0,
        };
        let mut groups = vec![if mpeg2 { Group::Vbv } else { Group::Dpb }];
        if ts {
            groups.extend(Group::TSTD);
        } else {
            groups.push(Group::Estimated);
        }
        let rules = groups.into_iter().flat_map(|g| g.rules(None));
        let rules = rules.filter(|r| families.has(r));
        let unjudged = rules.map(|r| RuleUnjudgedRow {
            rule: r.def.id.to_owned(),
            why: why.code().to_owned(),
            edge: false,
            partial: false,
            count: count.into(),
        });
        let store = self.target.store();
        let batch = CurveBatch {
            track: video,
            infos: curves.into_iter().map(info).collect(),
            unjudged: unjudged.collect(),
            ..CurveBatch::default()
        };
        store.put_curves(run, batch)?;
        let mut said = messages::unjudged(why, 0);
        if count == 0 {
            // Le message n'a pas d'image à montrer.
            said.decode_idx = None;
        }
        let said = Vec::from_iter(families.buffer.then_some(said));
        self.report(run, video, &[], &[], said)
    }
}

/// Horodatage en faute de l'épisode `e`, en ticks.
fn stamp(pictures: Pictures<'_>, e: &ma_core::Episode) -> Result<i64, Stop> {
    let idx = e.worst_idx;
    let pic = pictures.read(idx..idx.saturating_add(1))?.pop();
    Ok(pic.map_or(0, |p| {
        let t = if e.rule.def.id == messages::HRD_PTS.def.id {
            p.pts
        } else {
            p.dts.unwrap_or(p.pts)
        };
        ma_timing::to_ticks(t, p.time_base)
    }))
}

/// Lève l'arrêt en sortant de portée, même par une panique.
struct Raise<'a>(&'a AtomicBool);

impl Drop for Raise<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}
