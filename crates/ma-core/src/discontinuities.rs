//! Discontinuités déclarées d'une ressource segmentée (début d'un segment marqué
//! `EXT-X-DISCONTINUITY`, ou qui suit un segment perdu) : offsets d'octets virtuels, partagés
//! par l'index (`ma-ts`) et l'analyse TR 101 290, qui n'y lèvent ni défaut de continuité ni
//! défaut d'horodatage.
//!
//! La liste est fixée à la construction, puis seulement complétée ([`Discontinuities::push`]) :
//! un segment perdu à la lecture y ajoute le début du segment qui le suit. Chaque lecteur la
//! parcourt avec son curseur ([`DiscCursor`]), qui voit aussi les offsets ajoutés après sa
//! création, tant qu'il ne les a pas dépassés.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

/// Offsets triés, sans doublon, où une discontinuité est déclarée (voir le module).
#[derive(Debug, Default)]
pub struct Discontinuities {
    offsets: Mutex<Vec<u64>>,
    /// Génération : incrémentée à chaque ajout (un curseur ne relit la liste qu'à ce signal).
    generation: AtomicU64,
}

impl Discontinuities {
    /// Liste initiale (triée et dédoublonnée ici si besoin).
    #[must_use]
    pub fn new(mut sorted: Vec<u64>) -> Arc<Self> {
        sorted.sort_unstable();
        sorted.dedup();
        Arc::new(Discontinuities {
            offsets: Mutex::new(sorted),
            generation: AtomicU64::new(0),
        })
    }

    /// Liste vide (ressource d'un seul tenant).
    #[must_use]
    pub fn empty() -> Arc<Self> {
        Self::new(Vec::new())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<u64>> {
        self.offsets.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Ajoute `offset`. Un offset déjà présent est ignoré. Un offset en deçà du dernier est
    /// rangé à sa place (un segment perdu avant une discontinuité déclarée plus loin) ; un
    /// curseur qui l'a déjà dépassé ne le signale pas.
    pub fn push(&self, offset: u64) {
        let mut v = self.lock();
        if let Err(at) = v.binary_search(&offset) {
            v.insert(at, offset);
            self.generation.fetch_add(1, Ordering::Release);
        }
    }

    /// Copie des offsets, triés.
    #[must_use]
    pub fn to_vec(&self) -> Vec<u64> {
        self.lock().clone()
    }

    /// Vrai si `offset` est dans la liste.
    #[must_use]
    pub fn contains(&self, offset: u64) -> bool {
        self.lock().binary_search(&offset).is_ok()
    }

    /// Nombre d'offsets.
    #[must_use]
    pub fn len(&self) -> usize {
        self.lock().len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Curseur d'un lecteur qui avance dans la ressource.
    #[must_use]
    pub fn cursor(self: &Arc<Self>) -> DiscCursor {
        let generation = self.generation.load(Ordering::Acquire);
        DiscCursor {
            list: Arc::clone(self),
            local: self.to_vec(),
            generation,
            next: 0,
            passed: None,
        }
    }
}

/// Parcours de [`Discontinuities`] par un lecteur dont les offsets croissent.
#[derive(Debug)]
pub struct DiscCursor {
    list: Arc<Discontinuities>,
    /// Copie locale de la liste (relue quand sa génération change).
    local: Vec<u64>,
    generation: u64,
    /// Premier offset de `local` pas encore signalé.
    next: usize,
    /// Dernier offset de paquet présenté.
    passed: Option<u64>,
}

impl DiscCursor {
    /// Vrai au premier paquet (offset `packet_offset`, croissant d'un appel à l'autre) qui
    /// atteint ou dépasse une discontinuité pas encore signalée : il y a une discontinuité `d`
    /// telle que `précédent < d ≤ packet_offset`. Plusieurs franchies d'un coup ne donnent
    /// qu'un vrai. O(1) amorti (la liste n'est relue qu'après un ajout).
    pub fn hit(&mut self, packet_offset: u64) -> bool {
        let generation = self.list.generation.load(Ordering::Acquire);
        if generation != self.generation {
            self.generation = generation;
            self.local = self.list.to_vec();
            self.next = match self.passed {
                Some(p) => self.local.partition_point(|&d| d <= p),
                None => 0,
            };
        }
        let mut hit = false;
        while self.next < self.local.len() && self.local[self.next] <= packet_offset {
            self.next += 1;
            hit = true;
        }
        self.passed = Some(self.passed.map_or(packet_offset, |p| p.max(packet_offset)));
        hit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_hits_each_once() {
        let d = Discontinuities::new(vec![376, 0, 1880, 376]);
        assert_eq!(d.to_vec(), vec![0, 376, 1880]);
        let mut c = d.cursor();
        let hits: Vec<u64> = (0..20u64).map(|i| i * 188).filter(|&p| c.hit(p)).collect();
        assert_eq!(hits, vec![0, 376, 1880]);
        // Un offset entre deux paquets est signalé au paquet suivant.
        let d = Discontinuities::new(vec![200]);
        let mut c = d.cursor();
        assert!(!c.hit(0));
        assert!(!c.hit(188 - 1));
        assert!(c.hit(376));
        assert!(!c.hit(564));
        // Deux franchies d'un coup : un seul vrai.
        let d = Discontinuities::new(vec![10, 20]);
        let mut c = d.cursor();
        assert!(c.hit(100));
        assert!(!c.hit(200));
        assert!(!Discontinuities::empty().cursor().hit(0));
    }

    #[test]
    fn push_seen_by_existing_cursor() {
        let d = Discontinuities::new(vec![188]);
        let mut c = d.cursor();
        assert!(c.hit(188));
        assert!(!c.hit(376));
        d.push(940);
        assert!(!c.hit(752));
        assert!(c.hit(940));
        // Un ajout en deçà d'une discontinuité déclarée plus loin, pas encore atteint : vu.
        let d = Discontinuities::new(vec![5000]);
        let mut c = d.cursor();
        assert!(!c.hit(0));
        d.push(1000);
        assert_eq!(d.to_vec(), vec![1000, 5000]);
        assert!(c.hit(1128));
        assert!(!c.hit(2000));
        assert!(c.hit(5000));
    }

    #[test]
    fn push_backwards_ignored() {
        let d = Discontinuities::new(vec![100]);
        let mut c = d.cursor();
        assert!(!c.hit(0));
        assert!(c.hit(1000));
        // Doublon : ignoré.
        d.push(100);
        assert_eq!(d.len(), 1);
        // En deçà de la position du curseur : rangé, mais pas signalé par ce curseur.
        d.push(500);
        assert!(d.contains(500));
        assert!(!c.hit(1188));
        assert!(!c.hit(1376));
        // Un curseur neuf le voit.
        let mut fresh = d.cursor();
        assert!(fresh.hit(100));
        assert!(fresh.hit(500));
        assert!(!fresh.hit(1000));
    }
}
