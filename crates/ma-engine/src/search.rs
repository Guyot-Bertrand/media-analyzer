//! Index de recherche du rapport dans la langue des réglages (RPT.TABLE.01).
//!
//! La base est créée avec le rendu de la langue des réglages du moment. Un changement de langue
//! (ou une langue changée pendant l'ouverture) demande une reconstruction (`Store::rebuild_search`,
//! faite d'un bloc par l'écrivain, sans annulation possible). État par session ([`Search`]) :
//!
//! - `wanted` : langue demandée par le dernier `Core::sync_search` ; `applied` : langue de
//!   l'index en base (création, puis dernière reconstruction réussie).
//! - Au plus **une** tâche `SearchRebuild` en vie par session, vue par `jobs()` comme par le
//!   moteur (`worker`), et au plus **un** fil `ma-search` (`thread`). Une demande pendant qu'une
//!   tâche vit ne soumet rien : la tâche reconstruit tant que `applied != wanted`, toujours vers
//!   la dernière langue demandée. Au plus une reconstruction tourne, une autre attend ; la
//!   dernière langue gagne.
//! - La tâche relâche `worker` dès qu'elle décide de finir (sous le verrou de la session, pour
//!   qu'aucune demande ne se perde), avant que l'ordonnanceur la marque finie : la tâche suivante
//!   est donc soumise **à la suite** de la précédente (`Scheduler::submit_after`), invisible
//!   jusqu'à sa fin et listée sous le même verrou que celle-ci.
//! - `thread` est levé avant le lancement du fil et baissé par le fil lui-même en dernier
//!   (`ThreadEnd` : après l'envoi de son issue, le réaccord d'un orphelin et le lâcher de ses
//!   captures ; il ne reste que la référence à la session et la sortie du fil) : un nouveau fil
//!   n'est lancé qu'une fois l'ancien sorti du code de l'application. La tâche joint son fil
//!   après en avoir reçu l'issue.
//! - Une tâche annulée (en cours ou en attente, jamais exécutée) ou en échec remet `wanted` à
//!   `applied` : la demande suivante relance. Son fil `ma-search` encore en cours finit seul (la
//!   reconstruction ne s'arrête pas) : réussie, elle met `applied` à jour ; en échec, l'erreur va
//!   au journal (personne n'attend plus son résultat), sauf la base supprimée par la fermeture.
//!   Un fil fini pendant que sa tâche vivait encore, mais dont la tâche est sortie sans prendre
//!   l'issue, est traité comme un orphelin : l'index est réaccordé aux réglages.

use std::sync::{Arc, Weak, mpsc};
use std::thread;
use std::time::Duration;

use ma_store::{Store, StoreError};

use crate::api::{ApiError, JobId, JobResult, Locale, SessionState};
use crate::convert;
use crate::engine::Core;
use crate::fluent::Renderer;
use crate::lifecycle;
use crate::sched::JobCtx;
use crate::session::Session;

/// Attente entre deux relèves d'une reconstruction en cours (annulation, fil `ma-search` d'une
/// tâche annulée).
const REBUILD_POLL: Duration = Duration::from_millis(20);

/// État de l'index de recherche d'une session (voir la documentation du module).
#[derive(Debug, Default)]
pub(crate) struct Search {
    /// Langue demandée ; `None` avant la création de la base.
    pub wanted: Option<Locale>,
    /// Langue de l'index en base.
    pub applied: Option<Locale>,
    /// Jeton de la tâche `SearchRebuild` en vie.
    worker: Option<u64>,
    last_token: u64,
    /// Dernière tâche soumise : la suivante la suit (`Scheduler::submit_after`).
    last_job: Option<JobId>,
    /// Une reconstruction est en cours (de son lancement à son issue publiée).
    rebuilding: bool,
    /// Un fil `ma-search` existe (de son lancement à `ThreadEnd`).
    thread: bool,
}

impl Search {
    /// Base créée dans `locale`.
    pub fn created(&mut self, locale: Locale) {
        self.wanted = Some(locale);
        self.applied = Some(locale);
    }

