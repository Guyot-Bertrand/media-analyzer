//! Structure d'un flux : PAT, CAT, PMT, SDT assemblées en arbre de programmes.

use std::collections::BTreeMap;

use ma_core::descriptors::{TimingDescriptors, VideoDescriptors};
use ma_core::{Family, Message, MessageSink, Param, Severity};

use crate::messages::{PMT_CHANGED, PSI_CRC, PSI_INVALID, PSI_SECTION_MISSING};
use crate::packet::PacketFormat;
use crate::psi::{Section, SectionAssembler};
use crate::scan::ScannedPacket;
use crate::tables::{
    Pat, Pmt, Sdt, SdtService, StreamKind, is_id3, parse_pat, parse_pmt, parse_sdt, stream_kind,
    timing_descriptors, video_descriptors,
};

const PID_PAT: u16 = 0x0000;
const PID_CAT: u16 = 0x0001;
const PID_SDT: u16 = 0x0011;
const TABLE_CAT: u8 = 0x01;
/// `PCR_PID` des programmes sans PCR.
const NO_PCR: u16 = 0x1FFF;
const SUB_FAMILY: &str = "psi";

/// Flux élémentaire d'un programme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EsInfo {
    pub pid: u16,
    pub stream_type: u8,
    pub kind: StreamKind,
    /// Le PID est celui du `PCR_PID` du programme.
    pub carries_pcr: bool,
    /// Flux analysé par le moteur (M2a : vidéo H.264, HEVC et MPEG-2) ; les autres sont
    /// affichés génériquement.
    pub analysed: bool,
    /// Métadonnées temporisées ID3 (HLS) : `stream_type` 0x15 et `metadata_descriptor` de
    /// format `ID3 ` ; ses PES sont des événements (`SEG.EVENT.01`).
    pub id3: bool,
    /// Descripteurs vidéo de la dernière PMT du programme.
    pub video: VideoDescriptors,
    /// Descripteurs de timing (STD, HRD) de la même PMT, à part : ils ne sont pas comparés.
    pub timing: TimingDescriptors,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub number: u16,
    pub pmt_pid: u16,
    /// `None` : PMT non vue ou `PCR_PID = 0x1FFF`.
    pub pcr_pid: Option<u16>,
    pub service: Option<SdtService>,
    pub streams: Vec<EsInfo>,
}

