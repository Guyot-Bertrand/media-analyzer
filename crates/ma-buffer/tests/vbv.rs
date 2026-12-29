//! VBV MPEG-2 : comparé à une simulation naïve sur des suites aléatoires, au corpus, et à des valeurs
//! calculées à la main.
//!
//! À la main : 25 images par seconde, soit 3 600 périodes de 90 kHz par image, et 90 000 bit/s, soit un
//! bit par période.

mod naive_vbv;

use std::path::Path;

use ma_buffer::messages::{self, DPB_OVERFLOW, VBV_OVERFLOW, VBV_RATE, VBV_RULES, VBV_UNDERFLOW};
use ma_buffer::{Buf, DpbClock, NoModel, Sink, Vbv, VbvIntervals, VbvParams, VbvPicture};
use ma_core::{
    AxisTime, Codec, Episode, EpisodeRule, Message, Mpeg2Cadence, Param, Rational, Severity,
    UnjudgedWhy,
};
use ma_es::{StoredParam, au_timings, framer, param_set_ids, units};
use ma_testkit::{corpus_file, ffmpeg_es};
use ma_trace::covers;
use naive_vbv::{Fault, Picture, Test};

const OPEN: u16 = 0xFFFF;

#[derive(Debug, Default)]
struct Log {
    /// (instant, octets).
    levels: Vec<(i64, u64)>,
    faults: Vec<Fault>,
    unjudged: Vec<(UnjudgedWhy, u32)>,
    /// Remplissage au retrait de chaque image.
    held: Vec<(u32, Option<u64>)>,
}

impl Sink for Log {
    fn held(&mut self, _: Buf, decode_idx: u32, bytes: Option<u64>) {
        self.held.push((decode_idx, bytes));
    }

    fn level(&mut self, buf: Buf, t: i64, bytes: u64) {
        assert_eq!(buf, Buf::Vbv);
        self.levels.push((t, bytes));
    }

    fn fault(&mut self, rule: &'static EpisodeRule, decode_idx: u32, _: i64, value: i64) {
        self.faults.push((rule.def.id, decode_idx, value));
    }

    fn unjudged(&mut self, why: UnjudgedWhy, decode_idx: u32, _: i64) {
        self.unjudged.push((why, decode_idx));
    }
}

impl Log {
    /// Rien à redire, hors des deux bords.
    fn clean(&self) -> bool {
        let edges = |(why, _): &(UnjudgedWhy, u32)| *why == UnjudgedWhy::StreamEdge;
        self.faults.is_empty() && self.unjudged.iter().all(edges)
    }

    fn sorted(mut self) -> Log {
        self.faults.sort_unstable();
        self
    }
}

fn params(size_bits: u64, rate: u64) -> VbvParams {
    VbvParams {
        size_bits,
        rate,
        low_delay: false,
        picture: Rational { num: 1, den: 25 },
    }
}

/// Image de `bits`, dont 100 d'en-têtes, qui dure une trame.
fn picture(decode_idx: u32, bits: u64, delay: u16) -> VbvPicture {
    VbvPicture {
        decode_idx,
        time: i64::from(decode_idx) * 1_080_000,
        header_bits: 100,
        body_bits: bits - 100,
        delay,
        halves: Some(2),
    }
}

/// Simulation, avec une sauvegarde après chaque image que `cut` désigne.
fn run_cut(p: VbvParams, pictures: &[VbvPicture], cut: impl Fn(u32) -> bool) -> Log {
    let mut out = Log::default();
    let mut v = Vbv::new(p, true).unwrap();
    for x in pictures {
        v.push(x, &mut out);
        if cut(x.decode_idx) {
            v = Vbv::restore(&v.save()).unwrap();
        }
    }
    v.finish(true, &mut out);
    out
}

fn run(p: VbvParams, pictures: &[VbvPicture]) -> Log {
    run_cut(p, pictures, |_| false)
}

// ── Simulation naïve ──────────────────────────────────────────────────────────

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }
}

