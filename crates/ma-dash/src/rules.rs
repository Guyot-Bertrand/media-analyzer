//! Contrôles du MPD sans réseau (`DASH.CHECK.02` à `.04`, `.10`, `.11`, `DASH.PERIOD.02`,
//! `DASH.EVENT.03`, `DASH.LIVE.01`, `DASH.ENC.01`) : un constat par (chemin, message), au plus
//! [`MAX_FINDINGS_PER_MESSAGE`] par message. Arithmétique vérifiée : aucune valeur du MPD ne
//! fait paniquer.

use std::collections::{HashMap, HashSet};

use ma_core::{MsgDef, Param, Severity};

use crate::messages::{
    DASH_ADAPTATIONSET_MIXED, DASH_BANDWIDTH_DUPLICATE, DASH_BITSTREAM_SWITCHING_INCOMPATIBLE,
    DASH_CHECK_BUDGET, DASH_DUPLICATE_ID, DASH_EVENT_AFTER_PERIOD, DASH_EVENT_ID_CONFLICT,
    DASH_FINDINGS_CAPPED, DASH_LIVE_MPD, DASH_MALFORMED_ATTRIBUTE, DASH_MISSING_ATTRIBUTE,
    DASH_NO_SEGMENT_INFO, DASH_PERIOD_EMPTY, DASH_PERIOD_GAP, DASH_PERIOD_OVERLAP,
    DASH_PERIOD_SUM_MISMATCH, DASH_REPRESENTATION_DURATION_MISMATCH, DASH_SEGMENT_COUNT_MISMATCH,
    DASH_SEGMENT_DURATION_DEVIATION, DASH_SEGMENT_TOO_LONG, DASH_TEMPLATE_INVALID,
    DASH_TIMELINE_GAP, DASH_TIMELINE_OUTSIDE_PERIOD, DASH_TIMELINE_OVERLAP,
    DASH_TIMELINE_REPEAT_INVALID, DASH_XLINK_UNRESOLVED, sub_family,
};
use crate::{
    AdaptationSet, AddressingKind, ContentKind, ElementPath, Finding, MAX_FINDINGS_PER_MESSAGE,
    MAX_PARAM_CHARS, Mpd, MpdType, MultiCommon, Nanos, Period, Pos, PreparedCounts, ROUNDING_NS,
    RepRef, Representation, Segmenter, Timeline, Url, profile, protection,
};

/// Messages des règles DASH-IF IOP (texte terminé par « (DASH-IF IOP) »).
pub const IOP_RULES: &[&str] = &[
    "dash-adaptationset-mixed",
    "dash-segment-duration-deviation",
    "dash-bitstream-switching-incompatible",
    "dash-emsg-undeclared",
];

/// Entrées `S` examinées au plus par timeline (bornée par la lecture, revérifiée ici).
const MAX_TIMELINE_STEPS: u64 = 200_000;

/// Entrées `S` examinées au plus par tout le contrôle, toutes timelines distinctes comprises.
/// Une timeline est examinée une fois par (déclaration, échelle, durée déclarée,
/// `startNumber`) ; le décalage et la Period se jugent par Representation en O(1). Au-delà, les
/// timelines suivantes ne sont pas examinées et `dash-check-budget` compte leurs
/// Representations.
pub const MAX_TIMELINE_WORK: u64 = 2_000_000;

/// Constat d'une timeline situé sur la Representation qui l'utilise.
type RepEmit = (&'static MsgDef, Severity, Vec<(&'static str, Param)>);

/// Clé d'une timeline examinée : déclaration (adresse), échelle, durée déclarée et
/// `startNumber` (ni la Period ni le décalage : jugés par Representation).
type TimelineKey = (usize, u32, Option<u64>, u64);

/// Fin d'une timeline examinée, à juger par Representation (Period, décalage).
#[derive(Clone, Copy)]
enum Tail {
    /// Timeline vide ou arrêtée.
    None,
    /// Dernier `S` à répétition fixe : fin, durée et numéro de son dernier segment.
    Closed { end: u64, d: u64, number: u64 },
    /// Dernier `S` ouvert (`r="-1"`) : début, durée, numéro de son 1er segment, et segments
    /// avant lui.
    Open {
        t: u64,
        d: u64,
        number: u64,
        steps: u64,
    },
}

