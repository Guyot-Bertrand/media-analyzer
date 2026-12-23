//! Lecteur des fichiers ISO BMFF ([`BmffReader`], nom `"bmff"`) et détection par le contenu
//! ([`detect_bmff`]).

use std::sync::Arc;

use ma_store::Store;
use ma_tr101290::Launch;

use super::media::BmffMedia;
use crate::registry::{
    BackgroundReader, DEFAULT_SYNTAX_LAUNCH, FormatKind, FormatReader, Input, MediaFile, OpenError,
    wrap_name,
};

/// Nom du lecteur BMFF ([`FormatReader::name`]).
const BMFF_READER: &str = "bmff";

/// Forme d'un fichier BMFF reconnue dans sa tête.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BmffKind {
    /// MP4 (ISO) non fragmenté.
    Mp4,
    /// MOV (`QuickTime`) : `ftyp` absent ou de marque majeure `qt  `.
    Mov,
    /// MP4 fragmenté (`moov` à `mvex`, `moof`).
    Fragmented,
    /// Fragment seul, sans `moov` (`styp`, `sidx`, `moof`… en tête ; Tâche 16).
    Fragment,
}

/// Types reconnus au premier niveau.
const TOP: [&[u8; 4]; 13] = [
    b"ftyp", b"styp", b"moov", b"mdat", b"free", b"skip", b"wide", b"pnot", b"sidx", b"moof",
    b"emsg", b"prft", b"uuid",
];

/// Boîtes suivies au plus dans la tête.
const MAX_FOLLOWED: usize = 4;

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn be64(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

/// Boîte de premier niveau lue dans la tête : type, offset, taille (`None` : jusqu'à la fin),
/// longueur d'en-tête.
struct Top {
    kind: [u8; 4],
    at: usize,
    size: Option<u64>,
    header: usize,
}

/// En-tête à `at` de type connu et de taille cohérente (au moins l'en-tête).
fn top_at(head: &[u8], at: usize) -> Option<Top> {
    let size32 = be32(head, at)?;
    let kind: [u8; 4] = head.get(at + 4..at + 8)?.try_into().ok()?;
    if !TOP.contains(&&kind) {
        return None;
    }
    let (size, header) = match size32 {
        0 => (None, 8),
        1 => {
            let large = be64(head, at + 8)?;
            (large >= 16).then_some((Some(large), 16))?
        }
        s if s < 8 => return None,
        s => (Some(u64::from(s)), 8),
    };
    Some(Top {
        kind,
        at,
        size,
        header,
    })
}

/// Le `moov` entier présent dans la tête porte un `mvex` (film fragmenté).
fn moov_has_mvex(head: &[u8], moov: &Top) -> bool {
    let Some(size) = moov.size.and_then(|s| usize::try_from(s).ok()) else {
        return false;
    };
    let end = moov.at.saturating_add(size).min(head.len());
    let mut at = moov.at + moov.header;
    while at + 8 <= end {
        if head.get(at + 4..at + 8) == Some(b"mvex") {
            return true;
        }
        match be32(head, at) {
            Some(s) if s >= 8 => at += s as usize,
            _ => return false,
        }
    }
    false
}

/// Forme BMFF de `head` (au plus `PROBE_BYTES` octets) : 1re boîte de premier niveau parmi
/// `ftyp`, `styp`, `moov`, `mdat`, `free`, `skip`, `wide`, `pnot`, `sidx`, `moof`, `emsg`,
/// `prft`, `uuid`, à taille cohérente ; on suit jusqu'à 4 boîtes dans la tête (MOV sans `ftyp` :
/// `free` puis `mdat` ou `moov`). Sans `ftyp`, il faut un `moov`, un `mdat` ou une boîte de
/// fragment parmi les boîtes suivies (un `free` seul ne suffit pas).
#[must_use]
pub fn detect_bmff(head: &[u8]) -> Option<BmffKind> {
    let mut seen: Vec<Top> = Vec::new();
    let mut at = 0usize;
    while seen.len() < MAX_FOLLOWED {
        let Some(top) = top_at(head, at) else {
            break;
        };
        let next = top
            .size
            .and_then(|s| usize::try_from(s).ok())
            .and_then(|s| at.checked_add(s));
        seen.push(top);
        match next {
            Some(n) if n < head.len() => at = n,
            _ => break,
        }
    }
    let first = seen.first()?;
    let has = |k: &[u8; 4]| seen.iter().any(|t| &t.kind == k);
    let fragmented = has(b"moof")
        || seen
            .iter()
            .any(|t| &t.kind == b"moov" && moov_has_mvex(head, t));
    match &first.kind {
        b"ftyp" => {
            let qt = head.get(8..12) == Some(b"qt  ");
            Some(if fragmented {
                BmffKind::Fragmented
            } else if qt {
                BmffKind::Mov
            } else {
                BmffKind::Mp4
            })
        }
        b"styp" | b"sidx" | b"moof" | b"emsg" | b"prft" => Some(BmffKind::Fragment),
        _ if has(b"moov") || has(b"mdat") => Some(if fragmented {
            BmffKind::Fragmented
        } else {
            BmffKind::Mov
        }),
        _ if has(b"moof") => Some(BmffKind::Fragment),
        _ => None,
    }
}

/// Lecteur des fichiers ISO BMFF : MP4, MOV (fichier local, partage ou URL). L'index est tiré
/// des tables (voir [`super::media`]). `Default` : [`DEFAULT_SYNTAX_LAUNCH`], aucune enveloppe,
/// bornes par défaut de `ma-bmff`.
#[derive(Clone)]
pub struct BmffReader {
    pub syntax: Launch,
    pub background_reader: Option<BackgroundReader>,
    pub limits: ma_bmff::Limits,
    /// Lignes de la liste des fragments au plus ([`super::MAX_FRAGMENTS`] ; abaissée par les
    /// tests).
    pub max_fragments: u32,
}

impl std::fmt::Debug for BmffReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BmffReader")
            .field("syntax", &self.syntax)
            .field(
                "background_reader",
                &wrap_name(self.background_reader.as_ref()),
            )
            .field("max_fragments", &self.max_fragments)
            .finish_non_exhaustive()
    }
}

