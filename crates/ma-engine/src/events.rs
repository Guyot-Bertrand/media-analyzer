//! Canal d'événements unique et borné (décision D6, spec §3.4).
//!
//! Deux parties sous un même verrou :
//! - les **derniers états**, une entrée par clé fusionnable (progression de l'indexation d'une
//!   session, état `Pending` ou `Running` d'une tâche) : une nouvelle valeur remplace l'ancienne ;
//! - la **file** des événements qui ne se fusionnent pas (changement d'état de session, qui peut
//!   porter une erreur ; fin de tâche ; message du cycle de vie…), rendus dans l'ordre d'émission.
//!
//! Les deux ensemble gardent au plus [`EVENT_QUEUE_CAP`] événements. Au-delà, tout est vidé et
//! remplacé par un seul [`Event::Resync`], rendu avant le reste : l'appelant relit alors `jobs()`,
//! `session()` et `lifecycle()`, qui gardent tout. La mémoire reste bornée même si personne ne lit,
//! et `emit` ne bloque jamais que le temps du verrou.
//!
//! Débit : une clé fusionnable n'est rendue qu'une fois par [`MIN_EVENT_INTERVAL`] ; sa dernière
//! valeur attend, elle n'est pas jetée.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::api::{Event, JobId, JobState, SessionId};

/// Événements gardés au plus, file et derniers états ensemble (au-delà : `Event::Resync`).
pub const EVENT_QUEUE_CAP: usize = 1_024;
/// Intervalle minimal entre deux rendus d'une même clé fusionnable (au plus 10 par seconde,
/// 02 §3.5).
pub const MIN_EVENT_INTERVAL: Duration = Duration::from_millis(100);

/// Clé de fusion. Les variantes fusionnables ajoutées plus tard ajoutent leur clé ici et dans
/// [`merge_key`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    Index(SessionId),
    Job(JobId),
}

/// Clé de fusion de l'événement ; `None` : il va en file.
fn merge_key(e: &Event) -> Option<Key> {
    match e {
        Event::IndexProgress { session, .. } => Some(Key::Index(*session)),
        Event::Job { job } if matches!(job.state, JobState::Pending | JobState::Running) => {
            Some(Key::Job(job.id))
        }
        Event::Session { .. } | Event::Job { .. } | Event::Lifecycle { .. } | Event::Resync => None,
    }
}

/// Dernier état gardé d'une clé.
struct Latest {
    event: Event,
    /// Ordre de dernière mise à jour.
    stamp: u64,
}

#[derive(Default)]
struct State {
    /// Débordement depuis la dernière lecture : `Event::Resync` sort avant tout le reste.
    resync: bool,
    queue: std::collections::VecDeque<Event>,
    latest: HashMap<Key, Latest>,
    /// Dernier rendu de chaque clé, purgé dès qu'il ne contraint plus le débit.
    sent: HashMap<Key, Instant>,
    next_stamp: u64,
    /// Récepteur lâché : plus rien n'est gardé.
    closed: bool,
}

impl State {
    fn pending(&self) -> usize {
        usize::from(self.resync) + self.queue.len() + self.latest.len()
    }

    /// Vide tout et le remplace par `Event::Resync` si un événement de plus dépasserait la borne.
    fn make_room(&mut self) {
        if self.queue.len() + self.latest.len() >= EVENT_QUEUE_CAP {
            self.queue.clear();
            self.latest.clear();
            self.resync = true;
        }
    }

    fn push(&mut self, e: Event) {
        if self.closed {
            return;
        }
        if let Some(key) = merge_key(&e) {
            let stamp = self.next_stamp;
            self.next_stamp += 1;
            if let Some(slot) = self.latest.get_mut(&key) {
                *slot = Latest { event: e, stamp };
            } else {
                self.make_room();
                self.latest.insert(key, Latest { event: e, stamp });
            }
            return;
        }
        // Une fin de tâche remplace la progression en attente de la même tâche.
        if let Event::Job { job } = &e {
            self.latest.remove(&Key::Job(job.id));
        }
        self.make_room();
        self.queue.push_back(e);
    }

    /// Prochain événement prêt à `now`, sinon l'instant où le premier dernier état le sera.
    fn take(&mut self, now: Instant) -> Result<Event, Option<Instant>> {
        if std::mem::take(&mut self.resync) {
            return Ok(Event::Resync);
        }
        if let Some(e) = self.queue.pop_front() {
            return Ok(e);
        }
        self.sent
            .retain(|_, at| now.duration_since(*at) < MIN_EVENT_INTERVAL);
        let ready_at = |key: &Key| {
            self.sent
                .get(key)
                .map_or(now, |at| *at + MIN_EVENT_INTERVAL)
        };
        let ready = self
            .latest
            .iter()
            .filter(|(key, _)| ready_at(key) <= now)
            .min_by_key(|(_, slot)| slot.stamp)
            .map(|(key, _)| *key);
        match ready {
            Some(key) => {
                let slot = self
                    .latest
                    .remove(&key)
                    .expect("clé trouvée sous le même verrou");
                self.sent.insert(key, now);
                Ok(slot.event)
            }
            None => Err(self.latest.keys().map(ready_at).min()),
        }
    }
}

