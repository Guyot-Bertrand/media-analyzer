//! Table d'images compacte gardée en mémoire (spec M2b §10.1) et détail non encore validé.
//!
//! Stockage en colonnes par blocs de [`BLOCK`] entrées (aucune réallocation d'un grand `Vec`) :
//! - par entrée, en ordre de décodage : `pts: i64`, `pres_delta: i16` (`pres_idx − decode_idx`),
//!   `tag: u8` (type d'image sur 2 bits, RAP sur 3 bits, image de tête ou début perdu sur 2 bits,
//!   point de reprise approché sur 1 bit) ;
//! - par rang de présentation : `dec_delta: i16` (`decode_idx − pres_idx`).
//!
//! Un écart hors de `i16` et le `pres_span` d'un `Recovery` vont dans des `BTreeMap` creuses.
//! Soit 13 octets par image, plus la marge du dernier bloc (au plus 1/8 de sa taille).
//!
//! Le détail (ligne de `row_len` octets) d'une image publiée reste en mémoire (« traîne ») tant
//! que l'appelant ne sait pas qu'il est validé en base : la navigation n'attend jamais l'écrivain.

use std::collections::{BTreeMap, VecDeque};

use ma_core::{FrameEntry, Leading, PictureType, RapKind};

use crate::error::StoreError;

/// Entrées par bloc.
pub const BLOCK: usize = 1 << 16;
/// Croissance minimale d'une colonne du dernier bloc.
const MIN_GROW: usize = 1024;
/// Écart stocké dans la carte creuse.
const FAR: i16 = i16::MIN;
/// Majoration de la place d'une entrée de `BTreeMap<u32, u32>` (nœuds compris).
const SPARSE_ENTRY_BYTES: usize = 32;

/// Origine du détail d'une image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Detail {
    /// Pas encore validé : copie de la ligne gardée en mémoire.
    Tail(Vec<u8>),
    /// Validé : le lire par [`crate::Store::frame_row`], hors du verrou de l'appelant.
    Stored,
    /// Image non publiée.
    Absent,
}

#[derive(Debug, Default)]
struct DecodeBlock {
    pts: Vec<i64>,
    pres_delta: Vec<i16>,
    tag: Vec<u8>,
}

/// Table compacte d'une piste vidéo (ordre de décodage et de présentation, PTS de l'index, RAP)
/// et détail non encore validé.
#[derive(Debug)]
pub struct FrameIndex {
    track: u32,
    row_len: usize,
    decode: Vec<DecodeBlock>,
    len: u32,
    pres: Vec<Vec<i16>>,
    pres_len: u32,
    /// `decode_idx` → `pres_idx` quand l'écart sort de `i16`.
    pres_far: BTreeMap<u32, u32>,
    /// `pres_idx` → `decode_idx` quand l'écart sort de `i16`.
    dec_far: BTreeMap<u32, u32>,
    /// `decode_idx` → `pres_span` des `Recovery` (absent : 0).
    spans: BTreeMap<u32, u32>,
    /// Lignes `[tail_first, len)`, `row_len` octets chacune.
    tail: VecDeque<u8>,
    tail_first: u32,
}

/// Place une ligne de plus dans `v` (dernier bloc) : croissance d'un huitième, bornée au bloc.
fn reserve_one<T>(v: &mut Vec<T>) {
    if v.len() == v.capacity() {
        let cap = v.capacity();
        v.reserve_exact((cap / 8).max(MIN_GROW).min(BLOCK - cap).max(1));
    }
}

fn split(idx: u32) -> (usize, usize) {
    let i = idx as usize;
    (i / BLOCK, i % BLOCK)
}

/// Écart `to − from` sur `i16`, ou [`FAR`] (la valeur va alors dans la carte creuse).
fn delta(from: u32, to: u32) -> Option<i16> {
    i16::try_from(i64::from(to) - i64::from(from))
        .ok()
        .filter(|&d| d != FAR)
}

fn apply(from: u32, d: i16) -> Option<u32> {
    from.checked_add_signed(i32::from(d))
}

/// Bit de l'étiquette d'un point de reprise approché (`exact` faux).
const APPROX: u8 = 0x80;

/// Valeur des deux bits de l'image de tête d'une entrée au début perdu : elle n'est pas dite image
/// de tête (relue [`Leading::None`]).
const LOST: u8 = 3;

