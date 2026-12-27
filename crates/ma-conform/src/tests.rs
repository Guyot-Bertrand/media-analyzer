//! Tests des règles sur des flux fabriqués bit à bit : pour chacune, un flux fautif et un sain.

use ma_core::facts::{FactId, FactUnit, Sequence, VideoFacts};
use ma_core::{Codec, Param, ParamKind, RapKind, Severity};
use ma_es::StoredParam;
use ma_testkit::check_catalog;
use ma_trace::covers;
use proptest::prelude::*;

use crate::{
    AuInput, Checker, Enabled, Finding, MAX_AU_UNITS, MESSAGES, RULES, SubFamily, TrackContext,
    Unjudged, Why, Wrapping, fact_of_syntax_rule, judges,
};

mod avc;
mod build;
mod dvb;
mod hdr;
mod hevc;
mod level;
mod mpeg2;
mod output;
mod pass;
mod scope;
mod systems;

/// Entrée d'index : ses unités, sans code de début.
type Au = Vec<Vec<u8>>;

fn annex_b(units: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    for u in units {
        out.extend_from_slice(&[0, 0, 1]);
        out.extend_from_slice(u);
    }
    out
}

/// Les règles activées par défaut, sauf celles du TS (la plupart des images fabriquées n'ont pas d'AUD).
fn full_checker(codec: Codec) -> Checker {
    checker_of(codec, Enabled::default().with(SubFamily::Systems, false))
}

/// Sans l'ordre de sortie ni les règles du TS : les images fabriquées pour les autres règles ont
/// toutes le même POC, et la plupart n'ont pas d'AUD.
fn checker(codec: Codec) -> Checker {
    let enabled = Enabled::default()
        .with(SubFamily::Output, false)
        .with(SubFamily::Systems, false);
    checker_of(codec, enabled)
}

fn checker_of(codec: Codec, enabled: Enabled) -> Checker {
    let ctx = TrackContext {
        codec,
        wrapping: Wrapping::Ts,
        descriptors: None,
        dovi: None,
    };
    Checker::new(&ctx, enabled)
}

fn feed(c: &mut Checker, idx: u32, bytes: &[u8], discontinuity: bool, out: &mut Vec<Finding>) {
    let au = AuInput {
        decode_idx: idx,
        bytes,
        dts: None,
        pts: None,
        rap: RapKind::None,
        random_access: None,
        discontinuity,
        new_time_base: false,
    };
    c.access_unit(&au, out);
}

fn run(codec: Codec, entries: &[Au]) -> Vec<Finding> {
    let mut c = checker(codec);
    let mut out = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        feed(
            &mut c,
            u32::try_from(i).unwrap(),
            &annex_b(e),
            false,
            &mut out,
        );
    }
    c.finish(&mut out);
    check_findings(&out);
    out
}

/// Tout constat respecte sa déclaration : paramètres du message, fait parmi ceux de la règle.
fn check_findings(out: &[Finding]) {
    for f in out {
        let names: Vec<_> = f.params.iter().map(|p| p.0).collect();
        assert_eq!(names, f.rule.def.params, "{}", f.rule.def.id);
        assert!(f.fact.is_none_or(|x| f.rule.facts.contains(&x)), "{f:?}");
    }
}

/// Une règle qui met un fait en faute le compare. Appelé par [`Checker::sequence`] dans tous les tests.
pub(crate) fn in_scope(out: &[Finding], f: &VideoFacts, wrapping: Wrapping) {
    for x in out
        .iter()
        .filter(|x| x.rule.def.id != "vid-profile-unjudged")
    {
        assert!(
            x.fact.is_none_or(|fact| judges(x.rule, fact, f, wrapping)),
            "{x:?}"
        );
    }
}

fn ids(out: &[Finding]) -> Vec<(&'static str, u32)> {
    out.iter().map(|f| (f.rule.def.id, f.decode_idx)).collect()
}

fn text<'a>(f: &'a Finding, name: &str) -> &'a str {
    match f.params.iter().find(|p| p.0 == name) {
        Some((_, Param::Text(t))) => t,
        other => panic!("paramètre texte {name} attendu : {other:?}"),
    }
}

