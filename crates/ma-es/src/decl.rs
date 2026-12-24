//! Ce que déclare un jeu de paramètres (M8c, Tâche 3) : profil, niveau, taille, SAR,
//! fréquence, couleurs, lus du 1er SPS (H.264, HEVC avec son VPS) ou du 1er `sequence_header`
//! et de ses extensions (MPEG-2), pour les comparer à ce que déclare un conteneur (`avcC`,
//! `hvcC`, `tkhd`, `pasp`, `colr`) et à la durée des échantillons.
//!
//! Lecture en mode rapide ([`Fast`]) par la crate de la norme, comme [`crate::ColorTracker`] :
//! aucune faute n'est rendue, rien n'est gardé.

use ma_bits::{Fast, rbsp};
use ma_core::{Codec, ParamKind, Scan, SeqInfo};

use crate::startcode::unit_type;

/// Description de couleur d'un VUI (`colour_description_present_flag`) : tables E-3, E-4 et
/// E-5 de H.264 et de HEVC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColourDesc {
    pub primaries: u8,
    pub transfer: u8,
    pub matrix: u8,
}

/// Déclarations d'un jeu de paramètres.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamDecl {
    pub codec: Codec,
    /// H.264 : `profile_idc`, `constraint_flags` (octet), `level_idc` ; HEVC :
    /// `general_profile_idc`, compatibilité (32 bits), `general_level_idc` ; MPEG-2 : 0.
    pub profile: u8,
    pub compat: u32,
    pub level: u8,
    /// HEVC : `general_profile_space`.
    pub profile_space: Option<u8>,
    /// HEVC : `general_tier_flag`.
    pub tier: Option<bool>,
    /// Taille rognée, SAR, fréquence (VUI, sinon VPS).
    pub seq: SeqInfo,
    /// H.264 et HEVC : description de couleur du VUI ; MPEG-2 : jamais (seule la matrice est
    /// lue de `sequence_display_extension`).
    pub colour: Option<ColourDesc>,
    /// H.264 et HEVC : `video_full_range_flag` ; MPEG-2 : jamais déclarée.
    pub full_range: Option<bool>,
    /// La fréquence de `seq` se compare à une durée d'échantillon : H.264
    /// `fixed_frame_rate_flag` et `frame_mbs_only` ; HEVC `!field_seq` ; MPEG-2
    /// `progressive_sequence`. Toujours faux sans fréquence.
    pub frame_timing: bool,
}

/// Noms des champs comparés par [`param_diff`], dans son ordre.
pub const DECL_FIELDS: &[&str] = &[
    "profile_idc",
    "constraint_flags",
    "level_idc",
    "width",
    "height",
    "chroma_format_idc",
    "bit_depth_luma",
    "bit_depth_chroma",
    "sar",
    "frame_rate",
    "colour_primaries",
    "transfer_characteristics",
    "matrix_coefficients",
    "full_range",
];

/// Déclarations du 1er SPS de `units` (NAL sans code de début, octets d'émulation compris ;
/// HEVC : le VPS cité est pris s'il y est) ; MPEG-2 : 1er `sequence_header` puis ses
/// extensions. `None` sans jeu lisible jusqu'à sa taille (H.264, HEVC : `core_ok`).
#[must_use]
pub fn stream_decl(codec: Codec, units: &[&[u8]]) -> Option<StreamDecl> {
    match codec {
        Codec::H264 => h264(units),
        Codec::Hevc => hevc(units),
        Codec::Mpeg2 => mpeg2(units),
    }
}

fn kind_of(codec: Codec, u: &[u8]) -> Option<u8> {
    u.first().map(|&b| unit_type(codec, b))
}

fn colour(p: Option<u8>, t: Option<u8>, m: Option<u8>) -> Option<ColourDesc> {
    Some(ColourDesc {
        primaries: p?,
        transfer: t?,
        matrix: m?,
    })
}

