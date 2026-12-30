//! Analyse d'une vidéo : deux parcours des images de l'index, en ordre de décodage et par blocs.
//!
//! Le premier trouve les ruptures que l'horloge ne dit pas, le début de chaque tronçon et la cadence
//! moyenne ; le second date, compare et juge. Rien n'est gardé d'une image une fois jugée.

use std::collections::BTreeMap;
use std::sync::Arc;

use ma_core::{AxisTime, PictureType, STAMP_TOLERANCE, StampFlags, StampSource};
use ma_store::{
    CurveBatch, CurveBuilder, CurveId, CurveInfoRow, CurveSegmentRow, CurveStats, RuleResultRow,
    RuleUnjudgedRow, RunId, RunReporter, Store, TimingInfoRow,
};
use ma_timing::{
    ArrivalMap, AuTimes, AudioCurve, BreakCause, CadenceGap, CadenceSource, Certainty,
    EpisodeTracker, MAX_SEGMENTS, NotApplicable, PcrPoint, Rational, Reading, Stats, StatsBuilder,
    TICKS, TimingRules, UnjudgedWhy, av_gap, margin, messages, to_ticks,
};
use ma_ts::{MAX_PCR_PIDS, TsIndex};

use super::clock::{self, Break, Pcrs, Seg, Segs};
use super::order::{Cut, Doubt, Order, Placed, Spot};
use super::pictures::{Declared, End, Pic, Pictures, Reader};
use super::rate::{Found, Meter, References, field};
use super::{NO_PTS, PAGE, Stopped, TimingOptions, audio};
use crate::check::Stop;

/// Saut de DTS au-delà duquel deux images ne sont plus sur la même horloge.
const MAX_JUMP: i64 = 10 * 90_000;
/// Attente du premier point d'accès qui reste un bord normal de capture : un GOP long.
const MAX_ACCESS_WAIT: i64 = ma_core::MAX_START_WAIT;
/// Pertes notées au plus par l'index : au-delà, il n'en dit plus rien.
const MAX_LOSSES: usize = 65_536;
/// Durée d'une image dont la cadence est inconnue, pour l'axe seulement.
const PICTURE: i64 = TICKS / 25;

/// Une image de l'analyse, en ticks de 27 MHz ; `None` : sans objet, ou pas connu. Les trois horodatages sont dans
/// le repère de [`super::PictureTimes`], les écarts sont ceux des courbes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PictureRow {
    pub decode_idx: u32,
    pub kind: PictureType,
    /// Instant de décodage sur l'axe commun.
    pub t: i64,
    /// Arrivée de son dernier octet, et sa marge : `None` si elles ne sont qu'estimées, ou si un saut d'horloge
    /// ou une perte les sépare du DTS.
    pub arrival: Option<i64>,
    /// Son PTS, si elle ne porte pas de DTS.
    pub dts: Option<i64>,
    pub pts: Option<i64>,
    pub margin: Option<i64>,
    pub cadence: Option<i64>,
    pub av: Option<i64>,
}

/// Reçoit des images, en ordre de décodage ; faux : elle n'en veut plus.
pub(crate) type Rows<'a> = &'a dyn Fn(Vec<PictureRow>) -> bool;

/// À qui vont les résultats.
#[derive(Clone, Copy)]
pub(crate) enum To<'a> {
    Run(RunId, &'a RunReporter),
    /// Rien n'est jugé, ni rangé.
    Rows(Rows<'a>),
}

/// Ce qu'il faut pour analyser une vidéo.
pub(crate) struct Job<'a> {
    pub store: &'a Arc<Store>,
    pub to: To<'a>,
    pub pictures: Pictures<'a>,
    /// Piste audio à comparer.
    pub audio: Option<u32>,
    pub options: TimingOptions,
    /// Octets du fichier, pour l'avancement.
    pub len: u64,
    pub stopped: Stopped<'a>,
}

/// Pertes d'un TS.
#[derive(Default)]
pub(crate) struct Losses {
    pub reaches: Vec<(u64, u64)>,
    /// 1er paquet d'après chaque perte qui a pu toucher la vidéo.
    pub video: Vec<u64>,
    pub breaks: Vec<Break>,
    /// Place à partir de laquelle l'index n'en a plus noté.
    unknown_from: Option<u64>,
}

impl Losses {
    pub(crate) fn of(index: &TsIndex, pid: u16) -> Losses {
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
pub(crate) struct Step {
    pub seg: usize,
    /// Première image de son tronçon.
    pub entered: bool,
    pub cut: Cut,
    /// L'image entière ne se juge pas.
    pub unjudged: Option<UnjudgedWhy>,
    /// Première image d'une nouvelle base de temps annoncée.
    announced: bool,
}

/// Premier point d'accès, et ce que valent les images d'avant.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Access {
    /// Sans aucun point d'accès : la première image dont le début est reçu.
    pub idx: u32,
    pub none: bool,
    pub before: UnjudgedWhy,
}

/// Suit les ruptures, image par image.
pub(crate) struct Cutter<'a> {
    pictures: Pictures<'a>,
    segs: &'a Segs,
    /// Pertes de la vidéo, à venir.
    lost: &'a [u64],
    access: Access,
    seg: usize,
    prev: Option<Pic>,
    /// Des images du bloc en cours manquent peut-être à l'index.
    dropped: bool,
}

