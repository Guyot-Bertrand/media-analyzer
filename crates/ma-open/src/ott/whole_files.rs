//! Fichiers lus entiers d'un serveur sans lecture partielle ([`WholeFiles`]) : un tel serveur
//! répond à toute plage par la ressource entière, qui n'est donc demandée qu'une fois ; et la
//! lecture par plages des segments d'un même fichier à travers eux ([`WholeFileResolver`]).

use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::Duration;

use ma_io::{Cancel, EitherCancel, IoError, NetErrorKind, Source};
use ma_store::SegCache;
use url::Url;

use super::copy::open::LocalCopy;
use super::{MAX_SEGMENT_BYTES, shown_url};
use crate::registry::{Location, RangeBody, ReadIf, Resolver, SizedHead};

/// Octets lus du cache au plus entre deux vérifications de l'annulation.
const READ_CHUNK: usize = 1 << 20;

/// Tranche d'attente d'une requête en cours sur le même fichier (annulation observée).
const WAIT: Duration = Duration::from_millis(10);

/// Fichiers entiers gardés sur disque, par URL, dans un cache de segments **qui leur est propre**
/// ([`ma_store::SegCache`] : une clé par fichier, place comptée dans la borne de l'espace de
/// travail, moins récemment lus libérés d'abord). Rempli par la lecture d'un `sidx`
/// ([`crate::ott::read_sidx_index`]) et par celle des segments ; les segments du même fichier s'y
/// lisent par plage. Un seul par session ([`crate::ott::DashIndexes::whole_files`]).
///
/// Un fichier que le cache refuse (espace plein, erreur du disque) est gardé en mémoire, le
/// dernier seulement (au plus `ma_net::MAX_UNRANGED_BYTES` octets) : il n'est pas redemandé pour
/// chaque segment.
#[derive(Debug)]
pub struct WholeFiles {
    cache: Arc<SegCache>,
    files: Mutex<Files>,
    /// Dernier fichier refusé par le cache.
    refused: Mutex<Option<(Url, Arc<Vec<u8>>)>>,
    /// Ce qu'on sait du serveur de chaque fichier ; verrou tenu pendant la requête qui
    /// l'apprend, pour qu'un corps entier ne soit pas demandé par plusieurs fils à la fois.
    servers: Mutex<HashMap<Url, Arc<Mutex<Served>>>>,
}

/// Réponse d'un serveur à une plage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Served {
    /// Pas encore demandé, ou ressource entière reçue (`Range` ignoré).
    #[default]
    Unknown,
    /// Plages servies : lectures en parallèle.
    Ranges,
    /// Ressource entière au-delà de la borne : aucun segment lisible.
    TooLarge,
}

#[derive(Debug, Default)]
struct Files {
    /// Clé et taille de chaque fichier mis en cache (peut-être libéré depuis).
    by_url: HashMap<Url, (u32, u64)>,
    /// Prochaine clé, jamais réattribuée.
    next: u32,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Octets `range` de `bytes`, si la plage y tient.
fn part(bytes: &[u8], range: &Range<u64>) -> Option<Vec<u8>> {
    let s = usize::try_from(range.start).ok()?;
    let e = usize::try_from(range.end).ok()?;
    bytes.get(s..e).map(<[u8]>::to_vec)
}

impl WholeFiles {
    /// `cache` ne doit servir à rien d'autre (ses clés sont attribuées ici).
    #[must_use]
    pub fn new(cache: Arc<SegCache>) -> WholeFiles {
        WholeFiles {
            cache,
            files: Mutex::new(Files::default()),
            refused: Mutex::new(None),
            servers: Mutex::new(HashMap::new()),
        }
    }

    fn in_memory(&self, url: &Url) -> Option<Arc<Vec<u8>>> {
        lock(&self.refused)
            .as_ref()
            .filter(|(u, _)| u == url)
            .map(|(_, b)| Arc::clone(b))
    }

    /// Clé et taille du fichier `url` s'il est encore en cache.
    fn entry(&self, url: &Url) -> Option<(u32, u64)> {
        let e = lock(&self.files).by_url.get(url).copied();
        e.filter(|(key, _)| self.cache.contains(*key))
    }

    /// Taille du fichier `url` s'il est gardé en ce moment ; `None` s'il ne l'a jamais été, ou
    /// s'il a été libéré depuis.
    #[must_use]
    pub fn size(&self, url: &Url) -> Option<u64> {
        self.in_memory(url)
            .map(|b| b.len() as u64)
            .or_else(|| self.entry(url).map(|(_, len)| len))
    }

