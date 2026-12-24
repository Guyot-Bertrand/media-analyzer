//! Fenêtre d'un direct (`DASH.LIVE.01`) : `SegmentTemplate` à `$Number$` sans `SegmentTimeline`
//! d'un MPD dynamique, calculée à l'heure `now` fournie par l'appelant (horloge de la machine en
//! production, horloge fixée en test). Le MPD n'est jamais relu.

use ma_core::{Param, Severity};

use crate::messages::{DASH_LIVE_WINDOW, sub_family};
use crate::rules::text;
use crate::time::format_datetime;
use crate::{DateTime, Finding, Mpd, MpdType, RepRef};

/// Fenêtre de numéros (`$Number$`) disponibles à l'heure du calcul, bornes comprises, et son
/// information `dash-live-window` (`now`, `first`, `last`) au chemin de la Representation.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveWindow {
    pub first: u64,
    pub last: u64,
    pub finding: Finding,
}

/// Fenêtre de la Representation `rep` à l'heure `now` (ISO/IEC 23009-1 §5.3.9.5.3) :
/// dernier numéro = `startNumber` + ⌊(`now` − `availabilityStartTime` − début de la Period) /
/// durée⌋ − 1, premier = dernier + 1 − ⌊`timeShiftBufferDepth` / durée⌋ (au moins
/// `startNumber` ; `startNumber` sans `timeShiftBufferDepth`).
///
/// Hors périmètre (direct complet en M14) : `availabilityTimeOffset` n'est pas lu, et `last`
/// n'est pas borné à la fin d'une Period à `@duration`.
///
/// `None` : MPD statique, `availabilityStartTime` absent, rang inconnu, modèle sans `$Number$`,
/// avec timeline ou sans `@duration`, ou aucun segment encore disponible.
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
    if !media.contains("$Number") || templates.iter().any(|t| t.common.timeline.is_some()) {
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
    let seg_ns = u128::from(d).checked_mul(1_000_000_000)? / u128::from(timescale);
    if seg_ns == 0 {
        return None;
    }
    let elapsed = now
        .unix_ns
        .checked_sub(ast.unix_ns)?
        .checked_sub(i128::from(p.resolved_start.0))?;
    let available = u128::try_from(elapsed).ok()? / seg_ns;
    if available == 0 {
        return None;
    }
    let available = u64::try_from(available).unwrap_or(u64::MAX);
    let last = start_number.saturating_add(available - 1);
    let first = match mpd.time_shift_buffer_depth {
        None => start_number,
        Some(tsbd) => {
            let depth = u64::try_from(u128::from(tsbd.0) / seg_ns)
                .unwrap_or(u64::MAX)
                .max(1);
            last.saturating_add(1)
                .saturating_sub(depth)
                .max(start_number)
        }
    };
    let finding = Finding {
        pos: r.pos.clone(),
        def: &DASH_LIVE_WINDOW,
        severity: Severity::Info,
        sub_family: sub_family(&DASH_LIVE_WINDOW),
        params: vec![
            ("now", text(&format_datetime(now))),
            ("first", Param::UInt(first)),
            ("last", Param::UInt(last)),
        ],
    };
    Some(LiveWindow {
        first,
        last,
        finding,
    })
}
