//! MPD d'une copie locale, réduit à ce qu'elle contient et fini (`COPY.PLAY.01`) : [`offline_mpd`].
//!
//! - **Retirés** : les Representations que la copie n'a pas, puis l'`AdaptationSet` et la Period qui n'en
//!   ont plus, et ce qui les citait (`@dependencyId`, `@associationId`, `Preselection`, `Subset`,
//!   descripteurs de bascule, de repli, de lecture rapide et de continuité). Un `ContentProtection` parti mais
//!   cité passe à qui le cite ([`protection`]). Une Period retirée ne laisse pas de
//!   trou : les autres se suivent, chacune avec sa durée écrite.
//! - **Direct** : `type="static"`, sans les attributs du seul direct. Les segments de la fenêtre sont
//!   écrits en `SegmentTimeline`, avec leur numéro et leur instant ; chaque Period commence à son
//!   premier segment copié (`@presentationTimeOffset`, celui des `EventStream` compris) et finit avec
//!   le dernier. Adressé par `$Time$` ou par une liste, `@startNumber` devient 0 : aucune adresse n'en
//!   dépend, et `FFmpeg` s'en sert comme d'un rang (de 1 il saute le premier segment ; de plus, tous). Une Representation sans aucun segment dans la fenêtre est retirée.
//! - **Fidélité** : le résultat est relu ; s'il ne désigne pas les mêmes segments, ou si une durée est
//!   inconnue, le MPD reste en direct : jamais écrit faux.
//! - **Lignes** : autant qu'avant chaque élément gardé.

mod protection;

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, Ordering};

use quick_xml::NsReader;
use quick_xml::events::{BytesStart, Event};
use url::Url;

use crate::parse::{Ns, XML_1_0, ns_kind};
use crate::{
    AddressingKind, DashError, DateTime, MAX_MPD_BYTES, Mpd, MpdType, Nanos, RepRef, SegmentIter,
    Segmenter, live_segments, parse_str_cancellable,
};

/// Emplacement fictif où le MPD est lu : ses adresses sont comparées, jamais demandées.
const PROBE: &str = "http://copie.invalid/manifest.mpd";
/// `S` ajoutés au plus ; au-delà, le MPD reste en direct.
const MAX_ADDED_S: usize = 200_000;
/// Pas d'observation de l'annulation.
const CANCEL_EVERY: u32 = 1024;
const NS: u128 = 1_000_000_000;

/// Attributs du `MPD` propres au direct.
const LIVE_MPD: &[&str] = &[
    "availabilityStartTime",
    "availabilityEndTime",
    "minimumUpdatePeriod",
    "timeShiftBufferDepth",
    "suggestedPresentationDelay",
];
/// Éléments du `MPD` propres au direct : où le relire, et l'heure.
const LIVE_ELEMENTS: &[&str] = &["Location", "PatchLocation", "UTCTiming"];
const LIVE_AVAILABILITY: &[&str] = &["availabilityTimeOffset", "availabilityTimeComplete"];
/// Attributs d'un `SegmentTemplate` que remplacent les segments écrits.
const LIVE_TEMPLATE: &[&str] = &["duration", "endNumber", "eptDelta", "pdDelta"];
/// Bornes d'un `AdaptationSet`, qui ne valent plus quand une Representation s'en va.
const SET_BOUNDS: &[&str] = &[
    "minBandwidth",
    "maxBandwidth",
    "minWidth",
    "maxWidth",
    "minHeight",
    "maxHeight",
    "minFrameRate",
    "maxFrameRate",
];

/// MPD rendu par [`offline_mpd`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfflineMpd {
    pub text: String,
    /// Vrai si le MPD, en direct, l'est resté : aucune forme finie ne désignerait ses segments.
    pub live: bool,
}

