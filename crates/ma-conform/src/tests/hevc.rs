//! HEVC.

use ma_bits::{BitWriter, escape};

use super::*;

/// Jeux d'une séquence 256 × 128 (CTB de 16), POC sur 8 bits.
#[allow(clippy::struct_excessive_bools)] // drapeaux de la syntaxe
pub struct SetsB {
    pub profile_idc: u8,
    /// Drapeaux de compatibilité des profils cités.
    pub compat: Vec<u8>,
    pub frame_only: bool,
    /// Drapeaux de l'extension de plage, `max_12bit` en bit 8, `lower_bit_rate` en bit 0.
    pub constraints: u16,
    pub level_idc: u8,
    pub chroma: u32,
    pub depth: u32,
    pub dpb: u32,
    /// Colonnes de tuiles uniformes.
    pub tiles: Option<u32>,
    pub wavefront: bool,
    pub field_seq: bool,
    /// `separate_colour_plane_flag` (4:4:4).
    pub separate: bool,
    /// `sps_max_num_reorder_pics`.
    pub reorder: u32,
    /// `output_flag_present_flag`.
    pub output_flag: bool,
}

impl Default for SetsB {
    fn default() -> Self {
        SetsB {
            profile_idc: 1,
            compat: vec![1, 2],
            frame_only: false,
            constraints: 0,
            level_idc: 93,
            chroma: 1,
            depth: 8,
            dpb: 4,
            tiles: None,
            wavefront: false,
            field_seq: false,
            separate: false,
            reorder: 0,
            output_flag: false,
        }
    }
}

fn nal(t: u8) -> BitWriter {
    let mut w = BitWriter::new();
    w.u(8, u64::from(t) << 1);
    w.u(8, 1);
    w
}

fn ptl(w: &mut BitWriter, b: &SetsB) {
    w.u(2, 0);
    w.u(1, 0);
    w.u(5, u64::from(b.profile_idc));
    for j in 0..32 {
        w.u(1, u64::from(b.compat.contains(&j)));
    }
    w.u(1, 1);
    w.u(1, 0);
    w.u(1, 0);
    w.u(1, u64::from(b.frame_only));
    w.u(9, u64::from(b.constraints));
    w.u(34, 0);
    w.u(1, 0);
    w.u(8, u64::from(b.level_idc));
}

/// VPS, SPS, PPS d'identifiant 0.
pub fn sets(b: &SetsB) -> Vec<Vec<u8>> {
    let mut v = nal(32);
    v.u(4, 0);
    v.u(2, 3);
    v.u(6, 0);
    v.u(3, 0);
    v.u(1, 1);
    v.u(16, 0xFFFF);
    ptl(&mut v, b);
    v.u(1, 1);
    v.ue(b.dpb - 1);
    v.ue(b.reorder);
    v.ue(0);
    v.u(6, 0);
    v.ue(0);
    v.u(1, 0);
    v.u(1, 0);

    let mut s = nal(33);
    s.u(4, 0);
    s.u(3, 0);
    s.u(1, 1);
    ptl(&mut s, b);
    s.ue(0);
    s.ue(b.chroma);
    if b.chroma == 3 {
        s.u(1, u64::from(b.separate));
    }
    s.ue(256);
    s.ue(128);
    s.u(1, 0);
    s.ue(b.depth - 8);
    s.ue(b.depth - 8);
    s.ue(4);
    s.u(1, 1);
    s.ue(b.dpb - 1);
    s.ue(b.reorder);
    s.ue(0);
    s.ue(0); // CB min 8
    s.ue(1); // CTB 16
    s.ue(0);
    s.ue(1);
    s.ue(0);
    s.ue(0);
    s.u(4, 0); // listes, AMP, SAO, PCM
    s.ue(0); // st_rps
    s.u(1, 0);
    s.u(2, 0);
    s.u(1, u64::from(b.field_seq));
    if b.field_seq {
        s.u(4, 0); // aspect, overscan, signal, chroma_loc
        s.u(3, 0b011); // neutral_chroma, field_seq, frame_field_info
        s.u(3, 0); // fenêtre, temps, restriction
    }
    s.u(1, 0);

    let mut p = nal(34);
    p.ue(0);
    p.ue(0);
    p.u(1, 0);
    p.u(1, u64::from(b.output_flag));
    p.u(3, 0);
    p.u(2, 0);
    p.ue(0);
    p.ue(0);
    p.se(0);
    p.u(3, 0); // intra contraint, transform_skip, cu_qp_delta
    p.se(0);
    p.se(0);
    p.u(4, 0); // slice_chroma_qp, wp, wbp, transquant_bypass
    p.u(1, u64::from(b.tiles.is_some()));
    p.u(1, u64::from(b.wavefront));
    if let Some(c) = b.tiles {
        p.ue(c - 1);
        p.ue(0);
        p.u(1, 1);
        p.u(1, 0);
    }
    p.u(1, 0);
    p.u(1, 0);
    p.u(1, 0);
    p.u(1, 0);
    p.ue(0);
    p.u(1, 0);
    p.u(1, 0);
    [v, s, p].map(|w| escape(&w.finish())).to_vec()
}