fn tag_of(e: &FrameEntry) -> u8 {
    let picture = match e.picture {
        PictureType::I => 0,
        PictureType::P => 1,
        PictureType::B => 2,
        PictureType::Unknown => 3,
    };
    let rap = match e.rap {
        RapKind::None => 0,
        RapKind::Idr => 1,
        RapKind::Cra => 2,
        RapKind::Bla => 3,
        RapKind::Recovery {
            broken_link: false, ..
        } => 4,
        RapKind::Recovery {
            broken_link: true, ..
        } => 7,
        RapKind::Intra { closed_gop: false } => 5,
        RapKind::Intra { closed_gop: true } => 6,
    };
    let leading = match e.leading {
        _ if e.start_lost => LOST,
        Leading::None => 0,
        Leading::Skippable => 1,
        Leading::Decodable => 2,
    };
    let approx = matches!(e.rap, RapKind::Recovery { exact: false, .. });
    picture | (rap << 2) | (leading << 5) | if approx { APPROX } else { 0 }
}

impl FrameIndex {
    /// Table vide de la piste `track`, dont chaque ligne de détail fait `row_len` octets.
    #[must_use]
    pub fn new(track: u32, row_len: usize) -> FrameIndex {
        FrameIndex {
            track,
            row_len,
            decode: Vec::new(),
            len: 0,
            pres: Vec::new(),
            pres_len: 0,
            pres_far: BTreeMap::new(),
            dec_far: BTreeMap::new(),
            spans: BTreeMap::new(),
            tail: VecDeque::new(),
            tail_first: 0,
        }
    }

    #[must_use]
    pub fn track(&self) -> u32 {
        self.track
    }

    #[must_use]
    pub fn row_len(&self) -> usize {
        self.row_len
    }

    /// Entrées suivantes en ordre de décodage (`decode_idx = published() + i` ; le champ
    /// `decode_idx` des entrées n'est pas lu), `by_pres` : `decode_idx` des rangs de présentation
    /// suivants, `rows` : leurs détails (`row_len` octets chacun), `committed` :
    /// `Store::committed_frames(track)` au moment de l'appel (le détail validé quitte la mémoire).
    ///
    /// # Errors
    /// Rien n'est ajouté si `rows.len() != entries.len() × row_len` (`BadRowLength`), ou si les
    /// rangs dépasseraient `u32::MAX` (`FrameIndexOverflow`).
    pub fn push(
        &mut self,
        entries: &[FrameEntry],
        by_pres: &[u32],
        rows: &[u8],
        committed: u32,
    ) -> Result<(), StoreError> {
        if Some(rows.len()) != entries.len().checked_mul(self.row_len) {
            return Err(StoreError::BadRowLength {
                len: rows.len(),
                row_len: self.row_len,
            });
        }
        let fits = |len: u32, n: usize| u32::try_from(n).ok().and_then(|n| len.checked_add(n));
        if fits(self.len, entries.len()).is_none() || fits(self.pres_len, by_pres.len()).is_none() {
            return Err(StoreError::FrameIndexOverflow);
        }
        for e in entries {
            self.push_entry(e);
        }
        for &d in by_pres {
            self.push_pres(d);
        }
        self.tail.extend(rows);
        self.release_committed(committed);
        Ok(())
    }

    /// Ajoute une entrée (la place sous `u32::MAX` est vérifiée par `push`).
    fn push_entry(&mut self, e: &FrameEntry) {
        let d = self.len;
        let (b, _) = split(d);
        if b == self.decode.len() {
            self.decode.push(DecodeBlock::default());
        }
        let blk = &mut self.decode[b];
        reserve_one(&mut blk.pts);
        reserve_one(&mut blk.pres_delta);
        reserve_one(&mut blk.tag);
        blk.pts.push(e.pts);
        blk.pres_delta.push(delta(d, e.pres_idx).unwrap_or_else(|| {
            self.pres_far.insert(d, e.pres_idx);
            FAR
        }));
        blk.tag.push(tag_of(e));
        if let RapKind::Recovery { pres_span, .. } = e.rap
            && pres_span != 0
        {
            self.spans.insert(d, pres_span);
        }
        self.len = d.saturating_add(1);
    }

    fn push_pres(&mut self, decode_idx: u32) {
        let p = self.pres_len;
        let (b, _) = split(p);
        if b == self.pres.len() {
            self.pres.push(Vec::new());
        }
        let blk = &mut self.pres[b];
        reserve_one(blk);
        blk.push(delta(p, decode_idx).unwrap_or_else(|| {
            self.dec_far.insert(p, decode_idx);
            FAR
        }));
        self.pres_len = p.saturating_add(1);
    }

