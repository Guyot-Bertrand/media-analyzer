//! Ressource segmentée : dimensionnement, lectures par le cache, anticipation, reprise après un
//! segment perdu. Voir la documentation du module parent.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use ma_io::{IoError, Locality, NetErrorKind, ReadAt, Source, SourceImpl, path_locality};
use ma_store::{SegCache, StoreError};
use url::Url;

use super::table::{Fixed, SegmentPlan, SegmentRow, SegmentState, SegmentTable};
use super::{
    MAX_SEGMENT_BYTES, MAX_SEGMENTS, NET_CONNECTIONS, OTT_PLAN_OVERFLOW, OTT_TOO_MANY_SEGMENTS,
    SEGMENT_BOUNDS, redact,
};
use crate::registry::{Location, Resolver, file_url_path, read_range};

/// Tranche d'attente (observation du jeton d'annulation).
const SLICE: Duration = Duration::from_millis(50);
/// Segments lus par anticipation au plus, au-delà du segment lu.
const READ_AHEAD: u32 = 2;
/// Octets de segments lus entiers au dimensionnement (serveur sans `HEAD` ni lecture
/// partielle) gardés en mémoire jusqu'à leur mise en cache, à la fin du dimensionnement ;
/// au-delà, un segment sera relu à sa première lecture.
const PENDING_MAX: u64 = 256 << 20;
/// Aucun segment lu.
const NONE: u32 = u32::MAX;
/// Reprise après un échec : segments examinés au-delà de l'octet de la lecture en échec (une
/// lecture de l'index fait au plus 4 Mio ; marge large).
const RESUME_SPAN: u64 = 64 << 20;
/// Identifiant de `IoError::InvalidData` : la transformation a changé la taille d'un segment.
const TRANSFORM_LENGTH: &str = "ott-segment-transform-length";

/// Transformation appliquée à chaque segment avant sa mise en cache (`SEG.TABLE.02`). Elle
/// garde la taille du segment (les plages virtuelles viennent du dimensionnement).
pub trait SegmentTransform: Send + Sync {
    /// # Errors
    /// Celle de la transformation.
    fn apply(&self, row: &SegmentRow, bytes: Vec<u8>) -> Result<Vec<u8>, IoError>;
}

/// Aucune transformation (M8, décision 10).
#[derive(Debug, Clone, Copy, Default)]
pub struct Identity;

impl SegmentTransform for Identity {
    fn apply(&self, _row: &SegmentRow, bytes: Vec<u8>) -> Result<Vec<u8>, IoError> {
        Ok(bytes)
    }
}

/// Erreur d'une lecture de segment, copiable (partagée par les lecteurs qui l'attendent).
#[derive(Debug, Clone)]
enum FetchError {
    Net(NetErrorKind, String),
    Truncated(u64, u64),
    Modified,
    Invalid(&'static str),
    Os(std::io::ErrorKind, String),
}

impl FetchError {
    fn of(e: IoError) -> FetchError {
        match e {
            IoError::Net { kind, url } => FetchError::Net(kind, url),
            IoError::Truncated {
                expected_len,
                actual_len,
            } => FetchError::Truncated(expected_len, actual_len),
            IoError::Modified => FetchError::Modified,
            IoError::InvalidData(id) => FetchError::Invalid(id),
            IoError::Os(os) => FetchError::Os(os.kind(), os.to_string()),
        }
    }

