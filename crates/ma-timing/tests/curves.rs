//! Écart à la cadence, écart audio/vidéo et chiffres clés, sur des horodatages calculés à la main.
//! Les cadences en 1001 ne sont couvertes qu'ici : le corpus n'en a pas.

use ma_timing::{
    AudioCurve, AudioGap, AudioPoint, AxisTime, CadenceGap, CadenceSource, MeanRate, NotApplicable,
    Rational, Stats, StatsBuilder, TICKS, av_gap, cadence, to_ticks,
};
use ma_trace::covers;

use CadenceSource::{Declared, Measured, Recognised};

const fn r(num: u64, den: u64) -> Rational {
    Rational { num, den }
}

const FILM: Rational = r(24_000, 1001);
const NTSC: Rational = r(30_000, 1001);
const PAL: Rational = r(25, 1);
/// Tick de PTS d'un TS, en secondes.
const TS: Rational = r(1, 90_000);
/// Tick de 90 kHz, en ticks de 27 MHz.
const TICK90: i64 = 300;
const MS: i64 = TICKS / 1000;
const HOUR_MS: i64 = 3_600_000;

/// Écarts d'images (PTS en 90 kHz, trames affichées).
fn gaps(rate: Rational, pictures: impl IntoIterator<Item = (i64, u8)>) -> Vec<i64> {
    let mut g = CadenceGap::new(rate);
    pictures
        .into_iter()
        .map(|(pts, fields)| g.push(pts, fields, TS))
        .collect()
}

/// Chiffres clés d'un seul tronçon de points (instant, valeur).
fn stats(points: impl IntoIterator<Item = (i64, i64)>) -> Stats {
    let mut s = StatsBuilder::new();
    for (t, v) in points {
        s.push(0, AxisTime(t), v);
    }
    s.finish().unwrap()
}

fn assert_slope(s: &Stats, expected: f64) {
    let slope = s.slope_ms_per_hour.unwrap();
    assert!((slope - expected).abs() <= 1.0, "{slope} ms/h");
}

/// Bruit reproductible dans ±`max`.
fn noise(max: i64) -> impl FnMut() -> i64 {
    let mut x = 0x2545_F491_4F6C_DD1D_u64;
    move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        i64::try_from(x % (2 * max.unsigned_abs() + 1)).unwrap() - max
    }
}

#[test]
#[covers("TIME.CADENCE.01")]
fn film_rate_gap_at_most_one_tick() {
    // 24 h ; une image dure 3 753,75 ticks : 3 753 ou 3 754 après arrondi.
    let n = 24 * 3600 * 24_000 / 1001;
    for first in 0..4 {
        let pts = |i: i64| (first + i) * 15_015 / 4;
        let all = gaps(FILM, (0..n).map(|i| (pts(i), 2)));
        assert!(all.iter().all(|g| g.abs() <= TICK90), "phase {first}");
        let s = stats((0..n).map(|i| pts(i) * TICK90).zip(all));
        assert!(s.slope_ms_per_hour.unwrap().abs() < 0.001);
    }
}

#[test]
#[covers("TIME.CADENCE.01", "TIME.STATS.01")]
fn repeated_picture_steps_40ms() {
    // L'image 10 reste deux fois plus longtemps, sans que le flux le déclare.
    let all = gaps(PAL, (0..20).map(|i| ((i + i64::from(i > 10)) * 3600, 2)));
    assert!(all[..=10].iter().all(|g| *g == 0));
    assert!(all[11..].iter().all(|g| *g == 40 * MS));
    let s = stats((0..).map(|i| i * 40 * MS).zip(all));
    assert_eq!((s.min, s.max, s.max_step), (0, 40 * MS, 40 * MS));
    // Déclaré (`pic_struct` = 7) : aucun écart.
    let all = gaps(
        PAL,
        (0..20).map(|i| ((i + i64::from(i > 10)) * 3600, if i == 10 { 4 } else { 2 })),
    );
    assert!(all.iter().all(|g| *g == 0));
}

