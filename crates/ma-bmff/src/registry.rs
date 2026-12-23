//! Registre des boîtes : nom, norme et famille de chaque type enregistré à la MP4RA (copie figée
//! `data/mp4ra.tsv`, complétée d'atomes courants absents du registre), et boîtes `uuid` connues
//! par leur UUID (PIFF, Smooth Streaming).
//!
//! Le fichier est inclus à la compilation (`include_str!`) et lu une fois, au premier appel :
//! aucun téléchargement. Pour un code présent dans plusieurs tables, la première ligne fait foi
//! (boîtes, puis boîtes d'entrée d'échantillon, données utilisateur, propriétés d'élément,
//! `QuickTime`, entrées d'échantillon, références).

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::header::FourCc;
use crate::tree::{Container, container};

/// Table du registre d'où vient un type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Family {
    /// Boîte (table `boxes`).
    Box,
    /// Boîte d'une entrée d'échantillon (configuration, `colr`, `btrt`…).
    SampleEntryBox,
    /// Élément de données utilisateur (`udta`).
    UserData,
    /// Propriété d'élément (HEIF, `ipco`).
    ItemProperty,
    /// Atome `QuickTime`.
    QuickTime,
    /// Entrée d'échantillon (format de codage, fille de `stsd`).
    SampleEntry,
    /// Type de référence de piste (fille de `tref`).
    TrackReference,
    /// Référence de données (fille de `dref`).
    DataReference,
    /// Groupe d'entités (`grpl`).
    EntityGroup,
    /// Groupe de pistes (`trgr`).
    TrackGroup,
    /// Boîte `uuid` connue par son UUID.
    Uuid,
}

impl Family {
    fn parse(s: &str) -> Option<Family> {
        Some(match s {
            "box" => Family::Box,
            "sample-entry-box" => Family::SampleEntryBox,
            "user-data" => Family::UserData,
            "item-property" => Family::ItemProperty,
            "quicktime" => Family::QuickTime,
            "sample-entry" => Family::SampleEntry,
            "track-reference" => Family::TrackReference,
            "data-reference" => Family::DataReference,
            "entity-group" => Family::EntityGroup,
            "track-group" => Family::TrackGroup,
            _ => return None,
        })
    }
}

/// Ce que le registre sait d'un type de boîte. `name` et `spec` sont ceux du registre (texte
/// anglais de la MP4RA, non traduit : identifiants de référence, pas des libellés).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoxInfo {
    pub name: &'static str,
    pub spec: &'static str,
    /// La lecture de l'arbre descend dans cette boîte (conteneur, entrée d'échantillon).
    pub container: bool,
    pub family: Family,
}

/// Registre figé (MP4RA et compléments).
const MP4RA: &str = include_str!("../data/mp4ra.tsv");

/// UUID des boîtes PIFF (`senc`, `tenc`, `pssh`) et Smooth Streaming (`tfxd`, `tfrf`).
pub(crate) const PIFF_SENC: [u8; 16] = uuid(0xa239_4f52_5a9b_4f14_a244_6c42_7c64_8df4);
pub(crate) const PIFF_TENC: [u8; 16] = uuid(0x8974_dbce_7be7_4c51_84f9_7148_f988_2554);
pub(crate) const PIFF_PSSH: [u8; 16] = uuid(0xd08a_4f18_10f3_4a82_b6c8_32d8_aba1_83d3);
pub(crate) const SMOOTH_TFXD: [u8; 16] = uuid(0x6d1d_9b05_42d5_44e6_80e2_141d_aff7_57b2);
pub(crate) const SMOOTH_TFRF: [u8; 16] = uuid(0xd480_7ef2_ca39_4695_8e54_26cb_9e46_a79f);

const fn uuid(v: u128) -> [u8; 16] {
    v.to_be_bytes()
}

const fn uuid_info(name: &'static str, spec: &'static str) -> BoxInfo {
    BoxInfo {
        name,
        spec,
        container: false,
        family: Family::Uuid,
    }
}

