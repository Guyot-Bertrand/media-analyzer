//! Cache de segments sur disque, dans l'espace de travail (`SEG.TABLE.04`, `WORK.MAX.01`).
//!
//! Un dossier `ma-<pid>-<nonce>-<n>.segs/` (0700) par cache, un fichier `<clé>.seg` par segment,
//! supprimé avec le cache (`Drop`) ou, après un arrêt brutal, par le nettoyage du démarrage
//! suivant. La place compte dans la borne de l'espace ([`Workspace::set_max_bytes`]) avec les
//! bases : à chaque mise en cache, les segments les moins récemment lus (tous caches de
//! l'instance confondus) sont libérés d'abord. Un segment qui ne tiendrait pas même caches vidés
//! n'est pas gardé ([`StoreError::WorkspaceFull`]) et rien n'est libéré pour lui.
//!
//! Un segment s'écrit sous un nom temporaire unique (`<clé>.<n>.tmp`), hors du verrou de la
//! borne (sa place est réservée), puis prend son nom `<clé>.seg` par `rename` : un lecteur ne
//! voit jamais qu'un fichier complet, même si le segment est libéré puis remis en cache pendant
//! sa lecture.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use ma_io::IoError;

use crate::error::StoreError;
use crate::workspace::Workspace;

/// Octets écrits au plus entre deux vérifications de l'arrêt ([`SegCache::put_while`]).
const WRITE_CHUNK: usize = 1 << 20;

/// Segment en cache : taille et instant de sa dernière lecture (ou mise en cache).
#[derive(Debug, Clone, Copy)]
struct Entry {
    len: u64,
    last_use: u64,
}

#[derive(Debug, Default)]
struct State {
    entries: HashMap<u32, Entry>,
    /// Octets des segments en cache.
    bytes: u64,
    /// Octets réservés par les mises en cache en cours d'écriture (comptés dans la borne).
    reserved: u64,
    /// Clés en cours d'écriture : une 2e mise en cache de la même clé ne réserve rien.
    inflight: std::collections::HashSet<u32>,
}

/// Crochet de test (feature `test-hooks`).
#[cfg(feature = "test-hooks")]
type Hook = Box<dyn Fn() + Send + Sync>;

/// Cache de segments d'une source segmentée, sur disque dans l'espace de travail. Créé par
/// [`Workspace::create_seg_cache`] ; son dossier est supprimé au `Drop`, comme une base.
pub struct SegCache {
    workspace: Arc<Workspace>,
    dir: PathBuf,
    state: Mutex<State>,
    /// Suffixe des noms temporaires (unique dans le cache).
    next_tmp: AtomicU64,
    /// Appelé par `read_at` entre la recherche du segment et l'ouverture de son fichier.
    #[cfg(feature = "test-hooks")]
    read_hook: Mutex<Option<Arc<Hook>>>,
    /// Appelé par `put` à mi-écriture du fichier temporaire.
    #[cfg(feature = "test-hooks")]
    write_hook: Mutex<Option<Arc<Hook>>>,
}

impl std::fmt::Debug for SegCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SegCache")
            .field("dir", &self.dir)
            .finish_non_exhaustive()
    }
}

