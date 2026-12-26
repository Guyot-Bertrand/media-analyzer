//! Lecture d'un MP4 pour l'interface (M8b Tâche 17, UI.MP4.TREE.01, UI.BOX.01) : structure du
//! film relevée par la passe ([`BmffStructure`] : marques, films et pistes, décomptes des
//! échantillons), et arbre des boîtes lu à la demande, un niveau à la fois.
//!
//! # Portées
//!
//! Une boîte est désignée par sa portée ([`BoxScope`]) et son chemin de rangs (rang dans son
//! parent à chaque niveau, à partir de 0). Portées : le fichier (la ressource entière : pour une
//! variante, la ressource virtuelle de ses segments) ; un segment (ligne de la table d'une
//! variante, ou fragment d'un fMP4 local : sa plage) ; un segment d'initialisation d'une variante.
//! Les offsets rendus sont relatifs au début de la portée (F25).
//!
//! # Lectures
//!
//! Lister un niveau ne lit que des en-têtes ([`ma_bmff::top_level`], [`ma_bmff::children`]),
//! au plus [`MAX_LIST`] boîtes, plus quelques octets en tête de quelques boîtes pour leur note
//! (marques, piste, nombre d'échantillons ou d'entrées) : jamais la charge d'un `mdat`. Lectures
//! à la source brute (sans le cache de blocs), annulables à chaque lecture : le premier niveau
//! en-tête par en-tête ; sous une boîte du chemin dont la charge tient en [`GROUP_BYTES`],
//! d'une seule requête qui sert ses descendants (source distante : une requête par niveau
//! ouvert, pas une par en-tête). Le détail d'une boîte passe par le registre et ses décodeurs
//! ([`ma_bmff::decode_fields`]) : la boîte est lue au plus sur `Limits::max_box_bytes`, par
//! blocs bornés à sa fin (lecture groupée d'une source distante) ; un `mdat` n'a pas de décodeur
//! et n'est jamais lu. Les octets d'une boîte se lisent par pages de [`ma_bmff::HEX_PAGE`].
//!
//! # Fautes
//!
//! La LED d'une boîte est la pire gravité des messages `Mp4` placés dans sa plage (elle compte
//! ses descendants), lue dans la base : une requête par boîte listée, sans plafond de positions
//! (index partiel des messages MP4 par position).
//! Le message d'une boîte est le 1er placé à son offset ; certains désignent un champ
//! (`mp4-tfdt-gap` ⇒ `base_media_decode_time`, `mp4-mfhd-not-increasing` ⇒
//! `sequence_number`) qui porte alors la note et la gravité du message. Une lecture coupée (fin de
//! la source, borne) ajoute un champ `cut` d'avertissement ; un compte d'entrées que la taille
//! ne peut contenir, un champ `invalid_count` d'erreur.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, PoisonError, RwLock};

use ma_bmff::{
    BoxHeader, BoxInfo, BoxState, ByteSource, Container, DecodeContext, FieldValue, FourCc,
    Fragment, Limits, Movie, ReadError, SampleTables, Track, box_info, children, children_from,
    container, decode_fields, fourcc_text, hex_page, is_decoded, top_level,
};
use ma_core::{Family, Param, Severity, TrackKind};
use ma_io::{IoError, ReadAt};
use ma_store::ReadLane;

use super::bytes::BmffBytes;
use super::media::BmffMedia;
use super::tracks::classify;
use super::{BmffSample, FragmentRow};

/// Boîtes listées au plus par niveau.
pub const MAX_LIST: u32 = 2_000;
/// Charge d'une boîte parente lue d'une requête au plus (lecture groupée de `boxes`).
pub const GROUP_BYTES: u64 = 1 << 20;
/// Films (segments d'initialisation) retenus au plus dans la structure.
pub const MAX_MOVIES: usize = 4_096;
/// Plages des LED demandées à la base par requête groupée (annulation vue entre deux lots).
const MARK_BATCH: usize = 64;
/// Octets lus au plus pour la note d'une boîte (marques d'un `ftyp`).
const NOTE_BYTES: u64 = 8 + 4 * 32;

// ------------------------------------------------------------------ structure

/// Piste d'un film, telle que déclarée dans son `moov`.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackInfo {
    pub track_id: u32,
    pub handler: FourCc,
    /// Format de la 1re entrée d'échantillon (format d'origine d'une entrée chiffrée).
    pub codec: Option<FourCc>,
    pub language: Option<String>,
    pub timescale: u32,
    pub media_duration: u64,
    pub encrypted: bool,
    pub kind: TrackKind,
    /// Taille des IV par défaut (`tenc`) de la 1re entrée chiffrée.
    pub iv_size: Option<u8>,
    /// Entrées de la liste d'édition (`edts/elst`) ; 0 sans liste.
    pub edits: u32,
}

/// Disposition des boîtes de premier niveau lues avec le film (arbre jusqu'au `moov`, ou tout
/// le fichier non fragmenté) : `moov` et `mdat`, sans lecture du contenu d'un `mdat`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FileLayout {
    /// Offset et taille du 1er `moov`.
    pub moov: Option<(u64, u64)>,
    /// Un `mdat` précède le `moov` (fichier sans `+faststart` : `moov` en fin).
    pub moov_after_mdat: bool,
    /// `mdat` de premier niveau lus et leur taille totale.
    pub mdat_count: u32,
    pub mdat_bytes: u64,
}

impl FileLayout {
    /// Disposition des boîtes de premier niveau de `tree`.
    #[must_use]
    pub fn of(tree: &ma_bmff::BoxTree) -> Self {
        let mut out = Self::default();
        let mut first_mdat: Option<u64> = None;
        for &r in &tree.roots {
            let Some(n) = tree.nodes.get(r as usize) else {
                continue;
            };
            let h = &n.header;
            match &h.kind {
                b"moov" if out.moov.is_none() => out.moov = Some((h.offset, h.size)),
                b"mdat" => {
                    out.mdat_count = out.mdat_count.saturating_add(1);
                    out.mdat_bytes = out.mdat_bytes.saturating_add(h.size);
                    first_mdat.get_or_insert(h.offset);
                }
                _ => {}
            }
        }
        out.moov_after_mdat = matches!((out.moov, first_mdat), (Some((m, _)), Some(d)) if d < m);
        out
    }
}

