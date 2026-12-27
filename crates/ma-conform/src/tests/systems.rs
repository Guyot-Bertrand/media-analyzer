//! Règles du transport en TS : AUD, descripteurs vidéo de la PMT.

use ma_core::Scan;
use ma_core::descriptors::{AvcDescriptor, HevcDescriptor, VideoDescriptors};
use ma_core::facts::{LevelFact, PictureCoding, ProfileFact, VideoFacts};

use super::hevc::SetsB;
use super::*;

const SEQ: Sequence = Sequence {
    index: 0,
    first: 0,
    last: 9,
};

fn context(codec: Codec, wrapping: Wrapping) -> Checker {
    let ctx = TrackContext {
        codec,
        wrapping,
        descriptors: None,
        dovi: None,
    };
    Checker::new(&ctx, Enabled::none().with(SubFamily::Systems, true))
}

/// Constats, compte du premier, et règles non jugées ; `lost` : entrée abîmée.
fn read(
    codec: Codec,
    wrapping: Wrapping,
    entries: &[Au],
    lost: Option<usize>,
) -> (Vec<Finding>, u64, Vec<Why>) {
    let mut c = context(codec, wrapping);
    let mut out = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        let idx = u32::try_from(i).unwrap();
        feed(&mut c, idx, &annex_b(e), lost == Some(i), &mut out);
    }
    c.finish(&mut out);
    check_findings(&out);
    let count = c.counts().first().map_or(0, |c| c.1);
    let aud = c
        .unjudged()
        .iter()
        .filter(|u| u.rule.def.id == "vid-sys-aud");
    let why = aud.map(|u| u.why).collect();
    (out, count, why)
}

fn avc_idr(profile: u8, flags: u8) -> Au {
    vec![
        build::sps(profile, flags),
        build::pps(false, false),
        build::slice(5, 0, 7),
    ]
}

fn avc_p() -> Au {
    vec![build::slice(1, 0, 5)]
}

fn with_aud(codec: Codec, mut au: Au) -> Au {
    let aud = match codec {
        Codec::H264 => build::aud(),
        _ => vec![35 << 1, 1, 0x50],
    };
    au.insert(0, aud);
    au
}

fn hevc_idr() -> Au {
    let mut au = hevc::sets(&SetsB::default());
    au.push(hevc::idr_slice());
    au
}

#[covers("VCONF.SYS.01")]
#[test]
fn aud_missing_once_with_count() {
    for (codec, idr, p, clause) in [
        (Codec::H264, avc_idr(77, 0), avc_p(), "H.222.0 §2.14.1"),
        (
            Codec::Hevc,
            hevc_idr(),
            vec![hevc::trail_slice(true)],
            "H.222.0 §2.17.1",
        ),
    ] {
        let bare = [idr.clone(), p.clone(), p.clone()];
        let (out, count, _) = read(codec, Wrapping::Ts, &bare, None);
        let f = only(&out, "vid-sys-aud");
        params_error(f);
        assert_eq!((f.decode_idx, count), (0, 3));
        assert_eq!(f.fact, Some(FactId::Delimiters));
        assert_eq!(text(f, "clause"), clause);

        let whole = bare.clone().map(|au| with_aud(codec, au));
        assert_eq!(read(codec, Wrapping::Ts, &whole, None).0, []);
        // La 1re entrée d'une capture a pu perdre son début.
        let cut = [idr.clone(), whole[1].clone(), whole[2].clone()];
        assert_eq!(read(codec, Wrapping::Ts, &cut, None).0, []);
        // Une seule image sans AUD, en cours de flux.
        let one = [whole[0].clone(), p.clone(), whole[2].clone()];
        let (out, count, _) = read(codec, Wrapping::Ts, &one, None);
        assert_eq!((only(&out, "vid-sys-aud").decode_idx, count), (1, 1));
        assert_eq!(read(codec, Wrapping::Ts, &one, Some(1)).0, []);
    }
}

/// Chaque trame est une access unit : la seconde a son AUD aussi.
#[covers("VCONF.SYS.01")]
#[test]
fn aud_of_the_second_field() {
    let sps = build::SpsB {
        frame_mbs_only: false,
        ..build::SpsB::default()
    };
    let field = |idr, bottom| {
        let pic = build::Pic {
            idr,
            reference: true,
            frame_num: 0,
            poc: 0,
            field: Some(bottom),
            mmco5: false,
        };
        pic.bytes(&sps)
    };
    let start = vec![build::aud(), sps.bytes(), build::pps(false, false)];
    let pair = |second: Au| [start.clone(), vec![field(true, false)], second].concat();
    let bad = pair(vec![field(false, true)]);
    let (out, count, _) = read(Codec::H264, Wrapping::Ts, &[bad.clone(), bad], None);
    assert_eq!((only(&out, "vid-sys-aud").decode_idx, count), (0, 2));
    let good = pair(vec![build::aud(), field(false, true)]);
    let two = [good.clone(), good];
    assert_eq!(read(Codec::H264, Wrapping::Ts, &two, None).0, []);
}

