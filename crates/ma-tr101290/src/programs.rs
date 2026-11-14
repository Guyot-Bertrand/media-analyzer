//! Carte des programmes, tenue à partir des PAT et PMT valides seulement (CRC bon,
//! `current_next_indicator` à 1) : programmes dans l'ordre de la PAT, PID de PMT, PID de PCR,
//! PID → programme (le premier programme de la PAT qui le déclare) et genre de flux. Le programme
//! de référence est le premier de la PAT.
//!
//! Coût et mémoire bornés quelle que soit l'entrée (PAT de 256 sections de 253 programmes, PMT
//! qui changent à chaque répétition) :
//! - le rang d'un programme est sa place (section, position) dans la PAT : il ne dépend pas des
//!   autres sections ;
//! - une section de PAT identique à celle retenue ne coûte que sa comparaison ; une PAT modifiée
//!   (complète) est recomposée en temps linéaire, et seuls les programmes dont le rang ou le PID
//!   de PMT change sont retirés ou ajoutés ;
//! - une PMT modifiée ne revisite que les PID de son ancienne et de sa nouvelle version ;
//! - seule la PMT du premier programme (dans l'ordre de la PAT) de chaque PID de PMT est gardée :
//!   au plus 8 192 PMT, chacune de 204 flux au plus (section de 1 021 octets).
//!
//! Les programmes qui partagent le PID de PMT d'un programme antérieur gardent leur programme
//! (PID de PMT) mais leurs flux ne sont pas cartographiés.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use ma_ts::{Section, StreamKind, parse_pat, parse_pmt, stream_kind};

use crate::continuity::PIDS;

const PAT_PID: u16 = 0x0000;
const TABLE_PAT: u8 = 0x00;
const TABLE_PMT: u8 = 0x02;
const NULL_PID: u16 = 0x1FFF;

/// (rang dans la PAT, programme) : ordonne les programmes comme la PAT.
type Key = (u32, u16);

/// Programme décrit par sa PMT.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProgramInfo {
    pub(crate) version: u8,
    /// `None` : PMT sans PCR (`PCR_PID` = 0x1FFF).
    pub(crate) pcr_pid: Option<u16>,
    /// Flux élémentaires (PID, genre), dans l'ordre de la PMT.
    pub(crate) streams: Vec<(u16, StreamKind)>,
}

/// Ce qu'une section a changé.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Change {
    None,
    /// La PAT courante (programmes ou PID de PMT).
    Pat,
    /// La PMT d'un programme.
    Pmt,
}

/// Carte des programmes du flux.
#[derive(Debug)]
pub(crate) struct Programs {
    pat_version: Option<u8>,
    /// Programmes de chaque section de la PAT courante.
    pat_sections: BTreeMap<u8, Vec<(u16, u16)>>,
    /// Programme → (rang, PID de PMT) de la PAT courante.
    pat: HashMap<u16, (u32, u16)>,
    /// Programmes de la PAT dans son ordre.
    ranks: BTreeSet<Key>,
    /// PID de PMT → programmes qui l'annoncent (le premier en est le propriétaire).
    pmt_claims: Vec<BTreeSet<Key>>,
    /// PID de PMT → programme dont la PMT est gardée.
    pmt_kept: Vec<Option<u16>>,
    pmts: HashMap<u16, ProgramInfo>,
    /// PID d'ES ou de PCR → programmes qui le déclarent, avec le genre du flux (`None` : PCR).
    declarers: Vec<BTreeMap<Key, Option<StreamKind>>>,
    /// Pas de travail (entrées de PAT et PID parcourus), borne de coût vérifiée par les tests.
    #[cfg(test)]
    pub(crate) work: u64,
}

impl Programs {
    pub(crate) fn new() -> Programs {
        Programs {
            pat_version: None,
            pat_sections: BTreeMap::new(),
            pat: HashMap::new(),
            ranks: BTreeSet::new(),
            pmt_claims: vec![BTreeSet::new(); PIDS],
            pmt_kept: vec![None; PIDS],
            pmts: HashMap::new(),
            declarers: vec![BTreeMap::new(); PIDS],
            #[cfg(test)]
            work: 0,
        }
    }

