//! Index d'une Representation `SegmentBase` (`DASH.SEG.04`) : un seul fichier, découpé en
//! segments par les références de son `sidx` ([`read_sidx_index`]). Lu par le contrôle de fond,
//! jamais à l'ouverture ; gardé par Representation ([`DashIndexes`]).
//!
//! - **Lecture** : une requête `Range` sur `@indexRange`, qui doit commencer par une boîte `sidx`
//!   entière ([`SidxError::IndexRangeInvalid`] sinon). Sans `@indexRange`, les
//!   [`SIDX_SEARCH_BYTES`] octets qui suivent l'init (`Initialization@range` du même fichier) ou
//!   le début du fichier sont lus, et la 1re boîte `sidx` de premier niveau y est cherchée
//!   ([`SidxError::NotFound`]).
//! - **Hiérarchie** : une référence vers un `sidx` est suivie jusqu'à [`MAX_SIDX_DEPTH`] niveaux
//!   ([`SidxError::TooDeep`] au-delà) ; le `sidx` fils est lu dans les octets déjà lus, sinon par
//!   une requête (au plus [`MAX_SIDX_FETCHES`]). Les segments sont les feuilles, dans l'ordre.
//! - **Entrée hostile** : chaque octet du `sidx` est une donnée distante. Bornes vérifiées avant
//!   toute allocation (`@indexRange` et boîtes au-delà de [`MAX_SIDX_BYTES`] en tout,
//!   [`SidxError::TooLarge`]) ; arithmétique vérifiée sur les offsets, tailles et instants
//!   (débordement de `offset + referenced_size`, `reference_count` qui ne tient pas dans la
//!   boîte, référence vide, fils hors de la référence qui le désigne :
//!   [`SidxError::Malformed`]) ; au plus [`crate::ott::MAX_SEGMENTS`] segments
//!   ([`SidxError::TooManySegments`]). Aucune borne n'échoue en silence : chaque erreur a son
//!   constat ([`SidxError::finding`]).
//! - **Annulation** : `cancel` est vu avant chaque requête et dans chaque boucle ; une requête en
//!   cours s'arrête par le jeton du résolveur (celui de la session, le même en pratique).
//! - **Serveur sans `Range`** : la requête de `@indexRange` lit alors la ressource entière, au
//!   plus `ma_net::MAX_UNRANGED_BYTES` octets (au-delà, [`SidxError::TooLarge`] sans lire la
//!   suite), dont la plage est extraite : une seule requête.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use ma_bmff::Sidx;
use ma_core::{Param, Severity};
use ma_dash::{ByteRange, Finding, RepRef, SegmentBaseDecl};
use ma_io::{IoError, NetErrorKind};
use url::Url;

use crate::ott::MAX_SEGMENTS;
use crate::ott::hls::net_kind;
use crate::registry::{Location, Resolver};

/// Octets de boîtes `sidx` lus au plus pour un index (`@indexRange` et `sidx` fils).
pub const MAX_SIDX_BYTES: u64 = 4 << 20;

/// Niveaux de `sidx` au plus (celui de tête compris).
pub const MAX_SIDX_DEPTH: u32 = 4;

/// Fenêtre lue après l'init pour chercher le `sidx` sans `@indexRange`.
pub const SIDX_SEARCH_BYTES: u64 = 64 << 10;

/// Requêtes de `sidx` fils au plus (hors de `@indexRange`) : une hiérarchie hostile ne
/// multiplie pas les requêtes.
pub const MAX_SIDX_FETCHES: u32 = 64;

/// Octets lus d'un coup pour un `sidx` fils hors des octets déjà lus (gardés pour les fils
/// suivants).
const CHILD_CHUNK: u64 = 64 << 10;

/// Segment d'un fichier `SegmentBase` : une feuille du `sidx`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SidxSegment {
    /// Plage d'octets dans le fichier.
    pub range: ByteRange,
    /// Instant de début, en `timescale` du `sidx` : `earliest_presentation_time` plus les durées
    /// des références précédentes (sans `presentationTimeOffset`).
    pub start: u64,
    /// `subsegment_duration`, en `timescale`.
    pub duration: u32,
    pub starts_with_sap: bool,
    pub sap_type: u8,
}

