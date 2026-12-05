//! Événements de syntaxe d'une piste vidéo (fautes et jeux de paramètres rendus par `ma-es`) en
//! attente de leur image, puis messages du rapport et lignes `param_sets`.
//!
//! Commun à l'index TS et à l'index d'ES brut (`ma-open`).
//!
//! - **Rattachement** : un événement attend la première entrée ajoutée dont l'octet de fin d'ES
//!   dépasse son `es_offset` ([`SyntaxEvents::attach`]) ; une AU ignorée par l'index laisse donc
//!   ses événements à l'entrée suivante. L'entrée donne l'image (`decode_idx`) du message et de
//!   la ligne, et, si elle est endommagée, la cause du message (perte de transport).
//! - **Borne** : au plus [`MAX_PENDING_EVENTS`] événements et `MAX_PENDING_EVENT_BYTES` octets
//!   de jeux en attente (F9). Au-delà, les plus anciens partent tout de suite : une faute devient
//!   un message sans image, un jeu une ligne dont `decode_idx` est le nombre d'entrées déjà
//!   ajoutées (rang de la prochaine). Rien n'est perdu.
//! - **Fin du flux** ([`SyntaxEvents::finish`]) : même sort pour ce qui suit la dernière image.
//! - **Numéros d'ordre** : `serial` et `dep` sont ceux du découpeur, décalés de `serial_base`
//!   (un PID qui revient a un nouveau découpeur ; ses jeux suivent ceux d'avant).

use std::collections::VecDeque;

use ma_core::{Cause, Codec, Family, Message, Param, Severity};
use ma_es::{FaultEvent, ParamSetEvent, fault_message, sub_family};
use ma_store::ParamSetRow;

use crate::messages::SYNTAX_EVENTS_LOST;

/// Événements en attente au plus, par piste vidéo.
pub const MAX_PENDING_EVENTS: usize = 4_096;
/// Octets de jeux de paramètres en attente au plus, par piste vidéo (F9).
const MAX_PENDING_EVENT_BYTES: usize = 4 << 20;

/// Position d'un octet dans le fichier : TS, octet 0x47 et numéro du paquet qui le porte ; ES
/// brut, l'octet lui-même (pas de paquet).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BytePos {
    pub offset: u64,
    pub packet: Option<u64>,
}

/// Événement en attente de son image.
#[derive(Debug)]
enum Waiting {
    /// Faute et position de son champ (absente si l'octet n'était plus situable).
    Fault { f: FaultEvent, at: Option<BytePos> },
    /// Jeu et offset du fichier de son 1er octet (TS : octet 0x47 du paquet).
    Set { e: ParamSetEvent, offset: u64 },
}

impl Waiting {
    fn es_offset(&self) -> u64 {
        match self {
            Waiting::Fault { f, .. } => f.es_offset,
            Waiting::Set { e, .. } => e.es_offset,
        }
    }

    fn bytes(&self) -> usize {
        match self {
            Waiting::Fault { .. } => 0,
            Waiting::Set { e, .. } => e.bytes.len(),
        }
    }
}

/// File des événements de syntaxe d'une piste (voir la documentation du module).
#[derive(Debug)]
pub struct SyntaxEvents {
    codec: Codec,
    track: u16,
    pid: Option<u16>,
    serial_base: u32,
    /// Plus grand `serial` (décalé) rendu, plus 1.
    next_serial: u32,
    waiting: VecDeque<Waiting>,
    bytes: usize,
    messages: Vec<Message>,
    rows: Vec<ParamSetRow>,
}

impl SyntaxEvents {
    /// File de la piste `track` (PID en TS, `ES_TRACK` en ES brut) ; `pid` est posé sur les
    /// messages (TS seulement).
    #[must_use]
    pub fn new(codec: Codec, track: u16, pid: Option<u16>) -> SyntaxEvents {
        SyntaxEvents {
            codec,
            track,
            pid,
            serial_base: 0,
            next_serial: 0,
            waiting: VecDeque::new(),
            bytes: 0,
            messages: Vec::new(),
            rows: Vec::new(),
        }
    }

    /// Décale les numéros d'ordre des jeux à venir (PID qui revient : nouveau découpeur).
    pub fn set_serial_base(&mut self, base: u32) {
        self.serial_base = base;
        self.next_serial = self.next_serial.max(base);
    }

    /// Premier numéro d'ordre libre après les jeux rendus (base de la piste qui reprend).
    #[must_use]
    pub fn next_serial(&self) -> u32 {
        self.next_serial
    }

    /// Événements en attente.
    #[must_use]
    pub fn len(&self) -> usize {
        self.waiting.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }

    /// Faute rendue par le découpeur ; `at` : position de son champ ; `added` : entrées déjà
    /// ajoutées à l'index.
    pub fn push_fault(&mut self, f: FaultEvent, at: Option<BytePos>, added: u32) {
        self.push(Waiting::Fault { f, at }, added);
    }