struct Shared {
    state: Mutex<State>,
    ready: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        // Aucun invariant ne reste rompu au milieu d'une section : un verrou empoisonné se relit.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Émetteur du canal, tenu par le moteur.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "branché par le moteur (Tâche 11)")
)]
pub(crate) struct EventHub {
    shared: Arc<Shared>,
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "branché par le moteur (Tâche 11)")
)]
impl EventHub {
    pub fn new() -> (EventHub, EventReceiver) {
        let shared = Arc::new(Shared {
            state: Mutex::new(State::default()),
            ready: Condvar::new(),
        });
        (
            EventHub {
                shared: Arc::clone(&shared),
            },
            EventReceiver { shared },
        )
    }

    /// Fusionnable (clé donnée par l'événement) ou mis en file ; ne bloque jamais.
    pub fn emit(&self, e: Event) {
        self.shared.lock().push(e);
        self.shared.ready.notify_one();
    }

    /// Même compte que [`EventReceiver::pending`], vu de l'émetteur (récepteur lâché compris).
    pub fn pending(&self) -> usize {
        self.shared.lock().pending()
    }
}

/// Récepteur unique ; le lâcher n'arrête pas le moteur (les événements ne sont plus gardés).
pub struct EventReceiver {
    shared: Arc<Shared>,
}

impl EventReceiver {
    /// Prochain événement prêt, sans attendre.
    #[must_use]
    pub fn try_recv(&self) -> Option<Event> {
        self.shared.lock().take(Instant::now()).ok()
    }

