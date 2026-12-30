//! Événements du découpeur : jeux de paramètres changés et fautes de syntaxe, en offsets d'ES,
//! et règle anti-noyade (D4).
//!
//! - (a) Chaque (genre, identifiant) garde l'empreinte FNV-1a 64 bits et la longueur du dernier
//!   jeu reçu ([`Sets`]) : un jeu identique n'est ni relu ni signalé, et ne produit pas
//!   d'événement. Un PPS n'est identique que si le SPS en vigueur est encore celui avec lequel
//!   il a été lu (`dep`) : sa lecture en dépend (H.264 : listes de mise à l'échelle ; HEVC :
//!   extension de plage).
//! - (b) Dans une AU, une seule [`FaultEvent`] par (règle, type d'unité) : la première. La règle
//!   est jugée sur son identifiant (`def.id`) : en MPEG-2, `MARKER_BIT` a plusieurs statiques de
//!   même identifiant et de clauses différentes. Les tranches MPEG-2 (codes `01` à `AF`) comptent
//!   pour un seul type.
//! - (c) Les fautes de dépendance (`*-pps-missing`, `*-sps-missing`, `syn-hevc-sps-vps-missing`,
//!   `syn-not-interpretable`) : une fois par (règle, valeur), réarmées à la réception d'un jeu
//!   du genre et de l'identifiant cités ; table bornée à [`MAX_ONCE`] entrées, la plus ancienne
//!   chassée. Avant le premier point d'accès d'une capture ([`crate::AuFramer::access_from`]), l'absence d'un
//!   jeu est rendue à chaque AU et ne compte pas : l'appelant ne la tient pas pour une faute, et le point
//!   d'accès a la sienne si le jeu manque toujours.
//!
//! En niveau [`SyntaxLevel::IndexOnly`], aucune faute n'est rendue. Les événements en attente
//! sont bornés ([`MAX_PENDING_EVENTS`], [`MAX_PENDING_EVENT_BYTES`]) : au-delà, les nouveaux sont
//! perdus ; l'indexeur les relève après chaque `push`.

use std::collections::VecDeque;

use ma_bits::{Fault, Faults, Rbsp, sat32};
use ma_core::{Codec, Family, Message, Param, ParamKind};

use crate::SyntaxLevel;

/// Jeu de paramètres reçu dont le contenu a changé (ou premier de son identifiant).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamSetEvent {
    /// 1er octet de l'unité dans l'ES, après le code de début.
    pub es_offset: u64,
    /// Numéro d'ordre dans la piste, à partir de 0.
    pub serial: u32,
    pub kind: ParamKind,
    pub id: u8,
    /// `serial` du jeu en vigueur dont la lecture de celui-ci a dépendu (SPS d'un PPS) ; `None`
    /// si ce jeu n'était pas reçu.
    pub dep: Option<u32>,
    /// Octets du flux : en-tête compris, octets d'émulation compris ; MPEG-2 : codes de début
    /// internes compris. Au plus [`crate::MAX_PARAM_SET_BYTES`].
    pub bytes: Box<[u8]>,
}

/// Règle de syntaxe violée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FaultEvent {
    /// 1er octet de l'unité dans l'ES, après le code de début.
    pub es_offset: u64,
    /// Octet du champ fautif dans l'unité, octets d'émulation compris.
    pub stream_byte: u32,
    /// Type de NAL (H.264, HEVC) ou octet de code de début (MPEG-2).
    pub unit_type: u8,
    pub fault: Fault,
}

/// Événement du découpeur.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EsEvent {
    ParamSet(ParamSetEvent),
    Fault(FaultEvent),
}

/// Sous-famille des messages de syntaxe de `codec` (D5).
#[must_use]
pub fn sub_family(codec: Codec) -> &'static str {
    match codec {
        Codec::H264 => ma_h264::SUB_FAMILY,
        Codec::Hevc => ma_h265::SUB_FAMILY,
        Codec::Mpeg2 => ma_mpeg2v::SUB_FAMILY,
    }
}