/// Slice d'un type de NAL ; `first` : premier segment de l'image.
fn slice(t: u8, first: bool) -> Vec<u8> {
    slice_of(t, first, 0)
}

fn slice_of(t: u8, first: bool, pps_id: u32) -> Vec<u8> {
    let mut w = nal(t);
    w.u(1, u64::from(first));
    if t >= 16 {
        w.u(1, 0);
    }
    w.ue(pps_id);
    if !first {
        w.u(7, 64); // slice_segment_address : 128 CTB
    }
    w.ue(if t >= 16 { 2 } else { 1 });
    w.u(32, 0xA5A5_A5A5);
    escape(&w.finish())
}

/// 1er segment d'une image P (I si IRAP), POC sur 8 bits ; `output` : `pic_output_flag`, si le PPS
/// l'annonce.
pub fn pic(t: u8, poc: i32, output: Option<bool>) -> Vec<u8> {
    let mut w = nal(t);
    w.u(1, 1);
    if t >= 16 {
        w.u(1, 0);
    }
    w.ue(0);
    w.ue(if t >= 16 { 2 } else { 1 });
    if let Some(o) = output {
        w.u(1, u64::from(o));
    }
    if !matches!(t, 19 | 20) {
        w.u(8, u64::from(poc.rem_euclid(256).unsigned_abs()));
        w.u(1, 0); // ensemble de références du SPS
        w.ue(0);
        w.ue(0);
    }
    w.u(32, 0xA5A5_A5A5);
    escape(&w.finish())
}

/// Seule slice d'une image IDR.
pub fn idr_slice() -> Vec<u8> {
    slice(19, true)
}

/// Segment d'une image de référence ; `first` : le premier de l'image.
pub fn trail_slice(first: bool) -> Vec<u8> {
    slice(1, first)
}

fn small(t: u8) -> Vec<u8> {
    vec![t << 1, 1, 0x50]
}

fn sei(t: u8) -> Vec<u8> {
    vec![t << 1, 1, 5, 2, 0x51, 0x52, 0x80]
}

const AUD: u8 = 35;
const EOS: u8 = 36;
const EOB: u8 = 37;
const PREFIX: u8 = 39;
const SUFFIX: u8 = 40;

fn idr_of(b: &SetsB) -> Au {
    let mut au = vec![small(AUD)];
    au.extend(sets(b));
    au.push(slice(19, true));
    au
}

fn after_idr(au: Au) -> Vec<Finding> {
    run(Codec::Hevc, &[idr_of(&SetsB::default()), au])
}

/// Le VPS, le SPS et le PPS fabriqués se lisent en entier, sans faute.
#[test]
fn built_sets_are_clean() {
    for b in [
        SetsB::default(),
        SetsB {
            chroma: 3,
            depth: 12,
            tiles: Some(2),
            wavefront: true,
            field_seq: true,
            ..SetsB::default()
        },
    ] {
        let mut cx = ma_h265::Context::new();
        for u in sets(&b) {
            let p = cx.parse(&ma_bits::rbsp(&u).data, true, &mut ma_bits::Fast);
            assert!(
                p.faults.is_empty() && p.end == ma_bits::End::Complete,
                "{p:?}"
            );
        }
        let s = cx.sps(0).unwrap();
        assert_eq!((s.width, s.log2_ctb, s.ptl.level_idc), (256, 4, 93));
        assert_eq!(s.vui.as_ref().is_some_and(|v| v.field_seq), b.field_seq);
        assert_eq!(cx.pps(0).unwrap().tiles.is_some(), b.tiles.is_some());
    }
}

