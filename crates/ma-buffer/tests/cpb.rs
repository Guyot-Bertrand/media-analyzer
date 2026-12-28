//! CPB déclaré et estimé, accord des horodatages, régularité des sorties : comparés à une simulation
//! naïve sur des flux aléatoires, au corpus, et à des valeurs calculées à la main.
//!
//! À la main : 90 000 bit/s, soit un bit par période de 90 kHz, et un tick de 1/25 s, soit 3 600 bits.

mod naive_cpb;

use std::collections::BTreeMap;
use std::path::Path;

use ma_bits::Fast;
use ma_buffer::messages::{self, CPB_RULES, MissingHrd, UNJUDGED};
use ma_buffer::{
    Assumptions, Buf, Cpb, CpbParams, EstimatedCpb, HRD_UNITS, HrdAu, HrdTest, HrdTimes, NoModel,
    OutputPicture, OutputRegularity, Sink, StampAgreement, output_ticks,
};
use ma_core::facts::HrdRate;
use ma_core::{
    AxisTime, BufferingPeriod, Codec, Episode, EpisodeRule, InitialDelay, Param, Rational,
    STAMP_TOLERANCE, Severity, UnjudgedWhy,
};
use ma_es::{AuTiming, StoredParam, au_timings, framer, param_set_ids, units};
use ma_testkit::{corpus_file, ffmpeg_es, ffprobe_packets};
use ma_trace::covers;
use naive_cpb::{Fault, Period, Picture, Test};

const SECOND: i64 = 27_000_000;
const MS: i64 = SECOND / 1000;
/// Durée d'une image à 25 images par seconde.
const FRAME: i64 = SECOND / 25;

#[derive(Debug, Default)]
struct Log {
    /// (instant, octets).
    cpb: Vec<(i64, u64)>,
    estimated: Vec<(i64, u64)>,
    faults: Vec<Fault>,
    unjudged: Vec<(UnjudgedWhy, u32)>,
}

impl Sink for Log {
    fn level(&mut self, buf: Buf, t: i64, bytes: u64) {
        match buf {
            Buf::Cpb => self.cpb.push((t, bytes)),
            Buf::Estimated => self.estimated.push((t, bytes)),
            _ => panic!("{buf:?}"),
        }
    }

    fn fault(&mut self, rule: &'static EpisodeRule, decode_idx: u32, _: i64, value: i64) {
        self.faults.push((rule.def.id, decode_idx, value));
    }

    fn unjudged(&mut self, why: UnjudgedWhy, decode_idx: u32, _: i64) {
        self.unjudged.push((why, decode_idx));
    }
}

impl Log {
    fn clean(&self) -> bool {
        self.faults.is_empty() && self.unjudged.is_empty()
    }
}

const NAL: HrdTest = HrdTest {
    nal: true,
    index: 0,
};

fn tick(num: u64, den: u64) -> Rational {
    Rational::reduced(num, den).unwrap()
}

/// Un bit par période de 90 kHz, 25 ticks par seconde.
fn slow(cpb_size: u64, cbr: bool) -> CpbParams {
    CpbParams {
        test: NAL,
        rate: HrdRate {
            bit_rate: 90_000,
            cpb_size,
            cbr,
        },
        tick: Some(tick(1, 25)),
        delay_bits: 24,
        low_delay: false,
    }
}

fn period(delay: u32, offset: u32) -> BufferingPeriod {
    BufferingPeriod {
        nal: vec![InitialDelay { delay, offset }],
        ..BufferingPeriod::default()
    }
}

/// Image de `bits` bits, retirée `removal` ticks après la dernière mise en buffer.
fn au(decode_idx: u32, bits: u64, removal: u32) -> HrdAu<'static> {
    HrdAu {
        decode_idx,
        nal_bits: bits,
        vcl_bits: bits,
        removal_delay: Some(removal),
        output_delay: Some(0),
        ..HrdAu::default()
    }
}

fn first(bits: u64, period: &BufferingPeriod) -> HrdAu<'_> {
    HrdAu {
        buffering: Some(period),
        ..au(0, bits, 0)
    }
}

/// Simulation de `aus`, sauvegardée et relue après celles dont `cut` dit vrai.
fn run_cut(
    p: CpbParams,
    aus: &[HrdAu<'_>],
    cut: impl Fn(usize) -> bool,
) -> (Log, Vec<Option<HrdTimes>>) {
    let mut out = Log::default();
    let mut m = Cpb::new(p).unwrap();
    let mut times = Vec::new();
    for (n, a) in aus.iter().enumerate() {
        times.push(m.push(a, &mut out));
        if cut(n) {
            m = Cpb::restore(&m.save()).expect("état relu");
        }
    }
    m.finish(&mut out);
    (out, times)
}

fn run(p: CpbParams, aus: &[HrdAu<'_>]) -> Log {
    run_cut(p, aus, |_| false).0
}

// ── Flux aléatoires ───────────────────────────────────────────────────────────

/// Générateur à graine fixe (xorshift).
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    /// De 0 à `n` exclu.
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % n
    }

    fn range(&mut self, from: u64, to: u64) -> u64 {
        from + self.below(to - from + 1)
    }

    fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }

    fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[usize::try_from(self.below(of.len() as u64)).unwrap()]
    }
}

fn small(v: i128) -> u32 {
    u32::try_from(v).unwrap()
}

/// Une quarantaine d'images, délais bouclés selon `delay_bits`. Les délais initiaux suivent C-16 aussi
/// souvent qu'ils s'en écartent.
fn random_stream(r: &mut Rng) -> (Test, Vec<Picture>) {
    let rate = r.pick(&[64_000, 100_032, 90_000, 1_000_064]);
    let den = r.pick(&[25, 50, 30_000]);
    let num = if den == 30_000 { 1001 } else { 1 };
    let calm = r.one_in(2);
    let frame = rate * num / den;
    let t = Test {
        rate: rate.into(),
        size: (frame * r.range(4, if calm { 40 } else { 12 })).into(),
        cbr: r.one_in(2),
        tick: (num.into(), den.into()),
        delay_bits: u32::try_from(r.range(4, 9)).unwrap(),
        low_delay: r.one_in(4),
    };
    let full = u64::try_from(90_000 * t.size / t.rate).unwrap();
    let mut out: Vec<Picture> = Vec::new();
    // Délai depuis la dernière mise en buffer, et contenu approché, en périodes de 90 kHz.
    let (mut since, mut kept) = (0u64, 0u64);
    let mut lead = 0;
    let mut offset = 0;
    let tc = |n: u64| n * 90_000 * num / den;
    for n in 0..40u32 {
        let step = if r.one_in(8) { r.range(1, 3) } else { 1 };
        since += u64::from(n > 0) * step;
        let bits = if calm {
            r.range(frame / 4, frame)
        } else {
            r.range(1, frame * 2)
        };
        // Avance de la fin d'arrivée sur le retrait, si rien n'attend.
        lead += u64::from(n > 0) * tc(step);
        let opens = n == 0 || r.one_in(9);
        let period = opens.then(|| {
            let delay = if n == 0 {
                lead = r.range(full / 4, full);
                lead
            } else if r.one_in(6) {
                r.range(0, full * 9 / 8)
            } else if t.cbr {
                lead
            } else {
                r.range(1, lead.min(full).max(1))
            };
            offset = r.below(full - delay.min(full) + 1);
            Period {
                delay: delay.into(),
                offset: offset.into(),
                // Après la dernière image retirée, comme tout délai.
                splice: (n > 0 && r.one_in(4)).then(|| i128::from(since - kept + r.below(3))),
            }
        });
        // Le délai se compte modulo 2^longueur depuis la dernière image de référence : la suivante, trois
        // ticks plus loin au plus, doit encore pouvoir s'écrire.
        let discardable = !opens && since - kept + 3 <= 1 << t.delay_bits && r.one_in(3);
        out.push(Picture {
            bits: bits.into(),
            period,
            removal: i128::from(since) % (1 << t.delay_bits),
            output: r.below(4).into(),
            discardable,
        });
        if opens {
            since = 0;
        }
        if !discardable {
            kept = since;
        }
        lead = lead.saturating_sub(bits * 90_000 / rate);
    }
    (t, out)
}

fn params_of(t: &Test) -> CpbParams {
    CpbParams {
        test: NAL,
        rate: HrdRate {
            bit_rate: u64::try_from(t.rate).unwrap(),
            cpb_size: u64::try_from(t.size).unwrap(),
            cbr: t.cbr,
        },
        tick: Rational::reduced(
            u64::try_from(t.tick.0).unwrap(),
            u64::try_from(t.tick.1).unwrap(),
        ),
        delay_bits: u8::try_from(t.delay_bits).unwrap(),
        low_delay: t.low_delay,
    }
}

fn periods_of(pictures: &[Picture]) -> Vec<Option<BufferingPeriod>> {
    let of = |p: &Period| BufferingPeriod {
        concatenation: p.splice.is_some(),
        // Écrit par toute `buffering_period` HEVC ; il ne sert qu'au raccord.
        cpb_removal_delay_delta: Some(p.splice.map_or(7, small)),
        ..period(small(p.delay), small(p.offset))
    };
    pictures.iter().map(|p| p.period.as_ref().map(of)).collect()
}

fn aus_of<'a>(pictures: &[Picture], periods: &'a [Option<BufferingPeriod>]) -> Vec<HrdAu<'a>> {
    (0..)
        .zip(pictures.iter().zip(periods))
        .map(|(n, (p, period))| HrdAu {
            buffering: period.as_ref(),
            output_delay: Some(small(p.output)),
            discardable: p.discardable,
            ..au(n, u64::try_from(p.bits).unwrap(), small(p.removal))
        })
        .collect()
}

/// Instants, occupations et fautes égaux à ceux de la simulation naïve ; chaque règle est vue, et assez
/// de flux n'en lèvent aucune.
#[test]
#[covers("HRD.CPB.01")]
fn equals_naive_cpb() {
    let mut seen: BTreeMap<&str, u32> = BTreeMap::new();
    let (mut clean, mut wrapped) = (0, 0);
    for seed in 0..4_000 {
        let r = &mut Rng::new(seed);
        let (t, pictures) = random_stream(r);
        let want = naive_cpb::simulate(&t, &pictures);
        let periods = periods_of(&pictures);
        let aus = aus_of(&pictures, &periods);
        let cut = r.range(2, 30);
        let (mut got, times) = run_cut(params_of(&t), &aus, |n| (n as u64).is_multiple_of(cut));
        assert_eq!(got.unjudged, [], "graine {seed}");
        got.faults.sort_unstable();
        assert_eq!(got.faults, want.faults, "graine {seed}, {t:?}");
        let levels: Vec<_> = got.cpb.chunks(2).map(|c| (c[0].1, c[1].1)).collect();
        assert_eq!(levels, want.levels, "graine {seed}");
        let scaled = |v: i128| (v * 27_000_000 * HRD_UNITS).div_euclid(want.unit);
        for (n, (a, b)) in times.iter().zip(&want.times).enumerate() {
            let b = HrdTimes {
                arrival: (scaled(b.start), scaled(b.end)),
                nominal: scaled(b.nominal),
                removal: scaled(b.removal),
                output: Some(scaled(b.output)),
                vague: false,
                restarted: n == 0,
            };
            assert_eq!(*a, Some(b), "graine {seed}, image {n}");
        }
        clean += u32::from(want.faults.is_empty());
        wrapped += u32::from(pictures.windows(2).any(|w| {
            w[0].period.is_none() && w[1].period.is_none() && w[1].removal <= w[0].removal
        }));
        let mut ids: Vec<_> = want.faults.iter().map(|f| f.0).collect();
        ids.dedup();
        for id in ids {
            *seen.entry(id).or_default() += 1;
        }
    }
    // Les pseudo-flux n'ont pas de délais alternatifs.
    let drawn = |r: &&EpisodeRule| r.def.id != messages::CPB_ALT_RANGE.def.id;
    for rule in CPB_RULES.into_iter().filter(drawn) {
        let n = seen.get(rule.def.id).copied().unwrap_or(0);
        assert!(n >= 100, "{} : {n}", rule.def.id);
    }
    assert!(clean >= 100 && wrapped >= 100, "{clean}, {wrapped}");
}

