//! Requêtes agrégées de l'onglet Boîtes (M8b Tâche 17b, UI.BOX.01, MP4.PARSE.03) : carte des
//! boîtes (G1), entrelacement des pistes dans le `mdat` (G2), frise des fragments (G3), groupes
//! de l'arbre d'un fMP4 local (Q4 · B), « Aller à » et recherche par type.
//!
//! # Bornes
//!
//! Aucune requête ne garde toutes les entrées d'une table ni toutes les boîtes d'un fichier en
//! mémoire : la carte reçoit des boîtes de niveau (au plus [`MAX_LIST`] par étage) ;
//! l'entrelacement lit `stts`, `stsc`, `stco`/`co64` et `stsz`/`stz2` par pages du registre
//! ([`ma_bmff::decode_fields`], [`ma_bmff::MAX_TABLE_PAGE`] entrées), jamais le `mdat`, et garde au
//! plus [`MAX_INTERLEAVE_SLICES`] tranches ; la frise rend au plus [`MAX_TIMELINE_BLOCKS`] blocs
//! et autant d'agrégats ; la recherche garde une page de chemins et au plus
//! [`MAX_SEARCH_HITS`] occurrences comptées. La liste des fragments est lue par lots de
//! [`ROWS_BATCH`] lignes. Les parcours lisent des en-têtes (premier niveau en-tête par en-tête,
//! charge d'une boîte de premier niveau d'au plus [`GROUP_BYTES`] d'une requête), annulables à
//! chaque lecture et entre deux lots.
//!
//! # Coupes
//!
//! Toute coupe est dite : `truncated` de la carte (un étage de plus de [`MAX_LIST`] boîtes) et
//! de l'entrelacement (au-delà de [`MAX_INTERLEAVE_SLICES`] tranches, table illisible ou coupée),
//! agrégats de la frise, `capped` de la recherche.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};

use ma_bmff::{
    BoxHeader, BoxState, ByteSource, DecodeContext, FieldValue, FourCc, Limits, MAX_TABLE_PAGE,
    ReadError, children, decode_fields, fourcc_text, top_level,
};
use ma_core::{Family, Severity};
use ma_store::{EventFilter, ReadLane};

use super::bytes::BmffBytes;
use super::inspect::{
    BoxEntry, BoxError, BoxScope, Found, GROUP_BYTES, MAX_LIST, Window, has_children, read_err,
    track_id_of,
};
use super::media::BmffMedia;
use super::reader::BmffKind;

/// Durée d'une tranche de l'entrelacement, en secondes.
pub const INTERLEAVE_SLICE_S: f64 = 30.0;
/// Tranches de l'entrelacement au plus (`truncated` au-delà).
pub const MAX_INTERLEAVE_SLICES: u32 = 2_000;
/// Blocs de la frise des fragments au plus (agrégats au-delà).
pub const MAX_TIMELINE_BLOCKS: u32 = 2_000;
/// Fragments d'un groupe sans `tfdt` ; seuil de groupement de l'arbre d'un fMP4 local.
pub const BOX_GROUP_COUNT: u32 = 1_000;
/// Occurrences comptées au plus par la recherche (`capped` au-delà).
pub const MAX_SEARCH_HITS: u32 = 10_000;
/// Chemins rendus par page de la recherche.
pub const SEARCH_PAGE: u32 = 200;
/// Écart (en secondes) au-delà duquel un fragment compte comme trou ou recouvrement.
pub const GAP_TOLERANCE_S: f64 = 0.001;
/// Lignes de la liste des fragments lues par lot.
pub const ROWS_BATCH: u32 = 4_096;
/// En-têtes du premier niveau lus par lot.
const TOP_BATCH: u32 = 1_024;
/// Pistes comptées au plus par l'entrelacement (`truncated` au-delà).
const MAX_INTERLEAVE_TRACKS: usize = 64;
/// Positions de messages lues par lot (recherche « avec message »).
const OFFSETS_BATCH: u32 = 1_024;
/// Durées d'un groupe par heure et par dix minutes.
const HOUR_S: f64 = 3_600.0;
const TEN_MINUTES_S: f64 = 600.0;

// ------------------------------------------------------------------ types

/// Bloc de la carte : boîte d'un niveau et nombre d'événements placés dans sa plage.
#[derive(Debug, Clone, PartialEq)]
pub struct MapBlock {
    pub entry: BoxEntry,
    pub events: u32,
}

/// Carte des boîtes (G1) : 1er niveau, et un étage (filles) par boîte du chemin.
#[derive(Debug, Clone, PartialEq)]
pub struct BoxMapData {
    /// Taille de la portée.
    pub total: u64,
    pub top: Vec<MapBlock>,
    pub levels: Vec<Vec<MapBlock>>,
    /// Un étage au moins a plus de [`MAX_LIST`] boîtes (non rendues).
    pub truncated: bool,
}

/// Tranche de l'entrelacement : octets par piste des morceaux qui y commencent.
#[derive(Debug, Clone, PartialEq)]
pub struct InterleaveSliceData {
    pub start_s: f64,
    /// `(track_ID, octets)`, par `track_ID` croissant.
    pub bytes: Vec<(u32, u64)>,
    /// Plus petit offset d'un morceau de la tranche, fin du dernier (0 et 0 : tranche vide).
    pub first_offset: u64,
    pub end_offset: u64,
}

/// Entrelacement des pistes (G2).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct InterleaveData {
    /// Tranches de 0 à la dernière non vide, contiguës.
    pub slices: Vec<InterleaveSliceData>,
    /// Tranches au-delà de [`MAX_INTERLEAVE_SLICES`], ou table illisible ou coupée.
    pub truncated: bool,
}

/// Bloc de la frise : un fragment, sur sa piste de référence.
#[derive(Debug, Clone, PartialEq)]
pub struct TimelineBlock {
    /// Segment de la variante qui le porte.
    pub segment: Option<u32>,
    pub fragment: u32,
    pub track: u32,
    /// Instant de décodage de son 1er échantillon (son `tfdt`, horloge commune) : la frise est
    /// en temps de décodage, sans trou entre fragments contigus.
    pub tfdt_s: Option<f64>,
    /// Sa place dans la présentation, si `fragment_timeline` a reçu les décalages des Period.
    pub start_s: Option<f64>,
    pub duration_s: Option<f64>,
    pub rap: bool,
    pub emsg: u32,
    pub sidx: bool,
    /// Écart à la fin du fragment précédent de la même piste (même période) : positif, trou ;
    /// négatif, recouvrement.
    pub gap_s: Option<f64>,
    pub reconstructed: bool,
}