    /// Demande `locale` ; rend le jeton d'une tâche à soumettre, `None` si la tâche en vie s'en
    /// charge ou si rien n'est à faire (base pas encore créée ; sans tâche en vie, index déjà dans
    /// cette langue et aucun fil `ma-search` en cours). Sans tâche en vie, la décision porte sur
    /// `applied`, jamais sur une demande antérieure.
    pub fn request(&mut self, locale: Locale) -> Option<u64> {
        self.applied?;
        self.wanted = Some(locale);
        if self.worker.is_some() || (self.applied == Some(locale) && !self.rebuilding) {
            return None;
        }
        self.last_token += 1;
        self.worker = Some(self.last_token);
        self.worker
    }

    /// Tâche à suivre par la prochaine soumise.
    pub fn last_job(&self) -> Option<JobId> {
        self.last_job
    }

    /// Tâche `job` soumise pour le jeton rendu par [`Search::request`].
    pub fn submitted(&mut self, job: JobId) {
        self.last_job = Some(job);
    }

    /// Tâche `token` sortie autrement que finie (annulée, en échec, paniquée) ; `unreceived` :
    /// elle avait lancé un fil dont elle n'a pas pris l'issue. Rend `true` si ce fil a déjà
    /// publié son issue sans être orphelin : l'appelant réaccorde alors l'index aux réglages,
    /// comme l'aurait fait l'orphelin.
    fn abandoned(&mut self, token: u64, unreceived: bool) -> bool {
        if self.worker != Some(token) {
            return false;
        }
        self.worker = None;
        self.wanted = self.applied;
        unreceived && !self.rebuilding
    }

    /// Prochaine étape de la tâche en vie ; `Rebuild` marque le fil `ma-search` lancé.
    fn next(&mut self) -> Next {
        if self.thread {
            return Next::Busy;
        }
        if let Some(locale) = self.wanted.filter(|w| self.applied != Some(*w)) {
            self.rebuilding = true;
            self.thread = true;
            Next::Rebuild(locale)
        } else {
            // Sous le même verrou que la relève : une demande qui suit soumet une tâche.
            self.worker = None;
            Next::Done
        }
    }

    /// Fin d'un fil `ma-search` vers `locale` (`ok` : réussie) ; rend `true` si c'était un
    /// orphelin (aucune tâche en vie) : l'appelant réaccorde alors l'index aux réglages.
    fn finished(&mut self, locale: Locale, ok: bool) -> bool {
        self.rebuilding = false;
        if ok {
            self.applied = Some(locale);
        }
        let orphan = self.worker.is_none();
        if orphan {
            self.wanted = self.applied;
        }
        orphan
    }

    /// Toute fin d'un fil `ma-search` (paniqué compris : sa reconstruction n'est plus en cours).
    fn ended(&mut self) {
        self.rebuilding = false;
        self.thread = false;
    }
}

/// Décision de [`Search::next`].
#[derive(Debug, PartialEq, Eq)]
enum Next {
    Done,
    Busy,
    Rebuild(Locale),
}

/// Ce que la tâche fait ensuite.
enum Step {
    /// Index dans la langue voulue : tâche finie.
    Done,
    /// Le fil `ma-search` d'une tâche annulée tourne encore.
    Busy,
    /// Reconstruction lancée vers cette langue : son issue, et son fil à joindre.
    Started(
        mpsc::Receiver<Result<(), StoreError>>,
        thread::JoinHandle<()>,
    ),
}

/// Garde de la tâche : à sa sortie autrement que finie (annulée en attente ou en cours, en
/// échec, paniquée), la tâche n'est plus en vie et `wanted` revient à `applied`. Lâchée hors du
/// verrou de l'ordonnanceur et de celui de la session.
struct Worker {
    core: Weak<Core>,
    session: Arc<Session>,
    store: Arc<Store>,
    token: u64,
    /// Fil lancé dont l'issue n'a pas été prise.
    unreceived: bool,
}

impl Drop for Worker {
    fn drop(&mut self) {
        let resync = self
            .session
            .lock()
            .search
            .abandoned(self.token, self.unreceived);
        if resync && let Some(core) = self.core.upgrade() {
            core.language_changed(&self.session);
        }
    }
}

/// Fin du fil `ma-search`, quelle qu'elle soit (panique comprise) : baisse `thread`. Créée la
/// première dans le corps du fil, lâchée la dernière : après que `rebuild` a rendu et que les
/// captures du fil (moteur, base, canal de l'issue) sont lâchées ; il ne reste ensuite que la
/// référence à la session qu'elle tient.
struct ThreadEnd(Arc<Session>);

