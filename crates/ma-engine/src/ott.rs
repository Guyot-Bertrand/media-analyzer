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

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Arc;

use ma_core::{Param, Severity};
use ma_open::MediaFile;
use ma_open::ott::{
    OttManifest, RenditionKind, SegmentOrigin, SegmentRow, SegmentState, SegmentTable, VariantRef,
};
use ma_store::{EventFilter, EventKind, EventRow, EventSource, ReadLane};

use crate::api::{
    AlignmentPage, AlignmentRow, ApiError, EventKindName, EventPage, EventSourceView, EventView,
    ManifestLine, ManifestLineKind, ManifestPos, ManifestRef, ManifestText, NodeKind, NodeState,
    OttEventBucket, OttFormatName, OttMarks, PsiPacketView, RenditionKindName, RenditionSummaryRow,
    RequestField, SegmentBrief, SegmentDetail, SegmentMarkName, SegmentPage, SegmentStateName,
    SegmentView, Structure, StructureNode, UnsupportedReason, VariantSummaryRow, VariantsSummary,
};
use crate::convert;
use crate::manifest_state::{ManifestState, segment_of, variant_of};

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

/// Refus d'une requête OTT sur une session sans manifeste.
pub(crate) fn not_ott() -> ApiError {
    convert::unsupported(UnsupportedReason::NotOtt)
}

/// Texte d'un paramètre.
fn text_param<'a, K: AsRef<str>>(params: &'a [(K, Param)], key: &str) -> Option<&'a str> {
    params.iter().find_map(|(k, v)| match v {
        Param::Text(t) if k.as_ref() == key => Some(t.as_str()),
        _ => None,
    })
}

