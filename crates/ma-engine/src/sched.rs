//! Ordonnanceur des tâches du moteur (décision D4, spec §3.2).
//!
//! - **Fils dédiés par priorité**, jamais partagés : `ma-int-0`, `ma-int-1` (file `Interactive`),
//!   `ma-near` (file `Near`), `ma-bg-0`, `ma-bg-1` (file `Background`). Un travail de fond n'occupe
//!   jamais un fil interactif. Chaque file sert la première tâche admissible, dans l'ordre
//!   d'arrivée.
//! - **Admission** : une passe de fichier (`JobSpec::file_pass`) reste `Pending`
//!   (`JobStep::WaitingForSlot`) tant que [`MAX_FILE_PASSES`] passes, en cours ou soumises avant
//!   elle, ne sont pas finies, **par moteur, toutes sessions confondues** : le moteur fait une
//!   passe à la fois (configuration mesurée de D4 ; deux moteurs du même processus ne se
//!   partagent pas ce créneau), et la passe d'une nouvelle session ne chevauche pas
//!   celle d'une session fermée qui s'arrête encore. « Finie » veut dire que son travail a
//!   rendu : une passe qui lance ses propres fils les arrête avant de rendre, si bien que les
//!   fils de réanalyse remplacés ne s'accumulent pas. Une tâche à clé (`JobSpec::replaces`)
//!   annule les tâches non finies de même clé et n'est admise qu'une fois leur travail rendu. La
//!   clé est globale, sans session, pour la même raison : une relance attend l'arrêt de
//!   l'ancienne passe, même ouverte par une autre session. Une tâche qui attend l'index
//!   (`JobSpec::waits_for_index`) reste `Pending` (`JobStep::WaitingForIndex`) jusqu'à
//!   [`Scheduler::release_held`] ; d'ici là, elle ne retient pas le créneau des passes. Une
//!   tâche qui en suit une autre ([`Scheduler::submit_after`]) n'est ni listée ni admise avant la
//!   fin de celle-ci, et devient listée sous le même verrou que cette fin.
//! - **Annulation** : une tâche en attente finit `Cancelled` sans être exécutée ; une tâche en
//!   cours voit son jeton levé et finit quand son travail rend. `cancel` ne fait qu'en prendre
//!   note : il rend la main tout de suite. Une tâche dont le jeton est levé finit `Cancelled`
//!   aussi quand son travail rend une erreur que l'annulation explique (base supprimée
//!   `Io{Discarded}`, index arrêté `NotReady{IndexIncomplete}`) ou une erreur de lecture du
//!   fichier qui la suit (`Io{Truncated}`, `Io{Modified}`) : une annulation n'est jamais vue
//!   comme un échec. Les autres erreurs, dont une panique (`Internal`), restent `Failed`.
//! - **Navigation** (D5) : pendant une navigation (décodage logiciel ou matériel), un fil de fond
//!   qui vient de prendre une tâche attend à la barrière ([`NavGate::yield_point`], au plus
//!   `MAX_YIELD`, hors du verrou) avant de lancer son travail ; une tâche annulée pendant cette
//!   attente n'est pas lancée. Les lectures des passes elles-mêmes y attendent par le lecteur que
//!   [`NavGate::wrap`] leur donne.
//! - Une tâche qui panique finit `Failed` (`ApiError::Internal`, `api-internal`) ; son fil
//!   survit.
//! - **Événements** : chaque changement d'état d'une tâche listée est émis sous le verrou de
//!   l'ordonnanceur (l'ordre des émissions suit celui des états ; le verrou du canal est une
//!   feuille, il ne rappelle jamais l'ordonnanceur). Une tâche en cours est rendue au moins une
//!   fois par [`PROGRESS_HEARTBEAT`] par le fil `ma-sched-tick`, même si son travail ne signale
//!   rien ; le canal limite chaque tâche à 10 rendus par seconde. Les requêtes (`query`) restent
//!   invisibles (ni événement, ni `jobs()`) tant qu'elles ne sont pas différées. Une tâche d'une
//!   session fermée n'émet plus rien, sauf sa fin.
//! - **Tâches finies** : gardées jusqu'à [`Scheduler::close_session`]. Au-delà de
//!   [`MAX_FINISHED_JOBS`], les plus anciennes **lues** sont retirées : lue veut dire que le canal
//!   a rendu sa fin ([`EventHub::take_delivered_finals`], relevé avant chaque émission d'une fin)
//!   ou que `jobs()` l'a rendue finie (rattrapage après un `Resync`). Une fin jamais lue n'est
//!   jamais retirée. Leur nombre reste pourtant borné en pratique :
//!   - le moteur ne soumet de lui-même qu'un petit nombre fixe de tâches par session
//!     (indexation, analyses lancées, reconstruction de l'index de recherche) ;
//!   - tout le reste est demandé par l'appelant (analyse, export…), qui lit leurs fins ;
//!   - les requêtes différées sont au plus une par créneau (`slot`), la précédente étant retirée
//!     à la requête suivante ;
//!   - `close_session` purge toutes les tâches de la session.
//! - **Arrêt** : [`Scheduler::shutdown`] (appelé par `Drop`) annule tout puis joint chaque fil
//!   dans un délai borné, et nomme ceux qui ne se sont pas arrêtés.
//! - Les objets lâchés (travail d'une tâche annulée avant d'être lancée, résultat d'une tâche
//!   retirée) le sont hors du verrou : leur `Drop` peut rappeler l'ordonnanceur.

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::api::{
    ApiError, Event, IoKind, JobId, JobInfo, JobKind, JobState, JobStep, MsgRef, NotReadyReason,
    Priority, RunRef, SessionId,
};
use crate::events::EventHub;
use crate::gate::NavGate;
use crate::messages;

/// Passes de fichier admises en même temps, par moteur (toutes sessions confondues).
pub const MAX_FILE_PASSES: usize = 1;
/// Tâches finies gardées au plus (seules celles dont la fin a été lue sont retirées).
pub const MAX_FINISHED_JOBS: usize = 1_024;
/// Une tâche en cours est rendue au moins une fois par cet intervalle (spec §3.4).
pub const PROGRESS_HEARTBEAT: Duration = Duration::from_secs(1);
/// Délai d'arrêt des fils par `Drop` (celui de l'annulation, PERF.JOB.01).
pub const SHUTDOWN_TIMEOUT: Duration = Duration::from_millis(500);

/// Fils de travail et leur file.
const WORKERS: [(&str, Priority); 5] = [
    ("ma-int-0", Priority::Interactive),
    ("ma-int-1", Priority::Interactive),
    ("ma-near", Priority::Near),
    ("ma-bg-0", Priority::Background),
    ("ma-bg-1", Priority::Background),
];

/// Jeton d'annulation d'une tâche, consulté par son travail.
#[derive(Debug, Clone, Default)]
pub(crate) struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    /// Drapeau partagé (lectures annulables des crates du dessous).
    pub fn flag(&self) -> &AtomicBool {
        &self.0
    }
}

/// Résultat d'un travail, type effacé (repris par `take_result`).
pub(crate) type Outcome = Result<Box<dyn Any + Send>, ApiError>;
type Work = Box<dyn FnOnce(&JobCtx) -> Outcome + Send>;
/// Objets à lâcher hors du verrou.
type Trash = Vec<Box<dyn Any + Send>>;

/// Contexte donné au travail d'une tâche.
pub(crate) struct JobCtx {
    pub id: JobId,
    pub cancel: CancelToken,
    inner: Arc<Inner>,
}

impl JobCtx {
    /// Avancement (fraction de 0 à 1, ramenée à ces bornes) et étape en cours.
    pub fn progress(&self, fraction: f32, step: Option<JobStep>) {
        let fraction = if fraction.is_nan() {
            0.0
        } else {
            fraction.clamp(0.0, 1.0)
        };
        self.update(|info| {
            info.progress = Some(fraction);
            info.step = step;
        });
    }

    /// Analyses enregistrées produites par la tâche.
    pub fn set_runs(&self, runs: Vec<RunRef>) {
        self.update(|info| info.runs = runs);
    }

    fn update(&self, f: impl FnOnce(&mut JobInfo)) {
        let mut st = self.inner.lock();
        if let Some(job) = st.jobs.get_mut(&self.id)
            && job.info.state == JobState::Running
        {
            f(&mut job.info);
            self.inner.report(job);
        }
    }
}

/// Description d'une tâche à soumettre.
pub(crate) struct JobSpec {
    pub session: SessionId,
    pub kind: JobKind,
    pub priority: Priority,
    /// Compte dans [`MAX_FILE_PASSES`].
    pub file_pass: bool,
    /// Annule toute tâche non finie de même clé avant d'admettre celle-ci.
    pub replaces: Option<String>,
    /// Retenue (`Pending`, `JobStep::WaitingForIndex`) jusqu'à [`Scheduler::release_held`] de sa
    /// session.
    pub waits_for_index: bool,
}

/// Tâche connue de l'ordonnanceur.
#[expect(
    clippy::struct_excessive_bools,
    reason = "drapeaux indépendants (admission, visibilité, résultat, lecture, oubli)"
)]
struct Job {
    info: JobInfo,
    cancel: CancelToken,
    file_pass: bool,
    replaces: Option<String>,
    /// Retenue jusqu'à la fin de l'indexation de sa session ([`Scheduler::release_held`]).
    held: bool,
    /// Méthode d'une requête (`query`).
    slot: Option<&'static str>,
    /// Émise et listée : toujours, sauf une requête pas (encore) différée.
    visible: bool,
    /// Travail, tant qu'il n'est pas lancé.
    work: Option<Work>,
    /// Valeur rendue par un travail `Done`, jusqu'à `take_result`.
    result: Option<Box<dyn Any + Send>>,
    /// Résultat déjà pris.
    taken: bool,
    /// Rang de fin (ordre des retraits).
    finish: Option<u64>,
    /// Fin lue (canal ou `jobs()`) : la tâche peut être retirée au-delà de la borne.
    read: bool,
    /// Session fermée : retirée dès sa fin, invisible d'ici là.
    forget: bool,
    /// Tâche qui doit finir avant que celle-ci soit listée et admise
    /// ([`Scheduler::submit_after`]).
    after: Option<JobId>,
    last_emit: Instant,
}

impl Job {
    fn listed(&self) -> bool {
        self.visible && !self.forget
    }
}

#[derive(Default)]
struct State {
    next_id: u64,
    jobs: HashMap<JobId, Job>,
    /// Files `Interactive`, `Near`, `Background`.
    queues: [VecDeque<JobId>; 3],
    /// Tâches non finies.
    active: BTreeSet<JobId>,
    /// Tâches finies par rang de fin.
    finished: BTreeMap<u64, JobId>,
    next_finish: u64,
    shutdown: bool,
    /// Fils lancés et pas encore sortis.
    alive: usize,
}

/// Genre de tâche qui relève son avancement (`JobInfo::progress` toujours présent) : passes de
/// fichier et export ; les requêtes et la reconstruction de la recherche n'en ont pas.
fn measured(kind: JobKind) -> bool {
    match kind {
        JobKind::Index
        | JobKind::Transport
        | JobKind::SyntaxCheck
        | JobKind::Export
        | JobKind::Timing
        | JobKind::Buffers => true,
        JobKind::SearchRebuild | JobKind::Query => false,
    }
}

fn queue_of(priority: Priority) -> usize {
    match priority {
        Priority::Interactive => 0,
        Priority::Near => 1,
        Priority::Background => 2,
    }
}

