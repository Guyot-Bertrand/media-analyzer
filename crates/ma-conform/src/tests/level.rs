//! Niveaux : tables contre un relevé du texte des normes, puis chaque règle de part et d'autre de
//! sa limite.

use ma_core::facts::{
    DeclaredRate, FactSource, HrdRate, LevelFact, PictureCoding, ProfileFact, TilesFact, VideoFacts,
};
use ma_core::{Chroma, Interp, Ratio, Scan, SeqInfo};

use super::*;
use crate::tables::{h264_limits, h265_cpb_factors, h265_limits, mpeg2_limits};

/// Dix fois le numéro d'un niveau : « 4.1 » ou « 4 ».
fn tenths(level: &str) -> u8 {
    let (major, minor) = level.split_once('.').unwrap_or((level, "0"));
    10 * major.parse::<u8>().unwrap() + minor.parse::<u8>().unwrap()
}

/// Toutes les lignes de `levels.txt`, et rien d'autre dans les tables.
#[covers("VCONF.LEVEL.01", "VCONF.LEVEL.02", "VCONF.LEVEL.03")]
#[test]
fn tables_match_standard() {
    let (mut h264, mut h265, mut mpeg2, mut factors) = (vec![], vec![], vec![], 0);
    for line in include_str!("levels.txt").lines() {
        let f: Vec<&str> = line.split(' ').collect();
        let n = |i: usize| f[i].parse::<u64>().ok();
        match f[0] {
            "h264" => {
                // Baseline : `level_idc` 11 et `constraint_set3_flag` ; High : 9.
                let of = |profile, low: bool| match f[1] {
                    "1b" if low => (h264_limits(11, true, profile), 11),
                    "1b" => (h264_limits(9, false, profile), 9),
                    l => {
                        let idc = tenths(l);
                        (h264_limits(idc, false, profile), idc)
                    }
                };
                for (profile, low, vcl, nal) in [
                    (66, true, 1_000, 1_200),
                    (77, true, 1_000, 1_200),
                    (88, true, 1_000, 1_200),
                    (100, false, 1_250, 1_500),
                    (110, false, 3_000, 3_600),
                    (122, false, 4_000, 4_800),
                    (244, false, 4_000, 4_800),
                    (44, false, 4_000, 4_800),
                ] {
                    let (l, idc) = of(profile, low);
                    let l = l.unwrap_or_else(|| panic!("{line}"));
                    let got = [
                        l.max_mbps,
                        l.max_fs,
                        l.max_dpb_mbs,
                        l.max_br,
                        l.max_cpb,
                        l.max_vmv_r,
                    ];
                    let want: Vec<_> = (2..8).map(|i| n(i).unwrap()).collect();
                    assert_eq!(got.map(u64::from).to_vec(), want, "{line}");
                    assert_eq!((l.vcl_factor, l.nal_factor), (vcl, nal), "{profile}");
                    assert!(l.level.starts_with(f[1]));
                    h264.push(idc);
                }
            }
            "h265" => {
                let idc = 3 * tenths(f[1]);
                for (high, cpb, br) in [(false, 3, 9), (true, 4, 10)] {
                    let l = h265_limits(idc, high).unwrap();
                    let shape = [
                        u64::from(l.max_luma_ps),
                        u64::from(l.max_slice_segments),
                        u64::from(l.max_tile_rows),
                        u64::from(l.max_tile_cols),
                        l.max_luma_sr,
                    ];
                    let want = [2, 5, 6, 7, 8].map(|i| n(i).unwrap());
                    assert_eq!(shape, want, "{line}");
                    assert_eq!(l.max_cpb.map(u64::from), n(cpb), "{line}");
                    assert_eq!(l.max_br.map(u64::from), n(br), "{line}");
                    assert!(l.level.starts_with(f[1]));
                }
                h265.push(idc);
            }
            "factor" => {
                let want = Some((f[1].parse().unwrap(), f[2].parse().unwrap()));
                assert_eq!(h265_cpb_factors(&f[3..].join(" ")), want, "{line}");
                factors += 1;
            }
            "mpeg2" => {
                let pl = u8::from_str_radix(f[1], 16).unwrap();
                let l = mpeg2_limits(pl, f[2].parse().unwrap()).unwrap();
                let got = [
                    l.max_frame_rate,
                    l.max_sample_rate,
                    l.max_bit_rate,
                    l.max_vbv,
                    l.max_width,
                    l.max_height,
                ];
                let want: Vec<_> = (3..9).map(|i| n(i).unwrap()).collect();
                assert_eq!(got.map(u64::from).to_vec(), want, "{line}");
                assert_eq!(l.name, f[9]);
                mpeg2.push(pl);
            }
            _ => assert_eq!(f[0], "#", "{line}"),
        }
    }
    assert_eq!(
        (h264.len(), h265.len(), factors, mpeg2.len()),
        (160, 17, 25, 14)
    );
    for idc in 0..=u8::MAX {
        // 9 : niveau 1b, hors de Baseline, Main et Extended.
        assert_eq!(h264_limits(idc, false, 100).is_some(), h264.contains(&idc));
        assert_eq!(
            h264_limits(idc, false, 77).is_some(),
            idc != 9 && h264.contains(&idc)
        );
        assert_eq!(h265_limits(idc, false).is_some(), h265.contains(&idc));
        assert_eq!(mpeg2_limits(idc, 1).is_some(), mpeg2.contains(&idc));
    }
    assert_eq!(h264_limits(40, false, 118), None);
    assert_eq!(h265_cpb_factors("High Throughput"), None);
}

fn info(codec: Codec, profile: &'static str, (w, h): (u32, u32), rate: Option<u32>) -> SeqInfo {
    SeqInfo {
        codec,
        profile: Interp::Name(profile),
        level: None,
        tier: None,
        width: w,
        height: h,
        coded_width: w,
        coded_height: h,
        frame_rate: rate.map(|num| Ratio { num, den: 1 }),
        scan: Scan::Progressive,
        sar: None,
        dar: None,
        chroma: Chroma::C420,
        bit_depth_luma: 8,
        bit_depth_chroma: 8,
        ctb_size: None,
    }
}

/// Faits sans profil : aucune limite de niveau ne s'applique.
pub fn plain_facts(codec: Codec) -> VideoFacts {
    VideoFacts::new(info(codec, "Main", (320, 192), None))
}

fn avc(idc: u8, level: u8, size: (u32, u32), rate: Option<u32>) -> VideoFacts {
    let name = if idc == 100 { "High" } else { "Main" };
    let mut f = VideoFacts::new(info(Codec::H264, name, size, rate));
    f.profile = Some(ProfileFact {
        idc,
        ..ProfileFact::default()
    });
    f.level = Some(LevelFact {
        idc: level,
        high_tier: None,
    });
    f.fixed_rate = rate.map(|_| true);
    f
}

