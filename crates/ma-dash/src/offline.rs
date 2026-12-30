//! MPD d'une copie locale, réduit à ce qu'elle contient (`COPY.PLAY.01`) : [`offline_mpd`].
//!
//! - **Retirés** : les Representations que la copie n'a pas, puis l'`AdaptationSet` et la Period qui n'en
//!   ont plus, et ce qui les citait (`@dependencyId`, `@associationId`, `Preselection`, `Subset`,
//!   descripteurs de bascule, de lecture rapide et de continuité). Une Period retirée ne laisse pas de
//!   trou : les autres se suivent, chacune avec sa durée écrite.
//! - **Fidélité** : le résultat est relu ; s'il ne désigne pas les mêmes segments, le MPD est rendu entier.
//! - **Lignes** : autant qu'avant chaque élément gardé.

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
/// Pas d'observation de l'annulation.
const CANCEL_EVERY: u32 = 1024;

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
    /// Vrai si le MPD est en direct.
    pub live: bool,
}

/// Réduit le MPD `text`, déjà resérialisé ([`crate::plain_mpd`]), aux Representations `kept` ;
/// `now` : heure de sa fenêtre ([`live_segments`]). Rendu tel quel si `kept` n'en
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
    if kept.is_empty() || kept.len() == all.len() {
        return whole(live);
    }
    let was = Was {
        model: &model,
        probe: &probe,
        now,
        cancel,
    };
    let lost = Lost::new(&model, &kept);
    let times = was.reduced(&lost);
    let out = match written(text, &lost, &times, stop)? {
        Ok(out) => out,
        Err(e) => return Some(Err(e)),
    };
    if was.same(&out, &kept)? {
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

/// Temps d'une Period.
#[derive(Debug, Default, Clone)]
struct PeriodTimes {
    /// `None` : `@start` retiré, elle suit la précédente.
    start: Option<Nanos>,
    /// `None` : `@duration` inchangé.
    duration: Option<Nanos>,
}

/// Temps du MPD écrit.
#[derive(Debug, Default)]
struct Times {
    /// Vrai : `mediaPresentationDuration` devient `lasts` (`None` : retiré).
    retimed: bool,
    lasts: Option<Nanos>,
    periods: HashMap<u32, PeriodTimes>,
}

/// Le MPD de départ, à l'heure de sa fenêtre.
struct Was<'a> {
    model: &'a Mpd,
    probe: &'a Url,
    now: DateTime,
    cancel: &'a AtomicBool,
}

impl<'a> Was<'a> {
    fn segmenter(&self) -> Segmenter<'a> {
        Segmenter::cancellable(self.model, self.probe, self.cancel)
    }

    /// Segments de `rep` dans la fenêtre.
    fn segments(&self, sg: &mut Segmenter<'_>, rep: RepRef) -> Option<SegmentIter> {
        let segs = sg.segments(rep).ok()?;
        Some(live_segments(self.model, rep, segs, self.now).0)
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
    /// instants. `None` : annulé.
    fn same(&self, out: &str, kept: &HashSet<RepRef>) -> Option<bool> {
        let stop = &mut || self.cancel.load(Ordering::Relaxed);
        let Ok((new, _)) = parse_str_cancellable(out, self.probe, stop)? else {
            return Some(false);
        };
        let mut old: Vec<RepRef> = kept.iter().copied().collect();
        old.sort_unstable();
        let now: Vec<RepRef> = refs(&new).collect();
        if new.kind != self.model.kind || old.len() != now.len() {
            return Some(false);
        }
        let is = Was {
            model: &new,
            ..*self
        };
        let (mut a, mut b) = (self.segmenter(), is.segmenter());
        let mut same = true;
        for (was, now) in old.into_iter().zip(now) {
            let pair = (self.segments(&mut a, was), is.segments(&mut b, now));
            if stop() {
                return None;
            }
            same &= match pair {
                (Some(was), Some(now)) => alike(&was, &now),
                (was, now) => was.is_none() && now.is_none(),
            };
        }
        Some(same)
    }
}

/// `was` et `now` désignent les mêmes ressources, aux mêmes instants.
fn alike(was: &SegmentIter, now: &SegmentIter) -> bool {
    let n = was.len();
    was.init() == now.init()
        && n == now.len()
        && was.kind() == now.kind()
        && (was.kind() != AddressingKind::Base || was.base_url() == now.base_url())
        && [0, 1, n / 2, n.saturating_sub(1)]
            .into_iter()
            .filter(|k| *k < n)
            .all(|k| match (was.get(k), now.get(k)) {
                (Some(a), Some(b)) => {
                    (a.uri, a.range, a.number, a.time, a.start)
                        == (b.uri, b.range, b.number, b.time, b.start)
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
    fn new(model: &Mpd, kept: &HashSet<RepRef>) -> Lost {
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
            if !any && had {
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
            Event::End(_) => {
                w.close(raw);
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
        self.tag(e, raw, &changes)?;
        if !empty {
            self.stack.push(frame);
        }
        Some(())
    }

    fn close(&mut self, raw: &str) {
        if self.dropped > 0 {
            self.dropped -= 1;
            self.lines(raw);
            return;
        }
        self.stack.pop();
        self.out.push_str(raw);
    }

    /// Ce que devient l'élément DASH `local` ; faux : retiré.
    fn judge(&mut self, e: &BytesStart<'_>, local: &str, changes: &mut Changes) -> (Frame, bool) {
        let parent = self.stack.last().copied();
        match (parent, local) {
            (None, "MPD") => {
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
            _ => (Frame::Other, true),
        }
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
