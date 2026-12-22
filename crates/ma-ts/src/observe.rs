//! Point d'extension par paquet (spec M3 §6) : des observateurs ([`PacketObserver`]) reçoivent
//! chaque événement du scanner ([`ScanEvent`]) avec l'instant d'arrivée d'une horloge unique
//! ([`ArrivalClock`]), dans la passe d'indexation ([`crate::spawn_index_observed`],
//! [`crate::TsFile::start_observed`]) ou dans une passe d'observation seule ([`observe`],
//! réanalyse sur un index complet). Les deux passes appellent le **même** code d'observation
//! (`Observers`) : horloge mise à jour par chaque PCR, puis chaque observateur dans l'ordre ; et
//! la même cadence de contrôle (`Checks`).
//!
//! # Contrat d'une passe
//!
//! - `event` : chaque événement, dans l'ordre du fichier ; dans la passe d'indexation, après son
//!   traitement par l'indexeur (la structure et l'index publiés en tiennent déjà compte).
//! - `publish` : après chaque publication de l'index, au moins toutes les `publish_every`
//!   (`IndexOptions`) ; le test a lieu à chaque bloc lu et tous les [`PUBLISH_CHECK_PACKETS`]
//!   créneaux.
//! - `finish` : fin de passe allée au bout, tout l'index publié ; rien d'autre ensuite.
//! - `abort` (C10) : passe interrompue (annulation, lecture, base, contrôle de fin, panique du
//!   fil, fil qui n'a pas pu démarrer), ou échec de l'observateur lui-même ; rien d'autre
//!   ensuite. Sur une annulation ou une erreur de lecture, un dernier `publish` (au mieux) le
//!   précède, comme la publication au mieux de l'indexeur.
//! - **Isolement** : l'erreur d'un observateur (`publish`, `finish`) ne touche que lui : il reçoit
//!   `abort(Failed)` et plus rien ensuite ; l'indexation et les autres observateurs continuent
//!   (la navigation passe avant l'analyse).

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ma_core::{DiscCursor, Message, MessageSink};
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
    /// `decode_idx` de l'image de la vidéo par défaut du programme.
    Frame(u32),
    /// Position antérieure au début de la 1re image.
    BeforeFirst,
    /// Programme sans vidéo par défaut : PMT connue sans flux vidéo analysé, ou tout publié.
    NoVideo,
    /// Pas encore décidable : vidéo du programme pas encore connue, ou aucune image publiée ne
    /// commence après la position.
    Pending,
}

/// Observateur d'une passe sur les paquets (voir la documentation du module).
///
/// Contrat d'erreur : une erreur rendue par `publish` ou `finish` **isole** l'observateur (il
/// reçoit aussitôt `abort(Failed)`, puis plus aucun appel) sans arrêter la passe : l'index est
/// publié jusqu'au bout et les autres observateurs continuent. `abort` ne doit pas paniquer (il
/// peut être appelé pendant le déroulement d'une panique du fil).
pub trait PacketObserver: Send {
    /// Chaque événement du scanner, après son traitement par l'indexeur ; `arrival` de l'horloge
    /// de la passe.
    fn event(&mut self, ev: &ScanEvent<'_>, arrival: Option<i64>);

    /// Avant chaque événement : PID de référence de l'horloge et temps des PCR de son dernier
    /// PCR ([`crate::ArrivalClock::reference_time`]). Par défaut, ignoré.
    ///
    /// **Un observateur qui en enveloppe un autre doit le lui transmettre** (comme `event`) :
    /// la méthode par défaut l'ignore sans erreur, et l'observateur enveloppé perdrait alors,
    /// en silence, ce qui en dépend (la confirmation anticipée du 2.3a d'un PID de PCR qui n'est
    /// pas la référence, donnée seulement à son PCR suivant ou à la fin).
    fn reference_time(&mut self, _time: Option<(u16, i64)>) {}

    /// Point de contrôle **déterministe** : à chaque bloc de `chunk_size` octets et tous les
    /// [`PUBLISH_CHECK_PACKETS`] créneaux (cadence de données, jamais d'horloge), avant
    /// l'éventuelle publication. Par défaut, rien. Ce que l'index y montre n'est déterministe que
    /// s'il est complet (passe `observe`) : pendant l'indexation, sa publication suit l'horloge.
    ///
    /// **Un observateur qui en enveloppe un autre doit le lui transmettre** (comme `event`).
    ///
    /// # Errors
    /// Celles de la base : l'observateur est isolé (`abort(Failed)`), la passe continue.
    fn checkpoint(&mut self, _index: &TsIndex, _done: u64) -> Result<(), StoreError> {
        Ok(())
    }

    /// Après chaque publication de l'index (au moins toutes les `publish_every`).
    ///
    /// # Errors
    /// Celles de la base : l'observateur est isolé (`abort(Failed)`), la passe continue.
    fn publish(&mut self, index: &TsIndex, done: u64) -> Result<(), StoreError>;

    /// Fin de passe allée au bout, tout l'index publié.
    ///
    /// # Errors
    /// Celles de la base : l'observateur reçoit `abort(Failed)`, la passe se termine normalement.
    fn finish(&mut self, index: &TsIndex, end: u64) -> Result<(), StoreError>;

    /// Passe interrompue ou observateur en échec (C10) : `Cancelled` sur une annulation, `Failed`
    /// sinon. L'observateur écrit ses résultats partiels et clôt son analyse.
    fn abort(&mut self, status: RunStatus);

    /// L'observateur reçoit les événements du scanner (`event`, `reference_time`). Faux : il ne
    /// suit que les points de contrôle, les publications et la fin de passe (garde de l'espace
    /// de travail, messages d'une source segmentée) ; une passe dont aucun observateur ne veut
    /// les événements ne calcule pas l'horloge d'arrivée. Défaut : vrai.
    fn wants_events(&self) -> bool {
        true
    }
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
///
/// Chaque observateur est « ouvert » jusqu'à son `finish`, son `abort` ou son échec. Au `Drop`,
/// un observateur encore ouvert (panique du fil, sortie imprévue) reçoit `abort(Failed)`.
pub(crate) struct Observers<'a> {
    list: &'a mut [Box<dyn PacketObserver>],
    clock: ArrivalClock,
    open: Vec<bool>,
    /// Observateurs qui veulent les événements ([`PacketObserver::wants_events`]).
    wants: Vec<bool>,
    /// L'un au moins les veut.
    events: bool,
    /// Discontinuités déclarées (`IndexOptions::discontinuities`) : le PCR suivant de chaque PID
    /// de PCR est lu par l'horloge comme s'il portait `discontinuity_indicator`.
    disc: DiscCursor,
}

impl<'a> Observers<'a> {
    pub(crate) fn new(list: &'a mut [Box<dyn PacketObserver>], opts: &IndexOptions) -> Self {
        let open = vec![true; list.len()];
        let wants: Vec<bool> = list.iter().map(|o| o.wants_events()).collect();
        let events = wants.contains(&true);
        Observers {
            list,
            clock: ArrivalClock::new(),
            open,
            wants,
            events,
            disc: opts.discontinuities.cursor(),
        }
    }

