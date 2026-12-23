//! Chiffrement signalé (ISO/IEC 23001-7) : `sinf` d'une entrée d'échantillon (`frma`, `schm`,
//! `schi` › `tenc`) et boîtes `pssh` du film, systèmes DRM connus. Lecture seule : rien n'est
//! déchiffré.

use ma_core::{Param, Severity};

use crate::cursor::{Cur, read_head};
use crate::finding::{Finding, SubFamily};
use crate::header::FourCc;
use crate::messages::MP4_BOX_READ_LIMIT;
use crate::path::BoxPath;
use crate::sample_entry::child;
use crate::source::{ByteSource, ReadError};
use crate::tree::BoxTree;

/// Signalisation du chiffrement d'une entrée (`sinf`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Protection {
    /// `scheme_type` de `schm` (`cenc`, `cbcs`…) ; nul sans `schm`.
    pub scheme: FourCc,
    pub scheme_version: u32,
    /// Format d'origine (`frma`) ; nul sans `frma`.
    pub original: FourCc,
    /// `default_KID` de `tenc` ; `None` sans `tenc`.
    pub default_kid: Option<[u8; 16]>,
    /// `default_Per_Sample_IV_Size` de `tenc` (0 : IV constant, ou sans `tenc`).
    pub per_sample_iv: u8,
    /// `default_isProtected` de `tenc` non nul ; sans `tenc`, vrai (l'entrée a un `sinf`).
    pub protected: bool,
}

/// Boîte `pssh` du film.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pssh {
    /// Offset de la boîte.
    pub offset: u64,
    /// `SystemID`.
    pub system: [u8; 16],
    /// KID présents (version 1), au plus ceux que la lecture bornée a vus.
    pub kids: Vec<[u8; 16]>,
    /// `DataSize` annoncé (0 s'il n'a pas été lu).
    pub data_len: u32,
}

/// Système DRM désigné par un `SystemID`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DrmSystem {
    Widevine,
    PlayReady,
    FairPlay,
    ClearKey,
    Other,
}

const WIDEVINE: [u8; 16] = [
    0xed, 0xef, 0x8b, 0xa9, 0x79, 0xd6, 0x4a, 0xce, 0xa3, 0xc8, 0x27, 0xdc, 0xd5, 0x1d, 0x21, 0xed,
];
const PLAYREADY: [u8; 16] = [
    0x9a, 0x04, 0xf0, 0x79, 0x98, 0x40, 0x42, 0x86, 0xab, 0x92, 0xe6, 0x5b, 0xe0, 0x88, 0x5f, 0x95,
];
const FAIRPLAY: [u8; 16] = [
    0x94, 0xce, 0x86, 0xfb, 0x07, 0xff, 0x4f, 0x43, 0xad, 0xb8, 0x93, 0xd2, 0xfa, 0x96, 0x8c, 0xa2,
];
const CLEARKEY: [u8; 16] = [
    0x10, 0x77, 0xef, 0xec, 0xc0, 0xb2, 0x4d, 0x02, 0xac, 0xe3, 0x3c, 0x1e, 0x52, 0xe2, 0xfb, 0x4b,
];

/// Système DRM d'un `SystemID` (`pssh`) : Widevine, `PlayReady`, `FairPlay`, `ClearKey` (W3C,
/// `1077efec-…`), sinon [`DrmSystem::Other`].
#[must_use]
pub fn drm_system(id: &[u8; 16]) -> DrmSystem {
    match *id {
        WIDEVINE => DrmSystem::Widevine,
        PLAYREADY => DrmSystem::PlayReady,
        FAIRPLAY => DrmSystem::FairPlay,
        CLEARKEY => DrmSystem::ClearKey,
        _ => DrmSystem::Other,
    }
}

impl DrmSystem {
    /// Nom normatif (jamais traduit) ; `None` pour un système inconnu.
    #[must_use]
    pub fn name(self) -> Option<&'static str> {
        match self {
            DrmSystem::Widevine => Some("Widevine"),
            DrmSystem::PlayReady => Some("PlayReady"),
            DrmSystem::FairPlay => Some("FairPlay"),
            DrmSystem::ClearKey => Some("ClearKey"),
            DrmSystem::Other => None,
        }
    }
}

/// `schm` : `scheme_type` et `scheme_version` (`None` si coupé avant).
pub(crate) fn parse_schm(b: &[u8]) -> Option<(FourCc, Option<u32>)> {
    let mut c = Cur::new(b);
    c.full()?;
    Some((c.fourcc()?, c.u32()))
}

