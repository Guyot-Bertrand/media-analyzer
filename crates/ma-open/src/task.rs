//! Ouverture hors du fil appelant (spec M2b §3.4, PERF.JOB.01).
//!
//! Un `open(2)` sur NFS peut rester bloqué ~100 s (période de grâce d'un serveur qui redémarre)
//! et ne s'interrompt pas (07). [`Opener::start`] fait donc tout le travail d'ouverture sur un
//! fil `ma-open` : [`Registry::probe`] (résolution et lecture de la tête ; [`Registry::probe_as`]
//! pour un format imposé, [`Opener::start_as`]), création de la base
//! ([`Workspace::create_store`]), [`Registry::open_probed`], puis attente de la 1re image
//! ([`MediaFile::wait_first_frame`]). L'appelant observe l'état ([`OpenTask::status`],
//! [`OpenTask::wait`]), prend le fichier sans jamais attendre ([`OpenTask::take_ready`]) et peut
//! abandonner à tout moment ([`OpenTask::abandon`]) :
//!
//! - l'abandon **ne joint jamais** le fil : un fil bloqué dans `open(2)` reste bloqué en
//!   arrière-plan, l'appelant ne l'attend pas ;
//! - la base, rangée dans l'état partagé dès sa création (avant `open_probed`), est supprimée
//!   tout de suite ([`Store::discard`], qui réveille l'écrivain sans l'attendre) ; le média, dès
//!   qu'il existe, est fermé ([`MediaFile::close`], qui annule sans attendre) ;
//! - le fil consulte l'abandon après chaque étape bloquante : abandon constaté ⇒ il ferme ce
//!   qu'il a ouvert et s'arrête ; rien n'est jamais publié après un abandon.
//!
//! Le fichier courant de l'application (changement de fichier qui supprime la base précédente,
//! SET.WORK.01) est tenu par la session de `ma-engine`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use ma_io::IoError;
use ma_store::{Store, StoreOptions, Workspace};

use crate::registry::{ForcedFormat, Location, MediaFile, OpenError, Registry, Resolver};

/// État d'une ouverture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OpenStatus {
    /// Ouverture en cours (résolution, détection, base, 1re image).
    Opening,
    /// Fichier prêt : une image est publiée.
    Ready,
    /// Ouverture en échec (erreur identifiée : [`OpenTask::error`]).
    Failed,
    /// Abandonnée ([`OpenTask::abandon`]) ou média fermé pendant l'ouverture.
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

    /// Lance l'ouverture de `loc` sur un fil `ma-open` et rend la main aussitôt ; format
    /// détecté par le contenu (`start_as(loc, None)`).
    #[must_use]
    pub fn start(&self, loc: Location) -> OpenTask {
        self.start_as(loc, None)
    }

    /// Comme [`Opener::start`], au format imposé `choice` s'il est donné
    /// ([`Registry::probe_as`]), sinon détecté ([`Registry::probe`]).
    #[must_use]
    pub fn start_as(&self, loc: Location, choice: Option<ForcedFormat>) -> OpenTask {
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
            .spawn(move || job.run(loc, choice));
        if let Err(e) = spawned {
            shared.finish(Err(OpenError::Io(IoError::Os(e))));
        }
        OpenTask {
            shared,
            error: OnceLock::new(),
            taken: AtomicBool::new(false),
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
    /// Média ouvert (fermé par l'abandon), rendu par [`OpenTask::take_ready`] une fois prêt.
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
    fn run(self, loc: Location, choice: Option<ForcedFormat>) {
        // Un lecteur qui panique ne laisse pas la tâche « en cours » : `Failed`, base supprimée.
        let mut guard = Unwind(Some(Arc::clone(&self.shared)));
        let outcome = self.open(loc, choice);
        guard.0 = None;
        self.shared.finish(outcome);
    }

    /// Étapes de l'ouverture ; l'abandon est consulté après chacune (toutes peuvent bloquer).
    fn open(
        &self,
        loc: Location,
        choice: Option<ForcedFormat>,
    ) -> Result<Arc<dyn MediaFile>, OpenError> {
        let resolver = Arc::clone(&self.resolver);
        let (mut input, reader, kind) = match choice {
            Some(c) => self.registry.probe_as(loc, resolver, c)?,
            None => self.registry.probe(loc, resolver)?,
        };
        input.workspace = Some(Arc::clone(&self.workspace));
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
            Err(OpenError::NoVideo) if file.opens_without_video() => Ok(file),
            Err(e) => {
                file.close();
                Err(e)
            }
        }
    }
}

/// Erreur d'une ouverture interrompue par une panique (identifiant stable, comme
/// `IoError::INDEX_PANIC` des indexeurs) : un échec, pas un abandon.
const PANICKED: IoError = IoError::InvalidData(IoError::OPEN_PANIC);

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

/// Ouverture en cours sur le fil `ma-open`. La lâcher sans avoir pris le fichier
/// ([`OpenTask::take_ready`]) l'abandonne (comme [`OpenTask::abandon`]), sans attendre le fil.
pub struct OpenTask {
    shared: Arc<Shared>,
    /// Erreur reprise de l'état partagé (lisible par référence, [`OpenTask::error`]).
    error: OnceLock<OpenError>,
    /// Issue déjà rendue par [`OpenTask::take_ready`].
    taken: AtomicBool,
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

    /// Sans attendre : `None` tant que l'ouverture est en cours ; ensuite le fichier (`Ready`)
    /// ou l'erreur (`Failed` ; `Abandoned` si le média a été fermé pendant l'ouverture), une
    /// seule fois (`None` aux appels suivants). Le fichier rendu garde sa base : la tâche ne la
    /// supprime plus, même lâchée ; l'erreur reste lisible par [`OpenTask::error`].
    #[must_use]
    pub fn take_ready(&self) -> Option<Result<Arc<dyn MediaFile>, OpenError>> {
        let mut st = self.shared.lock();
        let done = st.done?;
        if self.taken.swap(true, Ordering::SeqCst) {
            return None;
        }
        if done == OpenStatus::Ready {
            // Le fichier rendu garde sa base : la tâche n'a plus à la supprimer.
            st.store = None;
            if let Some(f) = st.file.take() {
                return Some(Ok(f));
            }
        }
        drop(st);
        Some(Err(self
            .error()
            .map_or(OpenError::Abandoned, OpenError::reissue)))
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
