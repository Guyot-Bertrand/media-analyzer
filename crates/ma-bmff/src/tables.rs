//! Échantillons d'une piste non fragmentée, tirés des tables de son `stbl`.
//!
//! # Bornes
//!
//! Chaque table est lue dans la limite de `Limits::max_box_bytes` (coupe : constat
//! `mp4-box-read-limit`) ; ses entrées sont celles présentes dans ces octets, jamais le compte
//! annoncé. Le nombre d'échantillons est celui de `stsz`/`stz2`, borné :
//! - par les tailles présentes (tailles par échantillon) ;
//! - à taille constante, par la source : `len / taille + 1` (un échantillon hors du fichier
//!   suffit à le constater) ;
//! - par le budget du film ([`SampleBudget`], `Limits::max_samples` pour toutes ses pistes) :
//!   constat `mp4-sample-limit`.
//!
//! La liste s'arrête aussi quand `stsc`/`stco` ne donnent plus de morceau. Une durée absente de
//! `stts` vaut 0, un décalage absent de `ctts` vaut 0.
//!
//! **Tâche 11** : quand [`SampleList::truncated`] est présent, la liste est plus courte que le
//! compte annoncé à cause d'une limite (de l'analyseur ou de la source), pas d'un défaut des
//! tables : le contrôle de compte (`stsz` contre `stts`/`stsc`) est sauté.

use std::sync::atomic::{AtomicBool, Ordering};

use ma_core::{Param, Severity};

use crate::cursor::{Cur, read_payload};
use crate::finding::{Finding, SubFamily};
use crate::messages::MP4_SAMPLE_LIMIT;
use crate::movie::Track;
use crate::sample_entry::child;
use crate::source::{ByteSource, ReadError};
use crate::tree::{BoxTree, Limits};

/// Échantillons qu'il reste le droit de lister pour un film : un seul budget pour toutes ses
/// pistes, `Limits::max_samples` au départ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SampleBudget {
    remaining: u64,
}

impl SampleBudget {
    #[must_use]
    pub fn new(limits: &Limits) -> SampleBudget {
        SampleBudget {
            remaining: limits.max_samples,
        }
    }

    /// Échantillons encore permis.
    #[must_use]
    pub fn remaining(&self) -> u64 {
        self.remaining
    }
}

/// Cause d'une liste d'échantillons plus courte que le compte annoncé.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Truncation {
    /// Budget du film épuisé (`mp4-sample-limit`).
    Budget,
    /// Table coupée par `Limits::max_box_bytes` (`mp4-box-read-limit`).
    TableBytes,
    /// Taille constante : compte borné par la taille de la source (le dernier échantillon
    /// listé est hors du fichier ; constat de la Tâche 11).
    Source,
}

/// Échantillons d'une piste et coupes éventuelles.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SampleList {
    pub samples: Vec<Sample>,
    /// Compte annoncé par `stsz`/`stz2` (0 sans table de tailles).
    pub announced: u64,
    /// Liste coupée par une limite : la Tâche 11 saute alors le contrôle de compte.
    pub truncated: Option<Truncation>,
    /// Constats des coupes (`mp4-sample-limit`, `mp4-box-read-limit`).
    pub findings: Vec<Finding>,
}

/// Échantillon d'une piste, dans l'ordre de décodage (tables d'un film non fragmenté ou `trun`
/// d'un fragment, voir [`crate::Traf`]).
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
    /// Numéro de son morceau (à partir de 1, rang dans `stco`/`co64`) ; dans un fragment, rang
    /// de son `trun` dans le `traf`.
    pub chunk: u32,
}