/// Réduit le MPD `text`, déjà resérialisé ([`crate::plain_mpd`]), aux Representations `kept`, et le finit
/// s'il est en direct ; `now` : heure de sa fenêtre ([`live_segments`]). Rendu tel quel si `kept` n'en
/// désigne aucune. `None` : `cancel` est levé.
///
/// # Errors
/// Celles de [`crate::parse_str`] ; `TooLarge` si le résultat dépasse deux fois [`MAX_MPD_BYTES`].
pub fn offline_mpd<S: std::hash::BuildHasher>(
    text: &str,
    kept: &HashSet<RepRef, S>,
    now: DateTime,
    cancel: &AtomicBool,
) -> Option<Result<OfflineMpd, DashError>> {
    let stop = &mut || cancel.load(Ordering::Relaxed);
    // Les positions du lecteur XML ne comptent pas le BOM.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let probe = Url::parse(PROBE).ok()?;
    let model = match parse_str_cancellable(text, &probe, stop)? {
        Ok((model, _)) => model,
        Err(e) => return Some(Err(e)),
    };
    let live = model.kind == MpdType::Dynamic;
    let whole = |live| {
        let text = text.to_owned();
        Some(Ok(OfflineMpd { text, live }))
    };
    let all: Vec<RepRef> = refs(&model).collect();
    let kept: HashSet<RepRef> = all.iter().filter(|r| kept.contains(r)).copied().collect();
    if kept.is_empty() || (!live && kept.len() == all.len()) {
        return whole(live);
    }
    let was = Was {
        model: &model,
        probe: &probe,
        now,
        cancel,
    };
    if live {
        let ended = was.ended(&kept);
        if stop() {
            return None;
        }
        if let Some((some, times)) = ended {
            let lost = Lost::new(&model, &some, true);
            let out = written(text, &lost, &times, stop)?;
            if let Ok(out) = out
                && let out = protection::relinked(text, out, &lost.periods, stop)?
                && was.same(&out, &some, &times)?
            {
                return Some(Ok(OfflineMpd {
                    text: out,
                    live: false,
                }));
            }
        }
    }
    let lost = Lost::new(&model, &kept, false);
    let times = was.reduced(&lost);
    let out = match written(text, &lost, &times, stop)? {
        Ok(out) => protection::relinked(text, out, &lost.periods, stop)?,
        Err(e) => return Some(Err(e)),
    };
    if was.same(&out, &kept, &times)? {
        Some(Ok(OfflineMpd { text: out, live }))
    } else {
        whole(live)
    }
}

/// Representations dans l'ordre du document.
fn refs(m: &Mpd) -> impl Iterator<Item = RepRef> {
    (0u32..).zip(&m.periods).flat_map(|(period, p)| {
        (0u32..).zip(&p.adaptation_sets).flat_map(move |(set, a)| {
            let reps = (0u32..).zip(&a.representations);
            reps.map(move |(rep, _)| RepRef { period, set, rep })
        })
    })
}

/// Déclaration de segments : celle d'une Period, d'un `AdaptationSet` ou d'une Representation.
type Site = (u32, Option<u32>, Option<u32>);

/// Temps d'une Period.
#[derive(Debug, Default, Clone)]
struct PeriodTimes {
    /// `None` : `@start` retiré, elle suit la précédente.
    start: Option<Nanos>,
    /// `None` : `@duration` inchangé.
    duration: Option<Nanos>,
    /// Début retiré, en fraction de seconde : numérateur et échelle.
    cut: (u64, u64),
}

/// Segments écrits d'une Representation : premier numéro, et suites (instant, durée, nombre).
#[derive(Debug, Clone)]
struct Listed {
    first: u64,
    runs: Vec<(u64, u64, u64)>,
}

/// Temps du MPD écrit.
#[derive(Debug, Default)]
struct Times {
    /// Vrai : le direct devient un contenu fini.
    ended: bool,
    /// Vrai : `mediaPresentationDuration` devient `lasts` (`None` : retiré).
    retimed: bool,
    lasts: Option<Nanos>,
    periods: HashMap<u32, PeriodTimes>,
    offsets: HashMap<Site, u64>,
    listed: HashMap<RepRef, Listed>,
    /// Modèles dont aucune adresse ne dépend du numéro.
    unnumbered: HashSet<RepRef>,
}

/// Le MPD de départ, à l'heure de sa fenêtre.
struct Was<'a> {
    model: &'a Mpd,
    probe: &'a Url,
    now: DateTime,
    cancel: &'a AtomicBool,
}

/// `(a, b)` et `(c, d)` lues comme des fractions : la première est la plus petite.
fn less((a, b): (u64, u64), (c, d): (u64, u64)) -> bool {
    u128::from(a) * u128::from(d) < u128::from(c) * u128::from(b)
}

/// `num / den` secondes en ticks d'échelle `scale`, par défaut.
fn ticks((num, den): (u64, u64), scale: u64) -> Option<u64> {
    u64::try_from(u128::from(num) * u128::from(scale) / u128::from(den.max(1))).ok()
}

/// Une Representation gardée d'une Period, et ses segments de la fenêtre.
type Here = (RepRef, SegmentIter);

