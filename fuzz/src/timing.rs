//! Cibles `timing` et `buffers` : des instants et des tailles tirés de l'entrée, sans passer par un flux.
//!
//! Le premier octet choisit ce qui est essayé ; les suivants se lisent comme des nombres ([`Input`]), le plus
//! souvent plausibles, parfois extrêmes. Une entrée finie donne des zéros.

use ma_buffer::messages::all_rules;
use ma_buffer::wire::{Wire as _, seal};
use ma_buffer::{
    Assumptions, Au, AvcLimits, Buf, Cpb, CpbParams, Dpb, DpbClock, DpbPicture, Entry,
    EstimatedCpb, HRD_UNITS, HevcLimits, HrdAu, HrdTest, Mpeg2Limits, OutputPicture,
    OutputRegularity, Sink, StampAgreement, Tstd, TstdParams, Vbv, VbvIntervals, VbvParams,
    VbvPicture,
};
use ma_core::facts::HrdRate;
use ma_core::{
    AxisTime, BufferingPeriod, EpisodeRule, EpisodeTracker, InitialDelay, KeptRef, MAX_EPISODES,
    Marking, Mmco, Mpeg2Cadence, PictureRefs, Rational, StampFlags, UnjudgedWhy,
};
use ma_timing::{
    ArrivalMap, AuTimes, AudioCurve, AudioGap, AudioPoint, BreakCause, CadenceGap, CadenceSource,
    Certainty, Families, MAX_SEGMENTS, MeanRate, PcrPoint, Reading, StatsBuilder, TimingRules,
    av_gap, margin, messages::RULES, to_ticks,
};

const SECOND: i64 = 27_000_000;
/// Images ou paquets au plus par entrée.
const STEPS: usize = 20_000;

/// Octets de l'entrée, lus comme des nombres.
struct Input<'a>(&'a [u8]);

impl Input<'_> {
    fn left(&self) -> bool {
        !self.0.is_empty()
    }

    fn byte(&mut self) -> u8 {
        let Some((&b, rest)) = self.0.split_first() else {
            return 0;
        };
        self.0 = rest;
        b
    }

    fn flag(&mut self) -> bool {
        self.byte() & 1 == 1
    }

    /// Rare : une fois sur 32, quand les octets n'ont rien de particulier.
    fn rarely(&mut self) -> bool {
        self.byte() >= 0xF8
    }

    fn whole(&mut self) -> i64 {
        i64::from_le_bytes(std::array::from_fn(|_| self.byte()))
    }

    /// `usual` le plus souvent, ou près de lui ; sinon n'importe quoi.
    fn near(&mut self, usual: i64, spread: i64) -> i64 {
        match self.byte() {
            0..=127 => usual,
            128..=247 => usual.saturating_add(spread.saturating_mul(i64::from(self.byte()) - 128)),
            248 => 0,
            249 => i64::MIN,
            250 => i64::MAX,
            _ => self.whole(),
        }
    }

    /// De même, positif ou nul.
    fn size(&mut self, usual: u64, spread: u64) -> u64 {
        let signed = |v| i64::try_from(v).unwrap_or(i64::MAX);
        self.near(signed(usual), signed(spread)).unsigned_abs()
    }

    fn short(&mut self, usual: u32, spread: u32) -> u32 {
        u32::try_from(self.size(usual.into(), spread.into())).unwrap_or(u32::MAX)
    }

    fn maybe<T>(&mut self, read: impl FnOnce(&mut Self) -> T) -> Option<T> {
        (!self.rarely()).then(|| read(self))
    }

    fn rate(&mut self) -> Rational {
        let (num, den) =
            [(25, 1), (30_000, 1001), (50, 1), (24_000, 1001)][usize::from(self.byte() & 3)];
        let rate = if self.rarely() {
            Rational::reduced(self.size(25, 1), self.size(1, 1))
        } else {
            None
        };
        rate.unwrap_or(Rational { num, den })
    }
}

// ------------------------------------------------------------------ timing