/// Film (`moov`) : celui du fichier, ou celui d'un segment d'initialisation d'une variante.
#[derive(Debug, Clone, PartialEq)]
pub struct MovieInfo {
    /// Offset du `moov` dans la ressource.
    pub moov_offset: u64,
    pub timescale: u32,
    pub duration: u64,
    pub tracks: Vec<TrackInfo>,
}

/// Décomptes d'une piste : tables du `moov` et fragments lus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrackStats {
    pub track_id: u32,
    pub samples: u64,
    pub bytes: u64,
    /// Somme des durées des échantillons, en timescale de la piste.
    pub ticks: u64,
}

/// Échantillons des `traf` d'une piste ni déclarée ni retenue (`track_ID` hors du film, ou
/// au-delà de `Limits::max_tracks` pistes comptées) : comptés ensemble, sans piste.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UntrackedStats {
    pub trafs: u64,
    pub samples: u64,
    pub bytes: u64,
}

/// Structure d'un MP4 relevée par la passe d'indexation (voir le module).
///
/// Les décomptes ne suivent que des pistes déclarées (`moov` d'un film, ou pistes d'un fragment
/// seul), au plus `Limits::max_tracks` : un fMP4 qui cite un `track_ID` neuf à chaque fragment
/// ne fait pas grandir la structure ; ses échantillons vont à [`BmffStructure::untracked`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BmffStructure {
    /// Marques du `ftyp` du 1er film, sinon du 1er `styp`.
    pub brands: Option<ma_bmff::Brands>,
    /// Films (partagés : une écriture des décomptes ne les recopie pas).
    pub movies: Arc<Vec<MovieInfo>>,
    /// Décomptes par `track_ID`.
    pub stats: BTreeMap<u32, TrackStats>,
    /// Pistes déclarées par les films.
    declared: BTreeSet<u32>,
    pub untracked: UntrackedStats,
    /// Un `sidx` a été vu.
    pub sidx: bool,
    /// Fragment seul : pistes de ses `tfhd`.
    pub lone_tracks: Vec<u32>,
    /// Boîtes de premier niveau lues avec le film du fichier ; `None` sans film lu du fichier.
    pub layout: Option<FileLayout>,
}

impl BmffStructure {
    /// Film dont le `moov` est dans `range`.
    #[must_use]
    pub fn movie_in(&self, range: &Range<u64>) -> Option<&MovieInfo> {
        self.movies.iter().find(|m| range.contains(&m.moov_offset))
    }

    /// Décomptes de la piste `track_id`.
    #[must_use]
    pub fn stats_of(&self, track_id: u32) -> Option<&TrackStats> {
        self.stats.get(&track_id)
    }

    /// Piste `track_id` du 1er film qui la déclare.
    #[must_use]
    pub fn track(&self, track_id: u32) -> Option<&TrackInfo> {
        self.movies
            .iter()
            .flat_map(|m| &m.tracks)
            .find(|t| t.track_id == track_id)
    }

    /// Décomptes de `track_id` s'il est suivi : déjà compté, ou déclaré (fragment seul : toute
    /// piste) sous `max_tracks` pistes comptées.
    fn stats_mut(&mut self, track_id: u32, max_tracks: u32) -> Option<&mut TrackStats> {
        let known = self.stats.contains_key(&track_id);
        let admitted = (self.declared.contains(&track_id) || self.movies.is_empty())
            && self.stats.len() < max_tracks as usize;
        (known || admitted).then(|| {
            self.stats.entry(track_id).or_insert(TrackStats {
                track_id,
                samples: 0,
                bytes: 0,
                ticks: 0,
            })
        })
    }
}

fn track_info(t: &Track) -> TrackInfo {
    let entry = t.entries.first();
    let codec = entry.map(|e| match &e.protection {
        Some(_) if e.original != [0; 4] => e.original,
        _ => e.format,
    });
    let protected = t.entries.iter().find_map(|e| e.protection.as_ref());
    TrackInfo {
        track_id: t.track_id,
        handler: t.handler,
        codec,
        language: t.language.clone(),
        timescale: t.timescale,
        media_duration: t.media_duration,
        encrypted: protected.is_some(),
        kind: classify(t).0,
        iv_size: protected.map(|p| p.per_sample_iv),
        edits: u32::try_from(t.edits.len()).unwrap_or(u32::MAX),
    }
}

/// Structure partagée entre la passe (écriture) et le média (lecture), et son numéro de
/// génération (changé à chaque écriture).
#[derive(Debug, Default)]
pub(crate) struct StructureCell {
    value: RwLock<Arc<BmffStructure>>,
    generation: AtomicU32,
}

impl StructureCell {
    fn update(&self, f: impl FnOnce(&mut BmffStructure)) {
        let mut g = self.value.write().unwrap_or_else(PoisonError::into_inner);
        f(Arc::make_mut(&mut g));
        self.generation.fetch_add(1, Ordering::Release);
    }

    pub(crate) fn get(&self) -> (Arc<BmffStructure>, u32) {
        let g = self.value.read().unwrap_or_else(PoisonError::into_inner);
        (Arc::clone(&g), self.generation.load(Ordering::Acquire))
    }

    /// Disposition des boîtes de premier niveau du fichier (lue avec son film).
    pub(crate) fn set_layout(&self, layout: FileLayout) {
        self.update(|s| s.layout = Some(layout));
    }

    /// Film lu (`moov` à `moov_offset`) ; un film déjà relevé à cet offset n'est pas repris.
    pub(crate) fn add_movie(&self, moov_offset: u64, movie: &Movie) {
        self.update(|s| {
            if s.brands.is_none() {
                s.brands.clone_from(&movie.ftyp);
            }
            if s.movies.len() >= MAX_MOVIES || s.movies.iter().any(|m| m.moov_offset == moov_offset)
            {
                return;
            }
            s.declared.extend(movie.tracks.iter().map(|t| t.track_id));
            Arc::make_mut(&mut s.movies).push(MovieInfo {
                moov_offset,
                timescale: movie.timescale,
                duration: movie.duration,
                tracks: movie.tracks.iter().map(track_info).collect(),
            });
        });
    }

