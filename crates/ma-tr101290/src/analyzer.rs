//! Analyseur TR 101 290 : un état par flux, nourri événement par événement du scanner
//! ([`ScanEvent`]) avec l'instant d'arrivée de la passe.
//!
//! Ordre des contrôles d'un créneau : synchronisation (1.2, 1.1, hystérésis) ; échéances des
//! intervalles (1.3, 1.5, 1.6, 2.3a, 2.5, créneau analysé ou non) ; si le créneau est analysé,
//! 2.1, puis 1.4, puis le contenu des tables, le PCR (2.3b, 2.4 ; un 2.4 est donné au jugement
//! du PCR, huit PCR plus tard, à la position de ce PCR), le PTS (2.5), et enfin les sections et
//! la carte des programmes (PID de PCR et flux suivis). Les créneaux à octet de synchro
//! faux reçus pendant que la synchro tient sont analysés (en-tête lu sans l'octet 0x47) ; le
//! créneau de la perte et les suivants ne le sont pas, jusqu'au 5e créneau correct, analysé.
//! Un indicateur désactivé n'est jamais contrôlé. Les paquets de 192 octets (TTS) sont hors du
//! périmètre de la norme : tout y est « non évaluable ».
//!
//! Heure d'arrivée estimée (RPT.ARRIVAL.01) : l'arrivée est toujours extrapolée des PCR
//! (`ma_ts::ArrivalClock`). Les messages des contrôles qui en dépendent sont marqués
//! `ArrivalSource::Estimated` par l'observateur qui les lève : 1.3 et 1.5 (intervalles), 1.6,
//! 2.6 (`tr-cat-missing`, délai de grâce d'arrivée), 2.3a (`tr-pcr-repetition`,
//! `tr-pcr-absent`) et 2.5. 1.1, 1.2, 1.4, 2.1, 2.2, 2.3b, 2.4 et les contenus de tables
//! (`table_id`, embrouillage) ne lisent pas l'arrivée : non marqués.

use std::collections::BTreeMap;
use std::sync::Arc;

use ma_core::{
    DiscCursor, Discontinuities, Indicator, IndicatorState, Message, MessageSink, Param,
};
use ma_store::{PcrInfoRow, TrStateRow};
use ma_ts::{
    AdaptationField, Packet, PacketFormat, PacketHeader, ScanEvent, ScannedPacket, Section,
    SectionAssembler, StreamKind, parse_header, parse_packet_unsynced,
};

use crate::config::{TeiPolicy, TrConfig};
use crate::continuity::{CcVerdict, Continuity, PIDS};
use crate::messages::{
    CC_DUPLICATE, CC_ERROR, FORMAT_UNSUPPORTED, PMT_BUDGET, SYNC_BYTE, SYNC_LOSS, SYNC_OFFGRID,
    SYNC_REGAINED, TRANSPORT_ERROR, info, occurrence,
};
use crate::pcr::PcrChecks;
use crate::programs::Programs;
use crate::pts::PtsChecks;
use crate::sync::{SyncState, Verdict};
use crate::tables::Tables;

const SYNC: u8 = 0x47;
const NULL_PID: u16 = 0x1FFF;
/// PID des tables assemblées en permanence : PAT, CAT, NIT, SDT/BAT, EIT, TDT/TOT.
const TABLE_PIDS: [u16; 6] = [0x0000, 0x0001, 0x0010, 0x0011, 0x0012, 0x0014];
/// Taille d'un paquet TTS, citée par `tr-format-unsupported`.
const TTS_SIZE: u64 = 192;

/// Sortie de l'analyseur : occurrence d'un indicateur, ou information.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrOutput {
    Occurrence {
        indicator: Indicator,
        message: Message,
    },
    Info(Message),
}

/// Puits jetable des assembleurs de sections : leurs messages (`ts-psi-*`) sont déjà donnés par
/// l'indexation, aucun n'entre dans les sorties de l'analyse (C33).
struct Discard;

impl MessageSink for Discard {
    fn push(&mut self, _: Message) {}
}

/// Contrôles faits et occurrences d'un indicateur.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Counts {
    pub(crate) checks: u64,
    pub(crate) errors: u64,
}

impl Counts {
    pub(crate) fn state(self, indicator: Indicator) -> IndicatorState {
        if self.errors > 0 {
            if indicator.priority() == 1 {
                IndicatorState::Error
            } else {
                IndicatorState::Warning
            }
        } else if self.checks > 0 {
            IndicatorState::Correct
        } else {
            IndicatorState::Pending
        }
    }
}

/// Position d'un créneau (ou du premier octet perdu d'une reprise hors grille).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Slot {
    pub(crate) offset: u64,
    pub(crate) index: u64,
    pub(crate) arrival: Option<i64>,
}

/// Position d'un message : offset, numéro de paquet, arrivée, et PID avec son programme.
pub(crate) fn place(programs: &Programs, m: Message, slot: Slot, pid: Option<u16>) -> Message {
    let mut m = m.at(slot.offset).packet(slot.index);
    if let Some(pid) = pid {
        m = m.pid(pid);
        if let Some(p) = programs.program_of(pid) {
            m = m.program(p);
        }
    }
    if let Some(a) = slot.arrival {
        m = m.arrival(a);
    }
    m
}

/// Défaut de synchronisation d'un créneau, pour le message 1.2.
#[derive(Debug, Clone, Copy)]
enum SyncFault {
    /// Octet lu à la place de 0x47.
    Byte(u8),
    /// Octets parasites hors grille.
    OffGrid(u64),
}

/// Limites reconstituées parcourues avec le flux : nombre de limites atteintes, et par PID le
/// nombre vu par son dernier paquet (et par son dernier PCR).
#[derive(Default)]
struct SoftBoundaries {
    offsets: Option<Arc<[u64]>>,
    next: usize,
    reached: u32,
    pid_seen: Vec<u32>,
    pcr_seen: Vec<u32>,
}

impl SoftBoundaries {
    fn new(offsets: Arc<[u64]>) -> SoftBoundaries {
        if offsets.is_empty() {
            return SoftBoundaries::default();
        }
        SoftBoundaries {
            offsets: Some(offsets),
            next: 0,
            reached: 0,
            pid_seen: vec![0; PIDS],
            pcr_seen: vec![0; PIDS],
        }
    }

    /// Paquet d'offset `offset` : les limites `<= offset` sont atteintes.
    fn reach(&mut self, offset: u64) {
        let Some(o) = &self.offsets else { return };
        while self.next < o.len() && o[self.next] <= offset {
            self.next += 1;
            self.reached = self.reached.wrapping_add(1);
        }
    }

    /// Aucun paquet de `pid` à charge utile depuis la dernière limite atteinte, avant le paquet
    /// courant. Seul un tel paquet (`payload`) consomme la marque : le compteur ne compte pas les
    /// autres, un saut ne se voit qu'à lui.
    fn first_of(&mut self, pid: u16, payload: bool) -> bool {
        if payload {
            return Self::first(&mut self.pid_seen, self.reached, pid);
        }
        self.pid_seen
            .get(usize::from(pid) % PIDS)
            .is_some_and(|&s| s != self.reached)
    }

    /// Le PCR du paquet courant est le 1er de `pid` depuis la dernière limite atteinte.
    fn first_pcr_of(&mut self, pid: u16) -> bool {
        Self::first(&mut self.pcr_seen, self.reached, pid)
    }

    fn first(seen: &mut [u32], reached: u32, pid: u16) -> bool {
        let Some(s) = seen.get_mut(usize::from(pid) % PIDS) else {
            return false;
        };
        let first = *s != reached;
        *s = reached;
        first
    }
}