impl<'a> Cutter<'a> {
    fn new(pictures: Pictures<'a>, segs: &'a Segs, lost: &'a [u64], access: Access) -> Cutter<'a> {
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

    /// Reprend après l'image `prev`, du tronçon `segment`.
    pub(crate) fn resume(&mut self, prev: Pic, segment: u32) {
        self.seg = segment as usize;
        let passed = self.lost.partition_point(|&l| l <= prev.place);
        self.lost = &self.lost[passed..];
        self.prev = Some(prev);
    }

    /// Des images manquent peut-être à l'index entre celles de début `from` et `to`.
    fn dropped(&self, from: u64, to: u64) -> bool {
        match self.pictures {
            Pictures::Ts { index, pid } => index.video_dropped_between(pid, from, to),
            Pictures::Bmff { .. } => false,
        }
    }

    /// Une seule question pour tout un bloc, le plus souvent.
    pub(crate) fn block(&mut self, pics: &[Pic]) {
        let from = self.prev.or(pics.first().copied()).map(|p| p.offset);
        let to = pics.last().map(|p| p.offset);
        self.dropped = from.zip(to).is_some_and(|(a, b)| self.dropped(a, b));
    }

    pub(crate) fn step(&mut self, p: &Pic) -> Step {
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
        let cut = if let Some(why) = p.start_lost {
            if why == UnjudgedWhy::CaptureStart && !self.access.none {
                // Rien ne manque entre elle et la suivante. Sans point d'accès, sa vraie place peut être
                // parmi celles qui se jugent : elle est en tête faute de PTS, et y laisse un trou.
                Cut::Clean(why)
            } else {
                Cut::Hole(why)
            }
        } else if p.damaged {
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
        } else if p.idx == self.access.idx && p.idx > 0 {
            Cut::Clean(self.access.before)
        } else {
            Cut::None
        };
        let capped = self.segs.capped.is_some_and(|c| p.place >= c)
            || self.segs.untracked.is_some_and(|o| p.offset >= o);
        let unjudged = if capped {
            Some(UnjudgedWhy::TooManySegments)
        } else if p.start_lost.is_some() {
            p.start_lost
        } else if p.damaged {
            Some(UnjudgedWhy::Damaged)
        } else if lost {
            Some(UnjudgedWhy::Loss)
        } else {
            (p.idx < self.access.idx).then_some(self.access.before)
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
pub(crate) struct Survey {
    /// Ruptures que ni les PCR ni les pertes ne disent.
    breaks: Vec<Break>,
    /// (place de sa 1re image, son PTS, période, plus petit PTS commun) de chaque tronçon.
    starts: Vec<(u64, i64, u32, i64)>,
    /// Cadence des tronçons finis, dans l'ordre de `starts`, et mesure de celui en cours.
    rates: Vec<Found>,
    meter: Meter,
    /// Seuil des écarts, en ticks.
    threshold: i64,
    /// DTS (90 kHz) de la 1re image datée d'après le premier PCR.
    dts_at_pcr: Option<i64>,
    /// Temps de décodage écoulé, bout à bout, de la 1re image au premier point d'accès.
    access_at: i64,
    /// Images HEVC affichées d'un bloc, et trame par trame : leurs durées élémentaires diffèrent.
    shown_as: [bool; 2],
}

/// Image du premier parcours.
#[derive(Debug, Clone, Copy)]
struct Timed {
    /// Rang de son tronçon dans [`Survey::starts`].
    start: usize,
    pts: i64,
    shown: u8,
    time_base: Rational,
    second: bool,
}

/// Blocs d'images.
pub(crate) fn blocks(count: u32) -> impl Iterator<Item = std::ops::Range<u32>> {
    (0..count)
        .step_by(PAGE as usize)
        .map(move |from| from..count.min(from.saturating_add(PAGE)))
}

/// Ce qui situe les images d'une vidéo : pertes, tronçons, premier point d'accès, cadences. Le timing et les
/// buffers en partent tous les deux : une image est au même endroit de l'axe.
pub(crate) struct Ground {
    pub losses: Losses,
    pub segs: Segs,
    pub access: Access,
    pub declared: Declared,
    pub references: References,
    survey: Survey,
    /// Paquet du premier PCR.
    first_pcr: Option<u64>,
    /// Ruptures données à [`ArrivalMap`].
    breaks: Vec<(u64, BreakCause)>,
}

impl Ground {
    /// `threshold_ms` : seuil des écarts, 0 pour aucun.
    pub(crate) fn lay(
        pictures: Pictures<'_>,
        threshold_ms: u32,
        stopped: Stopped<'_>,
    ) -> Result<Ground, Stop> {
        let on = Surveyor {
            pictures,
            threshold_ms,
            stopped,
        };
        let first = pictures.first_access(stopped)?;
        let mut access = Access {
            idx: first.unwrap_or_else(|| pictures.first_received()),
            none: first.is_none() && pictures.count() > 0,
            before: UnjudgedWhy::BeforeAccess,
        };
        let losses = match pictures {
            Pictures::Ts { index, pid } => Losses::of(index, pid),
            Pictures::Bmff { .. } => Losses::default(),
        };
        let notes = clock::Notes::default();
        let segs = on.segments(&losses, &[], &notes)?;
        let first_pcr = notes.first.get();
        let survey = on.survey(&segs, &losses, access, first_pcr)?;
        let segs = if survey.breaks.is_empty() {
            segs
        } else {
            on.segments(&losses, &survey.breaks, &clock::Notes::default())?
        };
        let segs = based(segs, &survey.starts);
        if survey.access_at > MAX_ACCESS_WAIT {
            access.before = UnjudgedWhy::AccessLate;
        }
        let mut declared = Declared::read(&pictures, stopped)?;
        if declared.by_pic_struct && survey.shown_as == [true; 2] {
            // Un même jeu peut servir aux deux : aucune cadence ne vaut pour toutes les images.
            declared.rate = None;
        }
        let firsts = survey.starts.iter().map(|s| s.0);
        let found = firsts.zip(survey.rates.iter().copied());
        let references = References::new(&segs, found, &declared);
        Ok(Ground {
            breaks: segs
                .list
                .iter()
                .skip(1)
                .map(|s| (s.first, s.cause))
                .collect(),
            losses,
            segs,
            access,
            declared,
            references,
            survey,
            first_pcr,
        })
    }

    /// Instants d'arrivée, d'après les PCR à partir de l'octet `from` ; `None` hors d'un TS.
    pub(crate) fn arrivals<'a>(
        &'a self,
        pictures: Pictures<'a>,
        from: u64,
        stopped: Stopped<'a>,
        notes: &'a clock::Notes,
    ) -> Option<ArrivalMap<Pcrs<'a>>> {
        let pcrs = pcrs(pictures, &self.losses, stopped, notes)?;
        Some(ArrivalMap::new(pcrs.from(from), &self.breaks))
    }

    /// Instants d'arrivée et marges, comme [`Ground::arrivals`].
    pub(crate) fn dates<'a>(
        &'a self,
        pictures: Pictures<'a>,
        from: u64,
        stopped: Stopped<'a>,
        notes: &'a clock::Notes,
    ) -> Dates<'a> {
        Dates {
            map: self.arrivals(pictures, from, stopped, notes),
            segs: &self.segs,
            first_pcr: self.first_pcr,
            dts_at_pcr: self.survey.dts_at_pcr,
        }
    }

    pub(crate) fn cutter<'a>(&'a self, pictures: Pictures<'a>) -> Cutter<'a> {
        Cutter::new(pictures, &self.segs, &self.losses.video, self.access)
    }

    /// Axe repris à l'état `s`.
    pub(crate) fn axis_from(&self, s: AxisState) -> Axis<'_> {
        let mut axis = self.axis();
        axis.clock = Clock {
            last: s.last,
            origin: s.origin,
        };
        axis.rows.push(CurveSegmentRow {
            segment: s.segment,
            start: AxisTime(0),
            end: AxisTime(0),
            cause: String::new(),
            first_idx: 0,
            cadence: None,
        });
        axis
    }