/// Suite proche des limites : tailles autour du débit, et délais qui suivent les tailles, avec des écarts.
fn random(r: &mut Rng) -> (Test, Vec<Picture>) {
    let half = [(1, 50), (1_001, 60_000), (1, 60), (1_001, 48_000)];
    let half = half[usize::try_from(r.below(4)).unwrap()];
    // Une demi-période apporte un nombre entier de bits, sans quoi la simulation naïve ne compte pas.
    let rate = i128::from(1 + r.below(8)) * 60_000 * half.1 / 1_000;
    let per_half = rate * half.0 / half.1;
    let size = per_half * i128::from(3 + r.below(20));
    let open = r.one_in(2);
    let low_delay = r.one_in(3);
    let mut pictures = Vec::new();
    // Contenu visé au retrait, en délai : au plus la taille du buffer.
    let most = i128::from(0xFFFEu32).min(size * 90_000 / rate);
    let mut delay = most / 2;
    let mut last_entry = 0;
    let mut at = 0;
    let one = i128::from(r.below(2));
    for _ in 0..2 + r.below(40) {
        let halves = i128::from(1 + r.below(3));
        let own = per_half * halves * i128::from(20 + r.below(180)) / 100;
        let own = if r.one_in(12) { own * 3 } else { own };
        let header = 32 + i128::from(r.below(200));
        // Instant d'examen et entrée, en 90 kHz ; l'entrée ne recule jamais.
        let sent = own * 90_000 / rate;
        let slack = i128::from(r.below(200)) - 100;
        let entry = (last_entry + sent + slack * one)
            .max(last_entry)
            .max(at - most - i128::from(r.below(400)));
        delay = (at - entry).clamp(0, 0xFFFE);
        let entry = at - delay;
        // Un retrait placé avant l'entrée précédente la ferait reculer.
        if entry < last_entry && !open {
            break;
        }
        last_entry = entry;
        pictures.push(Picture {
            header,
            body: own,
            delay: (!open).then_some(delay),
            halves,
        });
        at += halves * 90_000 * half.0 / half.1;
    }
    let _ = delay;
    let t = Test {
        size,
        rate,
        half,
        low_delay: low_delay && open,
    };
    (t, pictures)
}

fn small<T: TryFrom<i128>>(v: i128) -> T {
    T::try_from(v).unwrap_or_else(|_| panic!("{v}"))
}

fn input(t: &Test, pictures: &[Picture]) -> (VbvParams, Vec<VbvPicture>) {
    let p = VbvParams {
        size_bits: small(t.size),
        rate: small(t.rate),
        low_delay: t.low_delay,
        picture: Rational {
            num: small(t.half.0 * 2),
            den: small(t.half.1),
        },
    };
    let all = (0..).zip(pictures).map(|(n, x)| VbvPicture {
        decode_idx: n,
        time: n.into(),
        header_bits: small(x.header),
        body_bits: small(x.body),
        delay: x.delay.map_or(OPEN, small),
        halves: Some(small(x.halves)),
    });
    (p, all.collect())
}

#[test]
#[covers("VBV.MODEL.01")]
fn vbv_equals_naive() {
    let (mut faulty, mut clean) = ([0; 3], 0);
    for seed in 1..=6_000 {
        let r = &mut Rng(0x9E37_79B9_7F4A_7C15_u64.wrapping_mul(seed));
        let (t, pictures) = random(r);
        if pictures.is_empty() {
            continue;
        }
        let mut expected = naive_vbv::simulate(&t, &pictures);
        expected.faults.sort_unstable();
        let (p, given) = input(&t, &pictures);
        let every = 1 + r.below(5);
        let got = run_cut(p, &given, |n| u64::from(n) % every == 0).sorted();
        assert_eq!(got.faults, expected.faults, "graine {seed} : {t:?}");
        let levels: Vec<_> = got.levels.chunks(2).map(|l| (l[0].1, l[1].1)).collect();
        assert_eq!(levels, expected.levels, "graine {seed} : {t:?}");
        let ids = ["buf-vbv-overflow", "buf-vbv-underflow", "buf-vbv-rate"];
        for (n, id) in faulty.iter_mut().zip(ids) {
            *n += usize::from(expected.faults.iter().any(|f| f.0 == id));
        }
        clean += usize::from(expected.faults.is_empty());
    }
    // Chaque règle est vraiment essayée, et le silence aussi.
    assert!(
        faulty.iter().all(|&n| n > 300) && clean > 300,
        "{faulty:?} {clean}"
    );
}

// ── Corpus ────────────────────────────────────────────────────────────────────

/// Images codées d'un flux MPEG-2, et leur séquence.
fn stream(name: &str) -> (VbvParams, Vec<VbvPicture>) {
    let codec = Codec::Mpeg2;
    let es = ffmpeg_es(&corpus_file(name));
    let mut seq = ma_mpeg2v::Context::new();
    for (_, u) in units(codec, &es).take(2) {
        seq.parse(u, true, &mut ma_bits::Fast);
    }
    let seq = seq.sequence().unwrap();
    let rate = seq.frame_rate().unwrap();
    let p = VbvParams {
        size_bits: seq.vbv_buffer_size.into(),
        rate: u64::from(seq.bit_rate) * 400,
        low_delay: seq.low_delay.unwrap(),
        picture: Rational {
            num: rate.1.into(),
            den: rate.0.into(),
        },
    };
    // Bloc de séquence : en-tête et extension.
    let (at, first) = units(codec, &es).next().unwrap();
    assert_eq!(first[0], 0xB3);
    let end = units(codec, &es).nth(2).unwrap().0 - 3;
    let all = [&es[at..end]];
    let params: Vec<_> = param_set_ids(codec, &all)
        .into_iter()
        .zip(&all)
        .filter_map(|(id, bytes)| {
            let (kind, id) = id?;
            Some(StoredParam {
                kind,
                id,
                serial: 0,
                dep: None,
                decode_idx: 0,
                offset: 0,
                bytes,
            })
        })
        .collect();
    let mut f = framer(codec);
    let mut aus = Vec::new();
    f.push(&es, &mut aus);
    f.finish(&mut aus);
    let at = |v: u64| usize::try_from(v).unwrap();
    let mut intervals = VbvIntervals::default();
    let mut out = Vec::new();
    for au in &aus {
        let au = &es[at(au.start)..at(au.end)];
        for t in au_timings(codec, &params, au).unwrap() {
            let n = u32::try_from(out.len()).unwrap();
            out.push(VbvPicture {
                decode_idx: n,
                time: n.into(),
                header_bits: u64::from(t.header_bytes) * 8,
                body_bits: u64::from(t.nal_bytes - t.header_bytes) * 8,
                delay: t.vbv_delay.unwrap(),
                halves: intervals.next(&t.cadence.unwrap()),
            });
        }
    }
    (p, out)
}

