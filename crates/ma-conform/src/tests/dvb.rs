//! Règles DVB (ETSI TS 101 154), activées à la main, sur un TS seulement.

use ma_core::descriptors::VideoDescriptors;
use ma_core::facts::{LevelFact, PictureCoding, ProfileFact, VideoFacts};
use ma_core::{Ratio, Scan};

use super::hevc::SetsB;
use super::*;

const SEQ: Sequence = Sequence {
    index: 0,
    first: 0,
    last: 999,
};

/// Une seconde en 90 kHz.
const S: i64 = 90_000;

fn dvb(codec: Codec, wrapping: Wrapping, descriptors: Option<&VideoDescriptors>) -> Checker {
    let ctx = TrackContext {
        codec,
        wrapping,
        descriptors,
        dovi: None,
    };
    Checker::new(&ctx, Enabled::none().with(SubFamily::Dvb, true))
}

// --- Points d'accès ----------------------------------------------------------------------------

#[derive(Clone)]
struct Pic {
    units: Au,
    dts: Option<i64>,
    rap: RapKind,
    rai: Option<bool>,
    lost: bool,
}

fn point(codec: Codec, dts: i64) -> Pic {
    let units = match codec {
        Codec::H264 => vec![
            build::aud(),
            build::sps(100, 0),
            build::pps(false, false),
            build::slice(5, 0, 7),
        ],
        Codec::Hevc => {
            let mut au = hevc::sets(&SetsB::default());
            au.push(hevc::idr_slice());
            au
        }
        Codec::Mpeg2 => mpeg2::intra(),
    };
    Pic {
        units,
        dts: Some(dts),
        rap: RapKind::None,
        rai: Some(true),
        lost: false,
    }
}

fn other(codec: Codec, dts: i64) -> Pic {
    let units = match codec {
        Codec::H264 => vec![build::aud(), build::slice(1, 0, 5)],
        Codec::Hevc => vec![hevc::trail_slice(true)],
        Codec::Mpeg2 => mpeg2::predicted(false),
    };
    Pic {
        units,
        rai: Some(false),
        ..point(codec, dts)
    }
}

/// Une image toutes les `step` jusqu'à `end` compris, points d'accès aux instants `at`.
fn stream(codec: Codec, step: i64, end: i64, at: &[i64]) -> Vec<Pic> {
    (0..=end / step)
        .map(|i| i * step)
        .map(|t| {
            if at.contains(&t) {
                point(codec, t)
            } else {
                other(codec, t)
            }
        })
        .collect()
}

fn read_with(c: &mut Checker, pics: &[Pic]) -> Vec<Finding> {
    let mut out = Vec::new();
    for (i, p) in pics.iter().enumerate() {
        let au = AuInput {
            decode_idx: u32::try_from(i).unwrap(),
            bytes: &annex_b(&p.units),
            dts: p.dts,
            pts: p.dts,
            rap: p.rap,
            random_access: p.rai,
            discontinuity: p.lost,
            new_time_base: false,
        };
        c.access_unit(&au, &mut out);
    }
    c.finish(&mut out);
    check_findings(&out);
    for f in out.iter().filter(|f| f.rule.sub == SubFamily::Dvb) {
        assert_eq!(text(f, "edition"), "V2.10.1");
        assert!(text(f, "clause").starts_with("ETSI TS 101 154 §"), "{f:?}");
    }
    out
}

fn read(codec: Codec, pics: &[Pic]) -> Vec<Finding> {
    read_with(&mut dvb(codec, Wrapping::Ts, None), pics)
}

fn unsaid(codec: Codec, pics: &[Pic]) -> Vec<(&'static str, Why)> {
    let mut c = dvb(codec, Wrapping::Ts, None);
    read_with(&mut c, pics);
    c.unjudged()
        .iter()
        .map(|u| (u.rule.def.id, u.why))
        .collect()
}

#[covers("VCONF.DVB.02")]
#[test]
fn rap_6s_error() {
    for codec in [Codec::H264, Codec::Hevc] {
        let out = read(codec, &stream(codec, S / 2, 7 * S, &[0, 6 * S]));
        let f = only(&out, "vid-dvb-rap-interval");
        params_error(f);
        assert_eq!(f.fact, Some(FactId::RapInterval));
        assert_eq!(text(f, "reason"), "between");
        assert_eq!((uint(f, "ms"), uint(f, "limit")), (6_000, 5_000));
        assert_eq!((f.decode_idx, uint(f, "other")), (12, 0));
    }
}

#[covers("VCONF.DVB.02")]
#[test]
fn rap_exactly_5s_ok() {
    let codec = Codec::H264;
    assert_eq!(read(codec, &stream(codec, S / 2, 6 * S, &[0, 5 * S])), []);
    // 150 images à 30000/1001 : 5,005 s, la même consigne de 5 s.
    let ntsc = |n: i64| point(codec, n * 3_003);
    let mut pics: Vec<_> = (0..=150).map(|n| other(codec, n * 3_003)).collect();
    (pics[0], pics[150]) = (ntsc(0), ntsc(150));
    assert_eq!(read(codec, &pics), []);
    // Repli des 33 bits.
    let mut pics = stream(codec, S / 2, 5 * S, &[0, 2 * S, 4 * S]);
    for p in &mut pics {
        p.dts = p.dts.map(|t| (t + (1 << 33) - 3 * S) % (1 << 33));
    }
    assert_eq!(read(codec, &pics), []);
}

