//! Index de recherche du rapport dans la langue des réglages (RPT.TABLE.01).
//!
//! La base est créée avec le rendu de la langue des réglages du moment. Un changement de langue
//! (ou une langue changée pendant l'ouverture) demande une reconstruction (`Store::rebuild_search`,
//! faite d'un bloc par l'écrivain, sans annulation possible). État par session ([`Search`]) :
//!
//! - `wanted` : langue demandée par le dernier `Core::sync_search` ; `applied` : langue de
//!   l'index en base (création, puis dernière reconstruction réussie).
//! - Au plus **une** tâche `SearchRebuild` par session (`worker`) et au plus **un** fil
//!   `ma-search` (`rebuilding`). Une demande pendant qu'une tâche vit ne soumet rien : la tâche
//!   reconstruit tant que `applied != wanted`, toujours vers la dernière langue demandée. Au plus
//!   une reconstruction tourne, une autre attend ; la dernière langue gagne.
//! - Une tâche annulée (en cours ou en attente, jamais exécutée) ou en échec remet `wanted` à
//!   `applied` : la demande suivante relance. Son fil `ma-search` encore en cours finit seul (la
//!   reconstruction ne s'arrête pas) : réussie, elle met `applied` à jour ; en échec, l'erreur va
//!   au journal (personne n'attend plus son résultat), sauf la base supprimée par la fermeture.

use std::sync::{Arc, Weak, mpsc};
use std::thread;
use std::time::Duration;

use ma_store::{Store, StoreError};

use crate::api::{ApiError, JobResult, Locale, SessionState};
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
    /// Un fil `ma-search` tourne.
    rebuilding: bool,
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

    /// Tâche `token` sortie autrement que finie (annulée, en échec, paniquée).
    fn abandoned(&mut self, token: u64) {
        if self.worker == Some(token) {
            self.worker = None;
            self.wanted = self.applied;
        }
    }

    /// Prochaine étape de la tâche `token` ; `Started` marque le fil `ma-search` lancé.
    fn next(&mut self) -> Next {
        if self.rebuilding {
            return Next::Busy;
        }
        if let Some(locale) = self.wanted.filter(|w| self.applied != Some(*w)) {
            self.rebuilding = true;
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
    /// Reconstruction lancée vers cette langue.
    Started(mpsc::Receiver<Result<(), StoreError>>),
}

/// Garde de la tâche : à sa sortie autrement que finie (annulée en attente ou en cours, en
/// échec, paniquée), la tâche n'est plus en vie et `wanted` revient à `applied`. Lâchée hors du
/// verrou de l'ordonnanceur et de celui de la session.
struct Worker {
    core: Weak<Core>,
    session: Arc<Session>,
    store: Arc<Store>,
    token: u64,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.session.lock().search.abandoned(self.token);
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
            .spawn(move || rebuild(&core, &session, &store, locale, &tx));
        // Fil non lancé : rien ne reconstruit, l'index garde sa langue.
        if spawned.is_err() {
            self.session.lock().search.rebuilding = false;
            return Err(convert::internal());
        }
        Ok(Step::Started(rx))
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
    if let Some(hook) = core.upgrade().and_then(|c| c.search_rebuild.clone()) {
        hook();
    }
    let r = store.rebuild_search(Arc::new(Renderer::new(locale)));
    let orphan = session.lock().search.finished(locale, r.is_ok());
    if let Err(mpsc::SendError(Err(e))) = tx.send(r)
        && !matches!(e, StoreError::Discarded)
        && let Some(core) = core.upgrade()
    {
        core.log(lifecycle::search_rebuild_failed());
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
    let worker = Worker {
        core,
        session,
        store,
        token,
    };
    move |ctx| {
        loop {
            if ctx.cancel.is_cancelled() {
                return Err(ApiError::Cancelled);
            }
            match worker.step()? {
                Step::Done => return Ok(JobResult::Unit),
                Step::Busy => thread::sleep(REBUILD_POLL),
                Step::Started(rx) => loop {
                    match rx.recv_timeout(REBUILD_POLL) {
                        Ok(Ok(())) => break,
                        Ok(Err(e)) => return Err(convert::store_error(&e)),
                        Err(mpsc::RecvTimeoutError::Timeout) if ctx.cancel.is_cancelled() => {
                            return Err(ApiError::Cancelled);
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                        Err(mpsc::RecvTimeoutError::Disconnected) => {
                            return Err(convert::internal());
                        }
                    }
                },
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
        assert_eq!(s.next(), Next::Done);
        assert_eq!(s.worker, None);
        // Tâche sortie en échec : la même demande relance.
        let u = s.request(Locale::Fr).expect("tâche");
        assert!(u > t);
        s.abandoned(u);
        assert!(s.request(Locale::Fr).is_some());
    }

    #[test]
    fn an_orphan_that_succeeds_does_not_hide_a_later_request() {
        // Fr en base ; En demandé, sa tâche annulée pendant la reconstruction.
        let mut s = Search::default();
        s.created(Locale::Fr);
        let t = s.request(Locale::En).expect("tâche");
        assert_eq!(s.next(), Next::Rebuild(Locale::En));
        s.abandoned(t);
        // L'orphelin réussit : En en base.
        assert!(s.finished(Locale::En, true), "orphelin");
        assert_eq!(s.applied, Some(Locale::En));
        // Fr redemandé : reconstruit.
        let u = s.request(Locale::Fr).expect("reconstruction vers fr");
        assert_eq!(s.next(), Next::Rebuild(Locale::Fr));
        assert!(!s.finished(Locale::Fr, true));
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
        s.abandoned(t);
        // Fr redemandé pendant l'orphelin (Fr encore en base) : une tâche attend l'orphelin.
        let u = s.request(Locale::Fr).expect("tâche derrière l'orphelin");
        assert_eq!(s.next(), Next::Busy);
        // Annulée pendant l'attente, puis l'orphelin réussit : réaccord demandé.
        s.abandoned(u);
        assert!(s.finished(Locale::En, true));
        assert!(
            s.request(Locale::Fr).is_some(),
            "fr réclamé par le réaccord"
        );
    }
}
