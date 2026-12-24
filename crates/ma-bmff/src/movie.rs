//! Film : marques (`ftyp`), en-tête (`mvhd`), pistes (`tkhd`, `elst`, `mdhd`, `hdlr`, entrées
//! d'échantillon), tirés de l'arbre des boîtes.
//!
//! MOV : `mov` est vrai si `ftyp` est de marque majeure `QuickTime` (« qt  »), ou absent devant
//! un `moov` (un fragment seul, sans `ftyp` ni `moov`, n'est pas un MOV : carry M1). Les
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
use crate::protection::{Pssh, parse_pssh};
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

/// Valeurs par défaut des échantillons d'une piste fragmentée (`trex`) : `entry` est le
/// `default_sample_description_index`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trex {
    pub track_id: u32,
    pub entry: u32,
    pub duration: u32,
    pub size: u32,
    pub flags: u32,
    /// Offset de la boîte `trex` (0 hors d'un arbre).
    pub offset: u64,
}

/// `mvex` : durée du film fragmenté (`mehd`, timescale du film ; `None` sans `mehd`) et `trex`
/// (au plus `Limits::max_tracks`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovieExtends {
    pub fragment_duration: Option<u64>,
    pub trex: Vec<Trex>,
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
    /// MOV : `ftyp` de marque majeure « qt  », ou absent devant un `moov` (voir le module).
    pub mov: bool,
    /// Timescale et durée de `mvhd` (0 sans `moov`).
    pub timescale: u32,
    pub duration: u64,
    pub tracks: Vec<Track>,
    /// `mvex` du `moov` (film fragmenté) ; `None` sans `mvex`.
    pub extends: Option<MovieExtends>,
    /// `pssh` filles du `moov`, dans l'ordre (au plus `Limits::max_side_boxes`).
    pub pssh: Vec<Pssh>,
    /// Nœud du 1er `moov` de premier niveau.
    pub moov: Option<u32>,
    /// Coupes dues aux limites de l'analyseur (`mp4-count-limit`, `mp4-box-read-limit`).
    pub findings: Vec<Finding>,
}

/// Dates, timescale et durée d'un `mvhd` ou d'un `mdhd` (champs sur 32 ou 64 bits).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Times {
    pub creation: u64,
    pub modification: u64,
    pub timescale: u32,
    pub duration: u64,
}

fn times(c: &mut Cur<'_>, version: u8) -> Option<Times> {
    if version == 1 {
        Some(Times {
            creation: c.u64()?,
            modification: c.u64()?,
            timescale: c.u32()?,
            duration: c.u64()?,
        })
    } else {
        Some(Times {
            creation: u64::from(c.u32()?),
            modification: u64::from(c.u32()?),
            timescale: c.u32()?,
            duration: u64::from(c.u32()?),
        })
    }
}

/// `mvhd` : version, dates et durée, puis le reste (`None` : coupé avant).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Mvhd {
    pub version: u8,
    pub flags: u32,
    pub times: Option<Times>,
    pub rate: Option<(i32, i16)>,
    pub matrix: Option<[i32; 9]>,
    pub next_track_id: Option<u32>,
}

/// `mvhd` (charge, version et drapeaux compris) ; `None` sans version.
pub(crate) fn parse_mvhd(b: &[u8]) -> Option<Mvhd> {
    let mut c = Cur::new(b);
    let (version, flags) = c.full()?;
    let mut m = Mvhd {
        version,
        flags,
        times: times(&mut c, version),
        rate: None,
        matrix: None,
        next_track_id: None,
    };
    if m.times.is_some() {
        m.rate = (|| Some((c.i32()?, i16::from_be_bytes(c.take(2)?.try_into().ok()?))))();
        m.matrix = (|| {
            c.skip(10)?;
            matrix(&mut c)
        })();
        m.next_track_id = c.skip(24).and_then(|()| c.u32());
    }
    Some(m)
}

fn matrix(c: &mut Cur<'_>) -> Option<[i32; 9]> {
    let mut m = [0i32; 9];
    for v in &mut m {
        *v = c.i32()?;
    }
    Some(m)
}

/// `tkhd` : version, drapeaux, puis chaque groupe de champs lu (`None` : coupé avant).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Tkhd {
    pub version: u8,
    pub flags: u32,
    /// Dates et `track_ID`.
    pub ids: Option<(u64, u64, u32)>,
    /// Durée (lue si `ids` l'a été).
    pub duration: Option<u64>,
    /// `layer`, `alternate_group`, `volume`, matrice.
    pub layout: Option<(i16, i16, i16, [i32; 9])>,
    /// Largeur et hauteur (16.16).
    pub size: Option<(u32, u32)>,
}