/// Point d'entrée de la cible `timing` : [`ArrivalMap`], cadence, audio et règles, comme dans la passe.
///
/// Invariants : aucune panique ; un PCR sans rupture est exact et daté de sa valeur ; tronçons bornés et qui se
/// suivent ; aucune règle hors du catalogue, épisodes bornés et à l'endroit ; images non jugées comptées.
pub fn run_timing(data: &[u8]) {
    let Some((&sel, rest)) = data.split_first() else {
        return;
    };
    let half = rest.len() / 2;
    let (pcrs, pictures) = rest.split_at(half);
    let (points, breaks) = clocks(&mut Input(pcrs));
    let mut map = ArrivalMap::new(points.iter().copied(), &breaks);
    let last = points.last().map_or(0, |p| p.packet);
    let mut input = Input(pictures);
    let rate = input.rate();
    let mut rules = TimingRules::new(if sel & 1 == 0 { 40 } else { 0 }, Some(rate));
    rules = rules.only(Families {
        timing: sel & 2 == 0,
        buffer: sel & 4 == 0,
    });
    let mut gap = CadenceGap::new(rate);
    let mut mean = MeanRate::default();
    let mut tracker = EpisodeTracker::default();
    let base = Rational {
        num: 1,
        den: 90_000,
    };
    let mut stats = StatsBuilder::for_cadence(CadenceSource::Declared);
    let mut audio = audio(&mut Input(pcrs), base);
    let (mut packet, mut pts, mut segment, mut n) = (0u64, 90_000i64, 0u32, 0u32);
    let mut axis = 0i64;
    while input.left() && (n as usize) < STEPS {
        packet = packet.saturating_add(input.size(20, 5));
        let byte = u16::from(input.byte());
        pts = input.near(pts.saturating_add(3_600), 90);
        let dts = pts.saturating_sub(input.near(0, 3_600));
        let arrival = map.arrival(packet, byte.min(187));
        let doubt = map.doubt(packet, byte.min(187));
        if let Some((at, _, certainty)) = arrival {
            assert!((at as usize) < map.segments().len(), "tronçon inconnu");
            assert_eq!(certainty == Certainty::Exact, doubt.is_none());
            if at != segment {
                gap.restart();
                mean.restart();
            }
            segment = segment.max(at);
        }
        let fields = input.byte() % 7;
        let read = |v: i64| match doubt {
            Some(why) => Reading::Unjudged(why),
            None => Reading::Value(v),
        };
        let late = arrival.map(|a| margin(a.1, dts));
        let off = gap.push(pts, fields, base);
        mean.push(pts, fields, base);
        axis = axis.saturating_add(input.near(SECOND / 25, 300));
        stats.push(segment, AxisTime(axis), late.unwrap_or(off));
        let sound = audio
            .as_mut()
            .and_then(|a| a.at(segment, to_ticks(pts, base)));
        let mut stamps = StampFlags::NONE;
        for (bit, flag) in [
            StampFlags::PTS,
            StampFlags::DTS,
            StampFlags::OWN_PES,
            StampFlags::FORBIDDEN,
            StampFlags::TRICK,
        ]
        .into_iter()
        .enumerate()
        {
            // Les trois premiers le plus souvent, les deux autres rarement.
            if input.rarely() != (bit < 3) {
                stamps = stamps.with(flag);
            }
        }
        rules.push(
            &AuTimes {
                decode_idx: n,
                segment,
                axis: AxisTime(axis),
                pts: stamps.pts().then_some(pts),
                dts: stamps.dts().then_some(dts),
                stamps: (sel & 8 == 0).then_some(stamps),
                unjudged: input.rarely().then_some(UnjudgedWhy::Damaged),
                margin: late.map_or(Reading::NotApplicable, read),
                cadence_gap: read(off),
                cadence_step: Reading::Value(input.near(0, 270_000)),
                av_gap: sound.map_or(Reading::NotApplicable, |a| read(av_gap(off, a))),
                decode_discontinuity: input.rarely(),
                low_delay: sel & 16 != 0,
                trick_mode: stamps.trick(),
                avc_24h: sel & 32 != 0,
            },
            &mut tracker,
        );
        n += 1;
    }
    let _ = (mean.rate(), stats.finish());
    for u in rules.unjudged() {
        assert!(u.count > 0 && u.count <= u64::from(n));
    }
    episodes(tracker, |r| RULES.contains(&r));

    let segments = map.finish();
    assert!(
        segments.len() <= MAX_SEGMENTS,
        "{} tronçons",
        segments.len()
    );
    for w in segments.windows(2) {
        assert_eq!(w[0].end_packet, Some(w[1].first_packet));
        assert!(w[0].first_packet < w[1].first_packet && w[0].index + 1 == w[1].index);
    }
    // Un PCR est exact, à sa valeur.
    if breaks.is_empty() && points.len() < ma_timing::WINDOW {
        let mut map = ArrivalMap::new(points.iter().copied(), &[]);
        let mut before = None;
        for p in points.iter().filter(|p| p.packet <= last) {
            if before.replace(p.packet).is_some_and(|b| b >= p.packet) || map.capped() {
                break;
            }
            let at = map.arrival(p.packet, 10).map(|a| (a.1, a.2));
            assert!(
                at == Some((p.pcr, Certainty::Exact)) || map.capped(),
                "{p:?}"
            );
        }
    }
}

