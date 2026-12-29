//! Résultats de la passe : courbes, épisodes, et ce que chaque règle n'a pas jugé.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::SyncSender;

use ma_buffer::messages::{self, Reason};
use ma_buffer::{
    Assumptions, Buf, CpbParams, DpbClock, HrdTest, Sink, Transfer, TstdParams, VbvParams,
};
use ma_core::{
    At, AxisTime, Codec, Episode, EpisodeRule, EpisodeTracker, MAX_EPISODES, Message,
    TICKS_PER_SECOND, UnjudgedWhy,
};
use ma_store::{
    CurveAssumptions, CurveBlock, CurveBuilder, CurveId, CurveInfoRow, CurveLimit, CurveStats,
    RuleResultRow, RuleUnjudgedRow,
};
use ma_timing::Families;

use super::{PictureMark, Removal};

/// Points gardés au plus dans une fenêtre fine : bien plus qu'une seconde n'en a, même à 1 Gb/s.
const MAX_FINE_POINTS: usize = 1 << 21;

/// Place d'une image, ou d'un instant, sur l'axe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Spot {
    pub idx: u32,
    pub seg: u32,
    pub axis: i64,
}

/// Ce que dit un modèle, avec ses propres instants.
#[derive(Debug, Clone, Copy)]
pub(super) enum Event {
    Level(Buf, i64, u64),
    Fault(&'static EpisodeRule, u32, i64, i64),
    Unjudged(UnjudgedWhy, u32),
}

/// Reçoit un modèle ; ses instants se placent ensuite sur l'axe.
#[derive(Debug, Default)]
pub(super) struct Tap(pub Vec<Event>, Arc<AtomicBool>);

impl Sink for Tap {
    fn level(&mut self, buf: Buf, t: i64, bytes: u64) {
        self.0.push(Event::Level(buf, t, bytes));
    }

    fn fault(&mut self, rule: &'static EpisodeRule, decode_idx: u32, t: i64, value: i64) {
        self.0.push(Event::Fault(rule, decode_idx, t, value));
    }

    fn unjudged(&mut self, why: UnjudgedWhy, decode_idx: u32, _: i64) {
        self.0.push(Event::Unjudged(why, decode_idx));
    }

    fn stopped(&self) -> bool {
        self.1.load(Ordering::Relaxed)
    }
}

/// Un objet de modèle ; il a ses propres épisodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Channel {
    Tstd,
    Cpb(HrdTest),
    Stamps,
    Output,
    Estimated,
    Dpb,
    Vbv,
}

/// Règles jugées, ou non, ensemble.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Group {
    Tstd,
    /// Image qui manque dans EB : sans objet en faible délai.
    Late,
    /// Séjour trop long : sans réponse pour une image peut-être fixe.
    Delay,
    Cpb,
    Stamps,
    Output,
    Estimated,
    Dpb,
    Vbv,
}

impl Channel {
    pub(super) fn group(self) -> Group {
        match self {
            Channel::Tstd => Group::Tstd,
            Channel::Cpb(_) => Group::Cpb,
            Channel::Stamps => Group::Stamps,
            Channel::Output => Group::Output,
            Channel::Estimated => Group::Estimated,
            Channel::Dpb => Group::Dpb,
            Channel::Vbv => Group::Vbv,
        }
    }

    fn curve(self, buf: Buf) -> CurveId {
        match (self, buf) {
            (Channel::Cpb(t), _) => CurveId::Cpb {
                vcl: !t.nal,
                index: t.index,
            },
            (_, Buf::Tb) => CurveId::Tb,
            (_, Buf::Mb) => CurveId::Mb,
            (_, Buf::Eb) => CurveId::Eb,
            (_, Buf::Dpb) => CurveId::Dpb,
            (_, Buf::Vbv) => CurveId::Vbv,
            (_, Buf::Estimated | Buf::Cpb) => CurveId::CpbEstimated,
        }
    }
}

impl Group {
    /// Ceux du T-STD.
    pub(super) const TSTD: [Group; 3] = [Group::Tstd, Group::Late, Group::Delay];