fn hevc(level: u8, high: bool, size: (u32, u32), rate: Option<u32>) -> VideoFacts {
    let mut f = VideoFacts::new(info(Codec::Hevc, "Main", size, rate));
    f.profile = Some(ProfileFact {
        idc: 1,
        compat: 0x6000_0000,
        ..ProfileFact::default()
    });
    f.level = Some(LevelFact {
        idc: level,
        high_tier: Some(high),
    });
    f.seq.ctb_size = Some(64);
    f
}

fn mpeg2(pl: u8, size: (u32, u32), rate: u32) -> VideoFacts {
    let mut f = VideoFacts::new(info(Codec::Mpeg2, "Main", size, Some(rate)));
    f.profile = Some(ProfileFact {
        idc: pl,
        ..ProfileFact::default()
    });
    f.level = Some(LevelFact {
        idc: pl,
        high_tier: None,
    });
    f
}

fn entry(bit_rate: u64, cpb_size: u64) -> HrdRate {
    HrdRate {
        bit_rate,
        cpb_size,
        cbr: false,
    }
}

fn with_hrd(mut f: VideoFacts, nal: &[HrdRate], vcl: &[HrdRate]) -> VideoFacts {
    f.bit_rate = Some(DeclaredRate::Hrd {
        nal: nal.to_vec(),
        vcl: vcl.to_vec(),
    });
    f
}

/// Images de la séquence unique : temps de décodage en 90 kHz, taille en octets, coupure.
type Pic = (Option<i64>, usize, bool);

fn judge(f: &VideoFacts, pics: &[Pic]) -> Vec<Finding> {
    judge_all(f, pics).0
}

/// Règles de débit et de cadence non jugées, et pourquoi.
fn unsaid(f: &VideoFacts, pics: &[Pic]) -> Vec<(&'static str, Why)> {
    let (out, unjudged) = judge_all(f, pics);
    // Une règle qui a levé un constat est jugée.
    for u in &unjudged {
        assert!(out.iter().all(|o| o.rule != u.rule), "{u:?}");
    }
    unjudged.iter().map(|u| (u.rule.def.id, u.why)).collect()
}

fn judge_all(f: &VideoFacts, pics: &[Pic]) -> (Vec<Finding>, Vec<Unjudged>) {
    let mut c = checker(f.codec());
    let mut out = Vec::new();
    let seq = Sequence {
        index: 0,
        first: 0,
        last: 1_000,
    };
    c.sequence(&seq, f, &mut out);
    for (i, (dts, size, discontinuity)) in pics.iter().enumerate() {
        let au = AuInput {
            decode_idx: u32::try_from(i).unwrap(),
            bytes: &vec![0xFF; *size],
            dts: *dts,
            pts: None,
            rap: RapKind::None,
            random_access: None,
            discontinuity: *discontinuity,
            new_time_base: false,
        };
        c.access_unit(&au, &mut out);
    }
    c.finish(&mut out);
    check_findings(&out);
    (out, c.unjudged().to_vec())
}

/// `n` images de `size` octets à `rate` images par seconde.
fn steady(n: i64, rate: i64, size: usize) -> Vec<Pic> {
    (0..n)
        .map(|i| (Some(i * 90_000 / rate), size, false))
        .collect()
}

const HD: (u32, u32) = (1920, 1088);
const UHD: (u32, u32) = (3840, 2160);

#[covers("VCONF.LEVEL.01")]
#[test]
fn h264_high_40_nal_limit() {
    let f = avc(100, 40, HD, Some(25));
    let out = judge(
        &with_hrd(f.clone(), &[entry(40_000_000, 30_000_000)], &[]),
        &[],
    );
    let o = only(&out, "vid-level-hrd-rate");
    params_error(o);
    assert_eq!((o.decode_idx, o.fact), (0, Some(FactId::Bitrate)));
    assert_eq!(
        (uint(o, "value"), uint(o, "limit")),
        (40_000_000, 30_000_000)
    );
    assert_eq!((text(o, "hrd"), text(o, "level")), ("NAL", "4.0"));
    assert_eq!(text(o, "clause"), "H.264 §A.3.3, table A-2");
    for ok in [25_000_000, 30_000_000] {
        assert_eq!(judge(&with_hrd(f.clone(), &[entry(ok, 1)], &[]), &[]), []);
    }
    let out = judge(&with_hrd(f.clone(), &[], &[entry(26_000_000, 1)]), &[]);
    let o = only(&out, "vid-level-hrd-rate");
    assert_eq!((text(o, "hrd"), uint(o, "limit")), ("VCL", 25_000_000));
    // Le CPB : 25 000 × 1 500 bits.
    let out = judge(&with_hrd(f, &[entry(1, 37_500_001)], &[]), &[]);
    let o = only(&out, "vid-level-hrd-cpb");
    assert_eq!(
        (uint(o, "value"), uint(o, "limit")),
        (37_500_001, 37_500_000)
    );
    // Main : 20 000 × 1 200.
    let f = with_hrd(avc(77, 40, HD, None), &[entry(24_000_001, 1)], &[]);
    let out = judge(&f, &[]);
    assert_eq!(uint(only(&out, "vid-level-hrd-rate"), "limit"), 24_000_000);
}

#[covers("VCONF.LEVEL.01", "VCONF.LEVEL.02")]
#[test]
fn one_schedsel_is_enough() {
    let (low, high) = (entry(30_000_000, 60_000_000), entry(40_000_000, 30_000_000));
    let f = avc(100, 40, HD, None);
    let ok = [entry(30_000_000, 37_500_000), high];
    assert_eq!(judge(&with_hrd(f.clone(), &ok, &[]), &[]), []);
    // H.264 : débit et taille doivent tenir dans la même entrée.
    let out = judge(&with_hrd(f, &[low, high], &[]), &[]);
    let o = only(&out, "vid-level-hrd-cpb");
    assert_eq!(uint(o, "value"), 60_000_000);
    // HEVC : chacun dans la sienne (5.0 Main : 27,5 Mb/s et 27,5 Mbit en NAL).
    let pair = [entry(20_000_000, 60_000_000), entry(40_000_000, 20_000_000)];
    assert_eq!(
        judge(&with_hrd(hevc(150, false, UHD, None), &pair, &[]), &[]),
        []
    );
}

#[covers("VCONF.LEVEL.01")]
#[test]
fn h264_1080p50_level40() {
    let f = avc(100, 40, HD, Some(50));
    let out = judge(&f, &steady(300, 50, 100));
    let o = only(&out, "vid-level-rate");
    params_error(o);
    assert_eq!((o.decode_idx, o.fact), (0, Some(FactId::FrameRate)));
    assert_eq!((uint(o, "value"), uint(o, "limit")), (408_000, 245_760));
    assert_eq!((text(o, "what"), text(o, "rate")), ("macroblocks", "50"));
    assert_eq!(text(o, "source"), "declared");
    // Niveau 4.2 ; 30 images/s en 4.0.
    assert_eq!(
        judge(&avc(100, 42, HD, Some(50)), &steady(300, 50, 100)),
        []
    );
    assert_eq!(
        judge(&avc(100, 40, HD, Some(30)), &steady(300, 30, 100)),
        []
    );
    // Petite image à plus de 172 images/s (fR).
    let small = avc(100, 40, (320, 192), Some(200));
    let out = judge(&small, &steady(1_100, 200, 100));
    let o = only(&out, "vid-level-rate");
    assert_eq!((text(o, "what"), uint(o, "limit")), ("frame_rate", 172));
}

