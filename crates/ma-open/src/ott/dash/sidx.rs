//! Index d'une Representation `SegmentBase` (`DASH.SEG.04`) : un seul fichier, découpé en
//! segments par les références de son `sidx` ([`read_sidx_index`]). Lu par le contrôle de fond,
//! jamais à l'ouverture ; gardé par Representation, et partagé entre celles qui déclarent le même
//! ([`DashIndexes`]).
//!
//! - **Lecture** : une requête `Range` sur `@indexRange`, qui doit commencer par une boîte `sidx`
//!   entière ([`SidxError::IndexRangeInvalid`] sinon). Sans `@indexRange`, les
//!   [`SIDX_SEARCH_BYTES`] octets qui suivent l'init (`Initialization@range` du même fichier) ou
//!   le début du fichier sont lus, et la 1re boîte `sidx` de premier niveau y est cherchée
//!   ([`SidxError::NotFound`]).
//! - **Hiérarchie** : une référence vers un `sidx` est suivie jusqu'à [`MAX_SIDX_DEPTH`] niveaux
//!   ([`SidxError::TooDeep`] au-delà) ; le `sidx` fils est lu dans les octets déjà lus, sinon par
//!   une requête (au plus [`MAX_SIDX_FETCHES`]). Les segments sont les feuilles, dans l'ordre
//!   des références.
//! - **Entrée hostile** : chaque octet du `sidx` est une donnée distante. Bornes vérifiées avant
//!   toute allocation (`@indexRange` et boîtes au-delà de [`MAX_SIDX_BYTES`] en tout,
//!   [`SidxError::TooLarge`]) ; arithmétique vérifiée sur les offsets, tailles et instants
//!   (débordement de `offset + referenced_size`, `reference_count` qui ne tient pas dans la
//!   boîte, référence vide, plage après la fin du fichier, fils hors de la référence qui le désigne :
//!   [`SidxError::Malformed`]) ; au plus [`crate::ott::MAX_SEGMENTS`] segments
//!   ([`SidxError::TooManySegments`]). Aucune borne n'échoue en silence : chaque erreur a son
//!   constat ([`SidxError::finding`]).
//! - **Annulation** : `cancel` est vu avant chaque requête et dans chaque boucle ; une requête en
//!   cours s'arrête par le jeton du résolveur (celui de la session, le même en pratique).
//! - **Serveur sans `Range`** : la première requête rend la ressource entière, au plus
//!   `ma_net::MAX_UNRANGED_BYTES` octets (au-delà, [`SidxError::TooLarge`] sans lire la suite).
//!   Ce corps sert à toute la lecture, `sidx` fils compris : une seule requête. Il est aussi
//!   gardé dans [`WholeFiles`], où l'ouverture de la Representation relit ses segments.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use ma_bmff::Sidx;
use ma_core::{Message, Param, Severity};
use ma_dash::{ByteRange, DateTime, Finding, RepRef, SegmentBaseDecl};
use ma_io::{IoError, NetErrorKind};
use ma_store::{StoreError, Workspace};
use url::Url;

use super::DashClock;
use crate::ott::MAX_SEGMENTS;
use crate::ott::hls::net_kind;
use crate::ott::whole_files::WholeFiles;
use crate::registry::{Location, RangeBody, Resolver};

/// Octets de boîtes `sidx` lus au plus pour un index (`@indexRange` et `sidx` fils).
pub const MAX_SIDX_BYTES: u64 = 4 << 20;

/// Niveaux de `sidx` au plus (celui de tête compris).
pub const MAX_SIDX_DEPTH: u32 = 4;

/// Fenêtre lue après l'init pour chercher le `sidx` sans `@indexRange`.
pub const SIDX_SEARCH_BYTES: u64 = 64 << 10;

/// Octets lus d'un coup pour un `sidx` fils hors des octets déjà lus, gardés pour les fils
/// suivants (index rangés en tête) : assez pour un fils d'environ 1 360 références.
const CHILD_CHUNK: u64 = 16 << 10;

/// Requêtes de `sidx` fils au plus (hors de `@indexRange`). La vraie borne est le volume : des
/// morceaux de 16 Kio (`CHILD_CHUNK`) qui, en tout, ne dépassent pas ce qu'un serveur sans
/// `Range` fait lire (`MAX_UNRANGED_BYTES`, 64 Mio) ; un fils plus grand qu'un morceau est en plus compté par
/// [`MAX_SIDX_BYTES`]. Soit 4 096 requêtes : un `sidx` fils mêlé à ses données en coûte une, ce
/// qui admet 68 h de contenu à un fils par minute, ou 11 h à un fils toutes les 10 s.
#[allow(clippy::cast_possible_truncation)] // 4 096
pub const MAX_SIDX_FETCHES: u32 = (ma_net::MAX_UNRANGED_BYTES / CHILD_CHUNK) as u32;

/// Segment d'un fichier `SegmentBase` : une feuille du `sidx`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SidxSegment {
    /// Plage d'octets dans le fichier.
    pub range: ByteRange,
    /// Instant de début, en `timescale` du `sidx` : `earliest_presentation_time` plus les durées
    /// des références précédentes (sans `presentationTimeOffset`).
    pub start: u64,
    /// `subsegment_duration`, en `timescale`.
    pub duration: u32,
    pub starts_with_sap: bool,
    pub sap_type: u8,
}

/// Index d'une Representation `SegmentBase`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidxIndex {
    /// `Initialization@range` déclaré.
    pub init: Option<ByteRange>,
    /// `timescale` du `sidx` de tête (non nul ; celui de chaque fils est le même).
    pub timescale: u32,
    /// `earliest_presentation_time` du `sidx` de tête.
    pub earliest_pt: u64,
    /// Feuilles, **dans l'ordre des références** (celui de la présentation) : rien ne garantit
    /// des offsets croissants ni des plages disjointes. Jamais vide (au plus [`crate::ott::MAX_SEGMENTS`]).
    pub segments: Vec<SidxSegment>,
    /// `sidx` fils sans aucune référence, parmi d'autres qui en ont : leur durée n'a pas de
    /// segment ([`Self::finding`]).
    pub empty_children: u32,
}

