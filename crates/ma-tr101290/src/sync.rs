//! Synchronisation (1.1, 1.2) : hystérésis de la norme, 3 octets de synchro faux consécutifs pour
//! perdre la synchronisation, 5 corrects consécutifs pour la retrouver. Le flux est en synchro au
//! départ (le format a été reconnu sur 5 synchros).

/// Octets faux consécutifs qui font perdre la synchronisation.
pub(crate) const LOSE_AFTER: u32 = 3;
/// Octets corrects consécutifs qui la font retrouver.
pub(crate) const GAIN_AFTER: u32 = 5;

/// Verdict d'un créneau de la grille (ou d'une reprise hors grille).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "quatre faits indépendants d'un créneau"
)]
pub(crate) struct Verdict {
    /// Le créneau a été jugé par 1.2 (en synchro).
    pub(crate) byte_checked: bool,
    /// Octet de synchro faux en synchro : 1.2.
    pub(crate) byte_error: bool,
    /// Perte de synchronisation sur ce créneau : 1.1.
    pub(crate) lost: bool,
    /// Synchronisation retrouvée sur ce créneau (analysé).
    pub(crate) regained: bool,
    /// Le créneau est analysé par les autres contrôles.
    pub(crate) analyzed: bool,
}

/// Hystérésis de synchronisation.
#[derive(Debug)]
pub(crate) struct SyncState {
    in_sync: bool,
    /// Octets faux consécutifs (en synchro).
    bad: u32,
    /// Octets corrects consécutifs (hors synchro).
    good: u32,
}

impl SyncState {
    pub(crate) fn new() -> SyncState {
        SyncState {
            in_sync: true,
            bad: 0,
            good: 0,
        }
    }

    /// Créneau de la grille dont l'octet de synchro est correct (`ok`) ou faux. En synchro, un
    /// octet faux donne 1.2, et le 3e consécutif 1.1 : ce créneau et les suivants ne sont plus
    /// analysés. Hors synchro, le 5e octet correct consécutif fait retrouver la synchronisation ;
    /// ce créneau est analysé.
    pub(crate) fn slot(&mut self, ok: bool) -> Verdict {
        if !self.in_sync {
            self.good = if ok { self.good + 1 } else { 0 };
            if self.good < GAIN_AFTER {
                return Verdict::default();
            }
            self.in_sync = true;
            self.bad = 0;
            return Verdict {
                regained: true,
                analyzed: true,
                ..Verdict::default()
            };
        }
        if ok {
            self.bad = 0;
            return Verdict {
                byte_checked: true,
                analyzed: true,
                ..Verdict::default()
            };
        }
        self.bad += 1;
        if self.bad < LOSE_AFTER {
            return Verdict {
                byte_checked: true,
                byte_error: true,
                analyzed: true,
                ..Verdict::default()
            };
        }
        self.lose();
        Verdict {
            byte_checked: true,
            byte_error: true,
            lost: true,
            ..Verdict::default()
        }
    }

    /// Reprise hors grille (octets parasites) : en synchro, 1.2 et 1.1 sur le créneau perdu ; hors
    /// synchro, les octets corrects comptés jusque-là ne sont plus consécutifs.
    pub(crate) fn resync(&mut self) -> Verdict {
        if !self.in_sync {
            self.good = 0;
            return Verdict::default();
        }
        self.lose();
        Verdict {
            byte_checked: true,
            byte_error: true,
            lost: true,
            ..Verdict::default()
        }
    }

    fn lose(&mut self) {
        self.in_sync = false;
        self.good = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(slots: &[bool]) -> Vec<Verdict> {
        let mut s = SyncState::new();
        slots.iter().map(|&ok| s.slot(ok)).collect()
    }

    #[test]
    fn isolated_bad_bytes_never_lose_sync() {
        let v = run(&[true, false, true, false, false, true, false]);
        assert_eq!(v.iter().filter(|v| v.byte_error).count(), 4);
        assert!(v.iter().all(|v| !v.lost && v.analyzed && v.byte_checked));
    }

    #[test]
    fn third_bad_byte_loses_and_fifth_good_regains() {
        let mut slots = vec![false; 3];
        slots.extend([true, true, false, true, true, true, true, true, true]);
        let v = run(&slots);
        assert!(v[2].lost && v[2].byte_error && !v[2].analyzed);
        // Hors synchro : aucun 1.2, rien d'analysé ; l'octet faux (5) remet le compte à zéro.
        for x in &v[3..10] {
            assert_eq!(*x, Verdict::default());
        }
        assert!(v[10].regained && v[10].analyzed && !v[10].byte_checked);
        assert!(v[11].analyzed && v[11].byte_checked);
    }

    #[test]
    fn off_grid_resync_loses_only_in_sync() {
        let mut s = SyncState::new();
        let v = s.resync();
        assert!(v.lost && v.byte_error && !v.analyzed);
        for _ in 0..4 {
            assert!(!s.slot(true).analyzed);
        }
        // Une seconde reprise hors synchro : rien, et le compte repart.
        assert_eq!(s.resync(), Verdict::default());
        for _ in 0..4 {
            assert!(!s.slot(true).analyzed);
        }
        assert!(s.slot(true).regained);
    }
}
