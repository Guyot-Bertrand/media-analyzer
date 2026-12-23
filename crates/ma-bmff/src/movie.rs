//! Film : marques (`ftyp`), en-tête (`mvhd`), pistes (`tkhd`, `elst`, `mdhd`, `hdlr`, entrées
//! d'échantillon), tirés de l'arbre des boîtes.
//!
//! MOV : `mov` est vrai si `ftyp` est absent ou de marque majeure `QuickTime` (« qt  »). Les
//! atomes `QuickTime` (`wide`, `free`, `skip`, `pnot`, description de son v1/v2, `wave`, `meta`
//! sans version) sont pris en charge par l'arbre ; les champs lus ici sont communs aux deux.
//! Lecture tolérante : un champ coupé garde sa valeur par défaut (0, vide, `None`).

use std::sync::atomic::{AtomicBool, Ordering};

use ma_core::{Param, Severity};

use crate::cursor::{Cur, read_head, read_payload};
use crate::finding::{Finding, SubFamily};
use crate::header::FourCc;
use crate::messages::MP4_COUNT_LIMIT;
use crate::path::BoxPath;
use crate::sample_entry::{SampleEntry, child, parse_entry};
use crate::source::{ByteSource, ReadError};
use crate::tree::{BoxTree, Limits};

/// Marques d'un `ftyp` (ou d'un `styp`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Brands {
    pub major: FourCc,
    pub minor: u32,
    pub compatible: Vec<FourCc>,
}

/// Marques CMAF (ISO/IEC 23000-19 §7.2).
const CMAF_BRANDS: [&FourCc; 6] = [b"cmfc", b"cmf2", b"cmfs", b"cmfl", b"cmff", b"cmfr"];

impl Brands {
    /// Une marque CMAF, majeure ou compatible.
    #[must_use]
    pub fn is_cmaf(&self) -> bool {
        std::iter::once(&self.major)
            .chain(&self.compatible)
            .any(|b| CMAF_BRANDS.contains(&b))
    }

    /// Marque majeure `QuickTime` (« qt  »).
    #[must_use]
    pub fn is_qt(&self) -> bool {
        &self.major == b"qt  "
    }

    /// Charge d'un `ftyp`/`styp` ; `None` sans marque majeure ni version mineure.
    pub(crate) fn parse(b: &[u8]) -> Option<Brands> {
        let mut c = Cur::new(b);
        let major = c.fourcc()?;
        let minor = c.u32()?;
        let compatible = c
            .rest()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|k| [k[0], k[1], k[2], k[3]])
            .collect();
        Some(Brands {
            major,
            minor,
            compatible,
        })
    }
}

/// Valeurs par défaut d'une piste fragmentée (`trex`) ; lues par la Tâche 6.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trex {
    pub track_id: u32,
    pub entry: u32,
    pub duration: u32,
    pub size: u32,
    pub flags: u32,
}

/// `mvex` : durée du film fragmenté (`mehd`) et `trex` ; lu par la Tâche 6, `None` jusque-là.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovieExtends {
    pub fragment_duration: Option<u64>,
    pub trex: Vec<Trex>,
}

/// Boîte `pssh` ; lue par la Tâche 6, liste vide jusque-là.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pssh {
    pub offset: u64,
    pub system: [u8; 16],
    pub kids: Vec<[u8; 16]>,
    pub data_len: u32,
}

/// Entrée de la liste d'édition : `duration` en timescale du film, `media_time` en timescale de
/// la piste (−1 : entrée vide), `rate` en 16.16 (`media_rate_integer`, `media_rate_fraction`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Edit {
    pub duration: u64,
    pub media_time: i64,
    pub rate: i32,
}

/// Piste (`trak`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
    pub track_id: u32,
    /// `handler_type` du `hdlr` du `mdia` (« vide », « soun »…).
    pub handler: FourCc,
    /// Timescale de `mdhd`.
    pub timescale: u32,
    /// Durée de `mdhd` (timescale de la piste).
    pub media_duration: u64,
    /// Durée de `tkhd` (timescale du film).
    pub tkhd_duration: u64,
    /// Langue ISO 639-2/T de `mdhd` (code Macintosh des MOV traduit) ; `None` si inconnue.
    pub language: Option<String>,
    /// Largeur et hauteur de `tkhd`, en pixels (partie entière du 16.16).
    pub width: u32,
    pub height: u32,
    pub entries: Vec<SampleEntry>,
    pub edits: Vec<Edit>,
    /// Nœud du `trak`.
    pub node: u32,
    pub path: BoxPath,
}