/// Le pas d'horloge de la VUI n'est pas la cadence : le flux tranche.
#[covers("VCONF.LEVEL.01", "VCONF.LEVEL.02")]
#[test]
fn a_clock_tick_is_not_a_frame_rate() {
    // Film à 24 images/s dans un signal à 60 Hz, horloge à 90 kHz : conformes.
    let film = steady(200, 24, 100);
    assert_eq!(judge(&avc(100, 40, HD, Some(60)), &film), []);
    assert_eq!(judge(&hevc(120, false, HD, Some(60)), &film), []);
    assert_eq!(judge(&hevc(120, false, HD, Some(90_000)), &film), []);
    // Même horloge, vraie cadence trop haute : le message donne celle du flux.
    let out = judge(&hevc(120, false, HD, Some(90_000)), &steady(300, 50, 100));
    let o = only(&out, "vid-level-rate");
    assert_eq!((text(o, "source"), text(o, "rate")), ("measured", "50"));
    assert_eq!(uint(o, "frac"), 0);
    assert_eq!(uint(o, "value"), 1920 * 1088 * 50);
    // Moins de 5 s d'affilée ne prouvent rien.
    let f = hevc(120, false, HD, Some(50));
    assert_eq!(judge(&f, &steady(250, 50, 100)), []);
    assert_eq!(judge(&f, &steady(251, 50, 100)).len(), 1);
    let mut cut = steady(500, 50, 100);
    cut[250].2 = true;
    assert_eq!(judge(&f, &cut), []);
    let mut back = steady(500, 50, 100);
    back[250].0 = Some(0);
    assert_eq!(judge(&f, &back), []);

    // ES brut : H.264 à cadence fixe seulement.
    let raw = vec![(None, 100, false); 300];
    let mut f = avc(100, 40, HD, Some(50));
    assert_eq!(ids(&judge(&f, &raw)), [("vid-level-rate", 0)]);
    assert_eq!(judge(&f, &raw[..200]), []);
    f.pic_struct = Some(7);
    assert_eq!(judge(&f, &raw), []);
    f.pic_struct = None;
    f.fixed_rate = Some(false);
    assert_eq!(judge(&f, &raw), []);
    assert_eq!(judge(&hevc(120, false, HD, Some(50)), &raw), []);
}

/// Une cadence au ras de la limite, des temps pris à la capture : la gigue n'est pas une faute.
#[covers("VCONF.LEVEL.01", "VCONF.LEVEL.02")]
#[test]
fn jitter_is_not_a_rate() {
    let jitter = |n: i64, step: i64| -> Vec<Pic> {
        let late = |i: i64| if i % 32 < 16 { 450 } else { -450 };
        (0..n)
            .map(|i| (Some(i * step + late(i)), 100, false))
            .collect()
    };
    let hd720 = |clock| avc(100, 31, (1280, 720), Some(clock));
    assert_eq!(judge(&hd720(90_000), &jitter(300, 3_000)), []);
    assert_eq!(unsaid(&hd720(90_000), &jitter(300, 3_000)), []);
    assert_eq!(
        judge(&avc(100, 40, HD, Some(90_000)), &jitter(300, 3_000)),
        []
    );
    let out = judge(&hd720(90_000), &jitter(400, 1_800));
    assert_eq!(text(only(&out, "vid-level-rate"), "rate"), "50");
    // Rafale de rattrapage après un trou : la moyenne reste celle du flux.
    let mut late = steady(600, 30, 100);
    for (i, p) in late.iter_mut().enumerate().skip(100).take(100) {
        p.0 = Some(590_000 + i64::try_from(i).unwrap());
    }
    assert_eq!(judge(&hd720(90_000), &late), []);
    // 30,4 puis 31 images/s en 4.0 (30,1 au plus) : 1 %, ni accusé ni dit conforme ; 3 %, accusé.
    let at = |tenths: i64| -> Vec<Pic> {
        (0..400)
            .map(|i| (Some(i * 900_000 / tenths), 100, false))
            .collect()
    };
    let f = avc(100, 40, HD, Some(60));
    assert_eq!(judge(&f, &at(304)), []);
    assert_eq!(unsaid(&f, &at(304)), [("vid-level-rate", Why::Margin)]);
    assert_eq!(ids(&judge(&f, &at(310))), [("vid-level-rate", 0)]);
}

/// Table A-4 : niveaux sans entrelacé, et mode direct par bloc de 8 × 8 dès le niveau 3.
#[covers("VCONF.LEVEL.01")]
#[test]
fn h264_coding_forbidden_by_level() {
    let seen = |idc, level, coding, direct| {
        let mut f = avc(idc, level, (320, 192), None);
        (f.coding, f.direct_8x8_inference) = (coding, direct);
        let out = judge(&f, &[]);
        let of = out.iter().filter(|o| o.rule.def.id == "vid-level-coding");
        of.map(|o| text(o, "field").to_owned()).collect::<Vec<_>>()
    };
    let (frames, fields, mbaff) = (
        PictureCoding::Frames,
        PictureCoding::FramesOrFields,
        PictureCoding::Mbaff,
    );
    for level in [10, 11, 12, 13, 20, 42, 50, 51, 52, 60, 61, 62] {
        for idc in [77, 100] {
            for coding in [fields, mbaff] {
                assert_eq!(
                    seen(idc, level, coding, Some(true)),
                    ["frame_mbs_only_flag"],
                    "{level}"
                );
            }
            assert_eq!(seen(idc, level, frames, Some(true)), [""; 0], "{level}");
        }
    }
    for level in [21, 22, 30, 31, 32, 40, 41] {
        assert_eq!(seen(100, level, fields, Some(true)), [""; 0], "{level}");
    }
    let direct = ["direct_8x8_inference_flag"];
    assert_eq!(seen(100, 30, frames, Some(false)), direct);
    assert_eq!(seen(77, 41, frames, Some(false)), direct);
    assert_eq!(seen(100, 22, frames, Some(false)), [""; 0]);
    // Baseline : sans objet, comme sans images B (`constraint_set5_flag`) ; SPS coupé : inconnu.
    assert_eq!(seen(66, 40, frames, Some(false)), [""; 0]);
    let mut f = avc(100, 40, (320, 192), None);
    f.direct_8x8_inference = Some(false);
    f.profile.as_mut().unwrap().compat = 0x04;
    assert_eq!(judge(&f, &[]), []);
    assert_eq!(seen(100, 42, fields, None), [""; 0]);
}