// ── Corpus ────────────────────────────────────────────────────────────────────

/// Flux du corpus, lu par les analyseurs de l'application.
struct Stream {
    codec: Codec,
    nal: Vec<HrdRate>,
    vcl: Vec<HrdRate>,
    tick: Rational,
    delay_bits: u8,
    low_delay: bool,
    timings: Vec<AuTiming>,
    /// HEVC : `TemporalId` > 0, RASL, RADL ou SLNR.
    discardable: Vec<bool>,
}

fn cut(codec: Codec, es: &[u8]) -> Vec<&[u8]> {
    let mut f = framer(codec);
    let mut out = Vec::new();
    f.push(es, &mut out);
    f.finish(&mut out);
    let at = |v: u64| usize::try_from(v).unwrap();
    out.iter().map(|b| &es[at(b.start)..at(b.end)]).collect()
}

fn stream(name: &str) -> Stream {
    let codec = if name.starts_with("hevc") {
        Codec::Hevc
    } else {
        Codec::H264
    };
    let es = ffmpeg_es(&corpus_file(name));
    let all: Vec<&[u8]> = units(codec, &es).map(|(_, u)| u).collect();
    let params: Vec<_> = param_set_ids(codec, &all)
        .into_iter()
        .zip(&all)
        .zip(0..)
        .filter_map(|((id, bytes), serial)| {
            let (kind, id) = id?;
            Some(StoredParam {
                kind,
                id,
                serial,
                dep: None,
                decode_idx: 0,
                offset: 0,
                bytes,
            })
        })
        .collect();
    let read = |of: u8| {
        let kind = |u: &&&[u8]| match codec {
            Codec::Hevc => u[0] >> 1,
            _ => u[0] & 0x1F,
        };
        ma_bits::rbsp(all.iter().find(|u| kind(u) == of).unwrap()).data
    };
    let (nal, vcl, tick, delay_bits, low_delay) = if codec == Codec::Hevc {
        let mut cx = ma_h265::Context::new();
        cx.parse(&read(32), true, &mut Fast);
        cx.parse(&read(33), true, &mut Fast);
        let vui = cx.sps(0).unwrap().vui.clone().unwrap();
        let (hrd, t) = (vui.hrd.unwrap(), vui.timing.unwrap());
        let tick = tick(t.num_units_in_tick.into(), t.time_scale.into());
        let bits = hrd.au_cpb_removal_delay_length;
        (hrd.nal_rates, hrd.vcl_rates, tick, bits, hrd.low_delay)
    } else {
        let mut cx = ma_h264::Context::new();
        cx.parse(&read(7), true, &mut Fast);
        let vui = cx.sps(0).unwrap().vui.clone().unwrap();
        let t = vui.timing.unwrap();
        let bits = vui.nal_hrd.as_ref().unwrap().cpb_removal_delay_length;
        let rates = |h: Option<ma_h264::Hrd>| h.map(|h| h.rates).unwrap_or_default();
        let tick = tick(t.num_units_in_tick.into(), t.time_scale.into());
        (rates(vui.nal_hrd), rates(vui.vcl_hrd), tick, bits, false)
    };
    let aus = cut(codec, &es);
    let discardable = |au: &&[u8]| {
        codec == Codec::Hevc
            && units(codec, au).any(|(_, u)| {
                let t = u[0] >> 1;
                t < 32 && (u[1] & 7 > 1 || matches!(t, 6..=9) || (t < 16 && t % 2 == 0))
            })
    };
    Stream {
        codec,
        nal,
        vcl,
        tick,
        delay_bits,
        low_delay,
        discardable: aus.iter().map(discardable).collect(),
        timings: aus
            .iter()
            .flat_map(|au| au_timings(codec, &params, au).unwrap())
            .collect(),
    }
}

impl Stream {
    fn params(&self, test: HrdTest, rate: HrdRate) -> CpbParams {
        CpbParams {
            test,
            rate,
            tick: Some(self.tick),
            delay_bits: self.delay_bits,
            low_delay: self.low_delay,
        }
    }

    fn aus(&self) -> Vec<HrdAu<'_>> {
        (0..)
            .zip(self.timings.iter().zip(&self.discardable))
            .map(|(decode_idx, (t, &discardable))| HrdAu {
                decode_idx,
                nal_bits: u64::from(t.nal_bytes) * 8,
                vcl_bits: u64::from(t.vcl_bytes) * 8,
                buffering: t.buffering.as_ref(),
                removal_delay: t.cpb_removal_delay,
                output_delay: t.dpb_output_delay,
                discardable,
                ..HrdAu::default()
            })
            .collect()
    }

    /// Chaque test déclaré.
    fn tests(&self) -> Vec<CpbParams> {
        let of = |nal, rates: &[HrdRate]| -> Vec<CpbParams> {
            (0..)
                .zip(rates)
                .map(|(index, &r)| self.params(HrdTest { nal, index }, r))
                .collect()
        };
        [of(true, &self.nal), of(false, &self.vcl)].concat()
    }

    fn times(&self) -> Vec<HrdTimes> {
        let (_, times) = run_cut(self.tests()[0], &self.aus(), |_| false);
        times.into_iter().map(Option::unwrap).collect()
    }
}

#[test]
#[covers("HRD.CPB.01")]
fn clean_x264_cbr_vbr_x265() {
    for (name, cbr) in [
        ("h264_hrd_cbr", true),
        ("h264_hrd_cbr_mp4", true),
        ("h264_hrd_vbr", false),
        ("h264_dpb_output_wrong", false),
        ("hevc_hrd_vbr", false),
    ] {
        let s = stream(name);
        assert_eq!(s.aus().len(), 125, "{name}");
        for p in s.tests() {
            assert_eq!(p.rate.cbr, cbr, "{name}");
            let out = run(p, &s.aus());
            assert!(out.clean(), "{name}, {:?} : {out:?}", p.test);
            assert_eq!(out.cpb.len(), 250, "{name}");
        }
        // Débit variable : un HRD NAL tenu l'est aussi en VCL (H.264 §C.3, H.265 §C.1, notes).
        if !cbr {
            let mut periods: Vec<_> = s.timings.iter().map(|t| t.buffering.clone()).collect();
            for p in periods.iter_mut().flatten() {
                p.vcl = p.nal.clone();
            }
            let aus: Vec<_> = s
                .aus()
                .into_iter()
                .zip(&periods)
                .map(|(a, p)| HrdAu {
                    buffering: p.as_ref(),
                    ..a
                })
                .collect();
            let test = HrdTest {
                nal: false,
                index: 0,
            };
            let out = run(s.params(test, s.nal[0]), &aus);
            assert!(out.clean(), "{name} : {out:?}");
        }
    }
}

/// En MP4, des longueurs remplacent les codes de début, et les jeux de paramètres sont hors des
/// images : C-16 ne se juge pas sur ces tailles, et rien d'autre n'est accusé.
#[test]
#[covers("HRD.CPB.01")]
fn mp4_sizes_are_not_exact() {
    let s = stream("h264_hrd_cbr_mp4");
    let packets = ffprobe_packets(&corpus_file("h264_hrd_cbr_mp4"));
    assert_eq!(packets.len(), s.timings.len());
    let with = |slack: bool| {
        let aus: Vec<_> = s
            .aus()
            .into_iter()
            .zip(&packets)
            .map(|(a, p)| {
                let bits = u64::from(p.size) * 8;
                HrdAu {
                    nal_bits: bits,
                    nal_slack: if slack { bits.abs_diff(a.nal_bits) } else { 0 },
                    ..a
                }
            })
            .collect();
        run(s.tests()[0], &aus)
    };
    let raw = with(false);
    assert!(raw.faults.iter().any(|f| f.0 == "buf-cpb-initial-delay"));
    let out = with(true);
    assert_eq!(out.faults, []);
    // C-16 n'est pas jugé, et c'est dit à chaque mise en buffer.
    for idx in [25, 50, 75, 100] {
        assert!(
            out.unjudged.contains(&(UnjudgedWhy::UnknownSize, idx)),
            "{idx}"
        );
    }
    assert!(out.unjudged.iter().all(|u| u.0 == UnjudgedWhy::UnknownSize));
}

#[test]
#[covers("HRD.CPB.01")]
fn quarter_cpb_faults() {
    let s = stream("h264_cpb_quarter");
    let p = s.tests()[0];
    assert_eq!((s.tests().len(), p.rate.cpb_size), (1, 250_000));
    let out = run(p, &s.aus());
    assert_eq!(out.unjudged, []);
    let of = |id| -> Vec<&Fault> { out.faults.iter().filter(|f| f.0 == id).collect() };
    let over = of("buf-cpb-overflow");
    assert_ne!(over, Vec::<&Fault>::new());
    assert!(over.iter().all(|f| (250_001..=1_000_000).contains(&f.2)));
    // Le délai initial dépasse aussi la durée du CPB réduit : 250 000 bits à 2 Mb/s, soit 11 250.
    let long = of("buf-cpb-initial-range");
    assert!(!long.is_empty() && long.iter().all(|f| f.2 > 11_250));
    assert_eq!(over.len() + long.len(), out.faults.len());
    let worst = over.iter().max_by_key(|f| f.2).unwrap();
    let e = episode(&messages::CPB_OVERFLOW, worst.1, worst.2);
    let m = messages::cpb_message(&e, &p, s.codec);
    let of: BTreeMap<_, _> = m.params.into_iter().collect();
    assert_eq!(of["hrd"], Param::Text("nal".into()));
    assert_eq!(
        (&of["index"], &of["size"]),
        (&Param::UInt(0), &Param::UInt(250_000))
    );
    assert_eq!(of["picture"], Param::UInt(worst.1.into()));
    assert_eq!(of["worst"], Param::UInt(worst.2.unsigned_abs()));
}

// ── CPB déclaré, à la main ────────────────────────────────────────────────────

/// L'image 1 est retirée à 9 000 + 3 600 ; à débit constant, la fin d'arrivée de l'image 0 fixe tg,90.
#[test]
#[covers("HRD.CPB.01")]
fn initial_delay_bounds_c15_c16() {
    let start = period(9_000, 0);
    // tg,90 = 12 600 − 5 000 = 7 600 ; ou 7 600,5 avec une image de 9 999 bits à 180 000 bit/s.
    let case = |cbr, bit_rate, bits, delay| {
        let next = period(delay, 0);
        let mut p = slow(100_000, cbr);
        p.rate.bit_rate = bit_rate;
        let second = HrdAu {
            buffering: Some(&next),
            ..au(1, 100, 1)
        };
        run(p, &[first(bits, &start), second]).faults
    };
    let id = "buf-cpb-initial-delay";
    for (cbr, delay, want) in [
        (false, 7_600, None),
        (false, 7_601, Some(1)),
        (false, 1_000, None),
        (true, 7_600, None),
        (true, 7_601, Some(1)),
        (true, 7_599, Some(-1)),
    ] {
        let want: Vec<Fault> = want.map(|v| (id, 1, v)).into_iter().collect();
        assert_eq!(case(cbr, 90_000, 5_000, delay), want, "{cbr}, {delay}");
    }
    // Entre deux périodes de 90 kHz, les deux arrondis sont permis.
    for (delay, want) in [
        (7_599, Some(-1)),
        (7_600, None),
        (7_601, None),
        (7_602, Some(1)),
    ] {
        let want: Vec<Fault> = want.map(|v| (id, 1, v)).into_iter().collect();
        assert_eq!(case(true, 180_000, 9_999, delay), want, "{delay}");
    }
}

