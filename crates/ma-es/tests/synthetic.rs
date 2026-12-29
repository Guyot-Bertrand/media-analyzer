//! Flux synthétiques (`BitWriter`) : cas qu'aucun fichier du corpus ne porte (PAFF, images de
//! champ MPEG-2, BLA, `broken_link`…), discontinuités et robustesse.

// Offsets et tailles de tests : bornés par construction.
#![allow(clippy::cast_possible_truncation)]

use ma_bits::{BitWriter, escape};
use ma_core::{Codec, Family, Param, ParamKind, PictureType, Severity};
use ma_es::{
    AuBoundary, AuEnds, AuFramer, AuMeta, EsEvent, FaultEvent, Field, FramerOptions,
    MAX_PARAM_SET_BYTES, NalLeading, ParamSet, ParamSetEvent, RapClass, SyntaxLevel, fault_message,
    first_slice_payload_offset, framer_with, sub_family,
};
use proptest::prelude::*;

/// Concatène des NAL précédés d'un code de début de 4 octets ; rend le flux et l'offset du
/// code de début de chaque NAL.
fn es(nals: &[Vec<u8>]) -> (Vec<u8>, Vec<u64>) {
    es_with(nals, &[0, 0, 0, 1])
}

fn es_with(nals: &[Vec<u8>], sc: &[u8]) -> (Vec<u8>, Vec<u64>) {
    let mut v = Vec::new();
    let mut at = Vec::new();
    for n in nals {
        at.push(v.len() as u64);
        v.extend_from_slice(sc);
        v.extend_from_slice(n);
    }
    (v, at)
}

/// Découpeur en `SyntaxLevel::Full` (le défaut est `IndexOnly`).
fn full_framer(codec: Codec) -> Box<dyn AuFramer> {
    framer_with(
        codec,
        FramerOptions {
            syntax: SyntaxLevel::Full,
        },
    )
}

fn run(codec: Codec, data: &[u8]) -> Vec<AuBoundary> {
    let mut f = full_framer(codec);
    let mut out = Vec::new();
    f.push(data, &mut out);
    f.finish(&mut out);
    out
}

/// NAL = en-tête + charge utile échappée (avec `rbsp_trailing_bits`).
fn nal(header: &[u8], w: BitWriter) -> Vec<u8> {
    let mut v = header.to_vec();
    v.extend(escape(&w.finish()));
    v
}

// ---------------------------------------------------------------- H.264

#[derive(Clone, Copy)]
struct Sps {
    id: u32,
    profile: u8,
    chroma_format_idc: u32,
    separate_colour_plane: bool,
    scaling: bool,
    log2_max_frame_num_minus4: u32,
    poc_type: u32,
    frame_mbs_only: bool,
}

const MAIN: Sps = Sps {
    id: 0,
    profile: 77,
    chroma_format_idc: 1,
    separate_colour_plane: false,
    scaling: false,
    log2_max_frame_num_minus4: 0,
    poc_type: 0,
    frame_mbs_only: true,
};

fn h264_sps(s: Sps) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(8, u64::from(s.profile));
    w.u(8, 0);
    w.u(8, 40);
    w.ue(s.id);
    if matches!(s.profile, 100 | 244) {
        w.ue(s.chroma_format_idc);
        if s.chroma_format_idc == 3 {
            w.u(1, u64::from(s.separate_colour_plane));
        }
        w.ue(0); // bit_depth_luma_minus8
        w.ue(0); // bit_depth_chroma_minus8
        w.u(1, 0); // qpprime_y_zero_transform_bypass_flag
        w.u(1, u64::from(s.scaling));
        if s.scaling {
            let lists = if s.chroma_format_idc == 3 { 12 } else { 8 };
            for i in 0..lists {
                let present = i % 3 == 0 || i == 1;
                w.u(1, u64::from(present));
                if present {
                    let size = if i < 6 { 16 } else { 64 };
                    if i == 1 {
                        // delta_scale = -8 : nextScale = 0 dès la 1re valeur (matrice par défaut).
                        w.se(-8);
                    } else {
                        // nextScale reste 8 : `size` valeurs lues.
                        for _ in 0..size {
                            w.se(0);
                        }
                    }
                }
            }
        }
    }
    w.ue(s.log2_max_frame_num_minus4);
    w.ue(s.poc_type);
    match s.poc_type {
        0 => w.ue(2),
        1 => {
            w.u(1, 0);
            w.se(-3);
            w.se(2);
            w.ue(3);
            w.se(1);
            w.se(-1);
            w.se(7);
        }
        _ => {}
    }
    w.ue(1); // max_num_ref_frames
    w.u(1, 0);
    w.ue(79);
    w.ue(44);
    w.u(1, u64::from(s.frame_mbs_only));
    if !s.frame_mbs_only {
        w.u(1, 0); // mb_adaptive_frame_field_flag
    }
    w.u(1, 1);
    w.u(1, 0);
    w.u(1, 0);
    nal(&[0x67], w)
}

fn h264_pps(pps_id: u32, sps_id: u32) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.ue(pps_id);
    w.ue(sps_id);
    w.u(1, 0);
    w.u(1, 0);
    w.ue(0);
    nal(&[0x68], w)
}

#[derive(Clone, Copy)]
struct Slice {
    nal_type: u8,
    ref_idc: u8,
    first_mb: u32,
    /// `slice_type`.
    kind: u32,
    pps_id: u32,
    /// `colour_plane_id` écrit, si présent.
    colour_plane: Option<u64>,
    frame_num_bits: u32,
    frame_num: u64,
    coding: Coding,
}

/// Champs de structure d'image écrits dans la tranche.
#[derive(Clone, Copy)]
enum Coding {
    /// `frame_mbs_only_flag = 1` : rien d'écrit.
    FrameOnly,
    /// `field_pic_flag = 0`.
    Frame,
    /// `field_pic_flag = 1`, puis `bottom_field_flag`.
    Field { bottom: bool },
}

const IDR: Slice = Slice {
    nal_type: 5,
    ref_idc: 3,
    first_mb: 0,
    kind: 7,
    pps_id: 0,
    colour_plane: None,
    frame_num_bits: 4,
    frame_num: 0,
    coding: Coding::FrameOnly,
};

fn h264_slice(s: Slice) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.ue(s.first_mb);
    w.ue(s.kind);
    w.ue(s.pps_id);
    if let Some(plane) = s.colour_plane {
        w.u(2, plane);
    }
    w.u(s.frame_num_bits, s.frame_num);
    match s.coding {
        Coding::FrameOnly => {}
        Coding::Frame => w.u(1, 0),
        Coding::Field { bottom } => {
            w.u(1, 1);
            w.u(1, u64::from(bottom));
        }
    }
    w.ue(0);
    w.u(16, 0xA5A5);
    nal(&[(s.ref_idc << 5) | s.nal_type], w)
}

fn aud() -> Vec<u8> {
    vec![0x09, 0xF0]
}

/// SEI H.264 : données utilisateur (type 5, 2 octets), puis « recovery point » si demandé.
fn h264_sei(recovery: Option<u32>) -> Vec<u8> {
    h264_sei_link(recovery, false)
}

/// SEI dont le « recovery point » porte `broken_link_flag`.
fn h264_sei_link(recovery: Option<u32>, broken_link: bool) -> Vec<u8> {
    let mut v = vec![0x06, 5, 2, 0xAA, 0xBB];
    if let Some(cnt) = recovery {
        let mut w = BitWriter::new();
        w.ue(cnt);
        w.u(1, 1);
        w.u(1, u64::from(broken_link));
        w.u(2, 0);
        let payload = w.finish();
        v.push(6);
        v.push(payload.len() as u8);
        v.extend(escape(&payload));
    }
    v.push(0x80);
    v
}

#[test]
fn h264_paff_fields_are_detected() {
    let sps = h264_sps(Sps {
        frame_mbs_only: false,
        ..MAIN
    });
    let top = h264_slice(Slice {
        coding: Coding::Field { bottom: false },
        frame_num: 3,
        ..IDR
    });
    let bottom = h264_slice(Slice {
        nal_type: 1,
        kind: 5,
        coding: Coding::Field { bottom: true },
        frame_num: 3,
        ..IDR
    });
    let (data, at) = es(&[sps, h264_pps(0, 0), top, bottom]);
    let aus = run(Codec::H264, &data);
    assert_eq!(aus.len(), 2, "{aus:?}");
    assert_eq!((aus[0].start, aus[0].end), (0, at[3]));
    assert_eq!((aus[1].start, aus[1].end), (at[3], data.len() as u64));
    assert_eq!(aus[0].meta.field, Field::Top);
    assert_eq!(aus[1].meta.field, Field::Bottom);
    assert_eq!(aus[0].meta.frame_num, Some(3));
    assert_eq!(aus[1].meta.frame_num, Some(3));
    assert_eq!(aus[0].meta.rap, RapClass::Idr);
    assert_eq!(aus[0].meta.picture, PictureType::I);
    assert_eq!(aus[1].meta.rap, RapClass::None);
    assert_eq!(aus[1].meta.picture, PictureType::P);
    assert_eq!(aus[1].meta.first_vcl_type, 1);
    assert!(aus[0].meta.params.contains(ParamSet::SPS));
    assert!(aus[0].meta.params.contains(ParamSet::PPS));
    // Image entière d'un SPS entrelacé (MBAFF ou trame) : field_pic_flag = 0.
    let frame = h264_slice(Slice {
        coding: Coding::Frame,
        ..IDR
    });
    let (data, _) = es(&[
        h264_sps(Sps {
            frame_mbs_only: false,
            ..MAIN
        }),
        h264_pps(0, 0),
        frame,
    ]);
    assert_eq!(run(Codec::H264, &data)[0].meta.field, Field::Frame);
}

#[test]
fn h264_high_profile_sps_is_parsed() {
    for (chroma, separate, poc_type) in [(3, true, 1), (1, false, 0), (3, false, 2)] {
        let sps = h264_sps(Sps {
            id: 7,
            profile: 100,
            chroma_format_idc: chroma,
            separate_colour_plane: separate,
            scaling: true,
            log2_max_frame_num_minus4: 3,
            poc_type,
            frame_mbs_only: true,
        });
        let slice = h264_slice(Slice {
            nal_type: 1,
            kind: 2,
            pps_id: 200,
            colour_plane: separate.then_some(0),
            frame_num_bits: 7,
            frame_num: 93,
            ..IDR
        });
        let (data, _) = es(&[sps, h264_pps(200, 7), slice]);
        let aus = run(Codec::H264, &data);
        assert_eq!(aus.len(), 1);
        assert_eq!(aus[0].meta.frame_num, Some(93), "chroma {chroma}");
        assert_eq!(aus[0].meta.field, Field::Frame);
        assert_eq!(aus[0].meta.picture, PictureType::I);
        // I non IDR sans SEI : pas un point d'accès.
        assert_eq!(aus[0].meta.rap, RapClass::None);
    }
}

#[test]
fn h264_separate_colour_planes_are_one_au() {
    // 4:4:4 à plans séparés (§7.4.1.2.4) : chaque plan a sa tranche `first_mb_in_slice = 0` ;
    // seule celle du plan 0 ouvre une AU.
    let sps = h264_sps(Sps {
        profile: 244,
        chroma_format_idc: 3,
        separate_colour_plane: true,
        ..MAIN
    });
    let plane = |p, nal_type| {
        h264_slice(Slice {
            nal_type,
            colour_plane: Some(p),
            frame_num: 2,
            ..IDR
        })
    };
    let (data, at) = es(&[
        sps,
        h264_pps(0, 0),
        plane(0, 5),
        plane(1, 5),
        plane(2, 5),
        plane(0, 1), // 5 : image suivante
        plane(1, 1),
        plane(2, 1),
    ]);
    let aus = run(Codec::H264, &data);
    let spans: Vec<(u64, u64)> = aus.iter().map(|a| (a.start, a.end)).collect();
    assert_eq!(spans, [(0, at[5]), (at[5], data.len() as u64)]);
    assert_eq!(aus[0].meta.rap, RapClass::Idr);
    assert_eq!(aus[0].meta.frame_num, Some(2));
    assert_eq!(aus[1].meta.first_vcl_type, 1);
}

