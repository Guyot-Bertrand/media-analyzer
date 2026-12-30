//! Contrôle de syntaxe d'un fichier ([`SyntaxAnalysis`]) : lancé avec l'indexation
//! (`Launch::WithIndex`, messages de l'indexation dans l'analyse `RunKind::Syntax` ouverte au
//! lancement, F8) ou à la demande ([`SyntaxAnalysis::check`]).
//!
//! Le contrôle (fil `ma-syntax`) attend la fin de l'indexation (attente annulable, sans sondage :
//! fin de passe notifiée par l'indexeur, tranches de [`WAIT_SLICE`]), puis, pour
//! chaque piste vidéo, relit les entrées de l'index dans l'ordre de décodage et pousse leurs
//! octets dans un découpeur neuf `framer_with(codec, Full)`, par morceaux de 512 octets comme
//! l'indexation d'un ES brut. Une entrée d'ES brut est relue par blocs de 1 Mio : sa taille
//! n'est pas bornée (zéros de fin d'un ES compris), pas plus qu'à l'indexation. En MP4, MOV et
//! fMP4, chaque échantillon est converti en Annex B ; les jeux de son entrée (`avcC`, `hvcC`) sont
//! donnés au découpeur quand l'indexation les lui donne : au 1er échantillon, à un changement
//! d'entrée, ou après des jeux lus dans le flux. Une piste chiffrée n'est pas lue, et c'est dit. Les fautes rendues passent par la même file que l'indexation
//! (`ma_ts::SyntaxEvents` : rattachement à l'entrée, message de `ma_es::fault_message`, cause,
//! événements perdus) ; leur position vient de la carte de l'entrée (TS : `TsIndex::read_entry`,
//! paquet de chaque octet et perte qui endommage l'entrée ; ES brut : octet du fichier). Les jeux
//! de paramètres rendus sont ignorés : ils sont déjà en base.
//!
//! Écarts admis avec l'indexation (F7) : les octets hors de toute entrée (AU écartées, unités
//! après la dernière image) ne sont pas relus ; un PID qui revient garde ici un seul découpeur.
//! Les jeux de paramètres rendus occupent la file d'attente comme à l'indexation (même borne de
//! 4 096 événements et 4 Mio, donc mêmes fautes libérées d'avance), puis sont jetés.
//!
//! Avancement : l'analyse compte les octets du fichier (comme celle de l'indexation) ; avec `n`
//! pistes, la piste `k` couvre `[k × len / n, (k + 1) × len / n)`, parcourue selon la position
//! dans le fichier de la fin de chaque entrée. Fin : `Complete` (avancement = taille),
//! `Cancelled` ([`SyntaxAnalysis::cancel`], `MediaFile::close`) ou `Failed` (lecture, base,
//! indexation en échec), dont la cause est gardée ([`SyntaxAnalysis::failure`]). Un contrôle
//! annulé finit `Cancelled` même si une erreur l'arrête ensuite (index annulé, base supprimée
//! par la suite de `close`). Une annulation
//! qui arrive quand le fil a déjà commencé à clore l'analyse `Complete` est sans effet : la base
//! et [`SyntaxAnalysis::wait`] disent alors tous deux `Complete`.

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use ma_bmff::to_90k;
use ma_conform::Enabled;
use ma_core::{AuReadError, Cause, Codec, Integrity, LostWhy, Message, MessageSink, RapKind};
use ma_es::{AuFramer, EsEvent, FramerOptions, SyntaxLevel};
use ma_io::{IoError, ReadAt};
use ma_store::{
    ReadLane, RunId, RunInfo, RunKind, RunReporter, RunStatus, Store, StoreError, StoreSink,
};
use ma_tr101290::Launch;
use ma_ts::{BytePos, EsMap, MAX_AU_BYTES, SyntaxEvents, TsSources, VideoIndex};

use crate::bmff::{BmffAuSource, BmffFile, BmffSample, START_CODE, SampleMap};
use crate::buffers::BuffersAnalysis;
use crate::conform::{
    self, Carrier, Conform, Early, Gap, Origin, Place, Read, Sets, Skipped, Unreachable, Unread,
};
use crate::es_file::{ES_TRACK, EsAuSource, read_full};
use crate::ott::SegmentTable;
use crate::pass_reader::{LostSegment, PassReader};
use crate::syntax::{SyntaxAccess, SyntaxError, has_sets, ts_range};
use crate::timing::TimingAnalysis;

/// Octets poussés au plus par appel au découpeur (comme l'indexation d'un ES brut) : sa file
/// d'événements est vidée après chaque `push`.
const PUSH_BLOCK: usize = 512;
/// Octets d'une entrée d'ES brut lus au plus d'un coup : une entrée de plus de
/// `MAX_AU_BYTES` (zéros de fin d'un ES) est relue par blocs, comme à l'indexation.
const READ_BLOCK: usize = 1 << 20;
/// Tranche de l'attente de la fin de l'indexation (notifiée) : l'annulation et la base sont
/// consultées entre deux tranches.
const WAIT_SLICE: Duration = Duration::from_millis(100);
/// Entrées déjà rattachées gardées pour situer un événement tardif.
const KEEP_ATTACHED: usize = 8;
/// Fraction de la taille du fichier entre deux envois d'avancement.
const PROGRESS_STEPS: u64 = 4096;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Période de validation des résultats de conformité, pour les lire avant la fin.
const SETTLE_EVERY: Duration = Duration::from_millis(250);

/// Réglages d'un contrôle ([`SyntaxAnalysis::check_with`]).
#[derive(Debug, Clone, Copy, Default)]
pub struct CheckOptions {
    /// Sous-familles de la conformité vidéo, jugée dans la même lecture ; `None` : syntaxe seule.
    pub conformance: Option<Enabled>,
    /// Vidéo contrôlée en premier (TS : son PID) ; les autres suivent dans l'ordre des pistes.
    pub first: Option<u32>,
}

/// Où en est le contrôle d'une vidéo ([`SyntaxAnalysis::check_state`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckState {
    /// Pas commencé.
    Waiting,
    /// En cours : images `[0, done_to)` contrôlées, en ordre de décodage.
    Running { done_to: u32 },
    /// Fini : ses messages et ses verdicts sont tous en base.
    Done,
    /// Annulé ou en échec : images `[0, done_to)` contrôlées, résultats partiels. Le fichier a changé pendant
    /// le contrôle : toutes ses vidéos y sont, finies comprises, et rien de ce qu'elles disaient ne vaut plus.
    Stopped { done_to: u32 },
}

/// Le dernier contrôle lancé, vu d'une vidéo ([`SyntaxAnalysis::status`]) : tout d'un même instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckStatus {
    pub run: RunId,
    /// Sous-familles jugées ; `None` : syntaxe seule.
    pub conformance: Option<Enabled>,
    pub state: CheckState,
    /// Les résultats des images `[0, settled_to)`, fautes de syntaxe comprises, sont lisibles en base ; ceux qui demandent toute une
    /// séquence ne le sont qu'à [`CheckState::Done`].
    pub settled_to: u32,
}

/// Fichier contrôlé : index, lecture directe (jamais le cache de navigation).
#[derive(Clone)]
pub(crate) enum Target {
    Ts {
        sources: TsSources,
        reader: Arc<dyn ReadAt>,
        /// Variante d'un manifeste.
        table: Option<Arc<SegmentTable>>,
    },
    Es {
        source: EsAuSource,
        reader: Arc<dyn ReadAt>,
    },
    /// MP4, MOV, fMP4, variante fMP4 d'un manifeste.
    Bmff {
        file: BmffFile,
        reader: Arc<dyn ReadAt>,
        table: Option<Arc<SegmentTable>>,
    },
}

/// Piste vidéo à contrôler.
struct Track {
    /// Identifiant de piste (PID en TS, `ES_TRACK` en ES brut, `track_ID` en MP4).
    id: u32,
    /// Celui de la 1re image.
    codec: Codec,
    of: Carrier,
    entries: u32,
    /// Aucune image ne peut être lue.
    encrypted: bool,
}

impl Track {
    fn pid(&self) -> Option<u16> {
        match self.of {
            Carrier::Ts(pid) => Some(pid),
            Carrier::Raw | Carrier::Bmff(_) => None,
        }
    }
}

/// Entrée relue : position de chaque octet, cause de ses dégâts, fin dans le fichier.
enum Located {
    Ts(EsMap),
    Es { start: u64 },
    Bmff(SampleMap),
}

struct Entry {
    located: Located,
    cause: Option<Cause>,
    /// Une perte a touché l'entrée, ou emporté des jeux de paramètres pas encore revenus : une faute
    /// lue ici peut venir d'elle.
    suspect: bool,
    /// Avant le premier point d'accès : pourquoi les jeux de paramètres qu'elle cite peuvent manquer sans que
    /// le flux soit en faute.
    early: Option<Unread>,
}

/// Entrée précédente d'une piste.
struct Before {
    /// Offsets de son début et de sa fin dans le fichier.
    start: u64,
    end: u64,
    damaged: bool,
}

/// Issue de la lecture d'une entrée.
struct Fed {
    /// Fin de l'entrée dans le fichier.
    end: u64,
    place: Place,
    /// Ce que la conformité en sait ; `None` : octets illisibles, ou entrée trop grande pour elle.
    read: Option<Read>,
    /// Octets illisibles parce que ce segment n'est plus joignable.
    lost: Option<LostSegment>,
    /// Le début de l'image est perdu : l'entrée n'est pas lue.
    start_lost: Option<LostWhy>,
    /// Jeux de paramètres hors de ses octets (MP4).
    sets: Sets,
}

/// Piste d'un MP4 en cours de lecture.
struct BmffFeed {
    source: BmffAuSource,
    /// Codec des images en cours : un nouvel init peut en changer.
    codec: Codec,
    /// Entrée d'échantillon dont les jeux ont été donnés en dernier ; jeux lus dans le flux depuis.
    given: Option<u32>,
    inband: bool,
    /// Le flux porte des jeux : des images perdues ont pu en changer.
    ever_inband: bool,
    /// Des jeux ont pu être perdus avec des images absentes de l'index ; vrai jusqu'à une image qui
    /// porte ou reçoit les siens.
    unsure: bool,
    /// 1re image sautée depuis la dernière lue : ses jeux, connus de l'index, sont à redonner.
    skipped: Option<u32>,
    /// Offset et période de l'échantillon précédent.
    before: Option<(u64, u32)>,
    /// Échantillon tel que lu.
    raw: Vec<u8>,
}

impl BmffFeed {
    fn new(source: BmffAuSource, codec: Codec) -> BmffFeed {
        BmffFeed {
            source,
            codec,
            given: None,
            inband: false,
            ever_inband: false,
            unsure: false,
            skipped: None,
            before: None,
            raw: Vec::new(),
        }
    }

    /// Les images suivantes sont de codec `codec` : aucun jeu d'avant ne vaut.
    fn turn(&mut self, codec: Codec) {
        self.codec = codec;
        self.given = None;
        self.inband = false;
        self.ever_inband = false;
        self.unsure = false;
        self.skipped = None;
    }
}

