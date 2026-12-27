//! H.264.

use super::build::{END_OF_SEQ, END_OF_STREAM, PpsB, SpsB, aud, pps, sei, slice, slice_of, sps};
use super::*;

/// IDR Main saine : AUD, SPS, PPS, slice.
fn idr() -> Au {
    vec![aud(), sps(77, 0), pps(false, false), slice(5, 0, 7)]
}

fn after_idr(au: Au) -> Vec<Finding> {
    run(Codec::H264, &[idr(), au])
}

#[covers("VCONF.ORDER.01")]
#[test]
fn aud_not_first() {
    let out = after_idr(vec![pps(false, false), aud(), slice(1, 0, 5)]);
    let f = only(&out, "vid-order-aud");
    params_error(f);
    assert_eq!((f.decode_idx, f.fact), (1, Some(FactId::Delimiters)));
    assert_eq!((text(f, "reason"), text(f, "unit")), ("late", "PPS"));
    assert_eq!(uint(f, "rank"), 2);
    assert_eq!(text(f, "clause"), "H.264 §7.4.1.2.3");

    let out = after_idr(vec![aud(), aud(), slice(1, 0, 5)]);
    assert_eq!(text(only(&out, "vid-order-aud"), "reason"), "repeat");

    assert_eq!(after_idr(vec![aud(), sei(&[5]), slice(1, 0, 5)]), []);
    // Sans AUD : une obligation du système (H.222.0), pas de l'ordre des unités.
    assert_eq!(after_idr(vec![slice(1, 0, 5)]), []);
}

/// Paire de trames dans une entrée : la 2de access unit a son AUD.
#[covers("VCONF.ORDER.01")]
#[test]
fn aud_between_fields_ok() {
    assert_eq!(
        after_idr(vec![
            aud(),
            slice(1, 0, 5),
            aud(),
            sei(&[1]),
            slice(1, 0, 5)
        ]),
        []
    );
    let out = after_idr(vec![
        aud(),
        slice(1, 0, 5),
        sei(&[1]),
        aud(),
        slice(1, 0, 5),
    ]);
    let f = only(&out, "vid-order-aud");
    assert_eq!((text(f, "unit"), uint(f, "rank")), ("SEI", 2));
}

/// Une SEI après la 1re slice d'une image qui en compte deux ouvre une access unit : l'image est
/// coupée en deux.
#[covers("VCONF.ORDER.01")]
#[test]
fn sei_after_first_slice() {
    let out = run(
        Codec::H264,
        &[
            idr(),
            vec![slice(1, 0, 5)],
            vec![sei(&[5]), slice(1, 40, 5)],
        ],
    );
    let f = only(&out, "vid-order-incomplete-au");
    assert_eq!((f.decode_idx, uint(f, "first_mb")), (2, 40));
    assert_eq!(text(f, "unit"), "SEI");
    // La même faute dans une seule entrée (échantillon MP4).
    let out = after_idr(vec![slice(1, 0, 5), sei(&[5]), slice(1, 40, 5)]);
    assert_eq!(only(&out, "vid-order-incomplete-au").decode_idx, 1);
    // Début de l'image absent, sans unité intercalée.
    let out = after_idr(vec![slice(1, 40, 5)]);
    assert_eq!(text(only(&out, "vid-order-incomplete-au"), "unit"), "none");

    // Deux slices de suite, et une SEI après l'unique slice (tête de l'image suivante) : sain.
    assert_eq!(after_idr(vec![slice(1, 0, 5), slice(1, 40, 5)]), []);
    assert_eq!(
        after_idr(vec![slice(1, 0, 5), sei(&[5]), slice(1, 0, 5)]),
        []
    );
}