#[test]
fn h264_missing_parameter_sets_give_defaults() {
    // PPS inconnu.
    let slice = h264_slice(Slice {
        pps_id: 5,
        coding: Coding::Field { bottom: true },
        ..IDR
    });
    let (data, _) = es(&[
        h264_sps(Sps {
            frame_mbs_only: false,
            ..MAIN
        }),
        slice,
    ]);
    let m = run(Codec::H264, &data)[0].meta;
    assert_eq!((m.field, m.frame_num), (Field::Frame, None));
    assert_eq!(m.picture, PictureType::I);
    assert_eq!(m.rap, RapClass::Idr);
    // PPS connu, SPS inconnu.
    let (data, _) = es(&[h264_pps(0, 9), h264_slice(IDR)]);
    let m = run(Codec::H264, &data)[0].meta;
    assert_eq!((m.field, m.frame_num), (Field::Frame, None));
    // Identifiants hors plage : ignorés, sans panique.
    let mut w = BitWriter::new();
    w.u(24, 0x4D_0028);
    w.ue(40);
    let (data, _) = es(&[nal(&[0x67], w), h264_pps(300, 0), h264_slice(IDR)]);
    assert_eq!(run(Codec::H264, &data)[0].meta.frame_num, None);
    // En-tête de tranche tronqué : valeurs par défaut.
    let (data, _) = es(&[h264_sps(MAIN), h264_pps(0, 0), vec![0x65, 0x88]]);
    let m = run(Codec::H264, &data)[0].meta;
    assert_eq!(m.picture, PictureType::I);
    assert_eq!(m.frame_num, None);
}

#[test]
fn h264_recovery_point_on_any_coded_picture() {
    let i = Slice {
        nal_type: 1,
        kind: 2,
        ..IDR
    };
    let au = |sei: Vec<u8>, s: Slice| {
        let (data, _) = es(&[aud(), h264_sps(MAIN), h264_pps(0, 0), sei, h264_slice(s)]);
        run(Codec::H264, &data)[0].meta
    };
    assert_eq!(
        au(h264_sei(Some(3)), i).rap,
        RapClass::Recovery {
            frame_cnt: 3,
            broken_link: false
        }
    );
    assert!(au(h264_sei(Some(3)), i).params.contains(ParamSet::SEI));
    assert!(au(h264_sei(Some(3)), i).params.contains(ParamSet::AUD));
    assert_eq!(au(h264_sei(None), i).rap, RapClass::None);
    let p = Slice { kind: 0, ..i };
    let rec3 = RapClass::Recovery {
        frame_cnt: 3,
        broken_link: false,
    };
    assert_eq!(au(h264_sei(Some(3)), p).rap, rec3);
    let b = Slice { kind: 1, ..i };
    assert_eq!(au(h264_sei(Some(3)), b).rap, rec3);
    assert_eq!(au(h264_sei(Some(3)), IDR).rap, RapClass::Idr);
    // SI (slice_type 4) = I ; SP (3) = P ; B (6).
    assert_eq!(
        au(h264_sei(None), Slice { kind: 4, ..i }).picture,
        PictureType::I
    );
    assert_eq!(
        au(h264_sei(None), Slice { kind: 3, ..i }).picture,
        PictureType::P
    );
    assert_eq!(
        au(h264_sei(None), Slice { kind: 6, ..i }).picture,
        PictureType::B
    );
    // Type et taille de charge codés sur plusieurs octets (0xFF), SEI tronqué ; l'octet de
    // charge 0b0101_1000 porte exact_match = 1 et broken_link = 1.
    let mut long = vec![0x06, 0xFF, 0x01, 0xFF, 0x00];
    long.extend(std::iter::repeat_n(0x11, 255));
    long.extend([6, 1, 0b0101_1000, 0x80]);
    assert_eq!(
        au(long, i).rap,
        RapClass::Recovery {
            frame_cnt: 1,
            broken_link: true
        }
    );
    assert_eq!(au(vec![0x06, 6, 9, 0x40], i).rap, RapClass::None);
    assert_eq!(au(vec![0x06, 0xFF], i).rap, RapClass::None);
}

#[test]
fn h264_recovery_point_without_slice_is_not_a_rap() {
    // Un SEI « recovery point » sans tranche dans l'AU : pas de point d'accès.
    let (data, _) = es(&[aud(), h264_sps(MAIN), h264_pps(0, 0), h264_sei(Some(3))]);
    assert!(
        run(Codec::H264, &data)
            .iter()
            .all(|a| a.meta.rap == RapClass::None)
    );
}

#[test]
fn h264_recovery_point_keeps_broken_link() {
    let p = Slice {
        nal_type: 1,
        kind: 0,
        ..IDR
    };
    let au = |sei: Vec<u8>, s: Slice| {
        let (data, _) = es(&[aud(), h264_sps(MAIN), h264_pps(0, 0), sei, h264_slice(s)]);
        run(Codec::H264, &data)[0].meta
    };
    assert_eq!(
        au(h264_sei_link(Some(2), true), p).rap,
        RapClass::Recovery {
            frame_cnt: 2,
            broken_link: true
        }
    );
    assert_eq!(
        au(h264_sei_link(Some(2), false), p).rap,
        RapClass::Recovery {
            frame_cnt: 2,
            broken_link: false
        }
    );
}

#[test]
fn h264_idr_with_recovery_sei_stays_idr() {
    let (data, _) = es(&[
        aud(),
        h264_sps(MAIN),
        h264_pps(0, 0),
        h264_sei_link(Some(3), true),
        h264_slice(IDR),
    ]);
    assert_eq!(run(Codec::H264, &data)[0].meta.rap, RapClass::Idr);
}

#[test]
fn h264_access_unit_boundaries() {
    let p = |first_mb, ref_idc| {
        h264_slice(Slice {
            nal_type: 1,
            ref_idc,
            first_mb,
            kind: 5,
            ..IDR
        })
    };
    let nals = vec![
        aud(),           // 0 : AU 0
        h264_sps(MAIN),  // 1
        h264_pps(0, 0),  // 2
        h264_sei(None),  // 3
        h264_slice(IDR), // 4
        h264_slice(Slice {
            first_mb: 40,
            ..IDR
        }), // 5 : 2e tranche, même AU
        h264_sei(None),  // 6 : AU 1 (SEI après une tranche)
        p(0, 2),         // 7
        p(0, 0),         // 8 : AU 2 (first_mb = 0)
        vec![0x0C, 0xFF], // 9 : bourrage (12), même AU
        h264_pps(0, 0),  // 10 : AU 3
        p(0, 1),         // 11
        vec![0x0A],      // 12 : fin de séquence, même AU
        vec![0x2E, 0x80], // 13 : NAL 14 (préfixe SVC) : AU 4
        vec![0x14, 0x80], // 14 : NAL 20, même AU
        vec![0x02, 0x80], // 15 : partition A sans en-tête lisible
    ];
    let (mut data, at) = es(&nals);
    data.extend([0, 0]); // trailing_zero_8bits
    let aus = run(Codec::H264, &data);
    let spans: Vec<(u64, u64)> = aus.iter().map(|a| (a.start, a.end)).collect();
    assert_eq!(
        spans,
        [
            (0, at[6]),
            (at[6], at[8]),
            (at[8], at[10]),
            (at[10], at[13]),
            (at[13], data.len() as u64),
        ]
    );
    assert!(aus[1].meta.reference);
    assert!(!aus[2].meta.reference);
    assert_eq!(aus[1].meta.params.labels(Codec::H264), ["SEI"]);
    assert_eq!(aus[3].meta.params.labels(Codec::H264), ["PPS"]);
    assert_eq!(aus[4].meta.first_vcl_type, 2);
    assert_eq!(aus[4].meta.picture, PictureType::P);
}

// ---------------------------------------------------------------- HEVC

fn hevc_nal(t: u8, w: BitWriter) -> Vec<u8> {
    nal(&[t << 1, 1], w)
}

fn hevc_pps(pps_id: u32, extra_bits: u64) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.ue(pps_id);
    w.ue(0);
    w.u(1, 0);
    w.u(1, 0);
    w.u(3, extra_bits);
    w.u(8, 0x5A);
    hevc_nal(34, w)
}

fn hevc_slice(t: u8, first: bool, pps_id: u32, extra_bits: u32, slice_type: u32) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(1, u64::from(first));
    if (16..=23).contains(&t) {
        w.u(1, 0);
    }
    w.ue(pps_id);
    if !first {
        w.u(6, 3); // slice_segment_address
    }
    w.u(extra_bits, 0b01);
    w.ue(slice_type);
    w.u(16, 0xA5A5);
    hevc_nal(t, w)
}

fn hevc_params() -> Vec<Vec<u8>> {
    vec![
        vec![35 << 1, 1, 0x50],
        vec![32 << 1, 1, 0x0C, 0x01, 0xFF],
        vec![33 << 1, 1, 0x01, 0x01],
        hevc_pps(0, 0),
    ]
}

/// Une AU sans aucune tranche (jeux de paramètres, AUD, SEI seuls) n'est pas une image : `finish`
/// ne la rend pas, ni seule ni après la dernière image.
#[test]
fn access_unit_without_slice_is_not_emitted() {
    let h264_params = vec![aud(), h264_sps(MAIN), h264_pps(0, 0), h264_sei(None)];
    let (data, _) = es(&h264_params);
    assert_eq!(run(Codec::H264, &data), Vec::new());

    let (data, _) = es(&hevc_params());
    assert_eq!(run(Codec::Hevc, &data), Vec::new());

    let (data, _) = mpeg2(&[SH.to_vec(), SEQ_EXT.to_vec(), gop(true, false)]);
    assert_eq!(run(Codec::Mpeg2, &data), Vec::new());

    // Après une image : les jeux de paramètres de la fin n'ouvrent pas une AU de plus.
    let mut nals = h264_params.clone();
    nals.push(h264_slice(IDR));
    nals.extend([h264_sps(MAIN), h264_pps(0, 0)]);
    let (data, at) = es(&nals);
    let spans: Vec<(u64, u64)> = run(Codec::H264, &data)
        .iter()
        .map(|a| (a.start, a.end))
        .collect();
    assert_eq!(spans, [(0, at[5])]);
}

#[test]
fn hevc_bla_is_rap() {
    for t in [16u8, 17, 18] {
        let mut nals = hevc_params();
        nals.push(hevc_slice(t, true, 0, 0, 2));
        nals.push(hevc_slice(1, true, 0, 0, 1));
        let (data, at) = es(&nals);
        let aus = run(Codec::Hevc, &data);
        assert_eq!(aus.len(), 2);
        assert_eq!((aus[0].start, aus[0].end), (0, at[5]));
        assert_eq!(aus[0].meta.rap, RapClass::Bla, "type {t}");
        assert_eq!(aus[0].meta.picture, PictureType::I);
        assert_eq!(aus[0].meta.first_vcl_type, t);
        assert!(aus[0].meta.reference);
        assert_eq!(
            aus[0].meta.params.labels(Codec::Hevc),
            ["VPS", "SPS", "PPS"]
        );
        assert_eq!(aus[1].meta.rap, RapClass::None);
        assert_eq!(aus[1].meta.picture, PictureType::P);
    }
    for (t, rap) in [
        (19, RapClass::Idr),
        (20, RapClass::Idr),
        (21, RapClass::Cra),
    ] {
        let mut nals = hevc_params();
        nals.push(hevc_slice(t, true, 0, 0, 2));
        assert_eq!(run(Codec::Hevc, &es(&nals).0)[0].meta.rap, rap);
    }
}

