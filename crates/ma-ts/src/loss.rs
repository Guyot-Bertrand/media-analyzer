//! Paquets perdus, relevés sur tous les PID (`TIME.BASE.02`) : une perte sur n'importe lequel fausse
//! l'instant d'arrivée des paquets voisins, donc les marges de toutes les vidéos du programme.
//!
//! Ce relevé n'est pas un contrôle et n'émet rien : `ts-cc-gap` et TR 101 290 s'en chargent.

use crate::scan::ScannedPacket;

const PID_COUNT: usize = 8192;
const NULL_PID: u16 = 0x1FFF;
/// Compteur d'un PID sans paquet d'avant.
const NONE: u8 = 0xFF;

/// Pertes gardées au plus : autant que de tronçons d'une analyse de timing (`ma_timing::MAX_SEGMENTS`),
/// qui ne date rien au-delà.
pub(crate) const MAX_LOSSES: usize = 65_536;

/// Perte de paquets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Loss {
    /// PID dont le compteur le révèle ; `None` : synchronisation perdue, ou segment perdu d'une
    /// ressource segmentée.
    pub pid: Option<u16>,
    /// Dernier paquet reçu avant elle : elle est entre lui et `packet`.
    pub before: u64,
    /// Premier paquet reçu après elle, et son offset.
    pub packet: u64,
    pub offset: u64,
}

/// Dernier paquet d'un PID.
#[derive(Debug, Clone, Copy)]
struct Last {
    packet: u64,
    cc: u8,
    /// Le doublon admis a déjà été vu.
    repeated: bool,
    /// Valeur de [`LossTracker::era`] à ce paquet.
    era: u32,
}

/// Suivi des compteurs de continuité ; O(1) par paquet.
#[derive(Debug)]
pub(crate) struct LossTracker {
    last: Vec<Last>,
    /// Les compteurs d'une époque ne se comparent pas à ceux d'une autre.
    era: u32,
    /// Pertes pas encore publiées, et nombre total noté.
    found: Vec<Loss>,
    count: usize,
    /// Voir [`LossTracker::damaged_from`].
    damaged_from: Option<u64>,
}

impl LossTracker {
    pub(crate) fn new() -> LossTracker {
        let none = Last {
            packet: 0,
            cc: NONE,
            repeated: false,
            era: 0,
        };
        LossTracker {
            era: 0,
            last: vec![none; PID_COUNT],
            found: Vec::new(),
            count: 0,
            damaged_from: None,
        }
    }

    /// Paquet à partir duquel quelque chose a pu être perdu ou n'a pas pu être lu, tous PID confondus :
    /// d'un trou de compteur, le dernier paquet reçu avant lui. Rien ne manque avant ce paquet.
    pub(crate) fn damaged_from(&self) -> Option<u64> {
        self.damaged_from
    }

    /// Le paquet `packet` n'a pas pu être lu.
    pub(crate) fn unreadable(&mut self, packet: u64) {
        let from = self.damaged_from.get_or_insert(packet);
        *from = packet.min(*from);
    }

    /// Jonction déclarée hors bande : les compteurs de tous les PID repartent.
    pub(crate) fn restart(&mut self) {
        self.era = self.era.wrapping_add(1);
    }

    /// Paquet lu. Après un `discontinuity_indicator`, le compteur repart (H.222.0 §2.4.3.4).
    #[inline]
    pub(crate) fn see(&mut self, p: &ScannedPacket<'_>) {
        let h = &p.packet.header;
        if h.pid == NULL_PID {
            return;
        }
        let Some(last) = self.last.get_mut(usize::from(h.pid)) else {
            return;
        };
        // Presque tous les paquets : charge utile, compteur attendu. Rien à noter, annonce ou non.
        let next = last.cc.wrapping_add(1) & 0x0F;
        if h.cc == next && h.afc & 1 != 0 && !h.tei && last.era == self.era {
            (last.packet, last.cc, last.repeated) = (p.index, next, false);
        } else {
            self.see_other(p);
        }
    }

