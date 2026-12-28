//! Tests de la lecture MPEG-2 : unités fabriquées avec `BitWriter` (voir `build`), règles,
//! modes rapide et détaillé, robustesse.

#![allow(clippy::many_single_char_names)] // fabriques de bits : h, v, n, d, q…

use crate::{Context, Parsed, Sequence, Unit, rules};
use ma_bits::{End, Fast, Recorder, Rule, SyntaxNode, TreeRecorder, UnitTree, Value};
use ma_core::{Interp, Label, Timecode};
use proptest::prelude::*;

#[allow(clippy::wildcard_imports)]
mod build;
use build::*;

// --- Lecture dans les deux modes ---------------------------------------------------------

/// Lit `unit` en `Fast` et en `TreeRecorder` depuis le même contexte ; vérifie que résultats et
/// contextes sont identiques (F14), et que les feuilles couvrent l'unité entière.
fn both(ctx: &Context, unit: &[u8], whole: bool) -> (Parsed, Vec<SyntaxNode>, Context) {
    let mut cf = ctx.clone();
    let pf = cf.parse(unit, whole, &mut Fast);
    let mut ct = ctx.clone();
    let mut t = TreeRecorder::default();
    let pt = ct.parse(unit, whole, &mut t);
    assert_eq!(pf, pt, "Fast et TreeRecorder diffèrent");
    assert_eq!(cf, ct, "contextes différents");
    (pt, t.nodes, ct)
}

fn with(units: &[Vec<u8>]) -> Context {
    let mut c = Context::new();
    for u in units {
        c.parse(u, true, &mut Fast);
    }
    c
}

/// Séquence 720×576 MP@ML entrelacée.
fn sd_ctx() -> Context {
    with(&[seq_bytes(&SeqB::sd()), seq_ext_bytes(&SeqExtB::mp_ml())])
}

/// Séquence SD, GOP, image I et son extension de codage : prêt pour les tranches.
fn pic_ctx() -> Context {
    with(&[
        seq_bytes(&SeqB::sd()),
        seq_ext_bytes(&SeqExtB::mp_ml()),
        gop_bytes(&GopB::ten()),
        pic_bytes(&PicB::of(0, 1)),
        pce_bytes(&PceB::frame()),
    ])
}

fn leaf<'a>(nodes: &'a [SyntaxNode], name: &str) -> &'a SyntaxNode {
    nodes
        .iter()
        .find(|n| n.name == name && n.value.is_some())
        .unwrap_or_else(|| panic!("{name} absent"))
}

fn has(nodes: &[SyntaxNode], name: &str) -> bool {
    nodes.iter().any(|n| n.name == name)
}

fn leaf_bits(nodes: &[SyntaxNode]) -> u64 {
    nodes
        .iter()
        .filter(|n| n.value.is_some())
        .map(|n| n.bit_len)
        .sum()
}

#[allow(clippy::unnecessary_wraps)] // comparé à `SyntaxNode::interp`
fn ratio(id: &'static str, n: i64, d: i64) -> Option<Interp> {
    Some(Interp::Msg(Label {
        id,
        args: [n, d, 0, 0],
    }))
}

/// Unité propre : lue en entier, sans faute, feuilles couvrant l'unité.
fn clean(ctx: &Context, unit: &[u8]) -> (Parsed, Vec<SyntaxNode>, Context) {
    let (p, nodes, c) = both(ctx, unit, true);
    assert_eq!(p.end, End::Complete, "{unit:x?}");
    assert!(p.faults.is_empty(), "{unit:x?} : {:?}", p.faults);
    assert_eq!(leaf_bits(&nodes), 8 * unit.len() as u64, "{unit:x?}");
    assert_eq!(nodes[0].bit_len, 8 * unit.len() as u64);
    (p, nodes, c)
}

/// Vérifie qu'une règle est relevée une fois, avec sa valeur, sur la dernière feuille `at`, et
/// que la lecture continue jusqu'au bout. Lecture dans les deux modes, comparés (F14).
fn check_rule(
    ctx: &Context,
    unit: &[u8],
    rule: &'static Rule,
    value: i64,
    at: &str,
) -> (Parsed, Vec<SyntaxNode>, Context) {
    let (p, nodes, c) = both(ctx, unit, true);
    let hits: Vec<_> = p
        .faults
        .as_slice()
        .iter()
        .filter(|f| f.rule == rule)
        .collect();
    assert_eq!(hits.len(), 1, "{}: {:?}", rule.def.id, p.faults);
    assert_eq!(hits[0].value, value, "{}", rule.def.id);
    let node = nodes
        .iter()
        .rev()
        .find(|n| n.name == at && n.value.is_some())
        .unwrap();
    assert_eq!(node.error, Some(rule), "{}", rule.def.id);
    assert_eq!(hits[0].bit, node.bit_offset, "{}", rule.def.id);
    assert_eq!(p.end, End::Complete, "{}: {:?}", rule.def.id, p.faults);
    assert_eq!(leaf_bits(&nodes), 8 * unit.len() as u64, "{}", rule.def.id);
    (p, nodes, c)
}

/// Aucune faute de `rule`.
fn no_rule(ctx: &Context, unit: &[u8], rule: &'static Rule) {
    let (p, ..) = both(ctx, unit, true);
    assert!(
        p.faults.as_slice().iter().all(|f| f.rule != rule),
        "{}: {:?}",
        rule.def.id,
        p.faults
    );
}

// --- Champs, arbre et lecture complète --------------------------------------------------