impl Program {
    /// `PCR_PID` qui n'est pas le PID d'un flux élémentaire du programme.
    #[must_use]
    pub fn dedicated_pcr_pid(&self) -> Option<u16> {
        self.pcr_pid
            .filter(|pcr| self.streams.iter().all(|s| s.pid != *pcr))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TsStructure {
    pub format: PacketFormat,
    pub ts_id: Option<u16>,
    pub has_cat: bool,
    pub programs: Vec<Program>,
}

/// Sections d'une même version d'une table (PAT, SDT « actual »), réunies quand elles sont
/// toutes arrivées.
#[derive(Debug)]
struct Parts<T> {
    version: Option<u8>,
    last: u8,
    by_number: BTreeMap<u8, T>,
    /// Réceptions de chaque section depuis la dernière perte sur le PID ([`Parts::disturb`]).
    received: BTreeMap<u8, u8>,
    /// Section manquante déjà signalée pour cette version (`ts-psi-section-missing`, une fois).
    reported: bool,
}

impl<T> Default for Parts<T> {
    fn default() -> Self {
        Parts {
            version: None,
            last: 0,
            by_number: BTreeMap::new(),
            received: BTreeMap::new(),
            reported: false,
        }
    }
}

impl<T> Parts<T> {
    /// Ajoute une section ; renvoie toutes les sections (0..=last dans l'ordre) quand toutes
    /// sont présentes. Une autre version ou un autre `last_section_number` repart de zéro.
    ///
    /// Section manquante (`ts-psi-section-missing`, la 1re, une fois par version) : une section
    /// déjà reçue revient deux fois (deux cycles entiers de la table) sans elle, et sans perte
    /// sur le PID de la table depuis sa 1re réception ([`Parts::disturb`]). Une seule
    /// répétition ne suffit pas (un multiplexeur peut répéter une section dans un cycle), ni une
    /// section perdue ou refusée, déjà signalée par son propre message (`ts-cc-gap`,
    /// `ts-psi-crc`, `ts-psi-invalid`…). La table reste en attente : complétée plus tard, elle
    /// est prise en compte.
    ///
    /// Limites : sur un PID où les pertes (ou les CRC faux, même d'une autre table du PID, SDT
    /// « other » ou BAT sur 0x11) reviennent plus souvent que tous les deux cycles environ, une
    /// section vraiment manquante n'est jamais signalée (les pertes le sont, et la table reste
    /// non appliquée) ; une section répétée trois fois de suite dans un cycle (0, 0, 0, 1, 2)
    /// est signalée à tort, la table étant prise en compte dès la fin du cycle.
    fn add(
        &mut self,
        pid: u16,
        s: &Section,
        part: T,
        sink: &mut dyn MessageSink,
    ) -> Option<Vec<&T>> {
        if self.version != Some(s.version) || self.last != s.last_section_number {
            self.by_number.clear();
            self.received.clear();
            self.version = Some(s.version);
            self.last = s.last_section_number;
            self.reported = false;
        }
        self.by_number.insert(s.section_number, part);
        let n = self.received.entry(s.section_number).or_default();
        *n = n.saturating_add(1);
        let twice_back = *n >= 3;
        let missing = (0..=self.last).find(|n| !self.by_number.contains_key(n));
        if let Some(missing) = missing.filter(|_| twice_back && !self.reported) {
            self.reported = true;
            sink.push(
                Message::new(
                    &PSI_SECTION_MISSING,
                    Severity::Warning,
                    Family::Transport,
                    SUB_FAMILY,
                )
                .param("table_id", Param::UInt(u64::from(s.table_id)))
                .param("section", Param::UInt(u64::from(missing)))
                .param("last", Param::UInt(u64::from(self.last)))
                .at(s.offset)
                .pid(pid),
            );
        }
        if missing.is_some() {
            return None;
        }
        (0..=self.last).map(|n| self.by_number.get(&n)).collect()
    }

    /// Perte sur le PID de la table (paquet perdu, en erreur ou brouillé, section abandonnée,
    /// CRC faux, section refusée) : une section a pu disparaître, le compte des cycles repart.
    fn disturb(&mut self) {
        self.received.clear();
    }
}

/// Construit la structure du flux au fil des paquets. Seules les sections valides (CRC bon,
/// `current_next = 1`) sont prises en compte.
#[derive(Debug)]
pub struct StructureBuilder {
    format: PacketFormat,
    pat_asm: SectionAssembler,
    cat_asm: SectionAssembler,
    sdt_asm: SectionAssembler,
    /// Assembleur de chaque PID de PMT annoncé par la PAT.
    pmt_asm: BTreeMap<u16, SectionAssembler>,
    pat: Option<Pat>,
    /// Sections de la PAT en cours d'assemblage (version, dernier numéro, par numéro).
    pat_parts: Parts<Pat>,
    /// Sections de la SDT « actual » en cours d'assemblage.
    sdt_parts: Parts<Sdt>,
    pmts: BTreeMap<u16, Pmt>,
    services: BTreeMap<u16, SdtService>,
    has_cat: bool,
    generation: u32,
    sections: Vec<Section>,
}

impl StructureBuilder {
    #[must_use]
    pub fn new(format: PacketFormat) -> Self {
        StructureBuilder {
            format,
            pat_asm: SectionAssembler::new(PID_PAT),
            cat_asm: SectionAssembler::new(PID_CAT),
            sdt_asm: SectionAssembler::new(PID_SDT),
            pmt_asm: BTreeMap::new(),
            pat: None,
            pat_parts: Parts::default(),
            sdt_parts: Parts::default(),
            pmts: BTreeMap::new(),
            services: BTreeMap::new(),
            has_cat: false,
            generation: 0,
            sections: Vec::new(),
        }
    }

    /// Prend en compte un paquet. Un CRC faux ignore la section (`ts-psi-crc`) ; une nouvelle
    /// version de PMT remplace la précédente (`ts-pmt-changed`).
    pub fn push(&mut self, pkt: &ScannedPacket, sink: &mut dyn MessageSink) {
        let pid = pkt.packet.header.pid;
        let mut sections = std::mem::take(&mut self.sections);
        sections.clear();
        match pid {
            PID_PAT => {
                let before = self.pat_asm.losses();
                self.pat_asm.push(pkt, &mut sections, sink);
                if self.pat_asm.losses() != before {
                    self.pat_parts.disturb();
                }
            }
            PID_CAT => self.cat_asm.push(pkt, &mut sections, sink),
            PID_SDT => {
                let before = self.sdt_asm.losses();
                self.sdt_asm.push(pkt, &mut sections, sink);
                if self.sdt_asm.losses() != before {
                    self.sdt_parts.disturb();
                }
            }
            _ => {
                if let Some(asm) = self.pmt_asm.get_mut(&pid) {
                    asm.push(pkt, &mut sections, sink);
                }
            }
        }
        for s in &sections {
            if !s.crc_ok {
                self.disturb(pid);
                sink.push(
                    Message::new(&PSI_CRC, Severity::Warning, Family::Transport, SUB_FAMILY)
                        .param("table_id", Param::UInt(u64::from(s.table_id)))
                        .at(s.offset)
                        .pid(pid),
                );
            } else if s.current {
                self.apply(pid, s, sink);
            }
        }
        self.sections = sections;
    }

    /// Section perdue ou refusée sur `pid` : voir [`Parts::disturb`].
    fn disturb(&mut self, pid: u16) {
        match pid {
            PID_PAT => self.pat_parts.disturb(),
            PID_SDT => self.sdt_parts.disturb(),
            _ => {}
        }
    }

    fn invalid(pid: u16, s: &Section, sink: &mut dyn MessageSink) {
        sink.push(
            Message::new(
                &PSI_INVALID,
                Severity::Warning,
                Family::Transport,
                SUB_FAMILY,
            )
            .param("table_id", Param::UInt(u64::from(s.table_id)))
            .at(s.offset)
            .pid(pid),
        );
    }

    fn apply(&mut self, pid: u16, s: &Section, sink: &mut dyn MessageSink) {
        match pid {
            // PAT, PMT et SDT sont des sections longues (H.222.0 §2.4.4.4, §2.4.4.9 ;
            // EN 300 468 §5.2.3) : une section courte de leur table_id n'est pas lue.
            PID_PAT if s.table_id == 0x00 => match s.long().then(|| parse_pat(s)).flatten() {
                Some(pat) if s.section_number <= s.last_section_number => {
                    let ts_id = pat.ts_id;
                    if let Some(all) = self.pat_parts.add(pid, s, pat, sink) {
                        let merged = Pat {
                            ts_id,
                            programs: all.iter().flat_map(|p| p.programs.clone()).collect(),
                        };
                        self.set_pat(merged);
                    }
                }
                _ => {
                    self.disturb(pid);
                    Self::invalid(pid, s, sink);
                }
            },
            PID_CAT => {
                if s.table_id == TABLE_CAT && !self.has_cat {
                    self.has_cat = true;
                    self.generation += 1;
                }
            }
            // Sous-table complète (toutes les sections d'une version) : elle remplace les
            // services, un service retiré disparaît.
            PID_SDT if s.table_id == 0x42 => match s.long().then(|| parse_sdt(s)).flatten() {
                Some(sdt) if s.section_number <= s.last_section_number => {
                    if let Some(all) = self.sdt_parts.add(pid, s, sdt, sink) {
                        let services: BTreeMap<u16, SdtService> = all
                            .iter()
                            .flat_map(|t| &t.services)
                            .map(|svc| (svc.service_id, svc.clone()))
                            .collect();
                        if services != self.services {
                            self.services = services;
                            self.generation += 1;
                        }
                    }
                }
                _ => {
                    self.disturb(pid);
                    Self::invalid(pid, s, sink);
                }
            },
            PID_PAT | PID_SDT => {}
            _ if s.table_id == 0x02 => match s.long().then(|| parse_pmt(s)).flatten() {
                Some(pmt) => self.set_pmt(pid, pmt, s.offset, sink),
                None => Self::invalid(pid, s, sink),
            },
            _ => {}
        }
    }

    fn set_pat(&mut self, pat: Pat) {
        if self.pat.as_ref() == Some(&pat) {
            return;
        }
        // Les PID de PMT suivent la PAT ; les programmes disparus sont oubliés.
        self.pmt_asm
            .retain(|pid, _| pat.programs.iter().any(|p| p.1 == *pid));
        for &(_, pid) in &pat.programs {
            if pid != PID_PAT && pid != PID_CAT && pid != PID_SDT {
                self.pmt_asm
                    .entry(pid)
                    .or_insert_with(|| SectionAssembler::new(pid));
            }
        }
        self.pmts
            .retain(|n, _| pat.programs.iter().any(|p| p.0 == *n));
        self.pat = Some(pat);
        self.generation += 1;
    }

    fn set_pmt(&mut self, pid: u16, pmt: Pmt, offset: u64, sink: &mut dyn MessageSink) {
        // La PMT doit être celle que la PAT associe à ce PID.
        let announced = self
            .pat
            .as_ref()
            .is_some_and(|p| p.programs.contains(&(pmt.program_number, pid)));
        if !announced {
            return;
        }
        match self.pmts.get(&pmt.program_number) {
            Some(old) if *old == pmt => return,
            Some(_) => sink.push(
                Message::new(&PMT_CHANGED, Severity::Info, Family::Transport, SUB_FAMILY)
                    .param("program", Param::UInt(u64::from(pmt.program_number)))
                    .param("version", Param::UInt(u64::from(pmt.version)))
                    .at(offset)
                    .pid(pid),
            ),
            None => {}
        }
        self.pmts.insert(pmt.program_number, pmt);
        self.generation += 1;
    }

    /// Structure connue à cet instant.
    #[must_use]
    pub fn structure(&self) -> TsStructure {
        let programs = self
            .pat
            .iter()
            .flat_map(|pat| &pat.programs)
            .map(|&(number, pmt_pid)| {
                let pmt = self.pmts.get(&number);
                let pcr_pid = pmt.map(|p| p.pcr_pid).filter(|&p| p != NO_PCR);
                let streams = pmt.map_or_else(Vec::new, |p| {
                    p.streams
                        .iter()
                        .map(|s| {
                            let kind = stream_kind(s.stream_type, &s.descriptors);
                            EsInfo {
                                pid: s.pid,
                                stream_type: s.stream_type,
                                kind,
                                carries_pcr: pcr_pid == Some(s.pid),
                                analysed: matches!(kind, StreamKind::Video(Some(_))),
                                id3: is_id3(s.stream_type, &s.descriptors),
                                video: video_descriptors(s.stream_type, &s.descriptors),
                                timing: timing_descriptors(&s.descriptors),
                            }
                        })
                        .collect()
                });
                Program {
                    number,
                    pmt_pid,
                    pcr_pid,
                    service: self.services.get(&number).cloned(),
                    streams,
                }
            });
        TsStructure {
            format: self.format,
            ts_id: self.pat.as_ref().map(|p| p.ts_id),
            has_cat: self.has_cat,
            programs: programs.collect(),
        }
    }

    /// Programmes de la PAT dont une PMT a été reçue.
    pub(crate) fn with_pmt(&self) -> impl Iterator<Item = u16> + '_ {
        self.pmts.keys().copied()
    }

    /// Vrai quand la PAT et toutes ses PMT ont été vues (la SDT n'est pas requise).
    #[must_use]
    pub fn complete(&self) -> bool {
        self.pat
            .as_ref()
            .is_some_and(|p| p.programs.iter().all(|(n, _)| self.pmts.contains_key(n)))
    }

    /// Compteur incrémenté à chaque changement de la structure (PAT, PMT, SDT, CAT).
    #[must_use]
    pub fn generation(&self) -> u32 {
        self.generation
    }
}

#[cfg(test)]
#[allow(clippy::cast_possible_truncation, clippy::assert_is_empty)]
mod tests {
    use super::*;
    use crate::packet::{PacketFormat, parse_packet};
    use crate::scan::ScannedPacket;
    use crate::tables::{AudioKind, StreamKind};
    use crate::testutil::{pat, pat_section, pmt, psi_packets, sdt, sdt_section, section};
    use ma_core::{Codec, Param, VecSink};

