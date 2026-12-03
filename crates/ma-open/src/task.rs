//! Ouverture hors du fil appelant (spec M2b §3.4, PERF.JOB.01) et fichier courant (SET.WORK.01).
//!
//! Un `open(2)` sur NFS peut rester bloqué ~100 s (période de grâce d'un serveur qui redémarre)
//! et ne s'interrompt pas (07). [`Opener::start`] fait donc tout le travail d'ouverture sur un
//! fil `ma-open` : [`Registry::probe`] (résolution et lecture de la tête), création de la base
//! ([`Workspace::create_store`]), [`Registry::open_probed`], puis attente de la 1re image
//! ([`MediaFile::wait_first_frame`]). L'appelant observe l'état ([`OpenTask::status`],
//! [`OpenTask::wait`]) et peut abandonner à tout moment ([`OpenTask::abandon`]) :
//!
//! - l'abandon **ne joint jamais** le fil : un fil bloqué dans `open(2)` reste bloqué en
//!   arrière-plan, l'appelant ne l'attend pas ;
//! - la base, rangée dans l'état partagé dès sa création (avant `open_probed`), est supprimée
//!   tout de suite ([`Store::discard`], qui réveille l'écrivain sans l'attendre) ; le média, dès
//!   qu'il existe, est fermé ([`MediaFile::close`], qui annule sans attendre) ;
//! - le fil consulte l'abandon après chaque étape bloquante : abandon constaté ⇒ il ferme ce
//!   qu'il a ouvert et s'arrête ; rien n'est jamais publié après un abandon.
//!
//! [`Current`] tient le fichier courant de l'application : [`Current::switch`] abandonne
//! l'ouverture en cours ou ferme le fichier ouvert (sa base est supprimée, spec §2) avant de
//! lancer la suivante, sans rien attendre.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use ma_core::{Alignment, AuSource, Progress};
use ma_io::IoError;
use ma_store::{Store, StoreOptions, Workspace};

use crate::registry::{
    AlignError, FormatKind, Location, MediaFile, OpenError, Registry, Resolver, VideoTrack,
};

/// État d'une ouverture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OpenStatus {
    /// Ouverture en cours (résolution, détection, base, 1re image).
    Opening,
    /// Fichier prêt : une image est publiée.
    Ready,
    /// Ouverture en échec (erreur identifiée : [`OpenTask::error`], [`Current::error`]).
    Failed,
    /// Abandonnée ou fermée : rien n'est ouvert.
    Abandoned,
}

/// Lance les ouvertures sur un fil `ma-open` (voir la documentation du module).
pub struct Opener {
    registry: Arc<Registry>,
    workspace: Arc<Workspace>,
    resolver: Arc<dyn Resolver>,
    opts: StoreOptions,
}

impl std::fmt::Debug for Opener {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Opener")
            .field("registry", &self.registry)
            .field("workspace", &self.workspace.dir())
            .finish_non_exhaustive()
    }
}

impl Opener {
    #[must_use]
    pub fn new(
        registry: Arc<Registry>,
        workspace: Arc<Workspace>,
        resolver: Arc<dyn Resolver>,
        opts: StoreOptions,
    ) -> Opener {
        Opener {
            registry,
            workspace,
            resolver,
            opts,
        }
    }

    /// Lance l'ouverture de `loc` sur un fil `ma-open` et rend la main aussitôt.
    #[must_use]
    pub fn start(&self, loc: Location) -> OpenTask {
        let shared = Arc::new(Shared::default());
        let job = Job {
            shared: Arc::clone(&shared),
            registry: Arc::clone(&self.registry),
            workspace: Arc::clone(&self.workspace),
            resolver: Arc::clone(&self.resolver),
            opts: self.opts.clone(),
        };
        // Le fil n'est jamais joint : son `JoinHandle` est lâché.
        let spawned = std::thread::Builder::new()
            .name("ma-open".into())
            .spawn(move || job.run(loc));
        if let Err(e) = spawned {
            shared.finish(Err(OpenError::Io(IoError::Os(e))));
        }
        OpenTask {
            shared,
            error: OnceLock::new(),
        }
    }
}

// ------------------------------------------------------------------ état partagé

#[derive(Default)]
struct State {
    /// Fin du fil constatée (`Ready`, `Failed` ou `Abandoned`) ; `None` pendant l'ouverture.
    done: Option<OpenStatus>,
    /// Abandon demandé : le fil ne publie plus rien.
    abandoned: bool,
    /// Base de l'ouverture, rangée dès sa création (supprimée par l'abandon).
    store: Option<Arc<Store>>,
    /// Média ouvert (fermé par l'abandon), rendu par [`OpenTask::take`] une fois prêt.
    file: Option<Arc<dyn MediaFile>>,
    /// Erreur de l'ouverture, jusqu'à ce que la tâche la reprenne.
    error: Option<OpenError>,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn abandoned(&self) -> bool {
        self.lock().abandoned
    }

    /// Range la base ; abandon déjà demandé ⇒ elle est supprimée.
    fn keep_store(&self, store: &Arc<Store>) -> Result<(), OpenError> {
        let mut st = self.lock();
        if st.abandoned {
            store.discard();
            return Err(OpenError::Abandoned);
        }
        st.store = Some(Arc::clone(store));
        Ok(())
    }