impl Default for BmffReader {
    fn default() -> BmffReader {
        BmffReader {
            syntax: DEFAULT_SYNTAX_LAUNCH,
            background_reader: None,
            limits: ma_bmff::Limits::default(),
            max_fragments: super::MAX_FRAGMENTS,
        }
    }
}

impl BmffReader {
    /// Ouvre `input` en [`BmffMedia`] (type concret : sources d'AU de [`BmffMedia::bmff_source`]).
    ///
    /// # Errors
    /// `Unrecognized` si la tête n'est pas celle d'un fichier ISO BMFF.
    pub fn open_media(&self, input: Input, store: Arc<Store>) -> Result<BmffMedia, OpenError> {
        let kind = detect_bmff(&input.head).ok_or(OpenError::Unrecognized)?;
        Ok(BmffMedia::start(input, kind, store, self))
    }
}

impl FormatReader for BmffReader {
    fn name(&self) -> &'static str {
        BMFF_READER
    }

    fn detect(&self, head: &[u8]) -> Option<FormatKind> {
        detect_bmff(head).map(FormatKind::Bmff)
    }

    fn open(
        &self,
        input: Input,
        kind: FormatKind,
        store: Arc<Store>,
    ) -> Result<Box<dyn MediaFile>, OpenError> {
        let FormatKind::Bmff(kind) = kind else {
            return Err(OpenError::Unrecognized);
        };
        Ok(Box::new(BmffMedia::start(input, kind, store, self)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxed(kind: [u8; 4], body: &[u8]) -> Vec<u8> {
        let mut b = u32::try_from(body.len() + 8)
            .unwrap()
            .to_be_bytes()
            .to_vec();
        b.extend_from_slice(&kind);
        b.extend_from_slice(body);
        b
    }

    #[test]
    fn kinds_are_read_from_the_first_boxes() {
        let mut mp4 = boxed(*b"ftyp", b"isom\0\0\0\0isom");
        mp4.extend(boxed(*b"mdat", &[0; 32]));
        assert_eq!(detect_bmff(&mp4), Some(BmffKind::Mp4));
        let mut mov = boxed(*b"ftyp", b"qt  \0\0\0\0qt  ");
        mov.extend(boxed(*b"moov", &[]));
        assert_eq!(detect_bmff(&mov), Some(BmffKind::Mov));
        // MOV sans `ftyp` : `free` puis `mdat`.
        let mut bare = boxed(*b"free", &[0; 8]);
        bare.extend(boxed(*b"mdat", &[1; 8]));
        assert_eq!(detect_bmff(&bare), Some(BmffKind::Mov));
        // `free` seul : rien.
        assert_eq!(detect_bmff(&boxed(*b"free", &[0; 8])), None);
        // Film fragmenté : `mvex` dans le `moov`.
        let mut frag = boxed(*b"ftyp", b"iso6\0\0\0\0iso6");
        frag.extend(boxed(*b"moov", &boxed(*b"mvex", &[])));
        assert_eq!(detect_bmff(&frag), Some(BmffKind::Fragmented));
        // Fragment seul.
        let mut lone = boxed(*b"styp", b"msdh\0\0\0\0msdh");
        lone.extend(boxed(*b"moof", &[]));
        assert_eq!(detect_bmff(&lone), Some(BmffKind::Fragment));
    }

    #[test]
    fn other_contents_are_not_bmff() {
        // TS, ES H.264, taille incohérente, type inconnu.
        let mut ts = vec![0x47u8, 0x40, 0x00, 0x10];
        ts.resize(188 * 4, 0xFF);
        assert_eq!(detect_bmff(&ts), None);
        assert_eq!(
            detect_bmff(&[0, 0, 0, 1, 0x09, 0xF0, 0, 0, 0, 1, 0x67]),
            None
        );
        assert_eq!(detect_bmff(b"\0\0\0\x04ftyp"), None);
        assert_eq!(detect_bmff(&boxed(*b"abcd", &[0; 8])), None);
        assert_eq!(detect_bmff(b"#EXTM3U\n"), None);
    }
}