impl Drop for ThreadEnd {
    fn drop(&mut self) {
        self.0.lock().search.ended();
    }
}

impl Worker {
    fn step(&self) -> Result<Step, ApiError> {
        let mut d = self.session.lock();
        if d.state == SessionState::Closed {
            return Err(ApiError::Cancelled);
        }
        let locale = match d.search.next() {
            Next::Done => return Ok(Step::Done),
            Next::Busy => return Ok(Step::Busy),
            Next::Rebuild(locale) => locale,
        };
        drop(d);
        let (tx, rx) = mpsc::channel();
        let (core, session, store) = (
            Weak::clone(&self.core),
            Arc::clone(&self.session),
            Arc::clone(&self.store),
        );
        let spawned = thread::Builder::new()
            .name("ma-search".into())
            .spawn(move || {
                let _end = ThreadEnd(Arc::clone(&session));
                // Déclarées après `_end` : lâchées avant elle, en sortie normale comme en panique.
                let (core, session, store, tx) = (core, session, store, tx);
                rebuild(&core, &session, &store, locale, &tx);
            });
        // Fil non lancé : rien ne reconstruit, l'index garde sa langue.
        if let Ok(handle) = spawned {
            Ok(Step::Started(rx, handle))
        } else {
            self.session.lock().search.ended();
            Err(convert::internal())
        }
    }
}

/// Fil `ma-search` : reconstruit dans `locale`, publie l'issue dans l'état de la session, puis
/// la rend à la tâche. Orphelin (sa tâche annulée, aucune autre en vie) : une erreur va au
/// journal et l'index est réaccordé à la langue des réglages (`Core::language_changed`), si bien
/// qu'une fois tout au repos, l'index est dans la langue des réglages ou une reconstruction est
/// soumise.
fn rebuild(
    core: &Weak<Core>,
    session: &Arc<Session>,
    store: &Store,
    locale: Locale,
    tx: &mpsc::Sender<Result<(), StoreError>>,
) {
    let simulated = core
        .upgrade()
        .and_then(|c| c.search_rebuild.clone())
        .and_then(|hook| hook());
    let r = match simulated {
        Some(e) => Err(e),
        None => store.rebuild_search(Arc::new(Renderer::new(locale))),
    };
    let orphan = session.lock().search.finished(locale, r.is_ok());
    if let Err(mpsc::SendError(Err(e))) = tx.send(r)
        && !matches!(e, StoreError::Discarded)
        && let Some(core) = core.upgrade()
    {
        core.log(lifecycle::search_rebuild_failed(&e));
    }
    if orphan && let Some(core) = core.upgrade() {
        core.language_changed(session);
    }
}