#[test]
#[covers("VBV.MODEL.01")]
fn vbv_clean_cbr_vbr() {
    for (name, open) in [
        ("mpeg2_vbv_cbr", false),
        ("mpeg2_vbv_vbr", true),
        ("mpeg2_pulldown", true),
    ] {
        let (p, pictures) = stream(name);
        assert!(pictures.iter().all(|x| (x.delay == OPEN) == open), "{name}");
        let out = run_cut(p, &pictures, |n| n % 9 == 4);
        assert!(out.clean(), "{name} : {:?} {:?}", out.faults, out.unjudged);
        assert!(out.levels.len() > 200, "{name}");
        let size = p.size_bits / 8;
        assert!(out.levels.iter().all(|l| l.1 <= size), "{name}");
    }
}

/// Débit et délais de `mpeg2_vbv_cbr` : un débit déclaré plus bas, ou un buffer plus petit, se voit.
#[test]
#[covers("VBV.MODEL.01")]
fn vbv_cbr_with_other_limits_faults() {
    let (p, pictures) = stream("mpeg2_vbv_cbr");
    let low = VbvParams {
        rate: p.rate * 9 / 10,
        ..p
    };
    let out = run(low, &pictures);
    assert!(out.faults.len() > 100 && out.faults.iter().all(|f| f.0 == "buf-vbv-rate"));
    let peak = run(p, &pictures).levels.iter().map(|l| l.1).max().unwrap();
    let small = VbvParams {
        size_bits: peak * 8 * 9 / 10,
        ..p
    };
    let out = run(small, &pictures);
    assert!(!out.faults.is_empty() && out.faults.iter().all(|f| f.0 == "buf-vbv-overflow"));
}

#[test]
#[covers("VBV.MODEL.01")]
fn vbv_under_faults() {
    let (p, pictures) = stream("mpeg2_vbv_under");
    let out = run(p, &pictures);
    let first = out.faults[0];
    assert_eq!(first.0, "buf-vbv-underflow");
    // L'image gonflée est la plus grosse du flux.
    let biggest = pictures.iter().max_by_key(|x| x.body_bits).unwrap();
    assert_eq!(first.1, biggest.decode_idx);
}

// ── Valeurs à la main ─────────────────────────────────────────────────────────

#[test]
#[covers("VBV.MODEL.01")]
fn vbv_ffff_never_overflows() {
    // Images minuscules : le buffer reste plein, et attend.
    let pictures: Vec<_> = (0..100).map(|n| picture(n, 200, OPEN)).collect();
    let out = run(params(16_384, 90_000), &pictures);
    assert!(out.clean() && out.unjudged.is_empty(), "{:?}", out.unjudged);
    assert_eq!(out.levels.len(), 200);
    assert!(
        out.levels
            .chunks(2)
            .all(|l| (l[0].1, l[1].1) == (2_048, 2_023))
    );
}

/// Débit variable, buffer de 7 200 bits : deux images de 7 200 bits, la seconde ne trouve que 3 600 bits.
#[test]
#[covers("VBV.MODEL.01")]
fn vbv_underflow_by_hand() {
    let two = [picture(0, 7_200, OPEN), picture(1, 7_200, OPEN)];
    let out = run(params(7_200, 90_000), &two);
    // Il manque 3 600 bits, soit 40 ms.
    assert_eq!(out.faults, [("buf-vbv-underflow", 1, 1_080_000)]);
    let fits = [picture(0, 7_200, OPEN), picture(1, 3_600, OPEN)];
    assert!(run(params(7_200, 90_000), &fits).clean());
    let over = [picture(0, 7_200, OPEN), picture(1, 3_601, OPEN)];
    let out = run(params(7_200, 90_000), &over);
    assert_eq!(out.faults, [("buf-vbv-underflow", 1, 300)]);
}