    /// Range le média ; abandon déjà demandé ⇒ il est fermé.
    fn keep_file(&self, file: &Arc<dyn MediaFile>) -> Result<(), OpenError> {
        let mut st = self.lock();
        if st.abandoned {
            file.close();
            return Err(OpenError::Abandoned);
        }
        st.file = Some(Arc::clone(file));
        Ok(())
    }

    /// Fin du fil : publie le résultat, sauf abandon (tout ce qui a été ouvert est alors fermé).
    fn finish(&self, outcome: Result<Arc<dyn MediaFile>, OpenError>) {
        let mut st = self.lock();
        let late = match outcome {
            Ok(file) if !st.abandoned => {
                st.file = Some(file);
                st.done = Some(OpenStatus::Ready);
                None
            }
            Ok(file) => Some(file),
            Err(e) => {
                st.done = Some(match e {
                    OpenError::Abandoned => OpenStatus::Abandoned,
                    _ => OpenStatus::Failed,
                });
                if !st.abandoned {
                    st.error = Some(e);
                }
                if let Some(s) = st.store.take() {
                    s.discard();
                }
                st.file.take()
            }
        };
        if st.abandoned {
            st.done = Some(OpenStatus::Abandoned);
        }
        drop(st);
        if let Some(f) = late {
            f.close();
        }
        self.changed.notify_all();
    }

    /// Abandon : drapeau, base supprimée, média fermé ; jamais d'attente du fil.
    fn abandon(&self) {
        let mut st = self.lock();
        st.abandoned = true;
        let store = st.store.take();
        let file = st.file.take();
        drop(st);
        if let Some(f) = &file {
            f.close();
        }
        if let Some(s) = store {
            s.discard();
        }
        self.changed.notify_all();
    }
}

/// Travail du fil `ma-open`.
struct Job {
    shared: Arc<Shared>,
    registry: Arc<Registry>,
    workspace: Arc<Workspace>,
    resolver: Arc<dyn Resolver>,
    opts: StoreOptions,
}

impl Job {
    fn run(self, loc: Location) {
        // Un lecteur qui panique ne laisse pas la tâche « en cours » : `Failed`, base supprimée.
        let mut guard = Unwind(Some(Arc::clone(&self.shared)));
        let outcome = self.open(loc);
        guard.0 = None;
        self.shared.finish(outcome);
    }

    /// Étapes de l'ouverture ; l'abandon est consulté après chacune (toutes peuvent bloquer).
    fn open(&self, loc: Location) -> Result<Arc<dyn MediaFile>, OpenError> {
        let (input, reader, kind) = self.registry.probe(loc, Arc::clone(&self.resolver))?;
        if self.shared.abandoned() {
            return Err(OpenError::Abandoned);
        }
        let store = self.workspace.create_store(self.opts.clone())?;
        self.shared.keep_store(&store)?;
        let file: Arc<dyn MediaFile> =
            Arc::from(self.registry.open_probed(input, reader, kind, store)?);
        self.shared.keep_file(&file)?;
        match file.wait_first_frame() {
            Ok(_) => Ok(file),
            Err(e) => {
                file.close();
                Err(e)
            }
        }
    }
}

/// Erreur d'une ouverture interrompue par une panique (identifiant stable, comme
/// `ma-index-panic` des indexeurs) : un échec, pas un abandon.
const PANICKED: IoError = IoError::InvalidData("ma-open-panic");

/// Garde du fil `ma-open` : lâchée pendant une panique, termine la tâche en `Failed`
/// ([`PANICKED`]).
struct Unwind(Option<Arc<Shared>>);

impl Drop for Unwind {
    fn drop(&mut self) {
        if let Some(shared) = self.0.take() {
            shared.finish(Err(OpenError::Io(PANICKED)));
        }
    }
}

// ------------------------------------------------------------------ tâche

/// Ouverture en cours sur le fil `ma-open`. La lâcher sans [`OpenTask::take`] l'abandonne
/// (comme [`OpenTask::abandon`]), sans attendre le fil.
pub struct OpenTask {
    shared: Arc<Shared>,
    /// Erreur reprise de l'état partagé (lisible par référence, [`OpenTask::error`]).
    error: OnceLock<OpenError>,
}

impl std::fmt::Debug for OpenTask {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenTask")
            .field("status", &self.status())
            .finish_non_exhaustive()
    }
}

impl OpenTask {
    /// État courant, sans attendre.
    #[must_use]
    pub fn status(&self) -> OpenStatus {
        self.shared.lock().done.unwrap_or(OpenStatus::Opening)
    }

