//! Entrées d'échantillon (`stsd`) : format, format d'origine d'une entrée chiffrée (`frma`),
//! enregistrement de configuration (`avcC`, `hvcC`, `esds` direct ou dans le `wave` de
//! `QuickTime`, `dac3`, `dec3`).

use crate::config::{CodecConfig, EsInfo, parse_avcc, parse_esds, parse_hvcc};
use crate::cursor::{Cur, payload};
use crate::header::FourCc;
use crate::source::{ByteSource, ReadError};
use crate::tree::{BoxTree, Limits};

/// Signalisation du chiffrement d'une entrée (`sinf`) ; lue par la Tâche 6, `None` jusque-là.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Protection {
    pub scheme: FourCc,
    pub scheme_version: u32,
    pub original: FourCc,
    pub default_kid: Option<[u8; 16]>,
    pub per_sample_iv: u8,
    pub protected: bool,
}

/// Entrée d'échantillon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SampleEntry {
    /// Type de la boîte (`avc1`, `encv`, `mp4a`…).
    pub format: FourCc,
    /// Format d'origine : `frma` d'une entrée chiffrée, sinon `format`.
    pub original: FourCc,
    pub config: CodecConfig,
    pub protection: Option<Protection>,
    /// Offset de la boîte de l'entrée.
    pub offset: u64,
    /// Offset de la boîte de configuration lue (`avcC`, `hvcC`, `esds`, `dac3`, `dec3`).
    pub config_offset: Option<u64>,
}

/// Première fille de `node` de type `kind`.
pub(crate) fn child(tree: &BoxTree, node: u32, kind: FourCc) -> Option<u32> {
    tree.nodes
        .get(node as usize)?
        .children
        .iter()
        .copied()
        .find(|&c| tree.nodes[c as usize].header.kind == kind)
}

/// Fréquence et voies écrites dans une entrée audio (`AudioSampleEntry`, description de son
/// `QuickTime` v2 comprise) ; `(0, 0)` si illisibles.
fn audio_fields(b: &[u8]) -> (u32, u8) {
    let mut c = Cur::new(b);
    let mut read = || -> Option<(u32, u8)> {
        c.skip(8)?;
        let version = c.u16()?;
        c.skip(6)?;
        if version == 2 {
            c.skip(16)?;
            let rate = f64::from_bits(c.u64()?);
            let channels = c.u32()?;
            let rate = if rate.is_finite() && rate >= 0.0 && rate <= f64::from(u32::MAX) {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let r = rate.round() as u32;
                r
            } else {
                0
            };
            return Some((rate, u8::try_from(channels).unwrap_or(u8::MAX)));
        }
        let channels = c.u16()?;
        c.skip(6)?;
        let rate = c.u32()? >> 16;
        Some((rate, u8::try_from(channels).unwrap_or(u8::MAX)))
    };
    read().unwrap_or((0, 0))
}

fn es_config(info: EsInfo, entry_audio: (u32, u8)) -> CodecConfig {
    let (rate, channels) = entry_audio;
    match info.oti {
        0x40 => {
            let (object_type, r, ch) = info.asc.unwrap_or((0, 0, 0));
            CodecConfig::Aac {
                object_type,
                rate: if r == 0 { rate } else { r },
                channels: if ch == 0 { channels } else { ch },
            }
        }
        0x66..=0x68 => CodecConfig::Aac {
            object_type: info.oti - 0x65,
            rate,
            channels,
        },
        0x60..=0x65 => CodecConfig::Mpeg2Video,
        0x69 | 0x6B => CodecConfig::MpegAudio,
        0xA5 => CodecConfig::Ac3,
        0xA6 => CodecConfig::Eac3,
        _ => CodecConfig::Other,
    }
}

/// Entrée d'échantillon du nœud `node` (fille d'un `stsd`).
pub(crate) fn parse_entry(
    src: &dyn ByteSource,
    tree: &BoxTree,
    node: u32,
    limits: &Limits,
) -> Result<SampleEntry, ReadError> {
    let n = &tree.nodes[node as usize];
    let format = n.header.kind;
    let mut original = format;
    if let Some(frma) = child(tree, node, *b"sinf").and_then(|s| child(tree, s, *b"frma")) {
        let b = payload(src, &tree.nodes[frma as usize], limits)?;
        if let Some(k) = Cur::new(&b).fourcc() {
            original = k;
        }
    }
    let read_child = |kind: &FourCc| -> Result<Option<(u64, Vec<u8>)>, ReadError> {
        match child(tree, node, *kind) {
            Some(c) => {
                let c = &tree.nodes[c as usize];
                Ok(Some((c.header.offset, payload(src, c, limits)?)))
            }
            None => Ok(None),
        }
    };
    let (config, config_offset) = match &original {
        b"avc1" | b"avc2" | b"avc3" | b"avc4" => match read_child(b"avcC")? {
            Some((at, b)) => (
                parse_avcc(&b).map_or(CodecConfig::Other, CodecConfig::Avc),
                Some(at),
            ),
            None => (CodecConfig::Other, None),
        },
        b"hvc1" | b"hev1" => match read_child(b"hvcC")? {
            Some((at, b)) => (
                parse_hvcc(&b).map_or(CodecConfig::Other, CodecConfig::Hevc),
                Some(at),
            ),
            None => (CodecConfig::Other, None),
        },
        b"m2v1" => (CodecConfig::Mpeg2Video, None),
        b"mp4v" | b"mp4a" => {
            let esds = child(tree, node, *b"esds")
                .or_else(|| child(tree, node, *b"wave").and_then(|w| child(tree, w, *b"esds")));
            match esds {
                Some(e) => {
                    let e = &tree.nodes[e as usize];
                    let b = payload(src, e, limits)?;
                    let audio = if &original == b"mp4a" {
                        let head = payload(
                            src,
                            n,
                            &Limits {
                                max_box_bytes: 48,
                                ..limits.clone()
                            },
                        )?;
                        audio_fields(&head)
                    } else {
                        (0, 0)
                    };
                    let config = parse_esds(&b).map_or(CodecConfig::Other, |i| es_config(i, audio));
                    (config, Some(e.header.offset))
                }
                None => (CodecConfig::Other, None),
            }
        }
        b"ac-3" => (CodecConfig::Ac3, read_child(b"dac3")?.map(|(at, _)| at)),
        b"ec-3" => (CodecConfig::Eac3, read_child(b"dec3")?.map(|(at, _)| at)),
        b".mp3" => (CodecConfig::MpegAudio, None),
        b"evte" => (CodecConfig::Event, None),
        _ => (CodecConfig::Other, None),
    };
    Ok(SampleEntry {
        format,
        original,
        config,
        protection: None,
        offset: n.header.offset,
        config_offset,
    })
}