/// Délai nul, ou plus long que la durée du CPB, dès la première image.
#[test]
#[covers("HRD.CPB.01")]
fn initial_delay_within_the_cpb_duration() {
    for (delay, want) in [
        (0, Some(0)),
        (1, None),
        (20_000, None),
        (20_001, Some(20_001)),
    ] {
        let start = period(delay, 0);
        let out = run(slow(20_000, false), &[first(0, &start)]);
        let want: Vec<Fault> = want
            .map(|v| ("buf-cpb-initial-range", 0, v))
            .into_iter()
            .collect();
        assert_eq!(out.faults, want, "{delay}");
    }
}

/// Débit constant : 9 000 bits sont entrés au premier retrait.
#[test]
#[covers("HRD.CPB.01")]
fn one_bit_over_cpb() {
    let start = period(9_000, 0);
    let aus = [first(5_000, &start), au(1, 5_000, 1)];
    let mut p = slow(9_000, true);
    let out = run(p, &aus);
    assert!(out.clean(), "{out:?}");
    // Avant et après chaque retrait : 9 000 puis 4 000 bits ; 5 000 bits, tous entrés, puis rien.
    let t = i64::from(9_000) * 300;
    let want = [(t, 1_125), (t, 500), (t + FRAME, 625), (t + FRAME, 0)];
    assert_eq!(out.cpb, want);
    p.rate.cpb_size = 8_999;
    let out = run(p, &aus);
    let over = out.faults.iter().filter(|f| f.0 == "buf-cpb-overflow");
    assert_eq!(over.collect::<Vec<_>>(), [&("buf-cpb-overflow", 0, 9_000)]);
}

/// Un demi-bit de trop est une faute : l'annexe C compte des fractions de bit. Il s'affiche 9 001.
#[test]
#[covers("HRD.CPB.01")]
fn half_a_bit_over_cpb() {
    // 45 000 bit/s : un demi-bit par période.
    let start = period(18_001, 0);
    let aus = [first(5_000, &start), au(1, 9_000, 1)];
    let mut p = slow(9_000, true);
    p.rate.bit_rate = 45_000;
    let out = run(p, &aus);
    assert!(
        out.faults.contains(&("buf-cpb-overflow", 0, 9_001)),
        "{out:?}"
    );
}

#[test]
#[covers("HRD.CPB.01")]
fn low_delay_underflow_silent() {
    // Dernier bit à 9 001 pour un retrait à 9 000 : un bit de retard, soit 300 ticks.
    let start = period(9_000, 0);
    let mut p = slow(20_000, false);
    assert!(run(p, &[first(9_000, &start)]).clean());
    let out = run(p, &[first(9_001, &start)]);
    assert_eq!(out.faults, [("buf-cpb-underflow", 0, 300)]);
    p.low_delay = true;
    let (out, times) = run_cut(p, &[first(9_001, &start)], |_| false);
    assert!(out.clean(), "{out:?}");
    // Retrait au premier tick d'horloge qui suit : 9 000 + 3 600.
    let t = times[0].unwrap();
    let of = |n: i128| n * 300 * HRD_UNITS;
    assert_eq!((t.nominal, t.removal), (of(9_000), of(12_600)));
    assert_eq!(t.output, Some(t.removal));
    // Une grosse image ne fait pas taire un débordement.
    p.rate.cpb_size = 9_000;
    let out = run(p, &[first(9_001, &start)]);
    assert_eq!(out.faults, [("buf-cpb-overflow", 0, 9_001)]);
}

/// H.265 C-10. Retraits : 0 à 9 000, 1 (hors référence) à 12 600.
#[test]
#[covers("HRD.CPB.01")]
fn concatenation_h265() {
    let start = period(9_000, 0);
    let case = |delta, delay, bits, discardable| {
        let splice = BufferingPeriod {
            concatenation: true,
            cpb_removal_delay_delta: Some(delta),
            ..period(delay, 0)
        };
        let aus = [
            first(1_000, &start),
            HrdAu {
                discardable,
                ..au(1, bits, 1)
            },
            // Son délai codé ne sert pas.
            HrdAu {
                buffering: Some(&splice),
                ..au(2, 100, 77)
            },
            au(3, 100, 1),
        ];
        let (out, times) = run_cut(slow(100_000, false), &aus, |_| false);
        assert!(out.clean(), "{out:?}");
        let at = |n: usize| times[n].unwrap().nominal / (300 * HRD_UNITS);
        assert_eq!(at(3) - at(2), 3_600);
        at(2)
    };
    // Depuis la dernière image de référence : l'image 1, ou l'image 0.
    assert_eq!(case(3, 1_000, 1_000, false), 12_600 + 3 * 3_600);
    assert_eq!(case(3, 1_000, 1_000, true), 9_000 + 3 * 3_600);
    // Délai initial trop long pour ce pas : l'image attend, au tick. Image 1 : 3 600 → 4 600 ;
    // 9 000 + 4 600 − 12 600 = 1 000, un tick ; avec 9 000 bits : 12 600, 9 000, trois ticks.
    assert_eq!(case(1, 9_000, 1_000, false), 12_600 + 3_600);
    assert_eq!(case(1, 9_000, 9_000, true), 12_600 + 3 * 3_600);
}

/// H.265 C.2.3 : BLA sans images RASL, délais alternatifs écrits.
#[test]
#[covers("HRD.CPB.01")]
fn bla_takes_the_alternative_delays() {
    let bla = BufferingPeriod {
        nal_alt: vec![InitialDelay {
            delay: 5_000,
            offset: 0,
        }],
        cpb_delay_offset: 2,
        dpb_delay_offset: 1,
        ..period(9_000, 0)
    };
    let case = |bla_without_rasl| {
        let aus = [
            HrdAu {
                bla_without_rasl,
                output_delay: Some(3),
                ..first(1_000, &bla)
            },
            HrdAu {
                output_delay: Some(3),
                ..au(1, 1_000, 4)
            },
        ];
        let (out, times) = run_cut(slow(100_000, false), &aus, |_| false);
        assert!(out.clean(), "{out:?}");
        let of = |v: i128| v / (300 * HRD_UNITS);
        [0, 1].map(|n: usize| {
            let t = times[n].unwrap();
            (of(t.removal), of(t.output.unwrap()))
        })
    };
    assert_eq!(case(false), [(9_000, 19_800), (23_400, 34_200)]);
    assert_eq!(case(true), [(5_000, 12_200), (12_200, 23_000)]);
}

/// Équations D-1 et D-2 : l'image hors référence garde le délai de la dernière image de référence.
#[test]
#[covers("HRD.CPB.01")]
fn removal_delay_wraps_around() {
    let start = period(9_000, 0);
    let mut p = slow(100_000, false);
    p.delay_bits = 3;
    let list = [(6, false), (9, true), (8, false), (10, false), (17, false)];
    let mut aus = vec![first(100, &start)];
    for (n, (delay, discardable)) in (1..).zip(list) {
        aus.push(HrdAu {
            discardable,
            ..au(n, 100, delay % 8)
        });
    }
    // Exactement 2^3 ticks après la référence, sans autre image entre elles : même valeur codée.
    let aus8 = [
        first(100, &start),
        HrdAu {
            discardable: true,
            ..au(1, 100, 5)
        },
        au(2, 100, 0),
        au(3, 100, 0),
    ];
    let (out, times) = run_cut(p, &aus8, |_| false);
    assert!(out.clean(), "{out:?}");
    let at = |n: usize| times[n].unwrap().nominal / (300 * HRD_UNITS) - 9_000;
    assert_eq!([at(1), at(2), at(3)], [5, 8, 16].map(|n| n * 3_600));
    // 9 avant 8 en ordre de décodage : impossible, l'image hors référence est retirée de l'essai.
    aus.remove(2);
    let (out, times) = run_cut(p, &aus, |_| true);
    assert!(out.clean(), "{out:?}");
    let ticks: Vec<_> = times
        .iter()
        .map(|t| (t.unwrap().nominal / (300 * HRD_UNITS) - 9_000) / 3_600)
        .collect();
    assert_eq!(ticks, [0, 6, 8, 10, 17]);
}

/// Un délai qui n'avance pas donnerait 2^24 ticks, soit sept jours : rien n'est jugé jusqu'à la mise en
/// buffer suivante.
#[test]
#[covers("HRD.CPB.01")]
fn stuck_removal_delay_is_not_judged() {
    let (start, next) = (period(9_000, 0), period(9_000, 0));
    let aus = [
        first(1_000, &start),
        au(1, 1_000, 1),
        au(2, 1_000, 1),
        au(3, 1_000, 3),
        HrdAu {
            buffering: Some(&next),
            ..au(4, 1_000, 4)
        },
        au(5, 1_000, 1),
    ];
    let (out, times) = run_cut(slow(20_000, true), &aus, |_| true);
    assert_eq!(out.faults, []);
    let why = UnjudgedWhy::HrdDelay;
    assert_eq!(out.unjudged, [(why, 2), (why, 3)]);
    let started: Vec<_> = times.iter().map(|t| t.map(|t| t.restarted)).collect();
    let (yes, no) = (Some(true), Some(false));
    assert_eq!(started, [yes, no, None, None, yes, no]);
}

/// Fichiers mis bout à bout : le compteur de l'encodeur repart de 0, sans avoir bouclé. Sur 10 bits, un
/// bouclage mettrait l'image 38 s plus loin, et le CPB déborderait.
#[test]
#[covers("HRD.CPB.01")]
fn restarted_encoder_is_not_a_wrap() {
    let start = period(9_000, 0);
    let aus = [
        first(1_000, &start),
        au(1, 1_000, 46),
        au(2, 1_000, 48),
        HrdAu {
            decode_idx: 3,
            ..first(1_000, &start)
        },
        au(4, 1_000, 2),
    ];
    let mut p = slow(20_000, false);
    p.delay_bits = 10;
    let (out, times) = run_cut(p, &aus, |_| true);
    assert_eq!(out.faults, []);
    assert_eq!(out.unjudged, [(UnjudgedWhy::HrdDelay, 3)]);
    let started: Vec<_> = times.iter().map(|t| t.unwrap().restarted).collect();
    assert_eq!(started, [true, false, false, true, false]);
}

