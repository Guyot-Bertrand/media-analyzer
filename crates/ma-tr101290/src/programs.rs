//! Carte des programmes, tenue à partir des PAT et PMT valides seulement (CRC bon,
//! `current_next_indicator` à 1) : programmes dans l'ordre de la PAT, PID de PMT, PID de PCR,
//! PID → programme (le premier programme de la PAT qui le déclare) et genre de flux. Le programme
//! de référence est le premier de la PAT. Mémoire constante : tableaux de 8 192 PID.

use std::collections::{BTreeMap, HashMap, HashSet};

use ma_ts::{Section, StreamKind, parse_pat, parse_pmt, stream_kind};

use crate::continuity::PIDS;

const PAT_PID: u16 = 0x0000;
const TABLE_PAT: u8 = 0x00;
const TABLE_PMT: u8 = 0x02;
const NULL_PID: u16 = 0x1FFF;

/// Programme décrit par sa PMT.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProgramInfo {
    pub(crate) version: u8,
    /// `None` : PMT sans PCR (`PCR_PID` = 0x1FFF).
    pub(crate) pcr_pid: Option<u16>,
    /// Flux élémentaires (PID, genre), dans l'ordre de la PMT.
    pub(crate) streams: Vec<(u16, StreamKind)>,
}

/// Carte des programmes du flux.
#[derive(Debug)]
pub(crate) struct Programs {
    pat_version: Option<u8>,
    /// Programmes de chaque section de la PAT courante.
    pat_sections: BTreeMap<u8, Vec<(u16, u16)>>,
    /// (programme, PID de PMT), dans l'ordre de la PAT, sans doublon de programme.
    pat: Vec<(u16, u16)>,
    /// Programme → PID de PMT de `pat` (recherches en temps constant).
    pat_index: HashMap<u16, u16>,
    /// Entrées de PAT parcourues (borne de coût vérifiée par les tests).
    #[cfg(test)]
    work: u64,
    pmts: BTreeMap<u16, ProgramInfo>,
    pid_program: Vec<Option<u16>>,
    pid_kind: Vec<Option<StreamKind>>,
}

impl Programs {
    pub(crate) fn new() -> Programs {
        Programs {
            pat_version: None,
            pat_sections: BTreeMap::new(),
            pat: Vec::new(),
            pat_index: HashMap::new(),
            #[cfg(test)]
            work: 0,
            pmts: BTreeMap::new(),
            pid_program: vec![None; PIDS],
            pid_kind: vec![None; PIDS],
        }
    }

    /// Programme du PID : celui de la PMT (ou du PID de PMT) qui le déclare en premier dans
    /// l'ordre de la PAT.
    pub(crate) fn program_of(&self, pid: u16) -> Option<u16> {
        self.pid_program.get(usize::from(pid)).copied().flatten()
    }

    /// Genre du flux élémentaire `pid` d'après la PMT qui le déclare.
    #[allow(dead_code, reason = "utilisé par 2.5 (Tâche 9)")]
    pub(crate) fn kind_of(&self, pid: u16) -> Option<StreamKind> {
        self.pid_kind.get(usize::from(pid)).copied().flatten()
    }

    /// Premier programme de la PAT.
    #[allow(dead_code, reason = "utilisé par l'observateur (Tâche 10)")]
    pub(crate) fn reference_program(&self) -> Option<u16> {
        self.pat.first().map(|&(n, _)| n)
    }

