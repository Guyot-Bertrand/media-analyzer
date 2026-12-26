//! MP4 du moteur (M8b Tâche 17) : arbre des boîtes, détail et octets d'une boîte, résumé,
//! échantillon d'une image, fragments d'un fMP4 local comme segments.
//!
//! Le moteur n'émet aucun texte : notes et champs fautifs portent une clé Fluent (`box-note-*`,
//! `box-field-*`) et ses paramètres. Une portée inconnue est `InvalidRequest { segment }`, un
//! chemin qui ne mène à aucune boîte `InvalidRequest { path }`, une page d'octets trop longue
//! `InvalidRequest { len }`, une page d'entrées trop longue `InvalidRequest { count }`.

use std::sync::atomic::AtomicBool;

use ma_bmff::BoxState;
use ma_core::TrackKind;
use ma_open::{
    BmffKind, BmffMedia, BoxEntry, BoxError, BoxKnown, BoxNote, BoxScope, EMSG_TRACK, FormatKind,
    MediaFile, TrackInfo,
};
use ma_open::{GotoTarget, GroupKind, MapBlock};
use ma_store::ReadLane;

use crate::api::{
    ApiError, BmffKindName, BoxBytes, BoxDetail, BoxEntriesView, BoxFieldView, BoxKnownName,
    BoxPage, BoxScopeRef, BoxStateName, BoxView, MAX_BOX_BYTES_PAGE, MAX_BOX_ENTRIES, MAX_BOX_PAGE,
    Mp4FragmentSummary, Mp4Layout, Mp4SampleView, Mp4Summary, Mp4TrackRow, Mp4Untracked, MsgRef,
    NodeState, RequestField, SegmentPage, SegmentStateName, SegmentView, StreamKindName,
    UnsupportedReason,
};
use crate::api::{
    BoxGroupKind, BoxGroupView, BoxGroups, BoxLocation, BoxMap, BoxMapBlock, BoxPlace,
    BoxSearchPage, BoxTarget, FragmentAggregate, FragmentBlock, FragmentTimeline,
    INTERLEAVE_SLICE_S, Interleave, InterleaveSlice,
};
use crate::convert;

/// Forme d'un fichier ISO BMFF dans le contrat.
pub(crate) fn kind_name(k: BmffKind) -> BmffKindName {
    match k {
        BmffKind::Mp4 => BmffKindName::Mp4,
        BmffKind::Mov => BmffKindName::Mov,
        BmffKind::Fragmented => BmffKindName::Fragmented,
        BmffKind::Fragment => BmffKindName::Fragment,
    }
}

/// Forme décidée du média (après la lecture du `moov`).
pub(crate) fn kind_of(media: &dyn MediaFile) -> BmffKind {
    match media.format() {
        FormatKind::Bmff(k) => k,
        _ => BmffKind::Mp4,
    }
}

/// Média ISO BMFF, sinon `Unsupported { NotMp4 }`.
pub(crate) fn bmff_of(media: &dyn MediaFile) -> Result<&BmffMedia, ApiError> {
    media.bmff().ok_or(ApiError::Unsupported {
        reason: UnsupportedReason::NotMp4,
    })
}

/// fMP4 local (fragments sans table de segments) : ses fragments sont ses segments.
pub(crate) fn local_fragments(media: &dyn MediaFile) -> Option<&BmffMedia> {
    let b = media.bmff()?;
    let fragmented = matches!(kind_of(media), BmffKind::Fragmented | BmffKind::Fragment);
    (media.ott().is_none() && b.segment_table().is_none() && fragmented).then_some(b)
}

fn scope(s: BoxScopeRef) -> BoxScope {
    match s {
        BoxScopeRef::File => BoxScope::File,
        BoxScopeRef::Segment { index } => BoxScope::Segment(index),
        BoxScopeRef::Init { index } => BoxScope::Init(index),
    }
}

fn box_error(e: BoxError) -> ApiError {
    match e {
        BoxError::NoScope => ApiError::InvalidRequest {
            field: RequestField::Segment,
        },
        BoxError::NoBox => ApiError::InvalidRequest {
            field: RequestField::Path,
        },
        BoxError::TooLong => ApiError::InvalidRequest {
            field: RequestField::Len,
        },
        BoxError::Cancelled => ApiError::Cancelled,
        BoxError::Io(e) => convert::io_error(&e),
    }
}

