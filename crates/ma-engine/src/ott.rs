//! Sources OTT du moteur (M8a) : vues de la table des segments, des événements, des marques de
//! la barre de position, du texte des manifestes, du résumé des variantes et de l'alignement des
//! segments entre variantes ; arbre de structure d'une session de manifeste ; position d'un
//! message dans la table (RPT.POS.01).
//!
//! L'ouverture (manifeste, variante, reconstitution) est dans `engine.rs` ; l'état partagé entre
//! les sessions d'un même manifeste dans `manifest_state.rs`.
//!
//! Bornes : une page de segments ou d'événements fait au plus [`MAX_OTT_PAGE`] lignes ; les
//! marques lisent les événements par pages de [`MARKS_PAGE`] (au plus `MAX_TS_EVENTS` +
//! `MAX_MANIFEST_EVENTS` en tout) ; `ott_marks` prend au plus [`MAX_BUCKETS`] cases.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::ops::Range;
use std::sync::Arc;

use ma_core::{Param, Severity};
use ma_io::NetErrorKind;
use ma_open::ott::{
    OttFormat, OttManifest, OttMedia, RenditionKind, SegmentOrigin, SegmentRow, SegmentState,
    SegmentTable, VariantRef, dash_event_frame, representation_chain,
};
use ma_open::{BmffMedia, MediaFile};
use ma_store::{EventFilter, EventKind, EventRow, EventSource, ReadLane};

use crate::api::{
    AlignmentPage, AlignmentRow, ApiError, BoxPosView, ComputedPage, EventKindName, EventOrder,
    EventPage, EventSourceView, EventView, LineCounts, ManifestCounts, ManifestLine,
    ManifestLineKind, ManifestPos, ManifestRef, ManifestText, NodeKind, NodeState, OttEventBucket,
    OttFormatName, OttMarks, PsiPacketView, RenditionKindName, RenditionSummaryRow, RequestField,
    SegmentBrief, SegmentDetail, SegmentMarkName, SegmentPage, SegmentStateName, SegmentUnit,
    SegmentUnitKind, SegmentView, Structure, StructureNode, UnsupportedReason, VariantSummaryRow,
    VariantsSummary,
};
use crate::convert;
use crate::manifest_state::{ManifestState, variant_of};
use crate::ott_dash::{self, DashState, LazyReps};

/// Lignes au plus d'une page de segments ou d'événements.
pub const MAX_OTT_PAGE: u32 = 500;
/// Cases au plus de `ott_marks`.
pub const MAX_BUCKETS: u32 = 10_000;
/// Événements lus par page pour les marques.
const MARKS_PAGE: u32 = 5_000;
/// Paquets marquants au plus dans le détail d'un segment.
const MAX_DETAIL_PACKETS: usize = 64;
/// Événements au plus dans le détail d'un segment.
const MAX_DETAIL_EVENTS: u32 = 500;
/// Taille d'un paquet TS (rang d'un paquet dans la ressource virtuelle).
const TS_PACKET: u64 = 188;
/// Paquets lus en tête d'un segment pour y trouver PAT et PMT (`segment_detail`) : 192 Kio, de
/// quoi couvrir plusieurs répétitions (au plus 500 ms entre deux PAT, ISO/IEC 13818-1).
const HEAD_PSI_PACKETS: u64 = 1024;
/// Paquets PAT et PMT au plus dans le détail d'un segment (les premiers).
const HEAD_PSI_MAX: usize = 8;

/// Manifeste d'une session (M8a) : état partagé, variante ouverte.
#[derive(Clone)]
pub(crate) struct OttCtx {
    pub state: Arc<ManifestState>,
    /// Variante ou rendu de la session ; `None` : manifeste seul.
    pub which: Option<VariantRef>,
}

impl OttCtx {
    /// La copie locale n'a qu'une partie de ce que la session analyse : ses passes n'en jugent pas le reste.
    /// En DASH, la suite de la Representation dans les Period suivantes en est.
    pub(crate) fn lacks(&self) -> bool {
        let Some(which) = self.which else {
            return false;
        };
        let reps = &self.state.lacking().reps;
        let start = self.state.dash.as_ref().and_then(|d| d.rep(which));
        match (self.state.manifest.dash(), start) {
            (Some(_), _) if reps.is_empty() => false,
            (Some(m), Some(start)) => {
                let (chain, _) = representation_chain(m, start);
                chain.iter().any(|(r, _)| reps.contains(r))
            }
            _ => self.state.lacks(which),
        }
    }
}

/// Refus d'une requête OTT sur une session sans manifeste.
pub(crate) fn not_ott() -> ApiError {
    convert::unsupported(UnsupportedReason::NotOtt)
}

/// Texte d'un paramètre.
pub(crate) fn text_param<'a, K: AsRef<str>>(
    params: &'a [(K, Param)],
    key: &str,
) -> Option<&'a str> {
    params.iter().find_map(|(k, v)| match v {
        Param::Text(t) if k.as_ref() == key => Some(t.as_str()),
        _ => None,
    })
}

/// Entier d'un paramètre.
pub(crate) fn uint_param<K: AsRef<str>>(params: &[(K, Param)], key: &str) -> Option<u64> {
    params.iter().find_map(|(k, v)| match v {
        Param::UInt(n) if k.as_ref() == key => Some(*n),
        Param::Int(n) if k.as_ref() == key => u64::try_from(*n).ok(),
        _ => None,
    })
}

/// Playlist d'un paramètre `playlist` (`master`, `variant:<n>`, `rendition:<n>`).
pub(crate) fn playlist_ref(s: &str) -> Option<ManifestRef> {
    if s == "master" {
        return Some(ManifestRef::Master);
    }
    if let Some(n) = s.strip_prefix("variant:") {
        return n
            .parse()
            .ok()
            .map(|variant| ManifestRef::Variant { variant });
    }
    s.strip_prefix("rendition:")
        .and_then(|n| n.parse().ok())
        .map(|rendition| ManifestRef::Rendition { rendition })
}

/// Clé d'une playlist (celle des paramètres `playlist` et des textes du manifeste).
pub(crate) fn playlist_key(r: ManifestRef) -> String {
    match r {
        ManifestRef::Master => "master".to_owned(),
        ManifestRef::Variant { variant } => format!("variant:{variant}"),
        ManifestRef::Rendition { rendition } => format!("rendition:{rendition}"),
    }
}

/// Playlist et ligne d'un message de manifeste (paramètres `playlist` et `line`).
fn manifest_line<K: AsRef<str>>(params: &[(K, Param)]) -> Option<(ManifestRef, u32)> {
    let playlist = playlist_ref(text_param(params, "playlist")?)?;
    let line = u32::try_from(uint_param(params, "line")?).ok()?;
    Some((playlist, line))
}

/// Position d'un message de manifeste (RPT.POS.01) ; dans un MPD, avec son élément (paramètre
/// `path`, RPT.POS.02).
pub(crate) fn message_manifest_pos<K: AsRef<str>>(params: &[(K, Param)]) -> Option<ManifestPos> {
    let (playlist, line) = manifest_line(params)?;
    Some(ManifestPos {
        playlist,
        line,
        path: text_param(params, "path").map(str::to_owned),
    })
}

/// Segment de la table de la variante ouverte qui porte un message (RPT.POS.01) : par sa
/// position, sinon par ses paramètres `segment` et `number` (séquence), vérifiés contre la
/// table ; un message d'une autre variante n'a pas de segment. DASH : [`ott_dash::OpenReps`].
pub(crate) fn message_segment(
    media: &dyn MediaFile,
    dash: &LazyReps,
    params: &[(String, Param)],
    offset: Option<u64>,
) -> Option<u32> {
    // fMP4 local (M8b) : le fragment qui contient la position. Fragment ouvert seul (Tâche 19) :
    // aucun segment (pas de table des segments à l'écran), position absolue.
    if let Some(b) = crate::bmff::local_fragments(media) {
        if matches!(crate::bmff::kind_of(media), ma_open::BmffKind::Fragment) {
            return None;
        }
        return b.fragments().locate(offset?);
    }
    let ott = media.ott()?;
    let table = ott.table.as_ref()?;
    if let Some(o) = offset {
        return table.locate(o);
    }
    named_segment(media, ott, table, dash, params)
}

/// Ligne de la table ouverte que désigne un message sans position d'octet ; `None` s'il est d'une
/// autre playlist. Règle commune au rapport et au compte des lignes. DASH : [`ott_dash::OpenReps`].
/// HLS : la playlist du message est sa `variant`, sinon sa `playlist` (un rendu) ; sans l'une ni
/// l'autre, il vient de la table ouverte.
fn named_segment<K: AsRef<str>>(
    media: &dyn MediaFile,
    ott: &OttMedia,
    table: &SegmentTable,
    dash: &LazyReps,
    params: &[(K, Param)],
) -> Option<u32> {
    let m = &ott.manifest;
    if m.dash().is_some() {
        return dash.get(media)?.segment(table, params);
    }
    let segment = uint_param(params, "segment")?;
    let from = if let Some(v) = uint_param(params, "variant") {
        Some(VariantRef::Variant(u32::try_from(v).ok()?))
    } else if let Some(p) = text_param(params, "playlist") {
        match playlist_ref(p)? {
            ManifestRef::Master => return None,
            ManifestRef::Variant { variant } => Some(VariantRef::Variant(variant)),
            ManifestRef::Rendition { rendition } => Some(VariantRef::Rendition(rendition)),
        }
    } else {
        None
    };
    if let Some(from) = from
        && Some(from) != ott.variant
    {
        // Playlist citée plusieurs fois : contrôlée une seule, sous la 1re qui la cite.
        let (a, b) = (m.playlist(from)?, m.playlist(ott.variant?)?);
        if !Arc::ptr_eq(&a, &b) {
            return None;
        }
    }
    match uint_param(params, "number") {
        Some(seq) => table.seq_index(seq),
        None => u32::try_from(segment).ok().filter(|&s| s < table.len()),
    }
}