#[test]
fn incomplete_au_is_not_judged_without_proof() {
    // Début du flux au milieu d'une image.
    let sets = vec![sps(77, 0), pps(false, false), slice(1, 40, 5)];
    assert_eq!(run(Codec::H264, &[sets, vec![slice(1, 0, 5)]]), []);
    // Baseline : ordre des slices libre ; Constrained Baseline : non.
    let baseline = |flags| {
        run(
            Codec::H264,
            &[
                vec![sps(66, flags), pps(false, false), slice(5, 0, 7)],
                vec![slice(1, 40, 5), slice(1, 0, 5)],
            ],
        )
    };
    assert_eq!(baseline(0), []);
    assert_eq!(ids(&baseline(0x40)), [("vid-order-incomplete-au", 1)]);
    // Image redondante, que l'index a mise dans sa propre entrée.
    let redundant = PpsB {
        redundant: true,
        ..PpsB::default()
    };
    let out = run(
        Codec::H264,
        &[
            vec![
                sps(66, 0x40),
                redundant.bytes(),
                slice_of(5, 0, 7, 0, Some(0)),
            ],
            vec![slice_of(5, 0, 7, 0, Some(1))],
        ],
    );
    assert_eq!(ids(&out), [("vid-profile-constraint", 0)], "{out:#?}");
}

#[covers("VCONF.ORDER.01")]
#[test]
fn param_unavailable() {
    let second = PpsB {
        id: 1,
        ..PpsB::default()
    };
    // Le PPS 1 arrive juste après la slice qui le cite.
    let out = run(
        Codec::H264,
        &[
            idr(),
            vec![aud(), slice_of(1, 0, 5, 1, None)],
            vec![second.bytes(), slice_of(1, 0, 5, 1, None)],
        ],
    );
    let f = only(&out, "vid-order-param-unavailable");
    assert_eq!((f.decode_idx, text(f, "set"), uint(f, "id")), (1, "PPS", 1));
    assert_eq!((text(f, "unit"), uint(f, "rank")), ("non-IDR slice", 2));
    assert_eq!(text(f, "clause"), "H.264 §7.4.1.2.1");
    // Le PPS est là, pas son SPS.
    let orphan = PpsB {
        id: 1,
        sps_id: 3,
        ..PpsB::default()
    };
    let out = after_idr(vec![orphan.bytes(), slice_of(1, 0, 5, 1, None)]);
    let f = only(&out, "vid-order-param-unavailable");
    assert_eq!((text(f, "set"), uint(f, "id")), ("SPS", 3));

    assert_eq!(
        after_idr(vec![second.bytes(), slice_of(1, 0, 5, 1, None)]),
        []
    );
}

#[test]
fn stream_start_without_params_is_silent() {
    let p = || vec![slice(1, 0, 5)];
    assert_eq!(run(Codec::H264, &[p(), p(), idr(), p()]), []);
    // De même après une perte.
    let mut c = checker(Codec::H264);
    let mut out = Vec::new();
    let missing = annex_b(&[slice_of(1, 0, 5, 1, None)]);
    feed(&mut c, 0, &annex_b(&idr()), false, &mut out);
    feed(&mut c, 1, &missing, true, &mut out);
    feed(&mut c, 2, &missing, false, &mut out);
    assert_eq!(out, []);
    // Même après une IDR : le PPS 1 a pu passer dans la perte.
    feed(&mut c, 3, &annex_b(&idr()), false, &mut out);
    feed(&mut c, 4, &missing, false, &mut out);
    assert_eq!(out, []);
}

/// Capture commencée entre deux IDR : le PPS 1 n'a été envoyé qu'à l'IDR d'avant. Le flux est
/// conforme ; rien ne le réclame, pas même après l'IDR suivante.
#[test]
fn capture_from_the_middle_never_claims_a_set() {
    let mut open = idr();
    open[3] = slice(1, 0, 7);
    let cites_1 = || vec![aud(), slice_of(1, 0, 5, 1, None)];
    assert_eq!(run(Codec::H264, &[open, cites_1(), idr(), cites_1()]), []);
}

