//! Échantillons relus par la passe de contrôle ([`crate::check`]) : lecture, conversion en Annex B
//! **sans** les jeux de l'entrée, et position dans le fichier de chaque octet converti.

use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use ma_conform::MAX_AU_UNITS;
use ma_core::Codec;
use ma_io::{BlockCache, IoError, Source, SourceHealth};
use ma_ts::MAX_AU_BYTES;

use super::annexb::{START_CODE, each_unit, is_aud, to_annex_b_with};
use super::index::{BmffIndex, BmffSample};
use super::source::{BmffAuSource, SAMPLE_INVALID, convert_error, sample_bytes};
use crate::es_file::read_full;
use crate::pass_reader::PassReader;

/// Morceaux d'un échantillon situés au plus. Il en faut un seul avec des longueurs de 4 octets ; avec
/// des longueurs plus courtes, un par unité. Au-delà, un octet n'a plus de position.
const MAX_PIECES: usize = 65_536;

/// Fichier BMFF vu par la passe.
#[derive(Clone)]
pub(crate) struct BmffFile {
    pub index: Arc<BmffIndex>,
    pub io: Arc<BlockCache<Source>>,
    pub health: Arc<SourceHealth>,
}

impl BmffFile {
    /// Source d'AU de la piste vidéo `track`, dans sa configuration actuelle.
    pub fn source(&self, track: u32) -> Option<BmffAuSource> {
        Some(BmffAuSource {
            conf: self.index.conf(track)?,
            index: Arc::clone(&self.index),
            io: Arc::clone(&self.io),
            health: Arc::clone(&self.health),
        })
    }
}

/// Position dans le fichier des octets poussés au découpeur : ceux de l'échantillon converti, et
/// entre eux les jeux insérés.
#[derive(Debug, Default)]
pub(crate) struct SampleMap {
    /// (octet converti, offset du fichier), croissants.
    pieces: Vec<(u64, u64)>,
    /// Octets convertis situés.
    known: u64,
    /// Rang de l'octet devant lequel les jeux sont insérés.
    insert_at: u64,
    /// Jeux insérés : fin de chacun (depuis le début de l'insertion), offset du fichier.
    inserted: Vec<(u64, u64)>,
}

impl SampleMap {
    /// Ajoute un jeu de `len` octets, code de début compris, dont la ligne est à l'offset `file`.
    pub fn insert(&mut self, len: usize, file: u64) {
        let end = self.inserted_len() + len as u64;
        self.inserted.push((end, file));
    }

    pub fn inserted_len(&self) -> u64 {
        self.inserted.last().map_or(0, |i| i.0)
    }

    /// Offset du fichier de l'octet `rel` de l'entrée poussée ; `None` : pas situé.
    pub fn pos(&self, rel: u64) -> Option<u64> {
        let mut rel = rel;
        if let Some(within) = rel.checked_sub(self.insert_at) {
            if let Some(i) = self.inserted.iter().find(|i| within < i.0) {
                return Some(i.1);
            }
            rel -= self.inserted_len();
        }
        if rel >= self.known {
            return None;
        }
        let k = self.pieces.partition_point(|p| p.0 <= rel).checked_sub(1)?;
        let (conv, file) = self.pieces[k];
        Some(file + (rel - conv))
    }
}

/// Échantillon converti.
#[derive(Debug, Default)]
pub(crate) struct SampleUnits {
    pub map: SampleMap,
    /// Octets convertis de l'AUD de tête : les jeux de l'entrée viennent après elle.
    pub head: usize,
    /// Jeux de paramètres portés par l'échantillon lui-même : plages de ses octets lus, au plus [`MAX_AU_UNITS`].
    pub sets: Vec<Range<usize>>,
    /// Il en porte d'autres : on ne sait pas tous ceux qui valent après lui.
    pub more_sets: bool,
}

fn is_set(codec: Codec, first: u8) -> bool {
    match codec {
        Codec::H264 => matches!(first & 0x1F, 7 | 8),
        Codec::Hevc => matches!(first >> 1 & 0x3F, 32..=34),
        Codec::Mpeg2 => false,
    }
}