fn uint(f: &Finding, name: &str) -> u64 {
    match f.params.iter().find(|p| p.0 == name) {
        Some((_, Param::UInt(n))) => *n,
        other => panic!("paramètre entier {name} attendu : {other:?}"),
    }
}

/// Le seul constat, de la règle `id`.
fn only<'a>(out: &'a [Finding], id: &str) -> &'a Finding {
    assert_eq!(out.len(), 1, "{out:#?}");
    assert_eq!(out[0].rule.def.id, id);
    &out[0]
}

#[covers("VCONF.PROFILE.01")]
#[test]
fn catalog_complete() {
    let locales = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
    assert_eq!(check_catalog(MESSAGES, &locales), Vec::<String>::new());
    let of_rules: Vec<_> = RULES.iter().map(|r| r.def).collect();
    assert_eq!(of_rules, MESSAGES);
    for (i, r) in RULES.iter().enumerate() {
        // Le plan abrège « systems » dans les identifiants.
        let sub = r.sub.as_str().replace("systems", "sys");
        assert!(r.def.id.starts_with(&format!("vid-{sub}-")));
        assert!(RULES[..i].iter().all(|o| o.def.id != r.def.id));
    }
}

#[test]
fn dvb_is_off_by_default() {
    let e = Enabled::default();
    for s in SubFamily::ALL {
        assert_eq!(e.has(s), s != SubFamily::Dvb, "{s:?}");
    }
    assert!(e.with(SubFamily::Dvb, true).has(SubFamily::Dvb));
}

/// Une règle de syntaxe citée par la table existe (une faute de frappe la rendrait muette).
#[test]
fn syntax_rules_map_to_facts() {
    let all: Vec<&str> = ma_h264::MESSAGES
        .iter()
        .chain(ma_h265::MESSAGES)
        .chain(ma_mpeg2v::MESSAGES)
        .map(|d| d.id)
        .collect();
    let mapped: Vec<_> = all
        .iter()
        .filter(|id| fact_of_syntax_rule(id).is_some())
        .collect();
    let src = include_str!("rule.rs");
    let cited = src.matches("\"syn-").count();
    assert_eq!(mapped.len(), cited);
    assert_eq!(fact_of_syntax_rule("syn-h264-sps-crop"), Some(FactId::Crop));
    assert_eq!(
        fact_of_syntax_rule("syn-hevc-pps-tiles"),
        Some(FactId::Tiles)
    );
    assert_eq!(fact_of_syntax_rule("syn-h264-slice-qp"), None);
}

#[test]
fn a_disabled_family_is_silent() {
    let sick = [
        vec![
            build::sps(66, 0),
            build::pps(true, false),
            build::slice(5, 0, 7),
        ],
        vec![build::sei(&[5]), build::aud(), build::slice(1, 0, 5)],
    ];
    assert_eq!(run(Codec::H264, &sick).len(), 2);
    let ctx = TrackContext {
        codec: Codec::H264,
        wrapping: Wrapping::Other,
        descriptors: None,
        dovi: None,
    };
    let enabled = Enabled::default().with(SubFamily::Output, false);
    for (sub, id) in [
        (SubFamily::Order, "vid-profile-tool"),
        (SubFamily::Profile, "vid-order-aud"),
    ] {
        let mut c = Checker::new(&ctx, enabled.with(sub, false));
        let mut out = Vec::new();
        for (i, e) in sick.iter().enumerate() {
            feed(
                &mut c,
                u32::try_from(i).unwrap(),
                &annex_b(e),
                false,
                &mut out,
            );
        }
        assert_eq!(only(&out, id).rule.def.id, id);
    }
}

