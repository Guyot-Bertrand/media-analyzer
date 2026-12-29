//! T-STD : comparé, octet par octet, à une simulation naïve sur des multiplexages aléatoires, et à des
//! valeurs calculées à la main.
//!
//! À la main : à 36 Mb/s, TB rend un octet tous les 6 ticks ; à 24 Mb/s, MB tous les 9 ticks.

mod naive;

use std::collections::BTreeMap;
use std::path::Path;

use ma_buffer::messages::{self, RULES, UNJUDGED, message};
use ma_buffer::{
    Au, AvcLimits, Buf, Entry, HevcLimits, MAX_WAITING, Mpeg2Limits, NoModel, Sink, Tolerance,
    Transfer, Tstd, TstdParams,
};
use ma_core::facts::HrdRate;
use ma_core::{AxisTime, Codec, Episode, EpisodeRule, Param, Severity, UnjudgedWhy};
use ma_trace::covers;
use naive::{Fault, Flow};

const SECOND: i64 = 27_000_000;
const MS: i64 = SECOND / 1000;

#[derive(Debug, Default, PartialEq)]
struct Log {
    tb: Vec<(i64, u64)>,
    mb: Vec<(i64, u64)>,
    eb: Vec<(i64, u64)>,
    faults: Vec<Fault>,
    /// Périodes où MB n'est pas vide : (début, durée la plus longue annoncée).
    busy: Vec<(i64, i64)>,
    unjudged: Vec<UnjudgedWhy>,
    /// TB, MB et EB au retrait de chaque image.
    held: BTreeMap<u32, [Option<u64>; 3]>,
}

impl Sink for Log {
    fn held(&mut self, buf: Buf, decode_idx: u32, bytes: Option<u64>) {
        let at = [Buf::Tb, Buf::Mb, Buf::Eb].iter().position(|b| *b == buf);
        self.held.entry(decode_idx).or_default()[at.unwrap()] = bytes;
    }

    fn level(&mut self, buf: Buf, t: i64, bytes: u64) {
        match buf {
            Buf::Tb => self.tb.push((t, bytes)),
            Buf::Mb => self.mb.push((t, bytes)),
            Buf::Eb => self.eb.push((t, bytes)),
            _ => panic!("buffer d'un autre modèle"),
        }
    }

    fn fault(&mut self, rule: &'static EpisodeRule, decode_idx: u32, t: i64, value: i64) {
        if rule.def.id != "buf-mb-not-empty" {
            self.faults.push((rule.def.id, decode_idx, value));
            return;
        }
        let start = t - value;
        match self.busy.last_mut() {
            Some(b) if (b.0 - start).abs() <= 1 => b.1 = b.1.max(value),
            _ => self.busy.push((start, value)),
        }
    }

    fn unjudged(&mut self, why: UnjudgedWhy, _: u32, _: i64) {
        self.unjudged.push(why);
    }
}

impl Log {
    fn result(mut self) -> naive::Result {
        assert_eq!(self.unjudged, []);
        for b in &self.busy {
            self.faults.push(("buf-mb-not-empty", 0, b.1));
        }
        self.faults.sort_unstable();
        self.mb.sort_unstable();
        naive::Result {
            tb: self.tb,
            mb: self.mb,
            eb: self.eb,
            faults: self.faults,
            held: Vec::new(),
        }
    }

    fn ids(&self) -> Vec<&'static str> {
        self.faults.iter().map(|f| f.0).collect()
    }
}

/// Simulation, en passant par une sauvegarde à chaque paquet dont `cut` dit vrai.
fn run_cut(p: TstdParams, flow: &Flow, cut: impl Fn(usize) -> bool) -> Log {
    let mut out = Log::default();
    let mut m = Tstd::new(p);
    for w in &flow.schedule {
        m.schedule(w.0, w.1, w.2, w.3);
    }
    let mut aus = flow.aus.iter().peekable();
    for (n, e) in flow.packets.iter().enumerate() {
        m.packet(e, &mut out);
        while let Some((_, au)) = aus.next_if(|a| a.0 == n) {
            m.access_unit(au, &mut out);
        }
        if cut(n) {
            m = Tstd::restore(&m.save()).expect("état relu");
        }
    }
    m.finish(&mut out);
    out
}

fn run(p: TstdParams, flow: &Flow) -> Log {
    run_cut(p, flow, |_| false)
}

fn leak(rx: u64, rbx: u64, mb: u64, eb: u64) -> TstdParams {
    TstdParams {
        tb_bytes: 512,
        rx,
        mb_bytes: mb,
        eb_bytes: eb,
        transfer: Transfer::Leak { rbx },
        max_delay: 10 * SECOND,
        mb_must_empty: false,
        low_delay: false,
        tolerance: Tolerance::NONE,
    }
}

/// 36 Mb/s et 24 Mb/s, buffers larges.
fn plain() -> TstdParams {
    leak(36_000_000, 24_000_000, 100_000, 1_000_000)
}

/// Paquet de 184 octets de charge, reçu en `t1 - t0`.
fn full(t0: i64, t1: i64, decode_idx: u32) -> Entry {
    Entry {
        t0,
        t1,
        bytes: 188,
        pes_header: 0,
        payload: 184,
        duplicate: false,
        decode_idx,
        judged: true,
    }
}

/// Paquet sans charge utile.
fn empty(t0: i64) -> Entry {
    Entry {
        payload: 0,
        ..full(t0, t0 + 374, 0)
    }
}

fn au(decode_idx: u32, payload_end: u64, removal: i64) -> Au {
    Au {
        decode_idx,
        payload_end,
        removal,
        judged: true,
        on_time: true,
        maybe_still: false,
    }
}

// ── Multiplexages aléatoires ──────────────────────────────────────────────────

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

    fn time(&mut self, to: i64) -> i64 {
        i64::try_from(self.below(to.unsigned_abs() + 1)).unwrap()
    }

    fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }

    fn pick(&mut self, of: &[u64]) -> u64 {
        of[usize::try_from(self.below(of.len() as u64)).unwrap()]
    }
}

/// Durée de `bytes` octets à `rate`, en ticks.
fn span(bytes: u64, rate: u64) -> i64 {
    i64::try_from(bytes * 216_000_000 / rate).unwrap()
}

/// EB à partir duquel le flux tiré est calme : la plupart sont conformes.
const CALM: u64 = 20_000;

/// Flux d'une soixantaine de paquets ; serré par rapport aux buffers, sauf s'il est calme.
#[allow(clippy::many_single_char_names)]
fn random_flow(r: &mut Rng, p: &TstdParams) -> Flow {
    let mut flow = Flow::default();
    let mut t = i64::try_from(r.below(1 << 40)).unwrap();
    let calm = p.eb_bytes >= CALM;
    let transport = p.rx * if calm { r.range(4, 11) } else { r.range(8, 60) } / 10;
    // Débit moyen, en dixièmes de Rx.
    let load = if calm { r.range(3, 7) } else { r.range(3, 13) };
    let hold = span(p.eb_bytes, p.rx) / 2 + 1;
    let mut payload = 0_u64;
    let mut first = 0_u64;
    let mut decode_idx = 0;
    while flow.packets.len() < 60 {
        let size = r.range(1, 14);
        let mut start = t;
        for n in 0..size {
            let duration = span(188, transport);
            let header = match (n, r.below(8)) {
                (0, 0) => 184,
                (0, _) => r.range(9, 19),
                _ => 0,
            };
            let room = 184 - header;
            let used = if r.one_in(5) { r.below(room + 1) } else { room };
            let e = Entry {
                t0: t,
                t1: t + duration,
                bytes: 188,
                pes_header: u16::try_from(header).unwrap(),
                payload: u16::try_from(used).unwrap(),
                duplicate: false,
                decode_idx,
                judged: true,
            };
            flow.packets.push(e);
            payload += used;
            t += duration + 1;
            if r.one_in(12) {
                let again = Entry {
                    t0: t,
                    t1: t + duration,
                    duplicate: true,
                    ..e
                };
                flow.packets.push(again);
                t += duration + 1;
            }
            // Rafale, ou trou qui ramène au débit moyen.
            if r.one_in(3) {
                let due = span(188 * (n + 1) * 10, p.rx * load);
                t = t.max(start + due) + r.time(duration);
            }
            if r.one_in(40) {
                start = t;
                t += r.time(hold);
            }
        }
        if payload == first {
            continue;
        }
        let at = flow.packets.len() - 1;
        let last = flow.packets[at];
        // Parfois deux images finissent dans le même paquet.
        let ends = if r.one_in(6) && payload > first + 1 {
            vec![payload - 1, payload]
        } else {
            vec![payload]
        };
        for end in ends {
            let removal = if calm {
                last.t1 + span(8000, p.rx) + r.time(hold)
            } else {
                last.t1 - span(100, p.rx) + r.time(2 * hold)
            };
            let a = Au {
                judged: !r.one_in(15),
                on_time: removal >= last.t1,
                ..au(decode_idx, end - 1, removal)
            };
            flow.aus.push((at, a));
            if p.transfer == Transfer::Schedule {
                let n = i64::try_from(end - first).unwrap();
                let t0 = if calm {
                    last.t1 + span(700, p.rx)
                } else {
                    start + r.time(span(1200, p.rx)) - span(20, p.rx)
                };
                flow.schedule
                    .push((first, end - 1, t0, t0 + n * r.time(2 * span(1, p.rx))));
            }
            first = end;
            decode_idx += 1;
        }
    }
    flow
}

