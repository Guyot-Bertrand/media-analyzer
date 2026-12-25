//! Réécrivain de boîtes ISO BMFF de test (M8c) : modifications désignées par un chemin de boîte
//! ([`BoxSel`]) et appliquées dans l'ordre ([`apply`]) ; outil des sources propres et des
//! fichiers fautifs de l'injecteur (`MP4.DECL.06`). Comme [`crate::bmff`], le module ne dépend pas
//! de `ma-bmff` : il lit les en-têtes et descend les conteneurs connus de [`crate::bmff`].
//!
//! # Modifications
//!
//! - [`BoxEdit::Set`] : un champ nommé d'une boîte connue ([`field_names`]), version de la boîte
//!   prise en compte, réécrit en place. [`BoxEdit::Entry`] : une cellule d'une table.
//!   [`BoxEdit::Bytes`] : des octets du corps. Aucun changement de taille, aucune correction.
//! - [`BoxEdit::Table`], [`BoxEdit::Remove`], [`BoxEdit::Duplicate`], [`BoxEdit::Insert`] changent
//!   la taille : le fichier reste cohérent (voir « Corrections »).
//! - [`BoxEdit::SetSize`], [`BoxEdit::Truncate`] : fautes de structure voulues, sans correction.
//!   [`BoxEdit::Append`] : boîtes ajoutées à la fin, sans correction.
//!
//! # Corrections après un changement de taille
//!
//! Un changement remplace la plage `[a, b)` (anciennes coordonnées) par `n` octets ; un offset
//! `x ≥ b` devient `x + n − (b − a)`. Sont corrigés : la taille de chaque ancêtre (et de la table
//! réécrite elle-même) ; toute entrée de `stco`/`co64` ; tout `tfhd.base_data_offset` explicite ;
//! le `data_offset` de chaque `trun` (cible = base + `data_offset`, base = `base_data_offset`
//! explicite, sinon début du `moof`, `default-base-is-moof`) quand sa base et sa cible ne bougent
//! pas d'autant (changement dans le `moof`) ; pour chaque `sidx` de premier niveau, le
//! `referenced_size` de la référence qui couvre `a`, ou `first_offset` si `a` est entre la fin du
//! `sidx` et sa 1re référence. Les champs placés dans la plage remplacée ne sont pas touchés (les
//! lignes d'une table réécrite sont écrites telles quelles). Une taille « jusqu'à la fin » (0)
//! reste 0.
//!
//! # Tables
//!
//! Colonnes : `stts` \[`count`, `delta`\] ; `ctts` \[`count`, `offset`\] ; `stss` \[`sample`\] ;
//! `stsc` \[`first_chunk`, `per_chunk`, `entry`\] ; `stsz` \[`size`\] (taille commune nulle
//! seulement) ; `stco`/`co64` \[`offset`\] ; `elst` \[`duration`, `media_time`, `rate`\] (`rate` :
//! partie entière, la fraction est gardée par `Entry`, nulle dans `Table`) ; `trun` [`duration`,
//! `size`, `flags`, `cts`] (celles présentes d'après ses drapeaux) ; `sidx` [`size`, `duration`,
//! `sap`] (`sap` : `starts_with_SAP` ; `Entry` garde `reference_type`, `SAP_type` et
//! `SAP_delta_time`, `Table` écrit `reference_type` 0 et `SAP_type` 1 pour un `sap` à 1).

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    reason = "champs de boîtes de largeur fixe : valeurs bornées par la largeur lue, ou vérifiées \
              avant écriture (`write_loc`)"
)]
#![allow(
    clippy::many_single_char_names,
    clippy::match_same_arms,
    reason = "table des champs des normes : un bras par (boîte, champ), noms courts des normes"
)]

use std::fmt;
use std::fmt::Write as _;

use crate::bmff::{FourCc, child_skip, read_head};

/// Boîte désignée par son chemin : « moov/trak\[1\]/mdia/mdhd », « moof\[2\]/traf/tfhd », « emsg\[0\] »
/// (rang parmi les sœurs de même type, 0 par défaut ; forme de `ma_bmff::BoxPath`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoxSel(pub Vec<(FourCc, u32)>);

impl BoxSel {
    /// Chemin lu dans `s` : types de quatre octets séparés par « / », rang facultatif entre
    /// crochets.
    ///
    /// # Errors
    /// [`BoxEditError::BadSelector`] : chemin vide, segment vide, type qui n'a pas quatre
    /// octets, rang illisible.
    pub fn parse(s: &str) -> Result<BoxSel, BoxEditError> {
        let bad = || BoxEditError::BadSelector(s.to_owned());
        if s.is_empty() {
            return Err(bad());
        }
        let mut out = Vec::new();
        for seg in s.split('/') {
            let (name, rank) = match seg.find('[') {
                Some(open) => {
                    let rank = seg[open + 1..].strip_suffix(']').ok_or_else(bad)?;
                    (&seg[..open], rank.parse::<u32>().map_err(|_| bad())?)
                }
                None => (seg, 0),
            };
            let kind: FourCc = name.as_bytes().try_into().map_err(|_| bad())?;
            out.push((kind, rank));
        }
        Ok(BoxSel(out))
    }
}

fn fourcc_text(k: FourCc) -> String {
    let mut s = String::new();
    for b in k {
        if (0x20..0x7f).contains(&b) {
            s.push(char::from(b));
        } else {
            let _ = write!(s, "\\x{b:02x}");
        }
    }
    s
}

impl fmt::Display for BoxSel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, (k, rank)) in self.0.iter().enumerate() {
            if i > 0 {
                f.write_str("/")?;
            }
            f.write_str(&fourcc_text(*k))?;
            if *rank > 0 {
                write!(f, "[{rank}]")?;
            }
        }
        Ok(())
    }
}

