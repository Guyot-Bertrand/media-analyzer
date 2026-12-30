//! Timing d'une vidéo ouverte ([`TimingAnalysis`]) : marge avant décodage, écart à la cadence, écart
//! audio/vidéo et règles d'horodatage, rangés dans une analyse [`RunKind::Timing`] de sa piste.
//!
//! Tout vient de l'index : aucun octet du fichier n'est relu. L'analyse lit les images par blocs, en
//! deux parcours ; sa mémoire ne dépend pas de la durée.
//!
//! - TS : instants d'arrivée d'après les PCR du programme, horodatages des PES, trames audio en
//!   échantillons. Une perte, sur n'importe quel PID, coupe l'axe.
//! - MP4, MOV, fMP4 : horodatages des tables ; pas d'instant d'arrivée, donc pas de marge.
//! - ES : aucun horodatage, aucune courbe ; la raison est rangée.
//!
//! Une courbe sans point dit pourquoi : code de [`NotApplicable`] si elle est sans objet, sinon code
//! d'[`UnjudgedWhy`](ma_timing::UnjudgedWhy), la cause la plus fréquente. Ses chiffres clés ne comptent
//! que les points jugés (`partial` : d'autres sont laissés de côté) ; si aucun ne l'est, ce sont ceux
//! des points montrés, sans pente.

mod audio;
pub(crate) mod clock;
pub(crate) mod order;
mod picture;
pub(crate) mod pictures;
mod rate;
pub(crate) mod walk;

use std::cell::RefCell;
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use ma_core::{Rational, TrackKind};
use ma_store::{
    CurveBatch, CurveId, CurveInfoRow, ReadLane, RunId, RunKind, RunReporter, RunStatus, Store,
    StoreError, TimingInfoRow,
};
use ma_timing::{Families, NotApplicable};
use ma_ts::TsIndex;

use crate::check::{CheckError, Stop, Target};
use crate::es_file::ES_TRACK;
pub use picture::PictureTimes;
use pictures::Pictures;
pub use walk::PictureRow;
use walk::{Job, To};

/// Lignes de taille fixe lues d'un coup (jamais des jeux de paramètres) : l'arrêt est consulté entre deux lectures.
pub(crate) const PAGE: u32 = 4_096;
/// Avertissement de l'index sur une image sans PTS : une règle d'horodatage qui dit la même chose de la même
/// image le remplace, et le PTS manquant n'est annoncé qu'une fois.
const NO_PTS: &str = "ts-au-no-pts";
/// Tranche de l'attente de la fin de l'indexation, notifiée.
const WAIT_SLICE: Duration = Duration::from_millis(100);

/// Entre deux consultations de l'arrêt pendant le contrôle final.
const CHECK_SLICE: Duration = Duration::from_millis(20);

/// `Err` : il faut s'arrêter.
pub(crate) type Stopped<'a> = &'a dyn Fn() -> Result<(), Stop>;

/// Règles d'une analyse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimingOptions {
    /// Seuil de la marge et des écarts ; 0 coupe leurs règles.
    pub threshold_ms: u32,
    /// Une sous-famille coupée n'a ni message, ni bilan ; les courbes ne changent pas.
    pub families: Families,
}

impl TimingOptions {
    fn config(self, audio: Option<u32>) -> String {
        let Families { timing, buffer } = self.families;
        let (timing, buffer) = (u8::from(timing), u8::from(buffer));
        let threshold = self.threshold_ms;
        let config = format!("threshold_ms={threshold};timing={timing};buffer={buffer}");
        match audio {
            Some(audio) => format!("{config};audio={audio}"),
            None => config,
        }
    }
}

/// Analyse de timing d'un fichier ouvert (voir la documentation du module).
pub struct TimingAnalysis {
    target: Target,
    /// Média fermé.
    closed: AtomicBool,
    failures: Mutex<HashMap<u32, CheckError>>,
}

impl std::fmt::Debug for TimingAnalysis {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TimingAnalysis").finish_non_exhaustive()
    }
}

impl TimingAnalysis {
    pub(crate) fn new(target: Target) -> TimingAnalysis {
        TimingAnalysis {
            target,
            closed: AtomicBool::new(false),
            failures: Mutex::default(),
        }
    }