#[test]
fn hevc_slice_type_uses_pps_extra_bits() {
    // PPS 3 : 2 bits d'en-tête supplémentaires ; slice_type 0 (B) n'est lu juste qu'en les
    // sautant.
    let (data, _) = es(&[hevc_pps(3, 2), hevc_slice(1, true, 3, 2, 0)]);
    assert_eq!(run(Codec::Hevc, &data)[0].meta.picture, PictureType::B);
    let (data, _) = es(&[hevc_pps(3, 0), hevc_slice(1, true, 3, 0, 2)]);
    assert_eq!(run(Codec::Hevc, &data)[0].meta.picture, PictureType::I);
    // IRAP : `no_output_of_prior_pics_flag` précède `slice_pic_parameter_set_id`. Une IRAP ne
    // porte que des tranches I ; le `slice_type` B ci-dessous est volontairement non conforme,
    // pour que le test distingue : sans le saut de ce drapeau, `pps_id` se lit 7 (inconnu) et le
    // type retombe à I.
    let (data, _) = es(&[hevc_pps(3, 2), hevc_slice(21, true, 3, 2, 0)]);
    let m = run(Codec::Hevc, &data)[0].meta;
    assert_eq!((m.picture, m.rap), (PictureType::B, RapClass::Cra));
    // PPS inconnu : P, ou I pour une IRAP.
    let (data, _) = es(&[hevc_slice(1, true, 9, 0, 0)]);
    assert_eq!(run(Codec::Hevc, &data)[0].meta.picture, PictureType::P);
    let (data, _) = es(&[hevc_slice(19, true, 9, 0, 0)]);
    let m = run(Codec::Hevc, &data)[0].meta;
    assert_eq!((m.picture, m.rap), (PictureType::I, RapClass::Idr));
    // PPS hors plage, en-tête tronqué : sans panique, valeurs par défaut.
    let (data, _) = es(&[hevc_pps(64, 0), vec![1 << 1, 1, 0x80]]);
    assert_eq!(run(Codec::Hevc, &data)[0].meta.picture, PictureType::P);
    let (data, _) = es(&[vec![1 << 1]]);
    assert_eq!(run(Codec::Hevc, &data), Vec::<AuBoundary>::new());
}

#[test]
fn hevc_leading_reference_and_boundaries() {
    let nals = vec![
        vec![35 << 1, 1, 0x50],         // 0 : AU 0
        hevc_pps(0, 0),                 // 1
        hevc_slice(21, true, 0, 0, 2),  // 2 : CRA
        hevc_slice(21, false, 0, 0, 2), // 3 : 2e tranche
        vec![40 << 1, 1, 0x80],         // 4 : SEI suffixe, même AU
        hevc_slice(8, true, 0, 0, 0),   // 5 : AU 1, RASL_N
        hevc_slice(7, true, 0, 0, 1),   // 6 : AU 2, RADL_R
        vec![39 << 1, 1, 0x80],         // 7 : AU 3, SEI préfixe
        hevc_slice(0, true, 0, 0, 1),   // 8 : TRAIL_N
        vec![38 << 1, 1],               // 9 : bourrage, même AU
        vec![36 << 1, 1],               // 10 : fin de séquence, même AU
        vec![48 << 1, 1, 0x80],         // 11 : AU 4 (non spécifié 48)
        hevc_slice(9, true, 0, 0, 0),   // 12 : RASL_R
        hevc_slice(6, true, 0, 0, 0),   // 13 : AU 5, RADL_N
    ];
    let (data, at) = es(&nals);
    let aus = run(Codec::Hevc, &data);
    let spans: Vec<(u64, u64)> = aus.iter().map(|a| (a.start, a.end)).collect();
    assert_eq!(
        spans,
        [
            (0, at[5]),
            (at[5], at[6]),
            (at[6], at[7]),
            (at[7], at[11]),
            (at[11], at[13]),
            (at[13], data.len() as u64),
        ]
    );
    let m: Vec<AuMeta> = aus.iter().map(|a| a.meta).collect();
    assert_eq!(m[0].rap, RapClass::Cra);
    assert_eq!(m[0].params.labels(Codec::Hevc), ["PPS", "SEI"]);
    assert_eq!(
        (m[1].leading, m[1].reference, m[1].picture),
        (Some(NalLeading::Skippable), false, PictureType::B)
    );
    assert_eq!(
        (m[2].leading, m[2].reference),
        (Some(NalLeading::Decodable), true)
    );
    assert_eq!((m[3].leading, m[3].reference), (None, false));
    assert_eq!(m[3].params.labels(Codec::Hevc), ["SEI"]);
    assert_eq!(
        (m[4].leading, m[4].reference),
        (Some(NalLeading::Skippable), true)
    );
    assert_eq!(
        (m[5].leading, m[5].reference),
        (Some(NalLeading::Decodable), false)
    );
    assert!(
        m.iter()
            .all(|x| x.field == Field::Frame && x.frame_num.is_none())
    );
}

// ---------------------------------------------------------------- MPEG-2

const SH: [u8; 9] = [0xB3, 0x2D, 0x02, 0x40, 0x13, 0xFF, 0xFF, 0xE0, 0x18];
const SEQ_EXT: [u8; 7] = [0xB5, 0x14, 0x8A, 0x00, 0x01, 0x00, 0x00];
const SLICE: [u8; 4] = [0x01, 0x2B, 0x7E, 0x7F];

fn gop(closed: bool, broken: bool) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(25, 0x0800);
    w.u(1, u64::from(closed));
    w.u(1, u64::from(broken));
    w.u(5, 0);
    let mut v = vec![0xB8];
    v.extend(w.finish());
    v
}

fn picture(pct: u64) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(10, 5);
    w.u(3, pct);
    w.u(16, 0xFFFF);
    if pct >= 2 {
        w.u(4, 7);
    }
    if pct == 3 {
        w.u(4, 7);
    }
    let mut v = vec![0x00];
    v.extend(w.finish());
    v
}

fn pce(structure: u64) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(4, 8);
    w.u(16, 0xFFFF);
    w.u(2, 0);
    w.u(2, structure);
    w.u(8, 0x80);
    let mut v = vec![0xB5];
    v.extend(w.finish());
    v
}

fn mpeg2(nals: &[Vec<u8>]) -> (Vec<u8>, Vec<u64>) {
    es_with(nals, &[0, 0, 1])
}

#[test]
fn mpeg2_field_pictures_are_detected() {
    let nals = vec![
        SH.to_vec(),
        SEQ_EXT.to_vec(),
        gop(true, false),
        picture(1),
        pce(1),
        SLICE.to_vec(),
        SLICE.to_vec(),
        picture(2), // 7 : 2e champ
        pce(2),
        SLICE.to_vec(),
        picture(3), // 10 : image entière
        pce(3),
        SLICE.to_vec(),
    ];
    let (data, at) = mpeg2(&nals);
    let aus = run(Codec::Mpeg2, &data);
    let spans: Vec<(u64, u64)> = aus.iter().map(|a| (a.start, a.end)).collect();
    assert_eq!(
        spans,
        [(0, at[7]), (at[7], at[10]), (at[10], data.len() as u64)]
    );
    let f: Vec<Field> = aus.iter().map(|a| a.meta.field).collect();
    assert_eq!(f, [Field::Top, Field::Bottom, Field::Frame]);
    assert_eq!(
        aus[0].meta.rap,
        RapClass::Intra {
            closed_gop: true,
            broken_link: false
        }
    );
    assert_eq!(aus[0].meta.params.labels(Codec::Mpeg2), ["SH", "GH"]);
    assert!(aus[0].meta.params.contains(ParamSet::SEQ_EXT));
    let p: Vec<(PictureType, bool)> = aus
        .iter()
        .map(|a| (a.meta.picture, a.meta.reference))
        .collect();
    assert_eq!(
        p,
        [
            (PictureType::I, true),
            (PictureType::P, true),
            (PictureType::B, false)
        ]
    );
    assert_eq!(aus[1].meta.rap, RapClass::None);
}

/// MPEG-2 : le code de début fait toujours 3 octets (`00 00 01`). Un octet nul qui le précède
/// est la fin de la tranche précédente (donnée ou bourrage), jamais le début de l'AU suivante :
/// le donner à l'AU suivante tronque la dernière tranche (constaté sur `mpeg2_576i_closed`,
/// image 26 : macroblocs du coin inférieur droit faux, comme `ffmpeg` le place).
#[test]
fn mpeg2_zero_byte_before_a_start_code_stays_in_the_previous_au() {
    let mut slice_ending_in_zero = SLICE.to_vec();
    slice_ending_in_zero.extend_from_slice(&[0x5A, 0x00]);
    let nals = vec![
        SH.to_vec(),
        SEQ_EXT.to_vec(),
        gop(true, false),
        picture(1),
        slice_ending_in_zero.clone(),
        picture(2), // 5
        slice_ending_in_zero,
        picture(2), // 7
        SLICE.to_vec(),
    ];
    let (data, at) = mpeg2(&nals);
    let spans: Vec<(u64, u64)> = run(Codec::Mpeg2, &data)
        .iter()
        .map(|a| (a.start, a.end))
        .collect();
    assert_eq!(
        spans,
        [(0, at[5]), (at[5], at[7]), (at[7], data.len() as u64)]
    );
    // H.264 et HEVC gardent le `zero_byte` du code de 4 octets dans l'AU qui suit.
}

#[test]
fn mpeg2_broken_link_is_reported() {
    let (data, _) = mpeg2(&[gop(false, true), picture(1), SLICE.to_vec()]);
    let m = run(Codec::Mpeg2, &data)[0].meta;
    assert_eq!(
        m.rap,
        RapClass::Intra {
            closed_gop: false,
            broken_link: true
        }
    );
    assert_eq!(m.params.labels(Codec::Mpeg2), ["GH"]);
    // En-tête de séquence sans GOP : point d'accès, drapeaux à faux.
    let (data, _) = mpeg2(&[SH.to_vec(), picture(1), SLICE.to_vec()]);
    assert_eq!(
        run(Codec::Mpeg2, &data)[0].meta.rap,
        RapClass::Intra {
            closed_gop: false,
            broken_link: false
        }
    );
    // I seule : pas un point d'accès ; D (4) = I ; type 0 ou en-tête tronqué : P.
    let one = |nals: &[Vec<u8>]| run(Codec::Mpeg2, &mpeg2(nals).0)[0].meta;
    assert_eq!(one(&[picture(1), SLICE.to_vec()]).rap, RapClass::None);
    assert_eq!(one(&[picture(4), SLICE.to_vec()]).picture, PictureType::I);
    assert_eq!(one(&[picture(0), SLICE.to_vec()]).picture, PictureType::P);
    assert_eq!(
        one(&[vec![0x00, 0x01], SLICE.to_vec()]).picture,
        PictureType::P
    );
    // GOP tronqué, extensions tronquée ou inconnue : sans effet.
    let m = one(&[
        vec![0xB8, 0x00],
        picture(1),
        vec![0xB5],
        vec![0xB5, 0x20, 0x00],
        vec![0xB5, 0x80],
        vec![0xB2, 0x41, 0x42],
        SLICE.to_vec(),
        vec![0xB7],
    ]);
    assert_eq!(
        (m.rap, m.field),
        (
            RapClass::Intra {
                closed_gop: false,
                broken_link: false
            },
            Field::Frame
        )
    );
}

// ---------------------------------------------------------------- découpage commun

fn h264_au(slice_type_p: bool) -> Vec<Vec<u8>> {
    let s = if slice_type_p {
        h264_slice(Slice {
            nal_type: 1,
            kind: 5,
            ..IDR
        })
    } else {
        h264_slice(IDR)
    };
    vec![aud(), s]
}

#[test]
fn boundaries_follow_start_codes() {
    // Octets parasites avant le 1er code de début, codes de 3 octets, zéros de fin.
    let mut nals = vec![h264_sps(MAIN), h264_pps(0, 0)];
    nals.extend(h264_au(false));
    nals.extend(h264_au(true));
    let (body, at) = es_with(&nals, &[0, 0, 1]);
    let mut data = vec![0x55, 0xAA, 0x00, 0x01, 0x07];
    let skip = data.len() as u64;
    data.extend(&body);
    data.extend([0, 0, 0]);
    let aus = run(Codec::H264, &data);
    let spans: Vec<(u64, u64)> = aus.iter().map(|a| (a.start, a.end)).collect();
    assert_eq!(
        spans,
        [(skip, skip + at[4]), (skip + at[4], data.len() as u64)]
    );
    // Flux vide ou sans code de début : aucune AU.
    assert_eq!(run(Codec::H264, &[]), Vec::<AuBoundary>::new());
    assert_eq!(run(Codec::Hevc, &[0; 100]), Vec::<AuBoundary>::new());
}

