//! Tests de la lecture HEVC : unités fabriquées avec `BitWriter` (voir `build`), règles, modes
//! rapide et détaillé, robustesse.

#![allow(clippy::many_single_char_names)] // fabriques de bits : w, b, s, p…

use crate::{Context, Parsed, Sps, StRps, Tiles, Timing, Unit, Vui, facts, rules, seq_info, sps};
use ma_bits::{
    BitError, End, Fast, Recorder, Rule, Syntax, SyntaxNode, TreeRecorder, UnitTree, Value, escape,
    rbsp,
};
use ma_core::facts::{DeclaredRate, FactId, FactUnit, HrdRate};
use ma_core::{Interp, Label, Ratio};
use proptest::prelude::*;

#[allow(clippy::wildcard_imports)]
mod build;
use build::*;

mod sei;
mod slice;

// --- Lecture dans les deux modes ---------------------------------------------------------

/// Lit `nal` en `Fast` et en `TreeRecorder` depuis le même contexte ; vérifie que résultats et
/// contextes sont identiques (F14).
fn both(ctx: &Context, nal: &[u8], whole: bool) -> (Parsed, Vec<SyntaxNode>, Context) {
    let mut cf = ctx.clone();
    let pf = cf.parse(nal, whole, &mut Fast);
    let mut ct = ctx.clone();
    let mut t = TreeRecorder::default();
    let pt = ct.parse(nal, whole, &mut t);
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

/// Contexte avec le VPS 0 et le SPS UHD 0.
fn uhd_ctx() -> Context {
    with(&[vps_bytes(&VpsB::basic()), sps_bytes(&SpsB::uhd())])
}

fn leaf<'a>(nodes: &'a [SyntaxNode], name: &str) -> &'a SyntaxNode {
    nodes
        .iter()
        .find(|n| n.name == name)
        .unwrap_or_else(|| panic!("{name} absent"))
}

fn names(nodes: &[SyntaxNode], name: &str) -> usize {
    nodes.iter().filter(|n| n.name == name).count()
}

fn groups(nodes: &[SyntaxNode]) -> Vec<&'static str> {
    nodes
        .iter()
        .filter(|n| n.value.is_none())
        .map(|n| n.name)
        .collect()
}

/// Vérifie qu'une règle est relevée une fois, avec sa valeur, sur la feuille `at` (la dernière
/// de ce nom), et que la lecture continue (`End::Complete`) ou s'arrête (`End::Unreadable`).
/// Lecture dans les deux modes, comparés (F14).
fn check_rule(
    ctx: &Context,
    nal: &[u8],
    rule: &'static Rule,
    value: i64,
    at: &str,
    continues: bool,
) -> (Parsed, Vec<SyntaxNode>, Context) {
    let (p, nodes, c) = both(ctx, nal, true);
    let hits: Vec<_> = p
        .faults
        .as_slice()
        .iter()
        .filter(|f| f.rule == rule)
        .collect();
    assert_eq!(hits.len(), 1, "{}: {:?}", rule.def.id, p.faults);
    assert_eq!(hits[0].value, value, "{}", rule.def.id);
    let node = nodes.iter().rev().find(|n| n.name == at).unwrap();
    assert_eq!(node.error, Some(rule), "{}", rule.def.id);
    assert_eq!(hits[0].bit, node.bit_offset, "{}", rule.def.id);
    let want = if continues {
        End::Complete
    } else {
        End::Unreadable
    };
    assert_eq!(p.end, want, "{}: {:?}", rule.def.id, p.faults);
    if !continues {
        let last = nodes.iter().rposition(|n| n.value.is_some()).unwrap();
        assert_eq!(nodes[last].name, at, "{}", rule.def.id);
    }
    (p, nodes, c)
}

/// 1920×1080, CTB 64 (30 × 17 CTB), 8 bits.
fn hd() -> SpsB {
    SpsB {
        width: 1920,
        height: 1080,
        depth_minus8: [0, 0],
        ptl: PtlB {
            idc: 1,
            compat: 1 << 30,
            ..PtlB::main10(120)
        },
        ..SpsB::uhd()
    }
}

// --- Champs, arbre et lecture complète --------------------------------------------------

#[test]
#[allow(clippy::too_many_lines)]
fn vps_sps_pps_main10_fields() {
    let vps = vps_bytes(&VpsB::basic());
    let (p, nodes, ctx) = both(&Context::new(), &vps, true);
    assert_eq!(p.unit, Unit::Vps { id: 0 });
    assert_eq!((p.nal_unit_type, p.layer_id, p.temporal_id), (32, 0, 0));
    assert_eq!(p.end, End::Complete);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(
        groups(&nodes),
        [
            "nal_unit",
            "nal_unit_header",
            "video_parameter_set_rbsp",
            "profile_tier_level",
            "sub_layer_ordering_info",
            "rbsp_trailing_bits"
        ]
    );
    let v = ctx.vps(0).unwrap();
    assert_eq!((v.max_sub_layers, v.timing, v.complete), (1, None, true));

    let sps = sps_bytes(&SpsB::uhd());
    let (p, nodes, ctx) = both(&ctx, &sps, true);
    assert_eq!(p.unit, Unit::Sps { id: 0 });
    assert_eq!(p.end, End::Complete);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    let nut = leaf(&nodes, "nal_unit_type");
    assert_eq!((nut.bit_offset, nut.bit_len), (1, 6));
    assert_eq!(nut.interp, Some(Interp::Name("SPS_NUT")));
    let prof = leaf(&nodes, "general_profile_idc");
    assert_eq!(prof.value, Some(Value::U(2)));
    assert_eq!((prof.bit_offset, prof.bit_len), (27, 5));
    assert_eq!(prof.interp, Some(Interp::Name("Main 10")));
    assert_eq!(
        leaf(&nodes, "general_tier_flag").interp,
        Some(Interp::Name("Main"))
    );
    let lvl = leaf(&nodes, "general_level_idc");
    assert_eq!((lvl.bit_offset, lvl.value), (112, Some(Value::U(153))));
    assert_eq!(
        lvl.interp,
        Some(Interp::Msg(Label {
            id: "syn-level",
            args: [5, 1, 0, 0]
        }))
    );
    assert_eq!(
        leaf(&nodes, "chroma_format_idc").interp,
        Some(Interp::Name("4:2:0"))
    );
    assert_eq!(names(&nodes, "general_profile_compatibility_flag"), 32);
    let compat = nodes
        .iter()
        .filter(|n| n.name == "general_profile_compatibility_flag")
        .nth(2)
        .unwrap();
    assert_eq!(
        (compat.idx.as_slice(), compat.value),
        (&[2][..], Some(Value::Flag(true)))
    );
    assert_eq!(
        groups(&nodes),
        [
            "nal_unit",
            "nal_unit_header",
            "seq_parameter_set_rbsp",
            "profile_tier_level",
            "sub_layer_ordering_info",
            "st_ref_pic_set",
            "rbsp_trailing_bits"
        ]
    );
    assert_eq!(nodes[0].bit_len, 8 * sps.len() as u64);
    let s = ctx.sps(0).unwrap();
    assert_eq!(s.ptl.profile_idc, 2);
    assert!(!s.ptl.tier);
    assert_eq!(s.ptl.level_idc, 153);
    assert_eq!(s.ptl.compatibility, 1 << 29);
    assert!(s.ptl.progressive_source && !s.ptl.interlaced_source && s.ptl.frame_only);
    assert_eq!(s.log2_ctb, 6);
    assert_eq!(s.log2_min_cb, 3);
    assert_eq!((s.width, s.height), (3840, 2160));
    assert_eq!(s.pic_size_in_ctbs(), Some((60, 34)));
    assert_eq!((s.bit_depth_luma, s.bit_depth_chroma), (10, 10));
    assert_eq!((s.log2_max_poc_lsb, s.max_sub_layers), (8, 1));
    assert!(s.sao && s.temporal_mvp && !s.long_term_ref_pics_present);
    assert_eq!(s.st_rps.len(), 1);
    let r = s.st_rps[0];
    assert_eq!((r.num_negative, r.num_positive), (2, 1));
    assert_eq!(r.delta_poc[..3], [-1, -3, 1]);
    assert_eq!(r.used, 0b111);
    assert!(s.core_ok && s.complete && s.vui.is_none());

    let pps = pps_bytes(&PpsB::basic());
    let (p, nodes, ctx) = both(&ctx, &pps, true);
    assert_eq!(p.unit, Unit::Pps { id: 0, sps_id: 0 });
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(p.end, End::Complete);
    assert_eq!(
        groups(&nodes),
        [
            "nal_unit",
            "nal_unit_header",
            "pic_parameter_set_rbsp",
            "rbsp_trailing_bits"
        ]
    );
    let q = ctx.pps(0).unwrap();
    assert_eq!(q.num_ref_idx_default, [3, 1]);
    assert_eq!(q.init_qp, 26);
    assert!(q.cabac_init_present && q.loop_filter_across_slices && q.tiles.is_none());
    assert!(q.start_ok && q.core_ok && q.complete);
}