    /// Règles du groupe ; `params` : celles que la méthode du T-STD a en plus.
    pub(super) fn rules(self, tstd: Option<&TstdParams>) -> Vec<&'static EpisodeRule> {
        use messages as m;
        match self {
            Group::Tstd => {
                let schedule = tstd.is_some_and(|p| p.transfer == Transfer::Schedule);
                let mut all = vec![&m::TB_OVERFLOW, &m::MB_OVERFLOW, &m::TB_NOT_EMPTY];
                all.push(&m::AU_TOO_LARGE);
                all.extend(schedule.then_some(&m::EB_OVERFLOW));
                all.extend(
                    tstd.is_some_and(|p| p.mb_must_empty)
                        .then_some(&m::MB_NOT_EMPTY),
                );
                all
            }
            Group::Delay => vec![&m::DELAY],
            Group::Late => {
                let schedule = tstd.is_some_and(|p| p.transfer == Transfer::Schedule);
                let mut all = vec![&m::EB_UNDERFLOW];
                all.extend(schedule.then_some(&m::MB_UNDERFLOW));
                all
            }
            Group::Cpb => m::CPB_RULES.to_vec(),
            Group::Stamps => vec![&m::HRD_DTS, &m::HRD_PTS],
            Group::Output => vec![&m::HRD_OUTPUT],
            Group::Estimated => vec![&m::ESTIMATED_UNDERFLOW],
            Group::Dpb => vec![&m::DPB_OVERFLOW],
            Group::Vbv => m::VBV_RULES.to_vec(),
        }
    }
}

/// Paramètres qu'un message cite.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Tstd(TstdParams),
    Cpb(CpbParams),
    /// Son texte cite un horodatage, lu plus tard dans l'index.
    Stamps,
    Output,
    Estimated(Assumptions),
    Dpb(u32, DpbClock),
    Vbv(VbvParams),
}

impl Kind {
    /// Tailles des buffers que montrent les courbes de `channel`.
    fn limits(&self, channel: Channel) -> Vec<(CurveId, CurveLimit)> {
        let plain = |buf, size: u64| (channel.curve(buf), limit(size, None));
        match self {
            Kind::Tstd(p) => vec![
                plain(Buf::Tb, p.tb_bytes.into()),
                plain(Buf::Mb, p.mb_bytes),
                plain(Buf::Eb, p.eb_bytes),
            ],
            Kind::Cpb(p) => vec![plain(Buf::Cpb, p.rate.cpb_size / 8)],
            Kind::Estimated(a) => {
                let assumed = CurveAssumptions {
                    rate: a.rate,
                    size: a.size,
                    declared: a.declared,
                    start_delay: a.start_delay,
                    varies: false,
                };
                vec![(
                    channel.curve(Buf::Estimated),
                    limit(a.size / 8, Some(assumed)),
                )]
            }
            // Une image est toujours gardée ([`messages::dpb_message`]).
            Kind::Dpb(size, _) => vec![plain(Buf::Dpb, (*size).max(1).into())],
            Kind::Vbv(p) => vec![plain(Buf::Vbv, p.size_bits / 8)],
            Kind::Stamps | Kind::Output => Vec::new(),
        }
    }
}

fn limit(size: u64, assumed: Option<CurveAssumptions>) -> CurveLimit {
    let size = i64::try_from(size).unwrap_or(i64::MAX);
    CurveLimit {
        least: size,
        most: size,
        assumed,
    }
}

struct Slot {
    channel: Channel,
    kind: Kind,
    codec: Codec,
    tracker: EpisodeTracker,
}

/// Épisode fini, et de quoi écrire son message.
#[derive(Debug, Clone, Copy)]
pub(super) struct Found {
    pub episode: Episode,
    pub kind: Kind,
    pub codec: Codec,
}

impl Found {
    /// `stamp` : horodatage de son image, en ticks, pour [`Kind::Stamps`].
    pub(super) fn message(&self, stamp: i64) -> Message {
        let (e, codec) = (&self.episode, self.codec);
        match &self.kind {
            Kind::Tstd(p) => messages::message(e, p, codec),
            Kind::Cpb(p) => messages::cpb_message(e, p, codec),
            Kind::Stamps => messages::stamp_message(e, stamp, codec),
            Kind::Output => messages::output_message(e, codec),
            Kind::Estimated(a) => messages::estimated_message(e, a, codec),
            Kind::Dpb(size, clock) => messages::dpb_message(e, *size, codec, *clock),
            Kind::Vbv(p) => messages::vbv_message(e, p),
        }
    }
}