impl<'a> Was<'a> {
    fn segmenter(&self) -> Segmenter<'a> {
        Segmenter::cancellable(self.model, self.probe, self.cancel)
    }

    /// Segments de `rep` dans la fenêtre.
    fn segments(&self, sg: &mut Segmenter<'_>, rep: RepRef) -> Option<SegmentIter> {
        let segs = sg.segments(rep).ok()?;
        Some(live_segments(self.model, rep, segs, self.now).0)
    }

    /// Representations de `kept` qui ont un segment, et les temps du contenu fini ; `None` : il ne peut
    /// pas l'être sans mentir (durée inconnue, adressage incalculable), ou il n'a plus rien.
    fn ended(&self, kept: &HashSet<RepRef>) -> Option<(HashSet<RepRef>, Times)> {
        let mut sg = self.segmenter();
        let mut by_period: HashMap<u32, Vec<Here>> = HashMap::new();
        for rep in refs(self.model).filter(|r| kept.contains(r)) {
            let segs = self.segments(&mut sg, rep)?;
            if segs.kind() == AddressingKind::Base || !segs.is_empty() {
                by_period.entry(rep.period).or_default().push((rep, segs));
            }
        }
        let mut times = Times {
            ended: true,
            ..Times::default()
        };
        let mut some = HashSet::new();
        let (mut total, mut added) = (0u64, 0usize);
        for (&period, here) in &by_period {
            let last = self.model.periods.get(period as usize)?.resolved_duration;
            let one = self.period(here, last, &mut times.offsets)?;
            total = total.checked_add(one.duration?.0)?;
            times.periods.insert(period, one);
            for (rep, segs) in here {
                some.insert(*rep);
                let unnumbered = segs.uses_time() && !segs.uses_number();
                if unnumbered {
                    times.unnumbered.insert(*rep);
                }
                if let Some(runs) = segs.unfixed_runs() {
                    added += runs.len();
                    if added > MAX_ADDED_S {
                        return None;
                    }
                    let first = if unnumbered {
                        0
                    } else {
                        segs.first_value(false)?
                    };
                    times.listed.insert(*rep, Listed { first, runs });
                }
            }
        }
        times.retimed = true;
        times.lasts = Some(Nanos(total));
        (!some.is_empty()).then_some((some, times))
    }

    /// Temps de la Period de durée `lasts` dont la copie a `here`, et décalages de ses déclarations.
    fn period(
        &self,
        here: &[Here],
        lasts: Option<Nanos>,
        offsets: &mut HashMap<Site, u64>,
    ) -> Option<PeriodTimes> {
        // Début, puis fin en nanosecondes, depuis celui de la Period ; fin inconnue : `None`.
        let start = |segs: &SegmentIter| {
            let (pto, scale) = segs.presentation_offset();
            let at = segs.time(0).map_or(0, |(t, _)| t.saturating_sub(pto));
            (at, scale)
        };
        let end = |segs: &SegmentIter| {
            let (pto, scale) = segs.presentation_offset();
            let (t, d) = segs.time(segs.len().checked_sub(1)?)?;
            let end = (u128::from(t) + u128::from(d)).saturating_sub(u128::from(pto));
            (d > 0).then(|| (end * NS).div_ceil(u128::from(scale)))
        };
        let lasts = lasts.map(|d| u128::from(d.0));
        let ends = here.iter().filter_map(|(_, s)| end(s).or(lasts)).max()?;
        let ends = lasts.map_or(ends, |d| ends.min(d));
        let mut cut = here
            .iter()
            .map(|(_, s)| start(s))
            .reduce(|a, b| if less(b, a) { b } else { a })?;
        let mut moved: HashMap<Site, u64> = HashMap::new();
        if cut.0 > 0 {
            for (rep, segs) in here {
                let (pto, scale) = segs.presentation_offset();
                let to = pto.checked_add(ticks(cut, scale)?)?;
                let site = self.site(*rep, segs.kind())?;
                if *moved.entry(site).or_insert(to) != to {
                    // Une déclaration partagée ne peut pas porter deux décalages : rien n'est retiré.
                    moved.clear();
                    cut = (0, 1);
                    break;
                }
            }
        }
        let from = u128::from(cut.0) * NS / u128::from(cut.1);
        let duration = ends.checked_sub(from).filter(|d| *d > 0)?;
        offsets.extend(moved);
        Some(PeriodTimes {
            start: None,
            duration: Some(Nanos(u64::try_from(duration).ok()?)),
            cut,
        })
    }

    /// Déclaration la plus basse que lit `rep` : un attribut y vaut pour elle.
    fn site(&self, rep: RepRef, kind: AddressingKind) -> Option<Site> {
        let p = self.model.periods.get(rep.period as usize)?;
        let a = p.adaptation_sets.get(rep.set as usize)?;
        let r = a.representations.get(rep.rep as usize)?;
        let has = |d: &crate::SegmentInfoDecl| match kind {
            AddressingKind::List => d.list.is_some(),
            AddressingKind::Base => d.base.is_some(),
            AddressingKind::TemplateNumber | AddressingKind::TemplateTimeline => {
                d.template.is_some()
            }
        };
        if has(&r.segment_info) {
            Some((rep.period, Some(rep.set), Some(rep.rep)))
        } else if has(&a.segment_info) {
            Some((rep.period, Some(rep.set), None))
        } else {
            has(&p.segment_info).then_some((rep.period, None, None))
        }
    }

    /// Temps du MPD réduit sans changer sa nature : inchangés, sauf si une Period s'en va.
    fn reduced(&self, lost: &Lost) -> Times {
        let mut times = Times::default();
        if lost.periods.is_empty() {
            return times;
        }
        let live = self.model.kind == MpdType::Dynamic;
        let mut total = Some(0u64);
        for (i, p) in (0u32..).zip(&self.model.periods) {
            if lost.periods.contains(&i) {
                continue;
            }
            total = total
                .zip(p.resolved_duration)
                .and_then(|(t, d)| t.checked_add(d.0));
            let one = PeriodTimes {
                // En direct, l'heure de ses segments en dépend.
                start: live.then_some(p.resolved_start),
                duration: p.resolved_duration,
                cut: (0, 1),
            };
            times.periods.insert(i, one);
        }
        if !live {
            times.retimed = true;
            times.lasts = total.map(Nanos);
        }
        times
    }

    /// Le MPD `out`, relu, désigne pour chaque Representation de `kept` les mêmes segments, aux mêmes
    /// instants, au début retiré près. `None` : annulé.
    fn same(&self, out: &str, kept: &HashSet<RepRef>, times: &Times) -> Option<bool> {
        let stop = &mut || self.cancel.load(Ordering::Relaxed);
        let Ok((new, _)) = parse_str_cancellable(out, self.probe, stop)? else {
            return Some(false);
        };
        let nature = if times.ended {
            MpdType::Static
        } else {
            self.model.kind
        };
        let mut old: Vec<RepRef> = kept.iter().copied().collect();
        old.sort_unstable();
        let now: Vec<RepRef> = refs(&new).collect();
        if new.kind != nature || old.len() != now.len() {
            return Some(false);
        }
        let is = Was {
            model: &new,
            ..*self
        };
        let (mut a, mut b) = (self.segmenter(), is.segmenter());
        let mut same = true;
        for (was, now) in old.into_iter().zip(now) {
            let cut = times.periods.get(&was.period).map_or((0, 1), |p| p.cut);
            let pair = (
                self.segments(&mut a, was),
                // Fini, il n'a plus de fenêtre.
                is.segments(&mut b, now),
            );
            if stop() {
                return None;
            }
            same &= match pair {
                (Some(was), Some(now)) => alike(&was, &now, cut),
                (was, now) => was.is_none() && now.is_none(),
            };
        }
        Some(same)
    }
}