/// La cadence déclarée tient, les temps disent le double : la mesure accuse, et le dit.
#[covers("VCONF.LEVEL.01", "VCONF.LEVEL.02")]
#[test]
fn a_low_declared_rate_does_not_hide_a_fast_stream() {
    let f = avc(100, 40, HD, Some(25));
    let out = judge(&f, &steady(300, 50, 100));
    let o = only(&out, "vid-level-rate");
    params_error(o);
    assert_eq!((text(o, "source"), text(o, "rate")), ("measured", "50"));
    assert_eq!((uint(o, "value"), uint(o, "limit")), (408_000, 245_760));
    let out = judge(&hevc(150, false, UHD, Some(25)), &steady(300, 50, 100));
    assert_eq!(text(only(&out, "vid-level-rate"), "source"), "measured");
    // Entrelacé : une entrée qui n'est peut-être qu'une trame ne compte pas pour une image.
    let mut paff = f.clone();
    paff.coding = PictureCoding::FramesOrFields;
    assert_eq!(judge(&paff, &steady(300, 50, 100)), []);
    // Rien de prouvé : la déclaration suffit, comme sans aucun temps.
    for pics in [
        steady(200, 50, 100),
        steady(300, 30, 100),
        vec![(None, 100, false); 300],
    ] {
        assert_eq!(judge(&f, &pics), []);
        let rate = |u: &(&str, Why)| u.0 == "vid-level-rate";
        assert!(!unsaid(&f, &pics).iter().any(rate));
    }
}

/// Les nombres du message sont ceux de la cadence mesurée, pas d'un arrondi.
#[covers("VCONF.LEVEL.02")]
#[test]
fn measured_rate_is_not_rounded() {
    let f = hevc(120, false, HD, Some(90_000));
    let pics: Vec<Pic> = (0..300).map(|i| (Some(i * 2_700), 100, false)).collect();
    let out = judge(&f, &pics);
    let o = only(&out, "vid-level-rate");
    assert_eq!((text(o, "rate"), uint(o, "frac")), ("33", 3));
    assert_eq!(uint(o, "value"), 1920 * 1088 * 100 / 3);
}

/// Petite image : à la cadence du flux, seul le nombre d'images par seconde est trop haut.
#[covers("VCONF.LEVEL.01")]
#[test]
fn the_limit_exceeded_is_that_of_the_measured_rate() {
    let f = avc(100, 40, (320, 192), Some(90_000));
    let out = judge(&f, &steady(1_100, 200, 100));
    let o = only(&out, "vid-level-rate");
    assert_eq!((text(o, "what"), uint(o, "limit")), ("frame_rate", 172));
}

#[covers("VCONF.LEVEL.01", "VCONF.LEVEL.02")]
#[test]
fn unknown_frame_rate_skips_rate() {
    let fast = steady(300, 50, 100);
    assert_eq!(judge(&avc(100, 40, HD, None), &fast), []);
    assert_eq!(judge(&hevc(150, false, UHD, None), &fast), []);
}

#[covers("VCONF.LEVEL.02")]
#[test]
fn hevc_2160p50_level50() {
    let out = judge(&hevc(150, false, UHD, Some(50)), &steady(300, 50, 100));
    let o = only(&out, "vid-level-rate");
    params_error(o);
    assert_eq!(uint(o, "value"), 414_720_000);
    assert_eq!(uint(o, "limit"), 267_386_880);
    assert_eq!((text(o, "what"), text(o, "level")), ("samples", "5.0"));
}

#[covers("VCONF.LEVEL.02")]
#[test]
fn hevc_2160p50_level51() {
    let f = hevc(153, false, UHD, Some(50));
    assert_eq!(judge(&f, &steady(300, 50, 100)), []);
}

#[covers("VCONF.LEVEL.01", "VCONF.LEVEL.02")]
#[test]
fn picture_size() {
    // 3.1 : 3 600 macroblocs, côté au plus √28 800 = 169 macroblocs.
    assert_eq!(judge(&avc(100, 31, (1280, 720), None), &[]), []);
    let out = judge(&avc(100, 31, HD, None), &[]);
    let o = only(&out, "vid-level-size");
    assert_eq!(o.fact, Some(FactId::Size));
    assert_eq!((uint(o, "value"), uint(o, "limit")), (8_160, 3_600));
    assert_eq!(text(o, "size"), "coded");
    let out = judge(&avc(100, 31, (2720, 16), None), &[]);
    let o = only(&out, "vid-level-size");
    assert_eq!((text(o, "what"), uint(o, "limit")), ("width", 169 * 16));
    // HEVC 4.1 : 2 228 224 échantillons, côté au plus 4 222.
    assert_eq!(judge(&hevc(123, false, HD, None), &[]), []);
    let out = judge(&hevc(123, false, UHD, None), &[]);
    assert_eq!(uint(only(&out, "vid-level-size"), "value"), 8_294_400);
    let out = judge(&hevc(123, false, (64, 4_224), None), &[]);
    let o = only(&out, "vid-level-size");
    assert_eq!((text(o, "what"), uint(o, "limit")), ("height", 4_222));
}

#[covers("VCONF.LEVEL.01")]
#[test]
fn h264_dpb_and_references() {
    // 4.0 en 1920 × 1088 : 32 768 / 8 160 = 4 images.
    let mut f = avc(100, 40, HD, None);
    f.references.max_ref_frames = Some(4);
    f.references.dpb = Some(4);
    assert_eq!(judge(&f, &[]), []);
    f.references.max_ref_frames = Some(5);
    f.references.dpb = Some(5);
    let out = judge(&f, &[]);
    let o = only(&out, "vid-level-dpb");
    assert_eq!((uint(o, "value"), uint(o, "limit")), (5, 4));
    assert_eq!(text(o, "field"), "max_dec_frame_buffering");
    f.references.dpb = None;
    let out = judge(&f, &[]);
    assert_eq!(
        text(only(&out, "vid-level-dpb"), "field"),
        "max_num_ref_frames"
    );
    // Petite image : 16 au plus.
    let mut f = avc(100, 40, (320, 192), None);
    f.references.dpb = Some(17);
    assert_eq!(uint(only(&judge(&f, &[]), "vid-level-dpb"), "limit"), 16);
}

/// Taille à simuler : déclarée, sinon tirée du niveau ; 0 si le profil est tout intra.
#[covers("HRD.DPB.01")]
#[test]
fn dpb_size_to_simulate() {
    let mut f = avc(100, 40, HD, None);
    assert_eq!(crate::dpb_pictures(&f), Some(4));
    f.references.dpb = Some(2);
    assert_eq!(crate::dpb_pictures(&f), Some(2));
    assert_eq!(
        crate::dpb_pictures(&avc(100, 40, (320, 192), None)),
        Some(16)
    );
    // `constraint_set3_flag` : High 10 Intra en 110, niveau 1b en 77 (396 macroblocs, 99 par image).
    for (idc, compat, size) in [(110, 0x10, 0), (110, 0, 4), (77, 0x10, 4)] {
        let (level, at) = if idc == 77 {
            (11, (176, 144))
        } else {
            (40, HD)
        };
        let mut f = avc(idc, level, at, None);
        f.profile.as_mut().unwrap().compat = compat;
        assert_eq!(crate::dpb_pictures(&f), Some(size), "{idc} {compat}");
    }
    f = avc(100, 40, HD, None);
    f.level = None;
    assert_eq!(crate::dpb_pictures(&f), None);
    // HEVC : le SPS la déclare toujours.
    let mut f = hevc(150, false, UHD, None);
    f.references.dpb = Some(20);
    assert_eq!(crate::dpb_pictures(&f), Some(20));
}