/// Index d'une Representation `SegmentBase`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidxIndex {
    /// `Initialization@range` déclaré.
    pub init: Option<ByteRange>,
    /// `timescale` du `sidx` de tête (non nul ; celui de chaque fils est le même).
    pub timescale: u32,
    /// `earliest_presentation_time` du `sidx` de tête.
    pub earliest_pt: u64,
    /// Feuilles, dans l'ordre du fichier (au plus [`crate::ott::MAX_SEGMENTS`]).
    pub segments: Vec<SidxSegment>,
}

/// Échec de la lecture d'un index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidxError {
    /// Requête en échec (annulation : `Cancelled`).
    Net(NetErrorKind),
    /// `@indexRange` hors du fichier, ou qui ne commence pas par une boîte `sidx` entière.
    IndexRangeInvalid,
    /// Sans `@indexRange` : aucune boîte `sidx` de premier niveau dans la fenêtre lue.
    NotFound,
    /// Références incohérentes (voir le module).
    Malformed,
    /// `sidx` imbriqués au-delà de [`MAX_SIDX_DEPTH`].
    TooDeep,
    /// Borne dépassée : `MAX_SIDX_BYTES`, `MAX_SIDX_FETCHES`, ou `MAX_UNRANGED_BYTES` (serveur
    /// sans lecture partielle, fichier plus grand).
    TooLarge { limit: &'static str },
    /// Plus de [`crate::ott::MAX_SEGMENTS`] feuilles.
    TooManySegments,
}

impl SidxError {
    /// Genre d'échec de la Representation (état d'une ligne de variante) : celui de la requête,
    /// `TooLarge` pour une borne, `Protocol` pour un index incohérent.
    #[must_use]
    pub fn net_kind(&self) -> NetErrorKind {
        match self {
            SidxError::Net(k) => k.clone(),
            SidxError::TooLarge { .. } | SidxError::TooManySegments => NetErrorKind::TooLarge,
            SidxError::IndexRangeInvalid
            | SidxError::NotFound
            | SidxError::Malformed
            | SidxError::TooDeep => NetErrorKind::Protocol,
        }
    }

    /// Constat `dash-index-range-invalid` (Erreur, Adressage), situé sur la déclaration
    /// `SegmentBase` ; `None` pour un échec de requête (signalé comme tel).
    #[must_use]
    pub fn finding(&self, decl: &SegmentBaseDecl) -> Option<Finding> {
        let (reason, limit) = match self {
            SidxError::Net(_) => return None,
            SidxError::IndexRangeInvalid => ("not_sidx", "none"),
            SidxError::NotFound => ("not_found", "none"),
            SidxError::Malformed => ("malformed", "none"),
            SidxError::TooDeep => ("too_deep", "MAX_SIDX_DEPTH"),
            SidxError::TooLarge { limit } => ("too_large", *limit),
            SidxError::TooManySegments => ("too_many_segments", "MAX_SEGMENTS"),
        };
        let def = &ma_dash::messages::DASH_INDEX_RANGE_INVALID;
        let range = decl.index_range.map_or_else(
            || "none".to_owned(),
            |r| format!("{}-{}", r.start, r.end_incl),
        );
        Some(Finding {
            pos: decl.pos.clone(),
            def,
            severity: Severity::Error,
            sub_family: ma_dash::messages::sub_family(def),
            params: vec![
                ("range", Param::Text(range)),
                ("reason", Param::Text(reason.to_owned())),
                ("limit", Param::Text(limit.to_owned())),
            ],
        })
    }
}

/// Index lus, par Representation (partagés entre le contrôle de fond et l'ouverture d'une
/// Representation).
#[derive(Debug, Default)]
pub struct DashIndexes {
    inner: Mutex<HashMap<RepRef, Arc<SidxIndex>>>,
}

impl DashIndexes {
    #[must_use]
    pub fn get(&self, r: RepRef) -> Option<Arc<SidxIndex>> {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&r)
            .cloned()
    }

    pub fn insert(&self, r: RepRef, i: Arc<SidxIndex>) {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(r, i);
    }
}

