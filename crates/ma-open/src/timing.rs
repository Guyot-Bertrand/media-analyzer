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
mod clock;
mod order;
mod pictures;
mod rate;
mod walk;

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use ma_core::TrackKind;
use ma_store::{
    CurveBatch, CurveId, CurveInfoRow, RunId, RunKind, RunReporter, RunStatus, Store, StoreError,
    TimingInfoRow,
};
use ma_timing::NotApplicable;
use ma_ts::TsIndex;

use crate::check::{CheckError, Stop, Target};
use crate::es_file::ES_TRACK;
use pictures::Pictures;
use walk::Job;

/// Lignes de taille fixe lues d'un coup (jamais des jeux de paramètres) : l'arrêt est consulté entre deux lectures.
const PAGE: u32 = 4_096;
/// Tranche de l'attente de la fin de l'indexation, notifiée.
const WAIT_SLICE: Duration = Duration::from_millis(100);

/// Entre deux consultations de l'arrêt pendant le contrôle final.
const CHECK_SLICE: Duration = Duration::from_millis(20);

/// `Err` : il faut s'arrêter.
type Stopped<'a> = &'a dyn Fn() -> Result<(), Stop>;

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
    /// programme vaut « pas d'audio » : les horloges ne se comparent pas. `threshold_ms` : seuil de la
    /// marge et des écarts, 0 pour couper leurs règles. `cancel` est consulté souvent (moins de 500 ms
    /// entre deux fois) ; s'il devient vrai, l'analyse finit `Cancelled`.
    ///
    /// # Errors
    /// Celles de [`Store::begin_track_run`] (`Discarded` après la fermeture du média…).
    pub fn run(
        &self,
        video: u32,
        audio: Option<u32>,
        threshold_ms: u32,
        cancel: &dyn Fn() -> bool,
    ) -> Result<RunId, StoreError> {
        let store = self.target.store();
        let config = match audio {
            Some(audio) => format!("threshold_ms={threshold_ms};audio={audio}"),
            None => format!("threshold_ms={threshold_ms}"),
        };
        let len = self.target.len();
        let run = store.begin_track_run(RunKind::Timing, video, config, len)?;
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
            self.analyse((run, &reporter), (video, audio), threshold_ms, &stopped)?;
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
        threshold_ms: u32,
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
        let pictures = match &self.target {
            Target::Es { .. } if video == ES_TRACK => {
                store.put_curves(run, without_stamps(video))?;
                None
            }
            Target::Es { .. } => return Err(unknown()),
            Target::Ts { sources, .. } => {
                let index: &TsIndex = sources.index();
                let pid = u16::try_from(video).map_err(|_| unknown())?;
                let known = index.videos().iter().any(|v| v.0 == pid);
                Some(known.then_some(Pictures::Ts { index, pid }))
            }
            Target::Bmff { file, .. } => {
                let index = &*file.index;
                let known = index.videos().iter().any(|v| v.0 == video);
                let track = video;
                Some(known.then_some(Pictures::Bmff { index, track }))
            }
        };
        if let Some(pictures) = pictures {
            let pictures = pictures.ok_or_else(unknown)?;
            let job = Job {
                store,
                run,
                reporter,
                pictures,
                audio: audio_of(store, &pictures, audio)?,
                threshold_ms,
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
        }),
        ..CurveBatch::default()
    }
}

/// Piste audio à comparer à la vidéo : `wanted`, ou la première de son programme.
fn audio_of(
    store: &Store,
    pictures: &Pictures<'_>,
    wanted: Option<u32>,
) -> Result<Option<u32>, Stop> {
    let program = match pictures {
        Pictures::Ts { index, pid } => index.program_of_video(*pid),
        Pictures::Bmff { .. } => None,
    };
    let mut tracks = store.tracks()?;
    tracks.retain(|t| {
        matches!(t.kind, TrackKind::Audio(_))
            && match pictures {
                Pictures::Ts { .. } => Some(t.program) == program,
                Pictures::Bmff { .. } => true,
            }
    });
    if let Some(wanted) = wanted {
        return Ok(tracks.iter().map(|t| t.pid).find(|&t| t == wanted));
    }
    // Dans l'ordre de la PMT ; un PID qui n'y est plus vient après.
    let order: Vec<u32> = match pictures {
        Pictures::Ts { index, .. } => {
            let programs = index.structure().programs;
            let of = programs.into_iter().filter(|p| Some(p.number) == program);
            of.flat_map(|p| p.streams).map(|s| s.pid.into()).collect()
        }
        Pictures::Bmff { .. } => Vec::new(),
    };
    let rank = |t: u32| order.iter().position(|&o| o == t).unwrap_or(usize::MAX);
    Ok(tracks.iter().map(|t| t.pid).min_by_key(|&t| (rank(t), t)))
}