struct Curve {
    id: CurveId,
    builder: CurveBuilder,
    /// Plus petite et plus grande valeurs, plus grande marche, dernière valeur.
    figures: Option<(i64, i64, i64, i64)>,
    partial: bool,
}

/// Images laissées de côté pour une cause.
#[derive(Debug, Clone, Copy)]
struct Left {
    edge: bool,
    count: u64,
    last: Option<u32>,
}

#[derive(Default)]
struct Tally {
    rules: Vec<&'static EpisodeRule>,
    judged: bool,
    left: BTreeMap<&'static str, Left>,
}

/// Trou d'une courbe au-delà duquel rien ne relie ses deux points.
const MAX_GAP: i64 = TICKS_PER_SECOND;
/// Retraits envoyés ensemble.
const REMOVALS: usize = 256;
/// Retraits en attente au plus : bien plus que les images du plus long séjour admis.
const MAX_WAITING: usize = 1 << 13;

/// Point d'une courbe, et son tronçon.
type Dot = (i64, u64, u32);

/// Une courbe, lue à l'instant de chaque retrait.
#[derive(Debug)]
struct Gauge {
    id: CurveId,
    /// Points depuis le dernier d'avant l'image en cours : un modèle peut être en avance sur elle.
    dots: VecDeque<Dot>,
    /// Instant du dernier point oublié : jusque-là, celui d'avant un retrait n'est plus connu.
    lost: Option<i64>,
    /// Retraits qu'aucun point n'a encore atteints : leur rang dans [`Removals::rows`].
    waiting: usize,
}

impl Gauge {
    fn forget(&mut self) {
        let t = self.dots.pop_front().map(|d| d.0);
        self.lost = self.lost.max(t);
    }

    /// Remplissage en `t`, entre deux points de suite : juste avant la marche qui a lieu à cet instant.
    fn between(before: Option<&Dot>, after: Dot, t: i64) -> Option<u64> {
        if after.0 == t {
            return Some(after.1);
        }
        let b = before.filter(|b| b.2 == after.2 && b.0 < t && after.0 - b.0 <= MAX_GAP)?;
        let (from, to) = (i128::from(b.1), i128::from(after.1));
        let (part, whole) = (i128::from(t - b.0), i128::from(after.0 - b.0));
        u64::try_from(from + (to - from) * part / whole).ok()
    }
}

/// Remplissage de chaque courbe au retrait de chaque image, au fil de la simulation. La mémoire est bornée quoi que
/// dise le fichier : au plafond, un niveau reste inconnu.
#[derive(Debug)]
pub(super) struct Removals {
    gauges: Vec<Gauge>,
    /// Images pas encore envoyées.
    rows: VecDeque<Removal>,
    to: SyncSender<Vec<Removal>>,
    /// Plafonds des points gardés, toutes courbes réunies, et des images en attente.
    max_dots: usize,
    max_rows: usize,
    /// Plus personne ne les attend.
    pub gone: bool,
}

impl Removals {
    pub(super) fn new(curves: &[CurveId], to: SyncSender<Vec<Removal>>) -> Removals {
        let gauge = |&id| Gauge {
            id,
            dots: VecDeque::new(),
            lost: None,
            waiting: 0,
        };
        Removals {
            gauges: curves.iter().map(gauge).collect(),
            rows: VecDeque::new(),
            to,
            max_dots: MAX_FINE_POINTS,
            max_rows: MAX_WAITING,
            gone: false,
        }
    }

    /// `end` : fin de la fenêtre, comprise.
    fn push(&mut self, id: CurveId, dot: Dot, end: i64) {
        let Some(i) = self.gauges.iter().position(|g| g.id == id) else {
            return;
        };
        let g = &mut self.gauges[i];
        // Le premier point d'après la fenêtre suffit à toutes ses images.
        if dot.0 > end && g.dots.back().is_some_and(|d| d.0 > end) {
            return;
        }
        while let Some(row) = self.rows.get_mut(g.waiting).filter(|r| r.mark.t <= dot.0) {
            row.levels[i] = Gauge::between(g.dots.back(), dot, row.mark.t);
            g.waiting += 1;
        }
        g.dots.push_back(dot);
        // Les images n'avancent plus alors que les octets passent : les plus vieux points s'oublient.
        if self.gauges.iter().map(|g| g.dots.len()).sum::<usize>() > self.max_dots {
            let longest = self.gauges.iter_mut().max_by_key(|g| g.dots.len());
            longest.into_iter().for_each(Gauge::forget);
        }
    }