/// Film (`moov`) et marques du fichier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Movie {
    pub ftyp: Option<Brands>,
    /// MOV : `ftyp` absent ou de marque majeure « qt  ».
    pub mov: bool,
    /// Timescale et durée de `mvhd` (0 sans `moov`).
    pub timescale: u32,
    pub duration: u64,
    pub tracks: Vec<Track>,
    pub extends: Option<MovieExtends>,
    pub pssh: Vec<Pssh>,
    /// Nœud du 1er `moov` de premier niveau.
    pub moov: Option<u32>,
    /// Coupes dues aux limites de l'analyseur (`mp4-count-limit`, `mp4-box-read-limit`).
    pub findings: Vec<Finding>,
}

/// `(timescale, durée)` d'un `mvhd` ou d'un `mdhd` : champs de dates sur 32 ou 64 bits.
fn timescale_duration(c: &mut Cur<'_>, version: u8) -> Option<(u32, u64)> {
    if version == 1 {
        c.skip(16)?;
        Some((c.u32()?, c.u64()?))
    } else {
        c.skip(8)?;
        Some((c.u32()?, u64::from(c.u32()?)))
    }
}

/// Début de la charge d'une boîte (au plus `n` octets), sans constat : champs fixes.
fn head(
    src: &dyn ByteSource,
    tree: &BoxTree,
    node: Option<u32>,
    n: u64,
) -> Result<Option<Vec<u8>>, ReadError> {
    node.map(|x| read_head(src, tree, x, n)).transpose()
}

/// Codes de langue Macintosh 0 à 94 (`QuickTime`, `mdhd` des MOV), en ISO 639-2/T.
const MAC_LANGUAGES: [&[u8; 3]; 95] = [
    b"eng", b"fra", b"deu", b"ita", b"nld", b"swe", b"spa", b"dan", b"por", b"nor", b"heb", b"jpn",
    b"ara", b"fin", b"ell", b"isl", b"mlt", b"tur", b"hrv", b"zho", b"urd", b"hin", b"tha", b"kor",
    b"lit", b"pol", b"hun", b"est", b"lav", b"sme", b"fao", b"fas", b"rus", b"zho", b"nld", b"gle",
    b"sqi", b"ron", b"ces", b"slk", b"slv", b"yid", b"srp", b"mkd", b"bul", b"ukr", b"bel", b"uzb",
    b"kaz", b"aze", b"aze", b"hye", b"kat", b"ron", b"kir", b"tgk", b"tuk", b"mon", b"mon", b"pus",
    b"kur", b"kas", b"snd", b"bod", b"nep", b"san", b"mar", b"ben", b"asm", b"guj", b"pan", b"ori",
    b"mal", b"kan", b"tam", b"tel", b"sin", b"mya", b"khm", b"lao", b"vie", b"ind", b"tgl", b"msa",
    b"msa", b"amh", b"tir", b"orm", b"som", b"swa", b"kin", b"run", b"nya", b"mlg", b"epo",
];

/// Codes de langue Macintosh 128 à 150.
const MAC_LANGUAGES_128: [&[u8; 3]; 23] = [
    b"cym", b"eus", b"cat", b"lat", b"que", b"grn", b"aym", b"tat", b"uig", b"dzo", b"jav", b"sun",
    b"glg", b"afr", b"bre", b"iku", b"gla", b"glv", b"gle", b"ton", b"ell", b"kal", b"aze",
];

fn three(code: [u8; 3]) -> String {
    code.iter().map(|&b| char::from(b)).collect()
}

