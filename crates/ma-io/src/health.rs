//! État d'une source vu par ses lecteurs (modifiée, tronquée), partagé par les lecteurs d'une
//! même ressource : un lecteur le voit dès qu'un autre l'a constaté.
//!
//! - `Modified` : définitif, toute lecture suivante est refusée.
//! - `Truncated` : la taille constatée devient une borne ; une lecture qui la dépasse est refusée
//!   sans lecture, celles d'avant restent servies.
//!
//! Le contrôle ([`SourceHealth::revalidate`]) se fait à l'ouverture, après toute lecture en échec
//! et toutes les [`REVALIDATE_EVERY`] lectures ([`SourceHealth::tick`]).

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use crate::{IoError, Source};

/// Lectures entre deux contrôles de la source (`check_unchanged` : `fstat` et `stat`, quelques
/// microsecondes en local ; servis par le cache d'attributs en NFS). Une demande de navigation
/// envoie de l'ordre d'un GOP d'AU : environ un contrôle par saut.
pub const REVALIDATE_EVERY: u32 = 32;
/// Aucune troncature constatée.
const NO_LIMIT: u64 = u64::MAX;

/// État constaté d'une source (voir la documentation du module).
#[derive(Debug)]
pub struct SourceHealth {
    reads: AtomicU32,
    modified: AtomicBool,
    /// Taille après troncature, `NO_LIMIT` sinon.
    limit: AtomicU64,
    /// Taille d'ouverture rapportée par la troncature (pour l'erreur de [`SourceHealth::gate`]).
    expected_len: AtomicU64,
}

impl Default for SourceHealth {
    fn default() -> Self {
        Self::new()
    }
}

impl SourceHealth {
    #[must_use]
    pub fn new() -> Self {
        SourceHealth {
            reads: AtomicU32::new(0),
            modified: AtomicBool::new(false),
            limit: AtomicU64::new(NO_LIMIT),
            expected_len: AtomicU64::new(0),
        }
    }

    /// Compte une lecture ; vrai toutes les [`REVALIDATE_EVERY`] lectures (contrôle à faire
    /// avant la lecture).
    pub fn tick(&self) -> bool {
        self.reads.fetch_add(1, Ordering::Relaxed) % REVALIDATE_EVERY == REVALIDATE_EVERY - 1
    }

    /// Contrôle `src` et retient le résultat (`Modified` définitif, taille tronquée en borne).
    /// Une autre erreur (métadonnées illisibles, réseau) est rendue telle quelle, sans marquer
    /// la source.
    ///
    /// # Errors
    /// `Modified`, ou l'erreur du contrôle autre qu'une troncature.
    pub fn revalidate(&self, src: &Source) -> Result<(), IoError> {
        self.record(src.check_unchanged())
    }

    /// [`SourceHealth::revalidate`] qu'on peut arrêter.
    ///
    /// # Errors
    /// Celles de [`SourceHealth::revalidate`] ; `Cancelled` si `stop` est levé.
    pub fn revalidate_until(&self, src: &Source, stop: &AtomicBool) -> Result<(), IoError> {
        self.record(src.check_unchanged_until(stop))
    }

    /// [`SourceHealth::revalidate_until`], une troncature comprise.
    ///
    /// # Errors
    /// Celles de [`SourceHealth::revalidate_until`] ; `Truncated`.
    pub fn intact_until(&self, src: &Source, stop: &AtomicBool) -> Result<(), IoError> {
        self.revalidate_until(src, stop)?;
        self.gate(NO_LIMIT)
    }

    fn record(&self, checked: Result<(), IoError>) -> Result<(), IoError> {
        match checked {
            Err(IoError::Modified) => {
                self.modified.store(true, Ordering::Relaxed);
                Err(IoError::Modified)
            }
            Err(IoError::Truncated {
                expected_len,
                actual_len,
            }) => {
                self.expected_len.fetch_max(expected_len, Ordering::Relaxed);
                self.limit.fetch_min(actual_len, Ordering::Relaxed);
                Ok(())
            }
            other => other,
        }
    }