    /// Pousse des paquets bruts (188 octets) dans le constructeur.
    fn feed(b: &mut StructureBuilder, sink: &mut VecSink, packets: &[[u8; 188]]) {
        for (i, raw) in packets.iter().enumerate() {
            let packet = parse_packet(raw).unwrap();
            b.push(
                &ScannedPacket {
                    offset: i as u64 * 188,
                    index: i as u64,
                    packet,
                },
                sink,
            );
        }
    }

    fn ids(sink: &VecSink) -> Vec<&'static str> {
        sink.messages.iter().map(|m| m.id).collect()
    }

    fn video_pmt(version: u8, cc: u8, pid: u16) -> Vec<[u8; 188]> {
        let bytes = pmt(
            1,
            version,
            pid,
            &[],
            &[(0x24, pid, &[]), (0x0F, 0x101, &[])],
        );
        psi_packets(0x1000, &bytes, cc)
    }

    #[test]
    fn complete_needs_pat_and_all_pmts() {
        let mut b = StructureBuilder::new(PacketFormat::Ts188);
        let mut sink = VecSink::default();
        assert!(!b.complete());
        feed(
            &mut b,
            &mut sink,
            &psi_packets(0, &pat(1, 0, &[(1, 0x1000), (2, 0x1001)]), 0),
        );
        assert!(!b.complete());
        feed(&mut b, &mut sink, &video_pmt(0, 0, 0x100));
        assert!(!b.complete());
        let p2 = pmt(2, 0, 0x200, &[], &[(0x1B, 0x200, &[])]);
        feed(&mut b, &mut sink, &psi_packets(0x1001, &p2, 0));
        assert!(b.complete());
        assert!(sink.messages.is_empty());
        let st = b.structure();
        assert_eq!(st.ts_id, Some(1));
        assert_eq!(st.programs.len(), 2);
        assert_eq!(
            st.programs[1].streams[0].kind,
            StreamKind::Video(Some(Codec::H264))
        );
        assert!(st.programs[1].streams[0].analysed);
        assert!(!st.has_cat);
    }