    pub(crate) fn axis(&self) -> Axis<'_> {
        let picture = picture_ticks(self.references.main.map(|m| m.0));
        Axis::new(picture, &self.references)
    }
}

/// Place d'une image sans instant de décodage sur l'axe, à la cadence de référence `rate` de la vidéo.
pub(super) fn picture_ticks(rate: Option<Rational>) -> i64 {
    rate.map_or(PICTURE, |rate| to_ticks(2, field(rate)).max(1))
}

fn pcrs<'a>(
    pictures: Pictures<'a>,
    losses: &'a Losses,
    stopped: Stopped<'a>,
    notes: &'a clock::Notes,
) -> Option<Pcrs<'a>> {
    match pictures {
        Pictures::Ts { index, pid } => Some(Pcrs::new(index, pid, &losses.reaches, stopped, notes)),
        Pictures::Bmff { .. } => None,
    }
}

/// Premier parcours.
struct Surveyor<'a> {
    pictures: Pictures<'a>,
    threshold_ms: u32,
    stopped: Stopped<'a>,
}

impl Surveyor<'_> {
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
        let mut segs = if let Some(pcrs) = pcrs(self.pictures, losses, self.stopped, notes) {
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
                untracked: None,
            }
        };
        if let Pictures::Ts { index, pid } = self.pictures {
            let pids = index.pcr_pids(pid);
            segs.untracked = pids.get(MAX_PCR_PIDS - 1).map(|p| p.0);
        }
        let caps = [segs.capped, losses.unknown_from];
        segs.capped = caps.into_iter().flatten().min();
        Ok(segs)
    }

    /// Premier parcours, avec les seuls tronçons de l'horloge et des pertes.
    fn survey(
        &self,
        segs: &Segs,
        losses: &Losses,
        access: Access,
        first_pcr: Option<u64>,
    ) -> Result<Survey, Stop> {
        let mut out = Survey {
            breaks: Vec::new(),
            starts: Vec::new(),
            rates: Vec::new(),
            meter: Meter::default(),
            threshold: i64::from(self.threshold_ms) * (TICKS / 1_000),
            dts_at_pcr: None,
            access_at: 0,
            shown_as: [false; 2],
        };
        let mut clock = Clock::default();
        let mut reader = Reader::new(self.pictures);
        let mut cutter = Cutter::new(self.pictures, segs, &losses.video, access);
        let mut order = Order::new();
        let mut placed = Vec::new();
        let (mut prev, mut last_dts) = (None::<Pic>, None::<i64>);
        // Les PTS du début du tronçon sont encore ceux d'une image au début perdu.
        let mut unset = false;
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
                if p.idx <= access.idx {
                    out.access_at = clock.place(p, step.entered, PICTURE);
                }
                if step.entered && out.starts.len() < 2 * MAX_SEGMENTS {
                    out.starts.push((p.place, p.pts, p.period, p.common));
                    unset = p.start_lost.is_some();
                } else if let Some(start) = out.starts.last_mut().filter(|_| p.start_lost.is_none())
                {
                    if std::mem::take(&mut unset) {
                        (start.1, start.3) = (p.pts, p.common);
                    }
                    start.3 = start.3.min(p.common);
                }
                if p.stamps.is_some()
                    && let Some(dts) = p.sure_dts()
                {
                    last_dts = Some(dts);
                    if out.dts_at_pcr.is_none() && first_pcr.is_some_and(|f| p.place >= f) {
                        out.dts_at_pcr = Some(dts);
                    }
                }
                out.shown_as[usize::from(p.as_fields)] |= p.shown > 0;
                let doubt = p.doubt();
                let item = Timed {
                    start: out.starts.len().saturating_sub(1),
                    pts: p.pts,
                    shown: p.shown,
                    time_base: p.time_base,
                    second: doubt == Doubt::SecondField,
                };
                order.push(p.pres, step.cut, step.unjudged, doubt, item, &mut placed);
                prev = Some(*p);
            }
            for pic in placed.drain(..) {
                out.count(&pic);
            }
        }
        order.finish(&mut placed);
        for pic in placed.drain(..) {
            out.count(&pic);
        }
        out.close();
        Ok(out)
    }
}