/// 1 000 tirages égaux à la simulation naïve ; rend le nombre de tirages où chaque règle est levée,
/// et de ceux où aucune ne l'est.
fn compare(kind: u64, params: impl Fn(&mut Rng) -> TstdParams) -> BTreeMap<&'static str, u32> {
    let mut seen = BTreeMap::new();
    let mut exact = (0, 0);
    for seed in 0..1000 {
        let mut r = Rng::new(kind * 1_000_000 + seed);
        let p = params(&mut r);
        let flow = random_flow(&mut r, &p);
        let mut want = naive::simulate(&p, &flow);
        let log = run(p, &flow);
        let mut known = 0;
        for (idx, levels) in &want.held {
            let got = log.held.get(idx).copied().unwrap_or_default();
            known += usize::from(got.iter().all(Option::is_some));
            for (g, w) in got.iter().zip(levels) {
                assert!(
                    g.is_none_or(|g| g == *w),
                    "tirage {seed} image {idx} : {got:?} {levels:?}"
                );
            }
        }
        exact = (exact.0 + known, exact.1 + want.held.len());
        let others = log
            .held
            .iter()
            .filter(|h| want.held.iter().all(|w| w.0 != *h.0));
        assert!(
            others.into_iter().all(|h| *h.1 == [None; 3]),
            "tirage {seed}"
        );
        want.held.clear();
        let got = log.result();
        assert!(
            got == want,
            "tirage {seed} : {p:?}\n{:?}\n{:?}\n{:?}",
            first_gap(&got, &want),
            got.faults,
            want.faults
        );
        let mut ids: Vec<_> = got.faults.iter().map(|f| f.0).collect();
        ids.dedup();
        if ids.is_empty() {
            ids.push("none");
        }
        for id in ids {
            *seen.entry(id).or_default() += 1;
        }
    }
    assert!(exact.1 > 1000 && exact.0 == exact.1, "{exact:?}");
    seen
}

type Point = (i64, u64);

/// Premier écart entre deux courbes : (courbe, rang, obtenu, voulu).
fn first_gap(
    a: &naive::Result,
    b: &naive::Result,
) -> Option<(&'static str, usize, Option<Point>, Option<Point>)> {
    [
        ("tb", &a.tb, &b.tb),
        ("mb", &a.mb, &b.mb),
        ("eb", &a.eb, &b.eb),
    ]
    .into_iter()
    .find_map(|(name, a, b)| {
        let n = (0..a.len().max(b.len())).find(|&n| a.get(n) != b.get(n))?;
        Some((name, n, a.get(n).copied(), b.get(n).copied()))
    })
}

/// Chaque règle attendue est levée dans plusieurs tirages, et plusieurs n'en lèvent aucune.
fn varied(seen: &BTreeMap<&'static str, u32>, rules: &[&str]) {
    for id in rules.iter().chain(&["none"]) {
        assert!(seen.get(id).is_some_and(|&n| n >= 10), "{id} : {seen:?}");
    }
}

fn small(r: &mut Rng, rates: &[(u64, u64)]) -> TstdParams {
    let (rx, rbx) = rates[usize::try_from(r.below(rates.len() as u64)).unwrap()];
    let tolerance = match r.below(4) {
        0 | 1 => Tolerance::NONE,
        2 => Tolerance::STREAM,
        _ => Tolerance {
            late: u32::try_from(r.below(2000)).unwrap(),
            delay: u32::try_from(r.below(50)).unwrap(),
            span: u32::try_from(r.below(100)).unwrap(),
        },
    };
    if r.one_in(4) {
        return TstdParams {
            tolerance,
            ..leak(rx, rbx, r.range(9000, 15_000), r.range(CALM, 2 * CALM))
        };
    }
    TstdParams {
        tolerance,
        low_delay: r.one_in(8),
        max_delay: if r.one_in(2) {
            10 * SECOND
        } else {
            SECOND / 2000
        },
        ..leak(rx, rbx, r.range(200, 3000), r.range(1000, 9000))
    }
}

const LEAK_FAULTS: [&str; 5] = [
    "buf-tb-overflow",
    "buf-mb-overflow",
    "buf-eb-underflow",
    "buf-au-too-large",
    "buf-delay",
];

#[test]
#[covers("TSTD.MODEL.01")]
fn equals_naive_h264() {
    // High 4.0 sans HRD, HRD déclaré à 10 Mb/s, HRD plus lent que le niveau.
    let rates = [
        (36_000_000, 24_000_000),
        (12_000_000, 24_000_000),
        (1_234_560, 2_400_000),
    ];
    varied(&compare(1, |r| small(r, &rates)), &LEAK_FAULTS);
}

#[test]
#[covers("TSTD.MODEL.01")]
fn equals_naive_hevc() {
    // Main 4.1, et deux débits d'un octet en moins d'un tick (High tier).
    let rates = [
        (22_000_000, 22_000_000),
        (13_200_000, 13_200_000),
        (264_000_000, 240_000_000),
    ];
    varied(&compare(2, |r| small(r, &rates)), &LEAK_FAULTS);
}

#[test]
#[covers("TSTD.MODEL.01", "TSTD.OVER.01")]
fn equals_naive_mpeg2_leak() {
    // Main et High ; les débits de quelques kb/s étalent un flux sur des secondes.
    let rates = [
        (18_000_000, 15_000_000),
        (96_000_000, 21_000_000),
        (18_000, 15_000),
        (9_000, 5_000),
    ];
    let seen = compare(3, |r| TstdParams {
        mb_must_empty: true,
        ..small(r, &rates)
    });
    varied(&seen, &LEAK_FAULTS);
    varied(&seen, &["buf-tb-not-empty", "buf-mb-not-empty"]);
}

const SCHEDULE_FAULTS: [&str; 5] = [
    "buf-tb-overflow",
    "buf-mb-overflow",
    "buf-mb-underflow",
    "buf-eb-overflow",
    "buf-eb-underflow",
];

#[test]
#[covers("TSTD.MODEL.01")]
fn equals_naive_mpeg2_vbv_delay() {
    let seen = compare(4, |r| TstdParams {
        transfer: Transfer::Schedule,
        ..small(r, &[(18_000_000, 1), (96_000_000, 1)])
    });
    varied(&seen, &SCHEDULE_FAULTS);
}

#[test]
#[covers("TSTD.MODEL.01")]
fn equals_naive_hrd_schedule() {
    let seen = compare(5, |r| TstdParams {
        transfer: Transfer::Schedule,
        ..small(r, &[(12_000_000, 1), (6_600_000, 1), (300_000_000, 1)])
    });
    varied(&seen, &SCHEDULE_FAULTS);
}

/// Un flux sans faute, dont des paquets et des images sont mal datés et donnés comme tels : personne n'est
/// accusé.
#[test]
#[covers("TSTD.MODEL.01", "TSTD.EB.01", "TSTD.OVER.01")]
fn doubt_never_accuses_a_clean_stream() {
    let mut clean = [0; 2];
    for seed in 0..4000 {
        let mut r = Rng::new(8_000_000 + seed);
        let mut p = small(&mut r, &[(18_000_000, 15_000_000), (18_000, 15_000)]);
        let schedule = r.one_in(2);
        if schedule {
            p.transfer = Transfer::Schedule;
        }
        p.mb_must_empty = !schedule;
        let mut flow = random_flow(&mut r, &p);
        if !run(p, &flow).result().faults.is_empty() {
            continue;
        }
        clean[usize::from(schedule)] += 1;
        for n in 1..flow.packets.len() - 1 {
            if r.one_in(10) {
                let (from, to) = (flow.packets[n - 1].t1, flow.packets[n + 1].t0);
                let e = &mut flow.packets[n];
                e.t0 = from + r.time(to - from);
                e.t1 = e.t0 + r.time(to - e.t0);
                e.judged = false;
            }
        }
        for (_, a) in &mut flow.aus {
            if r.one_in(8) {
                a.judged = false;
                a.removal += r.time(20 * SECOND) - 5 * SECOND;
            }
        }
        let log = run(p, &flow);
        assert_eq!(log.result().faults, [], "tirage {seed} : {p:?}");
    }
    assert!(clean.iter().all(|&n| n > 100), "{clean:?}");
}