#[covers("VCONF.ORDER.02")]
#[test]
fn hevc_suffix_early() {
    let out = after_idr(vec![small(AUD), sei(SUFFIX), slice(1, true)]);
    let f = only(&out, "vid-order-suffix-early");
    params_error(f);
    assert_eq!((f.decode_idx, uint(f, "rank")), (1, 2));
    assert_eq!(text(f, "unit"), "SUFFIX_SEI_NUT");
    assert_eq!(text(f, "clause"), "H.265 §7.4.2.4.4");

    assert_eq!(after_idr(vec![small(AUD), slice(1, true), sei(SUFFIX)]), []);
    // Entre deux slices d'une image : après la 1re, donc à sa place.
    assert_eq!(
        after_idr(vec![slice(1, true), sei(SUFFIX), slice(1, false)]),
        []
    );
}

#[covers("VCONF.ORDER.02")]
#[test]
fn hevc_aud_misplaced() {
    let out = after_idr(vec![sei(PREFIX), small(AUD), slice(1, true)]);
    let f = only(&out, "vid-order-aud");
    assert_eq!(
        (text(f, "reason"), text(f, "unit")),
        ("late", "PREFIX_SEI_NUT")
    );
    let out = after_idr(vec![
        small(AUD),
        slice(1, true),
        small(AUD),
        slice(1, false),
    ]);
    let f = only(&out, "vid-order-aud");
    assert_eq!((text(f, "reason"), uint(f, "rank")), ("inside", 3));
    // La même faute, coupée en deux entrées par l'index.
    let out = run(
        Codec::Hevc,
        &[
            idr_of(&SetsB::default()),
            vec![slice(1, true)],
            vec![small(AUD), slice(1, false)],
        ],
    );
    assert_eq!(text(only(&out, "vid-order-aud"), "reason"), "inside");
}

/// Une SEI de tête entre deux slices d'une image est permise (unités de décodage) : elle ne doit
/// seulement pas suivre la dernière.
#[covers("VCONF.ORDER.02")]
#[test]
fn hevc_prefix_late() {
    let mid = vec![slice(1, true), sei(PREFIX), slice(1, false)];
    assert_eq!(after_idr(mid), []);
    let next = vec![small(AUD), slice(1, true)];
    let first = idr_of(&SetsB::default());
    let late = vec![slice(1, true), sei(PREFIX)];
    let out = run(Codec::Hevc, &[first.clone(), late.clone(), next]);
    let f = only(&out, "vid-order-prefix-late");
    assert_eq!((f.decode_idx, uint(f, "rank")), (1, 2));
    assert_eq!(text(f, "unit"), "PREFIX_SEI_NUT");
    // Séquence ouverte entre les deux : le constat reste à la séquence de son image.
    let facts = {
        let mut cx = ma_h265::Context::new();
        for u in sets(&SetsB::default()) {
            cx.parse(&ma_bits::rbsp(&u).data, true, &mut ma_bits::Fast);
        }
        ma_h265::facts(cx.sps(0).unwrap(), None, None)
    };
    let two_sequences = |lost| {
        let mut c = checker(Codec::Hevc);
        let mut out = Vec::new();
        for (index, start) in [(0, 0), (1, 2)] {
            let seq = Sequence {
                index,
                first: start,
                last: start + 1,
            };
            c.sequence(&seq, &facts, &mut out);
            feed(
                &mut c,
                start,
                &annex_b(&first),
                lost && index == 1,
                &mut out,
            );
            feed(&mut c, start + 1, &annex_b(&late), false, &mut out);
        }
        let keys: Vec<_> = c
            .counts()
            .iter()
            .map(|(k, _)| (k.sequence, k.decode_idx))
            .collect();
        (ids(&out), keys)
    };
    let want = (vec![("vid-order-prefix-late", 1)], vec![(0, 1)]);
    assert_eq!(two_sequences(false), want);
    // L'entrée suivante est abîmée : la slice qui manque a pu être perdue.
    assert_eq!(two_sequences(true), (vec![], vec![]));
    // Slice d'une autre couche après l'unité de tête : elle reste dans l'access unit.
    let mut layer = slice(1, true);
    layer[1] = 0x09;
    let two_layers = vec![slice(1, true), sei(PREFIX), layer];
    assert_eq!(
        run(Codec::Hevc, &[first.clone(), two_layers, first.clone()]),
        []
    );
    // Entrée coupée à la borne : la slice qui suit n'a pas été lue.
    let mut long = vec![slice(1, true)];
    long.resize(MAX_AU_UNITS, sei(PREFIX));
    long.push(slice(1, false));
    assert_eq!(run(Codec::Hevc, &[first.clone(), long, first.clone()]), []);
    // Dernière entrée : l'unité peut ouvrir une image que la fin du fichier a coupée.
    assert_eq!(run(Codec::Hevc, &[first, late]), []);
}

