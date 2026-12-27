//! Cohérence HDR.

use ma_core::descriptors::VideoDescriptors;
use ma_core::facts::{HdrNature, VideoFacts};
use ma_core::hdr::{ContentLight, DoviConfig, Mastering};

use super::*;

const SEQ: Sequence = Sequence {
    index: 0,
    first: 0,
    last: 9,
};

/// PQ, BT.2020, mastering à 1 000 cd/m², `MaxCLL` 1 000, `MaxFALL` 400.
fn hdr10(codec: Codec) -> VideoFacts {
    let mut f = level::plain_facts(codec);
    f.primaries = Some(9);
    f.transfer = Some(16);
    f.mastering = Some(Mastering {
        primaries: [(13_250, 34_500), (7_500, 3_000), (34_000, 16_000)],
        white: (15_635, 16_450),
        max_luminance: 10_000_000,
        min_luminance: 50,
    });
    f.content_light = Some(ContentLight {
        max_cll: 1_000,
        max_fall: 400,
    });
    f.deduce_hdr();
    f
}

fn judge(change: impl Fn(&mut VideoFacts)) -> Vec<Finding> {
    let mut of = [Codec::Hevc, Codec::H264].map(|codec| {
        let mut f = hdr10(codec);
        change(&mut f);
        f.deduce_hdr();
        let mut out = Vec::new();
        checker(codec).sequence(&SEQ, &f, &mut out);
        out.retain(|f| f.rule.sub == SubFamily::Hdr);
        check_findings(&out);
        out
    });
    assert_eq!(ids(&of[0]), ids(&of[1]));
    std::mem::take(&mut of[0])
}

#[allow(clippy::unnecessary_wraps)] // valeur de `VideoFacts::content_light`
fn light(max_cll: u16, max_fall: u16) -> Option<ContentLight> {
    Some(ContentLight { max_cll, max_fall })
}

#[covers("VCONF.HDR.01")]
#[test]
fn fall_over_cll() {
    assert_eq!(judge(|_| ()), []);
    let out = judge(|f| f.content_light = light(400, 1_000));
    let f = only(&out, "vid-hdr-fall-over-cll");
    assert_eq!(f.severity, Severity::Warning);
    assert_eq!((uint(f, "fall"), uint(f, "cll")), (1_000, 400));
    assert_eq!(text(f, "clause"), "H.265 §D.3.35");
    assert_eq!(judge(|f| f.content_light = light(400, 400)), []);
}

/// 0 : borne non indiquée (H.265 §D.3.35), elle ne se compare à rien et ne décrit rien.
#[covers("VCONF.HDR.01")]
#[test]
fn zero_cll_is_unknown() {
    for (cll, fall) in [(0, 1_000), (400, 0), (0, 0)] {
        assert_eq!(judge(|f| f.content_light = light(cll, fall)), []);
    }
    let bare = |l| {
        judge(|f| {
            f.mastering = None;
            f.content_light = l;
        })
    };
    let out = bare(light(0, 0));
    let f = only(&out, "vid-hdr-pq-without-metadata");
    assert_eq!(text(f, "reason"), "zero");
    assert_eq!(bare(light(0, 400)), []);
    // Mastering dont toutes les valeurs sont hors plage : rien d'indiqué non plus.
    let blank = Mastering {
        primaries: [(0, 0); 3],
        white: (0, 0),
        max_luminance: 0,
        min_luminance: 0,
    };
    let out = judge(|f| {
        f.mastering = Some(blank);
        f.content_light = None;
    });
    let f = only(&out, "vid-hdr-pq-without-metadata");
    assert_eq!(text(f, "reason"), "zero");
    let known = Mastering {
        max_luminance: 10_000_000,
        ..blank
    };
    let out = judge(|f| {
        f.mastering = Some(known);
        f.content_light = None;
    });
    assert_eq!(out, []);
}

#[covers("VCONF.HDR.01")]
#[test]
fn pq_bare_is_info() {
    let out = judge(|f| {
        f.mastering = None;
        f.content_light = None;
    });
    let f = only(&out, "vid-hdr-pq-without-metadata");
    assert_eq!(f.severity, Severity::Info);
    assert_eq!(f.fact, Some(FactId::HdrNature));
    assert_eq!(text(f, "reason"), "absent");
    assert_eq!(text(f, "clause"), "ETSI TS 101 154 §5.14.4.4.3");
    // Cette clause ne porte que sur HEVC.
    let mut f = hdr10(Codec::H264);
    (f.mastering, f.content_light) = (None, None);
    f.deduce_hdr();
    let mut out = Vec::new();
    checker(Codec::H264).sequence(&SEQ, &f, &mut out);
    let f = only(&out, "vid-hdr-pq-without-metadata");
    assert_eq!(text(f, "clause"), "H.264 §7.4.2.3");
}