    /// Libère le détail des lignes `[0, committed)` validées en base (appelé par `push`, et après
    /// le `flush` final par l'appelant).
    pub fn release_committed(&mut self, committed: u32) {
        let upto = committed.min(self.len);
        if upto > self.tail_first {
            let n = ((upto - self.tail_first) as usize * self.row_len).min(self.tail.len());
            self.tail.drain(..n);
            self.tail_first = upto;
        }
        if self.tail.is_empty() {
            self.tail = VecDeque::new();
        } else if self.tail.capacity() > 2 * self.tail.len() {
            self.tail.shrink_to_fit();
        }
    }

    /// Nombre d'entrées publiées : `[0, published())` est définitif.
    #[must_use]
    pub fn published(&self) -> u32 {
        self.len
    }

    #[must_use]
    pub fn entry(&self, decode_idx: u32) -> Option<FrameEntry> {
        let (b, o) = split(decode_idx);
        let blk = self.decode.get(b)?;
        let pts = *blk.pts.get(o)?;
        let d = blk.pres_delta[o];
        let pres_idx = if d == FAR {
            *self.pres_far.get(&decode_idx)?
        } else {
            apply(decode_idx, d)?
        };
        let tag = blk.tag[o];
        let picture = match tag & 3 {
            0 => PictureType::I,
            1 => PictureType::P,
            2 => PictureType::B,
            _ => PictureType::Unknown,
        };
        let rap = match (tag >> 2) & 7 {
            0 => RapKind::None,
            1 => RapKind::Idr,
            2 => RapKind::Cra,
            3 => RapKind::Bla,
            4 => RapKind::Recovery {
                pres_span: self.spans.get(&decode_idx).copied().unwrap_or(0),
                broken_link: false,
                exact: tag & APPROX == 0,
            },
            5 => RapKind::Intra { closed_gop: false },
            6 => RapKind::Intra { closed_gop: true },
            // 7 : reprise à `broken_link_flag` (même octet, trois bits de nature).
            _ => RapKind::Recovery {
                pres_span: self.spans.get(&decode_idx).copied().unwrap_or(0),
                broken_link: true,
                exact: tag & APPROX == 0,
            },
        };
        let (leading, start_lost) = match (tag >> 5) & 3 {
            0 => (Leading::None, false),
            1 => (Leading::Skippable, false),
            2 => (Leading::Decodable, false),
            _ => (Leading::None, true),
        };
        Some(FrameEntry {
            decode_idx,
            pres_idx,
            pts,
            picture,
            rap,
            leading,
            start_lost,
        })
    }

    #[must_use]
    pub fn decode_idx_of(&self, pres_idx: u32) -> Option<u32> {
        let (b, o) = split(pres_idx);
        let d = *self.pres.get(b)?.get(o)?;
        if d == FAR {
            self.dec_far.get(&pres_idx).copied()
        } else {
            apply(pres_idx, d)
        }
    }

    /// PTS de l'index de la dernière image en présentation.
    #[must_use]
    pub fn last_pts(&self) -> Option<i64> {
        let d = self.decode_idx_of(self.pres_len.checked_sub(1)?)?;
        self.entry(d).map(|e| e.pts)
    }

    /// Détail d'une image : en mémoire tant qu'il n'est pas su validé, sinon en base.
    #[must_use]
    pub fn detail(&self, decode_idx: u32) -> Detail {
        if decode_idx >= self.len {
            Detail::Absent
        } else if decode_idx < self.tail_first {
            Detail::Stored
        } else {
            let start = (decode_idx - self.tail_first) as usize * self.row_len;
            Detail::Tail(
                self.tail
                    .range(start..start + self.row_len)
                    .copied()
                    .collect(),
            )
        }
    }

    /// Mémoire de la table compacte, capacité réellement allouée (cartes creuses estimées) ; la
    /// traîne est comptée à part ([`FrameIndex::pending_bytes`]).
    #[must_use]
    pub fn heap_bytes(&self) -> usize {
        let decode: usize = self
            .decode
            .iter()
            .map(|b| b.pts.capacity() * 8 + b.pres_delta.capacity() * 2 + b.tag.capacity())
            .sum();
        let pres: usize = self.pres.iter().map(|b| b.capacity() * 2).sum();
        let outer = self.decode.capacity() * size_of::<DecodeBlock>()
            + self.pres.capacity() * size_of::<Vec<i16>>();
        let sparse =
            (self.pres_far.len() + self.dec_far.len() + self.spans.len()) * SPARSE_ENTRY_BYTES;
        decode + pres + outer + sparse
    }

    /// Mémoire du détail non encore validé (traîne).
    #[must_use]
    pub fn pending_bytes(&self) -> usize {
        self.tail.capacity()
    }
}