/// Le début et la fin du flux comptent dès qu'ils dépassent 5 s sans point d'accès.
#[covers("VCONF.DVB.02")]
#[test]
fn rap_missing_at_the_ends() {
    let codec = Codec::Hevc;
    let reason = |pics: &[Pic]| {
        let out = read(codec, pics);
        let f = only(&out, "vid-dvb-rap-interval");
        (text(f, "reason").to_owned(), uint(f, "ms"))
    };
    let at = |end, at: &[i64]| stream(codec, S / 2, end, at);
    assert_eq!(reason(&at(7 * S, &[6 * S])), ("start".to_owned(), 6_000));
    assert_eq!(reason(&at(7 * S, &[S])), ("end".to_owned(), 6_000));
    assert_eq!(reason(&at(7 * S, &[])), ("none".to_owned(), 7_000));
    assert_eq!(read(codec, &at(4 * S, &[])), []);
}

/// Un point d'accès a pu se perdre, ou la base de temps changer : aucun intervalle à cheval.
#[covers("VCONF.DVB.02")]
#[test]
fn rap_interval_stops_at_a_cut() {
    let codec = Codec::H264;
    let mut pics = stream(codec, S / 2, 8 * S, &[0, 8 * S]);
    pics[8].lost = true;
    assert_eq!(read(codec, &pics), []);
    let mut pics = stream(codec, S / 2, 8 * S, &[0, 4 * S, 8 * S]);
    for p in &mut pics[8..] {
        p.dts = p.dts.map(|t| t + 60 * S);
    }
    assert_eq!(read(codec, &pics), []);
}

/// Images de 1/25 s, points d'accès toutes les `every` images, temps décalés de `jump` à partir de
/// la 30e, sans perte ni annonce.
fn jumping(codec: Codec, every: i64, jump: i64) -> Vec<Pic> {
    let time = |i: i64| i * S / 25 + if i >= 30 { jump } else { 0 };
    (0..100)
        .map(|i| {
            if i % every == 0 {
                point(codec, time(i))
            } else {
                other(codec, time(i))
            }
        })
        .collect()
}

/// Un saut plus court que les 10 s de l'ordre de sortie n'est pas non plus un intervalle.
#[covers("VCONF.DVB.02")]
#[test]
fn rap_interval_ignores_a_short_time_jump() {
    for (codec, every) in [(Codec::H264, 25), (Codec::Hevc, 25), (Codec::Mpeg2, 12)] {
        for jump in [S * 3 / 5, S, 7 * S] {
            assert_eq!(read(codec, &jumping(codec, every, jump)), [], "{jump}");
        }
    }
    // Huit images par PES, une seule datée : le pas reste d'une image.
    let mut pics = jumping(Codec::H264, 100, 0);
    pics.extend((100..150).map(|i| other(Codec::H264, i * S / 25)));
    for (i, p) in pics.iter_mut().enumerate() {
        p.dts = p.dts.filter(|_| i == 1 || i % 8 == 0);
    }
    let out = read(Codec::H264, &pics);
    assert_eq!(uint(only(&out, "vid-dvb-rap-interval"), "other"), 0);
    // Images fixes très espacées : rien n'est mesuré, et c'est dit.
    let codec = Codec::H264;
    let at: Vec<_> = (0..4).map(|n| n * 6 * S).collect();
    let stills: Vec<_> = at.iter().map(|t| point(codec, *t)).collect();
    assert_eq!(read(codec, &stills), []);
    assert_eq!(
        unsaid(codec, &stills),
        [
            ("vid-dvb-rap-interval", Why::TooShort),
            ("vid-dvb-rap-mean", Why::TooShort),
        ]
    );
}

#[covers("VCONF.DVB.02")]
#[test]
fn rap_mean_3s_warning() {
    let codec = Codec::H264;
    let every = |n: i64| [0, n, 2 * n, 3 * n].map(|t| t * S);
    let out = read(codec, &stream(codec, S / 2, 9 * S, &every(3)));
    let f = only(&out, "vid-dvb-rap-mean");
    assert_eq!(f.severity, Severity::Warning);
    assert_eq!((uint(f, "ms"), uint(f, "limit")), (3_000, 2_000));
    assert_eq!(uint(f, "intervals"), 3);
    assert_eq!(read(codec, &stream(codec, S / 2, 6 * S, &every(2))), []);
    // Un seul intervalle ne fait pas une moyenne.
    let pics = stream(codec, S / 2, 3 * S, &[0, 3 * S]);
    assert_eq!(read(codec, &pics), []);
    assert_eq!(unsaid(codec, &pics), [("vid-dvb-rap-mean", Why::TooShort)]);
}

#[covers("VCONF.DVB.02")]
#[test]
fn mpeg2_1s_warning() {
    let codec = Codec::Mpeg2;
    let out = read(codec, &stream(codec, S / 4, 2 * S, &[0, S, 2 * S]));
    let f = only(&out, "vid-dvb-mpeg2-rap");
    assert_eq!(f.severity, Severity::Warning);
    assert_eq!((uint(f, "ms"), uint(f, "limit")), (1_000, 500));
    assert_eq!(text(f, "clause"), "ETSI TS 101 154 §5.1.7");
    let half: Vec<_> = (0..=4).map(|n| n * S / 2).collect();
    assert_eq!(read(codec, &stream(codec, S / 4, 2 * S, &half)), []);
}