    #[cfg(test)]
    fn step(&mut self, n: usize) {
        self.work += n as u64;
    }

    #[cfg(not(test))]
    #[allow(clippy::unused_self, reason = "compteur de pas des seuls tests")]
    fn step(&mut self, _: usize) {}

    /// Programme du PID : le premier de la PAT qui le déclare (flux, PCR ou PID de PMT).
    pub(crate) fn program_of(&self, pid: u16) -> Option<u16> {
        let at = usize::from(pid) % PIDS;
        let es = self.declarers[at].keys().next();
        let pmt = self.pmt_claims[at].first();
        match (es, pmt) {
            (Some(a), Some(b)) => Some(a.min(b).1),
            (a, b) => a.or(b).map(|k| k.1),
        }
    }

    /// Genre du flux élémentaire `pid` d'après la première PMT qui le déclare comme flux.
    #[allow(dead_code, reason = "utilisé par 2.5 (Tâche 9)")]
    pub(crate) fn kind_of(&self, pid: u16) -> Option<StreamKind> {
        self.declarers[usize::from(pid) % PIDS]
            .values()
            .find_map(|k| *k)
    }

    /// Premier programme de la PAT.
    #[allow(dead_code, reason = "utilisé par l'observateur (Tâche 10)")]
    pub(crate) fn reference_program(&self) -> Option<u16> {
        self.ranks.first().map(|k| k.1)
    }

