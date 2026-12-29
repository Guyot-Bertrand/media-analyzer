//! Alignement d'une image d'un MP4/MOV sur ses autres pistes (spec M8 §3.4, MP4.ALIGN.01) :
//! cœur commun de `ma-align` avec le choix par période ([`ma_align::PeriodPicker`]).
//!
//! Toutes les pistes d'une période partagent l'horloge commune de la vidéo (`Timeline::common`,
//! listes d'édition de chaque piste comprises) : l'image `[T, T + D)` (T = instant de l'image
//! dans l'index, D = écart à l'image suivante en présentation, sinon à la précédente) est
//! cherchée dans le segment de piste de sa période (`FrameSpan.seg` = `BmffSample.period`), sans
//! décalage. Les règles (`Overlap` pour une trame audio, `LastAtOrBefore` pour des sous-titres ou
//! un audio non reconnu, `StartsIn` pour des données) et les statuts sont ceux du cœur ; aucune
//! unité d'un MP4 n'est sans instant ([`super::tracks`]).
//!
//! Une piste non vidéo coupée (échantillons au-delà de la fin du fichier, limite d'échantillons)
//! est `Partial` pour toute image qui finit après la fin de sa dernière unité : sa liste y est
//! incomplète, même index fini.
//!
//! Lectures : avancement (`complete`) d'abord, puis l'image, puis les pistes de la base, puis le
//! cœur (horizon, segments, unités de chaque piste).

use ma_align::{FactsCache, FrameSpan, PeriodPicker};
use ma_core::{AlignStatus, Alignment, PtsOrder};
use ma_store::ReadLane;

use super::index::BmffIndex;
use crate::registry::AlignError;

/// Durée de l'image `pres_idx` (90 kHz) : écart au PTS de l'image suivante en présentation,
/// sinon à celui de la précédente ; 0 pour une image seule. Saturé : un fichier forgé peut écarter
/// deux PTS de plus que `i64::MAX`.
pub(super) fn frame_duration(index: &BmffIndex, track: u32, pres_idx: u32) -> i64 {
    let pts = |p: u32| {
        index
            .decode_idx_of(track, p)
            .and_then(|d| index.entry(track, d))
            .map(|e| e.pts)
    };
    match (pts(pres_idx), pres_idx.checked_add(1).and_then(pts)) {
        (Some(a), Some(b)) => b.saturating_sub(a),
        (Some(a), None) => pres_idx
            .checked_sub(1)
            .and_then(pts)
            .map_or(0, |p| a.saturating_sub(p)),
        _ => 0,
    }
}

/// Unités des autres pistes rattachées à l'image `pres_idx` de la vidéo `video` (voir le
/// module).
///
/// # Errors
/// `UnknownVideo` (piste qui n'est pas une vidéo indexée), `NotPublished`, `Store`.
pub(super) fn aligned(
    index: &BmffIndex,
    cache: &FactsCache,
    video: u32,
    pres_idx: u32,
) -> Result<Alignment, AlignError> {
    if index.conf(video).is_none() {
        return Err(AlignError::UnknownVideo);
    }
    let complete = index.progress().complete;
    let d = index
        .decode_idx_of(video, pres_idx)
        .ok_or(AlignError::NotPublished)?;
    let entry = index.entry(video, d).ok_or(AlignError::NotPublished)?;
    let s = index
        .sample_on(ReadLane::Query, video, d)?
        .ok_or(AlignError::NotPublished)?;
    let tracks = index.store().tracks()?;
    let frame = FrameSpan {
        video,
        pres_idx,
        order: PtsOrder::Presentation,
        time: entry.pts,
        duration: frame_duration(index, video, pres_idx),
        seg: s.period,
        offset: s.offset,
        captions: s.captions(),
        start_lost: None,
    };
    let mut al = ma_align::align(
        index.store(),
        &frame,
        &tracks,
        &PeriodPicker,
        cache,
        complete,
    )?;
    let end = frame.time.saturating_add(frame.duration);
    for t in &mut al.tracks {
        if index.cut_of(t.pid).is_some_and(|cut| end > cut) {
            t.status = AlignStatus::Partial;
        }
    }
    Ok(al)
}

/// Images remontées au plus depuis la dernière image d'instant `≤ time` pour trouver celle de la
/// période voulue ([`frame_at_time`]).
const FRAME_SCAN: u32 = 64;

/// Image de la vidéo `video` qui porte l'instant `time` dans la période `seg` : la 1re image
/// publiée de la période dont l'intervalle `[T, T + D)` de l'alignement ([`frame_duration`],
/// `FrameSpan` de [`aligned`]) contient `time`, cherchée par dichotomie sur les rangs de
/// présentation (période lue au détail, instant en mémoire : les rangs suivent l'ordre des
/// périodes, puis des instants dans une période) puis en remontant au plus [`FRAME_SCAN`]
/// images (détail lu pour la période) ; son `decode_idx`.
///
/// # Errors
/// Lecture du détail en base (`Discarded`, `Sqlite`…).
pub(super) fn frame_at_time(
    index: &BmffIndex,
    lane: ReadLane,
    (video, seg, time): (u32, u32, i64),
) -> Result<Option<u32>, ma_store::StoreError> {
    let pts = |p: u32| {
        index
            .decode_idx_of(video, p)
            .and_then(|d| index.entry(video, d))
            .map(|e| e.pts)
    };
    // (période, instant) du rang de présentation `p`.
    let key = |p: u32| -> Result<Option<(u32, i64)>, ma_store::StoreError> {
        let Some(d) = index.decode_idx_of(video, p) else {
            return Ok(None);
        };
        let (Some(e), Some(s)) = (index.entry(video, d), index.sample_on(lane, video, d)?) else {
            return Ok(None);
        };
        Ok(Some((s.period, e.pts)))
    };
    let (mut lo, mut hi) = (0u32, index.published(video));
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if key(mid)?.is_some_and(|k| k <= (seg, time)) {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    let mut found = None;
    for p in (lo.saturating_sub(FRAME_SCAN)..lo).rev() {
        let (Some(t), Some(d)) = (pts(p), index.decode_idx_of(video, p)) else {
            continue;
        };
        if time < t || time >= t.saturating_add(frame_duration(index, video, p)) {
            continue;
        }
        if index
            .sample_on(lane, video, d)?
            .is_some_and(|s| s.period == seg)
        {
            found = Some(d);
        }
    }
    Ok(found)
}