/// SVC (§F.7.4.1.2.3) : une unité préfixe (NAL 14) devant chaque slice ; l'index coupe l'image à
/// la seconde.
#[test]
fn svc_prefix_units_are_silent() {
    let prefix = || vec![0x6E, 0x40, 0x80, 0x07, 0x80];
    let mut first = idr();
    first.insert(3, prefix());
    let halves = [
        vec![prefix(), slice(1, 0, 5)],
        vec![prefix(), slice(1, 40, 5)],
    ];
    let mut split = vec![first.clone()];
    for _ in 0..3 {
        split.extend(halves.clone());
    }
    assert_eq!(run(Codec::H264, &split), []);
    assert_eq!(run(Codec::H264, &[first, halves.concat()]), []);
}

/// MVC en ES brut : SPS de vue (NAL 15), PPS, SEI et slices de vue (NAL 20) après la base ;
/// l'index les met devant l'AUD suivante.
#[test]
fn mvc_view_units_are_silent() {
    let mut subset = sps(118, 0);
    subset[0] = 0x6F;
    let view = [
        subset,
        pps(false, false),
        sei(&[37]),
        vec![0x74, 0x40, 0x80, 0x07, 0x88, 0x80],
    ];
    let next = |first: Vec<Vec<u8>>| [view.to_vec(), first].concat();
    let mut base = idr();
    base.insert(3, sei(&[0]));
    let p = vec![aud(), sei(&[0]), slice(1, 0, 5)];
    assert_eq!(run(Codec::H264, &[base, next(p.clone()), next(p)]), []);
}

/// Les profils à `chroma_format_idc` ne tiennent jamais les clauses A.2.1 à A.2.3, qui interdisent
/// cet élément dans le SPS (§7.4.2.1.1, NOTE 1).
#[covers("VCONF.PROFILE.01")]
#[test]
fn high_cannot_claim_main() {
    let out = run(
        Codec::H264,
        &[vec![sps(100, 0x40), pps(false, false), slice(5, 0, 7)]],
    );
    let f = only(&out, "vid-profile-constraint");
    assert_eq!((text(f, "claim"), text(f, "tool")), ("Main", "high_syntax"));
}

/// Drapeau contredit par les paramètres, puis par des images : le compte reste celui des
/// paramètres.
#[test]
fn parameter_fault_is_not_counted_per_picture() {
    let mut c = checker(Codec::H264);
    let mut out = Vec::new();
    let first = annex_b(&[sps(77, 0x80), pps(true, false), slice(5, 0, 7)]);
    feed(&mut c, 0, &first, false, &mut out);
    for i in 1..4 {
        feed(&mut c, i, &annex_b(&[slice(1, 0, 6)]), false, &mut out);
    }
    assert_eq!(text(only(&out, "vid-profile-constraint"), "tool"), "cabac");
    assert_eq!(c.counts()[0].1, 1);
}

/// Entrée abîmée : l'ordre de ses unités ne prouve rien (deux access units recollées).
#[test]
fn damaged_entry_is_not_judged() {
    let mut c = checker(Codec::H264);
    let mut out = Vec::new();
    feed(&mut c, 0, &annex_b(&idr()), false, &mut out);
    let glued = annex_b(&[aud(), sei(&[1]), aud(), slice(1, 40, 5)]);
    feed(&mut c, 1, &glued, true, &mut out);
    assert_eq!(out, []);
}

#[covers("VCONF.ORDER.01")]
#[test]
fn buffering_period_second() {
    // 2e message de la 1re SEI, puis 1er message de la 2e SEI.
    for (au, sei_rank, message) in [
        (vec![sei(&[5, 0]), slice(1, 0, 5)], 1, 2),
        (vec![sei(&[5]), sei(&[0]), slice(1, 0, 5)], 2, 1),
    ] {
        let out = after_idr(au);
        let f = only(&out, "vid-order-buffering-period");
        assert_eq!((uint(f, "sei"), uint(f, "message")), (sei_rank, message));
    }
    assert_eq!(
        after_idr(vec![aud(), sei(&[0, 1, 5]), sei(&[5]), slice(1, 0, 5)]),
        []
    );
}