    /// Les images suivantes sont à l'instant `t` ou après.
    fn advance(&mut self, t: i64) {
        for g in &mut self.gauges {
            while g.dots.get(1).is_some_and(|d| d.0 < t) {
                g.forget();
            }
        }
    }

    fn mark(&mut self, mark: PictureMark) {
        if self.rows.len() >= self.max_rows {
            self.send(self.rows.len());
        }
        let mut row = Removal {
            mark,
            levels: vec![None; self.gauges.len()],
        };
        let rank = self.rows.len();
        for (g, level) in self.gauges.iter_mut().zip(&mut row.levels) {
            // Une image plus tôt attend : celle-ci aussi.
            if g.waiting < rank {
                continue;
            }
            if g.lost.is_some_and(|t| mark.t <= t) {
                g.waiting = rank + 1;
                continue;
            }
            if let Some(i) = g.dots.iter().position(|d| d.0 >= mark.t) {
                let before = i.checked_sub(1).and_then(|b| g.dots.get(b));
                *level = Gauge::between(before, g.dots[i], mark.t);
                g.waiting = rank + 1;
            }
        }
        self.rows.push_back(row);
    }

    /// Plus aucun octet ne vient : un buffer vide à son dernier point l'est encore aux derniers retraits.
    fn finish(&mut self) {
        for (i, g) in self.gauges.iter().enumerate() {
            let Some(&(end, 0, _)) = g.dots.back() else {
                continue;
            };
            for row in self.rows.iter_mut().skip(g.waiting) {
                if (end..=end + MAX_GAP).contains(&row.mark.t) {
                    row.levels[i] = Some(0);
                }
            }
        }
    }

    /// Envoie les images que toutes les courbes ont atteintes, et celles d'avant `late`, qu'aucune n'atteindra
    /// plus ; `all` : toutes, même peu.
    pub(super) fn settle(&mut self, late: i64, all: bool) {
        if all {
            self.finish();
        }
        let reached = self.gauges.iter().map(|g| g.waiting).min();
        let reached = reached.unwrap_or(self.rows.len());
        let late = self.rows.partition_point(|r| r.mark.t < late);
        let n = if all {
            self.rows.len()
        } else {
            reached.max(late)
        };
        if n == 0 || (n < REMOVALS && !all) {
            return;
        }
        self.send(n);
    }

    /// Envoie les `n` premières images ; un niveau pas encore connu reste vide.
    fn send(&mut self, n: usize) {
        let list = self.rows.drain(..n).collect();
        for g in &mut self.gauges {
            g.waiting = g.waiting.saturating_sub(n);
        }
        self.gone |= self.to.send(list).is_err();
    }
}

/// Points exacts d'une fenêtre de l'axe, bornes comprises.
#[derive(Debug)]
pub(super) struct Window {
    pub from: i64,
    pub to: i64,
    pub curves: Vec<(CurveId, Vec<(i64, u64)>)>,
    points: usize,
    /// Dernier instant de chaque courbe, dans la fenêtre ou non.
    seen: Vec<(CurveId, i64)>,
    pub pictures: Vec<PictureMark>,
    /// Au lieu des points, le remplissage à chaque retrait.
    pub removals: Option<Removals>,
}

impl Window {
    pub(super) fn new(from: i64, to: i64) -> Window {
        Window {
            from,
            to,
            curves: Vec::new(),
            points: 0,
            seen: Vec::new(),
            pictures: Vec::new(),
            removals: None,
        }
    }

    /// L'image qui suit, avant ce que les modèles en disent.
    pub(super) fn picture(&mut self, mark: PictureMark) {
        if let Some(r) = &mut self.removals {
            r.advance(mark.t);
        }
        if !(self.from..=self.to).contains(&mark.t) {
            return;
        }
        match &mut self.removals {
            Some(r) => r.mark(mark),
            None => self.pictures.push(mark),
        }
    }

    /// Toutes les courbes vues ont dépassé la fenêtre.
    pub(super) fn done(&self) -> bool {
        self.removals.is_none() && !self.seen.is_empty() && self.seen.iter().all(|s| s.1 > self.to)
    }