    /// (programme, PID de PMT) de la PAT courante, dans son ordre.
    #[allow(dead_code, reason = "utilisé par les tables (Tâche 8)")]
    pub(crate) fn pmt_pids(&self) -> impl Iterator<Item = (u16, u16)> + '_ {
        self.ranks
            .iter()
            .filter_map(|&(_, n)| self.pat.get(&n).map(|&(_, p)| (n, p)))
    }

    /// PID de PMT distincts de la PAT courante (8 192 au plus).
    pub(crate) fn pmt_pid_set(&self) -> impl Iterator<Item = u16> + '_ {
        self.pmt_claims
            .iter()
            .zip(0u16..)
            .filter(|(c, _)| !c.is_empty())
            .map(|(_, p)| p)
    }

    /// PMT du programme `number`, si elle a été vue et gardée.
    #[allow(
        dead_code,
        reason = "utilisé par les tables et les PCR (Tâches 8 et 9)"
    )]
    pub(crate) fn program(&self, number: u16) -> Option<&ProgramInfo> {
        self.pmts.get(&number)
    }

    /// Section complète du PID `pid`. Seules comptent une PAT sur le PID 0 et la PMT d'un
    /// programme de la PAT sur son PID de PMT, valides et courantes.
    pub(crate) fn on_section(&mut self, pid: u16, s: &Section) -> Change {
        if !s.crc_ok || !s.current {
            return Change::None;
        }
        if pid == PAT_PID && s.table_id == TABLE_PAT {
            if self.on_pat(s) {
                return Change::Pat;
            }
        } else if s.table_id == TABLE_PMT && self.on_pmt(pid, s) {
            return Change::Pmt;
        }
        Change::None
    }

    /// Section de PAT : appliquée quand toutes les sections de sa version sont là et que l'une
    /// d'elles change.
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
        // Recomposition linéaire : premier rang de chaque programme.
        let mut next: HashMap<u16, (u32, u16)> = HashMap::new();
        let mut visited = 0;
        for (&sec, list) in &self.pat_sections {
            for (i, &(n, pmt_pid)) in list.iter().enumerate() {
                visited += 1;
                let rank = u32::from(sec) << 16 | u32::try_from(i).unwrap_or(u32::MAX) & 0xFFFF;
                next.entry(n).or_insert((rank, pmt_pid & 0x1FFF));
            }
        }
        self.step(visited);
        if next == self.pat {
            return false;
        }
        let removed: Vec<(u16, (u32, u16))> = self
            .pat
            .iter()
            .filter(|(n, v)| next.get(n) != Some(v))
            .map(|(&n, &v)| (n, v))
            .collect();
        let added: Vec<(u16, (u32, u16))> = next
            .iter()
            .filter(|(n, v)| self.pat.get(n) != Some(v))
            .map(|(&n, &v)| (n, v))
            .collect();
        self.step(self.pat.len() + next.len());
        let mut touched = HashSet::new();
        for &(n, (rank, pmt_pid)) in &removed {
            self.ranks.remove(&(rank, n));
            self.pmt_claims[usize::from(pmt_pid)].remove(&(rank, n));
            touched.insert(pmt_pid);
            if self.pmt_kept[usize::from(pmt_pid)] == Some(n) {
                self.drop_pmt(pmt_pid, (rank, n));
            }
        }
        for &(n, (rank, pmt_pid)) in &added {
            self.ranks.insert((rank, n));
            self.pmt_claims[usize::from(pmt_pid)].insert((rank, n));
            touched.insert(pmt_pid);
        }
        self.pat = next;
        // Un PID de PMT qui change de propriétaire perd la PMT gardée.
        for pmt_pid in touched {
            let at = usize::from(pmt_pid);
            let owner = self.pmt_claims[at].first().map(|k| k.1);
            if let Some(kept) = self.pmt_kept[at]
                && owner != Some(kept)
                && let Some(&(rank, _)) = self.pat.get(&kept)
            {
                self.drop_pmt(pmt_pid, (rank, kept));
            }
        }
        true
    }

    /// Oublie la PMT gardée sur `pmt_pid` (programme `key`) et ses déclarations.
    fn drop_pmt(&mut self, pmt_pid: u16, key: Key) {
        self.pmt_kept[usize::from(pmt_pid)] = None;
        if let Some(info) = self.pmts.remove(&key.1) {
            self.declare(key, &info, false);
        }
    }

    /// Déclare (`on`) ou retire les flux et le PID de PCR d'une PMT.
    fn declare(&mut self, key: Key, info: &ProgramInfo, on: bool) {
        self.step(info.streams.len() + 1);
        for &(pid, kind) in &info.streams {
            let d = &mut self.declarers[usize::from(pid) % PIDS];
            if on {
                d.insert(key, Some(kind));
            } else {
                d.remove(&key);
            }
        }
        if let Some(pcr) = info.pcr_pid {
            let d = &mut self.declarers[usize::from(pcr) % PIDS];
            if on {
                d.entry(key).or_insert(None);
            } else {
                d.remove(&key);
            }
        }
    }

    /// PMT du propriétaire de son PID de PMT : ne revisite que ses anciens et nouveaux PID.
    fn on_pmt(&mut self, pid: u16, s: &Section) -> bool {
        let number = s.table_id_ext;
        let Some(&(rank, pmt_pid)) = self.pat.get(&number) else {
            return false;
        };
        let at = usize::from(pid) % PIDS;
        if pmt_pid != pid || self.pmt_claims[at].first() != Some(&(rank, number)) {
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
        if let Some(old) = self.pmts.remove(&number) {
            self.declare((rank, number), &old, false);
        }
        self.declare((rank, number), &info, true);
        self.pmts.insert(number, info);
        self.pmt_kept[at] = Some(number);
        true
    }
}

#[cfg(test)]
mod tests {
    use ma_ts::testutil::{descriptor, pat, pmt, section_of};
    use ma_ts::{AudioKind, crc32_mpeg2};

    use super::*;

    /// Vrai si la section a changé la carte.
    fn sec(p: &mut Programs, pid: u16, s: &Section) -> bool {
        p.on_section(pid, s) != Change::None
    }