/// Taille et type de SEI au-delà de 255 (octets 0xFF cumulés) : les messages suivants sont situés.
#[test]
fn long_sei_messages_are_skipped() {
    let mut u = vec![0x06, 5, 0xFF, 45];
    u.extend(std::iter::repeat_n(0x55, 300));
    u.extend_from_slice(&[0, 1, 0x11, 0x80]);
    let f = after_idr(vec![u, slice(1, 0, 5)]);
    assert_eq!(uint(only(&f, "vid-order-buffering-period"), "message"), 2);
}

#[covers("VCONF.ORDER.01")]
#[test]
fn unit_after_eos() {
    let out = after_idr(vec![
        aud(),
        slice(1, 0, 5),
        END_OF_SEQ.to_vec(),
        slice(1, 40, 5),
    ]);
    let f = only(&out, "vid-order-end");
    assert_eq!((f.decode_idx, text(f, "end")), (1, "sequence"));
    assert_eq!((text(f, "unit"), uint(f, "rank")), ("non-IDR slice", 4));
    // Fin de flux : plus rien, pas même du remplissage.
    let filler = vec![0x0C, 0xFF, 0x80];
    let out = after_idr(vec![slice(1, 0, 5), END_OF_STREAM.to_vec(), filler.clone()]);
    let f = only(&out, "vid-order-end");
    assert_eq!((text(f, "end"), text(f, "unit")), ("stream", "filler data"));

    let end = [END_OF_SEQ.to_vec(), END_OF_STREAM.to_vec()];
    let mut au = vec![slice(1, 0, 5)];
    au.extend(end);
    assert_eq!(run(Codec::H264, &[idr(), au, idr()]), []);
    assert_eq!(
        after_idr(vec![slice(1, 0, 5), END_OF_SEQ.to_vec(), filler]),
        []
    );
    // Baseline, ordre des slices libre : la slice peut ouvrir l'image suivante.
    let base = vec![sps(66, 0), pps(false, false), slice(5, 0, 7)];
    let free = vec![slice(1, 0, 5), END_OF_SEQ.to_vec(), slice(5, 40, 7)];
    assert_eq!(run(Codec::H264, &[base, free]), []);
}

/// Un constat par outil, avec l'outil et le profil.
fn tools(sets: Vec<Vec<u8>>, slices: &[Vec<u8>]) -> Vec<(String, String)> {
    let mut entries = vec![sets];
    entries[0].push(slice(5, 0, 7));
    entries.extend(slices.iter().map(|s| vec![s.clone()]));
    run(Codec::H264, &entries)
        .iter()
        .map(|f| {
            assert_eq!(f.rule.def.id, "vid-profile-tool");
            params_error(f);
            (text(f, "tool").to_owned(), text(f, "profile").to_owned())
        })
        .collect()
}

fn pair(a: &str, b: &str) -> (String, String) {
    (a.to_owned(), b.to_owned())
}

#[covers("VCONF.PROFILE.01")]
#[test]
fn cabac_in_baseline() {
    let out = run(
        Codec::H264,
        &[vec![sps(66, 0xC0), pps(true, false), slice(5, 0, 7)]],
    );
    let f = only(&out, "vid-profile-tool");
    assert_eq!(text(f, "tool"), "cabac");
    assert_eq!(text(f, "profile"), "Constrained Baseline");
    assert_eq!(text(f, "clause"), "H.264 §A.2.1");
    assert_eq!(f.fact, Some(FactId::Entropy));
    let field = f.field.unwrap();
    assert_eq!(
        (field.unit, field.field),
        (FactUnit::Pps, "entropy_coding_mode_flag")
    );

    assert_eq!(tools(vec![sps(66, 0xC0), pps(false, false)], &[]), []);
    assert_eq!(tools(vec![sps(77, 0x40), pps(true, false)], &[]), []);
}