    #[test]
    fn empty_structure_before_any_table() {
        let b = StructureBuilder::new(PacketFormat::Rs204);
        let st = b.structure();
        assert_eq!(st.format, PacketFormat::Rs204);
        assert_eq!((st.ts_id, st.has_cat, st.programs.len()), (None, false, 0));
        assert_eq!(b.generation(), 0);
    }

    #[test]
    fn bad_crc_section_is_ignored_with_message() {
        let mut b = StructureBuilder::new(PacketFormat::Ts188);
        let mut sink = VecSink::default();
        let mut bad = pat(1, 0, &[(1, 0x1000)]);
        let n = bad.len();
        bad[n - 1] ^= 0xFF;
        feed(&mut b, &mut sink, &psi_packets(0, &bad, 0));
        assert_eq!(ids(&sink), vec!["ts-psi-crc"]);
        assert_eq!(b.structure().programs.len(), 0);
        assert_eq!(b.generation(), 0);
        // La bonne copie qui suit est prise en compte.
        feed(
            &mut b,
            &mut sink,
            &psi_packets(0, &pat(1, 0, &[(1, 0x1000)]), 1),
        );
        assert_eq!(b.structure().programs.len(), 1);
    }

    #[test]
    fn invalid_table_content_is_reported() {
        let mut b = StructureBuilder::new(PacketFormat::Ts188);
        let mut sink = VecSink::default();
        // PMT dont le corps est tronqué (CRC valide).
        feed(
            &mut b,
            &mut sink,
            &psi_packets(0, &pat(1, 0, &[(1, 0x1000)]), 0),
        );
        feed(
            &mut b,
            &mut sink,
            &psi_packets(0x1000, &section(2, 1, 0, &[0xE1]), 0),
        );
        assert_eq!(ids(&sink), vec!["ts-psi-invalid"]);
        assert!(!b.complete());
    }