    fn to_io(&self) -> IoError {
        match self {
            FetchError::Net(kind, url) => IoError::Net {
                kind: kind.clone(),
                url: url.clone(),
            },
            FetchError::Truncated(e, a) => IoError::Truncated {
                expected_len: *e,
                actual_len: *a,
            },
            FetchError::Modified => IoError::Modified,
            FetchError::Invalid(id) => IoError::InvalidData(id),
            FetchError::Os(kind, msg) => IoError::Os(std::io::Error::new(*kind, msg.clone())),
        }
    }
}

type FetchResult = Result<Arc<Vec<u8>>, FetchError>;

/// Lecture d'un segment en cours, attendue par un ou plusieurs lecteurs.
#[derive(Default)]
struct Slot {
    done: Mutex<Option<FetchResult>>,
    cv: Condvar,
}

/// État partagé de la source (fils de lecture et d'anticipation compris).
struct Inner {
    table: Arc<SegmentTable>,
    resolver: Arc<dyn Resolver>,
    cache: Arc<SegCache>,
    transform: Arc<dyn SegmentTransform>,
    cancel: Arc<AtomicBool>,
    /// Dernier segment lu entier, servi sans relire le cache (et quand le cache l'a refusé).
    last: Mutex<Option<(u32, Arc<Vec<u8>>)>>,
    /// Lectures en cours, par segment.
    fetching: Mutex<HashMap<u32, Arc<Slot>>>,
    /// Dernier segment touché par une lecture (`NONE` : aucun).
    prev: AtomicU32,
    /// Échec de la dernière lecture de chaque segment (pour `resume_after`).
    failures: Mutex<HashMap<u32, NetErrorKind>>,
}

/// Suite de segments vue comme une seule ressource (`ma_io::Source::Segmented`). Voir le module
/// parent.
pub struct SegmentedSource {
    inner: Arc<Inner>,
    locality: Locality,
}

impl std::fmt::Debug for SegmentedSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SegmentedSource")
            .field("table", &self.inner.table)
            .field("locality", &self.locality)
            .finish_non_exhaustive()
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn cancelled(url: &Url) -> IoError {
    IoError::Net {
        kind: NetErrorKind::Cancelled,
        url: redact(url),
    }
}

/// Genre d'échec retenu pour un segment absent.
fn missing_kind(e: &IoError) -> NetErrorKind {
    match e {
        IoError::Net { kind, .. } => kind.clone(),
        IoError::Os(_) => NetErrorKind::Unreachable,
        IoError::Truncated { .. } | IoError::Modified | IoError::InvalidData(_) => {
            NetErrorKind::Protocol
        }
    }
}

/// Taille d'un segment, et ses octets s'il a fallu le lire entier.
struct SizedSeg {
    len: u64,
    bytes: Option<Vec<u8>>,
}

fn size_one(resolver: &dyn Resolver, url: &Url) -> Result<SizedSeg, IoError> {
    let src = resolver.open(&Location::Url(url.clone()))?;
    let len = src.len();
    if len > MAX_SEGMENT_BYTES {
        return Err(IoError::Net {
            kind: NetErrorKind::TooLarge,
            url: redact(url),
        });
    }
    let in_memory = match &src {
        Source::Http(s) | Source::Segmented(s) => s.is_in_memory(),
        _ => false,
    };
    let bytes = if in_memory {
        Some(read_range(&src, 0..len)?)
    } else {
        None
    };
    Ok(SizedSeg { len, bytes })
}

/// Localité de la ressource d'après ses segments : distante si l'un est en HTTP(S) ou sur un
/// partage réseau (le premier fichier fait foi). Fichiers refusés par le résolveur (manifeste
/// distant) : distante, sans sonder le système de fichiers sur des chemins venus du réseau.
fn plan_locality(plan: &[SegmentPlan], files_allowed: bool) -> Locality {
    if !files_allowed
        || plan
            .iter()
            .any(|p| matches!(p.uri.scheme(), "http" | "https"))
    {
        return Locality::Remote;
    }
    plan.iter()
        .find_map(|p| file_url_path(&p.uri))
        .map_or(Locality::Local, |path| path_locality(&path))
}

impl SegmentedSource {
    /// Dimensionne les segments de `plan` (`NET_CONNECTIONS` requêtes en parallèle) et rend la
    /// source et sa table. `cancel` est gardé : le dimensionnement, les lectures différées et
    /// l'anticipation l'observent.
    ///
    /// # Errors
    /// `IoError::Net { kind: Cancelled }` si `cancel` est levé pendant le dimensionnement ;
    /// `InvalidData(OTT_TOO_MANY_SEGMENTS.id)` au-delà de [`MAX_SEGMENTS`] segments. Un segment
    /// injoignable n'est pas une erreur (ligne `Missing`).
    pub fn build(
        plan: Vec<SegmentPlan>,
        resolver: Arc<dyn Resolver>,
        cache: Arc<SegCache>,
        transform: Arc<dyn SegmentTransform>,
        cancel: Arc<AtomicBool>,
    ) -> Result<(SegmentedSource, Arc<SegmentTable>), IoError> {
        if plan.len() > MAX_SEGMENTS as usize {
            return Err(IoError::InvalidData(OTT_TOO_MANY_SEGMENTS.id));
        }
        // Plages hors des entiers sur 64 bits : refus avant toute requête.
        if plan
            .iter()
            .filter_map(|p| p.byterange)
            .any(|b| b.offset.checked_add(b.len).is_none())
        {
            return Err(IoError::InvalidData(OTT_PLAN_OVERFLOW.id));
        }
        let locality = plan_locality(&plan, resolver.allows_local_files());
        let sized = size_all(&plan, &resolver, &cancel)?;
        let mut fixed = Vec::with_capacity(plan.len());
        let mut missing = Vec::with_capacity(plan.len());
        let mut pending = Vec::new();
        let mut at = 0u64;
        let mut prev_key: Option<Arc<super::KeyInfo>> = None;
        for (i, (p, s)) in plan.into_iter().zip(sized).enumerate() {
            let (len, source_range, miss) = match (p.byterange, s) {
                (Some(b), _) if b.len > MAX_SEGMENT_BYTES => {
                    (0, None, Some(NetErrorKind::TooLarge))
                }
                // Somme contrôlée avant le dimensionnement.
                (Some(b), _) => (b.len, Some(b.offset..b.offset + b.len), None),
                (None, Ok(s)) => {
                    if let Some(bytes) = s.bytes {
                        pending.push((i, bytes));
                    }
                    (s.len, Some(0..s.len), None)
                }
                (None, Err(e)) => (0, None, Some(missing_kind(&e))),
            };
            let key = match (p.key, &prev_key) {
                (Some(k), Some(prev)) if **prev == k => Some(Arc::clone(prev)),
                (Some(k), _) => Some(Arc::new(k)),
                (None, _) => None,
            };
            prev_key.clone_from(&key);
            let end = at
                .checked_add(len)
                .ok_or(IoError::InvalidData(OTT_PLAN_OVERFLOW.id))?;
            fixed.push(Fixed {
                seq: p.seq,
                url: p.uri,
                origin: p.origin,
                declared_start: p.declared_start,
                declared_duration: p.declared_duration,
                virt: at..end,
                source_range,
                whole: p.byterange.is_none(),
                discontinuity: p.discontinuity,
                key,
            });
            missing.push(miss);
            at = end;
        }
        let table = Arc::new(SegmentTable::new(fixed, &missing, Arc::clone(&cache)));
        let inner = Arc::new(Inner {
            table: Arc::clone(&table),
            resolver,
            cache,
            transform,
            cancel,
            last: Mutex::new(None),
            fetching: Mutex::new(HashMap::new()),
            prev: AtomicU32::new(NONE),
            failures: Mutex::new(HashMap::new()),
        });
        // Segments lus entiers au dimensionnement : en cache tout de suite.
        for (i, bytes) in pending {
            let i = u32::try_from(i).unwrap_or(NONE);
            if inner.finish(i, bytes).is_ok() {
                inner.table.mark_read(i);
            }
        }
        Ok((SegmentedSource { inner, locality }, table))
    }

