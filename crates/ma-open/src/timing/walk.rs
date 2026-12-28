//! Analyse d'une vidéo : deux parcours des images de l'index, en ordre de décodage et par blocs.
//!
//! Le premier trouve les ruptures que l'horloge ne dit pas, le début de chaque tronçon et la cadence
//! moyenne ; le second date, compare et juge. Rien n'est gardé d'une image une fois jugée.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use ma_core::{AxisTime, StampFlags};
use ma_store::{
    CurveBatch, CurveBuilder, CurveId, CurveInfoRow, CurveSegmentRow, CurveStats, RuleResultRow,
    RuleUnjudgedRow, RunId, RunReporter, Store, TimingInfoRow,
};
use ma_timing::{
    ArrivalMap, AuTimes, AudioCurve, BreakCause, CadenceGap, CadenceSource, Certainty,
    EpisodeTracker, MAX_SEGMENTS, MeanRate, NotApplicable, Rational, Reading, Stats, StatsBuilder,
    TICKS, TimingRules, UnjudgedWhy, av_gap, cadence, margin, messages, to_ticks,
};
use ma_ts::TsIndex;

use super::clock::{self, Break, Pcrs, Seg, Segs};
use super::order::{Cut, Order, Placed, Spot};
use super::pictures::{Declared, End, Pic, Pictures, Reader};
use super::{PAGE, Stopped, audio};
use crate::check::Stop;

/// Saut de DTS au-delà duquel deux images ne sont plus sur la même horloge.
const MAX_JUMP: i64 = 10 * 90_000;
/// Pertes notées au plus par l'index : au-delà, il n'en dit plus rien.
const MAX_LOSSES: usize = 65_536;
/// Durée d'une image dont la cadence est inconnue, pour l'axe seulement.
const PICTURE: i64 = TICKS / 25;
/// Pas différents comptés un à un ; les autres sont tenus pour irréguliers.
const MAX_STEPS: usize = 4_096;

/// Ce qu'il faut pour analyser une vidéo.
pub(super) struct Job<'a> {
    pub store: &'a Arc<Store>,
    pub run: RunId,
    pub reporter: &'a RunReporter,
    pub pictures: Pictures<'a>,
    /// Piste audio à comparer.
    pub audio: Option<u32>,
    pub threshold_ms: u32,
    /// Octets du fichier, pour l'avancement.
    pub len: u64,
    pub stopped: Stopped<'a>,
}

/// Pertes d'un TS.
#[derive(Default)]
struct Losses {
    reaches: Vec<(u64, u64)>,
    /// 1er paquet d'après chaque perte qui a pu toucher la vidéo.
    video: Vec<u64>,
    breaks: Vec<Break>,
    /// Place à partir de laquelle l'index n'en a plus noté.
    unknown_from: Option<u64>,
}

impl Losses {
    fn of(index: &TsIndex, pid: u16) -> Losses {
        let all = index.losses();
        let on_video = all.iter().filter(|l| l.pid.is_none_or(|p| p == pid));
        let mut video: Vec<_> = on_video.map(|l| l.packet).collect();
        video.sort_unstable();
        let mut breaks: Vec<Break> = all
            .iter()
            .map(|l| (l.packet, l.offset, BreakCause::Loss))
            .collect();
        breaks.sort_by_key(|b| b.0);
        breaks.dedup_by_key(|b| b.0);
        Losses {
            reaches: clock::reaches(&all),
            video,
            unknown_from: (all.len() >= MAX_LOSSES)
                .then(|| breaks.last().map(|b| b.0))
                .flatten(),
            breaks,
        }
    }
}

/// Place d'une image parmi les ruptures connues.
#[derive(Debug, Clone, Copy)]
struct Step {
    seg: usize,
    /// Première image de son tronçon.
    entered: bool,
    cut: Cut,
    /// L'image entière ne se juge pas.
    unjudged: Option<UnjudgedWhy>,
    /// Première image d'une nouvelle base de temps annoncée.
    announced: bool,
}

/// Suit les ruptures, image par image.
struct Cutter<'a> {
    pictures: Pictures<'a>,
    segs: &'a Segs,
    /// Pertes de la vidéo, à venir.
    lost: &'a [u64],
    access: u32,
    seg: usize,
    prev: Option<Pic>,
    /// Des images du bloc en cours manquent peut-être à l'index.
    dropped: bool,
}