/// Sans délai lisible, aucun instant n'est inventé ; avant la première mise en buffer non plus.
#[test]
#[covers("HRD.CPB.01")]
fn missing_sei_is_not_judged() {
    let start = period(9_000, 0);
    let aus = [
        HrdAu {
            time: Some(0),
            ..au(0, 1_000, 5)
        },
        HrdAu {
            decode_idx: 1,
            ..first(1_000, &start)
        },
        HrdAu {
            removal_delay: None,
            ..au(2, 90_000, 1)
        },
        au(3, 90_000, 2),
    ];
    let out = run(slow(20_000, false), &aus);
    assert_eq!(out.faults, []);
    assert_eq!(
        out.unjudged,
        [
            (UnjudgedWhy::BeforeBuffering, 0),
            (UnjudgedWhy::NoSchedule, 2),
            (UnjudgedWhy::NoSchedule, 3)
        ]
    );
    // Mise en buffer sans délai pour ce test.
    let mut p = slow(20_000, false);
    p.test.index = 1;
    let out = run(p, &[first(1_000, &start)]);
    assert_eq!(out.unjudged, [(UnjudgedWhy::NoSchedule, 0)]);
    // Perte dite par l'appelant : sa cause vaut jusqu'à la mise en buffer suivante.
    let mut out = Log::default();
    let mut m = Cpb::new(slow(20_000, false)).unwrap();
    m.push(&first(1_000, &start), &mut out);
    m.skip(UnjudgedWhy::Loss, 1, &mut out);
    let mut m = Cpb::restore(&m.save()).unwrap();
    assert_eq!(m.push(&au(2, 90_000, 2), &mut out), None);
    m.finish(&mut out);
    assert_eq!(out.faults, []);
    let why = UnjudgedWhy::Loss;
    assert_eq!(out.unjudged, [(why, 1), (why, 2)]);
}

/// Tailles incertaines : la faute doit rester vraie au pire, et rien ne s'ajoute d'une mise en buffer à
/// l'autre.
#[test]
#[covers("HRD.CPB.01")]
fn uncertain_sizes_get_the_benefit_of_the_doubt() {
    let start = period(9_000, 0);
    for (slack, want) in [(9, 1), (10, 0)] {
        let doubtful = HrdAu {
            nal_slack: slack,
            ..first(9_010, &start)
        };
        // 10 bits de retard : une faute, ou un doute qui se dit.
        let out = run(slow(20_000, false), &[doubtful]);
        assert_eq!((out.faults.len(), out.unjudged.len()), (want, 1 - want));
        // 10 bits de trop, à débit constant.
        let aus = [
            HrdAu {
                nal_slack: slack,
                ..first(5_000, &start)
            },
            au(1, 5_000, 1),
        ];
        let out = run(slow(8_990, true), &aus);
        assert_eq!((out.faults.len(), out.unjudged.len()), (want + 1, 1 - want));
    }
    // Un bit de trop par image, pendant 4 000 images à débit constant : sans nouveau départ, plus de
    // 3 600 bits d'erreur, donc des accusations.
    let full = period(9_000, 0);
    let aus: Vec<_> = (0..4_000u32)
        .map(|n| HrdAu {
            buffering: n.is_multiple_of(10).then_some(&full),
            nal_slack: 1,
            ..au(n, 3_601, if n == 0 { 0 } else { (n - 1) % 10 + 1 })
        })
        .collect();
    assert_eq!(run(slow(9_000, true), &aus).faults, []);
    // Le HRD VCL ne compte ni codes de début ni jeux de paramètres.
    let mut p = slow(20_000, false);
    p.test.nal = false;
    let vcl = BufferingPeriod {
        vcl: start.nal.clone(),
        ..BufferingPeriod::default()
    };
    let doubtful = HrdAu {
        nal_slack: 1_000,
        ..first(9_001, &vcl)
    };
    assert_eq!(run(p, &[doubtful]).faults.len(), 1);
}

/// C-16 arrondit le délai à une période de 90 kHz : un HRD qui repart de là en hérite l'erreur.
#[test]
#[covers("HRD.CPB.01")]
fn restart_allows_for_the_rounded_delay() {
    // Dix bits par période. Fin de l'image 0 à 3 600,5 : tg,90 = 8 999,5, et 9 000 est permis. Au retrait
    // de l'image 2 : 126 000 + 36 000 − 36 005 − 35 990 = 90 005 bits.
    let (start, next) = (period(9_000, 0), period(9_000, 0));
    let mut p = slow(90_005, true);
    p.rate.bit_rate = 900_000;
    let aus = |slack| {
        [
            HrdAu {
                nal_slack: slack,
                ..first(36_005, &start)
            },
            HrdAu {
                buffering: Some(&next),
                ..au(1, 35_990, 1)
            },
            au(2, 36_000, 1),
            au(3, 90_000, 2),
        ]
    };
    assert!(run(p, &aus(0)).clean());
    let out = run(p, &aus(1));
    assert_eq!(out.faults, []);
    assert!(out.unjudged.contains(&(UnjudgedWhy::UnknownSize, 1)));
}

/// Ce même arrondi peut faire entrer trop tôt l'image d'où il repart : les précédentes, pas encore
/// retirées, n'en sont pas accusées.
#[test]
#[covers("HRD.CPB.01")]
fn restart_does_not_accuse_the_pictures_before() {
    let (start, next) = (period(9_000, 0), period(9_000, 0));
    let mut p = slow(90_000, true);
    p.rate.bit_rate = 900_000;
    for slack in [0, 1] {
        let aus = [
            HrdAu {
                nal_slack: slack,
                ..first(36_005, &start)
            },
            HrdAu {
                buffering: Some(&next),
                ..au(1, 36_000, 1)
            },
            au(2, 36_000, 1),
            au(3, 80_000, 2),
        ];
        let out = run(p, &aus);
        assert_eq!(out.faults, [], "{slack}");
        assert_eq!(out.unjudged.is_empty(), slack == 0, "{slack}");
    }
}

/// Raccord HEVC : 35 995 bits donnent un tick, un de plus que 36 000 en donne deux. Le HRD repart de
/// l'image, avec l'arrondi de son délai (dix bits).
#[test]
#[covers("HRD.CPB.01")]
fn uncertain_splice_restarts() {
    let start = period(9_000, 0);
    let splice = BufferingPeriod {
        concatenation: true,
        cpb_removal_delay_delta: Some(1),
        ..period(9_000, 0)
    };
    let mut p = slow(90_005, true);
    p.rate.bit_rate = 900_000;
    for (slack, want) in [(5, false), (6, true)] {
        let aus = [
            HrdAu {
                nal_slack: slack,
                ..first(35_995, &start)
            },
            HrdAu {
                buffering: Some(&splice),
                ..au(1, 35_990, 1)
            },
            au(2, 36_000, 1),
            au(3, 90_000, 2),
        ];
        let (out, times) = run_cut(p, &aus, |_| true);
        assert_eq!(out.faults, [], "{slack}");
        assert!(out.unjudged.contains(&(UnjudgedWhy::UnknownSize, 1)));
        assert_eq!(times[1].unwrap().restarted, want, "{slack}");
    }
}

/// Faible délai : un bit de doute change le tick du retrait, donc le contenu.
#[test]
#[covers("HRD.CPB.01")]
fn uncertain_removal_tick_is_not_judged() {
    let start = period(9_000, 0);
    let mut p = slow(12_000, true);
    p.low_delay = true;
    for (slack, want) in [(0, 1), (2, 0)] {
        let aus = [
            HrdAu {
                nal_slack: slack,
                ..first(9_001, &start)
            },
            au(1, 9_000, 3),
        ];
        let out = run(p, &aus);
        assert_eq!(out.faults.len(), want, "{slack}");
        let told: &[_] = if want == 0 {
            &[(UnjudgedWhy::UnknownSize, 0)]
        } else {
            &[]
        };
        assert_eq!(out.unjudged, told, "{slack}");
    }
}

/// Ce qui est entré avant une perte est compté, courbe comprise ; la suite, inconnue, ne l'est pas.
#[test]
#[covers("HRD.CPB.01")]
fn loss_keeps_the_known_part_of_the_curve() {
    let start = period(9_000, 0);
    let mut out = Log::default();
    let mut m = Cpb::new(slow(20_000, true)).unwrap();
    m.push(&first(5_000, &start), &mut out);
    m.push(&au(1, 5_000, 1), &mut out);
    m.skip(UnjudgedWhy::Loss, 2, &mut out);
    let t = 9_000 * 300;
    assert_eq!(out.cpb, [(t, 1_125), (t, 500)]);
}

/// Flux conformes dont les tailles sont mal connues : jamais de faute.
#[test]
#[covers("HRD.CPB.01")]
fn uncertain_sizes_never_accuse_a_clean_stream() {
    let (mut clean, mut without) = (0, 0);
    for seed in 0..30_000 {
        let r = &mut Rng::new(seed);
        let (mut t, mut pictures) = random_stream(r);
        // CPB aussi petit que possible.
        let most = naive_cpb::simulate(&t, &pictures)
            .levels
            .iter()
            .map(|l| l.0)
            .max();
        t.size = i128::from(most.unwrap() * 8);
        if !naive_cpb::simulate(&t, &pictures).faults.is_empty() {
            continue;
        }
        clean += 1;
        let most = r.pick(&[1, 32, 400]);
        let slack: Vec<_> = pictures.iter().map(|_| r.below(most + 1)).collect();
        for (p, &slack) in pictures.iter_mut().zip(&slack) {
            let by = i128::from(slack) * if r.one_in(2) { 1 } else { -1 };
            p.bits = (p.bits + by).max(0);
        }
        let periods = periods_of(&pictures);
        let mut aus = aus_of(&pictures, &periods);
        without += u32::from(!run(params_of(&t), &aus).faults.is_empty());
        for (a, &slack) in aus.iter_mut().zip(&slack) {
            a.nal_slack = slack;
        }
        let out = run(params_of(&t), &aus);
        assert_eq!(out.faults, [], "graine {seed}, {t:?}");
        assert!(out.unjudged.iter().all(|u| u.0 == UnjudgedWhy::UnknownSize));
    }
    assert!(clean >= 1_000 && without >= 100, "{clean}, {without}");
}

/// Flux fautifs dont les tailles sont mal connues : une faute, ou l'aveu qu'elle n'a pas pu être jugée ;
/// jamais un silence.
#[test]
#[covers("HRD.CPB.01")]
fn uncertain_sizes_never_hide_a_fault() {
    let (mut faulty, mut silent) = (0, 0);
    for seed in 0..10_000 {
        let r = &mut Rng::new(seed);
        let (t, mut pictures) = random_stream(r);
        if naive_cpb::simulate(&t, &pictures).faults.is_empty() {
            continue;
        }
        faulty += 1;
        let slack: Vec<_> = pictures.iter().map(|_| r.below(33)).collect();
        for (p, &slack) in pictures.iter_mut().zip(&slack) {
            let by = i128::from(slack) * if r.one_in(2) { 1 } else { -1 };
            p.bits = (p.bits + by).max(0);
        }
        let periods = periods_of(&pictures);
        let mut aus = aus_of(&pictures, &periods);
        for (a, &slack) in aus.iter_mut().zip(&slack) {
            a.nal_slack = slack;
        }
        let out = run(params_of(&t), &aus);
        silent += u32::from(out.faults.is_empty());
        assert!(!out.clean(), "graine {seed}, {t:?}");
    }
    assert!(faulty >= 1_000 && silent >= 50, "{faulty}, {silent}");
}

