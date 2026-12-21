//! Cache de segments sur disque, dans l'espace de travail (`SEG.TABLE.04`, `WORK.MAX.01`).
//!
//! Un dossier `ma-<pid>-<nonce>-<n>.segs/` (0700) par cache, un fichier `<clé>.seg` par segment,
//! supprimé avec le cache (`Drop`) ou, après un arrêt brutal, par le nettoyage du démarrage
//! suivant. La place compte dans la borne de l'espace ([`Workspace::set_max_bytes`]) avec les
//! bases : à chaque mise en cache, les segments les moins récemment lus (tous caches de
//! l'instance confondus) sont libérés d'abord. Un segment qui ne tiendrait pas même caches vidés
//! n'est pas gardé ([`StoreError::WorkspaceFull`]) et rien n'est libéré pour lui.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use ma_io::IoError;

use crate::error::StoreError;
use crate::workspace::Workspace;

/// Segment en cache : taille et instant de sa dernière lecture (ou mise en cache).
#[derive(Debug, Clone, Copy)]
struct Entry {
    len: u64,
    last_use: u64,
}

#[derive(Debug, Default)]
struct State {
    entries: HashMap<u32, Entry>,
    bytes: u64,
}

/// Cache de segments d'une source segmentée, sur disque dans l'espace de travail. Créé par
/// [`Workspace::create_seg_cache`] ; son dossier est supprimé au `Drop`, comme une base.
#[derive(Debug)]
pub struct SegCache {
    workspace: Arc<Workspace>,
    dir: PathBuf,
    state: Mutex<State>,
}

impl SegCache {
    pub(crate) fn new(workspace: Arc<Workspace>, dir: PathBuf) -> SegCache {
        SegCache {
            workspace,
            dir,
            state: Mutex::new(State::default()),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn file(&self, key: u32) -> PathBuf {
        self.dir.join(format!("{key}.seg"))
    }

    /// Dossier du cache.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Lit le segment `key` à partir de `offset` dans `buf` : `Some(n)` octets lus (moins que
    /// `buf` à la fin du segment, 0 au-delà), `None` si le segment n'est pas (ou plus) en cache.
    /// La lecture fait du segment le plus récemment lu.
    ///
    /// # Errors
    /// Lecture du fichier en échec ([`IoError::Os`]).
    pub fn read_at(&self, key: u32, offset: u64, buf: &mut [u8]) -> Result<Option<usize>, IoError> {
        {
            let mut st = self.state();
            let Some(e) = st.entries.get_mut(&key) else {
                return Ok(None);
            };
            e.last_use = self.workspace.seg_tick();
        }
        // Libéré entre-temps (autre fil) : comme absent.
        let f = match File::open(self.file(key)) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let mut done = 0;
        while done < buf.len() {
            match f.read_at(&mut buf[done..], offset + done as u64) {
                Ok(0) => break,
                Ok(n) => done += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(Some(done))
    }

    /// Met le segment `key` en cache (déjà en cache : il devient seulement le plus récent).
    /// Libère d'abord les segments les moins récemment lus si la borne l'exige. Un segment plus
    /// gros que la place libérable n'est pas mis en cache : `Err(StoreError::WorkspaceFull)`,
    /// rien n'est écrit ni libéré, et l'appelant sert la lecture depuis ses octets sans les
    /// garder.
    ///
    /// # Errors
    /// [`StoreError::WorkspaceFull`] ; `Io` si l'écriture échoue (le fichier partiel est
    /// supprimé).
    pub fn put(&self, key: u32, bytes: &[u8]) -> Result<(), StoreError> {
        let _g = self.workspace.budget_guard();
        if let Some(e) = self.state().entries.get_mut(&key) {
            e.last_use = self.workspace.seg_tick();
            return Ok(());
        }
        let len = bytes.len() as u64;
        if !self.workspace.make_room(len) {
            return Err(StoreError::WorkspaceFull);
        }
        let path = self.file(key);
        if let Err(e) = write_new(&path, bytes) {
            let _ = fs::remove_file(&path);
            return Err(e.into());
        }
        let mut st = self.state();
        st.entries.insert(
            key,
            Entry {
                len,
                last_use: self.workspace.seg_tick(),
            },
        );
        st.bytes += len;
        Ok(())
    }

    /// Vrai si le segment `key` est en cache.
    #[must_use]
    pub fn contains(&self, key: u32) -> bool {
        self.state().entries.contains_key(&key)
    }

    /// Octets en cache.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.state().bytes
    }

    /// Segment le moins récemment lu : `(clé, instant)`.
    pub(crate) fn oldest(&self) -> Option<(u32, u64)> {
        self.state()
            .entries
            .iter()
            .min_by_key(|(k, e)| (e.last_use, **k))
            .map(|(k, e)| (*k, e.last_use))
    }

    /// Libère le segment `key` (son fichier d'abord retiré de la table : une lecture qui le
    /// trouve absent rend `None`).
    pub(crate) fn evict(&self, key: u32) {
        let removed = {
            let mut st = self.state();
            let e = st.entries.remove(&key);
            if let Some(e) = e {
                st.bytes -= e.len;
            }
            e
        };
        if removed.is_some() {
            let _ = fs::remove_file(self.file(key));
        }
    }
}

/// Écrit `bytes` dans un fichier neuf `path` (0600, création exclusive : jamais à travers un
/// lien). Un reste d'une écriture interrompue au même nom est d'abord retiré.
fn write_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let open = || {
        File::options()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
    };
    let mut f = match open() {
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            fs::remove_file(path)?;
            open()?
        }
        other => other?,
    };
    f.write_all(bytes)
}

impl Drop for SegCache {
    fn drop(&mut self) {
        self.workspace.forget_cache(&self.dir);
        // `remove_dir_all` ne suit aucun lien ; échec : retenté au prochain démarrage.
        let _ = fs::remove_dir_all(&self.dir);
    }
}