#[test]
#[covers("TIME.CADENCE.01")]
fn pulldown_has_no_gap() {
    // 3:2 vers 29,97 images/s : une trame dure 1 501,5 ticks.
    let mut fields = 0;
    let pictures: Vec<_> = (0..100_000)
        .map(|i| {
            let shown = if i % 2 == 0 { 3 } else { 2 };
            let pts = fields * 3003 / 2;
            fields += i64::from(shown);
            (pts, shown)
        })
        .collect();
    assert!(gaps(NTSC, pictures).iter().all(|g| g.abs() <= TICK90));
    // Trames codées seules, 50 par seconde : la cadence donnée est celle des images entières.
    let all = gaps(PAL, (0..100).map(|i| (i * 1800, 1)));
    assert!(all.iter().all(|g| *g == 0));
}

#[test]
#[covers("TIME.CADENCE.01")]
fn unknown_fields_deduced_from_pts() {
    // Tout inconnu (piste chiffrée) : la dérive reste visible, au tick près.
    let drift = |i: i64| i / 100;
    let mut g = CadenceGap::new(PAL);
    for i in 0..10_000 {
        assert_eq!(g.push(i * 3600 + drift(i), 0, TS), drift(i) * TICK90);
    }
    assert_eq!(g.deduced(), 9_999);
    // 23,976 images/s, et 3:2 non déclaré : aucun écart non plus.
    let all = gaps(FILM, (0..10_000).map(|i| (i * 15_015 / 4, 0)));
    assert!(all.iter().all(|g| g.abs() <= TICK90));
    let all = gaps(
        NTSC,
        (0..10_000).map(|i| ((i * 2 + (i + 1) / 2) * 3003 / 2, 0)),
    );
    assert!(all.iter().all(|g| g.abs() <= TICK90));
    // Une seule inconnue : ni avance nulle (+40 ms), ni 2 supposé (+20 ms).
    let all = gaps(PAL, [(0, 2), (3600, 0), (9000, 2), (12_600, 2)]);
    assert_eq!(all, [0; 4]);
    // PTS égal ou en recul : une trame au moins.
    assert_eq!(gaps(PAL, [(0, 0), (0, 0)]), [0, -20 * MS]);
    // À mi-chemin de deux nombres de trames, l'aller et le retour s'annulent.
    let all = gaps(
        PAL,
        [(0, 0), (4500, 0), (7200, 0), (11_700, 0), (14_400, 0)],
    );
    assert_eq!(all, [0, 10 * MS, 0, 10 * MS, 0]);
    // Une durée connue ne compte pas comme déduite ; la dernière image n'a encore rien avancé.
    let mut g = CadenceGap::new(PAL);
    for (i, fields) in [2, 0, 2, 0].into_iter().enumerate() {
        g.push(i64::try_from(i).unwrap() * 3600, fields, TS);
    }
    assert_eq!(g.deduced(), 1);
}

#[test]
#[covers("TIME.CADENCE.01")]
fn restart_opens_a_new_reference() {
    let mut g = CadenceGap::new(PAL);
    g.push(0, 2, TS);
    assert_eq!(g.push(4500, 2, TS), 10 * MS);
    g.restart();
    assert_eq!(g.push(900_000, 2, TS), 0);
    assert_eq!(g.push(903_600, 2, TS), 0);
    // Au plus proche : 3 ticks de 44,1 kHz font 1 836,73 ticks.
    assert_eq!(to_ticks(3, r(1, 44_100)), 1837);
    assert_eq!(to_ticks(-3, r(1, 44_100)), -1837);
    // Horloge d'un MP4 : 1 001 ticks de 24 000 Hz par image.
    let mut g = CadenceGap::new(FILM);
    assert!((-5..5000).all(|i| g.push(i * 1001, 2, r(1, 24_000)) == 0));
}