#[covers("VCONF.PROFILE.01")]
#[test]
fn b_slice_in_baseline() {
    let b = [slice(1, 0, 6), slice(1, 0, 1)];
    let sets = |p| vec![sps(p, 0), pps(false, false)];
    assert_eq!(tools(sets(66), &b), [pair("b_slices", "Baseline")]);
    assert_eq!(tools(sets(77), &b), []);
    assert_eq!(tools(sets(66), &[slice(1, 0, 0)]), []);
}

#[covers("VCONF.PROFILE.01")]
#[test]
fn transform8x8_in_main() {
    assert_eq!(
        tools(vec![sps(77, 0), pps(true, true)], &[]),
        [pair("transform_8x8", "Main")]
    );
    assert_eq!(tools(vec![sps(100, 0), pps(true, true)], &[]), []);
}

#[covers("VCONF.PROFILE.01")]
#[test]
fn two_tools_two_findings() {
    assert_eq!(
        tools(
            vec![sps(66, 0), pps(true, false)],
            &[slice(1, 0, 6), slice(1, 0, 6)]
        ),
        [pair("cabac", "Baseline"), pair("b_slices", "Baseline")]
    );
}

#[covers("VCONF.PROFILE.01")]
#[test]
fn other_avc_tools() {
    let base = |p: u8| SpsB {
        profile_idc: p,
        ..SpsB::default()
    };
    let interlaced = SpsB {
        frame_mbs_only: false,
        ..base(66)
    };
    assert_eq!(
        tools(vec![interlaced.bytes(), pps(false, false)], &[]),
        [pair("interlace", "Baseline")]
    );
    let ten = |p| {
        SpsB {
            depth: 10,
            ..base(p)
        }
        .bytes()
    };
    let deep = |p| tools(vec![ten(p), pps(false, false)], &[]);
    assert_eq!(deep(100), [pair("bit_depth", "High")]);
    assert_eq!(deep(110), []);
    let c422 = |p| {
        SpsB {
            chroma: 2,
            ..base(p)
        }
        .bytes()
    };
    let wide = |p| tools(vec![c422(p), pps(false, false)], &[]);
    assert_eq!(wide(110), [pair("chroma", "High 10")]);
    assert_eq!(wide(122), []);
    let groups = PpsB {
        groups_minus1: 1,
        ..PpsB::default()
    };
    assert_eq!(
        tools(vec![sps(77, 0), groups.bytes()], &[]),
        [pair("slice_groups", "Main")]
    );
    assert_eq!(tools(vec![sps(66, 0), groups.bytes()], &[]), []);
    let weighted = PpsB {
        weighted: true,
        ..PpsB::default()
    };
    assert_eq!(
        tools(vec![sps(66, 0), weighted.bytes()], &[]),
        [pair("weighted_prediction", "Baseline")]
    );
    // SP (3) et partitions de données : Extended seulement.
    assert_eq!(
        tools(vec![sps(77, 0), pps(false, false)], &[slice(1, 0, 3)]),
        [pair("sp_si_slices", "Main")]
    );
    let partition = vec![vec![0x62, 0xB8, 0x80]];
    let sets = |p| vec![sps(p, 0), pps(false, false), slice(5, 0, 7)];
    let out = run(Codec::H264, &[[sets(77), partition.clone()].concat()]);
    assert_eq!(
        text(only(&out, "vid-profile-tool"), "tool"),
        "data_partitioning"
    );
    assert_eq!(run(Codec::H264, &[[sets(88), partition].concat()]), []);
}