#[test]
fn sequence_header_and_extensions() {
    let seq = seq_bytes(&SeqB::sd());
    let (p, nodes, ctx) = clean(&Context::new(), &seq);
    assert_eq!((p.code, p.unit), (0xB3, Unit::SequenceHeader));
    assert_eq!(nodes[0].name, "sequence_header");
    let code = leaf(&nodes, "sequence_header_code");
    assert_eq!(
        (code.bit_offset, code.bit_len, code.value),
        (0, 8, Some(Value::U(0xB3)))
    );
    let v = leaf(&nodes, "vertical_size_value");
    assert_eq!((v.bit_offset, v.value), (20, Some(Value::U(576))));
    assert_eq!(
        leaf(&nodes, "aspect_ratio_information").interp,
        ratio("syn-ratio", 4, 3)
    );
    assert_eq!(
        leaf(&nodes, "frame_rate_code").interp,
        ratio("syn-rate", 25, 1)
    );
    assert!(
        ctx.sequence().unwrap().mpeg1,
        "MPEG-1 tant que l'extension manque"
    );

    let ext = seq_ext_bytes(&SeqExtB::mp_ml());
    // F1 : l'extension finit par des octets nuls significatifs.
    assert_eq!(ext, [0xB5, 0x14, 0x82, 0x00, 0x01, 0x00, 0x00]);
    let (p, nodes, ctx) = clean(&ctx, &ext);
    assert_eq!((p.code, p.unit), (0xB5, Unit::SequenceExtension));
    assert_eq!(nodes[0].name, "sequence_extension");
    let id = leaf(&nodes, "extension_start_code_identifier");
    assert_eq!(
        (id.bit_offset, id.bit_len, id.value),
        (8, 4, Some(Value::U(1)))
    );
    let pl = leaf(&nodes, "profile_and_level_indication");
    assert_eq!((pl.bit_offset, pl.value), (12, Some(Value::U(0x48))));
    assert_eq!(pl.interp, Some(Interp::Name("Main@Main")));
    assert_eq!(
        leaf(&nodes, "chroma_format").interp,
        Some(Interp::Name("4:2:0"))
    );
    let d = leaf(&nodes, "frame_rate_extension_d");
    assert_eq!((d.bit_offset, d.bit_len), (51, 5));
    assert_eq!(
        *ctx.sequence().unwrap(),
        Sequence {
            horizontal_size: 720,
            vertical_size: 576,
            aspect_ratio_information: 2,
            frame_rate_code: 3,
            frame_rate_ext: (0, 0),
            bit_rate: 22500,
            profile_and_level: Some(0x48),
            progressive_sequence: Some(false),
            chroma_format: Some(1),
            display_size: None,
            matrix_coefficients: None,
            vbv_buffer_size: 1_835_008,
            colour_primaries: None,
            transfer_characteristics: None,
            video_format: None,
            low_delay: Some(false),
            mpeg1: false,
        }
    );
    let q = ctx.sequence().unwrap();
    assert_eq!(q.frame_rate(), Some((25, 1)));
    assert_eq!(q.dar(), Some((4, 3)));
    // SAR = 4/3 × 576/720 = 16:15.
    assert_eq!(q.sar(), Some((16, 15)));

    // Affichage : 704×576, couleurs ; le SAR suit le rectangle d'affichage.
    let disp = display_bytes(&DisplayB {
        format: 1,
        colour: Some([5, 6, 7]),
        w: 704,
        h: 576,
        marker: true,
    });
    let (p, nodes, ctx) = clean(&ctx, &disp);
    assert_eq!(p.unit, Unit::SequenceDisplayExtension);
    assert_eq!(nodes[0].name, "sequence_display_extension");
    assert_eq!(
        leaf(&nodes, "video_format").interp,
        Some(Interp::Name("PAL"))
    );
    assert_eq!(leaf(&nodes, "matrix_coefficients").value, Some(Value::U(7)));
    // Rectangle d'affichage : ce n'est pas un recadrage.
    assert_eq!(leaf(&nodes, "display_vertical_size").interp, None);
    let q = ctx.sequence().unwrap();
    assert_eq!(q.display_size, Some((704, 576)));
    assert_eq!(q.sar(), Some((12, 11)));
    // Couleurs (M7, Tâche 8) déclarées par l'extension d'affichage.
    assert_eq!(
        (
            q.colour_primaries,
            q.transfer_characteristics,
            q.matrix_coefficients
        ),
        (Some(5), Some(6), Some(7))
    );
    assert_eq!(q.video_format, Some(1));
}

#[test]
fn vbv_112_is_1835008() {
    // MPEG-1 : sans extension, la valeur de l'en-tête seule ; `low_delay` non déclaré.
    let ctx = with(&[seq_bytes(&SeqB::sd())]);
    let q = ctx.sequence().unwrap();
    assert_eq!((q.vbv_buffer_size, q.low_delay), (1_835_008, None));
    assert_eq!(sd_ctx().sequence().unwrap().vbv_buffer_size, 1_835_008);
    // Extension : 8 bits de poids fort ; valeur maximale (2^18 − 1) sans débordement.
    for (vbv, vbv_ext, want) in [
        (112, 1, (1024 + 112) * 16_384),
        (1023, 255, 262_143 * 16_384),
    ] {
        let ctx = with(&[
            seq_bytes(&SeqB { vbv, ..SeqB::sd() }),
            seq_ext_bytes(&SeqExtB {
                vbv_ext,
                low_delay: true,
                ..SeqExtB::mp_ml()
            }),
        ]);
        let q = ctx.sequence().unwrap();
        assert_eq!((q.vbv_buffer_size, q.low_delay), (want, Some(true)));
    }
}

#[test]
fn quant_matrices_and_aspect_ratios() {
    let seq = seq_bytes(&SeqB {
        intra: Some(matrix(8)),
        non_intra: Some(matrix(16)),
        aspect: 1,
        rate: 4,
        ..SeqB::sd()
    });
    let (_, nodes, ctx) = clean(&Context::new(), &seq);
    let m: Vec<_> = nodes
        .iter()
        .filter(|n| n.name == "intra_quantiser_matrix")
        .collect();
    assert_eq!(m.len(), 64);
    assert_eq!(
        (m[3].idx.as_slice(), m[3].value),
        (&[3][..], Some(Value::U(11)))
    );
    assert_eq!(
        nodes
            .iter()
            .filter(|n| n.name == "non_intra_quantiser_matrix")
            .count(),
        64
    );
    // Code 1 : échantillons carrés, DAR de la taille (F18 : 5:4 en 720×576).
    let q = ctx.sequence().unwrap();
    assert_eq!((q.sar(), q.dar()), (Some((1, 1)), Some((5, 4))));
    assert_eq!(q.frame_rate(), Some((30000, 1001)));

    let ctx = with(&[
        seq,
        seq_ext_bytes(&SeqExtB {
            n: 1,
            d: 0,
            ..SeqExtB::mp_ml()
        }),
    ]);
    assert_eq!(ctx.sequence().unwrap().frame_rate(), Some((60000, 1001)));

    // Extension de matrices après l'extension de codage d'image.
    let quant = quant_bytes(&[None, Some(matrix(20)), None, Some(matrix(30))]);
    let (p, nodes, _) = clean(&pic_ctx(), &quant);
    assert_eq!(p.unit, Unit::QuantMatrixExtension);
    assert_eq!(nodes[0].name, "quant_matrix_extension");
    assert_eq!(
        nodes
            .iter()
            .filter(|n| n.name == "chroma_non_intra_quantiser_matrix")
            .count(),
        64
    );
    assert!(!has(&nodes, "intra_quantiser_matrix"));

    for (code, sar, dar) in [
        (3, Some((64, 45)), Some((16, 9))),
        (4, Some((221, 125)), Some((221, 100))),
        (0, None, None),
    ] {
        let q = Sequence {
            aspect_ratio_information: code,
            ..*sd_ctx().sequence().unwrap()
        };
        assert_eq!((q.sar(), q.dar()), (sar, dar), "{code}");
    }
    // MPEG-1 : seul le code 1 se traduit ; tailles nulles : aucun rapport.
    let m1 = Sequence {
        mpeg1: true,
        ..*sd_ctx().sequence().unwrap()
    };
    assert_eq!((m1.sar(), m1.dar()), (None, None));
    let zero = Sequence {
        aspect_ratio_information: 1,
        horizontal_size: 0,
        ..m1
    };
    assert_eq!((zero.sar(), zero.dar()), (Some((1, 1)), None));
    assert_eq!(
        Sequence {
            frame_rate_code: 9,
            ..m1
        }
        .frame_rate(),
        None
    );
}

#[test]
fn gop_time_code() {
    let gop = gop_bytes(&GopB {
        broken: true,
        ..GopB::ten()
    });
    let (p, nodes, _) = clean(&sd_ctx(), &gop);
    assert_eq!(p.code, 0xB8);
    assert_eq!(
        p.unit,
        Unit::Gop {
            timecode: Timecode {
                hours: 10,
                minutes: 0,
                seconds: 0,
                frames: 12,
                drop_frame: false
            },
            closed_gop: true,
            broken_link: true,
        }
    );
    assert_eq!(nodes[0].name, "group_of_pictures_header");
    assert!(
        nodes
            .iter()
            .any(|n| n.name == "time_code" && n.value.is_none())
    );
    let h = leaf(&nodes, "time_code_hours");
    assert_eq!(
        (h.bit_offset, h.bit_len, h.value),
        (9, 5, Some(Value::U(10)))
    );
    let c = leaf(&nodes, "closed_gop");
    assert_eq!((c.bit_offset, c.value), (33, Some(Value::Flag(true))));
}