#[test]
fn param_set_api() {
    let mut p = ParamSet::EMPTY;
    assert!(p.contains(ParamSet::EMPTY));
    assert!(!p.contains(ParamSet::SPS));
    p.insert(ParamSet::SPS);
    p.insert(ParamSet::GOP_HEADER);
    assert!(p.contains(ParamSet::SPS));
    assert_eq!(p.labels(Codec::H264), ["SPS"]);
    assert_eq!(p.labels(Codec::Mpeg2), ["GH"]);
    assert_eq!(ParamSet::default(), ParamSet::EMPTY);
    assert_eq!(AuMeta::default().picture, PictureType::P);
    assert_eq!(Field::default(), Field::Frame);
    assert_eq!(RapClass::default(), RapClass::None);
}

#[test]
fn slice_payload_offsets() {
    let au = |nals: &[&[u8]]| {
        let mut v = Vec::new();
        for n in nals {
            v.extend_from_slice(&[0, 0, 0, 1]);
            v.extend_from_slice(n);
        }
        v
    };
    let h264 = au(&[&[0x67, 1], &[0x65, 0x88, 9]]);
    assert_eq!(
        first_slice_payload_offset(Codec::H264, &h264),
        Some(4 + 2 + 4 + 1)
    );
    let hevc = au(&[&[0x40, 1, 9], &[19 << 1, 1, 9]]);
    assert_eq!(
        first_slice_payload_offset(Codec::Hevc, &hevc),
        Some(4 + 3 + 4 + 2)
    );
    let mpeg2 = au(&[&[0xB3, 1], &[0x00, 0, 8, 0], &[0x01, 5]]);
    assert_eq!(
        first_slice_payload_offset(Codec::Mpeg2, &mpeg2),
        Some(4 + 2 + 4 + 4 + 4 + 1)
    );
    assert_eq!(
        first_slice_payload_offset(Codec::H264, &au(&[&[0x67, 1]])),
        None
    );
    assert_eq!(
        first_slice_payload_offset(Codec::Hevc, &au(&[&[0x40, 1]])),
        None
    );
    assert_eq!(first_slice_payload_offset(Codec::Mpeg2, &[1, 2, 3]), None);
    assert_eq!(first_slice_payload_offset(Codec::H264, &[0, 0, 1]), None);
}

// ---------------------------------------------------------------- sous-titres CEA-608/708

/// Charge `user_data_registered_itu_t_t35` : pays, fournisseur, identifiant, type, puis des
/// `cc_data` (dont des octets nuls, qui obligent à échapper le NAL).
fn t35(country: u8, provider: u16, id: [u8; 4], type_code: u8) -> Vec<u8> {
    let mut v = vec![country];
    v.extend(provider.to_be_bytes());
    v.extend(id);
    v.push(type_code);
    v.extend([0x42, 0xFF, 0xFC, 0x00, 0x00, 0xFC, 0x80, 0x80]);
    v
}

fn ga94() -> Vec<u8> {
    t35(0xB5, 0x0031, *b"GA94", 0x03)
}

/// NAL SEI (en-tête `header`) : un message « recovery point » (pour vérifier le parcours), puis
/// un message de type 4 portant `payload`.
fn sei_t35(header: &[u8], payload: &[u8]) -> Vec<u8> {
    let mut rbsp = vec![6, 1, 0b1000_0000, 4, payload.len() as u8];
    rbsp.extend(payload);
    rbsp.push(0x80);
    let mut v = header.to_vec();
    v.extend(escape(&rbsp));
    v
}

fn h264_captions(payload: &[u8]) -> bool {
    let i = Slice {
        nal_type: 1,
        kind: 0,
        ..IDR
    };
    let (data, _) = es(&[
        aud(),
        h264_sps(MAIN),
        h264_pps(0, 0),
        sei_t35(&[0x06], payload),
        h264_slice(IDR),
        aud(),
        h264_slice(i),
    ]);
    let aus = run(Codec::H264, &data);
    assert_eq!(aus.len(), 2);
    assert!(!aus[1].meta.captions, "AU suivante sans SEI");
    aus[0].meta.captions
}

fn hevc_captions(header: u8, payload: &[u8]) -> bool {
    let mut nals = hevc_params();
    nals.push(sei_t35(&[header << 1, 1], payload));
    nals.push(hevc_slice(19, true, 0, 0, 2));
    nals.push(hevc_slice(1, true, 0, 0, 1));
    let aus = run(Codec::Hevc, &es(&nals).0);
    assert_eq!(aus.len(), 2);
    assert!(!aus[1].meta.captions);
    aus[0].meta.captions
}

fn mpeg2_captions(user_data: &[u8]) -> bool {
    let mut ud = vec![0xB2];
    ud.extend(user_data);
    let (data, _) = mpeg2(&[
        SH.to_vec(),
        SEQ_EXT.to_vec(),
        gop(true, false),
        picture(1),
        ud,
        SLICE.to_vec(),
        picture(2),
        SLICE.to_vec(),
    ]);
    let aus = run(Codec::Mpeg2, &data);
    assert_eq!(aus.len(), 2);
    assert!(!aus[1].meta.captions);
    aus[0].meta.captions
}

#[test]
fn mpeg2_user_data_changing_after_each_sequence_header_is_not_a_new_block() {
    // Revue finale de M4 : des `user_data` (horodatage d'encodeur, compteur) qui changent après
    // chaque `sequence_header` rendaient le bloc de séquence « changé » à chaque séquence :
    // fautes ré-émises, une ligne `param_sets` par séquence. `aspect_ratio_information` = 0
    // (interdit, table 6-3) : une faute dans le bloc.
    let mut sh = SH.to_vec();
    sh[4] = 0x03;
    let sequence = |sh: &[u8], n: u8| {
        vec![
            sh.to_vec(),
            SEQ_EXT.to_vec(),
            vec![0xB2, b'T', b'C', n],
            gop(true, false),
            picture(1),
            SLICE.to_vec(),
        ]
    };
    let mut nals: Vec<Vec<u8>> = (0..10).flat_map(|n| sequence(&sh, n)).collect();
    let (data, _) = mpeg2(&nals);
    let (aus, ev) = run_full(Codec::Mpeg2, &data);
    assert_eq!(aus.len(), 10);
    let blocks = |ev: &[EsEvent]| {
        sets_of(ev)
            .iter()
            .filter(|p| p.kind == ParamKind::Mpeg2Sequence)
            .count()
    };
    assert_eq!(blocks(&ev), 1, "un seul bloc");
    assert_eq!(faults_with(&ev, "syn-mpeg2-aspect-ratio").len(), 1);
    // Le bloc lui-même change (`frame_rate_code` 4) : un 2d bloc, sa faute est émise.
    let mut other = sh.clone();
    other[4] = 0x04;
    nals.extend(sequence(&other, 10));
    let (_, ev) = run_full(Codec::Mpeg2, &mpeg2(&nals).0);
    assert_eq!(blocks(&ev), 2);
    assert_eq!(faults_with(&ev, "syn-mpeg2-aspect-ratio").len(), 2);
}

#[test]
fn h264_cea708_sei_sets_captions() {
    assert!(h264_captions(&ga94()));
    assert!(!AuMeta::default().captions);
}

#[test]
fn hevc_cea708_sei_sets_captions() {
    assert!(hevc_captions(39, &ga94()));
}

#[test]
fn mpeg2_ga94_user_data_sets_captions() {
    assert!(mpeg2_captions(b"GA94\x03\x42\xFF\xFC\x80\x80"));
}

#[test]
fn other_t35_payload_is_not_captions() {
    for p in [
        t35(0xB5, 0x0031, *b"DTG1", 0x03),  // AFD
        t35(0xB5, 0x0031, *b"GA94", 0x06),  // bar data
        t35(0xB5, 0x002F, *b"GA94", 0x03),  // autre fournisseur
        t35(0xB4, 0x0031, *b"GA94", 0x03),  // autre pays
        vec![0xB5, 0x00, 0x31, b'G', b'A'], // tronqué
    ] {
        assert!(!h264_captions(&p), "{p:x?}");
        assert!(!hevc_captions(39, &p), "{p:x?}");
    }
    // SEI suffixe HEVC (NAL 40) : hors règle.
    assert!(!hevc_captions(40, &ga94()));
    assert!(!mpeg2_captions(b"GA94\x06\x00"));
    // `cc_data` vide : sans `process_cc_data_flag`, sans `cc_count`, ou absent.
    assert!(!mpeg2_captions(b"GA94\x03"));
    assert!(!mpeg2_captions(b"GA94\x03\x02\xFF"));
    assert!(!mpeg2_captions(b"GA94\x03\x40\xFF"));
    for cc in [&[][..], &[0x02, 0xFF], &[0x40, 0xFF]] {
        let mut p = vec![0xB5, 0x00, 0x31];
        p.extend(b"GA94\x03");
        p.extend(cc);
        assert!(!h264_captions(&p), "{p:x?}");
        assert!(!hevc_captions(39, &p), "{p:x?}");
    }
    assert!(!mpeg2_captions(b"DTG1\x03"));
    assert!(!mpeg2_captions(b"GA9"));
}

// ---------------------------------------------------------------- robustesse

/// Octets favorisant les codes de début et les en-têtes de NAL des trois codecs.
const ALPHABET: [u8; 24] = [
    0, 0, 0, 0, 0, 0, 1, 1, 1, 0x65, 0x41, 0x09, 0x06, 0x67, 0x68, 0x26, 0x40, 0x44, 0x02, 0xB3,
    0xB5, 0xB8, 0x80, 0xFF,
];

fn byte() -> impl Strategy<Value = u8> {
    prop_oneof![3 => proptest::sample::select(&ALPHABET[..]), 1 => any::<u8>()]
}

fn codec() -> impl Strategy<Value = Codec> {
    prop_oneof![Just(Codec::H264), Just(Codec::Hevc), Just(Codec::Mpeg2)]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1024))]

    #[ma_trace::covers("SYN.ROBUST.01")]
    #[test]
    fn framers_never_panic(
        codec in codec(),
        data in proptest::collection::vec(byte(), 0..2000),
        cuts in proptest::collection::vec(1usize..64, 1..40),
    ) {
        let mut f = full_framer(codec);
        let mut out = Vec::new();
        let mut pos = 0;
        for &n in cuts.iter().cycle() {
            if pos >= data.len() {
                break;
            }
            let end = (pos + n).min(data.len());
            f.push(&data[pos..end], &mut out);
            pos = end;
        }
        f.finish(&mut out);
        for w in out.windows(2) {
            prop_assert!(w[0].end <= w[1].start);
        }
        for a in &out {
            prop_assert!(a.start < a.end && a.end <= data.len() as u64);
        }
    }

    #[test]
    fn random_framing_is_independent_of_chunking(
        codec in codec(),
        data in proptest::collection::vec(byte(), 0..2000),
        sizes in proptest::collection::vec(1usize..64, 1..20),
    ) {
        let whole = run(codec, &data);
        let mut f = full_framer(codec);
        let mut out = Vec::new();
        let mut pos = 0;
        for &n in sizes.iter().cycle() {
            if pos >= data.len() {
                break;
            }
            let end = (pos + n).min(data.len());
            f.push(&data[pos..end], &mut out);
            pos = end;
        }
        f.finish(&mut out);
        prop_assert_eq!(out, whole);
    }
}

// ---------------------------------------------------------------- événements (M4, Tâche 9)

#[allow(clippy::pedantic)]
#[path = "../../ma-h265/src/tests/build.rs"]
mod hevc_build;
use hevc_build::{PpsB, PtlB, SliceB, SpsB, VpsB, pps_bytes, slice_bytes, sps_bytes, vps_bytes};

/// Découpage et événements, flux poussé d'un bloc.
fn run_level(codec: Codec, data: &[u8], level: SyntaxLevel) -> (Vec<AuBoundary>, Vec<EsEvent>) {
    let mut f = framer_with(codec, FramerOptions { syntax: level });
    let mut out = Vec::new();
    let mut ev = Vec::new();
    f.push(data, &mut out);
    f.finish(&mut out);
    f.events(&mut ev);
    (out, ev)
}

fn run_full(codec: Codec, data: &[u8]) -> (Vec<AuBoundary>, Vec<EsEvent>) {
    run_level(codec, data, SyntaxLevel::Full)
}

fn faults_of(ev: &[EsEvent]) -> Vec<&FaultEvent> {
    ev.iter()
        .filter_map(|e| match e {
            EsEvent::Fault(f) => Some(f),
            EsEvent::ParamSet(_) => None,
        })
        .collect()
}