/// Modification d'un fichier ISO BMFF. `BoxEdit`, pas `Edit` : `ma_bmff::Edit` (entrée d'`elst`)
/// est déjà importé par les tests de `ma-open`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoxEdit {
    /// Champ nommé d'une boîte connue (table `FIELDS`), corps réécrit en place (même taille).
    Set {
        at: BoxSel,
        field: String,
        value: i64,
    },
    /// Une cellule d'une table (`stts`, `ctts`, `stss`, `stsc`, `stsz`, `stco`, `co64`, `elst`,
    /// `trun`, `sidx`), entrée à partir de 0.
    Entry {
        at: BoxSel,
        entry: u32,
        column: String,
        value: i64,
    },
    /// Table réécrite entière (compte compris), taille de la boîte corrigée.
    Table {
        at: BoxSel,
        rows: Vec<Vec<i64>>,
    },
    Remove {
        at: BoxSel,
    },
    /// Copie juste après l'original.
    Duplicate {
        at: BoxSel,
    },
    /// Boîte(s) `bytes` insérée(s) juste après `after` (fille de `parent`), sinon à la fin de
    /// `parent` ; `parent` `None` : haut niveau (fin du fichier sans `after`).
    Insert {
        parent: Option<BoxSel>,
        after: Option<BoxSel>,
        bytes: Vec<u8>,
    },
    /// Octets bruts du corps à l'offset `offset` (même taille).
    Bytes {
        at: BoxSel,
        offset: u32,
        bytes: Vec<u8>,
    },
    /// Fautes de structure : aucune correction.
    SetSize {
        at: BoxSel,
        size: u64,
    },
    Truncate {
        len: u64,
    },
    /// Concatène les boîtes de haut niveau d'un autre fichier (ex. fragment suivant d'une
    /// variante).
    Append {
        bytes: Vec<u8>,
    },
}

/// Erreur d'une modification (chemins en texte, forme de [`BoxSel`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoxEditError {
    BadSelector(String),
    NoSuchBox(String),
    UnknownField { kind: FourCc, field: String },
    EntryOutOfRange { at: String, entry: u32 },
    ValueOutOfRange { field: String, value: i64 },
    Unsupported(String),
}

impl fmt::Display for BoxEditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BoxEditError::BadSelector(s) => write!(f, "chemin de boîte illisible : {s}"),
            BoxEditError::NoSuchBox(s) => write!(f, "pas de boîte {s}"),
            BoxEditError::UnknownField { kind, field } => {
                write!(f, "{} : champ {field} inconnu", fourcc_text(*kind))
            }
            BoxEditError::EntryOutOfRange { at, entry } => {
                write!(f, "{at} : entrée {entry} absente")
            }
            BoxEditError::ValueOutOfRange { field, value } => {
                write!(f, "{field} : valeur {value} hors plage")
            }
            BoxEditError::Unsupported(s) => write!(f, "non pris en charge : {s}"),
        }
    }
}

impl std::error::Error for BoxEditError {}

// ---------------------------------------------------------------------------------------------
// Arbre
// ---------------------------------------------------------------------------------------------

/// Boîte lue : offset, longueur d'en-tête, taille, type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Node {
    at: usize,
    hdr: usize,
    size: usize,
    kind: FourCc,
}

impl Node {
    fn body(&self) -> usize {
        self.at + self.hdr
    }
    fn end(&self) -> usize {
        self.at + self.size
    }
}

fn nodes_in(b: &[u8], start: usize, end: usize) -> Vec<Node> {
    let mut out = Vec::new();
    let mut at = start;
    while let Some((kind, hdr, size)) = read_head(b, at, end) {
        out.push(Node {
            at,
            hdr,
            size,
            kind,
        });
        at += size;
    }
    out
}

/// Filles d'un conteneur connu ; `None` pour une feuille.
fn children(b: &[u8], n: &Node) -> Option<Vec<Node>> {
    let skip = child_skip(b, n.body(), n.kind)?;
    let start = n.body() + skip;
    (start <= n.end()).then(|| nodes_in(b, start, n.end()))
}

/// Boîtes du chemin `sel`, du premier niveau à la boîte désignée.
fn resolve(b: &[u8], sel: &BoxSel) -> Result<Vec<Node>, BoxEditError> {
    let missing = || BoxEditError::NoSuchBox(sel.to_string());
    let mut chain: Vec<Node> = Vec::new();
    for (kind, rank) in &sel.0 {
        let list = match chain.last() {
            None => nodes_in(b, 0, b.len()),
            Some(p) => children(b, p).ok_or_else(missing)?,
        };
        let n = list
            .into_iter()
            .filter(|n| n.kind == *kind)
            .nth(*rank as usize)
            .ok_or_else(missing)?;
        chain.push(n);
    }
    if chain.is_empty() {
        return Err(BoxEditError::BadSelector(String::new()));
    }
    Ok(chain)
}

