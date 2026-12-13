//! Créneaux à octet de synchro faux relus comme des paquets (D13), par l'indexation et par la
//! relecture d'une plage d'ES, qui doivent prendre la même décision.

use crate::packet::{PacketHeader, TS_PACKET_SIZE, parse_packet_unsynced};
use crate::scan::ScannedPacket;

/// Créneaux à octet de synchro faux consécutifs gardés au plus : une suite plus longue est
/// sautée entière.
pub(crate) const MAX_BAD_SYNC_RUN: usize = 4;

/// Créneau à octet de synchro faux (`ScanEvent::BadSync`) gardé jusqu'à la fin de sa suite.
pub(crate) struct HeldSlot {
    pub(crate) offset: u64,
    pub(crate) index: u64,
    pub(crate) raw: [u8; TS_PACKET_SIZE],
}

impl HeldSlot {
    /// Le créneau lu comme un paquet ; `None` si son champ d'adaptation est invalide.
    pub(crate) fn packet(&self) -> Option<ScannedPacket<'_>> {
        Some(ScannedPacket {
            offset: self.offset,
            index: self.index,
            packet: parse_packet_unsynced(&self.raw).ok()?,
        })
    }
}

/// En-tête d'un créneau lisible en soi : ni `transport_error_indicator`, ni
/// `adaptation_field_control` réservé (0).
pub(crate) fn readable(h: PacketHeader) -> bool {
    !h.tei && h.afc != 0
}

/// En-tête d'un créneau cohérent avec son PID : lisible ([`readable`]), PID déjà vu (`last`,
/// compteur de continuité du dernier paquet accepté du PID) et compteur qui continue la chaîne
/// (le suivant, ou le même sans charge utile).
pub(crate) fn continues(last: Option<u8>, h: PacketHeader) -> bool {
    readable(h)
        && last.is_some_and(|last| {
            let expected = if h.afc & 1 != 0 {
                last.wrapping_add(1) & 0x0F
            } else {
                last
            };
            h.cc == expected
        })
}

/// Suite de créneaux `BadSync` consécutifs en attente (D13, élargie par la décision de la
/// Tâche 7 de M5 au-delà du créneau « isolé » de sa lettre : l'image perdue de `tr_sync` tient
/// dans deux créneaux faux consécutifs).
///
/// Règle : une suite d'au plus [`MAX_BAD_SYNC_RUN`] créneaux faux consécutifs, suivie d'un
/// paquet valide à la période (`offset` du dernier + taille de paquet), est relue dans l'ordre ;
/// chacun de ses créneaux est lu comme un paquet si son en-tête est cohérent (PID déjà vu,
/// compteur de continuité qui continue la chaîne du dernier paquet accepté de ce PID), sinon
/// sauté. Une suite plus longue, ou close par autre chose qu'un paquet valide à la période
/// (champ d'adaptation invalide, reprise hors grille, fin des données), est sautée entière.
/// L'octet de synchro faux de chaque créneau reste signalé (`ts-resync`, indicateur 1.2).
pub(crate) struct BadSyncRun {
    period: u64,
    slots: Vec<HeldSlot>,
    /// La suite a dépassé [`MAX_BAD_SYNC_RUN`] : elle est sautée entière.
    overflow: bool,
}

impl BadSyncRun {
    pub(crate) fn new(period: u64) -> Self {
        BadSyncRun {
            period,
            slots: Vec::with_capacity(MAX_BAD_SYNC_RUN),
            overflow: false,
        }
    }

    pub(crate) fn push(&mut self, slot: HeldSlot) {
        if self.slots.len() < MAX_BAD_SYNC_RUN && !self.overflow {
            self.slots.push(slot);
        } else {
            self.slots.clear();
            self.overflow = true;
        }
    }

    /// Créneaux à relire avant le paquet valide d'offset `next` : toute la suite si elle tient
    /// sous le plafond et finit juste avant lui, sinon aucun.
    pub(crate) fn end_before(&self, next: u64) -> &[HeldSlot] {
        match self.slots.last() {
            Some(last) if !self.overflow && next == last.offset + self.period => &self.slots,
            _ => &[],
        }
    }

    /// Offset du créneau qui suit la suite en cours ; `None` sans suite à relire (aucune, ou
    /// trop longue).
    pub(crate) fn next_offset(&self) -> Option<u64> {
        self.slots
            .last()
            .filter(|_| !self.overflow)
            .map(|s| s.offset + self.period)
    }

    /// Aucune suite en cours (ni créneau gardé, ni suite trop longue).
    pub(crate) fn is_empty(&self) -> bool {
        self.slots.is_empty() && !self.overflow
    }

    pub(crate) fn clear(&mut self) {
        self.slots.clear();
        self.overflow = false;
    }
}