    /// Localité donnée par l'appelant (celle du manifeste) au lieu de celle des segments.
    #[must_use]
    pub fn with_locality(mut self, locality: Locality) -> SegmentedSource {
        self.locality = locality;
        self
    }

    /// Table des segments.
    #[must_use]
    pub fn table(&self) -> &Arc<SegmentTable> {
        &self.inner.table
    }
}

/// Dimensionne chaque segment sans plage, sur `NET_CONNECTIONS` fils ; rend un résultat par
/// segment (`Ok` sans requête pour une plage). Annulé : rend `Cancelled` sans attendre les fils,
/// qui s'arrêtent d'eux-mêmes (même jeton, ou délais du client).
fn size_all(
    plan: &[SegmentPlan],
    resolver: &Arc<dyn Resolver>,
    cancel: &Arc<AtomicBool>,
) -> Result<Vec<Result<SizedSeg, IoError>>, IoError> {
    let todo: Arc<Vec<(usize, Url)>> = Arc::new(
        plan.iter()
            .enumerate()
            .filter(|(_, p)| p.byterange.is_none())
            .map(|(i, p)| (i, p.uri.clone()))
            .collect(),
    );
    let mut out: Vec<Option<Result<SizedSeg, IoError>>> = (0..plan.len())
        .map(|i| {
            plan[i].byterange.map(|b| {
                Ok(SizedSeg {
                    len: b.len,
                    bytes: None,
                })
            })
        })
        .collect();
    if todo.is_empty() {
        return Ok(out.into_iter().flatten().collect());
    }
    let next = Arc::new(AtomicUsize::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let pending_bytes = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let (tx, rx) = mpsc::channel::<(usize, Result<SizedSeg, IoError>)>();
    for _ in 0..NET_CONNECTIONS.min(todo.len()) {
        let (todo, next, stop_w, tx) = (
            Arc::clone(&todo),
            Arc::clone(&next),
            Arc::clone(&stop),
            tx.clone(),
        );
        let (resolver, cancel, pending_bytes) = (
            Arc::clone(resolver),
            Arc::clone(cancel),
            Arc::clone(&pending_bytes),
        );
        let spawned = std::thread::Builder::new()
            .name("ma-ott-size".into())
            .spawn(move || {
                loop {
                    if stop_w.load(Ordering::SeqCst) || cancel.load(Ordering::SeqCst) {
                        return;
                    }
                    let n = next.fetch_add(1, Ordering::SeqCst);
                    let Some((i, url)) = todo.get(n) else {
                        return;
                    };
                    let mut r = size_one(resolver.as_ref(), url);
                    if let Ok(s) = &mut r
                        && let Some(b) = &s.bytes
                        && pending_bytes
                            .try_update(Ordering::SeqCst, Ordering::SeqCst, |used| {
                                used.checked_add(b.len() as u64)
                                    .filter(|&n| n <= PENDING_MAX)
                            })
                            .is_err()
                    {
                        // Au-delà de la réserve : relu à la première lecture.
                        s.bytes = None;
                    }
                    if tx.send((*i, r)).is_err() {
                        return;
                    }
                }
            });
        if let Err(e) = spawned {
            stop.store(true, Ordering::SeqCst);
            return Err(e.into());
        }
    }
    drop(tx);
    let mut left = todo.len();
    while left > 0 {
        if cancel.load(Ordering::SeqCst) {
            stop.store(true, Ordering::SeqCst);
            return Err(cancelled(&todo[0].1));
        }
        match rx.recv_timeout(SLICE) {
            Ok((i, r)) => {
                if let Err(IoError::Net {
                    kind: NetErrorKind::Cancelled,
                    ..
                }) = &r
                {
                    stop.store(true, Ordering::SeqCst);
                    return Err(cancelled(&plan[i].uri));
                }
                out[i] = Some(r);
                left -= 1;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                // Un fil s'est arrêté avant d'avoir fini (panique, ou jeton levé entre-temps).
                if cancel.load(Ordering::SeqCst) {
                    return Err(cancelled(&todo[0].1));
                }
                return Err(IoError::InvalidData(IoError::OPEN_PANIC));
            }
        }
    }
    Ok(out.into_iter().flatten().collect())
}

impl Inner {
    /// Transforme les octets lus du segment `i`, contrôle leur taille et les met en cache (un
    /// refus du cache est signalé une fois ; la lecture est servie quand même).
    fn finish(&self, i: u32, bytes: Vec<u8>) -> Result<Vec<u8>, IoError> {
        let row = self.table.row(i);
        let bytes = self.transform.apply(&row, bytes)?;
        if bytes.len() as u64 != row.virt.end - row.virt.start {
            return Err(IoError::InvalidData(TRANSFORM_LENGTH));
        }
        // Autre échec de l'écriture : la lecture est servie sans cache, sans message.
        if let Err(StoreError::WorkspaceFull) = self.cache.put(i, &bytes) {
            self.table.report_cache_full();
        }
        Ok(bytes)
    }

    /// Lit le segment `i` entier (ou sa plage d'origine) par le résolveur, puis
    /// [`Inner::finish`].
    fn load(&self, i: u32) -> Result<Vec<u8>, IoError> {
        let f = self.table.fixed(i);
        let range = f
            .source_range
            .clone()
            .unwrap_or(0..f.virt.end - f.virt.start);
        if self.cancel.load(Ordering::SeqCst) {
            return Err(cancelled(&f.url));
        }
        // Taille connue, manifeste figé : une seule requête, sans `HEAD`.
        let bytes = self
            .resolver
            .read_known(&Location::Url(f.url.clone()), range, f.whole)?;
        self.finish(i, bytes)
    }

    /// Lecture du segment `i` sur un fil, partagée par ceux qui l'attendent ; rend le créneau.
    fn start_fetch(self: &Arc<Self>, i: u32) -> Result<Arc<Slot>, IoError> {
        let mut map = lock(&self.fetching);
        if let Some(s) = map.get(&i) {
            return Ok(Arc::clone(s));
        }
        let slot = Arc::new(Slot::default());
        map.insert(i, Arc::clone(&slot));
        drop(map);
        let (me, s) = (Arc::clone(self), Arc::clone(&slot));
        let spawned = std::thread::Builder::new()
            .name("ma-ott-fetch".into())
            .spawn(move || {
                let r = me.load(i).map(Arc::new).map_err(FetchError::of);
                if r.is_ok() {
                    me.table.mark_read(i);
                }
                *lock(&s.done) = Some(r);
                s.cv.notify_all();
                lock(&me.fetching).remove(&i);
            });
        if let Err(e) = spawned {
            lock(&self.fetching).remove(&i);
            return Err(e.into());
        }
        Ok(slot)
    }

    /// Octets du segment `i` : lecture partagée, attendue par tranches de 50 ms (jeton observé).
    fn fetch(self: &Arc<Self>, i: u32) -> Result<Arc<Vec<u8>>, IoError> {
        let slot = self.start_fetch(i)?;
        let mut done = lock(&slot.done);
        loop {
            if let Some(r) = done.as_ref() {
                return r.clone().map_err(|e| e.to_io());
            }
            if self.cancel.load(Ordering::SeqCst) {
                return Err(cancelled(&self.table.fixed(i).url));
            }
            done = slot
                .cv
                .wait_timeout(done, SLICE)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Lit par anticipation le segment `i` s'il n'est ni en cache, ni en cours, ni absent.
    fn prefetch(self: &Arc<Self>, i: u32) {
        if i >= self.table.len()
            || self.cancel.load(Ordering::SeqCst)
            || self.cache.contains(i)
            || matches!(self.table.state(i), SegmentState::Missing { .. })
            || lock(&self.last).as_ref().is_some_and(|(k, _)| *k == i)
        {
            return;
        }
        let f = self.table.fixed(i);
        if f.virt.is_empty() {
            return;
        }
        let _ = self.start_fetch(i);
    }

    /// Segment `i` servi : un échec ancien ne doit plus le faire marquer absent par
    /// `resume_after`.
    fn served(&self, i: u32) {
        let mut failures = lock(&self.failures);
        if !failures.is_empty() {
            failures.remove(&i);
        }
    }

    /// Remplit `out` depuis l'offset `within` du segment `i`.
    fn read_piece(self: &Arc<Self>, i: u32, within: u64, out: &mut [u8]) -> Result<(), IoError> {
        if let SegmentState::Missing { kind } = self.table.state(i) {
            return Err(IoError::Net {
                kind,
                url: redact(&self.table.fixed(i).url),
            });
        }
        let copy = |bytes: &[u8], out: &mut [u8]| {
            let start = usize::try_from(within).unwrap_or(usize::MAX);
            match bytes.get(start..start + out.len()) {
                Some(src) => {
                    out.copy_from_slice(src);
                    Ok(())
                }
                None => Err(IoError::InvalidData(SEGMENT_BOUNDS)),
            }
        };
        if let Some((k, bytes)) = lock(&self.last).as_ref()
            && *k == i
        {
            copy(bytes, out)?;
            self.served(i);
            return Ok(());
        }
        // Absent du cache, incomplet ou illisible : relu comme un absent.
        if let Ok(Some(n)) = self.cache.read_at(i, within, out)
            && n == out.len()
        {
            self.served(i);
            return Ok(());
        }
        match self.fetch(i) {
            Ok(bytes) => {
                lock(&self.failures).remove(&i);
                *lock(&self.last) = Some((i, Arc::clone(&bytes)));
                copy(&bytes, out)
            }
            Err(e) => {
                // Échec réseau ou réponse plus courte que la taille dimensionnée : segment à
                // sauter par `resume_after`.
                let kind = match &e {
                    IoError::Net { kind, .. } => Some(kind.clone()),
                    IoError::Truncated { .. } => Some(NetErrorKind::Protocol),
                    _ => None,
                };
                if let Some(kind) = kind {
                    lock(&self.failures).insert(i, kind);
                }
                Err(e)
            }
        }
    }
}

impl ReadAt for SegmentedSource {
    fn len(&self) -> u64 {
        self.inner.table.total_len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        let inner = &self.inner;
        let total = inner.table.total_len();
        if offset >= total || buf.is_empty() {
            return Ok(0);
        }
        let want = usize::try_from(total - offset).map_or(buf.len(), |a| a.min(buf.len()));
        let mut done = 0usize;
        let mut first = None;
        let mut last = NONE;
        while done < want {
            let at = offset + done as u64;
            let Some(i) = inner.table.locate(at) else {
                break;
            };
            let virt = inner.table.fixed(i).virt.clone();
            let n = usize::try_from(virt.end - at).map_or(want - done, |a| a.min(want - done));
            inner.read_piece(i, at - virt.start, &mut buf[done..done + n])?;
            first.get_or_insert(i);
            last = i;
            done += n;
        }
        // Anticipation : deux lectures successives sur des segments qui se suivent (ou une
        // lecture à cheval sur deux segments).
        let prev = inner.prev.swap(last, Ordering::SeqCst);
        if let Some(first) = first
            && ((prev != NONE && first == prev.wrapping_add(1)) || first != last)
        {
            for k in 1..=READ_AHEAD {
                inner.prefetch(last.saturating_add(k));
            }
        }
        Ok(done)
    }

    fn resume_point(&self, failed_offset: u64) -> Option<u64> {
        SourceImpl::resume_after(self, failed_offset)
    }

    fn failure_start(&self, offset: u64) -> Option<u64> {
        SourceImpl::failed_segment_start(self, offset)
    }
}

impl SourceImpl for SegmentedSource {
    /// Manifeste figé à l'ouverture (décision 3) : toujours `Ok`.
    fn check_unchanged(&self) -> Result<(), IoError> {
        Ok(())
    }

    fn locality(&self) -> Locality {
        self.locality
    }

    /// Après une lecture en échec qui commençait à `failed_offset` : le premier segment, à
    /// partir de celui qui contient cet octet, dont une lecture a échoué (la lecture peut avoir
    /// commencé dans un segment lu sans faute) passe à `Missing` ; le suivant porte
    /// `after_missing`, son début entre dans les discontinuités et il est rendu. Un segment déjà
    /// marqué absent (un autre lecteur l'a constaté) donne aussi le début du suivant. `None` : pas
    /// de segment suivant, lecture annulée, ou aucun échec retenu.
    fn resume_after(&self, failed_offset: u64) -> Option<u64> {
        let inner = &self.inner;
        if inner.cancel.load(Ordering::SeqCst) {
            return None;
        }
        let first = inner.table.locate(failed_offset)?;
        let limit = failed_offset.saturating_add(RESUME_SPAN);
        for i in first..inner.table.len() {
            let f = inner.table.fixed(i);
            if i != first && f.virt.start >= limit {
                break;
            }
            if f.virt.is_empty() {
                continue;
            }
            if let Some(kind) = lock(&inner.failures).remove(&i) {
                if kind == NetErrorKind::Cancelled {
                    return None;
                }
                return inner.table.mark_missing(i, kind);
            }
            if let SegmentState::Missing { kind } = inner.table.state(i) {
                return inner.table.mark_missing(i, kind);
            }
        }
        None
    }

    /// Début du premier segment, à partir de celui qui contient `offset` (même étendue que
    /// [`SourceImpl::resume_after`]), dont une lecture a échoué ou qui est déjà absent ; rien
    /// n'est marqué. L'indexeur relit ainsi les octets sains d'une lecture qui a échoué plus
    /// loin, avant de sauter le segment perdu.
    fn failed_segment_start(&self, offset: u64) -> Option<u64> {
        let inner = &self.inner;
        let first = inner.table.locate(offset)?;
        let limit = offset.saturating_add(RESUME_SPAN);
        for i in first..inner.table.len() {
            let f = inner.table.fixed(i);
            if i != first && f.virt.start >= limit {
                break;
            }
            if f.virt.is_empty() {
                continue;
            }
            if lock(&inner.failures).contains_key(&i)
                || matches!(inner.table.state(i), SegmentState::Missing { .. })
            {
                return Some(f.virt.start);
            }
        }
        None
    }
}