#[covers("VCONF.ORDER.02")]
#[test]
fn hevc_unit_after_end() {
    let out = after_idr(vec![slice(1, true), small(EOS), sei(SUFFIX)]);
    let f = only(&out, "vid-order-end");
    assert_eq!(
        (text(f, "end"), text(f, "unit")),
        ("sequence", "SUFFIX_SEI_NUT")
    );
    let out = after_idr(vec![slice(1, true), small(EOB), small(38)]);
    assert_eq!(text(only(&out, "vid-order-end"), "end"), "stream");
    assert_eq!(after_idr(vec![slice(1, true), small(EOS), small(EOB)]), []);
}

#[covers("VCONF.ORDER.02")]
#[test]
fn hevc_param_unavailable() {
    let out = after_idr(vec![slice_of(1, true, 2)]);
    let f = only(&out, "vid-order-param-unavailable");
    assert_eq!((text(f, "set"), uint(f, "id")), ("PPS", 2));
    assert_eq!(text(f, "clause"), "H.265 §7.4.2.4.2");
    assert_eq!(run(Codec::Hevc, &[vec![slice_of(1, true, 2)]]), []);
    // Capture commencée hors d'un point d'accès, puis IDR : le PPS 2 a pu passer avant.
    let mut open = idr_of(&SetsB::default());
    open[4] = slice(1, true);
    let cites_2 = vec![slice_of(1, true, 2)];
    let idr = idr_of(&SetsB::default());
    assert_eq!(run(Codec::Hevc, &[open, idr, cites_2]), []);
    // Image RASL de la CRA de tête : elle n'est pas décodée (§8.1.3).
    let mut cra = idr_of(&SetsB::default());
    cra[4] = slice(21, true);
    assert_eq!(run(Codec::Hevc, &[cra, vec![slice_of(9, true, 2)]]), []);
}

/// `separate_colour_plane_flag` : interdit aux extensions de plage (§A.3.5).
#[covers("VCONF.PROFILE.01")]
#[test]
fn separate_planes_in_range_extensions() {
    let b = |separate| SetsB {
        profile_idc: 4,
        compat: vec![4],
        constraints: 0b1_1000_0001,
        chroma: 3,
        depth: 10,
        separate,
        ..SetsB::default()
    };
    assert_eq!(
        tools(&b(true)),
        [hit("vid-profile-tool", "separate_planes", "Main 4:4:4 10")]
    );
    assert_eq!(tools(&b(false)), []);
}

fn tools(b: &SetsB) -> Vec<(&'static str, String, String)> {
    run(Codec::Hevc, &[idr_of(b), vec![slice(1, true)]])
        .iter()
        .map(|f| {
            let what = if f.rule.def.id == "vid-profile-tool" {
                "profile"
            } else {
                "claim"
            };
            (
                f.rule.def.id,
                text(f, "tool").to_owned(),
                text(f, what).to_owned(),
            )
        })
        .collect()
}

fn hit(id: &'static str, tool: &str, what: &str) -> (&'static str, String, String) {
    (id, tool.to_owned(), what.to_owned())
}

#[covers("VCONF.PROFILE.01")]
#[test]
fn ten_bits_in_hevc_main() {
    let b = SetsB {
        depth: 10,
        compat: vec![1],
        ..SetsB::default()
    };
    let out = run(Codec::Hevc, &[idr_of(&b)]);
    let f = only(&out, "vid-profile-tool");
    assert_eq!((text(f, "tool"), text(f, "profile")), ("bit_depth", "Main"));
    assert_eq!((uint(f, "value"), uint(f, "limit")), (10, 8));
    assert_eq!(f.fact, Some(FactId::BitDepth));
    assert_eq!(f.field.unwrap().field, "bit_depth_luma_minus8");
    assert_eq!(tools(&SetsB::default()), []);
}