/// `was` et `now` désignent les mêmes ressources ; `now` commence `cut` plus tôt.
fn alike(was: &SegmentIter, now: &SegmentIter, cut: (u64, u64)) -> bool {
    let template = |k| !matches!(k, AddressingKind::List | AddressingKind::Base);
    if was.init() != now.init()
        || was.len() != now.len()
        || (was.kind() != now.kind() && !(template(was.kind()) && template(now.kind())))
        || (was.kind() == AddressingKind::Base && was.base_url() != now.base_url())
    {
        return false;
    }
    let cut = u128::from(cut.0) * NS / u128::from(cut.1.max(1));
    // Un tick, arrondi compris.
    let slack = NS / u128::from(now.presentation_offset().1) + 2;
    let n = was.len();
    [0, 1, n / 2, n.saturating_sub(1)]
        .into_iter()
        .filter(|k| *k < n)
        .all(|k| match (was.get(k), now.get(k)) {
            (Some(a), Some(b)) => {
                let at = u128::from(a.start.0).saturating_sub(cut);
                (!was.uses_number() || a.number == b.number)
                    && (a.uri, a.range, a.time) == (b.uri, b.range, b.time)
                    && at.abs_diff(u128::from(b.start.0)) <= slack
            }
            (a, b) => a.is_none() && b.is_none(),
        })
}

/// Ce que le MPD perd.
struct Lost {
    /// Period, `AdaptationSet` et Representations retirés.
    periods: HashSet<u32>,
    sets: HashSet<(u32, u32)>,
    reps: HashSet<RepRef>,
    /// `AdaptationSet` gardés qui perdent une Representation.
    fewer: HashSet<(u32, u32)>,
    /// Identifiants que plus rien ne porte : ceux des Period, puis, par Period, des `AdaptationSet` et
    /// des Representations.
    period_ids: HashSet<String>,
    set_ids: HashMap<u32, HashSet<u32>>,
    rep_ids: HashMap<u32, HashSet<String>>,
}