    /// Octets `range` du fichier `url` ; `None` s'il n'est pas (ou plus) gardé, si la plage
    /// en sort (rien n'est alors alloué), si le cache est illisible ou si `cancel` est levé (vu
    /// tous les `READ_CHUNK` octets).
    #[must_use]
    pub fn read(&self, url: &Url, range: Range<u64>, cancel: &dyn Cancel) -> Option<Vec<u8>> {
        if cancel.is_cancelled() {
            return None;
        }
        if let Some(b) = self.in_memory(url) {
            return part(&b, &range);
        }
        let (key, len) = self.entry(url)?;
        if range.end > len {
            return None;
        }
        let n = usize::try_from(range.end.checked_sub(range.start)?).ok()?;
        let mut buf = vec![0; n];
        let mut at = range.start;
        for chunk in buf.chunks_mut(READ_CHUNK) {
            if cancel.is_cancelled() {
                return None;
            }
            match self.cache.read_at(key, at, chunk) {
                Ok(Some(got)) if got == chunk.len() => at += got as u64,
                _ => return None,
            }
        }
        Some(buf)
    }

    /// Garde le corps entier `bytes` de `url`, sur disque ou, si le cache le refuse, en mémoire
    /// (voir le type). `cancel` est vu pendant l'écriture : levé, rien n'est gardé.
    pub fn put(&self, url: &Url, bytes: &[u8], cancel: &dyn Cancel) {
        let len = bytes.len() as u64;
        let key = {
            let mut files = lock(&self.files);
            match files.by_url.get(url) {
                Some(&(key, l)) if l == len => Some(key),
                // Nouveau fichier, ou taille changée sur le serveur : clé neuve (l'ancien
                // fichier sera libéré comme le moins récemment lu).
                _ => {
                    let key = files.next;
                    let next = key.checked_add(1);
                    if let Some(next) = next {
                        files.next = next;
                        files.by_url.insert(url.clone(), (key, len));
                    }
                    next.map(|_| key)
                }
            }
        };
        let go_on = || !cancel.is_cancelled();
        let kept = key.is_some_and(|k| self.cache.put_while(k, bytes, &go_on).is_ok());
        let mut refused = lock(&self.refused);
        if kept {
            // Une version plus ancienne gardée en mémoire ne doit pas masquer celle-ci.
            if refused.as_ref().is_some_and(|(u, _)| u == url) {
                *refused = None;
            }
        } else if go_on() {
            *refused = Some((url.clone(), Arc::new(bytes.to_vec())));
        }
    }

    fn server(&self, url: &Url) -> Arc<Mutex<Served>> {
        let mut servers = lock(&self.servers);
        if let Some(s) = servers.get(url) {
            return Arc::clone(s);
        }
        let s = Arc::<Mutex<Served>>::default();
        servers.insert(url.clone(), Arc::clone(&s));
        s
    }

    /// Au plus les octets `range` de `url` (moins à la fin du fichier) si le fichier est gardé.
    pub(crate) fn clipped(
        &self,
        url: &Url,
        range: &Range<u64>,
        cancel: &dyn Cancel,
    ) -> Option<Vec<u8>> {
        let size = self.size(url)?;
        self.read(url, range.start.min(size)..range.end.min(size), cancel)
    }

    /// Une requête de `inner` pour les octets `range` de `url` (moins à la fin du fichier). Un
    /// corps entier reçu est gardé ; tant qu'on ne sait pas si le serveur sert les plages, une
    /// seule requête à la fois par fichier, et ceux qui l'attendaient lisent le fichier gardé. Un
    /// fichier au-delà de la borne rend `TooLarge`, sans être redemandé pour la plage suivante.
    ///
    /// # Errors
    /// Celles de [`Resolver::read_range`] ; `Cancelled` si `cancel` est levé pendant l'attente.
    pub(crate) fn request(
        &self,
        url: &Url,
        range: &Range<u64>,
        inner: &dyn Resolver,
        cancel: &dyn Cancel,
    ) -> Result<RangeBody, IoError> {
        let failed = |kind| IoError::Net {
            kind,
            url: shown_url(url),
        };
        if range.end.saturating_sub(range.start) > MAX_SEGMENT_BYTES {
            return Err(failed(NetErrorKind::TooLarge));
        }
        let loc = Location::Url(url.clone());
        let server = self.server(url);
        let mut state = wait_lock(&server, cancel).ok_or(failed(NetErrorKind::Cancelled))?;
        if *state == Served::Ranges {
            drop(state);
            let body = inner.read_range(&loc, range.clone())?;
            if let RangeBody::Whole(b) = &body {
                // Le serveur a changé de comportement.
                *lock(&server) = Served::Unknown;
                self.put(url, b, cancel);
            }
            return Ok(body);
        }
        if let Some(b) = self.clipped(url, range, cancel) {
            return Ok(RangeBody::Range(b));
        }
        if cancel.is_cancelled() {
            return Err(failed(NetErrorKind::Cancelled));
        }
        if *state == Served::TooLarge {
            return Err(failed(NetErrorKind::TooLarge));
        }
        let body = inner.read_range(&loc, range.clone());
        match &body {
            Ok(RangeBody::Range(_)) => *state = Served::Ranges,
            Ok(RangeBody::Whole(b)) => self.put(url, b, cancel),
            Err(IoError::Net {
                kind: NetErrorKind::TooLarge,
                ..
            }) => *state = Served::TooLarge,
            Err(_) => {}
        }
        body
    }

