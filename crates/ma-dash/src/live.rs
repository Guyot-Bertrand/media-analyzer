//! Fenêtre d'un direct (`DASH.LIVE.01`) : `SegmentTemplate` à durée fixe (`@duration`, sans
//! `SegmentTimeline`) d'un MPD dynamique, calculée à l'heure `now` fournie par l'appelant (horloge
//! de la machine en production, horloge fixée en test). Le MPD n'est jamais relu.

use std::ops::Range;

use ma_core::{Param, Severity};

use crate::messages::{DASH_LIVE_WINDOW, DASH_LIVE_WINDOW_EMPTY, sub_family};
use crate::rules::text;
use crate::time::format_datetime;
use crate::{DateTime, Finding, MAX_SEGMENTS_PER_REPRESENTATION, Mpd, MpdType, RepRef};

const NS: u128 = 1_000_000_000;

/// Numéros (`$Number$`) disponibles à l'heure du calcul, et leur information au chemin de la
/// Representation : `dash-live-window` (`now`, `first`, `last`), ou `dash-live-window-empty`
/// (`now`, `reason` : `none`) si aucun ne l'est (Period pas commencée, ou sortie de la fenêtre).
#[derive(Debug, Clone, PartialEq)]
pub struct LiveWindow {
    pub numbers: Range<u64>,
    /// Vrai si seuls les [`MAX_SEGMENTS_PER_REPRESENTATION`] derniers sont gardés.
    pub capped: bool,
    /// Vrai si la Period est finie à l'heure du calcul : tous ses segments sont publiés.
    pub ended: bool,
    pub finding: Finding,
}

/// Fenêtre de la Representation `rep` à l'heure `now` (ISO/IEC 23009-1 §5.3.9.5.3) :
/// dernier numéro = `startNumber` + ⌊(`now` − `availabilityStartTime` − début de la Period) /
/// durée⌋ − 1, premier = dernier + 1 − ⌈`timeShiftBufferDepth` / durée⌉ (au moins
/// `startNumber` ; `startNumber` sans `timeShiftBufferDepth`). Une Period de durée connue la borne :
/// finie, il n'en reste que ce que `timeShiftBufferDepth` garde.
///
/// Hors périmètre (direct complet en M14) : `availabilityTimeOffset` n'est pas lu.
///
/// `None` : MPD statique, `availabilityStartTime` absent, rang inconnu, modèle sans `$Number$` ni
/// `$Time$`, avec timeline ou sans `@duration`.
#[must_use]
pub fn live_window(mpd: &Mpd, rep: RepRef, now: DateTime) -> Option<LiveWindow> {
    if mpd.kind != MpdType::Dynamic {
        return None;
    }
    let ast = mpd.availability_start_time?;
    let p = mpd.periods.get(usize::try_from(rep.period).ok()?)?;
    let a = p.adaptation_sets.get(usize::try_from(rep.set).ok()?)?;
    let r = a.representations.get(usize::try_from(rep.rep).ok()?)?;
    let templates: Vec<_> = [&r.segment_info, &a.segment_info, &p.segment_info]
        .into_iter()
        .filter_map(|l| l.template.as_ref())
        .collect();
    let media = templates.iter().find_map(|t| t.media.as_deref())?;
    if !(media.contains("$Number") || media.contains("$Time"))
        || templates.iter().any(|t| t.common.timeline.is_some())
    {
        return None;
    }
    let d = templates.iter().find_map(|t| t.common.duration)?;
    let timescale = templates
        .iter()
        .find_map(|t| t.common.timescale)
        .unwrap_or(1)
        .max(1);
    let start_number = templates
        .iter()
        .find_map(|t| t.common.start_number)
        .unwrap_or(1);
    if d == 0 {
        return None;
    }
    // Segments entiers en `ns` nanosecondes ; calcul exact : la durée d'un segment, en
    // nanosecondes, peut ne pas être entière.
    let seg = u128::from(d).saturating_mul(NS);
    let ticks = |ns: u128| ns.saturating_mul(u128::from(timescale));
    // Avant le début, ou horloge en retard : rien n'est disponible.
    let elapsed = now
        .unix_ns
        .saturating_sub(ast.unix_ns)
        .saturating_sub(i128::from(p.resolved_start.0));
    let elapsed = u128::try_from(elapsed).unwrap_or(0);
    let available = ticks(elapsed) / seg;
    let first = mpd.time_shift_buffer_depth.map_or(0, |depth| {
        available.saturating_sub(ticks(u128::from(depth.0)).div_ceil(seg).max(1))
    });
    let period = p.resolved_duration.map(|d| u128::from(d.0));
    let end = period.map_or(available, |d| available.min(ticks(d).div_ceil(seg)));
    let kept = first.max(end.saturating_sub(u128::from(MAX_SEGMENTS_PER_REPRESENTATION)));
    let number = |rank: u128| start_number.saturating_add(u64::try_from(rank).unwrap_or(u64::MAX));
    let numbers = number(kept.min(end))..number(end);
    let (def, mut params) = if numbers.is_empty() {
        let reason = ("reason", text("none"));
        (&DASH_LIVE_WINDOW_EMPTY, vec![reason])
    } else {
        let bounds = vec![
            ("first", Param::UInt(numbers.start)),
            ("last", Param::UInt(numbers.end - 1)),
        ];
        (&DASH_LIVE_WINDOW, bounds)
    };
    params.insert(0, ("now", text(&format_datetime(now))));
    Some(LiveWindow {
        capped: kept > first && !numbers.is_empty(),
        ended: period.is_some_and(|d| elapsed >= d),
        numbers,
        finding: Finding {
            pos: r.pos.clone(),
            def,
            severity: Severity::Info,
            sub_family: sub_family(def),
            params,
        },
    })
}
