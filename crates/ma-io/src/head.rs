//! Lecture de la tête d'une ressource pour la détection de son format : **seule** règle du
//! moteur (C27), utilisée par le registre de formats (`ma_open::Registry::probe`) et par
//! `ma_ts::probe`, qui ne peut pas appeler `ma-open` (`ma-open` dépend de `ma-ts`).

use std::io;

use crate::{FileSource, IoError, ReadAt};

/// Ressource ouverte par un résolveur (`ma_open::Resolver`). MVP : un fichier lu par lectures
/// positionnelles. M8 ajoute ses variantes (ressource HTTP, segment de playlist…) sans casser les
/// appelants (`#[non_exhaustive]`) ; un lecteur qui ne sait pas lire une variante la refuse.
#[non_exhaustive]
pub enum Source {
    File(FileSource),
}

impl std::fmt::Debug for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Source::File(s) => f.debug_tuple("File").field(&s.len()).finish(),
        }
    }
}

impl ReadAt for Source {
    fn len(&self) -> u64 {
        match self {
            Source::File(f) => f.len(),
        }
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        match self {
            Source::File(f) => f.read_at(offset, buf),
        }
    }
}

/// Octets lus au plus en tête d'une ressource pour en détecter le format.
pub const PROBE_BYTES: usize = 1 << 20;

/// Échec de l'ouverture ou de la lecture de la tête d'une ressource.
#[derive(Debug, thiserror::Error)]
pub enum HeadError {
    /// Ressource de taille nulle.
    #[error("ressource vide")]
    Empty,
    /// Ressource absente (`NotFound` du système).
    #[error("ressource absente")]
    NotFound,
    /// Droit de lecture refusé (`PermissionDenied` du système).
    #[error("accès refusé")]
    AccessDenied,
    /// Autre erreur d'entrée/sortie.
    #[error(transparent)]
    Io(IoError),
}

impl From<IoError> for HeadError {
    /// `PermissionDenied` ⇒ [`HeadError::AccessDenied`], `NotFound` ⇒ [`HeadError::NotFound`] ;
    /// le reste ⇒ [`HeadError::Io`]. Sert aussi à classer l'erreur d'ouverture de la ressource.
    fn from(e: IoError) -> HeadError {
        match e {
            IoError::Os(ref os) if os.kind() == io::ErrorKind::PermissionDenied => {
                HeadError::AccessDenied
            }
            IoError::Os(ref os) if os.kind() == io::ErrorKind::NotFound => HeadError::NotFound,
            other => HeadError::Io(other),
        }
    }
}

/// Lit les `max` premiers octets de `src` (tous s'il est plus court).
///
/// # Errors
/// [`HeadError::Empty`] si `src` est de taille nulle ; l'erreur de lecture sinon
/// ([`HeadError::AccessDenied`] pour un refus du système).
pub fn read_head(src: &dyn ReadAt, max: usize) -> Result<Vec<u8>, HeadError> {
    if src.is_empty() {
        return Err(HeadError::Empty);
    }
    let want = usize::try_from(src.len()).map_or(max, |n| n.min(max));
    let mut head = vec![0u8; want];
    let mut done = 0;
    while done < want {
        match src.read_at(done as u64, &mut head[done..])? {
            0 => break,
            n => done += n,
        }
    }
    head.truncate(done);
    Ok(head)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::MemSource;

    /// Source qui rend au plus `chunk` octets par lecture.
    struct Short(MemSource, usize);

    impl ReadAt for Short {
        fn len(&self) -> u64 {
            self.0.len()
        }
        fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
            let n = buf.len().min(self.1);
            self.0.read_at(offset, &mut buf[..n])
        }
    }

    #[test]
    fn head_is_bounded_and_complete() {
        let data: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
        let src = MemSource::new(data.clone());
        assert_eq!(read_head(&src, 1000).unwrap(), data[..1000]);
        assert_eq!(read_head(&src, 1 << 20).unwrap(), data);
        // Lectures courtes : la tête est quand même complète.
        assert_eq!(
            read_head(&Short(MemSource::new(data.clone()), 7), 3000).unwrap(),
            data[..3000]
        );
    }

    #[test]
    fn file_source_reads_like_its_file() {
        let dir = std::env::temp_dir().join(format!("ma-io-head-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("x.bin");
        std::fs::write(&path, b"abcdef").unwrap();
        let src = Source::File(FileSource::open(&path).unwrap());
        assert_eq!(src.len(), 6);
        assert_eq!(format!("{src:?}"), "File(6)");
        assert_eq!(read_head(&src, 4).unwrap(), b"abcd");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn empty_source_and_errors_are_classified() {
        assert!(matches!(
            read_head(&MemSource::new(Vec::new()), 10),
            Err(HeadError::Empty)
        ));
        let denied = io::Error::from(io::ErrorKind::PermissionDenied);
        assert!(matches!(
            HeadError::from(IoError::Os(denied)),
            HeadError::AccessDenied
        ));
        let missing = io::Error::from(io::ErrorKind::NotFound);
        assert!(matches!(
            HeadError::from(IoError::Os(missing)),
            HeadError::NotFound
        ));
        let other = io::Error::from(io::ErrorKind::InvalidInput);
        assert!(matches!(
            HeadError::from(IoError::Os(other)),
            HeadError::Io(IoError::Os(_))
        ));
        assert!(matches!(
            HeadError::from(IoError::Modified),
            HeadError::Io(IoError::Modified)
        ));
    }
}
