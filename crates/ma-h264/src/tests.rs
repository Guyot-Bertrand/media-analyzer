//! Tests de la lecture H.264 : unités fabriquées avec `BitWriter`, règles, modes rapide et
//! détaillé, robustesse.

#![allow(clippy::many_single_char_names)] // fabriques de bits : w, b, s, p…

use crate::{Context, Hrd, Parsed, PocParams, Restriction, Timing, Unit, rules};
use ma_bits::{
    BitWriter, End, Fast, Recorder, Rule, SyntaxNode, TreeRecorder, UnitTree, Value, escape, rbsp,
};
use ma_core::facts::HrdRate;
use ma_core::{Interp, Label};
use proptest::prelude::*;

mod sei;
mod slice;

// --- Fabrication des unités -------------------------------------------------------------

/// Paramètres HRD écrits tels quels (valeurs « moins 1 » de la syntaxe).
#[derive(Debug, Clone)]
struct HrdB {
    cpb_cnt_minus1: u32,
    /// `bit_rate_scale`, `cpb_size_scale`.
    scales: [u8; 2],
    /// `bit_rate_value_minus1`, `cpb_size_value_minus1`, `cbr_flag` ; au-delà : 1000 + i,
    /// 2000 + i, i impair.
    rates: Vec<(u32, u32, bool)>,
    lengths_minus1: [u64; 3],
    time_offset_length: u64,
}

impl Default for HrdB {
    fn default() -> Self {
        Self {
            cpb_cnt_minus1: 0,
            scales: [1, 2],
            rates: vec![],
            lengths_minus1: [23, 23, 23],
            time_offset_length: 24,
        }
    }
}

#[derive(Debug, Clone, Default)]
struct VuiB {
    /// `aspect_ratio_idc`, et `sar_width`/`sar_height` pour 255.
    aspect: Option<(u8, (u16, u16))>,
    overscan: Option<bool>,
    /// `video_format`, `video_full_range_flag`, description de couleur.
    signal: Option<(u8, bool, Option<[u8; 3]>)>,
    chroma_loc: Option<(u32, u32)>,
    timing: Option<(u32, u32, bool)>,
    nal_hrd: Option<HrdB>,
    vcl_hrd: Option<HrdB>,
    pic_struct: bool,
    /// Écrit seulement avec un HRD.
    low_delay_hrd: bool,
    restriction: Option<[u32; 6]>,
}

/// Liste de mise à l'échelle : différences proposées ; seules celles que la syntaxe lit sont
/// écrites.
type ListB = Vec<i32>;

/// `transform_8x8_mode_flag`, listes, `second_chroma_qp_index_offset`.
type PpsExtB = (bool, Option<Vec<Option<ListB>>>, i32);

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone)]
struct SpsB {
    ref_idc: u8,
    profile_idc: u8,
    flags: u8,
    level_idc: u8,
    id: u32,
    chroma: u32,
    separate: bool,
    depth_minus8: (u32, u32),
    scaling: Option<Vec<Option<ListB>>>,
    log2_fn_minus4: u32,
    poc_type: u32,
    lsb_minus4: u32,
    t1: (bool, i32, i32),
    cycle: Vec<i32>,
    /// Remplace `num_ref_frames_in_pic_order_cnt_cycle` (les décalages écrits restent `cycle`).
    cycle_count: Option<u32>,
    ref_frames: u32,
    w_minus1: u32,
    h_minus1: u32,
    frame_mbs_only: bool,
    mbaff: bool,
    crop: Option<[u32; 4]>,
    vui: Option<VuiB>,
}

/// SPS High, niveau 4.0, 1280×720, POC de type 0.
fn high() -> SpsB {
    SpsB {
        ref_idc: 3,
        profile_idc: 100,
        flags: 0,
        level_idc: 40,
        id: 0,
        chroma: 1,
        separate: false,
        depth_minus8: (0, 0),
        scaling: None,
        log2_fn_minus4: 0,
        poc_type: 0,
        lsb_minus4: 2,
        t1: (false, 0, 0),
        cycle: vec![],
        cycle_count: None,
        ref_frames: 4,
        w_minus1: 79,
        h_minus1: 44,
        frame_mbs_only: true,
        mbaff: false,
        crop: None,
        vui: None,
    }
}

const HIGH_PROFILES: [u8; 13] = [100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135];

fn write_list(w: &mut BitWriter, deltas: &[i32], size: usize) {
    let (mut last, mut next) = (8i32, 8i32);
    for j in 0..size {
        if next != 0 {
            let d = deltas.get(j).copied().unwrap_or(0);
            w.se(d);
            next = (last + d + 256).rem_euclid(256);
        }
        if next != 0 {
            last = next;
        }
    }
}

fn write_lists(w: &mut BitWriter, lists: &[Option<ListB>], count: usize) {
    for i in 0..count {
        match lists.get(i).cloned().flatten() {
            Some(l) => {
                w.u(1, 1);
                write_list(w, &l, if i < 6 { 16 } else { 64 });
            }
            None => w.u(1, 0),
        }
    }
}

fn write_hrd(w: &mut BitWriter, h: &HrdB) {
    w.ue(h.cpb_cnt_minus1);
    for s in h.scales {
        w.u(4, u64::from(s));
    }
    for i in 0..=h.cpb_cnt_minus1.min(32) {
        let (rate, size, cbr) =
            h.rates
                .get(i as usize)
                .copied()
                .unwrap_or((1000 + i, 2000 + i, i % 2 == 1));
        w.ue(rate);
        w.ue(size);
        w.u(1, u64::from(cbr));
    }
    for l in h.lengths_minus1 {
        w.u(5, l);
    }
    w.u(5, h.time_offset_length);
}

fn write_vui(w: &mut BitWriter, v: &VuiB) {
    w.u(1, u64::from(v.aspect.is_some()));
    if let Some((idc, (sw, sh))) = v.aspect {
        w.u(8, u64::from(idc));
        if idc == 255 {
            w.u(16, u64::from(sw));
            w.u(16, u64::from(sh));
        }
    }
    w.u(1, u64::from(v.overscan.is_some()));
    if let Some(o) = v.overscan {
        w.u(1, u64::from(o));
    }
    w.u(1, u64::from(v.signal.is_some()));
    if let Some((fmt, full, desc)) = v.signal {
        w.u(3, u64::from(fmt));
        w.u(1, u64::from(full));
        w.u(1, u64::from(desc.is_some()));
        for c in desc
            .unwrap_or_default()
            .iter()
            .take(3 * usize::from(desc.is_some()))
        {
            w.u(8, u64::from(*c));
        }
    }
    w.u(1, u64::from(v.chroma_loc.is_some()));
    if let Some((t, b)) = v.chroma_loc {
        w.ue(t);
        w.ue(b);
    }
    w.u(1, u64::from(v.timing.is_some()));
    if let Some((n, s, f)) = v.timing {
        w.u(32, u64::from(n));
        w.u(32, u64::from(s));
        w.u(1, u64::from(f));
    }
    for h in [&v.nal_hrd, &v.vcl_hrd] {
        w.u(1, u64::from(h.is_some()));
        if let Some(h) = h {
            write_hrd(w, h);
        }
    }
    if v.nal_hrd.is_some() || v.vcl_hrd.is_some() {
        w.u(1, u64::from(v.low_delay_hrd));
    }
    w.u(1, u64::from(v.pic_struct));
    w.u(1, u64::from(v.restriction.is_some()));
    if let Some(r) = v.restriction {
        w.u(1, 1);
        for x in r {
            w.ue(x);
        }
    }
}