fn state_name(s: &BoxState) -> BoxStateName {
    match s {
        BoxState::Ok => BoxStateName::Ok,
        BoxState::Truncated { .. } => BoxStateName::Truncated,
        BoxState::Overflow { .. } => BoxStateName::Overflow,
        BoxState::Opaque => BoxStateName::Opaque,
        BoxState::Invalid { .. } => BoxStateName::Invalid,
        BoxState::LimitReached => BoxStateName::LimitReached,
    }
}

fn known_name(k: BoxKnown) -> BoxKnownName {
    match k {
        BoxKnown::Decoded => BoxKnownName::Decoded,
        BoxKnown::Recognized => BoxKnownName::Recognized,
        BoxKnown::Unknown => BoxKnownName::Unknown,
    }
}

fn note_ref(n: &BoxNote) -> MsgRef {
    MsgRef {
        id: n.0.to_owned(),
        params: n
            .1
            .iter()
            .map(|(k, v)| ((*k).to_owned(), convert::param(v)))
            .collect(),
    }
}

fn box_view(e: BoxEntry) -> BoxView {
    let name = ma_bmff::box_info(e.header.kind, e.header.uuid.as_ref()).map(|i| i.name.to_owned());
    BoxView {
        path: e.path,
        kind: ma_bmff::fourcc_text(e.header.kind),
        name,
        known: known_name(e.known),
        offset: e.header.offset,
        size: e.header.size,
        header_len: e.header.header_len,
        has_children: e.has_children,
        state: state_name(&e.state),
        encrypted: e.encrypted,
        note: e.note.as_ref().map(note_ref),
        led: e.fault.map(convert::severity),
    }
}

/// Un niveau de l'arbre des boîtes (`Engine::boxes`).
pub(crate) fn boxes(
    media: &dyn MediaFile,
    s: BoxScopeRef,
    (path, from): (&[u32], u32),
    cancel: &AtomicBool,
) -> Result<BoxPage, ApiError> {
    let b = bmff_of(media)?;
    let (list, truncated) = b
        .boxes_from(scope(s), path, from, MAX_BOX_PAGE, cancel)
        .map_err(box_error)?;
    Ok(BoxPage {
        boxes: list.into_iter().map(box_view).collect(),
        truncated,
    })
}

/// Détail d'une boîte (`Engine::box_detail`).
pub(crate) fn box_detail(
    media: &dyn MediaFile,
    video: Option<u32>,
    s: BoxScopeRef,
    path: &[u32],
    (from, count): (u64, u32),
    cancel: &AtomicBool,
) -> Result<BoxDetail, ApiError> {
    if count > MAX_BOX_ENTRIES {
        return Err(ApiError::InvalidRequest {
            field: RequestField::Count,
        });
    }
    let b = bmff_of(media)?;
    let d = b
        .box_detail(scope(s), path, from, count, cancel)
        .map_err(box_error)?;
    // Événements portés par la boîte (`emsg`) : offsets de la ressource.
    let base = scope_start(b, s);
    let events = if &d.header.kind == b"emsg" {
        let start = base + d.header.offset;
        crate::ott::events_in(media, video, start..start + d.header.size.max(1), 16)?
    } else {
        Vec::new()
    };
    Ok(BoxDetail {
        kind: ma_bmff::fourcc_text(d.header.kind),
        name: d.info.map(|i| i.name.to_owned()),
        spec: d.info.map(|i| i.spec.to_owned()),
        known: known_name(d.known),
        state: state_name(&d.state),
        offset: d.header.offset,
        size: d.header.size,
        header_len: d.header.header_len,
        large: d.header.large,
        version: d.version,
        flags: d.flags,
        fields: d
            .fields
            .iter()
            .map(|f| BoxFieldView {
                name: f.name.to_owned(),
                value: convert::param(&f.value),
                note: f.note.as_ref().map(note_ref),
                led: f.fault.map(convert::severity),
            })
            .collect(),
        entries: d.entries.map(|(total, columns, rows)| BoxEntriesView {
            total,
            from,
            columns: columns.into_iter().map(str::to_owned).collect(),
            rows: rows
                .iter()
                .map(|r| r.iter().map(convert::param).collect())
                .collect(),
        }),
        events,
        message: d.message,
    })
}