/// Contrôle d'une piste en cours : syntaxe, conformité, et ce qui les relie à la lecture.
struct TrackPass<'a> {
    track: &'a Track,
    check: TrackCheck,
    conform: Option<Conform>,
    before: Option<Before>,
    /// 1re entrée de chaque base de temps, dans l'ordre (TS).
    bases: Vec<u32>,
    /// Entrées illisibles, sans conformité pour les dire.
    skipped: Skipped,
    unreachable: Unreachable,
    /// MP4.
    bmff: Option<BmffFeed>,
    /// Des jeux de paramètres ont pu être perdus ; vrai jusqu'à une entrée intacte qui les porte.
    stale: bool,
    /// Une entrée illisible est la cause de `stale` ; numéro du 1er paquet lu après elle.
    unread: bool,
    resumed_at: Option<u64>,
    /// Les images lues sont d'avant le premier point d'accès : leurs jeux de paramètres absents ne sont pas
    /// une faute. Jamais dans un MP4, qui a ses jeux à part ; fini aussi à la première image illisible
    /// après la tête, dont la perte est alors la cause des absences.
    early: Option<Unread>,
    /// Un point d'accès a été lu.
    access: bool,
}

impl<'a> TrackPass<'a> {
    fn new(target: &Target, track: &'a Track, conform: Option<Conform>) -> TrackPass<'a> {
        TrackPass {
            track,
            check: TrackCheck::new(track, track.codec),
            conform,
            before: None,
            bases: target.bases(track),
            skipped: Skipped::default(),
            unreachable: Unreachable::default(),
            bmff: target.bmff_feed(track),
            stale: false,
            unread: false,
            resumed_at: None,
            early: target.before_access(track),
            access: false,
        }
    }
}

impl TrackPass<'_> {
    /// Les jeux de paramètres absents des images à venir ne tiennent plus au début de la capture.
    fn end_early(&mut self) {
        if self.early.take().is_some() {
            self.check.framer.access_from(self.check.total);
        }
    }
}

/// Cause de l'échec d'un contrôle (`RunStatus::Failed`, [`SyntaxAnalysis::failure`]).
#[non_exhaustive]
#[derive(Debug, thiserror::Error)]
pub enum CheckError {
    /// L'indexation s'est terminée sans index complet (annulée, en échec).
    #[error("indexation inachevée")]
    Unindexed,
    /// Entrée publiée introuvable dans l'index (invariant rompu).
    #[error("entrée {decode_idx} de la piste {track} absente")]
    MissingEntry { track: u32, decode_idx: u32 },
    /// Lecture d'une entrée (fichier modifié, tronqué…).
    #[error(transparent)]
    Io(IoError),
    /// Base de travail (supprimée, écrivain arrêté…).
    #[error(transparent)]
    Store(StoreError),
    /// Le fil du contrôle s'est arrêté sur une panique.
    #[error("contrôle interrompu par une erreur interne")]
    Panicked,
}

impl CheckError {
    /// Copie (les erreurs d'E/S et de base ne sont pas `Clone`), règle de
    /// `IndexError::reissue` : genre et texte d'une erreur du système gardés, erreur SQLite
    /// rendue en E/S.
    #[must_use]
    pub fn reissue(&self) -> CheckError {
        match self {
            CheckError::Unindexed => CheckError::Unindexed,
            CheckError::MissingEntry { track, decode_idx } => CheckError::MissingEntry {
                track: *track,
                decode_idx: *decode_idx,
            },
            CheckError::Io(e) => CheckError::Io(copy_io(e)),
            CheckError::Store(e) => CheckError::Store(copy_store(e)),
            CheckError::Panicked => CheckError::Panicked,
        }
    }
}

/// Copie d'une erreur d'E/S : genre et texte d'une erreur du système gardés.
pub(crate) fn copy_io(e: &IoError) -> IoError {
    match e {
        IoError::Truncated {
            expected_len,
            actual_len,
        } => IoError::Truncated {
            expected_len: *expected_len,
            actual_len: *actual_len,
        },
        IoError::Modified => IoError::Modified,
        IoError::InvalidData(s) => IoError::InvalidData(s),
        IoError::Os(e) => IoError::Os(std::io::Error::new(e.kind(), e.to_string())),
        IoError::Net { kind, url } => IoError::Net {
            kind: kind.clone(),
            url: url.clone(),
        },
    }
}

/// Copie d'une erreur de base (voir `IndexError::reissue`, dont c'est la règle).
pub(crate) fn copy_store(e: &StoreError) -> StoreError {
    match e {
        StoreError::Sqlite(e) => StoreError::Io(std::io::Error::other(e.to_string())),
        StoreError::Io(e) => StoreError::Io(std::io::Error::new(e.kind(), e.to_string())),
        StoreError::WriterStopped => StoreError::WriterStopped,
        StoreError::WriterFailed(e) => StoreError::WriterFailed(Arc::clone(e)),
        StoreError::FrameIndexOverflow => StoreError::FrameIndexOverflow,
        StoreError::Discarded => StoreError::Discarded,
        StoreError::UnsafeWorkDir(m) => StoreError::UnsafeWorkDir(m.clone()),
        StoreError::BadRowLength { len, row_len } => StoreError::BadRowLength {
            len: *len,
            row_len: *row_len,
        },
        StoreError::SearchUnavailable => StoreError::SearchUnavailable,
        StoreError::Busy => StoreError::Busy,
        StoreError::WorkspaceFull => StoreError::WorkspaceFull,
        StoreError::MissingFrameRow { track, idx } => StoreError::MissingFrameRow {
            track: *track,
            idx: *idx,
        },
    }
}

/// Arrêt du contrôle avant la fin.
#[derive(Debug)]
pub(crate) enum Stop {
    Cancelled,
    Failed(CheckError),
}

impl From<StoreError> for Stop {
    fn from(e: StoreError) -> Stop {
        Stop::Failed(CheckError::Store(e))
    }
}

impl From<SyntaxError> for Stop {
    fn from(e: SyntaxError) -> Stop {
        let other = |kind, detail: String| IoError::Os(std::io::Error::new(kind, detail));
        Stop::Failed(match e {
            SyntaxError::Cancelled | SyntaxError::Read(AuReadError::Cancelled) => {
                return Stop::Cancelled;
            }
            SyntaxError::Store(e) => CheckError::Store(e),
            SyntaxError::Read(AuReadError::Discarded) => CheckError::Store(StoreError::Discarded),
            SyntaxError::Read(AuReadError::Modified) => CheckError::Io(IoError::Modified),
            SyntaxError::Read(AuReadError::Truncated {
                expected_len,
                actual_len,
            }) => CheckError::Io(IoError::Truncated {
                expected_len,
                actual_len,
            }),
            SyntaxError::Read(AuReadError::Other { kind, detail }) => {
                CheckError::Io(other(kind, detail))
            }
            e
            @ (SyntaxError::UnknownFrame | SyntaxError::NotCommitted | SyntaxError::StartLost) => {
                CheckError::Io(other(std::io::ErrorKind::InvalidInput, e.to_string()))
            }
        })
    }
}

impl From<IoError> for Stop {
    fn from(e: IoError) -> Stop {
        Stop::Failed(CheckError::Io(e))
    }
}

impl Target {
    pub(crate) fn store(&self) -> &Arc<Store> {
        match self {
            Target::Ts { sources, .. } => sources.index().store(),
            Target::Es { source, .. } => source.index().store(),
            Target::Bmff { file, .. } => file.index.store(),
        }
    }

    pub(crate) fn len(&self) -> u64 {
        match self {
            Target::Ts { sources, .. } => sources.index().progress().bytes_total,
            Target::Es { source, .. } => source.index().progress().bytes_total,
            Target::Bmff { file, .. } => file.index.progress().bytes_total,
        }
    }

    /// Lecteur d'une passe, arrêté par `stop` : ses segments perdus ne valent que pour elle.
    pub(crate) fn pass_reader(&self, stop: &Arc<AtomicBool>) -> PassReader {
        let (reader, table) = match self {
            Target::Ts { reader, table, .. } | Target::Bmff { reader, table, .. } => {
                (reader, table.clone())
            }
            Target::Es { reader, .. } => (reader, None),
        };
        PassReader::new(Arc::clone(reader), table, Arc::clone(stop))
    }

    /// Le fichier est toujours celui de l'index : réécrit pendant les dernières lectures, ou depuis
    /// l'index avec un contenu qui se lit encore, il ferait passer des résultats faux pour complets.
    /// Une identité illisible (serveur injoignable) n'y change rien : tout a été lu.
    pub(crate) fn unchanged(
        &self,
        stop: &AtomicBool,
        tracks: impl IntoIterator<Item = u32>,
    ) -> Result<(), IoError> {
        // Un seul fichier, un seul état partagé par ses sources.
        let checked = tracks.into_iter().find_map(|track| match self {
            Target::Ts { sources, .. } => {
                let pid = u16::try_from(track).ok()?;
                Some(sources.source(pid)?.check_file_until(stop))
            }
            Target::Es { source, .. } => Some(source.check_file_until(stop)),
            Target::Bmff { file, .. } => Some(file.source(track)?.check_file_until(stop)),
        });
        match checked {
            Some(Err(e @ IoError::Modified)) => Err(e),
            // Annulé pendant ce contrôle : à l'appelant de le voir.
            _ => Ok(()),
        }
    }

    /// Fin de la passe d'indexation, attendue au plus `timeout` (notifiée par l'indexeur).
    pub(crate) fn wait_pass_end(&self, timeout: Duration) -> bool {
        match self {
            Target::Ts { sources, .. } => sources.index().wait_pass_end(timeout),
            Target::Es { source, .. } => source.index().wait_pass_end(timeout),
            Target::Bmff { file, .. } => file.index.wait_pass_end(timeout),
        }
    }

    fn pass_ended(&self) -> bool {
        match self {
            Target::Ts { sources, .. } => sources.index().pass_ended(),
            Target::Es { source, .. } => source.index().pass_ended(),
            Target::Bmff { file, .. } => file.index.pass_ended(),
        }
    }

    /// Index complet (`Some(true)`), en cours (`Some(false)`), ou passe finie sans index
    /// complet (`None`, définitif). La fin de passe est lue avant `complete` (posée après lui).
    pub(crate) fn indexed(&self) -> Option<bool> {
        let ended = self.pass_ended();
        let complete = match self {
            Target::Ts { sources, .. } => sources.index().progress().complete,
            Target::Es { source, .. } => source.index().progress().complete,
            Target::Bmff { file, .. } => file.index.progress().complete,
        };
        match (complete, ended) {
            (true, _) => Some(true),
            (false, false) => Some(false),
            (false, true) => None,
        }
    }

    fn tracks(&self) -> Vec<Track> {
        match self {
            Target::Ts { sources, .. } => {
                let index = sources.index();
                index
                    .videos()
                    .into_iter()
                    .map(|(pid, codec)| Track {
                        id: u32::from(pid),
                        codec,
                        of: Carrier::Ts(pid),
                        entries: index.with_video(pid, VideoIndex::published).unwrap_or(0),
                        encrypted: false,
                    })
                    .collect()
            }
            Target::Es { source, .. } => vec![Track {
                id: ES_TRACK,
                codec: source.index().codec(),
                of: Carrier::Raw,
                entries: source.index().published(),
                encrypted: false,
            }],
            Target::Bmff { file, .. } => {
                let index = &file.index;
                let videos = index.videos().into_iter();
                videos
                    .map(|(id, codec)| Track {
                        id,
                        codec: index.codec_at(id, 0).unwrap_or(codec),
                        of: Carrier::Bmff(id),
                        entries: index.published(id),
                        encrypted: index.conf(id).is_some_and(|c| c.encrypted()),
                    })
                    .collect()
            }
        }
    }

