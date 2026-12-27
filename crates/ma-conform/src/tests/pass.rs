//! Ce que la passe dit au contrôle : descripteurs de la PMT en cours, jonctions de base de temps,
//! images lues avant la 1re séquence.

use ma_core::descriptors::VideoDescriptors;
use ma_core::facts::VideoFacts;

use super::systems::{avc_desc, avc_facts};
use super::*;

/// H.264 High au niveau 4.0.
fn facts() -> VideoFacts {
    avc_facts(100, 0, 40)
}

fn seq(index: u32) -> Sequence {
    Sequence {
        index,
        first: index * 10,
        last: index * 10 + 9,
    }
}

/// PMT qui annonce le niveau `level_idc`.
fn pmt(level_idc: u8) -> VideoDescriptors {
    avc_desc(100, 0, level_idc)
}

fn ts(descriptors: Option<&VideoDescriptors>) -> Checker {
    let ctx = TrackContext {
        codec: Codec::H264,
        wrapping: Wrapping::Ts,
        descriptors,
        dovi: None,
    };
    let enabled = Enabled::none()
        .with(SubFamily::Systems, true)
        .with(SubFamily::Hdr, true)
        .with(SubFamily::Dvb, true);
    Checker::new(&ctx, enabled)
}

fn why(c: &Checker, id: &str, sequence: u32) -> Vec<Why> {
    let all = c.unjudged().iter();
    all.filter(|u| u.rule.def.id == id && u.sequence == sequence)
        .map(|u| u.why)
        .collect()
}

/// Une séquence se compare aux descripteurs de sa PMT, pas à ceux d'une autre version ; si la PMT
/// change pendant la séquence, rien n'est comparé, et c'est dit.
#[covers("VCONF.SYS.02")]
#[test]
fn descriptors_follow_the_pmt() {
    let f = facts();
    let (low, right) = (pmt(10), pmt(40));
    let mut c = ts(Some(&low));
    let mut out = Vec::new();
    c.descriptors(Some(&right));
    c.sequence(&seq(0), &f, &mut out);
    out.retain(|f| f.rule.sub == SubFamily::Systems);
    assert_eq!(out, []);
    assert_eq!(why(&c, "vid-sys-descriptor", 0), []);
    c.descriptors(None);
    c.sequence(&seq(1), &f, &mut out);
    out.retain(|f| f.rule.sub == SubFamily::Systems);
    assert_eq!(out, []);
    for id in [
        "vid-sys-descriptor",
        "vid-hdr-dovi-signalling",
        "vid-dvb-format",
        "vid-dvb-colour",
    ] {
        assert_eq!(why(&c, id, 1), [Why::PmtChanged], "{id}");
    }
    // Donnés une fois, ils valent jusqu'à nouvel ordre.
    c.descriptors(Some(&low));
    c.sequence(&seq(2), &f, &mut out);
    c.sequence(&seq(3), &f, &mut out);
    out.retain(|f| f.rule.sub == SubFamily::Systems);
    assert_eq!(out.len(), 2);
    assert!(out.iter().all(|f| text(f, "field") == "level_idc"));
}

/// Sans descripteur vidéo dans la PMT, il n'y a rien à comparer : la règle n'est pas « tenue ».
#[covers("VCONF.SYS.02")]
#[test]
fn no_descriptor_is_not_judged() {
    for d in [None, Some(&VideoDescriptors::default())] {
        let mut c = ts(d);
        c.sequence(&seq(0), &facts(), &mut Vec::new());
        assert_eq!(why(&c, "vid-sys-descriptor", 0), [Why::NoDescriptor]);
    }
    // MPEG-2 : la règle ne le concerne pas.
    let ctx = TrackContext {
        codec: Codec::Mpeg2,
        wrapping: Wrapping::Ts,
        descriptors: None,
        dovi: None,
    };
    let mut c = Checker::new(&ctx, Enabled::none().with(SubFamily::Systems, true));
    c.sequence(&seq(0), &level::plain_facts(Codec::Mpeg2), &mut Vec::new());
    assert_eq!(c.unjudged(), []);
}

