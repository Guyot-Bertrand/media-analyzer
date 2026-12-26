//! Discontinuités déclarées d'une ressource segmentée (début d'un segment marqué
//! `EXT-X-DISCONTINUITY`, ou qui suit un segment perdu) : offsets d'octets virtuels, partagés
//! par l'index (`ma-ts`) et l'analyse TR 101 290, qui n'y lèvent ni défaut de continuité ni
//! défaut d'horodatage.
//!
//! La liste est fixée à la construction, puis seulement complétée ([`Discontinuities::push`]) :
//! un segment perdu à la lecture y ajoute le début du segment qui le suit. Chaque lecteur la
//! parcourt avec son curseur ([`DiscCursor`]), qui voit aussi les offsets ajoutés après sa
//! création, tant qu'il ne les a pas dépassés.
//!
//! Une discontinuité peut suivre un segment **perdu** ([`Discontinuities::push`],
//! [`Discontinuities::with_lost`]) : des octets manquent devant elle, ce qui n'est pas le cas d'une
//! jonction seulement déclarée.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

/// Offsets triés, sans doublon, où une discontinuité est déclarée (voir le module).
#[derive(Debug, Default)]
pub struct Discontinuities {
    /// (offset, octets perdus devant lui).
    offsets: Mutex<Vec<(u64, bool)>>,
    /// Segments perdus à la lecture ([`Discontinuities::push`]) : fin, début.
    lost: Mutex<BTreeMap<u64, u64>>,
    /// Génération : incrémentée à chaque ajout (un curseur ne relit la liste qu'à ce signal).
    generation: AtomicU64,
}

impl Discontinuities {
    /// Liste initiale (triée et dédoublonnée ici si besoin).
    #[must_use]
    pub fn new(declared: Vec<u64>) -> Arc<Self> {
        Self::with_lost(declared, &[])
    }

    /// [`Discontinuities::new`], celles de `lost` précédées de données perdues (ajoutées si
    /// `declared` ne les a pas).
    #[must_use]
    pub fn with_lost(declared: Vec<u64>, lost: &[u64]) -> Arc<Self> {
        let mut v: Vec<(u64, bool)> = declared.into_iter().map(|d| (d, false)).collect();
        v.extend(lost.iter().map(|&d| (d, true)));
        // Même offset : la perte l'emporte.
        v.sort_unstable_by_key(|&(d, lost)| (d, !lost));
        v.dedup_by_key(|d| d.0);
        Arc::new(Discontinuities {
            offsets: Mutex::new(v),
            lost: Mutex::new(BTreeMap::new()),
            generation: AtomicU64::new(0),
        })
    }