#[covers("VCONF.PROFILE.01")]
#[test]
fn constraint_flags_are_judged() {
    // B en High avec constraint_set5_flag = 1 ; entrelacé avec constraint_set4_flag = 1.
    let run_flags = |p: u8, flags: u8, frame_mbs_only: bool, ref_frames: u32| {
        let s = SpsB {
            profile_idc: p,
            flags,
            frame_mbs_only,
            ref_frames,
            ..SpsB::default()
        };
        run(
            Codec::H264,
            &[
                vec![s.bytes(), pps(false, false), slice(5, 0, 7)],
                vec![slice_of(1, 0, 6, 0, None)],
            ],
        )
    };
    let out = run_flags(100, 0x04, true, 1);
    let f = only(&out, "vid-profile-constraint");
    params_error(f);
    assert_eq!(text(f, "flag"), "constraint_set5_flag");
    assert_eq!((text(f, "claim"), text(f, "tool")), ("no_b", "b_slices"));
    assert_eq!(f.field.unwrap().field, "constraint_set5_flag");
    let out = run_flags(100, 0x08, false, 1);
    let f = only(&out, "vid-profile-constraint");
    assert_eq!((text(f, "claim"), text(f, "tool")), ("frames", "interlace"));
    // High 10 Intra : des images P ou B, et des images de référence.
    let out = run_flags(110, 0x10, true, 1);
    let f = only(&out, "vid-profile-constraint");
    assert_eq!(
        (text(f, "claim"), text(f, "tool")),
        ("High 10 Intra", "reference_frames")
    );
    let out = run_flags(110, 0x10, true, 0);
    assert_eq!(
        text(only(&out, "vid-profile-constraint"), "tool"),
        "non_idr_pictures"
    );
    assert_eq!(run_flags(100, 0, false, 1), []);
    // Main qui se dit aussi Baseline (constraint_set0_flag) avec des slices B.
    let out = run_flags(77, 0x80, true, 1);
    let f = only(&out, "vid-profile-constraint");
    assert_eq!(
        (text(f, "claim"), text(f, "clause")),
        ("Baseline", "H.264 §A.2.1")
    );
}

#[covers("VCONF.PROFILE.01")]
#[test]
fn unknown_profile_unjudged() {
    let out = |p| {
        run(
            Codec::H264,
            &[
                vec![sps(p, 0), pps(true, true), slice(5, 0, 7)],
                vec![slice(1, 0, 6)],
            ],
        )
    };
    let o = out(118);
    let f = only(&o, "vid-profile-unjudged");
    assert_eq!(f.severity, Severity::Info);
    assert_eq!(
        (text(f, "reason"), text(f, "profile")),
        ("scope", "Multiview High")
    );
    let o = out(99);
    let f = only(&o, "vid-profile-unjudged");
    assert_eq!(
        (text(f, "reason"), text(f, "profile")),
        ("unknown", "profile_idc 99")
    );
}

/// Les faits seuls (sans lire le flux) suffisent pour les outils des paramètres, et le flux ne
/// les redit pas.
#[test]
fn facts_alone_judge_parameter_tools() {
    let units = [sps(66, 0), pps(true, false)];
    let mut cx = ma_h264::Context::new();
    for u in &units {
        cx.parse(&ma_bits::rbsp(u).data, true, &mut ma_bits::Fast);
    }
    let facts = ma_h264::facts(cx.sps(0).unwrap(), cx.pps(0));
    let seq = Sequence {
        index: 0,
        first: 7,
        last: 9,
    };
    let mut c = checker(Codec::H264);
    let mut out = Vec::new();
    c.sequence(&seq, &facts, &mut out);
    assert_eq!(ids(&out), [("vid-profile-tool", 7)]);
    feed(
        &mut c,
        7,
        &annex_b(&[units.to_vec(), vec![slice(5, 0, 7)]].concat()),
        false,
        &mut out,
    );
    assert_eq!(out.len(), 1);
    assert_eq!(c.counts()[0].1, 1);
}