/// Langue de `mdhd` : trois lettres tassées sur 5 bits (ISO 639-2/T) à partir de 0x400, code
/// de langue Macintosh en dessous (traduit) ; `None` pour un code inconnu ou non spécifié.
fn language(code: u16) -> Option<String> {
    if code < 0x400 {
        let i = usize::from(code);
        return MAC_LANGUAGES
            .get(i)
            .or_else(|| MAC_LANGUAGES_128.get(i.checked_sub(128)?))
            .map(|c| three(**c));
    }
    let s: Option<String> = [10u16, 5, 0]
        .iter()
        .map(|sh| {
            let v = u8::try_from((code >> sh) & 0x1F).ok()?;
            (1..=26).contains(&v).then(|| char::from(0x60 + v))
        })
        .collect();
    s
}

fn parse_elst(b: &[u8]) -> Vec<Edit> {
    let mut c = Cur::new(b);
    let (Some((version, _)), Some(_)) = (c.full(), c.u32()) else {
        return Vec::new();
    };
    let width = if version == 1 { 20 } else { 12 };
    let mut out = Vec::with_capacity(c.remaining() / width);
    loop {
        let e = if version == 1 {
            (|| {
                Some(Edit {
                    duration: c.u64()?,
                    media_time: c.i64()?,
                    rate: c.i32()?,
                })
            })()
        } else {
            (|| {
                Some(Edit {
                    duration: u64::from(c.u32()?),
                    media_time: i64::from(c.i32()?),
                    rate: c.i32()?,
                })
            })()
        };
        match e {
            Some(e) => out.push(e),
            None => return out,
        }
    }
}

/// Lecture du film : source, arbre, limites, constats.
struct Ctx<'a> {
    src: &'a dyn ByteSource,
    tree: &'a BoxTree,
    limits: &'a Limits,
    findings: Vec<Finding>,
}

impl Ctx<'_> {
    fn limit(&mut self, node: u32, track: Option<u32>, kind: &str, limit: u32) {
        let n = &self.tree.nodes[node as usize];
        let mut f = Finding::new(
            &MP4_COUNT_LIMIT,
            Severity::Warning,
            SubFamily::Structure,
            n.header.offset,
            self.tree.path_of(node),
        )
        .param("kind", Param::Text(kind.into()))
        .param("limit", Param::UInt(u64::from(limit)));
        f.track = track;
        self.findings.push(f);
    }

    fn track(&mut self, trak: u32, path: BoxPath) -> Result<Track, ReadError> {
        let (src, tree) = (self.src, self.tree);
        let mut t = Track {
            track_id: 0,
            handler: [0; 4],
            timescale: 0,
            media_duration: 0,
            tkhd_duration: 0,
            language: None,
            width: 0,
            height: 0,
            entries: Vec::new(),
            edits: Vec::new(),
            node: trak,
            path,
        };
        if let Some(b) = head(src, tree, child(tree, trak, *b"tkhd"), 96)? {
            let mut c = Cur::new(&b);
            let _ = (|| {
                let (version, _) = c.full()?;
                if version == 1 {
                    c.skip(16)?;
                    t.track_id = c.u32()?;
                    c.skip(4)?;
                    t.tkhd_duration = c.u64()?;
                } else {
                    c.skip(8)?;
                    t.track_id = c.u32()?;
                    c.skip(4)?;
                    t.tkhd_duration = u64::from(c.u32()?);
                }
                c.skip(8 + 8 + 36)?;
                t.width = c.u32()? >> 16;
                t.height = c.u32()? >> 16;
                Some(())
            })();
        }
        let id = Some(t.track_id);
        if let Some(elst) = child(tree, trak, *b"edts").and_then(|e| child(tree, e, *b"elst")) {
            let b = read_payload(
                src,
                tree,
                elst,
                self.limits.max_box_bytes,
                id,
                &mut self.findings,
            )?;
            t.edits = parse_elst(&b);
        }
        let Some(mdia) = child(tree, trak, *b"mdia") else {
            return Ok(t);
        };
        if let Some(b) = head(src, tree, child(tree, mdia, *b"mdhd"), 40)? {
            let mut c = Cur::new(&b);
            let _ = (|| {
                let (version, _) = c.full()?;
                (t.timescale, t.media_duration) = timescale_duration(&mut c, version)?;
                t.language = language(c.u16()?);
                Some(())
            })();
        }
        if let Some(b) = head(src, tree, child(tree, mdia, *b"hdlr"), 12)? {
            let mut c = Cur::new(&b);
            if let Some(h) = c.skip(8).and_then(|()| c.fourcc()) {
                t.handler = h;
            }
        }
        let stsd = child(tree, mdia, *b"minf")
            .and_then(|m| child(tree, m, *b"stbl"))
            .and_then(|s| child(tree, s, *b"stsd"));
        if let Some(stsd) = stsd {
            let max = self.limits.max_sample_entries;
            let entries = &tree.nodes[stsd as usize].children;
            for &e in entries.iter().take(max as usize) {
                let entry = parse_entry(src, tree, e, self.limits, t.track_id, &mut self.findings)?;
                t.entries.push(entry);
            }
            if entries.len() > max as usize {
                self.limit(stsd, id, "sample-entries", max);
            }
        }
        Ok(t)
    }
}