/// Erreurs et avertissements du contrôle par ligne de la table ouverte, en une passe des messages.
fn row_counts(
    state: &ManifestState,
    media: &dyn MediaFile,
    ott: &OttMedia,
    table: &SegmentTable,
) -> HashMap<u32, (u64, u64)> {
    let dash = LazyReps::default();
    state.fold(HashMap::new(), |out, m| {
        if m.severity == Severity::Info {
            return;
        }
        if let Some(i) = named_segment(media, ott, table, &dash, &m.params) {
            let c: &mut (u64, u64) = out.entry(i).or_default();
            if m.severity == Severity::Error {
                c.0 += 1;
            } else {
                c.1 += 1;
            }
        }
    })
}

/// Boîte d'un message MP4 (MP4.CHECK.01) : son paramètre de contexte `box` (chemin, non vide)
/// et sa position ; l'offset est relatif au début du segment `segment` de la table de la
/// variante ouverte s'il y en a un (le segment lui-même reste `ReportRow::segment`, F25).
pub(crate) fn message_box_pos(
    media: &dyn MediaFile,
    params: &[(String, Param)],
    offset: Option<u64>,
    segment: Option<u32>,
) -> Option<BoxPosView> {
    let path = text_param(params, "box").filter(|p| !p.is_empty())?;
    let offset = offset?;
    let (start, unit) = match segment {
        // fMP4 local (M8b) : relatif au début du fragment ; son numéro comme dans la table des
        // segments (`fragment_segments`).
        Some(s) => {
            if let Some(b) = crate::bmff::local_fragments(media) {
                let r = b.fragment_row(s)?;
                let number = r.sequence.map_or(u64::from(r.index), u64::from);
                (
                    r.range.start,
                    Some(SegmentUnit {
                        kind: SegmentUnitKind::Fragment,
                        number,
                        period: None,
                    }),
                )
            } else {
                let ott = media.ott()?;
                let row = ott.table.as_ref()?.rows(s, 1).first()?.clone();
                (
                    row.virt.start,
                    Some(SegmentUnit {
                        kind: SegmentUnitKind::Segment,
                        number: ott_dash::shown_number(&row),
                        period: row.dash.map(|d| d.period),
                    }),
                )
            }
        }
        None => (0, None),
    };
    Some(BoxPosView {
        path: path.to_owned(),
        offset: offset.saturating_sub(start),
        unit,
    })
}

/// Programme dont `video` est la vidéo par défaut.
fn program_of(media: &dyn MediaFile, video: u32) -> Option<u16> {
    let (ts, _) = media.ts_structure()?;
    ts.programs
        .iter()
        .map(|p| p.number)
        .find(|&p| media.reference_video(p) == Some(video))
}

/// Piste montrée : `video`, sinon la 1re vidéo.
pub(crate) fn shown_video(media: &dyn MediaFile, video: Option<u32>) -> Option<u32> {
    video.or_else(|| media.videos().first().map(|t| t.id))
}

/// 1re image (ordre de décodage) de `video` qui commence dans `virt`.
fn first_frame_in(
    media: &dyn MediaFile,
    video: u32,
    program: u16,
    virt: &Range<u64>,
) -> Result<Option<u32>, ApiError> {
    if virt.is_empty() {
        return Ok(None);
    }
    let store = |e: &ma_store::StoreError| convert::store_error(e);
    let at = media.frame_at(program, virt.start).map_err(|e| store(&e))?;
    let candidate = match at {
        Some(d) => {
            let starts = media.frame_info(video, d).map_err(|e| store(&e))?;
            match starts {
                Some(f) if f.offset >= virt.start => Some(d),
                _ => d.checked_add(1),
            }
        }
        None => Some(0),
    };
    let Some(d) = candidate else {
        return Ok(None);
    };
    match media.frame_info(video, d).map_err(|e| store(&e))? {
        Some(f) if f.offset >= virt.start && f.offset < virt.end => Ok(Some(d)),
        _ => Ok(None),
    }
}

/// Images (ordre de décodage) de `video` qui commencent dans `virt`, de la 1re à celle du segment
/// suivant ; `None` si aucune n'est encore publiée. `program` : celui de la vidéo dans un TS.
fn frames_in(
    media: &dyn MediaFile,
    video: u32,
    program: Option<u16>,
    virt: &Range<u64>,
) -> Result<Option<Range<u32>>, ApiError> {
    if virt.is_empty() {
        return Ok(None);
    }
    if let Some(b) = media.bmff() {
        return bmff_frames_in(media, b, video, virt);
    }
    let Some(program) = program else {
        return Ok(None);
    };
    let Some(first) = first_frame_in(media, video, program, virt)? else {
        return Ok(None);
    };
    // Fin pas encore indexée : la 1re image est connue, pas les autres.
    let next = media.frame_at(program, virt.end).ok().flatten();
    let end = next.map_or(first, |next| {
        match media.frame_info(video, next).ok().flatten() {
            Some(i) if i.offset >= virt.end => next,
            _ => next.saturating_add(1),
        }
    });
    Ok(Some(first..end.max(first)))
}