#[test]
fn picture_header_and_coding_extension() {
    let pic = pic_bytes(&PicB {
        fwd: (false, 7),
        bwd: (true, 7),
        extra: vec![0x5A],
        ..PicB::of(5, 3)
    });
    let (p, nodes, ctx) = clean(&sd_ctx(), &pic);
    assert_eq!(p.code, 0);
    assert_eq!(
        p.unit,
        Unit::Picture {
            temporal_reference: 5,
            picture_coding_type: 3,
            vbv_delay: Some(0xFFFF),
        }
    );
    assert_eq!(nodes[0].name, "picture_header");
    let code = leaf(&nodes, "picture_start_code");
    assert_eq!((code.bit_offset, code.value), (0, Some(Value::U(0))));
    assert_eq!(
        leaf(&nodes, "picture_coding_type").interp,
        Some(Interp::Name("B"))
    );
    assert_eq!(
        leaf(&nodes, "full_pel_backward_vector").value,
        Some(Value::Flag(true))
    );
    let extra = leaf(&nodes, "extra_information_picture");
    assert_eq!(
        (extra.idx.as_slice(), extra.value),
        (&[0][..], Some(Value::U(0x5A)))
    );
    assert_eq!(
        nodes
            .iter()
            .filter(|n| n.name == "extra_bit_picture")
            .count(),
        2
    );

    let pce = pce_bytes(&PceB {
        f: [[1, 2], [3, 15]],
        flags: [true, true, false, true, false, true, true, false, true],
        composite: Some((true, 5, false, 100, 200)),
        ..PceB::frame()
    });
    let (p, nodes, _) = clean(&ctx, &pce);
    assert_eq!(
        p.unit,
        Unit::PictureCodingExtension {
            picture_structure: 3,
            top_field_first: true,
            repeat_first_field: true,
            progressive_frame: true,
        }
    );
    assert_eq!(nodes[0].name, "picture_coding_extension");
    let f = nodes.iter().filter(|n| n.name == "f_code").nth(2).unwrap();
    assert_eq!(
        (f.idx.as_slice(), f.value),
        (&[1, 0][..], Some(Value::U(3)))
    );
    assert_eq!(
        leaf(&nodes, "picture_structure").interp,
        ratio("syn-mpeg2-frame-picture", 0, 0)
    );
    assert_eq!(leaf(&nodes, "sub_carrier_phase").value, Some(Value::U(200)));

    // F1 : extension de codage d'image entrelacée, finie par un octet nul.
    let interlaced = [0xB5, 0x8F, 0xFF, 0xF3, 0x80, 0x00];
    let (p, nodes, _) = clean(&ctx, &interlaced);
    assert!(matches!(
        p.unit,
        Unit::PictureCodingExtension {
            picture_structure: 3,
            progressive_frame: false,
            ..
        }
    ));
    let pad = nodes.last().unwrap();
    assert_eq!(
        (pad.name, pad.bit_offset, pad.bit_len, pad.value),
        ("next_start_code", 42, 6, Some(Value::Opaque))
    );
}

#[test]
fn user_data_afd_and_captions() {
    let (p, nodes, _) = clean(&pic_ctx(), &user_data_bytes(b"DTG1\x41\xFA"));
    assert_eq!(p.code, 0xB2);
    assert_eq!(
        p.unit,
        Unit::UserData {
            afd: Some(10),
            captions: false
        }
    );
    assert_eq!(nodes[0].name, "user_data");
    let code = leaf(&nodes, "user_data_start_code");
    assert_eq!((code.bit_offset, code.value), (0, Some(Value::U(0xB2))));
    let (p, ..) = clean(
        &pic_ctx(),
        &user_data_bytes(b"GA94\x03\x42\xFF\xFC\x80\x80"),
    );
    assert_eq!(
        p.unit,
        Unit::UserData {
            afd: None,
            captions: true
        }
    );
    // Zéros de fin d'un flux : charge de user_data (comme trace_headers).
    let (p, nodes, _) = clean(&pic_ctx(), &user_data_bytes(b"ABCD\0\0\0"));
    assert_eq!(
        p.unit,
        Unit::UserData {
            afd: None,
            captions: false
        }
    );
    assert_eq!(nodes.last().unwrap().name, "user_data");
}

#[test]
fn slice_header_reads_flags_and_extra_information() {
    let s = slice_bytes(&SliceB {
        slice_ext: Some((true, true, 33)),
        extra: vec![0xAB, 0xCD],
        ..SliceB::row(3)
    });
    let (p, nodes, _) = clean(&pic_ctx(), &s);
    assert_eq!(p.code, 3);
    assert_eq!(
        p.unit,
        Unit::Slice {
            vertical_position: 3,
            quantiser_scale_code: 5
        }
    );
    assert_eq!(nodes[0].name, "slice");
    let svp = &nodes[1];
    assert_eq!(
        (svp.name, svp.bit_offset, svp.bit_len, svp.value),
        ("slice_vertical_position", 0, 8, Some(Value::U(3)))
    );
    assert_eq!(leaf(&nodes, "slice_picture_id").value, Some(Value::U(33)));
    assert_eq!(leaf(&nodes, "intra_slice").value, Some(Value::Flag(true)));
    let e: Vec<_> = nodes
        .iter()
        .filter(|n| n.name == "extra_information_slice")
        .map(|n| (n.idx.as_slice().to_vec(), n.value))
        .collect();
    assert_eq!(
        e,
        [
            (vec![0], Some(Value::U(0xAB))),
            (vec![1], Some(Value::U(0xCD)))
        ]
    );
    assert_eq!(nodes.last().unwrap().name, "macroblock_data");
    assert_eq!(
        nodes.iter().filter(|n| n.name == "extra_bit_slice").count(),
        3
    );
}

#[test]
fn slice_header_tall_picture_has_position_extension() {
    let ctx = with(&[
        seq_bytes(&SeqB {
            h: 1920,
            // 4 280 lignes = (1 << 12) | 184 : 4 096 ne serait pas admis (§6.3.3).
            v: 184,
            ..SeqB::sd()
        }),
        seq_ext_bytes(&SeqExtB {
            v_ext: 1,
            progressive: true,
            pl: 0x14,
            ..SeqExtB::mp_ml()
        }),
        pic_bytes(&PicB::of(0, 1)),
        pce_bytes(&PceB::frame()),
    ]);
    assert_eq!(ctx.sequence().unwrap().vertical_size, 4280);
    // Ligne 200 = (1 << 7) + 72.
    let s = slice_bytes(&SliceB {
        ext: Some(1),
        ..SliceB::row(72)
    });
    let (p, nodes, _) = clean(&ctx, &s);
    assert_eq!(
        p.unit,
        Unit::Slice {
            vertical_position: 200,
            quantiser_scale_code: 5
        }
    );
    let e = leaf(&nodes, "slice_vertical_position_extension");
    assert_eq!(
        (e.bit_offset, e.bit_len, e.value),
        (8, 3, Some(Value::U(1)))
    );
    assert_eq!(leaf(&nodes, "quantiser_scale_code").bit_offset, 11);
    // Sans extension de position sous 2 800 lignes.
    let (_, nodes, _) = clean(&pic_ctx(), &slice_bytes(&SliceB::row(1)));
    assert!(!has(&nodes, "slice_vertical_position_extension"));
}

