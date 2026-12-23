//! [`ma_bmff::ByteSource`] sur une source de `ma-io` ([`ReadAt`]) : lectures annulables, pièces
//! déjà lues gardées en mémoire (tête de la ressource, en-têtes du premier niveau, `moov`), pour
//! que la lecture de l'arbre et des tables ne refasse aucune lecture (une requête par lecture sur
//! une ressource HTTP).

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use ma_bmff::{ByteSource, ReadError};
use ma_io::{IoError, ReadAt};

use crate::es_file::read_full;

/// Source d'octets de l'indexation d'un fichier BMFF (voir le module).
pub(crate) struct BmffBytes<'a> {
    src: &'a dyn ReadAt,
    cancel: &'a AtomicBool,
    /// Pièces gardées : offset et octets, sans recouvrement imposé.
    pieces: Vec<(u64, Vec<u8>)>,
    /// Dernière erreur de la source, rendue à l'appelant ([`ReadError`] n'en garde que le genre).
    error: Mutex<Option<IoError>>,
}

impl<'a> BmffBytes<'a> {
    pub(crate) fn new(src: &'a dyn ReadAt, cancel: &'a AtomicBool) -> BmffBytes<'a> {
        BmffBytes {
            src,
            cancel,
            pieces: Vec::new(),
            error: Mutex::new(None),
        }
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
}
