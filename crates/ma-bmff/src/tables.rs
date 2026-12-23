//! Échantillons d'une piste non fragmentée, tirés des tables de son `stbl`.
//!
//! # Bornes
//!
//! Chaque table est lue en entier dans la limite de `Limits::max_box_bytes` ; ses entrées sont
//! celles présentes dans ces octets, jamais le compte annoncé. Le nombre d'échantillons est celui
//! de `stsz`/`stz2`, borné par les tailles présentes (tailles par échantillon) ou par
//! `Limits::max_samples` (taille constante), et la liste s'arrête quand `stsc`/`stco` ne donnent
//! plus de morceau. Une durée absente de `stts` vaut 0, un décalage absent de `ctts` vaut 0.
//! Coupes silencieuses : les contrôles de cohérence des tables sont ceux de la Tâche 11.

use crate::cursor::{Cur, payload};
use crate::movie::Track;
use crate::sample_entry::child;
use crate::source::{ByteSource, ReadError};
use crate::tree::{BoxTree, Limits};

/// Échantillon d'une piste, dans l'ordre de décodage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sample {
    /// Offset absolu de ses octets.
    pub offset: u64,
    pub size: u32,
    /// Temps de décodage, en timescale de la piste (somme des durées précédentes).
    pub dts: u64,
    /// Décalage de composition (`ctts`), en timescale de la piste.
    pub cts_offset: i32,
    pub duration: u32,
    /// Point d'accès (`stss`, absent : tous).
    pub sync: bool,
    /// `sample_description_index` (à partir de 1) de son morceau.
    pub entry: u32,
    /// Numéro de son morceau (à partir de 1, rang dans `stco`/`co64`).
    pub chunk: u32,
}

/// Paires `(compte, valeur)` présentes d'une table à compte puis entrées de 8 octets
/// (`stts`, `ctts`).
fn runs(b: &[u8]) -> Vec<(u32, u32)> {
    let mut c = Cur::new(b);
    if c.full().is_none() || c.u32().is_none() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(c.remaining() / 8);
    while let (Some(n), Some(v)) = (c.u32(), c.u32()) {
        out.push((n, v));
    }
    out
}

/// Parcours d'une table de suites `(compte, valeur)` : valeur de l'élément suivant.
struct RunIter {
    runs: Vec<(u32, u32)>,
    at: usize,
    used: u32,
}

impl RunIter {
    fn new(runs: Vec<(u32, u32)>) -> RunIter {
        RunIter {
            runs,
            at: 0,
            used: 0,
        }
    }

    fn next_value(&mut self) -> Option<u32> {
        loop {
            let &(n, v) = self.runs.get(self.at)?;
            if self.used < n {
                self.used += 1;
                return Some(v);
            }
            self.at += 1;
            self.used = 0;
        }
    }
}

/// Tailles des échantillons : constante (avec compte annoncé) ou une par échantillon.
pub(crate) enum Sizes {
    Constant { size: u32, count: u32 },
    Each(Vec<u32>),
}

impl Sizes {
    fn len(&self, max: u64) -> u64 {
        match self {
            Sizes::Constant { count, .. } => u64::from(*count).min(max),
            Sizes::Each(v) => (v.len() as u64).min(max),
        }
    }

    fn get(&self, i: usize) -> u32 {
        match self {
            Sizes::Constant { size, .. } => *size,
            Sizes::Each(v) => v[i],
        }
    }
}

/// `stsz` : taille constante, ou tailles présentes (au plus le compte annoncé).
pub(crate) fn parse_stsz(b: &[u8]) -> Sizes {
    let mut c = Cur::new(b);
    let (Some(_), Some(size), Some(count)) = (c.full(), c.u32(), c.u32()) else {
        return Sizes::Each(Vec::new());
    };
    if size != 0 {
        return Sizes::Constant { size, count };
    }
    let n = (c.remaining() / 4).min(count as usize);
    Sizes::Each((0..n).filter_map(|_| c.u32()).collect())
}

/// `stz2` : champs de 4, 8 ou 16 bits (4 : poids fort d'abord).
pub(crate) fn parse_stz2(b: &[u8]) -> Sizes {
    let mut c = Cur::new(b);
    let (Some(_), Some(_), Some(field), Some(count)) = (c.full(), c.u24(), c.u8(), c.u32()) else {
        return Sizes::Each(Vec::new());
    };
    let rest = c.rest();
    let count = count as usize;
    let v: Vec<u32> = match field {
        4 => rest
            .iter()
            .flat_map(|b| [u32::from(b >> 4), u32::from(b & 0xF)])
            .take(count)
            .collect(),
        8 => rest.iter().take(count).map(|&b| u32::from(b)).collect(),
        16 => rest
            .as_chunks::<2>()
            .0
            .iter()
            .take(count)
            .map(|p| u32::from(u16::from_be_bytes([p[0], p[1]])))
            .collect(),
        _ => Vec::new(),
    };
    Sizes::Each(v)
}

/// Offsets des morceaux présents (`stco` sur 32 bits, `co64` sur 64).
fn chunk_offsets(b: &[u8], wide: bool) -> Vec<u64> {
    let mut c = Cur::new(b);
    if c.full().is_none() || c.u32().is_none() {
        return Vec::new();
    }
    let rest = c.rest();
    if wide {
        rest.as_chunks::<8>()
            .0
            .iter()
            .map(|p| u64::from_be_bytes([p[0], p[1], p[2], p[3], p[4], p[5], p[6], p[7]]))
            .collect()
    } else {
        rest.as_chunks::<4>()
            .0
            .iter()
            .map(|p| u64::from(u32::from_be_bytes([p[0], p[1], p[2], p[3]])))
            .collect()
    }
}

