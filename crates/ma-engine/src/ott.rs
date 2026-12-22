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

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::sync::Arc;

use ma_core::{Param, Severity};
use ma_net::HttpClient;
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

/// Manifeste d'une session (M8a) : état partagé, variante ouverte, client réseau.
#[derive(Clone)]
pub(crate) struct OttCtx {
    pub state: Arc<ManifestState>,
    /// Variante ou rendu de la session ; `None` : manifeste seul.
    pub which: Option<VariantRef>,
    /// Clients réseau de la session (le sien, et celui du contrôle) : leurs connexions non
    /// vérifiées sont relevées par `Core::tls_check`.
    pub clients: Vec<Arc<HttpClient>>,
    /// Hôtes déjà signalés (`Event::TlsInsecure`), une fois par session.
    pub tls_seen: BTreeSet<String>,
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
    table_of(media)?;
    let page = events(media, video, 1, MAX_DETAIL_EVENTS, Some(segment))?;
    let psi = page
        .rows
        .iter()
        .filter_map(|e| match e.source {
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
        })
        .take(MAX_DETAIL_PACKETS)
        .collect();
    Ok(SegmentDetail {
        index: segment,
        psi,
        events: page.rows,
    })
}

/// Marques de la barre de position (`Engine::ott_marks`).
///
/// # Errors
/// `Unsupported { NotOtt }`, `InvalidRequest { buckets }`, erreurs de la base.
pub(crate) fn ott_marks(media: &dyn MediaFile, buckets: u32) -> Result<OttMarks, ApiError> {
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

/// Texte d'une playlist, avec les lignes des segments reconstitués à leur place
/// (`Engine::manifest_text`, HLS.RECON.07).
///
/// # Errors
/// `InvalidRequest { playlist }` : playlist absente ou non lue.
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
            text: t.to_owned(),
            errors,
            warnings,
            infos,
        }
    };
    let recon_pair = |segment: u32, p: &ma_open::ott::SegmentPlan| {
        let extinf = p
            .declared_duration
            .map_or_else(|| "#EXTINF:".to_owned(), |d| format!("#EXTINF:{d:.3},"));
        [extinf, p.uri.to_string()].map(|text| ManifestLine {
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

/// Emplacement du manifeste en texte (URL sans identifiants, ou chemin).
fn location_text(m: &OttManifest) -> String {
    match &m.location {
        ma_open::Location::File(p) => p.display().to_string(),
        ma_open::Location::Url(u) => {
            let mut u = u.clone();
            let _ = u.set_username("");
            let _ = u.set_password(None);
            u.to_string()
        }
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

/// Durée des segments reconstitués de la variante `variant` : nombre × durée moyenne listée.
fn reconstructed_seconds(state: &ManifestState, v: &ma_open::ott::OttVariant) -> Option<f64> {
    let r = state.reconstructed_of(v.id)?;
    let mean = if v.listed > 0 {
        v.listed_duration / f64::from(v.listed)
    } else {
        0.0
    };
    #[allow(clippy::cast_precision_loss)] // au plus `MAX_SEGMENTS` segments
    Some(r.len() as f64 * mean)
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
                reconstructed_s: reconstructed_seconds(state, v).unwrap_or(0.0),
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
                    reconstructed_s: (analyzed && indexed)
                        .then(|| reconstructed_seconds(state, v))
                        .flatten(),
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
    use super::*;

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