#[test]
#[covers("TIME.CADENCE.01")]
fn recognised_at_200ppm_not_201() {
    let of = |ppm: i64, std: Rational| {
        let num = std.num * u64::try_from(1_000_000 + ppm).unwrap();
        cadence(None, false, Some(r(num, std.den * 1_000_000))).unwrap()
    };
    let standard = [
        FILM,
        r(24, 1),
        PAL,
        NTSC,
        r(30, 1),
        r(48, 1),
        r(50, 1),
        r(60_000, 1001),
        r(60, 1),
        r(100, 1),
        r(120_000, 1001),
        r(120, 1),
    ];
    for std in standard {
        for ppm in [-200_i32, -7, 0, 200] {
            assert_eq!(of(ppm.into(), std), (std, Recognised { ppm }));
        }
        for ppm in [-201, 201] {
            assert_eq!(of(ppm, std).1, Measured, "{std:?}");
        }
    }
    // Juste au-dessus du seuil : pas arrondi à 200.
    let mean = r(25 * 10_002_001, 10_000_000);
    assert_eq!(cadence(None, false, Some(mean)), Ok((mean, Measured)));
    // La cadence déclarée l'emporte sur la moyenne ; un terme nul n'est pas une déclaration.
    let mean = Some(r(24, 1));
    assert_eq!(cadence(Some(PAL), false, mean), Ok((PAL, Declared)));
    assert_eq!(
        cadence(Some(r(0, 1)), false, mean),
        Ok((r(24, 1), Recognised { ppm: 0 }))
    );
}

#[test]
#[covers("TIME.CADENCE.01")]
fn declared_variable_not_applicable() {
    let why = Err(NotApplicable::VariableRate);
    assert_eq!(cadence(Some(PAL), true, Some(PAL)), why);
    assert_eq!(cadence(None, true, None), why);
}

#[test]
#[covers("TIME.CADENCE.01")]
fn single_picture_not_applicable() {
    let of = |pts: &[i64]| {
        let mut m = MeanRate::default();
        for p in pts {
            m.push(*p, 2, TS);
        }
        cadence(Some(PAL), false, m.rate())
    };
    let why = Err(NotApplicable::TooFewPictures);
    assert_eq!(of(&[]), why);
    assert_eq!(of(&[900]), why);
    assert_eq!(of(&[900, 900]), why);
    assert_eq!(of(&[0, 3600]), Ok((PAL, Declared)));
}

#[test]
#[covers("TIME.CADENCE.01")]
fn mean_counts_shown_fields() {
    let mean = |pictures: &[(i64, u8)]| {
        let mut m = MeanRate::default();
        for (pts, fields) in pictures {
            m.push(*pts, *fields, TS);
        }
        m.rate()
    };
    // 3:2 : la moyenne est celle des images affichées, pas des images codées.
    let pulldown = [(0, 3), (4500, 2), (7500, 3), (12_000, 2), (15_000, 3)];
    assert_eq!(mean(&pulldown), Some(r(30, 1)));
    // Durées inconnues : images codées.
    assert_eq!(mean(&pulldown.map(|p| (p.0, 0))), Some(r(24, 1)));
    // Une inconnue parmi des connues : son pas est écarté.
    assert_eq!(
        mean(&[(0, 2), (3600, 2), (7200, 0), (12_600, 2), (16_200, 2)]),
        Some(PAL)
    );
    // Aucun pas d'un tronçon à l'autre.
    let mut m = MeanRate::default();
    for pts in [0, 3600] {
        m.push(pts, 2, TS);
    }
    m.restart();
    for pts in [9_000_000, 9_003_600] {
        m.push(pts, 2, TS);
    }
    assert_eq!(m.rate(), Some(PAL));
}

#[test]
#[covers("TIME.CADENCE.01")]
fn measured_has_no_slope() {
    // 24,5 images/s : hors de toute cadence normalisée.
    let pts = |i: i64| i * 180_000 / 49;
    let mut m = MeanRate::default();
    for i in 0..5000 {
        m.push(pts(i), 2, TS);
    }
    let (rate, source) = cadence(None, false, m.rate()).unwrap();
    assert_eq!(source, Measured);
    let fill = |mut s: StatsBuilder| {
        let mut g = CadenceGap::new(rate);
        for i in 0..5000 {
            let v = g.push(pts(i), 2, TS);
            assert!(v.abs() <= TICK90);
            s.push(0, AxisTime(pts(i) * TICK90), v);
        }
        s.finish().unwrap()
    };
    assert_eq!(
        fill(StatsBuilder::for_cadence(source)).slope_ms_per_hour,
        None
    );
    for known in [Declared, Recognised { ppm: 3 }] {
        assert!(
            fill(StatsBuilder::for_cadence(known))
                .slope_ms_per_hour
                .is_some()
        );
    }
}

