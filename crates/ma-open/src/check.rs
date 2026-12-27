//! Contrôle de syntaxe d'un fichier ([`SyntaxAnalysis`]) : lancé avec l'indexation
//! (`Launch::WithIndex`, messages de l'indexation dans l'analyse `RunKind::Syntax` ouverte au
//! lancement, F8) ou à la demande ([`SyntaxAnalysis::check`]).
//!
//! Le contrôle (fil `ma-syntax`) attend la fin de l'indexation (attente annulable, sans sondage :
//! fin de passe notifiée par l'indexeur, tranches de [`WAIT_SLICE`]), puis, pour
//! chaque piste vidéo, relit les entrées de l'index dans l'ordre de décodage et pousse leurs
//! octets dans un découpeur neuf `framer_with(codec, Full)`, par morceaux de 512 octets comme
//! l'indexation d'un ES brut. Une entrée d'ES brut est relue par blocs de 1 Mio : sa taille
//! n'est pas bornée (zéros de fin d'un ES compris), pas plus qu'à l'indexation. Les fautes rendues passent par la même file que l'indexation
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
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use ma_conform::Enabled;
use ma_core::{AuReadError, Cause, Codec, Message, MessageSink};
use ma_es::{AuFramer, EsEvent, FramerOptions, SyntaxLevel};
use ma_io::{IoError, ReadAt};
use ma_store::{
    ReadLane, RunId, RunInfo, RunKind, RunReporter, RunStatus, Store, StoreError, StoreSink,
};
use ma_tr101290::Launch;
use ma_ts::{BytePos, EsMap, MAX_AU_BYTES, SyntaxEvents, TsSources, VideoIndex};

use crate::conform::{self, Conform, Origin, Place, Read, Skipped};
use crate::es_file::{ES_TRACK, EsAuSource, read_full};
use crate::syntax::{SyntaxAccess, SyntaxError, has_sets};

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
    /// Annulé ou en échec : images `[0, done_to)` contrôlées, résultats partiels.
    Stopped { done_to: u32 },
}

/// Fichier contrôlé : index, lecture directe (jamais le cache de navigation).
#[derive(Clone)]
enum Target {
    Ts {
        sources: TsSources,
        reader: Arc<dyn ReadAt>,
    },
    Es {
        source: EsAuSource,
        reader: Arc<dyn ReadAt>,
    },
}

/// Piste vidéo à contrôler.
struct Track {
    /// Identifiant de piste (PID en TS, `ES_TRACK` en ES brut).
    id: u32,
    codec: Codec,
    /// PID posé sur les messages (TS).
    pid: Option<u16>,
    entries: u32,
}

/// Entrée relue : position de chaque octet, cause de ses dégâts, fin dans le fichier.
enum Located {
    Ts(EsMap),
    Es { start: u64 },
}