    /// Octets `range` de `url`, tous : du fichier gardé, sinon par [`Self::request`].
    fn fetch(
        &self,
        url: &Url,
        range: &Range<u64>,
        inner: &dyn Resolver,
        cancel: &dyn Cancel,
    ) -> Result<Vec<u8>, IoError> {
        let truncated = |actual_len| IoError::Truncated {
            expected_len: range.end,
            actual_len,
        };
        // Plage qui sort du fichier gardé : jamais redemandé pour elle.
        if let Some(size) = self.size(url).filter(|size| range.end > *size) {
            return Err(truncated(size));
        }
        if let Some(b) = self.read(url, range.clone(), cancel) {
            return Ok(b);
        }
        match self.request(url, range, inner, cancel)? {
            RangeBody::Range(b) if b.len() as u64 == range.end - range.start => Ok(b),
            RangeBody::Range(b) => Err(truncated(range.start.saturating_add(b.len() as u64))),
            RangeBody::Whole(b) => part(&b, range).ok_or_else(|| truncated(b.len() as u64)),
        }
    }
}

/// Verrou de `m`, attendu par tranches de [`WAIT`] tant que `cancel` n'est pas levé (celui qui le
/// tient lit peut-être un fichier entier).
fn wait_lock<'a, T>(m: &'a Mutex<T>, cancel: &dyn Cancel) -> Option<MutexGuard<'a, T>> {
    loop {
        match m.try_lock() {
            Ok(g) => return Some(g),
            Err(TryLockError::Poisoned(e)) => return Some(e.into_inner()),
            Err(TryLockError::WouldBlock) => {}
        }
        if cancel.is_cancelled() {
            return None;
        }
        std::thread::sleep(WAIT);
    }
}

/// Résolveur d'une Representation DASH : les **plages** (segments d'un `sidx`, `mediaRange`,
/// init par plage) passent par [`WholeFiles`], le reste par `inner`. Un serveur qui ignore `Range`
/// envoie ainsi le fichier une fois, pas une fois par segment.
pub(crate) struct WholeFileResolver {
    pub(crate) inner: Arc<dyn Resolver>,
    pub(crate) files: Arc<WholeFiles>,
    pub(crate) cancel: Arc<dyn Cancel>,
}

impl Resolver for WholeFileResolver {
    fn stoppable(&self, stop: Arc<dyn Cancel>) -> Option<Arc<dyn Resolver>> {
        Some(Arc::new(WholeFileResolver {
            inner: self.inner.stoppable(Arc::clone(&stop))?,
            files: Arc::clone(&self.files),
            cancel: Arc::new(EitherCancel(Arc::clone(&self.cancel), stop)),
        }))
    }

    fn open(&self, loc: &Location) -> Result<Source, IoError> {
        self.inner.open(loc)
    }

    fn allows_local_files(&self) -> bool {
        self.inner.allows_local_files()
    }

    fn local_copy(&self) -> Option<&Arc<LocalCopy>> {
        self.inner.local_copy()
    }

    fn read_known(
        &self,
        loc: &Location,
        range: Range<u64>,
        whole: bool,
    ) -> Result<Vec<u8>, IoError> {
        match loc {
            Location::Url(url) if !whole => {
                self.files
                    .fetch(url, &range, self.inner.as_ref(), &self.cancel)
            }
            _ => self.inner.read_known(loc, range, whole),
        }
    }

    fn exists(&self, loc: &Location) -> Result<bool, IoError> {
        self.inner.exists(loc)
    }

    fn read_capped(&self, loc: &Location, max: u64) -> Result<Vec<u8>, IoError> {
        self.inner.read_capped(loc, max)
    }

    fn probe_size(&self, loc: &Location) -> Result<Option<u64>, IoError> {
        self.inner.probe_size(loc)
    }

    fn read_head(&self, loc: &Location, range: Range<u64>) -> Result<Vec<u8>, IoError> {
        self.inner.read_head(loc, range)
    }

