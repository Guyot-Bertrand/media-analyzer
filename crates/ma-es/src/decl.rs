//! Ce que déclare un jeu de paramètres (M8c, Tâche 3) : profil, niveau, taille, SAR,
//! fréquence, couleurs, lus du 1er SPS (H.264, HEVC avec son VPS) ou du 1er `sequence_header`
//! et de ses extensions (MPEG-2), pour les comparer à ce que déclare un conteneur (`avcC`,
//! `hvcC`, `tkhd`, `pasp`, `colr`) et à la durée des échantillons.
//!
//! Lecture en mode rapide ([`Fast`]) par la crate de la norme, comme [`crate::ColorTracker`] :
//! aucune faute n'est rendue, rien n'est gardé. Les déclarations sont tirées des faits
//! ([`VideoFacts`]).

use ma_bits::{Fast, rbsp};
use ma_core::facts::{PictureCoding, VideoFacts};
use ma_core::{Codec, ParamKind, Ratio, Scan, SeqInfo};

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
    /// Cadence des images codées : celle de `seq`, sauf en HEVC codé en trames (le double). C'est
    /// elle que compare [`param_diff`].
    pub picture_rate: Option<Ratio>,
    /// H.264 et HEVC : description de couleur du VUI ; MPEG-2 : jamais (seule la matrice est
    /// lue de `sequence_display_extension`).
    pub colour: Option<ColourDesc>,
    /// H.264 et HEVC : `video_full_range_flag` ; MPEG-2 : jamais déclarée.
    pub full_range: Option<bool>,
    /// La fréquence de `seq` se compare à une durée d'échantillon : H.264
    /// `fixed_frame_rate_flag` et `frame_mbs_only` ; HEVC `!field_seq`, et une
    /// durée d'image que donne la fréquence : le flux n'annonce pas `pic_struct`, ou celui
    /// d'une image ne répète aucune trame ; MPEG-2 `progressive_sequence`. Toujours faux sans
    /// fréquence.
    pub frame_timing: bool,
    /// HEVC : la durée d'une image dépend d'un `pic_struct` qui n'a pas été donné.
    pub wants_pic_struct: bool,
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
/// `pic_struct` : HEVC, celui d'une image du flux, s'il est connu ([`StreamDecl::wants_pic_struct`]).
#[must_use]
pub fn stream_decl(codec: Codec, units: &[&[u8]], pic_struct: Option<u8>) -> Option<StreamDecl> {
    match codec {
        Codec::H264 => h264(units),
        Codec::Hevc => hevc(units, pic_struct),
        Codec::Mpeg2 => mpeg2(units),
    }
}

fn kind_of(codec: Codec, u: &[u8]) -> Option<u8> {
    u.first().map(|&b| unit_type(codec, b))
}

/// Déclarations tirées des faits d'une séquence H.264 ou HEVC ; `frame_timing` : sa cadence, si
/// elle est déclarée, se compare à une durée d'échantillon.
fn declared(f: VideoFacts, frame_timing: bool) -> StreamDecl {
    let profile = f.profile.unwrap_or_default();
    let level = f.level.unwrap_or_default();
    let colour = match (f.primaries, f.transfer, f.matrix) {
        (Some(primaries), Some(transfer), Some(matrix)) => Some(ColourDesc {
            primaries,
            transfer,
            matrix,
        }),
        _ => None,
    };
    StreamDecl {
        codec: f.seq.codec,
        profile: profile.idc,
        compat: profile.compat,
        level: level.idc,
        profile_space: profile.space,
        tier: level.high_tier,
        colour,
        full_range: f.full_range,
        frame_timing: frame_timing && f.seq.frame_rate.is_some(),
        wants_pic_struct: false,
        picture_rate: f.picture_rate,
        seq: f.seq,
    }
}

fn h264(units: &[&[u8]]) -> Option<StreamDecl> {
    let nal = units.iter().find(|u| kind_of(Codec::H264, u) == Some(7))?;
    let mut cx = ma_h264::Context::new();
    let p = cx.parse(&rbsp(nal).data, true, &mut Fast);
    let ma_h264::Unit::Sps { id } = p.unit else {
        return None;
    };
    let f = ma_h264::facts(cx.sps(id).filter(|s| s.core_ok)?, None);
    let timing = f.fixed_rate == Some(true) && f.coding == PictureCoding::Frames;
    Some(declared(f, timing))
}

fn hevc(units: &[&[u8]], pic_struct: Option<u8>) -> Option<StreamDecl> {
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
    let vps = cx.vps(sps.vps_id);
    let f = ma_h265::facts_shown(sps, vps, None, pic_struct);
    let frames = f.coding != PictureCoding::Fields;
    let told = ma_h265::frame_field_info(sps);
    let fixed = fixed_rate(sps, vps);
    // `pic_struct` ne donne la durée d'une image qu'à cadence fixe : sinon, le tic n'est qu'une unité de
    // temps. Une image répétée dure plus que la fréquence ne le dit.
    let timing = match pic_struct {
        _ if !told => frames,
        Some(0 | 3 | 4) => frames && fixed,
        _ => false,
    };
    Some(StreamDecl {
        wants_pic_struct: frames && fixed && told && pic_struct.is_none(),
        ..declared(f, timing)
    })
}

/// MPEG-2 : ni profil, ni niveau, ni couleurs, qu'aucun conteneur ne déclare sous cette forme.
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
    let f = ma_mpeg2v::facts(cx.sequence()?);
    let timing = f.seq.scan == Scan::Progressive;
    Some(StreamDecl {
        profile: 0,
        level: 0,
        colour: None,
        ..declared(f, timing)
    })
}

