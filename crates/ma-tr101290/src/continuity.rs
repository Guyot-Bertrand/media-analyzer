//! Continuité (1.4) : compteur de continuité de chaque PID (sauf 0x1FFF).
//!
//! Règles : le premier paquet d'un PID n'est pas contrôlé ; un paquet sans charge utile n'est pas
//! contrôlé, et n'est retenu que s'il porte `discontinuity_indicator` (il devient alors la
//! référence) ; `discontinuity_indicator` ré-ancre sans erreur ; un compteur égal au
//! précédent est un doublon, toléré une fois (le second consécutif est une erreur) ; le précédent
//! plus un est correct ; tout autre compteur est une erreur (attendu = précédent + 1) et devient
//! la référence.
//!
//! Causes : après une perte de synchronisation, le premier paquet à charge utile de chaque PID
//! renvoie au 1.1 ; un paquet TEI = 1 analysé et le paquet à charge utile suivant de son PID
//! renvoient au 2.1. Mémoire constante : un état par PID (8 192).

use ma_core::{Cause, Indicator};

/// Nombre de PID.
pub(crate) const PIDS: usize = 8192;

/// État d'un PID.
#[derive(Debug, Clone, Copy, Default)]
struct PidCc {
    /// Compteur du dernier paquet à charge utile.
    last: Option<u8>,
    /// Doublons consécutifs du compteur `last`.
    dups: u8,
    /// Perte de synchronisation déjà vue par ce PID (numéro d'époque).
    loss_seen: u32,
    /// Discontinuités déclarées déjà vues par ce PID ([`Continuity::reanchor_all`]).
    declared_seen: u32,
    /// Paquet TEI à citer, et nombre de paquets à charge utile qui le citent encore.
    tei: Option<(u64, u8)>,
    /// Paquet du PID vu par la continuité.
    seen: bool,
    checks: u64,
    errors: u64,
    /// Défauts levés à une limite reconstituée ([`Continuity::soften`]) : comptés à part, ils ne
    /// font qu'un avertissement.
    soft: u64,
}

/// Résultat du contrôle d'un paquet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CcVerdict {
    /// Pas de contrôle : sans charge utile, ou premier paquet du PID.
    Unchecked,
    Ok,
    Error {
        expected: u8,
        got: u8,
    },
    /// Second doublon consécutif du compteur `cc`.
    Duplicate {
        cc: u8,
    },
}

/// Continuité de tous les PID.
#[derive(Debug)]
pub(crate) struct Continuity {
    pids: Vec<PidCc>,
    /// Époque de la dernière perte de synchronisation (0 : aucune).
    loss_epoch: u32,
    /// Paquet du dernier 1.1.
    loss_packet: u64,
    /// Discontinuités déclarées atteintes ([`Continuity::reanchor_all`]).
    declared: u32,
}

impl Continuity {
    pub(crate) fn new() -> Continuity {
        Continuity {
            pids: vec![PidCc::default(); PIDS],
            loss_epoch: 0,
            loss_packet: 0,
            declared: 0,
        }
    }

    fn pid(&mut self, pid: u16) -> &mut PidCc {
        &mut self.pids[usize::from(pid) % PIDS]
    }

    /// Perte de synchronisation (1.1 au paquet `packet`) : chaque PID cite ce 1.1 à son paquet à
    /// charge utile suivant.
    pub(crate) fn sync_lost(&mut self, packet: u64) {
        self.loss_epoch = self.loss_epoch.wrapping_add(1);
        self.loss_packet = packet;
    }

    /// Paquet TEI = 1 analysé (2.1 au paquet `packet`) : lui et le paquet à charge utile suivant
    /// du PID le citent.
    pub(crate) fn tei(&mut self, pid: u16, packet: u64) {
        self.pid(pid).tei = Some((packet, 2));
    }

