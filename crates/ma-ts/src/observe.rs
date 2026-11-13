//! Point d'extension par paquet (spec M3 §6) : des observateurs ([`PacketObserver`]) reçoivent
//! chaque événement du scanner ([`ScanEvent`]) avec l'instant d'arrivée d'une horloge unique
//! ([`ArrivalClock`]), dans la passe d'indexation ([`crate::spawn_index_observed`],
//! [`crate::TsFile::start_observed`]) ou dans une passe d'observation seule ([`observe`],
//! réanalyse sur un index complet). Les deux passes appellent le **même** code d'observation
//! (`Observers`) : horloge mise à jour par chaque PCR, puis chaque observateur dans l'ordre.
//!
//! # Contrat d'une passe
//!
//! - `event` : chaque événement, dans l'ordre du fichier ; dans la passe d'indexation, après son
//!   traitement par l'indexeur (la structure et l'index publiés en tiennent déjà compte).
//! - `publish` : après chaque publication de l'index, au moins toutes les `publish_every`
//!   (`IndexOptions`) ; le test a lieu à chaque bloc lu et tous les [`PUBLISH_CHECK_PACKETS`]
//!   créneaux.
//! - `finish` : fin de passe allée au bout, tout l'index publié ; rien d'autre ensuite.
//! - `abort` (C10) : passe interrompue (annulation, lecture, base, contrôle de fin, ou échec d'un
//!   observateur) ; rien d'autre ensuite. Sur une annulation ou une erreur de lecture, un dernier
//!   `publish` (au mieux, erreurs ignorées) le précède, comme la publication au mieux de
//!   l'indexeur.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use ma_core::{Message, MessageSink};
use ma_io::{IoError, ReadAt};
use ma_store::{RunStatus, StoreError};

use crate::clock::ArrivalClock;
use crate::index::{Guarded, IndexError, IndexOptions, TsIndex};
use crate::scan::{PacketScanner, ScanEvent};

/// Nombre de créneaux entre deux tests de publication et d'annulation, en plus du test à chaque
/// bloc lu : « au moins une fois par seconde » même quand un bloc de 4 Mio est long à lire.
pub const PUBLISH_CHECK_PACKETS: u64 = 4_096;

/// `observe` sur un index qui n'est pas complet.
const INCOMPLETE: IoError = IoError::InvalidData("observe-incomplete-index");

/// Image courante d'une position ([`TsIndex::frame_at`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameLookup {
    /// `decode_idx` de l'image de la vidéo de référence du programme.
    Frame(u32),
    /// Position antérieure au début de la 1re image.
    BeforeFirst,
    /// Programme sans vidéo de référence (PMT connue sans vidéo indexée, ou tout publié).
    NoVideo,
    /// Pas encore décidable : vidéo du programme pas encore connue, ou aucune image publiée ne
    /// commence après la position.
    Pending,
}

/// Observateur d'une passe sur les paquets (voir la documentation du module).
pub trait PacketObserver: Send {
    /// Chaque événement du scanner, après son traitement par l'indexeur ; `arrival` de l'horloge
    /// de la passe.
    fn event(&mut self, ev: &ScanEvent<'_>, arrival: Option<i64>);

    /// Après chaque publication de l'index (au moins toutes les `publish_every`).
    ///
    /// # Errors
    /// Celles de la base : elles arrêtent la passe (`IndexError::Store`).
    fn publish(&mut self, index: &TsIndex, done: u64) -> Result<(), StoreError>;

    /// Fin de passe allée au bout, tout l'index publié.
    ///
    /// # Errors
    /// Celles de la base : elles arrêtent la passe (`IndexError::Store`).
    fn finish(&mut self, index: &TsIndex, end: u64) -> Result<(), StoreError>;

    /// Passe interrompue (C10) : `Cancelled` sur une annulation, `Failed` sinon. L'observateur
    /// écrit ses résultats partiels et clôt son analyse.
    fn abort(&mut self, status: RunStatus);
}

/// Offset d'un événement : celui du créneau, ou du 1er octet perdu d'une reprise.
fn event_offset(ev: &ScanEvent<'_>) -> u64 {
    match ev {
        ScanEvent::Packet(p) => p.offset,
        ScanEvent::BadSync { offset, .. } | ScanEvent::BadAdaptation { offset, .. } => *offset,
        ScanEvent::Resync { lost, .. } => *lost,
    }
}

/// État de l'analyse d'une passe interrompue par `e`.
pub(crate) fn status_of(e: &IndexError) -> RunStatus {
    match e {
        IndexError::Cancelled => RunStatus::Cancelled,
        IndexError::Io(_) | IndexError::Store(_) => RunStatus::Failed,
    }
}

/// Observateurs d'une passe et leur horloge : seul code d'observation, commun aux deux passes.
pub(crate) struct Observers<'a> {
    list: &'a mut [Box<dyn PacketObserver>],
    clock: ArrivalClock,
    /// `finish` ou `abort` déjà appelé.
    ended: bool,
}

