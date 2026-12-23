//! Source d'octets à accès direct : un fichier, une tranche en mémoire, une ressource distante
//! lue par plages.

use std::fmt;

/// Erreur de lecture d'une [`ByteSource`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadError {
    /// Lecture au-delà de la fin de la source.
    Eof,
    /// Lecture annulée par l'appelant.
    Cancelled,
    /// Erreur d'entrée-sortie (genre seulement : le message reste à l'appelant).
    Io { kind: std::io::ErrorKind },
    /// Octets qui ne sont pas la structure attendue (par exemple un échantillon d'événement qui
    /// n'est ni `emib` ni `emeb`).
    Invalid,
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReadError::Eof => f.write_str("lecture au-delà de la fin de la source"),
            ReadError::Cancelled => f.write_str("lecture annulée"),
            ReadError::Io { kind } => write!(f, "erreur d'entrée-sortie : {kind}"),
            ReadError::Invalid => f.write_str("structure invalide"),
        }
    }
}

impl std::error::Error for ReadError {}

impl From<std::io::Error> for ReadError {
    fn from(e: std::io::Error) -> ReadError {
        if e.kind() == std::io::ErrorKind::UnexpectedEof {
            ReadError::Eof
        } else {
            ReadError::Io { kind: e.kind() }
        }
    }
}

/// Octets lus à un offset donné. Une lecture remplit tout `buf` ou échoue ([`ReadError::Eof`]
/// si `offset + buf.len()` dépasse [`ByteSource::len`]).
///
/// `[u8]` et `Vec<u8>` l'implémentent ; une tranche se passe en `&&[u8]` (`&bytes.as_slice()`)
/// pour devenir un `&dyn ByteSource`.
pub trait ByteSource {
    /// Taille de la source, en octets.
    fn len(&self) -> u64;
    /// Lit `buf.len()` octets à partir de `offset`.
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<(), ReadError>;
    /// Source vide.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl ByteSource for [u8] {
    fn len(&self) -> u64 {
        self.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<(), ReadError> {
        let start = usize::try_from(offset).map_err(|_| ReadError::Eof)?;
        let end = start.checked_add(buf.len()).ok_or(ReadError::Eof)?;
        let src = self.get(start..end).ok_or(ReadError::Eof)?;
        buf.copy_from_slice(src);
        Ok(())
    }
}

impl ByteSource for Vec<u8> {
    fn len(&self) -> u64 {
        self.as_slice().len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<(), ReadError> {
        self.as_slice().read_at(offset, buf)
    }
}

impl<T: ByteSource + ?Sized> ByteSource for &T {
    fn len(&self) -> u64 {
        (**self).len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<(), ReadError> {
        (**self).read_at(offset, buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slice_reads_within_bounds_only() {
        let b: &[u8] = &[1, 2, 3, 4];
        let mut buf = [0; 2];
        b.read_at(2, &mut buf).unwrap();
        assert_eq!(buf, [3, 4]);
        assert_eq!(b.read_at(3, &mut buf), Err(ReadError::Eof));
        assert_eq!(b.read_at(u64::MAX, &mut buf), Err(ReadError::Eof));
        let mut none = [];
        assert_eq!(b.read_at(4, &mut none), Ok(()));
        assert_eq!(ByteSource::len(&b), 4);
    }
}