impl<'a> Cutter<'a> {
    fn new(pictures: Pictures<'a>, segs: &'a Segs, lost: &'a [u64], access: u32) -> Cutter<'a> {
        Cutter {
            pictures,
            segs,
            lost,
            access,
            seg: 0,
            prev: None,
            dropped: false,
        }
    }

    /// Des images manquent peut-être à l'index entre celles de début `from` et `to`.
    fn dropped(&self, from: u64, to: u64) -> bool {
        match self.pictures {
            Pictures::Ts { index, pid } => index.video_dropped_between(pid, from, to),
            Pictures::Bmff { .. } => false,
        }
    }

    /// Une seule question pour tout un bloc, le plus souvent.
    fn block(&mut self, pics: &[Pic]) {
        let from = self.prev.or(pics.first().copied()).map(|p| p.offset);
        let to = pics.last().map(|p| p.offset);
        self.dropped = from.zip(to).is_some_and(|(a, b)| self.dropped(a, b));
    }

    fn step(&mut self, p: &Pic) -> Step {
        let before = self.seg;
        self.seg = self.segs.find(before, p.place);
        let crossed = &self.segs.list[before + 1..=self.seg];
        let entered = self.prev.is_none() || self.seg != before;
        let mut lost = false;
        while let Some((_, rest)) = self.lost.split_first().filter(|l| *l.0 <= p.place) {
            // Avant la première image, une perte n'en sépare aucune autre.
            lost |= self.prev.is_some();
            self.lost = rest;
        }
        lost |= p.gap && self.prev.is_some();
        let dropped = self.dropped
            && self
                .prev
                .is_some_and(|prev| self.dropped(prev.offset, p.offset));
        let cut = if p.damaged {
            Cut::Hole(UnjudgedWhy::Damaged)
        } else if lost || crossed.iter().any(|s| s.cause == BreakCause::Loss) {
            Cut::Hole(UnjudgedWhy::Loss)
        } else if dropped {
            Cut::Hole(if crossed.is_empty() {
                UnjudgedWhy::Loss
            } else {
                UnjudgedWhy::ClockBreak
            })
        } else if !crossed.is_empty() {
            Cut::Clean(UnjudgedWhy::ClockBreak)
        } else if p.idx == self.access && p.idx > 0 {
            Cut::Clean(UnjudgedWhy::BeforeAccess)
        } else {
            Cut::None
        };
        let unjudged = if self.segs.capped.is_some_and(|c| p.place >= c) {
            Some(UnjudgedWhy::TooManySegments)
        } else if p.damaged {
            Some(UnjudgedWhy::Damaged)
        } else if lost {
            Some(UnjudgedWhy::Loss)
        } else {
            (p.idx < self.access).then_some(UnjudgedWhy::BeforeAccess)
        };
        let announced = crossed
            .iter()
            .any(|s| s.cause == BreakCause::PcrDiscontinuity);
        self.prev = Some(*p);
        Step {
            seg: self.seg,
            entered,
            cut,
            unjudged,
            announced,
        }
    }
}

/// Résultat du premier parcours.
struct Survey {
    /// Ruptures que ni les PCR ni les pertes ne disent.
    breaks: Vec<Break>,
    /// (place de sa 1re image, son PTS, période, plus petit PTS commun) de chaque tronçon.
    starts: Vec<(u64, i64, u32, i64)>,
    mean: MeanRate,
    steps: Steps,
    /// DTS (90 kHz) de la 1re image datée d'après le premier PCR.
    dts_at_pcr: Option<i64>,
}

/// Pas entre images voisines, en présentation.
#[derive(Default)]
struct Steps {
    counts: HashMap<(u8, i64), u64>,
    others: u64,
}

impl Steps {
    fn add(&mut self, shown: u8, ticks: i64) {
        // Durée affichée inconnue : un pas ne dit rien.
        if shown == 0 {
            return;
        }
        if let Some(n) = self.counts.get_mut(&(shown, ticks)) {
            *n += 1;
        } else if self.counts.len() < MAX_STEPS {
            self.counts.insert((shown, ticks), 1);
        } else {
            self.others += 1;
        }
    }

    /// Plus d'un pas sur dix s'écarte d'une demi-image de ce que `rate` attend.
    fn variable(&self, rate: Rational) -> bool {
        let half = to_ticks(1, field(rate));
        let off = |&(shown, ticks): &(u8, i64)| {
            let want = to_ticks(shown.into(), field(rate));
            ticks.abs_diff(want) >= half.unsigned_abs().max(1)
        };
        let total: u64 = self.counts.values().sum::<u64>() + self.others;
        let wrong: u64 = self.counts.iter().filter(|c| off(c.0)).map(|c| c.1).sum();
        (wrong + self.others).saturating_mul(10) > total
    }
}

/// Durée d'une trame à `rate` images par seconde.
fn field(rate: Rational) -> Rational {
    Rational {
        num: rate.den,
        den: rate.num.saturating_mul(2),
    }
}

/// Blocs d'images.
fn blocks(count: u32) -> impl Iterator<Item = std::ops::Range<u32>> {
    (0..count)
        .step_by(PAGE as usize)
        .map(move |from| from..count.min(from.saturating_add(PAGE)))
}

impl Job<'_> {
    pub(super) fn analyse(&self) -> Result<(), Stop> {
        let access = self.pictures.first_access();
        let losses = match self.pictures {
            Pictures::Ts { index, pid } => Losses::of(index, pid),
            Pictures::Bmff { .. } => Losses::default(),
        };
        let first_pcr = clock::Notes::default();
        let segs = self.segments(&losses, &[], &first_pcr)?;
        let survey = self.survey(&segs, &losses, access, first_pcr.first.get())?;
        let segs = if survey.breaks.is_empty() {
            segs
        } else {
            self.segments(&losses, &survey.breaks, &clock::Notes::default())?
        };
        let segs = based(segs, &survey.starts);
        self.judge(&segs, &losses, access, &survey, first_pcr.first.get())
    }