impl<'a> Observers<'a> {
    pub(crate) fn new(list: &'a mut [Box<dyn PacketObserver>]) -> Self {
        Observers {
            list,
            clock: ArrivalClock::new(),
            ended: false,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Un événement : l'horloge prend le PCR du paquet, puis chaque observateur reçoit
    /// l'événement et son arrivée. Sans observateur, rien n'est calculé.
    pub(crate) fn event(&mut self, ev: &ScanEvent<'_>) {
        if self.list.is_empty() {
            return;
        }
        if let ScanEvent::Packet(p) = ev
            && let Some(af) = p.packet.adaptation
            && let Some(pcr) = af.pcr
        {
            self.clock
                .see(p.packet.header.pid, p.offset, pcr, af.discontinuity);
        }
        let arrival = self.clock.arrival(event_offset(ev));
        for o in self.list.iter_mut() {
            o.event(ev, arrival);
        }
    }

    pub(crate) fn publish(&mut self, index: &TsIndex, done: u64) -> Result<(), StoreError> {
        for o in self.list.iter_mut() {
            o.publish(index, done)?;
        }
        Ok(())
    }

    /// Fin de passe ; sur l'échec d'un observateur, lui et les suivants reçoivent `abort(Failed)`.
    pub(crate) fn finish(&mut self, index: &TsIndex, end: u64) -> Result<(), StoreError> {
        self.ended = true;
        for i in 0..self.list.len() {
            if let Err(e) = self.list[i].finish(index, end) {
                for o in &mut self.list[i..] {
                    o.abort(RunStatus::Failed);
                }
                return Err(e);
            }
        }
        Ok(())
    }

    /// Passe interrompue : `abort` de chaque observateur, une seule fois, jamais après `finish`.
    pub(crate) fn abort(&mut self, status: RunStatus) {
        if !self.ended {
            self.ended = true;
            for o in self.list.iter_mut() {
                o.abort(status);
            }
        }
    }
}

/// Puits de la passe d'observation : les messages du scanner (`ts-resync`,
/// `ts-adaptation-length`…) existent déjà, émis par l'indexation ; ils sont jetés (C33).
struct Discard;

impl MessageSink for Discard {
    fn push(&mut self, _: Message) {}
}

/// Passe d'observation seule (réanalyse) : scanner, horloge, observateurs ; aucun indexeur.
/// Exige un index complet (`index.progress().complete`), que les observateurs consultent.
///
/// Même ordre que la passe d'indexation : `event` pour chaque événement ; tous les blocs de
/// `opts.chunk_size` octets et tous les [`PUBLISH_CHECK_PACKETS`] créneaux, test de la base
/// supprimée, de `cancel` et de l'horloge de publication (`publish` des observateurs et
/// `progress(octets lus)` toutes les `opts.publish_every`) ; en fin de fichier, `finish` puis
/// `progress(src.len())`. Les messages du scanner sont jetés (C33).
///
/// # Errors
/// `Io(InvalidData("observe-incomplete-index"))` si l'index n'est pas complet ; `Cancelled` si
/// `cancel` passe à vrai ; `Io` si la source échoue ou est tronquée ; `Store` si la base est
/// supprimée ou si un observateur échoue. Sur toute erreur, chaque observateur reçoit `abort`.
pub fn observe(
    src: &dyn ReadAt,
    start: u64,
    index: &TsIndex,
    observers: &mut [Box<dyn PacketObserver>],
    opts: &IndexOptions,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64),
) -> Result<(), IndexError> {
    let mut obs = Observers::new(observers);
    let r = observe_pass(src, start, index, &mut obs, opts, cancel, progress);
    if let Err(e) = &r {
        obs.abort(status_of(e));
    }
    r
}

fn observe_pass(
    src: &dyn ReadAt,
    start: u64,
    index: &TsIndex,
    obs: &mut Observers<'_>,
    opts: &IndexOptions,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64),
) -> Result<(), IndexError> {
    if !index.progress().complete {
        return Err(IndexError::Io(INCOMPLETE));
    }
    let guarded = Guarded::new(src);
    let format = index.format();
    let mut scanner = PacketScanner::new(&guarded, format, start, None).with_block(opts.chunk_size);
    let mut sink = Discard;
    let step = opts.chunk_size.max(1) as u64;
    let mut next_check = start;
    let mut since_check = 0u64;
    let mut last_publish = Instant::now();
    let mut done = start;
    // Arrêt sur annulation ou lecture : dernière publication au mieux, puis l'erreur.
    let halt = |obs: &mut Observers<'_>, progress: &mut dyn FnMut(u64), done: u64, e| {
        let _ = obs.publish(index, done);
        progress(done);
        e
    };
    loop {
        if done >= next_check || since_check >= PUBLISH_CHECK_PACKETS {
            if done >= next_check {
                next_check = done + step;
            }
            since_check = 0;
            if index.store().is_discarded() {
                return Err(IndexError::Store(StoreError::Discarded));
            }
            if cancel.load(Ordering::Relaxed) {
                return Err(halt(obs, progress, done, IndexError::Cancelled));
            }
            if last_publish.elapsed() >= opts.publish_every {
                obs.publish(index, done)?;
                progress(done);
                last_publish = Instant::now();
            }
        }
        match scanner.next_event(&mut sink) {
            Ok(Some(ev)) => {
                since_check += 1;
                if let ScanEvent::Packet(p) = &ev {
                    done = p.offset + format.tail() as u64;
                }
                obs.event(&ev);
            }
            Ok(None) => break,
            Err(e) => return Err(halt(obs, progress, done, IndexError::Io(e))),
        }
    }
    if let Some(e) = guarded.take_failure() {
        return Err(halt(obs, progress, done, IndexError::Io(e)));
    }
    obs.finish(index, src.len())?;
    progress(src.len());
    Ok(())
}