fn faults_with<'a>(ev: &'a [EsEvent], id: &str) -> Vec<&'a FaultEvent> {
    faults_of(ev)
        .into_iter()
        .filter(|f| f.fault.rule.def.id == id)
        .collect()
}

fn sets_of(ev: &[EsEvent]) -> Vec<&ParamSetEvent> {
    ev.iter()
        .filter_map(|e| match e {
            EsEvent::ParamSet(p) => Some(p),
            EsEvent::Fault(_) => None,
        })
        .collect()
}

/// PPS H.264 entier (lu jusqu'à `rbsp_trailing_bits`, `core_ok`).
fn h264_pps_full(pps_id: u32, sps_id: u32) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.ue(pps_id);
    w.ue(sps_id);
    w.u(1, 0); // entropy_coding_mode_flag
    w.u(1, 0); // bottom_field_pic_order_in_frame_present_flag
    w.ue(0); // num_slice_groups_minus1
    w.ue(0); // num_ref_idx_l0_default_active_minus1
    w.ue(0); // num_ref_idx_l1_default_active_minus1
    w.u(1, 0); // weighted_pred_flag
    w.u(2, 0); // weighted_bipred_idc
    w.se(0); // pic_init_qp_minus26
    w.se(0); // pic_init_qs_minus26
    w.se(0); // chroma_qp_index_offset
    w.u(1, 1); // deblocking_filter_control_present_flag
    w.u(1, 0); // constrained_intra_pred_flag
    w.u(1, 0); // redundant_pic_cnt_present_flag
    nal(&[0x68], w)
}

/// SPS H.264 dont `reserved_zero_2bits` vaut 3 (avertissement, octet 2 de l'unité).
fn h264_sps_reserved() -> Vec<u8> {
    let mut v = h264_sps(MAIN);
    v[2] |= 0x03;
    v
}

const P: Slice = Slice {
    nal_type: 1,
    ref_idc: 2,
    kind: 5,
    ..IDR
};

#[test]
fn faulty_sps_repeated_at_every_idr_is_reported_once() {
    let mut nals = Vec::new();
    for _ in 0..10 {
        nals.extend([h264_sps_reserved(), h264_pps_full(0, 0), h264_slice(IDR)]);
    }
    let (data, at) = es(&nals);
    let (aus, ev) = run_full(Codec::H264, &data);
    assert_eq!(aus.len(), 10);
    let f = faults_with(&ev, "syn-h264-sps-reserved-zero");
    assert_eq!(f.len(), 1, "{ev:?}");
    assert_eq!((f[0].es_offset, f[0].stream_byte), (at[0] + 4, 2));
    assert_eq!((f[0].unit_type, f[0].fault.value), (7, 3));
    assert_eq!(sets_of(&ev).len(), 2);
}

#[test]
fn one_fault_per_rule_and_unit_type_per_au() {
    // 80 × 45 macroblocs : `first_mb_in_slice` = 5000 est hors de l'image, sur chaque tranche.
    let out = |first_mb| h264_slice(Slice { first_mb, ..P });
    let au: Vec<Vec<u8>> = std::iter::once(aud())
        .chain((0..8).map(|i| out(5000 + i)))
        .collect();
    let mut nals = vec![h264_sps(MAIN), h264_pps_full(0, 0), h264_slice(IDR)];
    nals.extend(au.clone());
    let (data, _) = es(&nals);
    let (aus, ev) = run_full(Codec::H264, &data);
    assert_eq!(aus.len(), 2);
    let f = faults_with(&ev, "syn-h264-slice-first-mb");
    assert_eq!(f.len(), 1, "{ev:?}");
    assert_eq!(f[0].fault.value, 5000);
    nals.extend(au);
    let (data, _) = es(&nals);
    let (aus, ev) = run_full(Codec::H264, &data);
    assert_eq!(aus.len(), 3);
    assert_eq!(faults_with(&ev, "syn-h264-slice-first-mb").len(), 2);
}

/// 5 AU sans jeux de paramètres, puis SPS, PPS et 5 AU (types I, P, B en alternance).
/// Tranche non IDR complète et conforme pour `MAIN` et `h264_pps_full` (CAVLC, `poc_type` 0).
fn h264_slice_clean(kind: u32, frame_num: u64) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.ue(0); // first_mb_in_slice
    w.ue(kind);
    w.ue(0); // pic_parameter_set_id
    w.u(4, frame_num % 16);
    w.u(6, (2 * frame_num) % 64); // pic_order_cnt_lsb
    let (p, b) = (kind.is_multiple_of(5), kind % 5 == 1);
    if b {
        w.u(1, 1); // direct_spatial_mv_pred_flag
    }
    if p || b {
        w.u(1, 0); // num_ref_idx_active_override_flag
        w.u(1, 0); // ref_pic_list_modification_flag_l0
    }
    if b {
        w.u(1, 0); // ref_pic_list_modification_flag_l1
    }
    w.u(1, 0); // adaptive_ref_pic_marking_mode_flag (nal_ref_idc 2)
    w.se(0); // slice_qp_delta
    w.ue(1); // disable_deblocking_filter_idc
    w.u(16, 0xA5A5);
    nal(&[0x41], w)
}

fn late_parameter_sets() -> (Vec<u8>, Vec<PictureType>) {
    let kinds = [
        (7, PictureType::I),
        (5, PictureType::P),
        (6, PictureType::B),
    ];
    let mut nals = Vec::new();
    let mut expected = Vec::new();
    for i in 0..10 {
        if i == 5 {
            nals.extend([h264_sps(MAIN), h264_pps_full(0, 0)]);
        }
        let (kind, pic) = kinds[i % 3];
        nals.extend([aud(), h264_slice_clean(kind, i as u64)]);
        expected.push(pic);
    }
    (es(&nals).0, expected)
}

#[test]
fn stream_without_parameter_sets_reports_once_then_recovers() {
    let (data, expected) = late_parameter_sets();
    let (aus, ev) = run_full(Codec::H264, &data);
    assert_eq!(aus.len(), 10);
    let f = faults_with(&ev, "syn-h264-slice-pps-missing");
    assert_eq!(f.len(), 1, "{ev:?}");
    assert_eq!(f[0].fault.value, 0);
    assert_eq!(faults_of(&ev).len(), 1, "{ev:?}");
    for (i, (a, pic)) in aus.iter().zip(&expected).enumerate() {
        assert_eq!(a.meta.picture, *pic, "AU {i}");
        if i < 5 {
            assert_eq!(a.meta.frame_num, None, "AU {i}");
        } else {
            assert_eq!(a.meta.frame_num, Some(i as u32), "AU {i}");
        }
    }
}

/// SPS de même identifiant que `MAIN`, de contenu différent (profil Baseline).
fn h264_sps_other() -> Vec<u8> {
    h264_sps(Sps {
        profile: 66,
        ..MAIN
    })
}

#[test]
fn sps_redefined_outside_idr_is_reported_once() {
    // H.264 : devant une image P.
    let (data, at) = es(&[
        h264_sps(MAIN),
        h264_pps_full(0, 0),
        h264_slice(IDR),
        h264_sps_other(),
        h264_slice(P),
        h264_sps_other(),
        h264_slice(P),
    ]);
    let (aus, ev) = run_full(Codec::H264, &data);
    assert_eq!(aus.len(), 3);
    let f = faults_with(&ev, "syn-h264-sps-redefined");
    assert_eq!(f.len(), 1, "{ev:?}");
    assert_eq!(
        (f[0].es_offset, f[0].unit_type, f[0].fault.value),
        (at[3] + 4, 7, 0)
    );
    // Devant un IDR : permis.
    let (data, _) = es(&[
        h264_sps(MAIN),
        h264_pps_full(0, 0),
        h264_slice(IDR),
        h264_sps_other(),
        h264_slice(IDR),
    ]);
    let (_, ev) = run_full(Codec::H264, &data);
    assert!(
        faults_with(&ev, "syn-h264-sps-redefined").is_empty(),
        "{ev:?}"
    );
    assert_eq!(sets_of(&ev).len(), 3);

    // HEVC : SPS et VPS, devant une image TRAIL puis devant une IRAP.
    let sps_a = SpsB::uhd();
    let sps_b = SpsB {
        width: 1920,
        height: 1088,
        ..SpsB::uhd()
    };
    let vps_b = VpsB {
        ordering: vec![[5, 2, 5]],
        ..VpsB::basic()
    };
    let pps = PpsB::basic();
    let units = |second: &SliceB| {
        es(&[
            escape(&vps_bytes(&VpsB::basic())),
            escape(&sps_bytes(&sps_a)),
            escape(&pps_bytes(&pps)),
            escape(&slice_bytes(&sps_a, &pps, &SliceB::idr())),
            escape(&vps_bytes(&vps_b)),
            escape(&sps_bytes(&sps_b)),
            escape(&slice_bytes(&sps_b, &pps, second)),
        ])
    };
    let (data, at) = units(&SliceB::trail(1));
    let (aus, ev) = run_full(Codec::Hevc, &data);
    assert_eq!(aus.len(), 2);
    let vps = faults_with(&ev, "syn-hevc-vps-redefined");
    let sps = faults_with(&ev, "syn-hevc-sps-redefined");
    assert_eq!((vps.len(), sps.len()), (1, 1), "{ev:?}");
    assert_eq!((vps[0].es_offset, vps[0].unit_type), (at[4] + 4, 32));
    assert_eq!((sps[0].es_offset, sps[0].unit_type), (at[5] + 4, 33));
    let (data, _) = units(&SliceB::idr());
    let (_, ev) = run_full(Codec::Hevc, &data);
    assert!(
        faults_with(&ev, "syn-hevc-vps-redefined").is_empty(),
        "{ev:?}"
    );
    assert!(
        faults_with(&ev, "syn-hevc-sps-redefined").is_empty(),
        "{ev:?}"
    );
}

/// VPS, SPS (64 × 6416, CTB 16) et PPS à synchronisation d'entropie, puis une tranche à
/// 400 points d'entrée : en-tête de plus de 1 600 octets.
fn hevc_wpp_stream() -> (Vec<u8>, usize) {
    let sps = SpsB {
        width: 64,
        height: 6416,
        depth_minus8: [0, 0],
        ptl: PtlB {
            idc: 1,
            compat: 1 << 30,
            ..PtlB::main10(120)
        },
        diff_cb: 1,
        tb: [0, 2, 1, 1],
        ..SpsB::uhd()
    };
    let pps = PpsB {
        ecs: true,
        ..PpsB::basic()
    };
    let slice = SliceB {
        entry_points: (31, (0..400).map(|i| 0x0100_0000 + i * 7).collect()),
        ..SliceB::trail(1)
    };
    let slice = escape(&slice_bytes(&sps, &pps, &slice));
    let len = slice.len();
    let (data, _) = es(&[
        escape(&vps_bytes(&VpsB::basic())),
        escape(&sps_bytes(&sps)),
        escape(&pps_bytes(&pps)),
        slice,
    ]);
    (data, len)
}

#[test]
fn slice_longer_than_cap_gives_no_fault() {
    let (data, len) = hevc_wpp_stream();
    assert!(len > 1600, "{len}");
    let (aus, ev) = run_full(Codec::Hevc, &data);
    assert_eq!(aus.len(), 1);
    assert_eq!(aus[0].meta.picture, PictureType::P);
    assert!(faults_of(&ev).is_empty(), "{ev:?}");
    assert_eq!(sets_of(&ev).len(), 3);
}

/// SPS, PPS de 70 000 octets (après le code de début), IDR.
fn oversized_pps_stream() -> (Vec<u8>, Vec<u64>) {
    let mut pps = h264_pps_full(0, 0);
    pps.resize(70_000, 0x55);
    es(&[h264_sps(MAIN), pps, h264_slice(IDR)])
}