#[test]
#[covers("TSTD.MODEL.01")]
fn save_restore_same_result() {
    for seed in 0..200 {
        let mut r = Rng::new(9_000_000 + seed);
        let mut p = small(&mut r, &[(18_000_000, 15_000_000), (18_000, 15_000)]);
        if r.one_in(2) {
            p.transfer = Transfer::Schedule;
        }
        p.mb_must_empty = r.one_in(2) && p.transfer != Transfer::Schedule;
        let flow = random_flow(&mut r, &p);
        let whole = run(p, &flow).result();
        assert_eq!(run_cut(p, &flow, |_| true).result(), whole, "{seed}");
        assert_eq!(run_cut(p, &flow, |n| n % 7 == 3).result(), whole, "{seed}");
    }
}

/// Un état abîmé est refusé, ou au pire repris : jamais de panique.
#[test]
#[covers("BUF.ROBUST.01")]
fn damaged_state_is_refused() {
    let mut r = Rng::new(77);
    let p = plain();
    let flow = random_flow(&mut r, &p);
    let mut m = Tstd::new(p);
    let mut out = Log::default();
    for e in &flow.packets[..50] {
        m.packet(e, &mut out);
    }
    let state = m.save();
    assert!(state.len() < 64 * 1024, "{}", state.len());
    for n in 0..state.len() {
        assert!(Tstd::restore(&state[..n]).is_none());
        let mut bad = state.clone();
        bad[n] ^= 1 << r.below(8);
        assert!(Tstd::restore(&bad).is_none(), "octet {n}");
    }
}

// ── Paramètres ────────────────────────────────────────────────────────────────

/// High 4.0 : `MaxBR` 20 000, `MaxCPB` 25 000, débit par défaut 1 500 × `MaxBR`.
const HIGH40: AvcLimits = AvcLimits {
    max_br: 20_000,
    max_cpb: 25_000,
    bit_rate: 30_000_000,
    cpb_size: None,
    hrd_managed: false,
    low_delay: false,
    still: false,
};

#[test]
#[covers("TSTD.MODEL.01")]
fn params_high40_without_hrd() {
    let p = TstdParams::avc(&HIGH40).unwrap();
    assert_eq!(
        p,
        TstdParams {
            tb_bytes: 512,
            rx: 36_000_000,
            mb_bytes: 128_000 / 8,
            eb_bytes: 30_000_000 / 8,
            transfer: Transfer::Leak { rbx: 24_000_000 },
            max_delay: 10 * SECOND,
            mb_must_empty: false,
            low_delay: false,
            tolerance: Tolerance::STREAM,
        }
    );
}

#[test]
#[covers("TSTD.MODEL.01", "TSTD.DELAY.01")]
fn params_follow_the_hrd_and_the_level() {
    // CPB déclaré de 10 Mbit : la différence va à MB.
    let declared = AvcLimits {
        bit_rate: 8_000_000,
        cpb_size: Some(10_000_000),
        hrd_managed: true,
        ..HIGH40
    };
    let p = TstdParams::avc(&declared).unwrap();
    assert_eq!((p.rx, p.eb_bytes), (9_600_000, 1_250_000));
    assert_eq!(p.mb_bytes, 16_000 + 20_000_000 / 8);
    assert_eq!(p.transfer, Transfer::Schedule);
    // Niveau 1 : 1 200 × 64 = 76,8 kb/s ; l'excédent se compte sur 2 Mb/s.
    let p = TstdParams::avc(&AvcLimits {
        max_br: 64,
        max_cpb: 175,
        bit_rate: 76_800,
        still: true,
        ..HIGH40
    })
    .unwrap();
    // 2 Mb/s × 2/375 = 10 666,7 bits, soit 1 334 octets.
    assert_eq!((p.mb_bytes, p.eb_bytes), (1334, 26_250));
    assert_eq!(p.transfer, Transfer::Leak { rbx: 76_800 });
    assert_eq!(p.max_delay, 60 * SECOND);

    // HEVC Main 4.1 : 20 000 × 1 100 et 1 000, sans HRD.
    let main41 = HevcLimits {
        nal_rate: 22_000_000,
        vcl_rate: 20_000_000,
        nal_cpb: 22_000_000,
        default_rate: 22_000_000,
        cpbs: &[],
        target: None,
        hrd_managed: false,
        low_delay: true,
        still: false,
    };
    let p = TstdParams::hevc(&main41).unwrap();
    assert_eq!((p.rx, p.eb_bytes), (24_200_000, 2_750_000));
    // 22 Mb/s × 2/375 = 117 333,3 bits.
    assert_eq!(p.mb_bytes, 14_667);
    assert_eq!(p.transfer, Transfer::Leak { rbx: 22_000_000 });
    assert!(p.low_delay && !p.mb_must_empty && p.max_delay == 10 * SECOND);
    assert_eq!(p.tolerance, Tolerance::STREAM);

    // MPEG-2 Main@Main, puis Main@High.
    let main = Mpeg2Limits {
        max_rate: 15_000_000,
        max_vbv: 1_835_008,
        vbv_size: 1_835_008,
        declared_rate: 6_000_000,
        high: false,
        vbv_delay: false,
        low_delay: false,
        still: false,
    };
    let p = TstdParams::mpeg2(&main).unwrap();
    assert_eq!(
        (p.rx, p.mb_bytes, p.eb_bytes),
        (18_000_000, 10_000, 229_376)
    );
    assert_eq!(p.transfer, Transfer::Leak { rbx: 15_000_000 });
    assert!(p.mb_must_empty && p.max_delay == SECOND);
    assert_eq!(p.tolerance, Tolerance::STREAM);
    let half = Mpeg2Limits {
        vbv_size: 917_504,
        ..main
    };
    assert_eq!(TstdParams::mpeg2(&half).unwrap().mb_bytes, 10_000 + 114_688);
    for (declared_rate, rbx) in [(20_000_000, 21_000_000), (79_000_000, 80_000_000)] {
        let high = Mpeg2Limits {
            max_rate: 80_000_000,
            max_vbv: 9_781_248,
            declared_rate,
            high: true,
            ..half
        };
        let p = TstdParams::mpeg2(&high).unwrap();
        // 80 Mb/s × 2/375 = 426 666,7 bits, sans la part de VBV inutilisée.
        assert_eq!((p.mb_bytes, p.eb_bytes), (53_334, 114_688));
        assert_eq!(p.transfer, Transfer::Leak { rbx });
    }
    let p = TstdParams::mpeg2(&Mpeg2Limits {
        vbv_delay: true,
        ..main
    })
    .unwrap();
    assert!(p.transfer == Transfer::Schedule && !p.mb_must_empty);
}

/// HEVC : §2.6.98 ne fixe le CPB suivi qu'en méthode HRD ; par fuite, entre plusieurs, rien à juger.
#[test]
#[covers("TSTD.MODEL.01")]
fn hevc_schedule_index_is_only_known_with_the_hrd_method() {
    let cpb = |mbit: u64| HrdRate {
        bit_rate: mbit * 1_000_000,
        cpb_size: mbit * 1_000_000,
        cbr: false,
    };
    let two = [cpb(10), cpb(20)];
    let params = |cpbs, target, hrd_managed| {
        TstdParams::hevc(&HevcLimits {
            nal_rate: 22_000_000,
            vcl_rate: 20_000_000,
            nal_cpb: 22_000_000,
            default_rate: 22_000_000,
            cpbs,
            target,
            hrd_managed,
            low_delay: false,
            still: false,
        })
        .map(|p| (p.rx, p.eb_bytes))
    };
    let (small, large) = ((11_000_000, 1_250_000), (22_000_000, 2_500_000));
    assert_eq!(params(&two, Some(1), true), Ok(large));
    assert_eq!(params(&two, None, true), Ok(small));
    assert_eq!(params(&two, Some(2), true), Err(NoModel::UnknownSchedule));
    assert_eq!(params(&two[..1], None, false), Ok(small));
    assert_eq!(params(&two, None, false), Err(NoModel::SeveralCpbs));
    assert_eq!(params(&two, Some(1), false), Err(NoModel::SeveralCpbs));
}

