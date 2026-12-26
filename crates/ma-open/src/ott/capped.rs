//! Messages d'un contrôle bornés par endroit (variante ou rendu) et par identifiant, avec une
//! borne totale : un serveur qui refuse tout ne remplit ni la mémoire ni le rapport, et chaque
//! variante fautive garde ses messages.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};

use ma_core::Severity;

/// Messages gardés au plus par endroit et par identifiant.
pub(super) const MAX_PER_PLACE: u64 = ma_hls::MAX_FINDINGS_PER_MESSAGE as u64;
/// Messages gardés au plus par contrôle, tous endroits confondus.
pub(super) const MAX_PER_CONTROL: u64 = 20_000;
/// Décomptes de fin situés au plus ; au-delà, un par identifiant pour tout le manifeste.
pub(super) const MAX_CLOSING: usize = 1_000;

/// Ce qui a été écarté d'un message en un endroit ; `place` nul : en tous ceux qui ne sont pas
/// nommés.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Omitted<K> {
    pub(super) place: Option<K>,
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
            place: Some(place),
            id,
            count: 0,
            severity,
        });
        o.count += 1;
        o.severity = worst(o.severity, severity);
        false
    }

    /// Rend à `say` ce qui a été écarté : un décompte par endroit et par identifiant, les plus
    /// graves d'abord, au plus [`MAX_CLOSING`] et tant que `cancel` n'est pas levé ; le reste en un
    /// seul par identifiant, sans endroit. Remet les comptes à zéro.
    pub(super) fn close(&mut self, cancel: &AtomicBool, mut say: impl FnMut(&Omitted<K>)) {
        let mut all = self.take_omitted();
        // Tri stable : à gravité égale, l'ordre des endroits.
        all.sort_by_key(|o| match o.severity {
            Severity::Error => 0,
            Severity::Warning => 1,
            Severity::Info => 2,
        });
        let mut rest: BTreeMap<&'static str, Omitted<K>> = BTreeMap::new();
        for (n, o) in all.into_iter().enumerate() {
            if n < MAX_CLOSING && !cancel.load(Ordering::SeqCst) {
                say(&o);
                continue;
            }
            rest.entry(o.id)
                .and_modify(|r| {
                    r.count += o.count;
                    r.severity = worst(r.severity, o.severity);
                })
                .or_insert(Omitted { place: None, ..o });
        }
        rest.values().for_each(say);
    }

    /// Ce qui a été écarté, un par endroit et par identifiant ; remet les comptes à zéro.
    fn take_omitted(&mut self) -> Vec<Omitted<K>> {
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
                place: Some(1),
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

    /// Contrôle plein, puis 2 000 endroits écartés, le dernier en erreur.
    fn crowded() -> Capped<u32> {
        let mut c = Capped::new();
        for place in 0..20 {
            for _ in 0..MAX_PER_PLACE {
                assert!(c.admit(place, "a", Severity::Info));
            }
        }
        for place in 100..2_100 {
            let (id, severity) = match place {
                2_099 => ("b", Severity::Error),
                p if p % 2 == 0 => ("a", Severity::Info),
                _ => ("b", Severity::Warning),
            };
            assert!(!c.admit(place, id, severity));
        }
        c
    }

    fn closing(cancel: &AtomicBool, stop_after: usize) -> Vec<Omitted<u32>> {
        let mut said = Vec::new();
        crowded().close(cancel, |o| {
            said.push(*o);
            if said.len() == stop_after {
                cancel.store(true, Ordering::SeqCst);
            }
        });
        said
    }

    #[test]
    fn closing_names_the_worst_and_sums_the_rest() {
        let said = closing(&AtomicBool::new(false), usize::MAX);
        let (named, rest) = said.split_at(MAX_CLOSING);
        assert_eq!(
            (named[0].place, named[0].severity),
            (Some(2_099), Severity::Error)
        );
        assert!(named[1..].iter().all(|o| o.severity == Severity::Warning));
        let sum = Omitted {
            place: None,
            id: "a",
            count: 1_000,
            severity: Severity::Info,
        };
        assert_eq!(rest, [sum]);
    }

    #[test]
    fn a_cancelled_closing_only_sums() {
        let said = closing(&AtomicBool::new(false), 1);
        assert_eq!(said[0].place, Some(2_099));
        let rest: Vec<_> = said[1..]
            .iter()
            .map(|o| (o.place, o.id, o.count, o.severity))
            .collect();
        assert_eq!(
            rest,
            [
                (None, "a", 1_000, Severity::Info),
                (None, "b", 999, Severity::Warning),
            ]
        );
        assert_eq!(closing(&AtomicBool::new(true), usize::MAX).len(), 2);
    }
}