    /// Tables du `moov` de la piste `track_id` (au plus `max_tracks` pistes comptées).
    pub(crate) fn add_tables(&self, track_id: u32, tables: &SampleTables, max_tracks: u32) {
        let (samples, bytes, ticks) = (tables.bound(), tables.total_bytes(), tables.end_dts());
        self.update(|s| {
            if let Some(st) = s.stats_mut(track_id, max_tracks) {
                st.samples = st.samples.saturating_add(samples);
                st.bytes = st.bytes.saturating_add(bytes);
                st.ticks = st.ticks.saturating_add(ticks);
            }
        });
    }

    /// Fragment lu : échantillons de ses `traf` (cumulés par piste avant la prise du verrou),
    /// `sidx` et `styp`. Pistes suivies : voir [`BmffStructure`].
    pub(crate) fn add_fragment(&self, frag: &Fragment, max_tracks: u32) {
        let mut per_track: BTreeMap<u32, [u64; 4]> = BTreeMap::new();
        for traf in &frag.trafs {
            let e = per_track.entry(traf.track_id).or_default();
            e[0] += 1;
            e[1] = e[1].saturating_add(traf.samples.len() as u64);
            for x in &traf.samples {
                e[2] = e[2].saturating_add(u64::from(x.size));
                e[3] = e[3].saturating_add(u64::from(x.duration));
            }
        }
        self.update(|s| {
            if s.brands.is_none() {
                s.brands.clone_from(&frag.styp);
            }
            s.sidx |= !frag.sidx.is_empty();
            for (track_id, [trafs, samples, bytes, ticks]) in per_track {
                if let Some(st) = s.stats_mut(track_id, max_tracks) {
                    st.samples = st.samples.saturating_add(samples);
                    st.bytes = st.bytes.saturating_add(bytes);
                    st.ticks = st.ticks.saturating_add(ticks);
                } else {
                    let u = &mut s.untracked;
                    u.trafs = u.trafs.saturating_add(trafs);
                    u.samples = u.samples.saturating_add(samples);
                    u.bytes = u.bytes.saturating_add(bytes);
                }
            }
        });
    }

    /// Fragment seul : pistes de ses `tfhd`.
    pub(crate) fn set_lone_tracks(&self, tracks: &[u32]) {
        self.update(|s| s.lone_tracks = tracks.to_vec());
    }
}

// ------------------------------------------------------------------ boîtes

/// Portée d'un chemin de boîtes (voir le module).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoxScope {
    File,
    Segment(u32),
    Init(u32),
}

/// Échec d'une lecture de boîtes.
#[derive(Debug)]
pub enum BoxError {
    /// Segment ou segment d'initialisation inconnu.
    NoScope,
    /// Aucune boîte à ce chemin.
    NoBox,
    /// Page d'octets plus longue que [`ma_bmff::HEX_PAGE`].
    TooLong,
    Cancelled,
    Io(IoError),
}

/// Page d'une table d'entrées : total annoncé, colonnes, lignes de la page.
pub type BoxEntries = (u64, Vec<&'static str>, Vec<Vec<Param>>);

/// Note d'une boîte ou d'un champ : clé Fluent et paramètres.
pub type BoxNote = (&'static str, Vec<(&'static str, Param)>);

/// Boîte d'un niveau.
#[derive(Debug, Clone, PartialEq)]
pub struct BoxEntry {
    /// Chemin de rangs depuis la portée.
    pub path: Vec<u32>,
    /// En-tête, offset relatif à la portée.
    pub header: BoxHeader,
    pub state: BoxState,
    pub has_children: bool,
    pub known: BoxKnown,
    pub encrypted: bool,
    pub note: Option<BoxNote>,
    /// Pire gravité des messages placés dans la boîte (descendants compris).
    pub fault: Option<Severity>,
}

/// Champ décodé d'une boîte.
#[derive(Debug, Clone, PartialEq)]
pub struct BoxField {
    pub name: &'static str,
    pub value: Param,
    pub note: Option<BoxNote>,
    pub fault: Option<Severity>,
}

/// Ce que le registre sait d'une boîte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoxKnown {
    /// Décodée champ par champ.
    Decoded,
    /// Au registre (nom, norme), sans décodeur.
    Recognized,
    Unknown,
}

/// Détail d'une boîte (voir le module).
#[derive(Debug, Clone, PartialEq)]
pub struct BoxDetailData {
    pub header: BoxHeader,
    pub info: Option<&'static BoxInfo>,
    pub known: BoxKnown,
    pub state: BoxState,
    pub version: Option<u8>,
    pub flags: Option<u32>,
    pub fields: Vec<BoxField>,
    /// Table d'entrées : total annoncé, colonnes, lignes de la page.
    pub entries: Option<BoxEntries>,
    /// Message placé à l'offset de la boîte (`seq`).
    pub message: Option<u64>,
}

/// Octets d'une boîte.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoxBytesData {
    pub bytes: Vec<u8>,
    /// Taille de la boîte, en-tête compris.
    pub total: u64,
}

/// Portée vue comme une source : offsets relatifs à `base`.
pub(super) struct Window<'a> {
    pub(super) inner: &'a dyn ByteSource,
    pub(super) base: u64,
    pub(super) len: u64,
}

impl ByteSource for Window<'_> {
    fn len(&self) -> u64 {
        self.len
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<(), ReadError> {
        let end = offset.checked_add(buf.len() as u64).ok_or(ReadError::Eof)?;
        if end > self.len {
            return Err(ReadError::Eof);
        }
        self.inner.read_at(self.base + offset, buf)
    }
}

/// Boîte trouvée au bout d'un chemin.
pub(super) struct Found {
    pub(super) header: BoxHeader,
    pub(super) state: BoxState,
    /// Types depuis le premier niveau, boîte comprise.
    pub(super) kinds: Vec<FourCc>,
}

