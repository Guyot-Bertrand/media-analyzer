//! Contrôles du MPD sans réseau (`DASH.CHECK.02` à `.04`, `.10`, `.11`, `DASH.PERIOD.02`,
//! `DASH.EVENT.03`, `DASH.LIVE.01`, `DASH.ENC.01`) : un constat par (chemin, message), au plus
//! [`MAX_FINDINGS_PER_MESSAGE`] par message. Arithmétique vérifiée : aucune valeur du MPD ne
//! fait paniquer.

use std::collections::{HashMap, HashSet};

use ma_core::{MsgDef, Param, Severity};

use crate::messages::{
    DASH_ADAPTATIONSET_MIXED, DASH_BANDWIDTH_DUPLICATE, DASH_DUPLICATE_ID, DASH_EVENT_AFTER_PERIOD,
    DASH_EVENT_ID_CONFLICT, DASH_FINDINGS_CAPPED, DASH_LIVE_MPD, DASH_MALFORMED_ATTRIBUTE,
    DASH_MISSING_ATTRIBUTE, DASH_NO_SEGMENT_INFO, DASH_PERIOD_EMPTY, DASH_PERIOD_GAP,
    DASH_PERIOD_OVERLAP, DASH_PERIOD_SUM_MISMATCH, DASH_SEGMENT_TOO_LONG, DASH_TEMPLATE_INVALID,
    DASH_TIMELINE_GAP, DASH_TIMELINE_OUTSIDE_PERIOD, DASH_TIMELINE_OVERLAP,
    DASH_TIMELINE_REPEAT_INVALID, DASH_XLINK_UNRESOLVED, sub_family,
};
use crate::{
    AdaptationSet, ElementPath, Finding, MAX_FINDINGS_PER_MESSAGE, MAX_PARAM_CHARS, Mpd, MpdType,
    MultiCommon, Nanos, Period, Pos, Representation, Timeline, Url, profile, protection,
};

/// Messages des règles DASH-IF IOP (texte terminé par « (DASH-IF IOP) »).
pub const IOP_RULES: &[&str] = &["dash-adaptationset-mixed"];

/// Entrées `S` examinées au plus par timeline (bornée par la lecture, revérifiée ici).
const MAX_TIMELINE_STEPS: u64 = 200_000;