#[test]
fn data_partitioning_slice_has_priority_breakpoint() {
    // sequence_scalable_extension, scalable_mode = 0 (partition des données), layer_id 1.
    let scal = ext_bytes(5, &[(2, 0), (4, 1)]);
    let mut ctx = sd_ctx();
    let (p, nodes, c) = clean(&ctx, &scal);
    assert_eq!(p.unit, Unit::OtherExtension { id: 5 });
    assert_eq!(nodes[0].name, "sequence_scalable_extension");
    assert_eq!(leaf(&nodes, "scalable_mode").value, Some(Value::U(0)));
    ctx = c;
    for u in [pic_bytes(&PicB::of(0, 1)), pce_bytes(&PceB::frame())] {
        ctx.parse(&u, true, &mut Fast);
    }
    let s = slice_bytes(&SliceB {
        priority_breakpoint: Some(9),
        ..SliceB::row(2)
    });
    let (_, nodes, _) = clean(&ctx, &s);
    let pb = leaf(&nodes, "priority_breakpoint");
    assert_eq!((pb.bit_offset, pb.value), (8, Some(Value::U(9))));
    // Un nouvel en-tête de séquence efface le mode.
    let ctx = with(&[seq_bytes(&SeqB::sd()), scal, seq_bytes(&SeqB::sd())]);
    let (_, nodes, _) = clean(&ctx, &slice_bytes(&SliceB::row(2)));
    assert!(!has(&nodes, "priority_breakpoint"));
}

#[test]
fn other_extensions_are_listed() {
    let pc = pic_ctx();
    // Droits d'auteur (4), affichage d'image (7) : charge opaque.
    for (id, name) in [(4, "copyright_extension"), (7, "picture_display_extension")] {
        let e = ext_bytes(id, &[(32, 0x1234_5678)]);
        let (p, nodes, _) = clean(&pc, &e);
        assert_eq!(p.unit, Unit::OtherExtension { id }, "{id}");
        assert_eq!(nodes[0].name, name);
        assert_eq!(nodes.last().unwrap().name, "extension_data");
    }
    for (id, name) in [
        (9, "picture_spatial_scalable_extension"),
        (10, "picture_temporal_scalable_extension"),
        (11, "camera_parameters_extension"),
        (12, "itu_t_extension"),
    ] {
        let (p, nodes, _) = clean(&pc, &ext_bytes(id, &[(4, 0)]));
        assert_eq!(p.unit, Unit::OtherExtension { id });
        assert_eq!(nodes[0].name, name);
    }
    // Extension sans identifiant lisible.
    let (p, nodes, _) = both(&pc, &[0xB5], true);
    assert_eq!(p.unit, Unit::OtherExtension { id: 0 });
    assert_eq!(p.end, End::Truncated);
    assert_eq!(nodes[0].name, "extension_data");
}

#[test]
fn sequence_end_and_other_units() {
    let (p, nodes, ctx) = clean(&pic_ctx(), &[0xB7, 0, 0]);
    assert_eq!((p.code, p.unit), (0xB7, Unit::SequenceEnd));
    assert_eq!(nodes[0].name, "sequence_end");
    assert_eq!(nodes[1].name, "sequence_end_code");
    assert_eq!(nodes[2].name, "next_start_code");
    assert!(ctx.sequence().is_some(), "la séquence reste connue");
    for (code, group) in [
        (0xB4, "sequence_error"),
        (0xB0, "reserved_unit"),
        (0xB6, "reserved_unit"),
        (0xBA, "system_unit"),
    ] {
        let (p, nodes, _) = clean(&ctx, &[code, 1, 2]);
        assert_eq!((p.code, p.unit), (code, Unit::Other));
        assert_eq!(nodes[0].name, group);
        assert_eq!(nodes.last().unwrap().name, "unit_data");
    }
    let (p, ..) = clean(&ctx, &[0xB4]);
    assert_eq!(p.unit, Unit::Other);
    // Unité vide.
    let (p, _, _) = both(&ctx, &[], true);
    assert_eq!((p.code, p.unit, p.end), (0, Unit::Other, End::Truncated));
    let (p, _, _) = both(&ctx, &[], false);
    assert_eq!(p.end, End::Cut);
    assert!(p.faults.is_empty());
}

#[test]
fn mpeg1_stream_has_no_extension() {
    let ctx = with(&[seq_bytes(&SeqB {
        aspect: 12,
        constrained: true,
        ..SeqB::sd()
    })]);
    let (p, _, ctx) = clean(&ctx, &gop_bytes(&GopB::ten()));
    assert!(matches!(p.unit, Unit::Gop { .. }));
    let q = ctx.sequence().unwrap();
    assert!(q.mpeg1);
    assert_eq!(
        (q.profile_and_level, q.progressive_sequence, q.chroma_format),
        (None, None, None)
    );
    // Image P de MPEG-1 (`forward_f_code` lu), puis tranche sans extension : un bit à 1 après
    // quantiser_scale_code ouvre extra_information_slice.
    let (p, _, ctx) = clean(&ctx, &pic_bytes(&PicB::of(1, 2)));
    assert_eq!(
        p.unit,
        Unit::Picture {
            temporal_reference: 1,
            picture_coding_type: 2,
            vbv_delay: Some(0xFFFF),
        }
    );
    let s = slice_bytes(&SliceB {
        extra: vec![0x77],
        ..SliceB::row(36)
    });
    let (p, nodes, _) = clean(&ctx, &s);
    assert!(matches!(
        p.unit,
        Unit::Slice {
            vertical_position: 36,
            ..
        }
    ));
    assert!(!has(&nodes, "slice_extension_flag"));
    assert_eq!(
        leaf(&nodes, "extra_information_slice").value,
        Some(Value::U(0x77))
    );
    // Image D admise en MPEG-1.
    no_rule(&ctx, &pic_bytes(&PicB::of(2, 4)), &rules::PICTURE_TYPE);
    // Le pel_aspect_ratio 12 de MPEG-1 n'est pas réservé quand la séquence en vigueur est
    // MPEG-1.
    no_rule(
        &ctx,
        &seq_bytes(&SeqB {
            aspect: 12,
            ..SeqB::sd()
        }),
        &rules::ASPECT_RATIO,
    );
}

#[test]
fn trailing_zeros_are_stuffing_not_faults() {
    let mut gop = gop_bytes(&GopB::ten());
    gop.extend([0, 0, 0]);
    let (_, nodes, _) = clean(&sd_ctx(), &gop);
    let pad = nodes.last().unwrap();
    assert_eq!(
        (pad.name, pad.bit_offset, pad.bit_len),
        ("next_start_code", 35, 29)
    );
    let mut seq = seq_bytes(&SeqB::sd());
    seq.extend([0; 5]);
    clean(&Context::new(), &seq);
}

#[test]
fn truncated_unit_gives_partial_tree() {
    let seq = seq_bytes(&SeqB::sd());
    let (p, nodes, ctx) = both(&Context::new(), &seq[..5], true);
    assert_eq!(p.end, End::Truncated);
    assert_eq!(p.unit, Unit::SequenceHeader);
    let f = p.faults.as_slice();
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].rule, &ma_bits::rules::TRUNCATED);
    assert_eq!(f[0].bit, 40);
    assert_eq!(nodes[0].error, Some(&ma_bits::rules::TRUNCATED));
    assert_eq!(nodes.last().unwrap().name, "frame_rate_code");
    // Le jeu en erreur remplace le précédent, pour ce qui a été lu.
    let q = ctx.sequence().unwrap();
    assert_eq!(
        (q.horizontal_size, q.vertical_size, q.bit_rate),
        (720, 576, 0)
    );

    // Lecture partielle (borne de l'indexeur) : coupée, sans faute.
    let (p, _, _) = both(&Context::new(), &seq[..5], false);
    assert_eq!(p.end, End::Cut);
    assert!(p.faults.is_empty());
    let (p, _, _) = both(&pic_ctx(), &[0x01], false);
    assert_eq!(p.end, End::Cut);
    assert_eq!(
        p.unit,
        Unit::Slice {
            vertical_position: 1,
            quantiser_scale_code: 0
        }
    );
    // Une tranche bornée à 16 octets lit son en-tête et rend le reste opaque.
    let mut long = slice_bytes(&SliceB::row(4));
    long.extend([0x55; 40]);
    let (p, nodes, _) = both(&pic_ctx(), &long[..16], false);
    assert_eq!(p.end, End::Complete);
    assert!(p.faults.is_empty());
    assert_eq!(leaf_bits(&nodes), 128);
    // Extensions tronquées : leur contenu lu est gardé.
    for unit in [
        seq_ext_bytes(&SeqExtB::mp_ml()),
        display_bytes(&DisplayB {
            format: 2,
            colour: None,
            w: 720,
            h: 576,
            marker: true,
        }),
        pce_bytes(&PceB::frame()),
        gop_bytes(&GopB::ten()),
        pic_bytes(&PicB::of(3, 3)),
    ] {
        let (p, _, _) = both(&pic_ctx(), &unit[..3], true);
        assert_eq!(p.end, End::Truncated, "{unit:x?}");
    }
}