/// Débit constant exact, puis chaque règle à une période de 90 kHz de sa limite.
#[test]
#[covers("VBV.MODEL.01")]
fn vbv_delay_limits_by_hand() {
    let same = |delay: u16| -> Vec<_> { (0..6).map(|n| picture(n, 3_600, delay)).collect() };
    // Au retrait : 100 bits d'en-têtes de cette image, arrivés avant son code, et `delay` bits.
    let out = run(params(7_300, 90_000), &same(7_200));
    assert!(out.clean(), "{:?}", out.faults);
    assert_eq!(out.levels[0].1, 7_300u64.div_ceil(8));
    // Un bit de trop : dans l'arrondi du délai. Deux : non.
    assert!(run(params(7_299, 90_000), &same(7_200)).clean());
    let out = run(params(7_298, 90_000), &same(7_200));
    assert_eq!(out.faults[0], ("buf-vbv-overflow", 0, 7_300));
    // Dernier bit de l'image : 3 500 bits après son code, plus l'arrondi.
    assert!(run(params(7_300, 90_000), &same(3_499)).clean());
    let out = run(params(7_300, 90_000), &same(3_498));
    assert_eq!(out.faults[0], ("buf-vbv-underflow", 0, 600));
    // 3 600 bits en 3 600 périodes, plus une : 89 976 bit/s suffisent, 89 975 non.
    assert!(run(params(7_300, 89_976), &same(7_200)).clean());
    let out = run(params(7_300, 89_975), &same(7_200));
    assert_eq!(out.faults[0], ("buf-vbv-rate", 0, 90_000));
}

/// Code d'image entré avant celui de l'image précédente : le débit serait infini.
#[test]
fn vbv_entry_going_back_is_a_rate_fault() {
    let mut pictures: Vec<_> = (0..6).map(|n| picture(n, 3_600, 7_200)).collect();
    pictures[3].delay = 20_000;
    let out = run(params(1 << 20, 90_000), &pictures);
    assert!(
        out.faults.contains(&("buf-vbv-rate", 2, 324_000_000)),
        "{:?}",
        out.faults
    );
    assert!(out.faults.iter().all(|f| f.0 == "buf-vbv-rate"));
    // À 3 600, tout y est jusqu'au code 3, et la moitié du segment suivant : 12 700 bits, moins 3 600.
    assert_eq!(out.levels[2].1, 9_100u64.div_ceil(8));
}

/// Un code d'image entre à l'instant même du retrait : une période plus tôt, il manque un bit.
#[test]
fn vbv_keeps_what_dates_the_next_removal() {
    let mut pictures: Vec<_> = (0..5).map(|n| picture(n, 3_600, 0)).collect();
    pictures[0].header_bits = 50;
    let out = run(params(99, 90_000), &pictures);
    assert!(out.faults.iter().all(|f| f.0 != "buf-vbv-overflow"));
    let out = run(params(98, 90_000), &pictures);
    assert!(out.faults.contains(&("buf-vbv-overflow", 1, 100)));
}

#[test]
#[covers("VBV.MODEL.01")]
fn vbv_low_delay_silent() {
    let p = VbvParams {
        low_delay: true,
        ..params(7_200, 90_000)
    };
    // Grosse image en débit variable : le buffer est examiné plus tard, sans faute (C.7).
    let late = [
        picture(0, 7_200, OPEN),
        picture(1, 7_200, OPEN),
        picture(2, 3_600, OPEN),
    ];
    let out = run(p, &late);
    assert!(out.clean() && out.unjudged.is_empty(), "{:?}", out.faults);
    // Plus grosse que le buffer, elle n'y tiendra jamais.
    let out = run(p, &[picture(0, 7_201, OPEN), picture(1, 200, OPEN)]);
    assert_eq!(out.faults, [("buf-vbv-overflow", 0, 7_201)]);
    // En `vbv_delay`, l'instant du retrait n'est plus connu : dit, sans faute.
    let p = VbvParams {
        low_delay: true,
        ..params(20_000, 90_000)
    };
    let pictures: Vec<_> = (0..6).map(|n| picture(n, 3_600, 3_000)).collect();
    let out = run(p, &pictures);
    assert!(out.faults.is_empty(), "{:?}", out.faults);
    assert!(out.unjudged.contains(&(UnjudgedWhy::RemovalLate, 0)));
}

#[test]
#[covers("VBV.MODEL.01")]
fn vbv_first_and_last_not_judged() {
    // La dernière image ne peut pas être jugée en retard : rien ne dit quand ses bits entrent.
    let mut pictures: Vec<_> = (0..5).map(|n| picture(n, 3_600, 7_200)).collect();
    pictures[4].body_bits = 1 << 30;
    let out = run(params(7_300, 90_000), &pictures);
    assert!(out.clean(), "{:?}", out.faults);
    assert_eq!(out.unjudged, [(UnjudgedWhy::StreamEdge, 4)]);
    // La première, après un accès au hasard, a un intervalle inconnu : la suite repart d'elle-même.
    pictures[0].halves = None;
    let out = run(params(7_300, 90_000), &pictures);
    let edge = |n| (UnjudgedWhy::StreamEdge, n);
    assert_eq!(
        (out.faults.len(), out.unjudged),
        (0, vec![edge(0), edge(4)])
    );
    // Plus loin, un intervalle inconnu n'est pas un bord.
    pictures[2].halves = None;
    let out = run(params(7_300, 90_000), &pictures);
    assert_eq!(
        out.unjudged,
        [edge(0), (UnjudgedWhy::NoSchedule, 2), edge(4)]
    );
}