    /// Analyse la vidéo `video` et rend l'analyse, finie : son issue est dans
    /// [`Store::track_run_info_on`], la cause d'un échec dans [`TimingAnalysis::failure`]. Le fil
    /// appelant attend la fin de l'indexation, puis fait le travail. Elle remplace la précédente de
    /// cette vidéo, et s'arrête elle-même si une autre la remplace.
    ///
    /// `audio` : piste comparée ; `None` : la première piste audio du programme. Une piste d'un autre
    /// programme vaut « pas d'audio » : les horloges ne se comparent pas. `cancel` est consulté souvent (moins de 500 ms
    /// entre deux fois) ; s'il devient vrai, l'analyse finit `Cancelled`.
    ///
    /// # Errors
    /// Celles de [`Store::begin_track_run`] (`Discarded` après la fermeture du média…).
    pub fn run(
        &self,
        video: u32,
        audio: Option<u32>,
        options: TimingOptions,
        cancel: &dyn Fn() -> bool,
    ) -> Result<RunId, StoreError> {
        let store = self.target.store();
        let len = self.target.len();
        let run = store.begin_track_run(RunKind::Timing, video, options.config(audio), len)?;
        self.failures().remove(&video);
        let mut reporter = RunReporter::for_track(Arc::clone(store), RunKind::Timing, video, run);
        let gone = || self.closed.load(Ordering::SeqCst) || store.is_discarded();
        let work = || {
            let stopped = || {
                let replaced = store.current_track_run(RunKind::Timing, video) != Some(run);
                if gone() || replaced || cancel() {
                    Err(Stop::Cancelled)
                } else {
                    Ok(())
                }
            };
            self.analyse((run, &reporter), (video, audio), options, &stopped)?;
            stopped()
        };
        let done = catch_unwind(AssertUnwindSafe(work))
            .unwrap_or(Err(Stop::Failed(CheckError::Panicked)))
            .and_then(|()| Ok(reporter.complete(len)?));
        match done {
            Ok(()) => {}
            // La base supprimée sous une lecture : une fermeture, jamais un échec.
            Err(Stop::Failed(e)) if !gone() => {
                self.failures().insert(video, e);
                reporter.abort(RunStatus::Failed);
            }
            Err(_) => reporter.abort(RunStatus::Cancelled),
        }
        Ok(run)
    }

    /// Cause de l'échec de la dernière analyse de `video` ; `None` : elle n'a pas échoué.
    #[must_use]
    pub fn failure(&self, video: u32) -> Option<CheckError> {
        self.failures().get(&video).map(CheckError::reissue)
    }