    fn pcrs<'s>(&'s self, losses: &'s Losses, notes: &'s clock::Notes) -> Option<Pcrs<'s>> {
        match self.pictures {
            Pictures::Ts { index, pid } => {
                Some(Pcrs::new(index, pid, &losses.reaches, self.stopped, notes))
            }
            Pictures::Bmff { .. } => None,
        }
    }

    fn segments(
        &self,
        losses: &Losses,
        found: &[Break],
        notes: &clock::Notes,
    ) -> Result<Segs, Stop> {
        // Une perte nomme la rupture, au même paquet.
        let mut breaks = [&losses.breaks[..], found].concat();
        breaks.sort_by_key(|b| b.0);
        breaks.dedup_by_key(|b| b.0);
        let mut segs = if let Some(pcrs) = self.pcrs(losses, notes) {
            clock::segments(pcrs, &breaks)?
        } else {
            let first = (0, 0, BreakCause::Start);
            let all = std::iter::once(&first).chain(&breaks);
            Segs {
                list: all
                    .take(MAX_SEGMENTS)
                    .map(|b| Seg {
                        first: b.0,
                        offset: b.1,
                        cause: b.2,
                        base: None,
                        at: (0, 0),
                    })
                    .collect(),
                capped: breaks.get(MAX_SEGMENTS - 1).map(|b| b.0),
            }
        };
        let caps = [segs.capped, losses.unknown_from];
        segs.capped = caps.into_iter().flatten().min();
        Ok(segs)
    }

    /// Premier parcours, avec les seuls tronçons de l'horloge et des pertes.
    fn survey(
        &self,
        segs: &Segs,
        losses: &Losses,
        access: u32,
        first_pcr: Option<u64>,
    ) -> Result<Survey, Stop> {
        let mut out = Survey {
            breaks: Vec::new(),
            starts: Vec::new(),
            mean: MeanRate::default(),
            steps: Steps::default(),
            dts_at_pcr: None,
        };
        let mut reader = Reader::new(self.pictures);
        let mut cutter = Cutter::new(self.pictures, segs, &losses.video, access);
        let mut order = Order::new();
        let mut placed = Vec::new();
        let (mut prev, mut last_dts) = (None::<Pic>, None::<i64>);
        let mut last = None::<(i64, u8)>;
        for range in blocks(self.pictures.count()) {
            (self.stopped)()?;
            let pics = reader.read(range)?;
            cutter.block(&pics);
            for p in &pics {
                let mut step = cutter.step(p);
                if step.entered {
                    last_dts = None;
                } else if let Some(cause) = prev.and_then(|prev| break_between(&prev, p, last_dts))
                {
                    last_dts = None;
                    step.entered = true;
                    if step.cut == Cut::None {
                        step.cut = Cut::Clean(UnjudgedWhy::ClockBreak);
                    }
                    if out.breaks.len() < MAX_SEGMENTS {
                        out.breaks.push((p.place, p.offset, cause));
                    }
                }
                if step.entered && out.starts.len() < 2 * MAX_SEGMENTS {
                    out.starts.push((p.place, p.pts, p.period, p.common));
                } else if let Some(start) = out.starts.last_mut() {
                    start.3 = start.3.min(p.common);
                }
                if p.stamps.is_some() && p.dts.is_some() {
                    last_dts = p.dts;
                    if out.dts_at_pcr.is_none() && first_pcr.is_some_and(|f| p.place >= f) {
                        out.dts_at_pcr = p.dts;
                    }
                }
                let item = (p.pts, p.shown, p.time_base);
                let est = p.estimated();
                order.push(p.pres, step.cut, step.unjudged, est, item, &mut placed);
                prev = Some(*p);
            }
            for pic in placed.drain(..) {
                out.count(&pic, &mut last);
            }
        }
        order.finish(&mut placed);
        for pic in placed.drain(..) {
            out.count(&pic, &mut last);
        }
        Ok(out)
    }

    /// Piste audio à comparer, ses trames, et ce qu'elles taisent.
    fn frames<'s>(&'s self, segs: &'s Segs, notes: &'s audio::Notes) -> Option<audio::Frames<'s>> {
        let ts = matches!(self.pictures, Pictures::Ts { .. });
        let track = self.audio?;
        Some(audio::Frames::new(
            self.store,
            (track, ts),
            segs,
            self.stopped,
            notes,
        ))
    }

    /// Second parcours.
    #[allow(
        clippy::too_many_lines,
        reason = "une seule boucle, et ce qu'elle partage"
    )]
    fn judge(
        &self,
        segs: &Segs,
        losses: &Losses,
        access: u32,
        survey: &Survey,
        first_pcr: Option<u64>,
    ) -> Result<(), Stop> {
        let declared = Declared::read(&self.pictures, self.stopped)?;
        let mean = survey.mean.rate();
        let mut reference = cadence(declared.rate, declared.several, mean);
        if let Ok((rate, source)) = reference
            && source != CadenceSource::Declared
            && survey.steps.variable(rate)
        {
            reference = Err(NotApplicable::VariableRate);
        }
        let audio_notes = audio::Notes::default();
        let av = reference.and_then(|(_, source)| {
            let frames = self.frames(segs, &audio_notes);
            AudioCurve::new(frames.into_iter().flatten(), source)
        });
        let av_missing = av.as_ref().err().map(|&why| {
            if why == NotApplicable::NoAudio && audio_notes.seen.get() {
                // L'audio est là, mais aucune de ses trames n'est datée.
                UnjudgedWhy::NoStamp.code()
            } else {
                why.code()
            }
        });
        let source = reference.map_or(CadenceSource::Declared, |r| r.1);
        let mut gaps = Gaps {
            segs,
            cadence: reference.ok().map(|r| CadenceGap::new(r.0)),
            last: None,
            av: av.ok(),
            audio: &audio_notes,
            cadence_stats: Figures::new(StatsBuilder::for_cadence(source)),
            av_stats: Figures::new(StatsBuilder::new()),
        };
        let clock_notes = clock::Notes::default();
        let breaks: Vec<_> = segs.list[1..].iter().map(|s| (s.first, s.cause)).collect();
        let mut dates = Dates {
            map: self
                .pcrs(losses, &clock_notes)
                .map(|pcrs| ArrivalMap::new(pcrs, &breaks)),
            segs,
            first_pcr,
            dts_at_pcr: survey.dts_at_pcr,
        };
        let picture = reference.map_or(PICTURE, |(rate, _)| to_ticks(2, field(rate)).max(1));
        let mut axis = Axis::new(picture);
        let mut out = Output {
            job: self,
            rules: TimingRules::new(self.threshold_ms, reference.ok().map(|r| r.0)),
            tracker: EpisodeTracker::default(),
            margin: CurveBuilder::new(CurveId::Margin),
            cadence: CurveBuilder::new(CurveId::Cadence),
            av: CurveBuilder::new(CurveId::Av),
            margin_stats: Figures::new(StatsBuilder::new()),
            next: 0,
            waiting: BTreeMap::new(),
        };
        let mut reader = Reader::new(self.pictures);
        let mut cutter = Cutter::new(self.pictures, segs, &losses.video, access);
        let mut order = Order::new();
        let mut placed = Vec::new();
        let ended = || {
            let stop = clock_notes.stop.take().or(audio_notes.stop.take());
            stop.map_or(Ok(()), Err)
        };
        for range in blocks(self.pictures.count()) {
            (self.stopped)()?;
            let pics = reader.read(range)?;
            cutter.block(&pics);
            for p in &pics {
                let step = cutter.step(p);
                let at = axis.place(p, &step, segs);
                let (value, reading) = dates.margin(p, step.seg);
                let row = Row {
                    au: self.times(p, &step, at, reading, &declared),
                    margin: value,
                    cadence: None,
                    av: None,
                    pts: p.pts,
                    shown: p.shown,
                    time_base: p.time_base,
                    common: p.common,
                    second: p.second_field(),
                };
                let est = p.estimated();
                order.push(p.pres, step.cut, step.unjudged, est, row, &mut placed);
            }
            for row in placed.drain(..) {
                out.push(gaps.measure(row));
            }
            ended()?;
            out.send()?;
            if let Some(last) = pics.last() {
                self.reporter.progress(last.offset.min(self.len))?;
            }
        }
        order.finish(&mut placed);
        for row in placed.drain(..) {
            out.push(gaps.measure(row));
        }
        ended()?;
        let timing = TimingInfoRow {
            audio: self.audio,
            cadence: reference
                .ok()
                .map(|(rate, source)| (rate.num, rate.den, source.code().to_owned())),
            ppm: match reference {
                Ok((_, CadenceSource::Recognised { ppm })) => Some(ppm),
                _ => None,
            },
        };
        let infos = vec![
            CurveInfoRow {
                curve: CurveId::Margin,
                stats: std::mem::take(&mut out.margin_stats).info(
                    dates
                        .map
                        .is_none()
                        .then_some(NotApplicable::NoArrival.code()),
                ),
            },
            CurveInfoRow {
                curve: CurveId::Cadence,
                stats: gaps
                    .cadence_stats
                    .info(reference.err().map(NotApplicable::code)),
            },
            CurveInfoRow {
                curve: CurveId::Av,
                stats: gaps.av_stats.info(av_missing),
            },
        ];
        out.finish(axis.finish(), infos, timing)
    }

    fn times(
        &self,
        p: &Pic,
        step: &Step,
        axis: AxisTime,
        margin: Reading,
        declared: &Declared,
    ) -> AuTimes {
        let stamps = p.stamps.unwrap_or(StampFlags::NONE);
        let bare = p.stamps.is_some() && !stamps.pts() && !stamps.dts();
        // L'exemption ne vaut que si le flux annonce ces images.
        let avc_24h = bare
            && match self.pictures {
                Pictures::Ts { index, pid } => index
                    .video_descriptors_between(pid, p.offset, p.offset)
                    .and_then(|d| d.avc)
                    .is_some_and(|d| d.picture_24_hour),
                Pictures::Bmff { .. } => false,
            };
        AuTimes {
            decode_idx: p.idx,
            segment: u32::try_from(step.seg).unwrap_or(u32::MAX),
            axis,
            pts: stamps.pts().then_some(p.pts),
            dts: p.dts.filter(|_| stamps.dts()),
            stamps: p.stamps,
            unjudged: step.unjudged,
            margin,
            decode_discontinuity: step.announced,
            low_delay: declared.low_delay(p.idx),
            trick_mode: stamps.trick(),
            avc_24h,
            ..AuTimes::default()
        }
    }
}