/// Message du rapport d'une faute, sans position : [`Family::Syntax`], sous-famille de la
/// norme, paramètres `clause` et `value`.
#[must_use]
pub fn fault_message(codec: Codec, f: &FaultEvent) -> Message {
    let rule = f.fault.rule;
    Message::new(&rule.def, rule.severity, Family::Syntax, sub_family(codec))
        .param("clause", Param::Text(rule.clause.to_owned()))
        .param("value", Param::Int(f.fault.value))
}

/// La règle `id` dit absent un jeu de paramètres que cite une image ou un autre jeu.
#[must_use]
pub fn is_missing_set(id: &str) -> bool {
    [
        ma_h264::rules::SLICE_PPS_MISSING.def.id,
        ma_h264::rules::PPS_SPS_MISSING.def.id,
        ma_h265::rules::SLICE_PPS_MISSING.def.id,
        ma_h265::rules::PPS_SPS_MISSING.def.id,
        ma_h265::rules::SPS_VPS_MISSING.def.id,
    ]
    .contains(&id)
}

/// Événements en attente au plus, par découpeur.
pub(crate) const MAX_PENDING_EVENTS: usize = 4096;
/// Octets de jeux de paramètres en attente au plus, par découpeur (F9).
pub(crate) const MAX_PENDING_EVENT_BYTES: usize = 4 << 20;
/// Entrées de la table des fautes de dépendance déjà signalées (D4 c).
pub(crate) const MAX_ONCE: usize = 64;

/// FNV-1a 64 bits.
pub(crate) fn fnv1a(bytes: &[u8]) -> u64 {
    fnv1a_more(0xcbf2_9ce4_8422_2325, bytes)
}

/// FNV-1a 64 bits continué : `fnv1a_more(fnv1a(a), b) == fnv1a(a ‖ b)`.
pub(crate) fn fnv1a_more(h: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(h, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// Empreinte du dernier jeu d'un (genre, identifiant).
#[derive(Debug, Clone, Copy)]
struct Print {
    hash: u64,
    /// Taille réelle de l'unité (ou du bloc MPEG-2).
    len: u32,
    serial: u32,
    /// Identifiant du jeu dont la lecture a dépendu, et son `serial` d'alors.
    dep_id: Option<u8>,
    dep: Option<u32>,
}

/// Jeu reçu à ranger.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Received {
    pub kind: ParamKind,
    pub id: u8,
    pub hash: u64,
    pub len: u64,
    /// Genre et identifiant du jeu dont la lecture dépend (SPS d'un PPS).
    pub dep_on: Option<(ParamKind, u8)>,
}

/// Résultat du rangement d'un jeu.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Recorded {
    pub serial: u32,
    pub dep: Option<u32>,
    /// Un jeu de même identifiant, de contenu différent, était déjà en vigueur.
    pub redefined: bool,
}

/// Empreintes des jeux en vigueur, par genre (D4 a), et numéros d'ordre des événements.
pub(crate) struct Sets {
    tables: Vec<(ParamKind, Vec<Option<Print>>)>,
    next_serial: u32,
}

impl Sets {
    /// `sizes` : genre et nombre d'identifiants.
    pub(crate) fn new(sizes: &[(ParamKind, usize)]) -> Sets {
        Sets {
            tables: sizes.iter().map(|&(k, n)| (k, vec![None; n])).collect(),
            next_serial: 0,
        }
    }

    fn table(&self, kind: ParamKind) -> &[Option<Print>] {
        self.tables
            .iter()
            .find(|(k, _)| *k == kind)
            .map_or(&[], |(_, t)| t.as_slice())
    }

    fn table_mut(&mut self, kind: ParamKind) -> Option<&mut Vec<Option<Print>>> {
        self.tables
            .iter_mut()
            .find(|(k, _)| *k == kind)
            .map(|(_, t)| t)
    }