fn h264(units: &[&[u8]]) -> Option<StreamDecl> {
    let nal = units.iter().find(|u| kind_of(Codec::H264, u) == Some(7))?;
    let mut cx = ma_h264::Context::new();
    let p = cx.parse(&rbsp(nal).data, true, &mut Fast);
    let ma_h264::Unit::Sps { id } = p.unit else {
        return None;
    };
    let sps = cx.sps(id).filter(|s| s.core_ok)?;
    let vui = sps.vui.as_ref();
    let seq = ma_h264::seq_info(sps);
    let fixed = vui
        .and_then(|v| v.timing)
        .is_some_and(|t| t.fixed_frame_rate);
    Some(StreamDecl {
        codec: Codec::H264,
        profile: sps.profile_idc,
        compat: u32::from(sps.constraint_flags),
        level: sps.level_idc,
        profile_space: None,
        tier: None,
        colour: vui.and_then(|v| {
            colour(
                v.colour_primaries,
                v.transfer_characteristics,
                v.matrix_coefficients,
            )
        }),
        full_range: vui.and_then(|v| v.full_range),
        frame_timing: fixed && sps.frame_mbs_only && seq.frame_rate.is_some(),
        seq,
    })
}

fn hevc(units: &[&[u8]]) -> Option<StreamDecl> {
    let mut cx = ma_h265::Context::new();
    // Les VPS d'abord (qu'ils précèdent ou suivent le SPS), puis le 1er SPS.
    for u in units.iter().filter(|u| kind_of(Codec::Hevc, u) == Some(32)) {
        cx.parse(&rbsp(u).data, true, &mut Fast);
    }
    let nal = units.iter().find(|u| kind_of(Codec::Hevc, u) == Some(33))?;
    let p = cx.parse(&rbsp(nal).data, true, &mut Fast);
    let ma_h265::Unit::Sps { id } = p.unit else {
        return None;
    };
    let sps = cx.sps(id).filter(|s| s.core_ok)?;
    let vui = sps.vui.as_ref();
    let seq = ma_h265::seq_info(sps, cx.vps(sps.vps_id));
    let field_seq = vui.is_some_and(|v| v.field_seq);
    Some(StreamDecl {
        codec: Codec::Hevc,
        profile: sps.ptl.profile_idc,
        compat: sps.ptl.compatibility,
        level: sps.ptl.level_idc,
        profile_space: Some(sps.ptl.profile_space),
        tier: Some(sps.ptl.tier),
        colour: vui.and_then(|v| {
            colour(
                v.colour_primaries,
                v.transfer_characteristics,
                v.matrix_coefficients,
            )
        }),
        full_range: vui.and_then(|v| v.full_range),
        frame_timing: !field_seq && seq.frame_rate.is_some(),
        seq,
    })
}

fn mpeg2(units: &[&[u8]]) -> Option<StreamDecl> {
    let start = units.iter().position(|u| u.first() == Some(&0xB3))?;
    let mut cx = ma_mpeg2v::Context::new();
    cx.parse(units[start], true, &mut Fast);
    for u in units[start + 1..]
        .iter()
        .take_while(|u| u.first() == Some(&0xB5))
    {
        cx.parse(u, true, &mut Fast);
    }
    let seq = ma_mpeg2v::seq_info(cx.sequence()?);
    Some(StreamDecl {
        codec: Codec::Mpeg2,
        profile: 0,
        compat: 0,
        level: 0,
        profile_space: None,
        tier: None,
        colour: None,
        full_range: None,
        frame_timing: seq.scan == Scan::Progressive && seq.frame_rate.is_some(),
        seq,
    })
}