/// Début de la portée dans la ressource (0 si elle est inconnue : l'erreur vient d'ailleurs).
fn scope_start(b: &BmffMedia, s: BoxScopeRef) -> u64 {
    match s {
        BoxScopeRef::File => 0,
        BoxScopeRef::Segment { index } => match b.segment_table() {
            Some(t) => t.rows(index, 1).first().map_or(0, |r| r.virt.start),
            None => b.fragment_row(index).map_or(0, |r| r.range.start),
        },
        BoxScopeRef::Init { index } => b
            .segment_table()
            .and_then(|t| t.inits().get(index as usize).map(|i| i.virt.start))
            .unwrap_or(0),
    }
}

/// Octets d'une boîte (`Engine::box_bytes`).
pub(crate) fn box_bytes(
    media: &dyn MediaFile,
    s: BoxScopeRef,
    path: &[u32],
    (from, len): (u64, u32),
    cancel: &AtomicBool,
) -> Result<BoxBytes, ApiError> {
    if len > MAX_BOX_BYTES_PAGE {
        return Err(ApiError::InvalidRequest {
            field: RequestField::Len,
        });
    }
    let b = bmff_of(media)?;
    let d = b
        .box_bytes(scope(s), path, from, len, cancel)
        .map_err(box_error)?;
    let mut hex = String::with_capacity(d.bytes.len() * 2);
    for x in &d.bytes {
        use std::fmt::Write as _;
        let _ = write!(hex, "{x:02x}");
    }
    Ok(BoxBytes {
        from,
        total: d.total,
        hex,
    })
}

/// Nature d'une piste MP4 dans l'arbre (une vidéo non analysée reste une vidéo).
pub(crate) fn stream_kind(t: &TrackInfo) -> StreamKindName {
    if &t.handler == b"vide" {
        return StreamKindName::Video;
    }
    match t.kind {
        TrackKind::Audio(c) => StreamKindName::Audio {
            codec: c.map(convert::audio_codec),
        },
        TrackKind::Subtitles => StreamKindName::Subtitles,
        TrackKind::Teletext => StreamKindName::Teletext,
        TrackKind::Scte35 => StreamKindName::Scte35,
        TrackKind::VideoOther => StreamKindName::Video,
        TrackKind::Data => StreamKindName::Data,
    }
}

/// Durée d'une piste : somme des durées de ses échantillons lus, sinon durée du `mdhd`.
pub(crate) fn track_duration(t: Option<&TrackInfo>, ticks: u64) -> Option<f64> {
    let t = t?;
    let ts = f64::from(t.timescale);
    if t.timescale == 0 {
        return None;
    }
    #[expect(clippy::cast_precision_loss, reason = "durée affichée")]
    let d = if ticks > 0 {
        ticks as f64 / ts
    } else if t.media_duration > 0 {
        t.media_duration as f64 / ts
    } else {
        return None;
    };
    Some(d)
}