/// Entrées présentes de `stsc` : `(first_chunk, samples_per_chunk, sample_description_index)`.
fn stsc(b: &[u8]) -> Vec<(u32, u32, u32)> {
    let mut c = Cur::new(b);
    if c.full().is_none() || c.u32().is_none() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(c.remaining() / 12);
    while let (Some(f), Some(n), Some(e)) = (c.u32(), c.u32(), c.u32()) {
        out.push((f, n, e));
    }
    out
}

/// Numéros (à partir de 1) des échantillons synchrones présents de `stss`, triés.
fn stss(b: &[u8]) -> Vec<u32> {
    let mut c = Cur::new(b);
    if c.full().is_none() || c.u32().is_none() {
        return Vec::new();
    }
    let mut v: Vec<u32> = c
        .rest()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| u32::from_be_bytes([p[0], p[1], p[2], p[3]]))
        .collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// Échantillons d'une piste non fragmentée, ordre de décodage : `stts`, `ctts`, `stss` (absent :
/// tous synchrones), `stsc`, `stsz`|`stz2`, `stco`|`co64`. Mémoire bornée par les octets
/// présents des tables (et `Limits::max_samples`), jamais par un compte annoncé (voir le module).
/// Piste sans `stbl` ou sans tailles : liste vide.
pub fn samples(
    src: &dyn ByteSource,
    tree: &BoxTree,
    track: &Track,
    limits: &Limits,
) -> Result<Vec<Sample>, ReadError> {
    let Some(stbl) = child(tree, track.node, *b"mdia")
        .and_then(|m| child(tree, m, *b"minf"))
        .and_then(|m| child(tree, m, *b"stbl"))
    else {
        return Ok(Vec::new());
    };
    let table = |kind: &[u8; 4]| -> Result<Option<Vec<u8>>, ReadError> {
        child(tree, stbl, *kind)
            .map(|n| payload(src, &tree.nodes[n as usize], limits))
            .transpose()
    };
    let sizes = match (table(b"stsz")?, table(b"stz2")?) {
        (Some(b), _) => parse_stsz(&b),
        (None, Some(b)) => parse_stz2(&b),
        (None, None) => return Ok(Vec::new()),
    };
    let (offsets, wide) = match (table(b"stco")?, table(b"co64")?) {
        (Some(b), _) => (b, false),
        (None, Some(b)) => (b, true),
        (None, None) => return Ok(Vec::new()),
    };
    let offsets = chunk_offsets(&offsets, wide);
    let chunks = stsc(&table(b"stsc")?.unwrap_or_default());
    let mut durations = RunIter::new(runs(&table(b"stts")?.unwrap_or_default()));
    let mut cts = RunIter::new(runs(&table(b"ctts")?.unwrap_or_default()));
    let sync = table(b"stss")?.map(|b| stss(&b));

    let total = sizes.len(limits.max_samples);
    let mut out = Vec::with_capacity(usize::try_from(total).unwrap_or(0));
    let mut dts = 0u64;
    let mut next_sync = 0usize;
    let mut stsc_at = 0usize;
    'chunks: for (k, &chunk_offset) in offsets.iter().enumerate() {
        let chunk = u32::try_from(k + 1).unwrap_or(u32::MAX);
        while stsc_at + 1 < chunks.len() && chunks[stsc_at + 1].0 <= chunk {
            stsc_at += 1;
        }
        let Some(&(first, per_chunk, entry)) = chunks.get(stsc_at) else {
            break;
        };
        if first > chunk {
            continue;
        }
        let mut offset = chunk_offset;
        for _ in 0..per_chunk {
            if out.len() as u64 >= total {
                break 'chunks;
            }
            let i = out.len();
            let number = u32::try_from(i + 1).unwrap_or(u32::MAX);
            let size = sizes.get(i);
            let duration = durations.next_value().unwrap_or(0);
            let is_sync = match &sync {
                None => true,
                Some(list) => {
                    while list.get(next_sync).is_some_and(|&s| s < number) {
                        next_sync += 1;
                    }
                    list.get(next_sync) == Some(&number)
                }
            };
            out.push(Sample {
                offset,
                size,
                dts,
                cts_offset: cts
                    .next_value()
                    .map_or(0, |v| i32::from_be_bytes(v.to_be_bytes())),
                duration,
                sync: is_sync,
                entry,
                chunk,
            });
            offset = offset.saturating_add(u64::from(size));
            dts = dts.saturating_add(u64::from(duration));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stz2_fields() {
        let head = [0u8, 0, 0, 0, 0, 0, 0];
        let mut b = head.to_vec();
        b.extend([4, 0, 0, 0, 3, 0x12, 0x34]);
        let Sizes::Each(v) = parse_stz2(&b) else {
            panic!()
        };
        assert_eq!(v, [1, 2, 3]);
        let mut b = head.to_vec();
        b.extend([16, 0, 0, 0, 9, 1, 2]);
        let Sizes::Each(v) = parse_stz2(&b) else {
            panic!()
        };
        assert_eq!(v, [0x102]);
        let mut b = head.to_vec();
        b.extend([7, 0, 0, 0, 1, 1]);
        assert!(matches!(parse_stz2(&b), Sizes::Each(v) if v.is_empty()));
    }

    #[test]
    fn stsz_constant_and_announced_count() {
        // Taille 0, compte annoncé 2³² − 1, deux tailles présentes.
        let mut b = vec![0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF];
        b.extend([0, 0, 0, 5, 0, 0, 0, 7, 0, 0]);
        assert!(matches!(parse_stsz(&b), Sizes::Each(v) if v == [5, 7]));
        let b = [0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0, 9];
        assert!(matches!(
            parse_stsz(&b),
            Sizes::Constant { size: 3, count: 9 }
        ));
    }
}