impl SidxIndex {
    /// Constat `dash-sidx-empty-child` (Avertissement, Adressage) situé sur la déclaration ;
    /// `None` si chaque `sidx` a des références.
    #[must_use]
    pub fn finding(&self, decl: &SegmentBaseDecl) -> Option<Finding> {
        let def = &ma_dash::messages::DASH_SIDX_EMPTY_CHILD;
        (self.empty_children > 0).then(|| Finding {
            pos: decl.pos.clone(),
            def,
            severity: Severity::Warning,
            sub_family: ma_dash::messages::sub_family(def),
            params: vec![("count", Param::UInt(u64::from(self.empty_children)))],
        })
    }
}

/// Échec de la lecture d'un index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidxError {
    /// Requête en échec (annulation : `Cancelled`).
    Net(NetErrorKind),
    /// `@indexRange` hors du fichier, ou qui ne commence pas par une boîte `sidx` entière.
    IndexRangeInvalid,
    /// Sans `@indexRange` : aucune boîte `sidx` de premier niveau dans la fenêtre lue.
    NotFound,
    /// Références incohérentes (voir le module).
    Malformed,
    /// `sidx` fils d'un autre `timescale` que celui de tête (permis par la norme, non pris en
    /// charge : aucune conversion d'instants).
    TimescaleMismatch,
    /// Aucune référence : un index sans segment.
    Empty,
    /// `sidx` imbriqués au-delà de [`MAX_SIDX_DEPTH`].
    TooDeep,
    /// Borne dépassée : `MAX_SIDX_BYTES`, `MAX_SIDX_FETCHES`, ou `MAX_UNRANGED_BYTES` (serveur
    /// sans lecture partielle, fichier plus grand).
    TooLarge { limit: &'static str },
    /// Plus de [`crate::ott::MAX_SEGMENTS`] feuilles.
    TooManySegments,
}

impl SidxError {
    /// Genre d'échec de la Representation (état d'une ligne de variante) : celui de la requête,
    /// `TooLarge` pour une borne, `Protocol` pour un index incohérent.
    #[must_use]
    pub fn net_kind(&self) -> NetErrorKind {
        match self {
            SidxError::Net(k) => k.clone(),
            SidxError::TooLarge { .. } | SidxError::TooManySegments => NetErrorKind::TooLarge,
            SidxError::IndexRangeInvalid
            | SidxError::NotFound
            | SidxError::Malformed
            | SidxError::TimescaleMismatch
            | SidxError::Empty
            | SidxError::TooDeep => NetErrorKind::Protocol,
        }
    }

    /// Constat `dash-index-range-invalid` (Erreur, Adressage), situé sur la déclaration
    /// `SegmentBase` ; `None` pour un échec de requête (signalé comme tel).
    #[must_use]
    pub fn finding(&self, decl: &SegmentBaseDecl) -> Option<Finding> {
        let (reason, limit) = match self {
            SidxError::Net(_) => return None,
            SidxError::IndexRangeInvalid => ("not_sidx", "none"),
            SidxError::NotFound => ("not_found", "none"),
            SidxError::Malformed => ("malformed", "none"),
            SidxError::TimescaleMismatch => ("timescale", "none"),
            SidxError::Empty => ("empty", "none"),
            SidxError::TooDeep => ("too_deep", "MAX_SIDX_DEPTH"),
            SidxError::TooLarge { limit } => ("too_large", *limit),
            SidxError::TooManySegments => ("too_many_segments", "MAX_SEGMENTS"),
        };
        let def = &ma_dash::messages::DASH_INDEX_RANGE_INVALID;
        let range = decl.index_range.map_or_else(
            || "none".to_owned(),
            |r| format!("{}-{}", r.start, r.end_incl),
        );
        Some(Finding {
            pos: decl.pos.clone(),
            def,
            severity: Severity::Error,
            sub_family: ma_dash::messages::sub_family(def),
            params: vec![
                ("range", Param::Text(range)),
                ("reason", Param::Text(reason.to_owned())),
                ("limit", Param::Text(limit.to_owned())),
            ],
        })
    }
}

/// Ce qui détermine un index : deux Representations de même clé ont le même.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct IndexKey {
    url: Url,
    range: Option<ByteRange>,
    /// Init déclaré : dans le même fichier ou non, et sa plage (début de la recherche).
    init: Option<(bool, Option<ByteRange>)>,
}

impl IndexKey {
    pub(crate) fn new(url: &Url, decl: &SegmentBaseDecl) -> IndexKey {
        IndexKey {
            url: url.clone(),
            range: decl.index_range,
            init: decl
                .initialization
                .as_ref()
                .map(|i| (i.url.is_none(), i.range)),
        }
    }
}

/// Mémoire au plus des index gardés pour une session ([`DashIndexes`]) : 2 millions de segments.
pub const MAX_SESSION_INDEX_BYTES: usize = 64 << 20;

/// État de l'index d'une Representation `SegmentBase` dans la session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum IndexState {
    /// Pas encore lu : ses segments sont à lire (`DASH.SEG.04`).
    #[default]
    ToRead,
    Read(Arc<SidxIndex>),
    /// Lecture en échec par le contrôle de fond.
    Failed(SidxError),
    /// Lu, mais pas gardé ([`MAX_SESSION_INDEX_BYTES`]) : l'ouverture de la Representation le
    /// relit.
    NotKept,
}

/// Index gardés, sous un seul verrou.
#[derive(Debug, Default)]
struct Kept {
    by_rep: HashMap<RepRef, IndexState>,
    by_key: HashMap<IndexKey, Arc<SidxIndex>>,
    /// Octets des index gardés, chacun compté une fois.
    used: usize,
}

/// Reçoit un constat d'index situé ([`DashIndexes::on_finding`]).
pub type IndexFindings = Arc<dyn Fn(Message) + Send + Sync>;