/// Une faute que les tailles comptées ne montrent pas, mais que le doute permet, se dit une seule fois
/// par image ; à un bit près, rien n'est à dire.
#[test]
#[covers("HRD.CPB.01")]
fn hidden_faults_are_told_once() {
    let start = period(9_000, 0);
    let told = |p, bits, nal_slack, next| {
        let one = HrdAu {
            nal_slack,
            ..first(bits, &start)
        };
        let out = run(p, &[one, next]);
        assert_eq!(out.faults, [], "{bits}, {nal_slack}");
        out.unjudged
    };
    let once = [(UnjudgedWhy::UnknownSize, 0)];
    // Fin d'arrivée 5 bits avant le retrait.
    let next = au(1, 10, 1);
    assert_eq!(told(slow(20_000, false), 8_995, 5, next), []);
    assert_eq!(told(slow(20_000, false), 8_995, 6, next), once);
    // 9 000 bits au retrait, 5 de moins que la taille.
    let next = au(1, 5_000, 1);
    assert_eq!(told(slow(9_005, true), 5_000, 5, next), []);
    assert_eq!(told(slow(9_005, true), 5_000, 6, next), once);
    // Assèchement et débordement également possibles.
    assert_eq!(told(slow(9_000, true), 9_000, 5, au(1, 10, 1)), once);
    // Faible délai : 12 600 bits au retrait compté, 3 600 de plus au tick suivant.
    let next = au(1, 9_000, 3);
    let low = |size| CpbParams {
        low_delay: true,
        ..slow(size, true)
    };
    assert_eq!(told(low(16_201), 9_001, 2, next), once);
    assert_eq!(told(low(16_202), 9_001, 2, next), []);
}

/// Faible délai et cadence fixe : une image de 9 000 bits comptée 9 001 semble sortir un tick trop tard.
#[test]
#[covers("HRD.OUTPUT.01")]
fn uncertain_removal_gives_no_irregular_output() {
    let start = period(9_000, 0);
    let mut p = slow(20_000, false);
    p.low_delay = true;
    for (slack, faults) in [(0, 2), (2, 0)] {
        let mut aus = vec![first(1_000, &start)];
        for n in 1..60 {
            aus.push(au(n, 1_000, n));
        }
        // Retrait nominal à 12 600, arrivée depuis 3 600.
        aus[1].nal_bits = 9_001;
        aus[1].nal_slack = slack;
        let (_, times) = run_cut(p, &aus, |_| false);
        let times: Vec<_> = times.into_iter().map(Option::unwrap).collect();
        assert_eq!(times[1].vague, slack > 0);
        assert_eq!(times[1].nominal_output(), Some(times[1].nominal));
        let out = regular(&times, tick(1, 25), true, shown);
        assert_eq!(out.faults.len(), faults, "{slack} : {:?}", out.faults);
        let told: &[_] = if slack > 0 {
            &[(UnjudgedWhy::UnknownSize, 1)]
        } else {
            &[]
        };
        assert_eq!(out.unjudged, told, "{slack}");
    }
}

/// Une capture peut commencer avant la première mise en buffer, mais pas longtemps : 10 s.
#[test]
#[covers("HRD.CPB.01")]
fn late_first_buffering_is_not_an_edge() {
    let whys = |times: &[Option<i64>]| -> Vec<_> {
        let aus: Vec<_> = (0..)
            .zip(times)
            .map(|(n, &time)| HrdAu {
                time,
                ..au(n, 100, 1)
            })
            .collect();
        let (out, _) = run_cut(slow(20_000, false), &aus, |_| true);
        out.unjudged.iter().map(|u| u.0).collect()
    };
    let (early, late) = (UnjudgedWhy::BeforeBuffering, UnjudgedWhy::BufferingLate);
    assert!(early.is_edge() && !late.is_edge());
    let at = |t: i64| Some(5 * SECOND + t);
    assert_eq!(
        whys(&[at(0), at(10 * SECOND), at(10 * SECOND + 1), at(0)]),
        [early, early, late, late]
    );
    // Horloge qui recule de plus de 10 s, ou date inconnue : rien ne prouve que l'attente est courte.
    assert_eq!(whys(&[at(0), at(-11 * SECOND)]), [early, late]);
    assert_eq!(whys(&[None, at(0)]), [late, late]);
    assert_eq!(whys(&[Some(i64::MIN), Some(i64::MAX)]), [early, late]);
}

/// H.265 §D.3.2 : un délai alternatif obéit aux mêmes bornes que l'autre.
#[test]
#[covers("HRD.CPB.01")]
fn alternative_delay_within_the_cpb_duration() {
    let (own, other) = ("buf-cpb-initial-range", "buf-cpb-initial-alt-range");
    for (delay, alt, want) in [
        (9_000, 0, vec![(other, 0, 0)]),
        (9_000, 20_001, vec![(other, 0, 20_001)]),
        (9_000, 20_000, vec![]),
        (0, 9_000, vec![(own, 0, 0)]),
        (0, 20_001, vec![(own, 0, 0), (other, 0, 20_001)]),
    ] {
        for bla_without_rasl in [true, false] {
            let bp = BufferingPeriod {
                nal_alt: vec![InitialDelay {
                    delay: alt,
                    offset: 0,
                }],
                ..period(delay, 0)
            };
            let one = HrdAu {
                bla_without_rasl,
                ..first(0, &bp)
            };
            let out = run(slow(20_000, false), &[one]);
            assert_eq!(out.faults, want, "{delay}, {alt}");
        }
    }
}

/// Un écart passager, même de plusieurs images, est daté de son début, et le retour à l'heure n'est pas
/// accusé.
#[test]
#[covers("TIME.HRD.01")]
fn passing_shift_is_dated_from_its_start() {
    let times = steady(200, tick(1, 25));
    let good = stamped(&times, 0);
    let shifted = |wrong: std::ops::Range<usize>| -> Vec<_> {
        let by = |n: usize| if wrong.contains(&n) { FRAME } else { 0 };
        let late = |n: usize, t: Option<i64>| t.map(|t| t + by(n));
        good.iter()
            .enumerate()
            .map(|(n, s)| (late(n, s.0), late(n, s.1)))
            .collect()
    };
    for len in [1, 2, 3, 20] {
        let faults = agree(&times, &shifted(40..40 + len)).faults;
        let ids: Vec<_> = faults.iter().map(|f| (f.0, f.1)).collect();
        assert_eq!(ids, [("tim-hrd-dts", 40)], "{len}");
    }
    // Même chose avec deux horloges qui dérivent et une fenêtre resserrée par mille images.
    let long = steady(1_100, tick(1, 25));
    for ppm in [99, -99] {
        let mut wrong = stamped(&long, ppm);
        for s in &mut wrong[1_000..1_025] {
            *s = (s.0.map(|t| t + FRAME), s.1.map(|t| t + FRAME));
        }
        assert_eq!(agree(&long, &wrong).faults.len(), 1, "{ppm}");
    }
    // Deux écarts de suite, puis retour à l'heure du début.
    let mut wrong = shifted(40..44);
    for s in &mut wrong[42..44] {
        *s = (s.0.map(|t| t + FRAME), s.1.map(|t| t + FRAME));
    }
    let faults = agree(&times, &wrong).faults;
    assert_eq!(faults.iter().map(|f| f.1).collect::<Vec<_>>(), [40, 42]);
    // Après un décalage, un DTS seul à l'ancienne heure est faux : son PTS le dit.
    let mut wrong = shifted(40..200);
    wrong[45].0 = good[45].0;
    let faults = agree(&times, &wrong).faults;
    let ids: Vec<_> = faults.iter().map(|f| (f.0, f.1)).collect();
    assert_eq!(ids, [("tim-hrd-dts", 40), ("tim-hrd-dts", 45)]);
    // Décalage durable, puis un autre : deux constats.
    let faults = agree(&times, &shifted(40..140)).faults;
    let ids: Vec<_> = faults.iter().map(|f| f.1).collect();
    assert_eq!(ids, [40, 140]);
}

#[test]
#[covers("BUF.ROBUST.01")]
fn hrd_without_clock_or_rate_gives_no_model() {
    let new = |edit: fn(&mut CpbParams)| {
        let mut p = slow(1_000, false);
        edit(&mut p);
        Cpb::new(p).err()
    };
    assert_eq!(new(|_| {}), None);
    assert_eq!(new(|p| p.rate.bit_rate = 0), Some(NoModel::NothingDeclared));
    assert_eq!(new(|p| p.rate.cpb_size = 0), Some(NoModel::NothingDeclared));
    assert_eq!(new(|p| p.tick = None), Some(NoModel::NoClock));
    let zero = |num, den| Some(Rational { num, den });
    for (num, den) in [(0, 25), (1, 0)] {
        let mut p = slow(1_000, false);
        p.tick = zero(num, den);
        assert_eq!(Cpb::new(p).err(), Some(NoModel::NoClock));
    }
    // Facteurs premiers entre eux, de 61 et 64 bits.
    let mut p = slow(1_000, false);
    p.rate.bit_rate = (1 << 61) - 1;
    p.tick = zero(1, u64::MAX);
    assert_eq!(Cpb::new(p).err(), Some(NoModel::Extreme));
}

/// Valeurs extrêmes et suites hostiles : aucune panique, aucun dépassement.
#[test]
#[covers("BUF.ROBUST.01")]
fn hostile_hrd_never_overflows() {
    let edge32 = [0, 1, 2, 255, 1 << 31, u32::MAX];
    let edge64 = [0, 1, 90_000, 1 << 32, 1 << 53, u64::MAX];
    let mut built = 0;
    for seed in 0..3_000 {
        let r = &mut Rng::new(seed);
        let p = CpbParams {
            test: NAL,
            rate: HrdRate {
                bit_rate: r.pick(&edge64),
                cpb_size: r.pick(&edge64),
                cbr: r.one_in(2),
            },
            tick: Some(Rational {
                num: r.pick(&edge32).into(),
                den: r.pick(&edge32).into(),
            }),
            delay_bits: u8::try_from(r.below(256)).unwrap(),
            low_delay: r.one_in(2),
        };
        let Ok(mut m) = Cpb::new(p) else { continue };
        built += 1;
        let mut out = Log::default();
        let mut stamps = StampAgreement::default();
        let mut outputs = OutputRegularity::new(p.tick.unwrap(), true);
        for n in 0..60 {
            let bp = BufferingPeriod {
                nal_alt: vec![InitialDelay {
                    delay: r.pick(&edge32),
                    offset: r.pick(&edge32),
                }],
                concatenation: r.one_in(2),
                cpb_removal_delay_delta: Some(r.pick(&edge32)),
                cpb_delay_offset: r.pick(&edge32),
                dpb_delay_offset: r.pick(&edge32),
                ..period(r.pick(&edge32), r.pick(&edge32))
            };
            let t = m.push(
                &HrdAu {
                    decode_idx: n,
                    nal_bits: r.pick(&edge64),
                    nal_slack: if r.one_in(3) { r.pick(&edge64) } else { 0 },
                    buffering: r.one_in(4).then_some(&bp),
                    removal_delay: Some(r.pick(&edge32)),
                    output_delay: Some(r.pick(&edge32)),
                    discardable: r.one_in(2),
                    bla_without_rasl: r.one_in(2),
                    ..HrdAu::default()
                },
                &mut out,
            );
            if r.one_in(9) {
                m = Cpb::restore(&m.save()).unwrap();
            }
            if let Some(t) = t {
                let stamp = r.pick(&[i64::MIN, -1, 0, 1 << 41, i64::MAX]);
                stamps.push(&t, n, Some(stamp), Some(stamp), &mut out);
                let picture = OutputPicture {
                    decode_idx: n,
                    shown: !r.one_in(9),
                    ticks: Some(r.pick(&edge32)),
                    sequence: n / 20,
                    drops_prior: r.one_in(9),
                };
                outputs.push(&t, &picture, &mut out);
            }
        }
        m.finish(&mut out);
    }
    assert!(built > 300, "{built}");
}