/// Analyseur TR 101 290 d'un flux.
pub struct TrAnalyzer {
    cfg: TrConfig,
    /// Format hors périmètre (TTS) : rien n'est contrôlé.
    unsupported: bool,
    announced: bool,
    sync: SyncState,
    sync_loss: Counts,
    sync_byte: Counts,
    cc: Continuity,
    /// 2.1 par PID.
    tei: Vec<Counts>,
    programs: Programs,
    /// 1.3, 1.5, 1.6, 2.2, 2.6.
    tables: Tables,
    /// 2.3a, 2.3b, 2.4.
    pcr: PcrChecks,
    /// 2.5.
    pts: PtsChecks,
    /// Assembleurs des PID de tables fixes ([`TABLE_PIDS`]) et des PMT de la PAT courante.
    assemblers: BTreeMap<u16, SectionAssembler>,
    /// Paquet et arrivée où commence la section en cours de chaque assembleur : une occurrence
    /// d'une section sur plusieurs paquets est placée là, avec cette arrivée (C15).
    section_starts: BTreeMap<u16, (u64, Option<i64>)>,
    sections: Vec<Section>,
    /// Discontinuités déclarées hors bande (ressource segmentée), parcourues avec le flux.
    disc: Option<DiscCursor>,
    /// Discontinuités déclarées atteintes, et par PID de tables celles déjà vues par un de ses
    /// paquets à charge utile : le 1er qui suit une jonction est lu avec
    /// `discontinuity_indicator`, comme par l'index (un compteur égal n'est pas un doublon).
    declared: u32,
    tables_declared: BTreeMap<u16, u32>,
    /// Limites reconstituées (voir [`TrAnalyzer::set_soft_boundaries`]).
    soft: SoftBoundaries,
    /// Assembleurs ajoutés ou retirés (PID de PMT apparus ou disparus).
    #[cfg(test)]
    assembler_syncs: u64,
}

impl TrAnalyzer {
    #[must_use]
    pub fn new(cfg: TrConfig, format: PacketFormat) -> TrAnalyzer {
        let assemblers = TABLE_PIDS
            .iter()
            .map(|&p| (p, SectionAssembler::new(p)))
            .collect();
        TrAnalyzer {
            tables: Tables::new(&cfg),
            pcr: PcrChecks::new(&cfg),
            pts: PtsChecks::new(&cfg),
            cfg,
            unsupported: format == PacketFormat::Tts192,
            announced: false,
            sync: SyncState::new(),
            sync_loss: Counts::default(),
            sync_byte: Counts::default(),
            cc: Continuity::new(),
            tei: vec![Counts::default(); PIDS],
            programs: Programs::new(),
            assemblers,
            section_starts: BTreeMap::new(),
            sections: Vec::new(),
            disc: None,
            declared: 0,
            tables_declared: BTreeMap::new(),
            soft: SoftBoundaries::default(),
            #[cfg(test)]
            assembler_syncs: 0,
        }
    }

    /// Discontinuités déclarées hors bande (ressource segmentée : `EXT-X-DISCONTINUITY`,
    /// segment perdu ; le même `Arc` que l'index) : au premier créneau d'offset ≥ chacune, la
    /// continuité (1.4) de chaque PID repart sans erreur et le PCR suivant de chaque PID est lu
    /// comme s'il portait `discontinuity_indicator`. Ailleurs, un saut de CC ou de PCR entre deux
    /// segments reste un défaut (SEG.CONT.01). O(1) par paquet.
    pub fn set_discontinuities(&mut self, d: &Arc<Discontinuities>) {
        self.disc = Some(d.cursor());
    }

    /// Limites qui touchent un segment reconstitué (offsets triés ; HLS.RECON.06) : un défaut de
    /// continuité (1.4) levé au 1er paquet de chaque PID qui suit l'une d'elles, ou un défaut de
    /// PCR (2.3, 2.4) levé au 1er PCR de chaque PID qui la suit, passe d'erreur à avertissement et
    /// porte `reconstructed` ([`Message::at_soft_boundary`]). Seule la gravité change : rien
    /// n'est réancré, contrairement aux discontinuités déclarées. O(1) par paquet.
    pub fn set_soft_boundaries(&mut self, b: &Arc<[u64]>) {
        self.soft = SoftBoundaries::new(Arc::clone(b));
    }

    /// Un événement du scanner, avec l'instant d'arrivée de son créneau (ticks de 27 MHz) ; les
    /// occurrences et informations s'ajoutent à `out`.
    pub fn event(&mut self, ev: &ScanEvent<'_>, arrival: Option<i64>, out: &mut Vec<TrOutput>) {
        if self.unsupported {
            self.announce(out);
            return;
        }
        if let Some(c) = self.disc.as_mut() {
            let at = match ev {
                ScanEvent::Packet(p) => Some(p.offset),
                ScanEvent::BadSync { offset, .. } | ScanEvent::BadAdaptation { offset, .. } => {
                    Some(*offset)
                }
                ScanEvent::Resync { .. } => None,
            };
            if at.is_some_and(|o| c.hit(o)) {
                self.declared = self.declared.wrapping_add(1);
                self.cc.reanchor_all();
                self.pcr.declare();
            }
        }
        if let ScanEvent::Packet(p) = ev {
            self.soft.reach(p.offset);
        }
        match ev {
            ScanEvent::Packet(p) => {
                let slot = Slot {
                    offset: p.offset,
                    index: p.index,
                    arrival,
                };
                if self.sync_slot(true, slot, SyncFault::Byte(SYNC), out) {
                    self.packet(slot, p.packet.header, Some(&p.packet), out);
                }
            }
            ScanEvent::BadSync { offset, index, raw } => {
                let slot = Slot {
                    offset: *offset,
                    index: *index,
                    arrival,
                };
                // 1.2 se décide sur l'octet lu : les créneaux suivants d'un même saut peuvent
                // porter 0x47.
                if self.sync_slot(raw[0] == SYNC, slot, SyncFault::Byte(raw[0]), out) {
                    match parse_packet_unsynced(raw) {
                        Ok(pkt) => self.packet(slot, pkt.header, Some(&pkt), out),
                        Err(_) => self.packet(slot, parse_header(raw), None, out),
                    }
                }
            }
            ScanEvent::BadAdaptation {
                offset,
                index,
                header,
            } => {
                let slot = Slot {
                    offset: *offset,
                    index: *index,
                    arrival,
                };
                if self.sync_slot(true, slot, SyncFault::Byte(SYNC), out) {
                    self.packet(slot, *header, None, out);
                }
            }
            ScanEvent::Resync {
                lost,
                resumed,
                index,
            } => {
                let slot = Slot {
                    offset: *lost,
                    index: *index,
                    arrival,
                };
                let v = self.sync.resync();
                self.sync_outputs(
                    v,
                    slot,
                    SyncFault::OffGrid(resumed.saturating_sub(*lost)),
                    out,
                );
                self.tick(slot, out);
            }
        }
    }

    /// Temps de référence de l'horloge de la passe, avant chaque événement
    /// ([`ma_ts::ArrivalClock::reference_time`]) : sert à confirmer un 2.3a sur un PID de PCR qui
    /// n'est pas la référence (voir `pcr.rs`). Sans lui, une candidate de ce PID attend le PCR
    /// suivant.
    pub fn reference_time(&mut self, time: Option<(u16, i64)>) {
        self.pcr.reference_time(time);
    }

    /// Fin du flux.
    pub fn finish(&mut self, out: &mut Vec<TrOutput>) {
        if self.unsupported {
            self.announce(out);
        } else {
            self.tables.finish(out);
            self.pcr.finish(&self.programs, out);
        }
    }