/// Résumé d'un MP4 (`Engine::mp4_summary`).
pub(crate) fn summary(media: &dyn MediaFile) -> Result<Mp4Summary, ApiError> {
    let b = bmff_of(media)?;
    let kind = kind_of(media);
    let (s, _) = b.structure();
    let mut ids: Vec<u32> = s
        .movies
        .iter()
        .flat_map(|m| m.tracks.iter().map(|t| t.track_id))
        .chain(s.lone_tracks.iter().copied())
        .filter(|&id| id != EMSG_TRACK)
        .collect();
    let mut seen = std::collections::HashSet::new();
    ids.retain(|id| seen.insert(*id));
    let tracks = ids
        .into_iter()
        .map(|id| {
            let info = s.track(id);
            let stats = s.stats_of(id).copied();
            let duration_s = track_duration(info, stats.map_or(0, |x| x.ticks));
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                clippy::cast_precision_loss,
                reason = "débit affiché, positif et borné"
            )]
            let mean_bps = stats
                .zip(duration_s)
                .filter(|(_, d)| *d > 0.0)
                .map(|(x, d)| (x.bytes as f64 * 8.0 / d) as u64);
            Mp4TrackRow {
                track_id: id,
                kind: info.map_or(StreamKindName::Data, stream_kind),
                handler: info.map_or_else(String::new, |t| ma_bmff::fourcc_text(t.handler)),
                codec: info.and_then(|t| t.codec).map(ma_bmff::fourcc_text),
                duration_s,
                samples: stats.map_or(0, |x| x.samples),
                mean_bps,
                encrypted: info.is_some_and(|t| t.encrypted),
                timescale: info.map(|t| t.timescale),
                edits: info.map(|t| t.edits),
            }
        })
        .collect();
    let fragmented = matches!(kind, BmffKind::Fragmented | BmffKind::Fragment);
    // Discontinuités de `tfdt` et événements : relus dans le rapport et la table des événements
    // (rien n'est relu du fichier).
    let (tfdt_gaps, events) = if fragmented {
        let store = media.store();
        let se = |e: ma_store::StoreError| convert::store_error(&e);
        let filter = ma_store::MessageFilter {
            ids: vec![ma_bmff::messages::MP4_TFDT_GAP.id.to_owned()],
            ..ma_store::MessageFilter::default()
        };
        let c = store.message_counts(&filter).map_err(se)?;
        let events = store.event_count(ReadLane::Query, None).map_err(se)?;
        (Some(c.errors + c.warnings + c.infos), Some(events))
    } else {
        (None, None)
    };
    let fragments = fragmented.then(|| {
        let list = b.fragments();
        let rows = list.rows(0, list.len());
        let durations = rows.iter().filter_map(|r| r.duration_s);
        let (min_s, max_s) =
            durations.fold((None, None), |(lo, hi): (Option<f64>, Option<f64>), d| {
                (
                    Some(lo.map_or(d, |x| x.min(d))),
                    Some(hi.map_or(d, |x| x.max(d))),
                )
            });
        Mp4FragmentSummary {
            count: list.len(),
            min_s,
            max_s,
            sidx: s.sidx,
            cmaf: s.brands.as_ref().is_some_and(ma_bmff::Brands::is_cmaf),
            tfdt_gaps,
            events,
        }
    });
    let u = s.untracked;
    Ok(Mp4Summary {
        kind: kind_name(kind),
        tracks,
        fragments,
        untracked: (u.trafs > 0).then_some(Mp4Untracked {
            trafs: u.trafs,
            samples: u.samples,
            bytes: u.bytes,
        }),
        layout: s.layout.map(|l| Mp4Layout {
            moov_offset: l.moov.map(|m| m.0),
            moov_size: l.moov.map(|m| m.1),
            moov_after_mdat: l.moov_after_mdat,
            mdat_count: l.mdat_count,
            mdat_bytes: l.mdat_bytes,
        }),
    })
}

/// Échantillon MP4 de l'image `decode_idx` de la vidéo `video` (`FrameData::mp4`).
pub(crate) fn sample_view(
    media: &dyn MediaFile,
    video: u32,
    decode_idx: u32,
) -> Option<Mp4SampleView> {
    let b = media.bmff()?;
    let (s, timescale) = b.sample_info(video, decode_idx)?;
    let fragmented = matches!(kind_of(media), BmffKind::Fragmented | BmffKind::Fragment);
    Some(Mp4SampleView {
        track_id: video,
        sample: s.sample,
        dts: s.dts_raw,
        timescale,
        cts_offset: s.cts_offset,
        offset: s.offset,
        size: s.size,
        chunk: (!fragmented).then_some(s.chunk_or_fragment),
        fragment: fragmented.then(|| s.chunk_or_fragment.saturating_sub(1)),
    })
}