/// Agrégat de fragments consécutifs au-delà de [`MAX_TIMELINE_BLOCKS`] blocs.
#[derive(Debug, Clone, PartialEq)]
pub struct TimelineAggregate {
    pub from_s: f64,
    pub to_s: f64,
    pub fragments: u32,
    pub gaps: u32,
    pub overlaps: u32,
    pub emsg: u32,
}

impl TimelineAggregate {
    fn empty(from_s: f64, to_s: f64) -> TimelineAggregate {
        TimelineAggregate {
            from_s,
            to_s,
            fragments: 0,
            gaps: 0,
            overlaps: 0,
            emsg: 0,
        }
    }
}

/// Le segment `k` est reconstitué.
fn reconstructed_at(table: &crate::ott::SegmentTable, k: u32) -> bool {
    let row = table.rows(k, 1);
    row.first()
        .is_some_and(|r| r.origin == crate::ott::SegmentOrigin::Reconstructed)
}

/// Frise des fragments (G3).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TimelineData {
    pub blocks: Vec<TimelineBlock>,
    pub aggregates: Vec<TimelineAggregate>,
}

/// Genre d'un groupe de l'arbre.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupKind {
    Hour,
    TenMinutes,
    Count,
}

/// Groupe de fragments de l'arbre d'un fMP4 local : fragments `first..first + count`.
#[derive(Debug, Clone, PartialEq)]
pub struct BoxGroup {
    pub index: u32,
    pub kind: GroupKind,
    /// Début nominal du groupe (1er fragment + heures ou dizaines de minutes entières).
    pub start_s: Option<f64>,
    pub first: u32,
    pub count: u32,
    /// Pire gravité des messages placés dans ses fragments.
    pub fault: Option<Severity>,
    /// Rangs de 1er niveau (portée fichier) de ses boîtes, de la 1re boîte de son 1er
    /// fragment à la fin (exclue) de son dernier : la page de l'arbre du groupe est
    /// `boxes_from(File, [], first_rank, …)` ; `None` si ses fragments ne sont pas rangés.
    pub first_rank: Option<u32>,
    pub end_rank: Option<u32>,
}

/// Place d'une boîte trouvée : offset (relatif à la portée) et fragment qui la contient
/// (`None` hors de tout fragment listé : `ftyp`, `moov`, `mfra`…).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoxPlace {
    pub offset: u64,
    pub fragment: Option<u32>,
}

/// Cible de « Aller à » : chemin, et sa place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoxLocation {
    pub path: Vec<u32>,
    pub place: BoxPlace,
}

/// Cible de « Aller à » : offset dans la portée, ou instant (fragment d'abord).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GotoTarget {
    Offset(u64),
    Time(f64),
}

/// Page de la recherche.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SearchPage {
    /// Occurrences, au plus [`MAX_SEARCH_HITS`].
    pub total: u32,
    pub hits: Vec<Vec<u32>>,
    /// Place de chaque occurrence de `hits` (même ordre).
    pub places: Vec<BoxPlace>,
    /// Plus de [`MAX_SEARCH_HITS`] occurrences.
    pub capped: bool,
}

// ------------------------------------------------------------------ parcours

/// Premier niveau de `src` à partir de la boîte de rang `start.1` à l'offset `start.0` (une
/// boîte de 1er niveau, ou `(0, 0)`), par lots de [`TOP_BATCH`] en-têtes : `visit(rang,
/// en-tête, état)` rend faux pour arrêter.
fn each_top(
    src: &dyn ByteSource,
    start: (u64, u32),
    limits: &Limits,
    cancel: &AtomicBool,
    mut visit: impl FnMut(u32, BoxHeader, BoxState) -> Result<bool, ReadError>,
) -> Result<(), ReadError> {
    let len = src.len();
    let (mut pos, mut rank) = start;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(ReadError::Cancelled);
        }
        let list = top_level(src, pos..len, TOP_BATCH, limits)?;
        let n = list.len();
        let mut next = pos;
        for (h, st) in list {
            next = h.end().min(len);
            if !visit(rank, h, st)? {
                return Ok(());
            }
            rank = rank.saturating_add(1);
        }
        if n < TOP_BATCH as usize || next <= pos || rank >= limits.max_boxes {
            return Ok(());
        }
        pos = next;
    }
}

/// Suite d'un parcours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flow {
    Go,
    Stop,
}

/// Parcours en profondeur (ordre du fichier) des descendants de `parent` : `visit(chemin,
/// en-tête)` à chaque boîte.
fn walk(
    src: &dyn ByteSource,
    parent: &Found,
    path: &mut Vec<u32>,
    limits: &Limits,
    cancel: &AtomicBool,
    visit: &mut dyn FnMut(&[u32], &BoxHeader) -> Flow,
) -> Result<Flow, ReadError> {
    if !has_children(
        &parent.header,
        &parent.state,
        parent.kinds.len(),
        parent.parent(),
        limits,
    ) {
        return Ok(Flow::Go);
    }
    let list = children(src, &parent.header, &parent.state, &parent.kinds, limits)?;
    for (i, (header, state)) in list.into_iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(ReadError::Cancelled);
        }
        path.push(u32::try_from(i).unwrap_or(u32::MAX));
        if visit(path, &header) == Flow::Stop {
            return Ok(Flow::Stop);
        }
        let mut kinds = parent.kinds.clone();
        kinds.push(header.kind);
        let f = Found {
            header,
            state,
            kinds,
        };
        if walk(src, &f, path, limits, cancel, visit)? == Flow::Stop {
            return Ok(Flow::Stop);
        }
        path.pop();
    }
    Ok(Flow::Go)
}

/// Source d'une boîte de premier niveau : charge lue d'une requête si elle a des filles et
/// tient en [`GROUP_BYTES`] (jamais celle d'un `mdat`, sans filles).
fn subtree_bytes<'a>(
    raw: &'a dyn ma_io::ReadAt,
    cancel: &'a AtomicBool,
    scope: &Range<u64>,
    top: &Found,
    limits: &Limits,
) -> Result<BmffBytes<'a>, ReadError> {
    let mut bytes = BmffBytes::new(raw, cancel);
    let p = top.header.payload();
    let end = p.end.min(scope.end - scope.start);
    if has_children(&top.header, &top.state, 1, None, limits)
        && end > p.start
        && end - p.start <= GROUP_BYTES
    {
        bytes.fetch(scope.start + p.start, end - p.start)?;
    }
    Ok(bytes)
}

