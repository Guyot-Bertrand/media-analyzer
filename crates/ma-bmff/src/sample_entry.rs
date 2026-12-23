//! Entrées d'échantillon (`stsd`) : format, format d'origine d'une entrée chiffrée (`frma`),
//! enregistrement de configuration (`avcC`, `hvcC`, `esds` direct ou dans le `wave` de
//! `QuickTime`, `dac3`, `dec3`).

use ma_core::{Param, Severity};

use crate::config::{CodecConfig, EsInfo, parse_avcc, parse_esds, parse_hvcc};
use crate::cursor::{Cur, read_head, read_payload};
use crate::finding::{Finding, SubFamily};
use crate::header::FourCc;
use crate::messages::MP4_COUNT_LIMIT;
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
    /// PCM `QuickTime` (`twos`, `sowt`, `lpcm`, `in24`…, descriptions v0 et v1) : octets d'une
    /// trame. Un `stsz` de taille constante 1 y compte des trames : la taille d'un échantillon
    /// est alors celle-ci (voir `samples`).
    pub pcm_frame_bytes: Option<u32>,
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

/// Champs d'une entrée audio (`AudioSampleEntry`, descriptions de son `QuickTime` v1 et v2).
#[derive(Debug, Clone, Copy, Default)]
struct AudioFields {
    version: u16,
    channels: u32,
    sample_size: u16,
    rate: u32,
    /// `bytesPerFrame` d'une description v1.
    bytes_per_frame: u32,
}

fn audio_fields(b: &[u8]) -> AudioFields {
    let mut c = Cur::new(b);
    let mut a = AudioFields::default();
    let _ = (|| {
        c.skip(8)?;
        a.version = c.u16()?;
        c.skip(6)?;
        if a.version == 2 {
            c.skip(16)?;
            let rate = f64::from_bits(c.u64()?);
            a.channels = c.u32()?;
            if rate.is_finite() && rate >= 0.0 && rate <= f64::from(u32::MAX) {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let r = rate.round() as u32;
                a.rate = r;
            }
            return Some(());
        }
        a.channels = u32::from(c.u16()?);
        a.sample_size = c.u16()?;
        c.skip(4)?;
        a.rate = c.u32()? >> 16;
        if a.version == 1 {
            c.skip(8)?;
            a.bytes_per_frame = c.u32()?;
        }
        Some(())
    })();
    a
}

/// Octets d'une trame PCM `QuickTime` (descriptions v0 et v1), où un `stsz` de taille 1 compte
/// des trames et non des octets ; `None` hors PCM ou si inconnu.
fn pcm_frame_bytes(format: FourCc, a: &AudioFields) -> Option<u32> {
    let bits = match &format {
        b"in24" => 24,
        b"in32" | b"fl32" => 32,
        b"fl64" => 64,
        b"raw " => 8,
        b"twos" | b"sowt" | b"lpcm" | b"NONE" => u32::from(a.sample_size),
        _ => return None,
    };
    if a.version > 1 {
        return None;
    }
    let bytes = if a.version == 1 && a.bytes_per_frame > 0 {
        a.bytes_per_frame
    } else {
        a.channels.saturating_mul(bits) / 8
    };
    (bytes > 0).then_some(bytes)
}

fn es_config(info: EsInfo, a: &AudioFields) -> CodecConfig {
    let channels = u8::try_from(a.channels).unwrap_or(u8::MAX);
    match info.oti {
        0x40 => {
            let (object_type, r, ch) = info.asc.unwrap_or((0, 0, 0));
            CodecConfig::Aac {
                object_type,
                rate: if r == 0 { a.rate } else { r },
                channels: if ch == 0 { channels } else { ch },
            }
        }
        0x66..=0x68 => CodecConfig::Aac {
            object_type: info.oti - 0x65,
            rate: a.rate,
            channels,
        },
        0x60..=0x65 => CodecConfig::Mpeg2Video,
        0x69 | 0x6B => CodecConfig::MpegAudio,
        0xA5 => CodecConfig::Ac3,
        0xA6 => CodecConfig::Eac3,
        _ => CodecConfig::Other,
    }
}