/// Champs fixes de `tenc`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Tenc {
    pub(crate) version: u8,
    /// `default_crypt_byte_block` (4 bits de poids fort) et `default_skip_byte_block` (version 1 ;
    /// réservé en version 0).
    pub(crate) pattern: u8,
    pub(crate) protected: u8,
    pub(crate) iv_size: u8,
    pub(crate) kid: [u8; 16],
}

/// `tenc` (charge, version et drapeaux compris) ; `None` si un champ fixe manque.
pub(crate) fn parse_tenc(b: &[u8]) -> Option<Tenc> {
    let mut c = Cur::new(b);
    let (version, _) = c.full()?;
    c.skip(1)?;
    Some(Tenc {
        version,
        pattern: c.u8()?,
        protected: c.u8()?,
        iv_size: c.u8()?,
        kid: c.take(16)?.try_into().ok()?,
    })
}

/// `sinf` de l'entrée `entry` : `None` sans `sinf` (1er `sinf` seulement). Champs fixes lus,
/// sans constat (boîtes de quelques octets).
pub(crate) fn parse_sinf(
    src: &dyn ByteSource,
    tree: &BoxTree,
    entry: u32,
) -> Result<Option<Protection>, ReadError> {
    let Some(sinf) = child(tree, entry, *b"sinf") else {
        return Ok(None);
    };
    let mut p = Protection {
        scheme: [0; 4],
        scheme_version: 0,
        original: [0; 4],
        default_kid: None,
        per_sample_iv: 0,
        protected: true,
    };
    if let Some(frma) = child(tree, sinf, *b"frma")
        && let Some(k) = Cur::new(&read_head(src, tree, frma, 4)?).fourcc()
    {
        p.original = k;
    }
    if let Some(schm) = child(tree, sinf, *b"schm")
        && let Some((scheme, version)) = parse_schm(&read_head(src, tree, schm, 12)?)
    {
        p.scheme = scheme;
        // Coupé après `scheme_type` : le type reste connu.
        if let Some(v) = version {
            p.scheme_version = v;
        }
    }
    if let Some(tenc) = child(tree, sinf, *b"schi").and_then(|s| child(tree, s, *b"tenc"))
        && let Some(t) = parse_tenc(&read_head(src, tree, tenc, 24)?)
    {
        p.protected = t.protected != 0;
        p.per_sample_iv = t.iv_size;
        p.default_kid = Some(t.kid);
    }
    Ok(Some(p))
}

/// `pssh` du nœud `node` (chemin `path`) : `SystemID`, KID (version ≥ 1) et `DataSize`. Seuls
/// les champs sont lus (pas `Data`), dans la limite de `cap` octets : au-delà, constat
/// `mp4-box-read-limit` et KID gardés ceux présents.
pub(crate) fn parse_pssh(
    src: &dyn ByteSource,
    tree: &BoxTree,
    node: u32,
    path: BoxPath,
    cap: u64,
    findings: &mut Vec<Finding>,
) -> Result<Pssh, ReadError> {
    let n = &tree.nodes[node as usize];
    let head = read_head(src, tree, node, 24)?;
    let mut c = Cur::new(&head);
    let version = c.full().map_or(0, |(v, _)| v);
    let system: [u8; 16] = c
        .take(16)
        .and_then(|s| s.try_into().ok())
        .unwrap_or([0; 16]);
    let count = if version > 0 { c.u32() } else { None };
    // Octets des champs : en-tête complet, SystemID, compte et KID, DataSize.
    let needed = match count {
        Some(k) => 24u64.saturating_add(u64::from(k).saturating_mul(16)) + 4,
        None => 24,
    };
    let payload = n.header.payload();
    let present = payload.end.min(src.len()).saturating_sub(payload.start);
    if needed.min(present) > cap {
        findings.push(
            Finding::new(
                &MP4_BOX_READ_LIMIT,
                Severity::Warning,
                SubFamily::Structure,
                n.header.offset,
                path,
            )
            .param("size", Param::UInt(present))
            .param("limit", Param::UInt(cap)),
        );
    }
    let b = read_head(src, tree, node, needed.min(cap))?;
    let mut c = Cur::new(&b);
    let mut kids = Vec::new();
    let mut data_len = 0;
    let _ = (|| {
        c.skip(20)?;
        if let Some(k) = count {
            c.skip(4)?;
            for _ in 0..k {
                kids.push(c.take(16)?.try_into().ok()?);
            }
        }
        data_len = c.u32()?;
        Some(())
    })();
    Ok(Pssh {
        offset: n.header.offset,
        system,
        kids,
        data_len,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_system_is_other() {
        let mut id = WIDEVINE;
        id[15] ^= 1;
        assert_eq!(drm_system(&id), DrmSystem::Other);
    }
}