impl Lost {
    /// `ended` : une Period sans aucun segment copié s'en va, même vide dès le départ.
    fn new(model: &Mpd, kept: &HashSet<RepRef>, ended: bool) -> Lost {
        let mut lost = Lost {
            periods: HashSet::new(),
            sets: HashSet::new(),
            reps: HashSet::new(),
            fewer: HashSet::new(),
            period_ids: HashSet::new(),
            set_ids: HashMap::new(),
            rep_ids: HashMap::new(),
        };
        let mut period_ids = HashSet::new();
        for (period, p) in (0u32..).zip(&model.periods) {
            let (mut any, mut had) = (false, false);
            let (mut set_ids, mut rep_ids) = (HashSet::new(), HashSet::new());
            for (set, a) in (0u32..).zip(&p.adaptation_sets) {
                let (mut here, mut gone) = (false, false);
                for (rep, r) in (0u32..).zip(&a.representations) {
                    let at = RepRef { period, set, rep };
                    if kept.contains(&at) {
                        here = true;
                        rep_ids.extend(r.id.as_deref());
                    } else {
                        gone = true;
                        lost.reps.insert(at);
                        let ids = lost.rep_ids.entry(period).or_default();
                        ids.extend(r.id.clone());
                    }
                }
                any |= here;
                had |= here || gone;
                if gone && !here {
                    lost.sets.insert((period, set));
                    lost.set_ids.entry(period).or_default().extend(a.id);
                } else {
                    set_ids.extend(a.id);
                    if gone {
                        lost.fewer.insert((period, set));
                    }
                }
            }
            // Un même identifiant peut rester ailleurs.
            if let Some(ids) = lost.set_ids.get_mut(&period) {
                ids.retain(|id| !set_ids.contains(id));
            }
            if let Some(ids) = lost.rep_ids.get_mut(&period) {
                ids.retain(|id| !rep_ids.contains(id.as_str()));
            }
            if !any && (had || ended) {
                lost.periods.insert(period);
                lost.period_ids.extend(p.id.clone());
            } else {
                period_ids.extend(p.id.as_deref());
            }
        }
        lost.period_ids
            .retain(|id| !period_ids.contains(id.as_str()));
        lost
    }

    fn set(&self, period: u32, id: &str) -> bool {
        let id = id.parse::<u32>().ok();
        let ids = self.set_ids.get(&period);
        id.zip(ids).is_some_and(|(id, ids)| ids.contains(&id))
    }

    fn rep(&self, period: u32, id: &str) -> bool {
        self.rep_ids
            .get(&period)
            .is_some_and(|ids| ids.contains(id))
    }
}

/// Élément ouvert.
#[derive(Clone, Copy)]
enum Frame {
    Mpd,
    Period(u32),
    Set(u32, u32),
    Rep(RepRef),
    /// `SegmentTemplate` d'une Representation ; vrai tant que ses segments restent à écrire.
    Own(RepRef, bool),
    Other,
}

/// Attributs à changer d'une balise : `None`, retiré ; un attribut écrit qui n'y est pas suit le nom.
type Changes = Vec<(&'static str, Option<String>)>;

struct Writer<'t> {
    text: &'t str,
    out: String,
    stack: Vec<Frame>,
    /// Profondeur dans un élément retiré (0 : aucun).
    dropped: usize,
    periods: u32,
    /// Rang du prochain `AdaptationSet` de la Period, de la prochaine Representation de l'ensemble.
    sets: u32,
    reps: u32,
    lost: &'t Lost,
    times: &'t Times,
}

/// Écrit `text` sans ce qui est perdu, aux temps `times` ; `None` : annulé.
fn written(
    text: &str,
    lost: &Lost,
    times: &Times,
    cancelled: &mut dyn FnMut() -> bool,
) -> Option<Result<String, DashError>> {
    let mut w = Writer {
        text,
        out: String::with_capacity(text.len()),
        stack: Vec::new(),
        dropped: 0,
        periods: 0,
        sets: 0,
        reps: 0,
        lost,
        times,
    };
    let mut reader = NsReader::from_str(text);
    let place = |p: u64| usize::try_from(p).map_or(text.len(), |p| p.min(text.len()));
    let mut ticks = 0u32;
    loop {
        if ticks.is_multiple_of(CANCEL_EVERY) && cancelled() {
            return None;
        }
        ticks = ticks.wrapping_add(1);
        let start = place(reader.buffer_position());
        let Ok((ns, ev)) = reader.read_resolved_event() else {
            return Some(Err(w.xml(start)));
        };
        let ns = ns_kind(&ns);
        let raw = &text[start..place(reader.buffer_position())];
        let done = match &ev {
            Event::Eof => return Some(Ok(w.out)),
            Event::Start(e) => w.open(ns, e, raw, false),
            Event::Empty(e) => w.open(ns, e, raw, true),
            Event::End(e) => {
                w.close(raw, e.name().as_ref());
                Some(())
            }
            _ => {
                w.keep(raw);
                Some(())
            }
        };
        if done.is_none() {
            return Some(Err(w.xml(start)));
        }
        if w.out.len() as u64 > 2 * MAX_MPD_BYTES {
            return Some(Err(DashError::TooLarge {
                limit: "MAX_MPD_BYTES",
            }));
        }
    }
}

