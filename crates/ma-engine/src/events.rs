//! Canal d'événements unique et borné (décision D6, spec §3.4).
//!
//! Deux parties sous un même verrou :
//! - les **derniers états**, une entrée par clé fusionnable (progression de l'indexation d'une
//!   session, état `Pending` ou `Running` d'une tâche, génération de la structure d'une session,
//!   mode de décodage d'une session, compteurs du rapport d'une session, progression d'un
//!   téléchargement) : une nouvelle valeur
//!   remplace l'ancienne ;
//! - la **file** des événements qui ne se fusionnent pas (changement d'état de session, qui peut
//!   porter une erreur ; fin de tâche ; fin de l'indexation, `IndexProgress` complet ; message du
//!   cycle de vie…), rendus dans l'ordre d'émission. Une fin remplace la progression en attente
//!   de sa clé ; la fermeture d'une session, qui retire ses derniers états, ne la retire pas. La
//!   fin de l'indexation emmène en file, juste avant elle, la structure de sa session encore
//!   fusionnée : la dernière structure précède toujours la fin.
//!
//! Les deux ensemble gardent au plus [`EVENT_QUEUE_CAP`] événements. Au-delà, tout est vidé et
//! remplacé par un seul [`Event::Resync`], rendu avant le reste : l'appelant relit alors `jobs()`,
//! `session()`, `lifecycle()`, `structure()`, `decode_mode()` et `report_counts()`,
//! qui gardent tout (chaque clé fusionnable a un tel accesseur de son état courant). La mémoire
//! reste bornée même si personne ne lit, et `emit` ne bloque jamais que le temps du verrou.
//!
//! Débit : une clé fusionnable n'est rendue qu'une fois par [`MIN_EVENT_INTERVAL`] ; sa dernière
//! valeur attend, elle n'est pas jetée.
//!
//! Fins de tâche rendues (pour l'ordonnanceur, Tâche 10) : chaque `Event::Job` final que le
//! récepteur a effectivement lu est noté ; `EventHub::take_delivered_finals` rend ces `JobId`
//! et vide la liste. Une fin jetée par un débordement, ou gardée quand le récepteur est lâché,
//! n'y figure jamais. L'ordonnanceur appelle `take_delivered_finals` avant chaque émission d'une
//! fin de tâche : la liste ne contient alors que des fins lues dans la file, donc au plus
//! [`EVENT_QUEUE_CAP`] identifiants. L'appel ne prend que le verrou du canal (aucun rappel, aucun
//! ordre de verrous à tenir).

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::api::{DownloadId, DownloadState, Event, JobId, JobState, SessionId, SessionState};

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
    Structure(SessionId),
    DecodeMode(SessionId),
    Report(SessionId),
    Download(DownloadId),
}

