//! Une base de travail jetable.

use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use ma_core::{Family, Param, Severity};
use rusqlite::Connection;

use crate::error::StoreError;
use crate::schema;
use crate::workspace::Workspace;

/// Message relu depuis la base (rendu en texte par l'appelant via [`TextRenderer`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredMessage {
    pub seq: u64,
    pub id: String,
    pub severity: Severity,
    pub family: Family,
    pub sub_family: String,
    pub offset: Option<u64>,
    pub pid: Option<u16>,
    pub decode_idx: Option<u32>,
    pub params: Vec<(String, Param)>,
}

/// Rend un message en texte (Fluent, côté appelant) ; le moteur n'émet jamais de phrase.
pub trait TextRenderer: Send + Sync {
    fn render(&self, m: &StoredMessage) -> String;
}

/// Options de création d'une base.
#[derive(Clone, Default)]
pub struct StoreOptions {
    /// Seuil de mise en sourdine des messages répétitifs (Tâche 5).
    pub mute_after: Option<u32>,
    /// Rendu texte pour la recherche plein texte (Tâche 5).
    pub renderer: Option<Arc<dyn TextRenderer>>,
    /// Tests : retard de chaque validation.
    pub commit_delay: Duration,
}

/// Cache de page de la connexion d'écriture, en Mio.
const WRITER_CACHE_MIB: u32 = 16;

/// Base SQLite jetable d'un fichier ouvert ; ses fichiers sont supprimés à la fermeture.
pub struct Store {
    workspace: Arc<Workspace>,
    path: PathBuf,
    conn: Mutex<Option<Connection>>,
    discarded: AtomicBool,
    /// Suppressions de fichiers en échec (retentées par le nettoyage du démarrage suivant).
    remove_failures: AtomicUsize,
    #[allow(dead_code)] // lues par l'écrivain et le rapport (Tâches 4 et 5)
    opts: StoreOptions,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl Store {
    pub(crate) fn create(
        workspace: Arc<Workspace>,
        path: PathBuf,
        opts: StoreOptions,
    ) -> Result<Store, StoreError> {
        // Fichier créé en 0600 avant l'ouverture ; SQLite donne les mêmes droits à `-wal` et `-shm`.
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        let conn = Connection::open(&path)?;
        let store = Store {
            workspace,
            path,
            conn: Mutex::new(Some(conn)),
            discarded: AtomicBool::new(false),
            remove_failures: AtomicUsize::new(0),
            opts,
        };
        // Dès ici, `Drop` supprime les fichiers si la suite échoue.
        store.with_conn(|c| {
            schema::configure(c, WRITER_CACHE_MIB)?;
            schema::create(c)
        })?;
        Ok(store)
    }

    /// Chemin de la base (`.sqlite`).
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Espace de travail propriétaire.
    #[must_use]
    pub fn workspace(&self) -> &Arc<Workspace> {
        &self.workspace
    }

    /// Exécute `f` sur la connexion ; `Err(Discarded)` si la base a été supprimée.
    #[doc(hidden)] // provisoire : retiré en Tâche 4 (écrivain et lecteurs dédiés)
    pub fn with_conn<T>(
        &self,
        f: impl FnOnce(&Connection) -> rusqlite::Result<T>,
    ) -> Result<T, StoreError> {
        let guard = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        let conn = guard.as_ref().ok_or(StoreError::Discarded)?;
        Ok(f(conn)?)
    }

    /// Supprime tout de suite la base, `-wal` et `-shm` ; toute opération suivante rend
    /// `Err(Discarded)`. Idempotent.
    pub fn discard(&self) {
        self.discarded.store(true, Ordering::SeqCst);
        // Ferme la connexion d'abord (ses fichiers sont alors libres), puis supprime.
        drop(
            self.conn
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take(),
        );
        for suffix in ["", "-wal", "-shm"] {
            let mut name = self.path.clone().into_os_string();
            name.push(suffix);
            match std::fs::remove_file(PathBuf::from(name)) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => {
                    self.remove_failures.fetch_add(1, Ordering::SeqCst);
                }
            }
        }
    }

    /// Nombre de suppressions de fichiers en échec lors de `discard` (jamais avalées).
    #[must_use]
    pub fn remove_failures(&self) -> usize {
        self.remove_failures.load(Ordering::SeqCst)
    }

    /// Vrai si la base a été supprimée.
    #[must_use]
    pub fn is_discarded(&self) -> bool {
        self.discarded.load(Ordering::SeqCst)
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        self.discard();
    }
}