/// Un débit déclaré sans rapport avec le niveau n'est pas un débit.
#[test]
#[covers("BUF.ROBUST.01")]
fn absurd_rate_gives_no_model() {
    let avc = |bit_rate| TstdParams::avc(&AvcLimits { bit_rate, ..HIGH40 });
    let hevc = |bit_rate| {
        TstdParams::hevc(&HevcLimits {
            nal_rate: 24_000_000,
            vcl_rate: 20_000_000,
            nal_cpb: 24_000_000,
            default_rate: 24_000_000,
            cpbs: &[HrdRate {
                bit_rate,
                cpb_size: 1_000_000,
                cbr: false,
            }],
            target: None,
            hrd_managed: true,
            low_delay: false,
            still: false,
        })
    };
    // Dix fois 24 Mb/s.
    assert!(avc(240_000_000).is_ok() && hevc(240_000_000).is_ok());
    for rate in [240_000_001, 1 << 53, u64::MAX] {
        assert_eq!(avc(rate), Err(NoModel::RateTooHigh));
        assert_eq!(hevc(rate), Err(NoModel::RateTooHigh));
    }
}

/// Un buffer déclaré plus grand que celui du niveau : la taille de MB n'a plus de sens, rien à juger.
#[test]
#[covers("BUF.ROBUST.01")]
fn sizes_beyond_the_level_give_no_model() {
    for cpb_size in [30_000_001, u64::MAX] {
        let l = AvcLimits {
            cpb_size: Some(cpb_size),
            ..HIGH40
        };
        assert_eq!(TstdParams::avc(&l), Err(NoModel::BufferTooLarge));
    }
    let all = u64::MAX;
    let huge = AvcLimits {
        max_br: all,
        max_cpb: all,
        bit_rate: all,
        cpb_size: Some(all),
        ..HIGH40
    };
    assert_eq!(TstdParams::avc(&huge), Err(NoModel::LevelLimit));
    let avc = |edit: fn(&mut AvcLimits)| {
        let mut l = HIGH40;
        edit(&mut l);
        TstdParams::avc(&l)
    };
    assert_eq!(avc(|l| l.max_br = 0), Err(NoModel::LevelLimit));
    assert_eq!(avc(|l| l.max_cpb = 0), Err(NoModel::LevelLimit));
    assert_eq!(avc(|l| l.bit_rate = 0), Err(NoModel::NothingDeclared));
    assert_eq!(avc(|l| l.cpb_size = Some(0)), Err(NoModel::NothingDeclared));

    let hevc = |edit: fn(&mut HevcLimits)| {
        let mut l = HevcLimits {
            nal_rate: 22_000_000,
            vcl_rate: 20_000_000,
            nal_cpb: 22_000_000,
            default_rate: 22_000_000,
            cpbs: &[],
            target: None,
            hrd_managed: false,
            low_delay: false,
            still: false,
        };
        edit(&mut l);
        TstdParams::hevc(&l)
    };
    assert!(hevc(|_| ()).is_ok());
    assert_eq!(hevc(|l| l.nal_rate = 0), Err(NoModel::LevelLimit));
    assert_eq!(hevc(|l| l.vcl_rate = 0), Err(NoModel::LevelLimit));
    assert_eq!(hevc(|l| l.nal_cpb = 0), Err(NoModel::LevelLimit));

    let mpeg2 = |edit: fn(&mut Mpeg2Limits)| {
        let mut l = Mpeg2Limits {
            max_rate: 80_000_000,
            max_vbv: 9_781_248,
            vbv_size: 9_781_248,
            declared_rate: 20_000_000,
            high: true,
            vbv_delay: false,
            low_delay: false,
            still: false,
        };
        edit(&mut l);
        TstdParams::mpeg2(&l)
    };
    assert!(mpeg2(|_| ()).is_ok());
    assert_eq!(mpeg2(|l| l.max_rate = 0), Err(NoModel::LevelLimit));
    assert_eq!(mpeg2(|l| l.max_rate = u64::MAX), Err(NoModel::LevelLimit));
    assert_eq!(mpeg2(|l| l.max_vbv = 0), Err(NoModel::LevelLimit));
    assert_eq!(mpeg2(|l| l.vbv_size += 1), Err(NoModel::BufferTooLarge));
    assert_eq!(mpeg2(|l| l.vbv_size = 0), Err(NoModel::NothingDeclared));
    assert_eq!(
        mpeg2(|l| l.declared_rate = 0),
        Err(NoModel::NothingDeclared)
    );
}

// ── Valeurs calculées à la main ───────────────────────────────────────────────

/// Un paquet reçu à 2 ticks par octet : la charge sort de TB du tick 24 au tick 1 122, et de MB du
/// tick 24 au tick 24 + 183 × 9 = 1 671.
#[test]
#[covers("TSTD.EB.01")]
fn one_tick_late_errors_exact_time_ok() {
    let flow = |removal| Flow {
        packets: vec![full(0, 374, 0)],
        aus: vec![(0, au(0, 183, removal))],
        ..Flow::default()
    };
    let faults = |removal, low_delay| {
        let p = TstdParams {
            low_delay,
            ..plain()
        };
        run(p, &flow(removal)).faults
    };
    assert_eq!(faults(1671, false), []);
    assert_eq!(faults(1670, false), [("buf-eb-underflow", 0, 1)]);
    assert_eq!(faults(671, false), [("buf-eb-underflow", 0, 1000)]);
    assert_eq!(faults(1670, true), []);
}

/// Un DTS tronqué à 90 kHz cache jusqu'à 299 ticks, et un PCR se trompe de 14 au plus.
#[test]
#[covers("TSTD.EB.01", "TSTD.OVER.01", "TSTD.DELAY.01")]
#[allow(clippy::too_many_lines)] // une limite après l'autre
fn stream_tolerance_on_both_sides() {
    let p = TstdParams {
        tolerance: Tolerance::STREAM,
        ..plain()
    };
    let one = |p, removal, schedule| {
        let flow = Flow {
            packets: vec![full(0, 374, 0)],
            aus: vec![(0, au(0, 183, removal))],
            schedule,
        };
        run(p, &flow).faults
    };
    // Entière dans EB au tick 1 671.
    assert_eq!(one(p, 1671 - 299, vec![]), []);
    assert_eq!(one(p, 1671 - 313, vec![]), []);
    assert_eq!(one(p, 1671 - 314, vec![]), [("buf-eb-underflow", 0, 314)]);

    // Premier octet utile au tick 8.
    let second = TstdParams {
        max_delay: SECOND,
        ..p
    };
    assert_eq!(one(second, SECOND + 8 + 14, vec![]), []);
    assert_eq!(
        one(second, SECOND + 8 + 15, vec![]),
        [("buf-delay", 0, SECOND + 15)]
    );

    // L'octet `i` entre dans MB au tick 24 + 6 i, et doit en sortir à `t0` + 6 + 6 i.
    let hrd = TstdParams {
        transfer: Transfer::Schedule,
        ..p
    };
    let planned = |t0| one(hrd, 20_000, vec![(0, 183, t0, t0 + 184 * 6)]);
    assert_eq!(planned(18 - 313), []);
    assert_eq!(planned(18 - 314), [("buf-mb-underflow", 0, 314)]);

    // EB d'une image ; le premier octet de la suivante y entre au tick 10 010.
    let over = |tolerance, removal| {
        let flow = Flow {
            packets: vec![full(0, 374, 0), full(2000, 2374, 1)],
            aus: vec![(0, au(0, 183, removal)), (1, au(1, 367, 30_000))],
            schedule: vec![(0, 183, 1200, 2304), (184, 367, 10_000, 11_840)],
        };
        let p = TstdParams {
            tolerance,
            eb_bytes: 184,
            ..hrd
        };
        run(p, &flow).faults
    };
    assert_eq!(over(Tolerance::NONE, 10_010), []);
    assert_eq!(over(Tolerance::NONE, 10_011), [("buf-eb-overflow", 0, 185)]);
    assert_eq!(over(Tolerance::STREAM, 10_010 + 313), []);
    assert_eq!(
        over(Tolerance::STREAM, 10_010 + 314),
        [("buf-eb-overflow", 0, 185)]
    );

    // 28 ticks plus tard, TB a rendu 4 octets de plus.
    for (last, faults) in [(140, vec![]), (141, vec![("buf-tb-overflow", 0, 513)])] {
        let burst = |bytes| Entry {
            bytes,
            payload: 0,
            ..full(1000, 1000, 0)
        };
        let flow = Flow {
            packets: [188, 188, last].map(burst).to_vec(),
            ..Flow::default()
        };
        assert_eq!(run(p, &flow).faults, faults);
    }

    // MB occupé du tick 5 024 à 183 × 9 ticks après le retrait.
    let edge = SECOND + 28 + 5024 - 183 * 9;
    for (removal, faults) in [(edge, 0), (edge + 1, 1)] {
        let flow = Flow {
            packets: vec![full(0, 374, 0), full(5000, 5374, 1)],
            aus: vec![(0, au(0, 183, removal)), (1, au(1, 367, removal + 9999))],
            ..Flow::default()
        };
        let p = TstdParams {
            mb_must_empty: true,
            eb_bytes: 184,
            ..p
        };
        assert_eq!(run(p, &flow).busy.len(), faults);
    }

    // Un octet tous les 72 000 ticks : 1 au tick 0, qui passe aussitôt, puis 376 au tick `from`. Le
    // dernier sort au tick 376 × 72 000 = 27 072 000.
    let slow = TstdParams { rx: 3000, ..p };
    for (from, faults) in [
        (71_972, vec![]),
        (71_971, vec![("buf-tb-not-empty", 0, SECOND + 29)]),
    ] {
        let flow = Flow {
            packets: [(1, 0), (376, from)]
                .map(|(bytes, t)| Entry {
                    bytes,
                    payload: 0,
                    ..full(t, t, 0)
                })
                .to_vec(),
            ..Flow::default()
        };
        assert_eq!(run(slow, &flow).faults, faults);
    }

    // MB : le dernier octet y entre au tick 1 122. Par fuite, l'octet `i` en sort au tick 24 + 9 i, et
    // MB se compte 28 + 6 − 9 = 25 ticks plus tard : restent les octets 125 à 183. En `Schedule`, il
    // sort au tick 1 132 + 10 i, et MB se compte 314 + 6 = 320 ticks plus tard : octets 31 à 183.
    let peak =
        |p: TstdParams, mb_bytes, schedule| one(TstdParams { mb_bytes, ..p }, 20_000, schedule);
    let plan = || vec![(0, 183, 1122, 1122 + 184 * 10)];
    assert_eq!(peak(p, 59, vec![]), []);
    assert_eq!(peak(p, 58, vec![]), [("buf-mb-overflow", 0, 59)]);
    assert_eq!(peak(hrd, 153, plan()), []);
    assert_eq!(peak(hrd, 152, plan()), [("buf-mb-overflow", 0, 153)]);
}