/// Constats d'index déjà dits dans la session, par Representation et par message.
#[derive(Default)]
struct Said {
    to: OnceLock<IndexFindings>,
    all: Mutex<HashSet<(RepRef, &'static str)>>,
}

impl std::fmt::Debug for Said {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Said").finish_non_exhaustive()
    }
}

/// Index lus, par Representation, et fichiers entiers de la session (partagés entre le contrôle
/// de fond et l'ouverture d'une Representation). Au plus [`MAX_SESSION_INDEX_BYTES`] octets
/// d'index : au-delà, un index n'est pas gardé ([`IndexState::NotKept`]).
#[derive(Debug)]
pub struct DashIndexes {
    kept: Mutex<Kept>,
    limit: usize,
    files: Mutex<Option<Arc<WholeFiles>>>,
    /// Heure des fenêtres d'un direct ([`DashIndexes::live_time`]).
    live_time: OnceLock<DateTime>,
    said: Said,
}

impl Default for DashIndexes {
    fn default() -> DashIndexes {
        DashIndexes::with_limit(MAX_SESSION_INDEX_BYTES)
    }
}

/// Mémoire d'un index gardé (l'URL de sa clé, `url`, comprise).
fn cost(i: &SidxIndex, url: usize) -> usize {
    i.segments
        .len()
        .saturating_mul(size_of::<SidxSegment>())
        .saturating_add(size_of::<SidxIndex>() + size_of::<IndexKey>())
        .saturating_add(url)
}

impl DashIndexes {
    /// Index vides, au plus `limit` octets gardés ([`MAX_SESSION_INDEX_BYTES`] par défaut).
    #[must_use]
    pub fn with_limit(limit: usize) -> DashIndexes {
        DashIndexes {
            kept: Mutex::default(),
            limit,
            files: Mutex::default(),
            live_time: OnceLock::new(),
            said: Said::default(),
        }
    }

    /// Rassemble dans `to` les constats d'index de l'ouverture d'une Representation, et fait dire
    /// chacun **une fois** par session et par Representation, que l'ouverture ou le contrôle le trouve
    /// le premier : ce contrôle ne rend plus que ceux qui sont neufs. Sans cet appel, l'ouverture les
    /// met au rapport de la Representation, et chacun redit les siens. Sans effet au 2e appel.
    pub fn on_finding(&self, to: IndexFindings) {
        let _ = self.said.to.set(to);
    }

    /// Destinataire des constats d'index de la session, s'il y en a un.
    pub(crate) fn findings(&self) -> Option<&IndexFindings> {
        self.said.to.get()
    }

    /// Le constat d'index `id` de `r` est à dire : toujours sans destinataire, sinon au 1er appel.
    pub(crate) fn first_time(&self, r: RepRef, id: &'static str) -> bool {
        self.findings().is_none()
            || self
                .said
                .all
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert((r, id))
    }

    /// Heure à laquelle se calculent les fenêtres d'un direct : celle de `clock` au 1er appel, la
    /// même ensuite. Le contrôle et une Representation ouverte ont ainsi les mêmes segments, et
    /// ceux reconstitués autour d'eux ne les répètent pas.
    ///
    /// Une session l'appelle dès qu'elle lit le MPD : la fenêtre est celle de cette lecture, pas du
    /// 1er contrôle.
    pub fn live_time(&self, clock: &dyn DashClock) -> DateTime {
        *self.live_time.get_or_init(|| clock.now())
    }

    /// Borne de la mémoire des index gardés, en octets.
    #[must_use]
    pub fn limit(&self) -> usize {
        self.limit
    }