/// `sps_max_dec_pic_buffering_minus1` au-delà de 15 arrive entier jusqu'à la règle.
#[covers("VCONF.LEVEL.02")]
#[test]
fn hevc_dpb() {
    for (size, limit) in [
        (UHD, 6),
        ((3072, 2160), 8),
        ((2048, 2160), 12),
        ((1920, 1080), 16),
    ] {
        let mut f = hevc(150, false, size, None);
        f.references.dpb = Some(limit);
        assert_eq!(judge(&f, &[]), []);
        f.references.dpb = Some(limit + 1);
        let out = judge(&f, &[]);
        let o = only(&out, "vid-level-dpb");
        assert_eq!(uint(o, "limit"), u64::from(limit));
    }
    let sets = super::hevc::sets(&super::hevc::SetsB {
        dpb: 20,
        ..super::hevc::SetsB::default()
    });
    let mut au = sets;
    au.push(super::hevc::idr_slice());
    let facts = ma_es::video_facts(
        Codec::Hevc,
        &[],
        &annex_b(&au),
        &ma_es::ContainerHdr::default(),
    );
    let out = judge(&facts.unwrap(), &[]);
    let o = only(&out, "vid-level-dpb");
    assert_eq!((uint(o, "value"), uint(o, "limit")), (20, 16));
    assert_eq!(
        o.field,
        Some(FactSource {
            unit: FactUnit::Sps,
            field: "sps_max_dec_pic_buffering_minus1"
        })
    );
}

/// Un majorant large n'accuse pas le flux : une information.
#[covers("VCONF.LEVEL.01")]
#[test]
fn vertical_vectors_are_only_announced() {
    let mut f = avc(100, 40, HD, None);
    f.log2_max_mv_vertical = Some(11);
    assert_eq!(judge(&f, &[]), []);
    f.log2_max_mv_vertical = Some(15);
    let out = judge(&f, &[]);
    let o = only(&out, "vid-level-mv");
    assert_eq!(o.severity, Severity::Info);
    assert_eq!((uint(o, "value"), uint(o, "limit")), (8_192, 512));
}

#[covers("VCONF.LEVEL.02")]
#[test]
fn hevc_tiles_over() {
    let mut f = hevc(120, false, HD, None);
    let tiles = |columns, rows| {
        Some(TilesFact {
            columns,
            rows,
            wavefront: false,
        })
    };
    f.tiles = tiles(5, 5);
    assert_eq!(judge(&f, &[]), []);
    f.tiles = tiles(6, 5);
    let out = judge(&f, &[]);
    let o = only(&out, "vid-level-tiles");
    params_error(o);
    assert_eq!((text(o, "what"), uint(o, "value")), ("columns", 6));
    assert_eq!((uint(o, "limit"), o.fact), (5, Some(FactId::Tiles)));
    f.tiles = tiles(6, 6);
    assert_eq!(judge(&f, &[]).len(), 2);
}

#[covers("VCONF.LEVEL.02")]
#[test]
fn hevc_ctb_16_from_level_5() {
    let mut f = hevc(123, false, HD, None);
    f.seq.ctb_size = Some(16);
    assert_eq!(judge(&f, &[]), []);
    f.level = Some(LevelFact {
        idc: 150,
        high_tier: Some(false),
    });
    assert_eq!(uint(only(&judge(&f, &[]), "vid-level-ctb"), "value"), 16);
    f.seq.ctb_size = Some(32);
    assert_eq!(judge(&f, &[]), []);
}

/// 3.0 : 30 segments par image ; le compte est celui de toute l'image, même sur deux entrées.
#[covers("VCONF.LEVEL.02")]
#[test]
fn hevc_slice_segments() {
    let run = |counts: &[(usize, bool, bool)], still: bool| {
        let mut f = hevc(90, false, (256, 128), None);
        if still {
            f.profile.as_mut().unwrap().idc = 3;
            f.seq.profile = Interp::Name("Main Still Picture");
        }
        let mut c = checker(Codec::Hevc);
        let mut out = Vec::new();
        let seq = Sequence {
            index: 0,
            first: 0,
            last: 9,
        };
        c.sequence(&seq, &f, &mut out);
        out.clear();
        for (i, (n, starts, lost)) in counts.iter().enumerate() {
            let au: Vec<_> = (0..*n)
                .map(|k| super::hevc::trail_slice(*starts && k == 0))
                .collect();
            let i = u32::try_from(i).unwrap();
            feed(&mut c, i, &annex_b(&au), *lost, &mut out);
        }
        c.finish(&mut out);
        out.retain(|f| f.rule.sub == SubFamily::Level);
        out
    };
    assert_eq!(run(&[(30, true, false), (30, true, false)], false), []);
    let out = run(
        &[(30, true, false), (31, true, false), (30, true, false)],
        false,
    );
    let o = only(&out, "vid-level-slices");
    params_error(o);
    assert_eq!(
        (o.decode_idx, uint(o, "value"), uint(o, "limit")),
        (1, 31, 30)
    );
    let out = run(&[(20, true, false), (15, false, false)], false);
    let o = only(&out, "vid-level-slices");
    assert_eq!((o.decode_idx, uint(o, "value")), (0, 35));
    // Début d'image perdu : ces segments sont ceux d'une autre image. Image fixe : pas de limite.
    assert_eq!(run(&[(20, true, false), (15, false, true)], false), []);
    assert_eq!(run(&[(40, true, false)], true), []);
}

/// Extensions de plage : `HbrFactor` 2 en Intra sans `general_lower_bit_rate_constraint_flag`.
#[covers("VCONF.LEVEL.02")]
#[test]
fn hevc_bit_rate_factors() {
    let limit = |idc, name, constraints, high, still: bool| {
        let mut f = hevc(120, high, HD, None);
        f.seq.profile = Interp::Name(name);
        f.profile = Some(ProfileFact {
            idc,
            compat: 0x8000_0000 >> idc,
            constraints,
            space: None,
        });
        let f = with_hrd(f, &[entry(u64::MAX, u64::MAX)], &[]);
        let out = judge(&f, &[]);
        assert_eq!(out.len(), if still { 1 } else { 2 }, "{out:#?}");
        out.iter().map(|o| uint(o, "limit")).collect::<Vec<_>>()
    };
    let m = 1_000_000;
    assert_eq!(limit(1, "Main", 0, false, false), [13_200_000, 13_200_000]);
    assert_eq!(limit(1, "Main", 0, true, false), [33 * m, 33 * m]);
    assert_eq!(
        limit(4, "Main 4:2:2 10", 1, false, false),
        [21_996_000, 21_996_000]
    );
    assert_eq!(
        limit(4, "Main 4:2:2 10 Intra", 0, false, false),
        [43_992_000, 21_996_000]
    );
    // Image fixe : le CPB seul est limité.
    assert_eq!(limit(3, "Main Still Picture", 0, false, true), [13_200_000]);
    assert_eq!(limit(2, "Main 10", 0b10, false, true), [13_200_000]);
}