/// Une image arrivée après son DTS a déjà son message (`buf-late`) : pas de second.
#[test]
#[covers("TSTD.EB.01")]
fn late_picture_not_reported_twice() {
    let late = Au {
        on_time: false,
        ..au(0, 183, 100)
    };
    let flow = Flow {
        packets: vec![full(0, 374, 0), full(5000, 5374, 1)],
        aus: vec![(0, late), (1, au(1, 367, 20_000))],
        ..Flow::default()
    };
    assert_eq!(run(plain(), &flow).faults, []);
}

#[test]
#[covers("TSTD.EB.01")]
fn low_delay_underflow_silent() {
    let r = &mut Rng::new(3);
    let mut some = 0;
    for _ in 0..50 {
        let p = small(r, &[(36_000_000, 24_000_000)]);
        let flow = random_flow(r, &p);
        let count = |low_delay| {
            let log = run(TstdParams { low_delay, ..p }, &flow);
            log.ids()
                .iter()
                .filter(|i| **i == "buf-eb-underflow")
                .count()
        };
        some += count(false);
        assert_eq!(count(true), 0);
    }
    assert!(some > 0);
}

/// Octets reçus d'un coup : 512 tiennent, pas 513.
#[test]
#[covers("TSTD.OVER.01")]
fn one_byte_over_tb() {
    let burst = |last: u16| Flow {
        packets: [188, 188, last]
            .into_iter()
            .map(|bytes| Entry {
                bytes,
                payload: 0,
                ..full(1000, 1000, 4)
            })
            .collect(),
        ..Flow::default()
    };
    let log = run(plain(), &burst(136));
    assert_eq!((log.faults.len(), log.tb.last()), (0, Some(&(1000, 512))));
    let log = run(plain(), &burst(137));
    assert_eq!(log.faults, [("buf-tb-overflow", 4, 513)]);
}

/// EB plein retient tout dans MB : un octet de trop pour les deux ensemble déborde de MB, pas d'EB.
#[test]
#[covers("TSTD.OVER.01")]
fn one_byte_over_mb() {
    let flow = Flow {
        packets: (0..6).map(|n| full(n * 5000, n * 5000 + 374, 0)).collect(),
        aus: vec![(5, au(0, 1103, SECOND))],
        ..Flow::default()
    };
    // 6 × 184 = 1 104 octets : 1 000 dans EB, 104 dans MB.
    for (mb, faults) in [(104, vec![]), (103, vec![("buf-mb-overflow", 0, 104)])] {
        let p = leak(36_000_000, 24_000_000, mb, 1000);
        let mut log = run(p, &flow);
        log.faults.retain(|f| f.0 != "buf-au-too-large");
        assert_eq!(log.faults, faults);
        assert_eq!(log.mb.last(), Some(&(26_122, 104)));
        assert_eq!(log.eb[0], (SECOND, 1000));
    }
}

/// L'en-tête PES occupe MB jusqu'au départ de l'octet de charge qui le suit.
#[test]
#[covers("TSTD.MODEL.01")]
fn pes_header_leaves_with_the_next_payload_byte() {
    let header = Entry {
        pes_header: 184,
        payload: 0,
        ..full(0, 374, 0)
    };
    let flow = Flow {
        packets: vec![header, empty(5000), full(10_000, 10_374, 0), empty(20_000)],
        aus: vec![(2, au(0, 183, SECOND))],
        ..Flow::default()
    };
    let log = run(plain(), &flow);
    assert_eq!(log.faults, []);
    // Après le dernier octet du 3e paquet (10 024 à 11 122) : 122 départs avant 11 122.
    assert_eq!(
        log.mb,
        [(24, 0), (1122, 184), (10_024, 184), (11_122, 184 - 122)]
    );
}

#[test]
#[covers("TSTD.OVER.01")]
fn tb_busy_900ms_ok_1100ms_error() {
    // 1 504 000 b/s : TB rend un paquet par milliseconde.
    let flow = |packets: Vec<Entry>| {
        let p = leak(1_504_000, 1_504_000, 10_000, 10_000);
        run(
            p,
            &Flow {
                packets,
                ..Flow::default()
            },
        )
    };
    // Un paquet reçu par milliseconde : TB est vide avant chacun.
    let steady = |ms: i64| (0..ms).map(|n| empty(n * MS));
    assert_eq!(flow(steady(3000).collect()).faults, []);
    // Avec un paquet d'avance, il ne l'est plus.
    let busy = |ms: i64| {
        let ahead = steady(ms - 1).map(|e| empty(e.t0 + 400));
        flow(std::iter::once(empty(0)).chain(ahead).collect())
    };
    assert_eq!(busy(900).faults, []);
    let log = busy(1100);
    assert!(log.ids().iter().all(|i| *i == "buf-tb-not-empty"));
    // Le dernier octet sort un temps d'octet avant la fin de la 1 100e milliseconde. Le tout premier
    // passe sans attendre : la période commence à l'octet suivant, 2 ticks plus tard.
    let worst = log.faults.iter().map(|f| f.2).max().unwrap();
    assert_eq!(worst, 1100 * MS - 27_000 / 188 - 1 - 2);
}

/// MPEG-2 par fuite : MB aussi doit se vider ; pas en H.264.
#[test]
#[covers("TSTD.OVER.01")]
fn mb_busy_is_an_error_in_mpeg2_only() {
    // EB de 184 octets, plein : le 2e paquet attend dans MB jusqu'au retrait.
    let busy = |ms: i64, mb_must_empty| {
        let flow = Flow {
            packets: vec![full(0, 374, 0), full(5000, 5374, 1)],
            aus: vec![(0, au(0, 183, ms * MS)), (1, au(1, 367, ms * MS + 99_999))],
            ..Flow::default()
        };
        let p = TstdParams {
            mb_must_empty,
            ..leak(36_000_000, 24_000_000, 1000, 184)
        };
        run(p, &flow).busy
    };
    assert_eq!(busy(900, true), []);
    assert_eq!(busy(1100, false), []);
    // Du premier octet entré au dernier sorti.
    let from = 5024;
    let to = 1100 * MS + 183 * 9;
    assert_eq!(busy(1100, true), [(from, to - from)]);
}