/// [`frames_in`] d'un MP4 fragmenté : par la liste des fragments, qui porte la 1re image de la 1re
/// vidéo ; une autre vidéo, ou une liste arrêtée à sa borne, par la position des images.
pub(crate) fn bmff_frames_in(
    media: &dyn MediaFile,
    b: &BmffMedia,
    video: u32,
    virt: &Range<u64>,
) -> Result<Option<Range<u32>>, ApiError> {
    let published = media.index_source(video).map_or(0, |s| s.len());
    let list = b.fragments();
    let listed = list.len() < list.cap() && media.videos().first().is_some_and(|v| v.id == video);
    let (first, end) = if listed {
        // Un fragment est listé avant que ses images soient publiées.
        let Some(first) = list.first_frame_in(virt).filter(|&f| f < published) else {
            return Ok(None);
        };
        (first, list.first_frame_in(&(virt.end..u64::MAX)))
    } else {
        // Images qui commencent avant `at` : leurs positions croissent d'un fragment à l'autre.
        let before = |at: u64| -> Result<u32, ApiError> {
            let (mut lo, mut hi) = (0, published);
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                let info = media
                    .frame_info(video, mid)
                    .map_err(|e| convert::store_error(&e))?;
                if info.is_some_and(|i| i.offset < at) {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            Ok(lo)
        };
        (before(virt.start)?, Some(before(virt.end)?))
    };
    let end = end.unwrap_or(published);
    Ok((first < end).then_some(first..end))
}

/// Table de la variante ouverte.
fn table_of(media: &dyn MediaFile) -> Result<Arc<SegmentTable>, ApiError> {
    media
        .ott()
        .and_then(|o| o.table.clone())
        .ok_or_else(not_ott)
}

/// `gap` : absent déclaré par la playlist (`EXT-X-GAP`), jamais demandé.
fn state_name(s: &SegmentState, gap: bool) -> (SegmentStateName, Option<String>) {
    match s {
        SegmentState::Unread => (SegmentStateName::Unread, None),
        SegmentState::Cached => (SegmentStateName::Cached, None),
        SegmentState::Read => (SegmentStateName::Read, None),
        SegmentState::Missing { .. } if gap => (SegmentStateName::Missing, Some("gap".into())),
        SegmentState::Missing { kind } => {
            (SegmentStateName::Missing, Some(convert::net_short(kind)))
        }
    }
}

fn marks(r: &SegmentRow) -> Vec<SegmentMarkName> {
    let mut out = Vec::new();
    if r.marks.discontinuity {
        out.push(SegmentMarkName::Discontinuity);
    }
    if r.marks.init_change {
        out.push(SegmentMarkName::InitChange);
    }
    if r.marks.period_change {
        out.push(SegmentMarkName::PeriodChange);
    }
    if r.marks.after_missing {
        out.push(SegmentMarkName::AfterMissing);
    }
    out
}

/// `lacks` : une partie n'est pas dans la copie locale.
fn led(errors: u64, warnings: u64, indexed: bool, lacks: bool) -> NodeState {
    if errors > 0 {
        NodeState::Error
    } else if warnings > 0 {
        NodeState::Warning
    } else if !indexed {
        NodeState::Pending
    } else if lacks {
        NodeState::Partial
    } else {
        NodeState::Ok
    }
}

/// `n`, dont une partie n'est pas dans la copie locale si `lacks` : jamais « sans faute ».
pub(crate) fn partial(mut n: StructureNode, lacks: bool) -> StructureNode {
    if lacks && n.state == NodeState::Ok {
        n.state = NodeState::Partial;
    }
    n
}

/// Événements d'octets dans `virt` et de manifeste du segment `index`.
fn filter_of(index: u32, virt: &Range<u64>) -> EventFilter {
    EventFilter {
        segment: index,
        bytes: virt.clone(),
    }
}

/// Page de la table des segments (`Engine::segments`, SEG.TABLE.01).
///
/// # Errors
/// `Unsupported { NotOtt }` (pas de table), erreurs de la base.
pub(crate) fn segments(
    media: &dyn MediaFile,
    state: Option<&ManifestState>,
    video: Option<u32>,
    from: u32,
    count: u32,
    cancel: &dyn Fn() -> bool,
) -> Result<SegmentPage, ApiError> {
    let table = table_of(media)?;
    let store = media.store();
    let indexed = media.progress().complete;
    let video = shown_video(media, video);
    let program = video.and_then(|v| program_of(media, v));
    let se = |e: ma_store::StoreError| convert::store_error(&e);
    let control = state
        .zip(media.ott())
        .map(|(s, ott)| row_counts(s, media, ott, &table))
        .unwrap_or_default();
    let mut rows = Vec::new();
    for r in table.rows(from, count.min(MAX_OTT_PAGE)) {
        if cancel() {
            return Err(ApiError::Cancelled);
        }
        let frames = match video {
            Some(v) => frames_in(media, v, program, &r.virt)?,
            None => None,
        };
        let first_frame = frames.as_ref().map(|f| f.start);
        let (mut errors, mut warnings) = store
            .span_counts(ReadLane::Query, r.virt.clone(), frames)
            .map_err(se)?;
        let (e, w) = control.get(&r.index).copied().unwrap_or_default();
        errors += e;
        warnings += w;
        let events = store
            .event_count(ReadLane::Query, Some(filter_of(r.index, &r.virt)))
            .map_err(se)?;
        // Les événements du MPD seuls : aucun octet.
        let manifest_events = match r.dash {
            Some(_) if events > 0 => {
                let own = store
                    .event_count(ReadLane::Query, Some(filter_of(r.index, &(0..0))))
                    .map_err(se)?;
                Some(u32::try_from(own).unwrap_or(u32::MAX))
            }
            _ => None,
        };
        let lacks = !r.gap
            && matches!(
                &r.state,
                SegmentState::Missing {
                    kind: NetErrorKind::NotCopied(_)
                }
            );
        let (state_name, error) = state_name(&r.state, r.gap);
        let (period, number, time) = ott_dash::place(r.dash);
        rows.push(SegmentView {
            index: r.index,
            seq: r.seq,
            uri: r.uri.clone(),
            reconstructed: r.origin == SegmentOrigin::Reconstructed,
            start_s: r.declared_start,
            duration_s: r.declared_duration,
            measured: false,
            size: (!r.virt.is_empty()).then(|| r.virt.end - r.virt.start),
            state: state_name,
            error,
            led: led(errors, warnings, indexed, lacks),
            errors,
            warnings,
            events: u32::try_from(events).unwrap_or(u32::MAX),
            first_frame,
            marks: marks(&r),
            origin: Some(ott_dash::origin_name(r.origin)),
            period,
            number,
            time,
            manifest_events,
        });
    }
    Ok(SegmentPage {
        total: table.len(),
        rows,
        tallies: ott_dash::tallies(&table),
    })
}

fn kind_name(k: EventKind) -> EventKindName {
    match k {
        EventKind::Id3 => EventKindName::Id3,
        EventKind::Scte35Section => EventKindName::Scte35Section,
        EventKind::HlsDateRange => EventKindName::HlsDateRange,
        EventKind::HlsCue => EventKindName::HlsCue,
        EventKind::Emsg => EventKindName::Emsg,
        EventKind::Emib => EventKindName::Emib,
        EventKind::DashEvent => EventKindName::DashEvent,
    }
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}

/// Piste montrée et son programme (TS), qui situent les événements sur les images.
#[derive(Clone, Copy)]
struct Shown {
    video: Option<u32>,
    program: Option<u16>,
}

impl Shown {
    fn of(media: &dyn MediaFile, video: Option<u32>) -> Shown {
        let video = shown_video(media, video);
        Shown {
            video,
            program: video.and_then(|v| program_of(media, v)),
        }
    }
}

/// Image d'un événement d'octets (F12) : TS (ID3, SCTE-35), celle qui commence au plus tard à
/// son octet ; MP4 (`emsg`, `emib`), celle de l'alignement qui porte son instant dans sa période
/// (l'`emsg` précède son `moof` : son octet tomberait dans le fragment précédent), aucune s'il
/// n'est pas placé. `Event` d'un MPD : celle affichée à son instant (`dash_event_frame`).
fn event_frame(media: &dyn MediaFile, shown: Shown, e: &EventRow) -> Option<u32> {
    if e.kind == EventKind::DashEvent {
        return dash_event_frame(media, shown.video?, e).ok().flatten();
    }
    let EventSource::Bytes { offset, seg, .. } = e.source else {
        return None;
    };
    match e.kind {
        EventKind::Emsg | EventKind::Emib => {
            let time = e.pts.filter(|_| e.placed)?;
            media.frame_at_time(shown.video?, seg, time).ok().flatten()
        }
        EventKind::Id3
        | EventKind::Scte35Section
        | EventKind::HlsDateRange
        | EventKind::HlsCue
        | EventKind::DashEvent => media.frame_at(shown.program?, offset).ok().flatten(),
    }
}

/// Vue d'un événement : segment par l'octet (événement d'octets), image ([`event_frame`]).
fn event_view(
    media: &dyn MediaFile,
    table: Option<&SegmentTable>,
    shown: Shown,
    e: EventRow,
) -> EventView {
    let frame = event_frame(media, shown, &e);
    let (source, segment, frame, time_s) = match e.source {
        EventSource::Bytes { offset, track, .. } => (
            EventSourceView::Bytes { offset, track },
            table.and_then(|t| t.locate(offset)),
            frame,
            #[allow(clippy::cast_precision_loss)] // instant affiché
            e.pts.map(|p| p as f64 / 90_000.0),
        ),
        EventSource::ManifestLine { line } => (
            EventSourceView::Manifest { line },
            e.segment,
            None,
            e.time_s,
        ),
        EventSource::DashEvent {
            period,
            stream,
            event,
            line,
        } => (
            EventSourceView::DashEvent {
                period,
                stream,
                event,
                line,
                path: media
                    .ott()
                    .and_then(|o| ott_dash::event_path(o.manifest.dash()?, period, stream, event)),
            },
            e.segment,
            frame,
            e.time_s,
        ),
    };
    EventView {
        seq: e.seq,
        kind: kind_name(e.kind),
        source,
        segment,
        frame,
        time_s,
        duration_s: e.duration_s,
        scheme: e.scheme,
        value: e.value,
        id: e.id,
        payload_hex: hex(&e.payload),
        placed: e.placed,
        timescale: e.timescale,
    }
}

/// Page des événements (`Engine::events`, SEG.EVENT.01, SEG.EVENT.02).
///
/// # Errors
/// `InvalidRequest { segment }` (segment absent de la table), erreurs de la base.
pub(crate) fn events(
    media: &dyn MediaFile,
    video: Option<u32>,
    (from, count): (u64, u32),
    segment: Option<u32>,
    (order, at_seq): (EventOrder, Option<u64>),
) -> Result<EventPage, ApiError> {
    let table = media.ott().and_then(|o| o.table.clone());
    let filter = match segment {
        None => None,
        // fMP4 local (M8b) : événements d'octets du fragment.
        Some(i) if table.is_none() && crate::bmff::local_fragments(media).is_some() => {
            let row = crate::bmff::local_fragments(media)
                .and_then(|b| b.fragment_row(i))
                .ok_or(ApiError::InvalidRequest {
                    field: RequestField::Segment,
                })?;
            Some(EventFilter {
                segment: u32::MAX,
                bytes: row.range,
            })
        }
        Some(i) => {
            let t = table.as_ref().ok_or_else(not_ott)?;
            let row = t
                .rows(i, 1)
                .into_iter()
                .next()
                .ok_or(ApiError::InvalidRequest {
                    field: RequestField::Segment,
                })?;
            Some(filter_of(i, &row.virt))
        }
    };
    let store = media.store();
    let se = |e: ma_store::StoreError| convert::store_error(&e);
    let total = store
        .event_count(ReadLane::Query, filter.clone())
        .map_err(se)?;
    let shown = Shown::of(media, video);
    let count = count.min(MAX_OTT_PAGE);
    let (rows, first) = match order {
        EventOrder::Seq => (
            store
                .events(ReadLane::Query, from, count, filter)
                .map_err(se)?,
            None,
        ),
        // Par temps (Tâche 19) : `from` est un rang ; `at_seq`, la page de cet événement.
        EventOrder::Time => {
            let start = match at_seq {
                Some(seq) => store
                    .event_time_rank(ReadLane::Query, seq, filter.clone())
                    .map_err(se)?,
                None => Some(from.max(1)),
            };
            match start {
                Some(rank) => (
                    store
                        .events_by_time(ReadLane::Query, rank, count, filter)
                        .map_err(se)?,
                    at_seq.map(|_| rank),
                ),
                None => (Vec::new(), None),
            }
        }
    };
    let rows = rows
        .into_iter()
        .map(|e| event_view(media, table.as_deref(), shown, e))
        .collect();
    Ok(EventPage {
        total,
        rows,
        from: first,
    })
}

/// Événements d'octets placés dans `bytes` (ressource), `limit` au plus (boîte `emsg` d'un MP4,
/// M8b).
///
/// # Errors
/// Erreurs de la base.
pub(crate) fn events_in(
    media: &dyn MediaFile,
    video: Option<u32>,
    bytes: std::ops::Range<u64>,
    limit: u32,
) -> Result<Vec<EventView>, ApiError> {
    let table = media.ott().and_then(|o| o.table.clone());
    let shown = Shown::of(media, video);
    let filter = EventFilter {
        segment: u32::MAX,
        bytes,
    };
    Ok(media
        .store()
        .events(ReadLane::Query, 1, limit, Some(filter))
        .map_err(|e| convert::store_error(&e))?
        .into_iter()
        .map(|e| event_view(media, table.as_deref(), shown, e))
        .collect())
}

/// Détail d'un segment (`Engine::segment_detail`) : paquets des événements d'octets (les 64
/// premiers) et événements.
///
/// # Errors
/// `Unsupported { NotOtt }`, `InvalidRequest { segment }`, erreurs de la base.
pub(crate) fn segment_detail(
    media: &dyn MediaFile,
    video: Option<u32>,
    segment: u32,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<SegmentDetail, ApiError> {
    // fMP4 local (M8b) : un fragment, sans paquet ; ses boîtes de premier niveau.
    if crate::bmff::local_fragments(media).is_some() {
        let page = events(
            media,
            video,
            (1, MAX_DETAIL_EVENTS),
            Some(segment),
            (EventOrder::Seq, None),
        )?;
        let boxes = crate::bmff::segment_boxes(media, segment, cancel)?;
        return Ok(SegmentDetail {
            index: segment,
            psi: Vec::new(),
            events: page.rows,
            boxes,
        });
    }
    let table = table_of(media)?;
    let page = events(
        media,
        video,
        (1, MAX_DETAIL_EVENTS),
        Some(segment),
        (EventOrder::Seq, None),
    )?;
    // PAT et PMT en tête du segment d'abord (brief : « PAT/PMT en tête »), puis les paquets
    // des événements ; 64 paquets marquants au plus.
    let mut psi = table
        .rows(segment, 1)
        .first()
        .map(|r| head_psi(media, &r.virt))
        .unwrap_or_default();
    let events_psi = page.rows.iter().filter_map(|e| match e.source {
        // Paquets TS seulement (un événement MP4 n'est pas dans un paquet).
        EventSourceView::Bytes { .. }
            if matches!(e.kind, EventKindName::Emsg | EventKindName::Emib) =>
        {
            None
        }
        EventSourceView::Bytes { offset, track } => Some(PsiPacketView {
            offset,
            packet: offset / TS_PACKET,
            pid: track,
            table: match e.kind {
                EventKindName::Id3 => "ID3",
                _ => "SCTE-35",
            }
            .to_owned(),
            version: None,
        }),
        EventSourceView::Manifest { .. } | EventSourceView::DashEvent { .. } => None,
    });
    psi.extend(events_psi);
    psi.truncate(MAX_DETAIL_PACKETS);
    // Variante fMP4 (M8b) : premier niveau des boîtes du segment.
    let boxes = match media.bmff() {
        Some(_) => crate::bmff::segment_boxes(media, segment, cancel)?,
        None => None,
    };
    Ok(SegmentDetail {
        index: segment,
        psi,
        events: page.rows,
        boxes,
    })
}

/// Paquets d'une PAT ou d'une PMT qui commencent une section ([`HEAD_PSI_MAX`] au plus), dans
/// les [`HEAD_PSI_PACKETS`] premiers paquets du segment `virt` (octets lus par `MediaFile::read_bytes`, bornés) ; aucun
/// si le format ne donne pas ses octets ou si la lecture échoue.
fn head_psi(media: &dyn MediaFile, virt: &Range<u64>) -> Vec<PsiPacketView> {
    let len = (virt.end.saturating_sub(virt.start)).min(HEAD_PSI_PACKETS * TS_PACKET);
    let len = len - len % TS_PACKET;
    let Ok(n) = usize::try_from(len) else {
        return Vec::new();
    };
    let mut buf = vec![0u8; n];
    if !matches!(media.read_bytes(virt.start, &mut buf), Some(Ok(()))) {
        return Vec::new();
    }
    let pmts: Vec<u16> = media
        .ts_structure()
        .map(|(s, _)| s.programs.iter().map(|p| p.pmt_pid).collect())
        .unwrap_or_default();
    let mut out = Vec::new();
    for (k, p) in buf.as_chunks::<188>().0.iter().enumerate() {
        if p[0] != 0x47 || p[1] & 0x40 == 0 {
            continue;
        }
        let pid = (u16::from(p[1] & 0x1F) << 8) | u16::from(p[2]);
        let table = match pid {
            0 => "PAT",
            _ if pmts.contains(&pid) => "PMT",
            _ => continue,
        };
        // Charge utile : après le champ d'adaptation, puis le pointeur de section.
        let start = match (p[3] >> 4) & 0x3 {
            1 => 4,
            3 => 5 + usize::from(p[4]),
            _ => continue,
        };
        let version = p
            .get(start)
            .and_then(|&ptr| p.get(start + 1 + usize::from(ptr) + 5))
            .map(|b| (b >> 1) & 0x1F);
        let offset = virt.start + (k as u64) * TS_PACKET;
        out.push(PsiPacketView {
            offset,
            packet: offset / TS_PACKET,
            pid: u32::from(pid),
            table: table.to_owned(),
            version,
        });
        if out.len() >= HEAD_PSI_MAX {
            break;
        }
    }
    out
}

/// Marques de la barre de position (`Engine::ott_marks`).
///
/// # Errors
/// `Unsupported { NotOtt }`, `InvalidRequest { buckets }`, erreurs de la base.
pub(crate) fn ott_marks(
    media: &dyn MediaFile,
    buckets: u32,
    cancel: &dyn Fn() -> bool,
) -> Result<OttMarks, ApiError> {
    if buckets == 0 || buckets > MAX_BUCKETS {
        return Err(ApiError::InvalidRequest {
            field: RequestField::Buckets,
        });
    }
    let table = table_of(media)?;
    let total = table.total_len();
    #[allow(clippy::cast_precision_loss)] // fraction d'une barre de quelques milliers de points
    let fraction = |o: u64| {
        if total == 0 {
            0.0
        } else {
            (o as f64 / total as f64).clamp(0.0, 1.0)
        }
    };
    let rows = table.rows(0, table.len());
    let boundaries = rows
        .iter()
        .skip(1)
        .map(|r| fraction(r.virt.start))
        .collect();
    let periods = ott_dash::period_marks(&rows, fraction);
    let mut reconstructed: Vec<(f64, f64)> = Vec::new();
    for r in rows
        .iter()
        .filter(|r| r.origin == SegmentOrigin::Reconstructed)
    {
        let (a, b) = (fraction(r.virt.start), fraction(r.virt.end));
        match reconstructed.last_mut() {
            Some(last) if (last.1 - a).abs() < f64::EPSILON => last.1 = b,
            _ => reconstructed.push((a, b)),
        }
    }
    let store = media.store();
    let video = shown_video(media, None);
    let mut cases: BTreeMap<u32, OttEventBucket> = BTreeMap::new();
    let mut from = 1u64;
    loop {
        if cancel() {
            return Err(ApiError::Cancelled);
        }
        let page = store
            .events(ReadLane::Query, from, MARKS_PAGE, None)
            .map_err(|e| convert::store_error(&e))?;
        let Some(last) = page.last().map(|e| e.seq) else {
            break;
        };
        let segment_start = |e: &EventRow| {
            let row = rows.get(e.segment? as usize)?;
            Some(row.virt.start)
        };
        for e in &page {
            let (offset, manifest) = match e.source {
                EventSource::Bytes { offset, .. } => (Some(offset), false),
                EventSource::ManifestLine { .. } => (segment_start(e), true),
                // À son image, une fois indexée.
                EventSource::DashEvent { .. } => {
                    if cancel() {
                        return Err(ApiError::Cancelled);
                    }
                    let image = video.and_then(|v| {
                        let d = dash_event_frame(media, v, e).ok().flatten()?;
                        Some(media.frame_info(v, d).ok().flatten()?.offset)
                    });
                    (image.or_else(|| segment_start(e)), true)
                }
            };
            let Some(offset) = offset else {
                continue;
            };
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                clippy::cast_precision_loss
            )] // fraction dans [0, 1] × buckets ≤ 10 000
            let key = (fraction(offset) * f64::from(buckets)).round() as u32;
            let b = cases.entry(key).or_insert(OttEventBucket {
                fraction: f64::from(key) / f64::from(buckets),
                count: 0,
                seq: e.seq,
                manifest: false,
            });
            b.count += 1;
            b.manifest |= manifest;
            b.seq = b.seq.min(e.seq);
        }
        if page.len() < MARKS_PAGE as usize {
            break;
        }
        from = last + 1;
    }
    Ok(OttMarks {
        boundaries,
        events: cases.into_values().collect(),
        reconstructed,
        periods,
    })
}