fn found(header: BoxHeader, state: BoxState) -> Found {
    Found {
        kinds: vec![header.kind],
        header,
        state,
    }
}

/// 1re fille de type `kind` de `parent`.
fn child(
    src: &dyn ByteSource,
    parent: &Found,
    kind: FourCc,
    limits: &Limits,
) -> Result<Option<Found>, ReadError> {
    if !has_children(
        &parent.header,
        &parent.state,
        parent.kinds.len(),
        parent.parent(),
        limits,
    ) {
        return Ok(None);
    }
    let list = children(src, &parent.header, &parent.state, &parent.kinds, limits)?;
    Ok(list
        .into_iter()
        .find(|(h, _)| h.kind == kind)
        .map(|(h, st)| {
            let mut kinds = parent.kinds.clone();
            kinds.push(h.kind);
            Found {
                header: h,
                state: st,
                kinds,
            }
        }))
}

/// Descendant au chemin de types `kinds` sous `parent` (1re boîte de chaque type).
fn descend(
    src: &dyn ByteSource,
    parent: &Found,
    kinds: &[FourCc],
    limits: &Limits,
) -> Result<Option<Found>, ReadError> {
    let mut cur: Option<Found> = None;
    for k in kinds {
        let from = cur.as_ref().unwrap_or(parent);
        match child(src, from, *k, limits)? {
            Some(f) => cur = Some(f),
            None => return Ok(None),
        }
    }
    Ok(cur)
}

// ------------------------------------------------------------------ tables par pages

fn uint(v: Option<&FieldValue>) -> Option<u64> {
    match v? {
        FieldValue::U64(x) => Some(*x),
        _ => None,
    }
}

/// Table d'une boîte lue page par page par le registre.
struct Paged<'a> {
    src: &'a dyn ByteSource,
    header: BoxHeader,
    ctx: DecodeContext,
    limits: &'a Limits,
    total: u64,
    next: u64,
    rows: std::vec::IntoIter<Vec<FieldValue>>,
    /// Lecture arrêtée avant `total` (boîte coupée, compte invalide, page vide).
    cut: bool,
}

impl<'a> Paged<'a> {
    /// Champs de la boîte et sa table ; `None` sans décodeur.
    fn open(
        src: &'a dyn ByteSource,
        f: &Found,
        limits: &'a Limits,
    ) -> Result<(Paged<'a>, Vec<ma_bmff::Field>), ReadError> {
        let ctx = DecodeContext {
            parent: f.parent(),
            iv_size: None,
        };
        let (fields, total, cut) = match decode_fields(&f.header, src, &ctx, 0..0, limits) {
            Ok(Some(d)) => (d.fields, d.table.map_or(0, |t| t.total), d.cut),
            Ok(None) | Err(ReadError::Invalid) => (Vec::new(), 0, true),
            Err(e) => return Err(e),
        };
        Ok((
            Paged {
                src,
                header: f.header.clone(),
                ctx,
                limits,
                total,
                next: 0,
                rows: Vec::new().into_iter(),
                cut,
            },
            fields,
        ))
    }

    fn next_row(&mut self) -> Result<Option<Vec<FieldValue>>, ReadError> {
        loop {
            if let Some(r) = self.rows.next() {
                return Ok(Some(r));
            }
            if self.next >= self.total || self.cut {
                return Ok(None);
            }
            let page = self.next..self.next + u64::from(MAX_TABLE_PAGE);
            let rows = match decode_fields(&self.header, self.src, &self.ctx, page, self.limits) {
                Ok(Some(d)) => {
                    self.cut |= d.cut;
                    d.table.map(|t| t.rows).unwrap_or_default()
                }
                Ok(None) | Err(ReadError::Invalid) => Vec::new(),
                Err(e) => return Err(e),
            };
            if rows.is_empty() {
                self.cut = true;
                return Ok(None);
            }
            self.next += rows.len() as u64;
            self.rows = rows.into_iter();
        }
    }

    /// Valeur de la colonne `col` de la ligne suivante.
    fn next_u64(&mut self, col: usize) -> Result<Option<u64>, ReadError> {
        Ok(self.next_row()?.and_then(|r| uint(r.get(col))))
    }
}

fn field_u64(fields: &[ma_bmff::Field], name: &str) -> Option<u64> {
    fields
        .iter()
        .find(|f| f.name == name)
        .and_then(|f| uint(Some(&f.value)))
}

/// Accumulateur d'une tranche.
#[derive(Default)]
struct SliceAcc {
    bytes: BTreeMap<u32, u64>,
    first: u64,
    end: u64,
}

/// Morceaux d'une piste lus des tables par pages : `stco`/`co64` (offsets), `stsc`
/// (échantillons par morceau), `stsz`/`stz2` (tailles), `stts` (durées).
struct Chunks<'a> {
    durations: Paged<'a>,
    runs: Paged<'a>,
    offsets: Paged<'a>,
    sizes: Paged<'a>,
    /// Taille commune (`sample_size` non nul de `stsz`).
    constant: Option<u64>,
    /// Échantillons annoncés pas encore versés.
    left: u64,
    /// Suite `stts` en cours : échantillons restants, durée.
    run_left: u64,
    delta: u64,
    dts: u64,
    /// Échantillons par morceau de l'entrée `stsc` en cours, et (1er morceau, échantillons par
    /// morceau) de la suivante.
    spc: u64,
    next_entry: Option<(u64, u64)>,
    chunk: u64,
    /// Lecture coupée (table illisible, coupée ou plus courte que son compte).
    cut: bool,
}

/// (1er morceau, échantillons par morceau) d'une entrée de `stsc`.
fn stsc_entry(r: Option<Vec<FieldValue>>) -> Option<(u64, u64)> {
    let r = r?;
    Some((uint(r.first())?, uint(r.get(1))?))
}