    fn lock(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[must_use]
    pub fn get(&self, r: RepRef) -> Option<Arc<SidxIndex>> {
        match self.lock().by_rep.get(&r) {
            Some(IndexState::Read(i)) => Some(Arc::clone(i)),
            _ => None,
        }
    }

    /// État de l'index de `r` ; [`IndexState::ToRead`] tant que rien n'a été lu.
    #[must_use]
    pub fn state(&self, r: RepRef) -> IndexState {
        self.lock().by_rep.get(&r).cloned().unwrap_or_default()
    }

    /// Garde `i` pour `r` seule, dans la borne ; `false` s'il n'est pas gardé.
    pub fn insert(&self, r: RepRef, i: Arc<SidxIndex>) -> bool {
        self.keep(r, None, i)
    }

    /// Index de `r`, sinon celui déjà lu sous la même clé, qui devient alors le sien.
    pub(crate) fn find(&self, r: RepRef, key: &IndexKey) -> Option<Arc<SidxIndex>> {
        let mut kept = self.lock();
        if let Some(IndexState::Read(i)) = kept.by_rep.get(&r) {
            return Some(Arc::clone(i));
        }
        let i = Arc::clone(kept.by_key.get(key)?);
        kept.by_rep.insert(r, IndexState::Read(Arc::clone(&i)));
        Some(i)
    }

    /// Garde l'index lu pour `r` et le partage sous `key` ; `false` si la borne l'interdit.
    #[must_use]
    pub(crate) fn share(&self, r: RepRef, key: IndexKey, i: &Arc<SidxIndex>) -> bool {
        self.keep(r, Some(key), Arc::clone(i))
    }

    fn keep(&self, r: RepRef, key: Option<IndexKey>, i: Arc<SidxIndex>) -> bool {
        let mut kept = self.lock();
        // Déjà compté : même clé, lue en même temps par le contrôle et par une ouverture.
        if let Some(known) = key.as_ref().and_then(|k| kept.by_key.get(k)) {
            let known = IndexState::Read(Arc::clone(known));
            kept.by_rep.insert(r, known);
            return true;
        }
        let url = key.as_ref().map_or(0, |k| k.url.as_str().len());
        let used = kept.used.saturating_add(cost(&i, url));
        if used > self.limit {
            kept.by_rep.insert(r, IndexState::NotKept);
            return false;
        }
        kept.used = used;
        if let Some(k) = key {
            kept.by_key.insert(k, Arc::clone(&i));
        }
        kept.by_rep.insert(r, IndexState::Read(i));
        true
    }

    /// Note l'échec de la lecture de l'index de `r`, sauf s'il a été lu entre-temps.
    pub(crate) fn fail(&self, r: RepRef, e: SidxError) {
        let mut kept = self.lock();
        let state = kept.by_rep.entry(r).or_default();
        if !matches!(state, IndexState::Read(_)) {
            *state = IndexState::Failed(e);
        }
    }

    /// Fichiers entiers de la session, s'ils ont déjà été créés ([`Self::whole_files`]).
    pub(crate) fn known_files(&self) -> Option<Arc<WholeFiles>> {
        self.files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Fichiers entiers des serveurs sans `Range`, communs à la lecture des index et à celle des
    /// segments : **un seul** par `DashIndexes`, donc par session, créé dans `workspace` au 1er
    /// appel.
    ///
    /// # Errors
    /// Celle de la création du cache dans l'espace de travail.
    pub fn whole_files(&self, workspace: &Arc<Workspace>) -> Result<Arc<WholeFiles>, StoreError> {
        let mut files = self.files.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(f) = files.as_ref() {
            return Ok(Arc::clone(f));
        }
        let f = Arc::new(WholeFiles::new(workspace.create_seg_cache()?));
        *files = Some(Arc::clone(&f));
        Ok(f)
    }
}

/// Index du fichier `url` (URL du fichier **confinée**, `DashSegments::file`) d'une
/// Representation déclarée par `decl` (voir le module). `files` : fichiers entiers des serveurs
/// sans lecture partielle ; un fichier qui y est déjà se lit sans requête, un corps entier reçu y
/// est mis. `None` : ce corps ne sert qu'à cet appel.
///
/// # Errors
/// Voir [`SidxError`] ; `Net(Cancelled)` si `cancel` est levé.
pub fn read_sidx_index(
    url: &Url,
    decl: &SegmentBaseDecl,
    resolver: &Arc<dyn Resolver>,
    files: Option<&WholeFiles>,
    cancel: &AtomicBool,
) -> Result<SidxIndex, SidxError> {
    let mut r = Reader {
        loc: Location::Url(url.clone()),
        url,
        resolver: resolver.as_ref(),
        files,
        cancel,
        whole: None,
        main: (0, Vec::new()),
        extra: None,
        used: 0,
        fetches: 0,
        empty_children: 0,
    };
    let top = match decl.index_range {
        Some(range) => r.top_from_range(range)?,
        None => r.top_by_search(decl)?,
    };
    if top.timescale == 0 {
        return Err(SidxError::Malformed);
    }
    let mut segments = Vec::new();
    r.walk(&top, 1, top.earliest_pt, &mut segments)?;
    if segments.is_empty() {
        return Err(SidxError::Empty);
    }
    Ok(SidxIndex {
        init: decl.initialization.as_ref().and_then(|i| i.range),
        timescale: top.timescale,
        earliest_pt: top.earliest_pt,
        segments,
        empty_children: r.empty_children,
    })
}

/// Lecture d'un index : octets lus (`@indexRange` ou fenêtre de recherche, puis le dernier
/// morceau lu pour un fils), budget de boîtes et de requêtes.
struct Reader<'a> {
    loc: Location,
    url: &'a Url,
    resolver: &'a dyn Resolver,
    files: Option<&'a WholeFiles>,
    cancel: &'a AtomicBool,
    /// Fichier entier, dès qu'un serveur sans `Range` l'a envoyé (au plus
    /// `ma_net::MAX_UNRANGED_BYTES` octets, le temps de la lecture).
    whole: Option<Vec<u8>>,
    /// Octets de `@indexRange` (ou de la fenêtre de recherche), à partir de l'offset donné.
    main: (u64, Vec<u8>),
    /// Dernier morceau lu pour un `sidx` fils.
    extra: Option<(u64, Vec<u8>)>,
    /// Octets de boîtes `sidx` lus jusqu'ici (borne [`MAX_SIDX_BYTES`]).
    used: u64,
    fetches: u32,
    empty_children: u32,
}

/// Échec d'une requête, typé ; `truncated` : erreur d'une plage hors du fichier (`416` d'un
/// serveur HTTP quand elle commence après la fin).
fn io_error(e: &IoError, truncated: SidxError) -> SidxError {
    match e {
        IoError::Truncated { .. }
        | IoError::Net {
            kind: NetErrorKind::Status(416),
            ..
        } => truncated,
        IoError::Net {
            kind: NetErrorKind::TooLarge,
            ..
        } => SidxError::TooLarge {
            limit: "MAX_UNRANGED_BYTES",
        },
        e => SidxError::Net(net_kind(e)),
    }
}

/// En-tête de boîte en tête de `b` : (type, taille annoncée, longueur d'en-tête) ; `None` si
/// incomplet ou de taille 0 (« jusqu'à la fin », sans sens pour un index).
pub(super) fn header(b: &[u8]) -> Option<([u8; 4], u64, u64)> {
    let len = u64::try_from(b.len()).ok()?;
    let h = ma_bmff::read_header(&b, 0, len).ok()??;
    (!h.to_end).then_some((h.kind, h.size, u64::from(h.header_len)))
}

impl Reader<'_> {
    fn check(&self) -> Result<(), SidxError> {
        if self.cancel.load(Ordering::SeqCst) {
            Err(SidxError::Net(NetErrorKind::Cancelled))
        } else {
            Ok(())
        }
    }

    /// Boîte `sidx` de `size` octets comptée dans le budget, avant toute lecture.
    fn take(&mut self, size: u64) -> Result<(), SidxError> {
        match self.used.checked_add(size) {
            Some(u) if u <= MAX_SIDX_BYTES => {
                self.used = u;
                Ok(())
            }
            _ => Err(SidxError::TooLarge {
                limit: "MAX_SIDX_BYTES",
            }),
        }
    }