impl State {
    /// Une passe de fichier n'est admise que si moins de [`MAX_FILE_PASSES`] passes du moteur,
    /// toutes sessions confondues, sont en cours ou soumises avant elle sans être finies.
    fn slot_free(&self, job: &Job) -> bool {
        let ahead = self
            .active
            .iter()
            .filter(|id| **id != job.info.job)
            .map(|id| &self.jobs[id])
            .filter(|other| {
                other.file_pass
                    && !other.held
                    && (other.info.state == JobState::Running || other.info.job < job.info.job)
            })
            .count();
        ahead < MAX_FILE_PASSES
    }

    fn admissible(&self, job: &Job) -> bool {
        if job.held || job.after.is_some() || (job.file_pass && !self.slot_free(job)) {
            return false;
        }
        // Les tâches plus anciennes de même clé ont été annulées : on attend que leur travail
        // ait rendu.
        job.replaces.as_ref().is_none_or(|key| {
            !self
                .active
                .iter()
                .any(|id| *id < job.info.job && self.jobs[id].replaces.as_ref() == Some(key))
        })
    }

    /// Première tâche admissible de la file, retirée de la file.
    fn take_next(&mut self, priority: Priority) -> Option<JobId> {
        let queue = &self.queues[queue_of(priority)];
        let pos = queue
            .iter()
            .position(|id| self.admissible(&self.jobs[id]))?;
        self.queues[queue_of(priority)].remove(pos)
    }

    /// Étape d'une tâche en attente : l'index, puis le créneau des passes.
    fn pending_step(&self, job: &Job) -> Option<JobStep> {
        if job.held {
            Some(JobStep::WaitingForIndex)
        } else if job.file_pass && !self.slot_free(job) {
            Some(JobStep::WaitingForSlot)
        } else {
            None
        }
    }

    /// Tâche que `job`, en attente, attend : l'indexation de sa session, la passe qui tient le créneau, ou
    /// celle qu'elle remplace.
    fn blocker(&self, job: &Job) -> Option<&Job> {
        let others = || {
            let active = self.active.iter().filter(|id| **id != job.info.job);
            active.map(|id| &self.jobs[id])
        };
        if job.held {
            let index =
                |o: &&Job| o.info.session == job.info.session && o.info.kind == JobKind::Index;
            return others().find(index);
        }
        if let Some(after) = job.after {
            return self.jobs.get(&after);
        }
        if job.file_pass && !self.slot_free(job) {
            let ahead = |o: &&Job| {
                o.file_pass
                    && !o.held
                    && (o.info.state == JobState::Running || o.info.job < job.info.job)
            };
            // Celle qui tourne, sinon la première admise.
            return others()
                .filter(ahead)
                .min_by_key(|o| (o.info.state != JobState::Running, o.info.job));
        }
        let key = job.replaces.as_ref()?;
        others().find(|o| o.info.job < job.info.job && o.replaces.as_ref() == Some(key))
    }

    /// Tâches de la session (non finies seulement si `active_only`), visibles ou non.
    fn of_session(&self, session: SessionId, active_only: bool) -> Vec<JobId> {
        self.jobs
            .values()
            .filter(|j| j.info.session == session && !j.forget)
            .filter(|j| !active_only || j.finish.is_none())
            .map(|j| j.info.job)
            .collect()
    }

    /// Retire la tâche ; ce qu'elle tient est à lâcher hors du verrou.
    fn remove(&mut self, id: JobId, trash: &mut Trash) {
        let Some(job) = self.jobs.remove(&id) else {
            return;
        };
        if let Some(seq) = job.finish {
            self.finished.remove(&seq);
        }
        if self.active.remove(&id) {
            self.queues[queue_of(job.info.priority)].retain(|q| *q != id);
        }
        trash.push(Box::new(job));
    }
}

struct Inner {
    state: Mutex<State>,
    /// Réveille les fils de travail (tâche soumise, admission changée, arrêt).
    work: Condvar,
    /// Réveille les requêtes qui attendent une fin.
    done: Condvar,
    /// Réveille le fil `ma-sched-tick` (tâche lancée ou rendue visible, arrêt).
    tick: Condvar,
    /// Réveille `shutdown` à la sortie d'un fil.
    exited: Condvar,
    events: Arc<EventHub>,
    gate: Arc<NavGate>,
    /// Intervalle du fil `ma-sched-tick` : [`PROGRESS_HEARTBEAT`] (plus court en test).
    heartbeat: Duration,
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        // Les travaux tournent hors du verrou et aucune section ne panique à mi-chemin : un
        // verrou empoisonné se relit.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Émet l'état d'une tâche listée (ni requête pas encore différée, ni session fermée).
    fn report(&self, job: &mut Job) {
        if job.listed() {
            self.emit(job);
        }
    }

    fn emit(&self, job: &mut Job) {
        self.events.emit(Event::Job {
            job: job.info.clone(),
        });
        job.last_emit = Instant::now();
    }

    /// Finit la tâche avec `outcome`, émet sa fin, puis retire ce qui doit l'être.
    fn finish(&self, st: &mut State, id: JobId, outcome: Outcome, trash: &mut Trash) {
        // Avant chaque fin émise : les fins lues depuis la précédente deviennent retirables.
        for read in self.events.take_delivered_finals() {
            if let Some(job) = st.jobs.get_mut(&read) {
                job.read = true;
            }
        }
        if !st.active.remove(&id) {
            trash.push(Box::new(outcome));
            return;
        }
        let seq = st.next_finish;
        st.next_finish += 1;
        st.finished.insert(seq, id);
        let job = st.jobs.get_mut(&id).expect("tâche active connue");
        if let Some(work) = job.work.take() {
            trash.push(Box::new(work));
        }
        let cancelled = job.cancel.is_cancelled();
        let info = &mut job.info;
        info.step = None;
        match outcome {
            Ok(value) => {
                info.state = JobState::Done;
                info.progress = info.progress.map(|_| 1.0);
                job.result = Some(value);
            }
            // Une tâche annulée qui échoue ensuite à cause de l'annulation (base supprimée, index
            // arrêté sous elle par la fermeture) ou sur une lecture du fichier (tronqué, modifié)
            // finit `Cancelled`, jamais `Failed`. Toute autre erreur, et d'abord une panique
            // (`Internal`), reste un échec.
            Err(e) if cancelled && cancel_aftermath(&e) => info.state = JobState::Cancelled,
            Err(ApiError::Cancelled) => info.state = JobState::Cancelled,
            Err(e) => {
                info.state = JobState::Failed;
                info.error = Some(e);
            }
        }
        job.finish = Some(seq);
        // Annulée avant la fin de celle qu'elle suit : jamais listée, retirée comme une requête ;
        // ses suivantes suivent alors ce qu'elle suivait.
        let inherited = job.after;
        // La fin d'une tâche d'une session fermée est encore émise (exactement une fin par tâche
        // rendue visible).
        if job.visible {
            self.emit(job);
        }
        if job.forget || inherited.is_some() {
            st.remove(id, trash);
        }
        // Les tâches qui la suivent sont listées sous le même verrou que sa fin : `jobs()` ne
        // les voit jamais en vie ensemble. Celles d'une session fermée ne le sont jamais (elles
        // sont annulées sous le même verrou, `close_session`).
        let next: Vec<JobId> = st
            .active
            .iter()
            .filter(|n| st.jobs[*n].after == Some(id))
            .copied()
            .collect();
        for n in next {
            let job = st.jobs.get_mut(&n).expect("tâche active connue");
            job.after = inherited;
            if inherited.is_none() && !job.forget {
                job.visible = true;
                self.report(job);
            }
        }
        let excess = st.finished.len().saturating_sub(MAX_FINISHED_JOBS);
        if excess > 0 {
            let evicted: Vec<JobId> = st
                .finished
                .values()
                .filter(|id| st.jobs[*id].read)
                .take(excess)
                .copied()
                .collect();
            for id in evicted {
                st.remove(id, trash);
            }
        }
        self.refresh_steps(st);
        self.work.notify_all();
        self.done.notify_all();
    }

    /// Annule une tâche non finie : en attente, elle finit sans être exécutée ; en cours, son
    /// jeton est levé.
    fn cancel(&self, st: &mut State, id: JobId, trash: &mut Trash) {
        let Some(job) = st.jobs.get(&id) else {
            return;
        };
        job.cancel.cancel();
        if job.info.state == JobState::Pending {
            let queue = queue_of(job.info.priority);
            st.queues[queue].retain(|q| *q != id);
            self.finish(st, id, Err(ApiError::Cancelled), trash);
        }
    }

    /// Met à jour l'étape (`WaitingForIndex`, `WaitingForSlot`) des tâches en attente.
    fn refresh_steps(&self, st: &mut State) {
        let changes: Vec<(JobId, Option<JobStep>)> = st
            .active
            .iter()
            .map(|id| &st.jobs[id])
            .filter(|job| (job.file_pass || job.held) && job.info.state == JobState::Pending)
            .filter_map(|job| {
                let step = st.pending_step(job);
                (job.info.step != step).then_some((job.info.job, step))
            })
            .collect();
        for (id, step) in changes {
            let job = st.jobs.get_mut(&id).expect("tâche active connue");
            job.info.step = step;
            self.report(job);
        }
    }

    /// Admet une nouvelle tâche (`slot` : requête de cette méthode).
    fn enqueue(
        self: &Arc<Self>,
        spec: JobSpec,
        slot: Option<&'static str>,
        after: Option<JobId>,
        work: Work,
        trash: &mut Trash,
    ) -> JobId {
        let mut st = self.lock();
        // Ce que suit `after`, de proche en proche : si le remplacement ci-dessous annule `after`
        // (pas encore listée, elle est retirée), la nouvelle tâche suit ce qu'elle suivait.
        let chain: Vec<JobId> =
            std::iter::successors(after.filter(|a| st.active.contains(a)), |a| {
                st.jobs[a].after.filter(|p| st.active.contains(p))
            })
            .collect();
        // `after` finie (ou inconnue) : la tâche est soumise comme par `submit`, sans contrainte.
        debug_assert!(
            chain.is_empty() || (slot.is_none() && !spec.file_pass && !spec.waits_for_index),
            "tâche qui suit une autre : ni requête, ni passe de fichier, ni retenue par l'index \
             (une tâche invisible compterait dans le créneau ou attendrait deux fois)"
        );
        st.next_id += 1;
        let id = JobId(st.next_id);
        if let Some(key) = &spec.replaces {
            let replaced: Vec<JobId> = st
                .active
                .iter()
                .filter(|other| st.jobs[*other].replaces.as_ref() == Some(key))
                .copied()
                .collect();
            for other in replaced {
                self.cancel(&mut st, other, trash);
            }
        }
        // Filtrée après les remplacements, qui ont pu finir `after`.
        let after = chain.into_iter().find(|a| st.active.contains(a));
        let mut job = Job {
            info: JobInfo {
                job: id,
                session: spec.session,
                kind: spec.kind,
                priority: spec.priority,
                state: JobState::Pending,
                // Mesurée dès sa soumission : finie avant tout relevé, elle finit à 1 comme les
                // autres (la réponse ne dépend pas du minutage).
                progress: measured(spec.kind).then_some(0.0),
                step: None,
                runs: Vec::new(),
                error: None,
            },
            cancel: CancelToken::default(),
            file_pass: spec.file_pass,
            replaces: spec.replaces,
            held: spec.waits_for_index,
            slot,
            visible: slot.is_none() && after.is_none(),
            work: Some(work),
            result: None,
            taken: false,
            finish: None,
            read: false,
            forget: false,
            after,
            last_emit: Instant::now(),
        };
        st.active.insert(id);
        job.info.step = st.pending_step(&job);
        self.report(&mut job);
        st.jobs.insert(id, job);
        st.queues[queue_of(spec.priority)].push_back(id);
        self.refresh_steps(&mut st);
        drop(st);
        self.work.notify_all();
        id
    }