#[covers("VCONF.LEVEL.02")]
#[test]
fn high_tier_below_level_4() {
    let f = with_hrd(hevc(93, true, (1280, 720), None), &[entry(1 << 40, 1)], &[]);
    let out = judge(&f, &steady(30, 25, 1_000_000));
    let o = only(&out, "vid-profile-constraint");
    params_error(o);
    assert_eq!((text(o, "tool"), text(o, "claim")), ("flag_one", "3.1"));
}

#[covers("VCONF.LEVEL.03")]
#[test]
fn mp_ml_1080() {
    let out = judge(&mpeg2(0x48, (1920, 1080), 25), &[]);
    assert_eq!(
        ids(&out),
        [("vid-level-size", 0), ("vid-level-rate", 0)],
        "{out:#?}"
    );
    params_error(&out[0]);
    let size = (uint(&out[0], "width"), uint(&out[0], "height"));
    assert_eq!((size, uint(&out[0], "limit")), ((1920, 1080), 720));
    assert_eq!(text(&out[0], "size"), "declared");
    assert_eq!(text(&out[0], "level"), "MP@ML");
    assert_eq!(uint(&out[1], "limit"), 10_368_000);

    assert_eq!(judge(&mpeg2(0x48, (720, 576), 25), &[]), []);
    assert_eq!(judge(&mpeg2(0x48, (720, 480), 30), &[]), []);
    assert_eq!(judge(&mpeg2(0x44, HD, 30), &[]), []);
    // 1080p50 et p60 : le niveau HighP de l'amendement 3.
    assert_eq!(judge(&mpeg2(0x42, HD, 60), &[]), []);
    assert_eq!(
        ids(&judge(&mpeg2(0x44, HD, 60), &[])),
        [("vid-level-rate", 0)]
    );
    // Plus de 480 lignes : 25 images/s seulement ; plus de 30 images/s : jamais.
    let out = judge(&mpeg2(0x48, (352, 576), 30), &[]);
    let o = only(&out, "vid-level-size");
    assert_eq!((text(o, "what"), uint(o, "limit")), ("height_not_25", 480));
    assert_eq!(text(o, "clause"), "H.262 §8.2.1");
    let out = judge(&mpeg2(0x48, (352, 240), 50), &[]);
    assert_eq!(text(only(&out, "vid-level-rate"), "what"), "frame_rate");
}

#[covers("VCONF.LEVEL.03")]
#[test]
fn vbv_112_ok_113_error() {
    let judge_vbv = |value: u64, bit_rate| {
        let mut f = mpeg2(0x48, (720, 576), 25);
        f.bit_rate = Some(DeclaredRate::Vbv {
            bit_rate,
            buffer: value * 16_384,
        });
        judge(&f, &[])
    };
    assert_eq!(judge_vbv(112, 15_000_000), []);
    let out = judge_vbv(113, 15_000_000);
    let o = only(&out, "vid-level-hrd-cpb");
    params_error(o);
    assert_eq!((text(o, "hrd"), uint(o, "limit")), ("VBV", 1_835_008));
    let out = judge_vbv(112, 15_000_400);
    assert_eq!(uint(only(&out, "vid-level-hrd-rate"), "limit"), 15_000_000);
}

#[covers("VCONF.LEVEL.01", "VCONF.LEVEL.04")]
#[test]
fn no_hrd_no_declared_rate() {
    for f in [
        avc(100, 40, HD, Some(25)),
        with_hrd(avc(100, 40, HD, Some(25)), &[], &[]),
        hevc(120, false, HD, Some(25)),
        mpeg2(0x44, HD, 25),
    ] {
        // 20 Mb/s ; HEVC 4.0 : 13,2 Mb/s au plus, le seul mesuré est jugé.
        let size = if f.codec() == Codec::Hevc {
            50_000
        } else {
            100_000
        };
        assert_eq!(judge(&f, &steady(50, 25, size)), [], "{:?}", f.codec());
    }
}

/// Tailles et instants construits : la seconde la plus chargée, à l'unité près.
#[covers("VCONF.LEVEL.04")]
#[test]
fn measured_rate_warning() {
    let f = avc(100, 40, HD, Some(25));
    // 25 images de 150 000 octets : 30 Mb/s, la limite NAL, au-dessus de la limite VCL (25 Mb/s).
    assert_eq!(judge(&f, &steady(100, 25, 150_000)), []);
    let mut pics = steady(100, 25, 150_000);
    for p in &mut pics {
        p.0 = p.0.map(|t| t + 900_000);
    }
    // Un millième au-delà : la fenêtre compte des images entières.
    pics[60].1 += 3_750;
    assert_eq!(judge(&f, &pics), []);
    pics[60].1 += 125;
    let out = judge(&f, &pics);
    let o = only(&out, "vid-level-measured-rate");
    assert_eq!(
        (o.severity, o.fact),
        (Severity::Warning, Some(FactId::Bitrate))
    );
    assert_eq!(
        (uint(o, "value"), uint(o, "limit")),
        (30_031_000, 30_000_000)
    );
    assert_eq!((o.decode_idx, text(o, "hrd")), (60, "NAL"));
    // L'instant : le DTS de l'image 60, soit 10 s + 60 × 40 ms.
    assert!(o.params.contains(&("ms", Param::Int(12_400))));
    assert_eq!((text(o, "clock"), o.field), ("dts", None));

    // Une coupure au milieu de la seconde : ses deux moitiés ne s'ajoutent pas.
    let mut pics = steady(30, 25, 80_000);
    for (i, p) in pics.iter_mut().enumerate() {
        p.1 = if (10..20).contains(&i) {
            400_000
        } else {
            1_000
        };
    }
    assert_eq!(judge(&f, &pics).len(), 1);
    pics[15].2 = true;
    assert_eq!(judge(&f, &pics), []);

    // ES brut : la cadence déclarée ; inconnue ou non fixe, rien n'est mesuré.
    let raw = vec![(None, 160_000, false); 50];
    let out = judge(&f, &raw);
    let o = only(&out, "vid-level-measured-rate");
    assert_eq!((uint(o, "value"), text(o, "clock")), (32_000_000, "rate"));
    assert!(o.params.contains(&("ms", Param::Int(960))));
    assert_eq!(judge(&avc(100, 40, HD, None), &raw), []);
    let mut free = f.clone();
    free.fixed_rate = Some(false);
    assert_eq!(judge(&free, &raw), []);

    let out = judge(&mpeg2(0x48, (720, 576), 25), &steady(50, 25, 76_000));
    let o = only(&out, "vid-level-measured-rate");
    assert_eq!((text(o, "hrd"), uint(o, "limit")), ("VBV", 15_000_000));
}

