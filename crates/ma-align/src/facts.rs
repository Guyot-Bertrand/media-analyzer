//! Ce qu'une requête d'alignement lit d'une piste en dehors de ses unités, gardé par
//! publication ([`FactsCache`]).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use ma_core::TrackSegment;
use ma_store::{Store, StoreError, Untimed};

/// Segments validés d'une piste et décompte de ses unités sans `time`.
#[derive(Debug, Clone)]
pub struct TrackFacts {
    /// Segments validés, par numéro croissant.
    pub segs: Arc<Vec<TrackSegment>>,
    /// Toutes les unités sans `time` de la piste (`untimed_between` inutile s'il n'y en a
    /// aucune, cas courant).
    pub untimed: Untimed,
}

/// Pistes lues, par identifiant.
type ByTrack = HashMap<u32, TrackFacts>;

/// Segments et décompte des unités sans `time` de chaque piste lus en base, gardés tant que la
/// génération des unités validées ([`Store::track_units_generation`]) ne change pas : une
/// lecture par piste et par publication qui en écrit, jamais à chaque requête.
#[derive(Debug, Default)]
pub struct FactsCache {
    /// Génération lue et pistes lues depuis.
    inner: Mutex<(u64, ByTrack)>,
}

impl FactsCache {
    /// Segments validés de la piste `track` et son décompte d'unités sans `time`, au moins ceux
    /// de la génération lue à l'appel (à appeler **après** la lecture de l'horizon de la piste).
    ///
    /// # Errors
    /// Lecture en base.
    pub fn get(&self, store: &Store, track: u32) -> Result<TrackFacts, StoreError> {
        let g = store.track_units_generation();
        {
            let c = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            if c.0 == g
                && let Some(v) = c.1.get(&track)
            {
                return Ok(v.clone());
            }
        }
        // Lu hors du verrou : les requêtes d'alignement ne s'attendent pas.
        let v = TrackFacts {
            segs: Arc::new(store.track_segments(track)?),
            untimed: store.untimed_total(track)?,
        };
        let mut c = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if g > c.0 {
            *c = (g, HashMap::new());
        }
        if c.0 == g {
            c.1.insert(track, v.clone());
        }
        Ok(v)
    }
}