    /// Prochain événement prêt, en attendant au plus `timeout`.
    #[must_use]
    pub fn recv_timeout(&self, timeout: Duration) -> Option<Event> {
        let deadline = Instant::now() + timeout;
        let mut state = self.shared.lock();
        loop {
            let now = Instant::now();
            let wake = match state.take(now) {
                Ok(e) => return Some(e),
                Err(ready_at) => ready_at.map_or(deadline, |at| at.min(deadline)),
            };
            if now >= deadline {
                return None;
            }
            state = self
                .shared
                .ready
                .wait_timeout(state, wake.saturating_duration_since(now))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Événements gardés (file et derniers états) : pour les tests et les mesures.
    #[must_use]
    pub fn pending(&self) -> usize {
        self.shared.lock().pending()
    }
}

impl Drop for EventReceiver {
    fn drop(&mut self) {
        let mut state = self.shared.lock();
        *state = State {
            closed: true,
            ..State::default()
        };
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::api::{
        ApiError, JobId, JobInfo, JobKind, JobState, Priority, SessionId, SessionState,
    };

    fn job(id: u64, state: JobState, progress: Option<f32>) -> Event {
        Event::Job {
            job: JobInfo {
                id: JobId(id),
                session: SessionId(1),
                kind: JobKind::Transport,
                priority: Priority::Background,
                state,
                progress,
                step: None,
                runs: Vec::new(),
                error: None,
            },
        }
    }

    fn progress_of(e: &Event) -> Option<f32> {
        match e {
            Event::Job { job } => job.progress,
            other => panic!("événement inattendu : {other:?}"),
        }
    }

    fn lifecycle(seq: u64) -> Event {
        use crate::api::{LifecycleMessage, MsgRef, Severity};
        Event::Lifecycle {
            message: LifecycleMessage {
                seq,
                severity: Severity::Info,
                message: MsgRef {
                    id: "settings-clamped".into(),
                    params: Vec::new(),
                },
            },
        }
    }

    fn drain(rx: &EventReceiver) -> Vec<Event> {
        std::iter::from_fn(|| rx.try_recv()).collect()
    }

    #[test]
    fn progress_of_one_job_is_merged() {
        let (hub, rx) = EventHub::new();
        for i in 0..10_000_u16 {
            hub.emit(job(7, JobState::Running, Some(f32::from(i) / 10_000.0)));
        }
        assert_eq!(rx.pending(), 1);
        let e = rx.try_recv().expect("une progression");
        assert_eq!(progress_of(&e), Some(9_999.0 / 10_000.0));
        assert_eq!(rx.try_recv(), None);
    }

    #[test]
    fn final_states_are_never_merged_nor_lost() {
        let (hub, rx) = EventHub::new();
        for id in 0..500 {
            hub.emit(job(id, JobState::Done, Some(1.0)));
        }
        let got = drain(&rx);
        assert_eq!(got.len(), 500);
        for (id, e) in (0..500).zip(&got) {
            assert_eq!(e, &job(id, JobState::Done, Some(1.0)));
        }
    }

    #[test]
    fn unread_channel_stays_bounded_and_resyncs() {
        let (hub, rx) = EventHub::new();
        let start = Instant::now();
        for seq in 0..100_000 {
            hub.emit(lifecycle(seq));
            if seq % 1_000 == 0 {
                assert!(
                    rx.pending() <= EVENT_QUEUE_CAP + 1,
                    "{} gardés",
                    rx.pending()
                );
            }
        }
        let elapsed = start.elapsed();
        assert!(
            rx.pending() <= EVENT_QUEUE_CAP + 1,
            "{} gardés",
            rx.pending()
        );
        assert!(elapsed < Duration::from_secs(1), "emit a pris {elapsed:?}");
        assert_eq!(rx.try_recv(), Some(Event::Resync));
        // Ce qui suit le dernier débordement est rendu dans l'ordre, jusqu'au dernier émis.
        let rest = drain(&rx);
        assert!(!rest.contains(&Event::Resync));
        assert_eq!(rest.last(), Some(&lifecycle(99_999)));
        let first = match &rest[0] {
            Event::Lifecycle { message } => message.seq,
            other => panic!("événement inattendu : {other:?}"),
        };
        let expected: Vec<Event> = (first..100_000).map(lifecycle).collect();
        assert_eq!(rest, expected);
    }

    #[test]
    fn merged_keys_respect_the_rate_limit() {
        let (hub, rx) = EventHub::new();
        let reader = std::thread::spawn(move || {
            let mut got = Vec::new();
            // Lit jusqu'à un silence net après la fin de l'émission (bien plus que l'intervalle).
            while let Some(e) = rx.recv_timeout(Duration::from_millis(500)) {
                got.push(e);
            }
            got
        });
        let start = Instant::now();
        let mut i = 0_u16;
        while start.elapsed() < Duration::from_secs(1) {
            hub.emit(job(3, JobState::Running, Some(f32::from(i))));
            i += 1;
            std::thread::sleep(Duration::from_millis(1));
        }
        let emitted = start.elapsed();
        let last = f32::from(i - 1);
        let got = reader.join().expect("lecteur");
        let periods = emitted.as_secs_f64() / MIN_EVENT_INTERVAL.as_secs_f64();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "≈ 10"
        )]
        let (low, high) = (periods.floor() as usize - 1, periods.ceil() as usize + 2);
        assert!(
            (low..=high).contains(&got.len()),
            "{} événements pour {emitted:?} d'émission (attendu {low} à {high})",
            got.len()
        );
        assert_eq!(got.last().and_then(progress_of), Some(last));
    }

    #[test]
    fn final_job_event_supersedes_its_pending_progress() {
        let (hub, rx) = EventHub::new();
        hub.emit(job(1, JobState::Running, Some(0.4)));
        hub.emit(job(1, JobState::Done, Some(1.0)));
        assert_eq!(drain(&rx), vec![job(1, JobState::Done, Some(1.0))]);
    }

    #[test]
    fn session_events_are_never_merged() {
        let (hub, rx) = EventHub::new();
        let session = |state, error| Event::Session {
            session: Some(SessionId(1)),
            state,
            error,
        };
        let sent = vec![
            session(SessionState::Opening, None),
            session(SessionState::Failed, Some(ApiError::Unsupported)),
            session(SessionState::Opening, None),
        ];
        for e in &sent {
            hub.emit(e.clone());
        }
        assert_eq!(drain(&rx), sent);
    }

    #[test]
    fn dropping_the_receiver_keeps_emit_cheap() {
        let (hub, rx) = EventHub::new();
        drop(rx);
        for seq in 0..100_000 {
            hub.emit(lifecycle(seq));
            hub.emit(job(seq % 4_000, JobState::Running, Some(0.5)));
        }
        assert!(
            hub.pending() <= EVENT_QUEUE_CAP + 1,
            "{} gardés",
            hub.pending()
        );
        // Personne ne pourra plus lire : rien n'est gardé.
        assert_eq!(hub.pending(), 0);
    }

    #[test]
    fn queue_comes_first_then_latest_states_by_last_update() {
        let (hub, rx) = EventHub::new();
        let index = |done| Event::IndexProgress {
            session: SessionId(1),
            bytes_done: done,
            bytes_total: 100,
            complete: false,
        };
        hub.emit(index(10));
        hub.emit(job(2, JobState::Running, Some(0.1)));
        hub.emit(lifecycle(1));
        hub.emit(index(20));
        hub.emit(job(4, JobState::Failed, None));
        assert_eq!(rx.pending(), 4);
        assert_eq!(
            drain(&rx),
            vec![
                lifecycle(1),
                job(4, JobState::Failed, None),
                job(2, JobState::Running, Some(0.1)),
                index(20),
            ]
        );
    }

    #[test]
    fn merged_key_waits_for_its_interval_and_keeps_its_last_value() {
        let (hub, rx) = EventHub::new();
        hub.emit(job(5, JobState::Pending, None));
        assert_eq!(rx.try_recv(), Some(job(5, JobState::Pending, None)));
        hub.emit(job(5, JobState::Running, Some(0.2)));
        hub.emit(job(5, JobState::Running, Some(0.3)));
        // Rendu il y a moins d'un intervalle : la dernière valeur attend, sans être jetée.
        assert_eq!(rx.try_recv(), None);
        assert_eq!(rx.pending(), 1);
        let e = rx.recv_timeout(MIN_EVENT_INTERVAL * 5);
        assert_eq!(e, Some(job(5, JobState::Running, Some(0.3))));
    }
}