/// Toutes les boîtes lisibles, à travers les conteneurs connus.
fn all_nodes(b: &[u8]) -> Vec<Node> {
    fn walk(b: &[u8], list: Vec<Node>, out: &mut Vec<Node>) {
        for n in list {
            out.push(n);
            if let Some(c) = children(b, &n) {
                walk(b, c, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(b, nodes_in(b, 0, b.len()), &mut out);
    out
}

fn rd(b: &[u8], at: usize, n: usize) -> Option<u64> {
    let s = b.get(at..at.checked_add(n)?)?;
    Some(s.iter().fold(0u64, |acc, x| (acc << 8) | u64::from(*x)))
}

fn wr(b: &mut [u8], at: usize, n: usize, v: u64) {
    for i in 0..n {
        b[at + i] = (v >> (8 * (n - 1 - i))) as u8;
    }
}

// ---------------------------------------------------------------------------------------------
// Champs
// ---------------------------------------------------------------------------------------------

/// Emplacement d'un champ : mot de `bytes` octets à `at`, `bits` bits à partir du bit `shift`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Loc {
    at: usize,
    bytes: usize,
    shift: u32,
    bits: u32,
    signed: bool,
}

impl Loc {
    fn uint(at: usize, bytes: usize) -> Loc {
        Loc {
            at,
            bytes,
            shift: 0,
            bits: 8 * bytes as u32,
            signed: false,
        }
    }
    fn int(at: usize, bytes: usize) -> Loc {
        Loc {
            signed: true,
            ..Loc::uint(at, bytes)
        }
    }
    fn bits(at: usize, bytes: usize, shift: u32, bits: u32) -> Loc {
        Loc {
            at,
            bytes,
            shift,
            bits,
            signed: false,
        }
    }
}

const FULL_BOXES: &[&[u8; 4]] = &[
    b"mvhd", b"tkhd", b"mdhd", b"mehd", b"elst", b"hdlr", b"stsd", b"stts", b"ctts", b"stss",
    b"stsc", b"stsz", b"stz2", b"stco", b"co64", b"mfhd", b"tfhd", b"tfdt", b"trex", b"trun",
    b"emsg", b"dref", b"url ", b"urn ", b"sidx", b"esds", b"vmhd", b"smhd", b"nmhd", b"pssh",
    b"saiz", b"saio", b"senc", b"sbgp", b"sgpd", b"cslg", b"sdtp", b"subs", b"tenc", b"schm",
    b"elng", b"meta",
];

const VISUAL: &[&[u8; 4]] = &[b"avc1", b"avc3", b"hvc1", b"hev1", b"mp4v"];

fn is_full(kind: FourCc) -> bool {
    FULL_BOXES.contains(&&kind)
}

/// Champs nommés d'un type de boîte (doc de la table `FIELDS`) : `version` et `flags` de toute
/// full box ; `mvhd` `timescale`, `duration` ; `tkhd` `track_id`, `duration`, `width`, `height`
/// (pixels entiers, écrits en 16.16) ; `mdhd` `timescale`, `duration` ; `mehd`
/// `fragment_duration` ; entrée visuelle (`avc1`, `avc3`, `hvc1`, `hev1`, `mp4v`) `width`,
/// `height` ; `avcC` `profile`, `compat`, `level` ; `hvcC` `profile_space`, `tier`, `profile`,
/// `compat`, `level` ; `pasp` `h_spacing`, `v_spacing` ; `colr` (`nclx`) `primaries`,
/// `transfer`, `matrix`, `full_range` ; `btrt` `buffer_size`, `max_bitrate`, `avg_bitrate` ;
/// `esds` `max_bitrate`, `avg_bitrate` (`DecoderConfigDescriptor` trouvé par parcours) ; `stsz`
/// `sample_size`, `sample_count` ; `mfhd` `sequence` ; `tfhd` `track_id`,
/// `default_sample_duration`, `default_sample_size`, `default_sample_flags` (présents d'après
/// les drapeaux, sinon `Unsupported`) ; `tfdt` `decode_time` ; `trex` `default_sample_flags` ;
/// `trun` `data_offset`, `first_sample_flags` (idem) ; `emsg` `timescale`, `id`, `duration`.
#[must_use]
pub fn field_names(kind: FourCc) -> &'static [&'static str] {
    match &kind {
        b"mvhd" | b"mdhd" => &["version", "flags", "timescale", "duration"],
        b"tkhd" => &[
            "version", "flags", "track_id", "duration", "width", "height",
        ],
        b"mehd" => &["version", "flags", "fragment_duration"],
        b"avcC" => &["profile", "compat", "level"],
        b"hvcC" => &["profile_space", "tier", "profile", "compat", "level"],
        b"pasp" => &["h_spacing", "v_spacing"],
        b"colr" => &["primaries", "transfer", "matrix", "full_range"],
        b"btrt" => &["buffer_size", "max_bitrate", "avg_bitrate"],
        b"esds" => &["version", "flags", "max_bitrate", "avg_bitrate"],
        b"stsz" => &["version", "flags", "sample_size", "sample_count"],
        b"mfhd" => &["version", "flags", "sequence"],
        b"tfhd" => &[
            "version",
            "flags",
            "track_id",
            "default_sample_duration",
            "default_sample_size",
            "default_sample_flags",
        ],
        b"tfdt" => &["version", "flags", "decode_time"],
        b"trex" => &["version", "flags", "default_sample_flags"],
        b"trun" => &["version", "flags", "data_offset", "first_sample_flags"],
        b"emsg" => &["version", "flags", "timescale", "id", "duration"],
        k if VISUAL.contains(&k) => &["width", "height"],
        k if is_full(*k) => &["version", "flags"],
        _ => &[],
    }
}

fn absent(n: &Node, field: &str) -> BoxEditError {
    BoxEditError::Unsupported(format!("{} : champ {field} absent", fourcc_text(n.kind)))
}

/// Offset après une chaîne terminée par 0 commençant à `p`.
fn after_cstr(b: &[u8], p: usize, end: usize) -> Option<usize> {
    let s = b.get(p..end)?;
    s.iter().position(|x| *x == 0).map(|i| p + i + 1)
}

/// En-tête de descripteur MPEG-4 à `p` : `(tag, début du corps, fin du corps)`.
fn descriptor(b: &[u8], p: usize, end: usize) -> Option<(u8, usize, usize)> {
    let tag = *b.get(p)?;
    let mut len = 0usize;
    let mut q = p + 1;
    for _ in 0..4 {
        let x = *b.get(q)?;
        q += 1;
        len = (len << 7) | usize::from(x & 0x7F);
        if x & 0x80 == 0 {
            break;
        }
    }
    let body_end = q.checked_add(len)?;
    (body_end <= end).then_some((tag, q, body_end))
}

/// Corps du `DecoderConfigDescriptor` (tag 4) d'un `esds`.
fn esds_dcd(b: &[u8], n: &Node) -> Option<usize> {
    let (tag, es, es_end) = descriptor(b, n.body() + 4, n.end())?;
    if tag != 3 {
        return None;
    }
    let flags = *b.get(es + 2)?;
    let mut q = es + 3;
    if flags & 0x80 != 0 {
        q += 2;
    }
    if flags & 0x40 != 0 {
        q += 1 + usize::from(*b.get(q)?);
    }
    if flags & 0x20 != 0 {
        q += 2;
    }
    while q < es_end {
        let (tag, body, end) = descriptor(b, q, es_end)?;
        if tag == 4 {
            return Some(body);
        }
        q = end;
    }
    None
}

fn version(b: &[u8], n: &Node) -> u8 {
    b.get(n.body()).copied().unwrap_or(0)
}

fn box_flags(b: &[u8], n: &Node) -> u32 {
    rd(b, n.body() + 1, 3).unwrap_or(0) as u32
}

/// Emplacement du champ `field` de la boîte `n`.
#[allow(clippy::too_many_lines, reason = "un bras par cas, lu d'un trait")]
fn locate(b: &[u8], n: &Node, field: &str) -> Result<Loc, BoxEditError> {
    if !field_names(n.kind).contains(&field) {
        return Err(BoxEditError::UnknownField {
            kind: n.kind,
            field: field.to_owned(),
        });
    }
    let body = n.body();
    let v1 = version(b, n) == 1;
    let fl = box_flags(b, n);
    let loc = match (&n.kind, field) {
        (_, "version") => Loc::uint(body, 1),
        (_, "flags") => Loc::bits(body, 4, 0, 24),
        (b"mvhd" | b"mdhd", "timescale") => Loc::uint(body + if v1 { 20 } else { 12 }, 4),
        (b"mvhd" | b"mdhd", "duration") => {
            if v1 {
                Loc::uint(body + 24, 8)
            } else {
                Loc::uint(body + 16, 4)
            }
        }
        (b"tkhd", "track_id") => Loc::uint(body + if v1 { 20 } else { 12 }, 4),
        (b"tkhd", "duration") => {
            if v1 {
                Loc::uint(body + 28, 8)
            } else {
                Loc::uint(body + 20, 4)
            }
        }
        (b"tkhd", "width") => Loc::bits(body + if v1 { 88 } else { 76 }, 4, 16, 16),
        (b"tkhd", "height") => Loc::bits(body + if v1 { 92 } else { 80 }, 4, 16, 16),
        (b"mehd", "fragment_duration") => Loc::uint(body + 4, if v1 { 8 } else { 4 }),
        (b"avcC", "profile") => Loc::uint(body + 1, 1),
        (b"avcC", "compat") => Loc::uint(body + 2, 1),
        (b"avcC", "level") => Loc::uint(body + 3, 1),
        (b"hvcC", "profile_space") => Loc::bits(body + 1, 1, 6, 2),
        (b"hvcC", "tier") => Loc::bits(body + 1, 1, 5, 1),
        (b"hvcC", "profile") => Loc::bits(body + 1, 1, 0, 5),
        (b"hvcC", "compat") => Loc::uint(body + 2, 4),
        (b"hvcC", "level") => Loc::uint(body + 12, 1),
        (b"pasp", "h_spacing") => Loc::uint(body, 4),
        (b"pasp", "v_spacing") => Loc::uint(body + 4, 4),
        (b"colr", f) => {
            if b.get(body..body + 4) != Some(b"nclx") {
                return Err(BoxEditError::Unsupported("colr sans nclx".to_owned()));
            }
            match f {
                "primaries" => Loc::uint(body + 4, 2),
                "transfer" => Loc::uint(body + 6, 2),
                "matrix" => Loc::uint(body + 8, 2),
                _ => Loc::bits(body + 10, 1, 7, 1),
            }
        }
        (b"btrt", "buffer_size") => Loc::uint(body, 4),
        (b"btrt", "max_bitrate") => Loc::uint(body + 4, 4),
        (b"btrt", "avg_bitrate") => Loc::uint(body + 8, 4),
        (b"esds", f) => {
            let dcd = esds_dcd(b, n).ok_or_else(|| {
                BoxEditError::Unsupported("esds sans DecoderConfigDescriptor".to_owned())
            })?;
            Loc::uint(dcd + if f == "max_bitrate" { 5 } else { 9 }, 4)
        }
        (b"stsz", "sample_size") => Loc::uint(body + 4, 4),
        (b"stsz", "sample_count") => Loc::uint(body + 8, 4),
        (b"mfhd", "sequence") => Loc::uint(body + 4, 4),
        (b"tfhd", "track_id") => Loc::uint(body + 4, 4),
        (b"tfhd", f) => {
            let mut p = body + 8;
            if fl & 0x01 != 0 {
                p += 8;
            }
            if fl & 0x02 != 0 {
                p += 4;
            }
            for (bit, name) in [
                (0x08, "default_sample_duration"),
                (0x10, "default_sample_size"),
                (0x20, "default_sample_flags"),
            ] {
                if name == f {
                    if fl & bit == 0 {
                        return Err(absent(n, f));
                    }
                    break;
                }
                if fl & bit != 0 {
                    p += 4;
                }
            }
            Loc::uint(p, 4)
        }
        (b"tfdt", "decode_time") => Loc::uint(body + 4, if v1 { 8 } else { 4 }),
        (b"trex", "default_sample_flags") => Loc::uint(body + 20, 4),
        (b"trun", "data_offset") => {
            if fl & 0x01 == 0 {
                return Err(absent(n, field));
            }
            Loc::int(body + 8, 4)
        }
        (b"trun", "first_sample_flags") => {
            if fl & 0x04 == 0 {
                return Err(absent(n, field));
            }
            Loc::uint(body + 8 + if fl & 0x01 != 0 { 4 } else { 0 }, 4)
        }
        (b"emsg", f) => {
            let p = if v1 {
                body + 4
            } else {
                let s = after_cstr(b, body + 4, n.end()).ok_or_else(|| absent(n, f))?;
                after_cstr(b, s, n.end()).ok_or_else(|| absent(n, f))?
            };
            match (v1, f) {
                (_, "timescale") => Loc::uint(p, 4),
                (true, "duration") => Loc::uint(p + 12, 4),
                (true, _) => Loc::uint(p + 16, 4),
                (false, "duration") => Loc::uint(p + 8, 4),
                (false, _) => Loc::uint(p + 12, 4),
            }
        }
        (k, "width") if VISUAL.contains(&k) => Loc::uint(body + 24, 2),
        (k, "height") if VISUAL.contains(&k) => Loc::uint(body + 26, 2),
        _ => return Err(absent(n, field)),
    };
    if loc.at + loc.bytes > n.end() {
        return Err(absent(n, field));
    }
    Ok(loc)
}

/// Écrit `value` à `loc` ; erreur si elle ne tient pas dans le champ.
fn write_loc(b: &mut [u8], loc: Loc, field: &str, value: i64) -> Result<(), BoxEditError> {
    let out = || BoxEditError::ValueOutOfRange {
        field: field.to_owned(),
        value,
    };
    let bits = loc.bits;
    let ok = if loc.signed {
        let lo = -(1i128 << (bits - 1));
        let hi = (1i128 << (bits - 1)) - 1;
        (lo..=hi).contains(&i128::from(value))
    } else {
        value >= 0 && (bits >= 64 || (value as u64) < (1u64 << bits))
    };
    if !ok {
        return Err(out());
    }
    let mask: u64 = if bits >= 64 {
        u64::MAX
    } else {
        (1u64 << bits) - 1
    };
    let word = rd(b, loc.at, loc.bytes).ok_or_else(out)?;
    let new = (word & !(mask << loc.shift)) | (((value as u64) & mask) << loc.shift);
    wr(b, loc.at, loc.bytes, new);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Tables
// ---------------------------------------------------------------------------------------------

/// Colonne d'une table : nom et emplacement dans l'entrée.
#[derive(Debug, Clone, Copy)]
struct Col {
    name: &'static str,
    off: usize,
    bytes: usize,
    shift: u32,
    bits: u32,
    signed: bool,
}

const fn col(name: &'static str, off: usize, bytes: usize, signed: bool) -> Col {
    Col {
        name,
        off,
        bytes,
        shift: 0,
        bits: 8 * bytes as u32,
        signed,
    }
}

/// Disposition d'une table : compte (offset dans le corps, largeur), début des entrées, taille
/// d'une entrée, colonnes présentes, colonnes connues.
struct TableLayout {
    count_at: usize,
    count_bytes: usize,
    entries_at: usize,
    entry: usize,
    cols: Vec<Col>,
    known: &'static [&'static str],
}

#[allow(clippy::too_many_lines, reason = "un bras par cas, lu d'un trait")]
fn table_layout(b: &[u8], n: &Node) -> Result<TableLayout, BoxEditError> {
    let v1 = version(b, n) == 1;
    let fl = box_flags(b, n);
    let simple = |cols: Vec<Col>, known| {
        let entry = cols.iter().map(|c| c.off + c.bytes).max().unwrap_or(0);
        TableLayout {
            count_at: 4,
            count_bytes: 4,
            entries_at: 8,
            entry,
            cols,
            known,
        }
    };
    Ok(match &n.kind {
        b"stts" => simple(
            vec![col("count", 0, 4, false), col("delta", 4, 4, false)],
            &["count", "delta"],
        ),
        b"ctts" => simple(
            vec![col("count", 0, 4, false), col("offset", 4, 4, v1)],
            &["count", "offset"],
        ),
        b"stss" => simple(vec![col("sample", 0, 4, false)], &["sample"]),
        b"stsc" => simple(
            vec![
                col("first_chunk", 0, 4, false),
                col("per_chunk", 4, 4, false),
                col("entry", 8, 4, false),
            ],
            &["first_chunk", "per_chunk", "entry"],
        ),
        b"stco" => simple(vec![col("offset", 0, 4, false)], &["offset"]),
        b"co64" => simple(vec![col("offset", 0, 8, false)], &["offset"]),
        b"stsz" => {
            if rd(b, n.body() + 4, 4) != Some(0) {
                return Err(BoxEditError::Unsupported(
                    "stsz à taille commune : pas de table".to_owned(),
                ));
            }
            TableLayout {
                count_at: 8,
                count_bytes: 4,
                entries_at: 12,
                entry: 4,
                cols: vec![col("size", 0, 4, false)],
                known: &["size"],
            }
        }
        b"elst" => {
            let w = if v1 { 8 } else { 4 };
            simple(
                vec![
                    col("duration", 0, w, false),
                    col("media_time", w, w, true),
                    col("rate", 2 * w, 2, true),
                    col("rate_fraction", 2 * w + 2, 2, false),
                ],
                &["duration", "media_time", "rate"],
            )
        }
        b"trun" => {
            let mut cols = Vec::new();
            let mut off = 0;
            for (bit, name) in [
                (0x100, "duration"),
                (0x200, "size"),
                (0x400, "flags"),
                (0x800, "cts"),
            ] {
                if fl & bit != 0 {
                    cols.push(col(name, off, 4, name == "cts" && v1));
                    off += 4;
                }
            }
            let mut entries_at = 8;
            if fl & 0x01 != 0 {
                entries_at += 4;
            }
            if fl & 0x04 != 0 {
                entries_at += 4;
            }
            TableLayout {
                count_at: 4,
                count_bytes: 4,
                entries_at,
                entry: off,
                cols,
                known: &["duration", "size", "flags", "cts"],
            }
        }
        b"sidx" => {
            let head = if v1 { 32 } else { 24 };
            TableLayout {
                count_at: head - 2,
                count_bytes: 2,
                entries_at: head,
                entry: 12,
                cols: vec![
                    Col {
                        bits: 31,
                        ..col("size", 0, 4, false)
                    },
                    col("duration", 4, 4, false),
                    Col {
                        shift: 31,
                        bits: 1,
                        ..col("sap", 8, 4, false)
                    },
                ],
                known: &["size", "duration", "sap"],
            }
        }
        _ => {
            return Err(BoxEditError::Unsupported(format!(
                "{} : pas une table",
                fourcc_text(n.kind)
            )));
        }
    })
}

impl TableLayout {
    /// Colonne `name` des lignes (sans la fraction de `elst`, interne).
    fn row_cols(&self) -> Vec<Col> {
        self.cols
            .iter()
            .copied()
            .filter(|c| c.name != "rate_fraction")
            .collect()
    }

    fn find(&self, kind: FourCc, name: &str) -> Result<Col, BoxEditError> {
        if !self.known.contains(&name) {
            return Err(BoxEditError::UnknownField {
                kind,
                field: name.to_owned(),
            });
        }
        self.row_cols()
            .into_iter()
            .find(|c| c.name == name)
            .ok_or_else(|| {
                BoxEditError::Unsupported(format!("{} : colonne {name} absente", fourcc_text(kind)))
            })
    }
}

fn col_loc(c: Col, at: usize) -> Loc {
    Loc {
        at: at + c.off,
        bytes: c.bytes,
        shift: c.shift,
        bits: c.bits,
        signed: c.signed,
    }
}

// ---------------------------------------------------------------------------------------------
// Changements de taille
// ---------------------------------------------------------------------------------------------

/// Plage `[a, b)` remplacée par `new` ; `grow` : offsets des boîtes dont la taille suit.
struct Change {
    a: usize,
    b: usize,
    new: Vec<u8>,
    grow: Vec<usize>,
}

fn shifted(x: u64, c: &Change, delta: i64) -> u64 {
    if x >= c.b as u64 {
        x.wrapping_add_signed(delta)
    } else {
        x
    }
}

fn inside(p: usize, c: &Change) -> bool {
    p >= c.a && p < c.b
}

/// Applique `c` : tailles, offsets (lus dans `orig`, écrits dans `out`, mêmes coordonnées),
/// puis remplacement.
fn commit(orig: &[u8], mut out: Vec<u8>, c: Change) -> Result<Vec<u8>, BoxEditError> {
    let delta = c.new.len() as i64 - (c.b - c.a) as i64;
    let too_big = || BoxEditError::Unsupported("taille de boîte au-delà de son champ".to_owned());
    for &at in &c.grow {
        match rd(orig, at, 4) {
            Some(0) | None => {}
            Some(1) => {
                let v = rd(orig, at + 8, 8).ok_or_else(too_big)?;
                let n = v.checked_add_signed(delta).ok_or_else(too_big)?;
                wr(&mut out, at + 8, 8, n);
            }
            Some(v) => {
                let n = v.checked_add_signed(delta).ok_or_else(too_big)?;
                if n > u64::from(u32::MAX) {
                    return Err(too_big());
                }
                wr(&mut out, at, 4, n);
            }
        }
    }
    fix_offsets(orig, &mut out, &c, delta)?;
    out.splice(c.a..c.b, c.new);
    Ok(out)
}

#[allow(clippy::too_many_lines, reason = "un bras par cas, lu d'un trait")]
fn fix_offsets(orig: &[u8], out: &mut [u8], c: &Change, delta: i64) -> Result<(), BoxEditError> {
    let nodes = all_nodes(orig);
    // `stco` / `co64`.
    for n in nodes
        .iter()
        .filter(|n| matches!(&n.kind, b"stco" | b"co64"))
    {
        let w = if n.kind == *b"co64" { 8 } else { 4 };
        let count = rd(orig, n.body() + 4, 4).unwrap_or(0) as usize;
        for i in 0..count {
            let p = n.body() + 8 + w * i;
            if p + w > n.end() {
                break;
            }
            if inside(p, c) {
                continue;
            }
            let v = rd(orig, p, w).unwrap_or(0);
            let s = shifted(v, c, delta);
            if w == 4 && s > u64::from(u32::MAX) {
                return Err(BoxEditError::Unsupported(
                    "stco au-delà de 32 bits".to_owned(),
                ));
            }
            wr(out, p, w, s);
        }
    }
    // `moof` : `tfhd.base_data_offset` et `trun.data_offset`.
    for m in nodes_in(orig, 0, orig.len())
        .iter()
        .filter(|n| n.kind == *b"moof")
    {
        for traf in children(orig, m)
            .unwrap_or_default()
            .iter()
            .filter(|n| n.kind == *b"traf")
        {
            let kids = children(orig, traf).unwrap_or_default();
            let mut base = m.at as u64;
            if let Some(h) = kids.iter().find(|n| n.kind == *b"tfhd")
                && box_flags(orig, h) & 1 != 0
                && let Some(explicit) = rd(orig, h.body() + 8, 8)
            {
                base = explicit;
                if !inside(h.body() + 8, c) {
                    wr(out, h.body() + 8, 8, shifted(explicit, c, delta));
                }
            }
            for r in kids.iter().filter(|n| n.kind == *b"trun") {
                let p = r.body() + 8;
                if box_flags(orig, r) & 1 == 0 || inside(p, c) || p + 4 > r.end() {
                    continue;
                }
                let off = i64::from(rd(orig, p, 4).unwrap_or(0) as u32 as i32);
                let target = (base as i64).wrapping_add(off) as u64;
                let moved = shifted(target, c, delta) as i64
                    - shifted(base, c, delta) as i64
                    - (target as i64 - base as i64);
                if moved != 0 {
                    let v = i32::try_from(off + moved).map_err(|_| {
                        BoxEditError::Unsupported("data_offset au-delà de 32 bits".to_owned())
                    })?;
                    wr(out, p, 4, u64::from(v as u32));
                }
            }
        }
    }
    // `sidx` de premier niveau.
    for s in nodes_in(orig, 0, orig.len())
        .iter()
        .filter(|n| n.kind == *b"sidx")
    {
        if c.a >= s.at && c.a < s.end().max(s.at + 1) || inside(s.at, c) {
            continue;
        }
        let v1 = version(orig, s) == 1;
        let (fo_at, w, head) = if v1 {
            (s.body() + 20, 8, 32)
        } else {
            (s.body() + 16, 4, 24)
        };
        let Some(first) = rd(orig, fo_at, w) else {
            continue;
        };
        let end = s.end() as u64;
        let anchor = end.saturating_add(first);
        let a = c.a as u64;
        if a < end {
            continue;
        }
        if a < anchor {
            let n = first
                .checked_add_signed(delta)
                .ok_or_else(|| BoxEditError::Unsupported("first_offset négatif".to_owned()))?;
            wr(out, fo_at, w, n);
            continue;
        }
        let count = rd(orig, s.body() + head - 2, 2).unwrap_or(0) as usize;
        let mut r0 = anchor;
        for k in 0..count {
            let p = s.body() + head + 12 * k;
            let Some(word) = rd(orig, p, 4) else {
                break;
            };
            let size = word & 0x7FFF_FFFF;
            let r1 = r0 + size;
            if a >= r0 && a < r1 {
                let n = size
                    .checked_add_signed(delta)
                    .filter(|n| *n <= 0x7FFF_FFFF)
                    .ok_or_else(|| {
                        BoxEditError::Unsupported("referenced_size hors de 31 bits".to_owned())
                    })?;
                wr(out, p, 4, (word & 0x8000_0000) | n);
                break;
            }
            r0 = r1;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Application
// ---------------------------------------------------------------------------------------------

/// Boîte désignée (dernier maillon) et offsets de ses ancêtres.
fn target(b: &[u8], sel: &BoxSel) -> Result<(Node, Vec<usize>), BoxEditError> {
    let chain = resolve(b, sel)?;
    let n = *chain
        .last()
        .ok_or_else(|| BoxEditError::NoSuchBox(sel.to_string()))?;
    let ancestors = chain[..chain.len() - 1].iter().map(|x| x.at).collect();
    Ok((n, ancestors))
}

#[allow(clippy::too_many_lines, reason = "un bras par cas, lu d'un trait")]
fn apply_one(bytes: Vec<u8>, e: &BoxEdit) -> Result<Vec<u8>, BoxEditError> {
    match e {
        BoxEdit::Set { at, field, value } => {
            let (n, _) = target(&bytes, at)?;
            let loc = locate(&bytes, &n, field)?;
            let mut out = bytes;
            write_loc(&mut out, loc, field, *value)?;
            Ok(out)
        }
        BoxEdit::Entry {
            at,
            entry,
            column,
            value,
        } => {
            let (n, _) = target(&bytes, at)?;
            let t = table_layout(&bytes, &n)?;
            let c = t.find(n.kind, column)?;
            let count = rd(&bytes, n.body() + t.count_at, t.count_bytes).unwrap_or(0);
            let p = n.body() + t.entries_at + t.entry * (*entry as usize);
            if u64::from(*entry) >= count || p + t.entry > n.end() {
                return Err(BoxEditError::EntryOutOfRange {
                    at: at.to_string(),
                    entry: *entry,
                });
            }
            let mut out = bytes;
            write_loc(&mut out, col_loc(c, p), column, *value)?;
            Ok(out)
        }
        BoxEdit::Table { at, rows } => {
            let (n, mut grow) = target(&bytes, at)?;
            let t = table_layout(&bytes, &n)?;
            let cols = t.row_cols();
            let mut entries = vec![0u8; t.entry * rows.len()];
            for (i, row) in rows.iter().enumerate() {
                if row.len() != cols.len() {
                    return Err(BoxEditError::Unsupported(format!(
                        "{at} : ligne {i} de {} valeurs au lieu de {}",
                        row.len(),
                        cols.len()
                    )));
                }
                let p = t.entry * i;
                for (c, v) in cols.iter().zip(row) {
                    write_loc(&mut entries, col_loc(*c, p), c.name, *v)?;
                    if n.kind == *b"sidx" && c.name == "sap" && *v == 1 {
                        entries[p + 8] |= 0x10;
                    }
                }
            }
            let max_count = if t.count_bytes == 2 {
                0xFFFF
            } else {
                0xFFFF_FFFF
            };
            let count = rows.len() as u64;
            if count > max_count {
                return Err(BoxEditError::ValueOutOfRange {
                    field: "count".to_owned(),
                    value: count as i64,
                });
            }
            let mut out = bytes.clone();
            wr(&mut out, n.body() + t.count_at, t.count_bytes, count);
            grow.push(n.at);
            let a = n.body() + t.entries_at;
            if a > n.end() {
                return Err(BoxEditError::Unsupported(format!("{at} : en-tête tronqué")));
            }
            commit(
                &bytes,
                out,
                Change {
                    a,
                    b: n.end(),
                    new: entries,
                    grow,
                },
            )
        }
        BoxEdit::Remove { at } => {
            let (n, grow) = target(&bytes, at)?;
            let out = bytes.clone();
            commit(
                &bytes,
                out,
                Change {
                    a: n.at,
                    b: n.end(),
                    new: Vec::new(),
                    grow,
                },
            )
        }
        BoxEdit::Duplicate { at } => {
            let (n, grow) = target(&bytes, at)?;
            let copy = bytes[n.at..n.end()].to_vec();
            let out = bytes.clone();
            commit(
                &bytes,
                out,
                Change {
                    a: n.end(),
                    b: n.end(),
                    new: copy,
                    grow,
                },
            )
        }
        BoxEdit::Insert {
            parent,
            after,
            bytes: new,
        } => {
            let (pos, grow) = insert_point(&bytes, parent.as_ref(), after.as_ref())?;
            let out = bytes.clone();
            commit(
                &bytes,
                out,
                Change {
                    a: pos,
                    b: pos,
                    new: new.clone(),
                    grow,
                },
            )
        }
        BoxEdit::Bytes {
            at,
            offset,
            bytes: data,
        } => {
            let (n, _) = target(&bytes, at)?;
            let p = n.body() + *offset as usize;
            if p + data.len() > n.end() {
                return Err(BoxEditError::ValueOutOfRange {
                    field: "offset".to_owned(),
                    value: i64::from(*offset),
                });
            }
            let mut out = bytes;
            out[p..p + data.len()].copy_from_slice(data);
            Ok(out)
        }
        BoxEdit::SetSize { at, size } => {
            let (n, _) = target(&bytes, at)?;
            let mut out = bytes;
            let range = || BoxEditError::ValueOutOfRange {
                field: "size".to_owned(),
                value: i64::try_from(*size).unwrap_or(i64::MAX),
            };
            if n.hdr == 16 {
                wr(&mut out, n.at + 8, 8, *size);
            } else {
                let v = u32::try_from(*size).map_err(|_| range())?;
                wr(&mut out, n.at, 4, u64::from(v));
            }
            Ok(out)
        }
        BoxEdit::Truncate { len } => {
            let mut out = bytes;
            let l = usize::try_from(*len)
                .ok()
                .filter(|l| *l <= out.len())
                .ok_or_else(|| BoxEditError::ValueOutOfRange {
                    field: "len".to_owned(),
                    value: i64::try_from(*len).unwrap_or(i64::MAX),
                })?;
            out.truncate(l);
            Ok(out)
        }
        BoxEdit::Append { bytes: more } => {
            let mut out = bytes;
            out.extend_from_slice(more);
            Ok(out)
        }
    }
}

/// Point d'insertion et ancêtres à agrandir.
fn insert_point(
    b: &[u8],
    parent: Option<&BoxSel>,
    after: Option<&BoxSel>,
) -> Result<(usize, Vec<usize>), BoxEditError> {
    if let Some(after) = after {
        let depth = parent.map_or(0, |p| p.0.len());
        let consistent =
            after.0.len() == depth + 1 && parent.is_none_or(|p| after.0[..depth] == p.0[..]);
        if !consistent {
            return Err(BoxEditError::BadSelector(after.to_string()));
        }
        let (n, grow) = target(b, after)?;
        return Ok((n.end(), grow));
    }
    match parent {
        None => Ok((b.len(), Vec::new())),
        Some(p) => {
            let (n, mut grow) = target(b, p)?;
            if child_skip(b, n.body(), n.kind).is_none() {
                return Err(BoxEditError::Unsupported(format!("{p} : pas un conteneur")));
            }
            grow.push(n.at);
            Ok((n.end(), grow))
        }
    }
}

/// `(offset, taille)` de la boîte désignée par `sel`.
///
/// # Errors
/// [`BoxEditError::NoSuchBox`] : pas de boîte à ce chemin.
pub fn box_range(bytes: &[u8], sel: &BoxSel) -> Result<(usize, usize), BoxEditError> {
    let (n, _) = target(bytes, sel)?;
    Ok((n.at, n.size))
}

/// Init `bytes` dont l'entrée d'échantillon `sel` (`avc1`, `hvc1`) devient `encv` avec un `sinf`
/// `cenc` de KID `kid` : les octets des échantillons, eux, restent en clair.
///
/// # Errors
/// Entrée introuvable ou qui n'est pas un conteneur connu.
pub fn encrypt_entry(bytes: &[u8], sel: &BoxSel, kid: [u8; 16]) -> Result<Vec<u8>, BoxEditError> {
    fn boxed(kind: FourCc, body: &[&[u8]]) -> Vec<u8> {
        let body = body.concat();
        let size = u32::try_from(8 + body.len()).expect("petite boîte");
        [&size.to_be_bytes()[..], &kind, &body].concat()
    }
    let (at, _) = box_range(bytes, sel)?;
    let sinf = boxed(
        *b"sinf",
        &[
            &boxed(*b"frma", &[&bytes[at + 4..at + 8]]),
            &boxed(*b"schm", &[&[0; 4], b"cenc", &[0, 1, 0, 0]]),
            &boxed(
                *b"schi",
                &[&boxed(*b"tenc", &[&[0; 4], &[0, 0, 1, 8], &kid])],
            ),
        ],
    );
    let mut out = apply(
        bytes,
        &[BoxEdit::Insert {
            parent: Some(sel.clone()),
            after: None,
            bytes: sinf,
        }],
    )?;
    out[at + 4..at + 8].copy_from_slice(b"encv");
    Ok(out)
}

/// Applique les modifications dans l'ordre ; chacune relit l'arbre. Déterministe.
///
/// # Errors
/// La première modification impossible (rien n'est rendu).
pub fn apply(bytes: &[u8], edits: &[BoxEdit]) -> Result<Vec<u8>, BoxEditError> {
    let mut out = bytes.to_vec();
    for e in edits {
        out = apply_one(out, e)?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
