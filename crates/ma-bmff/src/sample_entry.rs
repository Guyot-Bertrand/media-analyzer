//! Entrées d'échantillon (`stsd`) : format, format d'origine d'une entrée chiffrée (`frma`),
//! enregistrement de configuration (`avcC`, `hvcC`, `esds` direct ou dans le `wave` de
//! `QuickTime`, `dac3`, `dec3`), configuration Dolby Vision (`dvcC`, `dvvC`) ; champs déclarés
//! comparés au flux par M8c : dimensions, `pasp`, `colr` d'une entrée visuelle, `btrt`, débits de
//! l'`esds`.

use ma_core::hdr::{ContentLight, DoviConfig, Mastering};
use ma_core::{Param, Severity};

use crate::config::{
    CodecConfig, EsInfo, parse_avcc, parse_clli, parse_dovi_config, parse_esds, parse_hvcc,
    parse_mdcv,
};
use crate::cursor::{Cur, read_head, read_payload};
use crate::finding::{Finding, SubFamily};
use crate::header::FourCc;
use crate::messages::MP4_COUNT_LIMIT;
use crate::protection::{Protection, parse_sinf};
use crate::source::{ByteSource, ReadError};
use crate::tree::{BoxTree, Container, Limits, container};

/// Couleur déclarée (`colr`, ISO/IEC 14496-12 §12.1.5) : `nclx` (ISO), `nclc` (`QuickTime`,
/// sans indicateur d'intervalle), profil ICC (`rICC`, `prof`) non lu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Colr {
    Nclx {
        primaries: u16,
        transfer: u16,
        matrix: u16,
        full_range: bool,
    },
    Nclc {
        primaries: u16,
        transfer: u16,
        matrix: u16,
    },
    Icc,
}

/// Débits déclarés (`btrt`, ISO/IEC 14496-12 §8.5.2.2), en bits par seconde.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Btrt {
    pub buffer_size: u32,
    pub max_bitrate: u32,
    pub avg_bitrate: u32,
}

/// Champs déclarés d'une entrée visuelle : dimensions de l'entrée, `pasp` (`hSpacing`,
/// `vSpacing`), `colr`. Une boîte trop courte (ou un `colr` de type inconnu) laisse son champ à
/// `None`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisualInfo {
    pub width: u16,
    pub height: u16,
    pub pasp: Option<(u32, u32)>,
    pub colr: Option<Colr>,
}

/// Offsets des boîtes qui déclarent (position des messages de M8c) : boîte présente, lue ou non.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DeclOffsets {
    pub pasp: Option<u64>,
    pub colr: Option<u64>,
    pub btrt: Option<u64>,
    pub esds: Option<u64>,
}

/// Entrée d'échantillon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SampleEntry {
    /// Type de la boîte (`avc1`, `encv`, `mp4a`…).
    pub format: FourCc,
    /// Format d'origine : `frma` d'une entrée chiffrée, sinon `format`.
    pub original: FourCc,
    pub config: CodecConfig,
    /// Chiffrement signalé (`sinf`) ; `None` sans `sinf`.
    pub protection: Option<Protection>,
    /// Offset de la boîte de l'entrée.
    pub offset: u64,
    /// Offset de la boîte de configuration lue (`avcC`, `hvcC`, `esds`, `dac3`, `dec3`).
    pub config_offset: Option<u64>,
    /// PCM `QuickTime` (`twos`, `sowt`, `lpcm`, `in24`…, descriptions v0 et v1) : octets d'une
    /// trame. Un `stsz` de taille constante 1 y compte des trames : la taille d'un échantillon
    /// est alors celle-ci (voir `samples`).
    pub pcm_frame_bytes: Option<u32>,
    /// Entrée visuelle (`VisualSampleEntry`, `encv` compris) ; `None` pour les autres, ou si
    /// ses dimensions manquent.
    pub visual: Option<VisualInfo>,
    /// Configuration Dolby Vision d'une entrée visuelle (`dvcC`, à défaut `dvvC`), quel que soit
    /// son format : `hvc1` ou `avc1` pour une couche de base compatible, `dvh1`, `dvhe`, `dva1` ou
    /// `dvav` sinon.
    pub dovi: Option<DoviConfig>,
    /// `mdcv` et `clli` d'une entrée visuelle ; `None` si la boîte manque ou est coupée.
    pub mastering: Option<Mastering>,
    pub content_light: Option<ContentLight>,
    /// `btrt` fille de l'entrée.
    pub btrt: Option<Btrt>,
    /// `(maxBitrate, avgBitrate)` du `DecoderConfigDescriptor` de l'`esds`.
    pub esds_rates: Option<(u32, u32)>,
    /// Offsets des boîtes `pasp`, `colr`, `btrt` et `esds` de l'entrée.
    pub decl: DeclOffsets,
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
pub(crate) struct AudioFields {
    pub(crate) version: u16,
    pub(crate) channels: u32,
    pub(crate) sample_size: u16,
    pub(crate) rate: u32,
    /// `bytesPerFrame` d'une description v1.
    pub(crate) bytes_per_frame: u32,
}