#[test]
fn vbv_mode_change_and_loss_restart() {
    let mut pictures: Vec<_> = (0..8).map(|n| picture(n, 3_600, 7_200)).collect();
    for x in &mut pictures[4..] {
        x.delay = OPEN;
    }
    let out = run(params(7_300, 90_000), &pictures);
    assert_eq!(out.faults, []);
    let unknown = |n| (UnjudgedWhy::UnknownFill, n);
    let after = |why| [(why, 4), unknown(4), unknown(5), unknown(6), unknown(7)];
    assert_eq!(out.unjudged, after(UnjudgedWhy::MixedDelays));
    let mut out = Log::default();
    let mut v = Vbv::new(params(7_300, 90_000), true).unwrap();
    for x in &pictures[..3] {
        v.push(x, &mut out);
    }
    v.skip(UnjudgedWhy::Loss, 3, 0, &mut out);
    for x in &pictures[4..] {
        v.push(x, &mut out);
    }
    v.finish(true, &mut out);
    assert_eq!(out.faults, []);
    let mut want = after(UnjudgedWhy::Loss);
    want[0].1 = 3;
    assert_eq!(out.unjudged, want);
    // Après une perte, l'intervalle de la première image est inconnu, comme au départ ; dans une paire
    // de champs, celui du second.
    for unknown in [0, 1] {
        let mut out = Log::default();
        let mut v = Vbv::new(params(7_300, 90_000), true).unwrap();
        for _ in 0..2 {
            for (n, x) in pictures[..4].iter().enumerate() {
                let halves = x.halves.filter(|_| n != unknown);
                v.push(&VbvPicture { halves, ..*x }, &mut out);
            }
            v.skip(UnjudgedWhy::Loss, 4, 0, &mut out);
        }
        let edge = (UnjudgedWhy::StreamEdge, u32::try_from(unknown).unwrap());
        let again = (UnjudgedWhy::SequenceEdge, edge.1);
        let loss = (UnjudgedWhy::Loss, 4);
        assert_eq!(out.unjudged, [edge, loss, again, loss]);
    }
}

/// À 0xFFFF, un buffer pris en route n'est pas supposé plein : son contenu ne se dit que s'il est connu, et il vaut
/// alors celui de la suite entière.
#[test]
#[covers("EXP.TIMING.01")]
fn an_open_vbv_joined_midway_has_no_invented_level() {
    let (mut silent, mut known) = (0, 0);
    for seed in 1..=3_000 {
        let r = &mut Rng(0x9E37_79B9_7F4A_7C15_u64.wrapping_mul(seed));
        let (t, mut pictures) = random(r);
        if r.one_in(2) {
            // Images légères : le buffer finit par se remplir.
            for x in &mut pictures {
                x.body /= 3;
            }
        }
        let (p, given) = input(&t, &pictures);
        if given.len() < 4 || given[0].delay != OPEN {
            continue;
        }
        let at = given.len() / 3;
        let whole = run(p, &given);
        let before = |f: &Fault| f.0 == "buf-vbv-underflow" && (f.1 as usize) < at;
        if whole.faults.iter().any(before) {
            // Il manque des bits d'images déjà perdues : la suite entière compte une dette, pas un contenu.
            continue;
        }
        let whole = whole.held;
        let mut lost = Log::default();
        let mut v = Vbv::new(p, true).unwrap();
        for x in &given[..at] {
            v.push(x, &mut lost);
        }
        v.skip(UnjudgedWhy::Loss, 0, 0, &mut lost);
        lost.held.clear();
        let mut v = Vbv::restore(&v.save()).unwrap();
        let mut late = Log::default();
        let mut joined = Vbv::new(p, true).unwrap().joined();
        for x in &given[at..] {
            v.push(x, &mut lost);
            joined.push(x, &mut late);
        }
        assert_eq!(lost.held, late.held);
        assert_eq!(lost.held.len(), given.len() - at);
        // La courbe non plus ne montre pas un contenu supposé plein.
        let times: Vec<_> = late.levels.chunks(2).map(|l| l[0].0).collect();
        let shown = |h: &&(u32, Option<u64>)| h.1.is_some();
        let sure: Vec<_> = late.held.iter().filter(shown).map(|h| h.0.into()).collect();
        if p.low_delay {
            // Une image en retard y est, à un instant que le modèle a choisi.
            assert!(sure.iter().all(|t| times.contains(t)), "graine {seed}");
            let first = late.held.iter().position(|h| h.1.is_some());
            let before = given.len() - times.len() - at;
            assert!(first.is_none_or(|f| before <= f), "graine {seed}");
            assert_eq!(before == 0, late.held[0].1.is_some(), "graine {seed}");
        } else {
            assert_eq!(times, sure, "graine {seed} : {t:?}");
        }
        for (got, want) in lost.held.iter().zip(&whole[at..]) {
            if got.1.is_some() {
                assert_eq!(got, want, "graine {seed} : {t:?}");
                known += 1;
            } else {
                silent += 1;
            }
        }
    }
    assert!(silent > 1_000 && known > 1_000, "{silent} {known}");
}