/// Tâche `SearchRebuild` de jeton `token` (voir la documentation du module).
pub(crate) fn worker(
    core: Weak<Core>,
    session: Arc<Session>,
    store: Arc<Store>,
    token: u64,
) -> impl FnOnce(&JobCtx) -> Result<JobResult, ApiError> + Send + 'static {
    let mut worker = Worker {
        core,
        session,
        store,
        token,
        unreceived: false,
    };
    move |ctx| {
        loop {
            if ctx.cancel.is_cancelled() {
                return Err(ApiError::Cancelled);
            }
            match worker.step()? {
                Step::Done => return Ok(JobResult::Unit),
                Step::Busy => thread::sleep(REBUILD_POLL),
                Step::Started(rx, handle) => {
                    worker.unreceived = true;
                    let issue = loop {
                        match rx.recv_timeout(REBUILD_POLL) {
                            Ok(r) => break Some(r),
                            Err(mpsc::RecvTimeoutError::Timeout) if ctx.cancel.is_cancelled() => {
                                return Err(ApiError::Cancelled);
                            }
                            Err(mpsc::RecvTimeoutError::Timeout) => {}
                            // Fil paniqué avant l'envoi.
                            Err(mpsc::RecvTimeoutError::Disconnected) => break None,
                        }
                    };
                    worker.unreceived = false;
                    // Jointure bornée : il ne reste au fil que le test d'orphelin (faux : la
                    // tâche vit) et `ThreadEnd`.
                    let _ = handle.join();
                    match issue {
                        Some(Ok(())) => {}
                        Some(Err(e)) => return Err(convert::store_error(&e)),
                        None => return Err(convert::internal()),
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_worker_and_the_last_language_wins() {
        let mut s = Search::default();
        assert_eq!(s.request(Locale::En), None, "base pas encore créée");
        s.created(Locale::Fr);
        assert_eq!(s.request(Locale::Fr), None);
        let t = s.request(Locale::En).expect("tâche");
        // Tâche en vie : les demandes suivantes ne soumettent rien, la dernière gagne.
        assert_eq!(s.request(Locale::Fr), None);
        assert_eq!(s.request(Locale::En), None);
        assert_eq!(s.wanted, Some(Locale::En));
        assert_eq!(s.next(), Next::Rebuild(Locale::En));
        assert_eq!(s.next(), Next::Busy);
        assert!(!s.finished(Locale::En, true), "pas orphelin");
        // Issue publiée, fil pas encore sorti : pas de nouveau fil.
        assert_eq!(s.next(), Next::Busy);
        s.ended();
        assert_eq!(s.next(), Next::Done);
        assert_eq!(s.worker, None);
        // Tâche sortie en échec : la même demande relance.
        let u = s.request(Locale::Fr).expect("tâche");
        assert!(u > t);
        assert!(!s.abandoned(u, false));
        assert!(s.request(Locale::Fr).is_some());
    }

    #[test]
    fn an_orphan_that_succeeds_does_not_hide_a_later_request() {
        // Fr en base ; En demandé, sa tâche annulée pendant la reconstruction.
        let mut s = Search::default();
        s.created(Locale::Fr);
        let t = s.request(Locale::En).expect("tâche");
        assert_eq!(s.next(), Next::Rebuild(Locale::En));
        assert!(
            !s.abandoned(t, true),
            "fil en cours : il réaccordera lui-même"
        );
        // L'orphelin réussit : En en base.
        assert!(s.finished(Locale::En, true), "orphelin");
        assert_eq!(s.applied, Some(Locale::En));
        // Fr redemandé : la tâche attend la sortie de l'orphelin, puis reconstruit.
        let u = s.request(Locale::Fr).expect("reconstruction vers fr");
        assert_eq!(s.next(), Next::Busy);
        s.ended();
        assert_eq!(s.next(), Next::Rebuild(Locale::Fr));
        assert!(!s.finished(Locale::Fr, true));
        s.ended();
        assert_eq!(s.next(), Next::Done);
        assert!(u > t);
        assert_eq!(s.applied, Some(Locale::Fr));
    }

    #[test]
    fn a_request_behind_an_orphan_waits_for_it() {
        let mut s = Search::default();
        s.created(Locale::Fr);
        let t = s.request(Locale::En).expect("tâche");
        assert_eq!(s.next(), Next::Rebuild(Locale::En));
        s.abandoned(t, true);
        // Fr redemandé pendant l'orphelin (Fr encore en base) : une tâche attend l'orphelin.
        let u = s.request(Locale::Fr).expect("tâche derrière l'orphelin");
        assert_eq!(s.next(), Next::Busy);
        // Annulée pendant l'attente, puis l'orphelin réussit : réaccord demandé.
        assert!(!s.abandoned(u, false));
        assert!(s.finished(Locale::En, true));
        assert!(
            s.request(Locale::Fr).is_some(),
            "fr réclamé par le réaccord"
        );
    }

    /// Fil fini (issue publiée, sans être orphelin) pendant que sa tâche sortait sans la prendre
    /// (annulée) : la garde de la tâche demande le réaccord, comme l'orphelin l'aurait fait.
    #[test]
    fn a_task_that_leaves_without_its_finished_issue_resyncs() {
        let mut s = Search::default();
        s.created(Locale::Fr);
        let t = s.request(Locale::En).expect("tâche");
        assert_eq!(s.next(), Next::Rebuild(Locale::En));
        assert!(!s.finished(Locale::En, true), "tâche en vie : pas orphelin");
        assert!(s.abandoned(t, true), "réaccord demandé");
        assert_eq!(s.wanted, s.applied);
    }
}