/// Segment d'une image (`FrameData.segment`, SEG.TABLE.03).
pub(crate) fn frame_segment(
    media: &dyn MediaFile,
    video: u32,
    decode_idx: u32,
) -> Option<SegmentBrief> {
    let table = media.ott()?.table.clone()?;
    let info = media.frame_info(video, decode_idx).ok()??;
    let index = table.locate(info.offset)?;
    let row = table.rows(index, 1).into_iter().next()?;
    let (period, number, time) = ott_dash::place(row.dash);
    Some(SegmentBrief {
        index,
        seq: row.seq,
        uri: row.uri,
        period,
        number,
        time,
    })
}

/// Événements actifs pour une image (SEG.EVENT.01, SEG.EVENT.02, MP4.EVENT.01) : ceux des
/// unités rendues par l'alignement de l'image (MP4 : par le rang de leur unité de la
/// pseudo-piste `EMSG_TRACK` ; TS : par l'octet ; unités triées et dédoublonnées), puis ceux du
/// manifeste de son segment (variante OTT) ; au plus [`MAX_DETAIL_EVENTS`] en tout (en SQL et
/// sur toute la boucle), sans doublon de `seq` ; `None` sans événement. MP4 seul (`mp4`) : seules
/// les unités de la pseudo-piste sont cherchées (aucune requête si l'image n'en a pas, donc si
/// le fichier n'a aucun événement placé).
pub(crate) fn frame_events(
    media: &dyn MediaFile,
    video: u32,
    decode_idx: u32,
    segment: Option<u32>,
) -> Option<Vec<EventView>> {
    let table = media.ott().and_then(|o| o.table.clone());
    let mp4 = table.is_none() && matches!(media.format(), ma_open::FormatKind::Bmff(_));
    let shown = Shown::of(media, Some(video));
    let store = media.store();
    let info = media.frame_info(video, decode_idx).ok()??;
    let cap = MAX_DETAIL_EVENTS as usize;
    let mut rows: Vec<EventRow> = Vec::new();
    if let Ok(a) = media.alignment(video, info.entry.pres_idx) {
        let units = a.tracks.iter().flat_map(|t| t.units.iter());
        let mut by_unit: Vec<u64> = units
            .clone()
            .filter(|u| u.pid == ma_open::EMSG_TRACK)
            .map(|u| u.seq)
            .collect();
        by_unit.sort_unstable();
        by_unit.dedup();
        if let Ok(r) = store.events_of_units(ReadLane::Query, &by_unit, cap) {
            rows.extend(r);
        }
        if !mp4 {
            let mut by_offset: Vec<(u32, u64)> = units.map(|u| (u.pid, u.offset)).collect();
            by_offset.sort_unstable();
            by_offset.dedup();
            if let Ok(r) =
                store.events_at_most(ReadLane::Query, &by_offset, cap.saturating_sub(rows.len()))
            {
                rows.extend(r);
            }
        }
    }
    let mut seen: HashSet<u64> = HashSet::new();
    rows.retain(|e| seen.insert(e.seq));
    let mut out: Vec<EventView> = rows
        .into_iter()
        .map(|e| event_view(media, table.as_deref(), shown, e))
        .collect();
    if out.len() < cap
        && let (Some(s), Some(t)) = (segment, table.as_deref())
        && let Some(row) = t.rows(s, 1).into_iter().next()
        && let Ok(rows) = store.events(
            ReadLane::Query,
            1,
            MAX_DETAIL_EVENTS,
            Some(filter_of(s, &row.virt)),
        )
    {
        let left = cap - out.len();
        out.extend(
            rows.into_iter()
                .filter(|e| !matches!(e.source, EventSource::Bytes { .. }))
                .filter(|e| seen.insert(e.seq))
                .take(left)
                .map(|e| event_view(media, Some(t), shown, e)),
        );
    }
    (!out.is_empty()).then_some(out)
}