    /// Refuse sans lecture une lecture dont l'octet de fin est `end` : `Modified` si la source a
    /// été vue modifiée, `Truncated` si `end` dépasse la troncature connue. Atomiques seulement
    /// (ni lecture, ni E/S).
    ///
    /// # Errors
    /// `Modified`, `Truncated`.
    pub fn gate(&self, end: u64) -> Result<(), IoError> {
        if self.modified.load(Ordering::Relaxed) {
            return Err(IoError::Modified);
        }
        let limit = self.limit.load(Ordering::Relaxed);
        if end > limit {
            return Err(IoError::Truncated {
                expected_len: self.expected_len.load(Ordering::Relaxed),
                actual_len: limit,
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::testing::{MemSource, TruncatingSource};
    use crate::{IoError, Source};

    fn truncated(len: usize, cut: u64) -> Source {
        Source::Segmented(Arc::new(TruncatingSource::new(
            MemSource::new(vec![0; len]),
            cut,
        )))
    }

    #[test]
    fn health_truncated_sets_limit() {
        let h = SourceHealth::new();
        let src = truncated(1000, 600);
        assert!(h.gate(1000).is_ok());
        assert!(h.intact_until(&src, &AtomicBool::new(false)).is_err());
        assert!(h.revalidate(&src).is_ok());
        assert!(h.gate(600).is_ok());
        assert!(matches!(
            h.gate(601),
            Err(IoError::Truncated {
                expected_len: 1000,
                actual_len: 600
            })
        ));
    }

    #[test]
    fn health_modified_sticks() {
        let h = SourceHealth::new();
        let src = Source::Http(Arc::new(ModifiedSource));
        assert!(matches!(h.revalidate(&src), Err(IoError::Modified)));
        assert!(matches!(h.gate(0), Err(IoError::Modified)));
        assert!(matches!(h.gate(0), Err(IoError::Modified)));
    }

    #[test]
    fn health_tick_every_32() {
        assert_eq!(REVALIDATE_EVERY, 32);
        let h = SourceHealth::new();
        let ticks: Vec<bool> = (0..64).map(|_| h.tick()).collect();
        for (i, t) in ticks.iter().enumerate() {
            assert_eq!(*t, i == 31 || i == 63, "lecture {}", i + 1);
        }
    }

    #[test]
    fn health_passes_other_errors() {
        let h = SourceHealth::new();
        let src = Source::Http(Arc::new(NetSource));
        assert!(matches!(h.revalidate(&src), Err(IoError::Net { .. })));
        // Une erreur réseau ne marque pas la source.
        assert!(h.gate(u64::MAX).is_ok());
    }

    /// Source toujours vue modifiée.
    #[derive(Debug)]
    struct ModifiedSource;
    impl crate::ReadAt for ModifiedSource {
        fn len(&self) -> u64 {
            0
        }
        fn read_at(&self, _: u64, _: &mut [u8]) -> Result<usize, IoError> {
            Ok(0)
        }
    }
    impl crate::SourceImpl for ModifiedSource {
        fn check_unchanged(&self) -> Result<(), IoError> {
            Err(IoError::Modified)
        }
        fn locality(&self) -> crate::Locality {
            crate::Locality::Remote
        }
    }

    /// Source dont le contrôle échoue sur le réseau.
    #[derive(Debug)]
    struct NetSource;
    impl crate::ReadAt for NetSource {
        fn len(&self) -> u64 {
            0
        }
        fn read_at(&self, _: u64, _: &mut [u8]) -> Result<usize, IoError> {
            Ok(0)
        }
    }
    impl crate::SourceImpl for NetSource {
        fn check_unchanged(&self) -> Result<(), IoError> {
            Err(IoError::Net {
                kind: crate::NetErrorKind::Unreachable,
                url: "http://h/".into(),
            })
        }
        fn locality(&self) -> crate::Locality {
            crate::Locality::Remote
        }
    }
}