    /// PAT de 256 sections pleines : programme `k × 253 + j + 1` sur le PID de PMT
    /// `0x20 + (rang % 8 000)`.
    fn huge_pat() -> Vec<Section> {
        use ma_ts::testutil::pat_section;
        (0..=255u16)
            .map(|k| {
                let programs: Vec<(u16, u16)> = (0..253u16)
                    .map(|j| {
                        let n = k * 253 + j;
                        (n + 1, 0x20 + n % 8_000)
                    })
                    .collect();
                section_of(&pat_section(1, 0, u8::try_from(k).unwrap(), 255, &programs))
            })
            .collect()
    }

    fn with_huge_pat() -> Programs {
        let mut p = Programs::new();
        for s in &huge_pat() {
            p.on_section(0, s);
        }
        p
    }

    /// PMT du programme `n` : `streams` flux à partir du PID `first`.
    fn pmt_of(n: u16, version: u8, first: u16, streams: u16) -> Section {
        let list: Vec<(u8, u16, &[u8])> =
            (0..streams).map(|i| (0x0F, first + i, &[][..])).collect();
        section_of(&pmt(n, version, first, &[], &list))
    }

    fn resign(mut s: Vec<u8>) -> Vec<u8> {
        let n = s.len() - 4;
        let crc = crc32_mpeg2(&s[..n]);
        s[n..].copy_from_slice(&crc.to_be_bytes());
        s
    }

    fn two_programs() -> Programs {
        let mut p = Programs::new();
        assert!(sec(
            &mut p,
            0,
            &section_of(&pat(1, 0, &[(1, 0x1000), (2, 0x1001)]))
        ));
        let subs = descriptor(0x59, &[b'f', b'r', b'a', 0x10, 0, 1, 0, 1]);
        let p1 = pmt(1, 0, 0x100, &[], &[(0x1B, 0x100, &[]), (0x0F, 0x101, &[])]);
        let p2 = pmt(
            2,
            0,
            0x300,
            &[],
            &[(0x0F, 0x101, &[]), (0x06, 0x201, &subs)],
        );
        assert!(sec(&mut p, 0x1000, &section_of(&p1)));
        assert!(sec(&mut p, 0x1001, &section_of(&p2)));
        // Même contenu : aucun changement.
        assert!(!sec(&mut p, 0x1001, &section_of(&p2)));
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
        assert!(!sec(&mut p, 0, &section_of(&bad_crc)));
        let mut next = pat(1, 1, &[(9, 0x1009)]);
        next[5] &= !1;
        assert!(!sec(&mut p, 0, &section_of(&resign(next))));
        let p1 = pmt(1, 1, 0x1FFF, &[], &[(0x1B, 0x150, &[])]);
        assert!(!sec(&mut p, 0x1001, &section_of(&p1)));
        assert!(!sec(
            &mut p,
            0x1009,
            &section_of(&pmt(9, 0, 0x100, &[], &[]))
        ));
        // Une PAT hors du PID 0 n'est pas lue.
        assert!(!sec(
            &mut p,
            0x1000,
            &section_of(&pat(1, 2, &[(9, 0x1009)]))
        ));
        assert_eq!(p.program_of(0x150), None);
        assert_eq!(p.reference_program(), Some(1));
    }

    #[test]
    fn huge_pat_costs_linear_work() {
        let sections = huge_pat();
        let mut p = Programs::new();
        for _ in 0..20 {
            for s in &sections {
                p.on_section(0, s);
            }
        }
        let entries = 256 * 253;
        assert_eq!(p.pmt_pids().count(), entries);
        assert_eq!(p.pmt_pid_set().count(), 8_000);
        assert_eq!(p.reference_program(), Some(1));
        // Une seule recomposition (lecture des sections et différence avec la PAT vide) ; les
        // 19 répétitions ne coûtent que leurs comparaisons. Une analyse quadratique ferait des
        // milliards de pas.
        let built = p.work;
        assert!(built <= 2 * entries as u64, "{built}");
        // Une section modifiée : une recomposition de plus, linéaire.
        let changed = section_of(&ma_ts::testutil::pat_section(
            1,
            0,
            7,
            255,
            &[(60_000, 0x30)],
        ));
        assert!(sec(&mut p, 0, &changed));
        assert!(p.work - built <= 3 * entries as u64, "{}", p.work - built);
        assert_eq!(p.program_of(0x30), Some(17));
    }