    fn read_if(&self, loc: &Location, max: u64, want: ma_net::Want) -> Result<ReadIf, IoError> {
        self.inner.read_if(loc, max, want)
    }

    fn read_range(&self, loc: &Location, range: Range<u64>) -> Result<RangeBody, IoError> {
        self.inner.read_range(loc, range)
    }

    fn read_sized(&self, loc: &Location, range: Range<u64>) -> Result<SizedHead, IoError> {
        self.inner.read_sized(loc, range)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use ma_store::Workspace;

    use super::*;

    #[test]
    fn keeps_each_file_by_url() {
        let ws = Arc::new(Workspace::temporary().unwrap());
        let files = WholeFiles::new(ws.create_seg_cache().unwrap());
        let no = AtomicBool::new(false);
        let [a, b, c] = ["a", "b", "c"].map(|n| Url::parse(&format!("http://h/{n}")).unwrap());
        assert_eq!(files.read(&a, 0..1, &no), None);
        files.put(&a, b"0123", &no);
        files.put(&b, b"xy", &no);
        assert_eq!(files.read(&a, 1..3, &no).unwrap(), b"12");
        // Hors du fichier, plage inversée.
        assert_eq!(files.read(&a, 3..5, &no), None);
        assert_eq!(files.read(&a, 0..u64::MAX, &no), None);
        #[allow(clippy::reversed_empty_ranges)]
        let reversed = 3..1;
        assert_eq!(files.read(&a, reversed, &no), None);
        // Taille changée : les nouveaux octets, sans toucher aux autres fichiers.
        files.put(&a, b"new content", &no);
        files.put(&c, b"z", &no);
        assert_eq!(files.read(&a, 0..3, &no).unwrap(), b"new");
        assert_eq!(files.size(&a), Some(11));
        assert_eq!(files.read(&b, 0..2, &no).unwrap(), b"xy");
        assert_eq!(files.read(&c, 0..1, &no).unwrap(), b"z");
    }

    fn url(n: &str) -> Url {
        Url::parse(&format!("http://h/{n}")).unwrap()
    }

    /// Libéré par le cache : ni taille ni octets (revue T7, N1).
    #[test]
    fn evicted_file_has_no_size() {
        let ws = Arc::new(Workspace::temporary().unwrap());
        let files = WholeFiles::new(ws.create_seg_cache().unwrap());
        let no = AtomicBool::new(false);
        let mib = vec![1u8; 1 << 20];
        files.put(&url("a"), &mib, &no);
        assert_eq!(files.size(&url("a")), Some(1 << 20));
        ws.set_max_bytes(Some(3 << 19));
        files.put(&url("b"), &mib, &no);
        assert_eq!(files.size(&url("a")), None);
        assert_eq!(files.read(&url("a"), 0..1, &no), None);
        assert_eq!(files.size(&url("b")), Some(1 << 20));
    }

    /// Refusé par le cache (espace plein) : gardé en mémoire, le dernier seulement.
    #[test]
    fn refused_file_kept_in_memory() {
        let ws = Arc::new(Workspace::temporary().unwrap());
        let files = WholeFiles::new(ws.create_seg_cache().unwrap());
        let no = AtomicBool::new(false);
        ws.set_max_bytes(Some(1));
        files.put(&url("a"), b"0123", &no);
        assert_eq!(files.size(&url("a")), Some(4));
        assert_eq!(files.read(&url("a"), 1..3, &no).unwrap(), b"12");
        assert_eq!(files.read(&url("a"), 1..5, &no), None);
        files.put(&url("b"), b"xy", &no);
        assert_eq!(files.size(&url("a")), None);
        // Annulé : rien n'est gardé, rien n'est lu.
        let yes = AtomicBool::new(true);
        files.put(&url("c"), b"z", &yes);
        assert_eq!(files.size(&url("c")), None);
        assert_eq!(files.read(&url("b"), 0..1, &yes), None);
    }

    /// Annulation pendant l'écriture : vue entre deux morceaux, rien n'est gardé (revue T7, N2).
    #[test]
    fn cancel_seen_while_writing() {
        let ws = Arc::new(Workspace::temporary().unwrap());
        let cache = ws.create_seg_cache().unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let c = Arc::clone(&cancel);
        // Levée à mi-écriture.
        cache.set_write_hook(Some(Box::new(move || c.store(true, Ordering::SeqCst))));
        let files = WholeFiles::new(Arc::clone(&cache));
        files.put(&url("a"), &vec![0u8; 4 << 20], &cancel);
        assert_eq!(files.size(&url("a")), None);
        assert_eq!(cache.bytes(), 0);
        assert_eq!(std::fs::read_dir(cache.dir()).unwrap().count(), 0);
    }
}