    /// (programme, PID de PMT) de la PAT courante.
    pub(crate) fn pmt_pids(&self) -> impl Iterator<Item = (u16, u16)> + '_ {
        self.pat.iter().copied()
    }

    /// PMT du programme `number`, si elle a été vue.
    #[allow(
        dead_code,
        reason = "utilisé par les tables et les PCR (Tâches 8 et 9)"
    )]
    pub(crate) fn program(&self, number: u16) -> Option<&ProgramInfo> {
        self.pmts.get(&number)
    }

    /// Section complète du PID `pid` ; renvoie vrai si la carte a changé. Seules comptent une PAT
    /// sur le PID 0 et la PMT d'un programme de la PAT sur son PID de PMT, valides et courantes.
    pub(crate) fn on_section(&mut self, pid: u16, s: &Section) -> bool {
        if !s.crc_ok || !s.current {
            return false;
        }
        let changed = if pid == PAT_PID && s.table_id == TABLE_PAT {
            self.on_pat(s)
        } else if s.table_id == TABLE_PMT {
            self.on_pmt(pid, s)
        } else {
            false
        };
        if changed {
            self.rebuild();
        }
        changed
    }

    /// Section de PAT. Coût borné (une PAT hostile peut compter 256 sections de 253
    /// programmes, répétées toutes les 100 ms) : une section identique à celle déjà retenue ne
    /// coûte que sa comparaison ; la PAT n'est recomposée (en temps linéaire, doublons écartés par
    /// un ensemble) que lorsqu'une section change et que toutes ses sections sont présentes.
    fn on_pat(&mut self, s: &Section) -> bool {
        if s.section_number > s.last_section_number {
            return false;
        }
        let Some(pat) = parse_pat(s) else {
            return false;
        };
        if self.pat_version != Some(s.version) {
            self.pat_version = Some(s.version);
            self.pat_sections.clear();
        }
        let before = self.pat_sections.len();
        self.pat_sections.retain(|&n, _| n <= s.last_section_number);
        if self.pat_sections.len() == before
            && self.pat_sections.get(&s.section_number) == Some(&pat.programs)
        {
            return false;
        }
        self.pat_sections.insert(s.section_number, pat.programs);
        // PAT incomplète : la précédente reste en vigueur.
        if self.pat_sections.len() != usize::from(s.last_section_number) + 1 {
            return false;
        }
        let mut seen = HashSet::new();
        let mut programs: Vec<(u16, u16)> = Vec::new();
        for &(n, pmt_pid) in self.pat_sections.values().flatten() {
            #[cfg(test)]
            {
                self.work += 1;
            }
            if seen.insert(n) {
                programs.push((n, pmt_pid));
            }
        }
        if programs == self.pat {
            return false;
        }
        let index: HashMap<u16, u16> = programs.iter().copied().collect();
        // Une PMT reste valable tant que son programme garde son PID de PMT.
        let old = std::mem::replace(&mut self.pat_index, index);
        let new = &self.pat_index;
        self.pmts
            .retain(|n, _| new.get(n).is_some_and(|p| old.get(n) == Some(p)));
        self.pat = programs;
        true
    }

    fn on_pmt(&mut self, pid: u16, s: &Section) -> bool {
        let number = s.table_id_ext;
        if self.pat_index.get(&number) != Some(&pid) {
            return false;
        }
        let Some(pmt) = parse_pmt(s) else {
            return false;
        };
        let info = ProgramInfo {
            version: pmt.version,
            pcr_pid: (pmt.pcr_pid != NULL_PID).then_some(pmt.pcr_pid),
            streams: pmt
                .streams
                .iter()
                .map(|st| (st.pid, stream_kind(st.stream_type, &st.descriptors)))
                .collect(),
        };
        if self.pmts.get(&number) == Some(&info) {
            return false;
        }
        self.pmts.insert(number, info);
        true
    }

    fn rebuild(&mut self) {
        self.pid_program.fill(None);
        self.pid_kind.fill(None);
        for &(n, pmt_pid) in &self.pat {
            let at = usize::from(pmt_pid) % PIDS;
            self.pid_program[at].get_or_insert(n);
            let Some(info) = self.pmts.get(&n) else {
                continue;
            };
            for &(pid, kind) in &info.streams {
                let at = usize::from(pid) % PIDS;
                self.pid_program[at].get_or_insert(n);
                self.pid_kind[at].get_or_insert(kind);
            }
            if let Some(pcr) = info.pcr_pid {
                self.pid_program[usize::from(pcr) % PIDS].get_or_insert(n);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use ma_ts::testutil::{descriptor, pat, pmt, section_of};
    use ma_ts::{AudioKind, crc32_mpeg2};

    use super::*;

    fn resign(mut s: Vec<u8>) -> Vec<u8> {
        let n = s.len() - 4;
        let crc = crc32_mpeg2(&s[..n]);
        s[n..].copy_from_slice(&crc.to_be_bytes());
        s
    }

    fn two_programs() -> Programs {
        let mut p = Programs::new();
        assert!(p.on_section(0, &section_of(&pat(1, 0, &[(1, 0x1000), (2, 0x1001)]))));
        let subs = descriptor(0x59, &[b'f', b'r', b'a', 0x10, 0, 1, 0, 1]);
        let p1 = pmt(1, 0, 0x100, &[], &[(0x1B, 0x100, &[]), (0x0F, 0x101, &[])]);
        let p2 = pmt(
            2,
            0,
            0x300,
            &[],
            &[(0x0F, 0x101, &[]), (0x06, 0x201, &subs)],
        );
        assert!(p.on_section(0x1000, &section_of(&p1)));
        assert!(p.on_section(0x1001, &section_of(&p2)));
        // Même contenu : aucun changement.
        assert!(!p.on_section(0x1001, &section_of(&p2)));
        p
    }

    #[test]
    fn pids_map_to_the_first_declaring_program() {
        let p = two_programs();
        assert_eq!(p.reference_program(), Some(1));
        assert_eq!(p.pmt_pids().collect::<Vec<_>>(), [(1, 0x1000), (2, 0x1001)]);
        for (pid, prog) in [
            (0x1000, 1),
            (0x100, 1),
            (0x101, 1),
            (0x1001, 2),
            (0x201, 2),
            (0x300, 2),
        ] {
            assert_eq!(p.program_of(pid), Some(prog), "{pid:#x}");
        }
        assert_eq!(p.program_of(0), None);
        assert_eq!(p.program_of(0x1FFF), None);
        assert_eq!(
            p.kind_of(0x101),
            Some(StreamKind::Audio(Some(AudioKind::Aac)))
        );
        assert_eq!(p.kind_of(0x201), Some(StreamKind::Subtitles));
        assert_eq!(p.kind_of(0x300), None);
        assert_eq!(p.program(2).and_then(|i| i.pcr_pid), Some(0x300));
        assert_eq!(p.program(1).map(|i| i.version), Some(0));
    }

    #[test]
    fn invalid_or_foreign_sections_are_ignored() {
        let mut p = two_programs();
        // CRC faux, `current_next_indicator` à 0, PMT sur un autre PID, programme hors PAT.
        let mut bad_crc = pat(1, 1, &[(9, 0x1009)]);
        let last = bad_crc.len() - 1;
        bad_crc[last] ^= 1;
        assert!(!p.on_section(0, &section_of(&bad_crc)));
        let mut next = pat(1, 1, &[(9, 0x1009)]);
        next[5] &= !1;
        assert!(!p.on_section(0, &section_of(&resign(next))));
        let p1 = pmt(1, 1, 0x1FFF, &[], &[(0x1B, 0x150, &[])]);
        assert!(!p.on_section(0x1001, &section_of(&p1)));
        assert!(!p.on_section(0x1009, &section_of(&pmt(9, 0, 0x100, &[], &[]))));
        // Une PAT hors du PID 0 n'est pas lue.
        assert!(!p.on_section(0x1000, &section_of(&pat(1, 2, &[(9, 0x1009)]))));
        assert_eq!(p.program_of(0x150), None);
        assert_eq!(p.reference_program(), Some(1));
    }

    #[test]
    fn huge_pat_costs_linear_work() {
        use ma_ts::testutil::pat_section;
        // 256 sections pleines de 253 programmes (tous distincts), répétées 20 fois.
        let sections: Vec<Section> = (0..=255u8)
            .map(|k| {
                let programs: Vec<(u16, u16)> = (0..253u16)
                    .map(|j| (u16::from(k) * 253 + j + 1, 0x20 + j))
                    .collect();
                section_of(&pat_section(1, 0, k, 255, &programs))
            })
            .collect();
        let mut p = Programs::new();
        for _ in 0..20 {
            for s in &sections {
                p.on_section(0, s);
            }
        }
        let entries = 256 * 253;
        assert_eq!(p.pmt_pids().count(), entries);
        assert_eq!(p.reference_program(), Some(1));
        // Une seule recomposition : la PAT complète, une fois (une analyse quadratique ferait
        // des milliards de pas).
        assert_eq!(p.work, entries as u64);
        // Une section modifiée : une recomposition de plus, linéaire.
        let changed = section_of(&pat_section(1, 0, 7, 255, &[(60_000, 0x30)]));
        assert!(p.on_section(0, &changed));
        assert!(p.work <= 2 * entries as u64);
        assert_eq!(p.program_of(0x30), Some(17));
    }

    #[test]
    fn incomplete_pat_is_not_applied() {
        use ma_ts::testutil::pat_section;
        let mut p = Programs::new();
        assert!(!p.on_section(0, &section_of(&pat_section(1, 0, 0, 1, &[(1, 0x1000)]))));
        assert_eq!(p.reference_program(), None);
        // Numéro de section au-delà de la dernière : ignorée.
        assert!(!p.on_section(0, &section_of(&pat_section(1, 0, 3, 1, &[(3, 0x1003)]))));
        assert!(p.on_section(0, &section_of(&pat_section(1, 0, 1, 1, &[(2, 0x1001)]))));
        assert_eq!(p.pmt_pids().collect::<Vec<_>>(), [(1, 0x1000), (2, 0x1001)]);
    }

    #[test]
    fn pat_and_pmt_changes_rebuild_the_map() {
        let mut p = two_programs();
        // PMT v1 du programme 1 : 0x101 passe au programme 2, sans PCR.
        let p1 = pmt(1, 1, 0x1FFF, &[], &[(0x1B, 0x100, &[])]);
        assert!(p.on_section(0x1000, &section_of(&p1)));
        assert_eq!(p.program_of(0x101), Some(2));
        assert_eq!(p.program(1).and_then(|i| i.pcr_pid), None);
        // PAT v1 : le programme 1 disparaît, le programme 2 change de PID de PMT.
        assert!(p.on_section(0, &section_of(&pat(1, 1, &[(2, 0x1002)]))));
        assert_eq!(p.program_of(0x100), None);
        assert_eq!(p.program_of(0x101), None);
        assert_eq!(p.program_of(0x1002), Some(2));
        assert!(p.program(2).is_none());
        // Même PAT : rien ne change.
        assert!(!p.on_section(0, &section_of(&pat(1, 1, &[(2, 0x1002)]))));
        // Nouvelle version : ses sections remplacent celles de la précédente.
        assert!(p.on_section(0, &section_of(&pat(1, 2, &[(3, 0x1003)]))));
        assert_eq!(p.reference_program(), Some(3));
    }
}