#[covers("VCONF.DVB.02")]
#[test]
fn rap_rules_unjudged_without_points_or_time() {
    let mut pics = stream(Codec::H264, S / 2, 2 * S, &[0, S, 2 * S]);
    for p in &mut pics {
        (p.dts, p.rai) = (None, None);
    }
    assert_eq!(
        unsaid(Codec::H264, &pics),
        [
            ("vid-dvb-rap-indicator", Why::NoIndicator),
            ("vid-dvb-rap-interval", Why::NoClock),
            ("vid-dvb-rap-mean", Why::NoClock),
        ]
    );
    let none = stream(Codec::H264, S / 2, 2 * S, &[]);
    assert_eq!(
        unsaid(Codec::H264, &none),
        [
            ("vid-dvb-rap-indicator", Why::NoAccessPoint),
            ("vid-dvb-rap-params", Why::NoAccessPoint),
            ("vid-dvb-rap-interval", Why::TooShort),
            ("vid-dvb-rap-mean", Why::TooShort),
        ]
    );
}

#[covers("VCONF.DVB.03")]
#[test]
fn rai_missing_by_codec() {
    for (codec, severity) in [
        (Codec::H264, Severity::Error),
        (Codec::Hevc, Severity::Error),
        (Codec::Mpeg2, Severity::Warning),
    ] {
        let mut pics = stream(codec, S / 4, S, &[0, S / 2, S]);
        assert_eq!(read(codec, &pics), []);
        (pics[2].rai, pics[4].rai) = (Some(false), Some(false));
        let mut c = dvb(codec, Wrapping::Ts, None);
        let out = read_with(&mut c, &pics);
        let f = only(&out, "vid-dvb-rap-indicator");
        assert_eq!((f.severity, f.decode_idx), (severity, 2));
        assert_eq!(f.fact, Some(FactId::RandomAccess));
        assert_eq!(c.counts()[0].1, 2);
        // Une autre image commence le PES : son indicateur n'est pas celui du point d'accès.
        (pics[2].rai, pics[4].rai) = (None, None);
        assert_eq!(read(codec, &pics), []);
    }
}

/// Une image I sans point de reprise n'est peut-être pas un point d'accès : elle interrompt
/// l'intervalle, sans devoir porter l'indicateur.
#[covers("VCONF.DVB.03")]
#[test]
fn intra_picture_is_only_a_possible_point() {
    let codec = Codec::H264;
    let mut pics = stream(codec, S / 2, 6 * S, &[0]);
    let intra = |p: &Pic, rap| Pic {
        units: vec![
            build::aud(),
            build::sps(100, 0),
            build::pps(false, false),
            build::slice(1, 0, 7),
        ],
        rap,
        ..p.clone()
    };
    pics[6] = intra(&pics[6], RapKind::None);
    assert_eq!(read(codec, &pics), []);
    let recovery = |pres_span| RapKind::Recovery {
        pres_span,
        broken_link: false,
        exact: true,
    };
    // Point de reprise immédiat : un point d'accès, qui doit porter l'indicateur.
    pics[6] = intra(&pics[6], recovery(0));
    only(&read(codec, &pics), "vid-dvb-rap-indicator");
    pics[6] = intra(&pics[6], recovery(8));
    assert_eq!(read(codec, &pics), []);
}

#[covers("VCONF.DVB.03")]
#[test]
fn hevc_rap_without_vps() {
    let missing = |codec, drop: usize| {
        let mut pics = stream(codec, S / 2, S, &[0, S]);
        pics[2].units.remove(drop);
        read(codec, &pics)
    };
    for (drop, set) in [(0, "VPS"), (1, "SPS"), (2, "PPS")] {
        let out = missing(Codec::Hevc, drop);
        let f = only(&out, "vid-dvb-rap-params");
        params_error(f);
        assert_eq!((text(f, "missing"), f.decode_idx), (set, 2));
        assert_eq!(text(f, "clause"), "ETSI TS 101 154 §5.14.1.8.0");
    }
    for (drop, set) in [(1, "SPS"), (2, "PPS")] {
        let out = missing(Codec::H264, drop);
        assert_eq!(text(only(&out, "vid-dvb-rap-params"), "missing"), set);
    }
    // Une IDR sans ses jeux que le TS n'annonce pas comme point d'accès n'en est pas un (§3.1).
    let mut pics = stream(Codec::Hevc, S / 2, 6 * S, &[0, 3 * S, 6 * S]);
    pics[6].units.remove(0);
    pics[6].rai = Some(false);
    let out = read(Codec::Hevc, &pics);
    let f = only(&out, "vid-dvb-rap-interval");
    assert_eq!(uint(f, "ms"), 6_000);
}

// --- Formats -----------------------------------------------------------------------------------

fn r(num: u32, den: u32) -> Option<Ratio> {
    Ratio::reduced(num.into(), den.into())
}