/// Des images attendues dans des jours ne s'accumulent pas sans borne.
#[test]
#[covers("BUF.ROBUST.01")]
fn endless_waiting_restarts() {
    let start = period(9_000, 0);
    let mut out = Log::default();
    let mut m = Cpb::new(CpbParams {
        tick: Some(tick(50, 1)),
        ..slow(1 << 40, true)
    })
    .unwrap();
    m.push(&first(1, &start), &mut out);
    // Un retrait toutes les 50 s ; à débit constant, tout est déjà arrivé.
    for n in 1..=70_000 {
        m.push(&au(n, 1, n), &mut out);
    }
    assert_eq!(
        out.unjudged.first().map(|u| u.0),
        Some(UnjudgedWhy::Backlog)
    );
    assert!(out.unjudged.is_sorted_by(|a, b| a.1 < b.1));
    assert_eq!(out.faults, []);
    m.finish(&mut out);
}

#[test]
#[covers("BUF.ROBUST.01")]
fn damaged_cpb_state_is_refused() {
    let start = period(9_000, 0);
    let mut m = Cpb::new(slow(20_000, true)).unwrap();
    m.push(&first(1_000, &start), &mut Log::default());
    let state = m.save();
    assert!(Cpb::restore(&state).is_some());
    for at in 0..state.len() {
        let mut bad = state.clone();
        bad[at] ^= 0x10;
        assert!(Cpb::restore(&bad).is_none(), "{at}");
        assert!(Cpb::restore(&state[..at]).is_none(), "{at}");
    }
    let mut e = EstimatedCpb::new(high40());
    e.push(1_000, 0, 0, &mut Log::default());
    let state = e.save();
    assert!(EstimatedCpb::restore(&state).is_some());
    assert!(EstimatedCpb::restore(&state[1..]).is_none());
    // L'état d'un modèle n'est pas celui d'un autre.
    assert!(Cpb::restore(&state).is_none() && ma_buffer::Tstd::restore(&state).is_none());
}

// ── Accord entre horodatages et HRD ───────────────────────────────────────────

/// (DTS, PTS) d'un TS, en ticks de 27 MHz ; sans DTS, `ffprobe` répète le PTS.
fn stamps(name: &str) -> Vec<(Option<i64>, Option<i64>)> {
    ffprobe_packets(&corpus_file(name))
        .iter()
        .map(|p| (p.dts.map(|t| t * 300), p.pts.map(|t| t * 300)))
        .collect()
}

fn agree(times: &[HrdTimes], stamps: &[(Option<i64>, Option<i64>)]) -> Log {
    assert_eq!(times.len(), stamps.len());
    let mut out = Log::default();
    let mut a = StampAgreement::default();
    for (n, (t, s)) in (0..).zip(times.iter().zip(stamps)) {
        a.push(t, n, s.0, s.1, &mut out);
        if n % 7 == 3 {
            a = StampAgreement::restore(&a.save()).unwrap();
        }
    }
    out
}

#[test]
#[covers("TIME.HRD.01")]
fn dts_agrees_on_clean_ts() {
    for name in ["h264_hrd_cbr", "h264_hrd_vbr", "hevc_hrd_vbr"] {
        let out = agree(&stream(name).times(), &stamps(name));
        assert!(out.clean(), "{name} : {:?}", out.faults);
    }
    // Un délai de sortie faux d'une image (deux ticks) : le PTS de cette seule image le contredit.
    let name = "h264_dpb_output_wrong";
    let out = agree(&stream(name).times(), &stamps(name));
    let [("tim-hrd-pts", 30, worst)] = out.faults[..] else {
        panic!("{:?}", out.faults);
    };
    assert!((worst + FRAME).abs() <= 600, "{worst}");
}

/// Instants d'un HRD à `rate` images par seconde, sorties deux images plus tard.
fn steady(n: u32, frame: Rational) -> Vec<HrdTimes> {
    (0..n)
        .map(|k| {
            let at = |k: u32| {
                i128::from(k) * i128::from(frame.num) * 27_000_000 * HRD_UNITS
                    / i128::from(frame.den)
            };
            HrdTimes {
                arrival: (at(k), at(k)),
                nominal: at(k),
                removal: at(k),
                output: Some(at(k + 2)),
                vague: false,
                restarted: k == 0,
            }
        })
        .collect()
}

/// Horodatages d'un multiplexeur : instants du HRD, vus d'une horloge plus rapide de `ppm` millionièmes,
/// tronqués à 90 kHz.
fn stamped(times: &[HrdTimes], ppm: i128) -> Vec<(Option<i64>, Option<i64>)> {
    let of = |t: i128| {
        let ticks = t * (1_000_000 + ppm) / 1_000_000 / HRD_UNITS + 123_457;
        Some(i64::try_from(ticks.div_euclid(300) * 300).unwrap())
    };
    times
        .iter()
        .map(|t| (of(t.nominal), of(t.output.unwrap())))
        .collect()
}

#[test]
#[covers("TIME.HRD.01")]
fn dts_shifted_one_picture() {
    let times = steady(100, tick(1, 25));
    let good = stamped(&times, 0);
    let late = |n: usize, dts: bool, pts: bool| {
        let by = |on: bool| if on { FRAME } else { 0 };
        (
            good[n].0.map(|t| t + by(dts)),
            good[n].1.map(|t| t + by(pts)),
        )
    };
    let from = |k: usize, dts, pts| -> Vec<_> {
        (0..100)
            .map(|n| late(n, dts && n >= k, pts && n >= k))
            .collect()
    };
    assert!(agree(&times, &good).clean());
    let close = |f: &Fault, id, idx, want: i64| {
        assert!(
            f.0 == id && f.1 == idx && (f.2 - want).abs() <= 1_000,
            "{f:?}"
        );
    };
    // Tout se décale à l'image 40 : un seul constat, à cette image.
    let out = agree(&times, &from(40, true, true));
    assert_eq!(out.faults.len(), 1, "{:?}", out.faults);
    close(&out.faults[0], "tim-hrd-dts", 40, FRAME);
    // Les DTS seuls : chaque image est fausse, et les PTS n'y sont pour rien.
    let out = agree(&times, &from(40, true, false));
    assert_eq!(out.faults.len(), 60);
    for (f, idx) in out.faults.iter().zip(40..) {
        close(f, "tim-hrd-dts", idx, FRAME);
    }
    let out = agree(&times, &from(40, false, true));
    assert_eq!(out.faults.len(), 60);
    close(&out.faults[0], "tim-hrd-pts", 40, FRAME);
    // Un seul DTS faux ne contamine pas la suite.
    let mut one = good.clone();
    one[40].0 = one[40].0.map(|t| t - FRAME);
    let out = agree(&times, &one);
    assert_eq!(out.faults.len(), 1);
    close(&out.faults[0], "tim-hrd-dts", 40, -FRAME);
    // Les deux instants sont dits.
    let e = episode(&messages::HRD_DTS, 40, FRAME);
    let m = messages::stamp_message(&e, 3 * SECOND + FRAME + 27, Codec::H264);
    assert_eq!((m.severity, m.sub_family), (Severity::Error, "timing"));
    let of: BTreeMap<_, _> = m.params.into_iter().collect();
    let text = |t: &str| Param::Text(t.into());
    assert_eq!(
        (&of["found"], &of["found_frac"]),
        (&Param::UInt(3), &text("040001"))
    );
    assert_eq!(
        (&of["expected"], &of["expected_frac"]),
        (&Param::UInt(3), &text("000001"))
    );
    assert_eq!(
        (&of["worst"], &of["side"]),
        (&Param::UInt(40), &text("late"))
    );
}

/// Arrondis de tous les rythmes usuels, et deux horloges qui dérivent l'une de l'autre pendant une
/// heure : rien. Une mauvaise cadence est vue.
#[test]
#[covers("TIME.HRD.01")]
fn rounding_and_clock_drift_are_not_a_mismatch() {
    for (num, den) in [
        (1, 25),
        (1, 50),
        (1001, 24_000),
        (1001, 30_000),
        (1001, 60_000),
    ] {
        let times = steady(90_000, tick(num, den));
        for ppm in [0, 30, -30, 60, -60, 99] {
            let good = stamped(&times, ppm);
            let out = agree(&times, &good);
            assert!(out.clean(), "{num}/{den}, {ppm} : {:?}", out.faults.first());
            // PTS calculé en ajoutant au DTS un décalage arrondi : une période d'erreur de plus.
            for by in [-300, 300] {
                let loose: Vec<_> = good.iter().map(|s| (s.0, s.1.map(|t| t + by))).collect();
                assert!(agree(&times, &loose).clean(), "{num}/{den}, {ppm}, {by}");
            }
        }
    }
    // Sortie seize images après le retrait : les horloges dérivent aussi pendant ce délai.
    let mut times = steady(2_000, tick(1, 25));
    for t in &mut times {
        t.output = Some(t.nominal + 16 * i128::from(FRAME) * HRD_UNITS);
    }
    for ppm in [99, -99] {
        let out = agree(&times, &stamped(&times, ppm));
        assert!(out.clean(), "{ppm} : {:?}", out.faults.first());
    }
    let times = steady(1_000, tick(1001, 24_000));
    let wrong = stamped(&steady(1_000, tick(1, 24)), 0);
    assert!(agree(&times, &wrong).faults.len() > 10);
}

/// Seuls les horodatages portés se comparent ; un nouveau départ du HRD change l'origine.
#[test]
#[covers("TIME.HRD.01")]
fn missing_stamps_and_restarts_are_not_compared() {
    let mut times = steady(50, tick(1, 25));
    let mut good = stamped(&times, 0);
    for (n, s) in good.iter_mut().enumerate() {
        if n % 3 == 1 {
            s.0 = None;
        }
        if n % 5 == 1 {
            *s = (None, None);
        }
    }
    assert!(agree(&times, &good).clean());
    for t in &mut times[25..] {
        t.nominal -= HRD_UNITS * 1_234_567;
        t.output = None;
    }
    times[25].restarted = true;
    assert!(agree(&times, &good).clean());
}

/// Un écart se voit dès qu'il dépasse ce que permettent la troncature et l'arrondi.
#[test]
#[covers("TIME.HRD.01")]
fn agreement_window_is_narrow() {
    let times = steady(3, tick(1, 25));
    let exact = |by: i64| -> Vec<_> {
        (0..3i64)
            .map(|n| (Some(n * FRAME + if n == 2 { by } else { 0 }), None))
            .collect()
    };
    let window = i64::from(STAMP_TOLERANCE) + 300;
    // Dérive de 100 millionièmes : 108 ticks par image, comptés depuis l'image d'avant.
    let limit = window + 108;
    for by in [limit, -limit] {
        assert!(agree(&times, &exact(by)).clean(), "{by}");
        let out = agree(&times, &exact(by + by.signum()));
        assert_eq!(out.faults.len(), 1, "{by}");
    }
}

// ── Régularité des sorties ────────────────────────────────────────────────────

fn shown(decode_idx: u32) -> OutputPicture {
    OutputPicture {
        decode_idx,
        shown: true,
        ticks: Some(1),
        sequence: 0,
        drops_prior: false,
    }
}