    #[test]
    fn pmt_version_change_is_followed() {
        let mut b = StructureBuilder::new(PacketFormat::Ts188);
        let mut sink = VecSink::default();
        feed(
            &mut b,
            &mut sink,
            &psi_packets(0, &pat(1, 0, &[(1, 0x1000)]), 0),
        );
        feed(&mut b, &mut sink, &video_pmt(0, 0, 0x100));
        let g0 = b.generation();
        let pids = |b: &StructureBuilder| -> Vec<u16> {
            b.structure().programs[0]
                .streams
                .iter()
                .map(|s| s.pid)
                .collect()
        };
        assert_eq!(pids(&b), vec![0x100, 0x101]);
        // Répétition identique avec le CC suivant (pas un doublon de paquet) : rien ne change.
        feed(&mut b, &mut sink, &video_pmt(0, 1, 0x100));
        assert_eq!(b.generation(), g0);
        assert!(sink.messages.is_empty());
        // Nouvelle version, nouveau PID vidéo.
        feed(&mut b, &mut sink, &video_pmt(1, 2, 0x200));
        assert_eq!(pids(&b), vec![0x200, 0x101]);
        assert_eq!(b.generation(), g0 + 1);
        assert_eq!(ids(&sink), vec!["ts-pmt-changed"]);
        assert_eq!(b.structure().programs[0].pcr_pid, Some(0x200));
    }

    #[test]
    fn pat_change_drops_old_programs_and_next_sections_are_ignored() {
        let mut b = StructureBuilder::new(PacketFormat::Ts188);
        let mut sink = VecSink::default();
        feed(
            &mut b,
            &mut sink,
            &psi_packets(0, &pat(1, 0, &[(1, 0x1000), (2, 0x1001)]), 0),
        );
        feed(
            &mut b,
            &mut sink,
            &psi_packets(0, &pat(1, 1, &[(2, 0x1001)]), 1),
        );
        let nums: Vec<u16> = b.structure().programs.iter().map(|p| p.number).collect();
        assert_eq!(nums, vec![2]);
        // Section « suivante » (current_next = 0) : ignorée.
        let mut next = pat(1, 2, &[(5, 0x1005)]);
        next[5] &= !1;
        let n = next.len();
        let crc = crate::psi::crc32_mpeg2(&next[..n - 4]).to_be_bytes();
        next[n - 4..].copy_from_slice(&crc);
        feed(&mut b, &mut sink, &psi_packets(0, &next, 2));
        assert_eq!(b.structure().programs.len(), 1);
    }

    #[test]
    fn sdt_cat_and_pcr_roles() {
        let mut b = StructureBuilder::new(PacketFormat::Ts188);
        let mut sink = VecSink::default();
        feed(
            &mut b,
            &mut sink,
            &psi_packets(0, &pat(1, 0, &[(1, 0x1000)]), 0),
        );
        // Sans SDT : pas de service.
        let pm = pmt(1, 0, 0x1FF, &[], &[(0x24, 0x100, &[]), (0x0F, 0x101, &[])]);
        feed(&mut b, &mut sink, &psi_packets(0x1000, &pm, 0));
        let prog = b.structure().programs[0].clone();
        assert_eq!(prog.service, None);
        assert_eq!(prog.dedicated_pcr_pid(), Some(0x1FF));
        assert!(prog.streams.iter().all(|s| !s.carries_pcr));
        assert_eq!(
            prog.streams[1].kind,
            StreamKind::Audio(Some(AudioKind::Aac))
        );
        assert!(!prog.streams[1].analysed);
        // Avec SDT (deux sections pour le même TS) et CAT.
        feed(
            &mut b,
            &mut sink,
            &psi_packets(0x11, &sdt_section(1, 0, (0, 1), &[(1, "Prov", "Nom")]), 0),
        );
        feed(
            &mut b,
            &mut sink,
            &psi_packets(0x11, &sdt_section(1, 0, (1, 1), &[(9, "X", "Y")]), 1),
        );
        feed(
            &mut b,
            &mut sink,
            &psi_packets(1, &section(1, 0xFFFF, 0, &[]), 0),
        );
        let st = b.structure();
        let svc = st.programs[0].service.clone().unwrap();
        assert_eq!((svc.name.as_str(), svc.provider.as_str()), ("Nom", "Prov"));
        assert!(st.has_cat);
        // PCR sur la vidéo ; 0x1FFF = pas de PCR.
        let pm = pmt(1, 1, 0x100, &[], &[(0x24, 0x100, &[])]);
        feed(&mut b, &mut sink, &psi_packets(0x1000, &pm, 1));
        let prog = b.structure().programs[0].clone();
        assert!(prog.streams[0].carries_pcr);
        assert_eq!(prog.dedicated_pcr_pid(), None);
        let pm = pmt(1, 2, 0x1FFF, &[], &[(0x24, 0x100, &[])]);
        feed(&mut b, &mut sink, &psi_packets(0x1000, &pm, 2));
        let prog = b.structure().programs[0].clone();
        assert_eq!((prog.pcr_pid, prog.dedicated_pcr_pid()), (None, None));
    }