    /// Pistes audio du programme de `video`, comparables à elle ; la première est celle que prend une analyse
    /// sans autre demande. Vide pour un ES.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn audio_tracks(&self, video: u32) -> Result<Vec<u32>, StoreError> {
        self.audio_tracks_on(ReadLane::Query, video)
    }

    /// [`TimingAnalysis::audio_tracks`] sur la voie `lane`.
    ///
    /// # Errors
    /// Lecture de la base.
    pub fn audio_tracks_on(&self, lane: ReadLane, video: u32) -> Result<Vec<u32>, StoreError> {
        let pictures = self.pictures(video);
        let store = self.target.store();
        pictures.map_or(Ok(Vec::new()), |p| audio_tracks((store, lane), &p))
    }

    /// Horodatages, arrivée et marge de l'image `decode_idx`, sans aucune analyse ; `None` : aucune image de
    /// ce rang, ou piste inconnue. L'indexation doit être finie.
    ///
    /// # Errors
    /// `Unindexed` ; `Store` ; `MissingEntry`. Vrai de `cancel` : `Store(Discarded)`.
    pub fn picture_times(
        &self,
        video: u32,
        decode_idx: u32,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Option<PictureTimes>, CheckError> {
        if self.target.indexed() != Some(true) {
            return Err(CheckError::Unindexed);
        }
        if let (Target::Es { source, .. }, ES_TRACK) = (&self.target, video) {
            let au = source.index().au_on(ReadLane::Query, decode_idx);
            let au = au.map_err(CheckError::Store)?;
            return Ok(au.map(|au| PictureTimes {
                size: au.size,
                ..PictureTimes::default()
            }));
        }
        let Some(pictures) = self.pictures(video) else {
            return Ok(None);
        };
        let stopped = || {
            if cancel() || self.closed.load(Ordering::SeqCst) {
                Err(Stop::Cancelled)
            } else {
                Ok(())
            }
        };
        picture::times(&pictures, decode_idx, &stopped).map_err(|stop| match stop {
            Stop::Failed(e) => e,
            Stop::Cancelled => CheckError::Store(StoreError::Discarded),
        })
    }

    /// Images de `video`, en ordre de décodage et par paquets, avec les valeurs exactes des courbes d'une analyse
    /// de même piste audio et de même seuil ; rien n'est jugé ni rangé. `each` rend faux pour s'arrêter là.
    /// Aucune image pour un ES, qui n'a pas d'horodatage.
    ///
    /// # Errors
    /// `Unindexed` : indexation pas finie ; `Io` : le fichier n'est plus celui de l'index ; `Store` ;
    /// `MissingEntry`. Vrai de `cancel` : `Store(Discarded)`.
    pub fn rows(
        &self,
        video: u32,
        audio: Option<u32>,
        threshold_ms: u32,
        cancel: &dyn Fn() -> bool,
        each: &mut dyn FnMut(Vec<PictureRow>) -> bool,
    ) -> Result<(), CheckError> {
        if self.target.indexed() != Some(true) {
            return Err(CheckError::Unindexed);
        }
        let Some(pictures) = self.pictures(video) else {
            return Ok(());
        };
        let stopped = || {
            if cancel() || self.closed.load(Ordering::SeqCst) {
                Err(Stop::Cancelled)
            } else {
                Ok(())
            }
        };
        let store = self.target.store();
        let each = RefCell::new(each);
        let each = |rows| (each.borrow_mut())(rows);
        let work = || {
            stopped()?;
            let tracks = audio_tracks((store, ReadLane::Analysis), &pictures)?;
            let audio = match audio {
                None => tracks.first().copied(),
                Some(audio) => tracks.into_iter().find(|&t| t == audio),
            };
            let job = Job {
                store,
                to: To::Rows(&each),
                pictures,
                audio,
                options: TimingOptions {
                    threshold_ms,
                    families: Families::default(),
                },
                len: self.target.len(),
                stopped: &stopped,
            };
            job.analyse()?;
            self.unchanged(video, &stopped)
        };
        work().map_err(|stop| match stop {
            Stop::Failed(e) => e,
            Stop::Cancelled => CheckError::Store(StoreError::Discarded),
        })
    }

    /// Temps écoulé sur l'axe entre la 1re image d'un tronçon, `first`, et l'image `decode_idx` du même tronçon ;
    /// `cadence` : [`TimingInfoRow::cadence`] de l'analyse. Les images perdues en tête du tronçon y ont leur place.
    /// `None` : `decode_idx` n'a pas d'instant de décodage lu.
    ///
    /// # Errors
    /// Celles de [`TimingAnalysis::picture_times`].
    pub fn axis_offset(
        &self,
        video: u32,
        (first, decode_idx): (u32, u32),
        cadence: Option<(u64, u64)>,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Option<i64>, CheckError> {
        let Some(pictures) = self.pictures(video) else {
            return Ok(None);
        };
        let stopped = || {
            if cancel() || self.closed.load(Ordering::SeqCst) {
                Err(Stop::Cancelled)
            } else {
                Ok(())
            }
        };
        let picture = walk::picture_ticks(cadence.map(|(num, den)| Rational { num, den }));
        picture::axis_offset(&pictures, (first, decode_idx), picture, &stopped).map_err(|stop| {
            match stop {
                Stop::Failed(e) => e,
                Stop::Cancelled => CheckError::Store(StoreError::Discarded),
            }
        })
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

    /// Fermeture du média : toute analyse s'arrête, sans être attendue.
    pub(crate) fn stop(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }

    fn failures(&self) -> MutexGuard<'_, HashMap<u32, CheckError>> {
        self.failures.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Contrôle final du fichier. Il peut interroger un serveur : il a son propre fil, et celui-ci
    /// continue de consulter `stopped`, qui l'interrompt.
    fn unchanged(&self, video: u32, stopped: Stopped<'_>) -> Result<(), Stop> {
        let stop = AtomicBool::new(false);
        let waiting = std::thread::current();
        std::thread::scope(|s| {
            // Avant le fil, donc aussi si `stopped` panique : la portée n'attend alors que l'arrêt.
            let raise = Raise(&stop);
            let check = s.spawn(|| {
                let checked = self.target.unchanged(&stop, [video]);
                waiting.unpark();
                checked
            });
            while !check.is_finished() {
                stopped()?;
                std::thread::park_timeout(CHECK_SLICE);
            }
            drop(raise);
            let checked = check.join();
            Ok(checked.map_err(|_| Stop::Failed(CheckError::Panicked))??)
        })
    }

    fn analyse(
        &self,
        (run, reporter): (RunId, &RunReporter),
        (video, audio): (u32, Option<u32>),
        options: TimingOptions,
        stopped: Stopped<'_>,
    ) -> Result<(), Stop> {
        loop {
            stopped()?;
            match self.target.indexed() {
                Some(true) => break,
                Some(false) => {
                    let _ = self.target.wait_pass_end(WAIT_SLICE);
                }
                None => return Err(Stop::Failed(CheckError::Unindexed)),
            }
        }
        let store = self.target.store();
        let unknown = || {
            Stop::Failed(CheckError::MissingEntry {
                track: video,
                decode_idx: 0,
            })
        };
        if matches!(self.target, Target::Es { .. }) && video == ES_TRACK {
            store.put_curves(run, without_stamps(video))?;
        } else {
            let pictures = self.pictures(video).ok_or_else(unknown)?;
            let job = Job {
                store,
                to: To::Run(run, reporter),
                pictures,
                audio: match audio {
                    None => audio_tracks((store, ReadLane::Analysis), &pictures)?
                        .first()
                        .copied(),
                    // D'un autre programme, elle ne se compare pas.
                    Some(audio) => audio_tracks((store, ReadLane::Analysis), &pictures)?
                        .into_iter()
                        .find(|&t| t == audio),
                },
                options,
                len: self.target.len(),
                stopped,
            };
            job.analyse()?;
        }
        // Réécrit depuis l'index, le fichier ouvert n'est plus celui des résultats.
        self.unchanged(video, stopped)
    }
}

/// Lève l'arrêt en sortant de portée, même par une panique.
struct Raise<'a>(&'a AtomicBool);

impl Drop for Raise<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// Résultats d'un ES : aucune courbe, et pourquoi.
fn without_stamps(track: u32) -> CurveBatch {
    let info = |curve| CurveInfoRow {
        curve,
        stats: Err(NotApplicable::NoTimestamps.code().to_owned()),
        limit: None,
        faults: 0,
    };
    CurveBatch {
        track,
        infos: [CurveId::Margin, CurveId::Cadence, CurveId::Av]
            .map(info)
            .into(),
        timing: Some(TimingInfoRow {
            audio: None,
            cadence: None,
            ppm: None,
            first_access: None,
            no_access: false,
        }),
        ..CurveBatch::default()
    }
}

/// Pistes audio du programme de la vidéo, dans l'ordre de la PMT ; un PID qui n'y est plus vient après.
fn audio_tracks(
    (store, lane): (&Store, ReadLane),
    pictures: &Pictures<'_>,
) -> Result<Vec<u32>, StoreError> {
    let (program, order) = match pictures {
        Pictures::Ts { index, pid } => {
            let program = index.program_of_video(*pid);
            let programs = index.structure().programs;
            let of = programs.into_iter().filter(|p| Some(p.number) == program);
            let pids = of.flat_map(|p| p.streams).map(|s| u32::from(s.pid));
            (program, pids.collect())
        }
        Pictures::Bmff { .. } => (None, Vec::new()),
    };
    let ts = matches!(pictures, Pictures::Ts { .. });
    let rank = |t: u32| order.iter().position(|&o| o == t).unwrap_or(usize::MAX);
    let tracks = store
        .tracks_on(lane)?
        .into_iter()
        .filter(|t| matches!(t.kind, TrackKind::Audio(_)) && (!ts || Some(t.program) == program));
    let mut tracks: Vec<u32> = tracks.map(|t| t.pid).collect();
    tracks.sort_by_key(|&t| (rank(t), t));
    Ok(tracks)
}