/// Changement d'origine, ou fin : aucune image en attente ne disparaît sans le dire.
#[test]
#[covers("HRD.OUTPUT.01")]
fn waiting_outputs_never_vanish() {
    let times = steady(6, tick(1, 25));
    let mut out = Log::default();
    let mut m = OutputRegularity::new(tick(1, 25), true);
    for (n, t) in (0..).zip(&times) {
        m.push(t, &shown(n), &mut out);
    }
    let waiting: Vec<u32> = (0..6)
        .filter(|&n| times[n as usize].output.unwrap() > times[5].removal)
        .collect();
    assert!(!waiting.is_empty() && out.unjudged.is_empty());
    let mut ended = Log::default();
    m.clone().finish(true, &mut ended);
    let of = |why| waiting.iter().map(|&n| (why, n)).collect::<Vec<_>>();
    assert_eq!(ended.unjudged, of(UnjudgedWhy::StreamEdge));
    let again = HrdTimes {
        restarted: true,
        ..times[0]
    };
    m.push(&again, &shown(6), &mut out);
    assert_eq!(out.unjudged, of(UnjudgedWhy::SequenceEdge));
    assert_eq!(out.faults, []);
}

fn regular(
    times: &[HrdTimes],
    t: Rational,
    across: bool,
    of: impl Fn(u32) -> OutputPicture,
) -> Log {
    let mut out = Log::default();
    let mut m = OutputRegularity::new(t, across);
    for (n, t) in (0..).zip(times) {
        m.push(t, &of(n), &mut out);
        m = OutputRegularity::restore(&m.save()).unwrap();
    }
    // Une image qui ne sort pas, décodée bien plus tard : tout ce qui précède est jugé.
    let late = HrdTimes {
        removal: times.last().unwrap().removal + 9 * i128::from(SECOND) * HRD_UNITS,
        restarted: false,
        ..times[0]
    };
    let hidden = OutputPicture {
        shown: false,
        ..shown(u32::MAX)
    };
    m.push(&late, &hidden, &mut out);
    out
}

#[test]
#[covers("HRD.OUTPUT.01")]
fn wrong_output_delay_faults() {
    for (name, ticks) in [
        ("h264_hrd_cbr", 2),
        ("h264_hrd_vbr", 2),
        ("hevc_hrd_vbr", 1),
    ] {
        let s = stream(name);
        assert_eq!(output_ticks(s.codec, None, false, 1), Some(ticks));
        let of = |n| OutputPicture {
            ticks: Some(ticks),
            ..shown(n)
        };
        let out = regular(&s.times(), s.tick, true, of);
        assert!(out.clean(), "{name} : {:?}", out.faults);
    }
    let s = stream("h264_dpb_output_wrong");
    let of = |n| OutputPicture {
        ticks: Some(2),
        ..shown(n)
    };
    let out = regular(&s.times(), s.tick, true, of);
    // Un trou d'une image, puis deux images en même temps, dont la fausse.
    assert_eq!(out.faults.len(), 2, "{:?}", out.faults);
    assert!(out.faults.iter().all(|f| f.0 == "tim-hrd-output"));
    assert_eq!((out.faults[0].2, out.faults[1].2), (FRAME, -FRAME));
    assert!(out.faults.iter().any(|f| f.1 == 30));
}

/// Tableaux E-6 (H.264) et E.7 (HEVC).
#[test]
#[covers("HRD.OUTPUT.01")]
fn output_ticks_follow_pic_struct() {
    let avc = |s, field| output_ticks(Codec::H264, s, field, 1);
    assert_eq!((avc(None, false), avc(None, true)), (Some(2), Some(1)));
    let of: Vec<_> = (0..10).map(|s| avc(Some(s), false)).collect();
    let some = |v: &[u32]| -> Vec<_> { v.iter().map(|&n| Some(n)).collect() };
    let want = [some(&[2, 1, 1, 2, 2, 3, 3, 4, 6]), vec![None]].concat();
    assert_eq!(of, want);
    let hevc = |s| output_ticks(Codec::Hevc, s, false, 2);
    assert_eq!(hevc(None), Some(2));
    let of: Vec<_> = (0..14).map(|s| hevc(Some(s))).collect();
    let want = [some(&[2, 2, 2, 4, 4, 6, 6, 4, 6, 2, 2, 2, 2]), vec![None]].concat();
    assert_eq!(of, want);
    assert_eq!(output_ticks(Codec::Mpeg2, None, false, 1), None);
}

/// 3:2, images non montrées, images sorties en désordre, et raccords de séquences.
#[test]
#[covers("HRD.OUTPUT.01")]
fn output_chain_follows_the_shown_pictures() {
    let t = tick(1, 50);
    let u = |ticks: i128| ticks * 27_000_000 * HRD_UNITS / 50;
    let at = |k: usize, removal: i128, output: Option<i128>| HrdTimes {
        arrival: (0, 0),
        nominal: u(removal),
        removal: u(removal),
        output: output.map(u),
        vague: false,
        restarted: k == 0,
    };
    let list = |v: &[(i128, Option<i128>)]| -> Vec<HrdTimes> {
        v.iter().enumerate().map(|(k, a)| at(k, a.0, a.1)).collect()
    };
    let some = |v: &[(i128, i128)]| list(&v.iter().map(|a| (a.0, Some(a.1))).collect::<Vec<_>>());
    let of = |durations: &'static [u32]| {
        move |n: u32| OutputPicture {
            ticks: Some(durations[n as usize]),
            ..shown(n)
        }
    };
    // Sortie : 0 (3 ticks), 2 (2), 1 (3), 3.
    let times = some(&[(0, 4), (2, 9), (5, 7), (7, 12)]);
    assert!(regular(&times, t, true, of(&[3, 3, 2, 2])).clean());
    let out = regular(&times, t, true, of(&[2, 3, 2, 2]));
    assert_eq!(out.faults, [("tim-hrd-output", 2, SECOND / 50)]);
    // Image jamais montrée : hors de la suite.
    let times = some(&[(0, 4), (2, 5), (4, 6)]);
    let hide = |n: u32| OutputPicture {
        ticks: Some(2),
        shown: n != 1,
        ..shown(n)
    };
    assert!(regular(&times, t, true, hide).clean());
    // Durée ou sortie inconnue : l'intervalle n'est pas jugé, et c'est dit.
    let odd = |n: u32| OutputPicture {
        ticks: (n != 0).then_some(2),
        ..shown(n)
    };
    let out = regular(&some(&[(0, 4), (2, 5), (4, 7)]), t, true, odd);
    assert_eq!(out.faults, []);
    assert_eq!(out.unjudged, [(UnjudgedWhy::UnknownDuration, 1)]);
    let gap = list(&[(0, Some(4)), (2, None), (4, Some(9)), (6, Some(11))]);
    let out = regular(&gap, t, true, of(&[2, 2, 2, 2]));
    assert_eq!(out.faults, []);
    assert_eq!(out.unjudged, [(UnjudgedWhy::NoSchedule, 1)]);
    // Entre deux séquences : jugé seulement si la contrainte passe de l'une à l'autre.
    let times = some(&[(0, 4), (2, 6), (4, 10)]);
    let split = |n: u32| OutputPicture {
        ticks: Some(2),
        sequence: n / 2,
        ..shown(n)
    };
    assert!(regular(&times, t, false, split).clean());
    assert_eq!(regular(&times, t, true, split).faults.len(), 1);
    // `no_output_of_prior_pics_flag` : les images encore en attente ne sortent pas.
    let times = some(&[(0, 4), (2, 6), (4, 11), (6, 13)]);
    let drop = |n: u32| OutputPicture {
        ticks: Some(2),
        drops_prior: n == 2,
        ..shown(n)
    };
    assert!(regular(&times, t, true, drop).clean());
}

/// Les instants publiés sont arrondis : une cadence en 1001 n'en souffre pas.
#[test]
#[covers("HRD.OUTPUT.01")]
fn fractional_rates_are_regular() {
    for (num, den) in [(1001, 24_000), (1001, 30_000), (1001, 60_000), (1, 7)] {
        let t = tick(num, den);
        let out = regular(&steady(500, t), t, true, shown);
        assert!(out.clean(), "{num}/{den} : {:?}", out.faults.first());
    }
}

/// Une image dont la sortie est inconnue peut combler tout trou qui l'entoure.
#[test]
#[covers("HRD.OUTPUT.01")]
fn unknown_output_hides_the_gap_it_fills() {
    let u = |ticks: i128| ticks * 27_000_000 * HRD_UNITS / 50;
    let case = |list: &[(i128, Option<i128>)]| {
        let times: Vec<_> = (0..)
            .zip(list)
            .map(|(n, a)| HrdTimes {
                arrival: (0, 0),
                nominal: u(a.0),
                removal: u(a.0),
                output: a.1.map(u),
                vague: false,
                restarted: n == 0,
            })
            .collect();
        let two = |n| OutputPicture {
            ticks: Some(2),
            ..shown(n)
        };
        let out = regular(&times, tick(1, 50), true, two);
        assert_eq!(out.faults, [], "{list:?}");
        assert_eq!(out.unjudged.len(), 1);
    };
    // Trou entre deux images décodées avant elle, puis autour d'images décodées après.
    case(&[
        (0, Some(4)),
        (1, Some(10)),
        (2, Some(6)),
        (3, None),
        (7, Some(12)),
    ]);
    case(&[
        (0, Some(4)),
        (1, Some(12)),
        (2, None),
        (3, Some(6)),
        (4, Some(10)),
    ]);
}

/// Un retrait peut-être trop tardif ne clôt pas l'ordre de sortie : l'image 1 sort après les images 3 et 4.
#[test]
#[covers("HRD.OUTPUT.01")]
fn uncertain_removal_does_not_close_the_output_order() {
    let u = |ticks: i128| ticks * 27_000_000 * HRD_UNITS / 50;
    let times: Vec<_> = [
        (0, 0, 2, false),
        (1, 1, 8, false),
        (2, 8, 9, true),
        (3, 3, 4, false),
        (4, 4, 6, false),
    ]
    .into_iter()
    .map(|(nominal, removal, output, vague)| HrdTimes {
        arrival: (0, 0),
        nominal: u(nominal),
        removal: u(removal),
        output: Some(u(output)),
        vague,
        restarted: nominal == 0,
    })
    .collect();
    let two = |n| OutputPicture {
        ticks: Some(2),
        ..shown(n)
    };
    let out = regular(&times, tick(1, 50), true, two);
    assert_eq!(out.faults, []);
    assert_eq!(out.unjudged, [(UnjudgedWhy::UnknownSize, 2)]);
}

/// Sans SEI de timing, des PTS irréguliers ne disent rien du HRD.
#[test]
#[covers("HRD.OUTPUT.01")]
fn irregular_mp4_pts_no_error() {
    let packets = ffprobe_packets(&corpus_file("mp4_irregular_pts"));
    let mut pts: Vec<_> = packets.iter().map(|p| p.pts.unwrap()).collect();
    pts.sort_unstable();
    let mut steps: Vec<_> = pts.windows(2).map(|w| w[1] - w[0]).collect();
    steps.sort_unstable();
    assert_ne!(steps.first(), steps.last());
    let es = ffmpeg_es(&corpus_file("mp4_irregular_pts"));
    let mut out = Log::default();
    let mut m = Cpb::new(slow(1_000_000, false)).unwrap();
    let mut outputs = OutputRegularity::new(tick(1, 50), true);
    for (n, p) in (0..).zip(cut(Codec::H264, &es)) {
        let bits = p.len() as u64 * 8;
        let bare = HrdAu {
            removal_delay: None,
            output_delay: None,
            ..au(n, bits, 0)
        };
        if let Some(t) = m.push(&bare, &mut out) {
            outputs.push(&t, &shown(n), &mut out);
        }
    }
    m.finish(&mut out);
    assert_eq!(out.faults, []);
    assert_eq!(out.unjudged.len(), packets.len());
}

// ── CPB estimé ────────────────────────────────────────────────────────────────