impl Found {
    pub(super) fn parent(&self) -> Option<FourCc> {
        self.kinds.len().checked_sub(2).map(|i| self.kinds[i])
    }
}

/// Liste d'un niveau : premier niveau (`parent` absent) ou filles de `parent`, `max` au plus.
pub(super) fn level(
    src: &dyn ByteSource,
    parent: Option<&Found>,
    max: u32,
    limits: &Limits,
) -> Result<Vec<(BoxHeader, BoxState)>, ReadError> {
    match parent {
        None => top_level(src, 0..src.len(), max, limits),
        Some(f) => {
            let l = Limits {
                max_boxes: max,
                ..limits.clone()
            };
            children(src, &f.header, &f.state, &f.kinds, &l)
        }
    }
}

/// En-têtes de 1er niveau lus par lot pour atteindre un rang.
const SKIP_BATCH: u32 = 1024;

/// `max` boîtes de 1er niveau de `src` à partir du rang `from`, en partant de la boîte de rang
/// `start.1` à l'offset `start.0` (`(0, 0)` : le début) ; vide au-delà de la dernière.
fn top_page(
    src: &dyn ByteSource,
    start: (u64, u32),
    from: u32,
    max: u32,
    limits: &Limits,
    cancel: &AtomicBool,
) -> Result<Vec<(BoxHeader, BoxState)>, ReadError> {
    let len = src.len();
    let (mut pos, mut rank) = start;
    while rank < from {
        if cancel.load(Ordering::Relaxed) {
            return Err(ReadError::Cancelled);
        }
        let batch = top_level(src, pos..len, (from - rank).min(SKIP_BATCH), limits)?;
        if batch.is_empty() {
            return Ok(Vec::new());
        }
        for (h, st) in batch {
            let next = h.end().min(len);
            if next <= pos || matches!(st, BoxState::Invalid { .. }) {
                return Ok(Vec::new());
            }
            pos = next;
            rank += 1;
        }
        if rank >= limits.max_boxes {
            return Ok(Vec::new());
        }
    }
    top_level(src, pos..len, max, limits)
}

/// Boîte au chemin `path` ; `None` si un rang manque.
pub(super) fn resolve(
    src: &dyn ByteSource,
    path: &[u32],
    limits: &Limits,
    cancel: &AtomicBool,
) -> Result<Option<Found>, ReadError> {
    if path.len() > usize::from(limits.max_depth) {
        return Ok(None);
    }
    let mut cur: Option<Found> = None;
    for &i in path {
        if cancel.load(Ordering::Relaxed) {
            return Err(ReadError::Cancelled);
        }
        let Some(want) = i.checked_add(1).filter(|&w| w <= limits.max_boxes) else {
            return Ok(None);
        };
        let list = level(src, cur.as_ref(), want, limits)?;
        let Some((header, state)) = list.into_iter().nth(i as usize) else {
            return Ok(None);
        };
        let mut kinds = cur.map(|c| c.kinds).unwrap_or_default();
        kinds.push(header.kind);
        cur = Some(Found {
            header,
            state,
            kinds,
        });
    }
    Ok(cur)
}

/// [`resolve`] par lectures groupées : la charge de chaque boîte du chemin qui a des filles et
/// tient en [`GROUP_BYTES`] est lue d'une requête et gardée (`bytes`), et sert la suite du
/// chemin, la liste de ses filles et leurs notes. Le premier niveau reste lu en-tête par
/// en-tête : la charge d'un `mdat` n'est jamais lue.
fn resolve_grouped(
    bytes: &mut BmffBytes<'_>,
    scope: &Range<u64>,
    path: &[u32],
    limits: &Limits,
    cancel: &AtomicBool,
) -> Result<Option<Found>, ReadError> {
    if path.len() > usize::from(limits.max_depth) {
        return Ok(None);
    }
    let len = scope.end - scope.start;
    let mut cur: Option<Found> = None;
    for &i in path {
        if cancel.load(Ordering::Relaxed) {
            return Err(ReadError::Cancelled);
        }
        let Some(want) = i.checked_add(1).filter(|&w| w <= limits.max_boxes) else {
            return Ok(None);
        };
        let list = {
            let win = Window {
                inner: &*bytes,
                base: scope.start,
                len,
            };
            level(&win, cur.as_ref(), want, limits)?
        };
        let Some((header, state)) = list.into_iter().nth(i as usize) else {
            return Ok(None);
        };
        let owner = cur.as_ref().map(|c| c.header.kind);
        let mut kinds = cur.map(|c| c.kinds).unwrap_or_default();
        kinds.push(header.kind);
        let p = header.payload();
        let end = p.end.min(len);
        if has_children(&header, &state, kinds.len(), owner, limits)
            && end > p.start
            && end - p.start <= GROUP_BYTES
        {
            bytes.fetch(scope.start + p.start, end - p.start)?;
        }
        cur = Some(Found {
            header,
            state,
            kinds,
        });
    }
    Ok(cur)
}

/// `n` octets à `at`, s'ils sont dans la boîte et la source ; `None` sinon.
fn small(
    src: &dyn ByteSource,
    h: &BoxHeader,
    at: u64,
    n: u64,
) -> Result<Option<Vec<u8>>, ReadError> {
    let end = at.saturating_add(n);
    if end > h.end() || end > src.len() || n == 0 {
        return Ok(None);
    }
    let mut b = vec![0u8; usize::try_from(n).map_err(|_| ReadError::Eof)?];
    match src.read_at(at, &mut b) {
        Ok(()) => Ok(Some(b)),
        Err(ReadError::Eof) => Ok(None),
        Err(e) => Err(e),
    }
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..at + 4)
        .map(|x| u32::from_be_bytes([x[0], x[1], x[2], x[3]]))
}

/// `u32` à `off` octets dans la charge.
fn payload_u32(src: &dyn ByteSource, h: &BoxHeader, off: u64) -> Result<Option<u32>, ReadError> {
    Ok(small(src, h, h.payload().start + off, 4)?.and_then(|b| be32(&b, 0)))
}