    /// Discontinuité déclarée hors bande (ressource segmentée) atteinte : le paquet suivant de
    /// chaque PID devient la référence, sans erreur (comme un `discontinuity_indicator` sur
    /// chacun). O(1) : chaque PID constate la nouvelle déclaration à son paquet suivant.
    pub(crate) fn reanchor_all(&mut self) {
        self.declared = self.declared.wrapping_add(1);
    }

    /// Paquet ignoré (option TEI « ignorer ») : le paquet suivant du PID devient la référence.
    pub(crate) fn reanchor(&mut self, pid: u16) {
        let st = self.pid(pid);
        st.last = None;
        st.dups = 0;
    }

    /// Contrôle d'un paquet du PID `pid` (≠ 0x1FFF) : verdict et cause éventuelle.
    pub(crate) fn check(
        &mut self,
        pid: u16,
        cc: u8,
        payload: bool,
        discontinuity: bool,
    ) -> (CcVerdict, Option<Cause>) {
        let (epoch, loss_packet, declared) = (self.loss_epoch, self.loss_packet, self.declared);
        let st = self.pid(pid);
        st.seen = true;
        if st.declared_seen != declared {
            st.declared_seen = declared;
            st.last = None;
            st.dups = 0;
        }
        let cc = cc & 0x0F;
        if !payload {
            if discontinuity {
                // Discontinuité annoncée par un champ d'adaptation seul : nouvelle référence.
                st.last = Some(cc);
                st.dups = 0;
            }
            return (CcVerdict::Unchecked, None);
        }
        let mut cause = None;
        if st.loss_seen != epoch {
            st.loss_seen = epoch;
            cause = Some(Cause::indicator(Indicator::SyncLoss, loss_packet));
        }
        if let Some((p, n)) = st.tei {
            cause = cause.or(Some(Cause::indicator(Indicator::TransportError, p)));
            st.tei = (n > 1).then_some((p, n - 1));
        }
        let verdict = match st.last {
            None => CcVerdict::Unchecked,
            Some(_) if discontinuity => CcVerdict::Ok,
            Some(last) if cc == last => {
                st.dups = st.dups.saturating_add(1);
                if st.dups >= 2 {
                    CcVerdict::Duplicate { cc }
                } else {
                    CcVerdict::Ok
                }
            }
            Some(last) if cc == (last + 1) & 0x0F => CcVerdict::Ok,
            Some(last) => CcVerdict::Error {
                expected: (last + 1) & 0x0F,
                got: cc,
            },
        };
        if st.last.is_none_or(|last| cc != last) || discontinuity {
            st.dups = 0;
        }
        st.last = Some(cc);
        match verdict {
            CcVerdict::Unchecked => {}
            CcVerdict::Ok => st.checks += 1,
            CcVerdict::Error { .. } | CcVerdict::Duplicate { .. } => {
                st.checks += 1;
                st.errors += 1;
            }
        }
        (verdict, cause)
    }

    /// Le dernier défaut de `pid` est à une limite reconstituée : il passe des erreurs aux
    /// défauts rétrogradés (HLS.RECON.06).
    pub(crate) fn soften(&mut self, pid: u16) {
        if let Some(st) = self.pids.get_mut(usize::from(pid) % PIDS)
            && st.errors > 0
        {
            st.errors -= 1;
            st.soft += 1;
        }
    }

    /// (PID, contrôles, erreurs, défauts rétrogradés) de chaque PID vu, dans l'ordre des PID.
    pub(crate) fn rows(&self) -> impl Iterator<Item = (u16, u64, u64, u64)> + '_ {
        self.pids
            .iter()
            .zip(0u16..)
            .filter(|(st, _)| st.seen)
            .map(|(st, pid)| (pid, st.checks, st.errors, st.soft))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verdicts(seq: &[(u8, bool, bool)]) -> Vec<CcVerdict> {
        let mut c = Continuity::new();
        seq.iter()
            .map(|&(cc, payload, disc)| c.check(0x100, cc, payload, disc).0)
            .collect()
    }