/// Clé de fusion de l'événement ; `None` : il va en file.
fn merge_key(e: &Event) -> Option<Key> {
    match e {
        // La fin de l'indexation va en file, comme une fin de tâche.
        Event::IndexProgress { session, index, .. } if !index.complete => {
            Some(Key::Index(*session))
        }
        Event::StructureChanged { session, .. } => Some(Key::Structure(*session)),
        Event::DecodeMode { session, .. } => Some(Key::DecodeMode(*session)),
        Event::ReportCounts { session, .. } => Some(Key::Report(*session)),
        Event::Job { job } if matches!(job.state, JobState::Pending | JobState::Running) => {
            Some(Key::Job(job.job))
        }
        // Le premier état (`running`, rien reçu) va en file : il est toujours rendu.
        Event::Download { info } if info.state == DownloadState::Running && info.received > 0 => {
            Some(Key::Download(info.id))
        }
        Event::Session { .. }
        | Event::IndexProgress { .. }
        | Event::Job { .. }
        | Event::Lifecycle { .. }
        | Event::Frame { .. }
        | Event::Decode { .. }
        | Event::AnalysisAvailable { .. }
        | Event::TlsInsecure { .. }
        | Event::Download { .. }
        | Event::Resync => None,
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
    /// Fins de tâche lues par le récepteur, pas encore reprises par l'ordonnanceur.
    delivered_finals: Vec<JobId>,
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

    /// Garde l'événement. Rend `true` si un récepteur qui attend doit se réveiller : nouvel
    /// élément de file, nouvelle clé (son échéance n'est pas encore connue du récepteur) ou clé
    /// déjà prête. La mise à jour d'une clé gardée qui n'est pas prête ne réveille personne : le
    /// récepteur attend déjà son échéance.
    fn push(&mut self, e: Event, now: Instant) -> bool {
        if self.closed {
            return false;
        }
        if let Some(key) = merge_key(&e) {
            let stamp = self.next_stamp;
            self.next_stamp += 1;
            if let Some(slot) = self.latest.get_mut(&key) {
                *slot = Latest { event: e, stamp };
                return self
                    .sent
                    .get(&key)
                    .is_none_or(|at| now.duration_since(*at) >= MIN_EVENT_INTERVAL);
            }
            self.make_room();
            self.latest.insert(key, Latest { event: e, stamp });
            return true;
        }
        match &e {
            // Une fin de tâche remplace la progression en attente de la même tâche.
            Event::Job { job } => {
                self.latest.remove(&Key::Job(job.job));
            }
            // De même pour la fin d'un téléchargement.
            Event::Download { info } => {
                self.latest.remove(&Key::Download(info.id));
            }
            // La fin de l'indexation remplace sa progression en attente, et suit la dernière
            // structure (émise avant elle par `index_work`) : une structure encore fusionnée
            // passe en file juste avant la fin, hors débit (une fois), et n'est donc plus
            // retirée par une fermeture qui suivrait.
            Event::IndexProgress { session, .. } => {
                self.latest.remove(&Key::Index(*session));
                if let Some(structure) = self.latest.remove(&Key::Structure(*session)) {
                    self.queue.push_back(structure.event);
                }
            }
            // Une session finie ne rend plus sa progression d'indexation, sa structure, son mode
            // de décodage ni ses compteurs du rapport.
            Event::Session {
                session: Some(session),
                state: SessionState::Closed | SessionState::Failed,
                ..
            } => {
                self.latest.remove(&Key::Index(*session));
                self.latest.remove(&Key::Structure(*session));
                self.latest.remove(&Key::DecodeMode(*session));
                self.latest.remove(&Key::Report(*session));
            }
            _ => {}
        }
        self.make_room();
        self.queue.push_back(e);
        true
    }

    /// Prochain événement prêt à `now`, sinon l'instant où le premier dernier état le sera.
    fn take(&mut self, now: Instant) -> Result<Event, Option<Instant>> {
        if std::mem::take(&mut self.resync) {
            return Ok(Event::Resync);
        }
        if let Some(e) = self.queue.pop_front() {
            // Un `Job` de la file est toujours une fin de tâche (`merge_key`).
            if let Event::Job { job } = &e {
                self.delivered_finals.push(job.job);
            }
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
pub(crate) struct EventHub {
    shared: Arc<Shared>,
}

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
        let wake = self.shared.lock().push(e, Instant::now());
        if wake {
            self.shared.ready.notify_one();
        }
    }

    /// `JobId` des fins de tâche lues par le récepteur depuis l'appel précédent (voir la doc du
    /// module).
    pub fn take_delivered_finals(&self) -> Vec<JobId> {
        std::mem::take(&mut self.shared.lock().delivered_finals)
    }

    /// Même compte que [`EventReceiver::pending`], vu de l'émetteur (récepteur lâché compris).
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "mesure des tests de débordement du canal seulement"
        )
    )]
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

    /// Prochain événement prêt, en attendant au plus `timeout` (sans borne si l'échéance dépasse
    /// ce qu'un `Instant` représente, `Duration::MAX` par exemple).
    #[must_use]
    pub fn recv_timeout(&self, timeout: Duration) -> Option<Event> {
        let deadline = Instant::now().checked_add(timeout);
        let mut state = self.shared.lock();
        loop {
            let now = Instant::now();
            let ready_at = match state.take(now) {
                Ok(e) => return Some(e),
                Err(ready_at) => ready_at,
            };
            if deadline.is_some_and(|d| now >= d) {
                return None;
            }
            let wake = match (ready_at, deadline) {
                (Some(at), Some(d)) => Some(at.min(d)),
                (at, d) => at.or(d),
            };
            state = match wake {
                Some(wake) => {
                    self.shared
                        .ready
                        .wait_timeout(state, wake.saturating_duration_since(now))
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                }
                None => self
                    .shared
                    .ready
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner),
            };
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
        // Les fins déjà lues restent à reprendre par l'ordonnanceur.
        let delivered_finals = std::mem::take(&mut state.delivered_finals);
        *state = State {
            closed: true,
            delivered_finals,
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
                job: JobId(id),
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
        // Borne haute seule : un lecteur ou un émetteur retardé par la charge rend moins
        // d'événements, jamais plus. La cadence exacte est vérifiée sans horloge par
        // `merged_key_cadence_is_exact_in_simulated_time`.
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "≈ 10"
        )]
        let high = periods.ceil() as usize + 2;
        assert!(
            (1..=high).contains(&got.len()),
            "{} événements pour {emitted:?} d'émission (attendu au plus {high})",
            got.len()
        );
        assert_eq!(got.last().and_then(progress_of), Some(last));
    }

    /// Cadence d'une clé fusionnable en temps simulé (`push` et `take` à des instants donnés,
    /// sans horloge ni fil) : une valeur par milliseconde pendant 1 s, lue à chaque
    /// milliseconde, est rendue exactement toutes les [`MIN_EVENT_INTERVAL`] (la valeur du
    /// moment), puis sa dernière valeur à l'échéance suivante.
    #[test]
    fn merged_key_cadence_is_exact_in_simulated_time() {
        let mut st = State::default();
        let t0 = Instant::now();
        let at = |ms: u16| t0 + Duration::from_millis(u64::from(ms));
        let mut got = Vec::new();
        for ms in 0..1_000_u16 {
            st.push(job(3, JobState::Running, Some(f32::from(ms))), at(ms));
            if let Ok(e) = st.take(at(ms)) {
                got.push((ms, progress_of(&e)));
            }
        }
        // Dernière valeur : rendue à l'échéance, pas avant.
        assert!(st.take(at(999)).is_err());
        let last = st.take(at(1_000)).ok();
        got.push((1_000, last.as_ref().and_then(progress_of)));
        let want: Vec<(u16, Option<f32>)> = (0..10_u16)
            .map(|k| (k * 100, Some(f32::from(k * 100))))
            .chain([(1_000, Some(999.0))])
            .collect();
        assert_eq!(got, want);
        assert_eq!(st.pending(), 0);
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
            session(SessionState::Failed, Some(ApiError::Cancelled)),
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
            index: crate::api::IndexInfo {
                bytes_done: done,
                bytes_total: 100,
                complete: false,
                cancelled: false,
            },
            frames: Vec::new(),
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

    #[test]
    fn delivered_final_is_reported() {
        let (hub, rx) = EventHub::new();
        hub.emit(job(1, JobState::Running, Some(0.5)));
        hub.emit(job(2, JobState::Done, Some(1.0)));
        hub.emit(job(3, JobState::Cancelled, None));
        // Rien n'est lu : rien n'est rendu.
        assert_eq!(hub.take_delivered_finals(), Vec::<JobId>::new());
        assert_eq!(rx.try_recv(), Some(job(2, JobState::Done, Some(1.0))));
        assert_eq!(hub.take_delivered_finals(), vec![JobId(2)]);
        assert_eq!(drain(&rx).len(), 2);
        // Une progression lue n'est pas une fin ; la liste a été vidée par l'appel précédent.
        assert_eq!(hub.take_delivered_finals(), vec![JobId(3)]);
        assert_eq!(hub.take_delivered_finals(), Vec::<JobId>::new());
    }

    #[test]
    fn final_cleared_by_an_overflow_is_not_reported() {
        let (hub, rx) = EventHub::new();
        hub.emit(job(1, JobState::Done, Some(1.0)));
        for seq in 0..EVENT_QUEUE_CAP as u64 {
            hub.emit(lifecycle(seq));
        }
        hub.emit(job(2, JobState::Failed, None));
        let got = drain(&rx);
        assert_eq!(got.first(), Some(&Event::Resync));
        assert!(!got.contains(&job(1, JobState::Done, Some(1.0))));
        assert_eq!(hub.take_delivered_finals(), vec![JobId(2)]);
    }

    #[test]
    fn final_kept_for_a_dropped_receiver_is_not_reported() {
        let (hub, rx) = EventHub::new();
        hub.emit(job(1, JobState::Done, Some(1.0)));
        assert_eq!(rx.try_recv(), Some(job(1, JobState::Done, Some(1.0))));
        hub.emit(job(2, JobState::Done, Some(1.0)));
        drop(rx);
        hub.emit(job(3, JobState::Done, Some(1.0)));
        // La fin lue avant le lâcher reste rendue ; les autres ne l'ont jamais été.
        assert_eq!(hub.take_delivered_finals(), vec![JobId(1)]);
    }

    #[test]
    fn finished_session_drops_its_pending_index_progress() {
        let (hub, rx) = EventHub::new();
        let index = |s| Event::IndexProgress {
            session: SessionId(s),
            index: crate::api::IndexInfo {
                bytes_done: 10,
                bytes_total: 100,
                complete: false,
                cancelled: false,
            },
            frames: Vec::new(),
        };
        let session = |s, state| Event::Session {
            session: Some(SessionId(s)),
            state,
            error: None,
        };
        for s in 1..=3 {
            hub.emit(index(s));
        }
        hub.emit(session(1, SessionState::Closed));
        hub.emit(session(2, SessionState::Failed));
        assert_eq!(
            drain(&rx),
            vec![
                session(1, SessionState::Closed),
                session(2, SessionState::Failed),
                index(3),
            ]
        );
    }

    /// La fin de l'indexation (`complete`) va en file, comme une fin de tâche : la fermeture de
    /// la session qui suit ne la retire pas, et elle remplace la progression en attente.
    #[test]
    fn index_completion_survives_the_session_end() {
        let (hub, rx) = EventHub::new();
        let index = |done, complete| Event::IndexProgress {
            session: SessionId(1),
            index: crate::api::IndexInfo {
                bytes_done: done,
                bytes_total: 100,
                complete,
                cancelled: false,
            },
            frames: Vec::new(),
        };
        let closed = Event::Session {
            session: Some(SessionId(1)),
            state: SessionState::Closed,
            error: None,
        };
        hub.emit(index(50, false));
        hub.emit(index(100, true));
        hub.emit(closed.clone());
        assert_eq!(drain(&rx), vec![index(100, true), closed]);
    }

    /// La dernière structure précède la fin de l'indexation (`index_work` émet la structure
    /// avant l'avancement) : une `StructureChanged` encore fusionnée sort avant la fin, et la
    /// fermeture qui suit ne la retire pas. Une structure plus récente, émise après la fin,
    /// reste fusionnée (et retirée par la fermeture, comme avant).
    #[test]
    fn last_structure_comes_before_the_index_completion() {
        let (hub, rx) = EventHub::new();
        let done = Event::IndexProgress {
            session: SessionId(1),
            index: crate::api::IndexInfo {
                bytes_done: 100,
                bytes_total: 100,
                complete: true,
                cancelled: false,
            },
            frames: Vec::new(),
        };
        let changed = |s, generation| Event::StructureChanged {
            session: SessionId(s),
            generation,
        };
        let closed = Event::Session {
            session: Some(SessionId(1)),
            state: SessionState::Closed,
            error: None,
        };
        hub.emit(changed(1, 1));
        hub.emit(changed(2, 1));
        hub.emit(changed(1, 2));
        hub.emit(done.clone());
        hub.emit(closed.clone());
        assert_eq!(
            drain(&rx),
            vec![changed(1, 2), done.clone(), closed.clone(), changed(2, 1)]
        );
        // Sans fermeture : même ordre, structure puis fin.
        let (hub, rx) = EventHub::new();
        hub.emit(changed(1, 3));
        hub.emit(done.clone());
        assert_eq!(drain(&rx), vec![changed(1, 3), done]);
    }

    #[test]
    fn structure_changes_merge_per_session_and_end_with_it() {
        let (hub, rx) = EventHub::new();
        let changed = |s, generation| Event::StructureChanged {
            session: SessionId(s),
            generation,
        };
        for g in 1..=3 {
            hub.emit(changed(1, g));
            hub.emit(changed(2, g));
        }
        hub.emit(Event::Session {
            session: Some(SessionId(1)),
            state: SessionState::Closed,
            error: None,
        });
        let got = drain(&rx);
        assert_eq!(got.len(), 2, "{got:?}");
        assert_eq!(
            got[0],
            Event::Session {
                session: Some(SessionId(1)),
                state: SessionState::Closed,
                error: None,
            }
        );
        assert_eq!(got[1], changed(2, 3));
    }

    #[test]
    fn decode_mode_merges_per_session_and_ends_with_it() {
        use crate::api::{DecodeModeName, FrameOutcome, FrameTicket};
        let (hub, rx) = EventHub::new();
        let mode = |s, mode| Event::DecodeMode {
            session: SessionId(s),
            video: 0x100,
            mode,
        };
        let frame = Event::Frame {
            session: SessionId(2),
            ticket: FrameTicket(1),
            outcome: FrameOutcome::Failed {
                error: ApiError::Cancelled,
            },
        };
        for s in 1..=2 {
            hub.emit(mode(s, DecodeModeName::Hardware));
            hub.emit(mode(s, DecodeModeName::Software));
        }
        let closed = Event::Session {
            session: Some(SessionId(1)),
            state: SessionState::Closed,
            error: None,
        };
        hub.emit(frame.clone());
        hub.emit(frame.clone());
        hub.emit(closed.clone());
        assert_eq!(
            drain(&rx),
            vec![
                frame.clone(),
                frame,
                closed,
                mode(2, DecodeModeName::Software),
            ]
        );
    }

    #[test]
    fn unbounded_timeout_returns_a_queued_event() {
        let (hub, rx) = EventHub::new();
        hub.emit(lifecycle(1));
        assert_eq!(rx.recv_timeout(Duration::MAX), Some(lifecycle(1)));
    }

    #[test]
    fn unbounded_timeout_waits_for_a_later_event() {
        let (hub, rx) = EventHub::new();
        let emitter = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            hub.emit(lifecycle(2));
            hub
        });
        assert_eq!(rx.recv_timeout(Duration::MAX), Some(lifecycle(2)));
        drop(emitter.join().expect("émetteur"));
    }

    #[test]
    fn pacing_is_exact_on_synthetic_instants() {
        let mut st = State::default();
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let p = |v| job(9, JobState::Running, Some(v));
        assert!(st.push(p(0.1), t0), "nouvelle clé : réveil");
        assert_eq!(st.take(t0).ok(), Some(p(0.1)));
        assert!(
            st.push(p(0.2), ms(10)),
            "nouvelle entrée : son échéance est à apprendre"
        );
        assert!(
            !st.push(p(0.3), ms(20)),
            "clé gardée, pas prête : pas de réveil"
        );
        assert_eq!(st.take(ms(50)).err(), Some(Some(ms(100))));
        assert!(
            st.push(p(0.4), ms(100)),
            "clé gardée devenue prête : réveil"
        );
        assert_eq!(st.take(ms(100)).ok(), Some(p(0.4)));
        assert_eq!(st.take(ms(150)).err(), Some(None));
        assert!(st.push(lifecycle(1), ms(150)), "file : réveil");
    }
}