/// Résultat d'une timeline indépendant du décalage et de la Period.
#[derive(Clone)]
struct Shape {
    ok: bool,
    emits: Vec<RepEmit>,
    /// Début du 1er `S` s'il est valide (`d` non nul, `r` valide).
    first: Option<u64>,
    tail: Tail,
}

struct Out<'a> {
    findings: Vec<Finding>,
    seen: HashSet<(String, &'static str)>,
    counts: HashMap<&'static str, usize>,
    /// Segments, chaque déclaration héritée lue une fois.
    seg: Segmenter<'a>,
    /// Timelines déjà examinées : résultat et constats à situer sur chaque Representation.
    timelines: HashMap<TimelineKey, Shape>,
    timelines_checked: u32,
    /// Entrées `S` examinées jusqu'ici (bornées par [`MAX_TIMELINE_WORK`]).
    timeline_work: u64,
    /// Representations dont la timeline n'est pas examinée (budget épuisé).
    timelines_skipped: u64,
    /// Period closes d'un direct.
    closed: Vec<bool>,
    cancel: &'a mut dyn FnMut() -> bool,
    cancelled: bool,
}

impl Out<'_> {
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
        start: pos.start,
        path: ElementPath(format!("{}{suffix}", pos.path.0)),
    }
}

fn missing(out: &mut Out<'_>, pos: &Pos, attribute: &str) {
    out.emit(
        pos,
        &DASH_MISSING_ATTRIBUTE,
        Severity::Error,
        vec![("attribute", text(attribute))],
    );
}

/// Travail d'un contrôle : déclarations lues et timelines examinées, chacune une fois quel que
/// soit le nombre de Representations qui en héritent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct CheckWork {
    pub timelines_checked: u32,
    pub prepared: PreparedCounts,
}

/// Contrôles du MPD (aucune requête : `location` sert seulement de base au calcul des segments).
#[must_use]
pub fn check(mpd: &Mpd, location: &Url) -> Vec<Finding> {
    check_cancellable(mpd, location, &mut || false).map_or_else(Vec::new, |(f, _)| f)
}

