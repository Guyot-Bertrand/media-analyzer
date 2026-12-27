//! Ce qu'une règle compare vraiment, et ce que la passe mesure sans juger.

use ma_core::Chroma;
use ma_core::facts::{DeclaredRate, LevelFact, ProfileFact, ReferencesFact, VideoFacts};
use ma_core::hdr::ContentLight;

use super::*;
use crate::{ConfRule, judges, knows_profile};

fn rule(id: &str) -> &'static ConfRule {
    RULES.iter().find(|r| r.def.id == id).expect(id)
}

/// Faits que la règle compare, dans l'ordre de sa déclaration.
fn compared(id: &str, f: &VideoFacts, wrapping: Wrapping) -> Vec<FactId> {
    let r = rule(id);
    let all = r.facts.iter().copied();
    all.filter(|&x| judges(r, x, f, wrapping)).collect()
}

fn facts(codec: Codec, profile: u8, level: u8) -> VideoFacts {
    let mut f = level::plain_facts(codec);
    f.profile = Some(ProfileFact {
        idc: profile,
        ..ProfileFact::default()
    });
    f.level = Some(LevelFact {
        idc: level,
        high_tier: (codec == Codec::Hevc).then_some(false),
    });
    f
}

/// Un fait que la règle ne regarde pas pour ce flux n'est pas « tenu ».
#[covers("SHEET.VERDICT.01")]
#[test]
fn a_rule_only_vouches_for_what_it_compares() {
    use FactId::{Aspect, BitDepth, Chroma as ChromaFact, FrameRate, Level, Profile, Scan};
    let avc = facts(Codec::H264, 100, 40);
    let hevc = facts(Codec::Hevc, 1, 120);
    let mpeg2 = facts(Codec::Mpeg2, 0x48, 0x48);

    // Entropie, références, tuiles : rien ne les limite ici.
    let tool = "vid-profile-tool";
    assert_eq!(
        compared(tool, &avc, Wrapping::Ts),
        [Profile, Scan, ChromaFact, BitDepth]
    );
    assert_eq!(
        compared(tool, &hevc, Wrapping::Ts),
        [Profile, ChromaFact, BitDepth]
    );
    assert_eq!(
        compared(tool, &mpeg2, Wrapping::Ts),
        [Profile, Aspect, FrameRate, ChromaFact]
    );

    // Le descripteur H.264 ne dit ni balayage ni transfert ; aucun n'existe en MPEG-2.
    let descriptor = "vid-sys-descriptor";
    assert_eq!(compared(descriptor, &avc, Wrapping::Ts), [Profile, Level]);
    assert_eq!(
        compared(descriptor, &hevc, Wrapping::Ts),
        [Profile, Level, Scan]
    );
    assert_eq!(compared(descriptor, &mpeg2, Wrapping::Ts), []);

    // Hors d'un TS, ni DVB ni H.222.0.
    for r in RULES
        .iter()
        .filter(|r| matches!(r.sub, SubFamily::Dvb | SubFamily::Systems))
    {
        for f in [&avc, &hevc, &mpeg2] {
            assert_eq!(compared(r.def.id, f, Wrapping::Other), [], "{}", r.def.id);
        }
    }

    // Une information ne juge rien.
    assert_eq!(compared("vid-profile-unjudged", &avc, Wrapping::Ts), []);
}

/// Une valeur que le flux ne porte pas n'est comparée à rien.
#[covers("SHEET.VERDICT.01")]
#[test]
fn an_absent_value_is_not_compared() {
    let mut f = facts(Codec::H264, 100, 40);
    let none = |id: &str, f: &VideoFacts| assert_eq!(compared(id, f, Wrapping::Ts), [], "{id}");
    let some = |id: &str, f: &VideoFacts| assert_ne!(compared(id, f, Wrapping::Ts), [], "{id}");

    none("vid-level-rate", &f);
    f.picture_rate = Some(ma_core::Ratio { num: 25, den: 1 });
    some("vid-level-rate", &f);

    none("vid-level-hrd-rate", &f);
    f.bit_rate = Some(DeclaredRate::Vbv {
        bit_rate: 1,
        buffer: 1,
    });
    some("vid-level-hrd-rate", &f);

    none("vid-output-reorder", &f);
    f.output.max_reorder = Some(2);
    some("vid-output-reorder", &f);

    // Une image trop grosse y fait sauter des valeurs.
    let mut low = facts(Codec::Mpeg2, 0x48, 0);
    some("vid-output-mpeg2-temporal-reference", &low);
    low.output.low_delay = Some(true);
    none("vid-output-mpeg2-temporal-reference", &low);

    f.references = ReferencesFact::default();
    none("vid-level-dpb", &f);
    f.references.dpb = Some(4);
    some("vid-level-dpb", &f);

    none("vid-hdr-fall-over-cll", &f);
    // 0 : valeur inconnue.
    let light = |max_cll, max_fall| Some(ContentLight { max_cll, max_fall });
    f.content_light = light(0, 400);
    none("vid-hdr-fall-over-cll", &f);
    f.content_light = light(1_000, 400);
    some("vid-hdr-fall-over-cll", &f);

    // SDR : aucune primaire n'est imposée.
    f.transfer = Some(1);
    none("vid-hdr-primaries", &f);
    f.transfer = Some(16);
    some("vid-hdr-primaries", &f);

    some("vid-dvb-chroma-loc", &f);
    f.seq.chroma = Chroma::C422;
    none("vid-dvb-chroma-loc", &f);
}