impl Job<'_> {
    pub(crate) fn analyse(&self) -> Result<(), Stop> {
        let ground = Ground::lay(self.pictures, self.options.threshold_ms, self.stopped)?;
        self.judge(&ground)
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
    fn judge(&self, ground: &Ground) -> Result<(), Stop> {
        let Ground {
            segs,
            access,
            declared,
            references,
            ..
        } = ground;
        let audio_notes = audio::Notes::default();
        let av = references.absent.map_or_else(
            || {
                let frames = self.frames(segs, &audio_notes);
                AudioCurve::new(frames.into_iter().flatten(), references.source())
            },
            Err,
        );
        let av_missing = av.as_ref().err().map(|&why| {
            if why == NotApplicable::NoAudio && audio_notes.seen.get() {
                // L'audio est là, mais aucune de ses trames n'est datée.
                UnjudgedWhy::NoStamp.code()
            } else {
                why.code()
            }
        });
        let mut gaps = Gaps {
            segs,
            references,
            cadence: None,
            last: None,
            level: 0,
            shifted: false,
            av: av.ok(),
            audio: &audio_notes,
            cadence_stats: Figures::default(),
            av_stats: Figures::default(),
        };
        let clock_notes = clock::Notes::default();
        let mut dates = ground.dates(self.pictures, 0, self.stopped, &clock_notes);
        let main = references.main;
        let mut axis = ground.axis();
        let mut out = Output {
            job: self,
            rules: TimingRules::new(self.options.threshold_ms, main.map(|r| r.0))
                .only(self.options.families),
            tracker: EpisodeTracker::default(),
            margin: CurveBuilder::new(CurveId::Margin),
            cadence: CurveBuilder::new(CurveId::Cadence),
            av: CurveBuilder::new(CurveId::Av),
            margin_stats: Figures::default(),
            next: 0,
            waiting: BTreeMap::new(),
            rows: Vec::new(),
        };
        let mut reader = Reader::new(self.pictures);
        let mut cutter = ground.cutter(self.pictures);
        let mut order = Order::new();
        let mut placed = Vec::new();
        let mut first_access = None;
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
                if p.idx == access.idx && access.before == UnjudgedWhy::AccessLate {
                    first_access = Some(at);
                }
                let (value, reading) = dates.margin(p, step.seg);
                let picture = match self.to {
                    To::Run(..) => None,
                    To::Rows(_) => Some(dates.picture(p, at, (step.seg, value))),
                };
                let doubt = p.doubt();
                let row = Row {
                    picture,
                    au: self.times(p, &step, at, reading, declared),
                    margin: value,
                    cadence: None,
                    av: None,
                    pts: p.pts,
                    shown: p.shown,
                    time_base: p.time_base,
                    common: p.common,
                    second: doubt == Doubt::SecondField,
                    rate: None,
                };
                order.push(p.pres, step.cut, step.unjudged, doubt, row, &mut placed);
            }
            for row in placed.drain(..) {
                out.push(gaps.measure(row));
            }
            ended()?;
            if !out.send()? {
                return Ok(());
            }
            if let (To::Run(_, reporter), Some(last)) = (self.to, pics.last()) {
                reporter.progress(last.offset.min(self.len))?;
            }
        }
        order.finish(&mut placed);
        for row in placed.drain(..) {
            out.push(gaps.measure(row));
        }
        ended()?;
        let timing = TimingInfoRow {
            audio: self.audio,
            cadence: main.map(coded),
            ppm: match main {
                Some((_, CadenceSource::Recognised { ppm })) => Some(ppm),
                _ => None,
            },
            first_access,
            no_access: access.none,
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
                limit: None,
                faults: 0,
            },
            CurveInfoRow {
                curve: CurveId::Cadence,
                stats: gaps
                    .cadence_stats
                    .info(references.absent.map(NotApplicable::code)),
                limit: None,
                faults: 0,
            },
            CurveInfoRow {
                curve: CurveId::Av,
                stats: gaps.av_stats.info(av_missing),
                limit: None,
                faults: 0,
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
            .sure_dts()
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
    /// Tronçon en cours fini.
    fn close(&mut self) {
        let done = std::mem::take(&mut self.meter).finish(self.threshold);
        self.rates.push(done);
    }

    fn count(&mut self, pic: &Placed<Timed>) {
        let Timed {
            start,
            pts,
            shown,
            time_base,
            second,
        } = pic.item;
        // Près d'une rupture, les images des deux côtés s'entremêlent ; aucune n'est alors dans une suite.
        if start < self.rates.len() {
            return;
        }
        while start > self.rates.len() {
            self.close();
        }
        match pic.spot {
            Spot::Out(_) => return self.meter.leave(),
            Spot::Start => self.meter.restart(),
            Spot::Next => {}
        }
        if pic.near_estimate || second {
            self.meter.pass(shown);
        } else {
            self.meter.push(pts, shown, time_base);
        }
    }
}