impl<'a> Chunks<'a> {
    /// Tables du `stbl` ; `None` s'il en manque une.
    fn open(
        src: &'a dyn ByteSource,
        stbl: &Found,
        limits: &'a Limits,
    ) -> Result<Option<Chunks<'a>>, ReadError> {
        let table = |kinds: &[FourCc]| -> Result<Option<Found>, ReadError> {
            for k in kinds {
                if let Some(f) = child(src, stbl, *k, limits)? {
                    return Ok(Some(f));
                }
            }
            Ok(None)
        };
        let (Some(durations), Some(runs), Some(offsets), Some(sizes)) = (
            table(&[*b"stts"])?,
            table(&[*b"stsc"])?,
            table(&[*b"stco", *b"co64"])?,
            table(&[*b"stsz", *b"stz2"])?,
        ) else {
            return Ok(None);
        };
        let (durations, _) = Paged::open(src, &durations, limits)?;
        let (mut runs, _) = Paged::open(src, &runs, limits)?;
        let (offsets, _) = Paged::open(src, &offsets, limits)?;
        let (sizes, fields) = Paged::open(src, &sizes, limits)?;
        let next_entry = stsc_entry(runs.next_row()?);
        Ok(Some(Chunks {
            durations,
            runs,
            offsets,
            sizes,
            constant: field_u64(&fields, "sample_size").filter(|&s| s > 0),
            left: field_u64(&fields, "sample_count").unwrap_or(0),
            run_left: 0,
            delta: 0,
            dts: 0,
            spc: 0,
            next_entry,
            chunk: 0,
            cut: false,
        }))
    }

    /// Morceau suivant : offset, instant de décodage de son 1er échantillon (timescale de la
    /// piste), octets ; `None` à la fin des échantillons ou des morceaux.
    fn next_chunk(&mut self, cancel: &AtomicBool) -> Result<Option<(u64, u64, u64)>, ReadError> {
        while self.left > 0 && !self.cut {
            self.chunk += 1;
            if self.chunk.is_multiple_of(1_024) && cancel.load(Ordering::Relaxed) {
                return Err(ReadError::Cancelled);
            }
            let Some(offset) = self.offsets.next_u64(0)? else {
                self.cut |= self.offsets.cut;
                return Ok(None);
            };
            while let Some((_, n)) = self.next_entry.filter(|(f, _)| *f <= self.chunk) {
                self.spc = n;
                self.next_entry = stsc_entry(self.runs.next_row()?);
            }
            let n = self.spc.min(self.left);
            if n == 0 {
                continue;
            }
            let start = self.dts;
            let bytes = if let Some(s) = self.constant {
                s.saturating_mul(n)
            } else {
                let mut b = 0u64;
                for _ in 0..n {
                    let Some(s) = self.sizes.next_u64(0)? else {
                        self.cut = true;
                        break;
                    };
                    b = b.saturating_add(s);
                }
                b
            };
            self.left -= n;
            self.advance(n)?;
            return Ok(Some((offset, start, bytes)));
        }
        Ok(None)
    }

    /// Durées de `n` échantillons (`stts`).
    fn advance(&mut self, mut n: u64) -> Result<(), ReadError> {
        while n > 0 {
            if self.run_left == 0 {
                let Some(r) = self.durations.next_row()? else {
                    return Ok(());
                };
                self.run_left = uint(r.first()).unwrap_or(0);
                self.delta = uint(r.get(1)).unwrap_or(0);
                continue;
            }
            let k = n.min(self.run_left);
            self.dts = self.dts.saturating_add(k.saturating_mul(self.delta));
            self.run_left -= k;
            n -= k;
        }
        Ok(())
    }
}

/// Morceaux d'une piste versés aux tranches (`stbl` de la piste `track_id`, timescale
/// `timescale`) ; vrai si la lecture est coupée.
fn interleave_track(
    src: &dyn ByteSource,
    stbl: &Found,
    (track_id, timescale): (u32, u32),
    slices: &mut BTreeMap<u32, SliceAcc>,
    limits: &Limits,
    cancel: &AtomicBool,
) -> Result<bool, ReadError> {
    let Some(mut chunks) = Chunks::open(src, stbl, limits)? else {
        return Ok(true);
    };
    if timescale == 0 {
        return Ok(true);
    }
    let last_slice = MAX_INTERLEAVE_SLICES - 1;
    while let Some((offset, start, bytes)) = chunks.next_chunk(cancel)? {
        #[expect(
            clippy::cast_precision_loss,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "rang de tranche positif, borné ensuite"
        )]
        let slice = (start as f64 / f64::from(timescale) / INTERLEAVE_SLICE_S) as u64;
        let Some(slice) = u32::try_from(slice).ok().filter(|&k| k <= last_slice) else {
            return Ok(true);
        };
        let acc = slices.entry(slice).or_insert_with(|| SliceAcc {
            first: u64::MAX,
            ..SliceAcc::default()
        });
        let e = acc.bytes.entry(track_id).or_default();
        *e = e.saturating_add(bytes);
        acc.first = acc.first.min(offset);
        acc.end = acc.end.max(offset.saturating_add(bytes));
    }
    Ok(chunks.cut || chunks.sizes.cut && chunks.constant.is_none())
}

// ------------------------------------------------------------------ requêtes

impl BmffMedia {
    fn is_fragmented(&self) -> bool {
        matches!(
            crate::MediaFile::format(self),
            crate::FormatKind::Bmff(BmffKind::Fragmented | BmffKind::Fragment)
        ) || self.segment_table().is_some()
    }

    /// Événements placés dans chaque plage de `ranges` (ressource), par lots annulables.
    fn event_counts(
        &self,
        ranges: &[Range<u64>],
        cancel: &AtomicBool,
    ) -> Result<Vec<u32>, BoxError> {
        let store = self.index().store();
        let mut out = Vec::with_capacity(ranges.len());
        for (i, r) in ranges.iter().enumerate() {
            if i % 64 == 0 && cancel.load(Ordering::Relaxed) {
                return Err(BoxError::Cancelled);
            }
            let n = store
                .event_count(
                    ReadLane::Nav,
                    Some(EventFilter {
                        segment: u32::MAX,
                        bytes: r.clone(),
                    }),
                )
                .unwrap_or(0);
            out.push(u32::try_from(n).unwrap_or(u32::MAX));
        }
        Ok(out)
    }

    /// Blocs de la carte : événements de chaque boîte de `list` (offsets relatifs à `scope`),
    /// plage bornée à la portée (une taille annoncée hostile ne déborde pas).
    fn map_blocks(
        &self,
        scope: &Range<u64>,
        list: Vec<BoxEntry>,
        cancel: &AtomicBool,
    ) -> Result<Vec<MapBlock>, BoxError> {
        let len = scope.end.saturating_sub(scope.start);
        let at = |o: u64| scope.start.saturating_add(o.min(len));
        let ranges: Vec<Range<u64>> = list
            .iter()
            .map(|e| at(e.header.offset)..at(e.header.end()))
            .collect();
        let events = self.event_counts(&ranges, cancel)?;
        Ok(list
            .into_iter()
            .zip(events)
            .map(|(entry, events)| MapBlock { entry, events })
            .collect())
    }