    /// `serial` du jeu en vigueur `(kind, id)`.
    pub(crate) fn current(&self, kind: ParamKind, id: u8) -> Option<u32> {
        let p = self.table(kind).get(usize::from(id))?.as_ref()?;
        Some(p.serial)
    }

    /// Vrai si un jeu en vigueur de genre `kind` a ces octets (empreinte et taille) et, s'il
    /// dépend d'un autre jeu, a été lu avec celui qui est encore en vigueur : l'unité est alors
    /// ce jeu, inchangé (son identifiant est dans ses octets).
    pub(crate) fn identical(
        &self,
        kind: ParamKind,
        hash: u64,
        len: u64,
        dep_kind: ParamKind,
    ) -> bool {
        let len = sat32(len);
        self.table(kind).iter().flatten().any(|p| {
            p.hash == hash
                && p.len == len
                && p.dep == p.dep_id.and_then(|d| self.current(dep_kind, d))
        })
    }

    /// Range un jeu lu (non identique) ; rend son numéro d'ordre.
    pub(crate) fn record(&mut self, r: Received) -> Recorded {
        let dep = r.dep_on.and_then(|(k, d)| self.current(k, d));
        let serial = self.next_serial;
        self.next_serial = self.next_serial.wrapping_add(1);
        let print = Print {
            hash: r.hash,
            len: sat32(r.len),
            serial,
            dep_id: r.dep_on.map(|(_, d)| d),
            dep,
        };
        let mut redefined = false;
        if let Some(slot) = self
            .table_mut(r.kind)
            .and_then(|t| t.get_mut(usize::from(r.id)))
        {
            redefined = slot.is_some_and(|p| p.hash != print.hash || p.len != print.len);
            *slot = Some(print);
        }
        Recorded {
            serial,
            dep,
            redefined,
        }
    }

    /// Oublie l'empreinte de `(kind, id)` : son événement a été perdu (file pleine), le jeu
    /// sera rendu à sa prochaine réception.
    pub(crate) fn forget(&mut self, kind: ParamKind, id: u8) {
        if let Some(slot) = self
            .table_mut(kind)
            .and_then(|t| t.get_mut(usize::from(id)))
        {
            *slot = None;
        }
    }

    /// Oublie les empreintes du genre `kind` dont le jeu n'est plus en vigueur (`present`
    /// faux) : jeu retiré par une unité illisible de même identifiant.
    pub(crate) fn purge(&mut self, kind: ParamKind, present: impl Fn(u8) -> bool) {
        if let Some(t) = self.table_mut(kind) {
            for (id, slot) in t.iter_mut().enumerate() {
                if slot.is_some() && !present(u8::try_from(id).unwrap_or(u8::MAX)) {
                    *slot = None;
                }
            }
        }
    }
}

/// Règles de dépendance (D4 c) et genres de jeux dont la réception les réarme.
pub(crate) type Rearm = &'static [(&'static str, &'static [ParamKind])];