/// Paires `(compte, valeur)` présentes d'une table à compte puis entrées de 8 octets
/// (`stts`, `ctts`).
pub(crate) fn runs(b: &[u8]) -> Vec<(u32, u32)> {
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

/// Tailles des échantillons : constante (avec compte annoncé) ou une par échantillon (au plus
/// le plafond demandé).
pub(crate) enum Sizes {
    Constant { size: u32, count: u32 },
    Each { sizes: Vec<u32>, count: u32 },
}

impl Sizes {
    fn announced(&self) -> u64 {
        match self {
            Sizes::Constant { count, .. } | Sizes::Each { count, .. } => u64::from(*count),
        }
    }

    fn get(&self, i: usize) -> u32 {
        match self {
            Sizes::Constant { size, .. } => *size,
            Sizes::Each { sizes, .. } => sizes[i],
        }
    }
}

fn cap_of(count: u32, cap: u64) -> usize {
    usize::try_from(u64::from(count).min(cap)).unwrap_or(usize::MAX)
}

/// `stsz` : taille constante, ou tailles présentes (au plus `min(compte annoncé, cap)`).
pub(crate) fn parse_stsz(b: &[u8], cap: u64) -> Sizes {
    let mut c = Cur::new(b);
    let (Some(_), Some(size), Some(count)) = (c.full(), c.u32(), c.u32()) else {
        return Sizes::Each {
            sizes: Vec::new(),
            count: 0,
        };
    };
    if size != 0 {
        return Sizes::Constant { size, count };
    }
    let sizes = c
        .rest()
        .as_chunks::<4>()
        .0
        .iter()
        .take(cap_of(count, cap))
        .map(|p| u32::from_be_bytes(*p))
        .collect();
    Sizes::Each { sizes, count }
}

/// `stz2` : champs de 4, 8 ou 16 bits (4 : poids fort d'abord), au plus `min(compte, cap)`.
pub(crate) fn parse_stz2(b: &[u8], cap: u64) -> Sizes {
    let mut c = Cur::new(b);
    let (Some(_), Some(_), Some(field), Some(count)) = (c.full(), c.u24(), c.u8(), c.u32()) else {
        return Sizes::Each {
            sizes: Vec::new(),
            count: 0,
        };
    };
    let rest = c.rest();
    let n = cap_of(count, cap);
    let sizes: Vec<u32> = match field {
        4 => rest
            .iter()
            .flat_map(|b| [u32::from(b >> 4), u32::from(b & 0xF)])
            .take(n)
            .collect(),
        8 => rest.iter().take(n).map(|&b| u32::from(b)).collect(),
        16 => rest
            .as_chunks::<2>()
            .0
            .iter()
            .take(n)
            .map(|p| u32::from(u16::from_be_bytes(*p)))
            .collect(),
        _ => Vec::new(),
    };
    Sizes::Each { sizes, count }
}

/// Offsets des morceaux présents (`stco` sur 32 bits, `co64` sur 64).
pub(crate) fn chunk_offsets(b: &[u8], wide: bool) -> Vec<u64> {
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
pub(crate) fn stsc(b: &[u8]) -> Vec<(u32, u32, u32)> {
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

/// Taille effective des échantillons de l'entrée `entry` : trame PCM `QuickTime` quand `stsz`
/// vaut 1 partout (il compte alors des trames).
fn pcm_frame(track: &Track, sizes: &Sizes, entry: u32) -> Option<u32> {
    match sizes {
        Sizes::Constant { size: 1, .. } => {
            track
                .entries
                .get(usize::try_from(entry).ok()?.checked_sub(1)?)?
                .pcm_frame_bytes
        }
        _ => None,
    }
}

/// Nombre d'échantillons à lister : compte annoncé borné par les tailles présentes, la source
/// (taille constante) et le budget ; coupes marquées dans `list` (constat `mp4-sample-limit`
/// pour le budget).
fn bound(
    src: &dyn ByteSource,
    tree: &BoxTree,
    stbl: u32,
    track: &Track,
    sizes: &Sizes,
    budget: u64,
    list: &mut SampleList,
) -> u64 {
    list.announced = sizes.announced();
    let mut total = list.announced;
    if let Sizes::Each { sizes: v, .. } = sizes {
        total = total.min(v.len() as u64);
    }
    if let Sizes::Constant { size, .. } = *sizes {
        let smallest = track
            .entries
            .iter()
            .filter_map(|e| e.pcm_frame_bytes.filter(|_| size == 1))
            .chain([size])
            .min()
            .unwrap_or(size);
        let in_source = src.len() / u64::from(smallest.max(1)) + 1;
        if total > in_source {
            total = in_source;
            list.truncated = Some(Truncation::Source);
        }
    }
    if total > budget {
        total = budget;
        list.truncated = Some(Truncation::Budget);
        let at = tree.nodes[stbl as usize].header.offset;
        let mut f = Finding::new(
            &MP4_SAMPLE_LIMIT,
            Severity::Warning,
            SubFamily::Samples,
            at,
            tree.path_of(stbl),
        )
        .param("track", Param::UInt(u64::from(track.track_id)))
        .param("limit", Param::UInt(total))
        .param("announced", Param::UInt(list.announced));
        f.track = Some(track.track_id);
        list.findings.push(f);
    }

    total
}

/// Échantillons d'une piste non fragmentée, ordre de décodage : `stts`, `ctts`, `stss` (absent :
/// tous synchrones), `stsc`, `stsz`|`stz2`, `stco`|`co64`. Mémoire bornée par les octets
/// présents des tables, la taille de la source et `budget` (commun aux pistes du film), jamais
/// par un compte annoncé ; coupes marquées et constatées (voir le module). PCM `QuickTime`
/// (`SampleEntry::pcm_frame_bytes`) : un `stsz` de taille 1 compte des trames, la taille d'un
/// échantillon est celle d'une trame. Piste sans `stbl` ou sans tailles : liste vide.
/// L'annulation est vue au début puis tous les 4 096 échantillons.
pub fn samples(
    src: &dyn ByteSource,
    tree: &BoxTree,
    track: &Track,
    limits: &Limits,
    budget: &mut SampleBudget,
    cancel: &AtomicBool,
) -> Result<SampleList, ReadError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(ReadError::Cancelled);
    }
    let mut list = SampleList::default();
    let Some(stbl) = child(tree, track.node, *b"mdia")
        .and_then(|m| child(tree, m, *b"minf"))
        .and_then(|m| child(tree, m, *b"stbl"))
    else {
        return Ok(list);
    };
    let id = Some(track.track_id);
    let mut cut = false;
    let mut table = |kind: [u8; 4], list: &mut SampleList| -> Result<Option<Vec<u8>>, ReadError> {
        let Some(n) = child(tree, stbl, kind) else {
            return Ok(None);
        };
        let before = list.findings.len();
        let b = read_payload(src, tree, n, limits.max_box_bytes, id, &mut list.findings)?;
        cut |= list.findings.len() > before;
        Ok(Some(b))
    };
    // Une taille de plus que le budget : de quoi savoir qu'il est dépassé.
    let cap = budget.remaining.saturating_add(1);
    let sizes = match (table(*b"stsz", &mut list)?, table(*b"stz2", &mut list)?) {
        (Some(b), _) => parse_stsz(&b, cap),
        (None, Some(b)) => parse_stz2(&b, cap),
        (None, None) => return Ok(list),
    };
    let offsets = match (table(*b"stco", &mut list)?, table(*b"co64", &mut list)?) {
        (Some(b), _) => chunk_offsets(&b, false),
        (None, Some(b)) => chunk_offsets(&b, true),
        (None, None) => Vec::new(),
    };
    let chunks = stsc(&table(*b"stsc", &mut list)?.unwrap_or_default());
    let mut durations = RunIter::new(runs(&table(*b"stts", &mut list)?.unwrap_or_default()));
    let mut cts = RunIter::new(runs(&table(*b"ctts", &mut list)?.unwrap_or_default()));
    let sync = table(*b"stss", &mut list)?.map(|b| stss(&b));
    if cut {
        list.truncated = Some(Truncation::TableBytes);
    }

    let total = bound(src, tree, stbl, track, &sizes, budget.remaining, &mut list);

    let out = &mut list.samples;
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
        let frame_bytes = pcm_frame(track, &sizes, entry);
        let mut offset = chunk_offset;
        for _ in 0..per_chunk {
            if out.len() as u64 >= total {
                break 'chunks;
            }
            let i = out.len();
            if i % 4096 == 4095 && cancel.load(Ordering::Relaxed) {
                return Err(ReadError::Cancelled);
            }
            let number = u32::try_from(i + 1).unwrap_or(u32::MAX);
            let size = frame_bytes.unwrap_or_else(|| sizes.get(i));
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
    budget.remaining -= out.len() as u64;
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stz2_fields() {
        let head = [0u8, 0, 0, 0, 0, 0, 0];
        let mut b = head.to_vec();
        b.extend([4, 0, 0, 0, 3, 0x12, 0x34]);
        let Sizes::Each { sizes: v, .. } = parse_stz2(&b, 10) else {
            panic!()
        };
        assert_eq!(v, [1, 2, 3]);
        let Sizes::Each { sizes: v, count } = parse_stz2(&b, 2) else {
            panic!()
        };
        assert_eq!((v.as_slice(), count), (&[1, 2][..], 3));
        let mut b = head.to_vec();
        b.extend([16, 0, 0, 0, 9, 1, 2]);
        let Sizes::Each { sizes: v, .. } = parse_stz2(&b, 10) else {
            panic!()
        };
        assert_eq!(v, [0x102]);
        let mut b = head.to_vec();
        b.extend([7, 0, 0, 0, 1, 1]);
        assert!(matches!(parse_stz2(&b, 10), Sizes::Each { sizes, .. } if sizes.is_empty()));
    }

    #[test]
    fn stsz_constant_and_announced_count() {
        // Taille 0, compte annoncé 2³² − 1, deux tailles présentes.
        let mut b = vec![0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF];
        b.extend([0, 0, 0, 5, 0, 0, 0, 7, 0, 0]);
        assert!(matches!(parse_stsz(&b, 10), Sizes::Each { sizes, .. } if sizes == [5, 7]));
        assert!(matches!(parse_stsz(&b, 1), Sizes::Each { sizes, .. } if sizes == [5]));
        let b = [0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0, 9];
        assert!(matches!(
            parse_stsz(&b, 10),
            Sizes::Constant { size: 3, count: 9 }
        ));
    }
}