    /// Attend la fin de l'ouverture au plus `timeout` ; rend l'état à ce moment.
    #[must_use]
    pub fn wait(&self, timeout: Duration) -> OpenStatus {
        let deadline = Instant::now() + timeout;
        let mut st = self.shared.lock();
        while st.done.is_none() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            st = self
                .shared
                .changed
                .wait_timeout(st, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        st.done.unwrap_or(OpenStatus::Opening)
    }

    /// Erreur de l'ouverture une fois `Failed`, sinon `None`.
    #[must_use]
    pub fn error(&self) -> Option<&OpenError> {
        if self.error.get().is_none()
            && let Some(e) = self.shared.lock().error.take()
        {
            let _ = self.error.set(e);
        }
        self.error.get()
    }

    /// Attend la fin de l'ouverture et rend le fichier (`Ready`) ou son erreur (`Failed` ;
    /// `Abandoned` si le média a été fermé pendant l'ouverture).
    ///
    /// # Errors
    /// Celles de l'ouverture.
    pub fn take(mut self) -> Result<Box<dyn MediaFile>, OpenError> {
        let mut st = self.shared.lock();
        while st.done.is_none() {
            st = self
                .shared
                .changed
                .wait(st)
                .unwrap_or_else(PoisonError::into_inner);
        }
        // Le fichier rendu garde sa base : la tâche n'a plus à la supprimer.
        st.store = None;
        let file = st.file.take();
        let error = st.error.take();
        drop(st);
        match (file, error.or_else(|| self.error.take())) {
            (Some(f), _) => Ok(Box::new(Taken(f))),
            (None, Some(e)) => Err(e),
            (None, None) => Err(OpenError::Abandoned),
        }
    }

    /// Abandonne l'ouverture et rend la main aussitôt (voir la documentation du module).
    pub fn abandon(self) {
        drop(self);
    }
}

impl Drop for OpenTask {
    fn drop(&mut self) {
        self.shared.abandon();
    }
}

/// Média rendu par [`OpenTask::take`] (partagé un temps avec l'état de la tâche).
struct Taken(Arc<dyn MediaFile>);

impl MediaFile for Taken {
    fn format(&self) -> FormatKind {
        self.0.format()
    }
    fn videos(&self) -> Vec<VideoTrack> {
        self.0.videos()
    }
    fn source(&self, video: u32) -> Option<Arc<dyn AuSource>> {
        self.0.source(video)
    }
    fn progress(&self) -> Progress {
        self.0.progress()
    }
    fn wait_first_frame(&self) -> Result<u32, OpenError> {
        self.0.wait_first_frame()
    }
    fn alignment(&self, video: u32, pres_idx: u32) -> Result<Alignment, AlignError> {
        self.0.alignment(video, pres_idx)
    }
    fn store(&self) -> &Arc<Store> {
        self.0.store()
    }
    fn close(&self) {
        self.0.close();
    }
}

// ------------------------------------------------------------------ fichier courant

enum Slot {
    Empty,
    Opening(OpenTask),
    Open(Box<dyn MediaFile>),
}

/// Fichier courant de l'application : une ouverture en cours, ou un fichier ouvert.
pub struct Current {
    opener: Opener,
    slot: Slot,
}

impl std::fmt::Debug for Current {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Current")
            .field("opener", &self.opener)
            .field("status", &self.status())
            .finish_non_exhaustive()
    }
}

impl Current {
    /// Aucun fichier (`Abandoned`).
    #[must_use]
    pub fn new(opener: Opener) -> Current {
        Current {
            opener,
            slot: Slot::Empty,
        }
    }

    /// Abandonne l'ouverture en cours ou ferme le fichier ouvert (sa base est supprimée dès le
    /// retour), puis lance l'ouverture de `loc`. Ne joint aucun fil.
    pub fn switch(&mut self, loc: Location) {
        self.close();
        self.slot = Slot::Opening(self.opener.start(loc));
    }

    /// État du fichier courant ; `Abandoned` si rien n'est ouvert ni en cours.
    #[must_use]
    pub fn status(&self) -> OpenStatus {
        match &self.slot {
            Slot::Empty => OpenStatus::Abandoned,
            Slot::Opening(t) => t.status(),
            Slot::Open(_) => OpenStatus::Ready,
        }
    }

    /// Le fichier, une fois `Ready` (sans attendre).
    pub fn file(&mut self) -> Option<&dyn MediaFile> {
        if let Slot::Opening(t) = &self.slot
            && t.status() == OpenStatus::Ready
            && let Slot::Opening(t) = std::mem::replace(&mut self.slot, Slot::Empty)
        {
            // `Ready` est définitif : `take` rend le fichier sans attendre.
            if let Ok(f) = t.take() {
                self.slot = Slot::Open(f);
            }
        }
        match &self.slot {
            Slot::Open(f) => Some(&**f),
            _ => None,
        }
    }

    /// Erreur de la dernière ouverture, une fois `Failed`.
    #[must_use]
    pub fn error(&self) -> Option<&OpenError> {
        match &self.slot {
            Slot::Opening(t) => t.error(),
            _ => None,
        }
    }

    /// Ferme le fichier courant ou abandonne son ouverture (base supprimée) ; idempotent.
    pub fn close(&mut self) {
        match std::mem::replace(&mut self.slot, Slot::Empty) {
            Slot::Empty => {}
            Slot::Opening(t) => t.abandon(),
            Slot::Open(f) => f.close(),
        }
    }
}

impl Drop for Current {
    fn drop(&mut self) {
        self.close();
    }
}