    /// Fil de travail d'une file.
    fn run_worker(self: &Arc<Self>, priority: Priority) {
        loop {
            let mut st = self.lock();
            let id = loop {
                if st.shutdown {
                    return;
                }
                if let Some(id) = st.take_next(priority) {
                    break id;
                }
                st = self.work.wait(st).unwrap_or_else(PoisonError::into_inner);
            };
            let job = st.jobs.get_mut(&id).expect("tâche en file connue");
            job.info.state = JobState::Running;
            job.info.step = None;
            let work = job.work.take().expect("travail pas encore lancé");
            let ctx = JobCtx {
                id,
                cancel: job.cancel.clone(),
                inner: Arc::clone(self),
            };
            self.report(job);
            self.refresh_steps(&mut st);
            drop(st);
            self.tick.notify_one();
            if priority == Priority::Background {
                // Pendant une navigation, le travail de fond attend avant de démarrer (D5).
                self.gate.yield_point();
            }
            let outcome = if ctx.cancel.is_cancelled() {
                drop(work);
                Err(ApiError::Cancelled)
            } else {
                catch_unwind(AssertUnwindSafe(|| work(&ctx))).unwrap_or_else(|_| {
                    Err(ApiError::Internal {
                        message: MsgRef::plain(messages::API_INTERNAL),
                    })
                })
            };
            let mut trash = Trash::new();
            let mut st = self.lock();
            self.finish(&mut st, id, outcome, &mut trash);
            drop(st);
        }
    }

    /// Fil `ma-sched-tick` : rend chaque tâche en cours au moins une fois par
    /// [`PROGRESS_HEARTBEAT`].
    fn run_heartbeat(&self) {
        let mut st = self.lock();
        loop {
            if st.shutdown {
                return;
            }
            let now = Instant::now();
            let mut next: Option<Instant> = None;
            let State { active, jobs, .. } = &mut *st;
            for id in active.iter() {
                let job = jobs.get_mut(id).expect("tâche active connue");
                if !job.listed() || job.info.state != JobState::Running {
                    continue;
                }
                if now.duration_since(job.last_emit) >= self.heartbeat {
                    self.report(job);
                }
                let due = job.last_emit + self.heartbeat;
                next = Some(next.map_or(due, |n| n.min(due)));
            }
            st = match next {
                Some(due) => {
                    self.tick
                        .wait_timeout(st, due.saturating_duration_since(now))
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                }
                None => self.tick.wait(st).unwrap_or_else(PoisonError::into_inner),
            };
        }
    }
}

/// Compte un fil vivant ; sa sortie (même par une panique) réveille `shutdown`.
struct Alive(Arc<Inner>);

impl Drop for Alive {
    fn drop(&mut self) {
        let mut st = self.0.lock();
        st.alive -= 1;
        drop(st);
        self.0.exited.notify_all();
    }
}

/// Fin d'une requête attendue dans son budget.
pub(crate) enum Awaited {
    /// Finie dans le budget : son issue, la tâche retirée.
    Finished(Outcome),
    /// Budget épuisé : la tâche continue, visible.
    Deferred,
}

/// Ordonnanceur à fils dédiés (voir la doc du module).
pub(crate) struct Scheduler {
    inner: Arc<Inner>,
    threads: Mutex<Vec<thread::JoinHandle<()>>>,
}

impl Scheduler {
    /// Lance les fils de travail et le fil `ma-sched-tick`. Si un fil ne peut être créé, ceux
    /// déjà lancés sont arrêtés et l'erreur est rendue.
    pub fn new(events: Arc<EventHub>, gate: Arc<NavGate>) -> std::io::Result<Scheduler> {
        Self::with_heartbeat(events, gate, PROGRESS_HEARTBEAT)
    }

    /// [`Scheduler::new`], le fil `ma-sched-tick` battant toutes les `heartbeat`.
    fn with_heartbeat(
        events: Arc<EventHub>,
        gate: Arc<NavGate>,
        heartbeat: Duration,
    ) -> std::io::Result<Scheduler> {
        let sched = Scheduler {
            inner: Arc::new(Inner {
                state: Mutex::new(State::default()),
                work: Condvar::new(),
                done: Condvar::new(),
                tick: Condvar::new(),
                exited: Condvar::new(),
                events,
                gate,
                heartbeat,
            }),
            threads: Mutex::new(Vec::new()),
        };
        for (name, priority) in WORKERS {
            sched.spawn(name, move |inner| inner.run_worker(priority))?;
        }
        sched.spawn("ma-sched-tick", |inner| inner.run_heartbeat())?;
        Ok(sched)
    }

    fn spawn(
        &self,
        name: &str,
        body: impl FnOnce(&Arc<Inner>) + Send + 'static,
    ) -> std::io::Result<()> {
        let inner = Arc::clone(&self.inner);
        // Compté avant le lancement : le fil le décompte en sortant.
        self.inner.lock().alive += 1;
        let spawned = thread::Builder::new().name(name.into()).spawn(move || {
            let alive = Alive(inner);
            body(&alive.0);
        });
        match spawned {
            Ok(handle) => {
                self.threads
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(handle);
                Ok(())
            }
            Err(e) => {
                self.inner.lock().alive -= 1;
                Err(e)
            }
        }
    }

    /// Annule toutes les tâches, arrête les fils et les joint. Attend au plus `timeout` que les
    /// fils se comptent sortis, plus la fin de la sortie des fils déjà comptés sortis (leur
    /// jonction, bornée : ils n'ont plus qu'à rendre la main). Rend les noms des fils qui ne se
    /// sont pas arrêtés à temps (un travail qui ignore son jeton) ; ils sont gardés, non joints.
    ///
    /// - **Appel depuis un fil de l'ordonnanceur** (un travail qui lâche le dernier `Engine`) :
    ///   ce fil n'est ni attendu ni joint (il sort de lui-même au retour de son travail), et
    ///   n'est pas compté bloqué.
    /// - **Appel suivant** : rien n'est plus attendu ; les fils gardés qui sont sortis depuis
    ///   sont joints, les autres sont de nouveau nommés.
    /// - **Appels simultanés** : non coordonnés. Le second prend la liste des fils vide (le
    ///   premier les tient) et rend `Ok(())` sans attendre, alors que le premier attend encore ;
    ///   seul le premier dit les fils bloqués. Le seul appelant, `Drop for Engine`, appelle une
    ///   fois par ordonnanceur. Les faire attendre l'un l'autre (verrou d'arrêt) bloquerait un
    ///   appel venu d'un fil de l'ordonnanceur jusqu'au délai du premier, qui le compterait
    ///   alors bloqué : c'est le cas qu'on exclut plus haut.
    pub fn shutdown(&self, timeout: Duration) -> Result<(), Vec<String>> {
        let deadline = Instant::now() + timeout;
        let me = thread::current().id();
        let mut trash = Trash::new();
        let mut st = self.inner.lock();
        let again = std::mem::replace(&mut st.shutdown, true);
        let active: Vec<JobId> = st.active.iter().copied().collect();
        for id in active {
            self.inner.cancel(&mut st, id, &mut trash);
        }
        self.inner.work.notify_all();
        self.inner.tick.notify_all();
        self.inner.done.notify_all();
        drop(st);
        let mut handles =
            std::mem::take(&mut *self.threads.lock().unwrap_or_else(PoisonError::into_inner));
        // Le fil appelant, s'il est de l'ordonnanceur : lâché (détaché), jamais attendu.
        let own = handles
            .iter()
            .position(|h| h.thread().id() == me)
            .map(|i| handles.swap_remove(i));
        let mut st = self.inner.lock();
        let others = |st: &State| st.alive.saturating_sub(usize::from(own.is_some()));
        while !again && others(&st) > 0 {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            st = self
                .inner
                .exited
                .wait_timeout(st, deadline - now)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        // Tous les autres fils ont passé leur sortie (`Alive` lâché) : chacun finit de rendre la
        // main, `is_finished` peut encore être faux un instant ; la jonction n'attend que cela.
        let all_out = others(&st) == 0;
        drop(st);
        drop(own);
        let mut stuck = Vec::new();
        let mut kept = Vec::new();
        for handle in handles {
            if all_out || handle.is_finished() {
                // Sorti : la jonction n'attend pas (ou à peine). Un fil n'a pas de panique à
                // rendre (les travaux sont protégés).
                let _ = handle.join();
            } else {
                stuck.push(handle.thread().name().unwrap_or_default().to_owned());
                kept.push(handle);
            }
        }
        self.threads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(kept);
        if stuck.is_empty() { Ok(()) } else { Err(stuck) }
    }

    /// Soumet une tâche. `run` rend `Ok(résultat)` (gardé pour [`Scheduler::take_result`]),
    /// `Err(ApiError::Cancelled)` ou une autre erreur.
    pub fn submit<T: Send + 'static>(
        &self,
        spec: JobSpec,
        run: impl FnOnce(&JobCtx) -> Result<T, ApiError> + Send + 'static,
    ) -> JobId {
        let mut trash = Trash::new();
        self.inner.enqueue(spec, None, None, erase(run), &mut trash)
    }