/// Genre et identifiant de chaque jeu de paramètres de `units`, lus dans l'ordre avec un même
/// contexte (un VPS ou un SPS lu sert aux suivants : configuration `avcC`/`hvcC`) ; `None` pour
/// une unité qui n'est pas un jeu, ou dont l'identifiant est illisible. MPEG-2 : un
/// `sequence_header` est le jeu 0. Unités sans code de début, en-tête compris.
#[must_use]
pub fn param_set_ids(codec: Codec, units: &[&[u8]]) -> Vec<Option<(ParamKind, u8)>> {
    match codec {
        Codec::H264 => {
            let mut cx = ma_h264::Context::new();
            units
                .iter()
                .map(|u| match cx.parse(&rbsp(u).data, true, &mut Fast).unit {
                    ma_h264::Unit::Sps { id } => Some((ParamKind::Sps, id)),
                    ma_h264::Unit::Pps { id, .. } => Some((ParamKind::Pps, id)),
                    _ => None,
                })
                .collect()
        }
        Codec::Hevc => {
            let mut cx = ma_h265::Context::new();
            units
                .iter()
                .map(|u| match cx.parse(&rbsp(u).data, true, &mut Fast).unit {
                    ma_h265::Unit::Vps { id } => Some((ParamKind::Vps, id)),
                    ma_h265::Unit::Sps { id } => Some((ParamKind::Sps, id)),
                    ma_h265::Unit::Pps { id, .. } => Some((ParamKind::Pps, id)),
                    _ => None,
                })
                .collect()
        }
        Codec::Mpeg2 => units
            .iter()
            .map(|u| (u.first() == Some(&0xB3)).then_some((ParamKind::Mpeg2Sequence, 0)))
            .collect(),
    }
}

/// Pour chaque champ de [`DECL_FIELDS`], dans son ordre : vrai s'il diffère.
fn differs(a: &StreamDecl, b: &StreamDecl) -> [bool; 14] {
    let (ca, cb) = (a.colour, b.colour);
    let (sa, sb) = (&a.seq, &b.seq);
    [
        a.profile != b.profile,
        a.compat != b.compat,
        a.level != b.level,
        sa.width != sb.width,
        sa.height != sb.height,
        sa.chroma != sb.chroma,
        sa.bit_depth_luma != sb.bit_depth_luma,
        sa.bit_depth_chroma != sb.bit_depth_chroma,
        sa.sar != sb.sar,
        sa.frame_rate != sb.frame_rate,
        ca.map(|c| c.primaries) != cb.map(|c| c.primaries),
        ca.map(|c| c.transfer) != cb.map(|c| c.transfer),
        ca.map(|c| c.matrix) != cb.map(|c| c.matrix),
        a.full_range != b.full_range,
    ]
}

/// Champs qui diffèrent entre deux SPS (ou VPS, PPS) de même genre et identifiant, dans
/// l'ordre de [`DECL_FIELDS`] ; `["bytes"]` si seuls les octets diffèrent (VPS, PPS, ou SPS
/// illisible ; HEVC : `general_profile_space` ou `general_tier_flag`) ; vide s'ils sont
/// égaux. Unités sans code de début, octets d'émulation compris ; MPEG-2 : un
/// `sequence_header`.
#[must_use]
pub fn param_diff(codec: Codec, declared: &[u8], measured: &[u8]) -> Vec<&'static str> {
    if declared == measured {
        return Vec::new();
    }
    let sps = match codec {
        Codec::H264 => 7,
        Codec::Hevc => 33,
        Codec::Mpeg2 => 0xB3,
    };
    let decl = |u: &[u8]| {
        (kind_of(codec, u) == Some(sps))
            .then(|| stream_decl(codec, &[u]))
            .flatten()
    };
    let named: Vec<&'static str> = match (decl(declared), decl(measured)) {
        (Some(a), Some(b)) => DECL_FIELDS
            .iter()
            .zip(differs(&a, &b))
            .filter_map(|(&n, d)| d.then_some(n))
            .collect(),
        _ => Vec::new(),
    };
    if named.is_empty() {
        vec!["bytes"]
    } else {
        named
    }
}