/// Chaque séquence a sa limite et sa mesure ; le constat porte sur la séquence mesurée.
#[covers("VCONF.LEVEL.04")]
#[test]
fn measured_rate_is_per_sequence() {
    let mut c = checker(Codec::H264);
    let mut out = Vec::new();
    for (index, level, size) in [(0u32, 40u8, 160_000usize), (1, 41, 160_000), (2, 40, 1_000)] {
        let first = index * 50;
        let seq = Sequence {
            index,
            first,
            last: first + 49,
        };
        c.sequence(&seq, &avc(100, level, HD, Some(25)), &mut out);
        for i in first..first + 50 {
            let au = AuInput {
                decode_idx: i,
                bytes: &vec![0xFF; size],
                dts: Some(i64::from(i) * 3_600),
                pts: None,
                rap: RapKind::None,
                random_access: None,
                discontinuity: false,
                new_time_base: false,
            };
            c.access_unit(&au, &mut out);
        }
    }
    c.finish(&mut out);
    assert_eq!(ids(&out), [("vid-level-measured-rate", 24)]);
    assert_eq!(c.counts()[0].0.sequence, 0);
}

#[covers("VCONF.LEVEL.01")]
#[test]
fn level_1b() {
    let qcif = (176, 144);
    let rate = |mut f: VideoFacts, compat| {
        f.profile.as_mut().unwrap().compat = compat;
        let f = with_hrd(f, &[entry(1 << 30, 1)], &[]);
        let out = judge(&f, &[]);
        let o = &out[0];
        assert_eq!(o.rule.def.id, "vid-level-hrd-rate");
        (text(o, "level").to_owned(), uint(o, "limit"))
    };
    let main = |level| avc(77, level, qcif, None);
    assert_eq!(rate(main(11), 0x10), ("1b".into(), 153_600));
    assert_eq!(rate(main(11), 0), ("1.1".into(), 230_400));
    assert_eq!(rate(main(10), 0), ("1.0".into(), 76_800));
    let high = |level| avc(100, level, qcif, None);
    assert_eq!(rate(high(9), 0), ("1b".into(), 192_000));
    // En High, constraint_set3_flag ne désigne pas le niveau.
    assert_eq!(rate(high(11), 0x10), ("1.1".into(), 288_000));
}

#[covers("VCONF.LEVEL.01", "VCONF.LEVEL.02", "VCONF.LEVEL.03")]
#[test]
fn undefined_level_is_said() {
    for (f, value) in [
        (avc(77, 9, HD, None), "level_idc 9"),
        (hevc(100, false, UHD, None), "general_level_idc 100"),
        (mpeg2(0x54, HD, 60), "profile_and_level_indication 0x54"),
    ] {
        let out = judge(&f, &steady(30, 60, 1_000_000));
        let o = only(&out, "vid-profile-unjudged");
        assert_eq!((o.severity, o.fact), (Severity::Info, Some(FactId::Level)));
        assert_eq!(
            (text(o, "reason"), text(o, "profile")),
            ("level_unknown", value)
        );
    }
    // 8.5 : sans limite ; profil hors du contrôle : ses limites non plus.
    let out = judge(&hevc(255, true, UHD, Some(50)), &steady(30, 50, 1_000_000));
    assert_eq!(text(only(&out, "vid-profile-unjudged"), "reason"), "level");
    let mut f = avc(118, 10, HD, Some(50));
    f.coding = PictureCoding::Frames;
    assert_eq!(
        ids(&judge(&f, &steady(30, 50, 1_000_000))),
        [("vid-profile-unjudged", 0)]
    );
}

/// ES brut : un pas d'horloge n'est pas une durée d'image, rien n'est mesuré.
#[covers("VCONF.LEVEL.04")]
#[test]
fn a_clock_tick_measures_nothing() {
    let raw = vec![(None, 60_000, false); 300];
    let rate = "vid-level-measured-rate";
    for clock in [25, 60, 90_000] {
        let f = hevc(120, false, HD, Some(clock));
        assert_eq!(judge(&f, &raw), [], "{clock}");
        assert!(unsaid(&f, &raw).contains(&(rate, Why::NoClock)));
    }
    // H.264 : image à répéter, dès la 1re ou plus loin.
    let raw = vec![(None, 160_000, false); 300];
    let mut f = avc(100, 40, HD, Some(25));
    assert_eq!(judge(&f, &raw).len(), 1);
    f.pic_struct = Some(7);
    assert_eq!(judge(&f, &raw), []);
    assert_eq!(unsaid(&f, &raw), [(rate, Why::NoClock)]);
}

/// Flux brut lu en entier : (séquence, 1re image jugée), puis `n` fois `au`, bourré à `size`.
fn raw_stream(f: &VideoFacts, head: &Au, au: &Au, n: u32, size: usize) -> Vec<&'static str> {
    let mut c = checker(f.codec());
    let mut out = Vec::new();
    let seq = Sequence {
        index: 0,
        first: 0,
        last: n,
    };
    c.sequence(&seq, f, &mut out);
    for i in 0..=n {
        let mut bytes = annex_b(if i == 0 { head } else { au });
        bytes.resize(size, 0);
        feed(&mut c, i, &bytes, false, &mut out);
    }
    c.finish(&mut out);
    out.iter()
        .map(|o| o.rule.def.id)
        .filter(|id| id.starts_with("vid-level-"))
        .collect()
}

/// Film dans un signal à 60 Hz : des images durent plus que la cadence déclarée ne le dit.
#[covers("VCONF.LEVEL.01", "VCONF.LEVEL.04")]
#[test]
fn repeated_pictures_later_in_a_raw_stream() {
    let sps = build::SpsB {
        pic_struct: true,
        ..build::SpsB::default()
    };
    // `clock_timestamp_flag` à 0 (2 ou 3 fois), puis l'alignement.
    let timing = |pic_struct: u8| {
        let tail = if pic_struct == 5 { 1 } else { 2 };
        vec![0x06, 1, 1, pic_struct << 4 | tail, 0x80]
    };
    let head = vec![
        sps.bytes(),
        build::pps(false, false),
        timing(3),
        build::slice(5, 0, 7),
    ];
    // Trop de macroblocs par seconde et trop de débit, à la cadence déclarée.
    let mut f = avc(100, 40, HD, Some(50));
    f.pic_struct = Some(3);
    let next = |s| vec![timing(s), build::slice(1, 0, 5)];
    assert_eq!(
        raw_stream(&f, &head, &next(3), 300, 80_000),
        ["vid-level-rate", "vid-level-measured-rate"]
    );
    assert_eq!(
        raw_stream(&f, &head, &next(5), 300, 80_000),
        Vec::<&str>::new()
    );

    let f = mpeg2(0x48, (720, 576), 25);
    let next = |repeat| super::mpeg2::predicted(repeat);
    let head = super::mpeg2::intra();
    assert_eq!(
        raw_stream(&f, &head, &next(false), 50, 80_000),
        ["vid-level-measured-rate"]
    );
    assert_eq!(
        raw_stream(&f, &head, &next(true), 50, 80_000),
        Vec::<&str>::new()
    );
}

