//! Fichiers lus entiers d'un serveur sans lecture partielle ([`WholeFiles`]) : un tel serveur
//! répond à toute plage par la ressource entière, qui n'est donc demandée qu'une fois.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex, PoisonError};

use ma_store::{SegCache, StoreError};
use url::Url;

/// Fichiers entiers gardés sur disque, par URL, dans un cache de segments **qui leur est propre**
/// ([`ma_store::SegCache`] : une clé par fichier, place comptée dans la borne de l'espace de
/// travail, moins récemment lus libérés d'abord). Rempli par la lecture d'un `sidx`
/// ([`crate::ott::read_sidx_index`]) ; les segments du même fichier s'y lisent par plage.
#[derive(Debug)]
pub struct WholeFiles {
    cache: Arc<SegCache>,
    files: Mutex<Files>,
}

#[derive(Debug, Default)]
struct Files {
    /// Clé et taille de chaque fichier mis en cache (peut-être libéré depuis).
    by_url: HashMap<Url, (u32, u64)>,
    /// Prochaine clé, jamais réattribuée.
    next: u32,
}

impl WholeFiles {
    /// `cache` ne doit servir à rien d'autre (ses clés sont attribuées ici).
    #[must_use]
    pub fn new(cache: Arc<SegCache>) -> WholeFiles {
        WholeFiles {
            cache,
            files: Mutex::new(Files::default()),
        }
    }

    fn entry(&self, url: &Url) -> Option<(u32, u64)> {
        let files = self.files.lock().unwrap_or_else(PoisonError::into_inner);
        files.by_url.get(url).copied()
    }

    /// Taille du fichier `url` s'il a été gardé.
    #[must_use]
    pub fn size(&self, url: &Url) -> Option<u64> {
        self.entry(url).map(|(_, len)| len)
    }

    /// Octets `range` du fichier `url` ; `None` s'il n'est pas (ou plus) en cache, si la plage
    /// en sort (rien n'est alors alloué) ou si le cache est illisible : à relire du serveur.
    #[must_use]
    pub fn read(&self, url: &Url, range: Range<u64>) -> Option<Vec<u8>> {
        let (key, len) = self.entry(url)?;
        if range.end > len {
            return None;
        }
        let n = usize::try_from(range.end.checked_sub(range.start)?).ok()?;
        let mut buf = vec![0; n];
        match self.cache.read_at(key, range.start, &mut buf) {
            Ok(Some(got)) if got == n => Some(buf),
            _ => None,
        }
    }

    /// Garde le corps entier `bytes` de `url`.
    ///
    /// # Errors
    /// Celles de [`SegCache::put`] (`WorkspaceFull` : fichier non gardé).
    pub fn put(&self, url: &Url, bytes: &[u8]) -> Result<(), StoreError> {
        let len = bytes.len() as u64;
        let key = {
            let mut files = self.files.lock().unwrap_or_else(PoisonError::into_inner);
            match files.by_url.get(url) {
                Some(&(key, l)) if l == len => key,
                // Nouveau fichier, ou taille changée sur le serveur : clé neuve (l'ancien
                // fichier sera libéré comme le moins récemment lu).
                _ => {
                    let key = files.next;
                    files.next = key.checked_add(1).ok_or(StoreError::WorkspaceFull)?;
                    files.by_url.insert(url.clone(), (key, len));
                    key
                }
            }
        };
        self.cache.put(key, bytes)
    }
}

#[cfg(test)]
mod tests {
    use ma_store::Workspace;

    use super::*;

    #[test]
    fn keeps_each_file_by_url() {
        let ws = Arc::new(Workspace::temporary().unwrap());
        let files = WholeFiles::new(ws.create_seg_cache().unwrap());
        let [a, b, c] = ["a", "b", "c"].map(|n| Url::parse(&format!("http://h/{n}")).unwrap());
        assert_eq!(files.read(&a, 0..1), None);
        files.put(&a, b"0123").unwrap();
        files.put(&b, b"xy").unwrap();
        assert_eq!(files.read(&a, 1..3).unwrap(), b"12");
        // Hors du fichier, plage inversée.
        assert_eq!(files.read(&a, 3..5), None);
        assert_eq!(files.read(&a, 0..u64::MAX), None);
        #[allow(clippy::reversed_empty_ranges)]
        let reversed = 3..1;
        assert_eq!(files.read(&a, reversed), None);
        // Taille changée : les nouveaux octets, sans toucher aux autres fichiers.
        files.put(&a, b"new content").unwrap();
        files.put(&c, b"z").unwrap();
        assert_eq!(files.read(&a, 0..3).unwrap(), b"new");
        assert_eq!(files.size(&a), Some(11));
        assert_eq!(files.read(&b, 0..2).unwrap(), b"xy");
        assert_eq!(files.read(&c, 0..1).unwrap(), b"z");
    }
}