    /// `sidx` de tête : la boîte entière au début de `@indexRange`.
    fn top_from_range(&mut self, range: ByteRange) -> Result<Sidx, SidxError> {
        let len = range
            .end_incl
            .checked_sub(range.start)
            .and_then(|d| d.checked_add(1))
            .ok_or(SidxError::IndexRangeInvalid)?;
        if len > MAX_SIDX_BYTES {
            return Err(SidxError::TooLarge {
                limit: "MAX_SIDX_BYTES",
            });
        }
        if range.start.checked_add(len).is_none() {
            return Err(SidxError::IndexRangeInvalid);
        }
        let bytes = self.load(range.start, len, SidxError::IndexRangeInvalid)?;
        if u64::try_from(bytes.len()).ok() != Some(len) {
            return Err(SidxError::IndexRangeInvalid);
        }
        let (kind, size, hlen) = header(&bytes).ok_or(SidxError::IndexRangeInvalid)?;
        if kind != *b"sidx" || size < hlen || size > len {
            return Err(SidxError::IndexRangeInvalid);
        }
        self.take(size)?;
        let s = ma_bmff::read_sidx(&bytes, range.start).ok_or(SidxError::Malformed)?;
        self.main = (range.start, bytes);
        Ok(s)
    }

    /// `sidx` de tête sans `@indexRange` : 1re boîte `sidx` de premier niveau dans les
    /// [`SIDX_SEARCH_BYTES`] octets qui suivent l'init du même fichier (ou du début).
    fn top_by_search(&mut self, decl: &SegmentBaseDecl) -> Result<Sidx, SidxError> {
        let start = match &decl.initialization {
            Some(i) if i.url.is_none() => match i.range {
                Some(r) => r.end_incl.checked_add(1).ok_or(SidxError::NotFound)?,
                None => 0,
            },
            _ => 0,
        };
        let bytes = self.load(start, SIDX_SEARCH_BYTES, SidxError::NotFound)?;
        let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        let mut at = 0u64;
        // Au plus `SIDX_SEARCH_BYTES / 8` boîtes : chacune avance d'au moins 8 octets.
        loop {
            self.check()?;
            let i = usize::try_from(at).map_err(|_| SidxError::NotFound)?;
            let (kind, size, hlen) = bytes.get(i..).and_then(header).ok_or(SidxError::NotFound)?;
            if size < hlen {
                return Err(SidxError::NotFound);
            }
            let offset = start.checked_add(at).ok_or(SidxError::NotFound)?;
            if kind == *b"sidx" {
                if size > MAX_SIDX_BYTES {
                    return Err(SidxError::TooLarge {
                        limit: "MAX_SIDX_BYTES",
                    });
                }
                self.take(size)?;
                let box_end = at.checked_add(size).ok_or(SidxError::Malformed)?;
                let s = if box_end <= len {
                    let j = usize::try_from(box_end).map_err(|_| SidxError::Malformed)?;
                    ma_bmff::read_sidx(&bytes[i..j], offset)
                } else {
                    // Boîte qui déborde de la fenêtre : lue entière, bornée ci-dessus.
                    self.fetch(offset, size)?;
                    self.cached(offset, size)
                        .and_then(|b| ma_bmff::read_sidx(b, offset))
                };
                let s = s.ok_or(SidxError::Malformed)?;
                self.main = (start, bytes);
                return Ok(s);
            }
            at = at.checked_add(size).ok_or(SidxError::NotFound)?;
            if at >= len {
                return Err(SidxError::NotFound);
            }
        }
    }

    /// Au plus `len` octets à `offset` sans requête : du fichier entier reçu pendant cette
    /// lecture, ou de `files` (la plage demandée seulement, jamais tout le fichier).
    fn known(&self, offset: u64, len: u64) -> Option<Vec<u8>> {
        let end = offset.saturating_add(len);
        if let Some(b) = self.whole.as_deref() {
            let clip = |v: u64| usize::try_from(v).unwrap_or(usize::MAX).min(b.len());
            return Some(b[clip(offset)..clip(end)].to_vec());
        }
        self.files?.clipped(self.url, &(offset..end), self.cancel)
    }

    /// Au plus `len` octets à `offset` (moins à la fin du fichier) : tirés du fichier entier s'il
    /// est connu, sinon par une requête ; un corps entier reçu est gardé pour toute la lecture,
    /// et dans `files`. `truncated` : erreur d'une plage hors du fichier.
    fn load(&mut self, offset: u64, len: u64, truncated: SidxError) -> Result<Vec<u8>, SidxError> {
        self.check()?;
        if let Some(b) = self.known(offset, len) {
            return Ok(b);
        }
        // Une lecture du cache interrompue par l'annulation ne devient pas une requête.
        self.check()?;
        let end = offset.saturating_add(len);
        // `files` garde un corps entier.
        let body = match self.files {
            Some(files) => files.request(self.url, &(offset..end), self.resolver, self.cancel),
            None => self.resolver.read_range(&self.loc, offset..end),
        }
        .map_err(|e| io_error(&e, truncated))?;
        self.check()?;
        match body {
            RangeBody::Range(b) => Ok(b),
            RangeBody::Whole(b) => {
                self.whole = Some(b);
                Ok(self.known(offset, len).unwrap_or_default())
            }
        }
    }

    /// [`Self::load`] pour un `sidx` hors des octets déjà lus, gardé dans `extra` ; une requête
    /// est comptée ([`MAX_SIDX_FETCHES`]), jamais le fichier entier déjà lu.
    fn fetch(&mut self, offset: u64, len: u64) -> Result<(), SidxError> {
        self.check()?;
        let b = if let Some(b) = self.known(offset, len) {
            b
        } else {
            if self.fetches >= MAX_SIDX_FETCHES {
                return Err(SidxError::TooLarge {
                    limit: "MAX_SIDX_FETCHES",
                });
            }
            self.fetches += 1;
            self.load(offset, len, SidxError::Malformed)?
        };
        self.extra = Some((offset, b));
        Ok(())
    }