    fn see_other(&mut self, p: &ScannedPacket<'_>) {
        let h = &p.packet.header;
        let Some(last) = self.last.get_mut(usize::from(h.pid)) else {
            return;
        };
        if last.era != self.era {
            (last.era, last.cc) = (self.era, NONE);
        }
        let payload = h.afc & 1 != 0;
        let next = (last.cc.wrapping_add(1)) & 0x0F;
        if h.tei {
            self.damaged_from = Some(self.damaged_from.map_or(p.index, |d| d.min(p.index)));
            // En-tête douteux : le paquet compte pour un du PID, sans que son compteur soit cru.
            if last.cc != NONE && payload {
                last.cc = next;
            }
            return;
        }
        let fresh = last.cc == NONE || p.packet.adaptation.is_some_and(|a| a.discontinuity);
        let same = h.cc == last.cc;
        let expected = if payload {
            h.cc == next || (same && !last.repeated)
        } else {
            same
        };
        let before = last.packet;
        *last = Last {
            packet: p.index,
            cc: h.cc,
            repeated: !fresh && payload && same,
            era: self.era,
        };
        if !fresh && !expected {
            self.note(Some(h.pid), before, p.index, p.offset);
        }
    }

    /// Perte entre les paquets `before` et `packet`.
    pub(crate) fn note(&mut self, pid: Option<u16>, before: u64, packet: u64, offset: u64) {
        // Devant le 1er paquet, rien n'a été perdu : le fichier commence là.
        if packet > 0 {
            self.unreadable(before);
        }
        if self.count < MAX_LOSSES {
            self.count += 1;
            self.found.push(Loss {
                pid,
                before,
                packet,
                offset,
            });
        }
    }

    pub(crate) fn take(&mut self) -> Vec<Loss> {
        std::mem::take(&mut self.found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packet::parse_packet;

    /// Paquet du PID 0x100 : son compteur, sa charge utile, et le reste de l'en-tête (TEI).
    fn bytes(cc: u8, payload: bool, tei: bool) -> [u8; 188] {
        let mut b = [0xFF; 188];
        let afc = if payload { 0x10 } else { 0x20 };
        b[..4].copy_from_slice(&[0x47, u8::from(tei) << 7 | 1, 0, afc | cc]);
        if !payload {
            b[4..6].copy_from_slice(&[183, 0]);
        }
        b
    }

    fn losses(packets: &[[u8; 188]], restart_at: Option<usize>) -> Vec<u64> {
        let mut t = LossTracker::new();
        for (i, b) in packets.iter().enumerate() {
            if restart_at == Some(i) {
                t.restart();
            }
            t.see(&ScannedPacket {
                offset: i as u64 * 188,
                index: i as u64,
                packet: parse_packet(b).unwrap(),
            });
        }
        t.take().iter().map(|l| l.packet).collect()
    }

    #[test]
    fn counters_restart_at_a_declared_junction() {
        let p = [3, 4, 9, 10].map(|cc| bytes(cc, true, false));
        assert_eq!(losses(&p, None), [2]);
        assert_eq!(losses(&p, Some(2)), [0; 0]);
    }

    /// Sans charge utile, le compteur n'avance pas ; un paquet au bit d'erreur compte pour un.
    #[test]
    fn counter_follows_payload_and_damaged_headers() {
        let on = |cc| bytes(cc, true, false);
        let off = |cc| bytes(cc, false, false);
        assert_eq!(losses(&[on(3), off(3), off(3), on(4)], None), [0; 0]);
        assert_eq!(losses(&[on(3), off(4), on(5)], None), [1]);
        assert_eq!(losses(&[on(3), bytes(11, true, true), on(5)], None), [0; 0]);
        assert_eq!(losses(&[on(15), on(0), on(0), on(1)], None), [0; 0]);
    }
}