/// Film de l'arbre `tree` lu sur `src` : marques du 1er `ftyp`, 1er `moov` de premier niveau
/// (`mvhd`, pistes dans l'ordre, au plus `Limits::max_tracks`). Sans `moov` (fragment seul) :
/// aucune piste, timescale 0. Les coupes dues aux limites de l'analyseur sont des constats
/// ([`Movie::findings`]). Seule une erreur de la source (ou l'annulation, vue avant chaque
/// piste) fait échouer la lecture. `extends`, `pssh` et `SampleEntry::protection` sont lus par
/// la Tâche 6 (vides ici).
pub fn parse_movie(
    src: &dyn ByteSource,
    tree: &BoxTree,
    limits: &Limits,
    cancel: &AtomicBool,
) -> Result<Movie, ReadError> {
    let root = |kind: &FourCc| {
        tree.roots
            .iter()
            .copied()
            .find(|&r| tree.nodes[r as usize].header.kind == *kind)
    };
    let ftyp =
        head(src, tree, root(b"ftyp"), limits.max_config_bytes)?.and_then(|b| Brands::parse(&b));
    let quicktime = ftyp.as_ref().is_none_or(Brands::is_qt);
    let moov_node = root(b"moov");
    let mut movie = Movie {
        ftyp,
        mov: quicktime,
        timescale: 0,
        duration: 0,
        tracks: Vec::new(),
        extends: None,
        pssh: Vec::new(),
        moov: moov_node,
        findings: Vec::new(),
    };
    let Some(moov) = moov_node else {
        return Ok(movie);
    };
    if let Some(b) = head(src, tree, child(tree, moov, *b"mvhd"), 32)? {
        let mut c = Cur::new(&b);
        if let Some((ts, d)) = c.full().and_then(|(v, _)| timescale_duration(&mut c, v)) {
            (movie.timescale, movie.duration) = (ts, d);
        }
    }
    let mut ctx = Ctx {
        src,
        tree,
        limits,
        findings: Vec::new(),
    };
    let moov_path = tree.path_of(moov);
    let mut rank = 0u32;
    for &n in &tree.nodes[moov as usize].children {
        if &tree.nodes[n as usize].header.kind != b"trak" {
            continue;
        }
        if rank >= limits.max_tracks {
            ctx.limit(moov, None, "tracks", limits.max_tracks);
            break;
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(ReadError::Cancelled);
        }
        let mut path = moov_path.clone();
        path.0.push((*b"trak", rank));
        rank += 1;
        movie.tracks.push(ctx.track(n, path)?);
    }
    movie.findings = ctx.findings;
    Ok(movie)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_language() {
        assert_eq!(language(0x55C4).as_deref(), Some("und"));
        assert_eq!(language(0).as_deref(), Some("eng"));
        assert_eq!(language(1).as_deref(), Some("fra"));
        assert_eq!(language(130).as_deref(), Some("cat"));
        assert_eq!(language(100), None);
        assert_eq!(language(0x3FF), None);
        assert_eq!(language(0x7FFF), None);
    }

    #[test]
    fn cmaf_brands() {
        let b = Brands::parse(b"iso6\0\0\0\0isomcmfc").unwrap();
        assert!(b.is_cmaf() && !b.is_qt());
        assert!(Brands::parse(b"qt  \0\0\0\0").unwrap().is_qt());
        assert!(Brands::parse(b"qt").is_none());
    }
}