#[covers("VCONF.HDR.01")]
#[test]
fn pq_without_bt2020() {
    let primaries = |p| {
        let out = judge(|f| f.primaries = p);
        let f = only(&out, "vid-hdr-primaries");
        assert_eq!(f.severity, Severity::Warning);
        assert_eq!(text(f, "transfer"), "PQ");
        text(f, "primaries").to_owned()
    };
    assert_eq!(primaries(Some(1)), "1");
    assert_eq!(primaries(Some(2)), "2");
    assert_eq!(primaries(None), "none");
    // SDR : toutes les primaires sont permises.
    let sdr = judge(|f| (f.primaries, f.transfer) = (Some(1), Some(1)));
    assert_eq!(sdr, []);
    // Dolby Vision profil 5 : couche de base propriétaire.
    let five = judge(|f| {
        f.primaries = Some(2);
        f.dynamic_hdr.dovi = Some(dovi(5, 0));
    });
    assert_eq!(five, []);
    // Dolby Vision sans configuration : sa compatibilité n'est pas connue.
    let unknown = judge(|f| {
        f.primaries = Some(2);
        f.dynamic_hdr.dolby_vision = true;
    });
    assert_eq!(unknown, []);
}

#[covers("VCONF.HDR.01")]
#[test]
fn hlg_without_bt2020() {
    let hlg = |primaries, transfer, preferred| {
        judge(|f| {
            f.primaries = Some(primaries);
            f.transfer = Some(transfer);
            f.alternative_transfer = preferred;
            f.mastering = None;
            f.content_light = None;
        })
    };
    let out = hlg(1, 18, None);
    assert_eq!(text(only(&out, "vid-hdr-primaries"), "transfer"), "HLG");
    let out = hlg(1, 14, Some(18));
    assert_eq!(text(only(&out, "vid-hdr-primaries"), "transfer"), "HLG");
    assert_eq!(hlg(9, 18, None), []);
    assert_eq!(hlg(9, 14, Some(18)), []);
}

#[covers("VCONF.HDR.01")]
#[test]
fn cll_over_mastering_is_info() {
    let out = judge(|f| f.content_light = light(4_000, 400));
    let f = only(&out, "vid-hdr-cll-over-mastering");
    assert_eq!(f.severity, Severity::Info);
    assert_eq!((uint(f, "cll"), text(f, "luminance")), (4_000, "1000"));
    let at = |max| {
        judge(|f| f.mastering.as_mut().unwrap().max_luminance = max)
            .first()
            .map(|f| text(f, "luminance").to_owned())
    };
    assert_eq!(at(9_999_990), Some("999.999".into()));
    // Hors de la plage de la norme : non indiquée.
    assert_eq!(at(0), None);
    assert_eq!(at(49_999), None);
}

#[covers("VCONF.HDR.01")]
#[test]
fn hdr10plus_without_pq() {
    let plus = |transfer, preferred| {
        judge(|f| {
            f.transfer = transfer;
            f.alternative_transfer = preferred;
            f.dynamic_hdr.hdr10plus = true;
        })
    };
    assert_eq!(plus(Some(16), None), []);
    assert_eq!(plus(Some(14), Some(16)), []);
    let out = plus(Some(18), None);
    let f = only(&out, "vid-hdr-10plus-without-pq");
    assert_eq!(f.severity, Severity::Warning);
    assert_eq!(text(f, "transfer"), "18");
    let out = plus(None, None);
    assert_eq!(
        text(only(&out, "vid-hdr-10plus-without-pq"), "transfer"),
        "none"
    );
}

fn dovi(profile: u8, compatibility: u8) -> DoviConfig {
    DoviConfig {
        profile,
        level: 6,
        rpu: true,
        el: false,
        bl: true,
        compatibility,
    }
}

/// Unité Dolby Vision : métadonnées (62, ou 28 en H.264 ; préfixe 0x19) ou couche d'amélioration (63).
fn dolby(codec: Codec, nal: u8) -> Vec<u8> {
    match codec {
        Codec::Hevc => vec![nal << 1, 1, 0x19, 8, 9, 0x80],
        _ => vec![nal, 0x19, 8, 9, 0x80],
    }
}

/// Trois images, l'unité `nal` dans celles de `with`, l'image 1 abîmée si `lost`.
fn dolby_run(
    codec: Codec,
    (wrapping, pmt): (Wrapping, bool),
    declared: Option<DoviConfig>,
    nal: u8,
    with: &[usize],
) -> Vec<Finding> {
    let descriptors = VideoDescriptors::default();
    let ctx = TrackContext {
        codec,
        wrapping,
        descriptors: pmt.then_some(&descriptors),
        dovi: declared,
    };
    let mut c = Checker::new(&ctx, Enabled::none().with(SubFamily::Hdr, true));
    let mut out = Vec::new();
    let mut f = hdr10(codec);
    f.dynamic_hdr.dovi = declared;
    c.sequence(&SEQ, &f, &mut out);
    for n in 0..3 {
        let mut au = match (codec, n) {
            (Codec::Hevc, 0) => {
                let mut v = hevc::sets(&hevc::SetsB::default());
                v.push(hevc::idr_slice());
                v
            }
            (Codec::Hevc, n) => vec![hevc::pic(1, n, None)],
            (_, 0) => vec![
                build::sps(77, 0),
                build::pps(false, false),
                build::slice(5, 0, 7),
            ],
            _ => vec![build::slice(1, 0, 5)],
        };
        let idx = u32::try_from(n).unwrap();
        if with.contains(&usize::try_from(n).unwrap()) {
            au.push(dolby(codec, nal));
        }
        feed(&mut c, idx, &annex_b(&au), false, &mut out);
    }
    c.finish(&mut out);
    check_findings(&out);
    out
}