    /// Accès de fond aux faits de la piste (jamais le cache de navigation).
    fn access(&self, t: &Track, reader: &Arc<PassReader>) -> Option<SyntaxAccess> {
        let store = Arc::clone(self.store());
        let access = match self {
            Target::Ts { sources, .. } => SyntaxAccess::ts(sources.source(t.pid()?)?, store),
            Target::Es { source, .. } => SyntaxAccess::es(source.clone(), t.id, store),
            Target::Bmff { file, .. } => SyntaxAccess::bmff(file.source(t.id)?, store),
        };
        Some(access.checked(reader))
    }

    /// Jeux de paramètres en vigueur après l'entrée `i` d'un MP4 (ailleurs, et en MPEG-2 : aucun, ils
    /// ne viennent que du flux), sans les lignes d'avant l'image `from`.
    fn sets_after(&self, t: &Track, i: u32, from: u32) -> Result<Vec<Vec<u8>>, StoreError> {
        let Target::Bmff { file, .. } = self else {
            return Ok(Vec::new());
        };
        if file.index.codec_at(t.id, i).unwrap_or(t.codec) == Codec::Mpeg2 {
            return Ok(Vec::new());
        }
        // Les jeux d'avant un changement de codec ne sont plus en vigueur.
        let from = from.max(file.index.codec_start(t.id, i));
        let sets = file
            .index
            .store()
            .param_sets_for(ReadLane::Analysis, t.id, i)?;
        let rows = sets.before.into_iter().chain(sets.own);
        Ok(rows
            .filter(|r| r.decode_idx >= from)
            .map(|r| r.bytes)
            .collect())
    }

    /// 1res entrées des bases de temps de la piste, sauf la 1re.
    fn bases(&self, t: &Track) -> Vec<u32> {
        match (self, t.pid()) {
            (Target::Ts { sources, .. }, Some(pid)) => {
                let all = sources.index().segments(pid);
                all.iter().skip(1).map(|s| s.first_decode_idx).collect()
            }
            _ => Vec::new(),
        }
    }

    /// Pourquoi des jeux de paramètres peuvent manquer dès la 1re entrée ; `None` : un MP4 les a à part.
    fn before_access(&self, t: &Track) -> Option<Unread> {
        match (self, t.pid()) {
            (Target::Bmff { .. }, _) => None,
            (Target::Ts { sources, .. }, Some(pid)) => {
                let index = sources.index();
                let late = index.with_video(pid, VideoIndex::begun_before_pmt);
                Some(if late == Some(true) {
                    Unread::BeforePmt
                } else {
                    Unread::Start
                })
            }
            _ => Some(Unread::Start),
        }
    }

    /// L'entrée `i` est un point d'accès (TS et ES brut).
    fn is_access_point(&self, t: &Track, i: u32) -> bool {
        let entry = match (self, t.pid()) {
            (Target::Ts { sources, .. }, Some(pid)) => {
                let index = sources.index();
                index.with_video(pid, |v| v.entry(i)).flatten()
            }
            (Target::Es { source, .. }, _) => source.index().entry(i),
            _ => None,
        };
        entry.is_some_and(|e| e.rap != RapKind::None)
    }

    /// Position de l'entrée `i` de la piste.
    fn place(&self, t: &Track, i: u32) -> Result<Place, SyntaxError> {
        let lane = ReadLane::Analysis;
        match (self, t.pid()) {
            (Target::Ts { sources, .. }, Some(pid)) => {
                let au = sources.index().au_on(lane, pid, i)?;
                au.map(|au| Place {
                    offset: au.start.packet_offset,
                    packet: Some(au.packet_index),
                })
            }
            (Target::Ts { .. }, None) => None,
            (Target::Es { source, .. }, _) => source.index().au_on(lane, i)?.map(|au| Place {
                offset: au.start,
                packet: None,
            }),
            (Target::Bmff { file, .. }, _) => {
                let s = file.index.sample_on(lane, t.id, i)?;
                s.map(|s| Place {
                    offset: s.offset,
                    packet: None,
                })
            }
        }
        .ok_or(SyntaxError::UnknownFrame)
    }

    /// Descripteurs de la PMT pendant les images `[first, last]` ; `None` : ils changent, ou hors
    /// d'un TS.
    fn descriptors(
        &self,
        t: &Track,
        (first, last): (u32, u32),
    ) -> Result<conform::Descriptors, SyntaxError> {
        let (Target::Ts { sources, .. }, Some(pid)) = (self, t.pid()) else {
            return Ok(None);
        };
        let (from, to) = (self.place(t, first)?, self.place(t, last)?);
        let index = sources.index();
        Ok(index.video_descriptors_between(pid, from.offset, to.offset))
    }

    /// Relit l'entrée `i` de la piste et pousse ses octets dans le contrôle de syntaxe. TS : entrée
    /// entière dans `buf` (bornée par `read_entry`) ; ES brut : par blocs de [`READ_BLOCK`]
    /// octets, quelle que soit sa taille, comme l'indexation qui n'a jamais l'AU entière ; elle
    /// n'est gardée entière dans `buf` que pour la conformité, et jusqu'à [`MAX_AU_BYTES`].
    ///
    /// Une entrée que ses octets rendent illisible (`InvalidData`) est sautée, si le fichier est
    /// toujours celui de l'index ; seul un fichier perdu ou modifié arrête le contrôle. Une entrée d'un
    /// segment qui n'est plus joignable est sautée de même ([`PassReader`]).
    fn feed(
        &self,
        reader: &PassReader,
        p: &mut TrackPass<'_>,
        i: u32,
        buf: &mut Vec<u8>,
        stopped: &dyn Fn() -> Result<(), Stop>,
    ) -> Result<Fed, Stop> {
        match self {
            Target::Ts { sources, .. } => feed_ts(sources, reader, p, i, buf),
            Target::Es { source, .. } => feed_es(source, reader, p, i, buf, stopped),
            Target::Bmff { file, .. } => self.feed_bmff(file, reader, p, i, buf),
        }
    }
}

impl Target {
    fn bmff_feed(&self, t: &Track) -> Option<BmffFeed> {
        let Target::Bmff { file, .. } = self else {
            return None;
        };
        Some(BmffFeed::new(file.source(t.id)?, t.codec))
    }

    /// Codec de l'image `i`, s'il n'est plus celui de la précédente (MP4 : nouvel init).
    fn turns(&self, p: &mut TrackPass<'_>, i: u32) -> Option<Codec> {
        let (Target::Bmff { file, .. }, Some(b)) = (self, &mut p.bmff) else {
            return None;
        };
        let codec = file.index.codec_at(p.track.id, i)?;
        (codec != b.codec).then(|| b.turn(codec))?;
        Some(codec)
    }

    /// [`Target::feed`] d'un MP4 : échantillon lu par blocs, converti en Annex B dans `buf` sans les
    /// jeux de son entrée, que le découpeur et la conformité reçoivent à part.
    fn feed_bmff(
        &self,
        file: &BmffFile,
        reader: &PassReader,
        p: &mut TrackPass<'_>,
        i: u32,
        buf: &mut Vec<u8>,
    ) -> Result<Fed, Stop> {
        let track = p.track;
        let Some(state) = &mut p.bmff else {
            return Err(missing(track.id, i));
        };
        let s = file
            .index
            .sample_on(ReadLane::Analysis, track.id, i)?
            .ok_or(missing(track.id, i))?;
        let mut fed = Fed {
            end: s.end(),
            place: Place {
                offset: s.offset,
                packet: None,
            },
            read: None,
            lost: None,
            start_lost: None,
            sets: Sets::default(),
        };
        let before = state.before.replace((s.offset, s.period));
        let read = state.source.read_sample(reader, &s, &mut state.raw);
        let units = match read.and_then(|()| state.source.units(&s, &state.raw, buf, reader.stop()))
        {
            Ok(units) => units,
            Err(err) => {
                if !matches!(err, IoError::InvalidData(_)) {
                    fed.lost = Some(reader.absorb(err, (s.offset, s.end()))?);
                }
                state.skipped.get_or_insert(i);
                return Ok(fed);
            }
        };
        let mut map = units.map;
        let (lost, new_time_base) = Self::junction(file, reader, (track.id, i), before, &s);
        state.unsure |= lost && state.ever_inband;
        // Jeux que des images sautées portaient : l'index les a lus.
        if let Some(from) = state.skipped.take()
            && i > 0
        {
            fed.sets.before = self.sets_after(track, i - 1, from)?;
            state.inband |= !fed.sets.before.is_empty();
        }
        for set in &fed.sets.before {
            map.insert(START_CODE.len() + set.len(), s.offset);
        }
        // Règle de l'indexation (`Pass::sample_head`).
        let conf = state.source.conf.entry(s.entry());
        let due =
            (s.sync() || state.given.is_none()) && (state.given != Some(s.entry()) || state.inband);
        if let Some(e) = conf.filter(|e| due && !e.params.is_empty()) {
            for set in e.params.iter().filter(|p| !p.is_empty()) {
                map.insert(START_CODE.len() + set.len(), e.config_offset);
                fed.sets.before.push(set.clone());
            }
            state.given = Some(s.entry());
            state.inband = false;
        }
        state.inband |= !units.sets.is_empty();
        state.ever_inband |= state.inband;
        if state.unsure {
            // Sa lecture par un décodeur commence par les jeux de l'entrée (point d'accès).
            let own = conf.filter(|_| s.inserted()).map(|e| e.params.clone());
            let known: Vec<_> = if units.more_sets {
                Vec::new()
            } else {
                let inband = units.sets.into_iter().map(|u| state.raw[u].to_vec());
                own.into_iter().flatten().chain(inband).collect()
            };
            state.unsure = known.is_empty();
            fed.sets.after = Some(known);
        }
        let entry = Entry {
            located: Located::Bmff(map),
            cause: None,
            suspect: lost || state.unsure,
            early: p.early,
        };
        let inserted: Vec<u8> = fed
            .sets
            .before
            .iter()
            .flat_map(|p| START_CODE.iter().chain(p))
            .copied()
            .collect();
        p.check.begin(i, entry, (buf.len() + inserted.len()) as u64);
        let (head, rest) = buf.split_at(units.head);
        for part in [head, &inserted, rest] {
            p.check.feed(part);
        }
        let timescale = u64::from(state.source.conf.timescale_of(&s));
        let dts = i128::from(s.dts_raw);
        fed.read = Some(Read {
            place: fed.place,
            dts: Some(to_90k(dts, timescale)),
            pts: Some(to_90k(dts + i128::from(s.cts_offset), timescale)),
            random_access: None,
            lost,
            new_time_base,
        });
        Ok(fed)
    }

    /// Ce qui sépare l'échantillon `s` (image `i` de la piste `track`) du précédent, d'offset et de
    /// période `before` : (des images manquent entre eux, une nouvelle base de temps commence).
    ///
    /// Une nouvelle période (discontinuité déclarée, `Period`, init) n'est pas une perte ; mais une
    /// image qui n'y est pas un point d'accès se réfère à d'autres, qui manquent.
    pub(crate) fn junction(
        file: &BmffFile,
        reader: &PassReader,
        (track, i): (u32, u32),
        before: Option<(u64, u32)>,
        s: &BmffSample,
    ) -> (bool, bool) {
        let Some((offset, period)) = before else {
            return (false, false);
        };
        let new = period != s.period;
        let rap = || {
            let e = file.index.entry(track, i);
            e.is_some_and(|e| e.rap != RapKind::None)
        };
        let gone = s.after_gap() || (new && reader.lost_between(offset, s.offset));
        (gone || (new && !rap()), new)
    }
}