    /// Un observateur au moins veut les événements du scanner.
    pub(crate) fn wants_events(&self) -> bool {
        self.events
    }

    /// Un événement : l'horloge prend le PCR du paquet, puis chaque observateur ouvert qui veut
    /// les événements le reçoit avec son arrivée. Sans un tel observateur, rien n'est calculé.
    pub(crate) fn event(&mut self, ev: &ScanEvent<'_>) {
        if !self.events {
            return;
        }
        if !matches!(ev, ScanEvent::Resync { .. }) && self.disc.hit(event_offset(ev)) {
            self.clock.declare(event_offset(ev));
        }
        if let ScanEvent::Packet(p) = ev
            && let Some(af) = p.packet.adaptation
            && let Some(pcr) = af.pcr
        {
            self.clock
                .see(p.packet.header.pid, p.offset, pcr, af.discontinuity);
        }
        let arrival = self.clock.arrival(event_offset(ev));
        let reference = self.clock.reference_time();
        for ((o, open), wants) in self.list.iter_mut().zip(&self.open).zip(&self.wants) {
            if *open && *wants {
                o.reference_time(reference);
                o.event(ev, arrival);
            }
        }
    }

    /// `checkpoint` de chaque observateur ouvert ; un observateur en échec est isolé.
    pub(crate) fn checkpoint(&mut self, index: &TsIndex, done: u64) {
        for (o, open) in self.list.iter_mut().zip(&mut self.open) {
            if *open && o.checkpoint(index, done).is_err() {
                *open = false;
                o.abort(RunStatus::Failed);
            }
        }
    }

    /// `publish` de chaque observateur ouvert ; un observateur en échec est isolé.
    pub(crate) fn publish(&mut self, index: &TsIndex, done: u64) {
        for (o, open) in self.list.iter_mut().zip(&mut self.open) {
            if *open && o.publish(index, done).is_err() {
                *open = false;
                o.abort(RunStatus::Failed);
            }
        }
    }

    /// Fin de passe : `finish` de chaque observateur ouvert ; `abort(Failed)` pour celui qui
    /// échoue.
    pub(crate) fn finish(&mut self, index: &TsIndex, end: u64) {
        for (o, open) in self.list.iter_mut().zip(&mut self.open) {
            if std::mem::replace(open, false) && o.finish(index, end).is_err() {
                o.abort(RunStatus::Failed);
            }
        }
    }