/// PCR et ruptures.
fn clocks(input: &mut Input<'_>) -> (Vec<PcrPoint>, Vec<(u64, BreakCause)>) {
    const CAUSES: [BreakCause; 5] = [
        BreakCause::Loss,
        BreakCause::PcrPid,
        BreakCause::Period,
        BreakCause::Init,
        BreakCause::PtsDiscontinuity,
    ];
    let (mut points, mut breaks) = (Vec::new(), Vec::new());
    let (mut packet, mut pcr) = (0u64, SECOND);
    while input.left() && points.len() < STEPS {
        packet = packet.saturating_add(input.size(20, 5));
        pcr = input.near(pcr.saturating_add(SECOND / 25), 1_000);
        if input.rarely() {
            let cause = CAUSES[usize::from(input.byte()) % CAUSES.len()];
            breaks.push((input.size(packet, 3), cause));
        }
        points.push(PcrPoint {
            packet,
            pcr,
            discontinuity: input.rarely(),
            loss: input.rarely(),
        });
    }
    (points, breaks)
}

/// Écart d'une piste audio, trames de 24 ms.
fn audio(
    input: &mut Input<'_>,
    base: Rational,
) -> Option<AudioCurve<std::vec::IntoIter<AudioPoint>>> {
    let mut gap = AudioGap::new(Rational {
        num: 1,
        den: 48_000,
    });
    let (mut points, mut pts) = (Vec::new(), 90_000i64);
    while input.left() && points.len() < STEPS {
        pts = input.near(pts.saturating_add(2_160), 90);
        points.push(AudioPoint {
            segment: u32::from(input.byte() >> 7),
            pts: to_ticks(pts, base),
            gap: gap.push(pts, input.size(2_160, 1), base),
        });
    }
    let _ = gap.deduced();
    AudioCurve::new(points.into_iter(), CadenceSource::Declared).ok()
}