impl BmffAuSource {
    /// Octets bruts de `s` dans `raw`, l'état du fichier contrôlé comme en navigation.
    pub(crate) fn read_sample(
        &self,
        reader: &PassReader,
        s: &BmffSample,
        raw: &mut Vec<u8>,
    ) -> Result<(), IoError> {
        raw.clear();
        self.readable(s)?;
        if self.health.tick() {
            self.check_file_until(reader.stop())?;
        }
        self.check_sample(s)?;
        raw.resize(sample_bytes(s)?, 0);
        read_full(reader, s.offset, raw).or_else(|e| {
            self.check_file_until(reader.stop())?;
            self.check_sample(s)?;
            Err(e)
        })
    }

    /// Convertit l'échantillon `raw` dans `buf`, sans les jeux de son entrée. S'il ne se lit pas, le
    /// fichier est contrôlé (`stop` l'arrête) : réécrit depuis l'index, c'est lui la cause.
    pub(crate) fn units(
        &self,
        s: &BmffSample,
        raw: &[u8],
        buf: &mut Vec<u8>,
        stop: &AtomicBool,
    ) -> Result<SampleUnits, IoError> {
        buf.clear();
        let conf = self.conf_for(s.entry());
        let entry = conf
            .entry(s.entry())
            .ok_or(IoError::InvalidData(SAMPLE_INVALID))?;
        let (codec, n) = (entry.codec, entry.length_size);
        to_annex_b_with(codec, raw, n, None, buf, MAX_AU_BYTES).or_else(|e| {
            self.check_file_until(stop)?;
            Err(convert_error(&e))
        })?;
        Ok(locate(codec, raw, n, s.offset, buf.len() as u64))
    }
}

/// Situe les unités de `raw` (longueurs de `n` octets, déjà contrôlées par la conversion), lu à
/// `offset` et converti en `converted` octets.
fn locate(codec: Codec, raw: &[u8], n: u8, offset: u64, converted: u64) -> SampleUnits {
    let mut out = SampleUnits::default();
    let map = &mut out.map;
    if n == 0 {
        map.pieces.push((0, offset));
        map.known = converted;
        return out;
    }
    let (mut written, mut first) = (0u64, true);
    let _ = each_unit(raw, n, |u| {
        let start = written + START_CODE.len() as u64;
        let file = offset + u.start as u64;
        written = start + u.len() as u64;
        // Même écart entre l'octet converti et le fichier : même morceau.
        let same = |&(c, f): &(u64, u64)| f + (start - c) == file;
        if map.pieces.last().is_some_and(same) {
            map.known = written;
        } else if map.pieces.len() < MAX_PIECES {
            map.pieces.push((start, file));
            map.known = written;
        }
        if is_set(codec, raw[u.start]) {
            if out.sets.len() < MAX_AU_UNITS {
                out.sets.push(u.clone());
            } else {
                out.more_sets = true;
            }
        }
        if std::mem::take(&mut first) && is_aud(codec, raw[u.start]) {
            out.head = START_CODE.len() + u.len();
        }
    });
    out.map.insert_at = out.head as u64;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Échantillon fait de jeux d'un octet : au-delà de ce que la passe examine d'une image, ils ne
    /// sont plus relevés, et c'est su.
    #[test]
    fn hostile_sets_are_bounded() {
        let units = |count: usize| locate(Codec::H264, &[1, 0x67].repeat(count), 1, 0, 0);
        let few = units(MAX_AU_UNITS);
        assert_eq!((few.sets.len(), few.more_sets), (MAX_AU_UNITS, false));
        let many = units(MAX_AU_UNITS + 1);
        assert_eq!((many.sets.len(), many.more_sets), (MAX_AU_UNITS, true));
    }

    #[test]
    fn every_byte_is_located_around_the_inserted_sets() {
        let mut map = SampleMap {
            pieces: vec![(4, 1_002), (10, 1_006)],
            known: 20,
            insert_at: 6,
            inserted: Vec::new(),
        };
        // Un code de début avant la 1re unité n'a pas d'octet dans le fichier.
        assert_eq!(map.pos(0), None);
        assert_eq!((map.pos(4), map.pos(5)), (Some(1_002), Some(1_003)));
        assert_eq!((map.pos(10), map.pos(19)), (Some(1_006), Some(1_015)));
        assert_eq!(map.pos(20), None);
        map.insert(8, 50);
        map.insert(5, 60);
        assert_eq!((map.pos(5), map.pos(6)), (Some(1_003), Some(50)));
        assert_eq!((map.pos(13), map.pos(14)), (Some(50), Some(60)));
        assert_eq!((map.pos(18), map.pos(19)), (Some(60), Some(1_004)));
        assert_eq!((map.pos(23), map.pos(33)), (Some(1_006), None));
    }
}