/// Un jeu d'exactement `MAX_PARAM_SET_BYTES` octets ne se distingue pas, une fois stocké, d'un
/// jeu coupé à la borne : la lecture à la demande le lit coupé. À l'indexation, il est donc lu
/// coupé lui aussi et signalé trop long, comme un jeu plus grand dont il a les octets gardés.
/// Jeux hostiles qui lisent jusqu'à la fin de leurs octets : lus entiers, ils finissent par
/// une faute de troncature ; lus coupés, sans faute.
#[test]
fn param_set_of_exactly_the_cap_is_read_as_cut() {
    // (règle, bit, valeur) des fautes de l'unité qui commence à `at`.
    let faults_at = |ev: &[EsEvent], at: u64| {
        faults_of(ev)
            .into_iter()
            .filter(|f| f.es_offset == at)
            .map(|f| (f.fault.rule.def.id, f.fault.bit, f.fault.value))
            .collect::<Vec<_>>()
    };
    let too_long = |len: usize| ("syn-unit-too-long", 0, i64::try_from(len).unwrap());
    // H.264 : PPS à FMO de type 6 (un `slice_group_id` par unité de carte) sur 10⁶ unités.
    let fmo = |len: usize| {
        let mut w = BitWriter::new();
        w.ue(0); // pic_parameter_set_id
        w.ue(0); // seq_parameter_set_id
        w.u(1, 0); // entropy_coding_mode_flag
        w.u(1, 0); // bottom_field_pic_order_in_frame_present_flag
        w.ue(1); // num_slice_groups_minus1
        w.ue(6); // slice_group_map_type
        w.ue(1_000_000); // pic_size_in_map_units_minus1
        let mut pps = vec![0x68];
        pps.extend(w.finish());
        pps.resize(len, 0xFF);
        let (data, at) = es(&[h264_sps(MAIN), pps]);
        let (_, ev) = run_full(Codec::H264, &data);
        faults_at(&ev, at[1] + 4)
    };
    assert_eq!(fmo(MAX_PARAM_SET_BYTES), [too_long(MAX_PARAM_SET_BYTES)]);
    assert_eq!(fmo(70_000), [too_long(70_000)]);
    let under = fmo(MAX_PARAM_SET_BYTES - 1);
    assert_eq!(under.len(), 1, "{under:?}");
    assert_eq!(under[0].0, "syn-unit-truncated", "sous la borne, lu entier");
    // HEVC : VPS à `vps_num_layer_sets_minus1` = 10⁶ (un drapeau par bit jusqu'à la fin).
    let hostile_vps = |len: usize| {
        let mut w = BitWriter::new();
        w.u(4, 0); // vps_video_parameter_set_id
        w.u(2, 3); // base_layer_internal, available
        w.u(6, 0); // vps_max_layers_minus1
        w.u(3, 0); // vps_max_sub_layers_minus1
        w.u(1, 1); // temporal_id_nesting
        w.u(16, 0xFFFF);
        w.u(8, 0x01); // profile_space, tier, profile_idc = 1
        w.u(32, 0x6000_0000);
        w.u(48, 0);
        w.u(8, 93); // general_level_idc
        w.u(1, 1); // sub_layer_ordering_info_present_flag
        w.ue(4);
        w.ue(2);
        w.ue(0);
        w.u(6, 63); // vps_max_layer_id
        w.ue(1_000_000); // vps_num_layer_sets_minus1
        let mut bits = w.finish();
        bits.resize(len - 2, 0xFF);
        let mut nal = vec![0x40, 0x01];
        nal.extend(bits);
        nal
    };
    let vps = |len: usize| {
        let (data, at) = es(&[hostile_vps(len)]);
        let (_, ev) = run_full(Codec::Hevc, &data);
        faults_at(&ev, at[0] + 4)
    };
    // Le compte est aussi hors plage (> 1023), à sa place dans l'unité, coupée ou non.
    let sets = ("syn-hevc-vps-layer-sets", 160, 1_000_000);
    for len in [MAX_PARAM_SET_BYTES, 70_000] {
        assert_eq!(vps(len), [too_long(len), sets]);
    }
    let under = vps(MAX_PARAM_SET_BYTES - 1);
    assert_eq!(under.len(), 2, "{under:?}");
    assert_eq!(under[0], sets);
    assert_eq!(under[1].0, "syn-unit-truncated", "sous la borne, lu entier");
}

#[test]
fn oversized_param_set_is_reported() {
    let (data, at) = oversized_pps_stream();
    let (aus, ev) = run_full(Codec::H264, &data);
    assert_eq!(aus.len(), 1);
    let f = faults_with(&ev, "syn-unit-too-long");
    assert_eq!(f.len(), 1, "{:?}", faults_of(&ev));
    assert_eq!(
        (f[0].es_offset, f[0].unit_type, f[0].fault.value),
        (at[1] + 4, 8, 70_000)
    );
    let sets = sets_of(&ev);
    assert_eq!(sets.len(), 2);
    let pps = sets[1];
    assert_eq!((pps.kind, pps.id, pps.dep), (ParamKind::Pps, 0, Some(0)));
    assert_eq!(pps.bytes.len(), MAX_PARAM_SET_BYTES);
    let start = pps.es_offset as usize;
    assert_eq!(&pps.bytes[..], &data[start..start + MAX_PARAM_SET_BYTES]);
    // Le même PPS répété à chaque IDR n'est ni relu ni signalé (D4 a).
    let mut big = h264_pps_full(0, 0);
    big.resize(70_000, 0x55);
    let mut nals = vec![h264_sps(MAIN)];
    for _ in 0..4 {
        nals.extend([big.clone(), h264_slice(IDR)]);
    }
    let (aus, ev) = run_full(Codec::H264, &es(&nals).0);
    assert_eq!(aus.len(), 4);
    assert_eq!(
        faults_with(&ev, "syn-unit-too-long").len(),
        1,
        "{:?}",
        faults_of(&ev)
    );
    assert_eq!(sets_of(&ev).len(), 2);
    // De même en HEVC.
    let (sps, pps) = (SpsB::uhd(), PpsB::basic());
    let mut big = escape(&pps_bytes(&pps));
    big.resize(70_000, 0x55);
    let mut nals = vec![escape(&vps_bytes(&VpsB::basic())), escape(&sps_bytes(&sps))];
    for _ in 0..4 {
        nals.extend([
            big.clone(),
            escape(&slice_bytes(&sps, &pps, &SliceB::idr())),
        ]);
    }
    let (aus, ev) = run_full(Codec::Hevc, &es(&nals).0);
    assert_eq!(aus.len(), 4);
    let f = faults_with(&ev, "syn-unit-too-long");
    assert_eq!(f.len(), 1, "{:?}", faults_of(&ev));
    assert_eq!((f[0].unit_type, f[0].fault.value), (34, 70_000));
    assert_eq!(sets_of(&ev).len(), 3);
}

/// HEVC : une unité VCL de type réservé (10 à 15, 22 à 31) est ignorée par le décodeur
/// (§7.4.2.2) ; ce n'est pas une tranche. Elle n'ouvre pas d'image, ne donne pas son type à
/// l'image et n'est pas prise pour la 1re tranche à la demande (l'image reste interprétable).
#[test]
fn hevc_reserved_vcl_unit_is_not_a_slice() {
    let (sps, pps) = (SpsB::uhd(), PpsB::basic());
    let sets = [
        escape(&vps_bytes(&VpsB::basic())),
        escape(&sps_bytes(&sps)),
        escape(&pps_bytes(&pps)),
    ];
    let idr = escape(&slice_bytes(&sps, &pps, &SliceB::idr()));
    for ty in [10u8, 15, 22, 23, 31] {
        // `first_slice_segment_in_pic_flag` à 1 (1er bit de la charge), puis des octets.
        let reserved = vec![ty << 1, 0x01, 0x80, 0x12, 0x34];
        let mut nals = sets.to_vec();
        nals.extend([reserved, idr.clone()]);
        let (data, _) = es(&nals);
        let aus = run(Codec::Hevc, &data);
        assert_eq!(aus.len(), 1, "type {ty}");
        assert_eq!(aus[0].meta.rap, RapClass::Idr, "type {ty}");
        assert_eq!(aus[0].meta.first_vcl_type, 19, "type {ty}");
        let s = ma_es::au_syntax(Codec::Hevc, &data, &[], &[]);
        assert!(s.interpretable, "type {ty}");
        assert_eq!(s.units.len(), 5);
        assert!(!ma_es::is_slice(Codec::Hevc, ty), "{ty}");
    }
    for ty in [0u8, 9, 16, 21] {
        assert!(ma_es::is_slice(Codec::Hevc, ty), "{ty}");
    }
}

/// HEVC, règle « perdu » du parcours de POC : une fois le calcul commencé, une image qui aurait
/// dû faire avancer l'état (`prevTid0Pic`) et dont le POC ne peut être calculé (ici, PPS
/// absent) perd le parcours jusqu'à une IDR ou une BLA ; une image qui ne peut être
/// `prevTid0Pic` (sous-couche non de référence, `TemporalId` > 0) ne le perd pas, ni une image
/// d'avant le début du calcul.
#[test]
fn hevc_poc_walk_is_lost_until_an_idr() {
    let (sps, pps) = (SpsB::uhd(), PpsB::basic());
    let sets = [
        escape(&vps_bytes(&VpsB::basic())),
        escape(&sps_bytes(&sps)),
        escape(&pps_bytes(&pps)),
    ];
    let stored = |kind, serial: u32, bytes| ma_es::StoredParam {
        kind,
        id: 0,
        serial,
        dep: serial.checked_sub(1),
        decode_idx: 0,
        offset: 0,
        bytes,
    };
    let params = [
        stored(ParamKind::Vps, 0, &sets[0][..]),
        stored(ParamKind::Sps, 1, &sets[1][..]),
        stored(ParamKind::Pps, 2, &sets[2][..]),
    ];
    let pic = |b: SliceB| es(&[escape(&slice_bytes(&sps, &pps, &b))]).0;
    let trail = |nal_type: u8, poc_lsb: u64| SliceB {
        nal_type,
        poc_lsb,
        ..SliceB::trail(1)
    };
    // PPS 5 : jamais reçu, image non interprétable.
    let orphan = |b: SliceB| SliceB { pps_id: 5, ..b };
    let mut w = ma_es::PocWalker::new(Codec::Hevc, &params);
    // Avant le début du calcul, une image non calculée ne perd rien.
    assert_eq!(w.next(&pic(orphan(trail(1, 2)))), None);
    assert_eq!(w.next(&pic(SliceB::idr())), Some(0));
    assert_eq!(w.next(&pic(trail(1, 4))), Some(4));
    // TRAIL_N (type 0) et TemporalId 1 : ne peuvent être prevTid0Pic, sans effet sur l'état.
    assert_eq!(w.next(&pic(orphan(trail(0, 5)))), None);
    let sub = SliceB {
        tid_plus1: 2,
        ..trail(1, 6)
    };
    assert_eq!(w.next(&pic(orphan(sub))), None);
    assert_eq!(w.next(&pic(trail(1, 8))), Some(8));
    // TRAIL_R non calculée : le parcours est perdu, même pour les images lisibles.
    assert_eq!(w.next(&pic(orphan(trail(1, 10)))), None);
    assert_eq!(w.next(&pic(trail(1, 12))), None);
    assert_eq!(w.next(&pic(trail(0, 13))), None);
    // L'IDR remet l'état à zéro : le parcours reprend.
    assert_eq!(w.next(&pic(SliceB::idr())), Some(0));
    assert_eq!(w.next(&pic(trail(1, 4))), Some(4));
    // De même une BLA (type 16).
    assert_eq!(w.next(&pic(orphan(trail(1, 6)))), None);
    assert_eq!(w.next(&pic(trail(1, 8))), None);
    let bla = SliceB {
        nal_type: 16,
        poc_lsb: 20,
        ..SliceB::idr()
    };
    assert_eq!(w.next(&pic(bla)), Some(20));
}