#[test]
fn slice_without_sequence_is_not_interpretable() {
    let s = slice_bytes(&SliceB::row(7));
    let (p, nodes, _) = both(&Context::new(), &s, true);
    assert_eq!(p.end, End::Complete);
    assert_eq!(
        p.unit,
        Unit::Slice {
            vertical_position: 7,
            quantiser_scale_code: 0
        }
    );
    let f = p.faults.as_slice();
    assert_eq!(f.len(), 1);
    assert_eq!(
        (f[0].rule, f[0].bit, f[0].value),
        (&ma_bits::rules::NOT_INTERPRETABLE, 8, 0)
    );
    let last = nodes.last().unwrap();
    assert_eq!(
        (last.name, last.error),
        ("macroblock_data", Some(&ma_bits::rules::NOT_INTERPRETABLE))
    );
    assert_eq!(leaf_bits(&nodes), 8 * s.len() as u64);
}

// --- Une fonction par règle ----------------------------------------------------------------

#[test]
fn rule_marker_bit() {
    let seq = seq_bytes(&SeqB {
        marker: false,
        ..SeqB::sd()
    });
    let (p, ..) = check_rule(&Context::new(), &seq, &rules::MARKER_BIT, 0, "marker_bit");
    assert_eq!(
        p.faults.as_slice()[0].rule.clause,
        "ISO/IEC 13818-2 §6.2.2.1"
    );
    let ext = seq_ext_bytes(&SeqExtB {
        marker: false,
        ..SeqExtB::mp_ml()
    });
    check_rule(
        &with(&[seq_bytes(&SeqB::sd())]),
        &ext,
        &rules::MARKER_BIT_SEQ_EXT,
        0,
        "marker_bit",
    );
    let disp = display_bytes(&DisplayB {
        format: 5,
        colour: None,
        w: 720,
        h: 576,
        marker: false,
    });
    check_rule(
        &sd_ctx(),
        &disp,
        &rules::MARKER_BIT_DISPLAY,
        0,
        "marker_bit",
    );
    let gop = gop_bytes(&GopB {
        marker: false,
        ..GopB::ten()
    });
    check_rule(
        &sd_ctx(),
        &gop,
        &rules::MARKER_BIT_TIME_CODE,
        0,
        "marker_bit",
    );
    // Un seul identifiant Fluent, une clause par emplacement de la syntaxe.
    let sites = [
        (&rules::MARKER_BIT, "§6.2.2.1"),
        (&rules::MARKER_BIT_SEQ_EXT, "§6.2.2.3"),
        (&rules::MARKER_BIT_DISPLAY, "§6.2.2.4"),
        (&rules::MARKER_BIT_TIME_CODE, "§6.2.2.6"),
    ];
    for (r, clause) in sites {
        assert_eq!(r.def, rules::MARKER_BIT.def);
        assert_eq!(r.severity, rules::MARKER_BIT.severity);
        assert_eq!(r.clause, format!("ISO/IEC 13818-2 {clause}"));
    }
}

#[test]
fn mpeg1_tall_picture_has_no_position_extension() {
    // 11172-2 n'a pas slice_vertical_position_extension, même au-delà de 2 800 lignes.
    let ctx = with(&[
        seq_bytes(&SeqB {
            v: 3000,
            ..SeqB::sd()
        }),
        gop_bytes(&GopB::ten()),
        pic_bytes(&PicB::of(0, 1)),
    ]);
    assert!(ctx.sequence().unwrap().mpeg1);
    let (p, nodes, _) = clean(&ctx, &slice_bytes(&SliceB::row(72)));
    assert!(!has(&nodes, "slice_vertical_position_extension"));
    assert_eq!(
        p.unit,
        Unit::Slice {
            vertical_position: 72,
            quantiser_scale_code: 5
        }
    );
    assert_eq!(leaf(&nodes, "quantiser_scale_code").bit_offset, 8);
}

#[test]
fn rule_seq_size() {
    let seq = seq_bytes(&SeqB { h: 0, ..SeqB::sd() });
    check_rule(
        &Context::new(),
        &seq,
        &rules::SEQ_SIZE,
        0,
        "horizontal_size_value",
    );
    let seq = seq_bytes(&SeqB { v: 0, ..SeqB::sd() });
    check_rule(
        &Context::new(),
        &seq,
        &rules::SEQ_SIZE,
        0,
        "vertical_size_value",
    );
}

#[test]
fn rule_aspect_ratio() {
    // Séquence MPEG-2 en vigueur (fin de séquence lue : pas de comparaison avec l'en-tête
    // précédent) : 0 interdit, 5 à 15 réservés.
    let mut ended = sd_ctx();
    ended.parse(&[0xB7], true, &mut Fast);
    for code in [0, 5, 8, 14, 15] {
        let seq = seq_bytes(&SeqB {
            aspect: code,
            ..SeqB::sd()
        });
        let (_, nodes, _) = check_rule(
            &ended,
            &seq,
            &rules::ASPECT_RATIO,
            i64::from(code),
            "aspect_ratio_information",
        );
        assert_eq!(
            leaf(&nodes, "aspect_ratio_information").interp,
            ratio("syn-reserved", 0, 0)
        );
    }
    // Aucune séquence en vigueur (MPEG-1 ou MPEG-2 encore inconnu) et MPEG-1 en vigueur : seuls
    // 0 et 15 sont jugés ; 5 à 14 sont des pel_aspect_ratio de MPEG-1 (VCD : 8, 12).
    let m1 = with(&[seq_bytes(&SeqB::sd()), vec![0xB7]]);
    assert!(m1.sequence().unwrap().mpeg1);
    for ctx in [Context::new(), m1] {
        for code in [0, 15] {
            let seq = seq_bytes(&SeqB {
                aspect: code,
                ..SeqB::sd()
            });
            check_rule(
                &ctx,
                &seq,
                &rules::ASPECT_RATIO,
                i64::from(code),
                "aspect_ratio_information",
            );
        }
        for code in 5..=14 {
            let seq = seq_bytes(&SeqB {
                aspect: code,
                ..SeqB::sd()
            });
            no_rule(&ctx, &seq, &rules::ASPECT_RATIO);
        }
    }
}

#[test]
fn rule_frame_rate() {
    for code in [0, 9, 15] {
        let seq = seq_bytes(&SeqB {
            rate: code,
            ..SeqB::sd()
        });
        let (_, nodes, _) = check_rule(
            &Context::new(),
            &seq,
            &rules::FRAME_RATE,
            i64::from(code),
            "frame_rate_code",
        );
        assert_eq!(
            leaf(&nodes, "frame_rate_code").interp,
            ratio("syn-reserved", 0, 0)
        );
    }
}