fn note(key: &'static str, name: &'static str, v: u64) -> BoxNote {
    (key, vec![(name, Param::UInt(v))])
}

/// `track_ID` d'un `tkhd` ou d'un `tfhd` (en-tête `h`).
pub(super) fn track_id_of(src: &dyn ByteSource, h: &BoxHeader) -> Result<Option<u32>, ReadError> {
    match &h.kind {
        b"tfhd" => payload_u32(src, h, 4),
        b"tkhd" => {
            let Some(v) = small(src, h, h.payload().start, 1)? else {
                return Ok(None);
            };
            payload_u32(src, h, if v[0] == 1 { 20 } else { 12 })
        }
        _ => Ok(None),
    }
}

/// Note d'une boîte (voir le module) : quelques octets lus au plus.
fn note_of(src: &dyn ByteSource, h: &BoxHeader) -> Result<Option<BoxNote>, ReadError> {
    let p = h.payload();
    Ok(match &h.kind {
        b"ftyp" | b"styp" => {
            let n = (p.end.min(src.len()).saturating_sub(p.start)).min(NOTE_BYTES) & !3;
            small(src, h, p.start, n)?.map(|b| {
                let brands: Vec<String> = b
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != 1)
                    .map(|(_, c)| fourcc_text(*c))
                    .collect();
                (
                    "box-note-brands",
                    vec![("brands", Param::Text(brands.join(", ")))],
                )
            })
        }
        b"tkhd" | b"tfhd" => track_id_of(src, h)?.map(|id| note("box-note-track", "id", id.into())),
        b"trak" | b"traf" => {
            let Some(b) = small(src, h, p.start, 8)? else {
                return Ok(None);
            };
            let child = BoxHeader {
                kind: [b[4], b[5], b[6], b[7]],
                uuid: None,
                offset: p.start,
                header_len: 8,
                size: be32(&b, 0).map_or(0, u64::from),
                to_end: false,
                large: false,
            };
            if child.end() > h.end() {
                return Ok(None);
            }
            track_id_of(src, &child)?.map(|id| note("box-note-track", "id", id.into()))
        }
        b"trun" => payload_u32(src, h, 4)?.map(|n| note("box-note-samples", "count", n.into())),
        b"stsz" | b"stz2" => {
            payload_u32(src, h, 8)?.map(|n| note("box-note-samples", "count", n.into()))
        }
        b"stts" | b"ctts" | b"stss" | b"stsc" | b"stco" | b"co64" | b"elst" | b"stsd" | b"dref"
        | b"stps" => payload_u32(src, h, 4)?.map(|n| note("box-note-entries", "count", n.into())),
        b"mfhd" => payload_u32(src, h, 4)?.map(|n| note("box-note-sequence", "sequence", n.into())),
        _ => None,
    })
}

/// Types de boîtes du chiffrement commun (entrées chiffrées, informations de protection,
/// informations auxiliaires).
fn is_encryption(kind: FourCc) -> bool {
    matches!(
        &kind,
        b"encv"
            | b"enca"
            | b"encs"
            | b"enct"
            | b"encm"
            | b"sinf"
            | b"schm"
            | b"schi"
            | b"tenc"
            | b"senc"
            | b"pssh"
            | b"saiz"
            | b"saio"
    )
}

pub(super) fn known_of(kind: FourCc, uuid: Option<&[u8; 16]>, parent: Option<FourCc>) -> BoxKnown {
    if is_decoded(kind, uuid, parent) {
        BoxKnown::Decoded
    } else if box_info(kind, uuid).is_some() {
        BoxKnown::Recognized
    } else {
        BoxKnown::Unknown
    }
}

pub(super) fn has_children(
    h: &BoxHeader,
    state: &BoxState,
    depth: usize,
    parent: Option<FourCc>,
    limits: &Limits,
) -> bool {
    container(h.kind, parent) != Container::No
        && !matches!(state, BoxState::Invalid { .. })
        && depth < usize::from(limits.max_depth)
        && h.size > u64::from(h.header_len)
}

fn hex(b: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut s = String::with_capacity(b.len() * 2);
    for x in b {
        let _ = write!(s, "{x:02x}");
    }
    s
}

/// Valeur d'un champ en paramètre.
fn param_of(v: &FieldValue) -> Param {
    match v {
        FieldValue::U64(x) => Param::UInt(*x),
        FieldValue::I64(x) => Param::Int(*x),
        FieldValue::Bool(b) => Param::UInt(u64::from(*b)),
        FieldValue::Text(t) => Param::Text(t.clone()),
        FieldValue::FourCc(k) => Param::Text(fourcc_text(*k)),
        FieldValue::Uuid(u) => {
            let h = hex(u);
            Param::Text(format!(
                "{}-{}-{}-{}-{}",
                &h[..8],
                &h[8..12],
                &h[12..16],
                &h[16..20],
                &h[20..]
            ))
        }
        FieldValue::Bytes { len, head } => {
            let more = if *len > head.len() as u64 { "…" } else { "" };
            Param::Text(format!("{}{more}", hex(head)))
        }
    }
}

pub(super) fn read_err(bytes: &BmffBytes<'_>, e: &ReadError) -> BoxError {
    match e {
        ReadError::Cancelled => BoxError::Cancelled,
        ReadError::Io { .. } => BoxError::Io(
            bytes
                .take_error()
                .unwrap_or(IoError::InvalidData("lecture des boîtes")),
        ),
        ReadError::Eof | ReadError::Invalid => {
            BoxError::Io(IoError::InvalidData("lecture des boîtes"))
        }
    }
}

/// Champ désigné par un message de la boîte, et sa note.
fn field_note(id: &str, params: &[(String, Param)]) -> Option<(&'static str, BoxNote)> {
    let p = |name: &str| {
        params
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())
    };
    match id {
        "mp4-tfdt-gap" => Some((
            "base_media_decode_time",
            (
                "box-field-tfdt-expected",
                vec![("expected", p("expected")?), ("delta", p("delta")?)],
            ),
        )),
        "mp4-mfhd-not-increasing" => Some((
            "sequence_number",
            (
                "box-field-sequence-previous",
                vec![("previous", p("previous")?)],
            ),
        )),
        _ => None,
    }
}