/// Ordre des slices libre (Baseline) ou plusieurs couches : où finit une access unit n'est pas sûr.
#[covers("VCONF.SYS.01")]
#[test]
fn aud_unjudged_without_sure_boundaries() {
    let base = [avc_idr(66, 0), avc_p()];
    let (out, _, why) = read(Codec::H264, Wrapping::Ts, &base, None);
    assert_eq!((out, why), (vec![], vec![Why::Boundaries]));
    let mut layered = avc_idr(77, 0);
    layered.push(vec![0x74, 0x80, 0, 0, 1]);
    let (out, _, why) = read(Codec::H264, Wrapping::Ts, &[layered, avc_p()], None);
    assert_eq!((out, why), (vec![], vec![Why::Boundaries]));
    // `constraint_set1_flag` = 1 : Constrained Baseline, sans ordre libre.
    let constrained = [avc_idr(66, 0x40), avc_p()];
    let (out, _, why) = read(Codec::H264, Wrapping::Ts, &constrained, None);
    assert_eq!((out.len(), why), (1, vec![]));
}

#[covers("VCONF.SYS.01")]
#[test]
fn aud_not_applicable_outside_ts() {
    for wrapping in [Wrapping::Other, Wrapping::Raw] {
        let bare = [avc_idr(77, 0), avc_p(), avc_p()];
        let (out, _, why) = read(Codec::H264, wrapping, &bare, None);
        assert_eq!((out, why), (vec![], vec![]));
    }
}

pub fn avc_facts(profile: u8, flags: u8, level: u8) -> VideoFacts {
    let mut f = level::plain_facts(Codec::H264);
    f.profile = Some(ProfileFact {
        idc: profile,
        compat: flags.into(),
        ..ProfileFact::default()
    });
    f.level = Some(LevelFact {
        idc: level,
        high_tier: None,
    });
    f
}

fn hevc_facts(profile: u8, level: u8, high: bool) -> VideoFacts {
    let mut f = level::plain_facts(Codec::Hevc);
    f.profile = Some(ProfileFact {
        idc: profile,
        compat: 0x8000_0000 >> profile,
        space: Some(0),
        ..ProfileFact::default()
    });
    f.level = Some(LevelFact {
        idc: level,
        high_tier: Some(high),
    });
    f.seq.scan = Scan::Progressive;
    f
}

pub fn avc_desc(profile_idc: u8, constraints: u8, level_idc: u8) -> VideoDescriptors {
    VideoDescriptors {
        avc: Some(AvcDescriptor {
            profile_idc,
            constraints,
            level_idc,
            still_present: false,
            picture_24_hour: false,
            frame_packing_sei_not_present: true,
        }),
        ..VideoDescriptors::default()
    }
}

pub fn hevc_desc(profile_idc: u8, level_idc: u8) -> HevcDescriptor {
    HevcDescriptor {
        profile_space: 0,
        tier: false,
        profile_idc,
        compatibility: 0x8000_0000 >> profile_idc,
        progressive_source: true,
        interlaced_source: false,
        non_packed: false,
        frame_only: true,
        copied_44_bits: 0,
        level_idc,
        still_present: false,
        picture_24_hour: false,
        sub_pic_hrd_params_not_present: true,
        hdr_wcg_idc: 3,
        temporal_ids: None,
    }
}

fn of_hevc(d: HevcDescriptor) -> VideoDescriptors {
    VideoDescriptors {
        hevc: Some(d),
        ..VideoDescriptors::default()
    }
}

/// Champs en désaccord : (champ, déclaré, trouvé).
fn compare(d: &VideoDescriptors, f: &VideoFacts) -> (Vec<(String, String, String)>, Vec<Why>) {
    let ctx = TrackContext {
        codec: f.codec(),
        wrapping: Wrapping::Ts,
        descriptors: Some(d),
        dovi: None,
    };
    let mut c = Checker::new(&ctx, Enabled::none().with(SubFamily::Systems, true));
    let mut out = Vec::new();
    c.sequence(&SEQ, f, &mut out);
    check_findings(&out);
    let of = |f: &Finding| {
        assert_eq!(f.rule.def.id, "vid-sys-descriptor");
        params_error(f);
        ["field", "declared", "found"].map(|n| text(f, n).to_owned())
    };
    let got = out.iter().map(of).map(|[a, b, c]| (a, b, c)).collect();
    (got, c.unjudged().iter().map(|u| u.why).collect())
}

fn one(field: &str, declared: &str, found: &str) -> (Vec<(String, String, String)>, Vec<Why>) {
    let all = (field.to_owned(), declared.to_owned(), found.to_owned());
    (vec![all], vec![])
}

fn agree() -> (Vec<(String, String, String)>, Vec<Why>) {
    (vec![], vec![])
}