/// SPS sans échappement, en-tête de NAL compris, `rbsp_trailing_bits` compris.
fn sps_bytes(b: &SpsB) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(8, u64::from(b.ref_idc) << 5 | 7);
    w.u(8, u64::from(b.profile_idc));
    w.u(8, u64::from(b.flags));
    w.u(8, u64::from(b.level_idc));
    w.ue(b.id);
    if HIGH_PROFILES.contains(&b.profile_idc) {
        w.ue(b.chroma);
        if b.chroma == 3 {
            w.u(1, u64::from(b.separate));
        }
        w.ue(b.depth_minus8.0);
        w.ue(b.depth_minus8.1);
        w.u(1, 0);
        w.u(1, u64::from(b.scaling.is_some()));
        if let Some(l) = &b.scaling {
            write_lists(&mut w, l, if b.chroma == 3 { 12 } else { 8 });
        }
    }
    w.ue(b.log2_fn_minus4);
    w.ue(b.poc_type);
    match b.poc_type {
        0 => w.ue(b.lsb_minus4),
        1 => {
            w.u(1, u64::from(b.t1.0));
            w.se(b.t1.1);
            w.se(b.t1.2);
            w.ue(b
                .cycle_count
                .unwrap_or(u32::try_from(b.cycle.len()).unwrap()));
            for &c in &b.cycle {
                w.se(c);
            }
        }
        _ => {}
    }
    w.ue(b.ref_frames);
    w.u(1, 0);
    w.ue(b.w_minus1);
    w.ue(b.h_minus1);
    w.u(1, u64::from(b.frame_mbs_only));
    if !b.frame_mbs_only {
        w.u(1, u64::from(b.mbaff));
    }
    w.u(1, 1);
    w.u(1, u64::from(b.crop.is_some()));
    for c in b
        .crop
        .unwrap_or_default()
        .iter()
        .take(4 * usize::from(b.crop.is_some()))
    {
        w.ue(*c);
    }
    w.u(1, u64::from(b.vui.is_some()));
    if let Some(v) = &b.vui {
        write_vui(&mut w, v);
    }
    w.finish()
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone)]
struct PpsB {
    id: u32,
    sps_id: u32,
    cabac: bool,
    bottom: bool,
    groups_minus1: u32,
    map_type: u32,
    pic_size_minus1: u32,
    ref_idx: [u32; 2],
    wp: bool,
    wbi: u8,
    qp: [i32; 3],
    deblock: bool,
    redundant: bool,
    ext: Option<PpsExtB>,
}

fn pps() -> PpsB {
    PpsB {
        id: 0,
        sps_id: 0,
        cabac: true,
        bottom: false,
        groups_minus1: 0,
        map_type: 0,
        pic_size_minus1: 0,
        ref_idx: [0, 0],
        wp: true,
        wbi: 2,
        qp: [0, 0, 0],
        deblock: true,
        redundant: false,
        ext: Some((true, None, 0)),
    }
}

fn pps_bytes(b: &PpsB) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(8, 0x68);
    w.ue(b.id);
    w.ue(b.sps_id);
    w.u(1, u64::from(b.cabac));
    w.u(1, u64::from(b.bottom));
    w.ue(b.groups_minus1);
    if b.groups_minus1 > 0 {
        let n = b.groups_minus1.min(8);
        w.ue(b.map_type);
        match b.map_type {
            0 => (0..=n).for_each(|i| w.ue(i)),
            2 => (0..n).for_each(|i| {
                w.ue(i);
                w.ue(i + 10);
            }),
            3..=5 => {
                w.u(1, 1);
                w.ue(5);
            }
            6 => {
                w.ue(b.pic_size_minus1);
                let bits = 32 - n.leading_zeros();
                (0..=b.pic_size_minus1).for_each(|i| w.u(bits, u64::from(i % (n + 1))));
            }
            _ => {}
        }
    }
    w.ue(b.ref_idx[0]);
    w.ue(b.ref_idx[1]);
    w.u(1, u64::from(b.wp));
    w.u(2, u64::from(b.wbi));
    for q in b.qp {
        w.se(q);
    }
    w.u(1, u64::from(b.deblock));
    w.u(1, 0);
    w.u(1, u64::from(b.redundant));
    if let Some((t8, lists, second)) = &b.ext {
        w.u(1, u64::from(*t8));
        w.u(1, u64::from(lists.is_some()));
        if let Some(l) = lists {
            // Le nombre de listes dépend du SPS : on écrit les 12 possibles, la lecture
            // s'arrête où il faut (les bits en trop deviennent une faute de fin, non testée ici).
            write_lists(&mut w, l, l.len());
        }
        w.se(*second);
    }
    w.finish()
}

fn unit(header: u8, payload: &[u64], bits: u32) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(8, u64::from(header));
    for &p in payload {
        w.u(bits, p);
    }
    w.finish()
}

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

fn leaf<'a>(nodes: &'a [SyntaxNode], name: &str) -> &'a SyntaxNode {
    nodes
        .iter()
        .find(|n| n.name == name)
        .unwrap_or_else(|| panic!("{name} absent"))
}

fn names(nodes: &[SyntaxNode], name: &str) -> usize {
    nodes.iter().filter(|n| n.name == name).count()
}

/// Vérifie qu'une règle est relevée une fois, avec sa valeur, sur la feuille `at` (la dernière
/// de ce nom), et que la lecture continue (`End::Complete`) ou s'arrête (`End::Unreadable`).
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
        // Aucun champ après la feuille fautive.
        let last = nodes.iter().rposition(|n| n.value.is_some()).unwrap();
        assert_eq!(nodes[last].name, at, "{}", rule.def.id);
    }
    (p, nodes, c)
}

// --- Champs, arbre et lecture complète --------------------------------------------------

#[ma_trace::covers("SYN.TREE.02")]
#[test]
fn sps_reference_fields() {
    let bytes = sps_bytes(&high());
    assert_eq!(bytes[..4], [0x67, 0x64, 0x00, 0x28]);
    let (p, nodes, ctx) = both(&Context::new(), &bytes, true);
    assert_eq!(p.unit, Unit::Sps { id: 0 });
    assert_eq!((p.nal_unit_type, p.nal_ref_idc), (7, 3));
    assert_eq!(p.end, End::Complete);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    let prof = leaf(&nodes, "profile_idc");
    assert_eq!(prof.value, Some(Value::U(100)));
    assert_eq!((prof.bit_len, prof.bit_offset), (8, 8));
    assert_eq!(prof.interp, Some(Interp::Name("High")));
    let lvl = leaf(&nodes, "level_idc");
    assert_eq!(lvl.value, Some(Value::U(40)));
    assert_eq!((lvl.bit_len, lvl.bit_offset), (8, 24));
    assert_eq!(
        lvl.interp,
        Some(Interp::Msg(Label {
            id: "syn-level",
            args: [4, 0, 0, 0]
        }))
    );
    assert_eq!(
        leaf(&nodes, "nal_unit_type").interp,
        Some(Interp::Name("SPS"))
    );
    assert_eq!(
        leaf(&nodes, "chroma_format_idc").interp,
        Some(Interp::Name("4:2:0"))
    );
    let names: Vec<_> = nodes
        .iter()
        .filter(|n| n.value.is_none())
        .map(|n| n.name)
        .collect();
    assert_eq!(
        names,
        ["nal_unit", "seq_parameter_set_data", "rbsp_trailing_bits"]
    );
    assert_eq!(nodes[0].bit_len, 8 * bytes.len() as u64);
    let s = ctx.sps(0).unwrap();
    assert_eq!(
        (s.profile_idc, s.level_idc, s.chroma_format_idc),
        (100, 40, 1)
    );
    assert_eq!((s.width_mbs, s.height_map_units), (80, 45));
    assert_eq!(s.poc, PocParams::Type0 { log2_max_lsb: 6 });
    assert_eq!((s.log2_max_frame_num, s.max_num_ref_frames), (4, 4));
    assert_eq!((s.bit_depth_luma, s.bit_depth_chroma), (8, 8));
    assert!(s.core_ok && s.complete && s.frame_mbs_only && s.vui.is_none());
}

#[test]
fn vui_colors_are_kept_only_when_declared() {
    let vui = |signal| VuiB {
        aspect: None,
        overscan: None,
        signal,
        chroma_loc: None,
        timing: None,
        nal_hrd: None,
        vcl_hrd: None,
        low_delay_hrd: false,
        pic_struct: false,
        restriction: None,
    };
    for (signal, want) in [
        (None, (None, None)),
        (Some((5, true, None)), (Some(true), None)),
        (Some((5, false, Some([6, 6, 6]))), (Some(false), Some(6))),
    ] {
        let mut b = high();
        b.vui = Some(vui(signal));
        let (_, _, ctx) = both(&Context::new(), &sps_bytes(&b), true);
        let v = ctx.sps(0).unwrap().vui.clone().unwrap();
        assert_eq!((v.full_range, v.matrix_coefficients), want, "{signal:?}");
    }
}

