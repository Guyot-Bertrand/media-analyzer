//! Choix par période : conteneurs à horloge commune (MP4, fMP4), où toutes les pistes d'une
//! période partagent le repère de la vidéo (spec M8 §3.4, MP4.ALIGN.01).

use ma_core::TrackHorizon;
use ma_store::{MAX_UNIT_TICKS, TrackRow};

use crate::core::{Candidate, FrameSpan, Picked, SegmentPicker};
use crate::facts::TrackFacts;

/// Candidat : le segment de piste de numéro `frame.seg` (la période de l'image), décalage nul ;
/// jamais ambigu, jamais d'unité d'une autre période ; sans borne en position. Couvert si
/// l'horizon de la piste a passé `(frame.seg, time + duration + MAX_UNIT_TICKS)` (l'index
/// complet est vu par le cœur).
#[derive(Debug, Clone, Copy, Default)]
pub struct PeriodPicker;

impl SegmentPicker for PeriodPicker {
    fn pick(
        &self,
        _track: &TrackRow,
        facts: &TrackFacts,
        horizon: Option<TrackHorizon>,
        frame: &FrameSpan,
    ) -> Picked {
        let candidates = facts
            .segs
            .binary_search_by_key(&frame.seg, |k| k.seg)
            .ok()
            .map(|i| Candidate {
                track_seg: facts.segs[i],
                delta: 0,
            })
            .into_iter()
            .collect();
        let end = frame
            .time
            .saturating_add(frame.duration)
            .saturating_add(MAX_UNIT_TICKS);
        let covered =
            horizon.is_some_and(|h| h.seg > frame.seg || (h.seg == frame.seg && h.time >= end));
        Picked {
            candidates,
            ambiguous: false,
            covered,
            position: None,
        }
    }
}