    #[test]
    fn next_pmt_is_ignored() {
        let mut b = StructureBuilder::new(PacketFormat::Ts188);
        let mut sink = VecSink::default();
        feed(
            &mut b,
            &mut sink,
            &psi_packets(0, &pat(1, 0, &[(1, 0x1000)]), 0),
        );
        feed(&mut b, &mut sink, &video_pmt(0, 0, 0x100));
        let g0 = b.generation();
        // PMT « suivante » (current_next = 0) avec un autre PID vidéo.
        let mut next = pmt(1, 1, 0x200, &[], &[(0x24, 0x200, &[])]);
        next[5] &= !1;
        let n = next.len();
        let crc = crate::psi::crc32_mpeg2(&next[..n - 4]).to_be_bytes();
        next[n - 4..].copy_from_slice(&crc);
        feed(&mut b, &mut sink, &psi_packets(0x1000, &next, 1));
        assert_eq!(b.generation(), g0);
        assert!(sink.messages.is_empty());
        assert_eq!(b.structure().programs[0].streams[0].pid, 0x100);
    }

    #[test]
    fn multi_section_pat_is_merged_and_stable() {
        let mut b = StructureBuilder::new(PacketFormat::Ts188);
        let mut sink = VecSink::default();
        let s0 = pat_section(7, 0, 0, 1, &[(1, 0x1000)]);
        let s1 = pat_section(7, 0, 1, 1, &[(2, 0x1001)]);
        let programs = |b: &StructureBuilder| -> Vec<u16> {
            b.structure().programs.iter().map(|p| p.number).collect()
        };
        // Tant que la 2e section manque, la PAT n'est pas appliquée.
        feed(&mut b, &mut sink, &psi_packets(0, &s0, 0));
        assert_eq!(programs(&b), Vec::<u16>::new());
        feed(&mut b, &mut sink, &psi_packets(0, &s1, 1));
        assert_eq!(programs(&b), vec![1, 2]);
        let generation = b.generation();
        for cycle in 1..3u8 {
            feed(&mut b, &mut sink, &psi_packets(0, &s0, cycle * 2));
            assert_eq!(programs(&b), vec![1, 2], "cycle {cycle}, section 0");
            feed(&mut b, &mut sink, &psi_packets(0, &s1, cycle * 2 + 1));
            assert_eq!(programs(&b), vec![1, 2], "cycle {cycle}, section 1");
            assert_eq!(b.generation(), generation, "cycle {cycle}");
        }
        assert!(sink.messages.is_empty());
        // Nouvelle version en une section : remplace tout.
        feed(
            &mut b,
            &mut sink,
            &psi_packets(0, &pat_section(7, 1, 0, 0, &[(3, 0x1002)]), 6),
        );
        assert_eq!(programs(&b), vec![3]);
        assert_eq!(b.generation(), generation + 1);
        // Numéro de section supérieur au dernier : invalide.
        feed(
            &mut b,
            &mut sink,
            &psi_packets(0, &pat_section(7, 2, 3, 1, &[(4, 0x1003)]), 7),
        );
        assert_eq!(ids(&sink), vec!["ts-psi-invalid"]);
        assert_eq!(programs(&b), vec![3]);
    }

    /// PAT de version 7 en trois sections (0 à 2), programmes 1 à 3.
    fn pat3(n: u8) -> Vec<u8> {
        pat_section(7, 0, n, 2, &[(u16::from(n) + 1, 0x1000 + u16::from(n))])
    }

    /// Paquets d'une section à la suite (compteur de continuité suivi).
    fn send(b: &mut StructureBuilder, sink: &mut VecSink, cc: &mut u8, pid: u16, s: &[u8]) {
        let p = psi_packets(pid, s, *cc);
        *cc = cc.wrapping_add(p.len() as u8) & 0x0F;
        feed(b, sink, &p);
    }