impl BmffMedia {
    /// Structure relevée par la passe et sa génération (voir le module).
    #[must_use]
    pub fn structure(&self) -> (Arc<BmffStructure>, u32) {
        self.index().structure.get()
    }

    /// Échantillon de l'image `decode_idx` de la vidéo `video`, et la timescale de sa piste.
    #[must_use]
    pub fn sample_info(&self, video: u32, decode_idx: u32) -> Option<(BmffSample, u32)> {
        let conf = self.index().conf(video)?;
        let s = self
            .index()
            .sample_on(ReadLane::Nav, video, decode_idx)
            .ok()??;
        Some((s, conf.timescale))
    }

    /// Ligne `n` de la liste des fragments.
    #[must_use]
    pub fn fragment_row(&self, n: u32) -> Option<FragmentRow> {
        self.fragments_list().rows(n, 1).into_iter().next()
    }

    /// Plage de la portée dans la ressource.
    pub(super) fn scope_range(&self, scope: BoxScope) -> Result<Range<u64>, BoxError> {
        let len = self.raw().len();
        let r = match scope {
            BoxScope::File => Some(0..len),
            BoxScope::Segment(n) => match self.segment_table() {
                Some(t) => t.rows(n, 1).first().map(|r| r.virt.clone()),
                None => self.fragment_row(n).map(|r| r.range),
            },
            BoxScope::Init(k) => self
                .segment_table()
                .and_then(|t| t.inits().get(k as usize).map(|i| i.virt.clone())),
        };
        let r = r.ok_or(BoxError::NoScope)?;
        let end = r.end.min(len);
        Ok(r.start.min(end)..end)
    }

    /// Pire gravité et 1er message de chaque plage de `ranges` (ressource), sans plafond de
    /// positions ; `None` par plage si la base ne répond pas. Requêtes par lots de
    /// [`MARK_BATCH`] plages : la voie est rendue et l'annulation vue entre deux lots.
    ///
    /// # Errors
    /// [`BoxError::Cancelled`].
    pub(super) fn marks(
        &self,
        ranges: &[Range<u64>],
        cancel: &AtomicBool,
    ) -> Result<Vec<Option<ma_store::RangeMark>>, BoxError> {
        let mut out = Vec::with_capacity(ranges.len());
        for batch in ranges.chunks(MARK_BATCH) {
            if cancel.load(Ordering::Relaxed) {
                return Err(BoxError::Cancelled);
            }
            match self
                .index()
                .store()
                .range_marks(ReadLane::Nav, batch.to_vec(), Family::Mp4)
            {
                Ok(m) => out.extend(m),
                Err(_) => out.extend(std::iter::repeat_n(None, batch.len())),
            }
        }
        Ok(out)
    }

    /// Boîtes d'un niveau : premier niveau de la portée (`path` vide) ou filles de la boîte au
    /// chemin `path` ; `max` au plus (borné à [`MAX_LIST`]), et vrai s'il y en a d'autres.
    ///
    /// # Errors
    /// [`BoxError`].
    pub fn boxes(
        &self,
        scope: BoxScope,
        path: &[u32],
        max: u32,
        cancel: &AtomicBool,
    ) -> Result<(Vec<BoxEntry>, bool), BoxError> {
        self.boxes_from(scope, path, 0, max, cancel)
    }

    /// Comme [`Self::boxes`], à partir de la boîte de rang `from` du niveau (page suivante du
    /// 1er niveau d'un fMP4 au-delà de [`MAX_LIST`], page d'un groupe, `mfra` final) ; au 1er
    /// niveau de la portée fichier, le parcours part du dernier fragment rangé avant `from`
    /// (en-têtes seulement, annulable). Vide au-delà de la dernière boîte.
    ///
    /// # Errors
    /// [`BoxError`].
    pub fn boxes_from(
        &self,
        scope: BoxScope,
        path: &[u32],
        from: u32,
        max: u32,
        cancel: &AtomicBool,
    ) -> Result<(Vec<BoxEntry>, bool), BoxError> {
        let range = self.scope_range(scope)?;
        let raw = self.raw();
        let mut bytes = BmffBytes::new(raw, cancel);
        let limits = self.limits();
        let parent = if path.is_empty() {
            None
        } else {
            Some(
                resolve_grouped(&mut bytes, &range, path, limits, cancel)
                    .map_err(|e| read_err(&bytes, &e))?
                    .ok_or(BoxError::NoBox)?,
            )
        };
        let win = Window {
            inner: &bytes,
            base: range.start,
            len: range.end - range.start,
        };
        if let Some(p) = &parent
            && !has_children(&p.header, &p.state, p.kinds.len(), p.parent(), limits)
        {
            return Ok((Vec::new(), false));
        }
        let max = max.min(MAX_LIST);
        let mut list = match (&parent, from) {
            (_, 0) => level(&win, parent.as_ref(), max.saturating_add(1), limits),
            (None, _) => {
                let start = if scope == BoxScope::File {
                    self.fragments_list().seek_rank(from).unwrap_or((0, 0))
                } else {
                    (0, 0)
                };
                top_page(&win, start, from, max.saturating_add(1), limits, cancel)
            }
            // Filles sautées sans être gardées (au plus `max_boxes` parcourues).
            (Some(p), _) => children_from(
                &win,
                &p.header,
                &p.state,
                &p.kinds,
                (from, max.saturating_add(1)),
                limits,
                cancel,
            ),
        }
        .map_err(|e| read_err(&bytes, &e))?;
        let truncated = list.len() > max as usize;
        list.truncate(max as usize);
        let owner = parent.as_ref().map(|p| p.header.kind);
        let depth = parent.as_ref().map_or(1, |p| p.kinds.len() + 1);
        let ranges: Vec<Range<u64>> = list
            .iter()
            .map(|(h, _)| range.start + h.offset..range.start + h.end().min(win.len))
            .collect();
        let marks = self.marks(&ranges, cancel)?;
        let mut out = Vec::with_capacity(list.len());
        for (i, ((header, state), mark)) in list.into_iter().zip(marks).enumerate() {
            let note = note_of(&win, &header).map_err(|e| read_err(&bytes, &e))?;
            let fault = mark.map(|m| m.severity);
            let mut p = path.to_vec();
            p.push(u32::try_from(i).map_or(u32::MAX, |i| from.saturating_add(i)));
            out.push(BoxEntry {
                path: p,
                has_children: has_children(&header, &state, depth, owner, limits),
                known: known_of(header.kind, header.uuid.as_ref(), owner),
                encrypted: is_encryption(header.kind),
                note,
                fault,
                header,
                state,
            });
        }
        Ok((out, truncated))
    }

