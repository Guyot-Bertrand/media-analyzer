//! Échantillons relus par la passe de contrôle ([`crate::check`]) : lecture par blocs (annulable au
//! milieu d'un gros échantillon), conversion en Annex B **sans** les jeux de l'entrée, et position
//! dans le fichier de chaque octet converti.

use std::sync::Arc;

use ma_core::Codec;
use ma_io::{BlockCache, IoError, ReadAt, Source, SourceHealth};
use ma_ts::MAX_AU_BYTES;

use super::annexb::{START_CODE, each_unit, is_aud, to_annex_b_with};
use super::index::{BmffIndex, BmffSample};
use super::source::{BmffAuSource, SAMPLE_INVALID, convert_error, sample_bytes};
use crate::es_file::read_full;

/// Octets lus d'un coup : l'annulation est consultée entre deux blocs.
const READ_BLOCK: usize = 1 << 20;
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
    /// Jeux de paramètres portés par l'échantillon lui-même.
    pub sets: Vec<Vec<u8>>,
}

fn is_set(codec: Codec, first: u8) -> bool {
    match codec {
        Codec::H264 => matches!(first & 0x1F, 7 | 8),
        Codec::Hevc => matches!(first >> 1 & 0x3F, 32..=34),
        Codec::Mpeg2 => false,
    }
}

impl BmffAuSource {
    /// Octets bruts de `s` dans `raw`, par blocs ; `stopped` est consulté avant chacun. `Ok(Err(_))` :
    /// lecture en échec, état du fichier contrôlé.
    pub(crate) fn read_blocks<E>(
        &self,
        reader: &dyn ReadAt,
        s: &BmffSample,
        raw: &mut Vec<u8>,
        stopped: &dyn Fn() -> Result<(), E>,
    ) -> Result<Result<(), IoError>, E> {
        raw.clear();
        let size = match self
            .readable(s)
            .and_then(|()| self.check_sample(s))
            .and_then(|()| sample_bytes(s))
        {
            Ok(n) => n,
            Err(e) => return Ok(Err(e)),
        };
        while raw.len() < size {
            stopped()?;
            let from = raw.len();
            raw.resize(size.min(from + READ_BLOCK), 0);
            if let Err(e) = read_full(reader, s.offset + from as u64, &mut raw[from..]) {
                return Ok(self
                    .check_file()
                    .and_then(|()| self.check_sample(s))
                    .and(Err(e)));
            }
        }
        Ok(Ok(()))
    }

    /// Convertit l'échantillon `raw` dans `buf`, sans les jeux de son entrée.
    pub(crate) fn units(
        &self,
        s: &BmffSample,
        raw: &[u8],
        buf: &mut Vec<u8>,
    ) -> Result<SampleUnits, IoError> {
        buf.clear();
        let conf = self.conf_for(s.entry());
        let entry = conf
            .entry(s.entry())
            .ok_or(IoError::InvalidData(SAMPLE_INVALID))?;
        let (codec, n) = (entry.codec, entry.length_size);
        to_annex_b_with(codec, raw, n, None, buf, MAX_AU_BYTES).map_err(|e| convert_error(&e))?;
        let mut out = SampleUnits::default();
        let map = &mut out.map;
        if n == 0 {
            map.pieces.push((0, s.offset));
            map.known = buf.len() as u64;
            return Ok(out);
        }
        let (mut written, mut first) = (0u64, true);
        // Longueurs déjà contrôlées par la conversion.
        let _ = each_unit(raw, n, |u| {
            let start = written + START_CODE.len() as u64;
            let file = s.offset + u.start as u64;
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
                out.sets.push(raw[u.clone()].to_vec());
            }
            if std::mem::take(&mut first) && is_aud(codec, raw[u.start]) {
                out.head = START_CODE.len() + u.len();
            }
        });
        out.map.insert_at = out.head as u64;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