    /// Jeu rendu par le découpeur ; `offset` : position de son 1er octet dans le fichier.
    pub fn push_set(&mut self, e: ParamSetEvent, offset: u64, added: u32) {
        self.push(Waiting::Set { e, offset }, added);
    }

    fn push(&mut self, w: Waiting, added: u32) {
        let size = w.bytes();
        while !self.waiting.is_empty()
            && (self.waiting.len() >= MAX_PENDING_EVENTS
                || self.bytes + size > MAX_PENDING_EVENT_BYTES)
        {
            if let Some(old) = self.pop() {
                self.release(old, None, added, None);
            }
        }
        self.bytes += size;
        self.waiting.push_back(w);
    }

    fn pop(&mut self) -> Option<Waiting> {
        let w = self.waiting.pop_front()?;
        self.bytes -= w.bytes();
        Some(w)
    }

    /// Entrée ajoutée : image `decode_idx`, fin d'ES exclusive `end`, cause de ses dégâts. Les
    /// événements situés avant `end` lui sont rattachés.
    pub fn attach(&mut self, end: u64, decode_idx: u32, cause: Option<Cause>) {
        while self.waiting.front().is_some_and(|w| w.es_offset() < end) {
            if let Some(w) = self.pop() {
                self.release(w, Some(decode_idx), decode_idx, cause);
            }
        }
    }

    /// Fin du flux (ou de la piste) : ce qui suit la dernière image part sans image ; les jeux
    /// prennent `decode_idx = added`.
    pub fn finish(&mut self, added: u32) {
        while let Some(w) = self.pop() {
            self.release(w, None, added, None);
        }
    }

    /// Message ou ligne d'un événement : `frame` est l'image du message, `row_idx` celle de la
    /// ligne.
    fn release(&mut self, w: Waiting, frame: Option<u32>, row_idx: u32, cause: Option<Cause>) {
        match w {
            Waiting::Fault { f, at } => {
                let mut m = fault_message(self.codec, &f);
                if let Some(pid) = self.pid {
                    m = m.pid(pid);
                }
                if let Some(d) = frame {
                    m = m.frame(d);
                }
                if let Some(at) = at {
                    m = m.at(at.offset);
                    if let Some(p) = at.packet {
                        m = m.packet(p);
                    }
                }
                if let Some(c) = cause {
                    m = m.cause(c);
                }
                self.messages.push(m);
            }
            Waiting::Set { e, offset } => {
                let serial = self.serial_base.saturating_add(e.serial);
                self.next_serial = self.next_serial.max(serial.saturating_add(1));
                self.rows.push(ParamSetRow {
                    track: self.track,
                    serial,
                    kind: e.kind,
                    id: e.id,
                    dep: e.dep.map(|d| self.serial_base.saturating_add(d)),
                    decode_idx: row_idx,
                    offset,
                    bytes: e.bytes.into_vec(),
                });
            }
        }
    }

    /// Fin de la piste : `count` événements perdus par le découpeur (`dropped_events`) ; s'il est
    /// non nul, un message `syn-events-lost` le dit (rapport de syntaxe incomplet).
    pub fn report_lost(&mut self, count: u64) {
        if count == 0 {
            return;
        }
        let mut m = Message::new(
            &SYNTAX_EVENTS_LOST,
            Severity::Warning,
            Family::Syntax,
            sub_family(self.codec),
        )
        .param("count", Param::UInt(count));
        if let Some(pid) = self.pid {
            m = m.pid(pid);
        }
        self.messages.push(m);
    }

    /// Messages prêts (rendus une fois).
    pub fn take_messages(&mut self) -> Vec<Message> {
        std::mem::take(&mut self.messages)
    }

    /// Lignes `param_sets` prêtes (rendues une fois), à écrire avant les images qui les citent.
    pub fn take_rows(&mut self) -> Vec<ParamSetRow> {
        std::mem::take(&mut self.rows)
    }