/// Dolby Vision ne se déclare pas dans un ES brut ; ses proportions, à une taille hors des tableaux DVB,
/// ne se comparent à rien.
#[covers("SHEET.VERDICT.01")]
#[test]
fn nothing_to_compare_is_not_vouched_for() {
    let mut f = facts(Codec::Hevc, 2, 120);
    f.dynamic_hdr.dolby_vision = true;
    let of = |wrapping| compared("vid-hdr-dovi-signalling", &f, wrapping);
    assert_eq!(of(Wrapping::Raw), []);
    for wrapping in [Wrapping::Ts, Wrapping::Other] {
        assert_eq!(of(wrapping), [FactId::DynamicHdr]);
    }

    let mut f = facts(Codec::H264, 100, 40);
    for (size, known) in [((640, 360), false), ((1_920, 1_080), true)] {
        (f.seq.width, f.seq.height) = size;
        let all = compared("vid-dvb-format", &f, Wrapping::Ts);
        assert_eq!(all.contains(&FactId::Aspect), known, "{size:?}");
        assert!(all.contains(&FactId::Size));
    }
}

/// Un profil inconnu : aucune règle d'outils ne vaut, même celles qui n'ont rien trouvé.
#[covers("SHEET.VERDICT.01")]
#[test]
fn an_unknown_profile_vouches_for_nothing() {
    for (codec, known) in [(Codec::H264, 100), (Codec::Hevc, 1), (Codec::Mpeg2, 0x48)] {
        assert!(knows_profile(&facts(codec, known, 120)), "{codec:?}");
    }
    let f = facts(Codec::H264, 99, 40);
    assert!(!knows_profile(&f));
    assert_eq!(compared("vid-profile-tool", &f, Wrapping::Ts), []);
    assert_eq!(compared("vid-profile-constraint", &f, Wrapping::Ts), []);
}

/// Le débit et l'intervalle entre points d'accès s'affichent même si aucune règle ne les juge.
#[covers("SHEET.VERDICT.01")]
#[test]
fn measured_even_when_nothing_judges() {
    const SECOND: i64 = 90_000;
    let read = |wrapping, enabled| {
        let ctx = TrackContext {
            codec: Codec::H264,
            wrapping,
            descriptors: None,
            dovi: None,
        };
        let mut c = Checker::new(&ctx, enabled);
        let mut out = Vec::new();
        let seq = Sequence {
            index: 0,
            first: 0,
            last: 999,
        };
        // Sans profil : aucune limite de débit.
        c.sequence(&seq, &level::plain_facts(Codec::H264), &mut out);
        // En MP4, les jeux de paramètres sont dans l'`avcC` : l'index dit les points d'accès.
        let mut units = vec![build::aud(), build::sps(100, 0), build::pps(false, false)];
        if wrapping == Wrapping::Other {
            units.truncate(1);
        }
        units.push(build::slice(5, 0, 7));
        let idr = annex_b(&units);
        let inter = annex_b(&[build::aud(), build::slice(1, 0, 5)]);
        // 25 images par seconde pendant 4 s ; points d'accès à 0, 1 et 3 s.
        for n in 0..=100u32 {
            let point = [0, 25, 75].contains(&n);
            let t = i64::from(n) * SECOND / 25;
            let au = AuInput {
                decode_idx: n,
                bytes: if point { &idr } else { &inter },
                dts: Some(t),
                pts: Some(t),
                rap: if point { RapKind::Idr } else { RapKind::None },
                random_access: Some(point),
                discontinuity: false,
                new_time_base: false,
            };
            c.access_unit(&au, &mut out);
        }
        c.finish(&mut out);
        let all = c.measured();
        assert!(all.iter().all(|m| m.sequence == 0));
        let rap = all.iter().find(|m| m.rap_max.is_some()).expect("points");
        let bps = all.iter().find_map(|m| m.max_bps);
        ((rap.rap_max, rap.rap_mean), bps.is_some_and(|b| b > 0))
    };
    for wrapping in [Wrapping::Ts, Wrapping::Raw, Wrapping::Other] {
        for enabled in [
            Enabled::default(),
            Enabled::none().with(SubFamily::Level, true),
        ] {
            assert_eq!(
                read(wrapping, enabled),
                ((Some(180_000), Some(135_000)), true),
                "{wrapping:?}"
            );
        }
    }
}