/// Rupture que l'horloge ne dit pas, entre deux images de suite.
fn break_between(prev: &Pic, p: &Pic, last_dts: Option<i64>) -> Option<BreakCause> {
    if p.stamps.is_some() {
        // Un DTS qui recule un peu reste un défaut du tronçon.
        let jump = p
            .dts
            .zip(last_dts)
            .is_some_and(|(a, b)| a.abs_diff(b) > MAX_JUMP.unsigned_abs());
        return (p.reset || jump).then_some(BreakCause::PtsDiscontinuity);
    }
    if p.period != prev.period {
        Some(BreakCause::Period)
    } else if p.gap {
        Some(BreakCause::Loss)
    } else {
        (p.time_base != prev.time_base).then_some(BreakCause::Init)
    }
}

/// `segs`, avec la 1re image de chacun.
fn based(mut segs: Segs, starts: &[(u64, i64, u32, i64)]) -> Segs {
    let mut i = 0;
    let mut period = None;
    for &(place, pts, of, common) in starts {
        i = segs.find(i, place);
        let seg = &mut segs.list[i];
        if seg.base.is_none() {
            seg.base = Some(pts);
            // L'audio d'une période peut commencer avant sa vidéo.
            let first = period.replace(of) != Some(of);
            seg.at = (of, if first { i64::MIN } else { common });
        }
    }
    segs
}

