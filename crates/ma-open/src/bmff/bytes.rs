//! [`ma_bmff::ByteSource`] sur une source de `ma-io` ([`ReadAt`]) : lectures annulables, pièces
//! déjà lues gardées en mémoire (tête de la ressource, en-têtes du premier niveau, `moov`), pour
//! que la lecture de l'arbre et des tables ne refasse aucune lecture (une requête par lecture sur
//! une ressource HTTP). Lecture anticipée par blocs en option ([`BmffBytes::read_ahead`]) : les
//! en-têtes successifs d'un fichier fragmenté (`styp`, `sidx`, `moof`, en-tête du `mdat`) tiennent
//! alors en une requête par fragment.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use ma_bmff::{ByteSource, ReadError};
use ma_io::{IoError, ReadAt};

use crate::es_file::read_full;

/// Lecture anticipée : taille de bloc, dernier bloc lu (offset, octets).
type Block = (usize, Mutex<(u64, Vec<u8>)>);

/// Source d'octets de l'indexation d'un fichier BMFF (voir le module).
pub(crate) struct BmffBytes<'a> {
    src: &'a dyn ReadAt,
    cancel: &'a AtomicBool,
    /// Pièces gardées : offset et octets, sans recouvrement imposé.
    pieces: Vec<(u64, Vec<u8>)>,
    /// Dernière erreur de la source, rendue à l'appelant ([`ReadError`] n'en garde que le genre).
    error: Mutex<Option<IoError>>,
    /// Lecture anticipée : taille de bloc et dernier bloc lu (offset, octets).
    ahead: Option<Block>,
    /// Fin des blocs de la lecture anticipée (fin du segment lu d'une variante : un bloc ne
    /// déborde pas sur le segment suivant, dont l'échec serait pris pour celui du segment lu).
    limit: AtomicU64,
}

impl<'a> BmffBytes<'a> {
    pub(crate) fn new(src: &'a dyn ReadAt, cancel: &'a AtomicBool) -> BmffBytes<'a> {
        BmffBytes {
            src,
            cancel,
            pieces: Vec::new(),
            error: Mutex::new(None),
            ahead: None,
            limit: AtomicU64::new(u64::MAX),
        }
    }

    /// Les blocs de la lecture anticipée s'arrêtent à `limit` (une lecture demandée au-delà
    /// reste entière).
    pub(crate) fn set_limit(&self, limit: u64) {
        self.limit.store(limit, Ordering::Relaxed);
    }

    /// Lit par blocs de `block` octets (au moins), le dernier gardé : une lecture plus courte
    /// qu'un bloc hors du dernier bloc en lit un nouveau à partir de son offset.
    pub(crate) fn read_ahead(mut self, block: usize) -> BmffBytes<'a> {
        self.ahead = Some((block, Mutex::new((0, Vec::new()))));
        self
    }

    /// Garde `bytes`, lus à `offset`.
    pub(crate) fn keep(&mut self, offset: u64, bytes: Vec<u8>) {
        if !bytes.is_empty() {
            self.pieces.push((offset, bytes));
        }
    }

    /// Lit `len` octets à `offset` (bornés à la fin de la source) et les garde.
    pub(crate) fn fetch(&mut self, offset: u64, len: u64) -> Result<(), ReadError> {
        let end = offset.saturating_add(len).min(self.src.len());
        if offset >= end || self.cached(offset, end).is_some() {
            return Ok(());
        }
        let n = usize::try_from(end - offset).map_err(|_| ReadError::Eof)?;
        let mut buf = vec![0u8; n];
        self.read_at(offset, &mut buf)?;
        self.keep(offset, buf);
        Ok(())
    }

    /// Pièce qui couvre `[start, end)` : son offset et ses octets.
    fn cached(&self, start: u64, end: u64) -> Option<(u64, &[u8])> {
        self.pieces.iter().find_map(|(at, b)| {
            (*at <= start && end <= at.saturating_add(b.len() as u64))
                .then_some((*at, b.as_slice()))
        })
    }

    /// Genre de l'erreur de la source qui a fait échouer la dernière lecture, sans la retirer
    /// (copie de [`IoError::Net`] et [`IoError::Truncated`] seulement ; les autres rendent
    /// `InvalidData`).
    pub(crate) fn peek_error(&self) -> Option<IoError> {
        let e = self
            .error
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        e.as_ref().map(|e| match e {
            IoError::Net { kind, url } => IoError::Net {
                kind: kind.clone(),
                url: url.clone(),
            },
            IoError::Truncated {
                expected_len,
                actual_len,
            } => IoError::Truncated {
                expected_len: *expected_len,
                actual_len: *actual_len,
            },
            _ => IoError::InvalidData("mp4-structure"),
        })
    }

    /// Erreur de la source qui a fait échouer la dernière lecture (rendue une fois).
    pub(crate) fn take_error(&self) -> Option<IoError> {
        self.error
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }
}