/// Messages du contrôle par ligne de la playlist `playlist` : (erreurs, avertissements, infos).
fn line_counts(state: &ManifestState, playlist: ManifestRef) -> BTreeMap<u32, (u32, u32, u32)> {
    let key = playlist_key(playlist);
    let mut per_line: BTreeMap<u32, (u32, u32, u32)> = BTreeMap::new();
    for msg in &state.messages() {
        if let Some((_, line)) = manifest_line(&msg.params).filter(|(p, _)| playlist_key(*p) == key)
        {
            let c = per_line.entry(line).or_default();
            match msg.severity {
                Severity::Error => c.0 += 1,
                Severity::Warning => c.1 += 1,
                Severity::Info => c.2 += 1,
            }
        }
    }
    per_line
}

/// Messages par ligne d'une playlist (`Engine::manifest_counts`).
///
/// # Errors
/// Ceux de [`manifest_text`].
pub(crate) fn manifest_counts(
    state: &ManifestState,
    playlist: ManifestRef,
) -> Result<ManifestCounts, ApiError> {
    let (_, key) = text_key(&state.manifest, playlist)?;
    if state.manifest.text(&key).is_none() {
        return Err(ApiError::InvalidRequest {
            field: RequestField::Playlist,
        });
    }
    let lines = line_counts(state, playlist)
        .into_iter()
        .map(|(line, (errors, warnings, infos))| LineCounts {
            line,
            errors,
            warnings,
            infos,
        })
        .collect();
    Ok(ManifestCounts { lines })
}