#[test]
#[covers("TIME.STATS.01")]
fn slope_minus_660_with_jitter() {
    let mut jitter = noise(5 * MS);
    let s = stats((0..90_000).map(|i| {
        let t = i * 40 * MS;
        (t, 620 * MS - t * 660 / HOUR_MS + jitter())
    }));
    assert_slope(&s, -660.0);
    assert!(s.max_step.abs() <= 11 * MS);
}

#[test]
#[covers("TIME.STATS.01")]
fn slope_ignores_break() {
    // Deux tronçons à −660 ms/h ; le second repart 3 s plus haut.
    let mut s = StatsBuilder::new();
    for i in 0..90_000 {
        let t = i * 40 * MS;
        let segment = u32::from(i >= 30_000);
        let v = i64::from(segment) * 3000 * MS - t * 660 / HOUR_MS;
        s.push(segment, AxisTime(t), v);
    }
    let s = s.finish().unwrap();
    assert_slope(&s, -660.0);
    assert!(s.max_step.abs() < MS, "la rupture n'est pas une marche");
    assert!(s.max > 2000 * MS && s.min < 0);
}

#[test]
#[covers("TIME.STATS.01")]
fn stats_of_few_points() {
    assert_eq!(StatsBuilder::new().finish(), None);
    let one = stats([(5, -7)]);
    assert_eq!((one.min, one.max, one.max_step), (-7, -7, 0));
    assert_eq!(one.slope_ms_per_hour, None);
    // Un point par tronçon, ou un seul instant : aucune pente.
    let mut s = StatsBuilder::new();
    s.push(0, AxisTime(0), 0);
    s.push(1, AxisTime(9), 9);
    assert_eq!(s.finish().unwrap().slope_ms_per_hour, None);
    assert_eq!(stats([(4, 0), (4, 9)]).slope_ms_per_hour, None);
    // Plus grande marche en valeur absolue, avec son signe.
    assert_eq!(stats([(0, 0), (1, 5), (2, -4), (3, 4)]).max_step, -9);
}

/// Écart A/V à chaque image d'une vidéo parfaite à 25 images/s, l'audio étant fait de trames de
/// 1 152 échantillons à 48 kHz dont le PTS (90 kHz) est donné.
fn av(pictures: i64, audio_pts: impl Fn(i64) -> i64) -> Vec<(i64, i64)> {
    let mut a = AudioGap::new(r(1, 48_000));
    let points = (0..).map(|k| AudioPoint {
        segment: 0,
        pts: audio_pts(k) * TICK90,
        gap: a.push(audio_pts(k), 1152, TS),
    });
    let mut audio = AudioCurve::new(points).unwrap();
    let mut video = CadenceGap::new(PAL);
    (0..pictures)
        .filter_map(|i| {
            let v = video.push(i * 3600, 2, TS);
            let t = i * 3600 * TICK90;
            Some((t, av_gap(v, audio.at(0, t)?)))
        })
        .collect()
}

#[test]
#[covers("TIME.AV.01")]
fn av_constant_offset_is_zero() {
    let all = av(1000, |k| k * 2160 + 18_000);
    // Les 5 premières images précèdent l'audio : pas de valeur.
    assert_eq!(all.len(), 995);
    assert!(all.iter().all(|(_, gap)| *gap == 0));
}

#[test]
#[covers("TIME.AV.01", "TIME.STATS.01")]
fn av_drift_100ms_per_hour() {
    for ms in [100, -100] {
        let all = av(90_000, |k| k * 2160 + k * 2160 * ms / HOUR_MS);
        let last = all.last().unwrap().1;
        assert!((last - ms * MS).abs() < MS, "audio en retard : positif");
        assert_slope(&stats(all), if ms > 0 { 100.0 } else { -100.0 });
    }
}