    #[test]
    fn rules_of_the_counter() {
        use CcVerdict::{Duplicate, Error, Ok, Unchecked};
        let v = verdicts(&[
            (14, true, false), // premier : non contrôlé
            (15, true, false), // +1
            (0, true, false),  // bouclage
            (0, true, false),  // doublon toléré
            (0, true, false),  // second doublon
            (0, true, false),  // troisième
            (1, true, false),  // reprise, compte remis à zéro
            (1, true, false),  // doublon toléré à nouveau
            (9, false, false), // sans charge utile : ignoré
            (3, true, false),  // saut : attendu 2
            (4, true, false),  // la référence est le reçu
            (12, true, true),  // discontinuité annoncée
            (12, true, false), // doublon toléré après la discontinuité
        ]);
        assert_eq!(
            v,
            [
                Unchecked,
                Ok,
                Ok,
                Ok,
                Duplicate { cc: 0 },
                Duplicate { cc: 0 },
                Ok,
                Ok,
                Unchecked,
                Error {
                    expected: 2,
                    got: 3
                },
                Ok,
                Ok,
                Ok,
            ]
        );
    }

    /// Paquet à champ d'adaptation seul portant `discontinuity_indicator` : il ré-ancre le compteur
    /// sans erreur (comme `tsp -P continuity`), le paquet à charge utile suivant est contrôlé
    /// contre lui.
    #[test]
    fn adaptation_only_discontinuity_reanchors() {
        use CcVerdict::{Error, Ok, Unchecked};
        let v = verdicts(&[
            (0, true, false),
            (1, true, false),
            (2, true, false),
            (9, false, true), // AF seul, discontinuité annoncée : nouvelle référence
            (10, true, false),
            (11, true, false),
            (12, true, false),
            (14, true, false), // saut ordinaire : toujours une erreur
        ]);
        assert_eq!(
            v,
            [
                Unchecked,
                Ok,
                Ok,
                Unchecked,
                Ok,
                Ok,
                Ok,
                Error {
                    expected: 13,
                    got: 14
                },
            ]
        );
        // Premier paquet du PID à champ d'adaptation seul avec discontinuité : il ancre aussi.
        let v = verdicts(&[(5, false, true), (6, true, false)]);
        assert_eq!(v, [Unchecked, Ok]);
    }

    #[test]
    fn causes_are_consumed_by_payload_packets() {
        let mut c = Continuity::new();
        assert_eq!(c.check(0x100, 0, true, false).1, None);
        c.sync_lost(50);
        let loss = Some(Cause::indicator(Indicator::SyncLoss, 50));
        // Sans charge utile : le drapeau reste.
        assert_eq!(c.check(0x100, 5, false, false).1, None);
        assert_eq!(
            c.check(0x100, 5, true, false),
            (
                CcVerdict::Error {
                    expected: 1,
                    got: 5
                },
                loss
            )
        );
        assert_eq!(c.check(0x100, 6, true, false).1, None);
        // TEI : le paquet et le suivant ; la perte de synchro passe avant.
        c.tei(0x100, 70);
        let tei = Some(Cause::indicator(Indicator::TransportError, 70));
        assert_eq!(c.check(0x100, 7, true, false).1, tei);
        c.sync_lost(80);
        assert_eq!(
            c.check(0x100, 8, true, false).1,
            Some(Cause::indicator(Indicator::SyncLoss, 80))
        );
        assert_eq!(c.check(0x100, 9, true, false).1, None);
        // Ré-ancrage : le paquet suivant n'est pas contrôlé.
        c.reanchor(0x100);
        assert_eq!(c.check(0x100, 3, true, false).0, CcVerdict::Unchecked);
        let rows: Vec<_> = c.rows().collect();
        assert_eq!(rows, [(0x100, 5, 1, 0)]);
    }
}