    /// Soumet une tâche qui suit `after` : tant que `after` n'a pas fini, elle n'est ni listée
    /// (ni `jobs()`, ni événement), ni admise ; elle l'est sous le même verrou que la fin de
    /// `after`. Annulée d'ici là, elle est retirée sans avoir été listée, et ses propres
    /// suivantes suivent alors ce qu'elle suivait ; `after` annulée par le remplacement de la
    /// nouvelle tâche (`JobSpec::replaces`) : de même. `after` inconnue ou finie : comme
    /// [`Scheduler::submit`]. Tant que `after` n'a pas fini, réservée aux tâches qui ne sont ni des
    /// passes de fichier ni retenues par l'index (vérifié en débogage) ; `after` finie, toute
    /// tâche.
    pub fn submit_after<T: Send + 'static>(
        &self,
        spec: JobSpec,
        after: Option<JobId>,
        run: impl FnOnce(&JobCtx) -> Result<T, ApiError> + Send + 'static,
    ) -> JobId {
        let mut trash = Trash::new();
        self.inner
            .enqueue(spec, None, after, erase(run), &mut trash)
    }

    /// Requête `slot` : annule les requêtes différées encore en cours du même `(session, slot)`,
    /// retire celles qui sont finies, puis admet `run` sans la rendre visible.
    pub(crate) fn enqueue_query<T: Send + 'static>(
        &self,
        session: SessionId,
        slot: &'static str,
        run: impl FnOnce(&JobCtx) -> Result<T, ApiError> + Send + 'static,
    ) -> JobId {
        let mut trash = Trash::new();
        {
            let mut st = self.inner.lock();
            let older: Vec<JobId> = st
                .jobs
                .values()
                .filter(|j| j.visible && j.info.session == session && j.slot == Some(slot))
                .map(|j| j.info.job)
                .collect();
            for id in older {
                if st.active.contains(&id) {
                    self.inner.cancel(&mut st, id, &mut trash);
                } else {
                    st.remove(id, &mut trash);
                }
            }
        }
        let spec = JobSpec {
            session,
            kind: JobKind::Query,
            priority: Priority::Interactive,
            file_pass: false,
            replaces: None,
            waits_for_index: false,
        };
        self.inner
            .enqueue(spec, Some(slot), None, erase(run), &mut trash)
    }

    /// Attend la fin de la requête `job` de `session` jusqu'à `deadline` ; au-delà, la rend
    /// visible. Une requête d'une session fermée rend `SessionClosed` sans jamais devenir visible.
    pub(crate) fn await_query(&self, session: SessionId, job: JobId, deadline: Instant) -> Awaited {
        let mut trash = Trash::new();
        let mut st = self.inner.lock();
        loop {
            let closed = Awaited::Finished(Err(ApiError::SessionClosed { session }));
            let Some(j) = st.jobs.get_mut(&job) else {
                // Retirée par la fermeture de sa session.
                return closed;
            };
            if j.forget {
                return closed;
            }
            if j.finish.is_some() {
                let outcome = take_outcome(j);
                st.remove(job, &mut trash);
                return Awaited::Finished(outcome);
            }
            let now = Instant::now();
            if now >= deadline {
                j.visible = true;
                self.inner.report(j);
                drop(st);
                self.inner.tick.notify_one();
                return Awaited::Deferred;
            }
            st = self
                .inner
                .done
                .wait_timeout(st, deadline - now)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Résultat d'une tâche finie : `NotReady { reason: JobRunning }` tant qu'elle ne l'est pas,
    /// `UnknownJob` si elle est inconnue ou son résultat déjà pris, ou l'erreur de la tâche. Une
    /// requête dont le résultat est pris est retirée.
    pub fn take_result<T: 'static>(&self, job: JobId) -> Result<T, ApiError> {
        let mut trash = Trash::new();
        let mut st = self.inner.lock();
        let unknown = ApiError::UnknownJob { job };
        let Some(j) = st.jobs.get_mut(&job).filter(|j| j.listed() && !j.taken) else {
            return Err(unknown);
        };
        if j.finish.is_none() {
            return Err(ApiError::NotReady {
                reason: NotReadyReason::JobRunning,
            });
        }
        let outcome = take_outcome(j);
        j.taken = true;
        if j.info.kind == JobKind::Query {
            st.remove(job, &mut trash);
        }
        drop(st);
        downcast(outcome)
    }

    /// Annule la tâche ; rend la main sans attendre son arrêt. Une tâche finie reste telle quelle.
    pub fn cancel(&self, job: JobId) -> Result<(), ApiError> {
        let mut trash = Trash::new();
        let mut st = self.inner.lock();
        if !st.jobs.get(&job).is_some_and(Job::listed) {
            return Err(ApiError::UnknownJob { job });
        }
        self.inner.cancel(&mut st, job, &mut trash);
        Ok(())
    }

    /// Annule toutes les tâches non finies de la session (tests : le moteur ferme une session par
    /// [`Scheduler::close_session`]).
    #[cfg(test)]
    pub fn cancel_session(&self, session: SessionId) {
        let mut trash = Trash::new();
        let mut st = self.inner.lock();
        for id in st.of_session(session, true) {
            self.inner.cancel(&mut st, id, &mut trash);
        }
    }

    /// Fermeture de la session : ses tâches sont annulées et oubliées (les finies tout de suite,
    /// les autres dès leur fin, qui est encore émise).
    pub fn close_session(&self, session: SessionId) {
        let mut trash = Trash::new();
        let mut st = self.inner.lock();
        let ids = st.of_session(session, false);
        // Toutes oubliées avant d'en annuler aucune : la fin de l'une ne liste ni n'émet celles
        // qui la suivent.
        for id in &ids {
            st.jobs.get_mut(id).expect("tâche listée").forget = true;
        }
        for id in ids {
            if st.active.contains(&id) {
                self.inner.cancel(&mut st, id, &mut trash);
            } else {
                st.remove(id, &mut trash);
            }
        }
        drop(st);
        // Une requête de la session qui attend sa fin rend `SessionClosed` tout de suite.
        self.inner.done.notify_all();
    }

    /// Admet les tâches de la session retenues jusqu'à la fin de son indexation
    /// (`JobSpec::waits_for_index`).
    pub fn release_held(&self, session: SessionId) {
        let mut st = self.inner.lock();
        let held: Vec<JobId> = st
            .of_session(session, true)
            .into_iter()
            .filter(|id| st.jobs[id].held)
            .collect();
        if held.is_empty() {
            return;
        }
        for id in held {
            st.jobs.get_mut(&id).expect("tâche active connue").held = false;
        }
        self.inner.refresh_steps(&mut st);
        drop(st);
        self.inner.work.notify_all();
    }

    /// Annule les tâches de la session encore retenues jusqu'à la fin de son indexation (index
    /// arrêté ou en échec : elles ne seraient jamais admises) ; elles finissent `Cancelled`.
    pub fn cancel_held(&self, session: SessionId) {
        let mut trash = Trash::new();
        let mut st = self.inner.lock();
        let held: Vec<JobId> = st
            .of_session(session, true)
            .into_iter()
            .filter(|id| st.jobs[id].held)
            .collect();
        for id in held {
            self.inner.cancel(&mut st, id, &mut trash);
        }
    }

    /// État d'une tâche listée ; `None` si elle est inconnue (retirée, ou requête pas encore
    /// différée).
    pub fn job_state(&self, job: JobId) -> Option<JobState> {
        self.inner
            .lock()
            .jobs
            .get(&job)
            .filter(|j| j.listed())
            .map(|j| j.info.state)
    }

    /// Genre de la tâche qui retient `job` ([`State::blocker`]) ; `None` : rien ne la retient, ou elle n'attend
    /// plus.
    pub fn waits_behind(&self, job: JobId) -> Option<JobKind> {
        let st = self.inner.lock();
        let job = st.jobs.get(&job)?;
        (job.info.state == JobState::Pending)
            .then(|| st.blocker(job))
            .flatten()
            .map(|o| o.info.kind)
    }

    /// Session d'une tâche listée ; `None` si la tâche est inconnue (ou pas encore différée).
    pub fn job_session(&self, job: JobId) -> Option<SessionId> {
        self.inner
            .lock()
            .jobs
            .get(&job)
            .filter(|j| j.listed())
            .map(|j| j.info.session)
    }

    /// Attend au plus `timeout` que les tâches non finies de la session, oubliées comprises, aient
    /// rendu ; rend `true` si c'est le cas. Les requêtes ne sont pas attendues : elles lisent sur
    /// la voie « requêtes » de la base, que `Store::discard` interrompt.
    pub fn wait_session(&self, session: SessionId, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut st = self.inner.lock();
        loop {
            let running = st.active.iter().any(|id| {
                let j = &st.jobs[id];
                j.info.session == session && j.info.kind != JobKind::Query
            });
            if !running {
                return true;
            }
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            st = self
                .inner
                .done
                .wait_timeout(st, deadline - now)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Tâches de la session par identifiant ; les finies rendues ici comptent comme lues.
    pub fn jobs(&self, session: SessionId) -> Vec<JobInfo> {
        let mut st = self.inner.lock();
        let mut out: Vec<JobInfo> = st
            .jobs
            .values_mut()
            .filter(|j| j.listed() && j.info.session == session)
            .map(|j| {
                if j.finish.is_some() {
                    j.read = true;
                }
                j.info.clone()
            })
            .collect();
        out.sort_by_key(|j| j.job.0);
        out
    }

    #[cfg(test)]
    fn unfinished(&self) -> usize {
        self.inner.lock().active.len()
    }
}

impl Drop for Scheduler {
    /// [`Scheduler::shutdown`] borné à [`SHUTDOWN_TIMEOUT`] ; les fils qui ne s'arrêtent pas à
    /// temps restent détachés (personne à qui le dire ici).
    fn drop(&mut self) {
        let _ = self.shutdown(SHUTDOWN_TIMEOUT);
    }
}

/// Efface le type du résultat de `run`.
fn erase<T: Send + 'static>(
    run: impl FnOnce(&JobCtx) -> Result<T, ApiError> + Send + 'static,
) -> Work {
    Box::new(move |ctx| run(ctx).map(|v| Box::new(v) as Box<dyn Any + Send>))
}

/// Issue d'une tâche finie (son résultat en est retiré).
fn take_outcome(job: &mut Job) -> Outcome {
    match job.info.state {
        JobState::Done => job
            .result
            .take()
            .ok_or(ApiError::UnknownJob { job: job.info.job }),
        JobState::Cancelled => Err(ApiError::Cancelled),
        _ => Err(job.info.error.clone().unwrap_or(ApiError::Internal {
            message: MsgRef::plain(messages::API_INTERNAL),
        })),
    }
}

/// Résultat typé ; un type demandé qui n'est pas celui de la tâche est une erreur interne.
pub(crate) fn downcast<T: 'static>(outcome: Outcome) -> Result<T, ApiError> {
    outcome?
        .downcast::<T>()
        .map(|v| *v)
        .map_err(|_| ApiError::Internal {
            message: MsgRef::plain(messages::API_INTERNAL),
        })
}