/// Entier d'un paramètre.
fn uint_param<K: AsRef<str>>(params: &[(K, Param)], key: &str) -> Option<u64> {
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

/// Position d'un message de manifeste (paramètres `playlist` et `line`, RPT.POS.01).
pub(crate) fn message_manifest_pos<K: AsRef<str>>(params: &[(K, Param)]) -> Option<ManifestPos> {
    let playlist = playlist_ref(text_param(params, "playlist")?)?;
    let line = u32::try_from(uint_param(params, "line")?).ok()?;
    Some(ManifestPos { playlist, line })
}

/// Segment de la table de la variante ouverte qui porte un message (RPT.POS.01) : par sa
/// position, sinon par ses paramètres `segment` et `number` (séquence), vérifiés contre la
/// table ; un message d'une autre variante n'a pas de segment.
pub(crate) fn message_segment(
    media: &dyn MediaFile,
    params: &[(String, Param)],
    offset: Option<u64>,
) -> Option<u32> {
    let ott = media.ott()?;
    let table = ott.table.as_ref()?;
    if let Some(o) = offset {
        return table.locate(o);
    }
    let variant = uint_param(params, "variant");
    if let (Some(v), Some(VariantRef::Variant(open))) = (variant, ott.variant)
        && v != u64::from(open)
    {
        return None;
    }
    let segment = u32::try_from(uint_param(params, "segment")?).ok()?;
    match uint_param(params, "number") {
        Some(seq) => table_index_of(table, segment, seq),
        None => (segment < table.len()).then_some(segment),
    }
}

/// Rang de la séquence `seq` dans la table : `hint` s'il convient, sinon par écart à la 1re
/// ligne.
fn table_index_of(table: &SegmentTable, hint: u32, seq: u64) -> Option<u32> {
    let at = |i: u32| table.rows(i, 1).first().map(|r| r.seq);
    if at(hint) == Some(seq) {
        return Some(hint);
    }
    let first = at(0)?;
    let i = u32::try_from(seq.checked_sub(first)?).ok()?;
    (at(i) == Some(seq)).then_some(i)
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
fn shown_video(media: &dyn MediaFile, video: Option<u32>) -> Option<u32> {
    video.or_else(|| media.videos().first().map(|t| t.id))
}

/// 1re image (ordre de décodage) de `video` qui commence dans `virt`.
fn first_frame_in(
    media: &dyn MediaFile,
    video: u32,
    program: u16,
    virt: &std::ops::Range<u64>,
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

/// Table de la variante ouverte.
fn table_of(media: &dyn MediaFile) -> Result<Arc<SegmentTable>, ApiError> {
    media
        .ott()
        .and_then(|o| o.table.clone())
        .ok_or_else(not_ott)
}

fn state_name(s: &SegmentState) -> (SegmentStateName, Option<String>) {
    match s {
        SegmentState::Unread => (SegmentStateName::Unread, None),
        SegmentState::Cached => (SegmentStateName::Cached, None),
        SegmentState::Read => (SegmentStateName::Read, None),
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

fn led(errors: u64, warnings: u64, indexed: bool) -> NodeState {
    if errors > 0 {
        NodeState::Error
    } else if warnings > 0 {
        NodeState::Warning
    } else if indexed {
        NodeState::Ok
    } else {
        NodeState::Pending
    }
}

/// Événements d'octets dans `virt` et de manifeste du segment `index`.
fn filter_of(index: u32, virt: &std::ops::Range<u64>) -> EventFilter {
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
    let open_variant = match media.ott().and_then(|o| o.variant) {
        Some(VariantRef::Variant(v)) => Some(v),
        _ => None,
    };
    let video = shown_video(media, video);
    let program = video.and_then(|v| program_of(media, v));
    let se = |e: ma_store::StoreError| convert::store_error(&e);
    let mut rows = Vec::new();
    for r in table.rows(from, count.min(MAX_OTT_PAGE)) {
        if cancel() {
            return Err(ApiError::Cancelled);
        }
        let first_frame = match (video, program) {
            (Some(v), Some(p)) => first_frame_in(media, v, p, &r.virt)?,
            _ => None,
        };
        let frames = first_frame.zip(video).and_then(|(f, v)| {
            // Images qui commencent dans le segment : de la 1re à celle du segment suivant.
            let next = program.and_then(|p| media.frame_at(p, r.virt.end).ok().flatten())?;
            let end = match media.frame_info(v, next).ok().flatten() {
                Some(i) if i.offset >= r.virt.end => next,
                _ => next.saturating_add(1),
            };
            Some(f..end.max(f))
        });
        let (mut errors, mut warnings) = store
            .span_counts(ReadLane::Query, r.virt.clone(), frames)
            .map_err(se)?;
        if let (Some(s), Some(v)) = (state, open_variant) {
            let (e, w) = s.counts(|m| {
                variant_of(m) == Some(v)
                    && segment_of(m).is_some()
                    && m.params
                        .iter()
                        .any(|(k, p)| *k == "number" && matches!(p, Param::UInt(n) if *n == r.seq))
            });
            errors += e;
            warnings += w;
        }
        let events = store
            .event_count(ReadLane::Query, Some(filter_of(r.index, &r.virt)))
            .map_err(se)?;
        let (state_name, error) = state_name(&r.state);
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
            led: led(errors, warnings, indexed),
            errors,
            warnings,
            events: u32::try_from(events).unwrap_or(u32::MAX),
            first_frame,
            marks: marks(&r),
        });
    }
    Ok(SegmentPage {
        total: table.len(),
        rows,
    })
}

fn kind_name(k: EventKind) -> EventKindName {
    match k {
        EventKind::Id3 => EventKindName::Id3,
        EventKind::Scte35Section => EventKindName::Scte35Section,
        EventKind::HlsDateRange => EventKindName::HlsDateRange,
        // `EventKind` est `#[non_exhaustive]` (genres de M8b) : un genre inconnu ici est une
        // balise de manifeste.
        _ => EventKindName::HlsCue,
    }
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}

/// Vue d'un événement : segment par l'octet (événement d'octets), image qui commence au plus
/// tard à son octet.
fn event_view(
    media: &dyn MediaFile,
    table: Option<&SegmentTable>,
    program: Option<u16>,
    e: EventRow,
) -> EventView {
    let (source, segment, frame, time_s) = match e.source {
        EventSource::Bytes { offset, track, .. } => (
            EventSourceView::Bytes { offset, track },
            table.and_then(|t| t.locate(offset)),
            program.and_then(|p| media.frame_at(p, offset).ok().flatten()),
            #[allow(clippy::cast_precision_loss)] // instant affiché
            e.pts.map(|p| p as f64 / 90_000.0),
        ),
        EventSource::ManifestLine { line } => (
            EventSourceView::Manifest { line },
            e.segment,
            None,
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
    }
}

/// Page des événements (`Engine::events`, SEG.EVENT.01, SEG.EVENT.02).
///
/// # Errors
/// `InvalidRequest { segment }` (segment absent de la table), erreurs de la base.
pub(crate) fn events(
    media: &dyn MediaFile,
    video: Option<u32>,
    from: u64,
    count: u32,
    segment: Option<u32>,
) -> Result<EventPage, ApiError> {
    let table = media.ott().and_then(|o| o.table.clone());
    let filter = match segment {
        None => None,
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
    let program = shown_video(media, video).and_then(|v| program_of(media, v));
    let rows = store
        .events(ReadLane::Query, from, count.min(MAX_OTT_PAGE), filter)
        .map_err(se)?
        .into_iter()
        .map(|e| event_view(media, table.as_deref(), program, e))
        .collect();
    Ok(EventPage { total, rows })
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
) -> Result<SegmentDetail, ApiError> {
    let table = table_of(media)?;
    let page = events(media, video, 1, MAX_DETAIL_EVENTS, Some(segment))?;
    // PAT et PMT en tête du segment d'abord (brief : « PAT/PMT en tête »), puis les paquets
    // des événements ; 64 paquets marquants au plus.
    let mut psi = table
        .rows(segment, 1)
        .first()
        .map(|r| head_psi(media, &r.virt))
        .unwrap_or_default();
    let events_psi = page.rows.iter().filter_map(|e| match e.source {
        EventSourceView::Bytes { offset, track } => Some(PsiPacketView {
            offset,
            packet: offset / TS_PACKET,
            pid: u16::try_from(track).unwrap_or(u16::MAX),
            table: match e.kind {
                EventKindName::Id3 => "ID3",
                _ => "SCTE-35",
            }
            .to_owned(),
            version: None,
        }),
        EventSourceView::Manifest { .. } => None,
    });
    psi.extend(events_psi);
    psi.truncate(MAX_DETAIL_PACKETS);
    Ok(SegmentDetail {
        index: segment,
        psi,
        events: page.rows,
    })
}

/// Paquets d'une PAT ou d'une PMT qui commencent une section ([`HEAD_PSI_MAX`] au plus), dans
/// les [`HEAD_PSI_PACKETS`] premiers paquets du segment `virt` (octets lus par `MediaFile::read_bytes`, bornés) ; aucun
/// si le format ne donne pas ses octets ou si la lecture échoue.
fn head_psi(media: &dyn MediaFile, virt: &std::ops::Range<u64>) -> Vec<PsiPacketView> {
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
            pid,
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
        for e in &page {
            let (offset, manifest) = match e.source {
                EventSource::Bytes { offset, .. } => (Some(offset), false),
                EventSource::ManifestLine { .. } => (
                    e.segment
                        .and_then(|s| rows.get(s as usize))
                        .map(|r| r.virt.start),
                    true,
                ),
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
    Some(SegmentBrief {
        index,
        seq: row.seq,
        uri: row.uri,
    })
}

/// Événements actifs pour une image (SEG.EVENT.01, SEG.EVENT.02) : ceux des unités rendues par
/// l'alignement de l'image, puis ceux du manifeste de son segment ; `None` sans événement.
pub(crate) fn frame_events(
    media: &dyn MediaFile,
    video: u32,
    decode_idx: u32,
    segment: Option<u32>,
) -> Option<Vec<EventView>> {
    let ott = media.ott()?;
    let table = ott.table.clone();
    let program = program_of(media, video);
    let store = media.store();
    let info = media.frame_info(video, decode_idx).ok()??;
    let mut out: Vec<EventView> = Vec::new();
    if let Ok(a) = media.alignment(video, info.entry.pres_idx) {
        let units: Vec<(u32, u64)> = a
            .tracks
            .iter()
            .flat_map(|t| t.units.iter().map(|u| (u32::from(u.pid), u.offset)))
            .collect();
        if let Ok(rows) = store.events_at(ReadLane::Query, &units) {
            out.extend(
                rows.into_iter()
                    .map(|e| event_view(media, table.as_deref(), program, e)),
            );
        }
    }
    if let (Some(s), Some(t)) = (segment, table.as_deref())
        && let Some(row) = t.rows(s, 1).into_iter().next()
        && let Ok(rows) = store.events(
            ReadLane::Query,
            1,
            MAX_DETAIL_EVENTS,
            Some(filter_of(s, &row.virt)),
        )
    {
        out.extend(
            rows.into_iter()
                .filter(|e| matches!(e.source, EventSource::ManifestLine { .. }))
                .map(|e| event_view(media, Some(t), program, e)),
        );
    }
    (!out.is_empty()).then_some(out)
}

/// Messages du contrôle par ligne de la playlist `playlist` : (erreurs, avertissements, infos).
fn line_counts(state: &ManifestState, playlist: ManifestRef) -> BTreeMap<u32, (u32, u32, u32)> {
    let key = playlist_key(playlist);
    let mut per_line: BTreeMap<u32, (u32, u32, u32)> = BTreeMap::new();
    for msg in &state.messages() {
        if let Some(pos) =
            message_manifest_pos(&msg.params).filter(|p| playlist_key(p.playlist) == key)
        {
            let c = per_line.entry(pos.line).or_default();
            match msg.severity {
                Severity::Error => c.0 += 1,
                Severity::Warning => c.1 += 1,
                Severity::Info => c.2 += 1,
            }
        }
    }
    per_line
}

/// Texte d'une playlist, avec les lignes des segments reconstitués à leur place
/// (`Engine::manifest_text`, HLS.RECON.07).
///
/// # Errors
/// `InvalidRequest { playlist }` : playlist absente ou non lue.
pub(crate) fn manifest_text(
    state: &ManifestState,
    playlist: ManifestRef,
) -> Result<ManifestText, ApiError> {
    let m = &state.manifest;
    let bad = || ApiError::InvalidRequest {
        field: RequestField::Playlist,
    };
    let (uri, text) = match playlist {
        ManifestRef::Master => (location_text(m), m.text("master")),
        ManifestRef::Variant { variant } => {
            let v = m.variants.get(variant as usize).ok_or_else(bad)?;
            let own = m.text(&playlist_key(playlist));
            // Playlist partagée : rangée sous la 1re variante qui la cite.
            let shared = || {
                m.variants
                    .iter()
                    .filter(|o| o.uri == v.uri)
                    .find_map(|o| m.text(&format!("variant:{}", o.id)))
            };
            (v.uri.clone(), own.or_else(shared))
        }
        ManifestRef::Rendition { rendition } => {
            let r = m.renditions.get(rendition as usize).ok_or_else(bad)?;
            (
                r.uri.clone().unwrap_or_default(),
                m.text(&playlist_key(playlist)),
            )
        }
    };
    let text = text.ok_or_else(bad)?;
    // Base de résolution des références de la playlist (celle du moteur pour la lire).
    let base = match playlist {
        ManifestRef::Master => match &m.location {
            ma_open::Location::Url(u) => Some(u.clone()),
            ma_open::Location::File(p) => url::Url::from_file_path(p).ok(),
            _ => None,
        },
        _ => url::Url::parse(&uri).ok(),
    };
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
            // Identifiants des références masqués, par l'analyseur qui les résout.
            text: mask_credentials(t, base.as_ref()).into_owned(),
            errors,
            warnings,
            infos,
        }
    };
    let recon_pair = |segment: u32, p: &ma_open::ott::SegmentPlan| {
        let extinf = p
            .declared_duration
            .map_or_else(|| "#EXTINF:".to_owned(), |d| format!("#EXTINF:{d:.3},"));
        // Sans identifiants (`user:pass@`), comme toute URI montrée.
        [extinf, ma_open::ott::redact(&p.uri)].map(|text| ManifestLine {
            kind: ManifestLineKind::Reconstructed { segment },
            text,
            errors: 0,
            warnings: 0,
            infos: 0,
        })
    };
    let mut lines = Vec::with_capacity(original.len());
    let Some(r) = recon else {
        lines.extend(original.iter().enumerate().map(|(k, t)| line_of(k, t)));
        return Ok(ManifestText { uri, lines });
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
    Ok(ManifestText { uri, lines })
}

/// Base de repli pour reconnaître des identifiants : schéma « spécial » (`\\` vaut `/`, une
/// autorité sans `//` est lue), comme une playlist lue en HTTP.
const FALLBACK_BASE: &str = "http://base.invalid/";

/// Référence `r` résolue par `Url::join` (l'analyseur du moteur) sur `base`, puis sur la base de
/// repli : l'URL obtenue si elle porte des identifiants, sinon `None`.
fn with_credentials(r: &str, base: Option<&url::Url>) -> Option<url::Url> {
    // Base sans ses propres identifiants (URL saisie avec `user:pass@`) : `Url::join` les recopie
    // sur toute référence relative, qui serait alors réécrite à tort. Seule une référence qui
    // apporte son propre userinfo en porte après résolution.
    let base = base.map(|b| {
        let mut b = b.clone();
        let _ = b.set_username("");
        let _ = b.set_password(None);
        b
    });
    let fallback = url::Url::parse(FALLBACK_BASE).ok();
    [base.as_ref(), fallback.as_ref()]
        .into_iter()
        .flatten()
        .filter_map(|b| b.join(r).ok())
        .find(|u| !u.username().is_empty() || u.password().is_some())
}

/// Ligne de playlist sans les identifiants (`user:pass@`) de ses références : ligne d'URI, et
/// attributs `URI="…"` d'une balise. Une référence qui en porte, d'après l'analyseur qui la résout
/// (forme sans schéma `//…`, `\`, tabulations…), est remplacée par sa forme résolue sans eux ;
/// toute autre ligne reste intacte (texte d'origine). Une forme que l'analyseur ne lit pas
/// (hôte illisible…) passe en plus par la lecture textuelle `ma_core::mask_userinfo`.
pub(crate) fn mask_credentials<'a>(
    line: &'a str,
    base: Option<&url::Url>,
) -> std::borrow::Cow<'a, str> {
    use std::borrow::Cow;
    match mask_parsed(line, base) {
        Cow::Borrowed(l) => ma_core::mask_userinfo(l),
        Cow::Owned(l) => Cow::Owned(ma_core::mask_userinfo(&l).into_owned()),
    }
}

/// [`mask_credentials`] par l'analyseur d'URL seul.
fn mask_parsed<'a>(line: &'a str, base: Option<&url::Url>) -> std::borrow::Cow<'a, str> {
    use std::borrow::Cow;
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Cow::Borrowed(line);
    }
    if !trimmed.starts_with('#') {
        return match with_credentials(trimmed, base) {
            Some(u) => Cow::Owned(ma_open::ott::redact(&u)),
            None => Cow::Borrowed(line),
        };
    }
    // Attributs `URI` et `…-URI`, lus par la grammaire du lecteur de playlist (guillemets suivis,
    // espaces tolérés), morceaux illisibles compris.
    let mut out = String::new();
    let mut last = 0;
    for a in ma_hls::tag_attributes(line) {
        let name = a.name;
        let uri_like = name.eq_ignore_ascii_case("URI")
            || (name.len() > 4 && name.as_bytes()[name.len() - 4..].eq_ignore_ascii_case(b"-URI"));
        if !uri_like || a.value.start < last {
            continue;
        }
        // Morceau illisible : la valeur entre son guillemet ouvrant et le suivant.
        let mut v = a.value.clone();
        if !a.quoted && line[v.clone()].starts_with('"') {
            v.start += 1;
            v.end = line[v.clone()].find('"').map_or(v.end, |k| v.start + k);
        }
        if let Some(u) = with_credentials(line[v.clone()].trim(), base) {
            out.push_str(&line[last..v.start]);
            out.push_str(&ma_open::ott::redact(&u));
            last = v.end;
        }
    }
    if last == 0 {
        Cow::Borrowed(line)
    } else {
        out.push_str(&line[last..]);
        Cow::Owned(out)
    }
}

/// Emplacement du manifeste en texte (URL sans identifiants, ou chemin).
fn location_text(m: &OttManifest) -> String {
    match &m.location {
        ma_open::Location::File(p) => p.display().to_string(),
        ma_open::Location::Url(u) => ma_open::ott::redact(u),
        _ => String::new(),
    }
}

fn rendition_kind(k: RenditionKind) -> RenditionKindName {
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
    let misaligned = misaligned_by_variant(state, tolerance_ms);
    let variants = m
        .variants
        .iter()
        .map(|v| {
            let (errors, warnings) = state.counts(|msg| variant_of(msg) == Some(v.id));
            VariantSummaryRow {
                variant: v.id,
                label: variant_label(v),
                bandwidth: v.bandwidth,
                resolution: v.resolution,
                codecs: v.codecs.clone(),
                segments: v.segments,
                listed_s: v.listed_duration,
                // Pas encore mesurée (M1 de la revue) : jamais une estimation.
                reconstructed_s: None,
                led: led(errors, warnings, state.control_ended()),
                errors,
                warnings,
                encrypted: v.encryption.is_some(),
                error: v.error.as_ref().map(convert::net_short),
                analyzed: which == Some(VariantRef::Variant(v.id)),
                misaligned: misaligned.get(&v.id).copied().unwrap_or(0),
            }
        })
        .collect();
    let renditions = m
        .renditions
        .iter()
        .map(|r| {
            let key = format!("rendition:{}", r.id);
            let (errors, warnings) = state.counts(|msg| {
                msg.params
                    .iter()
                    .any(|(k, p)| *k == "playlist" && matches!(p, Param::Text(t) if *t == key))
            });
            RenditionSummaryRow {
                rendition: r.id,
                kind: rendition_kind(r.kind),
                name: r.name.clone(),
                language: r.language.clone(),
                group_id: r.group_id.clone(),
                led: led(errors, warnings, state.control_ended()),
                analyzed: which == Some(VariantRef::Rendition(r.id)),
            }
        })
        .collect();
    VariantsSummary {
        variants,
        renditions,
        tolerance_ms,
    }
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
    let rows = table
        .rows(from, count.min(MAX_OTT_PAGE), tolerance_ms)
        .into_iter()
        .map(|r| AlignmentRow {
            seq: r.seq,
            reconstructed: r.reconstructed,
            starts_s: r.starts_s,
            offsets_ms: r.offsets_ms,
            out_of_tolerance: r.out_of_tolerance,
        })
        .collect();
    AlignmentPage {
        variants: table.variants.clone(),
        shared: table.shared.clone(),
        base: table.base,
        total: table.len(),
        rows,
        tolerance_ms,
    }
}

fn node(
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
    } else if indexed {
        NodeState::Ok
    } else {
        NodeState::Pending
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
    let m = &state.manifest;
    let done = state.control_ended();
    let ts_root = matches!(inner.root.kind, NodeKind::TransportStream { .. });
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
            } else {
                Vec::new()
            };
            let reconstructed = state.reconstructed_of(v.id);
            node(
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
                },
                errors,
                warnings,
                sub,
                if analyzed { indexed && done } else { done },
            )
        })
        .collect();
    children.extend(m.renditions.iter().map(|r| {
        let key = format!("rendition:{}", r.id);
        let (errors, warnings) = state.counts(|msg| {
            msg.params
                .iter()
                .any(|(k, p)| *k == "playlist" && matches!(p, Param::Text(t) if *t == key))
        });
        node(
            key,
            NodeKind::Rendition {
                rendition: r.id,
                kind: rendition_kind(r.kind),
                language: r.language.clone(),
                name: r.name.clone(),
                analyzed: which == Some(VariantRef::Rendition(r.id)),
            },
            errors,
            warnings,
            Vec::new(),
            done,
        )
    }));
    let root = node(
        "manifest".to_owned(),
        NodeKind::Manifest {
            format: OttFormatName::Hls,
            live: m.live,
            encrypted: m.encrypted,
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

    /// Maître ouverte par une URL à identifiants : ses références relatives restent le texte du
    /// fichier, octet pour octet (relecture de la Tâche 17b, I2).
    #[test]
    #[ma_trace::covers("UI.MANIFEST.01")]
    fn manifest_text_keeps_relative_references_under_a_base_with_credentials() {
        // Base saisie avec identifiants (maître ouverte par `https://user:pw@…`) : les références
        // relatives restent octet pour octet ; seules celles qui portent un userinfo sont masquées.
        let creds = url::Url::parse("https://user:pw@cdn.example/live/master.m3u8").unwrap();
        let playlist = [
            "#EXTM3U",
            "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"fra\",URI=\"audio/fra.m3u8\"",
            "#EXT-X-SESSION-KEY:METHOD=AES-128,URI=\"../keys/k1\"",
            "#EXT-X-STREAM-INF:BANDWIDTH=6000000",
            "1080p/index.m3u8",
            "/abs/720p.m3u8",
            "#EXT-X-STREAM-INF:BANDWIDTH=3000000",
            "https://u2:p2@other.example/540p.m3u8",
            "#EXT-X-I-FRAME-STREAM-INF:URI=\"//u3:p3@other.example/if.m3u8\"",
        ];
        let shown: Vec<String> = playlist
            .iter()
            .map(|l| mask_credentials(l, Some(&creds)).into_owned())
            .collect();
        assert_eq!(shown.len(), playlist.len());
        assert_eq!(shown[..7], playlist[..7]);
        for l in &playlist[..7] {
            assert!(
                matches!(
                    mask_credentials(l, Some(&creds)),
                    std::borrow::Cow::Borrowed(_)
                ),
                "{l}"
            );
        }
        assert_eq!(shown[7], "https://other.example/540p.m3u8");
        assert_eq!(
            shown[8],
            "#EXT-X-I-FRAME-STREAM-INF:URI=\"https://other.example/if.m3u8\""
        );
    }

    /// Identifiants des références d'une playlist masqués par l'analyseur qui les résout, sous
    /// toutes leurs formes (revue de sécurité de la Tâche 17b).
    #[test]
    #[ma_trace::covers("UI.MANIFEST.01")]
    fn manifest_text_masks_credentials_as_the_resolver_reads_them() {
        let base = url::Url::parse("https://cdn.example/live/1080p/index.m3u8").unwrap();
        let m = |l: &str| mask_credentials(l, Some(&base)).into_owned();
        assert_eq!(
            m("https://user:pass@cdn.example/a.ts"),
            "https://cdn.example/a.ts"
        );
        assert_eq!(
            m("//user:pass@other.example/a.ts"),
            "https://other.example/a.ts"
        );
        assert_eq!(
            m("\\\\user:pass@other.example\\a.ts"),
            "https://other.example/a.ts"
        );
        assert_eq!(
            m("ht\ttps://us\ter:pa\nss@other.example/a.ts"),
            "https://other.example/a.ts"
        );
        assert_eq!(
            m("http:user:pass@other.example/a.ts"),
            "http://other.example/a.ts"
        );
        assert_eq!(
            m("https://user@other.example/a.ts"),
            "https://other.example/a.ts"
        );
        assert_eq!(
            m("#EXT-X-KEY:METHOD=AES-128,URI=\"//u:p@keys.example/k1\",IV=0x01"),
            "#EXT-X-KEY:METHOD=AES-128,URI=\"https://keys.example/k1\",IV=0x01"
        );
        assert_eq!(
            m("#EXT-X-MAP:URI=\"https://u:p@cdn.example/init.mp4\",BYTERANGE=\"1@0\""),
            "#EXT-X-MAP:URI=\"https://cdn.example/init.mp4\",BYTERANGE=\"1@0\""
        );
        // Sans base (chemin illisible) : la base de repli reconnaît encore les identifiants.
        assert_eq!(
            mask_credentials("//u:p@h.example/x.ts", None),
            "http://h.example/x.ts"
        );
        // Rien à masquer : la ligne d'origine, telle quelle (sans copie).
        for l in [
            "seg_0412.ts",
            "#EXTINF:6.000,",
            "#EXT-X-MAP:URI=\"init.mp4\"",
            "",
            "  ",
            "../a@b.ts",
        ] {
            assert!(
                matches!(
                    mask_credentials(l, Some(&base)),
                    std::borrow::Cow::Borrowed(_)
                ),
                "{l}"
            );
        }
        // Hors attribut d'URI, la lecture textuelle masque encore ce qui se lit comme une
        // autorité (revue finale C1) : jamais d'identifiants montrés.
        assert_eq!(
            m("#EXT-X-KEYFORMATURI=\"//u:p@h/\""),
            "#EXT-X-KEYFORMATURI=\"//h/\""
        );
        assert_eq!(m("http://u:p@[bad/x.ts"), "http://[bad/x.ts");
        // Grammaire du lecteur : espaces, faux `URI=` dans une valeur, noms en `-URI`, illisibles.
        assert_eq!(
            m("#EXT-X-KEY:METHOD=AES-128, URI=\"//u:p@k.example/k\""),
            "#EXT-X-KEY:METHOD=AES-128, URI=\"https://k.example/k\""
        );
        assert_eq!(
            m("#EXT-X-KEY:METHOD=AES-128,URI = \"//u:p@k.example/k\""),
            "#EXT-X-KEY:METHOD=AES-128,URI = \"https://k.example/k\""
        );
        assert_eq!(
            m("#EXT-X-MEDIA:NAME=\"a,URI=\",URI=\"//u:p@h.example/a.m3u8\""),
            "#EXT-X-MEDIA:NAME=\"a,URI=\",URI=\"https://h.example/a.m3u8\""
        );
        assert_eq!(
            m("#EXT-X-DATERANGE:ID=\"ad\",X-ASSET-URI=\"https://u:p@ads.example/x.m3u8\""),
            "#EXT-X-DATERANGE:ID=\"ad\",X-ASSET-URI=\"https://ads.example/x.m3u8\""
        );
        assert_eq!(
            m("#EXT-X-KEY:URI=\"//u:p@k.example/k\" junk"),
            "#EXT-X-KEY:URI=\"https://k.example/k\" junk"
        );
        assert_eq!(
            m("#EXT-X-KEY:URI=\"//u:p@k.example/k"),
            "#EXT-X-KEY:URI=\"https://k.example/k"
        );
        assert_eq!(
            m("  #EXT-X-MAP:URI=\"https:/u:p@cdn.example/i.mp4\""),
            "  #EXT-X-MAP:URI=\"https://cdn.example/i.mp4\""
        );
        // Ligne hostile de 1 Mio : parcours linéaire.
        let long = format!("#EXT-X-FOO:{}", "URI=\"a\",".repeat(150_000));
        let t = std::time::Instant::now();
        assert_eq!(mask_credentials(&long, Some(&base)), long.as_str());
        assert!(t.elapsed() < std::time::Duration::from_secs(5));
    }

    use super::*;

    /// Revue de la tâche 14 (I4) : la page de segments et les marques vérifient l'annulation de
    /// leur tâche à chaque ligne (ou page d'événements) : annulées après la 3e vérification,
    /// elles rendent `Cancelled` sans finir la page.
    #[test]
    fn segments_and_marks_check_cancellation() {
        use ma_testkit::hls::{HlsFixture, HlsSpec};
        let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 20));
        let files: Arc<dyn ma_open::Resolver> = Arc::new(ma_open::FsResolver);
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let manifest = ma_open::ott::open_manifest(
            &ma_open::Location::File(fx.dir().join(fx.master())),
            &files,
            &cancel,
        )
        .expect("manifeste");
        let ws = Arc::new(ma_store::Workspace::temporary().expect("espace"));
        let store = ws
            .create_store(ma_store::StoreOptions::default())
            .expect("base");
        let input = ma_open::ott::VariantInput {
            resolver: Arc::clone(&files),
            cache: ws.create_seg_cache().expect("cache"),
            cancel: Arc::clone(&cancel),
            workspace: Arc::clone(&ws),
            reconstructed: None,
        };
        let media = ma_open::Registry::mvp()
            .open_variant(&manifest, VariantRef::Variant(0), input, store)
            .expect("variante");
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
                line: 7
            })
        );
        assert_eq!(message_manifest_pos(&p[..1]), None);
    }

    #[test]
    fn hex_is_lowercase_pairs() {
        assert_eq!(hex(&[0x00, 0xfc, 0x30]), "00fc30");
    }
}