/// [`Target::feed`] d'un TS.
fn feed_ts(
    sources: &TsSources,
    reader: &PassReader,
    p: &mut TrackPass<'_>,
    i: u32,
    buf: &mut Vec<u8>,
) -> Result<Fed, Stop> {
    let track = p.track.id;
    let index = sources.index();
    // Piste d'un TS : son identifiant est son PID (13 bits), la conversion ne peut
    // pas échouer.
    let pid = u16::try_from(track).expect("piste d'un TS : PID sur 13 bits");
    let au = index
        .au_on(ReadLane::Analysis, pid, i)?
        .ok_or(missing(track, i))?;
    let start = au.start.packet_offset;
    let mut fed = Fed {
        end: au.end.packet_offset,
        place: Place {
            offset: start,
            packet: Some(au.packet_index),
        },
        read: None,
        lost: None,
        start_lost: None,
        sets: Sets::default(),
    };
    if let Integrity::StartLost(lost) = au.integrity {
        fed.start_lost = Some(lost.why);
        // Rien ne manque devant une image coupée par le début de la capture : elle n'emporte rien.
        if !lost.why.is_edge() {
            // Avant la PMT, rien n'est perdu, seulement pas lu : une perte entre cette image et la suivante a
            // sa propre entrée.
            let damaged = lost.why != LostWhy::BeforePmt;
            p.stale = true;
            if damaged {
                (p.unread, p.resumed_at) = (true, None);
            }
            // La 1re entrée est coupée en tête : ce qui la précède est d'avant la capture, et les paramètres
            // absents ensuite ne sont toujours pas une faute.
            match (damaged, i) {
                (false, _) => p.early = p.early.max(p.early.map(|_| Unread::BeforePmt)),
                (true, 0) => p.early = p.early.map(|_| Unread::Lost),
                (true, _) => p.end_early(),
            }
            p.before = Some(Before {
                start,
                end: fed.end,
                damaged,
            });
        }
        return Ok(fed);
    }
    let mut map = EsMap::default();
    match index.read_entry(reader, pid, &au, buf, &mut map) {
        Ok(()) => {}
        Err(e) => {
            if matches!(e, IoError::InvalidData(_)) {
                // Le contenu n'est plus celui de l'index : fichier réécrit ?
                if let Some(s) = sources.source(pid) {
                    s.check_file_until(reader.stop())?;
                }
            } else {
                fed.lost = Some(reader.absorb(e, ts_range(&au))?);
            }
            p.stale = true;
            (p.unread, p.resumed_at) = (true, None);
            p.end_early();
            return Ok(fed);
        }
    }
    // Une perte entre deux entrées n'endommage que la 1re, alors qu'elle a pu emporter
    // les premières unités de la 2e. Une entrée que l'indexation a écartée, ou d'un PID que la PMT ne
    // déclarait plus, n'est pas dans l'index.
    let lost_before = p
        .before
        .as_ref()
        .is_some_and(|b| b.damaged || index.video_dropped_between(pid, b.start, start));
    let lost = au.damaged || lost_before;
    if lost_before {
        p.early = p.early.map(|_| Unread::Lost);
    }
    if lost {
        p.stale = true;
    } else if p.stale && has_sets(p.track.codec, buf) {
        (p.stale, p.unread) = (false, false);
    }
    let after_skip = p
        .unread
        .then(|| *p.resumed_at.get_or_insert(au.packet_index));
    let cause = au
        .damaged
        .then(|| map.loss_packet())
        .flatten()
        .or(after_skip)
        .map(Cause::loss);
    let entry = Entry {
        located: Located::Ts(map),
        cause,
        suspect: lost || p.stale,
        early: p.early,
    };
    p.check.begin(i, entry, buf.len() as u64);
    p.check.feed(buf);
    fed.read = Some(Read {
        place: fed.place,
        dts: au.dts,
        pts: (!au.pts_estimated).then_some(au.pts_raw),
        random_access: au.random_access,
        lost,
        new_time_base: p.bases.binary_search(&i).is_ok(),
    });
    p.before = Some(Before {
        start,
        end: fed.end,
        damaged: au.damaged,
    });
    Ok(fed)
}

/// [`Target::feed`] d'un ES brut.
fn feed_es(
    source: &EsAuSource,
    reader: &dyn ReadAt,
    p: &mut TrackPass<'_>,
    i: u32,
    buf: &mut Vec<u8>,
    stopped: &dyn Fn() -> Result<(), Stop>,
) -> Result<Fed, Stop> {
    let track = p.track.id;
    let au = source
        .index()
        .au_on(ReadLane::Analysis, i)?
        .ok_or(missing(track, i))?;
    let size = au.end.saturating_sub(au.start);
    let keep = p.conform.is_some() && size <= MAX_AU_BYTES as u64;
    // Octets que l'index n'a rattachés à aucune entrée.
    let lost = p.before.as_ref().is_some_and(|b| au.start > b.end);
    p.stale |= lost;
    if lost {
        p.early = p.early.map(|_| Unread::Lost);
    }
    let entry = Entry {
        located: Located::Es { start: au.start },
        cause: None,
        suspect: p.stale,
        early: p.early,
    };
    p.check.begin(i, entry, size);
    let mut at = au.start;
    buf.clear();
    while at < au.end {
        if at > au.start {
            stopped()?;
        }
        let n = usize::try_from(au.end - at)
            .unwrap_or(usize::MAX)
            .min(READ_BLOCK);
        if !keep {
            buf.clear();
        }
        let from = buf.len();
        buf.resize(from + n, 0);
        read_full(reader, at, &mut buf[from..])?;
        p.check.feed(&buf[from..]);
        at += n as u64;
    }
    if p.stale && !lost && keep && has_sets(p.track.codec, buf) {
        p.stale = false;
    }
    let place = Place {
        offset: au.start,
        packet: None,
    };
    let read = Read {
        place,
        dts: None,
        pts: None,
        random_access: None,
        lost,
        new_time_base: false,
    };
    p.before = Some(Before {
        start: au.start,
        end: au.end,
        damaged: false,
    });
    Ok(Fed {
        end: au.end,
        place,
        read: keep.then_some(read),
        lost: None,
        start_lost: None,
        sets: Sets::default(),
    })
}

pub(crate) fn missing(track: u32, decode_idx: u32) -> Stop {
    Stop::Failed(CheckError::MissingEntry { track, decode_idx })
}

/// Entrée poussée au découpeur : ses octets `[start, end)` dans le flux poussé.
struct Pushed {
    start: u64,
    end: u64,
    decode_idx: u32,
    entry: Entry,
}

/// Contrôle d'une piste : découpeur neuf, file d'événements de l'indexation.
struct TrackCheck {
    framer: Box<dyn AuFramer>,
    events: SyntaxEvents,
    pushed: VecDeque<Pushed>,
    /// Rang dans `pushed` de la prochaine entrée à rattacher.
    next_attach: usize,
    /// Entrées rattachées.
    attached: u32,
    total: u64,
    /// Fin de la dernière AU rendue par le découpeur.
    emitted: u64,
    out: Vec<ma_es::AuBoundary>,
    ev: Vec<EsEvent>,
    /// Messages des entrées rattachées, et si l'entrée est suspecte ([`Entry::suspect`]).
    ready: Vec<(Message, bool)>,
    /// Images d'avant le premier point d'accès dont les paramètres manquent : non jugées.
    early: Early,
}

impl TrackCheck {
    /// Contrôle des images de codec `codec` de la piste `t`.
    fn new(t: &Track, codec: Codec) -> TrackCheck {
        let events = SyntaxEvents::new(codec, t.id, t.pid());
        let events = match t.of {
            Carrier::Bmff(_) => events.on_track(),
            Carrier::Ts(_) | Carrier::Raw => events,
        };
        let options = FramerOptions {
            syntax: SyntaxLevel::Full,
        };
        let mut framer = ma_es::framer_with(codec, options);
        if !matches!(t.of, Carrier::Bmff(_)) {
            framer.access_from(u64::MAX);
        }
        TrackCheck {
            framer,
            events,
            pushed: VecDeque::new(),
            next_attach: 0,
            attached: 0,
            total: 0,
            emitted: 0,
            out: Vec::new(),
            ev: Vec::new(),
            ready: Vec::new(),
            early: Early::default(),
        }
    }

    /// Position dans le fichier de l'octet `off` du flux poussé.
    fn locate(&self, off: u64) -> Option<BytePos> {
        let i = self.pushed.partition_point(|p| p.end <= off);
        let p = self.pushed.get(i).filter(|p| p.start <= off)?;
        let rel = off - p.start;
        match &p.entry.located {
            Located::Ts(map) => map.pos(rel),
            Located::Es { start } => Some(BytePos {
                offset: start + rel,
                packet: None,
            }),
            Located::Bmff(map) => map.pos(rel).map(|offset| BytePos {
                offset,
                packet: None,
            }),
        }
    }

    /// Ouvre l'entrée `decode_idx` de `len` octets, poussés ensuite par [`Self::feed`].
    fn begin(&mut self, decode_idx: u32, entry: Entry, len: u64) {
        let start = self.total;
        self.total += len;
        self.pushed.push_back(Pushed {
            start,
            end: self.total,
            decode_idx,
            entry,
        });
    }

    /// Octets suivants de l'entrée ouverte.
    fn feed(&mut self, bytes: &[u8]) {
        for part in bytes.chunks(PUSH_BLOCK) {
            self.framer.push(part, &mut self.out);
            self.step();
        }
    }

    /// Événements du découpeur dans la file de l'indexation (fautes situées ; jeux mis en
    /// attente comme à l'indexation, puis jetés), puis rattachement des entrées dont la
    /// dernière AU est rendue (comme l'ajout d'une entrée à l'indexation).
    fn step(&mut self) {
        let mut ev = std::mem::take(&mut self.ev);
        self.framer.events(&mut ev);
        for e in ev.drain(..) {
            match e {
                EsEvent::Fault(f) => {
                    let at = self.locate(f.es_offset + u64::from(f.stream_byte));
                    self.events.push_fault(f, at);
                }
                EsEvent::ParamSet(e) => {
                    let offset = self.locate(e.es_offset).map_or(0, |p| p.offset);
                    self.events.push_set(e, offset);
                }
            }
        }
        self.ev = ev;
        for b in self.out.drain(..) {
            self.emitted = self.emitted.max(b.end);
        }
        while let Some(p) = self
            .pushed
            .get(self.next_attach)
            .filter(|p| p.end <= self.emitted)
        {
            self.events.attach(p.end, p.decode_idx, p.entry.cause);
            let suspect = p.entry.suspect;
            let (idx, mut unjudged) = (p.decode_idx, None);
            for m in self.events.take_messages() {
                if let Some(why) = p.entry.early.filter(|_| ma_es::is_missing_set(m.id)) {
                    let place = Place {
                        offset: m.offset.unwrap_or(0),
                        packet: m.packet,
                    };
                    unjudged.get_or_insert((place, why));
                } else {
                    self.ready.push((m, suspect));
                }
            }
            if let Some((place, why)) = unjudged {
                self.early.add(idx, place, why);
            }
            self.attached = p.decode_idx + 1;
            self.next_attach += 1;
        }
        // Borne de la file, une fois rattachées les entrées de ce `push`.
        self.events.bound(self.attached);
        while self.next_attach > KEEP_ATTACHED {
            self.pushed.pop_front();
            self.next_attach -= 1;
        }
    }