/// À 0xFFFF, une image que le contenu inconnu ne suffit peut-être pas à porter n'est pas jugée. Elle l'est dès que le
/// moins qu'il puisse être suffit, ou si même un buffer plein ne suffit pas.
#[test]
#[covers("VBV.MODEL.01")]
fn an_unknown_fill_is_not_judged() {
    let joined = |pictures: &[VbvPicture]| {
        let mut out = Log::default();
        let mut v = Vbv::new(params(7_300, 90_000), true).unwrap().joined();
        for x in pictures {
            v.push(x, &mut out);
        }
        v.finish(true, &mut out);
        out
    };
    let unknown = |n| (UnjudgedWhy::UnknownFill, n);
    // Autant de bits qu'il en entre : le contenu n'est jamais connu.
    let even: Vec<_> = (0..50).map(|n| picture(n, 3_600, OPEN)).collect();
    let out = joined(&even);
    assert_eq!(out.faults, []);
    assert_eq!(out.unjudged, (0..50).map(unknown).collect::<Vec<_>>());
    // Des images légères : il se remplit, et la première seule reste en doute.
    let light: Vec<_> = (0..50).map(|n| picture(n, 200, OPEN)).collect();
    let out = joined(&light);
    assert_eq!((out.faults, out.unjudged), (vec![], vec![unknown(0)]));
    // Plus grosse que le buffer : en défaut, quel que soit le contenu.
    let huge = [picture(0, 7_301, OPEN), picture(1, 200, OPEN)];
    let out = joined(&huge);
    assert_eq!(out.faults.len(), 1, "{:?}", out.faults);
    assert!(!out.unjudged.contains(&unknown(0)), "{:?}", out.unjudged);
}

/// Un intervalle inconnu ne vide pas le buffer : il n'a pu que se remplir.
#[test]
#[covers("EXP.TIMING.01")]
fn an_unknown_interval_keeps_what_is_left() {
    let mut pictures: Vec<_> = (0..4).map(|n| picture(n, 200, OPEN)).collect();
    pictures[0].halves = None;
    let out = run(params(7_300, 90_000), &pictures);
    let full = Some(7_300u64.div_ceil(8));
    assert_eq!(out.held, [(0, full), (1, None), (2, full), (3, full)]);
}

/// Faible délai : une image retirée plus tard que prévu n'a pas de niveau à son instant de décodage.
#[test]
#[covers("EXP.TIMING.01")]
fn a_late_low_delay_picture_has_no_level() {
    let p = VbvParams {
        low_delay: true,
        ..params(7_200, 90_000)
    };
    let open = [
        picture(0, 7_200, OPEN),
        picture(1, 7_200, OPEN),
        picture(2, 3_600, OPEN),
    ];
    let held = run(p, &open).held;
    assert_eq!(held[0], (0, Some(900)));
    assert_eq!(held[1], (1, None), "{held:?}");
    // Délais écrits : 3 600 bits en 40 ms, retirés 33 ms après leur code de début.
    let p = VbvParams {
        low_delay: true,
        ..params(20_000, 90_000)
    };
    let late: Vec<_> = (0..6).map(|n| picture(n, 3_600, 3_000)).collect();
    let held = run(p, &late).held;
    assert!(held.iter().all(|h| h.1.is_none()), "{held:?}");
    let fine: Vec<_> = (0..6).map(|n| picture(n, 3_600, 7_200)).collect();
    let held = run(p, &fine).held;
    // L'entrée des deux dernières n'est pas datée.
    let known: Vec<_> = held.iter().map(|h| h.1.is_some()).collect();
    assert_eq!(known, [true, true, true, true, false, false], "{held:?}");
}

/// Seuls le vrai début et la vraie fin du flux sont des bords normaux : au milieu, une séquence qui
/// commence ou finit laisse des images non jugées, et le dit autrement.
#[test]
#[covers("VBV.MODEL.01")]
fn vbv_sequence_change_is_not_a_stream_edge() {
    let mut pictures: Vec<_> = (0..5).map(|n| picture(n, 3_600, 7_200)).collect();
    pictures[0].halves = None;
    let (stream, sequence) = (UnjudgedWhy::StreamEdge, UnjudgedWhy::SequenceEdge);
    for (start, end) in [(true, false), (false, false), (false, true)] {
        let mut out = Log::default();
        let mut v = Vbv::new(params(7_300, 90_000), start).unwrap();
        for x in &pictures {
            v.push(x, &mut out);
            v = Vbv::restore(&v.save()).unwrap();
        }
        v.finish(end, &mut out);
        assert_eq!(out.faults, []);
        let of = |edge| if edge { stream } else { sequence };
        assert_eq!(out.unjudged, [(of(start), 0), (of(end), 4)]);
    }
    assert!(stream.is_edge() && !sequence.is_edge());
}