    /// Informations PCR (mesure informative de 2.4) des tranches de 100 ms closes depuis le
    /// dernier appel ; `finish` clôt les tranches ouvertes. À relever régulièrement : les lignes
    /// attendent ici jusqu'au relevé.
    pub fn take_pcr_info(&mut self) -> Vec<PcrInfoRow> {
        self.pcr.take_info()
    }

    /// Premier programme de la PAT en vigueur (programme d'une occurrence sur un PID hors
    /// programme, C25).
    pub(crate) fn reference_program(&self) -> Option<u16> {
        self.programs.reference_program()
    }

    /// États des indicateurs : 1.1 et 1.2 pour le multiplex, 1.4 et 2.1 par PID, puis ceux des
    /// tables (1.3 sur le PID 0, 1.5 par programme, 1.6 et 2.2 par PID, 2.6 sur le PID 1). Un indicateur
    /// désactivé a une seule ligne, sans PID, `Disabled` ; pour un format hors périmètre, chaque
    /// indicateur actif est `NotEvaluable`.
    #[must_use]
    pub fn states(&self) -> Vec<TrStateRow> {
        let row = |indicator, pid: Option<u16>, state, checks| TrStateRow {
            indicator,
            pid,
            program: pid.and_then(|p| self.programs.program_of(p)),
            state,
            checks,
            mean_bps: None,
        };
        let disabled = |i| row(i, None, IndicatorState::Disabled, 0);
        if self.unsupported {
            return Indicator::ALL
                .iter()
                .map(|&i| {
                    if self.cfg.is_enabled(i) {
                        row(i, None, IndicatorState::NotEvaluable, 0)
                    } else {
                        disabled(i)
                    }
                })
                .collect();
        }
        let mut v = Vec::new();
        for (i, c) in [
            (Indicator::SyncLoss, self.sync_loss),
            (Indicator::SyncByte, self.sync_byte),
        ] {
            v.push(if self.cfg.is_enabled(i) {
                row(i, None, c.state(i), c.checks)
            } else {
                disabled(i)
            });
        }
        let cc = Indicator::Continuity;
        if self.cfg.is_enabled(cc) {
            // Défauts aux seules limites reconstituées : avertissement (HLS.RECON.06).
            v.extend(self.cc.rows().map(|(pid, checks, errors, soft)| {
                let state = if errors == 0 && soft > 0 {
                    IndicatorState::Warning
                } else {
                    Counts { checks, errors }.state(cc)
                };
                row(cc, Some(pid), state, checks)
            }));
        } else {
            v.push(disabled(cc));
        }
        let te = Indicator::TransportError;
        if self.cfg.is_enabled(te) {
            v.extend(
                self.tei
                    .iter()
                    .zip(0u16..)
                    .filter(|(c, _)| c.checks > 0)
                    .map(|(c, pid)| row(te, Some(pid), c.state(te), c.checks)),
            );
        } else {
            v.push(disabled(te));
        }
        self.tables.rows(&self.programs, &mut v);
        self.pcr.rows(&self.programs, &mut v);
        self.pts.rows(&self.programs, &mut v);
        v
    }

    fn announce(&mut self, out: &mut Vec<TrOutput>) {
        if !self.announced {
            self.announced = true;
            out.push(TrOutput::Info(
                info(&FORMAT_UNSUPPORTED).param("format", Param::UInt(TTS_SIZE)),
            ));
        }
    }

    fn place(&self, m: Message, slot: Slot, pid: Option<u16>) -> Message {
        place(&self.programs, m, slot, pid)
    }

    /// Échéances d'un créneau, analysé ou non : 1.3, 1.5, 1.6, puis 2.3a et 2.5.
    fn tick(&mut self, slot: Slot, out: &mut Vec<TrOutput>) {
        self.tables.tick(slot, &self.programs, out);
        self.pcr.tick(slot, &self.programs, out);
        self.pts.tick(slot, &self.programs, out);
    }

    /// Hystérésis de synchro pour un créneau de la grille ; vrai si le créneau est analysé.
    fn sync_slot(
        &mut self,
        ok: bool,
        slot: Slot,
        fault: SyncFault,
        out: &mut Vec<TrOutput>,
    ) -> bool {
        let v = self.sync.slot(ok);
        self.sync_outputs(v, slot, fault, out);
        self.tick(slot, out);
        v.analyzed
    }

    /// Occurrences 1.2 et 1.1, et information de reprise, d'un verdict de synchro.
    fn sync_outputs(&mut self, v: Verdict, slot: Slot, fault: SyncFault, out: &mut Vec<TrOutput>) {
        let byte = Indicator::SyncByte;
        if self.cfg.is_enabled(byte) && v.byte_checked {
            self.sync_byte.checks += 1;
            if v.byte_error {
                self.sync_byte.errors += 1;
                let m = match fault {
                    SyncFault::Byte(b) => {
                        occurrence(&SYNC_BYTE, byte).param("value", Param::UInt(u64::from(b)))
                    }
                    SyncFault::OffGrid(n) => {
                        occurrence(&SYNC_OFFGRID, byte).param("skipped", Param::UInt(n))
                    }
                };
                out.push(TrOutput::Occurrence {
                    indicator: byte,
                    message: self.place(m, slot, None),
                });
            }
        }
        let loss = Indicator::SyncLoss;
        if !self.cfg.is_enabled(loss) {
            return;
        }
        self.sync_loss.checks += 1;
        if v.lost {
            self.sync_loss.errors += 1;
            self.cc.sync_lost(slot.index);
            out.push(TrOutput::Occurrence {
                indicator: loss,
                message: self.place(occurrence(&SYNC_LOSS, loss), slot, None),
            });
        }
        if v.regained {
            out.push(TrOutput::Info(self.place(info(&SYNC_REGAINED), slot, None)));
        }
    }

    /// Créneau analysé : 2.1, 1.4, puis les tables. `pkt` manque quand le champ d'adaptation est
    /// illisible (seul l'en-tête est connu).
    fn packet(
        &mut self,
        slot: Slot,
        header: PacketHeader,
        pkt: Option<&Packet<'_>>,
        out: &mut Vec<TrOutput>,
    ) {
        let pid = header.pid;
        let te = Indicator::TransportError;
        if self.cfg.is_enabled(te) {
            let c = &mut self.tei[usize::from(pid) % PIDS];
            c.checks += 1;
            if header.tei {
                c.errors += 1;
                if self.cfg.tei == TeiPolicy::Analyze {
                    self.cc.tei(pid, slot.index);
                }
                out.push(TrOutput::Occurrence {
                    indicator: te,
                    message: self.place(occurrence(&TRANSPORT_ERROR, te), slot, Some(pid)),
                });
            }
        }
        if header.tei && self.cfg.tei == TeiPolicy::Ignore {
            // Invisible des autres contrôles ; le paquet suivant du PID devient la référence.
            self.cc.reanchor(pid);
            return;
        }
        // 1er paquet du PID (et 1er PCR du PID) depuis la dernière limite reconstituée.
        let soft_cc = self.soft.first_of(pid, header.afc & 1 != 0);
        let soft_pcr = pkt
            .and_then(|p| p.adaptation)
            .is_some_and(|a| a.pcr.is_some())
            && self.soft.first_pcr_of(pid);
        let cc = Indicator::Continuity;
        if pid != NULL_PID && self.cfg.is_enabled(cc) {
            let discontinuity = pkt
                .and_then(|p| p.adaptation)
                .is_some_and(|a| a.discontinuity);
            let (verdict, cause) =
                self.cc
                    .check(pid, header.cc, header.afc & 1 != 0, discontinuity);
            let m = match verdict {
                CcVerdict::Error { expected, got } => Some(
                    occurrence(&CC_ERROR, cc)
                        .param("expected", Param::UInt(u64::from(expected)))
                        .param("got", Param::UInt(u64::from(got))),
                ),
                CcVerdict::Duplicate { cc: v } => {
                    Some(occurrence(&CC_DUPLICATE, cc).param("cc", Param::UInt(u64::from(v))))
                }
                CcVerdict::Unchecked | CcVerdict::Ok => None,
            };
            if let Some(m) = m {
                self.pcr.cc_error(pid, slot.index);
                let mut m = self.place(m, slot, Some(pid));
                if let Some(c) = cause {
                    m = m.cause(c);
                }
                if soft_cc {
                    m = m.at_soft_boundary();
                    self.cc.soften(pid);
                }
                out.push(TrOutput::Occurrence {
                    indicator: cc,
                    message: m,
                });
            }
        }
        self.tables.packet(slot, header, &self.programs, out);
        let from = out.len();
        self.pcr.packet(
            slot,
            pid,
            pkt.and_then(|p| p.adaptation),
            &self.programs,
            out,
        );
        if soft_pcr {
            for o in &mut out[from..] {
                if let TrOutput::Occurrence {
                    indicator: Indicator::PcrDiscontinuity | Indicator::PcrAccuracy,
                    message,
                } = o
                    && message.pid == Some(pid)
                {
                    *message = message.clone().at_soft_boundary();
                }
            }
        }
        self.pts.packet(slot, header, pkt.map(|p| p.payload));
        if let Some(p) = pkt {
            self.sections(slot, p, out);
        }
    }