fn facts(
    codec: Codec,
    idc: u8,
    level: u8,
    size: (u32, u32),
    rate: u32,
    sar: (u32, u32),
) -> VideoFacts {
    let mut f = level::plain_facts(codec);
    let sar = r(sar.0, sar.1);
    (f.seq.width, f.seq.height) = size;
    (f.seq.coded_width, f.seq.coded_height) = size;
    f.seq.frame_rate = r(rate, 1);
    f.picture_rate = f.seq.frame_rate;
    f.seq.sar = sar;
    f.seq.dar = sar.and_then(|s| Ratio::display(s, size.0, size.1));
    f.profile = Some(ProfileFact {
        idc,
        ..ProfileFact::default()
    });
    f.level = Some(LevelFact {
        idc: level,
        high_tier: (codec == Codec::Hevc).then_some(false),
    });
    f.fixed_rate = (codec == Codec::H264).then_some(true);
    (f.primaries, f.transfer, f.matrix) = (Some(1), Some(1), Some(1));
    f.chroma_loc = Some((0, 0));
    f
}

fn avc(level: u8, size: (u32, u32), rate: u32, sar: (u32, u32)) -> VideoFacts {
    facts(Codec::H264, 100, level, size, rate, sar)
}

fn hevc(level: u8, size: (u32, u32), rate: u32) -> VideoFacts {
    let mut f = facts(Codec::Hevc, 2, level, size, rate, (1, 1));
    (f.seq.bit_depth_luma, f.seq.bit_depth_chroma) = (10, 10);
    f.full_range = Some(false);
    f
}

/// HDR en BT.2020 ; `transfer` : 14, 16 ou 18.
fn hdr(transfer: u8, alternative: Option<u8>) -> VideoFacts {
    let mut f = hevc(153, (3_840, 2_160), 50);
    (f.primaries, f.transfer, f.matrix) = (Some(9), Some(transfer), Some(9));
    f.alternative_transfer = alternative;
    f.chroma_loc = Some((2, 2));
    f.deduce_hdr();
    f
}

fn judge_with(f: &VideoFacts, d: Option<&VideoDescriptors>) -> (Vec<Finding>, Vec<Unjudged>) {
    let mut c = dvb(f.codec(), Wrapping::Ts, d);
    let mut out = Vec::new();
    c.sequence(&SEQ, f, &mut out);
    check_findings(&out);
    (out, c.unjudged().to_vec())
}

fn judge(f: &VideoFacts) -> Vec<Finding> {
    judge_with(f, None).0
}

/// Formats DVB que le contrôle dit ne pas décrire.
fn not_described(f: &VideoFacts) -> Vec<String> {
    let ctx = TrackContext {
        codec: f.codec(),
        wrapping: Wrapping::Ts,
        descriptors: None,
        dovi: None,
    };
    let enabled = Enabled::none()
        .with(SubFamily::Dvb, true)
        .with(SubFamily::Profile, true);
    let mut out = Vec::new();
    Checker::new(&ctx, enabled).sequence(&SEQ, f, &mut out);
    check_findings(&out);
    out.retain(|f| f.rule.def.id == "vid-profile-unjudged" && text(f, "reason") == "dvb");
    out.iter().map(|f| text(f, "profile").to_owned()).collect()
}

/// Écart de format : champ, valeur lue, valeur attendue, ensemble le plus proche.
fn gap(f: &VideoFacts) -> [String; 4] {
    let out = judge(f);
    let f = only(&out, "vid-dvb-format");
    params_error(f);
    assert_eq!(text(f, "edition"), "V2.10.1");
    ["field", "found", "expected", "nearest"].map(|n| text(f, n).to_owned())
}

#[covers("VCONF.DVB.04")]
#[test]
fn h264_sd_level31() {
    let sd = |level| avc(level, (720, 576), 25, (16, 11));
    assert_eq!(
        gap(&sd(31)),
        ["level", "3.1", "3.0", "25 Hz H.264/AVC SDTV"]
    );
    assert_eq!(judge(&sd(30)), []);
    let mut ntsc = avc(30, (720, 480), 30, (10, 11));
    ntsc.seq.frame_rate = r(30_000, 1_001);
    assert_eq!(judge(&ntsc), []);
    // Main demande `constraint_set1_flag` = 1.
    let mut main = sd(30);
    main.profile = Some(ProfileFact {
        idc: 77,
        compat: 0x40,
        ..ProfileFact::default()
    });
    assert_eq!(judge(&main), []);
    main.profile.as_mut().unwrap().compat = 0;
    assert_eq!(gap(&main)[0], "constraints");
}

#[covers("VCONF.DVB.04")]
#[test]
fn h264_640x360() {
    let got = gap(&avc(30, (640, 360), 25, (1, 1)));
    assert_eq!(got[..2], ["size", "640 × 360"]);
    assert_eq!(got[3], "25 Hz H.264/AVC SDTV");
    // 704 échantillons : l'image active du 720, que la norme cite (§5.6.2.3).
    assert_eq!(judge(&avc(30, (704, 576), 25, (12, 11))), []);
}