impl ByteSource for BmffBytes<'_> {
    fn len(&self) -> u64 {
        self.src.len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<(), ReadError> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(ReadError::Cancelled);
        }
        let end = offset.checked_add(buf.len() as u64).ok_or(ReadError::Eof)?;
        if end > self.src.len() {
            return Err(ReadError::Eof);
        }
        if let Some((at, b)) = self.cached(offset, end) {
            let from = usize::try_from(offset - at).map_err(|_| ReadError::Eof)?;
            buf.copy_from_slice(&b[from..from + buf.len()]);
            return Ok(());
        }
        if let Some((block, last)) = &self.ahead
            && buf.len() < *block
        {
            let mut last = last
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let covered = last.0 <= offset && end <= last.0.saturating_add(last.1.len() as u64);
            if !covered {
                let room = self
                    .limit
                    .load(Ordering::Relaxed)
                    .saturating_sub(offset)
                    .max(buf.len() as u64);
                let n = (*block as u64).min(room).min(self.src.len() - offset);
                let mut b = vec![0u8; usize::try_from(n).map_err(|_| ReadError::Eof)?];
                self.read_source(offset, &mut b)?;
                *last = (offset, b);
            }
            let from = usize::try_from(offset - last.0).map_err(|_| ReadError::Eof)?;
            buf.copy_from_slice(&last.1[from..from + buf.len()]);
            return Ok(());
        }
        self.read_source(offset, buf)
    }
}

impl BmffBytes<'_> {
    /// Lecture de la source, erreur gardée pour [`Self::take_error`].
    fn read_source(&self, offset: u64, buf: &mut [u8]) -> Result<(), ReadError> {
        read_full(self.src, offset, buf).map_err(|e| {
            let kind = match &e {
                IoError::Truncated { .. } => std::io::ErrorKind::UnexpectedEof,
                IoError::Os(os) => os.kind(),
                _ => std::io::ErrorKind::Other,
            };
            *self
                .error
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(e);
            ReadError::Io { kind }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ma_io::testing::MemSource;

    #[test]
    fn kept_pieces_are_served_without_reading() {
        let data: Vec<u8> = (0..=255).collect();
        let mem = MemSource::new(data);
        let cancel = AtomicBool::new(false);
        let mut b = BmffBytes::new(&mem, &cancel);
        b.fetch(10, 20).unwrap();
        assert_eq!(mem.calls(), 1);
        let mut buf = [0u8; 5];
        b.read_at(12, &mut buf).unwrap();
        assert_eq!(buf, [12, 13, 14, 15, 16]);
        assert_eq!(mem.calls(), 1);
        b.read_at(100, &mut buf).unwrap();
        assert_eq!(mem.calls(), 2);
        assert_eq!(b.read_at(254, &mut buf), Err(ReadError::Eof));
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(b.read_at(12, &mut buf), Err(ReadError::Cancelled));
    }

    #[test]
    fn read_ahead_serves_neighbouring_reads_from_one_block() {
        let data: Vec<u8> = (0..=255).collect();
        let mem = MemSource::new(data);
        let cancel = AtomicBool::new(false);
        let b = BmffBytes::new(&mem, &cancel).read_ahead(64);
        let mut buf = [0u8; 8];
        b.read_at(10, &mut buf).unwrap();
        b.read_at(60, &mut buf).unwrap();
        assert_eq!(buf, [60, 61, 62, 63, 64, 65, 66, 67]);
        assert_eq!(mem.calls(), 1);
        // Au-delà du bloc : un nouveau bloc, borné à la fin de la source.
        b.read_at(70, &mut buf).unwrap();
        assert_eq!(mem.calls(), 2);
        b.read_at(250, &mut [0u8; 6]).unwrap();
        assert_eq!(mem.calls(), 3);
        // Lecture d'au moins un bloc : directe.
        let mut big = [0u8; 100];
        b.read_at(0, &mut big).unwrap();
        assert_eq!(big[99], 99);
        assert_eq!(mem.calls(), 4);
    }
}