/// Une règle répétée : un constat, puis un compte d'images ; la séquence suivante a le sien.
#[test]
fn repeated_rule_gives_one_finding_and_a_count() {
    let mut c = checker(Codec::H264);
    let mut out = Vec::new();
    let start = annex_b(&[
        build::aud(),
        build::sps(77, 0),
        build::pps(false, false),
        build::slice(5, 0, 7),
    ]);
    let late = annex_b(&[build::sei(&[5]), build::aud(), build::slice(1, 0, 5)]);
    let facts = {
        let mut cx = ma_h264::Context::new();
        cx.parse(
            &ma_bits::rbsp(&build::sps(77, 0)).data,
            true,
            &mut ma_bits::Fast,
        );
        ma_h264::facts(cx.sps(0).unwrap(), None)
    };
    for (index, first) in [(0, 0), (1, 4)] {
        let last = first + 3;
        c.sequence(&Sequence { index, first, last }, &facts, &mut out);
        feed(&mut c, first, &start, false, &mut out);
        for i in first + 1..=last {
            feed(&mut c, i, &late, false, &mut out);
        }
    }
    c.finish(&mut out);
    assert_eq!(ids(&out), [("vid-order-aud", 1), ("vid-order-aud", 5)]);
    let counts: Vec<_> = c
        .counts()
        .iter()
        .map(|(k, n)| (k.sequence, k.cause, k.decode_idx, *n))
        .collect();
    assert_eq!(counts, [(0, "late", 1, 3), (1, "late", 5, 3)]);
}

#[test]
fn units_beyond_the_bound_are_reported() {
    let mut au = vec![
        build::sps(77, 0),
        build::pps(false, false),
        build::slice(5, 0, 7),
    ];
    au.resize(MAX_AU_UNITS, vec![0x0C, 0xFF, 0x80]);
    let mut c = checker(Codec::H264);
    let mut out = Vec::new();
    feed(&mut c, 0, &annex_b(&au), false, &mut out);
    assert_eq!(c.cut(), None);
    au.push(vec![0x0C, 0xFF, 0x80]);
    feed(&mut c, 1, &annex_b(&au), false, &mut out);
    feed(&mut c, 2, &annex_b(&au), false, &mut out);
    let cut = c.cut().unwrap();
    assert_eq!((cut.decode_idx, cut.entries), (1, 2));
    assert_eq!(out, []);
}

/// Jeux reçus hors du flux (`avcC`) : la 1re image les trouve, et l'outil est jugé.
#[test]
fn stored_sets_are_read() {
    let (sps, pps) = (build::sps(66, 0), build::pps(true, false));
    let set = |kind, serial, bytes| StoredParam {
        kind,
        id: 0,
        serial,
        dep: None,
        decode_idx: 0,
        offset: 0,
        bytes,
    };
    let mut c = checker(Codec::H264);
    let mut out = Vec::new();
    // Dans le désordre : ils sont lus par `serial`.
    c.parameters(&[set(ParamKind::Pps, 1, &pps), set(ParamKind::Sps, 0, &sps)]);
    feed(
        &mut c,
        0,
        &annex_b(&[build::slice(5, 0, 7)]),
        false,
        &mut out,
    );
    assert_eq!(text(only(&out, "vid-profile-tool"), "tool"), "cabac");
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]
    /// Octets quelconques, codes de début fréquents : ni panique, ni constat mal déclaré.
    #[test]
    fn hostile_bytes_do_not_panic(
        units in prop::collection::vec(prop::collection::vec(any::<u8>(), 1..40), 0..30),
        cut in any::<bool>(),
    ) {
        for codec in [Codec::H264, Codec::Hevc, Codec::Mpeg2] {
            let mut c = full_checker(codec);
            let mut out = Vec::new();
            let prologue = match codec {
                Codec::H264 => vec![build::sps(66, 0x40), build::pps(true, true)],
                Codec::Hevc => hevc::sets(&hevc::SetsB::default()),
                Codec::Mpeg2 => mpeg2::intra(),
            };
            feed(&mut c, 0, &annex_b(&prologue), false, &mut out);
            for (i, chunk) in units.chunks(5).enumerate() {
                feed(&mut c, u32::try_from(i).unwrap() + 1, &annex_b(chunk), cut, &mut out);
            }
            c.finish(&mut out);
            check_findings(&out);
        }
    }
}

fn params_error(f: &Finding) {
    assert_eq!(f.severity, Severity::Error);
}