/// En-tête de tranche plus long que la part lue d'abord (1 024 octets) : le parcours relit la tranche
/// entière. Une image de référence H.264 dont l'en-tête n'est pas lu en entier n'a pas de POC (une
/// MMCO 5 peut le remettre à zéro), et le parcours serait perdu.
#[test]
fn poc_walk_reads_a_long_slice_header() {
    // POC de type 2 : deux fois `frame_num`, sauf remise à zéro.
    let sets = [
        h264_sps(Sps {
            poc_type: 2,
            ..MAIN
        }),
        h264_pps_full(0, 0),
    ];
    let pic = |frame_num: u64, marking: &[u32]| {
        let mut w = BitWriter::new();
        w.ue(0); // first_mb_in_slice
        w.ue(5); // slice_type : P
        w.ue(0);
        w.u(4, frame_num);
        w.u(1, 0); // num_ref_idx_active_override_flag
        w.u(1, 0); // ref_pic_list_modification_flag_l0
        w.u(1, u64::from(!marking.is_empty()));
        for op in marking {
            w.ue(*op);
            if *op == 3 {
                w.ue(u32::MAX - 1);
                w.ue(u32::MAX - 1);
            }
        }
        w.se(0); // slice_qp_delta
        w.ue(1); // disable_deblocking_filter_idc
        w.u(16, 0xA5A5);
        es(&[nal(&[0x61], w)]).0
    };
    let mut ops = vec![3; 64];
    ops.extend([5, 0]);
    let long = pic(2, &ops);
    assert!(long.len() > 1_040, "{}", long.len());

    let idr = es(&[sets[0].clone(), sets[1].clone(), h264_slice(IDR)]).0;
    let mut w = ma_es::PocWalker::new(Codec::H264, &[]);
    assert_eq!(w.next(&idr), Some(0));
    assert_eq!(w.next(&pic(1, &[])), Some(2));
    // MMCO 5, en dernière opération : le compte repart après l'image.
    assert_eq!(w.next(&long), Some(4));
    assert_eq!(w.next(&pic(1, &[])), Some(2));
}

#[test]
fn redefinition_of_a_set_that_is_not_active_is_allowed() {
    // H.264 : le SPS 1 change devant une image P qui active le SPS 0 (PPS 0) : conforme.
    let sps1 = |profile| {
        h264_sps(Sps {
            id: 1,
            profile,
            ..MAIN
        })
    };
    let (data, _) = es(&[
        h264_sps(MAIN),
        sps1(77),
        h264_pps_full(0, 0),
        h264_slice(IDR),
        sps1(66),
        h264_slice(P),
    ]);
    let (aus, ev) = run_full(Codec::H264, &data);
    assert_eq!(aus.len(), 2);
    assert!(
        faults_with(&ev, "syn-h264-sps-redefined").is_empty(),
        "{ev:?}"
    );
    assert_eq!(sets_of(&ev).len(), 4);
    // HEVC : SPS 1 et VPS 1 changent devant une image TRAIL qui active le SPS 0 et le VPS 0.
    let pps = PpsB::basic();
    let sps0 = SpsB::uhd();
    let sps1 = |width| SpsB {
        id: 1,
        vps_id: 1,
        width,
        ..SpsB::uhd()
    };
    let vps1 = |order| VpsB {
        id: 1,
        ordering: vec![[order, 2, 5]],
        ..VpsB::basic()
    };
    let (data, _) = es(&[
        escape(&vps_bytes(&VpsB::basic())),
        escape(&vps_bytes(&vps1(4))),
        escape(&sps_bytes(&sps0)),
        escape(&sps_bytes(&sps1(3840))),
        escape(&pps_bytes(&pps)),
        escape(&slice_bytes(&sps0, &pps, &SliceB::idr())),
        escape(&vps_bytes(&vps1(5))),
        escape(&sps_bytes(&sps1(1920))),
        escape(&slice_bytes(&sps0, &pps, &SliceB::trail(1))),
    ]);
    let (aus, ev) = run_full(Codec::Hevc, &data);
    assert_eq!(aus.len(), 2);
    assert!(
        faults_with(&ev, "syn-hevc-sps-redefined").is_empty(),
        "{ev:?}"
    );
    assert!(
        faults_with(&ev, "syn-hevc-vps-redefined").is_empty(),
        "{ev:?}"
    );
    assert_eq!(sets_of(&ev).len(), 7);
}

/// GOP MPEG-2 dont le `time_code` encode `i` (valeurs admises).
fn gop_numbered(i: u64) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(1, 0); // drop_frame_flag
    w.u(5, 0); // time_code_hours
    w.u(6, (i / 3840) % 60);
    w.u(1, 1); // marker_bit
    w.u(6, (i / 64) % 60);
    w.u(6, i % 64);
    w.u(2, 0b10); // closed_gop, broken_link
    w.u(5, 0);
    let mut v = vec![0xB8];
    v.extend(w.finish());
    v
}

#[test]
fn dropped_param_set_is_counted_and_sent_again() {
    // 4 097 GOP différents sans relève (le dernier répété, encore en attente) : la file garde
    // les 4 096 premiers.
    let mut gops: Vec<Vec<u8>> = (0..4097).map(gop_numbered).collect();
    gops.push(gops[4096].clone());
    let mut f = full_framer(Codec::Mpeg2);
    let mut out = Vec::new();
    f.push(&mpeg2(&gops).0, &mut out);
    let mut ev = Vec::new();
    f.events(&mut ev);
    assert_eq!(ev.len(), 4096);
    assert!(faults_of(&ev).is_empty(), "{:?}", faults_of(&ev));
    assert_eq!(f.dropped_events(), 1);
    // Le jeu perdu n'est pas tenu pour reçu : sa répétition est rendue.
    f.push(&mpeg2(&[gops[4096].clone()]).0, &mut out);
    f.finish(&mut out);
    let mut ev = Vec::new();
    f.events(&mut ev);
    let sets = sets_of(&ev);
    assert_eq!(sets.len(), 1, "{ev:?}");
    assert_eq!(&sets[0].bytes[..], &gops[4096][..]);
    assert_eq!(f.dropped_events(), 1);
}

/// Flux fautifs des tests précédents, puis le flux à tranche longue (conforme).
fn faulty_streams() -> Vec<(Codec, Vec<u8>)> {
    let repeated: Vec<Vec<u8>> = (0..3)
        .flat_map(|_| [h264_sps_reserved(), h264_pps_full(0, 0), h264_slice(IDR)])
        .collect();
    vec![
        (Codec::H264, es(&repeated).0),
        (Codec::H264, late_parameter_sets().0),
        (Codec::H264, oversized_pps_stream().0),
        (
            Codec::H264,
            es(&[
                h264_sps(MAIN),
                h264_pps(0, 0),
                h264_slice(IDR),
                h264_sps_other(),
                h264_slice(P),
            ])
            .0,
        ),
        (Codec::Hevc, hevc_wpp_stream().0),
    ]
}

#[test]
fn index_only_level_gives_param_sets_and_no_fault() {
    for (k, (codec, data)) in faulty_streams().into_iter().enumerate() {
        let (aus_full, ev_full) = run_full(codec, &data);
        let (aus, ev) = run_level(codec, &data, SyntaxLevel::IndexOnly);
        assert_eq!(aus, aus_full, "flux {k}");
        // Le dernier flux (tranche longue) est conforme.
        assert_eq!(faults_of(&ev_full).is_empty(), k == 4, "flux {k}");
        assert!(faults_of(&ev).is_empty(), "flux {k} : {ev:?}");
        assert_eq!(sets_of(&ev), sets_of(&ev_full), "flux {k}");
    }
}

#[test]
fn fault_message_has_family_and_params() {
    let (data, _) = es(&[h264_sps_reserved(), h264_pps_full(0, 0), h264_slice(IDR)]);
    let (_, ev) = run_full(Codec::H264, &data);
    let f = faults_with(&ev, "syn-h264-sps-reserved-zero")[0];
    let m = fault_message(Codec::H264, f);
    assert_eq!(m.id, "syn-h264-sps-reserved-zero");
    assert_eq!((m.family, m.sub_family), (Family::Syntax, "h264"));
    assert_eq!(m.severity, Severity::Warning);
    assert_eq!(
        m.params,
        vec![
            ("clause", Param::Text("H.264 §7.4.2.1.1".into())),
            ("value", Param::Int(3)),
        ]
    );
    assert_eq!(m.offset, None);
    assert_eq!(
        [Codec::H264, Codec::Hevc, Codec::Mpeg2].map(sub_family),
        ["h264", "hevc", "mpeg2"]
    );
}

/// Découpe `data` en morceaux de tailles `sizes` (en boucle) ; événements relevés après chaque
/// `push`.
fn chunked_events(
    codec: Codec,
    data: &[u8],
    sizes: &[usize],
    level: SyntaxLevel,
) -> (Vec<AuBoundary>, Vec<EsEvent>) {
    let mut f = framer_with(codec, FramerOptions { syntax: level });
    let mut out = Vec::new();
    let mut ev = Vec::new();
    let mut pos = 0;
    for &n in sizes.iter().cycle() {
        if pos >= data.len() {
            break;
        }
        let end = (pos + n).min(data.len());
        f.push(&data[pos..end], &mut out);
        f.events(&mut ev);
        pos = end;
    }
    f.finish(&mut out);
    f.events(&mut ev);
    (out, ev)
}

fn level() -> impl Strategy<Value = SyntaxLevel> {
    prop_oneof![Just(SyntaxLevel::Full), Just(SyntaxLevel::IndexOnly)]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn events_do_not_depend_on_chunking(
        codec in codec(),
        level in level(),
        data in proptest::collection::vec(byte(), 0..2000),
        sizes in proptest::collection::vec(1usize..64, 1..20),
    ) {
        let whole = run_level(codec, &data, level);
        prop_assert_eq!(chunked_events(codec, &data, &sizes, level), whole);
    }

    #[test]
    fn events_of_faulty_streams_do_not_depend_on_chunking(
        k in 0usize..5,
        level in level(),
        sizes in proptest::collection::vec(1usize..4096, 1..20),
    ) {
        let (codec, data) = faulty_streams().swap_remove(k);
        let whole = run_level(codec, &data, level);
        prop_assert_eq!(chunked_events(codec, &data, &sizes, level), whole);
    }
}

/// Fins de séquence et de flux : dans l'AU qu'elles suivent, dans les deux niveaux de lecture ;
/// jamais dans la suivante.
#[test]
fn ends_are_kept_per_access_unit() {
    let ends = |end_of_seq, end_of_stream| AuEnds {
        end_of_seq,
        end_of_stream,
    };
    let h264 = |end: &[Vec<u8>]| {
        let mut v = vec![h264_sps(MAIN), h264_pps(0, 0), h264_slice(IDR)];
        v.extend_from_slice(end);
        v.extend([aud(), h264_slice(IDR)]);
        es(&v).0
    };
    let hevc = |end: &[Vec<u8>]| {
        let mut v = hevc_params();
        v.push(hevc_slice(19, true, 0, 0, 2));
        v.extend_from_slice(end);
        v.push(hevc_slice(1, true, 0, 0, 1));
        es(&v).0
    };
    let m2v = |end: &[Vec<u8>]| {
        let mut v = vec![SH.to_vec(), SEQ_EXT.to_vec(), picture(1), SLICE.to_vec()];
        v.extend_from_slice(end);
        v.extend([picture(2), SLICE.to_vec()]);
        mpeg2(&v).0
    };
    let (seq, stream) = (vec![0x0A], vec![0x0B]);
    let (hseq, hstream) = (vec![36 << 1, 1], vec![37 << 1, 1]);
    for (codec, data, want) in [
        (Codec::H264, h264(&[]), ends(false, false)),
        (
            Codec::H264,
            h264(std::slice::from_ref(&seq)),
            ends(true, false),
        ),
        (Codec::H264, h264(&[seq, stream]), ends(true, true)),
        (Codec::Hevc, hevc(&[]), ends(false, false)),
        (
            Codec::Hevc,
            hevc(std::slice::from_ref(&hseq)),
            ends(true, false),
        ),
        (
            Codec::Hevc,
            hevc(&[hseq, hstream.clone()]),
            ends(true, true),
        ),
        (Codec::Hevc, hevc(&[hstream]), ends(false, true)),
        (Codec::Mpeg2, m2v(&[]), ends(false, false)),
        (Codec::Mpeg2, m2v(&[vec![0xB7]]), ends(true, false)),
    ] {
        for syntax in [SyntaxLevel::Full, SyntaxLevel::IndexOnly] {
            let mut f = ma_es::framer_with(codec, FramerOptions { syntax });
            let mut aus = Vec::new();
            f.push(&data, &mut aus);
            f.finish(&mut aus);
            let got: Vec<AuEnds> = aus.iter().map(|a| a.meta.ends).collect();
            assert_eq!(got, [want, AuEnds::default()], "{codec:?}");
        }
    }
}

// ---------------------------------------------------------------- durée affichée

