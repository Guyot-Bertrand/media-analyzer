//! Messages d'un contrôle bornés par endroit (variante ou rendu) et par identifiant, avec une
//! borne totale : un serveur qui refuse tout ne remplit ni la mémoire ni le rapport, et chaque
//! variante fautive garde ses messages.

use std::collections::BTreeMap;

use ma_core::Severity;

/// Messages gardés au plus par endroit et par identifiant.
pub(super) const MAX_PER_PLACE: u64 = ma_hls::MAX_FINDINGS_PER_MESSAGE as u64;
/// Messages gardés au plus par contrôle, tous endroits confondus.
pub(super) const MAX_PER_CONTROL: u64 = 20_000;

/// Ce qui a été écarté d'un message en un endroit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Omitted<K> {
    pub(super) place: K,
    pub(super) id: &'static str,
    pub(super) count: u64,
    /// La plus grave des messages écartés.
    pub(super) severity: Severity,
}

/// La plus grave de deux gravités.
pub(super) fn worst(a: Severity, b: Severity) -> Severity {
    match (a, b) {
        (Severity::Error, _) | (_, Severity::Error) => Severity::Error,
        (Severity::Warning, _) | (_, Severity::Warning) => Severity::Warning,
        _ => Severity::Info,
    }
}

/// Messages gardés, et ce qui a été écarté.
#[derive(Debug)]
struct Count<K> {
    kept: u64,
    omitted: Option<Omitted<K>>,
}

/// Comptes d'un contrôle ; `K` : l'endroit (variante ou rendu, Representation).
#[derive(Debug)]
pub(super) struct Capped<K> {
    kept: u64,
    places: BTreeMap<(K, &'static str), Count<K>>,
}

impl<K: Ord + Copy> Capped<K> {
    pub(super) fn new() -> Capped<K> {
        Capped {
            kept: 0,
            places: BTreeMap::new(),
        }
    }

    /// Le message `id` en `place` est à garder ; sinon il est compté écarté.
    pub(super) fn admit(&mut self, place: K, id: &'static str, severity: Severity) -> bool {
        let c = self.places.entry((place, id)).or_insert(Count {
            kept: 0,
            omitted: None,
        });
        if c.kept < MAX_PER_PLACE && self.kept < MAX_PER_CONTROL {
            c.kept += 1;
            self.kept += 1;
            return true;
        }
        let o = c.omitted.get_or_insert(Omitted {
            place,
            id,
            count: 0,
            severity,
        });
        o.count += 1;
        o.severity = worst(o.severity, severity);
        false
    }

    /// Ce qui a été écarté, un par endroit et par identifiant ; remet les comptes à zéro.
    pub(super) fn take_omitted(&mut self) -> Vec<Omitted<K>> {
        self.kept = 0;
        std::mem::take(&mut self.places)
            .into_values()
            .filter_map(|c| c.omitted)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_place_has_its_own_cap_and_worst_severity() {
        let mut c = Capped::new();
        for place in 0..2u32 {
            for _ in 0..MAX_PER_PLACE {
                assert!(c.admit(place, "a", Severity::Info));
            }
        }
        assert!(!c.admit(1, "a", Severity::Info));
        assert!(!c.admit(1, "a", Severity::Error));
        assert!(!c.admit(1, "a", Severity::Warning));
        assert!(c.admit(1, "b", Severity::Info));
        assert_eq!(
            c.take_omitted(),
            [Omitted {
                place: 1,
                id: "a",
                count: 3,
                severity: Severity::Error,
            }]
        );
    }

    #[test]
    fn total_is_capped() {
        let mut c = Capped::new();
        let kept = (0..30u32)
            .flat_map(|place| (0..MAX_PER_PLACE).map(move |_| place))
            .filter(|&place| c.admit(place, "a", Severity::Error))
            .count() as u64;
        assert_eq!(kept, MAX_PER_CONTROL);
        // Les endroits d'après la borne totale sont encore nommés, avec leur gravité.
        assert_eq!(c.take_omitted().len(), 10);
    }
}