impl Survey {
    fn count(&mut self, pic: &Placed<(i64, u8, Rational)>, last: &mut Option<(i64, u8)>) {
        let (pts, shown, time_base) = pic.item;
        if pic.spot != Spot::Next {
            self.mean.restart();
            *last = None;
        }
        if matches!(pic.spot, Spot::Out(_)) {
            return;
        }
        self.mean.push(pts, shown, time_base);
        let t = to_ticks(pts, time_base);
        if let Some((before, fields)) = last.replace((t, shown))
            && !pic.near_estimate
        {
            self.steps.add(fields, t.saturating_sub(before));
        }
    }
}

/// Axe commun : temps de décodage écoulé dans chaque tronçon, bout à bout.
struct Axis {
    picture: i64,
    last: i64,
    /// Instant de l'axe et de décodage de la 1re image datée du tronçon.
    origin: Option<(i64, i64)>,
    rows: Vec<CurveSegmentRow>,
}

impl Axis {
    fn new(picture: i64) -> Axis {
        Axis {
            picture,
            last: 0,
            origin: None,
            rows: Vec::new(),
        }
    }

    fn place(&mut self, p: &Pic, step: &Step, segs: &Segs) -> AxisTime {
        let next = if self.rows.is_empty() {
            0
        } else {
            self.last.saturating_add(self.picture)
        };
        let new = self
            .rows
            .last()
            .is_none_or(|r| r.segment as usize != step.seg);
        if new {
            if let Some(row) = self.rows.last_mut() {
                row.end = AxisTime(next);
            }
            self.origin = None;
            self.rows.push(CurveSegmentRow {
                segment: u32::try_from(step.seg).unwrap_or(u32::MAX),
                start: AxisTime(next),
                end: AxisTime(next),
                cause: segs.list[step.seg].cause.code().to_owned(),
                first_idx: p.idx,
            });
        }
        let floor = if new { next } else { self.last };
        // Sans instant de décodage, une image suit la précédente.
        self.last = p.dts.map_or(next, |dts| {
            let dts = to_ticks(dts, p.time_base);
            let (axis, from) = *self.origin.get_or_insert((next, dts));
            axis.saturating_add(dts.saturating_sub(from)).max(floor)
        });
        AxisTime(self.last)
    }