/// File d'événements, avec les règles (b) et (c) et la retenue des événements d'une AU jusqu'à
/// sa 1re tranche (pour y insérer les redéfinitions à leur place).
pub(crate) struct Events {
    level: SyntaxLevel,
    rearm: Rearm,
    out: Vec<EsEvent>,
    /// Octets de jeux dans `out` et `held`.
    bytes: usize,
    held: Vec<EsEvent>,
    holding: bool,
    /// (règle, classe d'unité) déjà rendues dans l'AU courante (D4 b).
    seen: Vec<(&'static str, u8)>,
    /// (règle, genre du jeu cité, valeur) déjà rendues (D4 c).
    once: VecDeque<(&'static str, Option<ParamKind>, i64)>,
    /// Événements perdus, file pleine.
    dropped: u64,
    /// Voir [`Events::access_from`].
    access: u64,
}

impl Events {
    pub(crate) fn new(level: SyntaxLevel, rearm: Rearm) -> Events {
        Events {
            level,
            rearm,
            out: Vec::new(),
            bytes: 0,
            held: Vec::new(),
            holding: false,
            seen: Vec::new(),
            once: VecDeque::new(),
            dropped: 0,
            access: 0,
        }
    }

    /// Les unités d'avant l'offset d'ES `at` précèdent le premier point d'accès.
    pub(crate) fn access_from(&mut self, at: u64) {
        self.access = at;
    }

    pub(crate) fn level(&self) -> SyntaxLevel {
        self.level
    }

    /// Événements perdus depuis le début, faute de place.
    pub(crate) fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Vrai s'il reste place pour un événement de `size` octets ; sinon, il est compté perdu.
    fn room(&mut self, size: usize) -> bool {
        let room = self.out.len() + self.held.len() < MAX_PENDING_EVENTS
            && self.bytes + size <= MAX_PENDING_EVENT_BYTES;
        if !room {
            self.dropped += 1;
        }
        room
    }

    /// Range un événement (place déjà vérifiée).
    fn push(&mut self, e: EsEvent) {
        if let EsEvent::ParamSet(p) = &e {
            self.bytes += p.bytes.len();
        }
        if self.holding {
            self.held.push(e);
        } else {
            self.out.push(e);
        }
    }

    /// Jeu reçu ; faux s'il est perdu (file pleine) : l'appelant oublie alors son empreinte
    /// ([`Sets::forget`]) pour qu'il soit rendu à sa prochaine réception.
    pub(crate) fn param_set(&mut self, p: ParamSetEvent) -> bool {
        if !self.room(p.bytes.len()) {
            return false;
        }
        self.push(EsEvent::ParamSet(p));
        true
    }

    /// Vrai si la faute passe les règles (b) et (c) et trouve place dans la file ; la marque
    /// alors comme rendue (une faute perdue ne l'est pas). `subject` : genre du jeu que cite une
    /// faute de dépendance (par défaut, le 1er genre qui la réarme) ; la clé (règle, genre,
    /// valeur) empêche l'absence du SPS n de masquer celle du PPS n.
    fn admit(&mut self, f: &FaultEvent, class: u8, subject: Option<ParamKind>) -> bool {
        if self.level == SyntaxLevel::IndexOnly {
            return false;
        }
        let id = f.fault.rule.def.id;
        if self.seen.contains(&(id, class)) {
            return false;
        }
        let key = self
            .rearm
            .iter()
            .find(|(r, _)| *r == id && !(is_missing_set(id) && f.es_offset < self.access))
            .map(|(_, kinds)| (id, subject.or(kinds.first().copied()), f.fault.value));
        if key.is_some_and(|k| self.once.contains(&k)) || !self.room(0) {
            return false;
        }
        if let Some(key) = key {
            if self.once.len() >= MAX_ONCE {
                self.once.pop_front();
            }
            self.once.push_back(key);
        }
        self.seen.push((id, class));
        true
    }

    /// Faute d'une unité de classe `class` (type d'unité pour la règle b).
    pub(crate) fn fault(&mut self, f: FaultEvent, class: u8) {
        self.fault_on(f, class, None);
    }

    /// Faute de dépendance qui cite un jeu de genre `subject` (voir [`Events::admit`]). Une
    /// faute perdue (file pleine) n'est pas tenue pour rendue.
    pub(crate) fn fault_on(&mut self, f: FaultEvent, class: u8, subject: Option<ParamKind>) {
        if self.admit(&f, class, subject) {
            self.push(EsEvent::Fault(f));
        }
    }

    /// Fautes lues dans une unité ; `map` : correspondance des bits avec le flux (octets
    /// d'émulation), absente en MPEG-2.
    pub(crate) fn unit_faults(
        &mut self,
        faults: &Faults,
        map: Option<&Rbsp>,
        es_offset: u64,
        unit_type: u8,
        class: u8,
        subject: Option<ParamKind>,
    ) {
        for &fault in faults.as_slice() {
            let bit = map.map_or(fault.bit, |m| m.nal_bit(fault.bit));
            self.fault_on(
                FaultEvent {
                    es_offset,
                    stream_byte: sat32(bit / 8),
                    unit_type,
                    fault,
                },
                class,
                subject,
            );
        }
    }

    /// Réception d'un jeu `(kind, id)` : réarme les fautes de dépendance qui le citent (D4 c).
    pub(crate) fn rearm(&mut self, kind: ParamKind, id: u8) {
        let rules = self.rearm;
        self.once.retain(|&(r, _, v)| {
            !(v == i64::from(id)
                && rules
                    .iter()
                    .any(|(rule, kinds)| *rule == r && kinds.contains(&kind)))
        });
    }

    /// Nouvelle AU : règle (b) remise à zéro ; avec `hold`, ses événements sont retenus jusqu'à
    /// [`Events::release`].
    pub(crate) fn new_au(&mut self, hold: bool) {
        self.release();
        self.seen.clear();
        self.holding = hold;
    }

    /// Position, dans les événements retenus, du prochain événement.
    pub(crate) fn held_len(&self) -> usize {
        self.held.len()
    }

    /// Insère une faute parmi les événements retenus, à la position `at` (rendue par
    /// [`Events::held_len`] quand l'unité fautive a été lue).
    pub(crate) fn insert_held(&mut self, at: usize, f: FaultEvent, class: u8) {
        if self.admit(&f, class, None) {
            self.held.insert(at.min(self.held.len()), EsEvent::Fault(f));
        }
    }

    /// Rend les événements retenus ; les suivants ne le sont plus.
    pub(crate) fn release(&mut self) {
        self.out.append(&mut self.held);
        self.holding = false;
    }

    /// Événements prêts, dans l'ordre du flux.
    pub(crate) fn drain(&mut self, out: &mut Vec<EsEvent>) {
        let held: usize = self
            .held
            .iter()
            .map(|e| match e {
                EsEvent::ParamSet(p) => p.bytes.len(),
                EsEvent::Fault(_) => 0,
            })
            .sum();
        self.bytes = held;
        out.append(&mut self.out);
    }
}

/// Redéfinitions de jeux lues dans l'AU, jugées à sa 1re tranche : au plus une par (genre,
/// identifiant), aucune en `IndexOnly`.
#[derive(Default)]
pub(crate) struct Redefinitions(Vec<(ParamKind, u8, usize, FaultEvent)>);

impl Redefinitions {
    /// Redéfinition de `(kind, id)` ; `at` : sa position parmi les événements retenus.
    pub(crate) fn note(
        &mut self,
        level: SyntaxLevel,
        kind: ParamKind,
        id: u8,
        at: usize,
        f: FaultEvent,
    ) {
        if level != SyntaxLevel::IndexOnly && !self.0.iter().any(|e| (e.0, e.1) == (kind, id)) {
            self.0.push((kind, id, at, f));
        }
    }

    /// Insère, à leur place, les redéfinitions des jeux que `active` dit activés par l'image ;
    /// oublie les autres.
    pub(crate) fn resolve(&mut self, ev: &mut Events, active: impl Fn(ParamKind, u8) -> bool) {
        for (kind, id, at, f) in std::mem::take(&mut self.0).into_iter().rev() {
            if active(kind, id) {
                ev.insert_held(at, f, f.unit_type);
            }
        }
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ma_bits::rules::{NOT_INTERPRETABLE, TRUNCATED};

    #[test]
    fn fnv1a_continues_over_concatenation() {
        let (a, b) = (&b"sequence_header"[..], &b"\0\0\x01extension"[..]);
        assert_eq!(fnv1a_more(fnv1a(a), b), fnv1a(&[a, b].concat()));
        assert_eq!(fnv1a_more(fnv1a(a), &[]), fnv1a(a));
        assert_eq!(fnv1a_more(fnv1a(&[]), b), fnv1a(b));
        // Valeur de référence de FNV-1a 64 bits (chaîne vide, puis « a »).
        assert_eq!(fnv1a(&[]), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
    }

    fn fault(rule: &'static ma_bits::Rule, value: i64) -> FaultEvent {
        FaultEvent {
            es_offset: 0,
            stream_byte: 0,
            unit_type: 1,
            fault: Fault {
                rule,
                bit: 0,
                value,
            },
        }
    }

    const REARM: Rearm = &[("syn-not-interpretable", &[ParamKind::Pps])];

    #[test]
    fn dependency_faults_are_reported_once_until_rearmed() {
        let mut e = Events::new(SyntaxLevel::Full, REARM);
        let mut out = Vec::new();
        for au in 0..3 {
            e.new_au(false);
            e.fault(fault(&NOT_INTERPRETABLE, 4), 1);
            e.fault(fault(&TRUNCATED, au), 1);
        }
        e.drain(&mut out);
        assert_eq!(out.len(), 4, "{out:?}");
        e.rearm(ParamKind::Sps, 4);
        e.new_au(false);
        e.fault(fault(&NOT_INTERPRETABLE, 4), 1);
        e.rearm(ParamKind::Pps, 4);
        e.new_au(false);
        e.fault(fault(&NOT_INTERPRETABLE, 4), 1);
        e.drain(&mut out);
        assert_eq!(out.len(), 5, "{out:?}");
        // Table bornée : la plus ancienne valeur est chassée, puis signalée de nouveau.
        for v in 100..100 + i64::try_from(MAX_ONCE).unwrap() {
            e.new_au(false);
            e.fault(fault(&NOT_INTERPRETABLE, v), 1);
        }
        e.new_au(false);
        e.fault(fault(&NOT_INTERPRETABLE, 4), 1);
        e.drain(&mut out);
        assert_eq!(out.len(), 5 + MAX_ONCE + 1);
    }

    #[test]
    fn framer_event_queue_is_bounded() {
        let mut e = Events::new(SyntaxLevel::Full, &[]);
        for i in 0..MAX_PENDING_EVENTS + 10 {
            e.new_au(i % 2 == 0);
            e.fault(fault(&TRUNCATED, 0), 1);
        }
        let big = |serial| ParamSetEvent {
            es_offset: 0,
            serial,
            kind: ParamKind::Sps,
            id: 0,
            dep: None,
            bytes: vec![0; 1 << 20].into_boxed_slice(),
        };
        e.param_set(big(0));
        let mut out = Vec::new();
        e.drain(&mut out);
        assert_eq!(out.len(), MAX_PENDING_EVENTS);
        for s in 0..6 {
            e.param_set(big(s));
        }
        e.drain(&mut out);
        assert_eq!(out.len(), MAX_PENDING_EVENTS + 4);
        e.param_set(big(7));
        e.drain(&mut out);
        assert_eq!(out.len(), MAX_PENDING_EVENTS + 5);
    }

    #[test]
    fn identical_set_depends_on_the_set_in_force() {
        let mut s = Sets::new(&[(ParamKind::Sps, 2), (ParamKind::Pps, 2)]);
        let sps = |hash| Received {
            kind: ParamKind::Sps,
            id: 1,
            hash,
            len: 10,
            dep_on: None,
        };
        let pps = Received {
            kind: ParamKind::Pps,
            id: 0,
            hash: 7,
            len: 4,
            dep_on: Some((ParamKind::Sps, 1)),
        };
        // PPS reçu avant son SPS : relu à l'arrivée du SPS.
        assert_eq!(s.record(pps).dep, None);
        assert!(s.identical(ParamKind::Pps, 7, 4, ParamKind::Sps));
        let r = s.record(sps(1));
        assert!(!r.redefined);
        assert!(!s.identical(ParamKind::Pps, 7, 4, ParamKind::Sps));
        assert_eq!(s.record(pps).dep, Some(r.serial));
        assert!(s.identical(ParamKind::Pps, 7, 4, ParamKind::Sps));
        assert!(!s.identical(ParamKind::Pps, 7, 5, ParamKind::Sps));
        assert!(s.record(sps(2)).redefined);
        s.purge(ParamKind::Sps, |id| id != 1);
        assert_eq!(s.current(ParamKind::Sps, 1), None);
        assert_eq!(s.current(ParamKind::Vps, 0), None);
        // Genre sans table : rien n'est rangé.
        assert!(
            !s.record(Received {
                kind: ParamKind::Vps,
                ..sps(3)
            })
            .redefined
        );
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
    }

    #[test]
    fn dropped_events_are_counted_and_not_marked() {
        let mut e = Events::new(SyntaxLevel::Full, REARM);
        for _ in 0..MAX_PENDING_EVENTS {
            e.new_au(false);
            e.fault(fault(&TRUNCATED, 0), 1);
        }
        assert_eq!(e.dropped(), 0);
        // File pleine : la faute de dépendance est perdue, comptée, et non tenue pour rendue.
        e.fault(fault(&NOT_INTERPRETABLE, 4), 1);
        e.new_au(true);
        e.insert_held(0, fault(&TRUNCATED, 2), 2);
        let set = ParamSetEvent {
            es_offset: 0,
            serial: 0,
            kind: ParamKind::Sps,
            id: 0,
            dep: None,
            bytes: Box::new([0x67]),
        };
        assert!(!e.param_set(set.clone()));
        assert_eq!(e.dropped(), 3);
        e.release();
        let mut out = Vec::new();
        e.drain(&mut out);
        assert_eq!(out.len(), MAX_PENDING_EVENTS);
        e.fault(fault(&NOT_INTERPRETABLE, 4), 1);
        e.insert_held(0, fault(&TRUNCATED, 2), 2);
        assert!(e.param_set(set));
        e.release();
        e.drain(&mut out);
        assert_eq!(out.len(), MAX_PENDING_EVENTS + 3);
        assert_eq!(e.dropped(), 3);
    }

    #[test]
    fn dependency_key_includes_the_kind() {
        let mut e = Events::new(SyntaxLevel::Full, REARM);
        e.fault_on(fault(&NOT_INTERPRETABLE, 4), 1, Some(ParamKind::Sps));
        e.new_au(false);
        // PPS 4 non interprétable : distinct du SPS 4 déjà signalé.
        e.fault_on(fault(&NOT_INTERPRETABLE, 4), 1, Some(ParamKind::Pps));
        e.new_au(false);
        e.fault_on(fault(&NOT_INTERPRETABLE, 4), 1, Some(ParamKind::Pps));
        e.fault(fault(&NOT_INTERPRETABLE, 4), 1);
        let mut out = Vec::new();
        e.drain(&mut out);
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn pending_redefinitions_are_bounded() {
        let mut r = Redefinitions::default();
        let mut e = Events::new(SyntaxLevel::Full, &[]);
        e.new_au(true);
        for i in 0..100 {
            r.note(
                SyntaxLevel::Full,
                ParamKind::Sps,
                i % 2,
                i as usize,
                fault(&TRUNCATED, 0),
            );
            r.note(
                SyntaxLevel::IndexOnly,
                ParamKind::Vps,
                0,
                0,
                fault(&TRUNCATED, 0),
            );
        }
        assert_eq!(r.len(), 2);
        r.resolve(&mut e, |k, id| k == ParamKind::Sps && id == 1);
        assert_eq!(r.len(), 0);
        e.release();
        let mut out = Vec::new();
        e.drain(&mut out);
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn index_only_level_gives_no_fault() {
        let mut e = Events::new(SyntaxLevel::IndexOnly, REARM);
        assert_eq!(e.level(), SyntaxLevel::IndexOnly);
        e.new_au(true);
        e.fault(fault(&TRUNCATED, 0), 1);
        e.insert_held(0, fault(&TRUNCATED, 1), 1);
        e.release();
        let mut out = Vec::new();
        e.drain(&mut out);
        assert_eq!(out, Vec::new());
    }
}