struct Entry {
    located: Located,
    cause: Option<Cause>,
    /// Une perte a touché l'entrée, ou emporté des jeux de paramètres pas encore revenus : une faute
    /// lue ici peut venir d'elle.
    suspect: bool,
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
    /// Des jeux de paramètres ont pu être perdus ; vrai jusqu'à une entrée intacte qui les porte.
    stale: bool,
    /// Une entrée illisible est la cause de `stale` ; numéro du 1er paquet lu après elle.
    unread: bool,
    resumed_at: Option<u64>,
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
enum Stop {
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
            e @ (SyntaxError::UnknownFrame | SyntaxError::NotCommitted) => {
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
    fn store(&self) -> &Arc<Store> {
        match self {
            Target::Ts { sources, .. } => sources.index().store(),
            Target::Es { source, .. } => source.index().store(),
        }
    }

    fn len(&self) -> u64 {
        match self {
            Target::Ts { sources, .. } => sources.index().progress().bytes_total,
            Target::Es { source, .. } => source.index().progress().bytes_total,
        }
    }

    /// Fin de la passe d'indexation, attendue au plus `timeout` (notifiée par l'indexeur).
    fn wait_pass_end(&self, timeout: Duration) -> bool {
        match self {
            Target::Ts { sources, .. } => sources.index().wait_pass_end(timeout),
            Target::Es { source, .. } => source.index().wait_pass_end(timeout),
        }
    }

    fn pass_ended(&self) -> bool {
        match self {
            Target::Ts { sources, .. } => sources.index().pass_ended(),
            Target::Es { source, .. } => source.index().pass_ended(),
        }
    }

    /// Index complet (`Some(true)`), en cours (`Some(false)`), ou passe finie sans index
    /// complet (`None`, définitif). La fin de passe est lue avant `complete` (posée après lui).
    fn indexed(&self) -> Option<bool> {
        let ended = self.pass_ended();
        let complete = match self {
            Target::Ts { sources, .. } => sources.index().progress().complete,
            Target::Es { source, .. } => source.index().progress().complete,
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
                        pid: Some(pid),
                        entries: index.with_video(pid, VideoIndex::published).unwrap_or(0),
                    })
                    .collect()
            }
            Target::Es { source, .. } => vec![Track {
                id: ES_TRACK,
                codec: source.index().codec(),
                pid: None,
                entries: source.index().published(),
            }],
        }
    }

    /// Accès de fond aux faits de la piste (jamais le cache de navigation).
    fn access(&self, t: &Track) -> Option<SyntaxAccess> {
        let store = Arc::clone(self.store());
        Some(match self {
            Target::Ts { sources, reader } => {
                SyntaxAccess::ts(sources.source(t.pid?)?, store).background(Arc::clone(reader))
            }
            Target::Es { source, reader } => {
                SyntaxAccess::es(source.clone(), t.id, store).background(Arc::clone(reader))
            }
        })
    }

    /// 1res entrées des bases de temps de la piste, sauf la 1re.
    fn bases(&self, t: &Track) -> Vec<u32> {
        match (self, t.pid) {
            (Target::Ts { sources, .. }, Some(pid)) => {
                let all = sources.index().segments(pid);
                all.iter().skip(1).map(|s| s.first_decode_idx).collect()
            }
            _ => Vec::new(),
        }
    }

    /// Position de l'entrée `i` de la piste.
    fn place(&self, t: &Track, i: u32) -> Result<Place, SyntaxError> {
        let lane = ReadLane::Analysis;
        match (self, t.pid) {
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
        let (Target::Ts { sources, .. }, Some(pid)) = (self, t.pid) else {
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
    /// toujours celui de l'index ; seul un fichier perdu ou modifié arrête le contrôle.
    fn feed(
        &self,
        p: &mut TrackPass<'_>,
        i: u32,
        buf: &mut Vec<u8>,
        stopped: &dyn Fn() -> Result<(), Stop>,
    ) -> Result<Fed, Stop> {
        match self {
            Target::Ts { sources, reader } => feed_ts(sources, &**reader, p, i, buf),
            Target::Es { source, reader } => feed_es(source, &**reader, p, i, buf, stopped),
        }
    }
}

/// [`Target::feed`] d'un TS.
fn feed_ts(
    sources: &TsSources,
    reader: &dyn ReadAt,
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
    };
    let mut map = EsMap::default();
    match index.read_entry(reader, pid, &au, buf, &mut map) {
        Ok(()) => {}
        Err(IoError::InvalidData(_)) => {
            // Le contenu n'est plus celui de l'index : fichier réécrit ?
            if let Some(s) = sources.source(pid) {
                s.check_file()?;
            }
            p.stale = true;
            (p.unread, p.resumed_at) = (true, None);
            return Ok(fed);
        }
        Err(e) => return Err(e.into()),
    }
    // Une perte entre deux entrées n'endommage que la 1re, alors qu'elle a pu emporter
    // les premières unités de la 2e. Une entrée que l'indexation a écartée, ou d'un PID que la PMT ne
    // déclarait plus, n'est pas dans l'index.
    let lost = au.damaged
        || p.before
            .as_ref()
            .is_some_and(|b| b.damaged || index.video_dropped_between(pid, b.start, start));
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
    let entry = Entry {
        located: Located::Es { start: au.start },
        cause: None,
        suspect: p.stale,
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
    p.stale &= lost || !(keep && has_sets(p.track.codec, buf));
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
    })
}

fn missing(track: u32, decode_idx: u32) -> Stop {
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
}