    /// Détail de la boîte au chemin `path` : registre, champs décodés, page `from..from+count`
    /// de sa table d'entrées (voir le module).
    ///
    /// # Errors
    /// [`BoxError`].
    pub fn box_detail(
        &self,
        scope: BoxScope,
        path: &[u32],
        from: u64,
        count: u32,
        cancel: &AtomicBool,
    ) -> Result<BoxDetailData, BoxError> {
        let range = self.scope_range(scope)?;
        let raw = self.raw();
        let limits = self.limits();
        let heads = BmffBytes::new(raw, cancel);
        let win = Window {
            inner: &heads,
            base: range.start,
            len: range.end - range.start,
        };
        let found = resolve(&win, path, limits, cancel)
            .map_err(|e| read_err(&heads, &e))?
            .ok_or(BoxError::NoBox)?;
        let parent = found.parent();
        let h = found.header.clone();
        let info = box_info(h.kind, h.uuid.as_ref());
        // Boîte qui déborde de son parent : décodée jusqu'à la fin lisible.
        let mut clamped = h.clone();
        if let BoxState::Overflow { parent_end } = found.state {
            clamped.size = parent_end
                .saturating_sub(h.offset)
                .max(u64::from(h.header_len));
        }
        let iv_size = if &h.kind == b"senc" || h.uuid.is_some() {
            self.iv_size(&win, &found, limits, cancel)
                .map_err(|e| read_err(&heads, &e))?
        } else {
            None
        };
        let ctx = DecodeContext { parent, iv_size };
        // Lecture groupée bornée à la fin de la boîte (jamais au-delà).
        let body = BmffBytes::new(raw, cancel).read_ahead(4_096);
        body.set_limit(range.start + clamped.end().min(win.len));
        let bwin = Window {
            inner: &body,
            base: range.start,
            len: win.len,
        };
        let page = from..from.saturating_add(u64::from(count));
        let decoded = match decode_fields(&clamped, &bwin, &ctx, page, limits) {
            Ok(d) => Ok(d),
            Err(ReadError::Invalid) => Err(()),
            Err(e) => return Err(read_err(&body, &e)),
        };
        // Message à l'offset de la boîte, et le champ qu'il désigne.
        let at = range.start + h.offset;
        let message = self
            .marks(std::slice::from_ref(&(at..at + 1)), cancel)?
            .into_iter()
            .flatten()
            .next()
            .map(|m| m.seq);
        let stored = message.and_then(|s| self.index().store().message(s).ok().flatten());
        let designated = stored
            .as_ref()
            .and_then(|m| field_note(&m.id, &m.params).map(|f| (f, m.severity)));
        let mut d = BoxDetailData {
            info,
            known: BoxKnown::Unknown,
            state: found.state,
            version: None,
            flags: None,
            fields: Vec::new(),
            entries: None,
            message,
            header: h,
        };
        fill(&mut d, decoded, designated.as_ref());
        Ok(d)
    }

    /// Taille des IV d'un `senc` : `seig` d'un `sgpd` voisin, sinon `tenc` de la piste du
    /// `tfhd` voisin.
    fn iv_size(
        &self,
        src: &dyn ByteSource,
        found: &Found,
        limits: &Limits,
        cancel: &AtomicBool,
    ) -> Result<Option<u8>, ReadError> {
        if found.kinds.len() < 2 {
            return Ok(None);
        }
        // Parent : même chemin de types, retrouvé par la plage.
        let parent_kinds = &found.kinds[..found.kinds.len() - 1];
        let Some(parent) = Self::enclosing(src, found, parent_kinds, limits, cancel)? else {
            return Ok(None);
        };
        let siblings = children(
            src,
            &parent.header,
            &parent.state,
            &parent.kinds,
            &Limits {
                max_boxes: 64,
                ..limits.clone()
            },
        )?;
        let mut track = None;
        for (h, _) in &siblings {
            match &h.kind {
                b"sgpd" => {
                    let ctx = DecodeContext {
                        parent: Some(parent.header.kind),
                        iv_size: None,
                    };
                    let Ok(Some(d)) = decode_fields(h, src, &ctx, 0..1, limits) else {
                        continue;
                    };
                    let seig = d.fields.iter().any(|f| {
                        f.name == "grouping_type" && f.value == FieldValue::FourCc(*b"seig")
                    });
                    let col = d.table.as_ref().and_then(|t| {
                        let c = t.columns.iter().position(|c| *c == "per_sample_iv_size")?;
                        match t.rows.first()?.get(c)? {
                            FieldValue::U64(v) => u8::try_from(*v).ok(),
                            _ => None,
                        }
                    });
                    if seig && let Some(v) = col.filter(|&v| v > 0) {
                        return Ok(Some(v));
                    }
                }
                b"tfhd" => track = track_id_of(src, h)?,
                _ => {}
            }
        }
        let (s, _) = self.structure();
        Ok(track
            .and_then(|id| s.track(id))
            .and_then(|t| t.iv_size)
            .filter(|&v| v > 0))
    }