#[covers("VCONF.DVB.04")]
#[test]
fn h264_1080i25_high40_ok() {
    let mut f = avc(40, (1_920, 1_080), 25, (1, 1));
    f.seq.scan = Scan::Interlaced;
    f.coding = PictureCoding::Mbaff;
    assert_eq!(judge(&f), []);
    // 1080p50 : niveaux 4.1 et 4.2 (§5.7.4.1).
    let hd = |level| avc(level, (1_920, 1_080), 50, (1, 1));
    assert_eq!(judge(&hd(42)), []);
    assert_eq!(
        gap(&hd(51)),
        ["level", "5.1", "4.1, 4.2", "50 Hz H.264/AVC HDTV"]
    );
    f.fixed_rate = Some(false);
    assert_eq!(gap(&f)[..2], ["fixed_frame_rate_flag", "0"]);
    f.fixed_rate = Some(true);
    (f.seq.sar, f.seq.dar) = (None, None);
    assert_eq!(gap(&f)[..2], ["aspect", "none"]);
}

#[covers("VCONF.DVB.04")]
#[test]
fn h264_rate_and_profile() {
    let mut f = avc(40, (1_280, 720), 50, (1, 1));
    f.seq.frame_rate = r(15, 1);
    assert_eq!(gap(&f)[..2], ["frame_rate", "15"]);
    // Une image fixe n'a pas de cadence (§5.5.4.3).
    let still = VideoDescriptors {
        avc: Some(ma_core::descriptors::AvcDescriptor {
            profile_idc: 100,
            constraints: 0,
            level_idc: 40,
            still_present: true,
            picture_24_hour: false,
            frame_packing_sei_not_present: true,
        }),
        ..VideoDescriptors::default()
    };
    let (out, unsaid) = judge_with(&f, Some(&still));
    assert_eq!(out, []);
    assert_eq!(unsaid.len(), 1);
    assert_eq!(unsaid[0].why, Why::StillPictures);
    // Cadence admise : rien à taire.
    let good = avc(40, (1_280, 720), 50, (1, 1));
    assert_eq!(judge_with(&good, Some(&still)), (vec![], vec![]));
    f.seq.frame_rate = None;
    assert_eq!(gap(&f)[..2], ["frame_rate", "none"]);
    f.seq.frame_rate = r(2_997, 100);
    assert_eq!(judge(&f), []);
    f.profile.as_mut().unwrap().idc = 122;
    assert_eq!(gap(&f)[..2], ["profile", "122 (High 4:2:2)"]);
    // Profil scalable : une autre clause, non décrite ici.
    f.profile.as_mut().unwrap().idc = 86;
    let (out, unsaid) = judge_with(&f, None);
    assert_eq!(out, []);
    assert_eq!(not_described(&f), ["SVC"]);
    assert!(unsaid.iter().any(|u| u.why == Why::OutOfScope));
}

fn mpeg2(pl: u8, size: (u32, u32), rate: u32, dar: (u32, u32)) -> VideoFacts {
    let mut f = facts(Codec::Mpeg2, pl, pl, size, rate, (1, 1));
    f.seq.dar = r(dar.0, dar.1);
    (f.primaries, f.transfer, f.matrix, f.chroma_loc) = (None, None, None, None);
    f
}

#[covers("VCONF.DVB.04")]
#[test]
fn mpeg2_formats() {
    for size in [(720, 576), (544, 576), (352, 288), (704, 576)] {
        assert_eq!(judge(&mpeg2(0x48, size, 25, (16, 9))), []);
    }
    assert_eq!(judge(&mpeg2(0x48, (720, 480), 30, (4, 3))), []);
    assert_eq!(
        gap(&mpeg2(0x48, (720, 576), 25, (5, 4)))[..2],
        ["aspect", "5:4"]
    );
    assert_eq!(gap(&mpeg2(0x85, (720, 576), 25, (4, 3)))[0], "profile");
    // Une image plus petite que l'écran est permise : rien ne dit si elle l'est.
    let (out, unsaid) = judge_with(&mpeg2(0x48, (640, 360), 25, (16, 9)), None);
    assert_eq!(out, []);
    assert_eq!(unsaid.len(), 1);
    assert_eq!(unsaid[0].why, Why::SmallerPicture);

    let mut f = mpeg2(0x48, (720, 576), 25, (16, 9));
    f.seq.frame_rate = None;
    let (out, unsaid) = judge_with(&f, None);
    assert_eq!(out, []);
    assert_eq!(
        unsaid.iter().map(|u| u.why).collect::<Vec<_>>(),
        [Why::NoRate]
    );

    // HD : couleur obligatoire (§5.2.5).
    let mut hd = mpeg2(0x44, (1_920, 1_080), 25, (16, 9));
    let out = judge(&hd);
    let f = only(&out, "vid-dvb-colour");
    assert_eq!(text(f, "reason"), "absent");
    assert_eq!(text(f, "clause"), "ETSI TS 101 154 §5.2.5");
    (hd.primaries, hd.transfer, hd.matrix) = (Some(1), Some(1), Some(1));
    assert_eq!(judge(&hd), []);
}

#[covers("VCONF.DVB.04")]
#[test]
fn hevc_unlisted_square_ok() {
    for size in [
        (1_024, 576),
        (640, 360),
        (848, 480),
        (1_920, 1_080),
        (1_600, 900),
    ] {
        assert_eq!(judge(&hevc(123, size, 50)), [], "{size:?}");
    }
    // Pixels non carrés : seulement les définitions des tableaux 20 et 21.
    let wide = |size, sar| facts(Codec::Hevc, 1, 120, size, 25, sar);
    assert_eq!(judge(&wide((1_440, 1_080), (4, 3))), []);
    let got = gap(&wide((720, 576), (64, 45)));
    assert_eq!(got, ["aspect", "64:45", "1:1", "HEVC HDTV"]);
    // 4:3 en pixels carrés : l'image codée doit être en 16:9.
    assert_eq!(
        gap(&hevc(123, (1_440, 1_080), 50))[..3],
        ["aspect", "4:3", "16:9"]
    );
}