/// Perte avant le 1er SPS : les images d'avant ne sont d'aucune séquence, la séquence 0 est jugée.
#[covers("VCONF.OUTPUT.01")]
#[test]
fn loss_before_the_first_sequence_is_not_its_own() {
    let lone = annex_b(&[build::slice(1, 0, 5)]);
    let mut c = full_checker(Codec::H264);
    let mut out = Vec::new();
    feed(&mut c, 0, &lone, true, &mut out);
    feed(&mut c, 1, &lone, false, &mut out);
    let output = |c: &Checker| {
        let all = c.unjudged().iter();
        all.filter(|u| u.rule.sub == SubFamily::Output).count()
    };
    let first = Sequence {
        index: 0,
        first: 2,
        last: 9,
    };
    c.sequence(&first, &facts(), &mut out);
    assert_eq!(output(&c), 0);
    // Aucune séquence ne s'ouvre : c'est dit.
    let mut c = full_checker(Codec::H264);
    feed(&mut c, 0, &lone, true, &mut out);
    feed(&mut c, 1, &lone, false, &mut out);
    c.finish(&mut out);
    assert_ne!(output(&c), 0);
}

/// Jonction annoncée (`discontinuity_indicator`), sans perte : aucun temps n'est comparé à travers
/// elle, et les unités de l'entrée restent jugées.
#[covers("VCONF.DVB.02", "VCONF.OUTPUT.01")]
#[test]
fn announced_time_base_is_not_measured_across() {
    let idr = annex_b(&[
        build::aud(),
        build::sps(100, 0),
        build::pps(false, false),
        build::slice(5, 0, 7),
    ]);
    let inter = annex_b(&[build::aud(), build::slice(1, 0, 5)]);
    // 25 images par seconde, points d'accès toutes les 4,96 s ; la nouvelle base avance de 0,12 s,
    // trop peu pour se voir sans annonce.
    let run = |told: bool| {
        let mut c = ts(None);
        let mut out = Vec::new();
        for n in 0..=124u32 {
            let t = i64::from(n) * 3_600 + if n >= 60 { 10_800 } else { 0 };
            let point = n % 124 == 0;
            let au = AuInput {
                decode_idx: n,
                bytes: if point { &idr } else { &inter },
                dts: Some(t),
                pts: Some(t),
                rap: if point { RapKind::Idr } else { RapKind::None },
                random_access: Some(point),
                discontinuity: false,
                new_time_base: told && n == 60,
            };
            c.access_unit(&au, &mut out);
        }
        c.finish(&mut out);
        ids(&out)
    };
    let found = run(false);
    assert!(found.contains(&("vid-dvb-rap-interval", 124)), "{found:?}");
    let found = run(true);
    assert!(
        found.iter().all(|f| f.0 != "vid-dvb-rap-interval"),
        "{found:?}"
    );
    // Les unités de l'entrée restent jugées : l'AUD manquant est compté.
    let mut c = ts(None);
    let mut out = Vec::new();
    let bare = annex_b(&[build::slice(5, 0, 7)]);
    for (n, bytes) in [(0, &idr), (1, &bare)] {
        let au = AuInput {
            decode_idx: n,
            bytes,
            dts: None,
            pts: None,
            rap: RapKind::None,
            random_access: None,
            discontinuity: false,
            new_time_base: n == 1,
        };
        c.access_unit(&au, &mut out);
    }
    assert_eq!(ids(&out), [("vid-sys-aud", 1)]);
}

/// Codes de la base : uniques, stables.
#[test]
fn reasons_have_distinct_codes() {
    let mut codes: Vec<_> = Why::ALL.iter().map(|w| w.as_str()).collect();
    codes.sort_unstable();
    codes.dedup();
    assert_eq!(codes.len(), Why::ALL.len());
}