impl SegCache {
    pub(crate) fn new(workspace: Arc<Workspace>, dir: PathBuf) -> SegCache {
        SegCache {
            workspace,
            dir,
            state: Mutex::new(State::default()),
            next_tmp: AtomicU64::new(0),
            #[cfg(feature = "test-hooks")]
            read_hook: Mutex::new(None),
            #[cfg(feature = "test-hooks")]
            write_hook: Mutex::new(None),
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

    /// Tests : crochet appelé par `read_at` entre la recherche du segment et l'ouverture de son
    /// fichier (`None` : retiré).
    #[cfg(feature = "test-hooks")]
    pub fn set_read_hook(&self, hook: Option<Hook>) {
        *self
            .read_hook
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = hook.map(Arc::new);
    }

    /// Tests : crochet appelé par `put` après la première moitié du fichier temporaire.
    #[cfg(feature = "test-hooks")]
    pub fn set_write_hook(&self, hook: Option<Hook>) {
        *self
            .write_hook
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = hook.map(Arc::new);
    }

    #[cfg(feature = "test-hooks")]
    fn run_hook(slot: &Mutex<Option<Arc<Hook>>>) {
        let h = slot.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some(h) = h {
            h();
        }
    }

    /// Lit le segment `key` à partir de `offset` dans `buf` : `Some(n)` octets lus (moins que
    /// `buf` à la fin du segment, 0 au-delà), `None` si le segment n'est pas (ou plus) en cache.
    /// La lecture fait du segment le plus récemment lu. Le fichier lu est toujours complet
    /// (voir la documentation du module).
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
        #[cfg(feature = "test-hooks")]
        Self::run_hook(&self.read_hook);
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
    /// garder. L'écriture se fait hors du verrou de la borne, sur une place réservée.
    ///
    /// # Errors
    /// [`StoreError::WorkspaceFull`] ; `Io` si l'écriture échoue (le fichier temporaire est
    /// supprimé).
    pub fn put(&self, key: u32, bytes: &[u8]) -> Result<(), StoreError> {
        self.put_while(key, bytes, &|| true)
    }

    /// Comme [`Self::put`], l'écriture pouvant s'interrompre : `go_on` est vu avant chaque
    /// morceau de [`WRITE_CHUNK`] octets ; faux, le fichier temporaire est supprimé et rien n'est
    /// mis en cache.
    ///
    /// `Ok` ne garantit pas la présence de `key` : une clé qu'un autre fil écrit déjà rend `Ok`
    /// tout de suite, et cette écriture peut encore échouer ou s'interrompre. L'appelant sert sa
    /// lecture depuis ses octets, et relit `contains` pour la suivante.
    ///
    /// # Errors
    /// Celles de [`Self::put`] ; `Io` ([`std::io::ErrorKind::Interrupted`]) si `go_on` a rendu
    /// faux.
    pub fn put_while(
        &self,
        key: u32,
        bytes: &[u8],
        go_on: &dyn Fn() -> bool,
    ) -> Result<(), StoreError> {
        let len = bytes.len() as u64;
        {
            let _g = self.workspace.budget_guard();
            if self.touch(key) {
                return Ok(());
            }
            // Déjà en cours d'écriture par un autre fil : il la finira ; l'appelant sert sa
            // lecture depuis ses octets.
            if self.state().inflight.contains(&key) {
                return Ok(());
            }
            if !self.workspace.make_room(len) {
                return Err(StoreError::WorkspaceFull);
            }
            let mut st = self.state();
            st.reserved += len;
            st.inflight.insert(key);
        }
        let n = self.next_tmp.fetch_add(1, Ordering::Relaxed);
        let tmp = self.dir.join(format!("{key}.{n}.tmp"));
        let written = self.write_tmp(&tmp, bytes, go_on);
        let _g = self.workspace.budget_guard();
        {
            let mut st = self.state();
            st.reserved -= len;
            st.inflight.remove(&key);
        }
        if let Err(e) = written {
            let _ = fs::remove_file(&tmp);
            return Err(e.into());
        }
        // Mis en cache entre-temps par un autre fil : le sien est gardé.
        if self.touch(key) {
            let _ = fs::remove_file(&tmp);
            return Ok(());
        }
        if let Err(e) = fs::rename(&tmp, self.file(key)) {
            let _ = fs::remove_file(&tmp);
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

    /// Rend le segment `key` le plus récent ; faux s'il n'est pas en cache.
    fn touch(&self, key: u32) -> bool {
        match self.state().entries.get_mut(&key) {
            Some(e) => {
                e.last_use = self.workspace.seg_tick();
                true
            }
            None => false,
        }
    }

    /// Écrit `bytes` dans le fichier neuf `tmp` (0600, création exclusive : jamais à travers un
    /// lien), par morceaux de [`WRITE_CHUNK`] octets tant que `go_on`.
    #[cfg_attr(
        not(feature = "test-hooks"),
        allow(clippy::unused_self, reason = "sert au crochet de test")
    )]
    fn write_tmp(&self, tmp: &Path, bytes: &[u8], go_on: &dyn Fn() -> bool) -> std::io::Result<()> {
        let write = |f: &mut File, bytes: &[u8]| {
            for part in bytes.chunks(WRITE_CHUNK) {
                if !go_on() {
                    return Err(std::io::ErrorKind::Interrupted.into());
                }
                f.write_all(part)?;
            }
            Ok(())
        };
        let mut f = File::options()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(tmp)?;
        #[cfg(feature = "test-hooks")]
        {
            let (a, b) = bytes.split_at(bytes.len() / 2);
            write(&mut f, a)?;
            f.flush()?;
            Self::run_hook(&self.write_hook);
            write(&mut f, b)
        }
        #[cfg(not(feature = "test-hooks"))]
        write(&mut f, bytes)
    }

    /// Vrai si le segment `key` est en cache.
    #[must_use]
    pub fn contains(&self, key: u32) -> bool {
        self.state().entries.contains_key(&key)
    }

    /// Borne de l'espace de travail ([`Workspace::max_bytes`]) : paramètre `max` du message
    /// [`crate::CACHE_FULL`].
    #[must_use]
    pub fn max_bytes(&self) -> Option<u64> {
        self.workspace.max_bytes()
    }

    /// Octets en cache.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.state().bytes
    }

    /// Octets réservés par les écritures en cours.
    pub(crate) fn reserved(&self) -> u64 {
        self.state().reserved
    }

    /// Octets comptés dans la borne : en cache et réservés par les écritures en cours.
    pub(crate) fn charged_bytes(&self) -> u64 {
        let st = self.state();
        st.bytes + st.reserved
    }

    /// Segment le moins récemment lu : `(clé, instant)`.
    pub(crate) fn oldest(&self) -> Option<(u32, u64)> {
        self.state()
            .entries
            .iter()
            .min_by_key(|(k, e)| (e.last_use, **k))
            .map(|(k, e)| (*k, e.last_use))
    }

    /// Libère le segment `key` (retiré de la table avant son fichier : une lecture qui le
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

impl Drop for SegCache {
    fn drop(&mut self) {
        self.workspace.forget_cache(&self.dir);
        // `remove_dir_all` ne suit aucun lien ; échec : retenté au prochain démarrage.
        let _ = fs::remove_dir_all(&self.dir);
    }
}