/// Bornes et ordre des épisodes.
fn episodes(tracker: EpisodeTracker, known: impl Fn(&'static EpisodeRule) -> bool) {
    let all = tracker.finish();
    for (rule, total) in &all.totals {
        let kept = all.list.iter().filter(|e| e.rule == *rule).count();
        assert!(known(rule), "{} : hors du catalogue", rule.def.id);
        assert!(kept <= MAX_EPISODES && kept as u64 <= *total);
    }
    for e in &all.list {
        assert!(e.count > 0 && e.first_idx <= e.last_idx, "{e:?}");
        assert!((e.first_idx..=e.last_idx).contains(&e.worst_idx), "{e:?}");
    }
}

// ------------------------------------------------------------------ buffers

/// Ce qu'un modèle dit, dans l'ordre.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Said {
    Level(Buf, i64, u64),
    Held(Buf, u32, Option<u64>),
    Fault(&'static str, u32, i64, i64),
    Unjudged(UnjudgedWhy, u32, i64),
}

#[derive(Default)]
struct Log(Vec<Said>);

impl Sink for Log {
    fn level(&mut self, buf: Buf, t: i64, bytes: u64) {
        self.0.push(Said::Level(buf, t, bytes));
    }

    fn held(&mut self, buf: Buf, decode_idx: u32, bytes: Option<u64>) {
        self.0.push(Said::Held(buf, decode_idx, bytes));
    }

    fn fault(&mut self, rule: &'static EpisodeRule, decode_idx: u32, t: i64, value: i64) {
        let known = all_rules().any(|r| r.def.id == rule.def.id);
        assert!(known, "{} : hors du catalogue", rule.def.id);
        self.0.push(Said::Fault(rule.def.id, decode_idx, t, value));
    }

    fn unjudged(&mut self, why: UnjudgedWhy, decode_idx: u32, t: i64) {
        self.0.push(Said::Unjudged(why, decode_idx, t));
    }
}

/// Modèle essayé.
trait Model: Sized {
    /// Paramètres hostiles compris ; `None` : pas de modèle.
    fn new(input: &mut Input<'_>) -> Option<Self>;
    /// Image ou paquet suivant, le `n`-ième.
    fn step(&mut self, n: u32, input: &mut Input<'_>, out: &mut Log);
    fn finish(self, out: &mut Log);
    fn save(&self) -> Vec<Vec<u8>>;
    fn restore(states: &[Vec<u8>]) -> Option<Self>;
    /// Lit des états quelconques, sans les garder.
    fn damaged(state: &[u8]);
}

/// Sans coupure, puis avec : le modèle arrêté et relu dit la même chose. Un état abîmé, de somme juste ou non, se
/// refuse ou se lit, sans panique.
fn cut<M: Model>(sel: u8, data: &[u8]) {
    let run = |restores: bool| {
        let mut input = Input(data);
        let mut m = M::new(&mut input)?;
        let mut out = Log::default();
        let mut n = 0;
        while input.left() && (n as usize) < STEPS {
            m.step(n, &mut input, &mut out);
            n += 1;
            if restores && n % (u32::from(sel) + 1) == 0 {
                m = M::restore(&m.save()).expect("état relu");
            }
        }
        for state in m.save().iter().filter(|_| restores) {
            hostile::<M>(state, data);
        }
        m.finish(&mut out);
        Some(out.0)
    };
    assert!(run(false) == run(true), "l'arrêt change le résultat");
}

fn hostile<M: Model>(state: &[u8], data: &[u8]) {
    M::damaged(data);
    let Some((mut body, _)) = state.split_last_chunk::<8>() else {
        return;
    };
    let Some(version) = u32::get(&mut body) else {
        return;
    };
    // Une somme juste sur un contenu quelconque.
    let mut bytes = body.to_vec();
    for w in data.as_chunks::<3>().0.iter().take(8) {
        let at = usize::from(u16::from_le_bytes([w[0], w[1]]));
        if let Some(b) = bytes.get_mut(at) {
            *b = w[2];
        }
    }
    M::damaged(&seal(version, |out| out.extend(&bytes)));
    let short = &bytes[..usize::from(data[0]).min(bytes.len())];
    M::damaged(&seal(version, |out| out.extend(short)));
}

/// Point d'entrée de la cible `buffers` : un modèle par entrée, choisi par le premier octet, `restore` compris.
///
/// Invariants : aucune panique ; aucune règle hors du catalogue ; un modèle sauvé puis relu continue à l'identique.
pub fn run_buffers(data: &[u8]) {
    let Some((&[model, sel], rest)) = data.split_first_chunk::<2>() else {
        return;
    };
    if rest.is_empty() {
        return;
    }
    match model % 5 {
        0 => cut::<Transport>(sel, rest),
        1 => cut::<Declared>(sel, rest),
        2 => cut::<Estimated>(sel, rest),
        3 => cut::<Pictures>(sel, rest),
        _ => cut::<Mpeg2>(sel, rest),
    }
}

struct Transport {
    model: Tstd,
    t: i64,
    /// Durée d'un paquet.
    slot: i64,
    /// Octets de charge donnés, et ceux de la dernière image finie.
    payload: u64,
    planned: u64,
    idx: u32,
    schedule: bool,
}

impl Model for Transport {
    fn new(input: &mut Input<'_>) -> Option<Transport> {
        let kind = input.byte();
        let schedule = kind & 4 != 0;
        let (low_delay, still) = (kind & 8 != 0, kind & 16 != 0);
        let rate = input.size(4_000_000, 100_000);
        let size = input.size(4_000_000, 100_000);
        let params = match kind & 3 {
            0 => TstdParams::mpeg2(&Mpeg2Limits {
                max_rate: input.size(15_000_000, 100_000),
                max_vbv: input.size(1_835_008, 16_384),
                vbv_size: size.min(1_835_008),
                declared_rate: rate,
                high: kind & 32 != 0,
                vbv_delay: schedule,
                low_delay,
                still,
            }),
            1 => {
                let one = HrdRate {
                    bit_rate: rate,
                    cpb_size: size,
                    cbr: false,
                };
                let count = usize::from(input.byte() % 3);
                TstdParams::hevc(&HevcLimits {
                    nal_rate: input.size(13_200_000, 100_000),
                    vcl_rate: input.size(12_000_000, 100_000),
                    nal_cpb: input.size(13_200_000, 100_000),
                    default_rate: rate,
                    cpbs: &[one; 2][..count],
                    target: input.flag().then_some(usize::from(kind >> 6)),
                    hrd_managed: schedule,
                    low_delay,
                    still,
                })
            }
            _ => TstdParams::avc(&AvcLimits {
                max_br: input.size(14_000, 100),
                max_cpb: input.size(14_000, 100),
                bit_rate: rate,
                cpb_size: input.flag().then_some(size),
                hrd_managed: schedule,
                low_delay,
                still,
            }),
        };
        Some(Transport {
            model: Tstd::new(params.ok()?),
            t: input.near(0, SECOND),
            slot: input.near(5_000, 100).clamp(0, SECOND),
            payload: 0,
            planned: 0,
            idx: 0,
            schedule,
        })
    }

    fn step(&mut self, _: u32, input: &mut Input<'_>, out: &mut Log) {
        let header = if input.rarely() { 14 } else { 0 };
        let payload = input.size(184 - header, 1).min(184) as u16;
        self.t = input.near(self.t.saturating_add(self.slot), 100);
        let end = self.payload + u64::from(payload);
        if self.schedule && end > self.planned && !input.rarely() {
            let t0 = self.t.saturating_add(input.near(SECOND / 10, 1_000));
            let t1 = t0.saturating_add(input.near(self.slot, 100));
            self.model.schedule(self.planned, end - 1, t0, t1);
            self.planned = end;
        }
        self.model.packet(
            &Entry {
                t0: self.t,
                t1: self.t.saturating_add(self.slot),
                bytes: if input.rarely() {
                    u16::from(input.byte())
                } else {
                    188
                },
                pes_header: header as u16,
                payload,
                duplicate: input.rarely(),
                decode_idx: self.idx,
                judged: !input.rarely(),
            },
            out,
        );
        self.payload = end;
        if input.byte() >= 0xE0 && end > 0 {
            let late = input.rarely();
            self.model.access_unit(
                &Au {
                    decode_idx: self.idx,
                    payload_end: input.size(end - 1, 1).min(end - 1),
                    removal: self.t.saturating_add(input.near(SECOND / 2, SECOND / 25)),
                    judged: !input.rarely(),
                    on_time: !late,
                    maybe_still: input.rarely(),
                },
                out,
            );
            self.idx += 1;
        }
    }

    fn finish(self, out: &mut Log) {
        self.model.finish(out);
    }

    fn save(&self) -> Vec<Vec<u8>> {
        let own = [self.t, self.slot];
        let own = own.iter().flat_map(|v| v.to_le_bytes());
        let rest = [
            self.payload,
            self.planned,
            self.idx.into(),
            self.schedule.into(),
        ];
        let rest = rest.iter().flat_map(|v| v.to_le_bytes());
        vec![self.model.save(), own.chain(rest).collect()]
    }

    fn restore(states: &[Vec<u8>]) -> Option<Transport> {
        let at = |i: usize| {
            let b = states[1].as_chunks::<8>().0[i];
            (i64::from_le_bytes(b), u64::from_le_bytes(b))
        };
        Some(Transport {
            model: Tstd::restore(&states[0])?,
            t: at(0).0,
            slot: at(1).0,
            payload: at(2).1,
            planned: at(3).1,
            idx: at(4).1 as u32,
            schedule: at(5).1 != 0,
        })
    }

    fn damaged(state: &[u8]) {
        let _ = Tstd::restore(state);
    }
}

/// CPB déclaré, accord des horodatages et régularité des sorties.
struct Declared {
    cpb: Cpb,
    stamps: StampAgreement,
    output: OutputRegularity,
}

impl Model for Declared {
    fn new(input: &mut Input<'_>) -> Option<Declared> {
        let kind = input.byte();
        let tick = input.rate();
        let tick = Rational {
            num: tick.den,
            den: tick.num,
        };
        let params = CpbParams {
            test: HrdTest {
                nal: kind & 1 == 0,
                index: kind >> 6,
            },
            rate: HrdRate {
                bit_rate: input.size(4_000_000, 64_000),
                cpb_size: input.size(4_000_000, 64_000),
                cbr: kind & 2 != 0,
            },
            tick: (kind & 4 == 0).then_some(tick),
            delay_bits: input.byte() % 40,
            low_delay: kind & 8 != 0,
        };
        Some(Declared {
            cpb: Cpb::new(params).ok()?,
            stamps: StampAgreement::default(),
            output: OutputRegularity::new(tick, kind & 16 != 0),
        })
    }

    fn step(&mut self, n: u32, input: &mut Input<'_>, out: &mut Log) {
        if input.rarely() {
            self.cpb.skip(UnjudgedWhy::Loss, n, out);
            return;
        }
        let delays = |input: &mut Input<'_>| {
            let count = usize::from(input.byte() % 4) + 1;
            (0..count)
                .map(|_| InitialDelay {
                    delay: input.short(45_000, 90),
                    offset: input.short(0, 90),
                })
                .collect()
        };
        let buffering = (n.is_multiple_of(25) || input.rarely()).then(|| BufferingPeriod {
            nal: delays(input),
            vcl: delays(input),
            nal_alt: if input.rarely() {
                delays(input)
            } else {
                Vec::new()
            },
            vcl_alt: Vec::new(),
            concatenation: input.rarely(),
            cpb_removal_delay_delta: input.rarely().then(|| input.short(1, 1)),
            cpb_delay_offset: if input.rarely() { input.short(0, 1) } else { 0 },
            dpb_delay_offset: 0,
        });
        let time = i64::from(n) * (SECOND / 25);
        let bits = input.size(160_000, 8_000);
        let au = HrdAu {
            decode_idx: n,
            time: Some(time),
            nal_bits: bits,
            vcl_bits: input.size(bits, 8),
            nal_slack: if input.rarely() { input.size(0, 8) } else { 0 },
            buffering: buffering.as_ref(),
            removal_delay: input.maybe(|i| i.short(n % 25, 1)),
            output_delay: input.maybe(|i| i.short(2, 1)),
            discardable: input.rarely(),
            bla_without_rasl: input.rarely(),
        };
        let Some(times) = self.cpb.push(&au, out) else {
            return;
        };
        assert!(times.arrival.0 <= times.arrival.1 && times.nominal <= times.removal);
        let stamp = |input: &mut Input<'_>, t: i128| {
            let t = i64::try_from(t.div_euclid(HRD_UNITS)).unwrap_or(i64::MAX);
            input.near(t, 300)
        };
        let dts = input.maybe(|i| stamp(i, times.nominal));
        let pts = times.nominal_output().map(|o| stamp(input, o));
        self.stamps.push(&times, n, dts, pts, out);
        self.output.push(
            &times,
            &OutputPicture {
                decode_idx: n,
                shown: !input.rarely(),
                ticks: input.maybe(|i| i.short(1, 1)),
                sequence: n / 25,
                drops_prior: input.rarely(),
            },
            out,
        );
    }

    fn finish(self, out: &mut Log) {
        self.cpb.finish(out);
        self.output.finish(true, out);
    }

    fn save(&self) -> Vec<Vec<u8>> {
        vec![self.cpb.save(), self.stamps.save(), self.output.save()]
    }

    fn restore(states: &[Vec<u8>]) -> Option<Declared> {
        Some(Declared {
            cpb: Cpb::restore(&states[0])?,
            stamps: StampAgreement::restore(&states[1])?,
            output: OutputRegularity::restore(&states[2])?,
        })
    }

    fn damaged(state: &[u8]) {
        let _ = Cpb::restore(state);
        let _ = StampAgreement::restore(state);
        let _ = OutputRegularity::restore(state);
    }
}

struct Estimated(EstimatedCpb);

impl Model for Estimated {
    fn new(input: &mut Input<'_>) -> Option<Estimated> {
        let one = HrdRate {
            bit_rate: input.size(4_000_000, 64_000),
            cpb_size: input.size(4_000_000, 64_000),
            cbr: false,
        };
        let declared = &[one][..usize::from(input.flag())];
        let level = (input.size(24_000_000, 1_000), input.size(30_000_000, 1_000));
        let level = (!input.rarely()).then_some(level);
        let of = Assumptions::new(declared, level, !input.rarely()).ok()?;
        assert!((0..=SECOND).contains(&of.start_delay));
        Some(Estimated(EstimatedCpb::new(of)))
    }

    fn step(&mut self, n: u32, input: &mut Input<'_>, out: &mut Log) {
        let bits = input.size(160_000, 80_000);
        let removal = input.near(i64::from(n) * (SECOND / 25), 1_000);
        self.0.push(bits, removal, n, out);
    }

    fn finish(self, _: &mut Log) {}

    fn save(&self) -> Vec<Vec<u8>> {
        vec![self.0.save()]
    }

    fn restore(states: &[Vec<u8>]) -> Option<Estimated> {
        EstimatedCpb::restore(&states[0]).map(Estimated)
    }

    fn damaged(state: &[u8]) {
        let _ = EstimatedCpb::restore(state);
    }
}

struct Pictures(Dpb);

impl Model for Pictures {
    fn new(input: &mut Input<'_>) -> Option<Pictures> {
        let clock = match input.byte() % 3 {
            0 => DpbClock::Hrd,
            1 => DpbClock::Stamps,
            _ => DpbClock::Order,
        };
        let dpb = Dpb::new(input.short(4, 1), input.short(4, 1), clock).ok()?;
        Some(Pictures(dpb))
    }

    fn step(&mut self, n: u32, input: &mut Input<'_>, out: &mut Log) {
        if input.rarely() {
            self.0.skip(UnjudgedWhy::Loss, n, out);
            return;
        }
        let kind = input.byte();
        let first = n == 0 || kind & 0xE0 == 0xE0;
        let kept = |input: &mut Input<'_>| {
            (0..input.byte() % 17)
                .map(|_| KeptRef {
                    poc: (n as i32).wrapping_sub(input.short(1, 1) as i32),
                    lsb_bits: input.rarely().then(|| input.byte()),
                })
                .collect()
        };
        let operations = |input: &mut Input<'_>| {
            (0..input.byte() % 8)
                .map(|_| {
                    let (a, b) = (input.short(0, 1), input.short(0, 1));
                    match input.byte() % 6 {
                        0 => Mmco::DropShort(a),
                        1 => Mmco::DropLong(a),
                        2 => Mmco::ToLong(a, b),
                        3 => Mmco::MaxLong(a),
                        4 => Mmco::DropAll,
                        _ => Mmco::KeepLong(a),
                    }
                })
                .collect()
        };
        let marking = match (first, kind & 7) {
            (true, 0..=3) => Marking::Idr {
                no_output_of_prior: input.rarely(),
                long_term: input.rarely(),
            },
            (true, _) => Marking::Irap {
                no_output_of_prior: input.rarely(),
            },
            (false, 0) => Marking::Unchanged,
            (false, 1..=3) => Marking::Sliding,
            (false, 4) => Marking::Adaptive(operations(input)),
            (false, _) => Marking::Keep(kept(input)),
        };
        let bits = u32::from(input.byte() % 17);
        let refs = PictureRefs {
            poc: input.near(i64::from(n) * 2, 1) as i32,
            reference: !input.rarely(),
            bottom: input.rarely().then(|| input.flag()),
            second_field: input.rarely(),
            frame_num: input.short(n, 1),
            max_frame_num: 1 << bits,
            missing: if input.rarely() { input.short(1, 1) } else { 0 },
            shown: !input.rarely(),
            marking,
        };
        let time = i128::from(n) * i128::from(SECOND / 25) * HRD_UNITS;
        let removal = i128::from(input.near(0, 300)) * HRD_UNITS + time;
        let output = i128::from(input.near(SECOND / 25, SECOND / 25)) * HRD_UNITS + removal;
        self.0.push(
            &DpbPicture {
                decode_idx: n,
                refs: &refs,
                removal: input.maybe(|_| removal),
                output: input.maybe(|_| output),
                access: first,
            },
            out,
        );
    }

    fn finish(self, _: &mut Log) {}

    fn save(&self) -> Vec<Vec<u8>> {
        vec![self.0.save()]
    }

    fn restore(states: &[Vec<u8>]) -> Option<Pictures> {
        Dpb::restore(&states[0]).map(Pictures)
    }

    fn damaged(state: &[u8]) {
        let _ = Dpb::restore(state);
    }
}