#[test]
#[allow(clippy::too_many_lines)]
fn sps_with_vui_hrd_scaling_pcm_and_long_term_is_read_whole() {
    let mut b = SpsB::uhd();
    b.max_sub_minus1 = 2;
    b.ptl.sub = vec![
        SubB {
            profile: Some((2, 1 << 29)),
            level: Some(120),
        },
        SubB {
            profile: None,
            level: Some(93),
        },
    ];
    b.ordering_all = false;
    b.conf_win = Some([0, 0, 0, 4]);
    b.scaling = Some(Some(scaling_lists()));
    b.pcm = Some(([7, 7], [0, 1], true));
    b.st_rps = vec![
        RpsB::Explicit {
            neg: vec![(0, true)],
            pos: vec![],
        },
        RpsB::Explicit {
            neg: vec![(1, false), (0, true)],
            pos: vec![(2, true)],
        },
    ];
    b.lt = Some(vec![(5, true), (200, false)]);
    b.vui = Some(VuiB {
        aspect: Some((255, (4, 3))),
        overscan: Some(true),
        signal: Some((5, false, Some([1, 1, 1]))),
        chroma_loc: Some((1, 2)),
        neutral: false,
        field_seq: true,
        frame_field: true,
        display: Some([1, 2, 3, 4]),
        timing: Some(TimingB {
            ticks: 1001,
            scale: 60000,
            poc: Some(1),
            hrd: Some(HrdB {
                nal: true,
                vcl: true,
                sub_pic: Some((10, 3, true, 4)),
                scales: [1, 2, 3],
                lengths_minus1: [23, 15, 9],
                layers: vec![
                    LayerB {
                        fixed_general: true,
                        elemental: 0,
                        cpb_cnt_minus1: 1,
                        ..LayerB::default()
                    },
                    LayerB {
                        fixed_cvs: false,
                        low_delay: true,
                        ..LayerB::default()
                    },
                    LayerB {
                        fixed_cvs: true,
                        elemental: 2,
                        cpb_cnt_minus1: 2,
                        ..LayerB::default()
                    },
                ],
            }),
        }),
        restriction: Some([0, 2, 1, 15, 15]),
    });
    let bytes = sps_bytes(&b);
    let (p, nodes, ctx) = both(&with(&[vps_bytes(&VpsB::basic())]), &bytes, true);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(p.end, End::Complete);
    assert_eq!(nodes[0].bit_len, 8 * bytes.len() as u64);
    for g in [
        "scaling_list_data",
        "vui_parameters",
        "hrd_parameters",
        "sub_layer_hrd_parameters",
    ] {
        assert!(names(&nodes, g) > 0, "{g}");
    }
    let sps = ctx.sps(0).unwrap();
    let hrd = sps.vui.as_ref().and_then(|v| v.hrd.as_ref()).unwrap();
    assert_eq!((hrd.picture_ticks, hrd.low_delay), (Some(3), false));
    // Dernière sous-couche à cadence non fixe : la durée d'une sous-couche inférieure ne vaut pas.
    let mut varying = b.clone();
    let timing = varying
        .vui
        .as_mut()
        .and_then(|v| v.timing.as_mut())
        .unwrap();
    timing.hrd.as_mut().unwrap().layers.swap(1, 2);
    let (_, _, other) = both(
        &with(&[vps_bytes(&VpsB::basic())]),
        &sps_bytes(&varying),
        true,
    );
    let vui = other.sps(0).unwrap().vui.as_ref().unwrap();
    let hrd = vui.hrd.as_ref().unwrap();
    assert_eq!((hrd.picture_ticks, hrd.low_delay), (None, true));
    // Sous-couches 0 et 2 : NAL et VCL ; sous-couche 1 : à faible délai, 1 CPB.
    assert_eq!(names(&nodes, "sub_layer_hrd_parameters"), 6);
    assert_eq!(names(&nodes, "st_ref_pic_set"), 2);
    assert_eq!(names(&nodes, "sub_layer_level_idc"), 2);
    assert_eq!(
        leaf(&nodes, "sub_layer_level_idc").interp,
        Some(Interp::Msg(Label {
            id: "syn-level",
            args: [4, 0, 0, 0]
        }))
    );
    assert_eq!(names(&nodes, "sps_max_dec_pic_buffering_minus1"), 1);
    assert_eq!(
        leaf(&nodes, "sps_max_dec_pic_buffering_minus1")
            .idx
            .as_slice(),
        [2]
    );
    assert_eq!(names(&nodes, "scaling_list_pred_mode_flag"), 20);
    let dc = leaf(&nodes, "scaling_list_dc_coef_minus8");
    assert_eq!(dc.idx.as_slice(), [0, 1]);
    let delta = nodes
        .iter()
        .find(|n| n.name == "scaling_list_delta_coef")
        .unwrap();
    assert_eq!(delta.idx.as_slice(), [0, 1, 0]);
    assert_eq!(
        leaf(&nodes, "aspect_ratio_idc").interp,
        Some(Interp::Name("EXTENDED_SAR"))
    );
    assert_eq!(
        leaf(&nodes, "vui_time_scale").interp,
        Some(Interp::Msg(Label {
            id: "syn-rate",
            args: [60000, 1001, 0, 0]
        }))
    );
    assert_eq!(
        leaf(&nodes, "lt_ref_pic_poc_lsb_sps").bit_len,
        8,
        "log2_max_pic_order_cnt_lsb_minus4 + 4 bits"
    );
    let s = ctx.sps(0).unwrap();
    assert_eq!(s.conf_win, [0, 0, 0, 4]);
    assert!(matches!(
        leaf(&nodes, "conf_win_bottom_offset").interp,
        Some(Interp::Msg(l)) if l.id == "syn-cropped-size"
    ));
    assert_eq!(s.max_sub_layers, 3);
    assert!(s.long_term_ref_pics_present);
    assert_eq!(s.num_long_term_ref_pics_sps, 2);
    assert_eq!(s.st_rps[1].delta_poc[..3], [-2, -3, 3]);
    assert_eq!(s.st_rps[1].used, 0b110);
    let v = s.vui.as_ref().unwrap();
    assert_eq!(v.sar, Some((4, 3)));
    // Couleurs (M7, Tâche 8) : plage limitée et matrice 1 (BT.709) déclarées.
    assert_eq!(
        (v.full_range, v.matrix_coefficients),
        (Some(false), Some(1))
    );
    assert!(v.field_seq && v.frame_field_info_present);
    assert_eq!(
        v.timing,
        Some(Timing {
            num_units_in_tick: 1001,
            time_scale: 60000
        })
    );
    assert_eq!((v.video_format, v.chroma_loc), (Some(5), Some((1, 2))));
    let h = v.hrd.as_ref().unwrap();
    assert!(h.nal && h.vcl && h.sub_pic_params && h.sub_pic_cpb_params_in_pic_timing_sei);
    assert_eq!(
        (
            h.initial_cpb_removal_delay_length,
            h.au_cpb_removal_delay_length,
            h.dpb_output_delay_length
        ),
        (24, 16, 10)
    );
    assert_eq!(
        (
            h.du_cpb_removal_delay_increment_length,
            h.dpb_output_delay_du_length
        ),
        (4, 5)
    );
    assert_eq!(h.cpb_cnt, 3);
    // Débits de la dernière sous-couche seulement ; échelles 1 et 2.
    let rate = |k: u64| HrdRate {
        bit_rate: (k + 1) << 7,
        cpb_size: (k + 2) << 6,
        cbr: k == 1,
    };
    assert_eq!(h.nal_rates, [rate(0), rate(1), rate(2)]);
    assert_eq!(h.vcl_rates, h.nal_rates);
    assert_eq!((s.max_num_reorder, s.max_latency_increase_plus1), (2, 5));
    assert!(s.core_ok && s.complete);
}

#[test]
fn vui_keeps_colour_description() {
    for (desc, want) in [
        (Some([9, 16, 9]), (Some(9), Some(16), Some(9))),
        (None, (None, None, None)),
    ] {
        let mut b = SpsB::uhd();
        b.vui = Some(VuiB {
            signal: Some((5, false, desc)),
            ..VuiB::default()
        });
        let (_, _, ctx) = both(&Context::new(), &sps_bytes(&b), true);
        let v = ctx.sps(0).unwrap().vui.clone().unwrap();
        assert_eq!(
            (
                v.colour_primaries,
                v.transfer_characteristics,
                v.matrix_coefficients
            ),
            want,
            "{desc:?}"
        );
    }
}

/// HRD NAL à deux sous-couches, deux CPB chacune : 1 Mb/s puis 2 Mb/s.
fn two_layers() -> HrdB {
    let layer = |mbps: u32| LayerB {
        cpb_cnt_minus1: 1,
        rates: vec![(mbps * 15_625 - 1, 15_624, false); 2],
        ..LayerB::default()
    };
    HrdB {
        nal: true,
        lengths_minus1: [23, 23, 23],
        layers: vec![layer(1), layer(2)],
        ..HrdB::default()
    }
}

/// VPS 0 de deux sous-couches dont le HRD de l'ensemble de couches `layer_set` est [`two_layers`].
fn vps_with_hrd(layer_set: u32) -> Vec<u8> {
    let mut b = VpsB::basic();
    b.max_sub_minus1 = 1;
    b.ordering = vec![[3, 1, 0], [4, 2, 5]];
    b.max_layer_id = 1;
    b.layer_sets = vec![vec![true, true]];
    b.timing = Some(VpsTimingB {
        ticks: 1,
        scale: 50,
        poc: None,
        hrds: vec![(layer_set, true, two_layers())],
    });
    vps_bytes(&b)
}

/// Le débit déclaré vient du HRD du SPS, sinon de celui du VPS (ensemble de couches 0) ; un HRD
/// coupé ne donne aucun débit, pas celui d'une sous-couche inférieure.
#[test]
fn declared_rate_from_whole_hrd_only() {
    let mut b = SpsB::uhd();
    b.max_sub_minus1 = 1;
    b.ordering = vec![[1, 0, 0], [1, 0, 0]];
    let bare = sps_bytes(&b);
    b.vui = Some(VuiB {
        timing: Some(TimingB {
            ticks: 1,
            scale: 50,
            poc: None,
            hrd: Some(two_layers()),
        }),
        ..VuiB::default()
    });
    let full = sps_bytes(&b);
    let declared = |vps: &[u8], sps: &[u8], whole| {
        let mut c = Context::new();
        c.parse(vps, true, &mut Fast);
        c.parse(sps, whole, &mut Fast);
        let f = facts(c.sps(0).unwrap(), c.vps(0), None);
        let rate = match &f.bit_rate {
            Some(DeclaredRate::Hrd { nal, vcl }) => {
                assert_eq!((nal.len(), vcl.len()), (2, 0));
                Some(nal[0].bit_rate)
            }
            Some(r) => panic!("{r:?}"),
            None => None,
        };
        (rate, f.source(FactId::Bitrate).map(|s| s.unit))
    };
    let no_hrd = vps_bytes(&VpsB::basic());
    let two = (Some(2_000_000), Some(FactUnit::Sps));
    assert_eq!(declared(&no_hrd, &full, true), two);
    assert_eq!(declared(&vps_with_hrd(0), &full, true), two);
    assert_eq!(declared(&no_hrd, &bare, true), (None, None));
    let from_vps = (Some(2_000_000), Some(FactUnit::Vps));
    assert_eq!(declared(&vps_with_hrd(0), &bare, true), from_vps);
    assert_eq!(declared(&vps_with_hrd(1), &bare, true), (None, None));
    // Coupures : jamais 1 Mb/s, le débit de la 1re sous-couche.
    let mut lower_kept = 0;
    for n in 0..full.len() {
        let mut c = Context::new();
        c.parse(&full[..n], false, &mut Fast);
        let Some(sps) = c.sps(0).filter(|s| s.core_ok) else {
            continue;
        };
        let hrd = sps.vui.as_ref().and_then(|v| v.hrd.as_ref());
        lower_kept += usize::from(
            hrd.is_some_and(|h| h.nal_rates.first().map(|r| r.bit_rate) == Some(1_000_000)),
        );
        let (rate, _) = declared(&no_hrd, &full[..n], false);
        assert!(rate.is_none() || rate == Some(2_000_000), "{n} : {rate:?}");
    }
    assert!(lower_kept > 0, "aucune coupure dans la 1re sous-couche");
}

/// `field_seq_flag` = 1 : le tic est la durée d'une trame, la cadence affichée est la moitié de
/// celle des images codées.
#[ma_trace::covers("SYN.HEVC.FIELD.01")]
#[test]
fn field_sequence_halves_the_displayed_rate() {
    for (field_seq, want) in [(true, 25), (false, 50)] {
        let sps = Sps {
            vui: Some(Vui {
                field_seq,
                timing: Some(Timing {
                    num_units_in_tick: 1,
                    time_scale: 50,
                }),
                ..Vui::default()
            }),
            ..Sps::default()
        };
        let f = facts(&sps, None, None);
        let rate = |num| Ratio::reduced(num, 1);
        assert_eq!(f.seq.frame_rate, rate(want));
        assert_eq!(f.picture_rate, rate(50));
        assert_eq!(seq_info(&sps, None), f.seq);
    }
}