#[covers("VCONF.DVB.04")]
#[test]
fn hevc_profile_tier_level() {
    let uhd = |level| hevc(level, (3_840, 2_160), 50);
    assert_eq!(judge(&uhd(153)), []);
    assert_eq!(gap(&uhd(156)), ["level", "5.2", "≤ 5.1", "HEVC UHDTV"]);
    let mut f = uhd(153);
    f.level.as_mut().unwrap().high_tier = Some(true);
    assert_eq!(gap(&f)[..3], ["tier", "High", "Main"]);
    let huge = gap(&hevc(153, (8_192, 4_608), 50));
    assert_eq!(huge[..3], ["size_max", "8192 × 4608", "≤ 3840 × 2160"]);
    let mut f = uhd(153);
    f.profile.as_mut().unwrap().idc = 1;
    assert_eq!(gap(&f)[..3], ["profile", "1 (Main)", "2 (Main 10)"]);
    // 8K, 5.14.6 : BT.2020 seulement.
    let mut f = hdr(16, None);
    (f.seq.width, f.seq.height) = (7_680, 4_320);
    (f.seq.coded_width, f.seq.coded_height) = (7_680, 4_320);
    f.level.as_mut().unwrap().idc = 183;
    assert_eq!(judge(&f), []);
    // Cadence de plus de 60 images par seconde : §5.14.5, non décrite ici.
    let hfr = hevc(156, (3_840, 2_160), 100);
    let (out, unsaid) = judge_with(&hfr, None);
    assert_eq!(out, []);
    assert_eq!(not_described(&hfr), ["HFR"]);
    assert!(unsaid.iter().any(|u| u.why == Why::OutOfScope));
    // Niveau d'un flux dont ce PID ne porte que des sous-couches.
    let part = VideoDescriptors {
        hevc: Some(ma_core::descriptors::HevcDescriptor {
            temporal_ids: Some((0, 3)),
            ..systems::hevc_desc(2, 153)
        }),
        ..VideoDescriptors::default()
    };
    let (out, unsaid) = judge_with(&uhd(156), Some(&part));
    assert_eq!(out, []);
    assert!(unsaid.iter().any(|u| u.why == Why::SubLayers));
}

#[covers("VCONF.DVB.04")]
#[test]
fn hevc_interlaced_is_1080_lines() {
    // Une trame par image : 540 lignes codées, une image de 1 080.
    let mut f = hevc(123, (1_920, 540), 25);
    f.seq.scan = Scan::Interlaced;
    f.coding = PictureCoding::Fields;
    f.picture_rate = r(50, 1);
    assert_eq!(judge(&f), []);
    // Codée en images : la VUI donne le pas d'une trame (tableau 19).
    let mut f = hevc(123, (1_920, 1_080), 50);
    f.seq.scan = Scan::Interlaced;
    assert_eq!(judge(&f), []);
    let mut f = hevc(123, (1_280, 720), 25);
    f.seq.scan = Scan::Interlaced;
    assert_eq!(gap(&f)[0], "scan");
}

#[covers("VCONF.DVB.05")]
#[test]
fn chroma_loc_by_codec() {
    let of = |mut f: VideoFacts, loc| {
        f.chroma_loc = loc;
        let out = judge(&f);
        let f = only(&out, "vid-dvb-chroma-loc");
        (f.severity, text(f, "reason").to_owned())
    };
    let (a, h) = (
        avc(40, (1_920, 1_080), 25, (1, 1)),
        hevc(123, (1_920, 1_080), 50),
    );
    assert_eq!(of(h.clone(), None), (Severity::Error, "absent".to_owned()));
    assert_eq!(
        of(a.clone(), None),
        (Severity::Warning, "absent".to_owned())
    );
    assert_eq!(of(a, Some((1, 1))), (Severity::Warning, "type".to_owned()));
    assert_eq!(of(h, Some((2, 2))), (Severity::Warning, "type".to_owned()));
    assert_eq!(of(hdr(16, None), Some((0, 0))).0, Severity::Warning);
    // Aucun type n'est conseillé pour d'autres primaires, ni sans balayage progressif sûr.
    let mut other = hevc(123, (1_024, 576), 50);
    (other.primaries, other.transfer, other.matrix) = (Some(5), Some(6), Some(5));
    other.chroma_loc = Some((2, 2));
    assert_eq!(judge(&other), []);
    other.chroma_loc = None;
    let out = judge(&other);
    assert_eq!(text(only(&out, "vid-dvb-chroma-loc"), "advised"), "none");
    let mut unknown = hevc(123, (1_920, 1_080), 50);
    unknown.seq.scan = Scan::Unknown;
    unknown.chroma_loc = Some((2, 2));
    assert_eq!(judge(&unknown), []);
}