    /// Fin de la piste : dernière AU, entrées restantes, événements perdus.
    fn finish(&mut self, entries: u32) {
        self.framer.finish(&mut self.out);
        self.emitted = u64::MAX;
        self.step();
        self.events.finish(entries);
        self.events.report_lost(self.framer.dropped_events());
    }

    /// Envoie les messages prêts, avec leur verdict si la conformité en tire un.
    fn drain(&mut self, conform: Option<&Conform>, sink: &mut StoreSink) {
        // Ce qui reste dans la file n'est d'aucune entrée.
        let others = self.events.take_messages().into_iter().map(|m| (m, true));
        for (m, suspect) in self.ready.drain(..).chain(others) {
            let judge = conform.filter(|_| !suspect);
            match judge.and_then(|c| c.of_syntax(&m)) {
                Some(v) => sink.push_with(m, v),
                None => sink.push(m),
            }
        }
        // Lignes `param_sets` : aucune (jeux ignorés, déjà en base).
        let _ = self.events.take_rows();
    }
}

/// Phase d'un contrôle lancé.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Running,
    /// Le fil clôt l'analyse `Complete` : une annulation n'a plus d'effet.
    Finishing,
    Done(RunStatus),
}

/// Contrôle lancé : son analyse, sa demande d'arrêt, sa phase, la cause d'un échec.
struct Job {
    run: RunId,
    cancel: Arc<AtomicBool>,
    phase: Mutex<Phase>,
    done: Condvar,
    failure: Mutex<Option<CheckError>>,
    options: CheckOptions,
    board: Mutex<Board>,
}

/// Avancement par piste, et ordre demandé.
struct Board {
    /// Dans l'ordre des pistes ; vide avant la fin de l'indexation.
    tracks: Vec<Slot>,
    /// Piste à prendre dès que celle en cours est finie.
    preferred: Option<u32>,
}

/// Piste à contrôler.
struct Slot {
    id: u32,
    state: CheckState,
    /// Voir [`CheckStatus::settled_to`].
    settled_to: u32,
    /// Voir [`SyntaxAnalysis::gaps`] ; connu à la fin de la piste.
    gaps: Vec<Gap>,
}

impl Board {
    /// Rang de la prochaine piste à contrôler : la préférée si elle attend, sinon la 1re en attente.
    fn take_next(&mut self) -> Option<usize> {
        let preferred = self.preferred.take();
        let waiting = |t: &Slot| t.state == CheckState::Waiting;
        let next = self
            .tracks
            .iter()
            .position(|t| Some(t.id) == preferred && waiting(t))
            .or_else(|| self.tracks.iter().position(waiting))?;
        self.tracks[next].state = CheckState::Running { done_to: 0 };
        Some(next)
    }
}

impl Job {
    #[cfg(test)]
    fn new(run: RunId) -> Job {
        Job::with(run, CheckOptions::default())
    }

    fn with(run: RunId, options: CheckOptions) -> Job {
        Job {
            run,
            options,
            board: Mutex::new(Board {
                tracks: Vec::new(),
                preferred: options.first,
            }),
            cancel: Arc::default(),
            phase: Mutex::new(Phase::Running),
            done: Condvar::new(),
            failure: Mutex::new(None),
        }
    }

    /// Passe en `Finishing` si aucune annulation n'est demandée (décidé sous le verrou que
    /// `SyntaxAnalysis::cancel` prend aussi) ; faux sinon.
    fn begin_finishing(&self) -> bool {
        let mut phase = lock(&self.phase);
        if self.cancel.load(Ordering::SeqCst) {
            return false;
        }
        *phase = Phase::Finishing;
        true
    }

    fn set_state(&self, rank: usize, state: CheckState) {
        lock(&self.board).tracks[rank].state = state;
    }

    fn done(&self, rank: usize, gaps: Vec<Gap>) {
        let slot = &mut lock(&self.board).tracks[rank];
        slot.state = CheckState::Done;
        slot.gaps = gaps;
    }

    /// Les résultats de la piste, jusqu'à l'image `to` exclue, viennent d'être validés en base. Sauf si une
    /// annulation est demandée : elle a pu fermer l'analyse avant eux.
    fn settle(&self, rank: usize, to: u32) {
        if !self.cancel.load(Ordering::SeqCst) {
            lock(&self.board).tracks[rank].settled_to = to;
        }
    }

    /// État de la piste `id`, et [`CheckStatus::settled_to`] ; `None` : pas encore connue du contrôle.
    fn state(&self, id: u32) -> Option<(CheckState, u32)> {
        let (found, settled) = {
            let board = lock(&self.board);
            let t = board.tracks.iter().find(|t| t.id == id)?;
            (t.state, t.settled_to)
        };
        if self.rewritten() {
            // Lus en partie dans un autre contenu : même une piste finie ne vaut plus.
            let done_to = match found {
                CheckState::Waiting => 0,
                CheckState::Running { done_to } | CheckState::Stopped { done_to } => done_to,
                CheckState::Done => settled,
            };
            return Some((CheckState::Stopped { done_to }, 0));
        }
        let state = match found {
            CheckState::Running { done_to } if self.stopped() => CheckState::Stopped { done_to },
            CheckState::Waiting if self.stopped() => CheckState::Stopped { done_to: 0 },
            _ => found,
        };
        Some((state, settled))
    }

    /// Le fichier a changé depuis l'index : aucun résultat ne vaut plus.
    fn rewritten(&self) -> bool {
        matches!(
            *lock(&self.failure),
            Some(CheckError::Io(IoError::Modified))
        )
    }

    /// Arrêté, ou sur le point de l'être.
    fn stopped(&self) -> bool {
        self.cancel.load(Ordering::SeqCst) || matches!(*lock(&self.phase), Phase::Done(_))
    }

    fn finish(&self, status: RunStatus) {
        *lock(&self.phase) = Phase::Done(status);
        self.done.notify_all();
    }

    fn wait(&self, timeout: Duration) -> Option<RunStatus> {
        let guard = lock(&self.phase);
        let (guard, _) = self
            .done
            .wait_timeout_while(guard, timeout, |p| !matches!(p, Phase::Done(_)))
            .unwrap_or_else(PoisonError::into_inner);
        match *guard {
            Phase::Done(s) => Some(s),
            _ => None,
        }
    }
}

/// Contrôle de syntaxe d'un fichier ouvert (voir la documentation du module).
pub struct SyntaxAnalysis {
    launch: Launch,
    target: Target,
    store: Arc<Store>,
    job: Mutex<Option<Arc<Job>>>,
}

impl std::fmt::Debug for SyntaxAnalysis {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SyntaxAnalysis")
            .field("launch", &self.launch)
            .finish_non_exhaustive()
    }
}

impl SyntaxAnalysis {
    fn new(launch: Launch, target: Target) -> SyntaxAnalysis {
        SyntaxAnalysis {
            launch,
            store: Arc::clone(target.store()),
            target,
            job: Mutex::new(None),
        }
    }

    /// Contrôle du TS de `sources`, relu par `reader` (lecture directe) ; `table` : segments d'une
    /// variante.
    pub(crate) fn ts(
        launch: Launch,
        sources: TsSources,
        reader: Arc<dyn ReadAt>,
        table: Option<Arc<SegmentTable>>,
    ) -> SyntaxAnalysis {
        let target = Target::Ts {
            sources,
            reader,
            table,
        };
        SyntaxAnalysis::new(launch, target)
    }

    /// Contrôle du fichier BMFF `file`, relu par `reader` (lecture directe) ; `table` : segments
    /// d'une variante.
    pub(crate) fn bmff(
        launch: Launch,
        file: BmffFile,
        reader: Arc<dyn ReadAt>,
        table: Option<Arc<SegmentTable>>,
    ) -> SyntaxAnalysis {
        let target = Target::Bmff {
            file,
            reader,
            table,
        };
        SyntaxAnalysis::new(launch, target)
    }

    /// Contrôle de l'ES brut de `source`, relu par `reader` (lecture directe).
    pub(crate) fn es(
        launch: Launch,
        source: EsAuSource,
        reader: Arc<dyn ReadAt>,
    ) -> SyntaxAnalysis {
        SyntaxAnalysis::new(launch, Target::Es { source, reader })
    }

    /// Analyse des buffers du même fichier.
    pub(crate) fn buffers(&self) -> BuffersAnalysis {
        BuffersAnalysis::new(self.target.clone())
    }

    /// Analyse de timing du même fichier.
    pub(crate) fn timing(&self) -> TimingAnalysis {
        TimingAnalysis::new(self.target.clone())
    }

    /// Lancement choisi à l'ouverture.
    #[must_use]
    pub fn launch(&self) -> Launch {
        self.launch
    }

    /// Lance (ou relance) le contrôle de la syntaxe seule : [`SyntaxAnalysis::check_with`] sans
    /// conformité.
    ///
    /// # Errors
    /// Celles de [`SyntaxAnalysis::check_with`].
    pub fn check(&self) -> Result<RunId, StoreError> {
        self.check_with(CheckOptions::default())
    }

    /// Lance (ou relance) le contrôle de tout le fichier selon `options` ; l'analyse précédente est remplacée
    /// (M3, D4) : celle de l'indexation, ou celle d'un contrôle précédent, dont le fil s'arrête
    /// sans plus rien écrire. Rend l'analyse commencée (sur la taille du fichier).
    ///
    /// # Errors
    /// Celles de `begin_run` (`Discarded` après `close` du média…) ; `Io` si le fil ne peut pas
    /// être créé (l'analyse finit alors `Failed`).
    pub fn check_with(&self, options: CheckOptions) -> Result<RunId, StoreError> {
        let mut slot = lock(&self.job);
        if self.store.is_discarded() {
            return Err(StoreError::Discarded);
        }
        let run = self.store.begin_run(
            RunKind::Syntax,
            conform::config(options.conformance),
            self.target.len(),
        )?;
        if let Some(old) = slot.take() {
            old.cancel.store(true, Ordering::SeqCst);
        }
        let job = Arc::new(Job::with(run, options));
        let (target, store, thread_job) = (
            self.target.clone(),
            Arc::clone(&self.store),
            Arc::clone(&job),
        );
        let spawned = std::thread::Builder::new()
            .name("ma-syntax".into())
            .spawn(move || {
                guarded(&store, &thread_job, || {
                    run_check(&target, &store, &thread_job)
                });
            });
        if let Err(e) = spawned {
            RunReporter::new(Arc::clone(&self.store), RunKind::Syntax, run)
                .abort(RunStatus::Failed);
            job.finish(RunStatus::Failed);
            return Err(StoreError::Io(e));
        }
        *slot = Some(job);
        Ok(run)
    }

    /// Fait passer la vidéo `video` juste après celle en cours de contrôle, qui va au bout. Sans
    /// effet si elle est déjà contrôlée, ou sans contrôle en cours.
    pub fn prefer(&self, video: u32) {
        if let Some(job) = lock(&self.job).as_ref() {
            lock(&job.board).preferred = Some(video);
        }
    }

    /// Où en est la vidéo `video` dans le dernier contrôle lancé par [`SyntaxAnalysis::check`] ou
    /// [`SyntaxAnalysis::check_with`] ; `Waiting` sans contrôle, ou si elle est inconnue.
    #[must_use]
    pub fn check_state(&self, video: u32) -> CheckState {
        self.status(video).map_or(CheckState::Waiting, |s| s.state)
    }