/// Index du fichier `url` (URL du fichier **confinée**, `DashSegments::file`) d'une
/// Representation déclarée par `decl` (voir le module).
///
/// # Errors
/// Voir [`SidxError`] ; `Net(Cancelled)` si `cancel` est levé.
pub fn read_sidx_index(
    url: &Url,
    decl: &SegmentBaseDecl,
    resolver: &Arc<dyn Resolver>,
    cancel: &AtomicBool,
) -> Result<SidxIndex, SidxError> {
    let mut r = Reader {
        loc: Location::Url(url.clone()),
        resolver: resolver.as_ref(),
        cancel,
        main: (0, Vec::new()),
        extra: None,
        used: 0,
        fetches: 0,
    };
    let top = match decl.index_range {
        Some(range) => r.top_from_range(range)?,
        None => r.top_by_search(decl)?,
    };
    if top.timescale == 0 {
        return Err(SidxError::Malformed);
    }
    let mut segments = Vec::new();
    r.walk(&top, 1, top.earliest_pt, &mut segments)?;
    Ok(SidxIndex {
        init: decl.initialization.as_ref().and_then(|i| i.range),
        timescale: top.timescale,
        earliest_pt: top.earliest_pt,
        segments,
    })
}

/// Lecture d'un index : octets lus (`@indexRange` ou fenêtre de recherche, puis le dernier
/// morceau lu pour un fils), budget de boîtes et de requêtes.
struct Reader<'a> {
    loc: Location,
    resolver: &'a dyn Resolver,
    cancel: &'a AtomicBool,
    /// Octets de `@indexRange` (ou de la fenêtre de recherche), à partir de l'offset donné.
    main: (u64, Vec<u8>),
    /// Dernier morceau lu pour un `sidx` fils.
    extra: Option<(u64, Vec<u8>)>,
    /// Octets de boîtes `sidx` lus jusqu'ici (borne [`MAX_SIDX_BYTES`]).
    used: u64,
    fetches: u32,
}

/// Échec d'une requête, typé ; `truncated` : erreur d'une plage hors du fichier.
fn io_error(e: &IoError, truncated: SidxError) -> SidxError {
    match e {
        IoError::Truncated { .. } => truncated,
        IoError::Net {
            kind: NetErrorKind::TooLarge,
            ..
        } => SidxError::TooLarge {
            limit: "MAX_UNRANGED_BYTES",
        },
        e => SidxError::Net(net_kind(e)),
    }
}

/// En-tête de boîte en tête de `b` : (type, taille annoncée, longueur d'en-tête) ; `None` si
/// incomplet ou de taille 0 (« jusqu'à la fin », sans sens pour un index).
fn header(b: &[u8]) -> Option<([u8; 4], u64, u64)> {
    let h = b.get(..8)?;
    let kind = [h[4], h[5], h[6], h[7]];
    match u32::from_be_bytes([h[0], h[1], h[2], h[3]]) {
        0 => None,
        1 => {
            let l = b.get(8..16)?;
            let size = u64::from_be_bytes([l[0], l[1], l[2], l[3], l[4], l[5], l[6], l[7]]);
            Some((kind, size, 16))
        }
        n => Some((kind, u64::from(n), 8)),
    }
}