#[covers("VCONF.DVB.05")]
#[test]
fn full_range_hevc() {
    let mut f = hevc(123, (1_920, 1_080), 50);
    f.full_range = Some(true);
    let out = judge(&f);
    params_error(only(&out, "vid-dvb-range"));
    // Absent : 0 par défaut (H.265 §E.3.1).
    f.full_range = None;
    assert_eq!(judge(&f), []);
}

#[covers("VCONF.DVB.05")]
#[test]
fn colour_by_set() {
    let field = |f: &VideoFacts| {
        let out = judge(f);
        let f = only(&out, "vid-dvb-colour");
        params_error(f);
        ["reason", "field", "found", "expected"].map(|n| text(f, n).to_owned())
    };
    let mut f = hevc(123, (1_920, 1_080), 50);
    (f.primaries, f.transfer, f.matrix) = (None, None, None);
    assert_eq!(field(&f)[0], "absent");
    let mut f = avc(40, (1_920, 1_080), 25, (1, 1));
    (f.primaries, f.transfer, f.matrix) = (None, None, None);
    assert_eq!(field(&f)[0], "absent");
    // En H.264 les valeurs ne sont que recommandées.
    (f.primaries, f.transfer, f.matrix) = (Some(5), Some(5), Some(5));
    assert_eq!(judge(&f), []);

    for ok in [
        hdr(16, None),
        hdr(14, Some(18)),
        hdr(14, None),
        hdr(18, None),
    ] {
        assert_eq!(judge(&ok), []);
    }
    let mut f = hdr(16, None);
    f.primaries = Some(1);
    f.chroma_loc = Some((0, 0));
    assert_eq!(field(&f), ["value", "colour_primaries", "1", "9"]);
    let mut f = hevc(123, (1_920, 1_080), 50);
    f.matrix = Some(6);
    assert_eq!(field(&f), ["value", "matrix_coeffs", "6", "1"]);
    // Hors du tableau 20, BT.709 n'est que conseillé (§5.14.2.3).
    let mut f = hevc(123, (1_024, 576), 50);
    (f.primaries, f.transfer, f.matrix) = (Some(5), Some(6), Some(5));
    f.profile.as_mut().unwrap().idc = 1;
    (f.seq.bit_depth_luma, f.seq.bit_depth_chroma) = (8, 8);
    assert_eq!(judge(&f), []);
}

/// SEI `alternative_transfer_characteristics` de valeur `v`.
fn alternative(v: u8) -> Vec<u8> {
    vec![39 << 1, 1, 147, 1, v, 0x80]
}

#[covers("VCONF.DVB.05")]
#[test]
fn hlg14_without_sei() {
    let run = |seis: &[Option<u8>], transfer: u8, wcg: Option<u8>| {
        let d = VideoDescriptors {
            hevc: wcg.map(|hdr_wcg_idc| ma_core::descriptors::HevcDescriptor {
                hdr_wcg_idc,
                ..systems::hevc_desc(2, 153)
            }),
            ..VideoDescriptors::default()
        };
        let mut c = dvb(Codec::Hevc, Wrapping::Ts, Some(&d));
        let first = seis[0];
        let mut out = Vec::new();
        c.sequence(&SEQ, &hdr(transfer, first), &mut out);
        assert_eq!(out, []);
        let mut pics = Vec::new();
        for (i, sei) in (0..).zip(seis) {
            let mut p = point(Codec::Hevc, i * S);
            if let Some(v) = sei {
                p.units.insert(3, alternative(*v));
            }
            pics.push(p);
        }
        read_with(&mut c, &pics)
    };
    // La PMT annonce du HDR, ou la SEI a déjà dit HLG : elle manque.
    let out = run(&[None, None], 14, Some(2));
    let f = only(&out, "vid-dvb-hlg-sei");
    params_error(f);
    assert_eq!(f.decode_idx, 0);
    assert_eq!(text(f, "clause"), "ETSI TS 101 154 §5.14.4.4.2.1");
    let out = run(&[Some(18), None, Some(18)], 14, None);
    assert_eq!(only(&out, "vid-dvb-hlg-sei").decode_idx, 1);

    assert_eq!(run(&[Some(18), Some(18)], 14, Some(2)), []);
    // BT.2020 SDR, valide sans SEI ; retour au SDR annoncé par la SEI (§5.14.4.4.2.2.2).
    assert_eq!(run(&[None, None], 14, None), []);
    assert_eq!(run(&[Some(18), Some(14), None], 14, None), []);
    assert_eq!(run(&[None, None], 16, Some(2)), []);
}

/// Point d'accès : valeur de sa SEI, et perte.
type HlgPoint = (Option<u8>, bool);