/// Valeurs par défaut d'E.2.2 : `cpbBrNalFactor` × `MaxBR` et `MaxCPB`.
fn level(idc: u8) -> Option<(u64, u64)> {
    let l = ma_conform::tables::h264_limits(idc, false, 100)?;
    let f = u64::from(l.nal_factor);
    Some((f * u64::from(l.max_br), f * u64::from(l.max_cpb)))
}

fn high40() -> Assumptions {
    Assumptions::new(&[], level(40), true).unwrap()
}

#[test]
#[covers("BUF.EST.01")]
#[allow(non_snake_case)] // nom du plan : 30 Mbit/s, 37,5 Mbit
fn estimate_high40_30M_37500k() {
    let a = high40();
    let want = Assumptions {
        rate: 30_000_000,
        size: 37_500_000,
        declared: false,
        start_delay: SECOND,
    };
    assert_eq!(a, want);
    // Débit déclaré : le plus grand des tests l'emporte sur le niveau.
    let rate = |bit_rate, cpb_size| HrdRate {
        bit_rate,
        cpb_size,
        cbr: false,
    };
    let two = [rate(1_000_000, 500_000), rate(2_000_000, 500_000)];
    let a = Assumptions::new(&two, level(40), true).unwrap();
    assert_eq!((a.rate, a.size, a.declared), (2_000_000, 500_000, true));
    assert_eq!(a.start_delay, SECOND / 4);
}

#[test]
#[covers("BUF.EST.01")]
fn estimate_start_capped_1s() {
    // 1,25 s de buffer, mais 1 s d'attente : 30 Mbit au premier retrait, 37,5 Mbit au plus ensuite.
    let mut out = Log::default();
    let mut m = EstimatedCpb::new(high40());
    let start = 5 * SECOND;
    m.push(8_000_000, start, 0, &mut out);
    m.push(8_000_000, start + SECOND, 1, &mut out);
    let want = [
        (start - SECOND, 0),
        (start, 3_750_000),
        (start, 2_750_000),
        (start + SECOND, 4_687_500),
        (start + SECOND, 3_687_500),
    ];
    assert_eq!(out.estimated, want);
    assert!(out.clean());
}

/// Deux fois 30 Mbit au même instant : la seconde image demande une seconde de plus.
#[test]
#[covers("BUF.EST.01")]
fn estimate_underflow_is_info() {
    let mut out = Log::default();
    let mut m = EstimatedCpb::new(high40());
    m.push(30_000_000, 0, 0, &mut out);
    assert!(out.clean());
    m.push(3_000_000, FRAME, 1, &mut out);
    // 1,2 Mbit entrés en 40 ms ; il en manque 1,8, soit 60 ms.
    assert_eq!(out.faults, [("buf-estimated-underflow", 1, 60 * MS)]);
    // Ce qui manque est encore à recevoir : 40 ms plus tard, il en reste 0,6 Mbit, et la suite attend.
    m.push(3_000_000, 2 * FRAME, 2, &mut out);
    assert_eq!(out.faults[1], ("buf-estimated-underflow", 2, 120 * MS));
    assert!(out.estimated.iter().all(|l| l.1 <= 4_687_500));
    let rule = &messages::ESTIMATED_UNDERFLOW;
    assert_eq!(rule.severity, Severity::Info);
    let m = messages::estimated_message(&episode(rule, 1, 60 * MS), &high40(), Codec::H264);
    assert_eq!(m.severity, Severity::Info);
    let of: BTreeMap<_, _> = m.params.into_iter().collect();
    assert_eq!(
        (&of["rate"], &of["size"]),
        (&Param::UInt(30_000_000), &Param::UInt(37_500_000))
    );
    assert_eq!(
        (&of["source"], &of["worst"]),
        (&Param::Text("level".into()), &Param::UInt(60))
    );
}

/// Les horodatages sont tronqués à 90 kHz : un manque de moins de [`STAMP_TOLERANCE`] n'en est pas un.
#[test]
#[covers("BUF.EST.01")]
fn estimate_allows_for_rounded_stamps() {
    let a = Assumptions {
        rate: 27_000_000,
        size: 27_000_000,
        declared: true,
        start_delay: SECOND,
    };
    let of = |bits| {
        let mut out = Log::default();
        EstimatedCpb::new(a).push(bits, 0, 0, &mut out);
        out.faults.len()
    };
    let most = 27_000_000 + u64::from(STAMP_TOLERANCE);
    assert_eq!((of(most), of(most + 1)), (0, 1));
}

#[test]
#[covers("BUF.EST.01")]
fn estimate_never_overflows() {
    for seed in 0..10_000 {
        let r = &mut Rng::new(seed);
        let rate = r.pick(&[1, 64_000, 30_000_000, u64::MAX]);
        let size = r.pick(&[1, 175_000, 37_500_000, u64::MAX]);
        let a = Assumptions::new(&[], Some((rate, size)), true).unwrap();
        assert!((0..=SECOND).contains(&a.start_delay));
        let mut m = EstimatedCpb::new(a);
        let mut out = Log::default();
        let mut t = r.pick(&[0, i64::MIN, -SECOND]);
        for n in 0..30 {
            let bits = if r.one_in(9) {
                r.pick(&[0, u64::MAX])
            } else {
                r.below(2 * size.min(1 << 40) + 1)
            };
            t = match r.below(12) {
                0 => t.saturating_sub(SECOND),
                1 => r.pick(&[i64::MIN, i64::MAX, 0]),
                _ => t.saturating_add(i64::try_from(r.below(2_000_000)).unwrap()),
            };
            m.push(bits, t, n, &mut out);
            if r.one_in(9) {
                m = EstimatedCpb::restore(&m.save()).unwrap();
            }
        }
        let most = size.div_ceil(8);
        assert!(out.estimated.iter().all(|l| l.1 <= most), "{seed}");
        assert!(out.faults.iter().all(|f| f.0 == "buf-estimated-underflow"));
    }
}

/// Un instant qui recule : nouvelle attente, sans accuser le flux.
#[test]
#[covers("BUF.EST.01")]
fn estimate_restarts_when_time_goes_back() {
    let mut out = Log::default();
    let mut m = EstimatedCpb::new(high40());
    m.push(30_000_000, 10 * SECOND, 0, &mut out);
    m.push(30_000_000, 0, 1, &mut out);
    assert_eq!(out.faults, []);
    assert_eq!(out.unjudged, [(UnjudgedWhy::ClockBreak, 1)]);
}

#[test]
#[covers("BUF.EST.01")]
fn unknown_level_no_curve() {
    let new = |level, dated| Assumptions::new(&[], level, dated).err();
    assert_eq!(level(99), None);
    assert_eq!(new(level(99), true), Some(NoModel::UnknownLevel));
    assert_eq!(new(level(40), false), Some(NoModel::UnknownRate));
    assert_eq!(new(Some((0, 1)), true), Some(NoModel::LevelLimit));
    assert_eq!(new(Some((1, 0)), true), Some(NoModel::LevelLimit));
    // Un HRD nul ne déclare rien : le niveau sert.
    let nothing = HrdRate {
        bit_rate: 0,
        cpb_size: 0,
        cbr: false,
    };
    let a = Assumptions::new(&[nothing], level(40), true).unwrap();
    assert!(!a.declared);
}

// ── Messages ──────────────────────────────────────────────────────────────────

fn episode(rule: &'static EpisodeRule, worst_idx: u32, worst: i64) -> Episode {
    Episode {
        rule,
        segment: 0,
        first_idx: worst_idx,
        last_idx: worst_idx + 2,
        start: AxisTime(0),
        end: AxisTime(80 * MS),
        worst,
        worst_idx,
        count: 2,
    }
}

#[test]
fn every_message_gives_its_declared_params() {
    let p = slow(9_000, true);
    let codec = Codec::Hevc;
    let mut all: Vec<_> = CPB_RULES
        .iter()
        .map(|r| (*r, messages::cpb_message(&episode(r, 1, 1), &p, codec)))
        .collect();
    for r in [&messages::HRD_DTS, &messages::HRD_PTS] {
        all.push((r, messages::stamp_message(&episode(r, 1, 1), 0, codec)));
    }
    let r = &messages::HRD_OUTPUT;
    all.push((r, messages::output_message(&episode(r, 1, -1), codec)));
    let r = &messages::ESTIMATED_UNDERFLOW;
    all.push((
        r,
        messages::estimated_message(&episode(r, 1, 1), &high40(), codec),
    ));
    all.push((&messages::NO_HRD, messages::no_hrd(MissingHrd::Hrd, codec)));
    all.push((
        &messages::HRD_NO_SEI,
        messages::no_hrd(MissingHrd::Sei, codec),
    ));
    for (rule, m) in all {
        let given: Vec<_> = m.params.iter().map(|p| p.0).collect();
        assert_eq!(given, rule.def.params, "{}", rule.def.id);
        assert_eq!((m.severity, m.sub_family), (rule.severity, rule.sub));
    }
}

#[test]
#[covers("HRD.CPB.01")]
fn cpb_messages_name_the_test_and_the_value() {
    let p = CpbParams {
        test: HrdTest {
            nal: false,
            index: 2,
        },
        ..slow(9_001, true)
    };
    let of = |rule, worst| -> BTreeMap<_, _> {
        let m = messages::cpb_message(&episode(rule, 1, worst), &p, Codec::Hevc);
        m.params.into_iter().collect()
    };
    let text = |t: &str| Param::Text(t.into());
    let m = of(&messages::CPB_INITIAL_DELAY, -90);
    assert_eq!((&m["hrd"], &m["index"]), (&text("vcl"), &Param::UInt(2)));
    assert_eq!((&m["side"], &m["worst"]), (&text("short"), &Param::UInt(1)));
    assert_eq!(
        (&m["frac"], &m["clause"]),
        (&text("000"), &text("H.265 §C.4"))
    );
    // 9 001 bits à 90 000 bit/s : 100,011 ms.
    let m = of(&messages::CPB_INITIAL_RANGE, 9_002);
    assert_eq!((&m["kind"], &m["max"]), (&text("long"), &Param::UInt(100)));
    assert_eq!((&m["max_frac"], &m["frac"]), (&text("011"), &text("023")));
    assert_eq!(of(&messages::CPB_INITIAL_RANGE, 0)["kind"], text("zero"));
}

#[test]
#[covers("RPT.HINT.01", "I18N.KEYS.01")]
fn every_hrd_rule_has_hint_in_both_languages() {
    let locales = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
    let rules: Vec<_> = CPB_RULES
        .into_iter()
        .chain([
            &messages::HRD_DTS,
            &messages::HRD_PTS,
            &messages::HRD_OUTPUT,
            &messages::ESTIMATED_UNDERFLOW,
            &messages::NO_HRD,
            &messages::HRD_NO_SEI,
            &UNJUDGED,
        ])
        .collect();
    let defs: Vec<_> = rules.iter().map(|r| r.def).collect();
    let missing = ma_testkit::check_catalog(&defs, &locales);
    assert_eq!(missing, Vec::<String>::new());
    for lang in ["fr", "en"] {
        let entries = ma_testkit::read_entries(&locales.join(lang).join("engine.ftl")).unwrap();
        for rule in &rules {
            assert_eq!(rule.hint, format!("{}-hint", rule.def.id));
            let hint = entries.iter().find(|e| e.id == rule.hint);
            let hint = hint.unwrap_or_else(|| panic!("{} absente en {lang}", rule.hint));
            assert!(!hint.text.is_empty() && hint.vars.is_empty(), "{}", hint.id);
        }
    }
}