impl Reader<'_> {
    fn check(&self) -> Result<(), SidxError> {
        if self.cancel.load(Ordering::SeqCst) {
            Err(SidxError::Net(NetErrorKind::Cancelled))
        } else {
            Ok(())
        }
    }

    /// Boîte `sidx` de `size` octets comptée dans le budget, avant toute lecture.
    fn take(&mut self, size: u64) -> Result<(), SidxError> {
        match self.used.checked_add(size) {
            Some(u) if u <= MAX_SIDX_BYTES => {
                self.used = u;
                Ok(())
            }
            _ => Err(SidxError::TooLarge {
                limit: "MAX_SIDX_BYTES",
            }),
        }
    }

    /// `sidx` de tête : la boîte entière au début de `@indexRange`.
    fn top_from_range(&mut self, range: ByteRange) -> Result<Sidx, SidxError> {
        let len = range
            .end_incl
            .checked_sub(range.start)
            .and_then(|d| d.checked_add(1))
            .ok_or(SidxError::IndexRangeInvalid)?;
        if len > MAX_SIDX_BYTES {
            return Err(SidxError::TooLarge {
                limit: "MAX_SIDX_BYTES",
            });
        }
        let end = range
            .start
            .checked_add(len)
            .ok_or(SidxError::IndexRangeInvalid)?;
        self.check()?;
        let bytes = self
            .resolver
            .read_known(&self.loc, range.start..end, false)
            .map_err(|e| io_error(&e, SidxError::IndexRangeInvalid))?;
        self.check()?;
        if u64::try_from(bytes.len()).ok() != Some(len) {
            return Err(SidxError::IndexRangeInvalid);
        }
        let (kind, size, hlen) = header(&bytes).ok_or(SidxError::IndexRangeInvalid)?;
        if kind != *b"sidx" || size < hlen || size > len {
            return Err(SidxError::IndexRangeInvalid);
        }
        self.take(size)?;
        let s = ma_bmff::read_sidx(&bytes, range.start).ok_or(SidxError::Malformed)?;
        self.main = (range.start, bytes);
        Ok(s)
    }

    /// `sidx` de tête sans `@indexRange` : 1re boîte `sidx` de premier niveau dans les
    /// [`SIDX_SEARCH_BYTES`] octets qui suivent l'init du même fichier (ou du début).
    fn top_by_search(&mut self, decl: &SegmentBaseDecl) -> Result<Sidx, SidxError> {
        let start = match &decl.initialization {
            Some(i) if i.url.is_none() => match i.range {
                Some(r) => r.end_incl.checked_add(1).ok_or(SidxError::NotFound)?,
                None => 0,
            },
            _ => 0,
        };
        let end = start.saturating_add(SIDX_SEARCH_BYTES);
        self.check()?;
        let bytes = self
            .resolver
            .read_head(&self.loc, start..end)
            .map_err(|e| io_error(&e, SidxError::NotFound))?;
        self.check()?;
        let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        let mut at = 0u64;
        // Au plus `SIDX_SEARCH_BYTES / 8` boîtes : chacune avance d'au moins 8 octets.
        loop {
            self.check()?;
            let i = usize::try_from(at).map_err(|_| SidxError::NotFound)?;
            let (kind, size, hlen) = bytes.get(i..).and_then(header).ok_or(SidxError::NotFound)?;
            if size < hlen {
                return Err(SidxError::NotFound);
            }
            let offset = start.checked_add(at).ok_or(SidxError::NotFound)?;
            if kind == *b"sidx" {
                if size > MAX_SIDX_BYTES {
                    return Err(SidxError::TooLarge {
                        limit: "MAX_SIDX_BYTES",
                    });
                }
                self.take(size)?;
                let box_end = at.checked_add(size).ok_or(SidxError::Malformed)?;
                let s = if box_end <= len {
                    let j = usize::try_from(box_end).map_err(|_| SidxError::Malformed)?;
                    ma_bmff::read_sidx(&bytes[i..j], offset)
                } else {
                    // Boîte qui déborde de la fenêtre : lue entière, bornée ci-dessus.
                    let b = self.fetch(offset, size, SidxError::Malformed)?;
                    ma_bmff::read_sidx(&b, offset)
                };
                let s = s.ok_or(SidxError::Malformed)?;
                self.main = (start, bytes);
                return Ok(s);
            }
            at = at.checked_add(size).ok_or(SidxError::NotFound)?;
            if at >= len {
                return Err(SidxError::NotFound);
            }
        }
    }

    /// Lit `len` octets à `offset` par une requête comptée ([`MAX_SIDX_FETCHES`]).
    fn fetch(&mut self, offset: u64, len: u64, truncated: SidxError) -> Result<Vec<u8>, SidxError> {
        if self.fetches >= MAX_SIDX_FETCHES {
            return Err(SidxError::TooLarge {
                limit: "MAX_SIDX_FETCHES",
            });
        }
        self.fetches += 1;
        let end = offset.checked_add(len).ok_or(SidxError::Malformed)?;
        self.check()?;
        let b = self
            .resolver
            .read_known(&self.loc, offset..end, false)
            .map_err(|e| io_error(&e, truncated.clone()))?;
        self.check()?;
        if u64::try_from(b.len()).ok() != Some(len) {
            return Err(truncated);
        }
        Ok(b)
    }

    /// Octets `offset..offset + len` s'ils sont déjà lus.
    fn cached(&self, offset: u64, len: u64) -> Option<&[u8]> {
        let end = offset.checked_add(len)?;
        [Some(&self.main), self.extra.as_ref()]
            .into_iter()
            .flatten()
            .find_map(|(at, b)| {
                let b_end = at.checked_add(u64::try_from(b.len()).ok()?)?;
                if offset < *at || end > b_end {
                    return None;
                }
                let i = usize::try_from(offset - at).ok()?;
                let j = usize::try_from(end - at).ok()?;
                b.get(i..j)
            })
    }

    /// `sidx` fils qui commence la référence `offset..limit` et y tient entier.
    fn child(&mut self, offset: u64, limit: u64) -> Result<Sidx, SidxError> {
        let room = limit - offset;
        let head_len = room.min(16);
        if self.cached(offset, head_len).is_none() {
            // Un morceau qui contient en principe le fils entier (et peut-être les suivants).
            let len = room.min(CHILD_CHUNK);
            let b = self.fetch(offset, len, SidxError::Malformed)?;
            self.extra = Some((offset, b));
        }
        let head = self
            .cached(offset, head_len)
            .ok_or(SidxError::Malformed)?
            .to_vec();
        let (kind, size, hlen) = header(&head).ok_or(SidxError::Malformed)?;
        if kind != *b"sidx" || size < hlen || size > room {
            return Err(SidxError::Malformed);
        }
        self.take(size)?;
        let bytes = match self.cached(offset, size) {
            Some(b) => b.to_vec(),
            None => self.fetch(offset, size, SidxError::Malformed)?,
        };
        ma_bmff::read_sidx(&bytes, offset).ok_or(SidxError::Malformed)
    }

    /// Feuilles de `s` (au niveau `depth`, à partir de l'instant `t`), ajoutées à `out`. Les
    /// références d'un fils partent de sa propre fin (`first_offset`) : ses feuilles peuvent
    /// suivre d'autres `sidx` (index rangés en tête), seule sa boîte doit tenir dans la
    /// référence qui le désigne.
    fn walk(
        &mut self,
        s: &Sidx,
        depth: u32,
        mut t: u64,
        out: &mut Vec<SidxSegment>,
    ) -> Result<(), SidxError> {
        let mut off = s
            .end
            .checked_add(s.first_offset)
            .ok_or(SidxError::Malformed)?;
        for r in &s.refs {
            self.check()?;
            if r.size == 0 {
                return Err(SidxError::Malformed);
            }
            let end = off
                .checked_add(u64::from(r.size))
                .ok_or(SidxError::Malformed)?;
            if r.is_sidx {
                if depth >= MAX_SIDX_DEPTH {
                    return Err(SidxError::TooDeep);
                }
                let child = self.child(off, end)?;
                if child.timescale != s.timescale {
                    return Err(SidxError::Malformed);
                }
                self.walk(&child, depth + 1, t, out)?;
            } else {
                if out.len() >= MAX_SEGMENTS as usize {
                    return Err(SidxError::TooManySegments);
                }
                out.push(SidxSegment {
                    range: ByteRange {
                        start: off,
                        end_incl: end - 1,
                    },
                    start: t,
                    duration: r.duration,
                    starts_with_sap: r.starts_with_sap,
                    sap_type: r.sap_type,
                });
            }
            t = t
                .checked_add(u64::from(r.duration))
                .ok_or(SidxError::Malformed)?;
            off = end;
        }
        Ok(())
    }
}