struct Mpeg2 {
    vbv: Vbv,
    intervals: VbvIntervals,
}

impl Model for Mpeg2 {
    fn new(input: &mut Input<'_>) -> Option<Mpeg2> {
        let rate = input.rate();
        let params = VbvParams {
            size_bits: input.size(1_835_008, 16_384),
            rate: input.size(4_000_000, 400),
            low_delay: input.rarely(),
            picture: Rational {
                num: rate.den,
                den: rate.num,
            },
        };
        let vbv = Vbv::new(params, input.flag()).ok()?;
        Some(Mpeg2 {
            vbv: if input.flag() { vbv.joined() } else { vbv },
            intervals: VbvIntervals::default(),
        })
    }

    fn step(&mut self, n: u32, input: &mut Input<'_>, out: &mut Log) {
        let time = input.near(i64::from(n) * (SECOND / 25), 300);
        if input.rarely() {
            self.vbv.skip(UnjudgedWhy::Loss, n, time, out);
            self.intervals.restart();
            return;
        }
        let kind = input.byte();
        let halves = self.intervals.next(&Mpeg2Cadence {
            progressive: kind & 1 != 0,
            low_delay: false,
            field: kind & 0xE0 == 0xE0,
            b_picture: kind & 2 != 0,
            repeat_first_field: kind & 0x1C == 0x1C,
            top_field_first: kind & 4 != 0,
            temporal_reference: u16::from(input.byte()),
            gop: n.is_multiple_of(12),
        });
        assert!(halves.is_none_or(|h| h <= 6));
        self.vbv.push(
            &VbvPicture {
                decode_idx: n,
                time,
                header_bits: input.size(400, 8),
                body_bits: input.size(160_000, 8_000),
                delay: match input.byte() {
                    0..=127 => 20_000,
                    128..=191 => 0xFFFF,
                    b => u16::from_be_bytes([b, input.byte()]),
                },
                halves,
            },
            out,
        );
    }