#[test]
fn rule_profile_level() {
    let base = with(&[seq_bytes(&SeqB::sd())]);
    for pl in [0x47, 0x08, 0x68, 0x80, 0x8F] {
        let ext = seq_ext_bytes(&SeqExtB {
            pl,
            ..SeqExtB::mp_ml()
        });
        let (_, nodes, _) = check_rule(
            &base,
            &ext,
            &rules::PROFILE_LEVEL,
            i64::from(pl),
            "profile_and_level_indication",
        );
        assert_eq!(
            leaf(&nodes, "profile_and_level_indication").interp,
            ratio("syn-reserved", 0, 0)
        );
    }
    for (pl, name) in [
        (0x14, "High@High"),
        (0x26, "Spatially Scalable@High 1440"),
        (0x3A, "SNR Scalable@Low"),
        (0x42, "Main@HighP"),
        (0x58, "Simple@Main"),
        (0x85, "4:2:2@Main"),
        (0x82, "4:2:2@High"),
        (0x8A, "Multi-view@High"),
        (0x8B, "Multi-view@High 1440"),
        (0x8D, "Multi-view@Main"),
        (0x8E, "Multi-view@Low"),
    ] {
        let ext = seq_ext_bytes(&SeqExtB {
            pl,
            ..SeqExtB::mp_ml()
        });
        let (_, nodes, _) = clean(&base, &ext);
        assert_eq!(
            leaf(&nodes, "profile_and_level_indication").interp,
            Some(Interp::Name(name))
        );
    }
}

#[test]
fn rule_chroma_format() {
    let base = with(&[seq_bytes(&SeqB::sd())]);
    let ext = seq_ext_bytes(&SeqExtB {
        chroma: 0,
        ..SeqExtB::mp_ml()
    });
    let (_, nodes, c) = check_rule(&base, &ext, &rules::CHROMA_FORMAT, 0, "chroma_format");
    assert_eq!(
        leaf(&nodes, "chroma_format").interp,
        ratio("syn-reserved", 0, 0)
    );
    assert_eq!(c.sequence().unwrap().chroma_format, Some(0));
    for (c, name) in [(2, "4:2:2"), (3, "4:4:4")] {
        let ext = seq_ext_bytes(&SeqExtB {
            chroma: c,
            pl: 0x85,
            ..SeqExtB::mp_ml()
        });
        let (_, nodes, _) = clean(&base, &ext);
        assert_eq!(
            leaf(&nodes, "chroma_format").interp,
            Some(Interp::Name(name))
        );
    }
}

#[test]
fn rule_extension_id() {
    for id in [0u8, 6, 13, 15] {
        let e = ext_bytes(id, &[(12, 0xABC)]);
        let (p, nodes, _) = check_rule(
            &pic_ctx(),
            &e,
            &rules::EXTENSION_ID,
            i64::from(id),
            "extension_start_code_identifier",
        );
        assert_eq!(p.unit, Unit::OtherExtension { id });
        assert_eq!(nodes[0].name, "extension_data");
        // Une extension réservée n'a pas de place à contrôler.
        assert!(
            p.faults
                .as_slice()
                .iter()
                .all(|f| f.rule != &rules::EXTENSION_PLACE)
        );
    }
}

#[test]
fn rule_extension_place() {
    let disp = display_bytes(&DisplayB {
        format: 2,
        colour: None,
        w: 720,
        h: 576,
        marker: true,
    });
    let id = "extension_start_code_identifier";
    // Extension de séquence après une image.
    check_rule(&pic_ctx(), &disp, &rules::EXTENSION_PLACE, 2, id);
    // Extension de codage d'image après l'extension de séquence.
    let pce = pce_bytes(&PceB::frame());
    let (p, ..) = check_rule(&sd_ctx(), &pce, &rules::EXTENSION_PLACE, 8, id);
    assert!(matches!(p.unit, Unit::PictureCodingExtension { .. }));
    // Extension de séquence après un GOP, extension d'image après une tranche.
    let mut gop = sd_ctx();
    gop.parse(&gop_bytes(&GopB::ten()), true, &mut Fast);
    check_rule(
        &gop,
        &seq_ext_bytes(&SeqExtB::mp_ml()),
        &rules::EXTENSION_PLACE,
        1,
        id,
    );
    let mut sl = pic_ctx();
    sl.parse(&slice_bytes(&SliceB::row(1)), true, &mut Fast);
    let quant = quant_bytes(&[Some(matrix(1)), None, None, None]);
    check_rule(&sl, &quant, &rules::EXTENSION_PLACE, 3, id);
    // Extension d'image juste après l'en-tête d'image (avant son extension de codage).
    let mut ph = sd_ctx();
    ph.parse(&pic_bytes(&PicB::of(0, 1)), true, &mut Fast);
    check_rule(&ph, &quant, &rules::EXTENSION_PLACE, 3, id);
    // Places admises : affichage après l'extension de séquence (même après une autre
    // extension de séquence), données utilisateur intercalées.
    let mut ok = sd_ctx();
    ok.parse(&user_data_bytes(b"xyz"), true, &mut Fast);
    let (_, _, ok) = clean(&ok, &disp);
    clean(&ok, &ext_bytes(5, &[(2, 1), (4, 0)]));
    clean(&pic_ctx(), &quant);
    // Début de flux ou après une fin de séquence : place inconnue, aucun contrôle.
    clean(&Context::new(), &pce);
    let mut end = pic_ctx();
    end.parse(&[0xB7], true, &mut Fast);
    clean(&end, &disp);
}

#[test]
fn rule_picture_type() {
    for ty in [0u8, 5, 7, 4] {
        let pic = pic_bytes(&PicB::of(1, ty));
        let (_, nodes, _) = check_rule(
            &sd_ctx(),
            &pic,
            &rules::PICTURE_TYPE,
            i64::from(ty),
            "picture_coding_type",
        );
        let want = if ty == 4 {
            Some(Interp::Name("D"))
        } else {
            ratio("syn-reserved", 0, 0)
        };
        assert_eq!(leaf(&nodes, "picture_coding_type").interp, want);
    }
    // Sans séquence connue, D n'est pas jugé.
    no_rule(
        &Context::new(),
        &pic_bytes(&PicB::of(1, 4)),
        &rules::PICTURE_TYPE,
    );
    let (_, nodes, _) = clean(&sd_ctx(), &pic_bytes(&PicB::of(1, 2)));
    assert_eq!(
        leaf(&nodes, "picture_coding_type").interp,
        Some(Interp::Name("P"))
    );
    assert!(has(&nodes, "forward_f_code") && !has(&nodes, "backward_f_code"));
}

#[test]
fn rule_f_code() {
    for f in [0u8, 10, 14] {
        let pce = pce_bytes(&PceB {
            f: [[1, 1], [15, f]],
            ..PceB::frame()
        });
        let mut ctx = sd_ctx();
        ctx.parse(&pic_bytes(&PicB::of(0, 3)), true, &mut Fast);
        check_rule(&ctx, &pce, &rules::F_CODE, i64::from(f), "f_code");
    }
}

#[test]
fn rule_picture_structure() {
    let mut ctx = sd_ctx();
    ctx.parse(&pic_bytes(&PicB::of(0, 1)), true, &mut Fast);
    let pce = pce_bytes(&PceB {
        structure: 0,
        ..PceB::frame()
    });
    let (_, nodes, _) = check_rule(
        &ctx,
        &pce,
        &rules::PICTURE_STRUCTURE,
        0,
        "picture_structure",
    );
    assert_eq!(
        leaf(&nodes, "picture_structure").interp,
        ratio("syn-reserved", 0, 0)
    );
    for (s, id) in [(1, "syn-mpeg2-top-field"), (2, "syn-mpeg2-bottom-field")] {
        let pce = pce_bytes(&PceB {
            structure: s,
            ..PceB::frame()
        });
        let (_, nodes, _) = clean(&ctx, &pce);
        assert_eq!(leaf(&nodes, "picture_structure").interp, ratio(id, 0, 0));
    }
}