/// Un PES par GOP : les images sans temps ne sont pas mises à l'instant de la première.
#[covers("VCONF.LEVEL.04")]
#[test]
fn several_pictures_per_pes() {
    let rate = "vid-level-measured-rate";
    let f = mpeg2(0x48, (720, 576), 25);
    // 25 images/s, 11 Mb/s.
    let mut pics = steady(300, 25, 55_000);
    for (i, p) in pics.iter_mut().enumerate() {
        if i % 12 != 0 {
            p.0 = None;
        }
    }
    assert_eq!(judge(&f, &pics), []);
    assert_eq!(unsaid(&f, &pics), [(rate, Why::Unplaced)]);
    // La cadence moyenne reste sûre : le compte des images ne dépend pas de leur placement.
    let fast = avc(100, 40, HD, Some(90_000));
    assert_eq!(judge(&fast, &pics), []);
    assert_eq!(unsaid(&fast, &pics), [(rate, Why::Unplaced)]);
    for p in &mut pics {
        p.0 = p.0.map(|t| t / 2);
    }
    assert_eq!(ids(&judge(&fast, &pics)), [("vid-level-rate", 0)]);
    // Une seule image sans temps : la mesure reprend après elle.
    let mut pics = steady(100, 25, 76_000);
    pics[50].0 = None;
    assert_eq!(judge(&f, &pics).len(), 1);
    let mut pics = steady(100, 25, 55_000);
    pics[50].0 = None;
    assert_eq!(unsaid(&f, &pics), []);
    // Début sans temps, puis des temps : la cadence déclarée ne date rien.
    let mut pics = steady(100, 25, 1_000);
    for p in &mut pics[..40] {
        *p = (None, 80_000, false);
    }
    assert_eq!(judge(&f, &pics), []);
}

/// Débit constant réglé à la limite : une fenêtre de 30 images à 29,97 dure 1,001 s.
#[covers("VCONF.LEVEL.04")]
#[test]
fn constant_rate_at_the_limit() {
    let f = avc(100, 40, HD, None);
    // Images par 1 001 s, octets par image à 30 Mb/s.
    for (rate, size) in [(24_000, 156_406), (30_000, 125_125), (60_000, 62_562)] {
        let pics: Vec<Pic> = (0..300)
            .map(|i| (Some(i * 90_000 * 1_001 / rate), size, false))
            .collect();
        assert_eq!(judge(&f, &pics), [], "{rate}");
    }
}

/// Une règle sans constat n'est pas toujours une règle tenue.
#[covers("VCONF.LEVEL.01", "VCONF.LEVEL.02", "VCONF.LEVEL.04")]
#[test]
fn what_is_not_judged_is_said() {
    let (rate, measured) = ("vid-level-rate", "vid-level-measured-rate");
    let f = avc(100, 40, HD, Some(50));
    assert_eq!(unsaid(&f, &steady(300, 25, 100)), []);
    assert_eq!(unsaid(&f, &steady(100, 50, 100)), [(rate, Why::TooShort)]);
    assert_eq!(
        unsaid(&f, &steady(20, 50, 100)),
        [(rate, Why::TooShort), (measured, Why::TooShort)]
    );
    assert_eq!(
        unsaid(&avc(100, 40, HD, None), &steady(100, 25, 100)),
        [(rate, Why::NoRate)]
    );
    // Une vidéo d'une seule image n'a pas de débit.
    let alone = [(measured, Why::NotCompared)];
    let still = avc(100, 40, HD, Some(25));
    assert_eq!(unsaid(&still, &steady(1, 25, 100)), alone);
    assert_eq!(unsaid(&still, &[(None, 100, false)]), alone);
    let raw = vec![(None, 100, false); 300];
    assert_eq!(
        unsaid(&hevc(120, false, HD, Some(50)), &raw),
        [(rate, Why::NoClock), (measured, Why::NoClock)]
    );
    assert_eq!(unsaid(&mpeg2(0x48, (720, 576), 25), &raw), []);
    // Niveau inconnu, profil hors du contrôle : aucune des règles de la norme du flux.
    let all = |f: &VideoFacts| {
        let u = unsaid(f, &steady(300, 25, 100));
        assert!(u.iter().all(|u| u.1 == Why::NoLimits), "{u:?}");
        u.len()
    };
    assert_eq!(all(&avc(77, 9, HD, None)), 8);
    assert_eq!(all(&hevc(100, false, UHD, None)), 9);
    assert_eq!(all(&mpeg2(0x54, HD, 60)), 5);
    assert_eq!(all(&avc(118, 10, HD, None)), 8);
    assert_eq!(all(&plain_facts(Codec::H264)), 8);
    // Tier High sous le niveau 4 : pas de débit ni de CPB maximal.
    assert_eq!(all(&hevc(93, true, (1280, 720), Some(25))), 3);

    // Sous-famille coupée : rien n'est dit.
    let mut c = checker_of(Codec::Hevc, Enabled::none());
    let seq = Sequence {
        index: 0,
        first: 0,
        last: 0,
    };
    c.sequence(&seq, &hevc(100, false, UHD, None), &mut Vec::new());
    c.finish(&mut Vec::new());
    assert_eq!(c.unjudged(), []);
}

/// Capture commencée avant le 1er jeu de paramètres : ses premières images ne sont d'aucune
/// séquence, et ne disent rien de la séquence 0.
#[covers("VCONF.LEVEL.01", "VCONF.LEVEL.02", "VCONF.LEVEL.03")]
#[test]
fn pictures_before_the_first_sequence() {
    let picture = |c: &mut Checker, i: u32| {
        let au = AuInput {
            decode_idx: i,
            bytes: &[0xFF; 100],
            dts: Some(i64::from(i) * 3_600),
            pts: None,
            rap: RapKind::None,
            random_access: None,
            discontinuity: false,
            new_time_base: false,
        };
        c.access_unit(&au, &mut Vec::new());
    };
    for (f, rules) in [
        (avc(100, 40, HD, Some(25)), 8),
        (hevc(120, false, HD, Some(25)), 9),
        (mpeg2(0x48, (720, 576), 25), 5),
    ] {
        let mut c = checker(f.codec());
        for i in 0..5 {
            picture(&mut c, i);
        }
        let seq = Sequence {
            index: 0,
            first: 5,
            last: 99,
        };
        c.sequence(&seq, &f, &mut Vec::new());
        for i in 5..100 {
            picture(&mut c, i);
        }
        c.finish(&mut Vec::new());
        assert_eq!(c.unjudged(), [], "{:?}", f.codec());

        // Aucune séquence : rien n'est jugé.
        let mut c = checker(f.codec());
        picture(&mut c, 0);
        assert_eq!(c.unjudged(), []);
        c.finish(&mut Vec::new());
        assert_eq!(c.unjudged().len(), rules);
        assert!(c.unjudged().iter().all(|u| u.why == Why::NoLimits));
    }
}