#[covers("VCONF.PROFILE.02")]
#[test]
fn main_compat_flag_on_main10() {
    let b = |compat: &[u8], depth| SetsB {
        profile_idc: 2,
        compat: compat.to_vec(),
        depth,
        ..SetsB::default()
    };
    let out = run(Codec::Hevc, &[idr_of(&b(&[1, 2], 10))]);
    let f = only(&out, "vid-profile-constraint");
    params_error(f);
    assert_eq!(text(f, "flag"), "general_profile_compatibility_flag[1]");
    assert_eq!((text(f, "claim"), text(f, "tool")), ("Main", "bit_depth"));
    assert_eq!(f.fact, Some(FactId::Profile));
    assert_eq!(tools(&b(&[2], 10)), []);
    // Flux Main 10 codé en 8 bits : il est aussi Main.
    assert_eq!(tools(&b(&[1, 2], 8)), []);
    // Le drapeau du profil déclaré lui-même vaut 1 (§7.4.4).
    assert_eq!(
        tools(&b(&[], 10)),
        [hit("vid-profile-constraint", "flag_zero", "Main 10")]
    );
}

#[covers("VCONF.PROFILE.01")]
#[test]
fn other_hevc_tools() {
    const TOOL: &str = "vid-profile-tool";
    let b = SetsB {
        chroma: 2,
        ..SetsB::default()
    };
    assert_eq!(tools(&b)[0], hit(TOOL, "chroma", "Main"));
    let b = SetsB {
        tiles: Some(1),
        wavefront: true,
        ..SetsB::default()
    };
    assert_eq!(tools(&b), [hit(TOOL, "tiles_and_wavefronts", "Main")]);
    let b = SetsB {
        tiles: Some(2),
        ..SetsB::default()
    };
    let out = run(Codec::Hevc, &[idr_of(&b)]);
    let f = only(&out, TOOL);
    assert_eq!((text(f, "tool"), uint(f, "value")), ("tile_width", 128));
    // Main Still Picture : une image, un DPB d'une image.
    let still = |dpb| SetsB {
        profile_idc: 3,
        compat: vec![1, 2, 3],
        dpb,
        ..SetsB::default()
    };
    assert_eq!(
        tools(&still(4)),
        [
            hit(TOOL, "dpb_size", "Main Still Picture"),
            hit(TOOL, "several_pictures", "Main Still Picture")
        ]
    );
    assert_eq!(run(Codec::Hevc, &[idr_of(&still(1))]), []);
    // Trames avec general_frame_only_constraint_flag = 1.
    let b = SetsB {
        frame_only: true,
        field_seq: true,
        ..SetsB::default()
    };
    assert_eq!(
        tools(&b),
        [hit("vid-profile-constraint", "field_pictures", "frames")]
    );
}

#[covers("VCONF.PROFILE.01")]
#[test]
fn range_extension_profiles() {
    let b = |constraints, chroma, depth| SetsB {
        profile_idc: 4,
        compat: vec![4],
        constraints,
        chroma,
        depth,
        ..SetsB::default()
    };
    let c422_10 = 0b1_1010_0001;
    assert_eq!(tools(&b(c422_10, 2, 10)), []);
    assert_eq!(
        tools(&b(c422_10, 2, 12)),
        [hit("vid-profile-tool", "bit_depth", "Main 4:2:2 10")]
    );
    // Main 4:2:2 10 Intra : la 2e image n'est pas un point d'accès.
    assert_eq!(
        tools(&b(0b1_1010_0100, 2, 10)),
        [hit(
            "vid-profile-tool",
            "non_irap_pictures",
            "Main 4:2:2 10 Intra"
        )]
    );
    // Aucune ligne de la table A.2.
    let out = run(Codec::Hevc, &[idr_of(&b(0b0_1000_0000, 1, 8))]);
    assert_eq!(
        text(only(&out, "vid-profile-unjudged"), "reason"),
        "combination"
    );
}

#[covers("VCONF.PROFILE.01")]
#[test]
fn hevc_unjudged() {
    let out = |b: &SetsB| {
        let o = run(Codec::Hevc, &[idr_of(b), vec![slice(1, true)]]);
        let f = only(&o, "vid-profile-unjudged");
        assert_eq!(f.severity, Severity::Info);
        (text(f, "reason").to_owned(), text(f, "profile").to_owned())
    };
    let level = SetsB {
        level_idc: 255,
        ..SetsB::default()
    };
    assert_eq!(out(&level), ("level".into(), "Main".into()));
    let of = |profile_idc| SetsB {
        profile_idc,
        compat: vec![profile_idc],
        chroma: 3,
        ..SetsB::default()
    };
    assert_eq!(out(&of(9)), ("scope".into(), "Screen-Extended".into()));
    assert_eq!(
        out(&of(20)),
        ("unknown".into(), "general_profile_idc 20".into())
    );
}