/// SPS H.264 (profil Main) dont le VUI porte un HRD NAL aux délais de `cpb` et `dpb` bits.
fn h264_sps_timed(
    id: u32,
    frame_mbs_only: bool,
    hrd: Option<(u64, u64)>,
    present: bool,
) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(24, 0x4D_0028);
    w.ue(id);
    w.ue(0);
    w.ue(0);
    w.ue(2);
    w.ue(1);
    w.u(1, 0);
    w.ue(79);
    w.ue(44);
    w.u(1, u64::from(frame_mbs_only));
    if !frame_mbs_only {
        w.u(1, 0);
    }
    w.u(1, 1); // direct_8x8_inference_flag
    w.u(1, 0); // frame_cropping_flag
    w.u(1, 1); // vui_parameters_present_flag
    w.u(5, 0); // aspect, overscan, video_signal, chroma_loc, timing_info
    w.u(1, u64::from(hrd.is_some()));
    if let Some((cpb, dpb)) = hrd {
        w.ue(0); // cpb_cnt_minus1
        w.u(8, 0);
        w.ue(1000);
        w.ue(1000);
        w.u(1, 1);
        w.u(5, 23);
        w.u(5, cpb - 1);
        w.u(5, dpb - 1);
        w.u(5, 24);
    }
    w.u(1, 0); // vcl_hrd_parameters_present_flag
    if hrd.is_some() {
        w.u(1, 0); // low_delay_hrd_flag
    }
    w.u(1, u64::from(present));
    w.u(1, 0); // bitstream_restriction_flag
    nal(&[0x67], w)
}

/// SEI d'en-tête `header` : données utilisateur, puis `pic_timing` de charge `payload`.
fn timing_sei(header: &[u8], payload: &[u8]) -> Vec<u8> {
    let mut rbsp = vec![5, 17];
    rbsp.extend([0xAA; 17]);
    rbsp.extend([1, payload.len() as u8]);
    rbsp.extend(payload);
    rbsp.push(0x80);
    [header, &escape(&rbsp)[..]].concat()
}

/// `pic_timing` H.264 : délais nuls de `delays` bits en tout, puis `pic_struct`.
fn h264_pic_timing(delays: u32, pic_struct: u64) -> Vec<u8> {
    let mut w = BitWriter::new();
    for _ in 0..delays {
        w.u(1, 0);
    }
    w.u(4, pic_struct);
    w.u(3, 0);
    timing_sei(&[0x06], &w.finish())
}

fn fields_of(codec: Codec, nals: &[Vec<u8>]) -> Vec<u8> {
    let (data, _) = es(nals);
    let full = run(codec, &data);
    let (index, _) = run_level(codec, &data, SyntaxLevel::IndexOnly);
    assert_eq!(full, index);
    full.iter().map(|a| a.meta.display_fields).collect()
}

/// Table D-1 et E-6 de H.264 : durée d'après `pic_struct`, sinon 2, 1 pour un champ seul.
#[test]
fn pic_struct_fields() {
    let slice = || h264_slice(IDR);
    // Délais de 23 et 18 bits, puis de 32 et 32 : `pic_struct` hors d'un octet, puis au bout.
    for (cpb, dpb) in [(23, 18), (32, 32)] {
        for (ps, want) in [
            (0, 2),
            (3, 2),
            (4, 2),
            (5, 3),
            (6, 3),
            (7, 4),
            (8, 6),
            (9, 0),
            (1, 0),
        ] {
            let nals = [
                h264_sps_timed(0, true, Some((cpb, dpb)), true),
                h264_pps(0, 0),
                h264_pic_timing((cpb + dpb) as u32, ps),
                slice(),
            ];
            assert_eq!(fields_of(Codec::H264, &nals), [want], "pic_struct {ps}");
        }
    }
    let first = |sps: Vec<u8>, sei: Option<Vec<u8>>| {
        let mut nals = vec![sps, h264_pps(0, 0)];
        nals.extend(sei);
        nals.push(slice());
        fields_of(Codec::H264, &nals)
    };
    // Sans indicateur, le message n'est pas lu ; annoncé mais absent ou coupé, inconnu.
    let five = || Some(h264_pic_timing(0, 5));
    assert_eq!(first(h264_sps_timed(0, true, None, true), five()), [3]);
    assert_eq!(first(h264_sps_timed(0, true, None, false), five()), [2]);
    assert_eq!(first(h264_sps(MAIN), five()), [2]);
    assert_eq!(first(h264_sps_timed(0, true, None, true), None), [0]);
    let cut = Some(h264_pic_timing(0, 5));
    assert_eq!(
        first(h264_sps_timed(0, true, Some((24, 24)), true), cut),
        [0]
    );
    // Jeux inconnus.
    assert_eq!(
        fields_of(Codec::H264, &[h264_pic_timing(0, 5), slice()]),
        [0]
    );
}

/// Le SPS est celui de la tranche, même s'il n'est pas le dernier reçu ; le message d'une image ne
/// sert pas à la suivante.
#[test]
fn pic_struct_is_read_with_the_active_sps() {
    let nals = [
        h264_sps_timed(1, true, Some((16, 16)), true),
        h264_pps(1, 1),
        h264_sps_timed(0, true, None, true),
        h264_pps(0, 0),
        h264_pic_timing(32, 5),
        h264_slice(Slice { pps_id: 1, ..IDR }),
        h264_pic_timing(0, 7),
        h264_slice(IDR),
        aud(),
        h264_slice(IDR),
    ];
    assert_eq!(fields_of(Codec::H264, &nals), [3, 4, 0]);
}

/// Un champ seul dure une trame, même si son `pic_timing` manque.
#[test]
fn a_field_picture_lasts_one_field() {
    let field = |bottom| {
        h264_slice(Slice {
            coding: Coding::Field { bottom },
            ..IDR
        })
    };
    let nals = [
        h264_sps_timed(0, false, None, true),
        h264_pps(0, 0),
        h264_pic_timing(0, 1),
        field(false),
        field(true),
    ];
    assert_eq!(fields_of(Codec::H264, &nals), [1, 1]);
}

/// SPS HEVC minimal, avec `field_seq_flag` et `frame_field_info_present_flag` s'il a un VUI.
fn hevc_sps_timed(vui: Option<(bool, bool)>) -> Vec<u8> {
    hevc_sps_source(vui, (true, false))
}

/// `source` : `general_progressive_source_flag` et `general_interlaced_source_flag`.
fn hevc_sps_source(vui: Option<(bool, bool)>, source: (bool, bool)) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(8, 1); // VPS 0, une sous-couche, sps_temporal_id_nesting_flag
    w.u(8, 1); // profil Main
    w.u(32, 0x6000_0000);
    w.u(1, u64::from(source.0));
    w.u(1, u64::from(source.1));
    w.u(30, 0x1000_0000); // general_frame_only_constraint_flag
    w.u(16, 0);
    w.u(8, 93);
    w.ue(0);
    w.ue(1);
    w.ue(640);
    w.ue(360);
    w.u(1, 0);
    for v in [0, 0, 4] {
        w.ue(v);
    }
    w.u(1, 1);
    for v in [4, 0, 0, 0, 3, 0, 3, 0, 0] {
        w.ue(v);
    }
    w.u(4, 0); // listes, AMP, SAO, PCM
    w.ue(0);
    w.u(3, 0);
    w.u(1, u64::from(vui.is_some()));
    if let Some((field_seq, info)) = vui {
        w.u(5, 0); // aspect, overscan, video_signal, chroma_loc, neutral_chroma
        w.u(1, u64::from(field_seq));
        w.u(1, u64::from(info));
        w.u(3, 0); // fenêtre, timing_info, bitstream_restriction
    }
    w.u(1, 0);
    hevc_nal(33, w)
}

/// Table D.2 de H.265.
#[test]
fn hevc_pic_struct_fields() {
    let fields = |vui, ps: Option<u8>| {
        let mut nals = vec![hevc_sps_timed(vui), hevc_pps(0, 0)];
        nals.extend(ps.map(|p| timing_sei(&[39 << 1, 1], &[p << 4 | 0b0100])));
        nals.push(hevc_slice(19, true, 0, 0, 2));
        let got = fields_of(Codec::Hevc, &nals);
        assert_eq!(got.len(), 1);
        got[0]
    };
    for (ps, want) in [
        (0, 2),
        (3, 2),
        (4, 2),
        (5, 3),
        (6, 3),
        (7, 4),
        (8, 6),
        (1, 0),
        (13, 0),
    ] {
        assert_eq!(
            fields(Some((false, true)), Some(ps)),
            want,
            "pic_struct {ps}"
        );
    }
    for ps in [1, 2, 9, 10, 11, 12] {
        assert_eq!(fields(Some((true, true)), Some(ps)), 1, "pic_struct {ps}");
    }
    assert_eq!(fields(None, None), 2);
    assert_eq!(fields(Some((false, false)), Some(5)), 2);
    assert_eq!(fields(Some((false, true)), None), 0);
    assert_eq!(fields(Some((true, false)), None), 1);
}

/// Sans VUI, `frame_field_info_present_flag` vaut 1 si la source est dite à la fois progressive et entrelacée
/// (H.265 §E.3.1) : l'image dure ce que dit `pic_struct`.
#[test]
#[ma_trace::covers("TIME.CADENCE.01")]
fn hevc_pic_struct_is_read_when_inferred_without_vui() {
    for source in [(true, true), (true, false), (false, true), (false, false)] {
        for (ps, fields) in [(Some(5), 3), (Some(7), 4), (Some(0), 2), (None, 0)] {
            let mut nals = vec![hevc_sps_source(None, source), hevc_pps(0, 0)];
            nals.extend(ps.map(|p| timing_sei(&[39 << 1, 1], &[p << 4 | 0b0100])));
            nals.push(hevc_slice(19, true, 0, 0, 2));
            let want = if source == (true, true) { fields } else { 2 };
            assert_eq!(fields_of(Codec::Hevc, &nals), [want], "{source:?} {ps:?}");
        }
    }
}

/// H.262 C.9 à C.12 : `repeat_first_field`, `top_field_first`, `progressive_sequence`.
#[test]
fn mpeg2_repeated_fields() {
    let coding = |structure: u64, tff: u64, rff: u64| {
        let mut w = BitWriter::new();
        w.u(4, 8);
        w.u(16, 0xFFFF);
        w.u(2, 0);
        w.u(2, structure);
        w.u(1, tff);
        w.u(5, 0);
        w.u(1, rff);
        w.u(1, 0);
        w.u(2, 0b10); // progressive_frame, composite_display_flag
        [vec![0xB5], w.finish()].concat()
    };
    let fields = |progressive: bool, pce: Vec<u8>| {
        let mut ext = SEQ_EXT.to_vec();
        ext[2] = if progressive { 0x8A } else { 0x82 };
        let nals = [SH.to_vec(), ext, picture(1), pce, SLICE.to_vec()];
        let (data, _) = mpeg2(&nals);
        run(Codec::Mpeg2, &data)[0].meta.display_fields
    };
    assert_eq!(fields(false, coding(3, 1, 0)), 2);
    assert_eq!(fields(false, coding(3, 1, 1)), 3);
    assert_eq!(fields(false, coding(3, 0, 1)), 3);
    assert_eq!(fields(false, coding(1, 0, 0)), 1);
    assert_eq!(fields(true, coding(3, 0, 0)), 2);
    assert_eq!(fields(true, coding(3, 0, 1)), 4);
    assert_eq!(fields(true, coding(3, 1, 1)), 6);
    // MPEG-1 : une image par période ; MPEG-2 sans `picture_coding_extension` : inconnu.
    let of = |nals: &[Vec<u8>]| run(Codec::Mpeg2, &mpeg2(nals).0)[0].meta.display_fields;
    assert_eq!(of(&[SH.to_vec(), picture(1), SLICE.to_vec()]), 2);
    let bare = [SH.to_vec(), SEQ_EXT.to_vec(), picture(1), SLICE.to_vec()];
    assert_eq!(of(&bare), 0);
    // Sans en-tête de séquence, une répétition ne dit pas combien de trames.
    assert_eq!(of(&[picture(1), coding(3, 1, 1), SLICE.to_vec()]), 0);
    assert_eq!(of(&[picture(1), coding(3, 1, 0), SLICE.to_vec()]), 2);
}