#[covers("VCONF.SYS.02")]
#[test]
fn descriptor_level_mismatch() {
    let f = avc_facts(100, 0, 40);
    let got = compare(&avc_desc(100, 0, 31), &f);
    assert_eq!(got, one("level_idc", "3.1", "4.0"));
    // La norme admet un niveau plus bas dans le flux que dans la PMT.
    for level in [40, 51] {
        assert_eq!(compare(&avc_desc(100, 0, level), &f), agree());
    }
    // Rien à comparer : la règle n'est pas tenue pour autant.
    let nothing = compare(&VideoDescriptors::default(), &f);
    assert_eq!(nothing, (vec![], vec![Why::NoDescriptor]));
    // Niveau 1b : entre 1 et 1.1, écrit 11 et `constraint_set3_flag` en Main.
    let low = avc_facts(77, 0x50, 11);
    let got = compare(&avc_desc(77, 0x40, 10), &low);
    assert_eq!(got, one("level_idc", "1.0", "1b"));
    assert_eq!(compare(&avc_desc(77, 0x40, 11), &low), agree());

    let f = hevc_facts(2, 153, false);
    let got = compare(&of_hevc(hevc_desc(2, 120)), &f);
    assert_eq!(got, one("level_idc", "4.0", "5.1"));
    for level in [153, 183] {
        assert_eq!(compare(&of_hevc(hevc_desc(2, level)), &f), agree());
    }
}

#[covers("VCONF.SYS.02")]
#[test]
fn descriptor_profile_covers_the_stream() {
    let avc = |declared, profile, flags| {
        compare(&avc_desc(declared, 0, 40), &avc_facts(profile, flags, 40))
    };
    assert_eq!(
        avc(77, 100, 0),
        one("profile_idc", "77 (Main)", "100 (High)")
    );
    assert_eq!(avc(66, 77, 0).0.len(), 1);
    // Sous-ensemble du profil annoncé, par le profil ou par un drapeau du SPS.
    for (declared, profile, flags) in [
        (100, 77, 0x40),
        (122, 100, 0),
        (77, 66, 0x40),
        (66, 77, 0x80),
    ] {
        assert_eq!(avc(declared, profile, flags), agree());
    }
    // Baseline n'entre dans Main que selon les outils employés.
    assert_eq!(avc(77, 66, 0), (vec![], vec![Why::Undecided]));

    let hevc = |declared, profile| {
        compare(
            &of_hevc(hevc_desc(declared, 120)),
            &hevc_facts(profile, 120, false),
        )
    };
    assert_eq!(hevc(1, 2), one("profile_idc", "1 (Main)", "2 (Main 10)"));
    assert_eq!(hevc(2, 1), agree());
}

#[covers("VCONF.SYS.02")]
#[test]
fn descriptor_flags_of_hevc() {
    let d = hevc_desc(2, 153);
    let got = compare(&of_hevc(d), &hevc_facts(2, 153, true));
    assert_eq!(got, one("tier_flag", "Main", "High"));
    let high = HevcDescriptor { tier: true, ..d };
    assert_eq!(compare(&of_hevc(high), &hevc_facts(2, 153, false)), agree());

    let mut f = hevc_facts(2, 153, false);
    f.seq.scan = Scan::Interlaced;
    let got = compare(&of_hevc(d), &f);
    assert_eq!(got, one("source_scan", "progressive", "interlaced"));
    f.seq.scan = Scan::Unknown;
    assert_eq!(compare(&of_hevc(d), &f), agree());
    f.coding = PictureCoding::Fields;
    let got = compare(&of_hevc(d), &f);
    assert_eq!(got, one("frame_only_constraint_flag", "1", "0"));

    let mut f = hevc_facts(2, 153, false);
    f.transfer = Some(16);
    let sdr = HevcDescriptor {
        hdr_wcg_idc: 0,
        ..d
    };
    assert_eq!(compare(&of_hevc(sdr), &f), one("HDR_WCG_idc", "0", "PQ"));
    // 3 : le descripteur ne dit rien du transfert.
    let unsaid = |why| (vec![], vec![why]);
    assert_eq!(compare(&of_hevc(d), &f), unsaid(Why::TransferUnsaid));

    // Ni progressif ni entrelacé, ou les deux : rien n'est dit du balayage.
    let f = hevc_facts(2, 153, false);
    for both in [false, true] {
        let mut mute = HevcDescriptor {
            progressive_source: both,
            interlaced_source: both,
            frame_only: false,
            ..d
        };
        assert_eq!(compare(&of_hevc(mute), &f), unsaid(Why::ScanUnsaid));
        mute.frame_only = true;
        assert_eq!(compare(&of_hevc(mute), &f), agree());
    }

    // Un descripteur de sous-couches décrit une partie du flux.
    let part = HevcDescriptor {
        temporal_ids: Some((0, 1)),
        ..hevc_desc(1, 90)
    };
    let got = compare(&of_hevc(part), &hevc_facts(2, 153, true));
    assert_eq!(got, (vec![], vec![Why::SubLayers]));
}