impl TrackCheck {
    fn new(t: &Track) -> TrackCheck {
        TrackCheck {
            framer: ma_es::framer_with(
                t.codec,
                FramerOptions {
                    syntax: SyntaxLevel::Full,
                },
            ),
            events: SyntaxEvents::new(t.codec, t.id, t.pid),
            pushed: VecDeque::new(),
            next_attach: 0,
            attached: 0,
            total: 0,
            emitted: 0,
            out: Vec::new(),
            ev: Vec::new(),
            ready: Vec::new(),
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
            let new = self.events.take_messages().into_iter();
            self.ready.extend(new.map(|m| (m, suspect)));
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
    cancel: AtomicBool,
    phase: Mutex<Phase>,
    done: Condvar,
    failure: Mutex<Option<CheckError>>,
    options: CheckOptions,
    board: Mutex<Board>,
}

/// Avancement par piste, et ordre demandé.
struct Board {
    /// Dans l'ordre des pistes ; vide avant la fin de l'indexation.
    tracks: Vec<(u32, CheckState)>,
    /// Piste à prendre dès que celle en cours est finie.
    preferred: Option<u32>,
}

impl Board {
    /// Rang de la prochaine piste à contrôler : la préférée si elle attend, sinon la 1re en attente.
    fn take_next(&mut self) -> Option<usize> {
        let preferred = self.preferred.take();
        let waiting = |t: &(u32, CheckState)| t.1 == CheckState::Waiting;
        let next = self
            .tracks
            .iter()
            .position(|t| Some(t.0) == preferred && waiting(t))
            .or_else(|| self.tracks.iter().position(waiting))?;
        self.tracks[next].1 = CheckState::Running { done_to: 0 };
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
            cancel: AtomicBool::new(false),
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
        lock(&self.board).tracks[rank].1 = state;
    }

    /// État de la piste `id` ; `None` : pas encore connue du contrôle.
    fn state(&self, id: u32) -> Option<CheckState> {
        let found = lock(&self.board).tracks.iter().find(|t| t.0 == id)?.1;
        Some(match found {
            CheckState::Running { done_to } if self.stopped() => CheckState::Stopped { done_to },
            CheckState::Waiting if self.stopped() => CheckState::Stopped { done_to: 0 },
            _ => found,
        })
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

    /// Contrôle du TS de `sources`, relu par `reader` (lecture directe).
    pub(crate) fn ts(
        launch: Launch,
        sources: TsSources,
        reader: Arc<dyn ReadAt>,
    ) -> SyntaxAnalysis {
        SyntaxAnalysis::new(launch, Target::Ts { sources, reader })
    }

    /// Contrôle de l'ES brut de `source`, relu par `reader` (lecture directe).
    pub(crate) fn es(
        launch: Launch,
        source: EsAuSource,
        reader: Arc<dyn ReadAt>,
    ) -> SyntaxAnalysis {
        SyntaxAnalysis::new(launch, Target::Es { source, reader })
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
                let status = run_check(&target, &store, &thread_job);
                thread_job.finish(status);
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
        let Some(job) = lock(&self.job).clone() else {
            return CheckState::Waiting;
        };
        if let Some(s) = job.state(video) {
            return s;
        }
        // Arrêté avant de connaître les pistes.
        if job.stopped() && self.target.tracks().iter().any(|t| t.id == video) {
            return CheckState::Stopped { done_to: 0 };
        }
        CheckState::Waiting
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
    lock(&job.board).tracks = tracks.iter().map(|t| (t.id, CheckState::Waiting)).collect();
    let mut walk = Walk {
        target,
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
        walk.track(k, rank, &tracks[rank], sink)?;
        // « Fini » se lit avec tous ses résultats.
        sink.flush()?;
        job.set_state(rank, CheckState::Done);
    }
    Ok(())
}

/// Parcours des pistes.
struct Walk<'a> {
    target: &'a Target,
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
    /// Contrôle la piste `t` (rang `rank`), la `k`-ième à passer.
    fn track(&mut self, k: u64, rank: usize, t: &Track, sink: &mut StoreSink) -> Result<(), Stop> {
        let cancel = || (self.stopped)().is_err();
        let conform = match self.job.options.conformance {
            Some(e) => self
                .target
                .access(t)
                .map(|a| Conform::new(a, (t.id, t.pid), e, &cancel))
                .transpose()?,
            None => None,
        };
        let mut p = TrackPass {
            track: t,
            check: TrackCheck::new(t),
            conform,
            before: None,
            bases: self.target.bases(t),
            skipped: Skipped::default(),
            stale: false,
            unread: false,
            resumed_at: None,
        };
        let r = self.entries(k, rank, &mut p, sink);
        if r.is_err()
            && let Some(c) = &mut p.conform
        {
            c.stop(sink);
        }
        r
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
            cancel: &|| stopped().is_err(),
        };
        for i in 0..t.entries {
            stopped()?;
            let fed = target.feed(p, i, &mut self.buf, stopped)?;
            match (&mut p.conform, &fed.read) {
                (Some(c), Some(read)) => c.entry(i, read, &self.buf, &from, sink)?,
                (Some(c), None) => c.skip(i, fed.place, &from, sink)?,
                (None, None) if t.pid.is_some() => p.skipped.add(i, fed.place),
                (None, _) => {}
            }
            p.check.drain(p.conform.as_ref(), sink);
            self.job
                .set_state(rank, CheckState::Running { done_to: i + 1 });
            self.progress(k, fed.end.min(self.len))?;
        }
        p.check.finish(t.entries);
        p.check.drain(p.conform.as_ref(), sink);
        if let Some(c) = &mut p.conform {
            c.finish(from.place, sink)?;
        }
        if let Some(m) = p.skipped.message(t.pid) {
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
        let sa = SyntaxAnalysis::ts(Launch::OnDemand, ts.sources(), Arc::new(reader));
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
