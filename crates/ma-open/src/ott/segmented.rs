//! Ressource segmentée : dimensionnement, lectures par le cache, anticipation, reprise après un
//! segment perdu. Voir la documentation du module parent.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use ma_hls::ByteRange;
use ma_io::{Cancel, IoError, Locality, NetErrorKind, ReadAt, Source, SourceImpl, path_locality};
use ma_store::{SegCache, StoreError};
use url::Url;

use super::table::{
    Fixed, InitFixed, InitPlan, Piece, SegmentPlan, SegmentRow, SegmentState, SegmentTable,
};
use super::{
    MAX_SEGMENT_BYTES, MAX_SEGMENTS, NET_CONNECTIONS, OTT_PLAN_OVERFLOW, OTT_TOO_MANY_SEGMENTS,
    SEGMENT_BOUNDS, shown_url,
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
    askers: Mutex<Askers>,
}

/// Qui attend la lecture : elle s'arrête quand plus personne ne la veut.
#[derive(Default)]
struct Askers {
    /// Demandée sans jeton (navigation) : elle va au bout.
    kept: bool,
    /// Jetons des autres (passe de contrôle).
    stops: Vec<Arc<AtomicBool>>,
    /// Abandonnée, sans retour.
    dropped: bool,
}

impl Slot {
    /// Se joint à la lecture ; faux si elle est abandonnée.
    fn join(&self, stop: Option<&Arc<AtomicBool>>) -> bool {
        let mut a = lock(&self.askers);
        match stop {
            _ if a.dropped => {}
            None => a.kept = true,
            Some(s) if a.stops.iter().any(|t| Arc::ptr_eq(s, t)) => {}
            Some(s) => a.stops.push(Arc::clone(s)),
        }
        !a.dropped
    }
}

impl Cancel for Slot {
    fn is_cancelled(&self) -> bool {
        let mut a = lock(&self.askers);
        a.dropped |= !a.kept && a.stops.iter().all(Cancel::is_cancelled);
        a.dropped
    }
}

/// État partagé de la source (fils de lecture et d'anticipation compris).
struct Inner {
    table: Arc<SegmentTable>,
    resolver: Arc<dyn Resolver>,
    cache: Arc<SegCache>,
    transform: Arc<dyn SegmentTransform>,
    cancel: Arc<AtomicBool>,
    /// Dernier morceau lu entier, servi sans relire le cache (et quand le cache l'a refusé).
    last: Mutex<Option<(Piece, Arc<Vec<u8>>)>>,
    /// Lectures en cours, par morceau.
    fetching: Mutex<HashMap<Piece, Arc<Slot>>>,
    /// Dernier segment touché par une lecture (`NONE` : aucun).
    prev: AtomicU32,
    /// Échec de la dernière lecture de chaque morceau (pour `resume_after`).
    failures: Mutex<HashMap<Piece, NetErrorKind>>,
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
        url: shown_url(url),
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
            url: shown_url(url),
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

/// Taille, plage source, absence et octets déjà lus d'un morceau de plage `b`, dimensionné `s`.
type SizedPiece = (
    u64,
    Option<std::ops::Range<u64>>,
    Option<NetErrorKind>,
    Option<Vec<u8>>,
);

fn sized_one(b: Option<ByteRange>, s: Result<SizedSeg, IoError>) -> SizedPiece {
    match (b, s) {
        (Some(b), _) if b.len > MAX_SEGMENT_BYTES => (0, None, Some(NetErrorKind::TooLarge), None),
        // Somme contrôlée avant le dimensionnement.
        (Some(b), Ok(_)) => (b.len, Some(b.offset..b.offset + b.len), None, None),
        (None, Ok(s)) => (s.len, Some(0..s.len), None, s.bytes),
        // Une plage n'est pas demandée : seul un absent déclaré y est en échec.
        (_, Err(e)) => (0, None, Some(missing_kind(&e)), None),
    }
}

/// Offsets virtuels au-delà de `u64`.
fn overflow() -> IoError {
    IoError::InvalidData(OTT_PLAN_OVERFLOW.id)
}

/// Plan refusé avant toute requête : trop de segments ou d'inits, plages hors des entiers sur
/// 64 bits, init inexistant, init repris après une autre suite de segments.
fn check_plan(plan: &[SegmentPlan], inits: &[InitPlan]) -> Result<(), IoError> {
    if plan.len() > MAX_SEGMENTS as usize || inits.len() > MAX_SEGMENTS as usize {
        return Err(IoError::InvalidData(OTT_TOO_MANY_SEGMENTS.id));
    }
    let overflow = plan
        .iter()
        .filter_map(|p| p.byterange)
        .chain(inits.iter().filter_map(|x| x.byterange))
        .any(|b| b.offset.checked_add(b.len).is_none());
    let mut used = vec![false; inits.len()];
    let mut prev = None;
    let mut bad_init = false;
    for k in plan.iter().map(|p| p.init) {
        if let Some(k) = k.filter(|&k| k != prev.unwrap_or(NONE)) {
            match used.get_mut(k as usize) {
                Some(u) if !*u => *u = true,
                _ => bad_init = true,
            }
        }
        prev = k;
    }
    if overflow || bad_init {
        return Err(IoError::InvalidData(OTT_PLAN_OVERFLOW.id));
    }
    Ok(())
}

/// Localité de la ressource d'après ses segments : distante si l'un est en HTTP(S) ou sur un
/// partage réseau (le premier fichier fait foi). Fichiers refusés par le résolveur (manifeste
/// distant) : distante, sans sonder le système de fichiers sur des chemins venus du réseau.
///
/// Copie ouverte par sa table : elle dit où est chaque segment ; seul un segment laissé en ligne la
/// rend distante.
fn plan_locality(plan: &[SegmentPlan], resolver: &dyn Resolver) -> Locality {
    if let Some(copy) = resolver.local_copy() {
        if plan.iter().any(|p| copy.is_remote(&p.uri)) {
            return Locality::Remote;
        }
        return plan
            .iter()
            .find_map(|p| copy.shown_path(&p.uri))
            .map_or(Locality::Local, |path| path_locality(&path));
    }
    if !resolver.allows_local_files()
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
        Self::build_with_inits(plan, Vec::new(), resolver, cache, transform, cancel)
    }