    fn finish(mut self) -> Vec<CurveSegmentRow> {
        if let Some(row) = self.rows.last_mut() {
            row.end = AxisTime(self.last.saturating_add(self.picture));
        }
        self.rows
    }
}

/// Instants d'arrivée, et marge de chaque image.
struct Dates<'a> {
    map: Option<ArrivalMap<Pcrs<'a>>>,
    segs: &'a Segs,
    first_pcr: Option<u64>,
    dts_at_pcr: Option<i64>,
}

impl Dates<'_> {
    /// Marge à montrer, et ce qu'on peut en juger.
    fn margin(&mut self, p: &Pic, seg: usize) -> (Option<i64>, Reading) {
        let (Some(map), Some(End { packet, first_byte })) = (&mut self.map, p.end) else {
            return (None, Reading::NotApplicable);
        };
        // Les images suivantes commencent ici ou plus loin : la fenêtre de PCR ne recule pas.
        let first = map.arrival(packet, first_byte);
        let last = map.arrival(packet, 187);
        let doubt = map.doubt(packet, 187).or(map.doubt(packet, first_byte));
        let end = self.segs.find(seg, packet);
        if end != seg {
            let holed = self.segs.list[seg + 1..=end]
                .iter()
                .any(|s| s.cause == BreakCause::Loss);
            let why = if holed {
                UnjudgedWhy::Loss
            } else {
                UnjudgedWhy::ClockBreak
            };
            return (None, Reading::Unjudged(why));
        }
        let Some(stamp) = p.dts else {
            return (None, Reading::Unjudged(UnjudgedWhy::NoStamp));
        };
        let (Some((_, last, certain)), Some((_, first, _))) = (last, first) else {
            let why = match doubt {
                Some(UnjudgedWhy::BeforePcr) | None if self.late_clock(packet, stamp) => {
                    UnjudgedWhy::PcrAbsent
                }
                why => why.unwrap_or(UnjudgedWhy::BeforePcr),
            };
            return (None, Reading::Unjudged(why));
        };
        let low = margin(last, stamp);
        if certain == Certainty::Extrapolated {
            let why = doubt.unwrap_or(UnjudgedWhy::Loss);
            return (Some(low), Reading::Unjudged(why));
        }
        proven(low, margin(first, stamp), p.pair)
    }

    /// Le premier PCR manque, ou vient plus d'une seconde de flux après l'image.
    fn late_clock(&self, packet: u64, dts: i64) -> bool {
        let Some(first) = self.first_pcr else {
            return true;
        };
        packet <= first
            && self
                .dts_at_pcr
                .is_none_or(|at| at.saturating_sub(dts) > 90_000)
    }
}

/// Marge d'une image dont le dernier octet n'est connu qu'au paquet près : `low` s'il finit le paquet,
/// `high` s'il est au premier octet possible. `pair` : deux access units, dont la 2e a son propre instant
/// de décodage. Seul un retard certain est une valeur négative.
fn proven(low: i64, high: i64, pair: bool) -> (Option<i64>, Reading) {
    if low >= 0 {
        (Some(low), Reading::Value(low))
    } else if high >= 0 {
        (Some(low), Reading::Unjudged(UnjudgedWhy::UnknownByte))
    } else if pair {
        (Some(high), Reading::Unjudged(UnjudgedWhy::SecondField))
    } else {
        (Some(high), Reading::Value(high))
    }
}

/// Image en cours de jugement.
struct Row {
    au: AuTimes,
    margin: Option<i64>,
    cadence: Option<i64>,
    av: Option<i64>,
    pts: i64,
    shown: u8,
    time_base: Rational,
    common: i64,
    second: bool,
}

/// Écarts qui se comptent en ordre de présentation.
struct Gaps<'a, I> {
    segs: &'a Segs,
    cadence: Option<CadenceGap>,
    /// Écart de l'image d'avant dans sa suite, et pourquoi il ne se juge pas.
    last: Option<(i64, Option<UnjudgedWhy>)>,
    av: Option<AudioCurve<I>>,
    audio: &'a audio::Notes,
    cadence_stats: Figures,
    av_stats: Figures,
}