/// Intervalles d'examen de C.9 à C.12, en demi-périodes de trame.
#[test]
#[covers("VBV.MODEL.01")]
fn vbv_pulldown_intervals() {
    #[derive(Clone, Copy, PartialEq)]
    enum S {
        Frame,
        Field,
    }
    use S::{Field, Frame};
    let run = |progressive, low_delay, list: &[(char, S, bool, bool)]| -> Vec<_> {
        let mut v = VbvIntervals::default();
        let of = |&(kind, s, rff, tff): &(char, S, bool, bool)| Mpeg2Cadence {
            progressive,
            low_delay,
            field: s == Field,
            b_picture: kind == 'B',
            repeat_first_field: rff,
            top_field_first: tff,
            ..Mpeg2Cadence::default()
        };
        list.iter().map(|p| v.next(&of(p))).collect()
    };
    let (no, yes) = (false, true);
    // C.9 : une I ou une P dure ce que dit l'I ou la P d'avant ; une B, ce qu'elle dit.
    let c9 = [
        ('I', Frame, yes, yes),
        ('B', Frame, no, no),
        ('P', Frame, yes, no),
        ('B', Frame, yes, no),
        ('B', Frame, yes, yes),
        ('P', Frame, no, no),
        ('P', Frame, no, no),
    ];
    let got = [None, Some(2), Some(6), Some(4), Some(6), Some(4), Some(2)];
    assert_eq!(run(true, false, &c9), got);
    // C.10 : chaque image dit la sienne.
    let c10 = [
        ('I', Frame, yes, yes),
        ('P', Frame, yes, no),
        ('P', Frame, no, no),
    ];
    assert_eq!(run(true, true, &c10), [Some(6), Some(4), Some(2)]);
    // C.11 : trames et champs mêlés.
    let c11 = [
        ('I', Frame, yes, yes),
        ('B', Frame, yes, no),
        ('B', Frame, no, no),
        ('P', Frame, no, no),
        ('P', Frame, yes, no),
        ('P', Field, no, no),
        ('P', Field, no, no),
        ('B', Field, no, no),
        ('B', Field, no, no),
        ('P', Field, no, no),
        ('P', Field, no, no),
        ('P', Frame, yes, no),
        ('P', Frame, no, no),
    ];
    let got = [0, 3, 2, 3, 2, 1, 2, 1, 1, 1, 1, 2, 3].map(|n| (n > 0).then_some(n));
    assert_eq!(run(false, false, &c11), got);
    // Au départ, une paire de champs : seul le second est inconnu.
    let start = [('I', Field, no, no), ('P', Field, no, no)];
    assert_eq!(run(false, false, &start), [Some(1), None]);
    // C.12.
    let c12 = [
        ('I', Field, no, no),
        ('P', Field, no, no),
        ('P', Frame, yes, no),
        ('P', Frame, no, no),
    ];
    assert_eq!(run(false, true, &c12), [Some(1), Some(1), Some(3), Some(2)]);
}

#[test]
fn vbv_without_size_rate_or_clock_has_no_model() {
    let p = params(7_300, 90_000);
    let of = |p| Vbv::new(p, true).err();
    assert_eq!(of(p), None);
    assert_eq!(
        of(VbvParams { size_bits: 0, ..p }),
        Some(NoModel::NothingDeclared)
    );
    assert_eq!(
        of(VbvParams { rate: 0, ..p }),
        Some(NoModel::NothingDeclared)
    );
    let picture = Rational { num: 1, den: 0 };
    assert_eq!(of(VbvParams { picture, ..p }), Some(NoModel::NoClock));
    let picture = Rational {
        num: 1,
        den: u64::MAX,
    };
    assert_eq!(of(VbvParams { picture, ..p }), Some(NoModel::Extreme));
}

/// Valeurs extrêmes et suites sans fin : ni panique, ni attente sans borne.
#[test]
fn hostile_vbv_is_bounded() {
    let r = &mut Rng(7);
    let edge = [0, 1, 31, 1 << 32, 1 << 62, u64::MAX];
    let pick = |r: &mut Rng| edge[usize::try_from(r.below(6)).unwrap()];
    for _ in 0..400 {
        let p = VbvParams {
            size_bits: pick(r),
            rate: pick(r),
            low_delay: r.one_in(2),
            picture: Rational {
                num: pick(r),
                den: pick(r),
            },
        };
        let Ok(mut v) = Vbv::new(p, true) else {
            continue;
        };
        let mut out = Log::default();
        for n in 0..200 {
            let delay = if r.one_in(3) {
                OPEN
            } else {
                small(r.below(65_536).into())
            };
            let x = VbvPicture {
                decode_idx: n,
                time: i64::MAX,
                header_bits: pick(r),
                body_bits: pick(r),
                delay,
                halves: (!r.one_in(9)).then_some(small(r.below(256).into())),
            };
            v.push(&x, &mut out);
        }
        assert!(v.save().len() < 40_000);
        v.finish(true, &mut out);
    }
}