pub(crate) fn parse_tkhd(b: &[u8]) -> Option<Tkhd> {
    let mut c = Cur::new(b);
    let (version, flags) = c.full()?;
    let mut t = Tkhd {
        version,
        flags,
        ..Tkhd::default()
    };
    let i16_ = |c: &mut Cur<'_>| Some(i16::from_be_bytes(c.take(2)?.try_into().ok()?));
    t.ids = (|| {
        if version == 1 {
            Some((c.u64()?, c.u64()?, c.u32()?))
        } else {
            Some((u64::from(c.u32()?), u64::from(c.u32()?), c.u32()?))
        }
    })();
    if t.ids.is_some() {
        t.duration = (|| {
            c.skip(4)?;
            if version == 1 {
                c.u64()
            } else {
                c.u32().map(u64::from)
            }
        })();
    }
    if t.duration.is_some() {
        t.layout = (|| {
            c.skip(8)?;
            let (layer, group, volume) = (i16_(&mut c)?, i16_(&mut c)?, i16_(&mut c)?);
            c.skip(2)?;
            Some((layer, group, volume, matrix(&mut c)?))
        })();
    }
    if t.layout.is_some() {
        t.size = (|| Some((c.u32()?, c.u32()?)))();
    }
    Some(t)
}

/// `mdhd` : version, drapeaux, dates et durée, code de langue tassé.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Mdhd {
    pub version: u8,
    pub flags: u32,
    pub times: Option<Times>,
    pub language: Option<u16>,
}

pub(crate) fn parse_mdhd(b: &[u8]) -> Option<Mdhd> {
    let mut c = Cur::new(b);
    let (version, flags) = c.full()?;
    let times = times(&mut c, version);
    let language = times.and_then(|_| c.u16());
    Some(Mdhd {
        version,
        flags,
        times,
        language,
    })
}

/// `hdlr` : `pre_defined` (type de composant `QuickTime`) et `handler_type`.
pub(crate) fn parse_hdlr(b: &[u8]) -> Option<(FourCc, FourCc)> {
    let mut c = Cur::new(b);
    c.full()?;
    Some((c.fourcc()?, c.fourcc()?))
}

/// `mehd` : `fragment_duration`.
pub(crate) fn parse_mehd(b: &[u8]) -> Option<u64> {
    let mut c = Cur::new(b);
    match c.full()? {
        (1, _) => c.u64(),
        _ => c.u32().map(u64::from),
    }
}