    #[test]
    fn pat_with_a_missing_section_is_reported_once_per_version() {
        let mut b = StructureBuilder::new(PacketFormat::Ts188);
        let mut sink = VecSink::default();
        let mut cc = 0;
        let (s0, s2) = (pat3(0), pat3(2));
        // Un cycle, puis un 2e, sans la section 1 : rien à dire encore (le flux peut commencer
        // en cours de cycle, une section peut être répétée dans un cycle).
        for s in [&s0, &s2, &s0, &s2] {
            send(&mut b, &mut sink, &mut cc, 0, s);
        }
        assert!(sink.messages.is_empty());
        // La section 0 revient une 2e fois sans la 1 : elle manque, dit une fois.
        send(&mut b, &mut sink, &mut cc, 0, &s0);
        assert_eq!(ids(&sink), vec!["ts-psi-section-missing"]);
        let m = &sink.messages[0];
        assert_eq!(m.offset, Some(0)); // `feed` numérote les paquets de chaque appel depuis 0
        assert_eq!(m.pid, Some(0));
        assert_eq!(
            m.params,
            vec![
                ("table_id", Param::UInt(0)),
                ("section", Param::UInt(1)),
                ("last", Param::UInt(2)),
            ]
        );
        for _ in 0..3 {
            send(&mut b, &mut sink, &mut cc, 0, &s2);
            send(&mut b, &mut sink, &mut cc, 0, &s0);
        }
        assert_eq!(sink.messages.len(), 1);
        assert!(b.structure().programs.is_empty());
        // Arrivée plus tard, la section 1 complète la table.
        send(&mut b, &mut sink, &mut cc, 0, &pat3(1));
        assert_eq!(b.structure().programs.len(), 3);
        // Nouvelle version, elle aussi incomplète : de nouveau signalée.
        let v1 = pat_section(7, 1, 1, 1, &[(2, 0x1001)]);
        for _ in 0..3 {
            send(&mut b, &mut sink, &mut cc, 0, &v1);
        }
        assert_eq!(
            ids(&sink),
            vec!["ts-psi-section-missing", "ts-psi-section-missing"]
        );
        assert_eq!(sink.messages[1].params[1], ("section", Param::UInt(0)));
    }

    /// Section répétée dans un cycle (0, 0, 1, 2) : rien.
    #[test]
    fn repeated_section_within_a_cycle_is_not_a_missing_one() {
        let mut b = StructureBuilder::new(PacketFormat::Ts188);
        let mut sink = VecSink::default();
        let mut cc = 0;
        for n in [0, 0, 1, 2] {
            send(&mut b, &mut sink, &mut cc, 0, &pat3(n));
        }
        assert!(sink.messages.is_empty(), "{:?}", ids(&sink));
        assert_eq!(b.structure().programs.len(), 3);
    }

    /// Section perdue ou refusée à chaque cycle (paquet perdu, CRC faux, section invalide) :
    /// signalée par son propre message, pas comme manquante.
    #[test]
    fn lost_or_refused_section_is_not_reported_missing() {
        let mut bad_crc = pat3(1);
        *bad_crc.last_mut().unwrap() ^= 0xFF;
        // Section 1 lisible mais refusée : `section_number` au-delà de `last_section_number`.
        let refused = {
            let mut s = pat_section(7, 0, 1, 2, &[(2, 0x1001)]);
            s[6] = 3;
            let len = s.len();
            let crc = crate::psi::crc32_mpeg2(&s[..len - 4]);
            s[len - 4..].copy_from_slice(&crc.to_be_bytes());
            s
        };
        for (name, lost) in [
            ("perdue", None),
            ("CRC", Some(&bad_crc)),
            ("refusée", Some(&refused)),
        ] {
            let mut b = StructureBuilder::new(PacketFormat::Ts188);
            let mut sink = VecSink::default();
            let mut cc = 0;
            for _ in 0..4 {
                send(&mut b, &mut sink, &mut cc, 0, &pat3(0));
                match lost {
                    // Paquet de la section 1 perdu : son compteur est sauté.
                    None => cc = (cc + 1) & 0x0F,
                    Some(s) => send(&mut b, &mut sink, &mut cc, 0, s),
                }
                send(&mut b, &mut sink, &mut cc, 0, &pat3(2));
            }
            assert!(
                !ids(&sink).contains(&"ts-psi-section-missing"),
                "{name} : {:?}",
                ids(&sink)
            );
            assert!(b.structure().programs.is_empty(), "{name}");
        }
    }

    #[test]
    fn sdt_with_a_missing_section_is_reported() {
        let (mut b, mut sink) = two_programs();
        let s1 = sdt_section(1, 0, (1, 1), &[(2, "P", "Deux")]);
        let mut cc = 0;
        for _ in 0..3 {
            send(&mut b, &mut sink, &mut cc, 0x11, &s1);
        }
        assert_eq!(ids(&sink), vec!["ts-psi-section-missing"]);
        assert_eq!(sink.messages[0].params[0], ("table_id", Param::UInt(0x42)));
        assert_eq!(services(&b), [(1, None), (2, None)]);
    }

    /// Section courte (`section_syntax_indicator = 0`, sans CRC) de `table_id` et `body`.
    fn short_section(table_id: u8, body: &[u8]) -> Vec<u8> {
        let mut s = vec![table_id, 0x30 | (body.len() >> 8) as u8, body.len() as u8];
        s.extend_from_slice(body);
        s
    }