#[test]
fn rule_quantiser_scale() {
    let s = slice_bytes(&SliceB {
        q: 0,
        ..SliceB::row(1)
    });
    let (p, ..) = check_rule(
        &pic_ctx(),
        &s,
        &rules::QUANTISER_SCALE,
        0,
        "quantiser_scale_code",
    );
    assert!(matches!(
        p.unit,
        Unit::Slice {
            quantiser_scale_code: 0,
            ..
        }
    ));
}

#[test]
fn rule_slice_position() {
    // 576 lignes entrelacées : 2 × ⌈576 / 32⌉ = 36 lignes de macroblocs.
    clean(&pic_ctx(), &slice_bytes(&SliceB::row(36)));
    let at = "slice_vertical_position";
    check_rule(
        &pic_ctx(),
        &slice_bytes(&SliceB::row(37)),
        &rules::SLICE_POSITION,
        37,
        at,
    );
    // Image de champ : 18 lignes.
    let mut field = sd_ctx();
    for u in [
        pic_bytes(&PicB::of(0, 1)),
        pce_bytes(&PceB {
            structure: 1,
            ..PceB::frame()
        }),
    ] {
        field.parse(&u, true, &mut Fast);
    }
    clean(&field, &slice_bytes(&SliceB::row(18)));
    check_rule(
        &field,
        &slice_bytes(&SliceB::row(19)),
        &rules::SLICE_POSITION,
        19,
        at,
    );
    // Séquence progressive de 1080 lignes : 68 lignes de macroblocs.
    let mut prog = with(&[
        seq_bytes(&SeqB {
            h: 1920,
            v: 1080,
            ..SeqB::sd()
        }),
        seq_ext_bytes(&SeqExtB {
            progressive: true,
            pl: 0x44,
            ..SeqExtB::mp_ml()
        }),
    ]);
    prog.parse(&pic_bytes(&PicB::of(0, 1)), true, &mut Fast);
    clean(&prog, &slice_bytes(&SliceB::row(68)));
    check_rule(
        &prog,
        &slice_bytes(&SliceB::row(69)),
        &rules::SLICE_POSITION,
        69,
        at,
    );
    // Image haute : la position compte l'extension.
    let mut tall = with(&[
        seq_bytes(&SeqB {
            v: 3000,
            ..SeqB::sd()
        }),
        seq_ext_bytes(&SeqExtB {
            progressive: true,
            ..SeqExtB::mp_ml()
        }),
    ]);
    tall.parse(&pic_bytes(&PicB::of(0, 1)), true, &mut Fast);
    // 3000 lignes : 188 lignes de macroblocs ; (1 << 7) + 61 = 189.
    let s = slice_bytes(&SliceB {
        ext: Some(1),
        ..SliceB::row(61)
    });
    check_rule(&tall, &s, &rules::SLICE_POSITION, 189, at);
    // Hauteur nulle : déjà signalée par l'en-tête, la position n'est pas jugée.
    let zero = with(&[seq_bytes(&SeqB { v: 0, ..SeqB::sd() })]);
    no_rule(
        &zero,
        &slice_bytes(&SliceB::row(40)),
        &rules::SLICE_POSITION,
    );
}

#[test]
fn rule_time_code() {
    for (g, value, at) in [
        (
            GopB {
                hours: 24,
                ..GopB::ten()
            },
            24,
            "time_code_hours",
        ),
        (
            GopB {
                minutes: 60,
                ..GopB::ten()
            },
            60,
            "time_code_minutes",
        ),
        (
            GopB {
                seconds: 63,
                ..GopB::ten()
            },
            63,
            "time_code_seconds",
        ),
    ] {
        check_rule(&sd_ctx(), &gop_bytes(&g), &rules::TIME_CODE, value, at);
    }
}

#[test]
fn rule_seq_changed() {
    let sd = seq_bytes(&SeqB::sd());
    let ctx = with(&[sd.clone(), seq_ext_bytes(&SeqExtB::mp_ml())]);
    // Même contenu, ou matrices seules différentes : rien.
    clean(&ctx, &sd);
    clean(
        &ctx,
        &seq_bytes(&SeqB {
            intra: Some(matrix(9)),
            ..SeqB::sd()
        }),
    );
    let (_, _, c) = check_rule(
        &ctx,
        &seq_bytes(&SeqB {
            h: 704,
            ..SeqB::sd()
        }),
        &rules::SEQ_CHANGED,
        704,
        "horizontal_size_value",
    );
    assert_eq!(c.sequence().unwrap().horizontal_size, 704);
    check_rule(
        &ctx,
        &seq_bytes(&SeqB {
            constrained: true,
            ..SeqB::sd()
        }),
        &rules::SEQ_CHANGED,
        1,
        "constrained_parameters_flag",
    );
    check_rule(
        &ctx,
        &seq_bytes(&SeqB {
            bit_rate: 1000,
            ..SeqB::sd()
        }),
        &rules::SEQ_CHANGED,
        1000,
        "bit_rate_value",
    );
    // Après sequence_end_code, une nouvelle séquence peut différer.
    let mut ended = ctx.clone();
    ended.parse(&[0xB7], true, &mut Fast);
    clean(
        &ended,
        &seq_bytes(&SeqB {
            h: 704,
            ..SeqB::sd()
        }),
    );
    // Un en-tête tronqué avant la fin des champs comparés ne sert pas de référence.
    let mut cut = ctx.clone();
    cut.parse(
        &seq_bytes(&SeqB {
            h: 352,
            ..SeqB::sd()
        })[..6],
        true,
        &mut Fast,
    );
    clean(&cut, &sd);
}

// --- Propriétés -------------------------------------------------------------------------

/// Unités d'un flux valide : séquence (avec ou sans matrices, affichage), GOP, image et son
/// extension, données utilisateur, tranches.
fn units_strategy() -> impl Strategy<Value = Vec<Vec<u8>>> {
    (
        (
            16u16..4096,
            320u16..=2800,
            1u8..=4,
            1u8..=8,
            1u32..(1 << 18),
            any::<bool>(),
        ),
        (any::<bool>(), 1u8..=3, 0u8..4, 0u8..32, any::<bool>()),
        (
            0u8..24,
            0u8..60,
            0u8..60,
            0u8..60,
            any::<bool>(),
            any::<bool>(),
        ),
        (
            0u16..1024,
            1u8..=3,
            1u8..=3,
            proptest::collection::vec(any::<u8>(), 0..3),
        ),
        (
            1u8..=9,
            1u8..=31,
            proptest::option::of((any::<bool>(), any::<bool>(), 0u8..64)),
        ),
        proptest::collection::vec(any::<u8>(), 0..12),
        0usize..4,
    )
        .prop_map(|(sq, ex, g, p, sl, ud, pad)| {
            let (h, v, aspect, rate, bit_rate, matrices) = sq;
            let (progressive, chroma, n, d, display) = ex;
            let (hours, minutes, seconds, pictures, closed, broken) = g;
            let (tr, ty, structure, extra) = p;
            let (pos, q, slice_ext) = sl;
            let mut units = vec![
                seq_bytes(&SeqB {
                    h,
                    v,
                    aspect,
                    rate,
                    bit_rate,
                    intra: matrices.then(|| matrix(3)),
                    non_intra: matrices.then(|| matrix(200)),
                    ..SeqB::sd()
                }),
                seq_ext_bytes(&SeqExtB {
                    progressive,
                    chroma,
                    n,
                    d,
                    ..SeqExtB::mp_ml()
                }),
            ];
            if display {
                units.push(display_bytes(&DisplayB {
                    format: 2,
                    colour: Some([1, 1, 1]),
                    w: 640,
                    h: 480,
                    marker: true,
                }));
            }
            units.push(gop_bytes(&GopB {
                drop: false,
                hours,
                minutes,
                seconds,
                pictures,
                marker: true,
                closed,
                broken,
            }));
            units.push(pic_bytes(&PicB {
                extra,
                ..PicB::of(tr, ty)
            }));
            units.push(pce_bytes(&PceB {
                structure,
                ..PceB::frame()
            }));
            units.push(user_data_bytes(&ud));
            units.push(slice_bytes(&SliceB {
                q,
                slice_ext,
                ..SliceB::row(pos)
            }));
            units.push(vec![0xB7]);
            for u in &mut units {
                u.extend(std::iter::repeat_n(0, pad));
            }
            units
        })
}