const TS: (Wrapping, bool) = (Wrapping::Ts, true);
const MP4: (Wrapping, bool) = (Wrapping::Other, false);

#[covers("VCONF.HDR.01")]
#[test]
fn dovi_without_signalling() {
    for (codec, nal) in [(Codec::Hevc, 62), (Codec::H264, 28)] {
        for (wrapped, container) in [(TS, "ts"), (MP4, "mp4")] {
            let out = dolby_run(codec, wrapped, None, nal, &[1, 2]);
            let f = only(&out, "vid-hdr-dovi-signalling");
            assert_eq!(f.severity, Severity::Warning);
            assert_eq!((f.decode_idx, uint(f, "nal")), (1, u64::from(nal)));
            assert_eq!(
                (text(f, "reason"), text(f, "container")),
                ("unsignalled", container)
            );
        }
        // Flux brut, ou PMT non lue : rien ne dit que la déclaration manque.
        for wrapped in [(Wrapping::Raw, false), (Wrapping::Ts, false)] {
            assert_eq!(dolby_run(codec, wrapped, None, nal, &[0, 1, 2]), []);
        }
        assert_eq!(dolby_run(codec, TS, Some(dovi(8, 1)), nal, &[0, 1, 2]), []);
    }
    // Couche d'amélioration seule : rien ne la distingue d'un usage privé de ce type.
    assert_eq!(dolby_run(Codec::Hevc, TS, None, 63, &[1, 2]), []);
    let out = dolby_run(Codec::Hevc, TS, Some(dovi(8, 1)), 63, &[0, 1, 2]);
    assert_eq!(
        text(only(&out, "vid-hdr-dovi-signalling"), "reason"),
        "no_rpu"
    );
}

/// NAL 28 et 62 sans le préfixe d'une RPU : un usage privé, que la norme permet.
#[covers("VCONF.HDR.01")]
#[test]
fn private_nal_is_not_dolby_vision() {
    let descriptors = VideoDescriptors::default();
    for (codec, unit) in [
        (Codec::Hevc, vec![62 << 1, 1, 0x42, 8, 9, 0x80]),
        (Codec::H264, vec![28, 0x42, 8, 9, 0x80]),
    ] {
        let ctx = TrackContext {
            codec,
            wrapping: Wrapping::Ts,
            descriptors: Some(&descriptors),
            dovi: None,
        };
        let mut c = Checker::new(&ctx, Enabled::none().with(SubFamily::Hdr, true));
        let mut out = Vec::new();
        feed(&mut c, 0, &annex_b(&[unit]), false, &mut out);
        assert_eq!(out, []);
    }
}

#[covers("VCONF.HDR.01")]
#[test]
fn dovi_declared_without_metadata() {
    let out = dolby_run(Codec::Hevc, MP4, Some(dovi(8, 1)), 62, &[]);
    let f = only(&out, "vid-hdr-dovi-signalling");
    assert_eq!((f.decode_idx, f.severity), (0, Severity::Warning));
    assert_eq!((text(f, "reason"), text(f, "profile")), ("no_rpu", "8"));
    assert_eq!(f.field.unwrap().field, "dv_profile");
    // Une seule image en porte, ou la déclaration n'en annonce pas.
    assert_eq!(dolby_run(Codec::Hevc, MP4, Some(dovi(8, 1)), 62, &[2]), []);
    let bare = DoviConfig {
        rpu: false,
        ..dovi(8, 1)
    };
    assert_eq!(dolby_run(Codec::Hevc, MP4, Some(bare), 62, &[]), []);
    // Aucune image lue : la passe n'a pas eu lieu.
    let mut out = Vec::new();
    let mut c = checker(Codec::Hevc);
    let mut f = hdr10(Codec::Hevc);
    f.dynamic_hdr.dovi = Some(dovi(8, 1));
    c.sequence(&SEQ, &f, &mut out);
    c.finish(&mut out);
    assert_eq!(out, []);
}

/// La nature `Hdr10` demande un niveau de lumière indiqué.
#[covers("SHEET.HDR.01")]
#[test]
fn zero_light_level_is_not_hdr10() {
    let nature = |l| {
        let mut f = hdr10(Codec::Hevc);
        f.mastering = None;
        f.content_light = l;
        f.deduce_hdr();
        f.hdr
    };
    assert_eq!(nature(light(0, 0)), Some(HdrNature::Pq));
    assert_eq!(nature(light(0, 1)), Some(HdrNature::Hdr10));
    assert_eq!(nature(light(1, 0)), Some(HdrNature::Hdr10));
}