/// Texte d'une playlist, avec les lignes des segments reconstitués à leur place
/// (`Engine::manifest_text`, HLS.RECON.07).
///
/// # Errors
/// `InvalidRequest { playlist }` : playlist absente ou non lue.
pub(crate) fn manifest_text(
    state: &ManifestState,
    playlist: ManifestRef,
    original: bool,
) -> Result<ManifestText, ApiError> {
    let m = &state.manifest;
    let bad = || ApiError::InvalidRequest {
        field: RequestField::Playlist,
    };
    let (uri, key) = text_key(m, playlist)?;
    // Le texte montré est toujours celui que le serveur a donné, copie locale comprise.
    if original {
        return Err(bad());
    }
    let has_original = Some(false);
    let text: Arc<str> = m.text(&key).ok_or_else(bad)?.clone();
    let per_line = line_counts(state, playlist);
    let original: Vec<&str> = text.lines().collect();
    let recon = match playlist {
        ManifestRef::Variant { variant } => state.reconstructed_of(variant),
        _ => None,
    };
    let line_of = |k: usize, t: &str| {
        let n = u32::try_from(k + 1).unwrap_or(u32::MAX);
        let (errors, warnings, infos) = per_line.get(&n).copied().unwrap_or_default();
        ManifestLine {
            kind: ManifestLineKind::Original { line: n },
            // Texte reçu, tel quel (identifiants d'URL compris : décision du porteur du
            // 2026-12-22).
            text: (*t).to_owned(),
            errors,
            warnings,
            infos,
            fold_end: None,
            path: None,
            elements: None,
        }
    };
    let recon_pair = |segment: u32, p: &ma_open::ott::SegmentPlan| {
        let extinf = p
            .declared_duration
            .map_or_else(|| "#EXTINF:".to_owned(), |d| format!("#EXTINF:{d:.3},"));
        // URL telle que résolue, identifiants compris, comme toute URI montrée.
        [extinf, ma_open::ott::shown_url(&p.uri)].map(|text| ManifestLine {
            kind: ManifestLineKind::Reconstructed { segment },
            text,
            errors: 0,
            warnings: 0,
            infos: 0,
            fold_end: None,
            path: None,
            elements: None,
        })
    };
    let mut lines = Vec::with_capacity(original.len());
    let Some(r) = recon else {
        lines.extend(original.iter().enumerate().map(|(k, t)| line_of(k, t)));
        if let Some(model) = m.dash() {
            ott_dash::mark_lines(model, &text, &mut lines);
        }
        return Ok(ManifestText {
            uri,
            lines,
            has_original,
        });
    };
    // Segments d'avant : avant la 1re ligne de segment (`#EXTINF`) ; d'après : après la dernière
    // URI de segment.
    let first_segment = original
        .iter()
        .position(|l| l.starts_with("#EXTINF"))
        .unwrap_or(original.len());
    let last_uri = original
        .iter()
        .rposition(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map_or(original.len(), |k| k + 1);
    let listed = m
        .playlist(VariantRef::Variant(match playlist {
            ManifestRef::Variant { variant } => variant,
            _ => 0,
        }))
        .map_or(0, |p| p.segments.len());
    for (k, t) in original.iter().enumerate() {
        if k == first_segment {
            for (i, p) in r.before.iter().enumerate() {
                lines.extend(recon_pair(u32::try_from(i).unwrap_or(u32::MAX), p));
            }
        }
        lines.push(line_of(k, t));
        if k + 1 == last_uri {
            for (j, p) in r.after.iter().enumerate() {
                let segment = r.before.len() + listed + j;
                lines.extend(recon_pair(u32::try_from(segment).unwrap_or(u32::MAX), p));
            }
        }
    }
    Ok(ManifestText {
        uri,
        lines,
        has_original,
    })
}

/// Emplacement montré et clé du texte de `playlist` : une playlist partagée est rangée sous la
/// 1re variante qui la cite (revue M5 : son original aussi).
///
/// # Errors
/// `InvalidRequest { playlist }` : variante ou rendu absent.
fn text_key(m: &OttManifest, playlist: ManifestRef) -> Result<(String, String), ApiError> {
    let bad = || ApiError::InvalidRequest {
        field: RequestField::Playlist,
    };
    Ok(match playlist {
        ManifestRef::Master => (location_text(m), "master".to_owned()),
        ManifestRef::Variant { variant } => {
            let v = m.variants.get(variant as usize).ok_or_else(bad)?;
            let own = playlist_key(playlist);
            let key = if m.text(&own).is_some() {
                own
            } else {
                m.variants
                    .iter()
                    .filter(|o| o.uri == v.uri)
                    .map(|o| format!("variant:{}", o.id))
                    .find(|k| m.text(k).is_some())
                    .unwrap_or(own)
            };
            (v.uri.clone(), key)
        }
        ManifestRef::Rendition { rendition } => {
            let r = m.renditions.get(rendition as usize).ok_or_else(bad)?;
            (r.uri.clone().unwrap_or_default(), playlist_key(playlist))
        }
    })
}

/// Emplacement du manifeste en texte (URL telle que saisie, identifiants compris, ou chemin).
fn location_text(m: &OttManifest) -> String {
    match &m.location {
        ma_open::Location::File(p) => p.display().to_string(),
        ma_open::Location::Url(u) => ma_open::ott::shown_url(u),
        _ => String::new(),
    }
}

pub(crate) fn rendition_kind(k: RenditionKind) -> RenditionKindName {
    match k {
        RenditionKind::Audio => RenditionKindName::Audio,
        RenditionKind::Video => RenditionKindName::Video,
        RenditionKind::Subtitles => RenditionKindName::Subtitles,
        RenditionKind::ClosedCaptions => RenditionKindName::ClosedCaptions,
    }
}

/// Libellé technique d'une variante (jamais traduit).
fn variant_label(v: &ma_open::ott::OttVariant) -> String {
    match (v.resolution, v.bandwidth) {
        (Some((w, h)), _) => format!("{w}x{h}"),
        (None, Some(b)) => format!("{} kb/s", b / 1000),
        (None, None) => v.uri.rsplit('/').next().unwrap_or_default().to_owned(),
    }
}

/// Résumé des variantes et rendus (`Engine::variants`).
pub(crate) fn variants(
    state: &ManifestState,
    which: Option<VariantRef>,
    tolerance_ms: f64,
) -> VariantsSummary {
    let m = &state.manifest;
    let dash = state.dash.as_ref();
    let tally = dash.map(|_| ott_dash::Tally::of(state));
    let misaligned = misaligned_by_variant(state, tolerance_ms);
    let variants = m
        .variants
        .iter()
        .map(|v| {
            let which_of = VariantRef::Variant(v.id);
            let (errors, warnings) = match &tally {
                Some(t) => t.which(which_of),
                None => state.counts(|msg| variant_of(msg) == Some(v.id)),
            };
            let rep = dash.and_then(|d| Some((d, d.rep(which_of)?)));
            let info = rep.map(|(d, r)| d.rep_info(r));
            VariantSummaryRow {
                variant: v.id,
                label: variant_label(v),
                bandwidth: v.bandwidth,
                resolution: v.resolution,
                codecs: v.codecs.clone(),
                // DASH : jamais `v.segments`, qui ignore la fenêtre d'un direct.
                segments: info
                    .as_ref()
                    .map_or(v.segments, |i| i.segments.unwrap_or(0)),
                listed_s: rep.map_or(v.listed_duration, |(d, r)| d.covered_s(r).unwrap_or(0.0)),
                // Pas encore mesurée (M1 de la revue) : jamais une estimation.
                reconstructed_s: None,
                led: led(
                    errors,
                    warnings,
                    state.control_ended(),
                    state.lacks(which_of),
                ),
                errors,
                warnings,
                encrypted: v.encryption.is_some(),
                error: v.error.as_ref().map(convert::net_short),
                analyzed: which == Some(VariantRef::Variant(v.id)),
                misaligned: misaligned.get(&v.id).copied().unwrap_or(0),
                dash: info,
            }
        })
        .collect();
    let renditions = m
        .renditions
        .iter()
        .map(|r| {
            let key = format!("rendition:{}", r.id);
            let (errors, warnings) = match &tally {
                Some(t) => t.which(VariantRef::Rendition(r.id)),
                None => state.counts(|msg| {
                    msg.params
                        .iter()
                        .any(|(k, p)| *k == "playlist" && matches!(p, Param::Text(t) if *t == key))
                }),
            };
            RenditionSummaryRow {
                rendition: r.id,
                kind: rendition_kind(r.kind),
                name: r.name.clone(),
                language: r.language.clone(),
                group_id: r.group_id.clone(),
                led: led(
                    errors,
                    warnings,
                    state.control_ended(),
                    state.lacks(VariantRef::Rendition(r.id)),
                ),
                analyzed: which == Some(VariantRef::Rendition(r.id)),
                dash: dash.and_then(|d| Some(d.rep_info(d.rep(VariantRef::Rendition(r.id))?))),
                error: r.error.as_ref().map(convert::net_short),
            }
        })
        .collect();
    VariantsSummary {
        variants,
        renditions,
        tolerance_ms,
        format: Some(match m.format {
            OttFormat::Dash => OttFormatName::Dash,
            _ => OttFormatName::Hls,
        }),
        periods: dash.map(DashState::periods),
        sets: dash.map(DashState::sets),
    }
}

/// Page des segments calculés d'une variante ou d'un rendu (`Engine::computed_segments`).
///
/// # Errors
/// `InvalidRequest { variant }`, `InvalidRequest { rendition }`.
pub(crate) fn computed_segments(
    state: &ManifestState,
    which: VariantRef,
    from: u32,
    count: u32,
) -> Result<ComputedPage, ApiError> {
    let m = &state.manifest;
    if let Some(d) = &state.dash {
        let (_, key) = text_key(m, ManifestRef::Master)?;
        let text = m.text(&key).map_or("", |t| &**t);
        return ott_dash::computed_segments(d, text, which, from, count);
    }
    let (n, len, field) = match which {
        VariantRef::Variant(n) => (n, m.variants.len(), RequestField::Variant),
        VariantRef::Rendition(n) => (n, m.renditions.len(), RequestField::Rendition),
    };
    if n as usize >= len {
        return Err(ApiError::InvalidRequest { field });
    }
    Ok(ComputedPage::default())
}

/// Segments hors tolérance par variante (celles d'une même playlist partagent leur colonne).
fn misaligned_by_variant(state: &ManifestState, tolerance_ms: f64) -> BTreeMap<u32, u32> {
    let table = state
        .alignment
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let mut per_column = vec![0u32; table.variants.len()];
    for row in table.rows(0, table.len(), tolerance_ms) {
        for (k, out) in row.out_of_tolerance.iter().enumerate() {
            if *out && let Some(c) = per_column.get_mut(k) {
                *c += 1;
            }
        }
    }
    let mut out = BTreeMap::new();
    for v in state.manifest.variants.iter().map(|v| v.id) {
        if let Some(k) = table.column(v) {
            out.insert(v, per_column[k]);
        }
    }
    out
}

/// Page de l'alignement des segments entre variantes (`Engine::segment_alignment`,
/// HLS.CHECK.07), avec la tolérance en vigueur.
pub(crate) fn alignment_page(
    state: &ManifestState,
    from: u32,
    count: u32,
    tolerance_ms: f64,
) -> AlignmentPage {
    let table = state
        .alignment
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let mut rows: Vec<AlignmentRow> = table
        .rows(from, count.min(MAX_OTT_PAGE), tolerance_ms)
        .into_iter()
        .map(|r| AlignmentRow {
            seq: r.seq,
            reconstructed: r.reconstructed,
            starts_s: r.starts_s,
            offsets_ms: r.offsets_ms,
            out_of_tolerance: r.out_of_tolerance,
            period: None,
            number: None,
            time: None,
            places: None,
        })
        .collect();
    if let Some(d) = &state.dash {
        ott_dash::place_alignment(d, &table.variants, &mut rows);
    }
    AlignmentPage {
        variants: table.variants.clone(),
        shared: table.shared.clone(),
        base: table.base,
        total: table.len(),
        rows,
        tolerance_ms,
        bases: state.dash.is_some().then(|| table.column_bases()),
    }
}

pub(crate) fn node(
    id: String,
    kind: NodeKind,
    errors: u64,
    warnings: u64,
    children: Vec<StructureNode>,
    indexed: bool,
) -> StructureNode {
    let child = |s: NodeState| children.iter().any(|c| c.state == s);
    let state = if errors > 0 || child(NodeState::Error) {
        NodeState::Error
    } else if warnings > 0 || child(NodeState::Warning) {
        NodeState::Warning
    } else if !indexed {
        NodeState::Pending
    } else if child(NodeState::Partial) {
        NodeState::Partial
    } else {
        NodeState::Ok
    };
    StructureNode {
        id,
        kind,
        state,
        errors,
        warnings,
        children,
    }
}

/// Arbre d'une session de manifeste : racine `manifest`, un nœud `variant:<n>` par variante
/// (la variante analysée porte le sous-arbre TS de `inner`), un nœud `rendition:<n>` par rendu.
/// La racine compte tout le rapport (celui de `inner`, où les messages du manifeste sont
/// recopiés) ; une variante compte les messages dont le paramètre `variant` la désigne.
/// Arbre du manifeste seul, variante pas encore ouverte (session en ouverture) : variantes et
/// rendus, aucun sous-arbre. Aucune variante n'y est « analysée » : celle qui est demandée attend
/// sa reconstitution (`_which`), elle ne l'est qu'une fois ouverte.
pub(crate) fn manifest_only_structure(
    state: &ManifestState,
    _which: Option<VariantRef>,
) -> Structure {
    let pending = Structure {
        generation: 0,
        root: node(
            String::new(),
            NodeKind::Other {
                name: String::new(),
            },
            0,
            0,
            Vec::new(),
            false,
        ),
    };
    manifest_structure(pending, state, None, false)
}

pub(crate) fn manifest_structure(
    inner: Structure,
    state: &ManifestState,
    which: Option<VariantRef>,
    indexed: bool,
) -> Structure {
    if let Some(d) = &state.dash {
        return ott_dash::structure(inner, state, d, which, indexed);
    }
    let m = &state.manifest;
    let done = state.control_ended();
    let lacking = state.lacking();
    let ts_root = matches!(inner.root.kind, NodeKind::TransportStream { .. });
    let bmff_root = matches!(inner.root.kind, NodeKind::Bmff { .. });
    let (root_errors, root_warnings) = (inner.root.errors, inner.root.warnings);
    let mut inner_root = Some(inner.root);
    let mut children: Vec<StructureNode> = m
        .variants
        .iter()
        .map(|v| {
            let analyzed = which == Some(VariantRef::Variant(v.id));
            let (errors, warnings) = state.counts(|msg| variant_of(msg) == Some(v.id));
            let sub = if analyzed && ts_root {
                inner_root.take().into_iter().collect()
            } else if analyzed && bmff_root {
                // Variante fMP4 (M8b) : ses segments d'initialisation, sans racine `bmff`.
                inner_root.take().map(|r| r.children).unwrap_or_default()
            } else {
                Vec::new()
            };
            let reconstructed = state.reconstructed_of(v.id);
            let n = node(
                format!("variant:{}", v.id),
                NodeKind::Variant {
                    variant: v.id,
                    bandwidth: v.bandwidth,
                    resolution: v.resolution,
                    codecs: v.codecs.clone(),
                    analyzed,
                    encrypted: v.encryption.is_some(),
                    error: v.error.as_ref().map(convert::net_short),
                    listed_s: (v.error.is_none()).then_some(v.listed_duration),
                    reconstructed: reconstructed
                        .as_ref()
                        .map(|r| u32::try_from(r.len()).unwrap_or(u32::MAX)),
                    // Pas encore mesurée : jamais une estimation.
                    reconstructed_s: None,
                    dash: None,
                },
                errors,
                warnings,
                sub,
                if analyzed { indexed && done } else { done },
            );
            partial(n, lacking.variants.contains(&v.id))
        })
        .collect();
    children.extend(m.renditions.iter().map(|r| {
        let key = format!("rendition:{}", r.id);
        let (errors, warnings) = state.counts(|msg| {
            msg.params
                .iter()
                .any(|(k, p)| *k == "playlist" && matches!(p, Param::Text(t) if *t == key))
        });
        let n = node(
            key,
            NodeKind::Rendition {
                rendition: r.id,
                kind: rendition_kind(r.kind),
                language: r.language.clone(),
                name: r.name.clone(),
                analyzed: which == Some(VariantRef::Rendition(r.id)),
                dash: None,
                error: r.error.as_ref().map(convert::net_short),
            },
            errors,
            warnings,
            Vec::new(),
            done,
        );
        partial(n, lacking.renditions.contains(&r.id))
    }));
    let root = node(
        "manifest".to_owned(),
        NodeKind::Manifest {
            format: OttFormatName::Hls,
            live: m.live,
            encrypted: m.encrypted,
            periods: None,
        },
        root_errors,
        root_warnings,
        children,
        indexed && done,
    );
    Structure {
        generation: inner.generation,
        root,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use super::*;

    type Read = fn(
        &ma_open::Location,
        &Arc<dyn ma_open::Resolver>,
        &AtomicBool,
    ) -> Result<Arc<OttManifest>, ma_open::OpenError>;

    /// Variante 0 du manifeste local `path`, lu par `read`, indexation lancée.
    fn first_variant(path: &std::path::Path, read: Read) -> Box<dyn MediaFile> {
        let files: Arc<dyn ma_open::Resolver> = Arc::new(ma_open::FsResolver);
        let cancel = Arc::new(AtomicBool::new(false));
        let manifest =
            read(&ma_open::Location::File(path.to_owned()), &files, &cancel).expect("manifeste");
        let ws = Arc::new(ma_store::Workspace::temporary().expect("espace"));
        let store = ws
            .create_store(ma_store::StoreOptions::default())
            .expect("base");
        let input = ma_open::ott::VariantInput {
            resolver: files,
            cache: ws.create_seg_cache().expect("cache"),
            cancel,
            workspace: ws,
            reconstructed: None,
            dash_indexes: None,
        };
        ma_open::Registry::mvp()
            .open_variant(&manifest, VariantRef::Variant(0), input, store)
            .expect("variante")
    }

    fn wait_end(media: &dyn MediaFile) {
        let t0 = std::time::Instant::now();
        while media.index_end().is_none() {
            assert!(t0.elapsed().as_secs() < 60, "indexation sans fin");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        media.store().flush().expect("base");
    }

    /// Message sans position rattaché à une image d'un fMP4, variante ou fichier local : compté sur
    /// le segment (ou fragment) de l'image, et sur lui seul, dernier compris (z5-I1).
    #[ma_trace::covers("SEG.TABLE.01")]
    #[test]
    fn frame_message_counts_on_its_fmp4_segment() {
        use ma_core::{MessageSink as _, MsgDef};
        const DEF: MsgDef = MsgDef {
            id: "test",
            params: &[],
        };
        let variant = first_variant(
            &ma_testkit::corpus_file("hls_cmaf"),
            ma_open::ott::open_manifest,
        );
        let ws = Arc::new(ma_store::Workspace::temporary().expect("espace"));
        let local = ma_open::Registry::mvp()
            .open(
                ma_open::Location::File(ma_testkit::corpus_file("fmp4_emsg")),
                Arc::new(ma_open::FsResolver),
                &ws,
                ma_store::StoreOptions::default(),
            )
            .expect("fMP4");
        for media in [variant, local] {
            wait_end(media.as_ref());
            let video = media.videos()[0].id;
            let last = media.index_source(video).expect("index").len() - 1;
            let page = || {
                let never = || false;
                let p = if media.ott().is_some() {
                    segments(media.as_ref(), None, None, 0, 100, &never)
                } else {
                    crate::bmff::fragment_segments(media.as_ref(), "", None, (0, 100), &never)
                };
                let rows = p.expect("page").rows;
                rows.iter().map(|r| r.errors).collect::<Vec<_>>()
            };
            let mut want = page();
            for f in [0, last] {
                let m = ma_core::Message::new(&DEF, Severity::Error, ma_core::Family::Mp4, "");
                media.store().message_sink().push(m.frame(f));
            }
            media.store().flush().expect("base");
            want[0] += 1;
            *want.last_mut().expect("segment") += 1;
            assert_eq!(page(), want);
            media.close();
        }
    }

    /// `spec` ouvert, sa Representation 0 indexée jusqu'au bout.
    fn dash_indexed(
        spec: &ma_testkit::dash::DashSpec,
    ) -> (ma_testkit::dash::DashFixture, Box<dyn MediaFile>) {
        let fx = ma_testkit::dash::DashFixture::build(spec);
        let media = first_variant(&fx.mpd, ma_open::ott::open_dash_manifest);
        wait_end(media.as_ref());
        (fx, media)
    }

    /// `Event` du MPD vus de l'interface : identifiant, instant, rang de présentation de l'image.
    fn dash_views(media: &dyn MediaFile) -> Vec<(String, Option<f64>, Option<u32>)> {
        let video = media.videos()[0].id;
        events(media, None, (1, 100), None, (EventOrder::Seq, None))
            .expect("événements")
            .rows
            .into_iter()
            .filter(|e| e.kind == EventKindName::DashEvent)
            .map(|e| {
                let pres = e.frame.map(|d| {
                    let info = media.frame_info(video, d).expect("base").expect("image");
                    info.entry.pres_idx
                });
                (e.id.unwrap_or_default(), e.time_s, pres)
            })
            .collect()
    }

    /// Period 1 (début 12 s) dont le média commence à 4 s (`presentationTimeOffset` et `tfdt`) :
    /// l'image se cherche dans le temps du média de sa Period. Entre deux images, celle affichée ;
    /// à la fin de la Period : aucune.
    #[ma_trace::covers("DASH.EVENT.01")]
    #[test]
    fn dash_event_frame_follows_period_and_offset() {
        use ma_testkit::dash::{DashSpec, MpdEdit};
        let mut spec = DashSpec::new("dash_multiperiod");
        let template = r#"initialization="p1/init-0.m4s""#;
        spec.edits = vec![
            MpdEdit::Replace {
                from: template.to_owned(),
                to: format!(r#"{template} presentationTimeOffset="4000000""#),
            },
            MpdEdit::InsertAfter {
                anchor: r#"<Period id="1" start="PT12.0S">"#.to_owned(),
                xml: r#"<EventStream schemeIdUri="urn:demo" timescale="1000"><Event presentationTime="0" id="start"/><Event presentationTime="1500" id="between"/><Event presentationTime="8000" id="on"/><Event presentationTime="10000" id="end"/></EventStream>"#.to_owned(),
            },
        ];
        // 4 s à 12 800 Hz.
        spec.tfdt_shift = (1..=5).map(|n| (("p1-0".to_owned(), n), 51_200)).collect();
        let (_fx, media) = dash_indexed(&spec);
        let row = |id: &str, t: f64, f: Option<u32>| (id.to_owned(), Some(t), f);
        // 300 images dans la Period 0, puis 25 i/s.
        assert_eq!(
            dash_views(media.as_ref()),
            [
                row("start", 12.0, Some(300)),
                row("between", 13.5, Some(337)),
                row("on", 20.0, Some(500)),
                row("end", 22.0, None),
            ]
        );
        media.close();
    }

    /// Segment absent (8 à 10 s) : aucune image, surtout pas la dernière d'avant.
    #[ma_trace::covers("DASH.EVENT.01")]
    #[test]
    fn dash_event_in_a_missing_segment_has_no_frame() {
        let mut spec = ma_testkit::dash::DashSpec::new("dash_events");
        spec.removed = vec![("0".to_owned(), 5)];
        let (_fx, media) = dash_indexed(&spec);
        assert_eq!(
            dash_views(media.as_ref()),
            [
                ("1".to_owned(), Some(3.0), Some(75)),
                ("2".to_owned(), Some(8.0), None),
            ]
        );
        media.close();
    }

    /// Média calé 20 s trop tôt (`presentationTimeOffset` faux) : aucune image, surtout pas la
    /// dernière de la Period, loin du segment de l'événement.
    #[ma_trace::covers("DASH.EVENT.01")]
    #[test]
    fn dash_event_far_after_the_media_has_no_frame() {
        let mut spec = ma_testkit::dash::DashSpec::new("dash_events");
        let template = r#"initialization="init-$RepresentationID$.m4s""#;
        spec.edits = vec![ma_testkit::dash::MpdEdit::Replace {
            from: template.to_owned(),
            to: format!(r#"{template} presentationTimeOffset="20000000""#),
        }];
        let (_fx, media) = dash_indexed(&spec);
        assert_eq!(
            dash_views(media.as_ref()),
            [
                ("1".to_owned(), Some(3.0), None),
                ("2".to_owned(), Some(8.0), None),
            ]
        );
        media.close();
    }

    /// Segment de 8 s dont la 1re image est en retard d'une image : à 8,0 s, l'image affichée est
    /// encore la dernière du segment précédent.
    #[ma_trace::covers("DASH.EVENT.01")]
    #[test]
    fn dash_event_at_a_segment_start_may_show_the_previous_one() {
        let mut spec = ma_testkit::dash::DashSpec::new("dash_events");
        // Une image à 12 800 Hz et 25 i/s.
        spec.tfdt_shift = vec![(("0".to_owned(), 5), 512)];
        let (_fx, media) = dash_indexed(&spec);
        let views = dash_views(media.as_ref());
        assert_eq!(views[1], ("2".to_owned(), Some(8.0), Some(199)));
        media.close();
    }

    /// Representation TS : PTS du flux contre `presentationTimeOffset` (1er PTS du corpus).
    #[ma_trace::covers("DASH.EVENT.01")]
    #[test]
    fn dash_event_frame_in_ts() {
        use ma_testkit::dash::{DashSpec, MpdEdit};
        let plain = dash_indexed(&DashSpec::new("dash_ts")).1;
        let video = plain.videos()[0].id;
        let first = plain.index_source(video).expect("vidéo").decode_idx_of(0);
        let info = plain
            .frame_info(video, first.expect("image"))
            .expect("base");
        let pts = info.expect("image").pts.expect("PTS");
        plain.close();
        let mut spec = DashSpec::new("dash_ts");
        spec.edits = vec![
            MpdEdit::Replace {
                from: r#"timescale="1000" duration="2000""#.to_owned(),
                to: format!(
                    r#"timescale="90000" duration="180000" presentationTimeOffset="{pts}""#
                ),
            },
            MpdEdit::InsertAfter {
                anchor: r#"<Period id="0" start="PT0.0S">"#.to_owned(),
                xml: r#"<EventStream schemeIdUri="urn:demo" timescale="100"><Event presentationTime="300" id="a"/><Event presentationTime="1101" id="b"/></EventStream>"#.to_owned(),
            },
        ];
        let (_fx, media) = dash_indexed(&spec);
        assert_eq!(
            dash_views(media.as_ref()),
            [
                ("a".to_owned(), Some(3.0), Some(75)),
                ("b".to_owned(), Some(11.01), Some(275)),
            ]
        );
        media.close();
    }

    /// `Event` d'un MPD : liste, segment où il tombe, image de son instant (25 i/s), marque
    /// « manifeste » à cette image.
    #[ma_trace::covers("DASH.EVENT.01", "SEG.EVENT.02")]
    #[test]
    fn dash_events_reach_the_views() {
        let (_fx, media) = dash_indexed(&ma_testkit::dash::DashSpec::new("dash_events"));
        let media = media.as_ref();
        assert_eq!(
            dash_views(media),
            [
                ("1".to_owned(), Some(3.0), Some(75)),
                ("2".to_owned(), Some(8.0), Some(200)),
            ]
        );
        let list = |segment| {
            events(media, None, (1, 100), segment, (EventOrder::Seq, None))
                .expect("événements")
                .rows
        };
        // 2 `Event` et 2 `emsg`.
        let all = list(None);
        assert_eq!(all.len(), 4, "{all:#?}");
        let first = &all[0];
        assert_eq!(first.kind, EventKindName::DashEvent);
        assert!(
            matches!(
                first.source,
                EventSourceView::DashEvent { period: 0, stream: 0, event: 0, line, .. } if line > 1
            ),
            "{first:?}"
        );
        assert_eq!((first.time_s, first.segment), (Some(3.0), Some(1)));
        assert_eq!(first.timescale, Some(1000));
        let has = |rows: &[EventView]| rows.iter().any(|e| e.seq == first.seq);
        assert!(has(&list(Some(1))) && !has(&list(Some(2))));
        let video = media.videos()[0].id;
        let on = |segment| frame_events(media, video, 0, Some(segment)).unwrap_or_default();
        assert!(has(&on(1)) && !has(&on(2)));
        let marks = ott_marks(media, 1000, &|| false).expect("marques");
        let at: Vec<f64> = marks
            .events
            .iter()
            .filter(|b| b.manifest)
            .map(|b| b.fraction)
            .collect();
        let len = media
            .ott()
            .and_then(|o| o.table.clone())
            .expect("table")
            .total_len();
        let mark = |e: &EventView| {
            let f = media
                .frame_info(video, e.frame.expect("image"))
                .expect("base")
                .expect("image");
            #[allow(clippy::cast_precision_loss)]
            let x = f.offset as f64 / len as f64;
            (x * 1000.0).round() / 1000.0
        };
        let dash: Vec<f64> = all
            .iter()
            .filter(|e| e.kind == EventKindName::DashEvent)
            .map(mark)
            .collect();
        assert_eq!(at, dash);
        let detail = segment_detail(media, None, 1, &AtomicBool::new(false)).expect("détail");
        assert!(has(&detail.events), "{detail:#?}");
        media.close();
    }

    /// Revue de la tâche 14 (I4) : la page de segments et les marques vérifient l'annulation de
    /// leur tâche à chaque ligne (ou page d'événements) : annulées après la 3e vérification,
    /// elles rendent `Cancelled` sans finir la page.
    #[test]
    fn segments_and_marks_check_cancellation() {
        use ma_testkit::hls::{HlsFixture, HlsSpec};
        let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 20));
        let media = first_variant(&fx.dir().join(fx.master()), ma_open::ott::open_manifest);
        let _ = media.wait_first_frame();
        let calls = std::sync::atomic::AtomicU32::new(0);
        let after_three = || calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) >= 2;
        assert!(matches!(
            segments(media.as_ref(), None, None, 0, 20, &after_three),
            Err(ApiError::Cancelled)
        ));
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 3);
        let never = || false;
        assert_eq!(
            segments(media.as_ref(), None, None, 0, 20, &never)
                .expect("page")
                .rows
                .len(),
            20
        );
        let always = || true;
        assert!(matches!(
            ott_marks(media.as_ref(), 100, &always),
            Err(ApiError::Cancelled)
        ));
        media.close();
    }

    #[test]
    fn playlist_refs_roundtrip() {
        for r in [
            ManifestRef::Master,
            ManifestRef::Variant { variant: 3 },
            ManifestRef::Rendition { rendition: 1 },
        ] {
            assert_eq!(playlist_ref(&playlist_key(r)), Some(r));
        }
        assert_eq!(playlist_ref("variant:x"), None);
        assert_eq!(playlist_ref("other"), None);
    }

    #[test]
    fn manifest_position_needs_playlist_and_line() {
        let p = vec![
            ("playlist".to_owned(), Param::Text("variant:0".into())),
            ("line".to_owned(), Param::UInt(7)),
        ];
        assert_eq!(
            message_manifest_pos(&p),
            Some(ManifestPos {
                playlist: ManifestRef::Variant { variant: 0 },
                line: 7,
                path: None,
            })
        );
        assert_eq!(message_manifest_pos(&p[..1]), None);
    }

    #[test]
    fn hex_is_lowercase_pairs() {
        assert_eq!(hex(&[0x00, 0xfc, 0x30]), "00fc30");
    }
}