/// HRD NAL seul d'un SPS à une sous-couche, un CPB.
fn one_rate(scales: [u8; 3], rate: (u32, u32, bool)) -> Vec<HrdRate> {
    let mut b = SpsB::uhd();
    b.vui = Some(VuiB {
        timing: Some(TimingB {
            ticks: 1,
            scale: 50,
            poc: None,
            hrd: Some(HrdB {
                nal: true,
                scales,
                layers: vec![LayerB {
                    rates: vec![rate],
                    ..LayerB::default()
                }],
                ..HrdB::default()
            }),
        }),
        ..VuiB::default()
    });
    let (p, _, c) = both(&uhd_ctx(), &sps_bytes(&b), true);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    let v = c.sps(0).unwrap().vui.clone().unwrap();
    assert_eq!((v.video_format, v.chroma_loc), (None, None));
    let h = v.hrd.unwrap();
    assert_eq!(h.vcl_rates, []);
    h.nal_rates
}

#[test]
fn hrd_rates_kept() {
    assert_eq!(
        one_rate([0, 0, 0], (390_624, 390_624, true)),
        [HrdRate {
            bit_rate: 25_000_000,
            cpb_size: 6_250_000,
            cbr: true
        }]
    );
}

#[test]
fn hrd_rate_no_overflow() {
    assert_eq!(
        one_rate([15, 15, 0], (u32::MAX - 1, u32::MAX - 1, false)),
        [HrdRate {
            bit_rate: 4_294_967_295 << 21,
            cpb_size: 4_294_967_295 << 19,
            cbr: false
        }]
    );
}

#[test]
fn sps_ordering_is_the_one_of_the_highest_sub_layer() {
    let mut b = SpsB::uhd();
    b.max_sub_minus1 = 1;
    b.ordering = vec![[1, 0, 0], [5, 3, 7]];
    let (p, _, c) = both(&uhd_ctx(), &sps_bytes(&b), true);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    let s = c.sps(0).unwrap();
    assert_eq!(
        (
            s.max_dec_pic_buffering,
            s.max_num_reorder,
            s.max_latency_increase_plus1
        ),
        (6, 3, 7)
    );
}

#[test]
fn sps_with_separate_colour_planes_and_monochrome() {
    let mut b = SpsB::uhd();
    b.chroma = 3;
    b.separate = true;
    b.conf_win = Some([1, 1, 1, 1]);
    let (p, nodes, ctx) = both(&uhd_ctx(), &sps_bytes(&b), true);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(
        leaf(&nodes, "chroma_format_idc").interp,
        Some(Interp::Name("4:4:4"))
    );
    assert!(ctx.sps(0).unwrap().separate_colour_plane);
    b.chroma = 0;
    let (p, _, ctx) = both(&uhd_ctx(), &sps_bytes(&b), true);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(ctx.sps(0).unwrap().chroma_format_idc, 0);
}

#[test]
fn vps_with_layer_sets_timing_hrd_and_extension() {
    let mut b = VpsB::basic();
    b.max_sub_minus1 = 1;
    b.ordering = vec![[3, 1, 0], [4, 2, 5]];
    b.max_layer_id = 2;
    b.layer_sets = vec![vec![true, false, true], vec![true, true, false]];
    b.timing = Some(VpsTimingB {
        ticks: 1,
        scale: 50,
        poc: Some(0),
        hrds: vec![
            (
                0,
                true,
                HrdB {
                    nal: true,
                    lengths_minus1: [23, 23, 23],
                    ..HrdB::default()
                },
            ),
            (
                1,
                false,
                HrdB {
                    nal: true,
                    ..HrdB::default()
                },
            ),
        ],
    });
    b.ext = Some(vec![true, false, true]);
    let bytes = vps_bytes(&b);
    let (p, nodes, ctx) = both(&Context::new(), &bytes, true);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(p.end, End::Complete);
    assert_eq!(names(&nodes, "layer_id_included_flag"), 6);
    assert_eq!(
        nodes
            .iter()
            .rfind(|n| n.name == "layer_id_included_flag")
            .unwrap()
            .idx
            .as_slice(),
        [2, 2]
    );
    assert_eq!(names(&nodes, "hrd_parameters"), 2);
    assert_eq!(names(&nodes, "cprms_present_flag"), 1);
    assert_eq!(names(&nodes, "vps_max_dec_pic_buffering_minus1"), 2);
    let ext = leaf(&nodes, "vps_extension_data_flag");
    assert_eq!((ext.value, ext.bit_len), (Some(Value::Opaque), 3));
    assert_eq!(
        leaf(&nodes, "vps_time_scale").interp,
        Some(Interp::Msg(Label {
            id: "syn-rate",
            args: [50, 1, 0, 0]
        }))
    );
    assert_eq!(nodes[0].bit_len, 8 * bytes.len() as u64);
    let v = ctx.vps(0).unwrap();
    assert_eq!(v.max_sub_layers, 2);
    assert_eq!(
        v.timing,
        Some(Timing {
            num_units_in_tick: 1,
            time_scale: 50
        })
    );
}

#[test]
fn inter_predicted_st_rps_is_derived() {
    // Jeu 0 : S0 = −1, −3 ; S1 = +1 ; tous utilisés.
    // Jeu 1 prédit du jeu 0 avec deltaRps = −1 ; j = 0..3 désigne −1, −3, +1 puis deltaRps :
    //  j0 utilisé ; j1 non utilisé mais gardé (use_delta_flag) ; j2 écarté ; j3 utilisé.
    // §7.4.8 (7-61) : S0 = deltaRps (j3) = −1, puis −1 − 1 = −2 (j0), puis −3 − 1 = −4 (j1) ;
    // +1 − 1 = 0 n'entre ni dans S0 ni dans S1 (7-62).
    let mut b = SpsB::uhd();
    b.st_rps.push(RpsB::Predicted {
        delta_idx_minus1: 0,
        sign: true,
        abs_minus1: 0,
        flags: vec![(true, true), (false, true), (false, false), (true, true)],
    });
    // Jeu 2 prédit du jeu 1 avec deltaRps = +3 : −1 + 3 = 2, −2 + 3 = 1, −4 + 3 = −1, +3.
    b.st_rps.push(RpsB::Predicted {
        delta_idx_minus1: 0,
        sign: false,
        abs_minus1: 2,
        flags: vec![(true, true), (true, true), (false, true), (true, true)],
    });
    let (p, nodes, ctx) = both(&uhd_ctx(), &sps_bytes(&b), true);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    let sets = &ctx.sps(0).unwrap().st_rps;
    assert_eq!(sets.len(), 3);
    let r = sets[1];
    assert_eq!((r.num_negative, r.num_positive), (3, 0));
    assert_eq!(r.delta_poc[..3], [-1, -2, -4]);
    assert_eq!(r.used, 0b011);
    // 7-61 : S0 = −4 + 3 = −1 (j2, non utilisé) ; 7-62 : S1 = 1 (j1), 2 (j0), 3 (deltaRps).
    let r = sets[2];
    assert_eq!((r.num_negative, r.num_positive), (1, 3));
    assert_eq!(r.delta_poc[..4], [-1, 1, 2, 3]);
    assert_eq!(r.used, 0b1110);
    assert_eq!(r.num_delta_pocs(), 4);
    let st: Vec<_> = nodes
        .iter()
        .filter(|n| n.name == "st_ref_pic_set")
        .map(|n| n.idx.as_slice().to_vec())
        .collect();
    assert_eq!(st, [vec![0], vec![1], vec![2]]);
    assert_eq!(names(&nodes, "use_delta_flag"), 3);
    assert_eq!(names(&nodes, "inter_ref_pic_set_prediction_flag"), 2);
}

/// Lit `st_ref_pic_set( idx )` seul, `num` ensembles dans le SPS, comme le fera l'en-tête de
/// tranche (`idx == num`).
fn lone_rps<R: Recorder>(
    bytes: &[u8],
    idx: usize,
    sets: &[StRps],
    rec: &mut R,
) -> (Result<StRps, BitError>, ma_bits::Faults) {
    let mut s = Syntax::new(bytes, rec);
    let r = s.group("slice", |s| sps::st_ref_pic_set(s, idx, sets.len(), sets));
    (r, s.faults)
}