/// Fragments d'un fMP4 local comme lignes de la table des segments (`Engine::segments`).
pub(crate) fn fragment_segments(
    media: &dyn MediaFile,
    name: &str,
    (from, count): (u32, u32),
    cancel: &dyn Fn() -> bool,
) -> Result<SegmentPage, ApiError> {
    let b = local_fragments(media).ok_or_else(crate::ott::not_ott)?;
    let list = b.fragments();
    let store = media.store();
    let indexed = media.progress().complete;
    let len = media.progress().bytes_total;
    let se = |e: ma_store::StoreError| convert::store_error(&e);
    let rows = list.rows(from, count.min(crate::ott::MAX_OTT_PAGE).saturating_add(1));
    let mut out = Vec::new();
    for (i, r) in rows
        .iter()
        .enumerate()
        .take(count.min(crate::ott::MAX_OTT_PAGE) as usize)
    {
        if cancel() {
            return Err(ApiError::Cancelled);
        }
        let end = r.range.end.min(len.max(r.range.start));
        let next_first = rows.get(i + 1).and_then(|n| n.first_frame).or_else(|| {
            b.fragment_row(r.index.saturating_add(1))
                .and_then(|n| n.first_frame)
        });
        let frames = r
            .first_frame
            .map(|f| f..next_first.unwrap_or(f.saturating_add(1)).max(f));
        let (errors, warnings) = store
            .span_counts(ReadLane::Query, r.range.start..end, frames)
            .map_err(se)?;
        let events = store
            .event_count(
                ReadLane::Query,
                Some(ma_store::EventFilter {
                    segment: u32::MAX,
                    bytes: r.range.start..end,
                }),
            )
            .map_err(se)?;
        out.push(SegmentView {
            index: r.index,
            seq: r.sequence.map_or(u64::from(r.index), u64::from),
            uri: name.to_owned(),
            reconstructed: false,
            start_s: r.start_s,
            duration_s: r.duration_s,
            measured: true,
            size: Some(end - r.range.start),
            state: SegmentStateName::Read,
            error: None,
            led: if errors > 0 {
                NodeState::Error
            } else if warnings > 0 {
                NodeState::Warning
            } else if indexed {
                NodeState::Ok
            } else {
                NodeState::Pending
            },
            errors,
            warnings,
            events: u32::try_from(events).unwrap_or(u32::MAX),
            first_frame: r.first_frame,
            marks: Vec::new(),
            origin: None,
            period: None,
            number: None,
            time: None,
            manifest_events: None,
        });
    }
    Ok(SegmentPage {
        total: list.len(),
        rows: out,
        tallies: None,
    })
}

/// Premier niveau des boîtes du segment `segment` (`SegmentDetail::boxes`) ; `None` hors MP4.
pub(crate) fn segment_boxes(
    media: &dyn MediaFile,
    segment: u32,
    cancel: &AtomicBool,
) -> Result<Option<BoxPage>, ApiError> {
    if media.bmff().is_none() {
        return Ok(None);
    }
    boxes(
        media,
        BoxScopeRef::Segment { index: segment },
        (&[], 0),
        cancel,
    )
    .map(Some)
}

// ------------------------------------------------------------------ onglet Boîtes (Tâche 17b)

fn map_block(b: MapBlock) -> BoxMapBlock {
    BoxMapBlock {
        path: b.entry.path,
        kind: ma_bmff::fourcc_text(b.entry.header.kind),
        offset: b.entry.header.offset,
        size: b.entry.header.size,
        known: known_name(b.entry.known),
        led: b.entry.fault.map(convert::severity),
        events: b.events,
    }
}

/// Carte des boîtes (`Engine::box_map`).
pub(crate) fn box_map(
    media: &dyn MediaFile,
    s: BoxScopeRef,
    path: &[u32],
    cancel: &AtomicBool,
) -> Result<BoxMap, ApiError> {
    let d = bmff_of(media)?
        .box_map(scope(s), path, cancel)
        .map_err(box_error)?;
    Ok(BoxMap {
        total: d.total,
        top: d.top.into_iter().map(map_block).collect(),
        levels: d
            .levels
            .into_iter()
            .map(|l| l.into_iter().map(map_block).collect())
            .collect(),
        truncated: d.truncated,
    })
}