/// Image reçue en 1,2 s avant son décodage.
#[test]
#[covers("TSTD.DELAY.01")]
fn delay_1200ms_mpeg2_only() {
    let flow = |ms| Flow {
        packets: vec![full(0, 374, 0)],
        aus: vec![(0, au(0, 183, ms * MS + 8))],
        ..Flow::default()
    };
    let second = TstdParams {
        max_delay: SECOND,
        ..plain()
    };
    assert_eq!(
        run(second, &flow(1200)).faults,
        [("buf-delay", 0, 1200 * MS)]
    );
    assert_eq!(run(second, &flow(1000)).faults, []);
    assert_eq!(run(plain(), &flow(1200)).faults, []);
    assert_eq!(run(plain(), &flow(10_001)).ids(), ["buf-delay"]);
    // Peut-être une image fixe : l'appelant sait s'il faut la juger.
    let mut doubt = flow(1200);
    doubt.aus[0].1.maybe_still = true;
    assert_eq!(run(second, &doubt).faults, []);
}

#[test]
#[covers("TSTD.DELAY.01")]
fn still_picture_60s() {
    let still = TstdParams::avc(&AvcLimits {
        still: true,
        ..HIGH40
    })
    .unwrap();
    for (s, faults) in [(59, 0), (61, 1)] {
        let flow = Flow {
            packets: vec![full(0, 374, 0)],
            aus: vec![(0, au(0, 183, s * SECOND))],
            ..Flow::default()
        };
        assert_eq!(run(still, &flow).faults.len(), faults);
    }
}

#[test]
#[covers("TSTD.MODEL.01")]
fn duplicate_not_in_mb() {
    let twice = Entry {
        duplicate: true,
        ..full(5000, 5374, 0)
    };
    let flow = Flow {
        packets: vec![full(0, 374, 0), twice, full(10_000, 10_374, 1)],
        aus: vec![(1, au(0, 183, 9000)), (2, au(1, 367, 20_000))],
        ..Flow::default()
    };
    let log = run(plain(), &flow);
    assert_eq!(log.faults, []);
    assert_eq!(log.tb.len(), 9);
    assert_eq!(log.mb.len(), 4);
    assert_eq!(log.eb, [(9000, 184), (9000, 0), (20_000, 184), (20_000, 0)]);
}

#[test]
#[covers("TSTD.EB.01", "BUF.ROBUST.01")]
fn au_larger_than_eb_does_not_stall() {
    let p = leak(36_000_000, 24_000_000, 1_000_000, 1000);
    let mut flow = Flow::default();
    for n in 0..20 {
        flow.packets.push(full(n * 2000, n * 2000 + 374, 0));
    }
    flow.aus.push((19, au(0, 20 * 184 - 1, 100_000)));
    for n in 0..5_u32 {
        let t = 200_000 + i64::from(n) * 20_000;
        flow.packets.push(full(t, t + 374, n + 1));
        let end = 21 * 184 - 1 + u64::from(n) * 184;
        flow.aus.push((20 + n as usize, au(n + 1, end, t + 10_000)));
    }
    let log = run(p, &flow);
    // Un seul constat, et les images suivantes passent.
    assert_eq!(log.faults, [("buf-au-too-large", 0, 3680)]);
    assert_eq!(log.eb.last(), Some(&(290_000, 0)));
}

/// Départ au milieu d'un GOP : la première image, incomplète, n'est pas jugée ; un contenu inconnu de
/// EB ne fait accuser personne.
#[test]
#[covers("TSTD.EB.01")]
fn start_mid_gop_no_fault() {
    let first = Au {
        judged: false,
        ..au(7, 183, 100)
    };
    let flow = Flow {
        packets: (0..10)
            .map(|n| full(i64::from(n) * 5000, i64::from(n) * 5000 + 374, n + 7))
            .collect(),
        aus: std::iter::once((0, first))
            .chain((1..10).map(|n: u32| {
                let end = u64::from(n + 1) * 184 - 1;
                (n as usize, au(n + 7, end, i64::from(n) * 5000 + 4000))
            }))
            .collect(),
        ..Flow::default()
    };
    let log = run(plain(), &flow);
    assert_eq!((log.faults.len(), log.unjudged.len()), (0, 0));
}

/// Un paquet daté sans certitude ne fait accuser personne, ni lui ni ceux qu'il retarde.
#[test]
#[covers("TSTD.OVER.01")]
fn doubtful_times_not_judged_until_empty() {
    let burst = |judged| {
        let mut packets: Vec<_> = (0..4)
            .map(|_| Entry {
                judged,
                ..full(1000, 1000, 0)
            })
            .collect();
        packets.push(full(1001, 1002, 1));
        // TB vidé : jugé de nouveau.
        packets.extend((0..4).map(|_| full(SECOND, SECOND, 2)));
        let p = leak(36_000_000, 24_000_000, 200, 1_000_000);
        run(
            p,
            &Flow {
                packets,
                ..Flow::default()
            },
        )
        .faults
    };
    assert!(burst(true).iter().any(|f| f.1 < 2));
    let faults = burst(false);
    assert!(faults.iter().all(|f| f.1 == 2), "{faults:?}");
    let ids: Vec<_> = faults.iter().map(|f| f.0).collect();
    assert!(ids.contains(&"buf-tb-overflow") && ids.contains(&"buf-mb-overflow"));
}

/// Une image bien datée, mais retenue dans MB par des paquets qui le sont mal, n'est pas accusée.
#[test]
#[covers("TSTD.EB.01")]
fn picture_delayed_by_doubtful_data_not_judged() {
    let faults = |judged| {
        let mut packets = vec![
            Entry {
                judged,
                ..full(0, 0, 0)
            };
            4
        ];
        packets.push(full(10, 384, 1));
        let first = Au {
            judged,
            ..au(0, 735, 10_000)
        };
        let flow = Flow {
            packets,
            aus: vec![(3, first), (4, au(1, 919, 8_000))],
            ..Flow::default()
        };
        let mut faults = run(plain(), &flow).faults;
        faults.retain(|f| f.0 == "buf-eb-underflow");
        faults
    };
    // 920 octets à 9 ticks, à partir du tick 24 : le dernier sort au tick 24 + 919 × 9 = 8 295.
    assert_eq!(faults(true), [("buf-eb-underflow", 1, 295)]);
    assert_eq!(faults(false), []);
}

/// Une image non jugée, au DTS bien trop tardif, ne retient ni EB ni les images suivantes.
#[test]
#[covers("TSTD.EB.01", "TSTD.OVER.01")]
fn unjudged_removal_does_not_hold_the_next_pictures() {
    let flow = |judged| Flow {
        packets: (0..12)
            .map(|n| full(i64::from(n) * 5000, i64::from(n) * 5000 + 374, n))
            .collect(),
        aus: (0..12_u32)
            .map(|n| {
                let t = i64::from(n) * 5000;
                let a = au(n, u64::from(n + 1) * 184 - 1, t + 4000);
                let doubtful = Au {
                    judged,
                    removal: 10 * SECOND,
                    ..a
                };
                (n as usize, if n == 0 { doubtful } else { a })
            })
            .collect(),
        // Chaque octet sort de MB 6 ticks après y être entré.
        schedule: (0..12)
            .map(|n: u32| {
                let (from, t) = (u64::from(n) * 184, i64::from(n) * 5000 + 24);
                (from, from + 183, t, t + 184 * 6)
            })
            .collect(),
    };
    let by_leak = leak(36_000_000, 24_000_000, 200, 1000);
    let by_hrd = TstdParams {
        transfer: Transfer::Schedule,
        ..by_leak
    };
    for (p, id) in [
        (by_leak, "buf-eb-underflow"),
        (by_leak, "buf-mb-overflow"),
        (by_hrd, "buf-eb-overflow"),
    ] {
        assert!(run(p, &flow(true)).ids().contains(&id), "{id}");
        assert_eq!(run(p, &flow(false)).faults, []);
    }
}

/// Un paquet sûr, retenu dans TB par des paquets mal datés qui ne vont pas dans MB.
#[test]
#[covers("TSTD.EB.01")]
fn doubt_of_tb_follows_into_mb() {
    let faults = |judged| {
        let mut packets = vec![
            Entry {
                judged,
                payload: 0,
                ..full(0, 0, 0)
            };
            2
        ];
        packets.push(full(10, 384, 0));
        let flow = Flow {
            packets,
            aus: vec![(2, au(0, 183, 3000))],
            ..Flow::default()
        };
        run(plain(), &flow).faults
    };
    // 564 octets à 6 ticks : le premier octet de charge sort de TB au tick 380 × 6 = 2 280, le dernier
    // de MB 183 × 9 ticks plus tard.
    assert_eq!(faults(true), [("buf-eb-underflow", 0, 927)]);
    assert_eq!(faults(false), []);
}