impl Trex {
    /// `trex` (charge, version et drapeaux compris) ; `None` si un champ manque.
    pub(crate) fn parse(b: &[u8]) -> Option<Trex> {
        let mut c = Cur::new(b);
        c.full()?;
        Some(Trex {
            track_id: c.u32()?,
            entry: c.u32()?,
            duration: c.u32()?,
            size: c.u32()?,
            flags: c.u32()?,
            offset: 0,
        })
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
pub(crate) fn language(code: u16) -> Option<String> {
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

/// Entrées de `elst` : les `entry_count` premières présentes (un reliquat après elles est
/// ignoré, une liste coupée garde ce qui est lu).
pub(crate) fn parse_elst(b: &[u8]) -> Vec<Edit> {
    let mut c = Cur::new(b);
    let (Some((version, _)), Some(count)) = (c.full(), c.u32()) else {
        return Vec::new();
    };
    let width = if version == 1 { 20 } else { 12 };
    let count = usize::try_from(count).unwrap_or(usize::MAX);
    let mut out = Vec::with_capacity((c.remaining() / width).min(count));
    while out.len() < count {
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
    out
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

    fn limit_at(&mut self, offset: u64, path: BoxPath, kind: &str, limit: u32) {
        self.findings.push(
            Finding::new(
                &MP4_COUNT_LIMIT,
                Severity::Warning,
                SubFamily::Structure,
                offset,
                path,
            )
            .param("kind", Param::Text(kind.into()))
            .param("limit", Param::UInt(u64::from(limit))),
        );
    }

    /// `mvex` : `mehd` et `trex` (au plus `max_tracks`).
    fn extends(
        &mut self,
        moov: u32,
        moov_path: &BoxPath,
    ) -> Result<Option<MovieExtends>, ReadError> {
        let (src, tree) = (self.src, self.tree);
        let Some(mvex) = child(tree, moov, *b"mvex") else {
            return Ok(None);
        };
        let mut ext = MovieExtends {
            fragment_duration: None,
            trex: Vec::new(),
        };
        if let Some(b) = head(src, tree, child(tree, mvex, *b"mehd"), 12)? {
            ext.fragment_duration = parse_mehd(&b);
        }
        let max = self.limits.max_tracks;
        for &n in &tree.nodes[mvex as usize].children {
            if tree.nodes[n as usize].header.kind != *b"trex" {
                continue;
            }
            if ext.trex.len() >= max as usize {
                let mut path = moov_path.clone();
                path.0.push((*b"mvex", 0));
                let at = tree.nodes[mvex as usize].header.offset;
                self.limit_at(at, path, "tracks", max);
                break;
            }
            let b = read_head(src, tree, n, 24)?;
            let t = Trex::parse(&b);
            // Un `trex` coupé garde ce qui a été lu : piste seule, défauts nuls.
            let t = t.unwrap_or_else(|| {
                let mut c = Cur::new(&b);
                let track_id = c.full().and_then(|_| c.u32()).unwrap_or(0);
                Trex {
                    track_id,
                    entry: 0,
                    duration: 0,
                    size: 0,
                    flags: 0,
                    offset: 0,
                }
            });
            ext.trex.push(Trex {
                offset: tree.nodes[n as usize].header.offset,
                ..t
            });
        }
        Ok(Some(ext))
    }

    /// `pssh` filles du `moov` (au plus `max_side_boxes`) ; chemins construits au fil des boîtes.
    fn pssh(&mut self, moov: u32, moov_path: &BoxPath) -> Result<Vec<Pssh>, ReadError> {
        let (src, tree) = (self.src, self.tree);
        let max = self.limits.max_side_boxes;
        let mut out = Vec::new();
        for &n in &tree.nodes[moov as usize].children {
            if tree.nodes[n as usize].header.kind != *b"pssh" {
                continue;
            }
            if out.len() >= max as usize {
                let at = tree.nodes[moov as usize].header.offset;
                self.limit_at(at, moov_path.clone(), "pssh", max);
                break;
            }
            let mut path = moov_path.clone();
            path.0
                .push((*b"pssh", u32::try_from(out.len()).unwrap_or(u32::MAX)));
            out.push(parse_pssh(
                src,
                tree,
                n,
                path,
                self.limits.max_config_bytes,
                &mut self.findings,
            )?);
        }
        Ok(out)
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
        if let Some(h) = head(src, tree, child(tree, trak, *b"tkhd"), 96)?
            .as_deref()
            .and_then(parse_tkhd)
        {
            // Coupé après `track_ID` : la piste garde son numéro (durée nulle).
            if let Some((_, _, id)) = h.ids {
                t.track_id = id;
            }
            if let Some(d) = h.duration {
                t.tkhd_duration = d;
            }
            if let Some((w, hh)) = h.size {
                (t.width, t.height) = (w >> 16, hh >> 16);
            }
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
        if let Some(m) = head(src, tree, child(tree, mdia, *b"mdhd"), 40)?
            .as_deref()
            .and_then(parse_mdhd)
        {
            if let Some(x) = m.times {
                (t.timescale, t.media_duration) = (x.timescale, x.duration);
            }
            t.language = m.language.and_then(language);
        }
        if let Some((_, h)) = head(src, tree, child(tree, mdia, *b"hdlr"), 12)?
            .as_deref()
            .and_then(parse_hdlr)
        {
            t.handler = h;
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
/// piste) fait échouer la lecture. `mvex` donne [`Movie::extends`], les `pssh` filles du `moov`
/// [`Movie::pssh`] ; le `sinf` de chaque entrée, `SampleEntry::protection`.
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
    let moov_node = root(b"moov");
    let quicktime = match &ftyp {
        Some(b) => b.is_qt(),
        None => moov_node.is_some(),
    };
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
    if let Some(x) = head(src, tree, child(tree, moov, *b"mvhd"), 32)?
        .as_deref()
        .and_then(parse_mvhd)
        .and_then(|m| m.times)
    {
        (movie.timescale, movie.duration) = (x.timescale, x.duration);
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
    movie.extends = ctx.extends(moov, &moov_path)?;
    movie.pssh = ctx.pssh(moov, &moov_path)?;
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