    /// Carte des boîtes (G1) : premier niveau de la portée et filles de chaque boîte du chemin
    /// `path` (un étage par boîte), au plus [`MAX_LIST`] boîtes par étage.
    ///
    /// # Errors
    /// [`BoxError`] (`NoBox` : chemin sans boîte).
    pub fn box_map(
        &self,
        scope: BoxScope,
        path: &[u32],
        cancel: &AtomicBool,
    ) -> Result<BoxMapData, BoxError> {
        let range = self.scope_range(scope)?;
        let (top, mut truncated) = self.boxes(scope, &[], MAX_LIST, cancel)?;
        let top = self.map_blocks(&range, top, cancel)?;
        let mut levels = Vec::with_capacity(path.len().min(usize::from(self.limits().max_depth)));
        for k in 1..=path.len() {
            let (list, cut) = self.boxes(scope, &path[..k], MAX_LIST, cancel)?;
            truncated |= cut;
            levels.push(self.map_blocks(&range, list, cancel)?);
        }
        Ok(BoxMapData {
            total: range.end - range.start,
            top,
            levels,
            truncated,
        })
    }

    /// Entrelacement des pistes (G2) d'un MP4 non fragmenté : octets par piste des morceaux
    /// qui commencent dans chaque tranche de [`INTERLEAVE_SLICE_S`] (instant de décodage du 1er
    /// échantillon du morceau), d'après les tables du `moov` lues par pages ; vide pour un MP4
    /// fragmenté ou une variante.
    ///
    /// # Errors
    /// [`BoxError`].
    pub fn interleave(&self, cancel: &AtomicBool) -> Result<InterleaveData, BoxError> {
        if self.is_fragmented() {
            return Ok(InterleaveData::default());
        }
        let raw = self.raw();
        let limits = self.limits();
        let len = ma_io::ReadAt::len(raw);
        let scope = 0..len;
        let heads = BmffBytes::new(raw, cancel);
        let mut moov = None;
        each_top(&heads, (0, 0), limits, cancel, |_, h, st| {
            if &h.kind == b"moov" {
                moov = Some(found(h, st));
                return Ok(false);
            }
            Ok(true)
        })
        .map_err(|e| read_err(&heads, &e))?;
        let Some(moov) = moov else {
            return Ok(InterleaveData::default());
        };
        let bytes =
            subtree_bytes(raw, cancel, &scope, &moov, limits).map_err(|e| read_err(&heads, &e))?;
        let run = || -> Result<InterleaveData, ReadError> {
            let src: &dyn ByteSource = &bytes;
            let traks = children(src, &moov.header, &moov.state, &moov.kinds, limits)?;
            let mut slices: BTreeMap<u32, SliceAcc> = BTreeMap::new();
            let mut truncated = false;
            let traks = traks.into_iter().filter(|(h, _)| &h.kind == b"trak");
            for (counted, (h, st)) in traks.enumerate() {
                if cancel.load(Ordering::Relaxed) {
                    return Err(ReadError::Cancelled);
                }
                if counted == MAX_INTERLEAVE_TRACKS {
                    truncated = true;
                    break;
                }
                let trak = Found {
                    kinds: vec![*b"moov", h.kind],
                    header: h,
                    state: st,
                };
                let Some(tkhd) = child(src, &trak, *b"tkhd", limits)? else {
                    truncated = true;
                    continue;
                };
                let Some(track_id) = track_id_of(src, &tkhd.header)? else {
                    truncated = true;
                    continue;
                };
                let timescale = match descend(src, &trak, &[*b"mdia", *b"mdhd"], limits)? {
                    Some(mdhd) => Paged::open(src, &mdhd, limits)
                        .map(|(_, f)| field_u64(&f, "timescale"))?
                        .and_then(|t| u32::try_from(t).ok())
                        .unwrap_or(0),
                    None => 0,
                };
                let Some(stbl) = descend(src, &trak, &[*b"mdia", *b"minf", *b"stbl"], limits)?
                else {
                    truncated = true;
                    continue;
                };
                truncated |= interleave_track(
                    src,
                    &stbl,
                    (track_id, timescale),
                    &mut slices,
                    limits,
                    cancel,
                )?;
            }
            let last = slices.keys().next_back().copied();
            let out = last.map_or_else(Vec::new, |last| {
                (0..=last)
                    .map(|k| {
                        let acc = slices.remove(&k).unwrap_or_default();
                        let empty = acc.bytes.is_empty();
                        InterleaveSliceData {
                            start_s: f64::from(k) * INTERLEAVE_SLICE_S,
                            bytes: acc.bytes.into_iter().collect(),
                            first_offset: if empty { 0 } else { acc.first },
                            end_offset: if empty { 0 } else { acc.end },
                        }
                    })
                    .collect()
            });
            Ok(InterleaveData {
                slices: out,
                truncated,
            })
        };
        run().map_err(|e| read_err(&bytes, &e))
    }

    /// Lignes de la liste des fragments, par lots de [`ROWS_BATCH`] : `visit(ligne)`.
    fn each_fragment(
        &self,
        cancel: &AtomicBool,
        mut visit: impl FnMut(&super::FragmentRow),
    ) -> Result<(), BoxError> {
        let list = self.fragments_list();
        let n = list.len();
        let mut from = 0;
        while from < n {
            if cancel.load(Ordering::Relaxed) {
                return Err(BoxError::Cancelled);
            }
            let rows = list.rows(from, ROWS_BATCH);
            if rows.is_empty() {
                break;
            }
            for r in &rows {
                visit(r);
            }
            from = from.saturating_add(ROWS_BATCH);
        }
        Ok(())
    }