/// Premier paquet de l'image mal daté : ni son séjour, ni le retard de ses octets sur le HRD.
#[test]
#[covers("TSTD.DELAY.01", "TSTD.MODEL.01")]
fn doubtful_first_packet_gives_no_delay() {
    let flow = |judged, schedule| Flow {
        packets: vec![
            Entry {
                judged,
                ..full(5000, 5374, 0)
            },
            full(2 * SECOND, 2 * SECOND + 374, 0),
        ],
        aus: vec![(1, au(0, 367, 2 * SECOND + 20_000))],
        schedule,
    };
    let p = TstdParams {
        max_delay: SECOND,
        ..plain()
    };
    assert_eq!(run(p, &flow(true, vec![])).ids(), ["buf-delay"]);
    assert_eq!(run(p, &flow(false, vec![])).faults, []);
    let p = TstdParams {
        transfer: Transfer::Schedule,
        ..plain()
    };
    let t = 2 * SECOND + 5000;
    let plan = vec![(0, 183, 1000, 3000), (184, 367, t, t + 2000)];
    assert_eq!(
        run(p, &flow(true, plan.clone())).ids(),
        ["buf-mb-underflow"]
    );
    assert_eq!(run(p, &flow(false, plan)).faults, []);
}

/// Débordement d'EB avant un retrait, ou à la fin du flux : pas sur des données mal datées, ni après une
/// image non jugée.
#[test]
#[covers("TSTD.OVER.01")]
fn eb_overflow_needs_sure_data() {
    let p = TstdParams {
        transfer: Transfer::Schedule,
        eb_bytes: 184,
        ..plain()
    };
    let faults = |picture, packet, announced: usize| {
        let mut flow = Flow {
            packets: (0..3).map(|n| full(n * 2000, n * 2000 + 374, 0)).collect(),
            aus: vec![(0, au(0, 183, 20_000)), (2, au(1, 551, 30_000))],
            schedule: vec![(0, 551, 1200, 1200 + 552 * 12)],
        };
        flow.aus.truncate(announced);
        flow.aus[0].1.judged = picture;
        flow.packets[2].judged = packet;
        run(p, &flow).faults
    };
    let before = ("buf-eb-overflow", 0, 552);
    let after = ("buf-eb-overflow", 0, 368);
    let large = ("buf-au-too-large", 1, 368);
    let second = ("buf-eb-overflow", 1, 368);
    assert_eq!(faults(true, true, 2), [before, second, large]);
    assert_eq!(faults(false, true, 2), [second, large]);
    assert_eq!(faults(true, false, 2), []);
    // La seconde image n'est pas finie.
    assert_eq!(faults(true, true, 1), [before, after]);
    assert_eq!(faults(false, true, 1), []);
    assert_eq!(faults(true, false, 1), []);
}

/// Un intervalle à cheval sur deux images (`vbv_delay` va d'un code de début d'image au suivant), et un
/// DTS qui recule : chaque image se juge sur son propre dernier octet.
#[test]
#[covers("TSTD.EB.01")]
fn interval_across_pictures_judges_each() {
    let p = TstdParams {
        transfer: Transfer::Schedule,
        ..leak(36_000_000, 1, 1000, 1000)
    };
    let faults = |due| {
        let flow = Flow {
            packets: (0..3)
                .map(|n| full(i64::from(n) * 2000, i64::from(n) * 2000 + 374, n))
                .collect(),
            aus: vec![
                (0, au(0, 183, 20_000)),
                (1, au(1, 299, due)),
                (2, au(2, 551, 20_000)),
            ],
            // Un octet tous les 10 ticks : l'octet 299, au milieu d'un paquet, entre à 13 000.
            schedule: vec![(0, 551, 10_000, 15_520)],
        };
        run(p, &flow).faults
    };
    assert_eq!(faults(13_000), []);
    assert_eq!(faults(12_999), [("buf-eb-underflow", 1, 1)]);
}

/// Sans l'intervalle du HRD, ni accusation ni silence.
#[test]
#[covers("TSTD.MODEL.01")]
fn missing_schedule_is_said() {
    let p = TstdParams {
        transfer: Transfer::Schedule,
        ..leak(36_000_000, 1, 100, 100)
    };
    let mut m = Tstd::new(p);
    let mut out = Log::default();
    for n in 0..5_u32 {
        let t = i64::from(n) * 5000;
        m.packet(&full(t, t + 374, n), &mut out);
    }
    m.access_unit(&au(4, 919, 30_000), &mut out);
    m.finish(&mut out);
    // L'image reste plus grosse qu'EB : cela ne dépend d'aucun instant.
    assert_eq!(out.ids(), ["buf-au-too-large"]);
    assert_eq!(out.unjudged, [UnjudgedWhy::NoSchedule]);
}

/// Intervalle dont la durée ne se divise pas par le nombre d'octets.
#[test]
#[covers("TSTD.MODEL.01")]
fn uneven_schedule_is_exact() {
    let p = TstdParams {
        transfer: Transfer::Schedule,
        ..leak(36_000_000, 1, 1000, 1000)
    };
    for (removal, faults) in [(10_000, vec![]), (9999, vec![("buf-eb-underflow", 0, 1)])] {
        let flow = Flow {
            packets: vec![full(0, 374, 0)],
            aus: vec![(0, au(0, 183, removal))],
            schedule: vec![(0, 183, 3001, 10_000)],
        };
        assert_eq!(run(p, &flow).faults, faults);
    }
}

#[test]
#[covers("BUF.ROBUST.01")]
fn backward_clock_restarts_without_fault() {
    let mut m = Tstd::new(plain());
    let mut out = Log::default();
    let mut end = 0;
    for (n, t) in (0..).zip([0, 5000, -9 * SECOND, 5000 - 9 * SECOND]) {
        m.packet(&full(t, t + 374, n), &mut out);
        end += 184;
        m.access_unit(&au(n, end - 1, t + 4000), &mut out);
    }
    // Premier octet dans l'ancienne base, dernier dans la nouvelle.
    m.packet(&full(SECOND, 3, 4), &mut out);
    m.packet(&full(400, 774, 4), &mut out);
    m.finish(&mut out);
    assert_eq!(out.faults, []);
    assert_eq!(out.unjudged, [UnjudgedWhy::ClockBreak; 2]);
}

#[test]
#[covers("BUF.ROBUST.01")]
fn backlog_restarts_and_says_so() {
    let mut m = Tstd::new(plain());
    let mut out = Log::default();
    let one = |t| Entry {
        payload: 1,
        ..full(t, t + 374, 0)
    };
    for n in 0..=MAX_WAITING as u64 {
        let t = i64::try_from(n).unwrap() * 5000;
        m.packet(&one(t), &mut out);
        m.access_unit(&au(0, n, i64::MAX / 2), &mut out);
    }
    assert!(out.unjudged.contains(&UnjudgedWhy::Backlog));
    let before = out.faults.len();
    // Les images d'avant le départ sont oubliées, les suivantes jugées.
    let t = i64::try_from(MAX_WAITING).unwrap() * 5000 + 10_000;
    let n = MAX_WAITING as u64 + 1;
    m.packet(&one(t), &mut out);
    m.access_unit(&au(9, n, t + 4000), &mut out);
    m.packet(&one(t + 5000), &mut out);
    m.access_unit(&au(10, n + 1, t + 5374), &mut out);
    m.finish(&mut out);
    assert_eq!(out.faults[before..], [("buf-eb-underflow", 10, 1122 - 374)]);
}

/// Flux d'images de 100 paquets, reçues à `rate` ; un paquet sur 23 porte moins de charge, comme avec un PCR. `cut` :
/// le modèle est arrêté et relu tous les 1 000 paquets. Rend le plus gros état.
fn sustained(p: TstdParams, rate: u64, count: usize, cut: bool, out: &mut Log) -> usize {
    let rng = &mut Rng::new(7);
    let mut model = Tstd::new(p);
    let (mut t, mut payload, mut idx, mut most) = (0, 0, 0, 0);
    for n in 0..count {
        let first = n % 100 == 0;
        let entry = Entry {
            pes_header: if first { 14 } else { 0 },
            payload: match n {
                _ if first => 170,
                _ if n % 23 == 7 => 176,
                _ if n % 100 == 99 => 60,
                _ => 184,
            },
            ..full(t, t + span(188, rate * 11 / 10), idx)
        };
        model.packet(&entry, out);
        payload += u64::from(entry.payload);
        if n % 700 == 300 {
            model.packet(
                &Entry {
                    duplicate: true,
                    t0: entry.t1,
                    ..entry
                },
                out,
            );
        }
        if n % 100 == 99 {
            model.access_unit(&au(idx, payload - 1, t + SECOND / 2), out);
            idx += 1;
        }
        if cut && n % 1_000 == 500 {
            let state = model.save();
            most = most.max(state.len());
            model = Tstd::restore(&state).unwrap();
        }
        t += span(188, rate) + rng.time(3);
    }
    model.finish(out);
    most
}