/// Cadence, comme elle est rangée.
fn coded((rate, source): (Rational, CadenceSource)) -> (u64, u64, String) {
    (rate.num, rate.den, source.code().to_owned())
}

/// Temps de décodage écoulé dans chaque tronçon, bout à bout.
#[derive(Default)]
struct Clock {
    /// Instant de la dernière image ; `None` avant la première.
    last: Option<i64>,
    /// Instant de l'axe et de décodage de la 1re image datée du tronçon.
    origin: Option<(i64, i64)>,
}

impl Clock {
    /// Instant qui suit la dernière image.
    fn next(&self, picture: i64) -> i64 {
        self.last.map_or(0, |last| last.saturating_add(picture))
    }

    /// Instant de `p` ; `new` : elle ouvre un tronçon.
    fn place(&mut self, p: &Pic, new: bool, picture: i64) -> i64 {
        let next = self.next(picture);
        if new {
            self.origin = None;
        }
        let floor = self.last.filter(|_| !new).unwrap_or(next);
        // Sans instant de décodage, une image suit la précédente.
        let at = p.sure_dts().map_or(next, |dts| {
            let dts = to_ticks(dts, p.time_base);
            let (axis, from) = *self.origin.get_or_insert((next, dts));
            axis.saturating_add(dts.saturating_sub(from)).max(floor)
        });
        self.last = Some(at);
        at
    }
}

/// Ce qui place les images suivantes sur l'axe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct AxisState {
    pub segment: u32,
    pub last: Option<i64>,
    pub origin: Option<(i64, i64)>,
}
ma_buffer::wire::wire!(AxisState {
    segment,
    last,
    origin
});

/// Axe commun : [`Clock`], et ses tronçons.
pub(crate) struct Axis<'a> {
    references: &'a References,
    picture: i64,
    clock: Clock,
    rows: Vec<CurveSegmentRow>,
}

impl<'a> Axis<'a> {
    fn new(picture: i64, references: &'a References) -> Axis<'a> {
        Axis {
            references,
            picture,
            clock: Clock::default(),
            rows: Vec::new(),
        }
    }

    pub(crate) fn place(&mut self, p: &Pic, step: &Step, segs: &Segs) -> AxisTime {
        let next = self.clock.next(self.picture);
        let new = self
            .rows
            .last()
            .is_none_or(|r| r.segment as usize != step.seg);
        if new {
            if let Some(row) = self.rows.last_mut() {
                row.end = AxisTime(next);
            }
            self.rows.push(CurveSegmentRow {
                segment: u32::try_from(step.seg).unwrap_or(u32::MAX),
                start: AxisTime(next),
                end: AxisTime(next),
                cause: segs.list[step.seg].cause.code().to_owned(),
                first_idx: p.idx,
                cadence: self.references.of(step.seg).ok().map(coded),
            });
        }
        AxisTime(self.clock.place(p, new, self.picture))
    }

    /// Instant de l'axe − instant de décodage, dans le tronçon en cours.
    pub(crate) fn shift(&self) -> Option<i64> {
        self.clock
            .origin
            .map(|(axis, from)| axis.saturating_sub(from))
    }

    pub(crate) fn state(&self) -> AxisState {
        AxisState {
            segment: self.rows.last().map_or(0, |r| r.segment),
            last: self.clock.last,
            origin: self.clock.origin,
        }
    }

    pub(crate) fn finish(mut self) -> Vec<CurveSegmentRow> {
        if let Some(row) = self.rows.last_mut() {
            row.end = AxisTime(self.clock.next(self.picture));
        }
        self.rows
    }
}

/// Instants d'arrivée, et marge de chaque image.
pub(crate) struct Dates<'a> {
    pub map: Option<ArrivalMap<Pcrs<'a>>>,
    pub segs: &'a Segs,
    pub first_pcr: Option<u64>,
    pub dts_at_pcr: Option<i64>,
}