impl<I: Iterator<Item = ma_timing::AudioPoint>> Gaps<'_, I> {
    fn measure(&mut self, placed: Placed<Row>) -> Row {
        let mut row = placed.item;
        let Some(cadence) = &mut self.cadence else {
            return row;
        };
        let t = AxisTime(to_ticks(row.pts, row.time_base));
        let segment = row.au.segment;
        if let Spot::Out(why) = placed.spot {
            self.last = None;
            row.au.cadence_gap = Reading::Unjudged(why);
            row.au.cadence_step = Reading::Unjudged(why);
            self.cadence_stats.leave(why);
            if self.av.is_some() {
                row.au.av_gap = Reading::Unjudged(why);
                self.av_stats.leave(why);
            }
            return row;
        }
        if placed.spot == Spot::Start {
            cadence.restart();
            self.last = None;
        }
        let known = cadence.deduced();
        let gap = cadence.push(row.pts, row.shown, row.time_base);
        let why = if placed.near_estimate {
            Some(UnjudgedWhy::NoStamp)
        } else if row.second {
            Some(UnjudgedWhy::SecondField)
        } else {
            (cadence.deduced() > known).then_some(UnjudgedWhy::UnknownDuration)
        };
        let reading = |v| why.map_or(Reading::Value(v), Reading::Unjudged);
        row.au.cadence_gap = reading(gap);
        row.au.cadence_step = match self.last.replace((gap, why)) {
            None => Reading::NotApplicable,
            Some((_, Some(before))) => Reading::Unjudged(why.unwrap_or(before)),
            Some((before, None)) => reading(gap.saturating_sub(before)),
        };
        // Un écart qui tient à un PTS estimé, ou à l'autre champ, n'est pas celui de l'image.
        let shown = !matches!(why, Some(UnjudgedWhy::NoStamp | UnjudgedWhy::SecondField));
        let why = why.or(row.au.unjudged);
        row.cadence = shown.then_some(gap);
        self.cadence_stats.add(segment, t, row.cadence, why);
        if let Some(audio) = &mut self.av {
            let at = audio.at(segment, row.common.saturating_mul(300));
            if let Some(audio) = at {
                let gap = av_gap(gap, audio);
                row.au.av_gap = reading(gap);
                row.av = shown.then_some(gap);
                self.av_stats.add(segment, t, row.av, why);
            } else {
                row.au.av_gap = self.audio.absent(self.segs, segment as usize);
                if let Reading::Unjudged(why) = row.au.av_gap {
                    self.av_stats.leave(why);
                }
            }
        }
        row
    }
}

/// Chiffres clés d'une courbe : ceux des points jugés, ou à défaut des points montrés.
#[derive(Default)]
struct Figures {
    judged: StatsBuilder,
    shown: StatsBuilder,
    /// Points laissés de côté, par cause.
    left: BTreeMap<&'static str, u64>,
}

impl Figures {
    fn new(judged: StatsBuilder) -> Figures {
        Figures {
            judged,
            ..Figures::default()
        }
    }

    fn leave(&mut self, why: UnjudgedWhy) {
        *self.left.entry(why.code()).or_default() += 1;
    }

    fn add(&mut self, segment: u32, t: AxisTime, value: Option<i64>, why: Option<UnjudgedWhy>) {
        if let Some(why) = why {
            self.leave(why);
        }
        let Some(value) = value else { return };
        if why.is_none() {
            self.judged.push(segment, t, value);
        } else {
            self.shown.push(segment, t, value);
        }
    }

    /// `absent` : raison d'une courbe sans objet. Sans aucun point, c'est la cause la plus fréquente.
    fn info(self, absent: Option<&'static str>) -> Result<CurveStats, String> {
        if let Some(absent) = absent {
            return Err(absent.to_owned());
        }
        let partial = !self.left.is_empty();
        let found = self.judged.finish().or_else(|| {
            let shown = self.shown.finish()?;
            Some(Stats {
                slope_ms_per_hour: None,
                ..shown
            })
        });
        let most = || {
            let most = self.left.iter().max_by_key(|l| l.1);
            most.map_or(NotApplicable::TooFewPictures.code(), |l| *l.0)
        };
        let s = found.ok_or_else(|| most().to_owned())?;
        Ok(CurveStats {
            min: s.min,
            max: s.max,
            slope_ms_per_hour: s.slope_ms_per_hour,
            max_step: s.max_step,
            partial,
        })
    }
}

/// Juge et range les images, revenues en ordre de décodage.
struct Output<'a> {
    job: &'a Job<'a>,
    rules: TimingRules,
    tracker: EpisodeTracker,
    margin: CurveBuilder,
    cadence: CurveBuilder,
    av: CurveBuilder,
    margin_stats: Figures,
    next: u32,
    waiting: BTreeMap<u32, Row>,
}