    /// Sections des tables : contrôles (1.3, 1.5, 2.2, 2.6), puis carte des programmes ; les
    /// programmes et PID déclarés qui changent sont transmis aux compteurs (1.5, 1.6).
    fn sections(&mut self, slot: Slot, pkt: &Packet<'_>, out: &mut Vec<TrOutput>) {
        let pid = pkt.header.pid;
        let Some(asm) = self.assemblers.get_mut(&pid) else {
            return;
        };
        let mut scanned = ScannedPacket {
            offset: slot.offset,
            index: slot.index,
            packet: *pkt,
        };
        if self.declared > 0
            && pkt.header.afc & 1 != 0
            && self.tables_declared.insert(pid, self.declared) != Some(self.declared)
        {
            scanned
                .packet
                .adaptation
                .get_or_insert(AdaptationField {
                    discontinuity: false,
                    random_access: false,
                    pcr: None,
                })
                .discontinuity = true;
        }
        self.sections.clear();
        asm.push(&scanned, &mut self.sections, &mut Discard);
        let pending = asm.pending_start() == Some(slot.offset);
        let earlier = self.section_starts.get(&pid).copied();
        for s in &self.sections {
            let arrival = if s.packet == slot.index {
                slot.arrival
            } else {
                earlier.and_then(|(packet, a)| if packet == s.packet { a } else { None })
            };
            self.tables
                .section(pid, s, slot, arrival, &self.programs, out);
            self.programs.on_section(pid, s);
        }
        if pending {
            self.section_starts.insert(pid, (slot.index, slot.arrival));
        }
        if let Some(program) = self.programs.take_budget_refusal() {
            let m = info(&PMT_BUDGET).param("program", Param::UInt(u64::from(program)));
            out.push(TrOutput::Info(self.place(m, slot, Some(pid))));
        }
        // Seuls les assembleurs des PID de PMT apparus ou disparus sont revus : le coût suit la
        // taille de la section changée, jamais celle de la PAT.
        for (p, added) in self.programs.take_pmt_pid_changes() {
            if TABLE_PIDS.contains(&p) {
                continue;
            }
            #[cfg(test)]
            {
                self.assembler_syncs += 1;
            }
            if added {
                self.assemblers
                    .entry(p)
                    .or_insert_with(|| SectionAssembler::new(p));
            } else {
                self.assemblers.remove(&p);
                self.section_starts.remove(&p);
            }
        }
        for (n, pmt_pid) in self.programs.take_program_changes() {
            self.tables.program_changed(n, pmt_pid, slot);
        }
        for p in self.programs.take_declared_changes() {
            let pcr = self.programs.is_pcr_pid(p);
            let av = matches!(
                self.programs.kind_of(p),
                Some(StreamKind::Video(_) | StreamKind::Audio(_))
            );
            let declared =
                self.programs.is_declared(p) && (self.cfg.pid_missing_all_streams || av || pcr);
            self.tables.declared(p, declared, slot);
            self.pcr.watch(p, pcr, slot, &self.programs, out);
            self.pts.watch(p, av, slot);
        }
    }
}

#[cfg(test)]
#[allow(clippy::cast_possible_truncation)]
mod tests {
    use std::collections::BTreeSet;

    use ma_core::{Cause, Indicator, IndicatorState, Message, Param, Severity, VecSink};
    use ma_io::testing::MemSource;
    use ma_ts::testutil::{AfSpec, packet, repacketize};
    use ma_ts::{ArrivalClock, PacketFormat, PacketScanner, ScanEvent, detect_format};
    use proptest::prelude::*;

    use super::*;
    use crate::{SynthMux, TeiPolicy, TrConfig};

    const NULL: u16 = 0x1FFF;
    const VIDEO: u16 = 0x100;
    const AUDIO: u16 = 0x101;

    /// Multiplex de la fiche : 2 s à 4 Mb/s.
    fn mux() -> Vec<[u8; 188]> {
        SynthMux::new(4_000_000, 2.0).packets()
    }

    fn flat(p: &[[u8; 188]]) -> Vec<u8> {
        p.iter().flatten().copied().collect()
    }

    fn pid(p: &[u8; 188]) -> u16 {
        u16::from(p[1] & 0x1F) << 8 | u16::from(p[2])
    }

    fn cc(p: &[u8; 188]) -> u8 {
        p[3] & 0x0F
    }

    fn set_cc(p: &mut [u8; 188], v: u8) {
        p[3] = (p[3] & 0xF0) | (v & 0x0F);
    }

    fn has_payload(p: &[u8; 188]) -> bool {
        p[3] & 0x10 != 0
    }

    fn of_pid(p: &[[u8; 188]], want: u16, from: usize) -> Vec<usize> {
        (from..p.len()).filter(|&i| pid(&p[i]) == want).collect()
    }

    /// Analyse complète d'un flux : scanner, horloge d'arrivée de la passe, analyseur.
    fn run_fmt(bytes: &[u8], format: PacketFormat, cfg: TrConfig) -> (Vec<TrOutput>, TrAnalyzer) {
        let start = detect_format(bytes).map_or(0, |(_, o)| o as u64);
        let src = MemSource::new(bytes.to_vec());
        let mut sink = VecSink::default();
        let mut sc = PacketScanner::new(&src, format, start, None);
        let mut clock = ArrivalClock::new();
        let mut a = TrAnalyzer::new(cfg, format);
        let mut out = Vec::new();
        while let Some(ev) = sc.next_event(&mut sink).expect("source en mémoire") {
            feed(&mut clock, &mut a, &ev, &mut out);
        }
        a.finish(&mut out);
        (out, a)
    }