impl Dates<'_> {
    /// Marge à montrer, et ce qu'on peut en juger.
    pub(crate) fn margin(&mut self, p: &Pic, seg: usize) -> (Option<i64>, Reading) {
        if let Some(why) = p.start_lost.filter(|_| self.map.is_some()) {
            return (None, Reading::Unjudged(why));
        }
        let (Some(map), Some(End { packet, first_byte })) = (&mut self.map, p.end) else {
            return (None, Reading::NotApplicable);
        };
        // Les images suivantes commencent ici ou plus loin : la fenêtre de PCR ne recule pas.
        let (first, last, doubt) = arrivals(map, packet, first_byte);
        let doubt = match doubt {
            // Les PCR ne cessent pas : l'index ne suit plus leur PID.
            Some(UnjudgedWhy::AfterLastPcr | UnjudgedWhy::PcrAbsent)
                if self.segs.untracked.is_some() =>
            {
                Some(UnjudgedWhy::TooManySegments)
            }
            doubt => doubt,
        };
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

    /// Horodatages et arrivée de `p`, dont la marge `value` vient d'être lue. Une arrivée que les PCR ne fixent
    /// pas (après le dernier, à travers une perte ou un saut) n'est pas rendue, ni la marge qui en vient : rien ici
    /// ne dirait qu'elles sont estimées.
    fn picture(&mut self, p: &Pic, t: AxisTime, (seg, value): (usize, Option<i64>)) -> PictureRow {
        let near = to_ticks(p.dts.unwrap_or(p.pts), p.time_base);
        let at = match (p.end, &mut self.map) {
            // Dans un autre tronçon, son DTS n'est pas dans la base de temps de ses derniers octets.
            (Some(end), Some(map)) if self.segs.find(seg, end.packet) == seg => {
                map.arrival(end.packet, 187)
            }
            _ => None,
        };
        // Sans PTS lu, une image au début perdu n'a pas d'instant où ramener son arrivée.
        let dated = p.start_lost.is_none() || p.pts_source == StampSource::Read;
        let at = at.filter(|at| at.2 == Certainty::Exact && dated);
        let value = value.filter(|_| at.is_some());
        let arrival = at.map(|at| {
            let late = value.unwrap_or_else(|| margin(at.1, p.dts.unwrap_or(p.pts)));
            near.saturating_sub(late)
        });
        // Dans le repère de l'index, que [`Reader`] a raccordé.
        let own = to_ticks(p.joined, p.time_base);
        let carried = p.stamps.is_none_or(StampFlags::pts);
        PictureRow {
            decode_idx: p.idx,
            kind: p.kind,
            t: t.0,
            arrival: arrival.map(|t| t.saturating_sub(own)),
            dts: p.dts.map(|t| to_ticks(t - p.joined, p.time_base)),
            pts: carried.then(|| to_ticks(p.pts - p.joined, p.time_base)),
            margin: value,
            cadence: None,
            av: None,
        }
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

/// Instant d'un octet ([`ArrivalMap::arrival`]).
pub(crate) type Instant = Option<(u32, i64, Certainty)>;

/// Instants d'arrivée de l'octet `first_byte` et du dernier du paquet, et pourquoi ils ne se jugent pas.
pub(crate) fn arrivals<I: Iterator<Item = PcrPoint>>(
    map: &mut ArrivalMap<I>,
    packet: u64,
    first_byte: u16,
) -> (Instant, Instant, Option<UnjudgedWhy>) {
    /// Premier octet qui suit la base d'un PCR : la charge utile n'est jamais avant.
    const AFTER_PCR: u16 = 11;
    let mut first = map.arrival(packet, first_byte);
    let last = map.arrival(packet, 187);
    let mut from = first_byte;
    // Ce paquet porte le PCR d'une nouvelle base : son en-tête est daté dans l'ancienne, l'image non.
    if first.map(|f| f.0) != last.map(|l| l.0) && first_byte < AFTER_PCR {
        from = AFTER_PCR;
        first = map.arrival(packet, from);
    }
    let doubt = map.doubt(packet, 187).or(map.doubt(packet, from));
    (first, last, doubt)
}

/// Marge d'une image dont le dernier octet n'est connu qu'au paquet près : `low` s'il finit le paquet,
/// `high` s'il est au premier octet possible. `pair` : deux access units, dont la 2e a son propre instant
/// de décodage. Un retard d'au plus [`STAMP_TOLERANCE`] n'en est pas un ; au-delà, seul un retard certain est
/// une valeur jugée.
fn proven(low: i64, high: i64, pair: bool) -> (Option<i64>, Reading) {
    let least = -i64::from(STAMP_TOLERANCE);
    if low >= least {
        (Some(low), Reading::Value(low))
    } else if high >= least {
        (Some(low), Reading::Unjudged(UnjudgedWhy::UnknownByte))
    } else if pair {
        (Some(high), Reading::Unjudged(UnjudgedWhy::SecondField))
    } else {
        (Some(high), Reading::Value(high))
    }
}

/// Point d'une courbe : sa valeur, et son écart avec le point jugé d'avant ; `None` s'il n'est pas jugé.
type Shown = (i64, Option<i64>);

/// Image en cours de jugement.
struct Row {
    au: AuTimes,
    /// Pour [`To::Rows`] seulement.
    picture: Option<PictureRow>,
    margin: Option<i64>,
    cadence: Option<Shown>,
    av: Option<Shown>,
    pts: i64,
    shown: u8,
    time_base: Rational,
    common: i64,
    second: bool,
    /// Cadence de référence de son tronçon.
    rate: Option<Rational>,
}

/// Écarts qui se comptent en ordre de présentation.
struct Gaps<'a, I> {
    segs: &'a Segs,
    references: &'a References,
    /// Écarts de la suite en cours, à la cadence de son tronçon.
    cadence: Option<CadenceGap>,
    /// Écart de l'image d'avant dans sa suite, et pourquoi il ne se juge pas.
    last: Option<(i64, Option<UnjudgedWhy>)>,
    /// Écart de la dernière image sûre de la suite.
    level: i64,
    /// Une marche a décalé la suite, sans cadence déclarée.
    shifted: bool,
    av: Option<AudioCurve<I>>,
    audio: &'a audio::Notes,
    cadence_stats: Figures,
    av_stats: Figures,
}

impl<I: Iterator<Item = ma_timing::AudioPoint>> Gaps<'_, I> {
    fn measure(&mut self, placed: Placed<Row>) -> Row {
        let mut row = placed.item;
        if self.references.absent.is_some() {
            return row;
        }
        let t = AxisTime(to_ticks(row.pts, row.time_base));
        let segment = row.au.segment;
        let reference = self.references.of(segment as usize);
        let out = match (placed.spot, reference) {
            (Spot::Out(why), _) => Some(why),
            (_, Err(Some(NotApplicable::VariableRate))) => Some(UnjudgedWhy::VariableRate),
            _ => None,
        };
        if let Some(why) = out {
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
        // Une image seule : rien à comparer.
        let Ok((rate, source)) = reference else {
            return row;
        };
        row.rate = Some(rate);
        if placed.spot == Spot::Start {
            self.cadence = None;
            self.last = None;
            self.level = 0;
            self.shifted = false;
            self.cadence_stats.judged.set_cadence(source);
        }
        let cadence = self.cadence.get_or_insert_with(|| CadenceGap::new(rate));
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
        row.au.cadence_step = match self.last.replace((gap, why)) {
            None => Reading::NotApplicable,
            Some((_, Some(before))) => Reading::Unjudged(why.unwrap_or(before)),
            Some((before, None)) => reading(gap.saturating_sub(before)),
        };
        // Rien ne dit qu'un flux sans cadence déclarée doive rattraper une image absente : la marche est
        // dite, la suite n'est pas une dérive. Comparé à la dernière image sûre, un trou caché parmi des PTS
        // estimés compte aussi.
        if why.is_none() {
            let step = gap.abs_diff(self.level);
            self.shifted |= source != CadenceSource::Declared && step >= least_shift(rate);
            self.level = gap;
        }
        let why = why.or(self.shifted.then_some(UnjudgedWhy::VariableRate));
        let reading = |v| why.map_or(Reading::Value(v), Reading::Unjudged);
        row.au.cadence_gap = reading(gap);
        // Un écart qui tient à un PTS estimé, ou à l'autre champ, n'est pas celui de l'image.
        let shown = !matches!(why, Some(UnjudgedWhy::NoStamp | UnjudgedWhy::SecondField));
        let why = why.or(row.au.unjudged);
        let step = self
            .cadence_stats
            .add(segment, t, shown.then_some(gap), why);
        row.cadence = shown.then_some((gap, step));
        if let Some(audio) = &mut self.av {
            if source == CadenceSource::Measured {
                // Contre sa propre moyenne, la vidéo ne peut pas servir de référence.
                row.au.av_gap = Reading::Unjudged(UnjudgedWhy::UnknownRate);
                self.av_stats.leave(UnjudgedWhy::UnknownRate);
                return row;
            }
            let at = audio.at(segment, row.common.saturating_mul(300));
            if let Some(audio) = at {
                let gap = av_gap(gap, audio);
                row.au.av_gap = reading(gap);
                let step = self.av_stats.add(segment, t, shown.then_some(gap), why);
                row.av = shown.then_some((gap, step));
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

/// Marche qui décale une suite : une demi-image, comme `tim-cadence-step` et [`Meter`], à un huitième
/// près. L'un et l'autre la mesurent contre des durées un peu différentes ; aucune marche ne doit passer
/// entre les deux.
fn least_shift(rate: Rational) -> u64 {
    let half = to_ticks(1, field(rate)).unsigned_abs();
    (half - half / 8).max(1)
}

/// Chiffres clés d'une courbe : ceux des points jugés, ou à défaut des points montrés.
#[derive(Default)]
struct Figures {
    judged: StatsBuilder,
    shown: StatsBuilder,
    /// Points laissés de côté, par cause.
    left: BTreeMap<&'static str, u64>,
    /// Des points sont montrés, mais leurs règles sont sans objet.
    exempt: bool,
}

impl Figures {
    fn leave(&mut self, why: UnjudgedWhy) {
        *self.left.entry(why.code()).or_default() += 1;
    }

    /// Point suivant, et pourquoi il ne se juge pas. Rend l'écart avec le point jugé d'avant, s'il l'est.
    fn add(
        &mut self,
        segment: u32,
        t: AxisTime,
        value: Option<i64>,
        why: Option<UnjudgedWhy>,
    ) -> Option<i64> {
        if let Some(why) = why {
            self.leave(why);
        }
        let value = value?;
        if why.is_none() {
            return Some(self.judged.push(segment, t, value));
        }
        self.shown.push(segment, t, value);
        None
    }

    /// Point montré, dont les règles sont sans objet.
    fn exempt(&mut self, segment: u32, t: AxisTime, value: i64) {
        self.exempt = true;
        self.shown.push(segment, t, value);
    }

    /// `absent` : raison d'une courbe sans objet. Sans aucun point, c'est la cause la plus fréquente.
    fn info(self, absent: Option<&'static str>) -> Result<CurveStats, String> {
        if let Some(absent) = absent {
            return Err(absent.to_owned());
        }
        let partial = self.exempt || !self.left.is_empty();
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
    rows: Vec<PictureRow>,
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
        if let Some(picture) = row.picture {
            self.rows.push(PictureRow {
                cadence: row.cadence.map(|c| c.0),
                av: row.av.map(|c| c.0),
                ..picture
            });
            return;
        }
        if let Some(rate) = row.rate {
            self.rules.set_cadence(rate);
        }
        self.rules.push(au, &mut self.tracker);
        let why = match au.margin {
            Reading::Unjudged(why) => Some(au.unjudged.unwrap_or(why)),
            _ => au.unjudged,
        };
        // Une telle image peut arriver après son DTS : sa marge n'est pas jugée.
        let mut step = None;
        if let (true, Some(margin)) = (au.low_delay || au.trick_mode, row.margin) {
            self.margin_stats.exempt(au.segment, au.axis, margin);
        } else if au.margin != Reading::NotApplicable {
            step = self.margin_stats.add(au.segment, au.axis, row.margin, why);
        }
        let curves = [
            (&mut self.margin, row.margin.map(|v| (v, step))),
            (&mut self.cadence, row.cadence),
            (&mut self.av, row.av),
        ];
        for (curve, value) in curves {
            if let Some((value, step)) = value {
                curve.push(au.axis, value, step, au.decode_idx);
            }
        }
    }

    /// Envoie les blocs de courbe finis, ou les images ; faux : personne n'en veut plus.
    fn send(&mut self) -> Result<bool, Stop> {
        let run = match self.job.to {
            To::Run(run, _) => run,
            To::Rows(each) => {
                let rows = std::mem::take(&mut self.rows);
                return Ok(rows.is_empty() || each(rows));
            }
        };
        let mut blocks = self.margin.take();
        blocks.extend(self.cadence.take());
        blocks.extend(self.av.take());
        if !blocks.is_empty() {
            let batch = CurveBatch {
                track: self.job.pictures.track(),
                blocks,
                ..CurveBatch::default()
            };
            self.job.store.put_curves(run, batch)?;
        }
        Ok(true)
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
        let To::Run(run, _) = job.to else {
            self.send()?;
            return Ok(());
        };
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
            ..CurveBatch::default()
        };
        job.store.put_curves(run, batch)?;
        let mut sink = job.store.message_sink_in(run);
        for (seq, episode) in (0..).zip(&episodes.list) {
            (job.stopped)()?;
            let first = episode.first_idx;
            // Un MP4 peut changer de codec en route.
            let Some(codec) = job.pictures.codec(first) else {
                continue;
            };
            let mut m = messages::message(episode, job.options.threshold_ms, codec);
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
        if let Pictures::Ts { pid, .. } = job.pictures {
            let said = self.rules.pts_said().to_vec();
            job.store.mask_messages(run, NO_PTS, pid, said)?;
        }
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
        // Jusqu'à 313 ticks, l'arrondi du DTS et l'erreur permise aux PCR suffisent.
        for pair in [false, true] {
            assert_eq!(proven(-313, 9, pair), (Some(-313), Reading::Value(-313)));
            for high in [0, -313] {
                let want = (Some(-314), unjudged(UnjudgedWhy::UnknownByte));
                assert_eq!(proven(-314, high, pair), want);
            }
        }
        assert_eq!(
            proven(-900, -314, false),
            (Some(-314), Reading::Value(-314))
        );
        let want = (Some(-314), unjudged(UnjudgedWhy::SecondField));
        assert_eq!(proven(-900, -314, true), want);
    }

    /// Dernier octet dans un paquet qui porte le PCR d'une nouvelle base : ses deux instants possibles sont
    /// dans la nouvelle.
    #[test]
    fn both_ends_are_on_the_same_clock() {
        let pcr = |packet, pcr, discontinuity| PcrPoint {
            packet,
            pcr,
            discontinuity,
            loss: false,
        };
        let points = [
            pcr(0, 0, false),
            pcr(100, 1_000_000, false),
            pcr(200, 900_000_000, true),
            pcr(300, 901_000_000, false),
        ];
        let mut map = ArrivalMap::new(points.into_iter(), &[]);
        let (first, last, doubt) = arrivals(&mut map, 200, 4);
        let (first, last) = (first.unwrap(), last.unwrap());
        assert_eq!((first.0, last.0, doubt), (1, 1, None));
        assert!((0..10_000).contains(&(last.1 - first.1)));
        // Un paquet ordinaire garde son premier octet.
        let (first, _, _) = arrivals(&mut map, 250, 4);
        assert_eq!(first, map.arrival(250, 4));
    }
}