/// Entrée d'échantillon du nœud `node` (fille d'un `stsd`) de la piste `track` ; coupes
/// (`mp4-box-read-limit`, `mp4-count-limit` de jeux de paramètres) ajoutées à `findings`.
pub(crate) fn parse_entry(
    src: &dyn ByteSource,
    tree: &BoxTree,
    node: u32,
    limits: &Limits,
    track: u32,
    findings: &mut Vec<Finding>,
) -> Result<SampleEntry, ReadError> {
    let n = &tree.nodes[node as usize];
    let format = n.header.kind;
    let mut original = format;
    if let Some(frma) = child(tree, node, *b"sinf").and_then(|s| child(tree, s, *b"frma"))
        && let Some(k) = Cur::new(&read_head(src, tree, frma, 4)?).fourcc()
    {
        original = k;
    }
    let audio = audio_fields(&read_head(src, tree, node, 48)?);
    let cap = limits.max_config_bytes;
    let mut config_box = |c: Option<u32>| -> Result<Option<(u64, Vec<u8>)>, ReadError> {
        match c {
            Some(c) => Ok(Some((
                tree.nodes[c as usize].header.offset,
                read_payload(src, tree, c, cap, Some(track), findings)?,
            ))),
            None => Ok(None),
        }
    };
    let mut capped = false;
    let (config, config_offset) = match &original {
        b"avc1" | b"avc2" | b"avc3" | b"avc4" => match config_box(child(tree, node, *b"avcC"))? {
            Some((at, b)) => {
                let cfg = parse_avcc(&b, limits.max_parameter_sets);
                capped = cfg.as_ref().is_some_and(|c| c.1);
                (
                    cfg.map_or(CodecConfig::Other, |c| CodecConfig::Avc(c.0)),
                    Some(at),
                )
            }
            None => (CodecConfig::Other, None),
        },
        b"hvc1" | b"hev1" => match config_box(child(tree, node, *b"hvcC"))? {
            Some((at, b)) => {
                let cfg = parse_hvcc(&b, limits.max_parameter_sets);
                capped = cfg.as_ref().is_some_and(|c| c.1);
                (
                    cfg.map_or(CodecConfig::Other, |c| CodecConfig::Hevc(c.0)),
                    Some(at),
                )
            }
            None => (CodecConfig::Other, None),
        },
        b"m2v1" => (CodecConfig::Mpeg2Video, None),
        b"mp4v" | b"mp4a" => {
            let esds = child(tree, node, *b"esds")
                .or_else(|| child(tree, node, *b"wave").and_then(|w| child(tree, w, *b"esds")));
            match config_box(esds)? {
                Some((at, b)) => (
                    parse_esds(&b).map_or(CodecConfig::Other, |i| es_config(i, &audio)),
                    Some(at),
                ),
                None => (CodecConfig::Other, None),
            }
        }
        b"ac-3" => (
            CodecConfig::Ac3,
            child(tree, node, *b"dac3").map(|c| tree.nodes[c as usize].header.offset),
        ),
        b"ec-3" => (
            CodecConfig::Eac3,
            child(tree, node, *b"dec3").map(|c| tree.nodes[c as usize].header.offset),
        ),
        b".mp3" => (CodecConfig::MpegAudio, None),
        b"evte" => (CodecConfig::Event, None),
        _ => (CodecConfig::Other, None),
    };
    if capped {
        let mut f = Finding::new(
            &MP4_COUNT_LIMIT,
            Severity::Warning,
            SubFamily::Structure,
            n.header.offset,
            tree.path_of(node),
        )
        .param("kind", Param::Text("parameter-sets".into()))
        .param("limit", Param::UInt(u64::from(limits.max_parameter_sets)));
        f.track = Some(track);
        findings.push(f);
    }
    Ok(SampleEntry {
        format,
        original,
        config,
        protection: None,
        offset: n.header.offset,
        config_offset,
        pcm_frame_bytes: pcm_frame_bytes(original, &audio),
    })
}