    fn push(&mut self, id: CurveId, (t, value, seg): Dot) {
        if let Some(r) = &mut self.removals {
            return r.push(id, (t, value, seg), self.to);
        }
        match self.seen.iter_mut().find(|s| s.0 == id) {
            Some(s) => s.1 = s.1.max(t),
            None => self.seen.push((id, t)),
        }
        if !(self.from..=self.to).contains(&t) || self.points >= MAX_FINE_POINTS {
            return;
        }
        self.points += 1;
        match self.curves.iter_mut().find(|c| c.0 == id) {
            Some(c) => c.1.push((t, value)),
            None => self.curves.push((id, vec![(t, value)])),
        }
    }
}

/// Réunit les résultats ; la mémoire est bornée par le nombre de courbes, de règles et d'épisodes gardés.
pub(super) struct Out {
    curves: Vec<Curve>,
    slots: Vec<Slot>,
    found: Vec<Found>,
    /// Épisodes gardés et épisodes comptés de chaque règle.
    totals: BTreeMap<&'static str, (usize, u64)>,
    whys: BTreeMap<&'static str, (Reason, EpisodeTracker)>,
    tallies: BTreeMap<Group, Tally>,
    /// Tailles des buffers.
    limits: Vec<(CurveId, CurveLimit)>,
    /// Épisodes de chaque test de CPB, un ajout par jeu de paramètres.
    cpb_faults: Vec<(CurveId, u64)>,
    families: Families,
    window: Option<Window>,
    /// Dernier instant d'une courbe.
    latest: i64,
    /// La passe s'arrête.
    stop: Arc<AtomicBool>,
}

/// Bilan de [`Out::finish`].
pub(super) struct Results {
    pub blocks: Vec<CurveBlock>,
    pub infos: Vec<CurveInfoRow>,
    pub rules: Vec<RuleResultRow>,
    pub unjudged: Vec<RuleUnjudgedRow>,
    pub found: Vec<Found>,
    /// Une cause par épisode, à dire.
    pub whys: Vec<(Reason, Episode)>,
}

impl Out {
    /// `families` : règles à garder ; `window` : ne garde que ces points, sans rien juger.
    pub(super) fn new(families: Families, window: Option<Window>, stop: Arc<AtomicBool>) -> Out {
        Out {
            curves: Vec::new(),
            slots: Vec::new(),
            found: Vec::new(),
            totals: BTreeMap::new(),
            whys: BTreeMap::new(),
            tallies: BTreeMap::new(),
            limits: Vec::new(),
            cpb_faults: Vec::new(),
            families,
            window,
            latest: i64::MIN,
            stop,
        }
    }

    /// Pour un modèle qui voit l'arrêt au milieu d'une image.
    pub(super) fn tap(&self) -> Tap {
        Tap(Vec::new(), Arc::clone(&self.stop))
    }

    pub(super) fn window(&self) -> Option<&Window> {
        self.window.as_ref()
    }

    pub(super) fn window_mut(&mut self) -> Option<&mut Window> {
        self.window.as_mut()
    }

    pub(super) fn into_window(self) -> Option<Window> {
        self.window
    }

    /// L'objet de `channel` a ces paramètres. Un nouvel objet de mêmes paramètres continue les épisodes
    /// du précédent.
    pub(super) fn open(&mut self, channel: Channel, kind: Kind, codec: Codec) {
        let tstd = match &kind {
            Kind::Tstd(p) => Some(p),
            _ => None,
        };
        let groups: &[Group] = match channel {
            Channel::Tstd => &Group::TSTD,
            _ => &[channel.group()],
        };
        for g in groups {
            let known = &mut self.tallies.entry(*g).or_default().rules;
            for rule in g.rules(tstd) {
                if known.iter().all(|r| r.def.id != rule.def.id) {
                    known.push(rule);
                }
            }
        }
        if let Some(i) = self.slots.iter().position(|s| s.channel == channel) {
            if (self.slots[i].kind, self.slots[i].codec) == (kind, codec) {
                return;
            }
            let old = self.slots.swap_remove(i);
            self.close(old);
        }
        for (id, new) in kind.limits(channel) {
            let Some((_, l)) = self.limits.iter_mut().find(|l| l.0 == id) else {
                self.limits.push((id, new));
                continue;
            };
            (l.least, l.most) = (l.least.min(new.least), l.most.max(new.most));
            if let (Some(a), Some(b)) = (&mut l.assumed, new.assumed) {
                a.varies |= CurveAssumptions {
                    varies: false,
                    ..*a
                } != b;
            }
        }
        self.slots.push(Slot {
            channel,
            kind,
            codec,
            tracker: EpisodeTracker::default(),
        });
    }