    fn feed(
        clock: &mut ArrivalClock,
        a: &mut TrAnalyzer,
        ev: &ScanEvent<'_>,
        out: &mut Vec<TrOutput>,
    ) {
        let at = match ev {
            ScanEvent::Packet(p) => {
                if let Some(af) = p.packet.adaptation
                    && let Some(pcr) = af.pcr
                {
                    clock.see(p.packet.header.pid, p.offset, pcr, af.discontinuity);
                }
                p.offset
            }
            ScanEvent::BadSync { offset, .. } | ScanEvent::BadAdaptation { offset, .. } => *offset,
            ScanEvent::Resync { lost, .. } => *lost,
        };
        // Comme `ma_ts::Observers::event` en production.
        a.reference_time(clock.reference_time());
        a.event(ev, clock.arrival(at), out);
    }

    fn run(p: &[[u8; 188]], cfg: TrConfig) -> (Vec<TrOutput>, TrAnalyzer) {
        run_fmt(&flat(p), PacketFormat::Ts188, cfg)
    }

    fn occ(out: &[TrOutput], ind: Indicator) -> Vec<&Message> {
        out.iter()
            .filter_map(|o| match o {
                TrOutput::Occurrence { indicator, message } if *indicator == ind => Some(message),
                _ => None,
            })
            .collect()
    }

    fn assert_none(out: &[TrOutput], ind: Indicator) {
        let v = occ(out, ind);
        assert!(v.is_empty(), "{v:?}");
    }

    fn infos(out: &[TrOutput]) -> Vec<&Message> {
        out.iter()
            .filter_map(|o| match o {
                TrOutput::Info(m) => Some(m),
                TrOutput::Occurrence { .. } => None,
            })
            .collect()
    }

    fn packets_of(ms: &[&Message]) -> Vec<u64> {
        ms.iter()
            .map(|m| m.packet.expect("numéro de paquet"))
            .collect()
    }