    /// Passe interrompue : `abort` de chaque observateur encore ouvert, une seule fois.
    pub(crate) fn abort(&mut self, status: RunStatus) {
        for (o, open) in self.list.iter_mut().zip(&mut self.open) {
            if std::mem::replace(open, false) {
                o.abort(status);
            }
        }
    }
}

impl Drop for Observers<'_> {
    fn drop(&mut self) {
        self.abort(RunStatus::Failed);
    }
}

/// Observateurs d'une passe pas encore commencée (fil `ma-index`) : s'ils sont lâchés sans avoir
/// servi (le fil n'a pas pu démarrer), chacun reçoit `abort(Failed)`.
pub(crate) struct PendingObservers(pub(crate) Vec<Box<dyn PacketObserver>>);

impl PendingObservers {
    /// Prend la liste pour la passe : ce garde n'en est plus responsable.
    pub(crate) fn take(&mut self) -> Vec<Box<dyn PacketObserver>> {
        std::mem::take(&mut self.0)
    }
}

impl Drop for PendingObservers {
    fn drop(&mut self) {
        for o in &mut self.0 {
            o.abort(RunStatus::Failed);
        }
    }
}

/// Cadence de contrôle commune aux deux passes : test à chaque bloc de `chunk_size` octets et
/// tous les [`PUBLISH_CHECK_PACKETS`] créneaux ; publication toutes les `publish_every`.
pub(crate) struct Checks {
    step: u64,
    next_check: u64,
    since_check: u64,
    last_publish: Instant,
    publish_every: Duration,
}

impl Checks {
    pub(crate) fn new(start: u64, opts: &IndexOptions) -> Self {
        Checks {
            step: opts.chunk_size.max(1) as u64,
            next_check: start,
            since_check: 0,
            last_publish: Instant::now(),
            publish_every: opts.publish_every,
        }
    }

    /// Un créneau de plus.
    pub(crate) fn slot(&mut self) {
        self.since_check += 1;
    }

    /// Vrai si les tests (base, annulation, publication) sont dus à la position `done`.
    pub(crate) fn due(&mut self, done: u64) -> bool {
        let block = done >= self.next_check;
        if !block && self.since_check < PUBLISH_CHECK_PACKETS {
            return false;
        }
        if block {
            self.next_check = done + self.step;
        }
        self.since_check = 0;
        true
    }

    /// Vrai si une publication est due (l'horloge repart alors).
    pub(crate) fn publish_due(&mut self) -> bool {
        if self.last_publish.elapsed() >= self.publish_every {
            self.last_publish = Instant::now();
            return true;
        }
        false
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
/// `progress(src.len())`. Les messages du scanner sont jetés (C33). Un observateur en échec est
/// isolé (voir [`PacketObserver`]) ; la passe continue.
///
/// # Errors
/// `Io(InvalidData("observe-incomplete-index"))` si l'index n'est pas complet ; `Cancelled` si
/// `cancel` passe à vrai ; `Io` si la source échoue ou est tronquée ; `Store` si la base est
/// supprimée. Sur toute erreur, chaque observateur encore ouvert reçoit `abort`.
pub fn observe(
    src: &dyn ReadAt,
    start: u64,
    index: &TsIndex,
    observers: &mut [Box<dyn PacketObserver>],
    opts: &IndexOptions,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64),
) -> Result<(), IndexError> {
    let mut obs = Observers::new(observers, opts);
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
    let mut checks = Checks::new(start, opts);
    let mut done = start;
    // Arrêt sur annulation ou lecture : dernière publication au mieux, puis l'erreur.
    let halt = |obs: &mut Observers<'_>, progress: &mut dyn FnMut(u64), done: u64, e| {
        obs.publish(index, done);
        progress(done);
        e
    };
    loop {
        if checks.due(done) {
            if index.store().is_discarded() {
                return Err(IndexError::Store(StoreError::Discarded));
            }
            if cancel.load(Ordering::Relaxed) {
                return Err(halt(obs, progress, done, IndexError::Cancelled));
            }
            obs.checkpoint(index, done);
            if checks.publish_due() {
                obs.publish(index, done);
                progress(done);
            }
        }
        let failed = match scanner.next_event(&mut sink) {
            Ok(Some(ev)) => {
                checks.slot();
                if let ScanEvent::Packet(p) = &ev {
                    done = p.offset + format.tail() as u64;
                }
                obs.event(&ev);
                continue;
            }
            Ok(None) => match guarded.take_failure() {
                None => break,
                Some(f) => f,
            },
            Err(e) => (guarded.take_failed_at().unwrap_or(done), e),
        };
        // Lecture en échec : reprise comme l'indexeur (segment perdu sauté), sinon arrêt.
        match guarded.resume(failed.0, &failed.1) {
            Some(at) => scanner.restart(at),
            None => return Err(halt(obs, progress, done, IndexError::Io(failed.1))),
        }
    }
    obs.finish(index, src.len());
    progress(src.len());
    Ok(())
}