#[test]
fn damaged_vbv_state_is_refused() {
    let mut v = Vbv::new(params(7_300, 90_000), true).unwrap();
    for n in 0..5 {
        v.push(&picture(n, 3_600, 7_200), &mut Log::default());
    }
    let good = v.save();
    assert!(Vbv::restore(&good).is_some());
    for n in 0..good.len() {
        assert!(Vbv::restore(&good[..n]).is_none());
        let mut bad = good.clone();
        bad[n] ^= 0x10;
        assert!(Vbv::restore(&bad).is_none());
    }
}

// ── Messages du DPB et du VBV ─────────────────────────────────────────────────

fn episode(rule: &'static EpisodeRule, worst: i64) -> Episode {
    Episode {
        rule,
        segment: 0,
        first_idx: 7,
        last_idx: 9,
        start: AxisTime(0),
        end: AxisTime(2_160_000),
        worst,
        worst_idx: 8,
        count: 2,
    }
}

#[test]
#[covers("HRD.DPB.01", "VBV.MODEL.01")]
fn messages_give_the_value_and_the_limit() {
    let p = params(7_300, 90_000);
    let dpb = |codec| messages::dpb_message(&episode(&DPB_OVERFLOW, 5), 4, codec, DpbClock::Hrd);
    let vbv = |rule, worst| messages::vbv_message(&episode(rule, worst), &p);
    let all = [
        (&DPB_OVERFLOW, dpb(Codec::H264)),
        (&VBV_OVERFLOW, vbv(&VBV_OVERFLOW, 7_301)),
        (&VBV_UNDERFLOW, vbv(&VBV_UNDERFLOW, 27_300)),
        (&VBV_RATE, vbv(&VBV_RATE, 90_100)),
    ];
    for (rule, m) in &all {
        let given: Vec<_> = m.params.iter().map(|p| p.0).collect();
        assert_eq!(given, rule.def.params, "{}", rule.def.id);
        assert_eq!((m.severity, m.sub_family), (Severity::Error, "buffer"));
    }
    let value = |m: &Message, name: &str| {
        let found = m.params.iter().find(|p| p.0 == name);
        found.map(|p| p.1.clone()).unwrap()
    };
    let text = |t: &str| Param::Text(t.into());
    // La clause suit ce qui date les sorties.
    for (clock, h264, hevc) in [
        (DpbClock::Hrd, "H.264 §C.3", "H.265 §C.4"),
        (DpbClock::Stamps, "H.222.0 §2.14.3.1", "H.222.0 §2.17.2"),
        (DpbClock::Order, "H.264 §C.4", "H.265 §C.5"),
    ] {
        for (codec, clause) in [(Codec::H264, h264), (Codec::Hevc, hevc)] {
            let m = messages::dpb_message(&episode(&DPB_OVERFLOW, 5), 4, codec, clock);
            assert_eq!(value(&m, "clause"), text(clause));
        }
    }
    let [dpb_h264, over, under, rate] = all.map(|(_, m)| m);
    let of = |m: &Message, names: [&str; 2]| names.map(|n| value(m, n));
    assert_eq!(of(&dpb_h264, ["worst", "size"]), [5, 4].map(Param::UInt));
    assert_eq!(value(&dpb_h264, "clause"), text("H.264 §C.3"));
    assert_eq!(value(&dpb(Codec::Hevc), "clause"), text("H.265 §C.4"));
    assert_eq!(
        of(&over, ["worst", "size"]),
        [7_301, 7_300].map(Param::UInt)
    );
    assert_eq!(value(&under, "worst"), Param::UInt(1));
    assert_eq!(value(&under, "frac"), text("012"));
    assert_eq!(
        of(&rate, ["worst", "limit"]),
        [90_100, 90_000].map(Param::UInt)
    );
    assert_eq!(value(&rate, "clause"), text("H.262 annexe C"));
}

#[test]
#[covers("RPT.HINT.01", "I18N.KEYS.01")]
fn dpb_and_vbv_texts_exist_in_both_languages() {
    let locales = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
    let rules = [&DPB_OVERFLOW].into_iter().chain(VBV_RULES);
    let defs: Vec<_> = rules.clone().map(|r| r.def).collect();
    let missing = ma_testkit::check_catalog(&defs, &locales);
    assert_eq!(missing, Vec::<String>::new());
    for lang in ["fr", "en"] {
        let file = locales.join(lang).join("engine.ftl");
        let entries = ma_testkit::read_entries(&file).unwrap();
        for rule in rules.clone() {
            assert_eq!(rule.hint, format!("{}-hint", rule.def.id));
            let hint = entries.iter().find(|e| e.id == rule.hint).unwrap();
            assert!(!hint.text.is_empty() && hint.vars.is_empty(), "{}", hint.id);
        }
    }
}