    #[test]
    fn short_pat_pmt_and_sdt_sections_are_invalid() {
        let mut b = StructureBuilder::new(PacketFormat::Ts188);
        let mut sink = VecSink::default();
        // PAT courte lisible (programme 1 sur le PID 0x100) : ignorée.
        feed(
            &mut b,
            &mut sink,
            &psi_packets(0, &short_section(0x00, &[0x00, 0x01, 0xE1, 0x00]), 0),
        );
        assert_eq!(ids(&sink), vec!["ts-psi-invalid"]);
        assert!(b.structure().programs.is_empty());
        // Avec une vraie PAT, une PMT courte lisible est ignorée de même.
        let (mut b, mut sink) = two_programs();
        let long = pmt(1, 0, 0x100, &[], &[(0x1B, 0x100, &[])]);
        // Corps de la PMT longue (après l'en-tête étendu, sans CRC) en section courte.
        let short = short_section(0x02, &long[8..long.len() - 4]);
        feed(&mut b, &mut sink, &psi_packets(0x1000, &short, 0));
        assert_eq!(ids(&sink), vec!["ts-psi-invalid"]);
        assert!(b.structure().programs[0].streams.is_empty());
        // SDT courte lisible : ignorée.
        let long = sdt(1, 0, &[(1, "P", "Un")]);
        let short = short_section(0x42, &long[8..long.len() - 4]);
        feed(&mut b, &mut sink, &psi_packets(0x11, &short, 0));
        assert_eq!(ids(&sink), vec!["ts-psi-invalid", "ts-psi-invalid"]);
        assert_eq!(services(&b), [(1, None), (2, None)]);
    }

    /// Programmes 1 et 2 annoncés, sans SDT.
    fn two_programs() -> (StructureBuilder, VecSink) {
        let mut b = StructureBuilder::new(PacketFormat::Ts188);
        let mut sink = VecSink::default();
        feed(
            &mut b,
            &mut sink,
            &psi_packets(0, &pat(1, 0, &[(1, 0x1000), (2, 0x1001)]), 0),
        );
        (b, sink)
    }

    fn services(b: &StructureBuilder) -> Vec<(u16, Option<String>)> {
        b.structure()
            .programs
            .iter()
            .map(|p| (p.number, p.service.as_ref().map(|s| s.name.clone())))
            .collect()
    }

    #[test]
    fn service_removed_from_the_sdt_disappears() {
        let (mut b, mut sink) = two_programs();
        let v0 = sdt(1, 0, &[(1, "P", "Un"), (2, "P", "Deux")]);
        feed(&mut b, &mut sink, &psi_packets(0x11, &v0, 0));
        assert_eq!(
            services(&b),
            [(1, Some("Un".to_owned())), (2, Some("Deux".to_owned()))]
        );
        let g0 = b.generation();
        // La même SDT répétée ne change rien.
        feed(&mut b, &mut sink, &psi_packets(0x11, &v0, 1));
        assert_eq!(b.generation(), g0);
        // Version 1 : le service 2 est retiré.
        feed(
            &mut b,
            &mut sink,
            &psi_packets(0x11, &sdt(1, 1, &[(1, "P", "Un")]), 2),
        );
        assert_eq!(services(&b), [(1, Some("Un".to_owned())), (2, None)]);
        assert!(b.generation() > g0);
        assert!(sink.messages.is_empty());
    }

    #[test]
    fn sdt_in_two_sections_replaces_only_when_complete() {
        let (mut b, mut sink) = two_programs();
        feed(
            &mut b,
            &mut sink,
            &psi_packets(0x11, &sdt(1, 0, &[(1, "P", "Un"), (2, "P", "Deux")]), 0),
        );
        let g0 = b.generation();
        // Version 1 en deux sections : la 1re seule ne remplace rien.
        let s0 = sdt_section(1, 1, (0, 1), &[(1, "P", "Un bis")]);
        let s1 = sdt_section(1, 1, (1, 1), &[(2, "P", "Deux bis")]);
        feed(&mut b, &mut sink, &psi_packets(0x11, &s0, 1));
        assert_eq!(
            services(&b),
            [(1, Some("Un".to_owned())), (2, Some("Deux".to_owned()))]
        );
        assert_eq!(b.generation(), g0);
        // La 2e complète la sous-table : les deux sections forment l'ensemble.
        feed(&mut b, &mut sink, &psi_packets(0x11, &s1, 2));
        assert_eq!(
            services(&b),
            [
                (1, Some("Un bis".to_owned())),
                (2, Some("Deux bis".to_owned()))
            ]
        );
        assert_eq!(b.generation(), g0 + 1);
        // Les sections répétées (même version) ne changent rien.
        feed(&mut b, &mut sink, &psi_packets(0x11, &s0, 3));
        feed(&mut b, &mut sink, &psi_packets(0x11, &s1, 4));
        assert_eq!(b.generation(), g0 + 1);
        // Version 2, section 1 seule (sans service) : la sous-table n'est pas complète.
        let s1v2 = sdt_section(1, 2, (1, 1), &[]);
        feed(&mut b, &mut sink, &psi_packets(0x11, &s1v2, 5));
        assert_eq!(b.generation(), g0 + 1);
        assert_eq!(services(&b)[1], (2, Some("Deux bis".to_owned())));
        // Sa section 0 arrive : le service 2 disparaît.
        let s0v2 = sdt_section(1, 2, (0, 1), &[(1, "P", "Un bis")]);
        feed(&mut b, &mut sink, &psi_packets(0x11, &s0v2, 6));
        assert_eq!(services(&b), [(1, Some("Un bis".to_owned())), (2, None)]);
        assert_eq!(b.generation(), g0 + 2);
        assert!(sink.messages.is_empty());
    }
}