    /// Frise des fragments (G3) : un bloc par fragment qui recoupe la fenêtre `from_s..to_s`
    /// (toute la présentation sans fenêtre), au plus [`MAX_TIMELINE_BLOCKS`] ; au-delà, les
    /// suivants sont agrégés par lots consécutifs (au plus autant d'agrégats). Un fragment sans
    /// instant n'est rendu que sans fenêtre.
    ///
    /// `shifts` (DASH, `presentation_shifts`) : décalage de chaque Period du MPD vers la
    /// présentation ; fenêtre, places et agrégats y sont alors. L'écart au précédent reste celui
    /// des `tfdt`.
    ///
    /// # Errors
    /// [`BoxError::Cancelled`].
    pub fn fragment_timeline(
        &self,
        from_s: Option<f64>,
        to_s: Option<f64>,
        shifts: Option<&HashMap<u32, f64>>,
        cancel: &AtomicBool,
    ) -> Result<TimelineData, BoxError> {
        let windowed = from_s.is_some() || to_s.is_some();
        let lo = from_s.unwrap_or(f64::NEG_INFINITY);
        let hi = to_s.unwrap_or(f64::INFINITY);
        let table = self.segment_table();
        // Place dans la présentation, d'après la Period du segment.
        let place = |r: &super::FragmentRow| {
            let period = table?.fixed(table?.locate(r.moof_offset)?).dash?.period;
            Some(r.decode_s? + shifts?.get(&period)?)
        };
        let at = |r: &super::FragmentRow| {
            if shifts.is_some() {
                place(r)
            } else {
                r.decode_s
            }
        };
        // Fenêtre semi-ouverte : un fragment qui finit à `from_s` n'y est pas.
        let inside = |r: &super::FragmentRow| match at(r) {
            Some(s) => {
                let end = s + r.duration_s.unwrap_or(0.0).max(0.0);
                if end > s {
                    s < hi && end > lo
                } else {
                    s >= lo && s < hi
                }
            }
            None => !windowed,
        };
        let mut count = 0u64;
        self.each_fragment(cancel, |r| count += u64::from(inside(r)))?;
        let cap = u64::from(MAX_TIMELINE_BLOCKS);
        let rest = count.saturating_sub(cap);
        let per_aggregate = rest.div_ceil(cap).max(1);
        let mut seg_cache: Option<(u32, bool)> = None;
        let mut prev_end: BTreeMap<u32, (u32, f64)> = BTreeMap::new();
        let mut out = TimelineData::default();
        let mut seen = 0u64;
        self.each_fragment(cancel, |r| {
            let track = r.track.or_else(|| r.tracks.first().copied()).unwrap_or(0);
            let gap_s = match (r.decode_s, prev_end.get(&track)) {
                (Some(s), Some(&(period, end))) if period == r.period => Some(s - end),
                _ => None,
            };
            if let Some(s) = r.decode_s {
                if prev_end.len() < 1_024 || prev_end.contains_key(&track) {
                    prev_end.insert(track, (r.period, s + r.duration_s.unwrap_or(0.0)));
                }
            } else {
                prev_end.remove(&track);
            }
            if !inside(r) {
                return;
            }
            seen += 1;
            if seen <= cap {
                let segment = table.and_then(|t| t.locate(r.moof_offset));
                let reconstructed = match (segment, seg_cache) {
                    (Some(k), Some((c, v))) if c == k => v,
                    (Some(k), _) => {
                        let v = table.is_some_and(|t| reconstructed_at(t, k));
                        seg_cache = Some((k, v));
                        v
                    }
                    (None, _) => false,
                };
                out.blocks.push(TimelineBlock {
                    segment,
                    fragment: r.index,
                    track,
                    tfdt_s: r.decode_s,
                    start_s: place(r),
                    duration_s: r.duration_s,
                    rap: r.rap,
                    emsg: r.emsg,
                    sidx: r.sidx,
                    gap_s,
                    reconstructed,
                });
                return;
            }
            let start = at(r).unwrap_or(0.0);
            let end = start + r.duration_s.unwrap_or(0.0).max(0.0);
            // Liste qui grandit entre les deux passes (indexation en cours) : jamais plus de
            // `cap` agrégats, le dernier prend le reste.
            let fresh = (seen - cap - 1).is_multiple_of(per_aggregate)
                && (out.aggregates.len() as u64) < cap;
            if fresh || out.aggregates.is_empty() {
                out.aggregates.push(TimelineAggregate::empty(start, end));
            }
            if let Some(a) = out.aggregates.last_mut() {
                a.from_s = a.from_s.min(start);
                a.to_s = a.to_s.max(end);
                a.fragments = a.fragments.saturating_add(1);
                a.emsg = a.emsg.saturating_add(r.emsg);
                match gap_s {
                    Some(g) if g > GAP_TOLERANCE_S => a.gaps += 1,
                    Some(g) if g < -GAP_TOLERANCE_S => a.overlaps += 1,
                    _ => {}
                }
            }
        })?;
        Ok(out)
    }

    /// Groupes de l'arbre d'un fMP4 local de plus de [`BOX_GROUP_COUNT`] fragments (Q4 · B) :
    /// par heure (`group` absent) puis par dix minutes (`group` : rang d'une heure) quand chaque
    /// fragment a un `tfdt` et un instant, sinon par [`BOX_GROUP_COUNT`] fragments (sans
    /// sous-groupe). Heures et dizaines de minutes comptées depuis le 1er fragment ; des
    /// instants qui ne croissent pas (plus de [`BOX_GROUP_COUNT`] suites) se groupent par
    /// nombre. Aucun groupe pour un MP4 non fragmenté, une variante, un segment, un fMP4 plus
    /// court, ou un groupe inconnu.
    ///
    /// # Errors
    /// [`BoxError::Cancelled`].
    pub fn box_groups(
        &self,
        scope: BoxScope,
        group: Option<u32>,
        cancel: &AtomicBool,
    ) -> Result<Vec<BoxGroup>, BoxError> {
        let n = self.fragments_list().len();
        if scope != BoxScope::File
            || self.segment_table().is_some()
            || !self.is_fragmented()
            || n <= BOX_GROUP_COUNT
        {
            return Ok(Vec::new());
        }
        // Instants : origine et tous les fragments placés par leur `tfdt`.
        let mut origin: Option<f64> = None;
        let mut timed = true;
        self.each_fragment(cancel, |r| {
            if !r.tfdt || r.decode_s.is_none() {
                timed = false;
            }
            if origin.is_none() {
                origin = r.decode_s;
            }
        })?;
        let groups = match (timed, origin) {
            (true, Some(origin)) => {
                let hours = self.runs(0..n, origin, HOUR_S, GroupKind::Hour, cancel)?;
                match (hours, group) {
                    (Some(h), None) => h,
                    (Some(h), Some(g)) => match h.get(g as usize) {
                        Some(x) => self
                            .runs(
                                x.first..x.first + x.count,
                                origin,
                                TEN_MINUTES_S,
                                GroupKind::TenMinutes,
                                cancel,
                            )?
                            .unwrap_or_else(|| by_count(x.first..x.first + x.count)),
                        None => Vec::new(),
                    },
                    (None, None) => by_count(0..n),
                    (None, Some(_)) => Vec::new(),
                }
            }
            _ if group.is_none() => by_count(0..n),
            _ => Vec::new(),
        };
        self.group_marks(groups, cancel)
    }