#[test]
#[covers("TIME.AV.01")]
fn av_no_audio() {
    let none = AudioCurve::new(std::iter::empty());
    assert_eq!(none.err(), Some(NotApplicable::NoAudio));
}

#[test]
#[covers("TIME.AV.01")]
fn audio_frames_not_whole_in_90khz() {
    // 1 024 échantillons à 44,1 kHz : 2 089,795… ticks. Aucune erreur ne s'ajoute en 24 h.
    let mut a = AudioGap::new(r(1, 44_100));
    for k in 0..24 * 3600 * 44_100 / 1024 {
        let gap = a.push(k * 1024 * 90_000 / 44_100, 1024, TS);
        assert!(gap.abs() <= TICK90);
    }
    // Durée inconnue : l'écart est gardé, et compté.
    let mut a = AudioGap::new(TS);
    assert_eq!(a.push(0, 2160, TS), 0);
    assert_eq!(a.push(2250, 0, TS), MS);
    assert_eq!(a.push(9000, 2160, TS), MS);
    assert_eq!(a.push(11_160, 2160, TS), MS);
    assert_eq!(a.deduced(), 1);
    a.restart();
    assert_eq!(a.push(50, 2160, TS), 0);
}

#[test]
#[covers("TIME.AV.01")]
fn audio_interpolated_between_neighbours() {
    let p = |segment, pts, gap| AudioPoint { segment, pts, gap };
    let points = [
        p(0, 10, 0),
        p(0, 20, 5),
        p(1, 5, 100),
        p(1, 15, 80),
        p(3, 0, 7),
    ];
    let mut a = AudioCurve::new(points.into_iter()).unwrap();
    assert_eq!(a.at(0, 9), None);
    assert_eq!(a.at(0, 10), Some(0));
    assert_eq!(a.at(0, 14), Some(2));
    assert_eq!(a.at(0, 20), Some(5));
    // Ni prolongé, ni relié au tronçon suivant.
    assert_eq!(a.at(0, 21), None);
    assert_eq!(a.at(1, 4), None);
    assert_eq!(a.at(1, 10), Some(90));
    assert_eq!(a.at(2, 0), None);
    assert_eq!(a.at(3, 0), Some(7));
    // En arrière : trop tard.
    assert_eq!(a.at(1, 10), None);
}

/// Entrées hostiles : ni panique, ni dépassement.
#[test]
#[covers("TIME.CADENCE.01", "TIME.AV.01", "TIME.STATS.01")]
fn hostile_values_stay_bounded() {
    let terms = [0, 1, 1001, u64::MAX];
    let values = [0, i64::MIN, i64::MAX, 1, -1, i64::MAX, i64::MIN];
    for (num, den) in terms.iter().flat_map(|n| terms.map(|d| (*n, d))) {
        let x = r(num, den);
        let _ = cadence(Some(x), false, Some(x));
        let _ = cadence(None, false, Some(x));
        for tb in [TS, x] {
            let mut g = CadenceGap::new(x);
            let mut a = AudioGap::new(x);
            let mut m = MeanRate::default();
            for v in values {
                let _ = to_ticks(v, tb);
                for fields in [0, 2, u8::MAX] {
                    g.push(v, fields, tb);
                    m.push(v, fields, tb);
                }
                a.push(v, 0, tb);
                a.push(v, u32::MAX, tb);
            }
            let _ = m.rate();
        }
    }
    assert_eq!(
        cadence(None, false, Some(r(1, 0))),
        Err(NotApplicable::UnknownRate)
    );
    let s = stats(values.into_iter().zip(values));
    assert_eq!((s.min, s.max), (i64::MIN, i64::MAX));
    assert!(s.slope_ms_per_hour.unwrap().is_finite());
    let points = [(i64::MIN, i64::MAX), (i64::MAX, i64::MIN)];
    let points = points.map(|(pts, gap)| AudioPoint {
        segment: 0,
        pts,
        gap,
    });
    let mut a = AudioCurve::new(points.into_iter()).unwrap();
    assert!(
        values
            .into_iter()
            .all(|t| a.at(0, t).is_some() || t < i64::MAX)
    );
    assert_eq!(av_gap(i64::MAX, i64::MIN), i64::MIN);
}