    fn finish(self, out: &mut Log) {
        self.vbv.finish(true, out);
    }

    fn save(&self) -> Vec<Vec<u8>> {
        vec![self.vbv.save(), self.intervals.save()]
    }

    fn restore(states: &[Vec<u8>]) -> Option<Mpeg2> {
        Some(Mpeg2 {
            vbv: Vbv::restore(&states[0])?,
            intervals: VbvIntervals::restore(&states[1])?,
        })
    }

    fn damaged(state: &[u8]) {
        let _ = Vbv::restore(state);
        let _ = VbvIntervals::restore(state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Octets sans rien de particulier (xorshift).
    fn noise(seed: u64, n: usize) -> Vec<u8> {
        let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 32) as u8
            })
            .collect()
    }

    #[test]
    fn every_model_runs_on_noise() {
        for seed in 0..200 {
            let mut data = noise(seed, 4_096);
            run_timing(&data);
            for model in 0..5 {
                data[0] = model;
                run_buffers(&data);
            }
        }
    }

    /// Des entrées ordinaires vont loin : chaque modèle dit quelque chose.
    #[test]
    fn plain_inputs_reach_the_models() {
        fn said<M: Model>(data: &[u8]) -> usize {
            let mut input = Input(data);
            let Some(mut m) = M::new(&mut input) else {
                return 0;
            };
            let mut out = Log::default();
            for n in 0.. {
                if !input.left() {
                    break;
                }
                m.step(n, &mut input, &mut out);
            }
            m.finish(&mut out);
            out.0.len()
        }
        let of = |f: fn(&[u8]) -> usize| (0..50).map(|s| f(&noise(s, 4_096))).max();
        for f in [
            said::<Transport>,
            said::<Declared>,
            said::<Estimated>,
            said::<Pictures>,
            said::<Mpeg2>,
        ] {
            assert!(of(f) > Some(100), "{:?}", of(f));
        }
    }
}