    /// Vrai si des messages ou des lignes sont prêts.
    #[must_use]
    pub fn has_output(&self) -> bool {
        !self.messages.is_empty() || !self.rows.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ma_bits::{Fault, Rule};
    use ma_core::{Family, MsgDef, Param, ParamKind, Severity};

    static RULE: Rule = Rule {
        def: MsgDef {
            id: "syn-h264-slice-pps-missing",
            params: &["clause", "value"],
        },
        clause: "H.264 §7.4.3",
        severity: Severity::Error,
    };

    fn fault(es_offset: u64, value: i64) -> FaultEvent {
        FaultEvent {
            es_offset,
            stream_byte: 2,
            unit_type: 1,
            fault: Fault {
                rule: &RULE,
                bit: 16,
                value,
            },
        }
    }

    fn set(es_offset: u64, serial: u32, len: usize) -> ParamSetEvent {
        ParamSetEvent {
            es_offset,
            serial,
            kind: ParamKind::Pps,
            id: 0,
            dep: Some(0),
            bytes: vec![0x68; len].into_boxed_slice(),
        }
    }

    fn value(m: &Message) -> Option<i64> {
        m.params.iter().find_map(|(k, v)| match (*k, v) {
            ("value", Param::Int(v)) => Some(*v),
            _ => None,
        })
    }

    #[test]
    fn pending_events_are_bounded() {
        // 10 000 fautes avant la 1re image (F10 : alimentée directement, le découpeur ne peut pas
        // les produire avant une image).
        let mut q = SyntaxEvents::new(Codec::H264, 0x100, Some(0x100));
        for i in 0..10_000 {
            q.push_fault(
                fault(i, i64::try_from(i).unwrap()),
                Some(BytePos {
                    offset: 188 * i,
                    packet: Some(i),
                }),
                0,
            );
            assert!(q.len() <= MAX_PENDING_EVENTS);
        }
        assert_eq!(q.len(), MAX_PENDING_EVENTS);
        // Les plus anciennes sont déjà parties, sans image.
        let early = q.take_messages();
        assert_eq!(early.len(), 10_000 - MAX_PENDING_EVENTS);
        for (i, m) in (0u64..).zip(&early) {
            assert_eq!(value(m), i64::try_from(i).ok());
            assert_eq!(m.decode_idx, None);
            assert_eq!((m.offset, m.packet), (Some(188 * i), Some(i)));
            assert_eq!(
                (m.family, m.sub_family, m.pid),
                (Family::Syntax, "h264", Some(0x100))
            );
        }
        // La 1re image prend les autres ; aucune n'est perdue.
        q.attach(10_000, 0, None);
        let rest = q.take_messages();
        assert_eq!(rest.len(), MAX_PENDING_EVENTS);
        assert!(
            rest.iter()
                .all(|m| m.decode_idx == Some(0) && m.cause.is_none())
        );
        let values: Vec<i64> = early.iter().chain(&rest).filter_map(value).collect();
        assert_eq!(values, (0..10_000).collect::<Vec<i64>>());
        assert!(q.is_empty());
    }

    #[test]
    fn sets_are_bounded_in_bytes_and_go_to_the_next_entry() {
        let mut q = SyntaxEvents::new(Codec::H264, 7, None);
        // 5 jeux de 1 Mio : le 5e chasse le 1er, rattaché à l'entrée à venir (rang 3).
        for i in 0..5 {
            q.push_set(set(i * 10, u32::try_from(i).unwrap(), 1 << 20), 1000 + i, 3);
        }
        let rows = q.take_rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].serial, rows[0].decode_idx, rows[0].offset),
            (0, 3, 1000)
        );
        assert_eq!(
            (rows[0].track, rows[0].kind, rows[0].dep),
            (7, ParamKind::Pps, Some(0))
        );
        assert_eq!(q.len(), 4);
        // Entrée [.., 25) : les jeux à 10 et 20 ; le reste suit la dernière image.
        q.attach(25, 3, None);
        let rows = q.take_rows();
        assert_eq!(
            rows.iter().map(|r| r.decode_idx).collect::<Vec<_>>(),
            [3, 3]
        );
        q.finish(4);
        let rows = q.take_rows();
        assert_eq!(
            rows.iter()
                .map(|r| (r.serial, r.decode_idx))
                .collect::<Vec<_>>(),
            [(3, 4), (4, 4)]
        );
        assert_eq!(q.next_serial(), 5);
        assert!(!q.has_output());
    }

    #[test]
    fn attach_sets_frame_position_and_cause() {
        let mut q = SyntaxEvents::new(Codec::Hevc, 0, None);
        q.push_fault(fault(5, 1), None, 0);
        q.push_fault(
            fault(50, 2),
            Some(BytePos {
                offset: 52,
                packet: None,
            }),
            0,
        );
        assert!(!q.has_output());
        q.attach(10, 0, None);
        q.attach(60, 1, Some(Cause::loss(9)));
        let m = q.take_messages();
        assert_eq!(m.len(), 2);
        assert_eq!(
            (m[0].decode_idx, m[0].offset, m[0].cause),
            (Some(0), None, None)
        );
        assert_eq!(
            (m[1].decode_idx, m[1].offset, m[1].packet),
            (Some(1), Some(52), None)
        );
        assert_eq!(m[1].cause, Some(Cause::loss(9)));
        assert_eq!((m[1].sub_family, m[1].pid), ("hevc", None));
    }

    #[test]
    fn serial_base_shifts_serial_and_dep() {
        let mut q = SyntaxEvents::new(Codec::H264, 1, Some(1));
        q.set_serial_base(10);
        assert_eq!(q.next_serial(), 10);
        let mut e = set(0, 2, 4);
        e.dep = Some(1);
        q.push_set(e, 0, 0);
        let mut e = set(1, 3, 4);
        e.dep = None;
        q.push_set(e, 0, 0);
        q.finish(0);
        let rows = q.take_rows();
        assert_eq!((rows[0].serial, rows[0].dep), (12, Some(11)));
        assert_eq!((rows[1].serial, rows[1].dep), (13, None));
        assert_eq!(q.next_serial(), 14);
    }
}