#[test]
fn slice_st_rps_reads_delta_idx() {
    let base = StRps {
        num_negative: 1,
        num_positive: 0,
        delta_poc: [-1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        used: 1,
    };
    let sets = [base, base];
    let mut w = ma_bits::BitWriter::new();
    write_rps(
        &mut w,
        &RpsB::Predicted {
            delta_idx_minus1: 1,
            sign: true,
            abs_minus1: 0,
            flags: vec![(true, true), (true, true)],
        },
        2,
        2,
    );
    let bytes = w.finish();
    let mut t = TreeRecorder::default();
    let (r, faults) = lone_rps(&bytes, 2, &sets, &mut t);
    let r = r.unwrap();
    assert!(faults.is_empty());
    assert_eq!(leaf(&t.nodes, "delta_idx_minus1").value, Some(Value::U(1)));
    assert_eq!((r.num_negative, r.num_positive), (2, 0));
    assert_eq!(r.delta_poc[..2], [-1, -2]);
    // delta_idx_minus1 = 2 : désigne le jeu −1, hors plage.
    let mut w = ma_bits::BitWriter::new();
    write_rps(
        &mut w,
        &RpsB::Predicted {
            delta_idx_minus1: 2,
            sign: true,
            abs_minus1: 0,
            flags: vec![],
        },
        2,
        2,
    );
    let bytes = w.finish();
    let mut t = TreeRecorder::default();
    let (r, faults) = lone_rps(&bytes, 2, &sets, &mut t);
    assert!(matches!(r, Err(BitError::Unreadable { .. })));
    assert_eq!(faults.as_slice()[0].rule, &rules::ST_RPS);
    assert_eq!(faults.as_slice()[0].value, 2);
    assert_eq!(
        leaf(&t.nodes, "delta_idx_minus1").error,
        Some(&rules::ST_RPS)
    );
    let (rf, ff) = lone_rps(&bytes, 2, &sets, &mut Fast);
    assert_eq!((rf, ff), (r, faults));
}

#[test]
fn pps_tiles_uniform_and_explicit() {
    let ctx = with(&[vps_bytes(&VpsB::basic()), sps_bytes(&hd())]);
    let mut b = PpsB::basic();
    b.tiles = Some(TilesB {
        cols_minus1: 3,
        rows_minus1: 1,
        explicit: None,
        lf_across: true,
    });
    let (p, _, c) = both(&ctx, &pps_bytes(&b), true);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(
        c.pps(0).unwrap().tiles,
        Some(Tiles {
            uniform: true,
            columns: 4,
            rows: 2,
            column_width_minus1: vec![],
            row_height_minus1: vec![],
        })
    );
    b.tiles = Some(TilesB {
        cols_minus1: 2,
        rows_minus1: 1,
        explicit: Some((vec![9, 4], vec![7])),
        lf_across: false,
    });
    let (p, nodes, c) = both(&ctx, &pps_bytes(&b), true);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    let t = c.pps(0).unwrap().tiles.clone().unwrap();
    assert!(!t.uniform);
    assert_eq!((t.columns, t.rows), (3, 2));
    assert_eq!(t.column_width_minus1, [9, 4]);
    assert_eq!(t.row_height_minus1, [7]);
    assert_eq!(
        nodes
            .iter()
            .rfind(|n| n.name == "column_width_minus1")
            .unwrap()
            .idx
            .as_slice(),
        [1]
    );
}

#[test]
fn pps_with_deblocking_scaling_and_range_extension() {
    let mut b = PpsB::basic();
    b.transform_skip = true;
    b.slice_chroma = true;
    b.deblock = Some((true, Some((-2, 3))));
    b.scaling = Some(scaling_lists());
    b.lists_mod = true;
    b.sshe = true;
    b.ext = Some(PpsExtB {
        range: Some(PpsRangeB {
            log2_ts_minus2: 1,
            ccp: true,
            chroma_list: Some((1, vec![(1, -1), (2, -2)])),
            sao: [1, 2],
        }),
        ..PpsExtB::default()
    });
    let bytes = pps_bytes(&b);
    let (p, nodes, c) = both(&uhd_ctx(), &bytes, true);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(p.end, End::Complete);
    assert_eq!(nodes[0].bit_len, 8 * bytes.len() as u64);
    assert_eq!(names(&nodes, "pps_range_extension"), 1);
    assert_eq!(names(&nodes, "scaling_list_data"), 1);
    assert_eq!(names(&nodes, "cb_qp_offset_list"), 2);
    let q = c.pps(0).unwrap();
    assert!(q.deblocking_filter_override_enabled && !q.deblocking_filter_disabled);
    assert!(q.slice_chroma_qp_offsets_present && q.lists_modification_present);
    assert!(q.slice_segment_header_extension_present && q.chroma_qp_offset_list_enabled);
    assert!(q.core_ok && q.complete);
    b.deblock = Some((false, None));
    b.ext = None;
    let (_, _, c) = both(&uhd_ctx(), &pps_bytes(&b), true);
    assert!(c.pps(0).unwrap().deblocking_filter_disabled);
}

#[test]
fn sps_range_extension_is_read() {
    let mut b = SpsB::uhd();
    b.ptl = PtlB {
        idc: 4,
        compat: 1 << 27,
        // Main 4:2:2 10 : max_12bit, max_10bit, max_422chroma, lower_bit_rate.
        constraint: 0b1_1010_0001 << 34,
        ..PtlB::main10(153)
    };
    b.chroma = 2;
    b.ext = Some(ExtB {
        range: Some([true, false, true, false, true, false, true, false, true]),
        ..ExtB::default()
    });
    let bytes = sps_bytes(&b);
    let (p, nodes, ctx) = both(&uhd_ctx(), &bytes, true);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(p.end, End::Complete);
    assert_eq!(names(&nodes, "sps_range_extension"), 1);
    assert_eq!(
        leaf(&nodes, "cabac_bypass_alignment_enabled_flag").value,
        Some(Value::Flag(true))
    );
    assert_eq!(
        leaf(&nodes, "general_profile_idc").interp,
        Some(Interp::Name("Main 4:2:2 10"))
    );
    assert_eq!(
        leaf(&nodes, "general_max_422chroma_constraint_flag").value,
        Some(Value::Flag(true))
    );
    assert_eq!(leaf(&nodes, "general_reserved_zero_34bits").bit_len, 34);
    assert_eq!(nodes[0].bit_len, 8 * bytes.len() as u64);
    assert!(ctx.sps(0).unwrap().complete);
}

#[test]
fn unknown_extension_is_opaque() {
    let mut b = SpsB::uhd();
    b.ext = Some(ExtB {
        four_bits: 0b0100,
        data: vec![true, false, false, true, true],
        ..ExtB::default()
    });
    let bytes = sps_bytes(&b);
    let (p, nodes, _) = both(&uhd_ctx(), &bytes, true);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(p.end, End::Complete);
    let ext = leaf(&nodes, "sps_extension_data_flag");
    assert_eq!((ext.value, ext.bit_len), (Some(Value::Opaque), 5));
    assert_eq!(nodes[0].bit_len, 8 * bytes.len() as u64);
    // Extension multicouche (annexe F) : non lue, le reste est opaque sous son nom.
    b.ext = Some(ExtB {
        multilayer: true,
        data: vec![true, true],
        ..ExtB::default()
    });
    let (p, nodes, _) = both(&uhd_ctx(), &sps_bytes(&b), true);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    let ext = leaf(&nodes, "sps_multilayer_extension");
    assert_eq!((ext.value, ext.bit_len), (Some(Value::Opaque), 2));
    // PPS : même conduite.
    let mut q = PpsB::basic();
    q.ext = Some(PpsExtB {
        four_bits: 1,
        data: vec![false, true],
        ..PpsExtB::default()
    });
    let (p, nodes, c) = both(&uhd_ctx(), &pps_bytes(&q), true);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(leaf(&nodes, "pps_extension_data_flag").bit_len, 2);
    assert!(c.pps(0).unwrap().core_ok);
}

#[ma_trace::covers("SYN.DOVI.01")]
#[test]
fn dovi_bytes() {
    for (ty, rpu, label) in [(62, true, "syn-dovi-rpu"), (63, false, "syn-dovi-el")] {
        let u = raw_unit(ty, 0, 1, &[(16, 0x1908)]);
        let (p, nodes, _) = both(&Context::new(), &u, true);
        assert_eq!(p.unit, Unit::DolbyVision { rpu });
        assert_eq!(p.end, End::Complete);
        assert!(p.faults.is_empty());
        assert_eq!(leaf(&nodes, "rbsp_data").bit_len, 24);
        let interp = leaf(&nodes, "nal_unit_type").interp;
        assert!(matches!(interp, Some(Interp::Msg(l)) if l.id == label));
        // Autre couche : listée comme toute unité multicouche.
        let (p, ..) = both(&Context::new(), &raw_unit(ty, 1, 1, &[(16, 0x1908)]), true);
        assert_eq!(p.unit, Unit::Other);
    }
}

#[test]
fn aud_end_filler_and_other_units() {
    let aud = raw_unit(35, 0, 1, &[(3, 2)]);
    let (p, nodes, _) = both(&Context::new(), &aud, true);
    assert_eq!(p.unit, Unit::Aud { pic_type: 2 });
    assert_eq!(p.end, End::Complete);
    assert!(p.faults.is_empty());
    assert_eq!(leaf(&nodes, "pic_type").bit_offset, 16);
    assert_eq!(
        groups(&nodes),
        [
            "nal_unit",
            "nal_unit_header",
            "access_unit_delimiter_rbsp",
            "rbsp_trailing_bits"
        ]
    );
    for (ty, unit) in [(36, Unit::EndOfSeq), (37, Unit::EndOfBitstream)] {
        let (p, nodes, _) = both(&Context::new(), &raw_unit(ty, 0, 1, &[]), true);
        assert_eq!(p.unit, unit);
        assert_eq!(p.end, End::Complete);
        assert!(p.faults.is_empty());
        assert_eq!(nodes[0].bit_len, 16);
        // RBSP vide (§7.3.2.6, §7.3.2.7) : des octets en trop sont une faute de fin (`value` =
        // octets en trop), sur un champ opaque qui couvre le reste. `raw_unit` ajoute l'octet
        // des bits de fin : 3 octets après l'en-tête.
        let (p, nodes, _) = both(&Context::new(), &raw_unit(ty, 0, 1, &[(16, 0x0100)]), true);
        assert_eq!((p.unit, p.end), (unit, End::Complete));
        let faults: Vec<_> = p
            .faults
            .as_slice()
            .iter()
            .map(|f| (f.rule.def.id, f.bit, f.value))
            .collect();
        assert_eq!(faults, [("syn-trailing-bits", 16, 3)], "{ty}");
        assert_eq!(nodes[0].bit_len, 40);
        let rest = leaf(&nodes, "rbsp_data");
        assert_eq!((rest.bit_offset, rest.bit_len), (16, 24));
        assert_eq!(rest.error, Some(&ma_bits::rules::TRAILING));
    }
    let fd = raw_unit(38, 0, 1, &[(8, 0xFF), (8, 0xFF)]);
    let (p, nodes, _) = both(&Context::new(), &fd, true);
    assert_eq!(p.unit, Unit::Filler);
    assert!(p.faults.is_empty());
    assert_eq!(leaf(&nodes, "ff_byte").bit_len, 16);
    // Types réservés (dont VCL et IRAP réservées) et non spécifiés : listés.
    for ty in [10, 22, 23, 45, 50] {
        let u = raw_unit(ty, 0, 1, &[(16, 0xABCD)]);
        let (p, nodes, _) = both(&Context::new(), &u, true);
        assert_eq!(p.unit, Unit::Other, "{ty}");
        assert_eq!(p.nal_unit_type, ty);
        assert_eq!(leaf(&nodes, "rbsp_data").bit_len, 24, "{ty}");
        assert_eq!(p.end, End::Complete);
    }
    // nuh_layer_id > 0 : listé, même pour un SPS.
    let mut s = sps_bytes(&SpsB::uhd());
    s[1] |= 0x08; // nuh_layer_id = 1
    let (p, _, c) = both(&Context::new(), &s, true);
    assert_eq!((p.unit, p.layer_id), (Unit::Other, 1));
    assert!(c.sps(0).is_none());
    // En-tête illisible.
    let (p, _, _) = both(&Context::new(), &[0x40], true);
    assert_eq!((p.unit, p.end), (Unit::Unreadable, End::Truncated));
}

#[test]
fn a_set_in_error_replaces_the_previous_one() {
    let ctx = uhd_ctx();
    assert!(ctx.sps(0).unwrap().core_ok);
    let mut b = SpsB::uhd();
    b.lsb_minus4 = 13;
    let (_, _, c) = both(&ctx, &sps_bytes(&b), true);
    let s = c.sps(0).unwrap();
    assert!(!s.core_ok && !s.complete);
    assert_eq!((s.width, s.height), (3840, 2160));
    // VPS coupé dans le PTL : rangé, incomplet.
    let vps = vps_bytes(&VpsB::basic());
    let (_, _, c) = both(&ctx, &vps[..8], true);
    assert!(!c.vps(0).unwrap().complete);
}

#[test]
fn pps_stage_flags_follow_what_was_read() {
    let ctx = uhd_ctx();
    let bytes = pps_bytes(&PpsB::basic());
    // pps_pic_parameter_set_id, pps_seq_parameter_set_id, 2 drapeaux : bit 20 ;
    // num_extra_slice_header_bits : bits 20 à 22.
    let (p, _, c) = both(&ctx, &bytes[..2], true);
    assert_eq!(p.unit, Unit::Unreadable);
    assert!(c.pps(0).is_none());
    let (_, _, c) = both(&ctx, &bytes[..3], true);
    let q = c.pps(0).unwrap();
    assert!(q.start_ok && !q.core_ok && !q.complete);
    let (_, _, c) = both(&ctx, &bytes[..bytes.len() - 1], true);
    let q = c.pps(0).unwrap();
    assert!(q.start_ok && !q.complete);
    // Un PPS dont seul l'identifiant est lu retire l'ancien.
    let ctx = with(std::slice::from_ref(&bytes));
    let mut w = ma_bits::BitWriter::new();
    header(&mut w, 34, 0, 1);
    w.ue(0);
    let (_, _, c) = both(&ctx, &w.finish()[..2], true);
    assert!(c.pps(0).is_some(), "rien n'a été lu au-delà de l'en-tête");
    let mut cut = bytes.clone();
    cut.truncate(3);
    cut[2] = 0x80; // pps_pic_parameter_set_id = 0, puis fin
    let (_, _, c) = both(&ctx, &cut[..3], true);
    assert!(c.pps(0).is_none());
}

#[test]
fn truncated_vps_gives_partial_tree() {
    let bytes = vps_bytes(&VpsB::basic());
    // general_profile_compatibility_flag de 56 à 87 : coupe au bit 64.
    let (p, nodes, ctx) = both(&Context::new(), &bytes[..8], true);
    assert_eq!(p.end, End::Truncated);
    assert_eq!(p.faults.as_slice().len(), 1);
    assert_eq!(p.faults.as_slice()[0].rule, &ma_bits::rules::TRUNCATED);
    for g in ["nal_unit", "video_parameter_set_rbsp", "profile_tier_level"] {
        assert_eq!(
            leaf(&nodes, g).error,
            Some(&ma_bits::rules::TRUNCATED),
            "{g}"
        );
    }
    assert_eq!(names(&nodes, "general_profile_compatibility_flag"), 8);
    assert_eq!(names(&nodes, "general_level_idc"), 0);
    assert_eq!(p.unit, Unit::Vps { id: 0 });
    let v = ctx.vps(0).unwrap();
    assert!(!v.complete);
}

#[test]
fn partial_read_is_cut_without_fault() {
    let bytes = sps_bytes(&SpsB::uhd());
    let (p, nodes, ctx) = both(&uhd_ctx(), &bytes[..20], false);
    assert_eq!(p.end, End::Cut);
    assert!(p.faults.is_empty());
    assert!(nodes.iter().all(|n| n.error.is_none()));
    assert!(!ctx.sps(0).unwrap().core_ok);
    let (p, _, _) = both(&uhd_ctx(), &bytes, false);
    assert_eq!(p.end, End::Complete);
}

#[test]
fn scc_extension_leaves_the_sets_without_core() {
    // SPS : l'en-tête de tranche dépend de motion_vector_resolution_control_idc, non lu.
    let mut b = SpsB::uhd();
    b.ext = Some(ExtB {
        scc: true,
        data: vec![true, false, true],
        ..ExtB::default()
    });
    let (p, nodes, c) = both(&uhd_ctx(), &sps_bytes(&b), true);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(p.end, End::Complete);
    assert_eq!(leaf(&nodes, "sps_scc_extension").bit_len, 3);
    let s = c.sps(0).unwrap();
    assert!(!s.core_ok && s.complete);
    // PPS : pps_slice_act_qp_offsets_present_flag, pps_curr_pic_ref_enabled_flag non lus.
    let mut q = PpsB::basic();
    q.ext = Some(PpsExtB {
        range: Some(PpsRangeB::default()),
        scc: true,
        data: vec![true, true],
        ..PpsExtB::default()
    });
    let (p, nodes, c) = both(&uhd_ctx(), &pps_bytes(&q), true);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(leaf(&nodes, "pps_scc_extension").bit_len, 2);
    let q = c.pps(0).unwrap();
    assert!(q.start_ok && !q.core_ok && q.complete);
}

#[test]
fn zero_dimension_gives_no_conformance_window_fault() {
    let mut b = SpsB::uhd();
    b.width = 0;
    b.conf_win = Some([1, 1, 0, 0]);
    let (p, _, _) = both(&uhd_ctx(), &sps_bytes(&b), true);
    let ids: Vec<_> = p.faults.as_slice().iter().map(|f| f.rule.def.id).collect();
    assert_eq!(ids, ["syn-hevc-sps-size"]);
    let mut b = SpsB::uhd();
    b.height = 0;
    b.conf_win = Some([0, 0, 1, 1]);
    let (p, _, _) = both(&uhd_ctx(), &sps_bytes(&b), true);
    let ids: Vec<_> = p.faults.as_slice().iter().map(|f| f.rule.def.id).collect();
    assert_eq!(ids, ["syn-hevc-sps-size"]);
}

#[test]
fn partial_extension_data_runs_to_the_end_of_the_buffer() {
    let mut b = SpsB::uhd();
    b.ext = Some(ExtB {
        four_bits: 1,
        data: vec![true; 40],
        ..ExtB::default()
    });
    let bytes = sps_bytes(&b);
    // Coupe au milieu des données d'extension : le dernier bit à 1 du tampon n'est pas le bit
    // d'arrêt.
    let cut = &bytes[..bytes.len() - 2];
    let (p, nodes, c) = both(&uhd_ctx(), cut, false);
    assert_eq!(p.end, End::Cut);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    let ext = leaf(&nodes, "sps_extension_data_flag");
    assert_eq!(ext.bit_offset + ext.bit_len, 8 * cut.len() as u64);
    assert!(!c.sps(0).unwrap().complete);
    // Unité entière : jusqu'au bit d'arrêt, complète.
    let (p, nodes, _) = both(&uhd_ctx(), &bytes, true);
    assert_eq!(p.end, End::Complete);
    assert_eq!(leaf(&nodes, "sps_extension_data_flag").bit_len, 40);
}

// --- Une fonction par règle (F14 : les deux modes, comparés dans `both`) ------------------

#[test]
fn rule_forbidden_zero_bit() {
    let mut aud = raw_unit(35, 0, 1, &[(3, 1)]);
    aud[0] |= 0x80;
    let (p, ..) = check_rule(
        &Context::new(),
        &aud,
        &rules::FORBIDDEN_ZERO_BIT,
        1,
        "forbidden_zero_bit",
        true,
    );
    assert_eq!(p.unit, Unit::Aud { pic_type: 1 });
}

#[test]
fn rule_temporal_id() {
    let mut b = SpsB::uhd();
    b.tid_plus1 = 2;
    let (p, ..) = check_rule(
        &uhd_ctx(),
        &sps_bytes(&b),
        &rules::TEMPORAL_ID,
        2,
        "nuh_temporal_id_plus1",
        true,
    );
    assert_eq!(p.temporal_id, 1);
    let aud = raw_unit(35, 0, 0, &[(3, 1)]);
    let (p, ..) = check_rule(
        &Context::new(),
        &aud,
        &rules::TEMPORAL_ID,
        0,
        "nuh_temporal_id_plus1",
        true,
    );
    assert_eq!(p.temporal_id, 0);
    for ty in [16, 21, 23, 36, 37] {
        let u = raw_unit(ty, 0, 3, &[]);
        let (p, _, _) = both(&Context::new(), &u, true);
        assert_eq!(p.faults.as_slice()[0].rule, &rules::TEMPORAL_ID, "{ty}");
    }
    // Hors IRAP et jeux de séquence : tout identifiant temporel est permis.
    for ty in [1, 15, 24, 34, 35] {
        let u = raw_unit(ty, 0, 7, &[(3, 0)]);
        let (p, _, _) = both(&Context::new(), &u, true);
        assert!(
            !p.faults
                .as_slice()
                .iter()
                .any(|f| f.rule == &rules::TEMPORAL_ID),
            "{ty}"
        );
        assert_eq!(p.temporal_id, 6);
    }
}

#[test]
fn rule_vps_reserved() {
    let mut b = VpsB::basic();
    b.reserved = 0x1234;
    let (_, _, c) = check_rule(
        &Context::new(),
        &vps_bytes(&b),
        &rules::VPS_RESERVED,
        0x1234,
        "vps_reserved_0xffff_16bits",
        true,
    );
    assert_eq!(rules::VPS_RESERVED.severity, ma_core::Severity::Warning);
    assert!(c.vps(0).unwrap().complete);
}

/// Les trois champs hors plage (§7.4.3.1, §7.4.3.3.2) : une faute une unité au-delà de la
/// borne, aucune à la borne ; la lecture continue.
#[ma_trace::covers("SYN.HEVC.RANGE.01")]
#[test]
fn hevc_range_faults() {
    let vps = |sets: usize, hrds: usize| {
        let mut b = VpsB::basic();
        b.layer_sets = vec![vec![true]; sets];
        b.timing = Some(VpsTimingB {
            ticks: 1,
            scale: 50,
            poc: None,
            hrds: vec![(0, true, HrdB::default()); hrds],
        });
        vps_bytes(&b)
    };
    let pps = |len: usize| {
        let mut b = PpsB::basic();
        b.ext = Some(PpsExtB {
            range: Some(PpsRangeB {
                chroma_list: Some((0, vec![(1, -1); len])),
                ..PpsRangeB::default()
            }),
            ..PpsExtB::default()
        });
        pps_bytes(&b)
    };
    for (at_limit, beyond, rule, value, name) in [
        (
            vps(1023, 0),
            vps(1024, 0),
            &rules::VPS_LAYER_SETS,
            1024,
            "vps_num_layer_sets_minus1",
        ),
        (
            vps(1, 2),
            vps(1, 3),
            &rules::VPS_HRD_COUNT,
            3,
            "vps_num_hrd_parameters",
        ),
        (
            pps(6),
            pps(7),
            &rules::PPS_CHROMA_QP_LIST,
            6,
            "chroma_qp_offset_list_len_minus1",
        ),
    ] {
        let (p, ..) = both(&uhd_ctx(), &at_limit, true);
        assert_eq!(p.end, End::Complete, "{name}");
        assert!(p.faults.is_empty(), "{name} : {:?}", p.faults);
        check_rule(&uhd_ctx(), &beyond, rule, value, name, true);
    }
}

#[test]
fn rule_max_sub_layers() {
    let mut b = VpsB::basic();
    b.max_sub_minus1 = 7;
    let (p, _, c) = check_rule(
        &Context::new(),
        &vps_bytes(&b),
        &rules::MAX_SUB_LAYERS,
        7,
        "vps_max_sub_layers_minus1",
        false,
    );
    assert_eq!(p.unit, Unit::Vps { id: 0 });
    assert!(!c.vps(0).unwrap().complete);
    let mut b = SpsB::uhd();
    b.max_sub_minus1 = 7;
    let (p, _, c) = check_rule(
        &Context::new(),
        &sps_bytes(&b),
        &rules::MAX_SUB_LAYERS,
        7,
        "sps_max_sub_layers_minus1",
        false,
    );
    assert_eq!(p.unit, Unit::Unreadable);
    assert_eq!(c, Context::new());
}

#[test]
fn rule_sps_id() {
    let mut b = SpsB::uhd();
    b.id = 16;
    let (p, _, c) = check_rule(
        &uhd_ctx(),
        &sps_bytes(&b),
        &rules::SPS_ID,
        16,
        "sps_seq_parameter_set_id",
        false,
    );
    assert_eq!(p.unit, Unit::Unreadable);
    assert_eq!(c, uhd_ctx());
}

/// B (ruling) : un SPS peut précéder le VPS qu'il cite (H.265 §7.4.2.4.2 : la présence n'est
/// exigée qu'à l'activation). À la réception, aucune faute ; l'avertissement est posé par le
/// premier segment de l'image qui active le SPS (`tests/slice.rs`).
#[test]
fn rule_sps_vps_missing() {
    assert_eq!(rules::SPS_VPS_MISSING.clause, "H.265 §7.4.2.4.2");
    assert_eq!(rules::SPS_VPS_MISSING.severity, ma_core::Severity::Warning);
    let mut b = SpsB::uhd();
    b.vps_id = 3;
    let (p, _, c) = both(&uhd_ctx(), &sps_bytes(&b), true);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    let s = c.sps(0).unwrap();
    assert_eq!(s.vps_id, 3);
    assert!(s.complete && s.core_ok);
}

#[test]
fn rule_sps_chroma_format() {
    let mut b = SpsB::uhd();
    b.chroma = 4;
    let (_, nodes, c) = check_rule(
        &uhd_ctx(),
        &sps_bytes(&b),
        &rules::SPS_CHROMA_FORMAT,
        4,
        "chroma_format_idc",
        false,
    );
    assert_eq!(leaf(&nodes, "chroma_format_idc").interp, None);
    assert!(!c.sps(0).unwrap().core_ok);
}

#[test]
fn rule_sps_size() {
    let mut b = SpsB::uhd();
    b.width = 3844;
    check_rule(
        &uhd_ctx(),
        &sps_bytes(&b),
        &rules::SPS_SIZE,
        3844,
        "pic_width_in_luma_samples",
        true,
    );
    let mut b = SpsB::uhd();
    b.height = 0;
    let (_, _, c) = check_rule(
        &uhd_ctx(),
        &sps_bytes(&b),
        &rules::SPS_SIZE,
        0,
        "pic_height_in_luma_samples",
        true,
    );
    assert!(c.sps(0).unwrap().core_ok);
    // MinCbSizeY = 16 : 3848 n'en est pas multiple.
    let mut b = SpsB::uhd();
    b.width = 3848;
    b.min_cb_minus3 = 1;
    b.diff_cb = 2;
    check_rule(
        &uhd_ctx(),
        &sps_bytes(&b),
        &rules::SPS_SIZE,
        3848,
        "pic_width_in_luma_samples",
        true,
    );
}

#[test]
fn rule_sps_conf_win() {
    let mut b = SpsB::uhd();
    // SubHeightC = 2 en 4:2:0 : 2 × 1080 = 2160.
    b.conf_win = Some([0, 0, 0, 1080]);
    check_rule(
        &uhd_ctx(),
        &sps_bytes(&b),
        &rules::SPS_CONF_WIN,
        1080,
        "conf_win_bottom_offset",
        true,
    );
    // 4:4:4 : SubWidthC = 1.
    let mut b = SpsB::uhd();
    b.chroma = 3;
    b.conf_win = Some([3000, 840, 0, 0]);
    check_rule(
        &uhd_ctx(),
        &sps_bytes(&b),
        &rules::SPS_CONF_WIN,
        3840,
        "conf_win_bottom_offset",
        true,
    );
    b.conf_win = Some([3000, 839, 0, 0]);
    let (p, _, _) = both(&uhd_ctx(), &sps_bytes(&b), true);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
}

#[test]
fn rule_sps_bit_depth() {
    let mut b = SpsB::uhd();
    b.depth_minus8 = [9, 2];
    let (_, _, c) = check_rule(
        &uhd_ctx(),
        &sps_bytes(&b),
        &rules::SPS_BIT_DEPTH,
        9,
        "bit_depth_luma_minus8",
        true,
    );
    assert_eq!(c.sps(0).unwrap().bit_depth_luma, 17);
    b.depth_minus8 = [2, 12];
    check_rule(
        &uhd_ctx(),
        &sps_bytes(&b),
        &rules::SPS_BIT_DEPTH,
        12,
        "bit_depth_chroma_minus8",
        true,
    );
}

#[test]
fn rule_sps_poc_lsb_bits() {
    let mut b = SpsB::uhd();
    b.lsb_minus4 = 13;
    check_rule(
        &uhd_ctx(),
        &sps_bytes(&b),
        &rules::SPS_POC_LSB_BITS,
        13,
        "log2_max_pic_order_cnt_lsb_minus4",
        false,
    );
}

#[test]
fn rule_sps_ctb_size() {
    let mut b = SpsB::uhd();
    b.diff_cb = 4;
    let (_, _, c) = check_rule(
        &uhd_ctx(),
        &sps_bytes(&b),
        &rules::SPS_CTB_SIZE,
        7,
        "log2_diff_max_min_luma_coding_block_size",
        true,
    );
    assert_eq!(c.sps(0).unwrap().pic_size_in_ctbs(), None);
    b.diff_cb = 0;
    check_rule(
        &uhd_ctx(),
        &sps_bytes(&b),
        &rules::SPS_CTB_SIZE,
        3,
        "log2_diff_max_min_luma_coding_block_size",
        true,
    );
    // MinCbLog2SizeY démesuré : CTB hors plage, pas de contrôle de multiple.
    b.min_cb_minus3 = 40;
    let (p, _, _) = check_rule(
        &uhd_ctx(),
        &sps_bytes(&b),
        &rules::SPS_CTB_SIZE,
        43,
        "log2_diff_max_min_luma_coding_block_size",
        true,
    );
    assert_eq!(p.faults.as_slice().len(), 1);
}

#[test]
fn rule_sps_st_rps_count() {
    let mut b = SpsB::uhd();
    b.st_rps_count = Some(65);
    check_rule(
        &uhd_ctx(),
        &sps_bytes(&b),
        &rules::SPS_ST_RPS_COUNT,
        65,
        "num_short_term_ref_pic_sets",
        false,
    );
}

#[test]
fn rule_st_rps() {
    let mut b = SpsB::uhd();
    b.st_rps = vec![RpsB::Explicit {
        neg: vec![(0, true); 17],
        pos: vec![],
    }];
    let (_, _, c) = check_rule(
        &uhd_ctx(),
        &sps_bytes(&b),
        &rules::ST_RPS,
        17,
        "num_negative_pics",
        false,
    );
    assert!(!c.sps(0).unwrap().core_ok);
    b.st_rps = vec![RpsB::Explicit {
        neg: vec![(0, true); 10],
        pos: vec![(0, true); 7],
    }];
    check_rule(
        &uhd_ctx(),
        &sps_bytes(&b),
        &rules::ST_RPS,
        7,
        "num_positive_pics",
        false,
    );
    // Jeu prédit de 17 images : 16 du jeu de référence, plus deltaRps.
    b.st_rps = vec![
        RpsB::Explicit {
            neg: vec![(0, true); 8],
            pos: vec![(0, true); 8],
        },
        RpsB::Predicted {
            delta_idx_minus1: 0,
            sign: false,
            abs_minus1: 99,
            flags: vec![(true, true); 17],
        },
    ];
    check_rule(
        &uhd_ctx(),
        &sps_bytes(&b),
        &rules::ST_RPS,
        17,
        "used_by_curr_pic_flag",
        false,
    );
}

#[test]
fn rule_sps_lt_count() {
    let mut b = SpsB::uhd();
    b.lt = Some(vec![]);
    b.lt_count = Some(33);
    check_rule(
        &uhd_ctx(),
        &sps_bytes(&b),
        &rules::SPS_LT_COUNT,
        33,
        "num_long_term_ref_pics_sps",
        false,
    );
}

#[test]
fn rule_vui_timing() {
    let mut b = SpsB::uhd();
    b.vui = Some(VuiB {
        timing: Some(TimingB {
            ticks: 0,
            scale: 50,
            poc: None,
            hrd: None,
        }),
        ..VuiB::default()
    });
    let (_, nodes, _) = check_rule(
        &uhd_ctx(),
        &sps_bytes(&b),
        &rules::VUI_TIMING,
        0,
        "vui_num_units_in_tick",
        true,
    );
    assert_eq!(leaf(&nodes, "vui_time_scale").interp, None);
    b.vui = Some(VuiB {
        timing: Some(TimingB {
            ticks: 1,
            scale: 0,
            poc: None,
            hrd: None,
        }),
        ..VuiB::default()
    });
    check_rule(
        &uhd_ctx(),
        &sps_bytes(&b),
        &rules::VUI_TIMING,
        0,
        "vui_time_scale",
        true,
    );
}

#[test]
fn rule_hrd_cpb_cnt() {
    let mut b = SpsB::uhd();
    b.vui = Some(VuiB {
        timing: Some(TimingB {
            ticks: 1,
            scale: 50,
            poc: None,
            hrd: Some(HrdB {
                nal: true,
                layers: vec![LayerB {
                    cpb_cnt_minus1: 32,
                    ..LayerB::default()
                }],
                ..HrdB::default()
            }),
        }),
        ..VuiB::default()
    });
    let (_, _, c) = check_rule(
        &uhd_ctx(),
        &sps_bytes(&b),
        &rules::HRD_CPB_CNT,
        32,
        "cpb_cnt_minus1",
        false,
    );
    let s = c.sps(0).unwrap();
    // Le VUI coupé reste attaché ; le cœur du SPS est lu.
    assert!(s.core_ok && !s.complete);
    assert!(s.vui.as_ref().unwrap().timing.is_some());
}

#[test]
fn rule_pps_id() {
    let mut b = PpsB::basic();
    b.id = 64;
    let (p, _, c) = check_rule(
        &uhd_ctx(),
        &pps_bytes(&b),
        &rules::PPS_ID,
        64,
        "pps_pic_parameter_set_id",
        false,
    );
    assert_eq!(p.unit, Unit::Unreadable);
    assert_eq!(c, uhd_ctx());
}

/// B (ruling) : un PPS peut précéder le SPS qu'il cite (H.265 §7.4.2.4.2). À la réception,
/// aucune faute : la syntaxe du PPS n'en dépend pas, il est lu en entier, sans les contrôles qui
/// ont besoin du SPS ; la faute est posée par le segment qui active le PPS (`tests/slice.rs`).
#[test]
fn rule_pps_sps_missing() {
    assert_eq!(rules::PPS_SPS_MISSING.clause, "H.265 §7.4.2.4.2");
    let mut b = PpsB::basic();
    // Sans SPS : pas de borne basse de QP, pas de contrôle des tiles ni du niveau de fusion.
    b.init_qp = -60;
    b.pml = 9;
    b.tiles = Some(TilesB {
        cols_minus1: 500,
        rows_minus1: 0,
        explicit: None,
        lf_across: false,
    });
    for sps_id in [5u8, 16] {
        b.sps_id = u32::from(sps_id);
        let (p, _, c) = both(&uhd_ctx(), &pps_bytes(&b), true);
        assert!(p.faults.is_empty(), "{sps_id} : {:?}", p.faults);
        assert_eq!(p.end, End::Complete);
        assert_eq!(p.unit, Unit::Pps { id: 0, sps_id });
        let q = c.pps(0).unwrap();
        assert!(q.core_ok && q.complete);
    }
    // Un SPS rangé sans son cœur compte comme présent, sans contrôles qui en dépendent.
    let mut s = SpsB::uhd();
    s.lsb_minus4 = 13;
    let ctx = with(&[sps_bytes(&s)]);
    b.sps_id = 0;
    let (p, _, _) = both(&ctx, &pps_bytes(&b), true);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
}

#[test]
fn rule_pps_ref_idx() {
    let mut b = PpsB::basic();
    b.ref_idx = [1, 15];
    let (_, _, c) = check_rule(
        &uhd_ctx(),
        &pps_bytes(&b),
        &rules::PPS_REF_IDX,
        15,
        "num_ref_idx_l1_default_active_minus1",
        true,
    );
    assert_eq!(c.pps(0).unwrap().num_ref_idx_default, [2, 16]);
}

#[test]
fn rule_pps_qp() {
    // 10 bits : QpBdOffsetY = 12, borne basse −38.
    let mut b = PpsB::basic();
    b.init_qp = -39;
    check_rule(
        &uhd_ctx(),
        &pps_bytes(&b),
        &rules::PPS_QP,
        -39,
        "init_qp_minus26",
        true,
    );
    b.init_qp = -38;
    let (p, _, _) = both(&uhd_ctx(), &pps_bytes(&b), true);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    b.init_qp = 26;
    check_rule(
        &uhd_ctx(),
        &pps_bytes(&b),
        &rules::PPS_QP,
        26,
        "init_qp_minus26",
        true,
    );
    let mut b = PpsB::basic();
    b.cb_cr = [0, -13];
    check_rule(
        &uhd_ctx(),
        &pps_bytes(&b),
        &rules::PPS_QP,
        -13,
        "pps_cr_qp_offset",
        true,
    );
    // Sans SPS, les décalages de chrominance et la borne haute restent contrôlés.
    b.cb_cr = [13, 0];
    let (p, _, _) = both(&Context::new(), &pps_bytes(&b), true);
    assert!(
        p.faults
            .as_slice()
            .iter()
            .any(|f| f.rule == &rules::PPS_QP && f.value == 13)
    );
}

#[test]
fn rule_pps_tiles() {
    let ctx = with(&[vps_bytes(&VpsB::basic()), sps_bytes(&hd())]);
    let mut b = PpsB::basic();
    b.tiles = Some(TilesB {
        cols_minus1: 30,
        rows_minus1: 0,
        explicit: None,
        lf_across: false,
    });
    let (_, _, c) = check_rule(
        &ctx,
        &pps_bytes(&b),
        &rules::PPS_TILES,
        30,
        "num_tile_columns_minus1",
        false,
    );
    assert!(!c.pps(0).unwrap().core_ok);
    b.tiles = Some(TilesB {
        cols_minus1: 0,
        rows_minus1: 17,
        explicit: None,
        lf_across: false,
    });
    check_rule(
        &ctx,
        &pps_bytes(&b),
        &rules::PPS_TILES,
        17,
        "num_tile_rows_minus1",
        false,
    );
    // Largeurs explicites : 20 + 10 = 30 CTB, plus rien pour la dernière colonne.
    b.tiles = Some(TilesB {
        cols_minus1: 2,
        rows_minus1: 1,
        explicit: Some((vec![19, 9], vec![3])),
        lf_across: false,
    });
    check_rule(
        &ctx,
        &pps_bytes(&b),
        &rules::PPS_TILES,
        30,
        "column_width_minus1",
        false,
    );
    b.tiles = Some(TilesB {
        cols_minus1: 1,
        rows_minus1: 1,
        explicit: Some((vec![5], vec![16])),
        lf_across: false,
    });
    check_rule(
        &ctx,
        &pps_bytes(&b),
        &rules::PPS_TILES,
        17,
        "row_height_minus1",
        false,
    );
}

#[test]
fn rule_pps_parallel_merge() {
    let mut b = PpsB::basic();
    b.pml = 5;
    check_rule(
        &uhd_ctx(),
        &pps_bytes(&b),
        &rules::PPS_PARALLEL_MERGE,
        5,
        "log2_parallel_merge_level_minus2",
        true,
    );
    b.pml = 4;
    let (p, _, _) = both(&uhd_ctx(), &pps_bytes(&b), true);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
}

// --- Propriétés ---------------------------------------------------------------------------

fn hrd_strategy() -> impl Strategy<Value = HrdB> {
    (
        any::<bool>(),
        any::<bool>(),
        proptest::option::of((any::<u8>(), 0u8..32, any::<bool>(), 0u8..32)),
        proptest::array::uniform3(0u8..16),
        proptest::array::uniform3(0u8..32),
        proptest::collection::vec(
            (
                any::<bool>(),
                any::<bool>(),
                0u32..8,
                any::<bool>(),
                0u32..4,
            )
                .prop_map(|(g, c, e, l, n)| LayerB {
                    fixed_general: g,
                    fixed_cvs: c,
                    elemental: e,
                    low_delay: l,
                    cpb_cnt_minus1: n,
                    ..LayerB::default()
                }),
            0..3,
        ),
    )
        .prop_map(|(nal, vcl, sub_pic, scales, lengths, layers)| HrdB {
            nal,
            vcl,
            sub_pic,
            scales,
            lengths_minus1: lengths,
            layers,
        })
}

fn vui_strategy() -> impl Strategy<Value = VuiB> {
    (
        proptest::option::of((
            prop_oneof![0u8..=16, Just(255u8)],
            (any::<u16>(), any::<u16>()),
        )),
        proptest::option::of(any::<bool>()),
        proptest::option::of((
            0u8..8,
            any::<bool>(),
            proptest::option::of(any::<[u8; 3]>()),
        )),
        proptest::option::of((0u32..6, 0u32..6)),
        proptest::array::uniform3(any::<bool>()),
        proptest::option::of(proptest::array::uniform4(0u32..8)),
        proptest::option::of((
            1u32..,
            1u32..,
            proptest::option::of(0u32..100),
            proptest::option::of(hrd_strategy()),
        )),
        proptest::option::of(proptest::array::uniform5(0u32..20)),
    )
        .prop_map(
            |(aspect, overscan, signal, chroma_loc, f, display, timing, restriction)| VuiB {
                aspect,
                overscan,
                signal,
                chroma_loc,
                neutral: f[0],
                field_seq: f[1],
                frame_field: f[2],
                display,
                timing: timing.map(|(ticks, scale, poc, hrd)| TimingB {
                    ticks,
                    scale,
                    poc,
                    hrd,
                }),
                restriction,
            },
        )
}

fn rps_strategy() -> impl Strategy<Value = Vec<RpsB>> {
    (
        proptest::collection::vec(
            (
                proptest::collection::vec((0u32..40, any::<bool>()), 0..6),
                proptest::collection::vec((0u32..40, any::<bool>()), 0..6),
            ),
            0..4,
        ),
        proptest::option::of((any::<bool>(), 0u32..8, any::<[bool; 16]>())),
    )
        .prop_map(|(explicit, pred)| {
            let mut sets: Vec<RpsB> = explicit
                .iter()
                .map(|(neg, pos)| RpsB::Explicit {
                    neg: neg.clone(),
                    pos: pos.clone(),
                })
                .collect();
            if let (Some((sign, abs, flags)), Some((neg, pos))) = (pred, explicit.last()) {
                let n = neg.len() + pos.len() + 1;
                sets.push(RpsB::Predicted {
                    delta_idx_minus1: 0,
                    sign,
                    abs_minus1: abs,
                    flags: flags[..n].iter().map(|&f| (f, !f)).collect(),
                });
            }
            sets
        })
}

fn ptl_strategy() -> impl Strategy<Value = PtlB> {
    (
        any::<bool>(),
        prop_oneof![Just(1u8), Just(2), Just(3), Just(4), Just(5), Just(9)],
        any::<u32>(),
        any::<[bool; 4]>(),
        any::<u16>(),
        30u8..=186,
        proptest::collection::vec(
            (
                proptest::option::of((0u8..12, any::<u32>())),
                proptest::option::of(any::<u8>()),
            )
                .prop_map(|(profile, level)| SubB { profile, level }),
            0..6,
        ),
    )
        .prop_map(|(tier, idc, compat, flags, c, level, sub)| PtlB {
            tier,
            idc,
            compat,
            flags,
            constraint: u64::from(c) << 27,
            inbld: false,
            level,
            sub,
        })
}

prop_compose! {
    fn sps_strategy()(
        (max_sub, ptl, id, chroma, sep) in (0u8..=6, ptl_strategy(), 0u32..16, 0u32..4, any::<bool>()),
        (min_cb, ctb, wc, hc, win) in (
            0u32..=1, 4u32..=6, 4u32..40, 3u32..30, proptest::option::of(proptest::array::uniform4(0u32..3)),
        ),
        (depth, lsb, ord, tb) in (
            proptest::array::uniform2(0u32..=8), 0u32..=12, any::<bool>(), proptest::array::uniform4(0u32..4),
        ),
        (scaling, amp, sao, pcm) in (
            proptest::option::of(proptest::option::of(Just(()))), any::<bool>(), any::<bool>(),
            proptest::option::of((proptest::array::uniform2(0u8..16), proptest::array::uniform2(0u32..3), any::<bool>())),
        ),
        (st_rps, lt, tmvp, vui, ext) in (
            rps_strategy(),
            proptest::option::of(proptest::collection::vec((any::<u64>(), any::<bool>()), 0..4)),
            any::<bool>(),
            proptest::option::of(vui_strategy()),
            proptest::option::of((proptest::option::of(any::<[bool; 9]>()), 0u8..16,
                proptest::collection::vec(any::<bool>(), 0..12))),
        ),
    ) -> SpsB {
        let cb = 8 << min_cb;
        SpsB {
            tid_plus1: 1,
            vps_id: 0,
            max_sub_minus1: max_sub,
            ptl,
            id,
            chroma,
            separate: sep && chroma == 3,
            width: wc * cb,
            height: hc * cb,
            conf_win: win,
            depth_minus8: depth,
            lsb_minus4: lsb,
            ordering_all: ord,
            ordering: vec![[4, 2, 5]; 7],
            min_cb_minus3: min_cb,
            diff_cb: ctb - 3 - min_cb,
            tb,
            scaling: scaling.map(|d| d.map(|()| scaling_lists())),
            amp,
            sao,
            pcm,
            st_rps,
            st_rps_count: None,
            lt: lt.map(|v| v.into_iter().map(|(l, u)| (l & ((1 << (lsb + 4)) - 1), u)).collect()),
            lt_count: None,
            tmvp,
            strong: true,
            vui,
            ext: ext.map(|(range, four_bits, data)| ExtB {
                range,
                multilayer: false,
                scc: false,
                four_bits,
                data: if four_bits == 0 { Vec::new() } else { data },
            }),
        }
    }
}

prop_compose! {
    /// PPS valide pour un SPS d'au moins 4 × 3 CTB.
    fn pps_strategy()(
        (id, dep, output, extra, ref_idx, qp) in (
            0u32..64, any::<bool>(), any::<bool>(), 0u8..8, proptest::array::uniform2(0u32..15),
            (-26i32..=25, -12i32..=12, -12i32..=12),
        ),
        (flags, cu_qp, tiles, deblock) in (
            any::<[bool; 10]>(),
            proptest::option::of(0u32..4),
            proptest::option::of((0u32..4, 0u32..3, any::<bool>(), any::<bool>())),
            proptest::option::of((any::<bool>(), proptest::option::of((-6i32..=6, -6i32..=6)))),
        ),
        (scaling, pml, ext) in (
            any::<bool>(), 0u32..=2,
            proptest::option::of((
                proptest::option::of((0u32..4, any::<bool>(),
                    proptest::option::of((0u32..4, proptest::collection::vec((-12i32..=12, -12i32..=12), 1..6))),
                    proptest::array::uniform2(0u32..4))),
                0u8..16,
                proptest::collection::vec(any::<bool>(), 0..12),
            )),
        ),
    ) -> PpsB {
        PpsB {
            id,
            sps_id: 0,
            dep,
            output,
            extra_bits: extra,
            sdh: flags[0],
            cabac_init: flags[1],
            ref_idx,
            init_qp: qp.0,
            cip: flags[2],
            transform_skip: flags[3],
            cu_qp,
            cb_cr: [qp.1, qp.2],
            slice_chroma: flags[4],
            wp: flags[5],
            wbp: flags[6],
            tqb: flags[7],
            tiles: tiles.map(|(c, r, explicit, lf)| TilesB {
                cols_minus1: c,
                rows_minus1: r,
                explicit: explicit.then(|| (vec![0; c as usize], vec![0; r as usize])),
                lf_across: lf,
            }),
            ecs: flags[8],
            lf_slices: flags[9],
            deblock,
            scaling: scaling.then(scaling_lists),
            lists_mod: flags[0] ^ flags[1],
            pml,
            sshe: flags[2] ^ flags[3],
            ext: ext.map(|(range, four_bits, data)| PpsExtB {
                range: range.map(|(ts, ccp, chroma_list, sao)| PpsRangeB {
                    log2_ts_minus2: ts,
                    ccp,
                    chroma_list,
                    sao,
                }),
                multilayer: false,
                scc: false,
                four_bits,
                data: if four_bits == 0 { Vec::new() } else { data },
            }),
        }
    }
}

prop_compose! {
    fn vps_strategy()(
        (max_sub, reserved_ok, ptl) in (0u8..=6, Just(true), ptl_strategy()),
        (ord, max_layer_id, sets) in (any::<bool>(), 0u8..4, 0usize..3),
        timing in proptest::option::of((1u32.., 1u32.., proptest::option::of(0u32..9),
            proptest::collection::vec((0u32..3, any::<bool>(), hrd_strategy()), 0..3))),
        ext in proptest::option::of(proptest::collection::vec(any::<bool>(), 0..12)),
    ) -> VpsB {
        VpsB {
            tid_plus1: 1,
            id: max_layer_id,
            max_layers_minus1: 0,
            max_sub_minus1: max_sub,
            reserved: if reserved_ok { 0xFFFF } else { 0 },
            ptl,
            ordering_all: ord,
            ordering: vec![[4, 2, 5]; 7],
            max_layer_id,
            layer_sets: vec![vec![true; usize::from(max_layer_id) + 1]; sets],
            timing: timing.map(|(ticks, scale, poc, mut hrds)| {
                // vps_num_hrd_parameters ≤ vps_num_layer_sets_minus1 + 1.
                hrds.truncate(sets + 1);
                // cprms_present_flag = 0 : les paramètres communs sont ceux du précédent.
                for i in 1..hrds.len() {
                    if !hrds[i].1 {
                        let prev = hrds[i - 1].2.clone();
                        let h = &mut hrds[i].2;
                        (h.nal, h.vcl, h.sub_pic) = (prev.nal, prev.vcl, prev.sub_pic);
                    }
                }
                VpsTimingB { ticks, scale, poc, hrds }
            }),
            ext,
        }
    }
}

/// Lit `bytes` (non échappés) depuis leur forme échappée et vérifie l'arbre complet.
fn check_whole_tree(ctx: &mut Context, bytes: &[u8]) {
    let stream = escape(bytes);
    let r = rbsp(&stream);
    assert_eq!(r.data, bytes);
    let mut t = TreeRecorder::default();
    let p = ctx.parse(&r.data, true, &mut t);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(p.end, End::Complete);
    let tree = UnitTree::from_parts(t, &p.faults, p.end, Some(&r), stream.len());
    assert_eq!(tree.leaf_bits(), 8 * bytes.len() as u64);
    assert_eq!(tree.stream_len as usize, stream.len());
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

/// SPS, PPS et VPS valides et cohérents.
fn sets_strategy() -> impl Strategy<Value = (VpsB, SpsB, PpsB)> {
    (vps_strategy(), sps_strategy(), pps_strategy()).prop_map(|(v, mut s, mut p)| {
        s.vps_id = v.id;
        p.sps_id = s.id;
        // Le PPS se lit avec un SPS d'au moins 4 × 3 CTB de 64 au plus.
        s.width = s.width.max(256);
        s.height = s.height.max(192);
        (v, s, p)
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[ma_trace::covers("SYN.TREE.02")]
    #[test]
    fn leaf_lengths_sum_to_the_unescaped_unit((v, s, p) in sets_strategy()) {
        let mut ctx = Context::new();
        check_whole_tree(&mut ctx, &vps_bytes(&v));
        check_whole_tree(&mut ctx, &sps_bytes(&s));
        check_whole_tree(&mut ctx, &pps_bytes(&p));
    }

    #[test]
    fn fast_and_tree_agree(
        (v, s, p) in sets_strategy(),
        flips in proptest::collection::vec((0usize..9, any::<usize>()), 0..=8),
        cut in proptest::option::of((0usize..9, any::<usize>())),
        whole in any::<bool>(),
    ) {
        let p_slice = SliceB {
            rps: Some(RpsB::Explicit { neg: vec![(0, true)], pos: vec![] }),
            ..SliceB::trail(1)
        };
        let mut sei = Vec::new();
        sei_message(&mut sei, 6, &[0xA0]);
        sei_message(&mut sei, 136, &[0x60, 0x40, 0x00, 0x4C, 0x20, 0x80]);
        sei_message(&mut sei, 5, &[7; 18]);
        let mut units = vec![
            vps_bytes(&v),
            sps_bytes(&s),
            pps_bytes(&p),
            raw_unit(35, 0, 1, &[(3, 1)]),
            slice_bytes(&s, &p, &SliceB { pps_id: p.id, ..SliceB::idr() }),
            slice_bytes(&s, &p, &SliceB { pps_id: p.id, ..p_slice }),
            sei_unit(39, &sei),
            raw_unit(38, 0, 1, &[(8, 0xFF)]),
            raw_unit(36, 0, 1, &[]),
        ];
        mutate(&mut units, &flips, cut);
        let mut cf = Context::new();
        let mut ct = Context::new();
        cf.set_sei_sps(Some(0));
        ct.set_sei_sps(Some(0));
        for u in &units {
            let pf = cf.parse(u, whole, &mut Fast);
            let mut t = TreeRecorder::default();
            let pt = ct.parse(u, whole, &mut t);
            prop_assert_eq!(&pf, &pt);
            prop_assert_eq!(&cf, &ct);
            for f in pf.faults.as_slice() {
                prop_assert!(t.nodes.iter().any(|n| n.error.is_some_and(|e| e == f.rule)
                    || f.rule == &ma_bits::rules::TRUNCATED
                    || f.rule == &ma_bits::rules::EXP_GOLOMB));
            }
        }
    }

    #[ma_trace::covers("SYN.ROBUST.01")]
    #[test]
    fn parse_never_panics(
        head in prop_oneof![
            Just(0x40u8), Just(0x42), Just(0x44), Just(0x46), Just(0x48), Just(0x4C), Just(0x26),
            Just(0x02), Just(0x2A), Just(0x4E), Just(0x50), any::<u8>()
        ],
        rest in proptest::collection::vec(any::<u8>(), 0..160),
        whole in any::<bool>(),
    ) {
        // SPS à VUI et HRD de sous-images (SEI de temps détaillées), PPS à tiles, WPP,
        // segments dépendants, pondération et listes modifiées.
        let mut sps = SpsB::uhd();
        sps.lt = Some(vec![(1, true), (2, false), (3, true)]);
        sps.vui = Some(VuiB {
            frame_field: true,
            timing: Some(TimingB {
                ticks: 1,
                scale: 50,
                poc: None,
                hrd: Some(HrdB {
                    nal: true,
                    vcl: true,
                    sub_pic: Some((1, 2, true, 3)),
                    layers: vec![LayerB { cpb_cnt_minus1: 2, ..LayerB::default() }],
                    ..HrdB::default()
                }),
            }),
            ..VuiB::default()
        });
        let pps = PpsB {
            dep: true,
            output: true,
            extra_bits: 2,
            wp: true,
            wbp: true,
            lists_mod: true,
            sshe: true,
            ecs: true,
            deblock: Some((true, None)),
            tiles: Some(TilesB { cols_minus1: 1, rows_minus1: 1, explicit: None, lf_across: true }),
            ..PpsB::basic()
        };
        let mut ctx = with(&[vps_bytes(&VpsB::basic()), sps_bytes(&sps), pps_bytes(&pps)]);
        ctx.set_sei_sps(Some(0));
        let mut nal = vec![head, 0x01];
        nal.extend(rest);
        let _ = ctx.parse(&nal, whole, &mut Fast);
        let _ = ctx.parse(&nal, whole, &mut TreeRecorder::default());
        // PPS fautif gardé `core_ok` (41 et 33 images actives par défaut), pondéré : une
        // tranche P ou B ne doit pas paniquer (décalages de masque).
        let mut hostile = with(&[vps_bytes(&VpsB::basic()), sps_bytes(&sps)]);
        hostile.parse(&pps_bytes(&PpsB { ref_idx: [40, 32], ..pps.clone() }), true, &mut Fast);
        for ty in [0x02, 0x00] {
            let mut u = nal.clone();
            u[0] = ty;
            let _ = hostile.parse(&u, whole, &mut Fast);
            let _ = hostile.parse(&u, whole, &mut TreeRecorder::default());
        }
        let slice = slice_bytes(&sps, &pps, &SliceB { rps_idx: 0, ..SliceB::trail(1) });
        let _ = hostile.parse(&slice, true, &mut Fast);
        for ty in [0x40, 0x42, 0x44, 0x02, 0x26, 0x4E, 0x50] {
            let mut u = nal.clone();
            u[0] = ty;
            let _ = ctx.parse(&u, whole, &mut TreeRecorder::default());
        }
    }
}

#[test]
fn catalog_is_complete() {
    let locales = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
    let issues = ma_testkit::check_catalog(crate::MESSAGES, &locales);
    assert!(issues.is_empty(), "{issues:?}");
    assert_eq!(rules::ALL.len(), crate::MESSAGES.len());
    assert_eq!(rules::ALL.len(), 39);
    for (r, d) in rules::ALL.iter().zip(crate::MESSAGES) {
        assert_eq!(&r.def, d);
        assert_eq!(d.params, ["clause", "value"]);
        assert!(r.clause.starts_with("H.265 §"), "{}", r.clause);
        assert!(d.id.starts_with("syn-hevc-"), "{}", d.id);
    }
    let ids: std::collections::BTreeSet<_> = crate::MESSAGES.iter().map(|d| d.id).collect();
    assert_eq!(ids.len(), crate::MESSAGES.len());
    assert_eq!(crate::SUB_FAMILY, "hevc");
}

#[test]
fn recorder_is_generic_and_sei_sps_is_kept() {
    fn takes<R: Recorder>(c: &mut Context, r: &mut R) -> Parsed {
        c.parse(&[0x46, 0x01, 0x50], true, r)
    }
    let mut c = Context::new();
    assert_eq!(takes(&mut c, &mut Fast).unit, Unit::Aud { pic_type: 2 });
    c.set_sei_sps(Some(3));
    assert_eq!(c.sei_sps(), Some(3));
    assert!(c.vps(16).is_none() && c.sps(16).is_none() && c.pps(64).is_none());
}