/// Débit au-delà de celui du niveau, longtemps : MB, ou TB, se remplit sans fin. L'état décrit des suites de
/// paquets semblables, pas chaque paquet : il tient dans un point de reprise (512 Kio).
#[test]
#[covers("BUF.CURVE.01", "BUF.ROBUST.01")]
fn a_lasting_overflow_keeps_a_small_state() {
    for (rate, must_empty) in [(30_000_000, false), (30_000_000, true), (40_000_000, false)] {
        let p = TstdParams {
            mb_must_empty: must_empty,
            ..plain()
        };
        let mut out = Log::default();
        let most = sustained(p, rate, 24_000, true, &mut out);
        // D'une traite : les mêmes niveaux, les mêmes fautes.
        let mut whole = Log::default();
        sustained(p, rate, 24_000, false, &mut whole);
        assert!(out == whole, "{rate} {must_empty}");
        assert!(!out.unjudged.contains(&UnjudgedWhy::Backlog));
        assert!(out.ids().contains(&"buf-mb-overflow") || rate > 36_000_000);
        assert!(most < 100_000, "{rate} : {most}");
    }
}

/// Des paquets datés du même tick, à un débit sans limite : l'attente reste bornée.
#[test]
#[covers("BUF.ROBUST.01")]
fn endless_burst_is_bounded() {
    let p = TstdParams {
        transfer: Transfer::Schedule,
        ..leak(1 << 53, 1, 1000, 1000)
    };
    let mut m = Tstd::new(p);
    let mut out = Log::default();
    m.schedule(0, 65_536 * 184, SECOND, 2 * SECOND);
    for _ in 0..65_535 {
        m.packet(&full(0, 0, 0), &mut out);
    }
    // Un tick plus tard, tous sont sortis de TB, et rien n'est encore à compter dans MB.
    m.packet(&full(1, 1, 0), &mut out);
    let size = m.save().len();
    assert!(size < 8 << 20, "{size}");
    assert!(out.unjudged.contains(&UnjudgedWhy::Backlog));
    m.finish(&mut out);
}

/// Débits, tailles et instants extrêmes : ni panique ni boucle.
#[allow(clippy::many_single_char_names)]
#[test]
#[covers("BUF.ROBUST.01")]
fn extreme_rates_no_overflow() {
    let rates = [0, 1, 63, 999_999_937, u64::MAX];
    let times = [i64::MIN, -1, 0, 1, 1 << 40, i64::MAX];
    let mut r = Rng::new(5);
    for rx in rates {
        for rbx in rates {
            for size in [0, 1, u64::MAX] {
                for transfer in [Transfer::Leak { rbx }, Transfer::Schedule] {
                    let p = TstdParams {
                        tb_bytes: u32::try_from(size.min(u32::MAX.into())).unwrap(),
                        mb_bytes: size,
                        eb_bytes: size,
                        transfer,
                        mb_must_empty: true,
                        max_delay: i64::try_from(r.pick(&[0, 1, i64::MAX as u64])).unwrap(),
                        ..leak(rx, rbx, 0, 0)
                    };
                    let mut m = Tstd::new(p);
                    let mut out = Log::default();
                    for n in 0..60_u32 {
                        let mut t = || times[usize::try_from(r.below(6)).unwrap()];
                        let (t0, t1) = if n % 3 == 0 {
                            (t(), t())
                        } else {
                            (i64::from(n) * 999, i64::from(n) * 999 + 500)
                        };
                        let any = [0, 1, 184, 188, u64::from(u16::MAX)];
                        let mut b = || u16::try_from(r.pick(&any)).unwrap();
                        let e = Entry {
                            t0,
                            t1,
                            bytes: b(),
                            pes_header: b(),
                            payload: b(),
                            duplicate: n % 7 == 0,
                            decode_idx: n,
                            judged: n % 5 != 0,
                        };
                        m.schedule(r.pick(&rates), r.pick(&rates), t0, t1);
                        m.packet(&e, &mut out);
                        let end = if n % 4 == 0 {
                            r.pick(&rates)
                        } else {
                            u64::from(n) * 90
                        };
                        let removal = times[usize::try_from(r.below(6)).unwrap()];
                        m.access_unit(&au(n, end, removal), &mut out);
                        if n % 20 == 7 {
                            m = Tstd::restore(&m.save()).unwrap();
                        }
                    }
                    m.finish(&mut out);
                }
            }
        }
    }
}

// ── Messages ──────────────────────────────────────────────────────────────────

fn episode(rule: &'static EpisodeRule, worst: i64) -> Episode {
    Episode {
        rule,
        segment: 0,
        first_idx: 1,
        last_idx: 3,
        start: AxisTime(0),
        end: AxisTime(80 * MS),
        worst,
        worst_idx: 2,
        count: 2,
    }
}

#[test]
#[covers("TSTD.OVER.01", "TSTD.EB.01", "TSTD.DELAY.01")]
fn message_names_buffer_size_and_level() {
    let p = TstdParams::avc(&HIGH40).unwrap();
    let params = |rule, worst, codec| {
        let m = message(&episode(rule, worst), &p, codec);
        assert_eq!((m.severity, m.sub_family), (Severity::Error, "buffer"));
        assert_eq!(m.decode_idx, Some(1));
        m.params.into_iter().collect::<BTreeMap<_, _>>()
    };
    for (rule, size) in [
        (&messages::TB_OVERFLOW, 512),
        (&messages::MB_OVERFLOW, 16_000),
        (&messages::EB_OVERFLOW, 3_750_000),
        (&messages::AU_TOO_LARGE, 3_750_000),
    ] {
        let of = params(rule, 4_000_000, Codec::H264);
        assert_eq!(of["worst"], Param::UInt(4_000_000));
        assert_eq!(of["size"], Param::UInt(size));
        assert_eq!(of["clause"], Param::Text("H.222.0 §2.14.3.1".into()));
    }
    // 1 tick de retard ne s'affiche jamais « 0 ».
    let of = params(&messages::EB_UNDERFLOW, 1, Codec::Mpeg2);
    assert_eq!(
        (&of["worst"], &of["frac"], &of["clause"]),
        (
            &Param::UInt(0),
            &Param::Text("001".into()),
            &Param::Text("H.222.0 §2.4.2.7".into())
        )
    );
    let of = params(&messages::DELAY, 10_200 * MS, Codec::Hevc);
    assert_eq!(
        (&of["worst"], &of["limit"]),
        (&Param::UInt(10_200), &Param::UInt(10))
    );
    let m = messages::unjudged(UnjudgedWhy::Backlog, 5);
    assert_eq!((m.id, m.severity), ("buf-unjudged", Severity::Info));
    assert_eq!(m.params, [("reason", Param::Text("backlog".into()))]);
}

#[test]
fn every_message_gives_its_declared_params() {
    for rule in RULES {
        let m = message(&episode(rule, 1), &plain(), Codec::H264);
        let given: Vec<_> = m.params.iter().map(|p| p.0).collect();
        assert_eq!(given, rule.def.params, "{}", rule.def.id);
    }
}

#[test]
#[covers("RPT.HINT.01", "I18N.KEYS.01")]
fn every_defined_rule_has_hint_in_both_languages() {
    let locales = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
    let rules = || RULES.into_iter().chain([&UNJUDGED]);
    let defs: Vec<_> = rules().map(|r| r.def).collect();
    assert_eq!(
        ma_testkit::check_catalog(&defs, &locales),
        Vec::<String>::new()
    );
    for lang in ["fr", "en"] {
        let entries = ma_testkit::read_entries(&locales.join(lang).join("engine.ftl")).unwrap();
        for rule in rules() {
            assert_eq!(rule.hint, format!("{}-hint", rule.def.id));
            let hint = entries.iter().find(|e| e.id == rule.hint);
            let hint = hint.unwrap_or_else(|| panic!("{} absente en {lang}", rule.hint));
            assert!(!hint.text.is_empty() && hint.vars.is_empty(), "{}", hint.id);
        }
    }
}
