//! Tables PAT, PMT, SDT, descripteurs et classification des flux élémentaires.

use ma_core::Codec;
use ma_core::descriptors::{
    AvcDescriptor, HevcDescriptor, StdDescriptor, TimingDescriptor, TimingDescriptors,
    VideoDescriptors, VideoStreamDescriptor,
};
use ma_core::hdr::DoviConfig;

use crate::psi::Section;

/// Descripteur MPEG/DVB brut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Descriptor {
    pub tag: u8,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pat {
    pub ts_id: u16,
    /// (numéro de programme, PID de PMT). L'entrée du programme 0 (PID de NIT) est omise.
    pub programs: Vec<(u16, u16)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PmtStream {
    pub stream_type: u8,
    pub pid: u16,
    pub descriptors: Vec<Descriptor>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pmt {
    pub program_number: u16,
    pub version: u8,
    pub pcr_pid: u16,
    pub descriptors: Vec<Descriptor>,
    pub streams: Vec<PmtStream>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SdtService {
    pub service_id: u16,
    pub provider: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sdt {
    pub ts_id: u16,
    pub services: Vec<SdtService>,
}

const TABLE_PAT: u8 = 0x00;
const TABLE_PMT: u8 = 0x02;
/// SDT du flux courant (`actual`).
const TABLE_SDT_ACTUAL: u8 = 0x42;
const TAG_SERVICE: u8 = 0x48;

/// Lit une boucle de descripteurs ; `None` si un descripteur dépasse la boucle.
fn descriptors(mut b: &[u8]) -> Option<Vec<Descriptor>> {
    let mut out = Vec::new();
    while !b.is_empty() {
        let (&tag, rest) = b.split_first()?;
        let (&len, rest) = rest.split_first()?;
        let data = rest.get(..usize::from(len))?;
        out.push(Descriptor {
            tag,
            data: data.to_vec(),
        });
        b = &rest[usize::from(len)..];
    }
    Some(out)
}

fn be16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from(*b.get(at)?) << 8 | u16::from(*b.get(at + 1)?))
}

/// PAT. Le CRC n'est pas vérifié ici (voir `Section::crc_ok`).
#[must_use]
pub fn parse_pat(s: &Section) -> Option<Pat> {
    if s.table_id != TABLE_PAT || !s.body.len().is_multiple_of(4) {
        return None;
    }
    let programs = s
        .body
        .as_chunks::<4>()
        .0
        .iter()
        .filter_map(|e| {
            let number = u16::from(e[0]) << 8 | u16::from(e[1]);
            let pid = (u16::from(e[2]) << 8 | u16::from(e[3])) & 0x1FFF;
            (number != 0).then_some((number, pid))
        })
        .collect();
    Some(Pat {
        ts_id: s.table_id_ext,
        programs,
    })
}

/// PMT.
#[must_use]
pub fn parse_pmt(s: &Section) -> Option<Pmt> {
    if s.table_id != TABLE_PMT {
        return None;
    }
    let b = &s.body;
    let pcr_pid = be16(b, 0)? & 0x1FFF;
    let info_len = usize::from(be16(b, 2)? & 0x0FFF);
    let program_descriptors = descriptors(b.get(4..4 + info_len)?)?;
    let mut rest = &b[4 + info_len..];
    let mut streams = Vec::new();
    while !rest.is_empty() {
        let es_len = usize::from(be16(rest, 3)? & 0x0FFF);
        streams.push(PmtStream {
            stream_type: rest[0],
            pid: be16(rest, 1)? & 0x1FFF,
            descriptors: descriptors(rest.get(5..5 + es_len)?)?,
        });
        rest = &rest[5 + es_len..];
    }
    Some(Pmt {
        program_number: s.table_id_ext,
        version: s.version,
        pcr_pid,
        descriptors: program_descriptors,
        streams,
    })
}

/// SDT du flux courant (`table_id` 0x42) : nom et fournisseur de chaque service.
#[must_use]
pub fn parse_sdt(s: &Section) -> Option<Sdt> {
    if s.table_id != TABLE_SDT_ACTUAL {
        return None;
    }
    // original_network_id (2) et un octet réservé.
    let mut rest = s.body.get(3..)?;
    let mut services = Vec::new();
    while !rest.is_empty() {
        let loop_len = usize::from(be16(rest, 3)? & 0x0FFF);
        let descs = descriptors(rest.get(5..5 + loop_len)?)?;
        let (provider, name) = descs
            .iter()
            .find(|d| d.tag == TAG_SERVICE)
            .and_then(|d| service_names(&d.data))
            .unwrap_or_default();
        services.push(SdtService {
            service_id: be16(rest, 0)?,
            provider,
            name,
        });
        rest = &rest[5 + loop_len..];
    }
    Some(Sdt {
        ts_id: s.table_id_ext,
        services,
    })
}

/// (fournisseur, nom) d'un `service_descriptor`.
fn service_names(d: &[u8]) -> Option<(String, String)> {
    // service_type, provider_name_length, provider, service_name_length, name.
    let plen = usize::from(*d.get(1)?);
    let provider = d.get(2..2 + plen)?;
    let nlen = usize::from(*d.get(2 + plen)?);
    let name = d.get(3 + plen..3 + plen + nlen)?;
    Some((dvb_string(provider), dvb_string(name)))
}

/// Symboles ISO 6937 (EN 300 468, annexe A) des octets 0xA0 à 0xFF ; `'\0'` = non défini.
/// Les octets 0xC0 à 0xCF sont des diacritiques (traités à part).
const ISO6937_HIGH: [char; 96] = [
    '\u{A0}', '¡', '¢', '£', '€', '¥', '\0', '§', '¤', '‘', '“', '«', '←', '↑', '→',
    '↓', // A0
    '°', '±', '²', '³', '×', 'µ', '¶', '·', '÷', '’', '”', '»', '¼', '½', '¾', '¿', // B0
    '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0',
    '\0', // C0
    '―', '¹', '®', '©', '™', '♪', '¬', '¦', '\0', '\0', '\0', '\0', '⅛', '⅜', '⅝', '⅞', // D0
    'Ω', 'Æ', 'Đ', 'ª', 'Ħ', '\0', 'Ĳ', 'Ŀ', 'Ł', 'Ø', 'Œ', 'º', 'Þ', 'Ŧ', 'Ŋ', 'ŉ', // E0
    'ĸ', 'æ', 'đ', 'ð', 'ħ', 'ı', 'ĳ', 'ŀ', 'ł', 'ø', 'œ', 'ß', 'þ', 'ŧ', 'ŋ', '\u{AD}', // F0
];

/// Diacritique ISO 6937 (octet 0xC1 à 0xCF) : (octet, signe combinant, lettres de base, lettres
/// précomposées correspondantes).
const ISO6937_MARKS: [(u8, char, &str, &str); 13] = [
    (0xC1, '\u{300}', "AEIOUaeiou", "ÀÈÌÒÙàèìòù"),
    (
        0xC2,
        '\u{301}',
        "AEIOUYaeiouyCcLlNnRrSsZz",
        "ÁÉÍÓÚÝáéíóúýĆćĹĺŃńŔŕŚśŹź",
    ),
    (
        0xC3,
        '\u{302}',
        "AEIOUaeiouCcGgHhJjSsWwYy",
        "ÂÊÎÔÛâêîôûĈĉĜĝĤĥĴĵŜŝŴŵŶŷ",
    ),
    (0xC4, '\u{303}', "ANOanoIiUu", "ÃÑÕãñõĨĩŨũ"),
    (0xC5, '\u{304}', "AEIOUaeiou", "ĀĒĪŌŪāēīōū"),
    (0xC6, '\u{306}', "AGUagu", "ĂĞŬăğŭ"),
    (0xC7, '\u{307}', "CEGIZcegz", "ĊĖĠİŻċėġż"),
    (0xC8, '\u{308}', "AEIOUaeiouyY", "ÄËÏÖÜäëïöüÿŸ"),
    (0xCA, '\u{30A}', "AUau", "ÅŮåů"),
    (0xCB, '\u{327}', "CGKLNRSTcgklnrst", "ÇĢĶĻŅŖŞŢçģķļņŗşţ"),
    (0xCD, '\u{30B}', "OUou", "ŐŰőű"),
    (0xCE, '\u{328}', "AEIUaeiu", "ĄĘĮŲąęįų"),
    (0xCF, '\u{30C}', "CDELNRSTZcdelnrstz", "ČĎĚĽŇŘŠŤŽčďěľňřšťž"),
];

/// Décode du texte ISO 6937 (table par défaut de DVB). Un diacritique suivi d'un caractère de G0
/// (0x20 à 0x7E) donne le caractère précomposé s'il existe, sinon ce caractère suivi du signe
/// combinant. Un diacritique non défini (0xC0, 0xC9, 0xCC), en fin de texte ou suivi d'un octet
/// hors G0 (autre diacritique, contrôle, symbole de G1) donne U+FFFD **sans consommer** l'octet
/// suivant, qui est décodé pour lui-même ; un octet non défini donne aussi U+FFFD.
fn iso6937(b: &[u8]) -> String {
    let mut out = String::new();
    let mut bytes = b.iter().copied().peekable();
    while let Some(c) = bytes.next() {
        match c {
            0xC0..=0xCF => {
                let mark = ISO6937_MARKS.iter().find(|m| m.0 == c);
                // La base n'est consommée que si le diacritique est défini.
                let base = mark.and_then(|_| bytes.next_if(|b| (0x20..=0x7E).contains(b)));
                match (mark, base) {
                    (Some(&(_, combining, bases, composed)), Some(base)) => {
                        let base = char::from(base);
                        let pre = bases
                            .chars()
                            .position(|x| x == base)
                            .and_then(|i| composed.chars().nth(i));
                        if let Some(ch) = pre {
                            out.push(ch);
                        } else {
                            out.push(base);
                            out.push(combining);
                        }
                    }
                    _ => out.push('\u{FFFD}'),
                }
            }
            0xA0..=0xFF => match ISO6937_HIGH[usize::from(c - 0xA0)] {
                '\0' => out.push('\u{FFFD}'),
                ch => out.push(ch),
            },
            _ => out.push(char::from(c)),
        }
    }
    out
}

/// Texte DVB : 0x15 ⇒ UTF-8 ; `0x10 0x00 0x01` ⇒ Latin-1 ; sans préfixe ⇒ ISO 6937 (table par
/// défaut d'EN 300 468) ; tout autre jeu de caractères ⇒ un U+FFFD par octet. Les contrôles C1
/// (U+0080 à U+009F, dont les codes d'emphase 0x86/0x87 et le saut de ligne 0x8A) et leurs
/// équivalents UTF-8 privés U+E086, U+E087 et U+E08A sont retirés.
#[must_use]
pub fn dvb_string(b: &[u8]) -> String {
    let latin1 = |t: &[u8]| t.iter().map(|&c| char::from(c)).collect::<String>();
    let text = match b {
        [] => String::new(),
        [0x15, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        [0x10, 0x00, 0x01, rest @ ..] => latin1(rest),
        [0x10, rest @ ..] => "\u{FFFD}".repeat(rest.len().saturating_sub(2)),
        [first, rest @ ..] if *first < 0x20 => "\u{FFFD}".repeat(rest.len()),
        _ => iso6937(b),
    };
    text.chars()
        .filter(|c| {
            !matches!(
                c,
                '\u{80}'..='\u{9F}' | '\u{E086}' | '\u{E087}' | '\u{E08A}'
            )
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioKind {
    Aac,
    AacLatm,
    Ac3,
    Eac3,
    Ac4,
    Mpeg,
}

/// Nature d'un flux élémentaire d'après `stream_type` et ses descripteurs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamKind {
    /// `None` : codec reconnu comme vidéo mais non analysé (VC-1…).
    Video(Option<Codec>),
    /// `None` : audio générique.
    Audio(Option<AudioKind>),
    Subtitles,
    Teletext,
    Scte35,
    Data,
}

const TAG_AC3: u8 = 0x6A;
const TAG_ENHANCED_AC3: u8 = 0x7A;
const TAG_SUBTITLING: u8 = 0x59;
const TAG_TELETEXT: u8 = 0x56;
const TAG_EXTENSION: u8 = 0x7F;
/// `descriptor_tag_extension` de l'AC-4.
const EXT_AC4: u8 = 0x15;

/// `metadata_descriptor` (ISO/IEC 13818-1 §2.6.60).
const TAG_METADATA: u8 = 0x26;
/// `registration_descriptor` (ISO/IEC 13818-1 §2.6.8).
const TAG_REGISTRATION: u8 = 0x05;
/// `stream_type` des métadonnées portées par des PES (ISO/IEC 13818-1 §2.4.4.10).
const METADATA_IN_PES: u8 = 0x15;

/// Flux de métadonnées temporisées ID3 (spécification Apple « Timed Metadata for HTTP Live
/// Streaming ») : `stream_type` 0x15 et un `metadata_descriptor` dont le format est
/// `0xFF` suivi de l'identifiant `ID3 `, ou, à défaut (packagers qui ne l'écrivent pas), un
/// `registration_descriptor` dont le `format_identifier` est `ID3 `. Lecture bornée par le
/// descripteur (jamais de panique).
#[must_use]
pub fn is_id3(stream_type: u8, descriptors: &[Descriptor]) -> bool {
    stream_type == METADATA_IN_PES
        && descriptors.iter().any(|d| {
            if d.tag == TAG_REGISTRATION {
                return d.data.get(..4) == Some(b"ID3 ");
            }
            if d.tag != TAG_METADATA {
                return false;
            }
            let b = &d.data;
            // metadata_application_format (16), identifiant (32) s'il vaut 0xFFFF.
            let at = match b.get(..2) {
                Some([0xFF, 0xFF]) => 6,
                Some(_) => 2,
                None => return false,
            };
            // metadata_format (8), identifiant (32) s'il vaut 0xFF.
            b.get(at) == Some(&0xFF) && b.get(at + 1..at + 5) == Some(b"ID3 ")
        })
}

/// `DOVI_video_stream_descriptor` (« Dolby Vision Streams Within the MPEG-2 Transport Stream
/// Format » v1.2, table 3-2).
const TAG_DOVI: u8 = 0xB0;

/// Configuration Dolby Vision d'un descripteur 0xB0 ; `None` pour une autre étiquette ou des
/// drapeaux coupés. L'étiquette est privée : à l'appelant de voir si le contexte (descripteur
/// d'enregistrement `DOVI`, unités du flux) la confirme.
#[must_use]
pub fn dovi_descriptor(d: &Descriptor) -> Option<DoviConfig> {
    if d.tag != TAG_DOVI {
        return None;
    }
    // dv_version_major et dv_version_minor, puis les drapeaux.
    let flags = be16(&d.data, 2)?;
    // Sans couche de base : dependency_pid (13) et 3 bits réservés avant la compatibilité.
    let last = if flags & 1 == 0 { 6 } else { 4 };
    Some(DoviConfig::from_syntax(flags, d.data.get(last).copied()))
}

/// `AVC_video_descriptor` (ISO/IEC 13818-1 §2.6.64).
const TAG_AVC: u8 = 0x28;
/// `HEVC_video_descriptor` (ISO/IEC 13818-1 §2.6.95).
const TAG_HEVC: u8 = 0x38;
/// `private_data_specifier_descriptor` (EN 300 468 §6.2.31).
const TAG_PRIVATE_DATA_SPECIFIER: u8 = 0x5F;

/// Descripteur 0x28 ; `None` pour une autre étiquette ou un descripteur coupé.
#[must_use]
pub fn avc_descriptor(d: &Descriptor) -> Option<AvcDescriptor> {
    let (TAG_AVC, &[profile_idc, constraints, level_idc, flags, ..]) = (d.tag, &d.data[..]) else {
        return None;
    };
    Some(AvcDescriptor {
        profile_idc,
        constraints,
        level_idc,
        still_present: flags & 0x80 != 0,
        picture_24_hour: flags & 0x40 != 0,
        frame_packing_sei_not_present: flags & 0x20 != 0,
    })
}

/// Descripteur 0x38 ; `None` pour une autre étiquette ou un descripteur coupé (couches
/// temporelles annoncées comprises). Avant l'ajout de `HDR_WCG_idc`, ses deux bits étaient
/// réservés à 1 : non indiqué.
#[must_use]
pub fn hevc_descriptor(d: &Descriptor) -> Option<HevcDescriptor> {
    let (head, rest) = d.data.split_first_chunk::<13>()?;
    if d.tag != TAG_HEVC {
        return None;
    }
    let [ptl, c0, c1, c2, c3, source @ .., level_idc, flags] = *head;
    let source = source.iter().fold(0u64, |v, &b| v << 8 | u64::from(b));
    let temporal_ids = if flags & 0x80 != 0 {
        let &[min, max, ..] = rest else {
            return None;
        };
        Some((min >> 5, max >> 5))
    } else {
        None
    };
    Some(HevcDescriptor {
        profile_space: ptl >> 6,
        tier: ptl & 0x20 != 0,
        profile_idc: ptl & 0x1F,
        compatibility: u32::from_be_bytes([c0, c1, c2, c3]),
        progressive_source: source >> 47 & 1 != 0,
        interlaced_source: source >> 46 & 1 != 0,
        non_packed: source >> 45 & 1 != 0,
        frame_only: source >> 44 & 1 != 0,
        copied_44_bits: source & ((1 << 44) - 1),
        level_idc,
        still_present: flags & 0x40 != 0,
        picture_24_hour: flags & 0x20 != 0,
        sub_pic_hrd_params_not_present: flags & 0x10 != 0,
        hdr_wcg_idc: flags & 3,
        temporal_ids,
    })
}

/// Enregistrement Dolby Vision : `registration_descriptor` dont le `format_identifier` est `DOVI`.
fn dovi_registered(descriptors: &[Descriptor]) -> bool {
    descriptors
        .iter()
        .any(|d| d.tag == TAG_REGISTRATION && d.data.get(..4) == Some(b"DOVI"))
}

/// Configuration Dolby Vision d'un flux élémentaire. L'étiquette 0xB0 est privée : prise avec
/// l'enregistrement `DOVI`, ou sur un flux H.264 ou HEVC (couche de base compatible, où
/// l'enregistrement n'est pas toujours écrit) sans `private_data_specifier_descriptor`, qui
/// donnerait l'étiquette à un autre organisme.
fn dovi_config(stream_type: u8, descriptors: &[Descriptor]) -> Option<DoviConfig> {
    let owned = descriptors
        .iter()
        .any(|d| d.tag == TAG_PRIVATE_DATA_SPECIFIER);
    if dovi_registered(descriptors) {
        return descriptors.iter().find_map(dovi_descriptor);
    }
    let codec = match stream_type {
        0x1B => Codec::H264,
        0x24 => Codec::Hevc,
        _ => return None,
    };
    // Rien d'autre ne le dit Dolby Vision : version connue (1 à 3) et profil du codec du flux.
    let plausible = |d: &Descriptor| {
        let c = dovi_descriptor(d).filter(|&c| dovi_codec(c) == Some(codec))?;
        matches!(d.data.first(), Some(1..=3)).then_some(c)
    };
    descriptors.iter().filter(|_| !owned).find_map(plausible)
}

/// Descripteurs vidéo d'un flux élémentaire : le 1er lisible de chaque sorte.
#[must_use]
pub fn video_descriptors(stream_type: u8, descriptors: &[Descriptor]) -> VideoDescriptors {
    VideoDescriptors {
        avc: descriptors.iter().find_map(avc_descriptor),
        hevc: descriptors.iter().find_map(hevc_descriptor),
        dovi: dovi_config(stream_type, descriptors),
    }
}

/// `video_stream_descriptor` (H.222.0 §2.6.2).
const TAG_VIDEO_STREAM: u8 = 0x02;
/// `STD_descriptor` (H.222.0 §2.6.32).
const TAG_STD: u8 = 0x11;
/// `AVC_timing_and_HRD_descriptor` (§2.6.66).
const TAG_AVC_TIMING: u8 = 0x2A;
/// `extension_descriptor` (§2.6.90) et son `HEVC_timing_and_HRD_descriptor` (§2.6.97).
const TAG_MPEG_EXTENSION: u8 = 0x3F;
const EXT_HEVC_TIMING: u8 = 0x03;

/// Descripteurs de timing d'un flux élémentaire : le 1er lisible de chaque sorte.
#[must_use]
pub fn timing_descriptors(descriptors: &[Descriptor]) -> TimingDescriptors {
    TimingDescriptors {
        avc: descriptors.iter().find_map(avc_timing_descriptor),
        hevc: descriptors.iter().find_map(hevc_timing_descriptor),
        std: descriptors.iter().find_map(std_descriptor),
        stream: descriptors.iter().find_map(video_stream_descriptor),
    }
}

fn video_stream_descriptor(d: &Descriptor) -> Option<VideoStreamDescriptor> {
    let (TAG_VIDEO_STREAM, &[flags, ..]) = (d.tag, &d.data[..]) else {
        return None;
    };
    Some(VideoStreamDescriptor {
        still_picture: flags & 1 != 0,
    })
}

fn std_descriptor(d: &Descriptor) -> Option<StdDescriptor> {
    let (TAG_STD, &[flags, ..]) = (d.tag, &d.data[..]) else {
        return None;
    };
    Some(StdDescriptor {
        leak_valid: flags & 1 != 0,
    })
}

/// Octets de `picture_and_timing_info` au début de `data` : drapeau 90 kHz, N et K (32 bits
/// chacun) s'il est à 0, `num_units_in_tick` (32 bits).
fn picture_and_timing_len(data: &[u8]) -> Option<usize> {
    let ninety_khz = data.first()? & 0x80 != 0;
    Some(if ninety_khz { 5 } else { 13 })
}

fn avc_timing_descriptor(d: &Descriptor) -> Option<TimingDescriptor> {
    let (TAG_AVC_TIMING, [flags, rest @ ..]) = (d.tag, &d.data[..]) else {
        return None;
    };
    let timing = match flags & 1 {
        0 => 0,
        _ => picture_and_timing_len(rest)?,
    };
    // `fixed_frame_rate_flag`, `temporal_poc_flag`, `picture_to_display_conversion_flag` : 1 octet.
    (rest.len() > timing).then_some(TimingDescriptor {
        hrd_management_valid: flags & 0x80 != 0,
        target_schedule_idx: None,
    })
}

fn hevc_timing_descriptor(d: &Descriptor) -> Option<TimingDescriptor> {
    let (TAG_MPEG_EXTENSION, [EXT_HEVC_TIMING, flags, rest @ ..]) = (d.tag, &d.data[..]) else {
        return None;
    };
    let timing = match flags & 1 {
        0 => 0,
        _ => picture_and_timing_len(rest)?,
    };
    // `target_schedule_idx_not_present_flag` (bit 6), puis `target_schedule_idx` (5 bits).
    (rest.len() >= timing).then_some(TimingDescriptor {
        hrd_management_valid: flags & 0x80 != 0,
        target_schedule_idx: (flags & 0x40 == 0).then_some(flags >> 1 & 0x1F),
    })
}

/// Codec d'une vidéo Dolby Vision sans couche de base compatible, d'après son profil : 0, 1 et 9,
/// H.264 ; 2 à 8 et 20, HEVC ; un autre (AV1…) n'est pas analysé.
fn dovi_codec(c: DoviConfig) -> Option<Codec> {
    match c.profile {
        0 | 1 | 9 => Some(Codec::H264),
        2..=8 | 20 => Some(Codec::Hevc),
        _ => None,
    }
}

/// Classe un flux élémentaire. Seuls H.264, HEVC et MPEG-2 sont des vidéos analysées ; une vidéo
/// Dolby Vision sans couche de base compatible (`stream_type` 0x06, enregistrement `DOVI` et
/// descripteur 0xB0) est celle de son profil. Sans couche de base du tout (`bl_present_flag` = 0 :
/// amélioration ou RPU seule d'un autre PID), des données.
#[must_use]
pub fn stream_kind(stream_type: u8, descriptors: &[Descriptor]) -> StreamKind {
    use AudioKind::{Aac, AacLatm, Ac3, Ac4, Eac3, Mpeg};
    match stream_type {
        0x1B => StreamKind::Video(Some(Codec::H264)),
        0x24 => StreamKind::Video(Some(Codec::Hevc)),
        0x02 => StreamKind::Video(Some(Codec::Mpeg2)),
        0xEA => StreamKind::Video(None),
        0x0F => StreamKind::Audio(Some(Aac)),
        0x11 => StreamKind::Audio(Some(AacLatm)),
        0x03 | 0x04 => StreamKind::Audio(Some(Mpeg)),
        0x81 => StreamKind::Audio(Some(Ac3)),
        0x87 => StreamKind::Audio(Some(Eac3)),
        0x86 => StreamKind::Scte35,
        0x06 => descriptors
            .iter()
            .find_map(|d| match d.tag {
                TAG_AC3 => Some(StreamKind::Audio(Some(Ac3))),
                TAG_ENHANCED_AC3 => Some(StreamKind::Audio(Some(Eac3))),
                TAG_SUBTITLING => Some(StreamKind::Subtitles),
                TAG_TELETEXT => Some(StreamKind::Teletext),
                TAG_EXTENSION if d.data.first() == Some(&EXT_AC4) => {
                    Some(StreamKind::Audio(Some(Ac4)))
                }
                _ => None,
            })
            .or_else(|| {
                dovi_config(stream_type, descriptors)
                    .filter(|c| c.bl)
                    .map(|c| StreamKind::Video(dovi_codec(c)))
            })
            .unwrap_or(StreamKind::Data),
        _ => StreamKind::Data,
    }
}

#[cfg(test)]
#[allow(clippy::cast_possible_truncation, clippy::assert_is_empty)]
mod tests {
    use super::*;

    /// ID3 : `metadata_descriptor` (format 0xFF + `ID3 `, avec ou sans identifiant
    /// d'application), ou `registration_descriptor` `ID3 ` ; jamais hors du `stream_type` 0x15.
    #[test]
    fn id3_is_recognised_by_either_descriptor() {
        let d = |tag: u8, data: &[u8]| Descriptor {
            tag,
            data: data.to_vec(),
        };
        let meta = d(0x26, b"\x00\x01\xFFID3 \x00");
        let meta_app = d(0x26, b"\xFF\xFFabcd\xFFID3 ");
        let reg = d(0x05, b"ID3 ");
        for ok in [&meta, &meta_app, &reg] {
            assert!(is_id3(0x15, std::slice::from_ref(ok)), "{ok:?}");
            assert!(!is_id3(0x06, std::slice::from_ref(ok)));
        }
        assert!(!is_id3(0x15, &[d(0x05, b"CUEI")]));
        assert!(!is_id3(0x15, &[d(0x05, b"ID3")]));
        assert!(!is_id3(0x15, &[d(0x26, b"\x00")]));
    }
    use crate::psi::Section;
    use crate::testutil::{descriptor, pat, pmt, sdt, section_of};
    use ma_core::Codec;

    fn parse(bytes: &[u8]) -> Section {
        section_of(bytes)
    }

    #[test]
    fn dvb_string_charsets() {
        assert_eq!(dvb_string(b""), "");
        assert_eq!(dvb_string(b"P1"), "P1");
        // Latin-1 sous préfixe.
        assert_eq!(dvb_string(&[0x10, 0x00, 0x01, 0xE9]), "\u{e9}");
        assert_eq!(dvb_string(&[0x15, 0xC3, 0xA9]), "\u{e9}"); // UTF-8
        assert_eq!(dvb_string(&[0x05, b'a', b'b']), "\u{FFFD}\u{FFFD}"); // autre jeu
        assert_eq!(dvb_string(&[0x10, 0x00, 0x05, b'a']), "\u{FFFD}");
        assert_eq!(dvb_string(&[0x10]), "");
        // UTF-8 invalide : remplacement, sans panique.
        assert_eq!(dvb_string(&[0x15, 0xFF]), "\u{FFFD}");
        assert_eq!(dvb_string(&[0x15]), "");
    }

    #[test]
    fn dvb_string_iso6937_default_table() {
        assert_eq!(dvb_string(&[0xC2, b'e']), "\u{e9}");
        assert_eq!(dvb_string(&[0xC1, b'a']), "\u{e0}");
        assert_eq!(dvb_string(&[0xCB, b'c']), "\u{e7}");
        assert_eq!(
            dvb_string(&[b'M', b'A', b' ', b'R', 0xC2, b'e', b'f']),
            "MA R\u{e9}f"
        );
        // Diacritique sans forme précomposée : lettre + signe combinant.
        assert_eq!(dvb_string(&[0xC1, b'x']), "x\u{300}");
        // Diacritique en fin de texte ou octet non défini.
        assert_eq!(dvb_string(&[b'a', 0xC2]), "a\u{FFFD}");
        assert_eq!(dvb_string(&[0xC0]), "\u{FFFD}");
        // Symboles de 0xA0 à 0xFF (différents de Latin-1).
        assert_eq!(
            dvb_string(&[0xE9, 0xFB, 0xE1, 0xA4, 0xB5]),
            "\u{d8}\u{df}\u{c6}\u{20ac}\u{b5}"
        );
        assert_eq!(dvb_string(&[0xC8, b'u', 0xC8, b'O']), "\u{fc}\u{d6}");
    }

    /// Un diacritique ne consomme l'octet suivant que si c'est un caractère de G0 (0x20 à 0x7E)
    /// et que le diacritique est défini ; sinon U+FFFD, et l'octet suivant est décodé pour
    /// lui-même.
    #[test]
    fn iso6937_mark_never_swallows_a_non_g0_byte() {
        // Diacritique suivi d'un diacritique : le second s'applique à la lettre.
        assert_eq!(dvb_string(&[0xC2, 0xC1, b'a']), "\u{FFFD}\u{e0}");
        // Diacritiques non définis (0xC9, 0xCC) : U+FFFD, la lettre suivante reste.
        assert_eq!(dvb_string(&[0xC9, b'a']), "\u{FFFD}a");
        assert_eq!(dvb_string(&[0xCC, b'u', b'b']), "\u{FFFD}ub");
        assert_eq!(dvb_string(&[0xC0, b'a']), "\u{FFFD}a");
        // Contrôle C1 derrière : U+FFFD, puis le contrôle est retiré comme ailleurs.
        assert_eq!(dvb_string(&[b'x', 0xC2, 0x8A, b'b']), "x\u{FFFD}b");
        // Octet de G1 (≥ 0xA0) derrière : décodé pour lui-même.
        assert_eq!(dvb_string(&[b'x', 0xC2, 0xE9]), "x\u{FFFD}\u{d8}");
        assert_eq!(dvb_string(&[b'x', 0xC2, 0xFF]), "x\u{FFFD}\u{AD}");
        // Contrôle C0 (0x7F) derrière : non consommé.
        assert_eq!(dvb_string(&[b'x', 0xC5, 0x7F]), "x\u{FFFD}\u{7F}");
        // Diacritique en fin de chaîne, seul ou après un autre.
        assert_eq!(dvb_string(&[b'x', 0xCF]), "x\u{FFFD}");
        assert_eq!(dvb_string(&[b'x', 0xC1, 0xCF]), "x\u{FFFD}\u{FFFD}");
        // Espace derrière : consommée (espace + signe combinant, forme isolée du diacritique).
        assert_eq!(dvb_string(&[b'x', 0xC8, b' ']), "x \u{308}");
    }

    #[test]
    fn dvb_string_strips_control_codes() {
        assert_eq!(dvb_string(&[b'a', 0x86, b'b', 0x87, 0x8A, b'c']), "abc");
        assert_eq!(
            dvb_string(&[0x10, 0x00, 0x01, b'a', 0x80, 0x9F, b'b']),
            "ab"
        );
        assert_eq!(
            dvb_string(&[
                0x15, b'a', 0xC2, 0x86, 0xEE, 0x82, 0x86, 0xEE, 0x82, 0x87, 0xEE, 0x82, 0x8A, b'b'
            ]),
            "ab"
        );
    }

    #[test]
    fn pat_parses_programs_and_skips_network_entry() {
        let s = parse(&pat(7, 1, &[(0, 0x10), (1, 0x1000), (2, 0x1001)]));
        let p = parse_pat(&s).unwrap();
        assert_eq!(p.ts_id, 7);
        assert_eq!(p.programs, vec![(1, 0x1000), (2, 0x1001)]);
        // Longueur non multiple de 4 : refusée.
        let mut bad = s.clone();
        bad.body.push(0);
        assert!(parse_pat(&bad).is_none());
        // Mauvaise table.
        let mut other = s;
        other.table_id = 2;
        assert!(parse_pat(&other).is_none());
    }

    #[test]
    fn pmt_parses_streams_and_descriptors() {
        let sub = descriptor(0x59, b"fra\x10\x00\x01\x00\x01");
        let reg = descriptor(0x05, b"CUEI");
        let bytes = pmt(
            1,
            2,
            0x100,
            &reg,
            &[(0x24, 0x100, &[]), (0x06, 0x103, &sub), (0x86, 0x1F4, &reg)],
        );
        let p = parse_pmt(&parse(&bytes)).unwrap();
        assert_eq!((p.program_number, p.version, p.pcr_pid), (1, 2, 0x100));
        assert_eq!(
            p.descriptors,
            vec![Descriptor {
                tag: 5,
                data: b"CUEI".to_vec()
            }]
        );
        assert_eq!(p.streams.len(), 3);
        assert_eq!(p.streams[1].pid, 0x103);
        assert_eq!(p.streams[1].descriptors[0].tag, 0x59);
        // Toute troncature du corps est refusée ou lue sans panique.
        let s = parse(&bytes);
        for n in 0..s.body.len() {
            let mut t = s.clone();
            t.body.truncate(n);
            let _ = parse_pmt(&t);
        }
        let mut t = s.clone();
        t.body.truncate(3);
        assert!(parse_pmt(&t).is_none());
        // Descripteur dont la longueur dépasse la boucle.
        let bad = pmt(1, 0, 0x100, &[0x05, 9, 1], &[]);
        assert!(parse_pmt(&parse(&bad)).is_none());
        let bad = pmt(1, 0, 0x100, &[], &[(0x1B, 0x100, &[0x05, 9, 1])]);
        assert!(parse_pmt(&parse(&bad)).is_none());
    }

    #[test]
    fn sdt_parses_service_names() {
        let bytes = sdt(3, 0, &[(1, "Media Analyzer", "MA Référence"), (2, "", "")]);
        let s = parse_sdt(&parse(&bytes)).unwrap();
        assert_eq!(s.ts_id, 3);
        assert_eq!(s.services.len(), 2);
        assert_eq!(s.services[0].service_id, 1);
        assert_eq!(s.services[0].provider, "Media Analyzer");
        assert_eq!(s.services[0].name, "MA Référence");
        assert_eq!(s.services[1].name, "");
        let t = parse(&bytes);
        for n in 0..t.body.len() {
            let mut u = t.clone();
            u.body.truncate(n);
            let _ = parse_sdt(&u);
        }
        let mut other = t;
        other.table_id = 0x02;
        assert!(parse_sdt(&other).is_none());
    }

    fn d(tag: u8, data: &[u8]) -> Vec<Descriptor> {
        vec![Descriptor {
            tag,
            data: data.to_vec(),
        }]
    }

    #[ma_trace::covers("SYN.DOVI.01")]
    #[test]
    fn dovi_bytes() {
        let read = |tag, data: &[u8]| dovi_descriptor(&d(tag, data)[0]);
        // Version 1.0, profil 8, niveau 6, RPU et couche de base, compatibilité 1.
        let one = DoviConfig {
            profile: 8,
            level: 6,
            rpu: true,
            el: false,
            bl: true,
            compatibility: 1,
        };
        assert_eq!(read(0xB0, &[1, 0, 0x10, 0x35, 0x1F]), Some(one));
        // PID secondaire du profil 7 : RPU et couche d'amélioration, dependency_pid 0x1011.
        let second = DoviConfig {
            profile: 7,
            el: true,
            bl: false,
            compatibility: 6,
            ..one
        };
        assert_eq!(
            read(0xB0, &[1, 0, 0x0E, 0x36, 0x80, 0x8F, 0x6F]),
            Some(second)
        );
        // Compatibilité absente, puis drapeaux coupés, puis autre étiquette.
        assert_eq!(
            read(0xB0, &[1, 0, 0x10, 0x35]),
            Some(DoviConfig {
                compatibility: 0,
                ..one
            })
        );
        assert_eq!(read(0xB0, &[1, 0, 0x10]), None);
        assert_eq!(read(0xB0, &[]), None);
        assert_eq!(read(0xB1, &[1, 0, 0x10, 0x35, 0x1F]), None);
    }

    /// STD (17), AVC timing and HRD (42) et HEVC timing and HRD (63, extension 3) ; coupés à chaque
    /// octet : absents.
    #[test]
    fn timing_descriptors_parsed() {
        let one = |tag, data: &[u8]| timing_descriptors(&d(tag, data));
        let none = TimingDescriptors::default();
        // STD : 7 bits réservés, puis `leak_valid_flag`.
        for (byte, leak_valid) in [(0xFF, true), (0xFE, false), (0x01, true)] {
            let std = Some(StdDescriptor { leak_valid });
            assert_eq!(one(17, &[byte]), TimingDescriptors { std, ..none });
        }
        assert_eq!(one(17, &[]), none);
        // `video_stream_descriptor` : `still_picture_flag` est le dernier bit, avec ou sans la suite.
        for (data, still_picture) in [(&[0x1F, 0x48, 0x5F][..], true), (&[0xFE], false)] {
            let stream = Some(VideoStreamDescriptor { still_picture });
            assert_eq!(one(2, data), TimingDescriptors { stream, ..none });
        }
        assert_eq!(one(2, &[]), none);
        let hrd = |hrd_management_valid, target_schedule_idx| {
            Some(TimingDescriptor {
                hrd_management_valid,
                target_schedule_idx,
            })
        };
        // AVC : sans horloge, à 90 kHz (`num_units_in_tick` seul), avec N et K.
        let ninety = [&[0xFF, 0xFF][..], &[0; 4], &[0x1F]].concat();
        let nk = [&[0x7F, 0x7F][..], &[0; 12], &[0x1F]].concat();
        for (data, valid) in [(&[0xFE, 0x1F][..], true), (&ninety, true), (&nk, false)] {
            let avc = hrd(valid, None);
            assert_eq!(one(42, data), TimingDescriptors { avc, ..none });
            for n in 0..data.len() {
                assert_eq!(one(42, &data[..n]), none, "{n}");
            }
        }
        // HEVC : `target_schedule_idx` 5 ; annoncé absent, ses 5 bits ne disent rien.
        let ninety = [&[3, 0b1000_1011, 0xFF][..], &[0; 4]].concat();
        let nk = [&[3, 0b0111_1111, 0x7F][..], &[0; 12]].concat();
        for (data, want) in [
            (&[3, 0b1000_1010][..], hrd(true, Some(5))),
            (&[3, 0b1100_1010], hrd(true, None)),
            (&ninety, hrd(true, Some(5))),
            (&nk, hrd(false, None)),
        ] {
            assert_eq!(one(63, data), TimingDescriptors { hevc: want, ..none });
            for n in 0..data.len() {
                assert_eq!(one(63, &data[..n]), none, "{n}");
            }
        }
        // Autre extension, autre étiquette ; le premier lisible gagne.
        assert_eq!(one(63, &[4, 0x80]), none);
        assert_eq!(one(43, &[0xFE, 0x1F]), none);
        let two = [d(17, &[]), d(17, &[0xFF]), d(17, &[0xFE])].concat();
        let std = Some(StdDescriptor { leak_valid: true });
        assert_eq!(timing_descriptors(&two), TimingDescriptors { std, ..none });
    }

    /// 0x28, 0x38 et 0xB0 lus champ par champ ; coupés à chaque octet : `None`.
    #[ma_trace::covers("SYN.DOVI.01")]
    #[test]
    fn descriptors_parsed() {
        let one = |tag, data: &[u8]| video_descriptors(0x24, &d(tag, data));
        let avc = [100, 0b1010_1001, 40, 0b1010_0000];
        assert_eq!(
            one(0x28, &avc),
            VideoDescriptors {
                avc: Some(AvcDescriptor {
                    profile_idc: 100,
                    constraints: 0b1010_1001,
                    level_idc: 40,
                    still_present: true,
                    picture_24_hour: false,
                    frame_packing_sei_not_present: true,
                }),
                ..VideoDescriptors::default()
            }
        );
        // Main 10 High 5.1 ; source progressive, `frame_only` ; HDR et WCG ; sous-couches 1 à 3.
        let hevc = [
            0x62,
            0x20,
            0,
            0,
            1,
            0x9A,
            0xBC,
            0xDE,
            0xF0,
            0x12,
            0x34,
            153,
            0b1011_1110,
            0x3F,
            0x7F,
        ];
        let want = HevcDescriptor {
            profile_space: 1,
            tier: true,
            profile_idc: 2,
            compatibility: 0x2000_0001,
            progressive_source: true,
            interlaced_source: false,
            non_packed: false,
            frame_only: true,
            copied_44_bits: 0xABC_DEF0_1234,
            level_idc: 153,
            still_present: false,
            picture_24_hour: true,
            sub_pic_hrd_params_not_present: true,
            hdr_wcg_idc: 2,
            temporal_ids: Some((1, 3)),
        };
        assert_eq!(one(0x38, &hevc).hevc, Some(want));
        for n in 0..avc.len() {
            assert_eq!(one(0x28, &avc[..n]).avc, None, "{n}");
        }
        for n in 0..hevc.len() {
            assert_eq!(one(0x38, &hevc[..n]).hevc, None, "{n}");
        }
        // Sans sous-couches : 13 octets suffisent.
        let mut short = hevc;
        short[12] = 0b0100_1111;
        let want = HevcDescriptor {
            still_present: true,
            picture_24_hour: false,
            sub_pic_hrd_params_not_present: false,
            hdr_wcg_idc: 3,
            temporal_ids: None,
            ..want
        };
        assert_eq!(one(0x38, &short[..13]).hevc, Some(want));
        assert_eq!(one(0x39, &hevc), VideoDescriptors::default());
        // Le 1er lisible gagne.
        let two = [d(0x28, &avc[..2]), d(0x28, &avc)].concat();
        assert!(video_descriptors(0x1B, &two).avc.is_some());
        assert_eq!(one(0xB0, &[1, 0, 0x10]).dovi, None);
    }

    /// Le descripteur Dolby Vision, privé, demande un contexte ; sans couche de base compatible,
    /// il classe la vidéo.
    #[ma_trace::covers("SYN.DOVI.01")]
    #[test]
    fn dovi_needs_its_context() {
        let config = |profile: u8| d(0xB0, &[1, 0, profile << 1, 0x35, 0x0F]);
        let reg = d(0x05, b"DOVI");
        let owned = d(0x5F, &[0, 0, 0, 0x28]);
        let dovi = |st, l: &[Descriptor]| video_descriptors(st, l).dovi.map(|c| c.profile);
        let p5 = [reg.clone(), config(5)].concat();
        assert_eq!(dovi(0x06, &p5), Some(5));
        assert_eq!(dovi(0x06, &config(5)), None);
        assert_eq!(dovi(0x24, &config(8)), Some(8));
        assert_eq!(dovi(0x24, &[owned.clone(), config(8)].concat()), None);
        assert_eq!(
            dovi(0x24, &[owned, reg.clone(), config(8)].concat()),
            Some(8)
        );
        assert_eq!(dovi(0x0F, &config(8)), None);
        let kind = |l: &[Descriptor]| stream_kind(0x06, l);
        assert_eq!(kind(&p5), StreamKind::Video(Some(Codec::Hevc)));
        for (profile, codec) in [
            (7, Some(Codec::Hevc)),
            (20, Some(Codec::Hevc)),
            (9, Some(Codec::H264)),
            (10, None),
        ] {
            let l = [reg.clone(), config(profile)].concat();
            assert_eq!(kind(&l), StreamKind::Video(codec), "{profile}");
        }
        // PID secondaire (sans couche de base) : couche d'amélioration ou RPU seule, pas une vidéo ;
        // son descripteur reste lu.
        let second = [reg.clone(), d(0xB0, &[1, 0, 0x0E, 0x36, 0x80, 0x8F, 0x6F])].concat();
        assert_eq!(kind(&second), StreamKind::Data);
        assert_eq!(dovi(0x06, &second), Some(7));
        // Sans enregistrement : version et profil plausibles pour le codec du flux.
        assert_eq!(dovi(0x1B, &d(0xB0, &[1, 0, 9 << 1, 0x35, 0x2F])), Some(9));
        assert_eq!(dovi(0x1B, &config(8)), None);
        assert_eq!(dovi(0x24, &config(9)), None);
        assert_eq!(dovi(0x24, &config(33)), None);
        for version in [0, 0x41] {
            assert_eq!(dovi(0x24, &d(0xB0, &[version, 0, 0x10, 0x35, 0x1F])), None);
        }
        // Enregistrement seul, configuration seule ou coupée, autre enregistrement : données.
        assert_eq!(kind(&reg), StreamKind::Data);
        assert_eq!(kind(&config(5)), StreamKind::Data);
        assert_eq!(
            kind(&[reg, d(0xB0, &[1, 0, 10])].concat()),
            StreamKind::Data
        );
        assert_eq!(
            kind(&[d(0x05, b"AC-3"), config(5)].concat()),
            StreamKind::Data
        );
    }

    #[test]
    fn stream_kind_classification() {
        use AudioKind::{Aac, AacLatm, Ac3, Ac4, Eac3, Mpeg};
        use StreamKind::{Audio, Data, Scte35, Subtitles, Teletext, Video};
        let none: &[Descriptor] = &[];
        for (st, want) in [
            (0x1B, Video(Some(Codec::H264))),
            (0x24, Video(Some(Codec::Hevc))),
            (0x02, Video(Some(Codec::Mpeg2))),
            (0xEA, Video(None)),
            (0x0F, Audio(Some(Aac))),
            (0x11, Audio(Some(AacLatm))),
            (0x03, Audio(Some(Mpeg))),
            (0x04, Audio(Some(Mpeg))),
            (0x81, Audio(Some(Ac3))),
            (0x87, Audio(Some(Eac3))),
            (0x86, Scte35),
            (0x06, Data),
            (0x15, Data),
        ] {
            assert_eq!(stream_kind(st, none), want, "{st:#x}");
        }
        assert_eq!(stream_kind(0x06, &d(0x6A, &[])), Audio(Some(Ac3)));
        assert_eq!(stream_kind(0x06, &d(0x7A, &[])), Audio(Some(Eac3)));
        assert_eq!(stream_kind(0x06, &d(0x59, &[])), Subtitles);
        assert_eq!(stream_kind(0x06, &d(0x56, &[])), Teletext);
        assert_eq!(stream_kind(0x06, &d(0x7F, &[0x15, 0])), Audio(Some(Ac4)));
        assert_eq!(stream_kind(0x06, &d(0x7F, &[0x20])), Data);
        assert_eq!(stream_kind(0x06, &d(0x7F, &[])), Data);
    }
}