    fn close(&mut self, slot: Slot) {
        let mut episodes = slot.tracker.finish();
        let families = self.families;
        if let Channel::Cpb(_) = slot.channel {
            let id = slot.channel.curve(Buf::Cpb);
            let count = episodes.totals.iter().map(|t| t.1).sum();
            match self.cpb_faults.iter_mut().find(|f| f.0 == id) {
                Some(f) => f.1 += count,
                None => self.cpb_faults.push((id, count)),
            }
        }
        episodes.totals.retain(|t| families.has(t.0));
        episodes.list.retain(|e| families.has(e.rule));
        for (rule, n) in &episodes.totals {
            self.totals.entry(rule.def.id).or_default().1 += n;
        }
        for episode in episodes.list {
            let kept = &mut self.totals.entry(episode.rule.def.id).or_default().0;
            if *kept < MAX_EPISODES {
                *kept += 1;
                self.found.push(Found {
                    episode,
                    kind: slot.kind,
                    codec: slot.codec,
                });
            }
        }
    }

    /// Range ce qu'un modèle a dit. `place` : tronçon et instant d'un événement ; `None` : `at`.
    pub(super) fn take(
        &mut self,
        channel: Channel,
        tap: &mut Tap,
        at: Spot,
        place: impl Fn(&Event) -> Option<(u32, i64)>,
    ) {
        for e in tap.0.drain(..) {
            let (seg, axis) = place(&e).unwrap_or((at.seg, at.axis));
            match e {
                Event::Level(buf, _, value) => {
                    let id = channel.curve(buf);
                    self.level(id, Spot { seg, axis, ..at }, value);
                }
                Event::Fault(rule, idx, _, value) => self.fault(
                    channel,
                    rule,
                    At {
                        decode_idx: idx,
                        segment: seg,
                        axis: AxisTime(axis),
                    },
                    value,
                ),
                Event::Unjudged(why, idx) => {
                    let own = [channel.group()];
                    let groups = match channel {
                        Channel::Tstd => &Group::TSTD[..],
                        _ => &own,
                    };
                    for g in groups {
                        self.leave(*g, why, Spot { idx, ..at });
                    }
                }
            }
        }
    }

    fn level(&mut self, id: CurveId, at: Spot, value: u64) {
        self.latest = self.latest.max(at.axis);
        if let Some(w) = &mut self.window {
            w.push(id, (at.axis, value, at.seg));
            return;
        }
        let value = i64::try_from(value).unwrap_or(i64::MAX);
        let i = self.curves.iter().position(|c| c.id == id);
        let i = i.unwrap_or_else(|| {
            self.curves.push(Curve {
                id,
                builder: CurveBuilder::new(id),
                figures: None,
                partial: false,
            });
            self.curves.len() - 1
        });
        let c = &mut self.curves[i];
        let step = value - c.figures.map_or(value, |f| f.3);
        c.figures = Some(match c.figures {
            None => (value, value, 0, value),
            Some((min, max, most, _)) => {
                let most = if step.unsigned_abs() > most.unsigned_abs() {
                    step
                } else {
                    most
                };
                (min.min(value), max.max(value), most, value)
            }
        });
        c.builder.push(AxisTime(at.axis), value, Some(step), at.idx);
    }

    fn fault(&mut self, channel: Channel, rule: &'static EpisodeRule, at: At, value: i64) {
        if let Some(s) = self.slots.iter_mut().find(|s| s.channel == channel) {
            s.tracker.hit(rule, &at, value);
        }
    }

    pub(super) fn judge(&mut self, group: Group) {
        self.tallies.entry(group).or_default().judged = true;
    }