    /// Le dernier contrôle lancé, vu de la vidéo `video` ; `None` : aucun. À lire avant la base : ce qu'il dit
    /// validé y est.
    #[must_use]
    pub fn status(&self, video: u32) -> Option<CheckStatus> {
        let job = lock(&self.job).clone()?;
        let (state, settled_to) = job.state(video).unwrap_or_else(|| {
            // Arrêté avant de connaître les pistes.
            let known = || self.target.tracks().iter().any(|t| t.id == video);
            if job.stopped() && known() {
                (CheckState::Stopped { done_to: 0 }, 0)
            } else {
                (CheckState::Waiting, 0)
            }
        });
        Some(CheckStatus {
            run: job.run,
            conformance: job.options.conformance,
            state,
            settled_to,
        })
    }

    /// Ce que le contrôle `run` n'a pas pu juger de la vidéo `video` ; `None` : il n'en a pas fini avec elle, il
    /// n'est plus le dernier lancé, ou n'a contrôlé que la syntaxe.
    #[must_use]
    pub fn gaps(&self, run: RunId, video: u32) -> Option<Vec<Gap>> {
        let job = lock(&self.job).clone()?;
        if job.run != run || job.options.conformance.is_none() || job.rewritten() {
            return None;
        }
        let board = lock(&job.board);
        let t = board.tracks.iter().find(|t| t.id == video)?;
        (t.state == CheckState::Done).then(|| t.gaps.clone())
    }

    /// Conformité jugée par le dernier contrôle lancé ; `None` : syntaxe seule, ou aucun contrôle.
    #[must_use]
    pub fn conformance(&self) -> Option<Enabled> {
        lock(&self.job).as_ref()?.options.conformance
    }

    /// Demande l'arrêt du contrôle en cours sans rien écrire ni attendre : le fil s'arrête à
    /// l'entrée suivante et clôt son analyse `Cancelled` ([`SyntaxAnalysis::wait`] le rend).
    /// Pour une fermeture (`MediaFile::close`, base supprimée ensuite) :
    /// [`SyntaxAnalysis::cancel`] attend l'écrivain, ce qu'une fermeture ne doit jamais faire.
    pub(crate) fn stop(&self) {
        if let Some(job) = lock(&self.job).as_ref() {
            job.cancel.store(true, Ordering::SeqCst);
        }
    }

    /// Annule le contrôle en cours : son analyse passe à `Cancelled` (validation attendue :
    /// lisible au retour), ses messages partiels restent. Le fil s'arrête à l'entrée suivante,
    /// sans être attendu ([`SyntaxAnalysis::wait`]). Sans effet sur l'analyse de l'indexation.
    pub fn cancel(&self) {
        // Copie : `check_state`, `prefer` et `conformance` n'attendent pas l'écrivain avec nous.
        let Some(job) = lock(&self.job).clone() else {
            return;
        };
        job.cancel.store(true, Ordering::SeqCst);
        // Sous le verrou de phase : le fil ne peut pas commencer à clore `Complete` entre le
        // constat et l'écriture (sinon la base dirait `Cancelled` et `wait` `Complete`).
        let phase = lock(&job.phase);
        if *phase == Phase::Running
            && self.store.current_run(RunKind::Syntax) == Some(job.run)
            && self.store.end_run(job.run, RunStatus::Cancelled).is_ok()
        {
            let _ = self.store.flush();
        }
    }

    /// Cause de l'échec du dernier contrôle lancé (`RunStatus::Failed`) ; `None` sinon.
    #[must_use]
    pub fn failure(&self) -> Option<CheckError> {
        let job = lock(&self.job).clone()?;
        lock(&job.failure).as_ref().map(CheckError::reissue)
    }

    /// Analyse de syntaxe courante validée (`None` : aucune, lancement `OnDemand` sans
    /// contrôle).
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn info(&self) -> Result<Option<RunInfo>, StoreError> {
        self.store.run_info(RunKind::Syntax)
    }

    /// Attend au plus `timeout` la fin du dernier contrôle lancé et rend son issue ; sans
    /// contrôle lancé, celle de l'analyse de l'indexation (`WithIndex`), close avec la passe
    /// d'indexation : attente de la fin de passe (notifiée), puis relecture de l'analyse en base
    /// à chaque validation de l'écrivain ([`Store::wait_commit`], sans sondage) jusqu'à
    /// l'échéance (sa fin peut n'être pas encore validée : rien n'est envoyé à l'écrivain, qui
    /// n'est jamais attendu au-delà de l'échéance). `None` : pas finie à temps, aucune
    /// analyse, ou écrivain arrêté (sur erreur compris : plus rien ne sera validé).
    #[must_use]
    pub fn wait(&self, timeout: Duration) -> Option<RunStatus> {
        let job = lock(&self.job).clone();
        if let Some(job) = job {
            return job.wait(timeout);
        }
        let t0 = Instant::now();
        loop {
            let ended = self.target.pass_ended();
            // Lu avant l'analyse : une validation qui suit cette lecture réveille l'attente.
            let seen = self.store.commit_seq();
            let run = self.store.current_run(RunKind::Syntax)?;
            if let Ok(Some(info)) = self.info()
                && info.run == run
                && info.status != RunStatus::Running
            {
                return Some(info.status);
            }
            let left = timeout.saturating_sub(t0.elapsed());
            if left.is_zero() || self.store.is_discarded() {
                return None;
            }
            if ended {
                // Aucune validation : échéance, ou écrivain arrêté (`wait_commit` rend alors la
                // main aussitôt ; boucler ferait un sondage jusqu'à l'échéance).
                if self.store.wait_commit(seen, left) == seen {
                    return None;
                }
            } else {
                let _ = self.target.wait_pass_end(left.min(WAIT_SLICE));
            }
        }
    }
}

impl Drop for SyntaxAnalysis {
    /// Demande l'arrêt du contrôle en cours sans attendre son fil (`SyntaxAnalysis::stop`, privé) :
    /// il s'arrête à l'entrée suivante (ou à la prochaine consultation de l'index) et clôt son
    /// analyse `Cancelled`. Il garde jusque-là ses propres `Arc` (index, lecteur, base) : la base
    /// vit donc au plus jusqu'à cet arrêt.
    fn drop(&mut self) {
        self.stop();
    }
}

/// Clôt `job` sur l'issue de `check`, panique comprise : sinon `wait` n'aboutirait jamais, et la tâche
/// garderait le créneau des passes de fichier.
fn guarded(store: &Arc<Store>, job: &Job, check: impl FnOnce() -> RunStatus) {
    let status = catch_unwind(AssertUnwindSafe(check)).unwrap_or_else(|_| {
        *lock(&job.failure) = Some(CheckError::Panicked);
        RunReporter::new(Arc::clone(store), RunKind::Syntax, job.run).abort(RunStatus::Failed);
        RunStatus::Failed
    });
    job.finish(status);
}

/// Fil `ma-syntax` : contrôle, puis fin de l'analyse (une seule, sans effet si elle a été
/// remplacée). Rend l'issue.
fn run_check(target: &Target, store: &Arc<Store>, job: &Job) -> RunStatus {
    let mut reporter = RunReporter::new(Arc::clone(store), RunKind::Syntax, job.run);
    let mut sink = store.message_sink_in(job.run);
    let r = pass(target, store, job, &reporter, &mut sink);
    // Messages partiels gardés, quelle que soit l'issue.
    let flushed = sink.flush();
    let r = r.and_then(|()| {
        flushed?;
        if !job.begin_finishing() {
            return Err(Stop::Cancelled);
        }
        reporter.complete(target.len())?;
        Ok(())
    });
    // Annulé, ou base supprimée (`close`), puis arrêté par une erreur qui en découle (index
    // annulé, base supprimée sous une lecture) : `Cancelled`, jamais `Failed`.
    let r = match r {
        Err(Stop::Failed(_)) if job.cancel.load(Ordering::SeqCst) || store.is_discarded() => {
            Err(Stop::Cancelled)
        }
        other => other,
    };
    match r {
        Ok(()) => RunStatus::Complete,
        Err(Stop::Cancelled) => {
            reporter.abort(RunStatus::Cancelled);
            RunStatus::Cancelled
        }
        Err(Stop::Failed(e)) => {
            *lock(&job.failure) = Some(e);
            reporter.abort(RunStatus::Failed);
            RunStatus::Failed
        }
    }
}

/// Attend l'index complet (annulable), puis contrôle chaque piste.
fn pass(
    target: &Target,
    store: &Store,
    job: &Job,
    reporter: &RunReporter,
    sink: &mut StoreSink,
) -> Result<(), Stop> {
    let stopped = || {
        if job.cancel.load(Ordering::SeqCst) {
            Err(Stop::Cancelled)
        } else if store.is_discarded() {
            // Base supprimée : fermeture, jamais un échec.
            Err(Stop::Cancelled)
        } else {
            Ok(())
        }
    };
    loop {
        stopped()?;
        match target.indexed() {
            Some(true) => break,
            Some(false) => {
                let _ = target.wait_pass_end(WAIT_SLICE);
            }
            None => return Err(Stop::Failed(CheckError::Unindexed)),
        }
    }
    let len = target.len();
    let tracks = target.tracks();
    let slot = |t: &Track| Slot {
        id: t.id,
        state: CheckState::Waiting,
        settled_to: 0,
        gaps: Vec::new(),
    };
    lock(&job.board).tracks = tracks.iter().map(slot).collect();
    let reader = Arc::new(target.pass_reader(&job.cancel));
    let mut walk = Walk {
        target,
        reader: Arc::clone(&reader),
        job,
        reporter,
        stopped: &stopped,
        len,
        tracks: tracks.len().max(1) as u64,
        last_sent: 0,
        buf: Vec::new(),
    };
    for k in 0u64.. {
        // Hors du `while let` : le verrou est rendu avant de contrôler la piste.
        let next = lock(&job.board).take_next();
        let Some(rank) = next else {
            break;
        };
        let gaps =
            walk.track(k, rank, &tracks[rank], sink)
                .map_err(|e| match (e, reader.fatal()) {
                    // La vraie cause, et non ce qu'en dit la lecture qui l'a rencontrée.
                    (Stop::Failed(_), Some(cause)) => cause.into(),
                    (e, _) => e,
                })?;
        // « Fini » se lit avec tous ses résultats.
        sink.flush()?;
        // Annulée entre-temps, l'analyse a pu se fermer sans eux.
        stopped()?;
        job.settle(rank, tracks[rank].entries);
        job.done(rank, gaps);
    }
    Ok(target.unchanged(reader.stop(), tracks.iter().map(|t| t.id))?)
}

/// Parcours des pistes.
struct Walk<'a> {
    target: &'a Target,
    reader: Arc<PassReader>,
    job: &'a Job,
    reporter: &'a RunReporter,
    stopped: &'a dyn Fn() -> Result<(), Stop>,
    /// Taille du fichier.
    len: u64,
    /// Nombre de pistes.
    tracks: u64,
    /// Dernier avancement envoyé.
    last_sent: u64,
    buf: Vec<u8>,
}