/// Entrelacement des pistes (`Engine::interleave`).
pub(crate) fn interleave(
    media: &dyn MediaFile,
    cancel: &AtomicBool,
) -> Result<Interleave, ApiError> {
    let d = bmff_of(media)?.interleave(cancel).map_err(box_error)?;
    Ok(Interleave {
        slice_s: INTERLEAVE_SLICE_S,
        slices: d
            .slices
            .into_iter()
            .map(|x| InterleaveSlice {
                start_s: x.start_s,
                bytes: x.bytes,
                first_offset: x.first_offset,
                end_offset: x.end_offset,
            })
            .collect(),
        truncated: d.truncated,
    })
}

/// Frise des fragments (`Engine::fragment_timeline`).
pub(crate) fn fragment_timeline(
    media: &dyn MediaFile,
    (from_s, to_s): (Option<f64>, Option<f64>),
    cancel: &AtomicBool,
) -> Result<FragmentTimeline, ApiError> {
    let shifts = ma_open::ott::presentation_shifts(media);
    let d = bmff_of(media)?
        .fragment_timeline(from_s, to_s, shifts.as_ref(), cancel)
        .map_err(box_error)?;
    Ok(FragmentTimeline {
        blocks: d
            .blocks
            .into_iter()
            .map(|b| FragmentBlock {
                segment: b.segment,
                fragment: b.fragment,
                track: b.track,
                tfdt_s: b.tfdt_s,
                start_s: b.start_s,
                duration_s: b.duration_s,
                rap: b.rap,
                emsg: b.emsg,
                sidx: b.sidx,
                gap_s: b.gap_s,
                reconstructed: b.reconstructed,
            })
            .collect(),
        aggregates: d
            .aggregates
            .into_iter()
            .map(|a| FragmentAggregate {
                from_s: a.from_s,
                to_s: a.to_s,
                fragments: a.fragments,
                gaps: a.gaps,
                overlaps: a.overlaps,
                emsg: a.emsg,
            })
            .collect(),
    })
}

/// Groupes de l'arbre (`Engine::box_groups`).
pub(crate) fn box_groups(
    media: &dyn MediaFile,
    s: BoxScopeRef,
    group: Option<u32>,
    cancel: &AtomicBool,
) -> Result<BoxGroups, ApiError> {
    let list = bmff_of(media)?
        .box_groups(scope(s), group, cancel)
        .map_err(box_error)?;
    Ok(BoxGroups {
        groups: list
            .into_iter()
            .map(|g| BoxGroupView {
                index: g.index,
                kind: match g.kind {
                    GroupKind::Hour => BoxGroupKind::Hour,
                    GroupKind::TenMinutes => BoxGroupKind::TenMinutes,
                    GroupKind::Count => BoxGroupKind::Count,
                },
                start_s: g.start_s,
                first: g.first,
                count: g.count,
                led: g.fault.map(convert::severity),
                first_rank: g.first_rank,
                end_rank: g.end_rank,
            })
            .collect(),
    })
}

/// « Aller à » (`Engine::box_goto`).
pub(crate) fn box_goto(
    media: &dyn MediaFile,
    s: BoxScopeRef,
    target: BoxTarget,
    cancel: &AtomicBool,
) -> Result<Option<BoxLocation>, ApiError> {
    let t = match target {
        BoxTarget::Offset { offset } => GotoTarget::Offset(offset),
        BoxTarget::Time { time_s } => GotoTarget::Time(time_s),
    };
    Ok(bmff_of(media)?
        .box_goto(scope(s), t, cancel)
        .map_err(box_error)?
        .map(|l| BoxLocation {
            path: l.path,
            offset: l.place.offset,
            fragment: l.place.fragment,
        }))
}

/// Recherche des boîtes (`Engine::box_search`).
pub(crate) fn box_search(
    media: &dyn MediaFile,
    s: BoxScopeRef,
    (kind, with_message, from): (Option<&str>, bool, u32),
    cancel: &AtomicBool,
) -> Result<BoxSearchPage, ApiError> {
    let p = bmff_of(media)?
        .box_search(scope(s), kind, with_message, from, cancel)
        .map_err(box_error)?;
    Ok(BoxSearchPage {
        total: p.total,
        hits: p.hits,
        places: p
            .places
            .into_iter()
            .map(|x| BoxPlace {
                offset: x.offset,
                fragment: x.fragment,
            })
            .collect(),
        capped: p.capped,
    })
}