    /// Les règles de `group` ne jugent pas cette image. Un bord normal ou un contrôle sans objet n'a pas
    /// de message.
    pub(super) fn leave(&mut self, group: Group, why: impl Into<Reason>, at: Spot) {
        if self.window.is_some() {
            return;
        }
        let why = why.into();
        let left = &mut self.tallies.entry(group).or_default().left;
        let left = left.entry(why.code()).or_insert(Left {
            edge: why.is_edge(),
            count: 0,
            last: None,
        });
        if left.last.replace(at.idx) != Some(at.idx) {
            left.count += 1;
        }
        let families = self.families;
        let wanted =
            families.has(&messages::UNJUDGED) && group.rules(None).iter().any(|r| families.has(r));
        if why.is_edge() || why.is_exempt() || !wanted {
            return;
        }
        let (_, tracker) = self
            .whys
            .entry(why.code())
            .or_insert_with(|| (why, EpisodeTracker::default()));
        let at = At {
            decode_idx: at.idx,
            segment: at.seg,
            axis: AxisTime(at.axis),
        };
        tracker.hit(&messages::UNJUDGED, &at, 0);
    }

    /// Le groupe est sans objet pour les images données jusqu'ici, si rien n'en a été jugé.
    pub(super) fn forget(&mut self, group: Group) {
        if self.tallies.get(&group).is_some_and(|t| !t.judged) {
            self.tallies.remove(&group);
        }
    }

    pub(super) fn latest(&self) -> i64 {
        self.latest
    }

    /// Un CPB déclaré a une courbe.
    pub(super) fn has_cpb(&self) -> bool {
        let cpb = |c: &Curve| matches!(c.id, CurveId::Cpb { .. });
        self.curves.iter().any(cpb)
    }