static KNOWN_UUIDS: [([u8; 16], BoxInfo); 5] = [
    (PIFF_SENC, uuid_info("Sample encryption (PIFF)", "PIFF")),
    (PIFF_TENC, uuid_info("Track encryption (PIFF)", "PIFF")),
    (
        PIFF_PSSH,
        uuid_info("Protection system specific header (PIFF)", "PIFF"),
    ),
    (
        SMOOTH_TFXD,
        uuid_info("Fragment absolute time and duration", "Smooth Streaming"),
    ),
    (
        SMOOTH_TFRF,
        uuid_info("Following fragments times", "Smooth Streaming"),
    ),
];

struct Registry {
    first: HashMap<FourCc, BoxInfo>,
    track_refs: Vec<FourCc>,
}

/// Code d'une ligne : quatre octets, « $hh » pour un octet échappé.
fn code(s: &str) -> Option<FourCc> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(4);
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'$' {
            let hex = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            // Caractères au-delà de l'ASCII : un octet Latin-1 (« © » = 0xA9).
            let c = s[i..].chars().next()?;
            out.push(u8::try_from(u32::from(c)).ok()?);
            i += c.len_utf8();
        }
    }
    out.try_into().ok()
}

fn is_container(kind: FourCc) -> bool {
    container(kind, None) != Container::No || container(kind, Some(*b"stsd")) != Container::No
}

fn registry() -> &'static Registry {
    static R: OnceLock<Registry> = OnceLock::new();
    R.get_or_init(|| {
        let mut first = HashMap::new();
        let mut track_refs = Vec::new();
        for line in MP4RA.lines() {
            if line.starts_with('#') || line.is_empty() {
                continue;
            }
            let mut cols = line.split('\t');
            let (Some(c), Some(fam), Some(spec), Some(_source), Some(name)) = (
                cols.next(),
                cols.next(),
                cols.next(),
                cols.next(),
                cols.next(),
            ) else {
                continue;
            };
            let (Some(kind), Some(family)) = (code(c), Family::parse(fam)) else {
                continue;
            };
            if family == Family::TrackReference {
                track_refs.push(kind);
            }
            first.entry(kind).or_insert(BoxInfo {
                name,
                spec,
                container: is_container(kind),
                family,
            });
        }
        Registry { first, track_refs }
    })
}

/// Nom, norme et famille du type `kind` ; pour une boîte `uuid` dont l'UUID est donné, ceux de
/// cet UUID s'il est connu (`None` sinon). `None` : type absent du registre.
#[must_use]
pub fn box_info(kind: FourCc, uuid: Option<&[u8; 16]>) -> Option<&'static BoxInfo> {
    if &kind == b"uuid"
        && let Some(u) = uuid
    {
        return KNOWN_UUIDS.iter().find(|(k, _)| k == u).map(|(_, i)| i);
    }
    registry().first.get(&kind)
}

/// `kind` est un type de référence de piste enregistré (fille de `tref`).
pub(crate) fn is_track_reference(kind: FourCc) -> bool {
    registry().track_refs.contains(&kind)
}

/// Nombre de types du registre (hors UUID).
#[must_use]
pub fn registry_len() -> usize {
    registry().first.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_unescape() {
        assert_eq!(code("url$20"), Some(*b"url "));
        assert_eq!(code("jP$20$20"), Some(*b"jP  "));
        assert_eq!(code("\u{a9}nam"), Some([0xA9, b'n', b'a', b'm']));
        assert_eq!(code("abc"), None);
        assert_eq!(code("ab$zz"), None);
    }

    #[test]
    fn every_line_parses() {
        let rows = MP4RA
            .lines()
            .filter(|l| !l.starts_with('#') && !l.is_empty());
        for l in rows {
            let cols: Vec<&str> = l.split('\t').collect();
            assert_eq!(cols.len(), 5, "{l}");
            assert!(code(cols[0]).is_some(), "{l}");
            assert!(Family::parse(cols[1]).is_some(), "{l}");
            assert!(matches!(cols[3], "mp4ra" | "local"), "{l}");
        }
    }
}