    /// Octets `offset..offset + len` s'ils sont déjà lus.
    fn cached(&self, offset: u64, len: u64) -> Option<&[u8]> {
        let end = offset.checked_add(len)?;
        let slice = |at: u64, b: &'_ [u8]| {
            let i = usize::try_from(offset.checked_sub(at)?).ok()?;
            let j = usize::try_from(end.checked_sub(at)?).ok()?;
            (j <= b.len()).then_some(i..j)
        };
        [
            self.whole.as_deref().map(|b| (0, b)),
            Some((self.main.0, self.main.1.as_slice())),
            self.extra.as_ref().map(|(at, b)| (*at, b.as_slice())),
        ]
        .into_iter()
        .flatten()
        .find_map(|(at, b)| b.get(slice(at, b)?))
    }

    /// `sidx` fils qui commence la référence `offset..limit` et y tient entier.
    fn child(&mut self, offset: u64, limit: u64) -> Result<Sidx, SidxError> {
        let room = limit - offset;
        let head_len = room.min(16);
        if self.cached(offset, head_len).is_none() {
            // Un morceau qui contient en principe le fils entier (et peut-être les suivants).
            self.fetch(offset, CHILD_CHUNK)?;
        }
        let head = self
            .cached(offset, head_len)
            .ok_or(SidxError::Malformed)?
            .to_vec();
        let (kind, size, hlen) = header(&head).ok_or(SidxError::Malformed)?;
        if kind != *b"sidx" || size < hlen || size > room {
            return Err(SidxError::Malformed);
        }
        self.take(size)?;
        if self.cached(offset, size).is_none() {
            self.fetch(offset, size)?;
        }
        self.cached(offset, size)
            .and_then(|b| ma_bmff::read_sidx(b, offset))
            .ok_or(SidxError::Malformed)
    }

    /// Feuilles de `s` (au niveau `depth`, à partir de l'instant `t`), ajoutées à `out`. Les
    /// références d'un fils partent de sa propre fin (`first_offset`) : ses feuilles peuvent
    /// suivre d'autres `sidx` (index rangés en tête), seule sa boîte doit tenir dans la
    /// référence qui le désigne.
    fn walk(
        &mut self,
        s: &Sidx,
        depth: u32,
        mut t: u64,
        out: &mut Vec<SidxSegment>,
    ) -> Result<(), SidxError> {
        let mut off = s
            .end
            .checked_add(s.first_offset)
            .ok_or(SidxError::Malformed)?;
        for r in &s.refs {
            self.check()?;
            if r.size == 0 {
                return Err(SidxError::Malformed);
            }
            let end = off
                .checked_add(u64::from(r.size))
                .ok_or(SidxError::Malformed)?;
            if r.is_sidx {
                if depth >= MAX_SIDX_DEPTH {
                    return Err(SidxError::TooDeep);
                }
                let child = self.child(off, end)?;
                if child.timescale != s.timescale {
                    return Err(SidxError::TimescaleMismatch);
                }
                if child.refs.is_empty() {
                    self.empty_children += 1;
                }
                self.walk(&child, depth + 1, t, out)?;
            } else {
                if out.len() >= MAX_SEGMENTS as usize {
                    return Err(SidxError::TooManySegments);
                }
                out.push(SidxSegment {
                    range: ByteRange {
                        start: off,
                        end_incl: end - 1,
                    },
                    start: t,
                    duration: r.duration,
                    starts_with_sap: r.starts_with_sap,
                    sap_type: r.sap_type,
                });
            }
            t = t
                .checked_add(u64::from(r.duration))
                .ok_or(SidxError::Malformed)?;
            off = end;
        }
        Ok(())
    }
}