/// Unités d'un bloc de séquence MPEG-2 (codes de début internes compris).
#[must_use]
pub fn sequence_units(block: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut k = 0;
    while k + 3 <= block.len() {
        if block[k..k + 3] == [0, 0, 1] {
            out.push(&block[start..k]);
            k += 3;
            start = k;
        } else {
            k += 1;
        }
    }
    out.push(&block[start..]);
    out.retain(|u| !u.is_empty());
    out
}

/// Ce qu'un jeu de paramètres dit du temps, pour l'analyse de timing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimingDecl {
    /// Images affichées par seconde, seulement si le jeu les dit fixes : H.264,
    /// `fixed_frame_rate_flag` = 1 ; HEVC, durée fixe donnée par le HRD ; MPEG-2, toujours.
    pub frame_rate: Option<Ratio>,
    /// Faible délai : `low_delay_hrd_flag` (H.264, HEVC), `low_delay` (MPEG-2). Une image peut alors
    /// arriver après son instant de décodage. HEVC : vrai si le HRD du SPS ou celui du VPS le dit,
    /// pour ne pas accuser une image permise par l'un des deux ; `VideoFacts::low_delay_hrd` est
    /// celui du seul HRD retenu.
    pub low_delay: bool,
    /// HEVC : la cadence est fixe, mais dépend d'un `pic_struct` qui n'a pas été donné.
    pub wants_pic_struct: bool,
}

/// Lit `set` : SPS (H.264, HEVC ; `vps` : celui qu'il cite), ou séquence MPEG-2 et ses extensions,
/// tels que les rend [`crate::ParamSetEvent`]. `None` s'il est illisible. `pic_struct` : HEVC, celui
/// d'une image de la séquence, s'il est connu ([`TimingDecl::wants_pic_struct`]).
#[must_use]
pub fn timing_decl(
    codec: Codec,
    vps: Option<&[u8]>,
    set: &[u8],
    pic_struct: Option<u8>,
) -> Option<TimingDecl> {
    match codec {
        Codec::H264 => {
            let mut cx = ma_h264::Context::new();
            let ma_h264::Unit::Sps { id } = cx.parse(&rbsp(set).data, true, &mut Fast).unit else {
                return None;
            };
            let sps = cx.sps(id).filter(|s| s.core_ok)?;
            Some(avc_timing(sps))
        }
        Codec::Hevc => {
            let mut cx = ma_h265::Context::new();
            if let Some(vps) = vps {
                cx.parse(&rbsp(vps).data, true, &mut Fast);
            }
            let ma_h265::Unit::Sps { id } = cx.parse(&rbsp(set).data, true, &mut Fast).unit else {
                return None;
            };
            let sps = cx.sps(id).filter(|s| s.core_ok)?;
            Some(hevc_timing(sps, cx.vps(sps.vps_id), pic_struct))
        }
        Codec::Mpeg2 => {
            let mut cx = ma_mpeg2v::Context::new();
            for u in sequence_units(set) {
                cx.parse(u, true, &mut Fast);
            }
            cx.sequence().map(mpeg2_timing)
        }
    }
}

pub(crate) fn avc_timing(sps: &ma_h264::Sps) -> TimingDecl {
    let f = ma_h264::facts(sps, None);
    TimingDecl {
        frame_rate: f.seq.frame_rate.filter(|_| f.fixed_rate == Some(true)),
        low_delay: sps.vui.as_ref().and_then(|v| v.low_delay_hrd) == Some(true),
        wants_pic_struct: false,
    }
}

/// HRD du SPS, puis du VPS.
fn hrds<'a>(sps: &'a ma_h265::Sps, vps: Option<&'a ma_h265::Vps>) -> [Option<&'a ma_h265::Hrd>; 2] {
    [
        sps.vui.as_ref().and_then(|v| v.hrd.as_ref()),
        vps.and_then(|v| v.hrd.as_ref()),
    ]
}

/// Durée fixe d'image, donnée par le HRD de l'horloge qui donne la cadence : celle du VUI, sinon
/// celle du VPS.
fn fixed_rate(sps: &ma_h265::Sps, vps: Option<&ma_h265::Vps>) -> bool {
    let clock = usize::from(sps.vui.as_ref().is_none_or(|v| v.timing.is_none()));
    hrds(sps, vps)[clock].is_some_and(|h| h.complete && h.picture_ticks.is_some())
}

pub(crate) fn hevc_timing(
    sps: &ma_h265::Sps,
    vps: Option<&ma_h265::Vps>,
    pic_struct: Option<u8>,
) -> TimingDecl {
    let f = ma_h265::facts_shown(sps, vps, None, pic_struct);
    let fixed = fixed_rate(sps, vps);
    let frames = f.coding != PictureCoding::Fields;
    TimingDecl {
        frame_rate: f.seq.frame_rate.filter(|_| fixed),
        low_delay: hrds(sps, vps).into_iter().flatten().any(|h| h.low_delay),
        wants_pic_struct: fixed && frames && pic_struct.is_none() && ma_h265::frame_field_info(sps),
    }
}

pub(crate) fn mpeg2_timing(s: &ma_mpeg2v::Sequence) -> TimingDecl {
    TimingDecl {
        frame_rate: ma_mpeg2v::facts(s).seq.frame_rate,
        low_delay: s.low_delay == Some(true),
        wants_pic_struct: false,
    }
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
        a.picture_rate != b.picture_rate,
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
            .then(|| stream_decl(codec, &[u], None))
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