impl Walk<'_> {
    /// Contrôle la piste `t` (rang `rank`), la `k`-ième à passer ; rend ce que la conformité n'a pas pu en
    /// juger.
    fn track(
        &mut self,
        k: u64,
        rank: usize,
        t: &Track,
        sink: &mut StoreSink,
    ) -> Result<Vec<Gap>, Stop> {
        let cancel = || (self.stopped)().is_err();
        if t.encrypted {
            conform::encrypted((t.id, t.of), self.job.options.conformance, sink);
            return Ok(vec![Gap::encrypted()]);
        }
        let conform = match self.job.options.conformance {
            Some(e) => self
                .target
                .access(t, &self.reader)
                .map(|a| Conform::new(a, (t.id, t.of), e, &cancel))
                .transpose()?,
            None => None,
        };
        let mut p = TrackPass::new(self.target, t, conform);
        let r = self.entries(k, rank, &mut p, sink);
        if r.is_err()
            && let Some(c) = &mut p.conform
        {
            c.stop(sink);
        }
        r?;
        // Images introuvables : la piste n'a pas été jugée du tout.
        let unread = || vec![Gap::whole("no_facts")];
        Ok(p.conform.map_or_else(unread, |c| c.gaps()))
    }

    fn entries(
        &mut self,
        k: u64,
        rank: usize,
        p: &mut TrackPass<'_>,
        sink: &mut StoreSink,
    ) -> Result<(), Stop> {
        let (target, stopped, t) = (self.target, self.stopped, p.track);
        let from = Origin {
            place: &|i| target.place(t, i),
            descriptors: &|s| target.descriptors(t, (s.first, s.last)),
            in_force: &|i| Ok(target.sets_after(t, i, 0)?),
            cancel: &|| stopped().is_err(),
        };
        // La 1re image validée rend lisible tout ce que disent les paramètres de la 1re séquence.
        let (mut settled, mut settled_to) = (None::<Instant>, 0);
        for i in 0..t.entries {
            stopped()?;
            if let Some(codec) = target.turns(p, i) {
                p.check.finish(i);
                p.check.drain(p.conform.as_ref(), sink);
                let early = std::mem::take(&mut p.check.early);
                p.check = TrackCheck::new(t, codec);
                p.check.early = early;
                if p.early.is_none() {
                    p.check.framer.access_from(0);
                }
            }
            if !p.access && target.is_access_point(t, i) {
                p.access = true;
                p.end_early();
            }
            let fed = target.feed(&self.reader, p, i, &mut self.buf, stopped)?;
            if let Some(why) = fed.start_lost {
                if let Some(c) = &mut p.conform {
                    c.start_lost(i, (fed.place, why), &from, sink)?;
                }
            } else {
                match (&mut p.conform, fed.read, fed.lost) {
                    (Some(c), Some(read), _) => {
                        c.entry(i, &read, (&self.buf, &fed.sets), &from, sink)?;
                    }
                    (Some(c), None, lost) => c.skip(i, (fed.place, lost), &from, sink)?,
                    (None, None, Some(lost)) => p.unreachable.add(i, fed.place, lost),
                    (None, None, None) if t.of != Carrier::Raw => p.skipped.add(i, fed.place),
                    (None, ..) => {}
                }
            }
            p.check.drain(p.conform.as_ref(), sink);
            self.job
                .set_state(rank, CheckState::Running { done_to: i + 1 });
            // Les fautes de syntaxe d'une image ne sont prêtes qu'une fois celle-ci rattachée, donc à la
            // suivante : seules les images rattachées ont tous leurs verdicts dans le lot.
            let to = p.check.attached.min(i + 1);
            if p.conform.is_some()
                && to > settled_to
                && settled.is_none_or(|t| t.elapsed() >= SETTLE_EVERY)
            {
                sink.flush()?;
                self.job.settle(rank, to);
                settled_to = to;
                settled = Some(Instant::now());
            }
            self.progress(k, fed.end.min(self.len))?;
        }
        if let Some(e) = self.reader.nothing_read() {
            return Err(e.into());
        }
        p.check.finish(t.entries);
        p.check.drain(p.conform.as_ref(), sink);
        if let Some(c) = &mut p.conform {
            c.finish(from.place, sink)?;
        }
        let early = p.check.early.message(t.of, p.access);
        if let (Some(c), Some(why)) = (&mut p.conform, p.check.early.why(p.access)) {
            c.before_access(why);
        }
        let skipped = p.skipped.message(t.of).into_iter();
        for m in skipped.chain(p.unreachable.message(t.of)).chain(early) {
            sink.push(m);
        }
        Ok(())
    }

    /// `end` : position atteinte dans la `k`-ième piste contrôlée.
    fn progress(&mut self, k: u64, end: u64) -> Result<(), StoreError> {
        let at = u128::from(k) * u128::from(self.len) + u128::from(end);
        let done = u64::try_from(at / u128::from(self.tracks)).unwrap_or(self.len);
        if done >= self.last_sent + (self.len / PROGRESS_STEPS).max(1) {
            self.last_sent = done;
            self.reporter.progress(done)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::es_file::EsFile;
    use ma_io::FileSource;
    use ma_ts::IndexError;

    fn store() -> Arc<Store> {
        Arc::new(ma_store::Workspace::temporary().unwrap())
            .create_store(ma_store::StoreOptions::default())
            .unwrap()
    }

    /// ES brut du corpus (plus d'un bloc de lecture de l'indexeur) en `IndexOnly`, et son
    /// contrôle.
    fn es_check() -> (EsFile, SyntaxAnalysis) {
        let path = ma_testkit::corpus_file("es_h264");
        let file = EsFile::start_with_syntax(
            ma_io::Source::File(FileSource::open(&path).unwrap()),
            Codec::H264,
            store(),
            SyntaxLevel::IndexOnly,
        );
        let sa = SyntaxAnalysis::es(Launch::OnDemand, file.source(), file.reader());
        (file, sa)
    }

    #[test]
    fn index_ended_without_complete_fails_the_check() {
        let (mut file, sa) = es_check();
        sa.check().unwrap();
        // Annulée au 1er bloc : l'index ne sera jamais complet.
        file.cancel();
        assert!(matches!(file.join(), Err(IndexError::Cancelled)));
        assert_eq!(sa.wait(Duration::from_secs(10)), Some(RunStatus::Failed));
        assert!(matches!(sa.failure(), Some(CheckError::Unindexed)));
        let info = sa.info().unwrap().unwrap();
        assert_eq!(info.status, RunStatus::Failed);
    }

    #[test]
    fn discarded_store_cancels_the_check() {
        let (file, sa) = es_check();
        sa.check().unwrap();
        file.store().discard();
        // Base supprimée (fermeture) : jamais un échec.
        assert_eq!(sa.wait(Duration::from_secs(10)), Some(RunStatus::Cancelled));
        assert!(sa.failure().is_none());
        // Plus de nouveau contrôle.
        assert!(matches!(sa.check(), Err(StoreError::Discarded)));
    }

    /// Sans cela, la tâche resterait « en cours » sans fin et bloquerait les autres passes du fichier.
    #[test]
    fn panic_fails_the_check() {
        let (mut file, sa) = es_check();
        file.join().unwrap();
        let store = Arc::clone(file.store());
        let run = store.begin_run(RunKind::Syntax, String::new(), 1).unwrap();
        let job = Arc::new(Job::new(run));
        *lock(&sa.job) = Some(Arc::clone(&job));
        let (thread_store, thread_job) = (Arc::clone(&store), Arc::clone(&job));
        let thread = std::thread::spawn(move || {
            guarded(&thread_store, &thread_job, || panic!("défaut du contrôle"));
        });
        assert_eq!(sa.wait(Duration::from_secs(10)), Some(RunStatus::Failed));
        thread.join().unwrap();
        assert!(matches!(sa.failure(), Some(CheckError::Panicked)));
        assert_eq!(sa.info().unwrap().unwrap().status, RunStatus::Failed);
    }

    #[test]
    fn cancel_does_not_override_a_finishing_check() {
        let (mut file, sa) = es_check();
        file.join().unwrap();
        let store = Arc::clone(file.store());
        for (phase, expected) in [
            (Phase::Finishing, RunStatus::Running),
            (Phase::Running, RunStatus::Cancelled),
        ] {
            let run = store.begin_run(RunKind::Syntax, String::new(), 1).unwrap();
            let job = Arc::new(Job::new(run));
            *lock(&job.phase) = phase;
            *lock(&sa.job) = Some(Arc::clone(&job));
            sa.cancel();
            store.flush().unwrap();
            let info = sa.info().unwrap().unwrap();
            assert_eq!((info.run, info.status), (run, expected), "{phase:?}");
            // Annulation demandée : le fil ne commence plus à clore `Complete`.
            assert!(!job.begin_finishing());
        }
        *lock(&sa.job) = None;
    }

    /// `wait` sans contrôle lancé (analyse de l'indexation, `WithIndex`), écrivain retenu : la
    /// fin de l'analyse, envoyée mais pas validée, est attendue sans relire l'analyse en base
    /// toutes les 5 ms (une relecture par validation de l'écrivain), et sa validation réveille
    /// l'attente.
    #[test]
    fn wait_without_a_check_follows_commits_without_polling() {
        let (mut file, sa) = es_check();
        file.join().unwrap();
        let store = Arc::clone(file.store());
        let run = store.begin_run(RunKind::Syntax, String::new(), 1).unwrap();
        store.flush().unwrap();
        let hold = store.hold_writer().unwrap();
        store.end_run(run, RunStatus::Complete).unwrap();
        assert_eq!(sa.wait(Duration::ZERO), None);
        let before = store.lane_reads(ReadLane::Query);
        assert_eq!(sa.wait(Duration::from_millis(300)), None);
        let reads = store.lane_reads(ReadLane::Query) - before;
        assert!(reads <= 2, "{reads} relectures de l'analyse en 300 ms");
        drop(hold);
        assert_eq!(sa.wait(Duration::from_secs(60)), Some(RunStatus::Complete));
    }

    /// Lecteur qui demande l'annulation du contrôle, puis échoue (comme une base supprimée ou un
    /// index annulé par la suite de `close` sous une lecture en cours).
    struct CancelThenFail(Arc<Job>);

    impl ReadAt for CancelThenFail {
        fn len(&self) -> u64 {
            u64::MAX
        }

        fn read_at(&self, _: u64, _: &mut [u8]) -> Result<usize, IoError> {
            self.0.cancel.store(true, Ordering::SeqCst);
            Err(IoError::Modified)
        }
    }

    /// Un contrôle annulé finit `Cancelled` même si une erreur l'arrête ensuite : jamais
    /// `Failed`, aucune cause d'échec gardée.
    #[test]
    fn error_after_cancel_ends_cancelled() {
        let (mut file, _) = es_check();
        file.join().unwrap();
        let store = Arc::clone(file.store());
        let run = store.begin_run(RunKind::Syntax, String::new(), 1).unwrap();
        let job = Arc::new(Job::new(run));
        let target = Target::Es {
            source: file.source(),
            reader: Arc::new(CancelThenFail(Arc::clone(&job))),
        };
        assert_eq!(run_check(&target, &store, &job), RunStatus::Cancelled);
        assert!(lock(&job.failure).is_none());
        store.flush().unwrap();
        let info = store.run_info(RunKind::Syntax).unwrap().unwrap();
        assert_eq!((info.run, info.status), (run, RunStatus::Cancelled));
        // Sans annulation, la même erreur est un échec.
        let run = store.begin_run(RunKind::Syntax, String::new(), 1).unwrap();
        let job = Arc::new(Job::new(run));
        let target = Target::Es {
            source: file.source(),
            reader: Arc::new(MemFail),
        };
        assert_eq!(run_check(&target, &store, &job), RunStatus::Failed);
        assert!(matches!(
            *lock(&job.failure),
            Some(CheckError::Io(IoError::Modified))
        ));
    }

    /// Lecteur qui supprime la base, puis échoue (fermeture sous une lecture en cours).
    struct DiscardThenFail(Arc<Store>);

    impl ReadAt for DiscardThenFail {
        fn len(&self) -> u64 {
            u64::MAX
        }

        fn read_at(&self, _: u64, _: &mut [u8]) -> Result<usize, IoError> {
            self.0.discard();
            Err(IoError::Modified)
        }
    }

    /// Base supprimée sous une lecture, sans annulation demandée : `Cancelled`, jamais `Failed`.
    #[test]
    fn error_after_discard_ends_cancelled() {
        let (mut file, _) = es_check();
        file.join().unwrap();
        let store = Arc::clone(file.store());
        let run = store.begin_run(RunKind::Syntax, String::new(), 1).unwrap();
        let job = Arc::new(Job::new(run));
        let target = Target::Es {
            source: file.source(),
            reader: Arc::new(DiscardThenFail(Arc::clone(&store))),
        };
        assert_eq!(run_check(&target, &store, &job), RunStatus::Cancelled);
        assert!(lock(&job.failure).is_none());
        assert!(!job.cancel.load(Ordering::SeqCst));
    }

    /// Lecteur qui échoue toujours.
    struct MemFail;

    impl ReadAt for MemFail {
        fn len(&self) -> u64 {
            u64::MAX
        }

        fn read_at(&self, _: u64, _: &mut [u8]) -> Result<usize, IoError> {
            Err(IoError::Modified)
        }
    }

    /// Lecteur d'un TS dont les lectures commencées dans `bad` rendent `InvalidData`.
    struct Unreadable {
        file: FileSource,
        bad: std::ops::Range<u64>,
    }

    impl ReadAt for Unreadable {
        fn len(&self) -> u64 {
            self.file.len()
        }

        fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
            if self.bad.contains(&offset) {
                return Err(IoError::InvalidData("test"));
            }
            self.file.read_at(offset, buf)
        }
    }

    /// Contrôle d'une copie de `h264_720p_closed` dont l'entrée `bad` est illisible ; `before` est
    /// appelé entre l'indexation et le contrôle, avec le chemin de la copie.
    fn check_unreadable(
        bad: u32,
        conformance: Option<Enabled>,
        before: impl FnOnce(&std::path::Path),
    ) -> (Arc<Store>, SyntaxAnalysis, Option<RunStatus>) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.ts");
        std::fs::copy(ma_testkit::corpus_file("h264_720p_closed"), &path).unwrap();
        let (source, format, start) = ma_ts::probe(&path).unwrap();
        let mut ts = ma_ts::TsFile::start(source, format, start, store());
        ts.join().unwrap();
        let au = ts.index().au(0x100, bad).unwrap().unwrap();
        let reader = Unreadable {
            file: FileSource::open(&path).unwrap(),
            bad: au.start.packet_offset..au.end.packet_offset,
        };
        before(&path);
        let sa = SyntaxAnalysis::ts(Launch::OnDemand, ts.sources(), Arc::new(reader), None);
        sa.check_with(CheckOptions {
            conformance,
            first: None,
        })
        .unwrap();
        let end = sa.wait(Duration::from_secs(60));
        (Arc::clone(ts.index().store()), sa, end)
    }

    fn all_messages(store: &Store) -> Vec<ma_store::StoredMessage> {
        let f = ma_store::MessageFilter::default();
        store
            .messages(&f, ma_store::PageFrom::Start, 10_000)
            .unwrap()
    }

    /// Entrée d'un TS que ses octets rendent illisible : sautée et dite, avec ou sans conformité ;
    /// le reste est contrôlé, et ce qui manque n'est pas reproché au flux.
    #[ma_trace::covers("VCONF.ROBUST.01")]
    #[test]
    fn unreadable_ts_entry_is_skipped_and_said() {
        for conformance in [None, Some(Enabled::default())] {
            // L'entrée 0 porte les jeux de paramètres des suivantes.
            for bad in [0, 10] {
                let (store, sa, end) = check_unreadable(bad, conformance, |_| ());
                assert_eq!(end, Some(RunStatus::Complete), "{:?}", sa.failure());
                assert_eq!(sa.check_state(0x100), CheckState::Done);
                let all = all_messages(&store);
                let said: Vec<_> = all
                    .iter()
                    .filter(|m| m.id == "vid-pass-au-skipped")
                    .collect();
                assert_eq!(said.len(), 1, "{all:#?}");
                assert_eq!(said[0].decode_idx, Some(bad));
                assert!(
                    said[0]
                        .params
                        .contains(&("count".into(), ma_core::Param::UInt(1)))
                );
                let accused: Vec<_> = all
                    .iter()
                    .filter(|m| m.id.starts_with("vid-") || m.id.starts_with("syn-"))
                    .filter(|m| m.severity != ma_core::Severity::Info && m.cause.is_none())
                    .collect();
                assert!(accused.is_empty(), "entrée {bad} : {accused:#?}");
            }
        }
    }

    /// Début d'image arrivé avant la PMT : ses jeux de paramètres n'ont pas été lus, mais rien ne manque avant
    /// l'image suivante, dont les jeux suffisent.
    #[ma_trace::covers("LOST.ANA.01")]
    #[test]
    fn a_head_before_the_pmt_is_not_a_loss() {
        const PID: u16 = ma_testkit::tstd_mux::VIDEO_PID;
        let ts = std::fs::read(ma_testkit::corpus_file("h264_720p_closed")).unwrap();
        let map = ma_testkit::cut::picture_map(&ts, PID);
        let second = (1..map.len()).find(|&i| map[i].kind == 'I').unwrap();
        let late = ma_testkit::cut::first_pmt_after(&ts, map[second - 1].packets[0]);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("late.ts");
        std::fs::write(&path, late).unwrap();
        let (source, format, start) = ma_ts::probe(&path).unwrap();
        let mut file = ma_ts::TsFile::start(source, format, start, store());
        file.join().unwrap();
        let target = Target::Ts {
            sources: file.sources(),
            reader: Arc::new(FileSource::open(&path).unwrap()),
            table: None,
        };
        let tracks = target.tracks();
        let t = tracks.iter().find(|t| t.id == u32::from(PID)).unwrap();
        let reader = target.pass_reader(&Arc::new(AtomicBool::new(false)));
        let mut p = TrackPass::new(&target, t, None);
        let mut buf = Vec::new();
        let mut feed = |i| {
            let fed = target.feed(&reader, &mut p, i, &mut buf, &|| Ok(()));
            (fed.unwrap_or_else(|_| panic!("entrée {i}")), p.stale)
        };
        let (head, stale) = feed(0);
        assert_eq!(head.start_lost, Some(LostWhy::BeforePmt));
        assert!(stale, "ses jeux ne sont pas lus");
        let (idr, stale) = feed(1);
        assert!(!idr.read.unwrap().lost);
        assert!(!stale, "l'IDR porte ses jeux");
        let last = p.check.pushed.back().unwrap();
        assert!(last.entry.cause.is_none() && !last.entry.suspect);
    }

    /// Fichier réécrit sur place depuis l'indexation : ses entrées ne sont pas « illisibles », le
    /// contrôle échoue et le dit.
    #[ma_trace::covers("VCONF.ROBUST.01")]
    #[test]
    fn rewritten_file_fails_the_check() {
        for conformance in [None, Some(Enabled::default())] {
            let (_, sa, end) = check_unreadable(10, conformance, |path| {
                let data = std::fs::read(path).unwrap();
                std::thread::sleep(Duration::from_millis(20));
                std::fs::write(path, data).unwrap();
            });
            assert_eq!(end, Some(RunStatus::Failed));
            assert!(
                matches!(sa.failure(), Some(CheckError::Io(IoError::Modified))),
                "{:?}",
                sa.failure()
            );
        }
    }

    /// L'annulation attend l'écrivain ; lire l'état ou l'ordre pendant ce temps ne l'attend pas.
    #[test]
    fn state_is_readable_while_cancel_waits_for_the_writer() {
        let (mut file, sa) = es_check();
        file.join().unwrap();
        sa.check().unwrap();
        let hold = file.store().hold_writer().unwrap();
        assert!(hold.wait_taken(Duration::from_secs(10)));
        // Contrôle encore ouvert : rien ne peut être clos pendant la retenue.
        let job = Arc::clone(lock(&sa.job).as_ref().unwrap());
        *lock(&job.phase) = Phase::Running;
        let sa = Arc::new(sa);
        let (tx, rx) = std::sync::mpsc::channel();
        let canceller = {
            let sa = Arc::clone(&sa);
            std::thread::spawn(move || sa.cancel())
        };
        let t0 = Instant::now();
        while !job.cancel.load(Ordering::SeqCst) {
            assert!(t0.elapsed() < Duration::from_secs(10));
        }
        std::thread::sleep(Duration::from_millis(50));
        assert!(!canceller.is_finished());
        let reader = {
            let sa = Arc::clone(&sa);
            std::thread::spawn(move || {
                sa.prefer(ES_TRACK);
                let _ = tx.send((sa.check_state(ES_TRACK), sa.conformance()));
            })
        };
        let got = rx.recv_timeout(Duration::from_secs(5));
        let _ = hold.release();
        canceller.join().unwrap();
        reader.join().unwrap();
        assert!(got.is_ok(), "l'état a attendu l'écrivain");
    }

    #[test]
    fn check_errors_are_reissued() {
        let all = [
            CheckError::Unindexed,
            CheckError::MissingEntry {
                track: 1,
                decode_idx: 2,
            },
            CheckError::Io(IoError::Modified),
            CheckError::Io(IoError::InvalidData("x")),
            CheckError::Io(IoError::Truncated {
                expected_len: 3,
                actual_len: 2,
            }),
            CheckError::Io(IoError::Os(std::io::Error::other("os"))),
            CheckError::Store(StoreError::Discarded),
            CheckError::Store(StoreError::WriterStopped),
            CheckError::Store(StoreError::FrameIndexOverflow),
            CheckError::Store(StoreError::SearchUnavailable),
            CheckError::Store(StoreError::Io(std::io::Error::other("io"))),
            CheckError::Store(StoreError::BadRowLength { len: 1, row_len: 2 }),
            CheckError::Store(StoreError::MissingFrameRow { track: 1, idx: 2 }),
        ];
        for e in &all {
            assert_eq!(e.reissue().to_string(), e.to_string());
        }
        let open = [
            crate::OpenError::Empty,
            crate::OpenError::AccessDenied,
            crate::OpenError::NotFound,
            crate::OpenError::Unrecognized,
            crate::OpenError::NoVideo,
            crate::OpenError::Io(IoError::Os(std::io::Error::other("os"))),
            crate::OpenError::Workspace(StoreError::WriterStopped),
            crate::OpenError::Abandoned,
            crate::OpenError::AnalysisSettings(ma_tr101290::TrConfigError::ZeroDuration {
                field: "pat_interval",
            }),
        ];
        for e in &open {
            let copy = e.reissue();
            assert_eq!(copy.to_string(), e.to_string());
            assert_eq!(copy.message_id(), e.message_id());
        }
        assert!(matches!(
            missing(3, 4),
            Stop::Failed(CheckError::MissingEntry {
                track: 3,
                decode_idx: 4
            })
        ));
    }
}