    /// Cause la plus fréquente des images que le groupe laisse de côté.
    pub(super) fn most_left(&self, group: Group) -> Option<&'static str> {
        let left = &self.tallies.get(&group)?.left;
        left.iter().max_by_key(|l| l.1.count).map(|l| *l.0)
    }

    /// Blocs de courbe finis.
    pub(super) fn blocks(&mut self) -> Vec<CurveBlock> {
        self.curves
            .iter_mut()
            .flat_map(|c| c.builder.take())
            .collect()
    }

    /// `absent` : courbes attendues, et pourquoi elles peuvent manquer.
    pub(super) fn finish(mut self, absent: &[(CurveId, String)]) -> Results {
        for slot in std::mem::take(&mut self.slots) {
            self.close(slot);
        }
        self.mark_partial();
        let mut out = Results {
            blocks: Vec::new(),
            infos: Vec::new(),
            rules: Vec::new(),
            unjudged: Vec::new(),
            found: std::mem::take(&mut self.found),
            whys: Vec::new(),
        };
        out.found
            .sort_by_key(|f| (f.episode.first_idx, f.episode.rule.def.id));
        for (id, why) in absent {
            if self.curves.iter().all(|c| c.id != *id) {
                out.infos.push(CurveInfoRow {
                    curve: *id,
                    stats: Err(why.clone()),
                    limit: None,
                    faults: 0,
                });
            }
        }
        for c in self.curves {
            if let Some((min, max, max_step, _)) = c.figures {
                out.infos.push(CurveInfoRow {
                    curve: c.id,
                    stats: Ok(CurveStats {
                        min,
                        max,
                        slope_ms_per_hour: None,
                        max_step,
                        partial: c.partial,
                    }),
                    limit: self.limits.iter().find(|l| l.0 == c.id).map(|l| l.1),
                    faults: self
                        .cpb_faults
                        .iter()
                        .filter(|f| f.0 == c.id)
                        .map(|f| f.1)
                        .sum(),
                });
            }
            out.blocks.extend(c.builder.finish());
        }
        for (group, t) in &self.tallies {
            let rules = if t.rules.is_empty() {
                group.rules(None)
            } else {
                t.rules.clone()
            };
            for rule in rules.into_iter().filter(|r| self.families.has(r)) {
                let id = rule.def.id;
                let episodes = self.totals.get(id).map_or(0, |t| t.1);
                if t.judged || episodes > 0 {
                    out.rules.push(RuleResultRow {
                        rule: id.to_owned(),
                        judged: t.judged,
                        episodes,
                    });
                }
                out.unjudged
                    .extend(t.left.iter().map(|(why, l)| RuleUnjudgedRow {
                        rule: id.to_owned(),
                        why: (*why).to_owned(),
                        edge: l.edge,
                        partial: t.judged,
                        count: l.count,
                    }));
            }
        }
        for (why, tracker) in self.whys.into_values() {
            let list = tracker.finish().list;
            out.whys.extend(list.into_iter().map(|e| (why, e)));
        }
        out
    }

    /// Les images laissées de côté rendent partiels les chiffres des courbes du groupe.
    fn mark_partial(&mut self) {
        let left = |g| {
            self.tallies
                .get(&g)
                .is_some_and(|t: &Tally| !t.left.is_empty())
        };
        let of = |id| match id {
            CurveId::Cpb { .. } => Group::Cpb,
            CurveId::Dpb => Group::Dpb,
            CurveId::Vbv => Group::Vbv,
            CurveId::CpbEstimated => Group::Estimated,
            _ => Group::Tstd,
        };
        let marks: Vec<_> = self.curves.iter().map(|c| left(of(c.id))).collect();
        for (c, partial) in self.curves.iter_mut().zip(marks) {
            c.partial = partial;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::sync_channel;

    use ma_core::PictureType;
    use ma_trace::covers;

    use super::*;

    const EB: CurveId = CurveId::Eb;

    fn mark(decode_idx: u32, t: i64) -> PictureMark {
        PictureMark {
            t,
            decode_idx,
            kind: PictureType::P,
        }
    }

    fn held(r: &Removals) -> (usize, usize) {
        (r.gauges.iter().map(|g| g.dots.len()).sum(), r.rows.len())
    }

    /// L'axe des images n'avance plus (DTS figés, puis reculant) et le fichier continue : ni les points ni les
    /// images en attente ne grandissent avec lui, et rien n'est inventé.
    #[test]
    #[covers("EXP.TIMING.01")]
    fn removals_are_bounded_when_the_axis_stalls() {
        for back in [0, 1] {
            let (tx, rx) = sync_channel(4);
            let reader = std::thread::spawn(move || rx.into_iter().flatten().collect::<Vec<_>>());
            let mut w = Window::new(0, i64::MAX);
            let mut r = Removals::new(&[EB, CurveId::Mb], tx);
            (r.max_dots, r.max_rows) = (1_000, 100);
            w.removals = Some(r);
            let n = 20_000;
            for i in 0..n {
                let t = 1_000_000 - back * i64::from(i);
                w.picture(mark(i, t));
                // MB n'a aucun point : ses niveaux restent inconnus.
                w.push(EB, (2_000_000 + i64::from(i), 7, 0));
                let r = w.removals.as_mut().unwrap();
                r.settle(t - TICKS_PER_SECOND, false);
                let (dots, rows) = held(r);
                assert!(dots <= 1_000 && rows <= 100, "{dots} {rows}");
            }
            w.removals.as_mut().unwrap().settle(i64::MAX, true);
            drop(w);
            let got = reader.join().unwrap();
            assert!((0..n).eq(got.iter().map(|r| r.mark.decode_idx)), "ordre");
            assert!(got.iter().all(|r| r.levels[1].is_none()));
            assert!(got.iter().all(|r| r.levels[0].is_none_or(|v| v == 7)));
        }
    }

    /// Le point qui dit le remplissage avant un retrait a été oublié : inconnu, jamais celui d'après.
    #[test]
    #[covers("EXP.TIMING.01")]
    fn a_forgotten_point_leaves_the_level_unknown() {
        let (tx, rx) = sync_channel(4);
        let mut w = Window::new(0, i64::MAX);
        let mut r = Removals::new(&[EB], tx);
        r.max_dots = 2;
        w.removals = Some(r);
        // Retrait en 100 : 50 avant, 10 après.
        for dot in [(0, 0, 0), (100, 50, 0), (100, 10, 0), (200, 20, 0)] {
            w.push(EB, dot);
        }
        for (i, t) in [(0, 100), (1, 150), (2, 200)] {
            w.picture(mark(i, t));
        }
        w.removals.as_mut().unwrap().settle(i64::MAX, true);
        drop(w);
        let got: Vec<_> = rx.into_iter().flatten().map(|r| r.levels[0]).collect();
        assert_eq!(got, [None, Some(15), Some(20)]);
    }

    /// Après la fenêtre, un point suffit : la suite du fichier n'est pas gardée.
    #[test]
    #[covers("EXP.TIMING.01")]
    fn points_past_the_window_are_not_kept() {
        let (tx, _rx) = sync_channel(4);
        let mut w = Window::new(0, 1_000);
        w.removals = Some(Removals::new(&[EB], tx));
        for t in 0..5_000 {
            w.push(EB, (t, 1, 0));
        }
        assert_eq!(held(w.removals.as_ref().unwrap()).0, 1_002);
    }
}