// Tailles de test bornées par construction.
#[cfg(test)]
#[allow(clippy::cast_possible_truncation)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use ma_dash::{Pos, UrlRange};
    use ma_io::Source;

    use super::*;

    /// Fichier en mémoire ; compte les requêtes.
    #[derive(Default)]
    struct Mem {
        data: Vec<u8>,
        calls: AtomicUsize,
    }

    impl Resolver for Mem {
        fn open(&self, _: &Location) -> Result<Source, IoError> {
            Err(IoError::InvalidData("mem"))
        }

        fn read_known(
            &self,
            _: &Location,
            range: std::ops::Range<u64>,
            _: bool,
        ) -> Result<Vec<u8>, IoError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let (s, e) = (range.start as usize, range.end as usize);
            self.data
                .get(s..e)
                .map(<[u8]>::to_vec)
                .ok_or(IoError::Truncated {
                    expected_len: range.end,
                    actual_len: self.data.len() as u64,
                })
        }

        fn read_head(&self, _: &Location, range: std::ops::Range<u64>) -> Result<Vec<u8>, IoError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let len = self.data.len();
            let s = (range.start as usize).min(len);
            let e = (range.end as usize).min(len);
            Ok(self.data[s..e].to_vec())
        }
    }

    /// Référence : (vers un `sidx`, taille, durée).
    type Ref = (bool, u32, u32);

    /// `sidx` version 1 ; `pad` octets ajoutés après les références (boîte plus grande).
    fn sidx(timescale: u32, first_offset: u64, refs: &[Ref], count: u16, pad: usize) -> Vec<u8> {
        let mut body = vec![1, 0, 0, 0];
        body.extend(1u32.to_be_bytes());
        body.extend(timescale.to_be_bytes());
        body.extend(0u64.to_be_bytes());
        body.extend(first_offset.to_be_bytes());
        body.extend([0, 0]);
        body.extend(count.to_be_bytes());
        for &(is_sidx, size, duration) in refs {
            body.extend((u32::from(is_sidx) << 31 | size).to_be_bytes());
            body.extend(duration.to_be_bytes());
            body.extend(0x9000_0000u32.to_be_bytes());
        }
        body.resize(body.len() + pad, 0);
        let mut b = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        b.extend(b"sidx");
        b.extend(body);
        b
    }

    fn full(timescale: u32, refs: &[Ref]) -> Vec<u8> {
        sidx(timescale, 0, refs, refs.len() as u16, 0)
    }

    fn decl(range: Option<(u64, u64)>) -> SegmentBaseDecl {
        SegmentBaseDecl {
            pos: Pos::default(),
            timescale: None,
            presentation_time_offset: None,
            index_range: range.map(|(start, end_incl)| ByteRange { start, end_incl }),
            index_range_exact: false,
            initialization: None,
        }
    }

    /// Index de `data` dont le `sidx` de tête fait `top` octets au début ; requêtes comptées.
    fn read(data: Vec<u8>, top: usize) -> (Result<SidxIndex, SidxError>, usize) {
        let mem = Arc::new(Mem {
            data,
            calls: AtomicUsize::new(0),
        });
        let r: Arc<dyn Resolver> = mem.clone();
        let url = Url::parse("http://h/f.mp4").unwrap();
        let d = decl(Some((0, top as u64 - 1)));
        let out = read_sidx_index(&url, &d, &r, &AtomicBool::new(false));
        (out, mem.calls.load(Ordering::SeqCst))
    }

    #[test]
    fn index_range_bounds_checked_before_reading() {
        let r: Arc<dyn Resolver> = Arc::new(Mem::default());
        let url = Url::parse("http://h/f.mp4").unwrap();
        let no = AtomicBool::new(false);
        // Plage au-delà de `MAX_SIDX_BYTES`, et dont la longueur déborde : aucune requête.
        let big = decl(Some((0, MAX_SIDX_BYTES)));
        assert_eq!(
            read_sidx_index(&url, &big, &r, &no),
            Err(SidxError::TooLarge {
                limit: "MAX_SIDX_BYTES"
            })
        );
        let over = decl(Some((0, u64::MAX)));
        assert_eq!(
            read_sidx_index(&url, &over, &r, &no),
            Err(SidxError::IndexRangeInvalid)
        );
        let past = decl(Some((u64::MAX - 1, u64::MAX)));
        assert_eq!(
            read_sidx_index(&url, &past, &r, &no),
            Err(SidxError::IndexRangeInvalid)
        );
        // Annulation avant toute requête.
        let mem = Arc::new(Mem::default());
        let r: Arc<dyn Resolver> = mem.clone();
        assert_eq!(
            read_sidx_index(&url, &decl(Some((0, 99))), &r, &AtomicBool::new(true)),
            Err(SidxError::Net(NetErrorKind::Cancelled))
        );
        assert_eq!(mem.calls.load(Ordering::SeqCst), 0);
        // Plage hors du fichier.
        assert_eq!(read(vec![0; 10], 20).0, Err(SidxError::IndexRangeInvalid));
    }

    #[test]
    fn hostile_references_are_malformed() {
        let malformed = |data: Vec<u8>, top: usize| {
            assert_eq!(read(data, top).0, Err(SidxError::Malformed));
        };
        // `reference_count` qui ne tient pas dans la boîte.
        let b = sidx(90, 0, &[(false, 10, 1)], 2, 0);
        malformed(b.clone(), b.len());
        // `first_offset` qui fait déborder l'ancre, puis `offset + referenced_size`.
        let b = sidx(90, u64::MAX - 10, &[(false, 10, 1)], 1, 0);
        malformed(b.clone(), b.len());
        let b = sidx(90, u64::MAX - 200, &[(false, 0x7FFF_FFFF, 1)], 1, 0);
        malformed(b.clone(), b.len());
        // Référence vide ; `timescale` nul ; somme des durées qui déborde.
        let b = full(90, &[(false, 0, 1)]);
        malformed(b.clone(), b.len());
        let b = full(0, &[(false, 10, 1)]);
        malformed(b.clone(), b.len());
        let mut b = full(90, &[(false, 10, 1), (false, 10, 1)]);
        b[20..28].copy_from_slice(&(u64::MAX - 1).to_be_bytes());
        malformed(b.clone(), b.len());
        // Référence vers un `sidx` qui ne tombe pas sur un `sidx`.
        let mut b = full(90, &[(true, 100, 1)]);
        let top = b.len();
        b.extend(vec![0; 100]);
        malformed(b, top);
        // Fils plus grand que sa référence ; fils d'un autre `timescale`.
        let child = full(90, &[(false, 10, 1)]);
        for (refs_size, ts, leaf) in [
            (child.len() as u32 - 1, 90, 10),
            (child.len() as u32 + 10, 45, 10),
        ] {
            let mut b = full(90, &[(true, refs_size, 1)]);
            let top = b.len();
            b.extend(full(ts, &[(false, leaf, 1)]));
            b.extend(vec![0; 64]);
            malformed(b, top);
        }
    }

    #[test]
    fn depth_is_bounded() {
        // Chaîne de `sidx` : chacun référence le suivant, qui le suit.
        let chain = |levels: usize| {
            let mut tail = full(90, &[(false, 10, 1)]);
            tail.extend([0; 10]);
            for _ in 1..levels {
                let mut b = full(90, &[(true, tail.len() as u32, 1)]);
                b.extend(tail);
                tail = b;
            }
            let top = full(90, &[(true, 1, 1)]).len();
            (tail, top)
        };
        let (b, top) = chain(MAX_SIDX_DEPTH as usize);
        let idx = read(b, top).0.unwrap();
        assert_eq!(idx.segments.len(), 1);
        let (b, top) = chain(MAX_SIDX_DEPTH as usize + 1);
        assert_eq!(read(b, top).0, Err(SidxError::TooDeep));
    }

    #[test]
    fn segment_count_is_bounded() {
        // 4 fils de 65 535 feuilles d'un octet : plus de `MAX_SEGMENTS`.
        let leaves: Vec<Ref> = vec![(false, 1, 1); 65_535];
        let mut child = full(90, &leaves);
        child.extend(vec![0; 65_535]);
        let top = full(90, &[(true, child.len() as u32, 1); 4]);
        let n = top.len();
        let mut b = top;
        for _ in 0..4 {
            b.extend(&child);
        }
        assert_eq!(read(b, n).0, Err(SidxError::TooManySegments));
    }

    #[test]
    fn bytes_and_fetches_are_bounded() {
        // Fils d'un Mio chacun (octets de bourrage dans la boîte) : budget d'octets dépassé.
        let child = sidx(90, 0, &[(false, 10, 1)], 1, 1 << 20);
        let mut unit = child.clone();
        unit.extend([0; 10]);
        let top = full(90, &[(true, unit.len() as u32, 1); 5]);
        let n = top.len();
        let mut b = top;
        for _ in 0..5 {
            b.extend(&unit);
        }
        assert_eq!(
            read(b, n).0,
            Err(SidxError::TooLarge {
                limit: "MAX_SIDX_BYTES"
            })
        );
        // Fils éloignés (au-delà d'un morceau lu) : une requête chacun, au plus
        // `MAX_SIDX_FETCHES`.
        let gap = CHILD_CHUNK as usize;
        let mut unit = full(90, &[(false, gap as u32, 1)]);
        unit.extend(vec![0; gap]);
        let count = MAX_SIDX_FETCHES as usize;
        let ok = |k: usize| {
            let top = full(90, &vec![(true, unit.len() as u32, 1); k]);
            let n = top.len();
            let mut b = top;
            for _ in 0..k {
                b.extend(&unit);
            }
            read(b, n)
        };
        let (idx, calls) = ok(count);
        assert_eq!(idx.unwrap().segments.len(), count);
        assert_eq!(calls, count + 1);
        assert_eq!(
            ok(count + 1).0,
            Err(SidxError::TooLarge {
                limit: "MAX_SIDX_FETCHES"
            })
        );
    }

    /// Index rangés en tête (fils à la suite du `sidx` de tête, dans `@indexRange`, données
    /// après eux) : une seule requête, feuilles dans l'ordre des fils.
    #[test]
    fn children_inside_index_range_need_no_request() {
        // c1 saute c2 pour atteindre sa feuille ; c2 saute la feuille de c1.
        let c2 = sidx(90, 10, &[(false, 20, 4)], 1, 0);
        let c1 = sidx(90, c2.len() as u64, &[(false, 10, 3)], 1, 0);
        let top = full(
            90,
            &[(true, c1.len() as u32, 3), (true, c2.len() as u32, 4)],
        );
        let mut b = top.clone();
        b.extend(&c1);
        b.extend(&c2);
        let data = b.len() as u64;
        b.extend(vec![0; 30]);
        let index_end = data as usize;
        let mem = Arc::new(Mem {
            data: b,
            calls: AtomicUsize::new(0),
        });
        let r: Arc<dyn Resolver> = mem.clone();
        let url = Url::parse("http://h/f.mp4").unwrap();
        let d = decl(Some((0, index_end as u64 - 1)));
        let idx = read_sidx_index(&url, &d, &r, &AtomicBool::new(false)).unwrap();
        let got: Vec<_> = idx
            .segments
            .iter()
            .map(|s| (s.range.start, s.range.end_incl, s.start, s.duration))
            .collect();
        assert_eq!(got, [(data, data + 9, 0, 3), (data + 10, data + 29, 3, 4)]);
        assert_eq!(mem.calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn search_window_after_init() {
        let mut file = vec![0, 0, 0, 16];
        file.extend(b"free");
        file.extend([0; 8]);
        let s = full(90, &[(false, 10, 1)]);
        file.extend(&s);
        file.extend([0; 10]);
        let mem = Arc::new(Mem {
            data: file,
            calls: AtomicUsize::new(0),
        });
        let r: Arc<dyn Resolver> = mem.clone();
        let url = Url::parse("http://h/f.mp4").unwrap();
        let mut d = decl(None);
        let idx = read_sidx_index(&url, &d, &r, &AtomicBool::new(false)).unwrap();
        assert_eq!(idx.segments[0].range.start, 16 + s.len() as u64);
        // Init d'un autre fichier : recherche depuis le début du fichier.
        d.initialization = Some(UrlRange {
            url: Some("init.mp4".to_owned()),
            range: Some(ByteRange {
                start: 0,
                end_incl: 1000,
            }),
        });
        let again = read_sidx_index(&url, &d, &r, &AtomicBool::new(false)).unwrap();
        assert_eq!(again.segments, idx.segments);
        // Init du même fichier : recherche après lui (ici au-delà du fichier).
        d.initialization.as_mut().unwrap().url = None;
        assert_eq!(
            read_sidx_index(&url, &d, &r, &AtomicBool::new(false)),
            Err(SidxError::NotFound)
        );
    }
}