    #[test]
    fn pmt_toggle_under_huge_pat_revisits_only_its_pids() {
        let mut p = with_huge_pat();
        let built = p.work;
        // Programme 1 (propriétaire de 0x20) : PMT v0 et v1 alternées, 5 flux chacune.
        let v0 = pmt_of(1, 0, 0x1F70, 5);
        let v1 = pmt_of(1, 1, 0x1F78, 5);
        for _ in 0..1_000 {
            assert!(sec(&mut p, 0x20, &v0));
            assert!(sec(&mut p, 0x20, &v1));
        }
        // Chaque bascule retire 5 flux et un PCR, en ajoute autant : 12 pas.
        assert_eq!(p.work - built, 2_000 * 12 - 6);
        assert_eq!(p.program_of(0x1F78), Some(1));
        assert_eq!(p.program_of(0x1F70), None);
    }

    #[test]
    fn pmt_accumulation_is_linear_and_bounded() {
        let mut p = with_huge_pat();
        let built = p.work;
        // Une PMT de 10 flux pour chacun des 64 768 programmes : seuls les 8 000 propriétaires
        // d'un PID de PMT sont gardés.
        let mut kept = 0;
        for n in 1..=(256 * 253u16) {
            let pid = 0x20 + (n - 1) % 8_000;
            if sec(&mut p, pid, &pmt_of(n, 0, 0x1000 + (n % 4_000), 10)) {
                kept += 1;
            }
        }
        assert_eq!(kept, 8_000);
        assert_eq!(p.pmts.len(), 8_000);
        assert_eq!(p.work - built, 8_000 * 11);
        assert_eq!(p.program_of(0x1000 + 1), Some(1));
        assert!(p.program(8_001).is_none());
    }

    #[test]
    fn incomplete_pat_is_not_applied() {
        use ma_ts::testutil::pat_section;
        let mut p = Programs::new();
        assert!(!sec(
            &mut p,
            0,
            &section_of(&pat_section(1, 0, 0, 1, &[(1, 0x1000)]))
        ));
        assert_eq!(p.reference_program(), None);
        // Numéro de section au-delà de la dernière : ignorée.
        assert!(!sec(
            &mut p,
            0,
            &section_of(&pat_section(1, 0, 3, 1, &[(3, 0x1003)]))
        ));
        assert!(sec(
            &mut p,
            0,
            &section_of(&pat_section(1, 0, 1, 1, &[(2, 0x1001)]))
        ));
        assert_eq!(p.pmt_pids().collect::<Vec<_>>(), [(1, 0x1000), (2, 0x1001)]);
    }

    #[test]
    fn pat_and_pmt_changes_rebuild_the_map() {
        let mut p = two_programs();
        // PMT v1 du programme 1 : 0x101 passe au programme 2, sans PCR.
        let p1 = pmt(1, 1, 0x1FFF, &[], &[(0x1B, 0x100, &[])]);
        assert!(sec(&mut p, 0x1000, &section_of(&p1)));
        assert_eq!(p.program_of(0x101), Some(2));
        assert_eq!(p.program(1).and_then(|i| i.pcr_pid), None);
        // PAT v1 : le programme 1 disparaît, le programme 2 change de PID de PMT.
        assert!(sec(&mut p, 0, &section_of(&pat(1, 1, &[(2, 0x1002)]))));
        assert_eq!(p.program_of(0x100), None);
        assert_eq!(p.program_of(0x101), None);
        assert_eq!(p.program_of(0x1002), Some(2));
        assert!(p.program(2).is_none());
        // Même PAT : rien ne change.
        assert!(!sec(&mut p, 0, &section_of(&pat(1, 1, &[(2, 0x1002)]))));
        // Nouvelle version : ses sections remplacent celles de la précédente.
        assert!(sec(&mut p, 0, &section_of(&pat(1, 2, &[(3, 0x1003)]))));
        assert_eq!(p.reference_program(), Some(3));
    }
}