/// Suite de séquences HEVC : transfert, puis ses points d'accès.
fn transfers(parts: &[(u8, &[HlgPoint])], wcg: Option<u8>) -> (Vec<Finding>, Vec<(u32, Why)>) {
    let d = VideoDescriptors {
        hevc: wcg.map(|hdr_wcg_idc| ma_core::descriptors::HevcDescriptor {
            hdr_wcg_idc,
            ..systems::hevc_desc(2, 153)
        }),
        ..VideoDescriptors::default()
    };
    let mut c = dvb(Codec::Hevc, Wrapping::Ts, Some(&d));
    let (mut out, mut i) = (Vec::new(), 0);
    for (index, (transfer, points)) in (0..).zip(parts) {
        let seq = Sequence { index, ..SEQ };
        c.sequence(&seq, &hdr(*transfer, None), &mut out);
        for (sei, lost) in *points {
            let mut p = point(Codec::Hevc, i64::from(i) * S);
            if let Some(v) = sei {
                p.units.insert(3, alternative(*v));
            }
            let au = AuInput {
                decode_idx: i,
                bytes: &annex_b(&p.units),
                dts: p.dts,
                pts: p.dts,
                rap: p.rap,
                random_access: p.rai,
                discontinuity: *lost,
                new_time_base: false,
            };
            c.access_unit(&au, &mut out);
            i += 1;
        }
    }
    c.finish(&mut out);
    out.retain(|f| f.rule.def.id == "vid-dvb-hlg-sei");
    let of_sei = c.unjudged().iter();
    let of_sei = of_sei.filter(|u| u.rule.def.id == "vid-dvb-hlg-sei");
    (out, of_sei.map(|u| (u.sequence, u.why)).collect())
}

/// La SEI d'un passage en HLG ne vaut ni pour un autre passage, ni au-delà d'une perte.
#[covers("VCONF.DVB.05")]
#[test]
fn hlg_sei_is_forgotten() {
    let (hlg, none) = ((Some(18), false), (None, false));
    // HLG, SDR BT.709, puis SDR BT.2020, où aucune SEI n'est exigée.
    let parts: [(u8, &[_]); 3] = [(14, &[hlg, hlg]), (1, &[none]), (14, &[none, none])];
    assert_eq!(transfers(&parts, None), (vec![], vec![(2, Why::HlgOrSdr)]));
    // HLG puis SDR BT.2020, dont le seul point d'accès à porter la SEI 14 est perdu.
    let lost = (Some(14), true);
    for wcg in [None, Some(2)] {
        let got = transfers(&[(14, &[hlg, lost, none, none])], wcg);
        assert_eq!(got, (vec![], vec![(0, Why::HlgOrSdr)]));
    }
}

/// Une perte n'emporte pas une SEI qu'aucune image n'a portée : un flux que la PMT annonce en HLG reste
/// jugé après elle.
#[covers("VCONF.DVB.05")]
#[test]
fn hlg_without_sei_is_judged_after_a_loss() {
    let none = (None, false);
    let lost = (None, true);
    for points in [&[lost, none, none][..], &[none, lost, none]] {
        let (found, unjudged) = transfers(&[(14, points)], Some(2));
        assert!(!found.is_empty(), "{points:?}");
        assert_eq!(unjudged, [], "{points:?}");
    }
}

/// HLG à qui la SEI manque, ou SDR BT.2020 : muet, mais dit.
#[covers("VCONF.DVB.05")]
#[test]
fn hlg_or_sdr_is_unjudged() {
    let none = (None, false);
    let said = |why| (vec![], vec![(0, why)]);
    for wcg in [None, Some(3)] {
        assert_eq!(transfers(&[(14, &[none, none])], wcg), said(Why::HlgOrSdr));
    }
    // Aucun point d'accès lu.
    let lost = (None, true);
    assert_eq!(transfers(&[(14, &[lost])], None), said(Why::NoAccessPoint));
    // Jugé : SEI présente, ou autre transfert.
    for (transfer, sei) in [(14, Some(18)), (14, Some(14)), (16, None), (1, None)] {
        let got = transfers(&[(transfer, &[(sei, false)])], None);
        assert_eq!(got, (vec![], vec![]));
    }
}

// --- Activation --------------------------------------------------------------------------------

/// Fautes DVB de paramètres et de flux.
fn faulty(c: &mut Checker) -> Vec<Finding> {
    let mut out = Vec::new();
    c.sequence(&SEQ, &avc(31, (720, 576), 25, (16, 11)), &mut out);
    let pics = stream(Codec::H264, S / 2, 7 * S, &[0, 6 * S]);
    out.extend(read_with(c, &pics));
    out.retain(|f| f.rule.sub == SubFamily::Dvb);
    out
}

#[covers("VCONF.DVB.01")]
#[test]
fn dvb_off_by_default() {
    let descriptors = VideoDescriptors::default();
    let ctx = TrackContext {
        codec: Codec::H264,
        wrapping: Wrapping::Ts,
        descriptors: Some(&descriptors),
        dovi: None,
    };
    let quiet = Enabled::default()
        .with(SubFamily::Output, false)
        .with(SubFamily::Level, false);
    let mut c = Checker::new(&ctx, quiet);
    assert_eq!(faulty(&mut c), []);
    let of_dvb = |u: &&Unjudged| u.rule.sub == SubFamily::Dvb;
    assert_eq!(c.unjudged().iter().find(of_dvb), None);
    let mut c = Checker::new(&ctx, quiet.with(SubFamily::Dvb, true));
    assert_eq!(
        ids(&faulty(&mut c)),
        [("vid-dvb-format", 0), ("vid-dvb-rap-interval", 12)]
    );
}

#[covers("VCONF.DVB.01")]
#[test]
fn dvb_ignored_outside_ts() {
    for wrapping in [Wrapping::Other, Wrapping::Raw] {
        let mut c = dvb(Codec::H264, wrapping, None);
        assert_eq!(faulty(&mut c), []);
        assert_eq!(c.unjudged(), []);
    }
}