/// Erreur qui, la tâche annulée, la fait finir `Cancelled` : la fermeture de la session supprime
/// la base (`Io{Discarded}`) ou arrête l'indexation (`NotReady{IndexIncomplete}`) sous la tâche,
/// ou une lecture du fichier échoue (`Io{Truncated}`, `Io{Modified}`). Seule compte l'annulation
/// demandée avant la fin de la tâche (jeton levé quand `finish` la lit), quelle que soit l'heure
/// de l'erreur : survenue avant ou après la demande, l'utilisateur a demandé l'arrêt et la tâche
/// n'a pas fini avant ; la cause de lecture, perdue, ne lui apprendrait rien.
fn cancel_aftermath(e: &ApiError) -> bool {
    matches!(
        e,
        ApiError::Cancelled
            | ApiError::Io {
                kind: IoKind::Discarded | IoKind::Truncated | IoKind::Modified,
                ..
            }
            | ApiError::NotReady {
                reason: NotReadyReason::IndexIncomplete
            }
    )
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::atomic::AtomicUsize;
    use std::thread::sleep;
    use std::time::Instant;

    use super::*;
    use crate::api::{AnalysisKind, Event, JobState, MsgRef, NotReadyReason, Reply};
    use crate::events::{EVENT_QUEUE_CAP, EventReceiver};
    use crate::messages;

    const S: SessionId = SessionId(1);

    fn setup() -> (Scheduler, EventReceiver) {
        setup_with(Arc::new(NavGate::default()))
    }

    fn setup_with(gate: Arc<NavGate>) -> (Scheduler, EventReceiver) {
        let (hub, rx) = EventHub::new();
        let sched = Scheduler::new(Arc::new(hub), gate).expect("ordonnanceur");
        (sched, rx)
    }

    fn spec(session: SessionId, priority: Priority) -> JobSpec {
        JobSpec {
            session,
            kind: JobKind::Transport,
            priority,
            file_pass: false,
            replaces: None,
            waits_for_index: false,
        }
    }

    fn bg() -> JobSpec {
        spec(S, Priority::Background)
    }

    /// Travail de `total`, qui consulte son jeton toutes les 10 ms.
    fn cancellable(ctx: &JobCtx, total: Duration) -> Result<(), ApiError> {
        let start = Instant::now();
        while start.elapsed() < total {
            if ctx.cancel.is_cancelled() {
                return Err(ApiError::Cancelled);
            }
            sleep(Duration::from_millis(10));
        }
        Ok(())
    }

    /// Travail qui tient jusqu'à `release` (ou son annulation).
    fn hold(ctx: &JobCtx, release: &AtomicBool) -> Result<(), ApiError> {
        while !release.load(Ordering::Acquire) {
            if ctx.cancel.is_cancelled() {
                return Err(ApiError::Cancelled);
            }
            sleep(Duration::from_millis(2));
        }
        Ok(())
    }

    fn info(sched: &Scheduler, session: SessionId, id: JobId) -> Option<JobInfo> {
        sched.jobs(session).into_iter().find(|j| j.job == id)
    }

    fn state(sched: &Scheduler, id: JobId) -> Option<JobState> {
        info(sched, S, id).map(|j| j.state)
    }

    fn wait_until(timeout: Duration, mut cond: impl FnMut() -> bool) -> bool {
        let start = Instant::now();
        while start.elapsed() < timeout {
            if cond() {
                return true;
            }
            sleep(Duration::from_millis(2));
        }
        cond()
    }

    /// Drapeau que le corps d'une tâche pose à son début, et son attente (au plus 5 s). L'état
    /// `Running` ne suffit pas : entre lui et le corps, le fil passe la barrière de navigation, et
    /// une tâche annulée là n'exécute pas son corps (Tâche 17c : tests rouges avec 30 ms injectées
    /// à cet endroit, comme sous charge).
    fn body_flag() -> Arc<AtomicBool> {
        Arc::new(AtomicBool::new(false))
    }

    fn body_started(flag: &AtomicBool) -> bool {
        wait_until(Duration::from_secs(5), || flag.load(Ordering::SeqCst))
    }

    /// Attend que toutes les tâches soient finies tant qu'elles avancent : faux seulement si
    /// aucune ne finit pendant `stall`. Le temps total dépend de la machine (des centaines de
    /// tâches), pas ce que le test vérifie.
    fn wait_drained(sched: &Scheduler, stall: Duration) -> bool {
        let mut left = sched.unfinished();
        let mut since = Instant::now();
        while left > 0 {
            if since.elapsed() > stall {
                return false;
            }
            sleep(Duration::from_millis(2));
            let now = sched.unfinished();
            if now < left {
                left = now;
                since = Instant::now();
            }
        }
        true
    }

    fn is_final(state: JobState) -> bool {
        matches!(
            state,
            JobState::Done | JobState::Cancelled | JobState::Failed
        )
    }

    /// Lit le canal jusqu'à la fin de chacune des tâches `ids`.
    fn finals(rx: &EventReceiver, ids: &[JobId], timeout: Duration) -> HashMap<JobId, JobInfo> {
        let start = Instant::now();
        let mut got = HashMap::new();
        while got.len() < ids.len() {
            let left = timeout.saturating_sub(start.elapsed());
            match rx.recv_timeout(left) {
                Some(Event::Job { job }) if ids.contains(&job.job) && is_final(job.state) => {
                    got.insert(job.job, job);
                }
                Some(_) => {}
                None => panic!("fins reçues {got:?} sur {ids:?} en {timeout:?}"),
            }
        }
        got
    }

    fn deferred<T>(r: Result<Reply<T>, ApiError>) -> JobId {
        match r {
            Ok(Reply::Deferred { session, job }) => {
                assert_eq!(session, S);
                job
            }
            Ok(Reply::Ready { .. }) => panic!("rendue dans le budget"),
            Err(e) => panic!("erreur : {e:?}"),
        }
    }

    #[test]
    fn interactive_work_never_waits_behind_background_work() {
        let (sched, _rx) = setup();
        for _ in 0..4 {
            sched.submit(bg(), |ctx| cancellable(ctx, Duration::from_secs(1)));
        }
        assert!(wait_until(Duration::from_secs(1), || {
            sched
                .jobs(S)
                .iter()
                .filter(|j| j.state == JobState::Running)
                .count()
                == 2
        }));
        let start = Instant::now();
        let r = sched.query(S, "fast", |_| {
            sleep(Duration::from_millis(1));
            Ok(7_u32)
        });
        let elapsed = start.elapsed();
        assert_eq!(
            r,
            Ok(Reply::Ready {
                session: S,
                value: 7
            })
        );
        assert!(
            elapsed < Duration::from_millis(50),
            "requête en {elapsed:?}"
        );
        // Une requête rendue dans le budget ne laisse pas de tâche.
        assert_eq!(sched.jobs(S).len(), 4);
    }

    #[test]
    fn slow_query_is_deferred_after_the_budget() {
        let (sched, rx) = setup();
        let start = Instant::now();
        let r = sched.query(S, "slow", |_| {
            sleep(Duration::from_millis(400));
            Ok(42_u32)
        });
        let elapsed = start.elapsed();
        let job = deferred(r);
        assert!(
            (Duration::from_millis(80)..Duration::from_millis(250)).contains(&elapsed),
            "différée après {elapsed:?}"
        );
        let listed = info(&sched, S, job).expect("tâche différée listée");
        assert_eq!(listed.kind, JobKind::Query);
        assert_eq!(listed.priority, Priority::Interactive);
        assert_eq!(
            sched.take_result::<u32>(job),
            Err(ApiError::NotReady {
                reason: NotReadyReason::JobRunning
            })
        );
        let done = finals(&rx, &[job], Duration::from_secs(2));
        assert_eq!(done[&job].state, JobState::Done);
        assert_eq!(sched.take_result::<u32>(job), Ok(42));
        assert_eq!(
            sched.take_result::<u32>(job),
            Err(ApiError::UnknownJob { job })
        );
        assert_eq!(info(&sched, S, job), None, "retirée une fois prise");
    }

    #[test]
    fn newer_query_of_the_same_slot_cancels_the_older() {
        let (sched, rx) = setup();
        let slow = |ctx: &JobCtx| cancellable(ctx, Duration::from_millis(300)).map(|()| 1_u8);
        let a = deferred(sched.query(S, "s", slow));
        let b = deferred(sched.query(S, "s", slow));
        let got = finals(&rx, &[a, b], Duration::from_secs(2));
        assert_eq!(got[&a].state, JobState::Cancelled);
        assert_eq!(got[&b].state, JobState::Done);
        // La requête suivante du même créneau retire la tâche finie dont le résultat n'a pas été
        // pris.
        assert_eq!(
            sched.query(S, "s", |_| Ok(2_u8)),
            Ok(Reply::Ready {
                session: S,
                value: 2
            })
        );
        assert_eq!(
            sched.take_result::<u8>(b),
            Err(ApiError::UnknownJob { job: b })
        );
        // D'un autre créneau, les deux finissent.
        let c = deferred(sched.query(S, "x", slow));
        let d = deferred(sched.query(S, "y", slow));
        let got = finals(&rx, &[c, d], Duration::from_secs(2));
        assert_eq!(got[&c].state, JobState::Done);
        assert_eq!(got[&d].state, JobState::Done);
        assert_eq!(sched.take_result::<u8>(c), Ok(1));
    }

    #[test]
    fn cancelled_job_that_then_fails_finishes_cancelled() {
        let (sched, rx) = setup();
        let discarded = || ApiError::Io {
            kind: crate::api::IoKind::Discarded,
            net: None,
        };
        let begun = body_flag();
        let flag = Arc::clone(&begun);
        let id = sched.submit(bg(), move |ctx| {
            flag.store(true, Ordering::SeqCst);
            while !ctx.cancel.is_cancelled() {
                sleep(Duration::from_millis(2));
            }
            // La base a été supprimée sous la tâche : elle rend l'erreur de la lecture.
            Err::<(), _>(discarded())
        });
        assert!(body_started(&begun));
        sched.cancel(id).expect("annulation");
        let got = finals(&rx, &[id], Duration::from_secs(2));
        assert_eq!(got[&id].state, JobState::Cancelled);
        assert_eq!(got[&id].error, None);
        // Sans annulation, la même erreur est un échec.
        let failed = sched.submit(bg(), move |_| Err::<(), _>(discarded()));
        let got = finals(&rx, &[failed], Duration::from_secs(2));
        assert_eq!(got[&failed].state, JobState::Failed);
    }

    #[test]
    fn read_error_after_cancel_finishes_cancelled() {
        // Lecture du fichier en échec (tronqué, modifié) après l'annulation : `Cancelled`. Sans
        // délai mesuré (revue finale M6a R-m10) : la tâche signale son départ, l'annulation suit,
        // les attentes ne sont bornées que par une garde large qui ne sert qu'en cas de blocage.
        const GUARD: Duration = Duration::from_secs(60);
        let (sched, rx) = setup();
        for kind in [crate::api::IoKind::Truncated, crate::api::IoKind::Modified] {
            let (started_tx, started) = std::sync::mpsc::channel();
            let id = sched.submit(bg(), move |ctx| {
                let _ = started_tx.send(());
                while !ctx.cancel.is_cancelled() {
                    sleep(Duration::from_millis(2));
                }
                Err::<(), _>(ApiError::Io { kind, net: None })
            });
            started.recv_timeout(GUARD).expect("tâche lancée");
            sched.cancel(id).expect("annulation");
            let got = finals(&rx, &[id], GUARD);
            assert_eq!(got[&id].state, JobState::Cancelled, "{kind:?}");
            assert_eq!(got[&id].error, None);
            // Sans annulation, la même erreur est un échec.
            let failed = sched.submit(bg(), move |_| {
                Err::<(), _>(ApiError::Io { kind, net: None })
            });
            let got = finals(&rx, &[failed], GUARD);
            assert_eq!(got[&failed].state, JobState::Failed);
        }
    }

    #[test]
    fn cancelled_job_that_panics_or_fails_otherwise_finishes_failed() {
        let (sched, rx) = setup();
        // Annulée entre `Running` et le début de son corps, une tâche finit `Cancelled` sans être
        // exécutée : on attend que chaque corps ait démarré (et non le seul état `Running`).
        let started = [
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
        ];
        let until_cancelled = |ctx: &JobCtx, started: &AtomicBool| {
            started.store(true, Ordering::SeqCst);
            while !ctx.cancel.is_cancelled() {
                sleep(Duration::from_millis(2));
            }
        };
        let flag = Arc::clone(&started[0]);
        let panics = sched.submit(bg(), move |ctx| -> Result<(), ApiError> {
            until_cancelled(ctx, &flag);
            panic!("panique après l'annulation");
        });
        let flag = Arc::clone(&started[1]);
        let fails = sched.submit(bg(), move |ctx| -> Result<(), ApiError> {
            until_cancelled(ctx, &flag);
            Err(ApiError::Io {
                kind: crate::api::IoKind::AccessDenied,
                net: None,
            })
        });
        for (id, flag) in [panics, fails].into_iter().zip(&started) {
            assert!(wait_until(Duration::from_secs(1), || flag.load(Ordering::SeqCst)));
            sched.cancel(id).expect("annulation");
        }
        let got = finals(&rx, &[panics, fails], Duration::from_secs(2));
        assert_eq!(got[&panics].state, JobState::Failed);
        assert!(
            matches!(&got[&panics].error, Some(ApiError::Internal { message }) if *message == MsgRef::plain(messages::API_INTERNAL)),
            "{:?}",
            got[&panics].error
        );
        assert_eq!(got[&fails].state, JobState::Failed);
        assert_eq!(
            got[&fails].error,
            Some(ApiError::Io {
                kind: crate::api::IoKind::AccessDenied,
                net: None
            })
        );
    }

    #[test]
    fn job_session_names_listed_jobs_only() {
        let (sched, _rx) = setup();
        let other = SessionId(2);
        let id = sched.submit(spec(other, Priority::Background), |_| Ok(()));
        assert_eq!(sched.job_session(id), Some(other));
        assert_eq!(sched.job_session(JobId(u64::MAX)), None);
        // Une requête pas encore différée n'est pas listée.
        let release = Arc::new(AtomicBool::new(false));
        let r = Arc::clone(&release);
        let q = sched.enqueue_query(S, "t", move |ctx| hold(ctx, &r));
        assert_eq!(sched.job_session(q), None);
        release.store(true, Ordering::Release);
        sched.close_session(other);
        assert_eq!(sched.job_session(id), None);
    }

    #[test]
    fn wait_session_waits_for_background_jobs_not_queries() {
        let (sched, _rx) = setup();
        // Une requête qui ignore son jeton : jamais attendue.
        let query = Arc::new(AtomicBool::new(false));
        let q = Arc::clone(&query);
        let _ = sched.enqueue_query(S, "t", move |_| {
            while !q.load(Ordering::Acquire) {
                sleep(Duration::from_millis(2));
            }
            Ok(())
        });
        // Une tâche de fond qui ignore son jeton jusqu'à `release`, son corps commencé.
        let release = Arc::new(AtomicBool::new(false));
        let r = Arc::clone(&release);
        let begun = body_flag();
        let flag = Arc::clone(&begun);
        let _ = sched.submit(bg(), move |_| {
            flag.store(true, Ordering::SeqCst);
            while !r.load(Ordering::Acquire) {
                sleep(Duration::from_millis(2));
            }
            Ok(())
        });
        assert!(body_started(&begun));
        sched.close_session(S);
        assert!(!sched.wait_session(S, Duration::from_millis(50)));
        assert!(sched.wait_session(SessionId(9), Duration::ZERO));
        let releaser = {
            let release = Arc::clone(&release);
            std::thread::spawn(move || {
                sleep(Duration::from_millis(30));
                release.store(true, Ordering::Release);
            })
        };
        assert!(sched.wait_session(S, Duration::from_secs(5)));
        releaser.join().unwrap();
        query.store(true, Ordering::Release);
    }

    #[test]
    #[ma_trace::covers("PERF.JOB.01")]
    fn cancelled_job_stops_under_500ms() {
        let (sched, rx) = setup();
        let begun = body_flag();
        let flag = Arc::clone(&begun);
        let id = sched.submit(bg(), move |ctx| {
            flag.store(true, Ordering::SeqCst);
            cancellable(ctx, Duration::from_secs(10))
        });
        assert!(body_started(&begun));
        let start = Instant::now();
        sched.cancel(id).expect("annulation");
        let returned = start.elapsed();
        assert!(
            returned < Duration::from_millis(100),
            "cancel en {returned:?}"
        );
        let got = finals(&rx, &[id], Duration::from_secs(2));
        let stopped = start.elapsed();
        assert_eq!(got[&id].state, JobState::Cancelled);
        assert!(
            stopped < Duration::from_millis(500),
            "arrêtée en {stopped:?}"
        );

        // Une tâche en attente finit `Cancelled` sans être exécutée.
        let release = Arc::new(AtomicBool::new(false));
        let blockers: Vec<JobId> = (0..2)
            .map(|_| {
                let release = Arc::clone(&release);
                sched.submit(bg(), move |ctx| hold(ctx, &release))
            })
            .collect();
        assert!(wait_until(Duration::from_secs(1), || blockers
            .iter()
            .all(|b| state(&sched, *b) == Some(JobState::Running))));
        let ran = Arc::new(AtomicBool::new(false));
        let pending = {
            let ran = Arc::clone(&ran);
            sched.submit(bg(), move |_| {
                ran.store(true, Ordering::Release);
                Ok(())
            })
        };
        assert_eq!(state(&sched, pending), Some(JobState::Pending));
        sched.cancel(pending).expect("annulation");
        assert_eq!(state(&sched, pending), Some(JobState::Cancelled));
        release.store(true, Ordering::Release);
        let marker = sched.submit(bg(), |_| Ok(()));
        finals(&rx, &[marker], Duration::from_secs(2));
        assert!(!ran.load(Ordering::Acquire), "tâche annulée exécutée");
        assert_eq!(
            sched.cancel(JobId(u64::MAX)),
            Err(ApiError::UnknownJob {
                job: JobId(u64::MAX)
            })
        );
        // Annuler une tâche finie ne change rien.
        assert_eq!(sched.cancel(marker), Ok(()));
        assert_eq!(state(&sched, marker), Some(JobState::Done));
    }

    #[test]
    fn only_one_file_pass_runs_at_a_time() {
        let (sched, rx) = setup();
        let running = Arc::new(AtomicUsize::new(0));
        let max = Arc::new(AtomicUsize::new(0));
        let release = Arc::new(AtomicBool::new(false));
        let passes: Vec<JobId> = (0..3)
            .map(|_| {
                let (running, max, release) =
                    (Arc::clone(&running), Arc::clone(&max), Arc::clone(&release));
                let spec = JobSpec {
                    file_pass: true,
                    ..bg()
                };
                sched.submit(spec, move |ctx| {
                    let now = running.fetch_add(1, Ordering::AcqRel) + 1;
                    max.fetch_max(now, Ordering::AcqRel);
                    let r = hold(ctx, &release);
                    running.fetch_sub(1, Ordering::AcqRel);
                    r
                })
            })
            .collect();
        assert!(wait_until(Duration::from_secs(1), || state(
            &sched, passes[0]
        ) == Some(
            JobState::Running
        )));
        for p in &passes[1..] {
            let j = info(&sched, S, *p).expect("listée");
            assert_eq!(j.state, JobState::Pending);
            assert_eq!(j.step, Some(JobStep::WaitingForSlot));
        }
        // Une tâche qui n'est pas une passe de fichier tourne pendant ce temps.
        let other = sched.submit(bg(), |_| Ok(()));
        let got = finals(&rx, &[other], Duration::from_secs(2));
        assert_eq!(got[&other].state, JobState::Done);
        assert_eq!(state(&sched, passes[0]), Some(JobState::Running));
        release.store(true, Ordering::Release);
        let got = finals(&rx, &passes, Duration::from_secs(2));
        assert!(got.values().all(|j| j.state == JobState::Done));
        assert_eq!(max.load(Ordering::Acquire), MAX_FILE_PASSES);
    }

    #[test]
    fn held_job_waits_for_its_release_without_holding_the_slot() {
        let (sched, rx) = setup();
        let held = |session| JobSpec {
            file_pass: true,
            waits_for_index: true,
            ..spec(session, Priority::Background)
        };
        let a = sched.submit(held(S), |_| Ok(()));
        let j = info(&sched, S, a).expect("listée");
        assert_eq!(
            (j.state, j.step),
            (JobState::Pending, Some(JobStep::WaitingForIndex))
        );
        // Une passe d'une autre session, soumise après, n'attend pas la tâche retenue.
        let other = SessionId(2);
        let b = sched.submit(
            JobSpec {
                file_pass: true,
                ..spec(other, Priority::Background)
            },
            |_| Ok(()),
        );
        let got = finals(&rx, &[b], Duration::from_secs(2));
        assert_eq!(got[&b].state, JobState::Done);
        assert_eq!(state(&sched, a), Some(JobState::Pending));
        // La libération d'une autre session ne l'admet pas ; celle de sa session, si.
        sched.release_held(other);
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(state(&sched, a), Some(JobState::Pending));
        sched.release_held(S);
        let got = finals(&rx, &[a], Duration::from_secs(2));
        assert_eq!(got[&a].state, JobState::Done);
        // Retenue puis annulée (index arrêté) : `Cancelled` sans être exécutée.
        let ran = Arc::new(AtomicBool::new(false));
        let c = {
            let ran = Arc::clone(&ran);
            sched.submit(held(S), move |_| {
                ran.store(true, Ordering::Release);
                Ok(())
            })
        };
        sched.cancel_held(S);
        let got = finals(&rx, &[c], Duration::from_secs(2));
        assert_eq!(got[&c].state, JobState::Cancelled);
        assert!(!ran.load(Ordering::Acquire));
        assert_eq!(sched.job_state(c), Some(JobState::Cancelled));
    }

    /// Tâche qui en suit une autre : ni listée ni lancée tant que la première n'a pas fini ;
    /// listée sous le verrou de cette fin, si bien que `jobs()` ne les voit jamais en vie
    /// ensemble. Annulée avant, elle n'est jamais listée.
    #[test]
    fn chained_job_is_listed_when_the_one_it_follows_finishes() {
        let (sched, rx) = setup();
        let release = Arc::new(AtomicBool::new(false));
        let first = {
            let release = Arc::clone(&release);
            sched.submit(bg(), move |ctx| hold(ctx, &release))
        };
        assert!(wait_until(Duration::from_secs(2), || state(&sched, first)
            == Some(JobState::Running)));
        let ran = Arc::new(AtomicBool::new(false));
        let next = {
            let ran = Arc::clone(&ran);
            sched.submit_after(bg(), Some(first), move |_| {
                ran.store(true, Ordering::Release);
                Ok(())
            })
        };
        sleep(Duration::from_millis(30));
        assert_eq!(
            info(&sched, S, next),
            None,
            "listée avant la fin de la première"
        );
        assert!(
            !ran.load(Ordering::Acquire),
            "lancée avant la fin de la première"
        );
        // Relevé continu pendant la fin de `first` : jamais deux tâches en vie. Le premier relevé
        // précède la libération (barrière) : sous charge, le fil de relevé pourrait sinon ne
        // tourner qu'une fois les deux tâches finies et ne voir aucune tâche en vie.
        let sampled = std::sync::Barrier::new(2);
        let (before, live_max) = std::thread::scope(|scope| {
            let w = scope.spawn(|| {
                let live = |jobs: &[JobInfo]| -> Vec<JobId> {
                    jobs.iter()
                        .filter(|j| !is_final(j.state))
                        .map(|j| j.job)
                        .collect()
                };
                let before = live(&sched.jobs(S));
                let mut live_max = before.len();
                sampled.wait();
                let deadline = Instant::now() + Duration::from_secs(2);
                while Instant::now() < deadline {
                    let jobs = sched.jobs(S);
                    live_max = live_max.max(live(&jobs).len());
                    if jobs.iter().any(|j| j.job == next && is_final(j.state)) {
                        break;
                    }
                }
                (before, live_max)
            });
            sampled.wait();
            release.store(true, Ordering::Release);
            w.join().expect("relevé")
        });
        assert_eq!(
            before,
            vec![first],
            "avant la libération, seule la première est en vie"
        );
        assert_eq!(live_max, 1);
        let got = finals(&rx, &[first, next], Duration::from_secs(2));
        assert_eq!(
            (got[&first].state, got[&next].state),
            (JobState::Done, JobState::Done)
        );
        assert!(ran.load(Ordering::Acquire));
        // Suit une tâche finie : comme `submit`.
        let late = sched.submit_after(bg(), Some(first), |_| Ok(()));
        assert_eq!(
            finals(&rx, &[late], Duration::from_secs(2))[&late].state,
            JobState::Done
        );
        // Annulée pendant qu'elle suit : jamais listée, jamais lancée.
        release.store(false, Ordering::Release);
        let blocker = {
            let release = Arc::clone(&release);
            sched.submit(bg(), move |ctx| hold(ctx, &release))
        };
        assert!(wait_until(Duration::from_secs(2), || state(
            &sched, blocker
        ) == Some(
            JobState::Running
        )));
        let follower = sched.submit_after(bg(), Some(blocker), |_| -> Result<(), ApiError> {
            panic!("lancée")
        });
        sched.cancel_session(S);
        assert_eq!(
            finals(&rx, &[blocker], Duration::from_secs(2))[&blocker].state,
            JobState::Cancelled
        );
        assert_eq!(info(&sched, S, follower), None);
        assert_eq!(sched.unfinished(), 0);
    }

    /// Une tâche d'un genre mesuré (export compris) finie avant tout relevé d'avancement finit à 1
    /// (jamais `None` selon le minutage), annulée elle garde sa dernière valeur ; une requête n'a
    /// pas de mesure.
    #[test]
    fn measured_jobs_end_at_one_even_without_a_report() {
        let (sched, rx) = setup();
        let ids: Vec<JobId> = [
            JobKind::Index,
            JobKind::Transport,
            JobKind::SyntaxCheck,
            JobKind::Export,
            JobKind::Timing,
            JobKind::Buffers,
        ]
        .into_iter()
        .map(|kind| sched.submit(JobSpec { kind, ..bg() }, |_| Ok(())))
        .collect();
        let rebuild = sched.submit(
            JobSpec {
                kind: JobKind::SearchRebuild,
                ..bg()
            },
            |_| Ok(()),
        );
        let got = finals(
            &rx,
            &[&ids[..], &[rebuild]].concat(),
            Duration::from_secs(2),
        );
        for id in &ids {
            assert_eq!(got[id].progress, Some(1.0), "{:?}", got[id].kind);
        }
        assert_eq!(got[&rebuild].progress, None);
        // Annulée (ou en échec) : la dernière valeur relevée reste.
        let stopped = sched.submit(
            JobSpec {
                kind: JobKind::Export,
                ..bg()
            },
            |ctx| -> Result<(), ApiError> {
                ctx.progress(0.25, None);
                Err(ApiError::Cancelled)
            },
        );
        let got = finals(&rx, &[stopped], Duration::from_secs(2));
        assert_eq!(
            (got[&stopped].state, got[&stopped].progress),
            (JobState::Cancelled, Some(0.25))
        );
        let held = sched.submit(
            JobSpec {
                kind: JobKind::Index,
                waits_for_index: true,
                ..bg()
            },
            |_| Ok(()),
        );
        assert_eq!(info(&sched, S, held).and_then(|j| j.progress), Some(0.0));
        sched.cancel_held(S);
    }

    /// `after` déjà finie : la tâche qui la suit est soumise comme par `submit`, quelle qu'elle
    /// soit (passe de fichier, retenue par l'index) ; la vérification de débogage ne s'applique
    /// qu'à une tâche qui attend vraiment.
    #[test]
    fn following_a_finished_job_accepts_any_job() {
        let (sched, rx) = setup();
        let first = sched.submit(bg(), |_| Ok(()));
        finals(&rx, &[first], Duration::from_secs(2));
        let pass = sched.submit_after(
            JobSpec {
                file_pass: true,
                ..bg()
            },
            Some(first),
            |_| Ok(()),
        );
        assert_eq!(
            finals(&rx, &[pass], Duration::from_secs(2))[&pass].state,
            JobState::Done
        );
        let held = sched.submit_after(
            JobSpec {
                waits_for_index: true,
                ..bg()
            },
            Some(first),
            |_| Ok(()),
        );
        assert_eq!(state(&sched, held), Some(JobState::Pending));
        sched.cancel_held(S);
    }

    /// Toute tâche `Event::Job` du canal, lue sans attendre.
    fn job_events(rx: &EventReceiver) -> Vec<JobInfo> {
        std::iter::from_fn(|| rx.try_recv())
            .filter_map(|e| match e {
                Event::Job { job } => Some(job),
                _ => None,
            })
            .collect()
    }

    /// Prédécesseur en attente (`Pending`, retenu) annulé par le remplacement de la tâche qui le
    /// suit : elle ne l'attend pas pour toujours, elle est listée et lancée.
    #[test]
    fn a_follower_that_replaces_its_pending_predecessor_runs() {
        let (sched, rx) = setup();
        let keyed = |waits_for_index| JobSpec {
            replaces: Some("k".into()),
            waits_for_index,
            ..bg()
        };
        let pending = sched.submit(keyed(true), |_| Ok(()));
        assert_eq!(state(&sched, pending), Some(JobState::Pending));
        let next = sched.submit_after(keyed(false), Some(pending), |_| Ok(()));
        let got = finals(&rx, &[pending, next], Duration::from_secs(2));
        assert_eq!(got[&pending].state, JobState::Cancelled);
        assert_eq!(got[&next].state, JobState::Done);
        assert_eq!(sched.unfinished(), 0);
    }

    /// Chaîne `first` ← `second` ← `third` : `second`, pas encore listée, est annulée (par
    /// remplacement) ; `third` hérite de ce qu'elle suivait et reste invisible jusqu'à la fin de
    /// `first`.
    #[test]
    fn a_cancelled_follower_hands_its_predecessor_on() {
        let (sched, rx) = setup();
        let release = Arc::new(AtomicBool::new(false));
        let first = {
            let release = Arc::clone(&release);
            sched.submit(bg(), move |ctx| hold(ctx, &release))
        };
        assert!(wait_until(Duration::from_secs(2), || state(&sched, first)
            == Some(JobState::Running)));
        let keyed = JobSpec {
            replaces: Some("k".into()),
            ..bg()
        };
        let second = sched.submit_after(keyed, Some(first), |_| Ok(()));
        let third = sched.submit_after(bg(), Some(second), |_| Ok(()));
        // Remplace `second` : la seule façon d'annuler une tâche pas encore listée sans annuler
        // `first`.
        let replacer = sched.submit(
            JobSpec {
                replaces: Some("k".into()),
                waits_for_index: true,
                ..bg()
            },
            |_| Ok(()),
        );
        sleep(Duration::from_millis(30));
        assert_eq!(info(&sched, S, third), None, "listée avant la fin de first");
        assert_eq!(info(&sched, S, second), None);
        release.store(true, Ordering::Release);
        let got = finals(&rx, &[first, third], Duration::from_secs(2));
        assert_eq!(
            (got[&first].state, got[&third].state),
            (JobState::Done, JobState::Done)
        );
        sched.cancel_held(S);
        finals(&rx, &[replacer], Duration::from_secs(2));
        assert!(
            job_events(&rx).iter().all(|j| j.job != second),
            "second émise"
        );
    }

    /// Fermeture : une tâche qui suit une autre n'est jamais émise, quel que soit l'ordre dans
    /// lequel la fermeture annule les deux (table sans ordre : seize essais).
    #[test]
    fn closing_a_session_never_lists_a_follower() {
        let (sched, rx) = setup();
        for i in 0..16 {
            let session = SessionId(10 + i);
            let held = JobSpec {
                waits_for_index: true,
                ..spec(session, Priority::Background)
            };
            let first = sched.submit(held, |_| Ok(()));
            let next =
                sched.submit_after(spec(session, Priority::Background), Some(first), |_| Ok(()));
            sched.close_session(session);
            assert!(wait_until(Duration::from_secs(2), || sched.unfinished() == 0));
            let events = job_events(&rx);
            assert!(
                events.iter().all(|j| j.job != next),
                "essai {i} : tâche suivante émise : {events:?}"
            );
        }
    }

    #[test]
    fn replacing_job_cancels_and_waits_for_the_old_one() {
        let (sched, rx) = setup();
        let running = Arc::new(AtomicUsize::new(0));
        let max = Arc::new(AtomicUsize::new(0));
        let mut ids = Vec::new();
        for _ in 0..10 {
            let (running, max) = (Arc::clone(&running), Arc::clone(&max));
            let spec = JobSpec {
                replaces: Some("tr".into()),
                ..bg()
            };
            ids.push(sched.submit(spec, move |ctx| {
                let now = running.fetch_add(1, Ordering::AcqRel) + 1;
                max.fetch_max(now, Ordering::AcqRel);
                let r = cancellable(ctx, Duration::from_millis(300));
                running.fetch_sub(1, Ordering::AcqRel);
                r
            }));
            sleep(Duration::from_millis(10));
        }
        let got = finals(&rx, &ids, Duration::from_secs(5));
        let (last, older) = ids.split_last().expect("10 tâches");
        assert_eq!(got[last].state, JobState::Done);
        for id in older {
            assert_eq!(got[id].state, JobState::Cancelled, "{id:?}");
        }
        assert_eq!(max.load(Ordering::Acquire), 1);
    }

    #[test]
    fn panicking_job_fails_and_the_pool_survives() {
        let (sched, rx) = setup();
        let panics: Vec<JobId> = (0..2)
            .map(|_| {
                sched.submit(bg(), |_| -> Result<(), ApiError> {
                    panic!("tâche en échec")
                })
            })
            .collect();
        let got = finals(&rx, &panics, Duration::from_secs(2));
        let internal = ApiError::Internal {
            message: MsgRef::plain(messages::API_INTERNAL),
        };
        for id in &panics {
            assert_eq!(got[id].state, JobState::Failed);
            assert_eq!(got[id].error.as_ref(), Some(&internal));
        }
        // Les deux fils de fond ont survécu.
        let after: Vec<JobId> = (0..2).map(|_| sched.submit(bg(), |_| Ok(()))).collect();
        let got = finals(&rx, &after, Duration::from_secs(2));
        assert!(got.values().all(|j| j.state == JobState::Done));
        assert_eq!(
            sched.query(S, "p", |_| -> Result<(), ApiError> {
                panic!("requête en échec")
            }),
            Err(internal)
        );
        assert_eq!(
            sched.query(S, "p", |_| Ok(1_u8)),
            Ok(Reply::Ready {
                session: S,
                value: 1
            })
        );
    }

    #[test]
    fn cancel_session_cancels_every_job_of_that_session_only() {
        let (sched, rx) = setup();
        let other = SessionId(2);
        let long = |ctx: &JobCtx| cancellable(ctx, Duration::from_secs(10));
        let mine: Vec<JobId> = (0..3).map(|_| sched.submit(bg(), long)).collect();
        assert!(wait_until(Duration::from_secs(1), || state(
            &sched, mine[1]
        ) == Some(
            JobState::Running
        )));
        let theirs = [
            sched.submit(spec(other, Priority::Interactive), |ctx| {
                cancellable(ctx, Duration::from_millis(200))
            }),
            sched.submit(spec(other, Priority::Background), |_| Ok(())),
        ];
        sched.cancel_session(S);
        let all: Vec<JobId> = mine.iter().chain(&theirs).copied().collect();
        let got = finals(&rx, &all, Duration::from_secs(2));
        assert!(mine.iter().all(|id| got[id].state == JobState::Cancelled));
        assert!(theirs.iter().all(|id| got[id].state == JobState::Done));
        assert_eq!(sched.jobs(S).len(), 3, "les tâches finies restent listées");
    }

    #[test]
    fn closing_a_session_forgets_its_jobs() {
        let (sched, rx) = setup();
        let done = sched.submit(bg(), |_| Ok(()));
        finals(&rx, &[done], Duration::from_secs(2));
        let running = sched.submit(bg(), |ctx| cancellable(ctx, Duration::from_secs(10)));
        let kept = sched.submit(spec(SessionId(2), Priority::Background), |_| Ok(()));
        assert!(wait_until(Duration::from_secs(1), || state(
            &sched, running
        ) == Some(
            JobState::Running
        )));
        sched.close_session(S);
        assert_eq!(sched.jobs(S), Vec::new());
        // La fin de la tâche en cours est encore rendue.
        let got = finals(&rx, &[running, kept], Duration::from_secs(2));
        assert_eq!(got[&running].state, JobState::Cancelled);
        assert!(wait_until(Duration::from_secs(1), || sched.unfinished() == 0));
        assert_eq!(sched.jobs(S), Vec::new());
        assert_eq!(
            sched.take_result::<()>(done),
            Err(ApiError::UnknownJob { job: done })
        );
        assert_eq!(sched.jobs(SessionId(2)).len(), 1);
    }

    #[test]
    fn unread_finals_survive_an_overflow_and_are_evicted_once_listed() {
        let (sched, rx) = setup();
        let n = EVENT_QUEUE_CAP + 76;
        let ids: Vec<JobId> = (0..n).map(|_| sched.submit(bg(), |_| Ok(()))).collect();
        assert!(wait_drained(&sched, Duration::from_secs(5)));
        // Personne n'a lu : un seul `Resync`, en tête, et aucune fin n'a été retirée.
        let events: Vec<Event> = std::iter::from_fn(|| rx.try_recv()).collect();
        assert_eq!(events.first(), Some(&Event::Resync));
        assert_eq!(events.iter().filter(|e| **e == Event::Resync).count(), 1);
        let listed = sched.jobs(S);
        assert!(n > MAX_FINISHED_JOBS);
        assert_eq!(listed.len(), n);
        assert!(listed.iter().all(|j| j.state == JobState::Done));
        assert_eq!(listed.iter().map(|j| j.job).collect::<Vec<_>>(), ids);
        // Lues par `jobs()`, elles peuvent maintenant être retirées, les plus anciennes d'abord.
        let last = sched.submit(bg(), |_| Ok(()));
        assert!(wait_drained(&sched, Duration::from_secs(5)));
        let listed = sched.jobs(S);
        assert_eq!(listed.len(), MAX_FINISHED_JOBS);
        assert_eq!(listed.last().map(|j| j.job), Some(last));
        // Retirées par ordre de fin, qui suit celui de soumission à un fil de fond près.
        let evicted: Vec<JobId> = ids
            .iter()
            .filter(|id| !listed.iter().any(|j| j.job == **id))
            .copied()
            .collect();
        assert_eq!(evicted.len(), n + 1 - MAX_FINISHED_JOBS);
        assert!(evicted.iter().all(|id| *id <= ids[evicted.len()]));
    }

    #[test]
    fn finals_read_on_the_channel_may_be_evicted() {
        let (sched, rx) = setup();
        let ids: Vec<JobId> = (0..=MAX_FINISHED_JOBS)
            .map(|_| {
                let id = sched.submit(bg(), |_| Ok(()));
                finals(&rx, &[id], Duration::from_secs(2));
                id
            })
            .collect();
        // Sans `jobs()` : seules les fins rendues par le canal sont lues ; la plus ancienne part.
        let listed = sched.jobs(S);
        assert_eq!(listed.len(), MAX_FINISHED_JOBS);
        assert_eq!(listed.first().map(|j| j.job), Some(ids[1]));
        assert_eq!(listed.last().map(|j| j.job), ids.last().copied());
    }

    #[test]
    fn running_job_reports_progress_at_least_once_per_second() {
        let (sched, rx) = setup();
        let id = sched.submit(bg(), |ctx| {
            ctx.progress(0.5, Some(JobStep::Reading));
            ctx.set_runs(vec![RunRef {
                kind: AnalysisKind::Tr101290,
                run: 3,
            }]);
            sleep(Duration::from_millis(2_500));
            Ok(())
        });
        let start = Instant::now();
        let mut seen = Vec::new();
        loop {
            match rx.recv_timeout(Duration::from_secs(5)) {
                Some(Event::Job { job }) if job.job == id => {
                    let last = is_final(job.state);
                    seen.push((start.elapsed(), job));
                    if last {
                        break;
                    }
                }
                Some(_) => {}
                None => panic!("pas de fin : {seen:?}"),
            }
        }
        let running: Vec<&JobInfo> = seen
            .iter()
            .map(|(_, j)| j)
            .filter(|j| j.state == JobState::Running)
            .collect();
        // Au moins le lancement et un battement ; l'écart entre deux rendus dit le reste.
        assert!(running.len() >= 2, "{seen:?}");
        let latest = running.last().expect("en cours");
        assert_eq!(latest.progress, Some(0.5));
        assert_eq!(latest.step, Some(JobStep::Reading));
        assert_eq!(latest.runs.len(), 1);
        for pair in seen.windows(2) {
            let gap = pair[1].0.saturating_sub(pair[0].0);
            assert!(gap < Duration::from_millis(1_500), "silence de {gap:?}");
        }
        let (_, done) = seen.last().expect("fin");
        assert_eq!(done.state, JobState::Done);
        assert_eq!(done.progress, Some(1.0));
        assert_eq!(done.step, None);
        assert_eq!(done.runs.len(), 1);
    }

    #[test]
    fn background_job_waits_at_the_gate_before_starting() {
        let gate = Arc::new(NavGate::default());
        let (sched, rx) = setup_with(Arc::clone(&gate));
        // Les fils de fond sont au repos, en attente de travail.
        let warm = sched.submit(bg(), |_| Ok(()));
        finals(&rx, &[warm], Duration::from_secs(2));
        let nav = gate.nav_begin();
        let submitted = Instant::now();
        let id = sched.submit(bg(), move |_| Ok(submitted.elapsed()));
        finals(&rx, &[id], Duration::from_secs(2));
        let started = sched.take_result::<Duration>(id).expect("résultat");
        assert!(
            started >= Duration::from_millis(90),
            "lancée après {started:?} en pleine navigation"
        );
        // Une tâche interactive n'attend pas à la barrière.
        let start = Instant::now();
        assert_eq!(
            sched.query(S, "q", |_| Ok(1_u8)),
            Ok(Reply::Ready {
                session: S,
                value: 1
            })
        );
        assert!(start.elapsed() < Duration::from_millis(50));
        drop(nav);
    }

    #[test]
    fn shutdown_joins_every_thread() {
        let (sched, _rx) = setup();
        sched.submit(bg(), |ctx| cancellable(ctx, Duration::from_secs(10)));
        sched.submit(spec(S, Priority::Interactive), |ctx| {
            cancellable(ctx, Duration::from_secs(10))
        });
        assert!(wait_until(Duration::from_secs(1), || sched
            .jobs(S)
            .iter()
            .all(|j| j.state == JobState::Running)));
        let start = Instant::now();
        assert_eq!(sched.shutdown(SHUTDOWN_TIMEOUT), Ok(()));
        assert!(start.elapsed() < SHUTDOWN_TIMEOUT);
        assert!(sched.threads.lock().expect("fils").is_empty());
        assert_eq!(sched.inner.lock().alive, 0);
        assert_eq!(sched.shutdown(SHUTDOWN_TIMEOUT), Ok(()));
    }

    #[test]
    fn shutdown_names_a_thread_that_does_not_stop() {
        let (sched, _rx) = setup();
        let begun = body_flag();
        let flag = Arc::clone(&begun);
        sched.submit(bg(), move |_| {
            flag.store(true, Ordering::SeqCst);
            sleep(Duration::from_millis(400));
            Ok(())
        });
        assert!(body_started(&begun));
        let stuck = sched
            .shutdown(Duration::from_millis(50))
            .expect_err("un travail ignore son jeton");
        assert_eq!(stuck.len(), 1, "{stuck:?}");
        assert!(stuck[0].starts_with("ma-bg-"), "{stuck:?}");
        // Un second appel, sans attendre, nomme encore le fil tant qu'il tourne, puis plus rien
        // une fois qu'il est sorti (il est alors joint).
        let start = Instant::now();
        assert_eq!(sched.shutdown(SHUTDOWN_TIMEOUT), Err(stuck));
        assert!(
            start.elapsed() < SHUTDOWN_TIMEOUT,
            "second appel qui attend"
        );
        assert!(wait_until(Duration::from_secs(2), || sched
            .inner
            .lock()
            .alive
            == 0));
        assert_eq!(sched.shutdown(SHUTDOWN_TIMEOUT), Ok(()));
        assert!(sched.threads.lock().expect("fils").is_empty());
    }

    /// Arrêt demandé depuis un fil de l'ordonnanceur (dernier `Engine` lâché par un travail) : le
    /// fil appelant n'est ni attendu ni joint, l'arrêt ne se dit pas bloqué.
    #[test]
    fn shutdown_from_a_scheduler_thread_excludes_it() {
        let (sched, _rx) = setup();
        let sched = Arc::new(sched);
        let (tx, got) = std::sync::mpsc::channel();
        let s = Arc::clone(&sched);
        sched.submit(bg(), move |_| {
            let start = Instant::now();
            let r = s.shutdown(SHUTDOWN_TIMEOUT);
            tx.send((r, start.elapsed())).expect("envoi");
            Ok(())
        });
        let (r, took) = got
            .recv_timeout(Duration::from_secs(5))
            .expect("arrêt rendu");
        assert_eq!(r, Ok(()), "fil appelant déclaré bloqué");
        assert!(took < SHUTDOWN_TIMEOUT, "fil appelant attendu : {took:?}");
    }

    #[test]
    fn closed_session_job_emits_nothing_but_its_final() {
        // Battement de 20 ms : le travail qui ignore son jeton en couvre six, sans durer la
        // seconde de `PROGRESS_HEARTBEAT`.
        let beat = Duration::from_millis(20);
        let (hub, rx) = EventHub::new();
        let sched = Scheduler::with_heartbeat(Arc::new(hub), Arc::new(NavGate::default()), beat)
            .expect("ordonnanceur");
        // Avant la fermeture, progression 0,1 ; après (jeton levé, ignoré six battements), 0,9.
        let begun = body_flag();
        let flag = Arc::clone(&begun);
        let id = sched.submit(bg(), move |ctx| -> Result<(), ApiError> {
            flag.store(true, Ordering::SeqCst);
            while !ctx.cancel.is_cancelled() {
                ctx.progress(0.1, None);
                sleep(Duration::from_millis(10));
            }
            let start = Instant::now();
            while start.elapsed() < beat * 6 {
                ctx.progress(0.9, None);
                sleep(Duration::from_millis(10));
            }
            Err(ApiError::Cancelled)
        });
        assert!(body_started(&begun));
        sched.close_session(S);
        let mut fin = None;
        while fin.is_none() {
            match rx.recv_timeout(Duration::from_secs(3)) {
                Some(Event::Job { job }) if job.job == id => {
                    if is_final(job.state) {
                        fin = Some(job);
                    } else {
                        assert_ne!(job.progress, Some(0.9), "rendue après la fermeture");
                    }
                }
                Some(_) => {}
                None => panic!("pas de fin"),
            }
        }
        assert_eq!(fin.map(|j| j.state), Some(JobState::Cancelled));
    }

    #[test]
    fn query_of_a_closed_session_is_never_deferred() {
        let (sched, rx) = setup();
        let sched = Arc::new(sched);
        let caller = {
            let sched = Arc::clone(&sched);
            std::thread::spawn(move || {
                sched.query(S, "q", |_| {
                    // Ignore son jeton : la requête dépasse son budget.
                    sleep(Duration::from_millis(300));
                    Ok(1_u8)
                })
            })
        };
        sleep(Duration::from_millis(20));
        sched.close_session(S);
        assert_eq!(
            caller.join().expect("appelant"),
            Err(ApiError::SessionClosed { session: S })
        );
        assert!(wait_until(Duration::from_secs(2), || sched.unfinished() == 0));
        let events: Vec<Event> = std::iter::from_fn(|| rx.try_recv()).collect();
        assert!(
            !events.iter().any(|e| matches!(e, Event::Job { .. })),
            "{events:?}"
        );
        assert_eq!(sched.jobs(S), Vec::new());
    }

    #[test]
    fn file_pass_slot_is_shared_across_sessions() {
        let (sched, rx) = setup();
        let release = Arc::new(AtomicBool::new(false));
        let pass = |session| JobSpec {
            file_pass: true,
            ..spec(session, Priority::Background)
        };
        let old = {
            let release = Arc::clone(&release);
            sched.submit(pass(S), move |ctx| hold(ctx, &release))
        };
        assert!(wait_until(Duration::from_secs(1), || state(&sched, old)
            == Some(JobState::Running)));
        let other = SessionId(2);
        let new = sched.submit(pass(other), |_| Ok(()));
        let waiting = info(&sched, other, new).expect("listée");
        assert_eq!(waiting.state, JobState::Pending);
        assert_eq!(waiting.step, Some(JobStep::WaitingForSlot));
        release.store(true, Ordering::Release);
        let got = finals(&rx, &[old, new], Duration::from_secs(2));
        assert!(got.values().all(|j| j.state == JobState::Done));
    }
}