pub(crate) fn audio_fields(b: &[u8]) -> AudioFields {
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

/// Configuration `avcC` ou `hvcC` lue (`cfg`) et offset `at` de sa boîte ; `capped` : des jeux de
/// paramètres ont été ignorés.
fn nal_config<T>(
    cfg: Option<(T, bool)>,
    make: fn(T) -> CodecConfig,
    at: u64,
    capped: &mut bool,
) -> (CodecConfig, Option<u64>) {
    *capped = cfg.as_ref().is_some_and(|c| c.1);
    (cfg.map_or(CodecConfig::Other, |c| make(c.0)), Some(at))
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
    let mut esds_rates = None;
    let (config, config_offset) = match &original {
        b"avc1" | b"avc2" | b"avc3" | b"avc4" | b"dva1" | b"dvav" => {
            match config_box(child(tree, node, *b"avcC"))? {
                Some((at, b)) => {
                    let cfg = parse_avcc(&b, limits.max_parameter_sets);
                    nal_config(cfg, CodecConfig::Avc, at, &mut capped)
                }
                None => (CodecConfig::Other, None),
            }
        }
        b"hvc1" | b"hev1" | b"dvh1" | b"dvhe" => match config_box(child(tree, node, *b"hvcC"))? {
            Some((at, b)) => {
                let cfg = parse_hvcc(&b, limits.max_parameter_sets);
                nal_config(cfg, CodecConfig::Hevc, at, &mut capped)
            }
            None => (CodecConfig::Other, None),
        },
        b"m2v1" => (CodecConfig::Mpeg2Video, None),
        b"mp4v" | b"mp4a" => {
            let esds = child(tree, node, *b"esds")
                .or_else(|| child(tree, node, *b"wave").and_then(|w| child(tree, w, *b"esds")));
            match config_box(esds)? {
                Some((at, b)) => {
                    let info = parse_esds(&b);
                    esds_rates = info.and_then(|i| i.rates);
                    (
                        info.map_or(CodecConfig::Other, |i| es_config(i, &audio)),
                        Some(at),
                    )
                }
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
    let esds = config_offset.filter(|_| matches!(&original, b"mp4v" | b"mp4a"));
    let (visual, btrt, decl) = declared(src, tree, node, esds)?;
    let hdr = visual.map(|_| hdr_config(src, tree, node)).transpose()?;
    let (dovi, mastering, content_light) = hdr.unwrap_or_default();
    Ok(SampleEntry {
        format,
        original,
        config,
        protection: parse_sinf(src, tree, node)?,
        offset: n.header.offset,
        config_offset,
        pcm_frame_bytes: pcm_frame_bytes(original, &audio),
        visual,
        dovi,
        mastering,
        content_light,
        btrt,
        esds_rates,
        decl,
    })
}

/// Dolby Vision, volume de mastering, niveaux de lumière.
type HdrConfig = (Option<DoviConfig>, Option<Mastering>, Option<ContentLight>);

/// Configuration Dolby Vision (`dvcC`, à défaut `dvvC`), `mdcv` et `clli` de l'entrée `node`.
fn hdr_config(src: &dyn ByteSource, tree: &BoxTree, node: u32) -> Result<HdrConfig, ReadError> {
    // Boîte absente : corps vide, qu'aucune lecture n'accepte.
    let body = |found: Option<u32>, n| match found {
        Some(c) => read_head(src, tree, c, n),
        None => Ok(Vec::new()),
    };
    let dovi = child(tree, node, *b"dvcC").or_else(|| child(tree, node, *b"dvvC"));
    Ok((
        parse_dovi_config(&body(dovi, 5)?),
        parse_mdcv(&body(child(tree, node, *b"mdcv"), 24)?),
        parse_clli(&body(child(tree, node, *b"clli"), 4)?),
    ))
}

/// Champs déclarés de l'entrée `node` : [`VisualInfo`] (entrée visuelle), `btrt`, offsets de
/// `pasp`, `colr`, `btrt` et de l'`esds` (`esds`, déjà trouvé).
fn declared(
    src: &dyn ByteSource,
    tree: &BoxTree,
    node: u32,
    esds: Option<u64>,
) -> Result<(Option<VisualInfo>, Option<Btrt>, DeclOffsets), ReadError> {
    let at =
        |kind: FourCc| child(tree, node, kind).map(|c| (c, tree.nodes[c as usize].header.offset));
    let (pasp, colr, btrt) = (at(*b"pasp"), at(*b"colr"), at(*b"btrt"));
    let decl = DeclOffsets {
        pasp: pasp.map(|p| p.1),
        colr: colr.map(|p| p.1),
        btrt: btrt.map(|p| p.1),
        esds,
    };
    let format = tree.nodes[node as usize].header.kind;
    let visual = if container(format, Some(*b"stsd")) == (Container::SampleEntry { skip: 78 }) {
        visual_info(src, tree, node, pasp.map(|p| p.0), colr.map(|p| p.0))?
    } else {
        None
    };
    let btrt = match btrt {
        Some((c, _)) => {
            let b = read_head(src, tree, c, 12)?;
            let mut c = Cur::new(&b);
            match (c.u32(), c.u32(), c.u32()) {
                (Some(buffer_size), Some(max_bitrate), Some(avg_bitrate)) => Some(Btrt {
                    buffer_size,
                    max_bitrate,
                    avg_bitrate,
                }),
                _ => None,
            }
        }
        None => None,
    };
    Ok((visual, btrt, decl))
}

/// Dimensions (`width`, `height` de la `VisualSampleEntry`, après 24 octets), `pasp` et `colr`
/// d'une entrée visuelle ; `None` si les dimensions manquent.
fn visual_info(
    src: &dyn ByteSource,
    tree: &BoxTree,
    node: u32,
    pasp: Option<u32>,
    colr: Option<u32>,
) -> Result<Option<VisualInfo>, ReadError> {
    let b = read_head(src, tree, node, 28)?;
    let mut c = Cur::new(&b);
    let (Some(()), Some(width), Some(height)) = (c.skip(24), c.u16(), c.u16()) else {
        return Ok(None);
    };
    let pasp = match pasp {
        Some(p) => {
            let b = read_head(src, tree, p, 8)?;
            let mut c = Cur::new(&b);
            c.u32().zip(c.u32())
        }
        None => None,
    };
    let colr = match colr {
        Some(p) => parse_colr(&read_head(src, tree, p, 11)?),
        None => None,
    };
    Ok(Some(VisualInfo {
        width,
        height,
        pasp,
        colr,
    }))
}

/// Charge d'un `colr` ; `None` si coupée ou de type inconnu.
fn parse_colr(b: &[u8]) -> Option<Colr> {
    let mut c = Cur::new(b);
    match &c.fourcc()? {
        b"nclx" => Some(Colr::Nclx {
            primaries: c.u16()?,
            transfer: c.u16()?,
            matrix: c.u16()?,
            full_range: c.u8()? & 0x80 != 0,
        }),
        b"nclc" => Some(Colr::Nclc {
            primaries: c.u16()?,
            transfer: c.u16()?,
            matrix: c.u16()?,
        }),
        b"rICC" | b"prof" => Some(Colr::Icc),
        _ => None,
    }
}