/// Valeur de l'attribut `name`, sans préfixe.
fn value(e: &BytesStart<'_>, name: &str) -> Option<String> {
    let mut all = e.attributes();
    let mut all = all.with_checks(false).flatten();
    let a = all.find(|a| AsRef::<str>::as_ref(&a.key) == name)?;
    Some(a.normalized_value(XML_1_0).ok()?.into_owned())
}

fn escaped(v: &str) -> String {
    quick_xml::escape::escape(v).into_owned()
}

fn duration(d: Nanos) -> String {
    let whole = format!("{}.{:09}", d.0 / 1_000_000_000, d.0 % 1_000_000_000);
    let short = whole.trim_end_matches('0').trim_end_matches('.');
    format!("PT{short}S")
}

/// `list` sans ses éléments perdus ; `None` : il n'en reste aucun.
fn left(list: &str, by: &str, gone: impl Fn(&str) -> bool) -> Option<String> {
    let of = list.split(|c: char| c.is_whitespace() || c == ',');
    let of: Vec<&str> = of.filter(|x| !x.is_empty() && !gone(x)).collect();
    (!of.is_empty()).then(|| of.join(by))
}

impl Writer<'_> {
    fn xml(&self, at: usize) -> DashError {
        let line = self.text.as_bytes()[..at].split(|b| *b == b'\n').count();
        DashError::Xml {
            line: u32::try_from(line).unwrap_or(u32::MAX),
        }
    }

    fn lines(&mut self, raw: &str) {
        self.out
            .extend(std::iter::repeat_n('\n', raw.matches('\n').count()));
    }

    fn keep(&mut self, raw: &str) {
        if self.dropped > 0 {
            self.lines(raw);
        } else {
            self.out.push_str(raw);
        }
    }

    /// Balise ouvrante `raw` ; `None` : illisible.
    fn open(&mut self, ns: Ns, e: &BytesStart<'_>, raw: &str, empty: bool) -> Option<()> {
        if self.dropped > 0 {
            self.dropped += usize::from(!empty);
            self.lines(raw);
            return Some(());
        }
        let local = e.local_name();
        let local: &str = local.as_ref();
        let mut changes = Changes::new();
        let (frame, stays) = if ns == Ns::Dash {
            self.judge(e, local, &mut changes)
        } else {
            (Frame::Other, true)
        };
        if !stays {
            self.dropped = usize::from(!empty);
            self.lines(raw);
            return Some(());
        }
        let name = e.name();
        let name: &str = name.as_ref();
        let prefix = &name[..name.len() - local.len()];
        if local == "BitstreamSwitching" {
            // Après les segments, selon l'ordre du schéma.
            self.segments(prefix);
        }
        self.tag(e, raw, &changes)?;
        if !empty {
            self.stack.push(frame);
        } else if matches!(frame, Frame::Own(_, true)) {
            self.out.truncate(self.out.len() - 2);
            self.out.push('>');
            self.stack.push(frame);
            self.segments(prefix);
            self.stack.pop();
            let _ = write!(self.out, "</{name}>");
        }
        Some(())
    }

    fn close(&mut self, raw: &str, name: &str) {
        if self.dropped > 0 {
            self.dropped -= 1;
            self.lines(raw);
            return;
        }
        let prefix = name.split_once(':').map_or("", |(p, _)| &name[..=p.len()]);
        self.segments(prefix);
        self.stack.pop();
        self.out.push_str(raw);
    }

    /// Écrit les segments que doit le `SegmentTemplate` ouvert.
    fn segments(&mut self, prefix: &str) {
        let Some(Frame::Own(rep, due @ true)) = self.stack.last_mut() else {
            return;
        };
        *due = false;
        let Some(listed) = self.times.listed.get(rep) else {
            return;
        };
        let _ = write!(self.out, "<{prefix}SegmentTimeline>");
        for (t, d, n) in &listed.runs {
            let _ = write!(self.out, "<{prefix}S t=\"{t}\" d=\"{d}\"");
            if *n > 1 {
                let _ = write!(self.out, " r=\"{}\"", n - 1);
            }
            self.out.push_str("/>");
        }
        let _ = write!(self.out, "</{prefix}SegmentTimeline>");
    }

    /// Ce que devient l'élément DASH `local` ; faux : retiré.
    fn judge(&mut self, e: &BytesStart<'_>, local: &str, changes: &mut Changes) -> (Frame, bool) {
        let ended = self.times.ended;
        let parent = self.stack.last().copied();
        if ended && local == "BaseURL" {
            changes.extend(LIVE_AVAILABILITY.iter().map(|n| (*n, None)));
        }
        let gone = (Frame::Other, false);
        match (parent, local) {
            (None, "MPD") => {
                if ended {
                    changes.extend(LIVE_MPD.iter().map(|n| (*n, None)));
                    changes.push(("type", Some("static".to_owned())));
                }
                if self.times.retimed {
                    changes.push(("mediaPresentationDuration", self.times.lasts.map(duration)));
                }
                (Frame::Mpd, true)
            }
            (Some(Frame::Mpd), "Period") => {
                let at = self.periods;
                self.periods += 1;
                self.sets = 0;
                if let Some(times) = self.times.periods.get(&at) {
                    changes.push(("start", times.start.map(duration)));
                    if let Some(d) = times.duration {
                        changes.push(("duration", Some(duration(d))));
                    }
                }
                (Frame::Period(at), !self.lost.periods.contains(&at))
            }
            (Some(Frame::Mpd), n) if ended && LIVE_ELEMENTS.contains(&n) => gone,
            (Some(Frame::Period(p)), "AdaptationSet") => {
                let at = self.sets;
                self.sets += 1;
                self.reps = 0;
                if self.lost.fewer.contains(&(p, at)) {
                    changes.extend(SET_BOUNDS.iter().map(|n| (*n, None)));
                }
                (Frame::Set(p, at), !self.lost.sets.contains(&(p, at)))
            }
            (Some(Frame::Set(period, set)), "Representation") => {
                let rep = self.reps;
                self.reps += 1;
                let at = RepRef { period, set, rep };
                self.references(e, period, changes);
                (Frame::Rep(at), !self.lost.reps.contains(&at))
            }
            (Some(Frame::Period(p)), "Subset") => {
                let v = value(e, "contains").unwrap_or_default();
                let rest = left(&v, " ", |id| self.lost.set(p, id));
                let stays = rest.is_some();
                changes.push(("contains", rest));
                (Frame::Other, stays)
            }
            (Some(Frame::Period(p)), "Preselection") => {
                let v = value(e, "preselectionComponents").unwrap_or_default();
                let cites = v.split_whitespace().any(|id| self.lost.set(p, id));
                (Frame::Other, !cites)
            }
            (
                Some(Frame::Period(p) | Frame::Set(p, _) | Frame::Rep(RepRef { period: p, .. })),
                "SupplementalProperty" | "EssentialProperty",
            ) => (Frame::Other, self.property(e, p, changes)),
            (Some(Frame::Period(p) | Frame::Set(p, _)), "EventStream") => {
                self.events(e, p, changes);
                (Frame::Other, true)
            }
            (
                Some(at @ (Frame::Period(_) | Frame::Set(..) | Frame::Rep(_))),
                "SegmentTemplate" | "SegmentList" | "SegmentBase",
            ) => (self.declaration(at, local, changes), true),
            // Remplacés par ceux de la fenêtre.
            (Some(Frame::Own(..)), "SegmentTimeline") => gone,
            _ => (Frame::Other, true),
        }
    }

    /// Declaration de segments `local` sous `at`.
    fn declaration(&self, at: Frame, local: &str, changes: &mut Changes) -> Frame {
        let site = match at {
            Frame::Period(p) => (p, None, None),
            Frame::Set(p, s) => (p, Some(s), None),
            Frame::Rep(r) => (r.period, Some(r.set), Some(r.rep)),
            _ => return Frame::Other,
        };
        if let Some(to) = self.times.offsets.get(&site) {
            changes.push(("presentationTimeOffset", Some(to.to_string())));
        }
        if !self.times.ended {
            return Frame::Other;
        }
        changes.extend(LIVE_AVAILABILITY.iter().map(|n| (*n, None)));
        if local == "SegmentList" {
            changes.push(("startNumber", Some("0".to_owned())));
        }
        if local != "SegmentTemplate" {
            return Frame::Other;
        }
        changes.extend(LIVE_TEMPLATE.iter().map(|n| (*n, None)));
        if let Frame::Rep(rep) = at
            && let Some(listed) = self.times.listed.get(&rep)
        {
            changes.push(("startNumber", Some(listed.first.to_string())));
            return Frame::Own(rep, true);
        }
        if let Frame::Rep(rep) = at
            && self.times.unnumbered.contains(&rep)
        {
            changes.push(("startNumber", Some("0".to_owned())));
        }
        Frame::Other
    }

    /// Representations perdues que cite une Representation.
    fn references(&self, e: &BytesStart<'_>, period: u32, changes: &mut Changes) {
        let gone = |id: &str| self.lost.rep(period, id);
        if let Some(v) = value(e, "dependencyId")
            && v.split_whitespace().any(gone)
        {
            changes.push(("dependencyId", left(&v, " ", gone)));
        }
        if let Some(v) = value(e, "associationId")
            && v.split_whitespace().any(gone)
        {
            let ids: Vec<&str> = v.split_whitespace().collect();
            let kinds = value(e, "associationType").unwrap_or_default();
            let kinds: Vec<&str> = kinds.split_whitespace().collect();
            let rest = left(&v, " ", gone);
            if rest.is_none() {
                changes.push(("associationType", None));
            } else if kinds.len() == ids.len() {
                let both = ids.iter().zip(&kinds).filter(|(id, _)| !gone(id));
                let kinds: Vec<&str> = both.map(|(_, k)| *k).collect();
                changes.push(("associationType", Some(kinds.join(" "))));
            }
            changes.push(("associationId", rest));
        }
    }

    /// Descripteur qui cite un élément perdu ; faux : il n'a plus rien à citer.
    fn property(&self, e: &BytesStart<'_>, period: u32, changes: &mut Changes) -> bool {
        let scheme = value(e, "schemeIdUri").unwrap_or_default();
        let v = value(e, "value").unwrap_or_default();
        let gone = |id: &str| self.lost.set(period, id);
        match scheme.as_str() {
            "urn:mpeg:dash:adaptation-set-switching:2016"
            | "urn:dvb:dash:fallback_adaptation_set:2014"
            | "http://dashif.org/guidelines/trickmode" => {
                if !v.split([',', ' ']).any(gone) {
                    return true;
                }
                let by = if v.contains(',') { "," } else { " " };
                let rest = left(&v, by, gone);
                let stays = rest.is_some();
                changes.push(("value", rest));
                stays
            }
            // Une étiquette, puis les ensembles.
            "urn:mpeg:dash:preselection:2016" => {
                let sets = v.split_once(',').map_or("", |(_, sets)| sets);
                !sets.split([',', ' ']).any(gone)
            }
            "urn:mpeg:dash:period-continuity:2015" | "urn:mpeg:dash:period-connectivity:2015" => {
                !self.lost.period_ids.contains(v.trim())
            }
            _ => true,
        }
    }

    /// Événements d'une Period dont le début est retiré.
    fn events(&self, e: &BytesStart<'_>, period: u32, changes: &mut Changes) {
        let cut = self.times.periods.get(&period).map_or((0, 1), |p| p.cut);
        let number = |name| value(e, name).and_then(|v| v.trim().parse::<u64>().ok());
        let by = ticks(cut, number("timescale").unwrap_or(1).max(1));
        if let Some(by) = by.filter(|by| *by > 0) {
            let to = number("presentationTimeOffset")
                .unwrap_or(0)
                .saturating_add(by);
            changes.push(("presentationTimeOffset", Some(to.to_string())));
        }
    }

    /// Écrit la balise `raw`, ses attributs changés ; les sauts de ligne d'un attribut retiré restent.
    fn tag(&mut self, e: &BytesStart<'_>, raw: &str, changes: &Changes) -> Option<()> {
        if changes.is_empty() {
            self.out.push_str(raw);
            return Some(());
        }
        let inside: &str = e;
        let name = e.name();
        let name: &str = name.as_ref();
        let mut kept = String::with_capacity(inside.len());
        let mut found: HashSet<&str> = HashSet::new();
        let mut from = name.len();
        for a in e.attributes().with_checks(false) {
            let a = a.ok()?;
            let at = (a.value.as_ptr() as usize).checked_sub(inside.as_ptr() as usize)?;
            let end = at.checked_add(a.value.len() + 1)?;
            let whole = inside.get(from..end)?;
            from = end;
            let key: &str = a.key.as_ref();
            match changes.iter().find(|(n, _)| *n == key) {
                None => kept.push_str(whole),
                Some((n, by)) => {
                    found.insert(n);
                    if let Some(by) = by {
                        let _ = write!(kept, " {n}=\"{}\"", escaped(by));
                    }
                    kept.extend(std::iter::repeat_n('\n', whole.matches('\n').count()));
                }
            }
        }
        kept.push_str(inside.get(from..)?);
        self.out.push('<');
        self.out.push_str(name);
        for (n, by) in changes {
            if let Some(by) = by.as_ref().filter(|_| !found.contains(n)) {
                let _ = write!(self.out, " {n}=\"{}\"", escaped(by));
            }
        }
        self.out.push_str(&kept);
        self.out
            .push_str(if raw.ends_with("/>") { "/>" } else { ">" });
        Some(())
    }
}