struct Out {
    findings: Vec<Finding>,
    seen: HashSet<(String, &'static str)>,
    counts: HashMap<&'static str, usize>,
}

impl Out {
    fn emit(
        &mut self,
        pos: &Pos,
        def: &'static MsgDef,
        sev: Severity,
        params: Vec<(&'static str, Param)>,
    ) {
        if !self.seen.insert((pos.path.0.clone(), def.id)) {
            return;
        }
        let n = self.counts.entry(def.id).or_insert(0);
        *n += 1;
        if *n > MAX_FINDINGS_PER_MESSAGE {
            return;
        }
        self.findings.push(Finding {
            pos: pos.clone(),
            def,
            severity: sev,
            sub_family: sub_family(def),
            params,
        });
    }
}

/// Rappel d'émission d'un constat (chemin, message, gravité, paramètres).
pub(crate) type Emit<'a> =
    dyn FnMut(&Pos, &'static MsgDef, Severity, Vec<(&'static str, Param)>) + 'a;

pub(crate) fn text(s: &str) -> Param {
    Param::Text(s.chars().take(MAX_PARAM_CHARS).collect())
}

fn at(pos: &Pos, suffix: &str) -> Pos {
    Pos {
        line: pos.line,
        end_line: pos.end_line,
        path: ElementPath(format!("{}{suffix}", pos.path.0)),
    }
}

fn missing(out: &mut Out, pos: &Pos, attribute: &str) {
    out.emit(
        pos,
        &DASH_MISSING_ATTRIBUTE,
        Severity::Error,
        vec![("attribute", text(attribute))],
    );
}

/// Contrôles du MPD (aucune requête : `location` sert seulement de base aux URL citées).
#[must_use]
pub fn check(mpd: &Mpd, location: &Url) -> Vec<Finding> {
    let _ = location;
    let mut out = Out {
        findings: Vec::new(),
        seen: HashSet::new(),
        counts: HashMap::new(),
    };
    mpd_level(&mut out, mpd);
    periods(&mut out, mpd);
    profile::check(mpd, &mut |pos, def, sev, params| {
        out.emit(pos, def, sev, params);
    });
    for x in &mpd.xlinks {
        out.emit(
            &x.pos,
            &DASH_XLINK_UNRESOLVED,
            Severity::Info,
            vec![("href", text(&x.href))],
        );
    }
    if mpd.kind == MpdType::Dynamic {
        let ms = |d: Option<Nanos>| d.map_or(text("none"), |n| Param::UInt(n.0 / 1_000_000));
        out.emit(
            &mpd.pos,
            &DASH_LIVE_MPD,
            Severity::Warning,
            vec![
                (
                    "availability_start",
                    mpd.availability_start_time
                        .map_or(text("none"), |t| text(&crate::time::format_datetime(t))),
                ),
                ("minimum_update_period", ms(mpd.minimum_update_period)),
                ("time_shift_buffer_depth", ms(mpd.time_shift_buffer_depth)),
            ],
        );
    }
    let mut capped: Vec<(&'static str, usize)> = out
        .counts
        .iter()
        .filter(|(_, n)| **n > MAX_FINDINGS_PER_MESSAGE)
        .map(|(id, n)| (*id, *n))
        .collect();
    capped.sort_unstable();
    for (id, n) in capped {
        out.findings.push(Finding {
            pos: mpd.pos.clone(),
            def: &DASH_FINDINGS_CAPPED,
            severity: Severity::Info,
            sub_family: sub_family(&DASH_FINDINGS_CAPPED),
            params: vec![
                ("message", text(id)),
                (
                    "omitted",
                    Param::UInt(u64::try_from(n - MAX_FINDINGS_PER_MESSAGE).unwrap_or(0)),
                ),
            ],
        });
    }
    out.findings
}

fn mpd_level(out: &mut Out, mpd: &Mpd) {
    if mpd.profiles.is_empty() {
        missing(out, &at(&mpd.pos, "@profiles"), "MPD@profiles");
    }
    if mpd.min_buffer_time.is_none() {
        missing(out, &at(&mpd.pos, "@minBufferTime"), "MPD@minBufferTime");
    }
    if mpd.kind == MpdType::Static
        && mpd.media_presentation_duration.is_none()
        && mpd.periods.last().is_some_and(|p| p.duration.is_none())
    {
        missing(
            out,
            &at(&mpd.pos, "@mediaPresentationDuration"),
            "MPD@mediaPresentationDuration",
        );
    }
    let mut ids = HashSet::new();
    for p in &mpd.periods {
        if let Some(id) = &p.id
            && !ids.insert(id.as_str())
        {
            dup(out, &p.pos, "Period", id);
        }
    }
}

fn dup(out: &mut Out, pos: &Pos, element: &str, id: &str) {
    out.emit(
        pos,
        &DASH_DUPLICATE_ID,
        Severity::Error,
        vec![("element", text(element)), ("id", text(id))],
    );
}

fn periods(out: &mut Out, mpd: &Mpd) {
    let mut prev_end: Option<Nanos> = None;
    let mut sum = Some(Nanos(0));
    for p in &mpd.periods {
        if let (Some(start), Some(end)) = (p.start, prev_end) {
            if start < end {
                out.emit(
                    &p.pos,
                    &DASH_PERIOD_OVERLAP,
                    Severity::Error,
                    vec![("ms", ms_between(start, end))],
                );
            } else if start > end {
                out.emit(
                    &p.pos,
                    &DASH_PERIOD_GAP,
                    Severity::Warning,
                    vec![("ms", ms_between(end, start))],
                );
            }
        }
        prev_end = p
            .resolved_duration
            .and_then(|d| p.resolved_start.0.checked_add(d.0))
            .map(Nanos);
        sum = match (sum, p.resolved_duration) {
            (Some(s), Some(d)) => s.0.checked_add(d.0).map(Nanos),
            _ => None,
        };
        if p.adaptation_sets.is_empty() {
            out.emit(&p.pos, &DASH_PERIOD_EMPTY, Severity::Warning, Vec::new());
        }
        period(out, mpd, p);
    }
    // Fin de la dernière Period (les trous sont signalés à part) contre la durée totale.
    let explicit = mpd.periods.iter().all(|p| p.duration.is_some());
    let _ = sum;
    let last_end = prev_end;
    if let (true, Some(s), Some(total)) = (explicit, last_end, mpd.media_presentation_duration)
        && s != total
        && !mpd.periods.is_empty()
    {
        out.emit(
            &mpd.pos,
            &DASH_PERIOD_SUM_MISMATCH,
            Severity::Warning,
            vec![
                ("sum_ms", Param::UInt(s.0 / 1_000_000)),
                ("total_ms", Param::UInt(total.0 / 1_000_000)),
            ],
        );
    }
}

fn ms_between(a: Nanos, b: Nanos) -> Param {
    Param::UInt(b.0.saturating_sub(a.0) / 1_000_000)
}

fn period(out: &mut Out, mpd: &Mpd, p: &Period) {
    let mut set_ids = HashSet::new();
    let mut rep_ids = HashSet::new();
    for es in &p.event_streams {
        event_stream(out, p, es);
    }
    for a in &p.adaptation_sets {
        if let Some(id) = a.id
            && !set_ids.insert(id)
        {
            dup(out, &a.pos, "AdaptationSet", &id.to_string());
        }
        for es in &a.event_streams {
            event_stream(out, p, es);
        }
        adaptation_set(out, a);
        protection::signal(
            &a.pos,
            &a.content_protection,
            &mut |pos, def, sev, params| {
                out.emit(pos, def, sev, params);
            },
        );
        for (rank, r) in a.representations.iter().enumerate() {
            let _ = rank;
            match &r.id {
                None => missing(out, &at(&r.pos, "@id"), "Representation@id"),
                Some(id) => {
                    if !crate::addressing::safe_id(id) {
                        out.emit(
                            &r.pos,
                            &DASH_MALFORMED_ATTRIBUTE,
                            Severity::Error,
                            vec![
                                ("attribute", text("id")),
                                ("value", text(id)),
                                ("reason", text("unsafe_id")),
                            ],
                        );
                    }
                    if !rep_ids.insert(id.as_str()) {
                        dup(out, &r.pos, "Representation", id);
                    }
                }
            }
            if r.bandwidth.is_none() {
                missing(out, &at(&r.pos, "@bandwidth"), "Representation@bandwidth");
            }
            protection::signal(
                &r.pos,
                &r.content_protection,
                &mut |pos, def, sev, params| {
                    out.emit(pos, def, sev, params);
                },
            );
            addressing(out, mpd, p, a, r);
        }
    }
}

fn adaptation_set(out: &mut Out, a: &AdaptationSet) {
    let family = |c: &str| c.split('.').next().unwrap_or("").to_owned();
    let mut codecs = HashSet::new();
    let mut containers = HashSet::new();
    let mut kinds = HashSet::new();
    let mut bandwidths = HashSet::new();
    let mut dup_bw = false;
    for r in &a.representations {
        if let Some(c) = &r.codecs {
            // Une Representation multiplexée (« avc1.x,mp4a.y ») compte pour sa première entrée.
            codecs.insert(family(c.split(',').next().unwrap_or("")));
        }
        if let Some(m) = &r.mime_type {
            let (k, c) = m.split_once('/').unwrap_or((m, ""));
            kinds.insert(k.to_owned());
            containers.insert(c.to_owned());
        }
        if let Some(b) = r.bandwidth {
            dup_bw |= !bandwidths.insert(b);
        }
    }
    for (what, set) in [
        ("codec", &codecs),
        ("content_type", &kinds),
        ("container", &containers),
    ] {
        if set.len() > 1 {
            out.emit(
                &at(&a.pos, &format!("#{what}")),
                &DASH_ADAPTATIONSET_MIXED,
                Severity::Warning,
                vec![("what", text(what))],
            );
        }
    }
    if dup_bw {
        out.emit(
            &a.pos,
            &DASH_BANDWIDTH_DUPLICATE,
            Severity::Info,
            Vec::new(),
        );
    }
}

/// Information de segment effective (la plus proche de la Representation à chaque type).
fn addressing(out: &mut Out, mpd: &Mpd, p: &Period, a: &AdaptationSet, r: &Representation) {
    let levels = [&r.segment_info, &a.segment_info, &p.segment_info];
    let template = levels.iter().find_map(|l| l.template.as_ref());
    let list = levels.iter().find_map(|l| l.list.as_ref());
    let base = levels.iter().find_map(|l| l.base.as_ref());
    let has_base_url = !r.base_urls.is_empty()
        || !a.base_urls.is_empty()
        || !p.base_urls.is_empty()
        || !mpd.base_urls.is_empty();
    if template.is_none() && list.is_none() && base.is_none() && !has_base_url {
        out.emit(&r.pos, &DASH_NO_SEGMENT_INFO, Severity::Error, Vec::new());
        return;
    }
    let pick = |f: fn(&MultiCommon) -> Option<u64>| {
        levels
            .iter()
            .filter_map(|l| {
                l.template
                    .as_ref()
                    .map(|t| &t.common)
                    .or(l.list.as_ref().map(|t| &t.common))
            })
            .find_map(f)
    };
    let timescale = levels
        .iter()
        .filter_map(|l| {
            l.template
                .as_ref()
                .map(|t| &t.common)
                .or(l.list.as_ref().map(|t| &t.common))
        })
        .find_map(|c| c.timescale)
        .unwrap_or(1);
    let duration = pick(|c| c.duration);
    let pto = pick(|c| c.presentation_time_offset).unwrap_or(0);
    let timeline = levels
        .iter()
        .filter_map(|l| {
            l.template
                .as_ref()
                .map(|t| &t.common)
                .or(l.list.as_ref().map(|t| &t.common))
        })
        .find_map(|c| c.timeline.clone());
    if let Some(t) = template {
        let media = levels
            .iter()
            .filter_map(|l| l.template.as_ref())
            .find_map(|t| t.media.as_deref().map(|m| (m, &t.pos)));
        if let Some((m, tpos)) = media {
            let number = m.contains("$Number");
            let time = m.contains("$Time");
            let no_timeline = timeline.is_none();
            let bad = if time {
                number || no_timeline
            } else {
                number && no_timeline && duration.is_none()
            };
            if bad {
                out.emit(
                    &at(tpos, "@media"),
                    &DASH_TEMPLATE_INVALID,
                    Severity::Error,
                    vec![("template", text(m))],
                );
            }
        }
        let _ = t;
    }
    if let (Some(d), Some(max)) = (duration, mpd.max_segment_duration)
        && timeline.is_none()
        && to_ns(d, timescale).is_some_and(|ns| too_long(ns, max))
    {
        out.emit(
            &r.pos,
            &DASH_SEGMENT_TOO_LONG,
            Severity::Warning,
            vec![("segment", Param::UInt(0))],
        );
    }
    if let Some(tl) = timeline {
        timeline_checks(out, mpd, p, a, r, &tl, timescale, pto);
    }
}

/// Plus long que `maxSegmentDuration` de plus de 1 % : les empaqueteurs arrondissent la valeur
/// écrite (`FFmpeg` : au dixième de seconde) alors qu'un segment audio AAC la dépasse de moins d'une
/// trame (2,005 s pour 2,0 s déclarées).
fn too_long(ns: u64, max: Nanos) -> bool {
    ns > max.0.saturating_add(max.0 / 100)
}

fn to_ns(ticks: u64, timescale: u32) -> Option<u64> {
    let ns = u128::from(ticks).checked_mul(1_000_000_000)? / u128::from(timescale.max(1));
    u64::try_from(ns).ok()
}

fn ticks_ms(ticks: u64, timescale: u32) -> u64 {
    to_ns(ticks, timescale).map_or(u64::MAX, |n| n / 1_000_000)
}

#[allow(clippy::too_many_lines, clippy::too_many_arguments)]
fn timeline_checks(
    out: &mut Out,
    mpd: &Mpd,
    p: &Period,
    a: &AdaptationSet,
    r: &Representation,
    tl: &Timeline,
    timescale: u32,
    pto: u64,
) {
    let start_number = [&r.segment_info, &a.segment_info, &p.segment_info]
        .iter()
        .filter_map(|l| {
            l.template
                .as_ref()
                .map(|t| &t.common)
                .or(l.list.as_ref().map(|t| &t.common))
        })
        .find_map(|c| c.start_number)
        .unwrap_or(1);
    let mut number = start_number;
    let mut cursor: Option<u64> = None;
    let mut steps = 0u64;
    let period_end = p.resolved_duration.and_then(|d| {
        u64::try_from(u128::from(d.0) * u128::from(timescale.max(1)) / 1_000_000_000)
            .ok()
            .and_then(|t| t.checked_add(pto))
    });
    let entries = &tl.entries;
    for (i, s) in entries.iter().enumerate() {
        let spath = at(&tl.pos, &format!("/S[{i}]"));
        let spos = Pos {
            line: s.line,
            end_line: s.line,
            path: spath.path.clone(),
        };
        if s.d == 0 {
            out.emit(
                &spos,
                &DASH_MALFORMED_ATTRIBUTE,
                Severity::Error,
                vec![
                    ("attribute", text("d")),
                    ("value", text("0")),
                    ("reason", text("zero")),
                ],
            );
            return;
        }
        if s.r < -1 || (s.r == -1 && entries.get(i + 1).is_some_and(|n| n.t.is_none())) {
            out.emit(
                &spos,
                &DASH_TIMELINE_REPEAT_INVALID,
                Severity::Error,
                vec![("repeat", Param::Int(s.r))],
            );
            return;
        }
        let t = s.t.or(cursor).unwrap_or(0);
        if let Some(c) = cursor {
            let seg = Param::UInt(number);
            if t > c {
                let ticks = t - c;
                out.emit(
                    &spos,
                    &DASH_TIMELINE_GAP,
                    Severity::Warning,
                    vec![
                        ("ticks", Param::UInt(ticks)),
                        ("ms", Param::UInt(ticks_ms(ticks, timescale))),
                        ("segment", seg),
                    ],
                );
            } else if t < c {
                let ticks = c - t;
                out.emit(
                    &spos,
                    &DASH_TIMELINE_OVERLAP,
                    Severity::Warning,
                    vec![
                        ("ticks", Param::UInt(ticks)),
                        ("ms", Param::UInt(ticks_ms(ticks, timescale))),
                        ("segment", seg),
                    ],
                );
            }
        }
        if cursor.is_none() && t < pto {
            out.emit(
                &spos,
                &DASH_TIMELINE_OUTSIDE_PERIOD,
                Severity::Warning,
                vec![
                    ("segment", Param::UInt(number)),
                    ("where", text("before_offset")),
                ],
            );
        }
        if let Some(max) = mpd.max_segment_duration
            && to_ns(s.d, timescale).is_some_and(|ns| too_long(ns, max))
        {
            out.emit(
                &r.pos,
                &DASH_SEGMENT_TOO_LONG,
                Severity::Warning,
                vec![("segment", Param::UInt(number))],
            );
        }
        let repeat = if s.r < 0 {
            // `-1` : jusqu'à la fin de la Period (ou au S suivant).
            let until = entries
                .get(i + 1)
                .and_then(|n| n.t)
                .or(period_end)
                .unwrap_or(t);
            until.saturating_sub(t).div_ceil(s.d).saturating_sub(1)
        } else {
            u64::try_from(s.r).unwrap_or(0)
        };
        let count = repeat.saturating_add(1);
        steps = steps.saturating_add(count);
        if steps > MAX_TIMELINE_STEPS {
            return;
        }
        let Some(span) = s.d.checked_mul(count) else {
            return;
        };
        let Some(end) = t.checked_add(span) else {
            return;
        };
        number = number.saturating_add(count);
        cursor = Some(end);
        if s.r >= 0
            && i + 1 == entries.len()
            && let Some(pe) = period_end
        {
            // Dépasse la fin de la Period de plus d'un segment.
            if end > pe.saturating_add(s.d) {
                out.emit(
                    &spos,
                    &DASH_TIMELINE_OUTSIDE_PERIOD,
                    Severity::Warning,
                    vec![
                        ("segment", Param::UInt(number.saturating_sub(1))),
                        ("where", text("after_end")),
                    ],
                );
            }
        }
    }
}

fn event_stream(out: &mut Out, p: &Period, es: &crate::EventStream) {
    if es.scheme.is_none() {
        missing(out, &at(&es.pos, "@schemeIdUri"), "EventStream@schemeIdUri");
    }
    let ts = es.timescale.unwrap_or(1);
    let mut by_id: HashMap<&str, &crate::Event> = HashMap::new();
    for e in &es.events {
        if let Some(id) = &e.id {
            if let Some(prev) = by_id.get(id.as_str()) {
                if prev.data != e.data || prev.presentation_time != e.presentation_time {
                    out.emit(
                        &e.pos,
                        &DASH_EVENT_ID_CONFLICT,
                        Severity::Warning,
                        vec![("id", text(id))],
                    );
                }
            } else {
                by_id.insert(id, e);
            }
        }
        if ts == 0 {
            continue;
        }
        let rel = e
            .presentation_time
            .saturating_sub(es.presentation_time_offset);
        if let (Some(ns), Some(d)) = (to_ns(rel, ts), p.resolved_duration)
            && ns > d.0
        {
            out.emit(
                &e.pos,
                &DASH_EVENT_AFTER_PERIOD,
                Severity::Warning,
                vec![("ms", Param::UInt(ns / 1_000_000))],
            );
        }
    }
}