    /// Suites de fragments de `range` de même tranche de `width` secondes depuis `origin` ;
    /// `None` au-delà de [`BOX_GROUP_COUNT`] suites.
    fn runs(
        &self,
        range: Range<u32>,
        origin: f64,
        width: f64,
        kind: GroupKind,
        cancel: &AtomicBool,
    ) -> Result<Option<Vec<BoxGroup>>, BoxError> {
        let fragments = self.fragments_list();
        let mut out: Vec<BoxGroup> = Vec::new();
        let mut last: Option<i64> = None;
        let mut from = range.start;
        while from < range.end {
            if cancel.load(Ordering::Relaxed) {
                return Err(BoxError::Cancelled);
            }
            let rows = fragments.rows(from, ROWS_BATCH.min(range.end - from));
            if rows.is_empty() {
                break;
            }
            for r in &rows {
                let s = r.decode_s.unwrap_or(origin);
                #[expect(clippy::cast_possible_truncation, reason = "rang de tranche")]
                let bucket = ((s - origin) / width).floor() as i64;
                if last == Some(bucket)
                    && let Some(g) = out.last_mut()
                {
                    g.count += 1;
                    continue;
                }
                if out.len() >= BOX_GROUP_COUNT as usize {
                    return Ok(None);
                }
                last = Some(bucket);
                #[expect(clippy::cast_precision_loss, reason = "début affiché")]
                let start = origin + bucket as f64 * width;
                out.push(BoxGroup {
                    index: u32::try_from(out.len()).unwrap_or(u32::MAX),
                    kind,
                    start_s: Some(start),
                    first: r.index,
                    count: 1,
                    fault: None,
                    first_rank: None,
                    end_rank: None,
                });
            }
            from = from.saturating_add(u32::try_from(rows.len()).unwrap_or(u32::MAX));
        }
        Ok(Some(out))
    }

    /// LED de chaque groupe (pire gravité des messages de la plage de ses fragments) et ses
    /// rangs de 1er niveau.
    fn group_marks(
        &self,
        mut groups: Vec<BoxGroup>,
        cancel: &AtomicBool,
    ) -> Result<Vec<BoxGroup>, BoxError> {
        let fragments = self.fragments_list();
        let mut ranges: Vec<Range<u64>> = Vec::with_capacity(groups.len());
        for g in &mut groups {
            let first = fragments.rows(g.first, 1).into_iter().next();
            let last = fragments
                .rows(g.first + g.count.saturating_sub(1), 1)
                .into_iter()
                .next();
            let a = first.as_ref().map_or(0, |r| r.range.start);
            let b = last.as_ref().map_or(a, |r| r.range.end);
            ranges.push(a..b.max(a));
            let rank = |r: Option<&super::FragmentRow>| r.and_then(|r| r.ranks.clone());
            if let (Some(x), Some(y)) = (rank(first.as_ref()), rank(last.as_ref())) {
                g.first_rank = Some(x.start);
                g.end_rank = Some(y.end.max(x.start));
            }
        }
        let marks = self.marks(&ranges, cancel)?;
        for (g, m) in groups.iter_mut().zip(marks) {
            g.fault = m.map(|m| m.severity);
        }
        Ok(groups)
    }

    /// « Aller à » : chemin et place de la boîte la plus profonde qui contient l'offset
    /// (relatif à la portée), ou de la boîte de premier niveau du `moof` du 1er fragment qui
    /// contient l'instant (fragment d'abord ; instant de décodage, celui de la frise) ; `None`
    /// hors de la portée ou de tout fragment (MP4 non fragmenté : aucun instant).
    ///
    /// # Errors
    /// [`BoxError`].
    pub fn box_goto(
        &self,
        scope: BoxScope,
        target: GotoTarget,
        cancel: &AtomicBool,
    ) -> Result<Option<BoxLocation>, BoxError> {
        let range = self.scope_range(scope)?;
        let len = range.end - range.start;
        let found = match target {
            GotoTarget::Offset(offset) => {
                if offset >= len {
                    return Ok(None);
                }
                self.deepest(scope, &range, offset, true, cancel)?
            }
            GotoTarget::Time(t) => {
                if !self.is_fragmented() || !t.is_finite() {
                    return Ok(None);
                }
                let mut moof = None;
                self.each_fragment(cancel, |r| {
                    if moof.is_some() {
                        return;
                    }
                    if let Some(s) = r.decode_s
                        && s <= t
                        && t < s + r.duration_s.unwrap_or(0.0)
                        && range.contains(&r.moof_offset)
                    {
                        moof = Some((r.moof_offset - range.start, r.moof_rank));
                    }
                })?;
                match moof {
                    // Rang retenu à l'indexation : pas de parcours du 1er niveau.
                    Some((at, Some(rank))) if scope == BoxScope::File => Some((vec![rank], at)),
                    Some((at, _)) => self.deepest(scope, &range, at, false, cancel)?,
                    None => None,
                }
            }
        };
        Ok(found.map(|(path, offset)| BoxLocation {
            path,
            place: self.place(&range, offset),
        }))
    }

    /// Place de la boîte à `offset` (relatif à `range`).
    fn place(&self, range: &Range<u64>, offset: u64) -> BoxPlace {
        BoxPlace {
            offset,
            fragment: self
                .fragments_list()
                .locate(range.start.saturating_add(offset)),
        }
    }

    /// Départ d'un parcours du 1er niveau de `scope` vers l'offset `offset` : dernier fragment
    /// rangé qui commence avant lui (portée fichier), sinon le début.
    fn top_start(&self, scope: BoxScope, offset: u64) -> (u64, u32) {
        if scope != BoxScope::File {
            return (0, 0);
        }
        self.fragments_list().seek_offset(offset).unwrap_or((0, 0))
    }