impl Output<'_> {
    fn push(&mut self, row: Row) {
        self.waiting.insert(row.au.decode_idx, row);
        while let Some(row) = self.waiting.remove(&self.next) {
            self.next += 1;
            self.judge(&row);
        }
    }

    fn judge(&mut self, row: &Row) {
        let au = &row.au;
        self.rules.push(au, &mut self.tracker);
        let why = match au.margin {
            Reading::Unjudged(why) => Some(au.unjudged.unwrap_or(why)),
            _ => au.unjudged,
        };
        if au.margin != Reading::NotApplicable {
            self.margin_stats.add(au.segment, au.axis, row.margin, why);
        }
        let curves = [
            (&mut self.margin, row.margin),
            (&mut self.cadence, row.cadence),
            (&mut self.av, row.av),
        ];
        for (curve, value) in curves {
            if let Some(value) = value {
                curve.push(au.axis, value, au.decode_idx);
            }
        }
    }

    /// Envoie les blocs de courbe finis.
    fn send(&mut self) -> Result<(), Stop> {
        let mut blocks = self.margin.take();
        blocks.extend(self.cadence.take());
        blocks.extend(self.av.take());
        if !blocks.is_empty() {
            let batch = CurveBatch {
                track: self.job.pictures.track(),
                blocks,
                ..CurveBatch::default()
            };
            self.job.store.put_curves(self.job.run, batch)?;
        }
        Ok(())
    }

    fn finish(
        mut self,
        segments: Vec<CurveSegmentRow>,
        infos: Vec<CurveInfoRow>,
        timing: TimingInfoRow,
    ) -> Result<(), Stop> {
        for row in std::mem::take(&mut self.waiting).values() {
            self.judge(row);
        }
        let job = self.job;
        let track = job.pictures.track();
        let mut blocks = self.margin.finish();
        blocks.extend(self.cadence.finish());
        blocks.extend(self.av.finish());
        let episodes = self.tracker.finish();
        let total = |id: &str| {
            let totals = episodes.totals.iter();
            totals
                .filter(|t| t.0.def.id == id)
                .map(|t| t.1)
                .sum::<u64>()
        };
        let judged: Vec<_> = self.rules.judged().map(|r| r.def.id).collect();
        let rules = messages::RULES.iter().map(|r| RuleResultRow {
            rule: r.def.id.to_owned(),
            judged: judged.contains(&r.def.id),
            episodes: total(r.def.id),
        });
        let unjudged = self.rules.unjudged().iter().map(|u| RuleUnjudgedRow {
            rule: u.rule.def.id.to_owned(),
            why: u.why.code().to_owned(),
            edge: u.why.is_edge(),
            partial: u.partial,
            count: u.count,
        });
        let batch = CurveBatch {
            track,
            blocks,
            segments,
            infos,
            timing: Some(timing),
            rules: rules.filter(|r| r.judged || r.episodes > 0).collect(),
            unjudged: unjudged.collect(),
        };
        job.store.put_curves(job.run, batch)?;
        let mut sink = job.store.message_sink_in(job.run);
        for (seq, episode) in (0..).zip(&episodes.list) {
            (job.stopped)()?;
            let first = episode.first_idx;
            // Un MP4 peut changer de codec en route.
            let Some(codec) = job.pictures.codec(first) else {
                continue;
            };
            let mut m = messages::message(episode, job.threshold_ms, codec);
            if let Some(offset) = job.pictures.offset(first)? {
                m = m.at(offset);
            }
            m = match job.pictures {
                Pictures::Ts { pid, .. } => m.pid(pid),
                Pictures::Bmff { track, .. } => m.on_track(track),
            };
            sink.push_episode(m, track, seq, *episode);
        }
        sink.flush()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_certain_delay_is_negative() {
        let unjudged = Reading::Unjudged;
        assert_eq!(proven(5, 9, true), (Some(5), Reading::Value(5)));
        for pair in [false, true] {
            let want = (Some(-5), unjudged(UnjudgedWhy::UnknownByte));
            assert_eq!(proven(-5, 0, pair), want);
        }
        assert_eq!(proven(-9, -5, false), (Some(-5), Reading::Value(-5)));
        let want = (Some(-5), unjudged(UnjudgedWhy::SecondField));
        assert_eq!(proven(-9, -5, true), want);
    }

    /// Une cadence variable ne se prend pas pour un défaut par image ; quelques images absentes, si.
    #[test]
    fn irregular_steps_mean_a_variable_rate() {
        let rate = Rational { num: 25, den: 1 };
        let mut steps = Steps::default();
        for i in 0..100 {
            steps.add(2, 1_080_000 * if i % 20 == 0 { 2 } else { 1 });
        }
        assert!(!steps.variable(rate));
        for _ in 0..10 {
            steps.add(2, 1_700_000);
        }
        assert!(steps.variable(rate));
    }
}