// Tailles de test bornées par construction.
#[cfg(test)]
#[allow(clippy::cast_possible_truncation)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use ma_dash::{Pos, UrlRange};
    use ma_io::Source;

    use super::*;

    /// Fichier en mémoire ; compte les requêtes.
    #[derive(Default)]
    struct Mem {
        data: Vec<u8>,
        calls: AtomicUsize,
    }

    impl Resolver for Mem {
        fn open(&self, _: &Location) -> Result<Source, IoError> {
            Err(IoError::InvalidData("mem"))
        }

        fn read_head(&self, _: &Location, range: std::ops::Range<u64>) -> Result<Vec<u8>, IoError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let len = self.data.len();
            let s = (range.start as usize).min(len);
            let e = (range.end as usize).min(len);
            Ok(self.data[s..e].to_vec())
        }
    }

    /// Référence : (vers un `sidx`, taille, durée).
    type Ref = (bool, u32, u32);

    /// `sidx` version 1 ; `pad` octets ajoutés après les références (boîte plus grande).
    fn sidx(timescale: u32, first_offset: u64, refs: &[Ref], count: u16, pad: usize) -> Vec<u8> {
        let mut body = vec![1, 0, 0, 0];
        body.extend(1u32.to_be_bytes());
        body.extend(timescale.to_be_bytes());
        body.extend(0u64.to_be_bytes());
        body.extend(first_offset.to_be_bytes());
        body.extend([0, 0]);
        body.extend(count.to_be_bytes());
        for &(is_sidx, size, duration) in refs {
            body.extend((u32::from(is_sidx) << 31 | size).to_be_bytes());
            body.extend(duration.to_be_bytes());
            body.extend(0x9000_0000u32.to_be_bytes());
        }
        body.resize(body.len() + pad, 0);
        let mut b = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        b.extend(b"sidx");
        b.extend(body);
        b
    }

    fn full(timescale: u32, refs: &[Ref]) -> Vec<u8> {
        sidx(timescale, 0, refs, refs.len() as u16, 0)
    }

    fn decl(range: Option<(u64, u64)>) -> SegmentBaseDecl {
        SegmentBaseDecl {
            pos: Pos::default(),
            timescale: None,
            presentation_time_offset: None,
            index_range: range.map(|(start, end_incl)| ByteRange { start, end_incl }),
            index_range_exact: false,
            initialization: None,
        }
    }

    /// Index de `data` dont le `sidx` de tête fait `top` octets au début ; requêtes comptées.
    fn read(data: Vec<u8>, top: usize) -> (Result<SidxIndex, SidxError>, usize) {
        let mem = Arc::new(Mem {
            data,
            calls: AtomicUsize::new(0),
        });
        let r: Arc<dyn Resolver> = mem.clone();
        let url = Url::parse("http://h/f.mp4").unwrap();
        let d = decl(Some((0, top as u64 - 1)));
        let out = read_sidx_index(&url, &d, &r, None, &AtomicBool::new(false));
        (out, mem.calls.load(Ordering::SeqCst))
    }

    /// Borne de la session : l'index de trop n'est pas gardé, et son état le dit ; un index
    /// partagé n'est compté qu'une fois.
    #[test]
    fn session_indexes_are_bounded() {
        let index = |n: usize| {
            Arc::new(SidxIndex {
                init: None,
                timescale: 1,
                earliest_pt: 0,
                segments: vec![
                    SidxSegment {
                        range: ByteRange {
                            start: 0,
                            end_incl: 1
                        },
                        start: 0,
                        duration: 1,
                        starts_with_sap: true,
                        sap_type: 1,
                    };
                    n
                ],
                empty_children: 0,
            })
        };
        let key = |n: u64| {
            IndexKey::new(
                &Url::parse("http://h/f.mp4").unwrap(),
                &decl(Some((n, n + 1))),
            )
        };
        let r = |rep| RepRef {
            period: 0,
            set: 0,
            rep,
        };
        let i = index(100);
        let all = DashIndexes::with_limit(cost(&i, 14) + 10);
        assert_eq!(all.state(r(0)), IndexState::ToRead);
        assert!(all.share(r(0), key(0), &i));
        assert!(all.share(r(1), key(0), &i));
        assert!(!all.share(r(2), key(1), &index(1)));
        assert_eq!(all.state(r(2)), IndexState::NotKept);
        assert!(all.get(r(2)).is_none() && all.find(r(2), &key(1)).is_none());
        assert!(all.find(r(3), &key(0)).is_some());
        all.fail(r(3), SidxError::Empty);
        assert!(matches!(all.state(r(3)), IndexState::Read(_)));
        all.fail(r(4), SidxError::Empty);
        assert_eq!(all.state(r(4)), IndexState::Failed(SidxError::Empty));
    }

    #[test]
    fn index_range_bounds_checked_before_reading() {
        let r: Arc<dyn Resolver> = Arc::new(Mem::default());
        let url = Url::parse("http://h/f.mp4").unwrap();
        let no = AtomicBool::new(false);
        // Plage au-delà de `MAX_SIDX_BYTES`, et dont la longueur déborde : aucune requête.
        let big = decl(Some((0, MAX_SIDX_BYTES)));
        assert_eq!(
            read_sidx_index(&url, &big, &r, None, &no),
            Err(SidxError::TooLarge {
                limit: "MAX_SIDX_BYTES"
            })
        );
        let over = decl(Some((0, u64::MAX)));
        assert_eq!(
            read_sidx_index(&url, &over, &r, None, &no),
            Err(SidxError::IndexRangeInvalid)
        );
        let past = decl(Some((u64::MAX - 1, u64::MAX)));
        assert_eq!(
            read_sidx_index(&url, &past, &r, None, &no),
            Err(SidxError::IndexRangeInvalid)
        );
        // Annulation avant toute requête.
        let mem = Arc::new(Mem::default());
        let r: Arc<dyn Resolver> = mem.clone();
        assert_eq!(
            read_sidx_index(&url, &decl(Some((0, 99))), &r, None, &AtomicBool::new(true)),
            Err(SidxError::Net(NetErrorKind::Cancelled))
        );
        assert_eq!(mem.calls.load(Ordering::SeqCst), 0);
        // Plage hors du fichier.
        assert_eq!(read(vec![0; 10], 20).0, Err(SidxError::IndexRangeInvalid));
    }

    #[test]
    fn hostile_references_are_malformed() {
        let malformed = |data: Vec<u8>, top: usize| {
            assert_eq!(read(data, top).0, Err(SidxError::Malformed));
        };
        // `reference_count` qui ne tient pas dans la boîte.
        let b = sidx(90, 0, &[(false, 10, 1)], 2, 0);
        malformed(b.clone(), b.len());
        // `first_offset` qui fait déborder l'ancre, puis `offset + referenced_size`.
        let b = sidx(90, u64::MAX - 10, &[(false, 10, 1)], 1, 0);
        malformed(b.clone(), b.len());
        let b = sidx(90, u64::MAX - 200, &[(false, 0x7FFF_FFFF, 1)], 1, 0);
        malformed(b.clone(), b.len());
        // Référence vide ; `timescale` nul ; somme des durées qui déborde.
        let b = full(90, &[(false, 0, 1)]);
        malformed(b.clone(), b.len());
        let b = full(0, &[(false, 10, 1)]);
        malformed(b.clone(), b.len());
        let mut b = full(90, &[(false, 10, 1), (false, 10, 1)]);
        b[20..28].copy_from_slice(&(u64::MAX - 1).to_be_bytes());
        malformed(b.clone(), b.len());
        // Référence vers un `sidx` qui ne tombe pas sur un `sidx`.
        let mut b = full(90, &[(true, 100, 1)]);
        let top = b.len();
        b.extend(vec![0; 100]);
        malformed(b, top);
        // Fils plus grand que sa référence.
        let child = full(90, &[(false, 10, 1)]);
        let with_child = |size: usize, child: &[u8]| {
            let mut b = full(90, &[(true, size as u32, 1)]);
            let top = b.len();
            b.extend(child);
            b.extend([0; 64]);
            (b, top)
        };
        let (b, top) = with_child(child.len() - 1, &child);
        malformed(b, top);
        // Fils d'un autre `timescale` : raison propre.
        let (b, top) = with_child(child.len() + 10, &full(45, &[(false, 10, 1)]));
        let e = read(b, top).0.unwrap_err();
        assert_eq!(e, SidxError::TimescaleMismatch);
        assert!(e.finding(&decl(None)).is_some());
    }

    #[test]
    fn depth_is_bounded() {
        // Chaîne de `sidx` : chacun référence le suivant, qui le suit.
        let chain = |levels: usize| {
            let mut tail = full(90, &[(false, 10, 1)]);
            tail.extend([0; 10]);
            for _ in 1..levels {
                let mut b = full(90, &[(true, tail.len() as u32, 1)]);
                b.extend(tail);
                tail = b;
            }
            let top = full(90, &[(true, 1, 1)]).len();
            (tail, top)
        };
        let (b, top) = chain(MAX_SIDX_DEPTH as usize);
        let idx = read(b, top).0.unwrap();
        assert_eq!(idx.segments.len(), 1);
        let (b, top) = chain(MAX_SIDX_DEPTH as usize + 1);
        assert_eq!(read(b, top).0, Err(SidxError::TooDeep));
    }

    #[test]
    fn segment_count_is_bounded() {
        // 4 fils de 65 535 feuilles d'un octet : plus de `MAX_SEGMENTS`.
        let leaves: Vec<Ref> = vec![(false, 1, 1); 65_535];
        let mut child = full(90, &leaves);
        child.extend(vec![0; 65_535]);
        let top = full(90, &[(true, child.len() as u32, 1); 4]);
        let n = top.len();
        let mut b = top;
        for _ in 0..4 {
            b.extend(&child);
        }
        assert_eq!(read(b, n).0, Err(SidxError::TooManySegments));
    }

    #[test]
    fn bytes_and_fetches_are_bounded() {
        // Fils d'un Mio chacun (octets de bourrage dans la boîte) : budget d'octets dépassé.
        let child = sidx(90, 0, &[(false, 10, 1)], 1, 1 << 20);
        let mut unit = child.clone();
        unit.extend([0; 10]);
        let top = full(90, &[(true, unit.len() as u32, 1); 5]);
        let n = top.len();
        let mut b = top;
        for _ in 0..5 {
            b.extend(&unit);
        }
        assert_eq!(
            read(b, n).0,
            Err(SidxError::TooLarge {
                limit: "MAX_SIDX_BYTES"
            })
        );
        // Fils éloignés (au-delà d'un morceau lu) : une requête chacun, au plus
        // `MAX_SIDX_FETCHES`.
        let gap = CHILD_CHUNK as usize;
        let mut unit = full(90, &[(false, gap as u32, 1)]);
        unit.extend(vec![0; gap]);
        let count = MAX_SIDX_FETCHES as usize;
        let ok = |k: usize| {
            let top = full(90, &vec![(true, unit.len() as u32, 1); k]);
            let n = top.len();
            let mut b = top;
            for _ in 0..k {
                b.extend(&unit);
            }
            read(b, n)
        };
        let (idx, calls) = ok(count);
        assert_eq!(idx.unwrap().segments.len(), count);
        assert_eq!(calls, count + 1);
        let e = ok(count + 1).0.unwrap_err();
        assert_eq!(
            e,
            SidxError::TooLarge {
                limit: "MAX_SIDX_FETCHES"
            }
        );
        let f = e.finding(&decl(None)).unwrap();
        assert!(
            f.params
                .contains(&("limit", Param::Text("MAX_SIDX_FETCHES".to_owned())))
        );
    }

    /// Index rangés en tête (fils à la suite du `sidx` de tête, dans `@indexRange`, données
    /// après eux) : une seule requête, feuilles dans l'ordre des fils.
    #[test]
    fn children_inside_index_range_need_no_request() {
        // c1 saute c2 pour atteindre sa feuille ; c2 saute la feuille de c1.
        let c2 = sidx(90, 10, &[(false, 20, 4)], 1, 0);
        let c1 = sidx(90, c2.len() as u64, &[(false, 10, 3)], 1, 0);
        let top = full(
            90,
            &[(true, c1.len() as u32, 3), (true, c2.len() as u32, 4)],
        );
        let mut b = top.clone();
        b.extend(&c1);
        b.extend(&c2);
        let data = b.len() as u64;
        b.extend(vec![0; 30]);
        let index_end = data as usize;
        let mem = Arc::new(Mem {
            data: b,
            calls: AtomicUsize::new(0),
        });
        let r: Arc<dyn Resolver> = mem.clone();
        let url = Url::parse("http://h/f.mp4").unwrap();
        let d = decl(Some((0, index_end as u64 - 1)));
        let idx = read_sidx_index(&url, &d, &r, None, &AtomicBool::new(false)).unwrap();
        let got: Vec<_> = idx
            .segments
            .iter()
            .map(|s| (s.range.start, s.range.end_incl, s.start, s.duration))
            .collect();
        assert_eq!(got, [(data, data + 9, 0, 3), (data + 10, data + 29, 3, 4)]);
        assert_eq!(mem.calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn search_window_after_init() {
        let mut file = vec![0, 0, 0, 16];
        file.extend(b"free");
        file.extend([0; 8]);
        let s = full(90, &[(false, 10, 1)]);
        file.extend(&s);
        file.extend([0; 10]);
        let mem = Arc::new(Mem {
            data: file,
            calls: AtomicUsize::new(0),
        });
        let r: Arc<dyn Resolver> = mem.clone();
        let url = Url::parse("http://h/f.mp4").unwrap();
        let mut d = decl(None);
        let idx = read_sidx_index(&url, &d, &r, None, &AtomicBool::new(false)).unwrap();
        assert_eq!(idx.segments[0].range.start, 16 + s.len() as u64);
        // Init d'un autre fichier : recherche depuis le début du fichier.
        d.initialization = Some(UrlRange {
            url: Some("init.mp4".to_owned()),
            range: Some(ByteRange {
                start: 0,
                end_incl: 1000,
            }),
            bad_range: false,
        });
        let again = read_sidx_index(&url, &d, &r, None, &AtomicBool::new(false)).unwrap();
        assert_eq!(again.segments, idx.segments);
        // Init du même fichier : recherche après lui (ici au-delà du fichier).
        d.initialization.as_mut().unwrap().url = None;
        assert_eq!(
            read_sidx_index(&url, &d, &r, None, &AtomicBool::new(false)),
            Err(SidxError::NotFound)
        );
    }
}