    /// Liste vide (ressource d'un seul tenant).
    #[must_use]
    pub fn empty() -> Arc<Self> {
        Self::new(Vec::new())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<(u64, bool)>> {
        self.offsets.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Ajoute la fin du segment perdu `lost`, où reprend la lecture. Un offset déjà présent est
    /// seulement marqué comme précédé d'une perte. Un offset en deçà du dernier est
    /// rangé à sa place (un segment perdu avant une discontinuité déclarée plus loin) ; un
    /// curseur qui l'a déjà dépassé ne le signale pas.
    pub fn push(&self, lost: Range<u64>) {
        let offset = lost.end;
        {
            let mut all = self.lost.lock().unwrap_or_else(PoisonError::into_inner);
            let start = all.entry(offset).or_insert(lost.start);
            *start = lost.start.min(*start);
        }
        let mut v = self.lock();
        match v.binary_search_by_key(&offset, |d| d.0) {
            Ok(at) if v[at].1 => return,
            Ok(at) => v[at].1 = true,
            Err(at) => v.insert(at, (offset, true)),
        }
        self.generation.fetch_add(1, Ordering::Release);
    }

    /// Copie des offsets, triés.
    #[must_use]
    pub fn to_vec(&self) -> Vec<u64> {
        self.lock().iter().map(|d| d.0).collect()
    }

    /// Première discontinuité au-delà de `offset` : (offset, octets perdus devant elle).
    #[must_use]
    pub fn next_after(&self, offset: u64) -> Option<(u64, bool)> {
        let v = self.lock();
        v.get(v.partition_point(|d| d.0 <= offset)).copied()
    }

    /// Fin du segment perdu à la lecture qui contient l'octet `offset`.
    #[must_use]
    pub fn lost_end(&self, offset: u64) -> Option<u64> {
        let all = self.lost.lock().unwrap_or_else(PoisonError::into_inner);
        all.range(offset.checked_add(1)?..)
            .find(|&(_, &start)| start <= offset)
            .map(|(&end, _)| end)
    }

    /// Vrai si `offset` est dans la liste.
    #[must_use]
    pub fn contains(&self, offset: u64) -> bool {
        self.lock().binary_search_by_key(&offset, |d| d.0).is_ok()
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
            local: self.lock().clone(),
            generation,
            next: 0,
            passed: None,
            lost: false,
        }
    }
}

/// Parcours de [`Discontinuities`] par un lecteur dont les offsets croissent.
#[derive(Debug)]
pub struct DiscCursor {
    list: Arc<Discontinuities>,
    /// Copie locale de la liste (relue quand sa génération change).
    local: Vec<(u64, bool)>,
    generation: u64,
    /// Premier offset de `local` pas encore signalé.
    next: usize,
    /// Dernier offset de paquet présenté.
    passed: Option<u64>,
    /// Une des discontinuités du dernier [`DiscCursor::hit`] vrai suit une perte.
    lost: bool,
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
            self.local.clone_from(&self.list.lock());
            self.next = match self.passed {
                Some(p) => self.local.partition_point(|d| d.0 <= p),
                None => 0,
            };
        }
        let mut hit = false;
        while let Some(&(_, lost)) = self.local.get(self.next).filter(|d| d.0 <= packet_offset) {
            self.next += 1;
            self.lost = lost || (hit && self.lost);
            hit = true;
        }
        self.passed = Some(self.passed.map_or(packet_offset, |p| p.max(packet_offset)));
        hit
    }

    /// Vrai si des octets sont perdus devant une des discontinuités du dernier [`Self::hit`]
    /// vrai (segment absent ou illisible), et non une simple jonction déclarée.
    #[must_use]
    pub fn lost(&self) -> bool {
        self.lost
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
    fn lost_segments_are_told_from_declared_junctions() {
        let d = Discontinuities::with_lost(vec![188, 376], &[376, 940]);
        assert_eq!(d.to_vec(), vec![188, 376, 940]);
        let mut c = d.cursor();
        for (at, lost) in [(188, false), (376, true)] {
            assert!(c.hit(at));
            assert_eq!(c.lost(), lost, "{at}");
        }
        assert_eq!(d.next_after(188), Some((376, true)));
        assert_eq!(d.next_after(940), None);
        // Segment perdu devant une jonction déjà déclarée, pas encore atteinte.
        let d = Discontinuities::new(vec![100, 500]);
        let mut c = d.cursor();
        assert!(c.hit(100) && !c.lost());
        d.push(300..500);
        assert_eq!(d.len(), 2);
        assert_eq!(
            [299, 300, 499, 500].map(|at| d.lost_end(at)),
            [None, Some(500), Some(500), None]
        );
        assert!(c.hit(500) && c.lost());
        // Franchies d'un coup : une perte suffit.
        let mut c = Discontinuities::with_lost(vec![200], &[100]).cursor();
        assert!(c.hit(300) && c.lost());
    }

    #[test]
    fn push_seen_by_existing_cursor() {
        let d = Discontinuities::new(vec![188]);
        let mut c = d.cursor();
        assert!(c.hit(188));
        assert!(!c.hit(376));
        d.push(900..940);
        assert!(!c.hit(752));
        assert!(c.hit(940));
        // Un ajout en deçà d'une discontinuité déclarée plus loin, pas encore atteint : vu.
        let d = Discontinuities::new(vec![5000]);
        let mut c = d.cursor();
        assert!(!c.hit(0));
        d.push(900..1000);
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
        d.push(50..100);
        assert_eq!(d.len(), 1);
        // En deçà de la position du curseur : rangé, mais pas signalé par ce curseur.
        d.push(400..500);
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