    /// Comme [`Self::build`] ; `plan[i].init` désigne l'entrée de `inits` du segment. Les octets
    /// d'un init sont placés juste avant le 1er segment qui l'emploie ; un changement d'init y
    /// pose une discontinuité déclarée (début de l'init) et `init_change`. Les inits sont
    /// dimensionnés avec les segments ; un init injoignable rend absents les segments qui
    /// l'emploient. La transformation ne s'applique qu'aux segments. Chaque init sert une seule
    /// suite de segments consécutifs (un init repris plus loin est une autre entrée, comme le
    /// fait `hls::inits_of`) : ses octets ne sont placés qu'une fois.
    ///
    /// # Errors
    /// Celles de [`Self::build`] ; `InvalidData(OTT_TOO_MANY_SEGMENTS.id)` aussi au-delà de
    /// [`MAX_SEGMENTS`] inits, `InvalidData(OTT_PLAN_OVERFLOW.id)` pour un segment qui désigne un
    /// init inexistant ou un init repris après une autre suite.
    #[allow(clippy::too_many_lines)] // une ligne par champ de la table
    pub fn build_with_inits(
        plan: Vec<SegmentPlan>,
        inits: Vec<InitPlan>,
        resolver: Arc<dyn Resolver>,
        cache: Arc<SegCache>,
        transform: Arc<dyn SegmentTransform>,
        cancel: Arc<AtomicBool>,
    ) -> Result<(SegmentedSource, Arc<SegmentTable>), IoError> {
        check_plan(&plan, &inits)?;
        let locality = plan_locality(&plan, resolver.as_ref());
        // Déclaré absent (`EXT-X-GAP`) : rien à demander, ni pour lui ni pour l'init qu'il est
        // seul à employer.
        let mut used = vec![false; inits.len()];
        for k in plan.iter().filter(|p| !p.gap).filter_map(|p| p.init) {
            used[k as usize] = true;
        }
        let targets: Vec<(Url, Option<ByteRange>, bool)> = plan
            .iter()
            .map(|p| (p.uri.clone(), p.byterange, p.gap))
            .chain(
                inits
                    .iter()
                    .zip(&used)
                    .map(|(x, u)| (x.uri.clone(), x.byterange, !u)),
            )
            .collect();
        let mut sized = size_all(&targets, &resolver, &cancel)?;
        let init_sized = sized.split_off(plan.len());
        let init_sized: Vec<_> = inits
            .iter()
            .zip(init_sized)
            .map(|(x, s)| sized_one(x.byterange, s))
            .collect();
        let mut fixed = Vec::with_capacity(plan.len());
        let mut missing = Vec::with_capacity(plan.len());
        let mut init_fixed: Vec<Option<InitFixed>> = inits.iter().map(|_| None).collect();
        let mut init_missing: Vec<Option<NetErrorKind>> = vec![None; inits.len()];
        let mut pending = Vec::new();
        let mut at = 0u64;
        let mut prev_key: Option<Arc<super::KeyInfo>> = None;
        let mut prev_init: Option<u32> = None;
        for (i, (p, s)) in plan.into_iter().zip(sized).enumerate() {
            let init_change = p.init.is_some() && p.init != prev_init;
            prev_init = p.init;
            let mut init_miss = None;
            if let Some(k) = p.init.map(|k| k as usize) {
                let (len, source_range, miss, bytes) = &init_sized[k];
                if init_fixed[k].is_none() {
                    // 1er segment qui l'emploie : l'init juste avant lui.
                    let end = at.checked_add(*len).ok_or_else(overflow)?;
                    if let Some(b) = bytes {
                        pending.push((Piece::Init(u32::try_from(k).unwrap_or(NONE)), b.clone()));
                    }
                    init_fixed[k] = Some(InitFixed {
                        url: inits[k].uri.clone(),
                        virt: at..end,
                        source_range: source_range.clone(),
                        whole: inits[k].byterange.is_none(),
                    });
                    init_missing[k].clone_from(miss);
                    at = end;
                }
                init_miss.clone_from(miss);
            }
            let (mut len, mut source_range, mut miss, bytes) = sized_one(p.byterange, s);
            if let Some(kind) = init_miss {
                // Sans son init, le segment est illisible : absent, sans octet virtuel.
                (len, source_range, miss) = (0, None, Some(kind));
            } else if let Some(bytes) = bytes {
                pending.push((Piece::Seg(u32::try_from(i).unwrap_or(NONE)), bytes));
            }
            let key = match (p.key, &prev_key) {
                (Some(k), Some(prev)) if **prev == *k => Some(Arc::clone(prev)),
                (k, _) => k,
            };
            prev_key.clone_from(&key);
            let end = at.checked_add(len).ok_or_else(overflow)?;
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
                gap: p.gap,
                key,
                init: p.init,
                init_change,
                dash: p.dash,
            });
            missing.push(miss);
            at = end;
        }
        // Init qu'aucun segment n'emploie : sans octet virtuel, à la fin.
        let init_fixed: Vec<InitFixed> = init_fixed
            .into_iter()
            .zip(inits)
            .map(|(x, plan)| {
                x.unwrap_or(InitFixed {
                    url: plan.uri,
                    virt: at..at,
                    source_range: None,
                    whole: plan.byterange.is_none(),
                })
            })
            .collect();
        let table = SegmentTable::new(
            fixed,
            &missing,
            init_fixed,
            &init_missing,
            Arc::clone(&cache),
        );
        let table = Arc::new(table.of_copy(resolver.local_copy().cloned()));
        let inner = Inner::new(Arc::clone(&table), resolver, cache, transform, cancel);
        // Morceaux lus entiers au dimensionnement : en cache tout de suite.
        for (p, bytes) in pending {
            if inner.finish(p, bytes).is_ok() {
                inner.table.mark_piece_read(p);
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
/// segment (`Ok` sans requête pour une plage, `Refused` sans requête pour un absent déclaré, 3e
/// champ). Annulé : rend `Cancelled` sans attendre les fils,
/// qui s'arrêtent d'eux-mêmes (même jeton, ou délais du client).
#[allow(clippy::too_many_lines)] // une seule boucle : file, résultats, annulation
fn size_all(
    plan: &[(Url, Option<ByteRange>, bool)],
    resolver: &Arc<dyn Resolver>,
    cancel: &Arc<AtomicBool>,
) -> Result<Vec<Result<SizedSeg, IoError>>, IoError> {
    let todo: Arc<Vec<(usize, Url)>> = Arc::new(
        plan.iter()
            .enumerate()
            .filter(|(_, p)| p.1.is_none() && !p.2)
            .map(|(i, p)| (i, p.0.clone()))
            .collect(),
    );
    let mut out: Vec<Option<Result<SizedSeg, IoError>>> = (0..plan.len())
        .map(|i| {
            if plan[i].2 {
                return Some(Err(IoError::Net {
                    kind: NetErrorKind::Refused,
                    url: shown_url(&plan[i].0),
                }));
            }
            plan[i].1.map(|b| {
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
                    return Err(cancelled(&plan[i].0));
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
    fn new(
        table: Arc<SegmentTable>,
        resolver: Arc<dyn Resolver>,
        cache: Arc<SegCache>,
        transform: Arc<dyn SegmentTransform>,
        cancel: Arc<AtomicBool>,
    ) -> Arc<Inner> {
        Arc::new(Inner {
            table,
            resolver,
            cache,
            transform,
            cancel,
            last: Mutex::new(None),
            fetching: Mutex::new(HashMap::new()),
            prev: AtomicU32::new(NONE),
            failures: Mutex::new(HashMap::new()),
        })
    }

    /// Transforme les octets lus du morceau `p` (segment seulement), contrôle leur taille et
    /// les met en cache (un refus du cache est signalé une fois ; la lecture est servie quand
    /// même).
    fn finish(&self, p: Piece, bytes: Vec<u8>) -> Result<Vec<u8>, IoError> {
        let bytes = match p {
            Piece::Seg(i) => self.transform.apply(&self.table.row(i), bytes)?,
            Piece::Init(_) => bytes,
        };
        let virt = self.table.piece_virt(p);
        if bytes.len() as u64 != virt.end - virt.start {
            return Err(IoError::InvalidData(TRANSFORM_LENGTH));
        }
        // Autre échec de l'écriture : la lecture est servie sans cache, sans message.
        if let Err(StoreError::WorkspaceFull) = self.cache.put(p.key(), &bytes) {
            self.table.report_cache_full();
        }
        Ok(bytes)
    }

    /// Lit le morceau `p` entier (ou sa plage d'origine) par le résolveur, puis
    /// [`Inner::finish`].
    fn load(&self, p: Piece, slot: &Arc<Slot>) -> Result<Vec<u8>, IoError> {
        let virt = self.table.piece_virt(p);
        let (url, source_range, whole) = self.table.piece_origin(p);
        let range = source_range.unwrap_or(0..virt.end - virt.start);
        if self.cancel.load(Ordering::SeqCst) {
            return Err(cancelled(url));
        }
        // Taille connue, manifeste figé : une seule requête, sans `HEAD`.
        let stoppable = self.resolver.stoppable(Arc::clone(slot) as _);
        let bytes = stoppable.as_ref().unwrap_or(&self.resolver).read_known(
            &Location::Url(url.clone()),
            range,
            whole,
        )?;
        self.finish(p, bytes)
    }

    /// Lecture du morceau `p` sur un fil, partagée par ceux qui l'attendent ; rend le créneau. Elle
    /// s'arrête quand tous ceux qui l'ont demandée avec un jeton `stop` l'ont levé.
    fn start_fetch(
        self: &Arc<Self>,
        p: Piece,
        stop: Option<&Arc<AtomicBool>>,
    ) -> Result<Arc<Slot>, IoError> {
        let mut map = lock(&self.fetching);
        if let Some(s) = map.get(&p)
            && s.join(stop)
        {
            return Ok(Arc::clone(s));
        }
        let slot = Arc::new(Slot::default());
        slot.join(stop);
        map.insert(p, Arc::clone(&slot));
        drop(map);
        let (me, s) = (Arc::clone(self), Arc::clone(&slot));
        let spawned = std::thread::Builder::new()
            .name("ma-ott-fetch".into())
            .spawn(move || {
                let r = me.load(p, &s).map(Arc::new).map_err(FetchError::of);
                if r.is_ok() {
                    me.table.count_fetched();
                    me.table.mark_piece_read(p);
                }
                // Créneau retiré avant d'y déposer le résultat : une lecture qui arrive ensuite
                // (nouvel essai après un échec) en ouvre un neuf au lieu de reprendre ce
                // résultat déjà rendu (course vue sous charge : `stale_failure_cleared_…`).
                me.forget(p, &s);
                *lock(&s.done) = Some(r);
                s.cv.notify_all();
            });
        if let Err(e) = spawned {
            self.forget(p, &slot);
            return Err(e.into());
        }
        Ok(slot)
    }

    /// Retire le créneau de `p`, sauf si un autre a remplacé `slot`, abandonné.
    fn forget(&self, p: Piece, slot: &Arc<Slot>) {
        let mut map = lock(&self.fetching);
        if map.get(&p).is_some_and(|s| Arc::ptr_eq(s, slot)) {
            map.remove(&p);
        }
    }

    /// Octets du morceau `p` : lecture partagée, attendue par tranches de 50 ms (jetons observés).
    fn fetch(
        self: &Arc<Self>,
        p: Piece,
        stop: Option<&Arc<AtomicBool>>,
    ) -> Result<Arc<Vec<u8>>, IoError> {
        let slot = self.start_fetch(p, stop)?;
        let mut done = lock(&slot.done);
        loop {
            if let Some(r) = done.as_ref() {
                return r.clone().map_err(|e| e.to_io());
            }
            if self.cancel.is_cancelled() || stop.is_some_and(Cancel::is_cancelled) {
                return Err(cancelled(self.table.piece_origin(p).0));
            }
            done = slot
                .cv
                .wait_timeout(done, SLICE)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Lit par anticipation le segment `i` s'il n'est ni en cache, ni en cours, ni absent.
    fn prefetch(self: &Arc<Self>, i: u32, stop: Option<&Arc<AtomicBool>>) {
        if i >= self.table.len()
            || self.cancel.load(Ordering::SeqCst)
            || self.cache.contains(i)
            || matches!(self.table.state(i), SegmentState::Missing { .. })
            || lock(&self.last)
                .as_ref()
                .is_some_and(|(k, _)| *k == Piece::Seg(i))
        {
            return;
        }
        let f = self.table.fixed(i);
        if f.virt.is_empty() {
            return;
        }
        let _ = self.start_fetch(Piece::Seg(i), stop);
    }

    /// Morceau `p` servi : un échec ancien ne doit plus le faire marquer absent par
    /// `resume_after`.
    fn served(&self, p: Piece) {
        let mut failures = lock(&self.failures);
        if !failures.is_empty() {
            failures.remove(&p);
        }
    }

    /// Remplit `out` depuis l'offset `within` du morceau `p`.
    fn read_piece(
        self: &Arc<Self>,
        p: Piece,
        within: u64,
        out: &mut [u8],
        stop: Option<&Arc<AtomicBool>>,
    ) -> Result<(), IoError> {
        if let SegmentState::Missing { kind } = self.table.piece_state(p) {
            return Err(IoError::Net {
                kind,
                url: shown_url(self.table.piece_origin(p).0),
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
            && *k == p
        {
            copy(bytes, out)?;
            self.served(p);
            return Ok(());
        }
        // Absent du cache, incomplet ou illisible : relu comme un absent.
        if let Ok(Some(n)) = self.cache.read_at(p.key(), within, out)
            && n == out.len()
        {
            self.served(p);
            return Ok(());
        }
        match self.fetch(p, stop) {
            Ok(bytes) => {
                lock(&self.failures).remove(&p);
                *lock(&self.last) = Some((p, Arc::clone(&bytes)));
                copy(&bytes, out)
            }
            Err(e) => {
                // Échec réseau ou réponse plus courte que la taille dimensionnée : segment à
                // sauter par `resume_after`.
                let kind = match &e {
                    // Le lecteur a renoncé : le segment n'y est pour rien.
                    _ if stop.is_some_and(Cancel::is_cancelled) => None,
                    IoError::Net { kind, .. } => Some(kind.clone()),
                    IoError::Truncated { .. } => Some(NetErrorKind::Protocol),
                    _ => None,
                };
                if let Some(kind) = kind {
                    lock(&self.failures).insert(p, kind);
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
        self.read(offset, buf, None)
    }

    fn read_until(
        &self,
        offset: u64,
        buf: &mut [u8],
        stop: &Arc<AtomicBool>,
    ) -> Result<usize, IoError> {
        self.read(offset, buf, Some(stop))
    }

    fn resume_point(&self, failed_offset: u64) -> Option<u64> {
        SourceImpl::resume_after(self, failed_offset)
    }

    fn failure_start(&self, offset: u64) -> Option<u64> {
        SourceImpl::failed_segment_start(self, offset)
    }
}

impl SegmentedSource {
    fn read(
        &self,
        offset: u64,
        buf: &mut [u8],
        stop: Option<&Arc<AtomicBool>>,
    ) -> Result<usize, IoError> {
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
            let Some(p) = inner.table.piece_at(at) else {
                break;
            };
            let virt = inner.table.piece_virt(p);
            let n = usize::try_from(virt.end - at).map_or(want - done, |a| a.min(want - done));
            inner.read_piece(p, at - virt.start, &mut buf[done..done + n], stop)?;
            // Anticipation suivie sur les segments seulement.
            if let Piece::Seg(i) = p {
                first.get_or_insert(i);
                last = i;
            }
            done += n;
        }
        // Anticipation : deux lectures successives sur des segments qui se suivent (ou une
        // lecture à cheval sur deux segments).
        let prev = if last == NONE {
            NONE
        } else {
            inner.prev.swap(last, Ordering::SeqCst)
        };
        if let Some(first) = first
            && ((prev != NONE && first == prev.wrapping_add(1)) || first != last)
        {
            for k in 1..=READ_AHEAD {
                inner.prefetch(last.saturating_add(k), stop);
            }
        }
        Ok(done)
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
        let limit = failed_offset.saturating_add(RESUME_SPAN);
        for (n, p) in pieces_from(&inner.table, failed_offset).enumerate() {
            let virt = inner.table.piece_virt(p);
            if n > 0 && virt.start >= limit {
                break;
            }
            if virt.is_empty() {
                continue;
            }
            let failed = lock(&inner.failures).remove(&p);
            let kind = match (failed, inner.table.piece_state(p)) {
                (Some(NetErrorKind::Cancelled), _) => return None,
                (Some(kind), _) | (None, SegmentState::Missing { kind }) => kind,
                (None, _) => continue,
            };
            return match p {
                Piece::Seg(i) => inner.table.mark_missing(i, kind),
                Piece::Init(k) => inner.table.mark_init_missing(k, kind),
            };
        }
        None
    }

    /// Début du premier segment, à partir de celui qui contient `offset` (même étendue que
    /// [`SourceImpl::resume_after`]), dont une lecture a échoué ou qui est déjà absent ; rien
    /// n'est marqué. L'indexeur relit ainsi les octets sains d'une lecture qui a échoué plus
    /// loin, avant de sauter le segment perdu.
    fn failed_segment_start(&self, offset: u64) -> Option<u64> {
        let inner = &self.inner;
        let limit = offset.saturating_add(RESUME_SPAN);
        for (n, p) in pieces_from(&inner.table, offset).enumerate() {
            let virt = inner.table.piece_virt(p);
            if n > 0 && virt.start >= limit {
                break;
            }
            if virt.is_empty() {
                continue;
            }
            if lock(&inner.failures).contains_key(&p)
                || matches!(inner.table.piece_state(p), SegmentState::Missing { .. })
            {
                return Some(virt.start);
            }
        }
        None
    }
}

/// Morceaux à partir de celui qui contient `offset`, dans l'ordre de la ressource virtuelle :
/// chaque segment précédé de son init s'il en change. Rien si `offset` n'est dans aucun morceau.
fn pieces_from(table: &SegmentTable, offset: u64) -> impl Iterator<Item = Piece> + '_ {
    let start = table.piece_at(offset);
    let first_seg = match start {
        Some(Piece::Seg(i)) => Some(i),
        // Init : le 1er segment qui l'emploie le suit.
        Some(Piece::Init(k)) => (0..table.len()).find(|&i| {
            let f = table.fixed(i);
            f.init == Some(k) && f.init_change
        }),
        None => None,
    };
    let lead = matches!(start, Some(Piece::Init(_)))
        .then_some(start)
        .flatten();
    let segs = first_seg.map_or(0..0, |i| i..table.len());
    lead.into_iter().chain(segs.flat_map(move |i| {
        let f = table.fixed(i);
        let init = f
            .init
            .filter(|_| f.init_change && Some(Piece::Seg(i)) != start)
            .map(Piece::Init);
        // L'init qui ouvre la suite est déjà rendu en tête.
        let init = init.filter(|p| Some(*p) != start);
        init.into_iter().chain(std::iter::once(Piece::Seg(i)))
    }))
}