    /// Parent de `found` (types `kinds`), retrouvé en descendant par les plages.
    fn enclosing(
        src: &dyn ByteSource,
        found: &Found,
        kinds: &[FourCc],
        limits: &Limits,
        cancel: &AtomicBool,
    ) -> Result<Option<Found>, ReadError> {
        let at = found.header.offset;
        let mut cur: Option<Found> = None;
        for _ in kinds {
            if cancel.load(Ordering::Relaxed) {
                return Err(ReadError::Cancelled);
            }
            let list = level(
                src,
                cur.as_ref(),
                limits.max_boxes.min(MAX_LIST * 50),
                limits,
            )?;
            let Some((header, state)) = list
                .into_iter()
                .find(|(h, _)| h.offset <= at && at < h.end())
            else {
                return Ok(None);
            };
            let mut k = cur.map(|c| c.kinds).unwrap_or_default();
            k.push(header.kind);
            cur = Some(Found {
                header,
                state,
                kinds: k,
            });
        }
        Ok(cur)
    }

    /// Octets de la boîte au chemin `path` : `len` au plus (≤ [`ma_bmff::HEX_PAGE`]) à partir de
    /// `from` (depuis son 1er octet, en-tête compris).
    ///
    /// # Errors
    /// [`BoxError`].
    pub fn box_bytes(
        &self,
        scope: BoxScope,
        path: &[u32],
        from: u64,
        len: u32,
        cancel: &AtomicBool,
    ) -> Result<BoxBytesData, BoxError> {
        if len > ma_bmff::HEX_PAGE {
            return Err(BoxError::TooLong);
        }
        let range = self.scope_range(scope)?;
        let raw = self.raw();
        let bytes = BmffBytes::new(raw, cancel);
        let win = Window {
            inner: &bytes,
            base: range.start,
            len: range.end - range.start,
        };
        let found = resolve(&win, path, self.limits(), cancel)
            .map_err(|e| read_err(&bytes, &e))?
            .ok_or(BoxError::NoBox)?;
        let b = hex_page(&found.header, &win, from, len).map_err(|e| read_err(&bytes, &e))?;
        Ok(BoxBytesData {
            bytes: b,
            total: found.header.size,
        })
    }
}

/// Champs décodés (ou leur absence) versés au détail `d` ; `designated` : champ désigné par le
/// message de la boîte, sa note et sa gravité.
fn fill(
    d: &mut BoxDetailData,
    decoded: Result<Option<ma_bmff::Decoded>, ()>,
    designated: Option<&((&'static str, BoxNote), Severity)>,
) {
    match decoded {
        Ok(Some(dec)) => {
            d.known = BoxKnown::Decoded;
            d.version = dec.version;
            d.flags = dec.flags;
            d.fields = dec
                .fields
                .iter()
                .map(|f| {
                    let mut field = BoxField {
                        name: f.name,
                        value: param_of(&f.value),
                        note: None,
                        fault: None,
                    };
                    if let Some(((name, note), sev)) = designated
                        && *name == f.name
                    {
                        field.note = Some(note.clone());
                        field.fault = Some(*sev);
                    }
                    field
                })
                .collect();
            d.entries = dec.table.map(|t| {
                let rows = t
                    .rows
                    .iter()
                    .map(|r| r.iter().map(param_of).collect())
                    .collect();
                (t.total, t.columns, rows)
            });
            if dec.cut {
                d.fields.push(BoxField {
                    name: "cut",
                    value: Param::UInt(1),
                    note: Some(("box-note-cut", Vec::new())),
                    fault: Some(Severity::Warning),
                });
            }
        }
        Ok(None) => {
            d.known = if d.info.is_some() {
                BoxKnown::Recognized
            } else {
                BoxKnown::Unknown
            };
        }
        Err(()) => {
            d.known = BoxKnown::Decoded;
            d.fields.push(BoxField {
                name: "invalid_count",
                value: Param::UInt(1),
                note: Some(("box-note-invalid-count", Vec::new())),
                fault: Some(Severity::Error),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fragment(index: u32, track_id: u32) -> Fragment {
        Fragment {
            index,
            range: 0..1,
            moof_offset: 0,
            sequence: Some(index),
            styp: None,
            sidx: Vec::new(),
            emsg: Vec::new(),
            trafs: vec![ma_bmff::Traf {
                track_id,
                tfdt: None,
                entry: 1,
                samples: vec![ma_bmff::Sample {
                    offset: 0,
                    size: 10,
                    dts: 0,
                    cts_offset: 0,
                    duration: 3,
                    sync: true,
                    entry: 1,
                    chunk: 1,
                }],
                flag_decl: ma_bmff::FlagDecl::default(),
            }],
            mdat: None,
            findings: Vec::new(),
            faults: Vec::new(),
        }
    }

    /// Fragment hostile : un `track_ID` neuf par fragment. Les décomptes ne suivent que
    /// `max_tracks` pistes (fragment seul) ou les pistes du film ; le reste est compté à part,
    /// en temps linéaire.
    #[test]
    fn new_track_per_fragment_is_bounded() {
        const N: u32 = 200_000;
        let started = std::time::Instant::now();
        let lone = StructureCell::default();
        for i in 0..N {
            lone.add_fragment(&fragment(i, i + 1), 64);
        }
        let (s, _) = lone.get();
        assert_eq!(s.stats.len(), 64);
        assert_eq!(s.untracked.samples, u64::from(N - 64));
        assert_eq!(s.untracked.trafs, u64::from(N - 64));
        assert_eq!(s.untracked.bytes, u64::from(N - 64) * 10);

        let film = StructureCell::default();
        film.update(|s| {
            s.declared.insert(1);
            Arc::make_mut(&mut s.movies).push(MovieInfo {
                moov_offset: 0,
                timescale: 1000,
                duration: 0,
                tracks: Vec::new(),
            });
        });
        for i in 0..N {
            film.add_fragment(&fragment(i, if i % 2 == 0 { 1 } else { i + 1 }), 64);
        }
        let (s, _) = film.get();
        assert_eq!(s.stats.keys().copied().collect::<Vec<_>>(), [1]);
        assert_eq!(s.stats_of(1).unwrap().samples, u64::from(N / 2));
        assert_eq!(s.untracked.samples, u64::from(N / 2));
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "{:?}",
            started.elapsed()
        );
    }
}