#[test]
fn vui_keeps_colour_description() {
    for (desc, want) in [
        (Some([9, 16, 9]), (Some(9), Some(16), Some(9))),
        (None, (None, None, None)),
    ] {
        let mut b = high();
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

/// SPS High avec ce VUI, lu sans faute ; rend le VUI gardé.
fn read_vui(v: VuiB) -> crate::Vui {
    let mut b = high();
    b.vui = Some(v);
    let (p, _, ctx) = both(&Context::new(), &sps_bytes(&b), true);
    assert_eq!(p.end, End::Complete);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    ctx.sps(0).unwrap().vui.clone().unwrap()
}

fn one_rate(scales: [u8; 2], rate: (u32, u32, bool)) -> Vec<HrdRate> {
    let v = read_vui(VuiB {
        nal_hrd: Some(HrdB {
            scales,
            rates: vec![rate],
            ..HrdB::default()
        }),
        ..VuiB::default()
    });
    assert_eq!((v.vcl_hrd, v.low_delay_hrd), (None, Some(false)));
    v.nal_hrd.unwrap().rates
}

#[test]
fn hrd_rates_kept() {
    // Équations E-37 et E-38 : 390625 × 2^6 bits/s, 390625 × 2^4 bits.
    assert_eq!(
        one_rate([0, 0], (390_624, 390_624, true)),
        [HrdRate {
            bit_rate: 25_000_000,
            cpb_size: 6_250_000,
            cbr: true
        }]
    );
}

#[test]
fn hrd_rate_no_overflow() {
    // Plus grande valeur ue(v) admise (2^32 − 2), échelles 15.
    assert_eq!(
        one_rate([15, 15], (u32::MAX - 1, u32::MAX - 1, false)),
        [HrdRate {
            bit_rate: 4_294_967_295 << 21,
            cpb_size: 4_294_967_295 << 19,
            cbr: false
        }]
    );
}

#[test]
fn restriction_absent_is_none() {
    let v = read_vui(VuiB::default());
    assert_eq!(v.restriction, None);
    assert_eq!(
        (v.video_format, v.chroma_loc, v.low_delay_hrd),
        (None, None, None)
    );
}

#[test]
fn transform_8x8_mode_absent_is_none() {
    for (ext, want) in [
        (None, None),
        (Some((false, None, 0)), Some(false)),
        (Some((true, None, 0)), Some(true)),
    ] {
        let mut b = pps();
        b.ext = ext;
        let (_, _, c) = both(&with(&[sps_bytes(&high())]), &pps_bytes(&b), true);
        assert_eq!(
            c.pps(u8::try_from(b.id).unwrap())
                .unwrap()
                .transform_8x8_mode,
            want
        );
    }
}

#[test]
#[allow(clippy::too_many_lines)]
fn sps_with_vui_hrd_and_scaling_lists_is_read_whole() {
    let mut b = high();
    b.scaling = Some(vec![
        Some(vec![2, -3, 5]),
        None,
        Some(vec![-8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
        None,
        None,
        None,
        Some(vec![1; 64]),
        None,
    ]);
    b.poc_type = 1;
    b.t1 = (true, -2, 3);
    b.cycle = vec![1, -1, 4];
    b.frame_mbs_only = false;
    b.mbaff = true;
    b.crop = Some([0, 0, 0, 2]);
    b.vui = Some(VuiB {
        aspect: Some((255, (4, 3))),
        overscan: Some(true),
        signal: Some((5, false, Some([1, 1, 1]))),
        chroma_loc: Some((0, 1)),
        timing: Some((1, 50, true)),
        nal_hrd: Some(HrdB::default()),
        vcl_hrd: Some(HrdB {
            cpb_cnt_minus1: 2,
            ..HrdB::default()
        }),
        pic_struct: true,
        low_delay_hrd: true,
        restriction: Some([0, 0, 16, 15, 2, 4]),
    });
    let bytes = sps_bytes(&b);
    let (p, nodes, ctx) = both(&Context::new(), &bytes, true);
    assert_eq!(p.end, End::Complete);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    let s = ctx.sps(0).unwrap();
    assert!(s.complete && s.core_ok && s.mbaff && !s.frame_mbs_only);
    assert_eq!(s.crop, [0, 0, 0, 2]);
    assert_eq!(
        s.poc,
        PocParams::Type1 {
            delta_always_zero: true,
            offset_for_non_ref_pic: -2,
            offset_for_top_to_bottom_field: 3,
            offset_for_ref_frame: vec![1, -1, 4]
        }
    );
    let v = s.vui.as_ref().unwrap();
    // Couleurs (M7, Tâche 8) : plage limitée et matrice 1 (BT.709) déclarées.
    assert_eq!(
        (v.full_range, v.matrix_coefficients),
        (Some(false), Some(1))
    );
    assert_eq!(
        v.timing,
        Some(Timing {
            num_units_in_tick: 1,
            time_scale: 50,
            fixed_frame_rate: true
        })
    );
    assert_eq!(v.sar, Some((4, 3)));
    assert!(v.pic_struct_present);
    assert_eq!((v.video_format, v.chroma_loc), (Some(5), Some((0, 1))));
    assert_eq!(v.low_delay_hrd, Some(true));
    assert_eq!(
        v.restriction,
        Some(Restriction {
            log2_max_mv_length_vertical: 15,
            max_num_reorder_frames: 2,
            max_dec_frame_buffering: 4,
        })
    );
    assert_eq!(
        *v.nal_hrd.as_ref().unwrap(),
        Hrd {
            cpb_cnt: 1,
            initial_cpb_removal_delay_length: 24,
            cpb_removal_delay_length: 24,
            dpb_output_delay_length: 24,
            time_offset_length: 24,
            rates: vec![HrdRate {
                bit_rate: 1001 << 7,
                cpb_size: 2001 << 6,
                cbr: false
            }],
        }
    );
    let vcl = v.vcl_hrd.as_ref().unwrap();
    assert_eq!((vcl.cpb_cnt, vcl.rates.len()), (3, 3));
    assert_eq!(
        vcl.rates[1],
        HrdRate {
            bit_rate: 1002 << 7,
            cpb_size: 2002 << 6,
            cbr: true
        }
    );
    // Arbre : groupes au nom de la norme, indices des listes et des décalages.
    assert_eq!(names(&nodes, "seq_scaling_list_present_flag"), 8);
    assert_eq!(names(&nodes, "scaling_list"), 3);
    assert_eq!(names(&nodes, "hrd_parameters"), 2);
    assert_eq!(names(&nodes, "vui_parameters"), 1);
    // Liste 2 : 8 − 8 = 0 au premier coefficient, une seule différence lue.
    let lists: Vec<_> = nodes.iter().filter(|n| n.name == "scaling_list").collect();
    assert_eq!(lists[1].idx.as_slice(), [2]);
    assert_eq!(lists[1].children.len(), 1);
    assert_eq!(lists[0].children.len(), 16);
    assert_eq!(lists[2].children.len(), 64);
    let d = nodes
        .iter()
        .filter(|n| n.name == "delta_scale")
        .nth(2)
        .unwrap();
    assert_eq!(d.idx.as_slice(), [2]);
    let o = nodes
        .iter()
        .filter(|n| n.name == "offset_for_ref_frame")
        .map(|n| (n.idx.as_slice()[0], n.value))
        .collect::<Vec<_>>();
    assert_eq!(
        o,
        [
            (0, Some(Value::S(1))),
            (1, Some(Value::S(-1))),
            (2, Some(Value::S(4)))
        ]
    );
    assert_eq!(names(&nodes, "bit_rate_value_minus1"), 4);
    assert_eq!(
        leaf(&nodes, "aspect_ratio_idc").interp,
        Some(Interp::Name("Extended_SAR"))
    );
    assert_eq!(
        leaf(&nodes, "time_scale").interp,
        Some(Interp::Msg(Label {
            id: "syn-rate",
            args: [50, 2, 0, 0]
        }))
    );
    assert_eq!(nodes[0].bit_len, 8 * bytes.len() as u64);
}

#[test]
fn sps_of_baseline_profile_has_no_chroma_fields_and_poc_type_2() {
    let mut b = high();
    b.profile_idc = 66;
    b.flags = 0xC0;
    b.poc_type = 2;
    b.vui = Some(VuiB {
        aspect: Some((14, (0, 0))),
        ..VuiB::default()
    });
    let (p, nodes, ctx) = both(&Context::new(), &sps_bytes(&b), true);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(
        leaf(&nodes, "profile_idc").interp,
        Some(Interp::Name("Constrained Baseline"))
    );
    assert_eq!(names(&nodes, "chroma_format_idc"), 0);
    let s = ctx.sps(0).unwrap();
    assert_eq!((s.chroma_format_idc, s.bit_depth_luma), (1, 8));
    assert_eq!(s.poc, PocParams::Type2);
    assert_eq!(s.vui.as_ref().unwrap().sar, Some((4, 3)));
    assert_eq!(s.constraint_flags, 0xC0);
}

#[test]
fn separate_colour_planes_and_444_scaling_lists() {
    let mut b = high();
    b.profile_idc = 244;
    b.chroma = 3;
    b.separate = true;
    b.scaling = Some(vec![None; 12]);
    let (p, nodes, ctx) = both(&Context::new(), &sps_bytes(&b), true);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(names(&nodes, "seq_scaling_list_present_flag"), 12);
    assert!(ctx.sps(0).unwrap().separate_colour_plane);
}

#[test]
fn poc_type_above_two_stops_the_sps() {
    let mut b = high();
    b.poc_type = 3;
    let (p, nodes, ctx) = check_rule(
        &Context::new(),
        &sps_bytes(&b),
        &rules::SPS_POC_TYPE,
        3,
        "pic_order_cnt_type",
        false,
    );
    assert_eq!(p.unit, Unit::Sps { id: 0 });
    assert_eq!(p.end, End::Unreadable);
    let s = ctx.sps(0).expect("SPS rangé malgré l'arrêt");
    assert!(!s.core_ok && !s.complete);
    assert_eq!(
        leaf(&nodes, "nal_unit").error,
        Some(&ma_bits::rules::UNREADABLE)
    );
}

#[test]
fn truncated_sps_gives_partial_tree() {
    let bytes = sps_bytes(&high());
    // pic_width_in_mbs_minus1 = 79 : 13 bits à partir du bit 51 ; coupe au bit 56.
    let cut = &bytes[..7];
    let (p, nodes, ctx) = both(&Context::new(), cut, true);
    assert_eq!(p.end, End::Truncated);
    assert_eq!(p.faults.as_slice().len(), 1);
    assert_eq!(p.faults.as_slice()[0].rule, &ma_bits::rules::TRUNCATED);
    for g in ["nal_unit", "seq_parameter_set_data"] {
        assert_eq!(
            leaf(&nodes, g).error,
            Some(&ma_bits::rules::TRUNCATED),
            "{g}"
        );
    }
    assert!(
        leaf(&nodes, "gaps_in_frame_num_value_allowed_flag")
            .value
            .is_some()
    );
    assert_eq!(names(&nodes, "pic_width_in_mbs_minus1"), 0);
    let s = ctx.sps(0).unwrap();
    assert!(!s.core_ok && !s.complete);
    assert_eq!(p.unit, Unit::Sps { id: 0 });
}

#[test]
fn partial_read_is_cut_without_fault() {
    let bytes = sps_bytes(&high());
    let (p, nodes, _) = both(&Context::new(), &bytes[..7], false);
    assert_eq!(p.end, End::Cut);
    assert!(p.faults.is_empty());
    assert!(nodes.iter().all(|n| n.error.is_none()));
    // Lecture partielle d'une unité entière : complète.
    let (p, _, _) = both(&Context::new(), &bytes, false);
    assert_eq!(p.end, End::Complete);
}

#[test]
fn pps_scaling_lists_depend_on_the_sps_chroma_format() {
    let mut b = pps();
    b.ext = Some((true, Some(vec![None; 12]), 0));
    let bytes = pps_bytes(&b);
    let s420 = with(&[sps_bytes(&high())]);
    let (_, nodes, _) = both(&s420, &bytes, true);
    assert_eq!(names(&nodes, "pic_scaling_list_present_flag"), 8);
    let mut s = high();
    s.profile_idc = 244;
    s.chroma = 3;
    let s444 = with(&[sps_bytes(&s)]);
    let (p, nodes, ctx) = both(&s444, &bytes, true);
    assert_eq!(names(&nodes, "pic_scaling_list_present_flag"), 12);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert!(ctx.pps(0).unwrap().complete);
}

#[test]
fn pps_fields_are_kept() {
    let mut b = pps();
    b.id = 7;
    b.sps_id = 3;
    b.bottom = true;
    b.ref_idx = [2, 1];
    b.wbi = 1;
    b.redundant = true;
    b.ext = None;
    let mut s = high();
    s.id = 3;
    let ctx = with(&[sps_bytes(&s)]);
    let (p, nodes, ctx) = both(&ctx, &pps_bytes(&b), true);
    assert_eq!(p.unit, Unit::Pps { id: 7, sps_id: 3 });
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(names(&nodes, "transform_8x8_mode_flag"), 0);
    let q = ctx.pps(7).unwrap();
    assert!(q.cabac && q.bottom_field_pic_order_in_frame_present && q.redundant_pic_cnt_present);
    assert!(q.picture_ok && q.core_ok && q.complete);
    assert_eq!(q.num_ref_idx_default, [3, 2]);
    assert_eq!((q.weighted_pred, q.weighted_bipred_idc), (true, 1));
    assert_eq!(
        (q.slice_groups, q.deblocking_filter_control_present),
        (1, true)
    );
    let root: Vec<_> = nodes
        .iter()
        .filter(|n| n.value.is_none())
        .map(|n| n.name)
        .collect();
    assert_eq!(
        root,
        ["nal_unit", "pic_parameter_set_rbsp", "rbsp_trailing_bits"]
    );
}

#[test]
fn pps_slice_group_maps_are_read() {
    let ctx = with(&[sps_bytes(&high())]);
    for (map, field, count) in [
        (0, "run_length_minus1", 4),
        (2, "top_left", 3),
        (4, "slice_group_change_rate_minus1", 1),
        (6, "slice_group_id", 10),
    ] {
        let mut b = pps();
        b.groups_minus1 = 3;
        b.map_type = map;
        b.pic_size_minus1 = 9;
        let (p, nodes, c) = both(&ctx, &pps_bytes(&b), true);
        assert!(p.faults.is_empty(), "{map}: {:?}", p.faults);
        assert_eq!(names(&nodes, field), count, "{map}");
        let q = c.pps(0).unwrap();
        assert_eq!(
            (q.slice_groups, q.slice_group_map_type),
            (4, u8::try_from(map).unwrap())
        );
        if map == 4 {
            assert_eq!(q.slice_group_change_rate, 6);
        }
        if map == 6 {
            assert_eq!(q.pic_size_in_map_units, 10);
            let id = nodes
                .iter()
                .filter(|n| n.name == "slice_group_id")
                .nth(5)
                .unwrap();
            assert_eq!((id.bit_len, id.idx.as_slice()), (2, &[5][..]));
        }
    }
}

#[ma_trace::covers("SYN.DOVI.01")]
#[test]
fn dovi_bytes() {
    let (p, nodes, _) = both(&Context::new(), &[0x1C, 0x19, 0x08, 0x80], true);
    assert_eq!(p.unit, Unit::DolbyVision { rpu: true });
    assert_eq!((p.nal_unit_type, p.end), (28, End::Complete));
    assert!(p.faults.is_empty());
    assert_eq!(leaf(&nodes, "rbsp_data").bit_len, 24);
    let interp = leaf(&nodes, "nal_unit_type").interp;
    assert!(matches!(interp, Some(Interp::Msg(l)) if l.id == "syn-dovi-rpu"));
}

#[test]
fn aud_end_filler_and_other_units() {
    let mut ctx = Context::new();
    let aud = unit(0x09, &[5], 3);
    let (p, nodes, _) = both(&ctx, &aud, true);
    assert_eq!(
        p.unit,
        Unit::Aud {
            primary_pic_type: 5
        }
    );
    assert_eq!(p.end, End::Complete);
    assert!(p.faults.is_empty());
    let groups: Vec<_> = nodes
        .iter()
        .filter(|n| n.value.is_none())
        .map(|n| n.name)
        .collect();
    assert_eq!(
        groups,
        [
            "nal_unit",
            "access_unit_delimiter_rbsp",
            "rbsp_trailing_bits"
        ]
    );
    assert_eq!(
        leaf(&nodes, "nal_unit_type").interp,
        Some(Interp::Name("AUD"))
    );
    for (bytes, want) in [
        (vec![0x0A], Unit::EndOfSeq),
        (vec![0x0B], Unit::EndOfStream),
        (vec![0x0C, 0xFF, 0xFF, 0x80], Unit::Filler),
    ] {
        let (p, nodes, _) = both(&ctx, &bytes, true);
        assert_eq!(p.unit, want);
        assert!(p.faults.is_empty(), "{want:?}: {:?}", p.faults);
        assert_eq!(nodes[0].bit_len, 8 * bytes.len() as u64);
    }
    // RBSP vide d'une fin de séquence ou de flux (§7.3.2.5, §7.3.2.6) : un octet en trop est
    // une faute de fin (`value` = octets en trop), sur un champ opaque qui couvre le reste.
    for (bytes, want) in [
        (vec![0x0A, 0x00], Unit::EndOfSeq),
        (vec![0x0B, 0x12, 0x34], Unit::EndOfStream),
    ] {
        let (p, nodes, _) = both(&ctx, &bytes, true);
        assert_eq!((&p.unit, p.end), (&want, End::Complete));
        let n = bytes.len() as u64 - 1;
        let faults: Vec<_> = p
            .faults
            .as_slice()
            .iter()
            .map(|f| (f.rule.def.id, f.bit, f.value))
            .collect();
        assert_eq!(
            faults,
            [("syn-trailing-bits", 8, n.cast_signed())],
            "{want:?}"
        );
        assert_eq!(nodes[0].bit_len, 8 * bytes.len() as u64);
        let rest = leaf(&nodes, "rbsp_data");
        assert_eq!((rest.bit_offset, rest.bit_len), (8, 8 * n));
        assert_eq!(rest.error, Some(&ma_bits::rules::TRAILING));
    }
    let (p, nodes, _) = both(&ctx, &[0x0C, 0xFF, 0xFE, 0x80], true);
    assert_eq!(p.unit, Unit::Filler);
    assert!(!p.faults.is_empty());
    // L'octet en trop est signalé par la faute de fin et forme un champ opaque : les feuilles
    // couvrent toute l'unité.
    assert_eq!(nodes[0].bit_len, 32);
    let rest = leaf(&nodes, "rbsp_data");
    assert_eq!((rest.bit_offset, rest.bit_len), (24, 8));
    // Partition de tranche A (NAL 2) : en-tête et charge opaque.
    let slice = [0x62, 0x88, 0x84, 0x00];
    let (p, nodes, _) = both(&ctx, &slice, true);
    assert_eq!(
        (p.unit, p.nal_unit_type, p.nal_ref_idc),
        (Unit::Other, 2, 3)
    );
    let data = leaf(&nodes, "rbsp_data");
    assert_eq!(
        (data.value, data.bit_offset, data.bit_len),
        (Some(Value::Opaque), 8, 24)
    );
    assert_eq!(
        leaf(&nodes, "nal_unit_type").interp,
        Some(Interp::Name("slice data partition A"))
    );
    // Unité vide : en-tête illisible.
    let (p, _, _) = both(&ctx, &[], true);
    assert_eq!((p.unit, p.end), (Unit::Unreadable, End::Truncated));
    let (p, _, _) = both(&ctx, &[], false);
    assert_eq!((p.unit, p.end), (Unit::Unreadable, End::Cut));
    assert!(p.faults.is_empty());
    // AUD sans bits de fin : faute de fin.
    let (p, _, _) = both(&ctx, &[0x09, 0x00], true);
    assert_eq!(p.faults.as_slice()[0].rule, &ma_bits::rules::TRAILING);
    ctx.set_sei_sps(Some(0));
    assert_eq!(ctx.sei_sps, Some(0));
}

#[test]
fn a_set_in_error_replaces_the_previous_one() {
    let mut ctx = with(&[sps_bytes(&high())]);
    assert!(ctx.sps(0).unwrap().core_ok);
    let bytes = sps_bytes(&high());
    ctx.parse(&bytes[..7], true, &mut Fast);
    assert!(!ctx.sps(0).unwrap().core_ok);
    // PPS coupé après son identifiant : l'ancien PPS 0 disparaît, rien n'est inventé.
    let mut ctx = with(&[sps_bytes(&high()), pps_bytes(&pps())]);
    assert!(ctx.pps(0).is_some());
    let p = ctx.parse(&[0x68, 0x80], true, &mut Fast);
    assert_eq!(p.unit, Unit::Unreadable);
    assert!(ctx.pps(0).is_none());
    // PPS coupé au milieu : rangé, sans core_ok.
    let mut ctx = with(&[sps_bytes(&high())]);
    let full = pps_bytes(&pps());
    ctx.parse(&full[..2], true, &mut Fast);
    let q = ctx.pps(0).unwrap();
    assert!(!q.core_ok && !q.complete);
    // Identifiants inconnus : rien.
    assert!(ctx.sps(40).is_none() && ctx.pps(0).is_some());
}

#[test]
fn pps_stage_flags_follow_what_was_read() {
    let ctx = with(&[sps_bytes(&high())]);
    // pps_id, sps_id, entropy, bottom, groups, l0, l1, weighted_pred (bits 8 à 15) : coupé
    // dans weighted_bipred_idc.
    let mut c = ctx.clone();
    c.parse(&[0x68, 0xEF], true, &mut Fast);
    let q = c.pps(0).unwrap();
    assert!(q.picture_ok && !q.core_ok && !q.complete);
    // pps_id = 7 (7 bits), sps_id = 0 : coupé avant entropy_coding_mode_flag.
    let mut c = ctx;
    let p = c.parse(&[0x68, 0b0001_0001], true, &mut Fast);
    assert_eq!(
        (p.unit, p.end),
        (Unit::Pps { id: 7, sps_id: 0 }, End::Truncated)
    );
    let q = c.pps(7).unwrap();
    assert!(!q.picture_ok && !q.core_ok);
}

// --- Une fonction par règle (F14 : les deux modes, comparés dans `both`) ------------------

#[test]
fn rule_forbidden_zero_bit() {
    let aud = unit(0x89, &[2], 3);
    let (p, ..) = check_rule(
        &Context::new(),
        &aud,
        &rules::FORBIDDEN_ZERO_BIT,
        1,
        "forbidden_zero_bit",
        true,
    );
    assert_eq!(
        p.unit,
        Unit::Aud {
            primary_pic_type: 2
        }
    );
}

#[test]
fn rule_sps_reserved_zero() {
    let mut b = high();
    b.flags = 0x02;
    let (_, _, c) = check_rule(
        &Context::new(),
        &sps_bytes(&b),
        &rules::SPS_RESERVED_ZERO,
        2,
        "reserved_zero_2bits",
        true,
    );
    assert_eq!(
        rules::SPS_RESERVED_ZERO.severity,
        ma_core::Severity::Warning
    );
    assert!(c.sps(0).unwrap().complete);
}

#[test]
fn rule_sps_id() {
    let mut b = high();
    b.id = 32;
    let (p, _, c) = check_rule(
        &Context::new(),
        &sps_bytes(&b),
        &rules::SPS_ID,
        32,
        "seq_parameter_set_id",
        false,
    );
    assert_eq!(p.unit, Unit::Unreadable);
    assert_eq!(c, Context::new());
}

#[test]
fn rule_sps_chroma_format() {
    let mut b = high();
    b.chroma = 4;
    let (_, nodes, c) = check_rule(
        &Context::new(),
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
fn rule_sps_bit_depth() {
    let mut b = high();
    b.profile_idc = 110;
    b.depth_minus8 = (7, 0);
    check_rule(
        &Context::new(),
        &sps_bytes(&b),
        &rules::SPS_BIT_DEPTH,
        7,
        "bit_depth_luma_minus8",
        true,
    );
    b.depth_minus8 = (2, 9);
    let (_, _, c) = check_rule(
        &Context::new(),
        &sps_bytes(&b),
        &rules::SPS_BIT_DEPTH,
        9,
        "bit_depth_chroma_minus8",
        true,
    );
    let s = c.sps(0).unwrap();
    assert_eq!((s.bit_depth_luma, s.bit_depth_chroma), (10, 17));
}

#[test]
fn rule_sps_frame_num_bits() {
    let mut b = high();
    b.log2_fn_minus4 = 13;
    check_rule(
        &Context::new(),
        &sps_bytes(&b),
        &rules::SPS_FRAME_NUM_BITS,
        13,
        "log2_max_frame_num_minus4",
        false,
    );
}

#[test]
fn rule_sps_poc_type() {
    let mut b = high();
    b.poc_type = 7;
    check_rule(
        &Context::new(),
        &sps_bytes(&b),
        &rules::SPS_POC_TYPE,
        7,
        "pic_order_cnt_type",
        false,
    );
}

#[test]
fn rule_sps_poc_lsb_bits() {
    let mut b = high();
    b.lsb_minus4 = 13;
    check_rule(
        &Context::new(),
        &sps_bytes(&b),
        &rules::SPS_POC_LSB_BITS,
        13,
        "log2_max_pic_order_cnt_lsb_minus4",
        false,
    );
}

#[test]
fn rule_sps_poc_cycle() {
    let mut b = high();
    b.poc_type = 1;
    b.cycle_count = Some(256);
    check_rule(
        &Context::new(),
        &sps_bytes(&b),
        &rules::SPS_POC_CYCLE,
        256,
        "num_ref_frames_in_pic_order_cnt_cycle",
        false,
    );
}

#[test]
fn rule_sps_ref_frames() {
    let mut b = high();
    b.ref_frames = 17;
    let (_, _, c) = check_rule(
        &Context::new(),
        &sps_bytes(&b),
        &rules::SPS_REF_FRAMES,
        17,
        "max_num_ref_frames",
        true,
    );
    assert_eq!(c.sps(0).unwrap().max_num_ref_frames, 17);
}

#[test]
fn rule_sps_crop() {
    // 16 × 16, 4:2:0 : CropUnitX = 2, 4 + 4 décalages couvrent toute la largeur.
    let mut b = high();
    b.w_minus1 = 0;
    b.h_minus1 = 0;
    b.crop = Some([4, 4, 0, 0]);
    check_rule(
        &Context::new(),
        &sps_bytes(&b),
        &rules::SPS_CROP,
        8,
        "frame_crop_bottom_offset",
        true,
    );
    // Hauteur : champs (frame_mbs_only = 0) ⇒ CropUnitY = 4, 32 lignes, 8 unités.
    b.crop = Some([3, 4, 4, 4]);
    b.frame_mbs_only = false;
    check_rule(
        &Context::new(),
        &sps_bytes(&b),
        &rules::SPS_CROP,
        8,
        "frame_crop_bottom_offset",
        true,
    );
    // Juste en dessous : aucune faute ; 4:0:0 ⇒ CropUnitX = 1.
    b.crop = Some([3, 4, 3, 4]);
    let (p, ..) = both(&Context::new(), &sps_bytes(&b), true);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    b.chroma = 0;
    b.crop = Some([8, 7, 0, 0]);
    let (p, ..) = both(&Context::new(), &sps_bytes(&b), true);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
}

#[test]
fn rule_vui_aspect_ratio() {
    let mut b = high();
    b.vui = Some(VuiB {
        aspect: Some((17, (0, 0))),
        ..VuiB::default()
    });
    let (_, nodes, c) = check_rule(
        &Context::new(),
        &sps_bytes(&b),
        &rules::VUI_ASPECT_RATIO,
        17,
        "aspect_ratio_idc",
        true,
    );
    assert_eq!(rules::VUI_ASPECT_RATIO.severity, ma_core::Severity::Warning);
    assert_eq!(
        leaf(&nodes, "aspect_ratio_idc").interp,
        Some(Interp::Msg(Label {
            id: "syn-reserved",
            args: [0, 0, 0, 0]
        }))
    );
    assert_eq!(c.sps(0).unwrap().vui.as_ref().unwrap().sar, None);
}

#[test]
fn rule_vui_timing() {
    let mut b = high();
    b.vui = Some(VuiB {
        timing: Some((0, 50, false)),
        ..VuiB::default()
    });
    check_rule(
        &Context::new(),
        &sps_bytes(&b),
        &rules::VUI_TIMING,
        0,
        "num_units_in_tick",
        true,
    );
    b.vui = Some(VuiB {
        timing: Some((1, 0, false)),
        ..VuiB::default()
    });
    let (_, nodes, _) = check_rule(
        &Context::new(),
        &sps_bytes(&b),
        &rules::VUI_TIMING,
        0,
        "time_scale",
        true,
    );
    assert_eq!(leaf(&nodes, "time_scale").interp, None);
}

#[test]
fn rule_hrd_cpb_cnt() {
    let mut b = high();
    b.vui = Some(VuiB {
        vcl_hrd: Some(HrdB {
            cpb_cnt_minus1: 32,
            ..HrdB::default()
        }),
        ..VuiB::default()
    });
    let (_, nodes, c) = check_rule(
        &Context::new(),
        &sps_bytes(&b),
        &rules::HRD_CPB_CNT,
        32,
        "cpb_cnt_minus1",
        false,
    );
    assert_eq!(
        leaf(&nodes, "hrd_parameters").error,
        Some(&ma_bits::rules::UNREADABLE)
    );
    // Le SPS garde son cœur : seul le VUI est illisible.
    let s = c.sps(0).unwrap();
    assert!(s.core_ok && !s.complete && s.vui.is_some());
}

#[test]
fn rule_pps_id() {
    let mut b = pps();
    b.id = 256;
    let ctx = with(&[sps_bytes(&high())]);
    let (p, _, c) = check_rule(
        &ctx,
        &pps_bytes(&b),
        &rules::PPS_ID,
        256,
        "pic_parameter_set_id",
        false,
    );
    assert_eq!(p.unit, Unit::Unreadable);
    assert_eq!(c, ctx);
}

/// B (ruling) : un PPS peut précéder son SPS (H.264 §7.4.1.2.1 : la présence n'est exigée qu'à
/// l'activation). À la réception, aucune faute ; la faute `PPS_SPS_MISSING` est posée par la
/// tranche qui active le PPS (`tests/slice.rs`).
#[test]
fn rule_pps_sps_missing() {
    assert_eq!(rules::PPS_SPS_MISSING.clause, "H.264 §7.4.1.2.1");
    // Sans listes, SPS absent ou d'identifiant hors plage : lu en entier, sans faute.
    let mut b = pps();
    for sps_id in [4, 40] {
        b.sps_id = sps_id;
        let (p, _, c) = both(&Context::new(), &pps_bytes(&b), true);
        assert!(p.faults.is_empty(), "{sps_id} : {:?}", p.faults);
        assert_eq!(p.end, End::Complete);
        assert_eq!(
            p.unit,
            Unit::Pps {
                id: 0,
                sps_id: u8::try_from(sps_id).unwrap()
            }
        );
        assert!(c.pps(0).unwrap().complete);
    }
    // Listes sans transform_8x8_mode_flag : six listes quel que soit le SPS, lues.
    b.sps_id = 4;
    b.ext = Some((false, Some(vec![None; 6]), 0));
    let (p, nodes, c) = both(&Context::new(), &pps_bytes(&b), true);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(names(&nodes, "pic_scaling_list_present_flag"), 6);
    assert!(c.pps(0).unwrap().complete);
    // Listes avec transform_8x8_mode_flag : leur nombre dépend de chroma_format_idc (F21). La
    // fin du PPS reste une feuille opaque `rbsp_data`, sans faute ; le PPS garde son cœur.
    b.ext = Some((true, Some(vec![None; 8]), 0));
    let bytes = pps_bytes(&b);
    let (p, nodes, c) = both(&Context::new(), &bytes, true);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(p.end, End::Complete);
    assert_eq!(names(&nodes, "pic_scaling_list_present_flag"), 0);
    let last = nodes.iter().rev().find(|n| n.value.is_some()).unwrap();
    assert_eq!(
        (last.name, last.value, last.error),
        ("rbsp_data", Some(Value::Opaque), None)
    );
    let flag = leaf(&nodes, "pic_scaling_matrix_present_flag");
    assert_eq!(last.bit_offset, flag.bit_offset + 1);
    assert_eq!(last.bit_offset + last.bit_len, 8 * bytes.len() as u64);
    let q = c.pps(0).unwrap();
    assert!(q.picture_ok && q.core_ok && !q.complete);
}

#[test]
fn pps_treats_an_sps_without_chroma_fields_as_missing() {
    // SPS 4:4:4 rangé sans chroma_format_idc (id 7, coupé dedans) ou sans profondeurs
    // (id 0, coupé après chroma_format_idc) : le PPS ne peut pas compter ses listes.
    let mut s = high();
    s.profile_idc = 244;
    s.chroma = 3;
    for id in [7u32, 0] {
        s.id = id;
        let ctx = with(&[sps_bytes(&s)[..5].to_vec()]);
        let stored = ctx.sps(u8::try_from(id).unwrap()).expect("SPS rangé");
        assert!(!stored.chroma_ok, "{id}");
        let mut b = pps();
        b.sps_id = id;
        b.ext = Some((true, Some(vec![None; 12]), 0));
        let (p, nodes, c) = both(&ctx, &pps_bytes(&b), true);
        assert_eq!(p.end, End::Complete, "{id}");
        assert!(p.faults.is_empty(), "{id}: {:?}", p.faults);
        assert_eq!(names(&nodes, "pic_scaling_list_present_flag"), 0);
        assert_eq!(
            nodes.iter().rev().find(|n| n.value.is_some()).unwrap().name,
            "rbsp_data"
        );
        assert!(!c.pps(0).unwrap().complete);
        // Sans listes : lu en entier.
        b.ext = Some((true, None, 0));
        let (p, ..) = both(&ctx, &pps_bytes(&b), true);
        assert_eq!(p.end, End::Complete);
        assert!(p.faults.is_empty());
    }
    // SPS complet : chroma_ok, et hors profils à chroma aussi.
    s.id = 0;
    assert!(with(&[sps_bytes(&s)]).sps(0).unwrap().chroma_ok);
    let mut b = high();
    b.profile_idc = 77;
    assert!(with(&[sps_bytes(&b)]).sps(0).unwrap().chroma_ok);
}

#[test]
fn pps_qp_lower_bound_needs_the_sps() {
    // Sans SPS, QpBdOffsetY est inconnu : pas de borne basse pour pic_init_qp_minus26.
    let mut b = pps();
    b.sps_id = 3;
    b.qp = [-38, 0, 0];
    let (p, ..) = both(&Context::new(), &pps_bytes(&b), true);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    // La borne haute ne dépend pas du SPS ; celle de pic_init_qs_minus26 non plus (−26).
    b.qp = [26, -27, 0];
    let (p, ..) = both(&Context::new(), &pps_bytes(&b), true);
    let qp: Vec<_> = p
        .faults
        .as_slice()
        .iter()
        .filter(|f| f.rule == &rules::PPS_QP)
        .map(|f| f.value)
        .collect();
    assert_eq!(qp, [26, -27]);
}

#[test]
fn rule_pps_slice_groups() {
    let ctx = with(&[sps_bytes(&high())]);
    let mut b = pps();
    b.groups_minus1 = 8;
    let (_, _, c) = check_rule(
        &ctx,
        &pps_bytes(&b),
        &rules::PPS_SLICE_GROUPS,
        8,
        "num_slice_groups_minus1",
        false,
    );
    assert!(c.pps(0).unwrap().picture_ok && !c.pps(0).unwrap().core_ok);
    b.groups_minus1 = 1;
    b.map_type = 7;
    check_rule(
        &ctx,
        &pps_bytes(&b),
        &rules::PPS_SLICE_GROUPS,
        7,
        "slice_group_map_type",
        false,
    );
}

#[test]
fn rule_pps_ref_idx() {
    let ctx = with(&[sps_bytes(&high())]);
    let mut b = pps();
    b.ref_idx = [32, 0];
    check_rule(
        &ctx,
        &pps_bytes(&b),
        &rules::PPS_REF_IDX,
        32,
        "num_ref_idx_l0_default_active_minus1",
        true,
    );
    b.ref_idx = [0, 40];
    let (_, _, c) = check_rule(
        &ctx,
        &pps_bytes(&b),
        &rules::PPS_REF_IDX,
        40,
        "num_ref_idx_l1_default_active_minus1",
        true,
    );
    assert_eq!(c.pps(0).unwrap().num_ref_idx_default, [1, 41]);
}

#[test]
fn rule_pps_qp() {
    let ctx8 = with(&[sps_bytes(&high())]);
    for (qp, second, value, at) in [
        ([26, 0, 0], 0, 26, "pic_init_qp_minus26"),
        ([-27, 0, 0], 0, -27, "pic_init_qp_minus26"),
        ([0, -27, 0], 0, -27, "pic_init_qs_minus26"),
        ([0, 26, 0], 0, 26, "pic_init_qs_minus26"),
        ([0, 0, 13], 0, 13, "chroma_qp_index_offset"),
        ([0, 0, -13], 0, -13, "chroma_qp_index_offset"),
        ([0, 0, 0], 13, 13, "second_chroma_qp_index_offset"),
    ] {
        let mut b = pps();
        b.qp = qp;
        b.ext = Some((false, None, second));
        check_rule(&ctx8, &pps_bytes(&b), &rules::PPS_QP, value, at, true);
    }
    // 10 bits : QpBdOffsetY = 12, pic_init_qp_minus26 descend à −38.
    let mut s = high();
    s.profile_idc = 110;
    s.depth_minus8 = (2, 2);
    let ctx10 = with(&[sps_bytes(&s)]);
    let mut b = pps();
    b.qp = [-38, 0, 0];
    let (p, ..) = both(&ctx10, &pps_bytes(&b), true);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    b.qp = [-39, 0, 0];
    check_rule(
        &ctx10,
        &pps_bytes(&b),
        &rules::PPS_QP,
        -39,
        "pic_init_qp_minus26",
        true,
    );
}

// --- Propriétés ---------------------------------------------------------------------------

fn list_strategy() -> impl Strategy<Value = Option<ListB>> {
    proptest::option::of(proptest::collection::vec(-20i32..20, 0..64))
}

fn hrd_strategy() -> impl Strategy<Value = HrdB> {
    (0u32..4, proptest::array::uniform3(0u64..32), 0u64..32).prop_map(|(c, l, t)| HrdB {
        cpb_cnt_minus1: c,
        lengths_minus1: l,
        time_offset_length: t,
        ..HrdB::default()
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
        proptest::option::of((1u32.., 1u32.., any::<bool>())),
        proptest::option::of(hrd_strategy()),
        proptest::option::of(hrd_strategy()),
        any::<bool>(),
        proptest::option::of(proptest::array::uniform6(0u32..20)),
    )
        .prop_map(
            |(aspect, overscan, signal, chroma_loc, timing, nal, vcl, ps, r)| VuiB {
                aspect,
                overscan,
                signal,
                chroma_loc,
                timing,
                nal_hrd: nal,
                vcl_hrd: vcl,
                pic_struct: ps,
                low_delay_hrd: ps,
                restriction: r,
            },
        )
}

fn sps_strategy() -> impl Strategy<Value = SpsB> {
    (
        (
            prop_oneof![
                Just(66u8),
                Just(77),
                Just(88),
                Just(100),
                Just(110),
                Just(122),
                Just(244),
                Just(44)
            ],
            0u8..64,
            10u8..=52,
            0u32..32,
            0u32..4,
            any::<bool>(),
            (0u32..=6, 0u32..=6),
            proptest::option::of(proptest::collection::vec(list_strategy(), 12)),
        ),
        (
            0u32..=12,
            0u32..3,
            0u32..=12,
            (any::<bool>(), -1000i32..1000, -1000i32..1000),
            proptest::collection::vec(-300i32..300, 0..4),
            0u32..=16,
            (0u32..200, 0u32..200),
            (any::<bool>(), any::<bool>()),
            proptest::option::of(proptest::array::uniform4(0u32..4)),
            proptest::option::of(vui_strategy()),
        ),
    )
        .prop_map(
            |(
                (profile_idc, flags, level_idc, id, chroma, sep, depth, scaling),
                (log2_fn, poc_type, lsb, t1, cycle, refs, (w, h), (fmo, mbaff), crop, vui),
            )| SpsB {
                ref_idc: 3,
                profile_idc,
                flags: flags << 2,
                level_idc,
                id,
                chroma,
                separate: sep && chroma == 3,
                depth_minus8: depth,
                scaling,
                log2_fn_minus4: log2_fn,
                poc_type,
                lsb_minus4: lsb,
                t1,
                cycle,
                cycle_count: None,
                ref_frames: refs,
                w_minus1: w,
                h_minus1: h,
                frame_mbs_only: fmo,
                mbaff,
                crop,
                vui,
            },
        )
}

fn pps_strategy() -> impl Strategy<Value = PpsB> {
    (
        (
            0u32..256,
            any::<bool>(),
            any::<bool>(),
            0u32..8,
            0u32..7,
            0u32..40,
        ),
        (
            (0u32..32, 0u32..32),
            any::<bool>(),
            0u8..3,
            (-26i32..=25, -26i32..=25, -12i32..=12),
            any::<bool>(),
            any::<bool>(),
            proptest::option::of((
                any::<bool>(),
                proptest::option::of(proptest::collection::vec(list_strategy(), 12)),
                -12i32..=12,
            )),
        ),
    )
        .prop_map(
            |((id, cabac, bottom, groups, map, size), (refs, wp, wbi, qp, deblock, red, ext))| {
                PpsB {
                    id,
                    sps_id: 0,
                    cabac,
                    bottom,
                    groups_minus1: groups,
                    map_type: map,
                    pic_size_minus1: size,
                    ref_idx: [refs.0, refs.1],
                    wp,
                    wbi,
                    qp: [qp.0, qp.1, qp.2],
                    deblock,
                    redundant: red,
                    ext,
                }
            },
        )
}

/// SPS et PPS valides, le PPS citant le SPS ; listes du PPS au nombre attendu par le SPS.
fn pair_strategy() -> impl Strategy<Value = (SpsB, PpsB)> {
    (sps_strategy(), pps_strategy()).prop_map(|(s, mut p)| {
        p.sps_id = s.id;
        let chroma = if HIGH_PROFILES.contains(&s.profile_idc) {
            s.chroma
        } else {
            1
        };
        if let Some((t8, Some(l), _)) = &mut p.ext {
            l.truncate(
                6 + if *t8 {
                    if chroma == 3 { 6 } else { 2 }
                } else {
                    0
                },
            );
        }
        (s, p)
    })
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

/// Tranche valide pour le couple (SPS, PPS) donné : aucune faute attendue.
fn slice_strategy() -> impl Strategy<Value = slice::SliceB> {
    (
        (
            0u32..10,
            any::<bool>(),
            0u64..16,
            proptest::option::of(any::<bool>()),
        ),
        (
            proptest::option::of((0u32..4, 0u32..4)),
            proptest::option::of(proptest::collection::vec((0u32..3, 0u32..8), 0..4)),
            proptest::option::of(proptest::collection::vec(
                prop_oneof![
                    (0u32..8).prop_map(|a| (1u32, vec![a])),
                    (0u32..8).prop_map(|a| (2, vec![a])),
                    (0u32..8).prop_map(|a| (3, vec![a, a])),
                    (0u32..8).prop_map(|a| (4, vec![a])),
                    Just((5, vec![])),
                    (0u32..8).prop_map(|a| (6, vec![a])),
                ],
                0..4,
            )),
            (
                0u32..=7,
                0u32..=7,
                proptest::collection::vec(
                    (
                        proptest::option::of((-128i32..128, -128i32..128)),
                        proptest::option::of(any::<[(i8, i8); 2]>()),
                    ),
                    0..4,
                ),
            ),
            (0u32..3, -6i32..=6, -6i32..=6, 0u32..=2),
        ),
    )
        .prop_map(|((st, idr, frame_num, field), (refs, rplm, mmco, w, d))| {
            let mut weights = slice::WeightsB {
                luma_denom: w.0,
                chroma_denom: w.1,
                ..slice::WeightsB::default()
            };
            let entries: Vec<_> =
                w.2.iter()
                    .map(|(l, c)| (*l, c.map(|c| c.map(|(a, b)| (i32::from(a), i32::from(b))))))
                    .collect();
            weights.lists = [entries.clone(), entries];
            slice::SliceB {
                nal_type: if idr { 5 } else { 1 },
                frame_num,
                field,
                refs: refs.map(|(a, b)| [a, b]),
                rplm: [rplm.clone(), rplm],
                weights,
                mmco: if idr { None } else { mmco },
                deblock: (d.0, d.1, d.2),
                cabac_init: d.3,
                ..slice::slice(st)
            }
        })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[ma_trace::covers("SYN.TREE.02")]
    #[test]
    fn leaf_lengths_sum_to_the_unescaped_unit((s, p) in pair_strategy(), b in slice_strategy()) {
        let mut ctx = Context::new();
        check_whole_tree(&mut ctx, &sps_bytes(&s));
        check_whole_tree(&mut ctx, &pps_bytes(&p));
        let b = slice::fit(b, &p);
        check_whole_tree(&mut ctx, &slice::slice_bytes(&s, &p, &b));
    }

    #[test]
    fn fast_and_tree_agree(
        (s, p) in pair_strategy(),
        b in slice_strategy(),
        flips in proptest::collection::vec((0usize..5, any::<usize>()), 0..=8),
        cut in proptest::option::of((0usize..5, any::<usize>())),
        whole in any::<bool>(),
    ) {
        let sei = sei::sei_nal(&[
            (6, sei::recovery(2)),
            (4, sei::ga94()),
            (5, (0..18).collect()),
            (1, sei::pic_timing(true)),
        ]);
        let mut units = vec![
            sps_bytes(&s),
            pps_bytes(&p),
            unit(0x09, &[1], 3),
            slice::slice_bytes(&s, &p, &slice::fit(b, &p)),
            sei,
        ];
        mutate(&mut units, &flips, cut);
        let mut cf = Context::new();
        let mut ct = Context::new();
        cf.set_sei_sps(u8::try_from(s.id).ok());
        ct.set_sei_sps(u8::try_from(s.id).ok());
        for u in &units {
            let pf = cf.parse(u, whole, &mut Fast);
            let mut t = TreeRecorder::default();
            let pt = ct.parse(u, whole, &mut t);
            prop_assert_eq!(&pf, &pt);
            prop_assert_eq!(&cf, &ct);
            // Toute faute est marquée sur un nœud de l'arbre.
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
            Just(0x67u8), Just(0x68), Just(0x09), Just(0x0C), Just(0x65), Just(0x41), Just(0x06),
            any::<u8>()
        ],
        rest in proptest::collection::vec(any::<u8>(), 0..96),
        whole in any::<bool>(),
    ) {
        let mut ctx = with(&[sps_bytes(&sei::hinted_sps()), pps_bytes(&pps())]);
        ctx.set_sei_sps(Some(0));
        let mut nal = vec![head];
        nal.extend(rest);
        let _ = ctx.parse(&nal, whole, &mut Fast);
        let _ = ctx.parse(&nal, whole, &mut TreeRecorder::default());
        let mut pps = vec![0x68];
        pps.extend(&nal[1..]);
        let _ = ctx.parse(&pps, whole, &mut TreeRecorder::default());
    }
}

#[test]
fn catalog_is_complete() {
    let locales = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
    let issues = ma_testkit::check_catalog(crate::MESSAGES, &locales);
    assert!(issues.is_empty(), "{issues:?}");
    assert_eq!(rules::ALL.len(), crate::MESSAGES.len());
    for (r, d) in rules::ALL.iter().zip(crate::MESSAGES) {
        assert_eq!(&r.def, d);
        assert_eq!(d.params, ["clause", "value"]);
        assert!(r.clause.starts_with("H.264 §"), "{}", r.clause);
        assert!(d.id.starts_with("syn-h264-"), "{}", d.id);
    }
    let ids: std::collections::BTreeSet<_> = crate::MESSAGES.iter().map(|d| d.id).collect();
    assert_eq!(ids.len(), crate::MESSAGES.len());
    assert_eq!(crate::SUB_FAMILY, "h264");
}

#[test]
fn recorder_is_generic() {
    fn takes<R: Recorder>(c: &mut Context, r: &mut R) -> Parsed {
        c.parse(&[0x09, 0x30], true, r)
    }
    assert_eq!(
        takes(&mut Context::new(), &mut Fast).unit,
        Unit::Aud {
            primary_pic_type: 1
        }
    );
}