    /// Chemin de la boîte qui contient `offset` (relatif à `range`), et l'offset de cette
    /// boîte : au premier niveau, puis dans ses descendants si `deep`.
    fn deepest(
        &self,
        scope: BoxScope,
        range: &Range<u64>,
        offset: u64,
        deep: bool,
        cancel: &AtomicBool,
    ) -> Result<Option<(Vec<u32>, u64)>, BoxError> {
        let raw = self.raw();
        let limits = self.limits();
        let len = range.end - range.start;
        let heads = BmffBytes::new(raw, cancel);
        let win = Window {
            inner: &heads,
            base: range.start,
            len,
        };
        let mut hit = None;
        let start = self.top_start(scope, offset);
        each_top(&win, start, limits, cancel, |rank, h, st| {
            if h.offset > offset {
                return Ok(false);
            }
            if offset < h.end() {
                hit = Some((rank, found(h, st)));
                return Ok(false);
            }
            Ok(true)
        })
        .map_err(|e| read_err(&heads, &e))?;
        let Some((rank, top)) = hit else {
            return Ok(None);
        };
        let mut path = vec![rank];
        let mut at = top.header.offset;
        if !deep {
            return Ok(Some((path, at)));
        }
        let bytes =
            subtree_bytes(raw, cancel, range, &top, limits).map_err(|e| read_err(&heads, &e))?;
        let win = Window {
            inner: &bytes,
            base: range.start,
            len,
        };
        let mut cur = top;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(BoxError::Cancelled);
            }
            if !has_children(
                &cur.header,
                &cur.state,
                cur.kinds.len(),
                cur.parent(),
                limits,
            ) {
                break;
            }
            let list = children(&win, &cur.header, &cur.state, &cur.kinds, limits)
                .map_err(|e| read_err(&bytes, &e))?;
            let Some((i, (h, st))) = list
                .into_iter()
                .enumerate()
                .find(|(_, (h, _))| h.offset <= offset && offset < h.end())
            else {
                break;
            };
            path.push(u32::try_from(i).unwrap_or(u32::MAX));
            at = h.offset;
            let mut kinds = cur.kinds;
            kinds.push(h.kind);
            cur = Found {
                header: h,
                state: st,
                kinds,
            };
        }
        Ok(Some((path, at)))
    }

    /// Recherche sur toute la portée (en-têtes seulement, jamais la charge d'un `mdat`) des
    /// boîtes de type `kind` (4CC, octets non imprimables en `\xNN`) et, si `with_message`,
    /// que vise un message (un message `Mp4` placé à leur offset) : au plus
    /// [`MAX_SEARCH_HITS`] occurrences comptées, chemins des occurrences `from..from +
    /// SEARCH_PAGE` (ordre du fichier).
    ///
    /// # Errors
    /// [`BoxError`].
    pub fn box_search(
        &self,
        scope: BoxScope,
        kind: Option<&str>,
        with_message: bool,
        from: u32,
        cancel: &AtomicBool,
    ) -> Result<SearchPage, BoxError> {
        let range = self.scope_range(scope)?;
        let raw = self.raw();
        let limits = self.limits();
        let len = range.end - range.start;
        let store = self.index().store();
        let mut marks = MarkCursor {
            buf: VecDeque::new(),
            next: range.start,
            end: range.end,
            done: !with_message,
            cancelled: false,
        };
        let mut page = SearchPage::default();
        let mut failed: Option<BoxError> = None;
        let matches = |abs: u64, h: &BoxHeader, marks: &mut MarkCursor| -> bool {
            if kind.is_some_and(|k| fourcc_text(h.kind) != k) {
                return false;
            }
            !with_message || marks.has(abs, store, cancel)
        };
        let note = |path: &[u32], offset: u64, page: &mut SearchPage| -> Flow {
            if page.total >= MAX_SEARCH_HITS {
                page.capped = true;
                return Flow::Stop;
            }
            if page.total >= from && page.total - from < SEARCH_PAGE {
                page.hits.push(path.to_vec());
                page.places.push(self.place(&range, offset));
            }
            page.total += 1;
            Flow::Go
        };
        let heads = BmffBytes::new(raw, cancel);
        let hw = Window {
            inner: &heads,
            base: range.start,
            len,
        };
        each_top(&hw, (0, 0), limits, cancel, |rank, h, st| {
            let mut path = vec![rank];
            if matches(range.start + h.offset, &h, &mut marks)
                && note(&path, h.offset, &mut page) == Flow::Stop
            {
                return Ok(false);
            }
            let top = found(h, st);
            let bytes = subtree_bytes(raw, cancel, &range, &top, limits)?;
            let win = Window {
                inner: &bytes,
                base: range.start,
                len,
            };
            let flow = walk(&win, &top, &mut path, limits, cancel, &mut |p, h| {
                if matches(range.start + h.offset, h, &mut marks) {
                    note(p, h.offset, &mut page)
                } else {
                    Flow::Go
                }
            });
            match flow {
                Ok(Flow::Go) => Ok(true),
                Ok(Flow::Stop) => Ok(false),
                Err(e) => {
                    failed = Some(read_err(&bytes, &e));
                    Err(e)
                }
            }
        })
        .map_err(|e| failed.take().unwrap_or_else(|| read_err(&heads, &e)))?;
        if marks.cancelled {
            return Err(BoxError::Cancelled);
        }
        Ok(page)
    }
}

/// Fragments `range` par lots de [`BOX_GROUP_COUNT`].
fn by_count(range: Range<u32>) -> Vec<BoxGroup> {
    let mut out = Vec::new();
    let mut first = range.start;
    while first < range.end {
        let count = BOX_GROUP_COUNT.min(range.end - first);
        out.push(BoxGroup {
            index: u32::try_from(out.len()).unwrap_or(u32::MAX),
            kind: GroupKind::Count,
            start_s: None,
            first,
            count,
            fault: None,
            first_rank: None,
            end_rank: None,
        });
        first += count;
    }
    out
}

/// Positions des messages `Mp4` à venir (ordre croissant), lues par lots.
struct MarkCursor {
    buf: VecDeque<u64>,
    /// Position où reprendre la lecture.
    next: u64,
    end: u64,
    /// Plus rien à lire.
    done: bool,
    cancelled: bool,
}

impl MarkCursor {
    /// Un message est placé à `abs` (positions visitées en ordre croissant).
    fn has(&mut self, abs: u64, store: &ma_store::Store, cancel: &AtomicBool) -> bool {
        loop {
            while self.buf.front().is_some_and(|&x| x < abs) {
                self.buf.pop_front();
            }
            if let Some(&x) = self.buf.front() {
                return x == abs;
            }
            if self.done {
                return false;
            }
            if cancel.load(Ordering::Relaxed) {
                self.cancelled = true;
                self.done = true;
                return false;
            }
            let from = self.next.max(abs);
            let got = store
                .mark_offsets(ReadLane::Nav, from..self.end, Family::Mp4, OFFSETS_BATCH)
                .unwrap_or_default();
            self.done = got.len() < OFFSETS_BATCH as usize;
            self.next = got.last().map_or(self.end, |&x| x.saturating_add(1));
            self.buf.extend(got);
        }
    }
}