    fn param(m: &Message, name: &str) -> Option<Param> {
        m.params
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| v.clone())
    }

    fn corrupt_sync(p: &mut [[u8; 188]], slots: std::ops::Range<usize>) {
        for i in slots {
            p[i][0] = 0x00;
        }
    }

    fn state(a: &TrAnalyzer, ind: Indicator, pid: Option<u16>) -> Option<IndicatorState> {
        a.states()
            .into_iter()
            .find(|r| r.indicator == ind && r.pid == pid)
            .map(|r| r.state)
    }

    #[ma_trace::covers("TS.TR1.SYNC.01")]
    #[test]
    fn three_bad_sync_bytes_lose_sync_at_the_third() {
        let mut p = mux();
        corrupt_sync(&mut p, 1000..1003);
        let (out, a) = run(&p, TrConfig::default());
        let sb = occ(&out, Indicator::SyncByte);
        assert_eq!(packets_of(&sb), [1000, 1001, 1002]);
        for m in &sb {
            assert_eq!(m.offset, Some(m.packet.unwrap() * 188));
            assert_eq!(param(m, "value"), Some(Param::UInt(0)));
            assert_eq!(m.family, ma_core::Family::Tr101290);
            assert_eq!((m.severity, m.sub_family), (Severity::Error, "p1"));
        }
        let loss = occ(&out, Indicator::SyncLoss);
        assert_eq!(packets_of(&loss), [1002]);
        assert_eq!(loss[0].id, "tr-sync-loss");
        assert!(loss[0].params.is_empty(), "{:?}", loss[0].params);
        let regained: Vec<_> = infos(&out)
            .into_iter()
            .filter(|m| m.id == "tr-sync-regained")
            .collect();
        assert_eq!(packets_of(&regained), [1007]);
        assert_eq!(regained[0].severity, Severity::Info);
        assert_eq!(
            state(&a, Indicator::SyncLoss, None),
            Some(IndicatorState::Error)
        );
        assert_eq!(
            state(&a, Indicator::SyncByte, None),
            Some(IndicatorState::Error)
        );
    }

    #[ma_trace::covers("TS.TR1.SYNC.01")]
    #[test]
    fn two_bad_sync_bytes_are_not_a_loss() {
        let mut p = mux();
        corrupt_sync(&mut p, 1000..1002);
        let (out, a) = run(&p, TrConfig::default());
        assert_eq!(packets_of(&occ(&out, Indicator::SyncByte)), [1000, 1001]);
        assert_none(&out, Indicator::SyncLoss);
        // Les deux paquets sont analysés : aucune rupture de continuité.
        assert_none(&out, Indicator::Continuity);
        assert!(infos(&out).is_empty(), "{:?}", infos(&out));
        assert_eq!(
            state(&a, Indicator::SyncLoss, None),
            Some(IndicatorState::Correct)
        );
    }

    #[ma_trace::covers("TS.TR1.SBYTE.01")]
    #[test]
    fn one_bad_sync_byte_at_packet_500() {
        let mut p = mux();
        p[500][0] = 0x48;
        let (out, _) = run(&p, TrConfig::default());
        let sb = occ(&out, Indicator::SyncByte);
        assert_eq!(sb.len(), 1);
        assert_eq!(sb[0].offset, Some(500 * 188));
        assert_eq!(sb[0].packet, Some(500));
        assert_eq!(param(sb[0], "value"), Some(Param::UInt(0x48)));
        assert_eq!(sb[0].id, "tr-sync-byte");
        assert_none(&out, Indicator::SyncLoss);
        assert_none(&out, Indicator::Continuity);
    }

    #[test]
    fn off_grid_resync_is_a_loss() {
        let p = mux();
        let mut bytes = flat(&p);
        // 50 octets parasites devant le paquet 1001 : la grille reprend hors période.
        let at = 1001 * 188;
        bytes.splice(at..at, std::iter::repeat_n(0u8, 50));
        let (out, _) = run_fmt(&bytes, PacketFormat::Ts188, TrConfig::default());
        let sb = occ(&out, Indicator::SyncByte);
        let loss = occ(&out, Indicator::SyncLoss);
        assert_eq!(sb.len(), 1);
        assert_eq!(loss.len(), 1);
        for m in [sb[0], loss[0]] {
            // C23 : occurrence au premier octet perdu, numéro du créneau suivant.
            assert_eq!(m.offset, Some(at as u64));
            assert_eq!(m.packet, Some(1001));
        }
        assert_eq!(sb[0].id, "tr-sync-offgrid");
        assert_eq!(param(sb[0], "skipped"), Some(Param::UInt(50)));
        // Reprise au 5e créneau correct de la nouvelle grille (1001 à 1005).
        let regained: Vec<_> = infos(&out)
            .into_iter()
            .filter(|m| m.id == "tr-sync-regained")
            .collect();
        assert_eq!(packets_of(&regained), [1005]);
        // Les 1.4 qui suivent citent la perte.
        let cc = occ(&out, Indicator::Continuity);
        assert!(!cc.is_empty(), "aucun 1.4 après la reprise");
        for m in cc {
            assert_eq!(m.cause, Some(Cause::indicator(Indicator::SyncLoss, 1001)));
        }
    }

    #[test]
    fn no_sync_byte_error_while_out_of_sync() {
        let mut p = mux();
        corrupt_sync(&mut p, 1000..1300);
        let (out, _) = run(&p, TrConfig::default());
        assert_eq!(
            packets_of(&occ(&out, Indicator::SyncByte)),
            [1000, 1001, 1002]
        );
        assert_eq!(packets_of(&occ(&out, Indicator::SyncLoss)), [1002]);
        let regained: Vec<_> = infos(&out)
            .into_iter()
            .filter(|m| m.id == "tr-sync-regained")
            .collect();
        assert_eq!(packets_of(&regained), [1304]);
    }

    #[ma_trace::covers("TS.TR1.CC.01", "RPT.ARRIVAL.01")]
    #[test]
    fn removed_packet_expected_n_got_n_plus_2() {
        let mut p = mux();
        let audio = of_pid(&p, AUDIO, 2000);
        let (prev, removed, next) = (audio[0], audio[1], audio[2]);
        let n = cc(&p[prev]);
        p[removed] = packet(NULL, false, 0, None, &[]);
        let (out, _) = run(&p, TrConfig::default());
        let cc_err = occ(&out, Indicator::Continuity);
        assert_eq!(cc_err.len(), 1, "{cc_err:?}");
        let m = cc_err[0];
        assert_eq!(m.id, "tr-cc-error");
        // 1.4 ne lit pas l'heure d'arrivée : le message n'est pas marqué.
        assert_eq!(m.arrival_source, None);
        assert_eq!(m.pid, Some(AUDIO));
        assert_eq!(m.packet, Some(next as u64));
        assert_eq!(m.offset, Some(next as u64 * 188));
        assert_eq!(m.program, Some(1));
        assert!(m.arrival.is_some());
        assert_eq!(m.cause, None);
        assert_eq!(
            param(m, "expected"),
            Some(Param::UInt(u64::from((n + 1) & 0x0F)))
        );
        assert_eq!(
            param(m, "got"),
            Some(Param::UInt(u64::from((n + 2) & 0x0F)))
        );
    }

    #[ma_trace::covers("TS.TR1.CC.01")]
    #[test]
    fn duplicate_once_ok_twice_error() {
        let base = mux();
        let k = of_pid(&base, AUDIO, 2000)[0];
        // Une copie : tolérée.
        let mut once = base.clone();
        once.insert(k + 1, base[k]);
        let (out, _) = run(&once, TrConfig::default());
        assert_none(&out, Indicator::Continuity);
        // Deux copies : la seconde est une erreur.
        let mut twice = base.clone();
        twice.insert(k + 1, base[k]);
        twice.insert(k + 1, base[k]);
        let (out, a) = run(&twice, TrConfig::default());
        let dup = occ(&out, Indicator::Continuity);
        assert_eq!(dup.len(), 1, "{dup:?}");
        assert_eq!(dup[0].id, "tr-cc-duplicate");
        assert_eq!(dup[0].packet, Some(k as u64 + 2));
        assert_eq!(
            param(dup[0], "cc"),
            Some(Param::UInt(u64::from(cc(&base[k]))))
        );
        assert_eq!(
            state(&a, Indicator::Continuity, Some(AUDIO)),
            Some(IndicatorState::Error)
        );
        assert_eq!(
            state(&a, Indicator::Continuity, Some(VIDEO)),
            Some(IndicatorState::Correct)
        );
    }

    #[ma_trace::covers("TS.TR1.CC.01")]
    #[test]
    fn discontinuity_indicator_allows_jump() {
        let mut p = mux();
        let audio = of_pid(&p, AUDIO, 2000);
        let k = audio[0];
        // Paquet réécrit avec `discontinuity_indicator`, compteur avancé de 5, suivants renumérotés.
        let jumped = (cc(&p[k]) + 5) & 0x0F;
        p[k] = packet(
            AUDIO,
            false,
            jumped,
            Some(AfSpec {
                discontinuity: true,
                ..AfSpec::default()
            }),
            &[0xAA; 100],
        );
        for &i in &audio[1..] {
            let v = (cc(&p[i]) + 5) & 0x0F;
            set_cc(&mut p[i], v);
        }
        let (out, _) = run(&p, TrConfig::default());
        assert_none(&out, Indicator::Continuity);
        // Sans l'indicateur, le saut est une erreur.
        p[k][5] &= 0x7F;
        let (out, _) = run(&p, TrConfig::default());
        assert_eq!(packets_of(&occ(&out, Indicator::Continuity)), [k as u64]);
    }

    #[ma_trace::covers("TS.TR1.CC.01")]
    #[test]
    fn adaptation_only_packets_do_not_increment() {
        let base = mux();
        let k = of_pid(&base, AUDIO, 2000)[0];
        let mut p = base.clone();
        // Paquet sans charge utile (afc 0b10), compteur quelconque, puis afc 0b00 (réservé).
        let mut af_only = packet(AUDIO, false, cc(&base[k]) + 7, Some(AfSpec::default()), &[]);
        assert_eq!(af_only[3] & 0x30, 0x20);
        p.insert(k + 1, af_only);
        af_only[3] &= 0xCF;
        set_cc(&mut af_only, 3);
        p.insert(k + 2, af_only);
        let (out, _) = run(&p, TrConfig::default());
        assert_none(&out, Indicator::Continuity);
    }

    #[test]
    fn swapped_packets_give_three_errors() {
        let mut p = mux();
        let audio = of_pid(&p, AUDIO, 2000);
        let (a1, a2, a3) = (audio[0], audio[1], audio[2]);
        let (x, y) = (p[a1], p[a2]);
        p[a1] = y;
        p[a2] = x;
        let (out, _) = run(&p, TrConfig::default());
        // Paquet sauté, paquet en retard, reprise (C2).
        let errs = occ(&out, Indicator::Continuity);
        assert_eq!(packets_of(&errs), [a1 as u64, a2 as u64, a3 as u64]);
        assert!(
            errs.iter()
                .all(|m| m.id == "tr-cc-error" && m.pid == Some(AUDIO))
        );
    }

    #[test]
    fn null_pid_is_never_checked() {
        let mut p = mux();
        for (k, i) in of_pid(&p, NULL, 0).into_iter().enumerate() {
            set_cc(&mut p[i], (k * 7) as u8);
        }
        let (out, a) = run(&p, TrConfig::default());
        assert_none(&out, Indicator::Continuity);
        assert_eq!(state(&a, Indicator::Continuity, Some(NULL)), None);
    }

    #[test]
    fn bad_adaptation_packets_count_for_continuity() {
        let mut p = mux();
        let audio = of_pid(&p, AUDIO, 2000);
        let k = audio[0];
        // Champ d'adaptation de 190 octets : `BadAdaptation`, en-tête lisible, compteur juste.
        p[k][3] |= 0x30;
        p[k][4] = 190;
        let bytes = flat(&p);
        let src = MemSource::new(bytes.clone());
        let mut sc = PacketScanner::new(&src, PacketFormat::Ts188, 0, None);
        let mut sink = VecSink::default();
        let mut bad = Vec::new();
        while let Some(ev) = sc.next_event(&mut sink).unwrap() {
            if let ScanEvent::BadAdaptation { index, .. } = ev {
                bad.push(index);
            }
        }
        assert_eq!(bad, [k as u64]);
        let (out, _) = run(&p, TrConfig::default());
        assert_none(&out, Indicator::Continuity);
        // Le même paquet à compteur faux est contrôlé.
        let v = (cc(&p[k]) + 3) & 0x0F;
        set_cc(&mut p[k], v);
        let (out, _) = run(&p, TrConfig::default());
        assert_eq!(
            packets_of(&occ(&out, Indicator::Continuity)),
            [k as u64, audio[1] as u64]
        );
    }

    #[test]
    fn cc_after_sync_loss_links_to_it() {
        let mut p = mux();
        corrupt_sync(&mut p, 1000..1003);
        // PID à charge utile des créneaux non analysés (1002 à 1006) : leur paquet suivant (à partir
        // de la reprise, 1007, analysée) rompt la continuité.
        let lost: BTreeSet<u16> = (1002..1007)
            .filter(|&i| pid(&p[i]) != NULL && has_payload(&p[i]))
            .map(|i| pid(&p[i]))
            .collect();
        assert!(
            !lost.is_empty(),
            "aucun paquet utile dans les créneaux perdus"
        );
        let want: BTreeSet<(u16, u64)> = lost
            .iter()
            .map(|&q| {
                let next = (1007..p.len())
                    .find(|&i| pid(&p[i]) == q && has_payload(&p[i]))
                    .expect("paquet suivant");
                (q, next as u64)
            })
            .collect();
        let (out, _) = run(&p, TrConfig::default());
        let cc_err = occ(&out, Indicator::Continuity);
        let got: BTreeSet<(u16, u64)> = cc_err
            .iter()
            .map(|m| (m.pid.unwrap(), m.packet.unwrap()))
            .collect();
        assert_eq!(got, want);
        for m in cc_err {
            assert_eq!(m.cause, Some(Cause::indicator(Indicator::SyncLoss, 1002)));
        }
    }

    #[ma_trace::covers("TS.TR2.TEI.01")]
    #[test]
    fn four_tei_packets_four_errors() {
        let mut p = mux();
        let picks = [
            (VIDEO, of_pid(&p, VIDEO, 1000)[0]),
            (AUDIO, of_pid(&p, AUDIO, 2000)[0]),
            (0x0000, of_pid(&p, 0x0000, 3000)[0]),
            (0x1000, of_pid(&p, 0x1000, 4000)[0]),
        ];
        for &(_, i) in &picks {
            p[i][1] |= 0x80;
        }
        let (out, a) = run(&p, TrConfig::default());
        let tei = occ(&out, Indicator::TransportError);
        let got: Vec<(u16, u64, u64)> = tei
            .iter()
            .map(|m| (m.pid.unwrap(), m.packet.unwrap(), m.offset.unwrap()))
            .collect();
        let want: Vec<(u16, u64, u64)> = picks
            .iter()
            .map(|&(q, i)| (q, i as u64, i as u64 * 188))
            .collect();
        assert_eq!(got, want);
        for m in &tei {
            assert_eq!(m.id, "tr-transport-error");
            assert_eq!((m.severity, m.sub_family), (Severity::Warning, "p2"));
        }
        assert_none(&out, Indicator::Continuity);
        assert_eq!(
            state(&a, Indicator::TransportError, Some(AUDIO)),
            Some(IndicatorState::Warning)
        );
        assert_eq!(
            state(&a, Indicator::TransportError, Some(0x1FFF)),
            Some(IndicatorState::Correct)
        );
    }

    #[ma_trace::covers("TS.TR.TEI.01")]
    #[test]
    fn ignore_policy_hides_tei_packet_from_continuity() {
        let mut p = mux();
        let audio = of_pid(&p, AUDIO, 2000);
        let k = audio[0];
        p[k][1] |= 0x80;
        let v = (cc(&p[k]) + 5) & 0x0F;
        set_cc(&mut p[k], v);
        let tei_cause = Cause::indicator(Indicator::TransportError, k as u64);
        // Analyser : 1.4 sur le paquet TEI et sur le suivant, chacun lié au 2.1.
        let (out, _) = run(&p, TrConfig::default());
        let cc_err = occ(&out, Indicator::Continuity);
        assert_eq!(packets_of(&cc_err), [k as u64, audio[1] as u64]);
        assert!(cc_err.iter().all(|m| m.cause == Some(tei_cause)));
        assert_eq!(
            packets_of(&occ(&out, Indicator::TransportError)),
            [k as u64]
        );
        // Ignorer : aucun 1.4, le 2.1 reste compté.
        let cfg = TrConfig {
            tei: TeiPolicy::Ignore,
            ..TrConfig::default()
        };
        let (out, _) = run(&p, cfg);
        assert_none(&out, Indicator::Continuity);
        assert_eq!(
            packets_of(&occ(&out, Indicator::TransportError)),
            [k as u64]
        );
    }

    #[ma_trace::covers("TS.TR.CFG.01")]
    #[test]
    fn disabled_indicator_is_never_checked() {
        let mut p = mux();
        corrupt_sync(&mut p, 1000..1003);
        let audio = of_pid(&p, AUDIO, 3000);
        p[audio[1]] = packet(NULL, false, 0, None, &[]);
        p[audio[5]][1] |= 0x80;
        let (all, _) = run(&p, TrConfig::default());
        assert!(
            !occ(&all, Indicator::Continuity).is_empty(),
            "aucun 1.4 de référence"
        );
        let (out, a) = run(&p, TrConfig::default().with(Indicator::Continuity, false));
        assert_none(&out, Indicator::Continuity);
        let others: Vec<TrOutput> = all
            .into_iter()
            .filter(|o| {
                !matches!(
                    o,
                    TrOutput::Occurrence {
                        indicator: Indicator::Continuity,
                        ..
                    }
                )
            })
            .collect();
        assert_eq!(out, others);
        let rows: Vec<_> = a
            .states()
            .into_iter()
            .filter(|r| r.indicator == Indicator::Continuity)
            .collect();
        assert!(!rows.is_empty(), "aucune ligne 1.4");
        assert!(
            rows.iter()
                .all(|r| r.state == IndicatorState::Disabled && r.checks == 0)
        );
        // Tout désactivé : aucune occurrence, aucune information.
        let (out, a) = run(&p, TrConfig::all_disabled());
        assert!(out.is_empty(), "{out:?}");
        assert!(
            a.states()
                .iter()
                .all(|r| r.state == IndicatorState::Disabled)
        );
    }

    #[test]
    fn tts_is_not_evaluable() {
        let mut p = mux();
        corrupt_sync(&mut p, 1000..1003);
        let bytes = repacketize(&flat(&p), PacketFormat::Tts192);
        let (out, a) = run_fmt(&bytes, PacketFormat::Tts192, TrConfig::default());
        let info = infos(&out);
        assert_eq!(out.len(), 1, "{out:?}");
        assert_eq!(info[0].id, "tr-format-unsupported");
        assert_eq!(param(info[0], "format"), Some(Param::UInt(192)));
        let states = a.states();
        assert_eq!(states.len(), Indicator::ALL.len());
        assert!(
            states
                .iter()
                .all(|r| r.state == IndicatorState::NotEvaluable && r.pid.is_none())
        );
        // Sans aucun événement, l'information est donnée à la fin.
        let mut empty = TrAnalyzer::new(TrConfig::default(), PacketFormat::Tts192);
        let mut out = Vec::new();
        empty.finish(&mut out);
        empty.finish(&mut out);
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn states_start_pending() {
        let a = TrAnalyzer::new(TrConfig::default(), PacketFormat::Ts188);
        let states = a.states();
        // 1.1 et 1.2 sur le multiplex, 1.3 sur le PID 0 : clés présentes dès le départ.
        assert_eq!(states.len(), 3);
        assert_eq!(
            state(&a, Indicator::SyncLoss, None),
            Some(IndicatorState::Pending)
        );
        assert_eq!(
            state(&a, Indicator::Pat, Some(0)),
            Some(IndicatorState::Pending)
        );
        assert_eq!(
            state(&a, Indicator::SyncByte, None),
            Some(IndicatorState::Pending)
        );
        // Un seul paquet : 1.4 n'a rien comparé, 2.1 a contrôlé le paquet.
        let p = mux();
        let (_, a) = run(&p[..1], TrConfig::default());
        let first = pid(&p[0]);
        assert_eq!(
            state(&a, Indicator::Continuity, Some(first)),
            Some(IndicatorState::Pending)
        );
        assert_eq!(
            state(&a, Indicator::TransportError, Some(first)),
            Some(IndicatorState::Correct)
        );
        assert_eq!(
            state(&a, Indicator::SyncByte, None),
            Some(IndicatorState::Correct)
        );
        let row = a
            .states()
            .into_iter()
            .find(|r| r.indicator == Indicator::TransportError)
            .unwrap();
        assert_eq!(row.checks, 1);
        // Désactivé : `Disabled` dès le départ.
        let a = TrAnalyzer::new(
            TrConfig::default().with(Indicator::SyncLoss, false),
            PacketFormat::Ts188,
        );
        assert_eq!(
            state(&a, Indicator::SyncLoss, None),
            Some(IndicatorState::Disabled)
        );
    }

    #[test]
    fn pmt_change_does_not_resync_assemblers() {
        let mut v1 = crate::testmux::SynthProgram::standard(1, 0x1000, 0x100, 0x101, 2_000_000);
        v1.pmt_version = 1;
        v1.streams.pop();
        let m = SynthMux::builder().change_program_at(1.0, v1).build();
        let (out, a) = run(&m.packets(), TrConfig::default());
        assert!(out.is_empty(), "{out:?}");
        // Une seule PAT (vue 20 fois) : un seul assembleur ajouté (0x1000) ; la PMT v1 rien.
        assert_eq!(a.assembler_syncs, 1);
        assert_eq!(a.programs.program_of(0x101), None);
        assert_eq!(a.programs.program_of(0x100), Some(1));
    }

    #[test]
    fn declarers_cap_eviction_is_reported() {
        use ma_ts::testutil::{pat, pmt, psi_packets};
        // 33 programmes déclarent le flux 0x1000 ; la PMT du premier de la PAT arrive en dernier.
        let programs: Vec<(u16, u16)> = (1..=33u16).map(|n| (n, 0x20 + n)).collect();
        let mut p = psi_packets(0, &pat(1, 0, &programs), 0);
        for n in (2..=33u16).chain([1]) {
            let streams: [(u8, u16, &[u8]); 1] = [(0x0F, 0x1000, &[])];
            p.extend(psi_packets(0x20 + n, &pmt(n, 0, 0x1000, &[], &streams), 0));
        }
        let (out, a) = run(&p, TrConfig::default());
        let budget: Vec<_> = infos(&out)
            .into_iter()
            .filter(|m| m.id == "tr-pmt-budget")
            .collect();
        // La PMT du programme 33 (le dernier de la PAT) est évincée par celle du programme 1.
        assert_eq!(budget.len(), 1, "{out:?}");
        assert_eq!(param(budget[0], "program"), Some(Param::UInt(33)));
        assert_eq!(budget[0].pid, Some(0x21));
        assert_eq!(a.programs.program_of(0x1000), Some(1));
        assert!(a.programs.program(33).is_none());
        assert!(a.programs.program(32).is_some());
    }

    #[test]
    fn pmt_budget_refusal_is_reported_once() {
        use ma_ts::testutil::{pat_section, pmt, psi_packets};
        // 330 programmes dont la PMT déclare 200 flux (201 déclarations), communs par groupes de
        // 32 programmes (le plafond par PID n'est pas dépassé) : le budget en garde 326, la PMT
        // du programme 327 est la première refusée.
        let programs: Vec<(u16, u16)> = (1..=330u16).map(|n| (n, 0x20 + n)).collect();
        let mut p = Vec::new();
        let mut cc = 0u8;
        for (k, chunk) in programs.chunks(253).enumerate() {
            let sec = pat_section(1, 0, u8::try_from(k).unwrap(), 1, chunk);
            let pk = psi_packets(0, &sec, cc);
            cc = cc.wrapping_add(u8::try_from(pk.len()).unwrap()) & 0x0F;
            p.extend(pk);
        }
        for _ in 0..2 {
            for &(n, pid) in &programs {
                let first = if p.iter().any(|x| super::parse_header(x).pid == pid) {
                    6
                } else {
                    0
                };
                let base = 0x1000 + (n - 1) / 32 * 200;
                let streams: Vec<(u8, u16, &[u8])> =
                    (0..200u16).map(|i| (0x0F, base + i, &[][..])).collect();
                p.extend(psi_packets(pid, &pmt(n, 0, base, &[], &streams), first));
            }
        }
        let (out, a) = run(&p, TrConfig::default());
        let budget: Vec<_> = infos(&out)
            .into_iter()
            .filter(|m| m.id == "tr-pmt-budget")
            .collect();
        assert_eq!(budget.len(), 1, "{out:?}");
        assert_eq!(param(budget[0], "program"), Some(Param::UInt(327)));
        assert_eq!(budget[0].pid, Some(0x20 + 327));
        assert_eq!(a.programs.program_of(0x1000), Some(1));
        assert!(occ(&out, Indicator::Continuity).is_empty(), "{out:?}");
    }

    #[test]
    fn program_and_arrival_are_attached() {
        let mut p = mux();
        let k = of_pid(&p, VIDEO, 2000)[0];
        p[k][1] |= 0x80;
        let (out, _) = run(&p, TrConfig::default());
        let tei = occ(&out, Indicator::TransportError);
        assert_eq!(tei[0].program, Some(1));
        assert!(tei[0].arrival.is_some());
        // PAT : aucun programme.
        let mut p = mux();
        let k = of_pid(&p, 0x0000, 2000)[0];
        p[k][1] |= 0x80;
        let (out, _) = run(&p, TrConfig::default());
        assert_eq!(occ(&out, Indicator::TransportError)[0].program, None);
    }

    proptest! {
        #[ma_trace::covers("SYN.ROBUST.01")]
        #[test]
        fn analyzer_never_panics(
            random in prop::collection::vec(prop_oneof![Just(0x47u8), any::<u8>()], 0..6000),
            altered in prop::collection::vec((0usize..40_000, any::<u8>()), 0..80),
            inserted in prop::collection::vec((0usize..40_000, 1usize..400), 0..4),
            use_mux in any::<bool>(),
            fmt in 0usize..4,
            ignore_tei in any::<bool>(),
            disabled in 0usize..14,
        ) {
            let f = [PacketFormat::Ts188, PacketFormat::Tts192, PacketFormat::Rs204, PacketFormat::Ts208][fmt];
            let data = if use_mux {
                let mut d = repacketize(&SynthMux::new(1_000_000, 0.25).bytes(), f);
                for (at, v) in altered {
                    if let Some(b) = d.get_mut(at) { *b = v; }
                }
                for (at, n) in inserted {
                    let at = at.min(d.len());
                    d.splice(at..at, std::iter::repeat_n(0x47u8, n % 3).chain(std::iter::repeat_n(0x11, n)));
                }
                d
            } else {
                random
            };
            let mut cfg = TrConfig::default();
            if ignore_tei { cfg.tei = TeiPolicy::Ignore; }
            if let Some(&i) = Indicator::ALL.get(disabled) { cfg = cfg.with(i, false); }
            let start = detect_format(&data).map_or(0, |(_, o)| o as u64);
            let src = MemSource::new(data);
            let mut sink = VecSink::default();
            let mut sc = PacketScanner::new(&src, f, start, None);
            let mut clock = ArrivalClock::new();
            let mut a = TrAnalyzer::new(cfg, f);
            let mut out = Vec::new();
            loop {
                let ev = match sc.next_event(&mut sink) {
                    Ok(Some(ev)) => ev,
                    Ok(None) => break,
                    Err(e) => {
                        prop_assert!(false, "erreur du scanner : {:?}", e);
                        break;
                    }
                };
                feed(&mut clock, &mut a, &ev, &mut out);
            }
            a.finish(&mut out);
            let _ = a.states();
            for o in &out {
                let m = match o { TrOutput::Occurrence { message, .. } | TrOutput::Info(message) => message };
                prop_assert!(m.offset.is_some() || m.id == "tr-format-unsupported" || m.id == "tr-no-timebase");
            }
        }
    }
}