/// [`check`] annulable : `cancelled` est consulté avant chaque Representation, dans chacune des
/// deux passes (contrôles, puis durées) ; vrai, le contrôle s'arrête et rend `None`.
#[must_use]
pub fn check_cancellable(
    mpd: &Mpd,
    location: &Url,
    cancelled: &mut dyn FnMut() -> bool,
) -> Option<(Vec<Finding>, CheckWork)> {
    let mut out = Out {
        findings: Vec::new(),
        seen: HashSet::new(),
        counts: HashMap::new(),
        seg: Segmenter::new(mpd, location),
        timelines: HashMap::new(),
        timelines_checked: 0,
        timeline_work: 0,
        timelines_skipped: 0,
        closed: closed_periods(mpd),
        cancel: cancelled,
        cancelled: false,
    };
    mpd_level(&mut out, mpd);
    periods(&mut out, mpd, location);
    if out.cancelled {
        return None;
    }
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
    if out.timelines_skipped > 0 {
        out.findings.push(Finding {
            pos: mpd.pos.clone(),
            def: &DASH_CHECK_BUDGET,
            severity: Severity::Info,
            sub_family: sub_family(&DASH_CHECK_BUDGET),
            params: vec![
                ("skipped", Param::UInt(out.timelines_skipped)),
                ("limit", Param::UInt(MAX_TIMELINE_WORK)),
            ],
        });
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
    let work = CheckWork {
        timelines_checked: out.timelines_checked,
        prepared: out.seg.prepared(),
    };
    Some((out.findings, work))
}

fn mpd_level(out: &mut Out<'_>, mpd: &Mpd) {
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

fn dup(out: &mut Out<'_>, pos: &Pos, element: &str, id: &str) {
    out.emit(
        pos,
        &DASH_DUPLICATE_ID,
        Severity::Error,
        vec![("element", text(element)), ("id", text(id))],
    );
}

fn periods(out: &mut Out<'_>, mpd: &Mpd, location: &Url) {
    // Fin de la Period précédente, sinon (durée inconnue) son début : un `@start` qui recule
    // reste vu.
    let mut prev_end: Option<Nanos> = None;
    // Period de début déduit qui se suivent jusqu'à `prev_end` : chacune y ajoute l'arrondi de sa
    // durée.
    let mut deduced = 0u64;
    for (pi, p) in mpd.periods.iter().enumerate() {
        if let (Some(start), Some(end)) = (p.start, prev_end) {
            let apart = apart(start, end, deduced);
            if apart && start < end {
                out.emit(
                    &p.pos,
                    &DASH_PERIOD_OVERLAP,
                    Severity::Error,
                    vec![("ms", ms_between(start, end))],
                );
            } else if apart && ended(mpd, pi) {
                out.emit(
                    &p.pos,
                    &DASH_PERIOD_GAP,
                    Severity::Warning,
                    vec![("ms", ms_between(end, start))],
                );
            }
        }
        deduced = if p.start.is_some() { 0 } else { deduced + 1 };
        prev_end = Some(
            p.resolved_duration
                .and_then(|d| p.resolved_start.0.checked_add(d.0))
                .map_or(p.resolved_start, Nanos),
        );
        if p.adaptation_sets.is_empty() {
            out.emit(&p.pos, &DASH_PERIOD_EMPTY, Severity::Warning, Vec::new());
        }
        period(out, mpd, pi, p, location);
        if out.cancelled {
            return;
        }
    }
    // Fin de la dernière Period (les trous sont signalés à part) contre la durée totale, au
    // chemin de la dernière Period.
    let explicit = mpd.periods.iter().all(|p| p.duration.is_some());
    if let (true, Some(last), Some(s), Some(total)) = (
        explicit,
        mpd.periods.last(),
        prev_end,
        mpd.media_presentation_duration,
    ) && apart(s, total, deduced)
    {
        out.emit(
            &last.pos,
            &DASH_PERIOD_SUM_MISMATCH,
            Severity::Warning,
            vec![
                ("sum_ms", Param::UInt(s.0 / 1_000_000)),
                ("total_ms", Param::UInt(total.0 / 1_000_000)),
            ],
        );
    }
}

/// Vrai si la Period précédant `pi` a une fin connue (un trou ne se juge pas sans elle).
fn ended(mpd: &Mpd, pi: usize) -> bool {
    pi.checked_sub(1)
        .and_then(|i| mpd.periods.get(i))
        .is_some_and(|p| p.resolved_duration.is_some())
}

/// Vrai si `a` et `b` s'écartent de plus que l'arrondi admis : [`ROUNDING_NS`] par Period de début
/// déduit (`deduced`), au moins un.
fn apart(a: Nanos, b: Nanos, deduced: u64) -> bool {
    a.0.abs_diff(b.0) > ROUNDING_NS.saturating_mul(deduced.max(1))
}

fn ms_between(a: Nanos, b: Nanos) -> Param {
    Param::UInt(b.0.saturating_sub(a.0) / 1_000_000)
}

fn period(out: &mut Out<'_>, mpd: &Mpd, pi: usize, p: &Period, location: &Url) {
    let mut set_ids = HashSet::new();
    let mut rep_ids = HashSet::new();
    for es in &p.event_streams {
        event_stream(out, p, es);
    }
    for (si, a) in p.adaptation_sets.iter().enumerate() {
        if let Some(id) = a.id
            && !set_ids.insert(id)
        {
            dup(out, &a.pos, "AdaptationSet", &id.to_string());
        }
        for es in &a.event_streams {
            event_stream(out, p, es);
        }
        adaptation_set(out, a);
        inband_schemes(out, &a.inband_event_streams);
        protection::signal(
            &a.pos,
            &a.content_protection,
            &mut |pos, def, sev, params| {
                out.emit(pos, def, sev, params);
            },
        );
        let mut broken = HashSet::new();
        for (ri, r) in a.representations.iter().enumerate() {
            if (out.cancel)() {
                out.cancelled = true;
                return;
            }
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
            inband_schemes(out, &r.inband_event_streams);
            protection::signal(
                &r.pos,
                &r.content_protection,
                &mut |pos, def, sev, params| {
                    out.emit(pos, def, sev, params);
                },
            );
            let rep = RepRef {
                period: u32::try_from(pi).unwrap_or(u32::MAX),
                set: u32::try_from(si).unwrap_or(u32::MAX),
                rep: u32::try_from(ri).unwrap_or(u32::MAX),
            };
            if !addressing(out, mpd, (pi, p, a, r), rep, location) {
                broken.insert(ri);
            }
        }
        durations(out, mpd, (pi, si), a, &broken);
        if out.cancelled {
            return;
        }
    }
}

/// Vrai si la Period de rang `period` d'un direct est close : sa fin, datée par
/// `@availabilityStartTime`, n'est pas après `@publishTime`, et la Period suivante liste déjà un
/// segment (`SegmentTimeline` ou `SegmentList`). Faux si l'un de ces faits manque : une Period
/// suivante annoncée d'avance, ou un packager en retard à la jonction, ne prouvent rien.
fn period_closed(mpd: &Mpd, period: usize) -> bool {
    let (Some(start), Some(published)) = (mpd.availability_start_time, mpd.publish_time) else {
        return false;
    };
    let Some(p) = mpd.periods.get(period) else {
        return false;
    };
    let Some(d) = p.resolved_duration else {
        return false;
    };
    let end = i128::from(p.resolved_start.0) + i128::from(d.0);
    start.unix_ns.saturating_add(end) <= published.unix_ns
        && mpd.periods.get(period + 1).is_some_and(lists_a_segment)
}

/// `period_closed` de chaque Period, établi une fois par MPD : chacune n'est parcourue qu'une
/// fois, quel que soit le nombre de Representations jugées ensuite.
#[must_use]
pub fn closed_periods(mpd: &Mpd) -> Vec<bool> {
    (0..mpd.periods.len())
        .map(|p| period_closed(mpd, p))
        .collect()
}

/// Vrai si une Representation de `p` liste au moins un segment, déclaré par elle ou hérité.
fn lists_a_segment(p: &Period) -> bool {
    p.adaptation_sets.iter().any(|a| {
        a.representations.iter().any(|r| {
            crate::addressing::lists_a_segment([&p.segment_info, &a.segment_info, &r.segment_info])
        })
    })
}

/// Écart de plus d'un segment (`longest`) entre les segments d'une Representation et la durée de
/// la Period de rang `period` : paramètres de `dash-representation-duration-mismatch`. `total` :
/// somme de leurs durées ; `end` : fin du dernier, depuis le début de la Period (ns). Un direct ne
/// liste que sa fenêtre, qui se raccourcit par le début : trop court, il se juge sur `end`, et
/// seulement si la Period est close d'après `closed` ([`closed_periods`] de ce MPD).
#[must_use]
pub fn duration_mismatch(
    mpd: &Mpd,
    closed: &[bool],
    period: usize,
    (total, end, longest): (u128, u128, u128),
) -> Option<Vec<(&'static str, Param)>> {
    let of = u128::from(mpd.periods.get(period)?.resolved_duration?.0);
    let (basis, ns) = if mpd.kind == MpdType::Dynamic && total < of {
        if !closed.get(period).is_some_and(|c| *c) || end.saturating_add(longest) >= of {
            return None;
        }
        ("end", end)
    } else {
        if total.abs_diff(of) <= longest {
            return None;
        }
        ("total", total)
    };
    let ms = |ns: u128| Param::UInt(u64::try_from(ns / 1_000_000).unwrap_or(u64::MAX));
    Some(vec![
        ("basis", text(basis)),
        ("ms", ms(ns)),
        ("period_ms", ms(of)),
    ])
}

/// Étendue déclarée des segments d'une Representation : nombre, durée totale, fin du dernier
/// (depuis le début de la Period) et plus longue durée de segment (premier ou dernier), en
/// nanosecondes. `None` : adressage `SegmentBase`, liste bornée ou vide, rang inconnu.
fn extent(out: &mut Out<'_>, rep: RepRef) -> Option<(AddressingKind, u64, u64, u64, u64)> {
    let it = out.seg.segments(rep).ok()?;
    if it.capped() || it.is_empty() || it.kind() == AddressingKind::Base {
        return None;
    }
    let first = it.get(0)?;
    let last = it.get(it.len() - 1)?;
    let end = last.start.0.checked_add(last.duration.0)?;
    let total = end.checked_sub(first.start.0)?;
    Some((
        it.kind(),
        it.len(),
        total,
        end,
        first.duration.0.max(last.duration.0),
    ))
}

/// Somme des durées de chaque Representation contre sa Period (timeline et liste) et nombre de
/// segments des Representations vidéo de même durée totale (DASH.CHECK.04, partie déclarée).
fn durations(
    out: &mut Out<'_>,
    mpd: &Mpd,
    (pi, si): (usize, usize),
    a: &AdaptationSet,
    broken: &HashSet<usize>,
) {
    let (Ok(period), Ok(set)) = (u32::try_from(pi), u32::try_from(si)) else {
        return;
    };
    let mut reference: Option<(u64, u64)> = None;
    for (ri, r) in a.representations.iter().enumerate() {
        if (out.cancel)() {
            out.cancelled = true;
            return;
        }
        if broken.contains(&ri) {
            continue;
        }
        let Ok(rep) = u32::try_from(ri) else { return };
        let Some((kind, count, total, end, longest)) = extent(out, RepRef { period, set, rep })
        else {
            continue;
        };
        if kind != AddressingKind::TemplateNumber
            && let Some(params) = duration_mismatch(
                mpd,
                &out.closed,
                pi,
                (total.into(), end.into(), longest.into()),
            )
        {
            out.emit(
                &r.pos,
                &DASH_REPRESENTATION_DURATION_MISMATCH,
                Severity::Warning,
                params,
            );
        }
        if a.kind != ContentKind::Video {
            continue;
        }
        match reference {
            None => reference = Some((count, total)),
            Some((ref_count, ref_total)) => {
                if count != ref_count && total.abs_diff(ref_total) <= longest {
                    out.emit(
                        &r.pos,
                        &DASH_SEGMENT_COUNT_MISMATCH,
                        Severity::Warning,
                        vec![
                            ("count", Param::UInt(count)),
                            ("reference", Param::UInt(ref_count)),
                        ],
                    );
                }
            }
        }
    }
}

fn adaptation_set(out: &mut Out<'_>, a: &AdaptationSet) {
    // `avc1`/`avc3` et `hvc1`/`hev1` : même famille (seul le placement des paramètres diffère).
    let family = |c: &str| {
        match c.split('.').next().unwrap_or("").trim() {
            "avc1" | "avc3" => "avc",
            "hvc1" | "hev1" => "hevc",
            f => f,
        }
        .to_owned()
    };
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
    if a.bitstream_switching == Some(true) {
        bitstream_switching(out, a);
    }
}

/// Profil de codec d'une Representation, quand il se lit dans `@codecs` : AVC (`avc1`, `avc3`)
/// par `profile_idc` (deux premiers chiffres hexadécimaux), HEVC (`hvc1`, `hev1`) par le profil
/// général (deuxième champ). Autres codecs : non jugés.
fn codec_profile(codecs: &str) -> Option<(&str, &str)> {
    let first = codecs.split(',').next()?.trim();
    let (family, rest) = first.split_once('.')?;
    match family {
        "avc1" | "avc3" => Some(("avc", rest.get(..2)?)),
        "hvc1" | "hev1" => Some(("hevc", rest.split('.').next()?)),
        _ => None,
    }
}

/// `@bitstreamSwitching=true` (DASH-IF IOP) : les inits doivent convenir à toutes les
/// Representations ; des profils AVC ou HEVC différents ne le permettent pas. La comparaison des
/// inits elles-mêmes vient avec les segments.
fn bitstream_switching(out: &mut Out<'_>, a: &AdaptationSet) {
    if let Some(codecs) = mixed_profiles(a) {
        out.emit(
            &a.pos,
            &DASH_BITSTREAM_SWITCHING_INCOMPATIBLE,
            Severity::Warning,
            vec![("codecs", text(&codecs.join(",")))],
        );
    }
}

/// `@codecs` distincts des Representations de `a` si leurs profils AVC ou HEVC diffèrent, sinon
/// `None`.
#[must_use]
pub fn mixed_profiles(a: &AdaptationSet) -> Option<Vec<&str>> {
    let mut profiles = HashSet::new();
    let mut codecs: Vec<&str> = Vec::new();
    for r in &a.representations {
        let Some(c) = r.codecs.as_deref() else {
            continue;
        };
        if let Some(p) = codec_profile(c) {
            profiles.insert(p);
            if !codecs.contains(&c) {
                codecs.push(c);
            }
        }
    }
    (profiles.len() > 1).then_some(codecs)
}

/// Contrôles d'adressage d'une Representation ; faux si ses segments ne sont pas calculables
/// (aucune information, modèle invalide, timeline arrêtée).
#[allow(clippy::too_many_lines)]
fn addressing(
    out: &mut Out<'_>,
    mpd: &Mpd,
    (pi, p, a, r): (usize, &Period, &AdaptationSet, &Representation),
    rep: RepRef,
    location: &Url,
) -> bool {
    let levels = [&r.segment_info, &a.segment_info, &p.segment_info];
    let template = levels.iter().find_map(|l| l.template.as_ref());
    let list = levels.iter().find_map(|l| l.list.as_ref());
    let base = levels.iter().find_map(|l| l.base.as_ref());
    // Sans information de segment, la Representation est un fichier unique désigné par sa
    // `BaseURL` **résolue** (la sienne, ou celle d'un niveau supérieur, Ruling 13 N1) : il en
    // faut une, qui ne soit pas un dossier.
    let mut single_file = || {
        let url = out.seg.base(rep);
        *url != *location && !url.path().ends_with('/')
    };
    if template.is_none() && list.is_none() && base.is_none() && !single_file() {
        out.emit(&r.pos, &DASH_NO_SEGMENT_INFO, Severity::Error, Vec::new());
        return false;
    }
    let mut ok = true;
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
    let declared_ts = levels.iter().find_map(|l| {
        let (c, pos) = l
            .template
            .as_ref()
            .map(|t| (&t.common, &t.pos))
            .or(l.list.as_ref().map(|t| (&t.common, &t.pos)))?;
        c.timescale.map(|ts| (ts, pos))
    });
    if let Some((0, pos)) = declared_ts {
        out.emit(
            &at(pos, "@timescale"),
            &DASH_MALFORMED_ATTRIBUTE,
            Severity::Error,
            vec![
                ("attribute", text("timescale")),
                ("value", text("0")),
                ("reason", text("zero")),
            ],
        );
        return false;
    }
    let timescale = declared_ts.map_or(1, |(ts, _)| ts);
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
    if template.is_some() {
        let media = levels
            .iter()
            .filter_map(|l| l.template.as_ref())
            .find_map(|t| t.media.as_deref().map(|m| (m, &t.pos)));
        if let Some((m, tpos)) = media {
            let long = m.len() > crate::MAX_URL_BYTES;
            let number = !long && m.contains("$Number");
            let time = !long && m.contains("$Time");
            let no_timeline = timeline.is_none();
            // Modèle brut trop long : invalide sans être lu (S22-3), en temps constant.
            let bad = long
                || if time {
                    number || no_timeline
                } else {
                    number && no_timeline && duration.is_none()
                };
            ok &= !bad;
            if bad {
                out.emit(
                    &at(tpos, "@media"),
                    &DASH_TEMPLATE_INVALID,
                    Severity::Error,
                    vec![("template", text(m))],
                );
            }
        }
    }
    if let (Some(d), Some(max)) = (duration, mpd.max_segment_duration)
        && timeline.is_none()
        && to_ns(d, timescale).is_some_and(|ns| too_long(ns, max))
    {
        out.emit(
            &r.pos,
            &DASH_SEGMENT_TOO_LONG,
            Severity::Warning,
            // Tous ont cette durée : le 1er est cité.
            vec![(
                "segment",
                Param::UInt(pick(|c| c.start_number).unwrap_or(1)),
            )],
        );
    }
    if let Some(tl) = timeline {
        ok &= shared_timeline(out, mpd, (pi, p, a, r), &tl, timescale, pto, duration);
    }
    ok
}

/// Contrôles d'une timeline, examinée une fois par déclaration (et échelle, durée déclarée,
/// `startNumber`) ; ses constats propres à la Representation sont rejoués sur chacune, et ce qui
/// dépend de la Period et du décalage (`before_offset`, `after_end`, dernier `S` ouvert) est
/// jugé ici en O(1).
#[allow(clippy::too_many_lines)]
fn shared_timeline(
    out: &mut Out<'_>,
    mpd: &Mpd,
    (_, p, a, r): (usize, &Period, &AdaptationSet, &Representation),
    tl: &std::sync::Arc<Timeline>,
    timescale: u32,
    pto: u64,
    duration: Option<u64>,
) -> bool {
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
    let key = (
        std::sync::Arc::as_ptr(tl) as usize,
        timescale,
        duration,
        start_number,
    );
    let entries = tl.entries.len() as u64;
    let shape = if let Some(v) = out.timelines.get(&key) {
        v.clone()
    } else if out.timeline_work.saturating_add(entries) > MAX_TIMELINE_WORK {
        // Budget épuisé : timeline non examinée, comptée dans `dash-check-budget`.
        out.timelines_skipped += 1;
        return true;
    } else {
        out.timeline_work += entries;
        out.timelines_checked += 1;
        let v = timeline_checks(out, mpd, tl, timescale, duration, start_number);
        out.timelines.insert(key, v.clone());
        v
    };
    let Shape {
        mut ok,
        mut emits,
        first,
        tail,
    } = shape;
    let s_pos = |i: usize| {
        let path = at(&tl.pos, &format!("/S[{i}]")).path;
        let line = tl.entries.get(i).map_or(tl.pos.line, |s| s.line);
        Pos {
            line,
            end_line: line,
            start: 0,
            path,
        }
    };
    if first.is_some_and(|t| t < pto) {
        out.emit(
            &s_pos(0),
            &DASH_TIMELINE_OUTSIDE_PERIOD,
            Severity::Warning,
            vec![
                ("segment", Param::UInt(start_number)),
                ("where", text("before_offset")),
            ],
        );
    }
    let period_end = p.resolved_duration.and_then(|d| {
        u64::try_from(u128::from(d.0) * u128::from(timescale.max(1)) / 1_000_000_000)
            .ok()
            .and_then(|t| t.checked_add(pto))
    });
    let last = tl.entries.len().saturating_sub(1);
    match tail {
        Tail::None => {}
        Tail::Closed { end, d, number } => {
            // Dépasse la fin de la Period de plus d'un segment.
            if let Some(pe) = period_end
                && end > pe.saturating_add(d)
            {
                out.emit(
                    &s_pos(last),
                    &DASH_TIMELINE_OUTSIDE_PERIOD,
                    Severity::Warning,
                    vec![
                        ("segment", Param::UInt(number)),
                        ("where", text("after_end")),
                    ],
                );
            }
        }
        Tail::Open {
            t,
            d,
            number,
            steps,
        } => {
            // `-1` : jusqu'à la fin de la Period.
            let until = period_end.unwrap_or(t);
            let count = until
                .saturating_sub(t)
                .div_ceil(d)
                .saturating_sub(1)
                .saturating_add(1);
            // ±50 % de `@duration`, sauf le dernier segment seul.
            if let Some(dd) = duration.filter(|dd| *dd > 0)
                && count != 1
                && d.abs_diff(dd) > dd / 2
                && !emits
                    .iter()
                    .any(|(def, _, _)| def.id == DASH_SEGMENT_DURATION_DEVIATION.id)
            {
                emits.push((
                    &DASH_SEGMENT_DURATION_DEVIATION,
                    Severity::Warning,
                    vec![
                        ("segment", Param::UInt(number)),
                        ("ms", Param::UInt(ticks_ms(d, timescale))),
                        ("declared_ms", Param::UInt(ticks_ms(dd, timescale))),
                    ],
                ));
            }
            ok &= steps.saturating_add(count) <= MAX_TIMELINE_STEPS
                && d.checked_mul(count)
                    .and_then(|span| t.checked_add(span))
                    .is_some();
        }
    }
    for (def, sev, params) in emits {
        out.emit(&r.pos, def, sev, params);
    }
    ok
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

/// Contrôles d'une timeline indépendants du décalage et de la Period : constats situés sur ses
/// `S` émis, constats situés sur la Representation rendus (le premier de chaque message) avec
/// le résultat, le début du 1er `S` et la fin à juger par Representation.
#[allow(clippy::too_many_lines)]
fn timeline_checks(
    out: &mut Out<'_>,
    mpd: &Mpd,
    tl: &Timeline,
    timescale: u32,
    declared: Option<u64>,
    start_number: u64,
) -> Shape {
    let mut rep_emits: Vec<RepEmit> = Vec::new();
    let mut on_rep = |def: &'static MsgDef, sev: Severity, params: Vec<(&'static str, Param)>| {
        if !rep_emits.iter().any(|(d, _, _)| d.id == def.id) {
            rep_emits.push((def, sev, params));
        }
    };
    let mut first = None;
    let mut number = start_number;
    let mut cursor: Option<u64> = None;
    let mut steps = 0u64;
    let entries = &tl.entries;
    let mut tail = Tail::None;
    let mut ok = true;
    for (i, s) in entries.iter().enumerate() {
        let spath = at(&tl.pos, &format!("/S[{i}]"));
        let spos = Pos {
            line: s.line,
            end_line: s.line,
            start: 0,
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
            ok = false;
            break;
        }
        if s.r < -1 || (s.r == -1 && entries.get(i + 1).is_some_and(|n| n.t.is_none())) {
            out.emit(
                &spos,
                &DASH_TIMELINE_REPEAT_INVALID,
                Severity::Error,
                vec![("repeat", Param::Int(s.r))],
            );
            ok = false;
            break;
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
        } else {
            first = Some(t);
        }
        if let Some(max) = mpd.max_segment_duration
            && to_ns(s.d, timescale).is_some_and(|ns| too_long(ns, max))
        {
            on_rep(
                &DASH_SEGMENT_TOO_LONG,
                Severity::Warning,
                vec![("segment", Param::UInt(number))],
            );
        }
        let last = i + 1 == entries.len();
        let repeat = if s.r < 0 {
            // `-1` suivi d'un `S` daté : jusqu'à lui ; dernier : jusqu'à la fin de la Period,
            // jugé par Representation.
            if let Some(until) = entries.get(i + 1).and_then(|n| n.t) {
                until.saturating_sub(t).div_ceil(s.d).saturating_sub(1)
            } else {
                tail = Tail::Open {
                    t,
                    d: s.d,
                    number,
                    steps,
                };
                break;
            }
        } else {
            u64::try_from(s.r).unwrap_or(0)
        };
        let count = repeat.saturating_add(1);
        // ±50 % de `@duration` (DASH-IF IOP), sauf le dernier segment de la timeline.
        let last_alone = last && count == 1;
        if let Some(dd) = declared.filter(|dd| *dd > 0)
            && !last_alone
            && s.d.abs_diff(dd) > dd / 2
        {
            on_rep(
                &DASH_SEGMENT_DURATION_DEVIATION,
                Severity::Warning,
                vec![
                    ("segment", Param::UInt(number)),
                    ("ms", Param::UInt(ticks_ms(s.d, timescale))),
                    ("declared_ms", Param::UInt(ticks_ms(dd, timescale))),
                ],
            );
        }
        steps = steps.saturating_add(count);
        let end = s.d.checked_mul(count).and_then(|span| t.checked_add(span));
        let Some(end) = end.filter(|_| steps <= MAX_TIMELINE_STEPS) else {
            ok = false;
            break;
        };
        number = number.saturating_add(count);
        cursor = Some(end);
        if last {
            tail = Tail::Closed {
                end,
                d: s.d,
                number: number.saturating_sub(1),
            };
        }
    }
    Shape {
        ok,
        emits: rep_emits,
        first,
        tail,
    }
}

/// `InbandEventStream` sans `@schemeIdUri` : aucun `emsg` ne peut lui correspondre.
fn inband_schemes(out: &mut Out<'_>, streams: &[crate::Descriptor]) {
    for d in streams.iter().filter(|d| d.scheme.trim().is_empty()) {
        missing(
            out,
            &at(&d.pos, "@schemeIdUri"),
            "InbandEventStream@schemeIdUri",
        );
    }
}

fn event_stream(out: &mut Out<'_>, p: &Period, es: &crate::EventStream) {
    if es.scheme.is_none() {
        missing(out, &at(&es.pos, "@schemeIdUri"), "EventStream@schemeIdUri");
    }
    let ts = es.timescale.unwrap_or(1);
    if ts == 0 {
        out.emit(
            &at(&es.pos, "@timescale"),
            &DASH_MALFORMED_ATTRIBUTE,
            Severity::Error,
            vec![
                ("attribute", text("timescale")),
                ("value", text("0")),
                ("reason", text("zero")),
            ],
        );
    }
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