fn mutate(units: &mut [Vec<u8>], flips: &[(usize, usize)], cut: Option<(usize, usize)>) {
    for &(u, bit) in flips {
        let n = units.len();
        let unit = &mut units[u % n];
        let b = bit % (unit.len() * 8);
        unit[b / 8] ^= 0x80 >> (b % 8);
    }
    if let Some((u, at)) = cut {
        let n = units.len();
        let unit = &mut units[u % n];
        let keep = at % (unit.len() + 1);
        unit.truncate(keep);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[ma_trace::covers("SYN.TREE.02")]
    #[test]
    fn leaf_lengths_sum_to_the_unit(units in units_strategy()) {
        let mut ctx = Context::new();
        for u in &units {
            let mut t = TreeRecorder::default();
            let p = ctx.parse(u, true, &mut t);
            prop_assert!(p.faults.is_empty(), "{:x?} : {:?}", u, p.faults);
            prop_assert_eq!(p.end, End::Complete);
            let tree = UnitTree::from_parts(t, &p.faults, p.end, None, u.len());
            prop_assert_eq!(tree.leaf_bits(), 8 * u.len() as u64);
            prop_assert_eq!(tree.nodes[0].bit_offset, 0);
        }
    }

    #[test]
    fn fast_and_tree_agree(
        mut units in units_strategy(),
        flips in proptest::collection::vec((0usize..12, any::<usize>()), 0..=8),
        cut in proptest::option::of((0usize..12, any::<usize>())),
        whole in any::<bool>(),
    ) {
        mutate(&mut units, &flips, cut);
        let mut cf = Context::new();
        let mut ct = Context::new();
        for u in &units {
            let pf = cf.parse(u, whole, &mut Fast);
            let mut t = TreeRecorder::default();
            let pt = ct.parse(u, whole, &mut t);
            prop_assert_eq!(&pf, &pt);
            prop_assert_eq!(&cf, &ct);
            for f in pf.faults.as_slice() {
                prop_assert!(t.nodes.iter().any(|n| n.error.is_some_and(|e| e == f.rule))
                    || f.rule == &ma_bits::rules::TRUNCATED);
            }
            if pt.end == End::Complete {
                prop_assert_eq!(leaf_bits(&t.nodes), 8 * u.len() as u64);
            }
        }
    }

    #[ma_trace::covers("SYN.ROBUST.01")]
    #[test]
    fn parse_never_panics(
        code in prop_oneof![
            Just(0x00u8), Just(0x01), Just(0xAF), Just(0xB2), Just(0xB3), Just(0xB5), Just(0xB7),
            Just(0xB8), any::<u8>()
        ],
        rest in proptest::collection::vec(any::<u8>(), 0..200),
        whole in any::<bool>(),
        prefix in 0usize..4,
    ) {
        // Contextes variés : vide, séquence SD, image, image haute à partition des données.
        let tall = with(&[
            seq_bytes(&SeqB { h: 0xFFF, v: 0xFFF, ..SeqB::sd() }),
            seq_ext_bytes(&SeqExtB { h_ext: 3, v_ext: 3, ..SeqExtB::mp_ml() }),
            ext_bytes(5, &[(2, 0), (4, 0)]),
            pic_bytes(&PicB::of(0, 1)),
            pce_bytes(&PceB { structure: 2, ..PceB::frame() }),
        ]);
        let ctxs = [Context::new(), sd_ctx(), pic_ctx(), tall];
        let mut unit = vec![code];
        unit.extend(rest);
        let mut ctx = ctxs[prefix].clone();
        let _ = ctx.parse(&unit, whole, &mut Fast);
        let _ = ctx.parse(&unit, whole, &mut TreeRecorder::default());
        if let Some(q) = ctx.sequence() {
            let _ = (q.sar(), q.dar(), q.frame_rate());
        }
    }
}

#[test]
fn catalog_is_complete() {
    let locales = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
    let issues = ma_testkit::check_catalog(crate::MESSAGES, &locales);
    assert!(issues.is_empty(), "{issues:?}");
    assert_eq!(rules::ALL.len(), 15);
    assert_eq!(crate::MESSAGES.len(), rules::ALL.len() + 4);
    for (r, d) in rules::ALL.iter().zip(crate::MESSAGES) {
        assert_eq!(&r.def, d);
        assert_eq!(d.params, ["clause", "value"]);
        assert!(r.clause.starts_with("ISO/IEC 13818-2 §"), "{}", r.clause);
        assert!(d.id.starts_with("syn-mpeg2-"), "{}", d.id);
    }
    for d in &crate::MESSAGES[rules::ALL.len()..] {
        assert!(d.params.is_empty(), "{}", d.id);
    }
    let ids: std::collections::BTreeSet<_> = crate::MESSAGES.iter().map(|d| d.id).collect();
    assert_eq!(ids.len(), crate::MESSAGES.len());
    assert_eq!(crate::SUB_FAMILY, "mpeg2");
}

#[test]
fn recorder_is_generic() {
    fn takes<R: Recorder>(c: &mut Context, r: &mut R) -> Parsed {
        c.parse(&[0xB7], true, r)
    }
    let mut c = Context::new();
    assert_eq!(takes(&mut c, &mut Fast).unit, Unit::SequenceEnd);
    assert!(c.sequence().is_none());
}

/// `vbv_delay` en périodes de 90 kHz ; 0xFFFF n'est pas un délai (H.262 §6.3.9).
#[ma_trace::covers("SYN.SEI.04")]
#[test]
fn vbv_delay_ffff_named() {
    let read = |vbv_delay| {
        let bytes = pic_bytes(&PicB {
            vbv_delay,
            ..PicB::of(0, 1)
        });
        let (p, nodes, _) = clean(&sd_ctx(), &bytes);
        let Unit::Picture { vbv_delay: got, .. } = p.unit else {
            panic!("{:?}", p.unit);
        };
        assert_eq!(got, Some(vbv_delay));
        match leaf(&nodes, "vbv_delay").interp {
            Some(Interp::Msg(l)) => (l.id, l.args[0], l.args[1]),
            i => panic!("{i:?}"),
        }
    };
    assert_eq!(read(18_000), ("syn-ms", 200, 0));
    assert_eq!(read(0xFFFE), ("syn-ms-frac", 728, 156));
    assert_eq!(read(0), ("syn-ms", 0, 0));
    assert_eq!(read(0xFFFF).0, "syn-mpeg2-vbv-delay-none");
    // Coupé avant la fin du champ : pas de valeur.
    let bytes = pic_bytes(&PicB::of(0, 1));
    let p = sd_ctx().parse(&bytes[..4], true, &mut Fast);
    assert!(matches!(
        p.unit,
        Unit::Picture {
            vbv_delay: None,
            ..
        }
    ));
}
