//! Carte des programmes, tenue à partir des PAT et PMT valides seulement (CRC bon,
//! `current_next_indicator` à 1) : programmes dans l'ordre de la PAT, PID de PMT, PID de PCR,
//! PID → programme (le premier programme de la PAT qui le déclare) et genre de flux. Le programme
//! de référence est le premier de la PAT.
//!
//! Coût et mémoire bornés quelle que soit l'entrée (PAT de 256 sections de 253 programmes,
//! sections ou PMT qui changent à chaque répétition) :
//! - le rang d'une entrée de PAT est sa place (section, position) : il ne dépend pas des autres
//!   sections. Chaque programme garde l'ensemble de ses rangs ; son rang effectif est le premier
//!   (lecture en O(log)) ;
//! - une section de PAT identique à celle retenue ne coûte que sa comparaison ; une section
//!   modifiée (même version) ne coûte que la différence entre son ancien et son nouveau contenu ;
//!   une nouvelle version est rassemblée à part, puis appliquée section par section quand elle
//!   est complète (chaque entrée reçue est ajoutée et retirée au plus une fois) ;
//! - une PMT modifiée ne revisite que les PID de son ancienne et de sa nouvelle version ;
//! - les déclarations de flux sont indexées par numéro de programme, jamais par rang : un
//!   programme qui change de rang (section réordonnée) ne touche aucune déclaration. « Le premier
//!   programme de la PAT qui déclare le PID » est résolu à la lecture parmi les déclarants gardés
//!   du PID, puis mis en cache jusqu'au prochain changement de la carte ;
//! - un PID garde au plus [`MAX_DECLARERS`] programmes déclarants (flux et PCR confondus) : une
//!   lecture coûte O([`MAX_DECLARERS`] × log) au plus, cache périmé ou non, même si chaque paquet
//!   est précédé d'un changement de la carte. Le budget global ne borne pas les déclarants d'un
//!   PID : une PMT sans flux ne coûte qu'une déclaration, donc jusqu'à [`MAX_DECLARATIONS`] PMT
//!   peuvent être gardées ;
//! - les PMT de tous les programmes sont gardées, y compris celles qui partagent un PID de PMT
//!   (ISO/IEC 13818-1 le permet), dans la limite de [`MAX_DECLARATIONS`] déclarations (flux et
//!   PID de PCR) au total et du plafond par PID. Les deux limites suivent l'ordre de la PAT : une
//!   PMT qui ferait dépasser le budget évince les PMT gardées des programmes placés après elle ;
//!   une PMT qui ferait dépasser le plafond d'un PID évince la PMT gardée du dernier programme de
//!   la PAT qui déclare ce PID, s'il est placé après elle. À défaut elle est refusée entière. Le
//!   premier refus ou la première éviction est signalé, une fois
//!   ([`Programs::take_budget_refusal`]). La PMT du programme de référence est donc toujours
//!   acceptée. Une PMT acceptée coûte O(sa taille), plus O([`MAX_DECLARERS`] × log) par PID au
//!   plafond et la taille des PMT qu'elle évince (payée par leur envoi) ;
//! - les PID de PMT qui apparaissent ou disparaissent sont signalés un à un
//!   ([`Programs::take_pmt_pid_changes`]) : l'analyseur ne revoit que ces assembleurs. De même,
//!   les programmes dont le PID de PMT change (apparition, retrait) sont signalés par
//!   [`Programs::take_program_changes`] (intervalle 1.5), et les PID d'ES ou de PCR touchés par
//!   une PMT gardée ou retirée par [`Programs::take_declared_changes`] (surveillance 1.6, PID de
//!   PCR de 2.3 et 2.4, flux audio et vidéo de 2.5) : chaque relevé coûte ce que la section a
//!   changé, au plus un signalement par PID entre deux relevés ;
//! - le rôle de PID de PCR est compté par PID (nombre de PMT gardées qui le donnent) : lecture
//!   en O(1).

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use ma_ts::{Section, StreamKind, parse_pat, parse_pmt, stream_kind};

use crate::continuity::PIDS;

const PAT_PID: u16 = 0x0000;
const TABLE_PAT: u8 = 0x00;
const TABLE_PMT: u8 = 0x02;
const NULL_PID: u16 = 0x1FFF;

/// Déclarations (flux et PID de PCR) de toutes les PMT gardées, au plus. Un MPTS réel en compte
/// quelques centaines ; la borne tient la mémoire à quelques Mio.
pub(crate) const MAX_DECLARATIONS: usize = 65_536;

/// Programmes déclarants (flux ou PCR) gardés par PID, au plus : borne le coût d'une lecture de
/// la carte (« premier programme de la PAT qui déclare le PID »), quel que soit l'état du cache.
/// Un PID partagé par plus de programmes (PCR commun, flux d'un bouquet) est très rare.
pub(crate) const MAX_DECLARERS: usize = 32;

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

impl ProgramInfo {
    /// Déclarations comptées dans le budget.
    fn cost(&self) -> usize {
        self.streams.len() + 1
    }

    /// PID déclarés : flux, puis PID de PCR.
    fn pids(&self) -> impl Iterator<Item = u16> + '_ {
        self.streams.iter().map(|s| s.0).chain(self.pcr_pid)
    }
}

/// Ce qu'une section a changé.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Change {
    None,
    /// La PAT courante.
    Pat,
    /// La PMT d'un programme.
    Pmt,
}

/// Résolution mise en cache d'un PID : (époque, programme, genre du flux).
type Resolved = Option<(u64, Option<u16>, Option<StreamKind>)>;

/// Version d'une PAT : (`version_number`, `last_section_number`).
type PatId = (u8, u8);

/// Carte des programmes du flux.
#[derive(Debug)]
pub(crate) struct Programs {
    /// PAT en vigueur : sections par numéro.
    applied_id: Option<PatId>,
    applied: BTreeMap<u8, Vec<(u16, u16)>>,
    /// Nouvelle version en cours de rassemblement.
    pending_id: Option<PatId>,
    pending: BTreeMap<u8, Vec<(u16, u16)>>,
    /// Programme → ses rangs dans la PAT en vigueur, avec le PID de PMT annoncé à ce rang.
    occurrences: HashMap<u16, BTreeMap<u32, u16>>,
    /// Programmes de la PAT dans son ordre (rang effectif).
    ranks: BTreeSet<Key>,
    /// PID de PMT → programmes qui l'annoncent.
    pmt_claims: Vec<BTreeSet<Key>>,
    pmts: HashMap<u16, ProgramInfo>,
    /// Programmes dont la PMT est gardée, dans l'ordre de la PAT (éviction des derniers).
    kept: BTreeSet<Key>,
    /// Premier programme dont la PMT a été refusée ou évincée (budget ou plafond par PID), à
    /// signaler une fois.
    refused: Option<u16>,
    refusal_reported: bool,
    /// Déclarations des PMT gardées (budget [`MAX_DECLARATIONS`]).
    declarations: usize,
    /// PID d'ES ou de PCR → programmes qui le déclarent, avec le genre du flux (`None` : PCR).
    declarers: Vec<BTreeMap<u16, Option<StreamKind>>>,
    /// Époque de la carte : change à chaque modification des rangs ou des déclarations.
    epoch: u64,
    /// Par PID : (époque, programme, genre) résolus à la lecture.
    resolved: Vec<Cell<Resolved>>,
    /// Déclarants parcourus par les lectures (borne de coût vérifiée par les tests).
    #[cfg(test)]
    reads: Cell<u64>,
    /// PID de PMT apparus (`true`) ou disparus depuis le dernier relevé.
    pmt_pid_changes: Vec<(u16, bool)>,
    /// Programmes dont le PID de PMT a changé depuis le dernier relevé : (programme, nouveau PID
    /// de PMT, `None` si le programme a quitté la PAT).
    program_changes: Vec<(u16, Option<u16>)>,
    /// PID dont l'état « déclaré par une PMT gardée » a pu changer depuis le dernier relevé, un
    /// signalement par PID au plus (`declared_dirty`).
    declared_changes: Vec<u16>,
    declared_dirty: Vec<bool>,
    /// PID → nombre de PMT gardées qui le donnent comme PID de PCR.
    pcr_refs: Vec<u32>,
    /// Pas de travail (entrées de PAT et PID parcourus), borne de coût vérifiée par les tests.
    #[cfg(test)]
    pub(crate) work: u64,
}

/// Rang d'une entrée : (section, position).
fn rank(section: u8, i: usize) -> u32 {
    u32::from(section) << 16 | u32::try_from(i).unwrap_or(u32::MAX) & 0xFFFF
}

impl Programs {
    pub(crate) fn new() -> Programs {
        Programs {
            applied_id: None,
            applied: BTreeMap::new(),
            pending_id: None,
            pending: BTreeMap::new(),
            occurrences: HashMap::new(),
            ranks: BTreeSet::new(),
            pmt_claims: vec![BTreeSet::new(); PIDS],
            pmts: HashMap::new(),
            kept: BTreeSet::new(),
            refused: None,
            refusal_reported: false,
            declarations: 0,
            declarers: vec![BTreeMap::new(); PIDS],
            epoch: 0,
            resolved: (0..PIDS).map(|_| Cell::new(None)).collect(),
            #[cfg(test)]
            reads: Cell::new(0),
            pmt_pid_changes: Vec::new(),
            program_changes: Vec::new(),
            declared_changes: Vec::new(),
            declared_dirty: vec![false; PIDS],
            pcr_refs: vec![0; PIDS],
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

    /// Programme du PID et genre du flux, résolus à la lecture : le premier programme de la PAT
    /// (rang effectif) qui déclare le PID comme flux, PCR ou PID de PMT, et le genre donné par le
    /// premier qui le déclare comme flux. Mis en cache jusqu'au changement suivant de la carte ;
    /// sans cache, au plus [`MAX_DECLARERS`] déclarants sont relus.
    fn resolve(&self, pid: u16) -> (Option<u16>, Option<StreamKind>) {
        let at = usize::from(pid) % PIDS;
        if let Some((epoch, program, kind)) = self.resolved[at].get()
            && epoch == self.epoch
        {
            return (program, kind);
        }
        let mut best: Option<Key> = self.pmt_claims[at].first().copied();
        let mut kind: Option<(u32, StreamKind)> = None;
        for (&n, &k) in &self.declarers[at] {
            #[cfg(test)]
            self.reads.set(self.reads.get() + 1);
            let Some((r, _)) = self.effective(n) else {
                continue;
            };
            if best.is_none_or(|b| (r, n) < b) {
                best = Some((r, n));
            }
            if let Some(k) = k
                && kind.is_none_or(|(kr, _)| r < kr)
            {
                kind = Some((r, k));
            }
        }
        let out = (best.map(|b| b.1), kind.map(|k| k.1));
        self.resolved[at].set(Some((self.epoch, out.0, out.1)));
        out
    }

    /// Programme du PID : le premier de la PAT qui le déclare (flux, PCR ou PID de PMT).
    pub(crate) fn program_of(&self, pid: u16) -> Option<u16> {
        self.resolve(pid).0
    }

    /// Genre du flux élémentaire `pid` d'après la première PMT qui le déclare comme flux.
    pub(crate) fn kind_of(&self, pid: u16) -> Option<StreamKind> {
        self.resolve(pid).1
    }

    /// Premier programme de la PAT.
    #[allow(dead_code, reason = "utilisé par l'observateur (Tâche 10)")]
    pub(crate) fn reference_program(&self) -> Option<u16> {
        self.ranks.first().map(|k| k.1)
    }

    /// Rang effectif et PID de PMT du programme `n`.
    fn effective(&self, n: u16) -> Option<(u32, u16)> {
        self.occurrences
            .get(&n)
            .and_then(|m| m.first_key_value())
            .map(|(&r, &p)| (r, p))
    }

    /// (programme, PID de PMT) de la PAT en vigueur, dans son ordre.
    #[allow(dead_code, reason = "utilisé par les tables (Tâche 8)")]
    pub(crate) fn pmt_pids(&self) -> impl Iterator<Item = (u16, u16)> + '_ {
        self.ranks
            .iter()
            .filter_map(|&(_, n)| self.effective(n).map(|(_, p)| (n, p)))
    }

    /// PID de PMT apparus (`true`) ou disparus (`false`) depuis le dernier appel, dans l'ordre.
    pub(crate) fn take_pmt_pid_changes(&mut self) -> Vec<(u16, bool)> {
        std::mem::take(&mut self.pmt_pid_changes)
    }

    /// Programmes dont le PID de PMT a changé depuis le dernier appel : (programme, nouveau PID
    /// de PMT ou `None` s'il a quitté la PAT), dans l'ordre.
    pub(crate) fn take_program_changes(&mut self) -> Vec<(u16, Option<u16>)> {
        std::mem::take(&mut self.program_changes)
    }

    /// PID dont la déclaration a pu changer depuis le dernier appel (déclaré ou non, genre, PID
    /// de PCR ou non) ; chacun une fois au plus. L'état courant se relit avec `is_declared`,
    /// `kind_of` et `is_pcr_pid`.
    pub(crate) fn take_declared_changes(&mut self) -> Vec<u16> {
        let v = std::mem::take(&mut self.declared_changes);
        for &p in &v {
            self.declared_dirty[usize::from(p) % PIDS] = false;
        }
        v
    }

    /// Vrai si une PMT gardée déclare `pid` comme flux ou comme PID de PCR.
    pub(crate) fn is_declared(&self, pid: u16) -> bool {
        !self.declarers[usize::from(pid) % PIDS].is_empty()
    }

    /// Vrai si une PMT gardée donne `pid` comme PID de PCR.
    pub(crate) fn is_pcr_pid(&self, pid: u16) -> bool {
        self.pcr_refs[usize::from(pid) % PIDS] > 0
    }

    /// Vrai si `pid` est le PID de PMT d'un programme de la PAT en vigueur.
    pub(crate) fn is_pmt_pid(&self, pid: u16) -> bool {
        !self.pmt_claims[usize::from(pid) % PIDS].is_empty()
    }

    /// Premier programme de la PAT dont `pid` est le PID de PMT.
    pub(crate) fn pmt_program(&self, pid: u16) -> Option<u16> {
        self.pmt_claims[usize::from(pid) % PIDS]
            .first()
            .map(|k| k.1)
    }

    /// PID de PMT du programme `number` dans la PAT en vigueur.
    pub(crate) fn pmt_pid_of(&self, number: u16) -> Option<u16> {
        self.effective(number).map(|(_, p)| p)
    }

    /// Premier programme dont la PMT a été refusée ou évincée, faute de budget ou de place sous
    /// le plafond d'un PID : rendu une seule fois.
    pub(crate) fn take_budget_refusal(&mut self) -> Option<u16> {
        self.refused.take()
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

    /// Section de PAT ; vrai si la PAT en vigueur a changé.
    fn on_pat(&mut self, s: &Section) -> bool {
        if s.section_number > s.last_section_number {
            return false;
        }
        let Some(pat) = parse_pat(s) else {
            return false;
        };
        let id = (s.version, s.last_section_number);
        let sec = s.section_number;
        let programs: Vec<(u16, u16)> =
            pat.programs.iter().map(|&(n, p)| (n, p & 0x1FFF)).collect();
        if self.applied_id == Some(id) {
            // Même version : seule la différence de cette section est appliquée.
            if self.applied.get(&sec) == Some(&programs) {
                return false;
            }
            let old = self
                .applied
                .insert(sec, programs.clone())
                .unwrap_or_default();
            self.replace_section(sec, &old, &programs);
            return true;
        }
        if self.pending_id != Some(id) {
            self.pending_id = Some(id);
            self.pending.clear();
        }
        if self.pending.get(&sec) == Some(&programs) {
            return false;
        }
        self.pending.insert(sec, programs);
        // Version incomplète : la PAT en vigueur reste.
        if self.pending.len() != usize::from(s.last_section_number) + 1 {
            return false;
        }
        let old = std::mem::take(&mut self.applied);
        let new = std::mem::take(&mut self.pending);
        self.applied_id = self.pending_id.take();
        let numbers: BTreeSet<u8> = old.keys().chain(new.keys()).copied().collect();
        // Ajouts de toutes les sections d'abord : un programme qui change de place garde sa
        // PMT (elle est ré-indexée), au lieu de disparaître entre-temps.
        for &n in &numbers {
            let (o, w) = (
                old.get(&n).map_or(&[][..], Vec::as_slice),
                new.get(&n).map_or(&[][..], Vec::as_slice),
            );
            self.section_adds(n, o, w);
        }
        for &n in &numbers {
            let (o, w) = (
                old.get(&n).map_or(&[][..], Vec::as_slice),
                new.get(&n).map_or(&[][..], Vec::as_slice),
            );
            self.section_removes(n, o, w);
        }
        self.applied = new;
        true
    }

    /// Remplace le contenu `old` de la section `sec` par `new`.
    fn replace_section(&mut self, sec: u8, old: &[(u16, u16)], new: &[(u16, u16)]) {
        self.section_adds(sec, old, new);
        self.section_removes(sec, old, new);
    }

    /// Entrées de `new` absentes de `old` (à la même place).
    fn section_adds(&mut self, sec: u8, old: &[(u16, u16)], new: &[(u16, u16)]) {
        self.step(old.len() + new.len());
        let before: HashSet<(usize, u16, u16)> = old
            .iter()
            .enumerate()
            .map(|(i, &(n, p))| (i, n, p))
            .collect();
        for (i, &(n, p)) in new.iter().enumerate() {
            if !before.contains(&(i, n, p)) {
                self.add_entry(n, rank(sec, i), p);
            }
        }
    }

    /// Entrées de `old` absentes de `new` (à la même place).
    fn section_removes(&mut self, sec: u8, old: &[(u16, u16)], new: &[(u16, u16)]) {
        self.step(old.len() + new.len());
        let after: HashSet<(usize, u16, u16)> = new
            .iter()
            .enumerate()
            .map(|(i, &(n, p))| (i, n, p))
            .collect();
        for (i, &(n, p)) in old.iter().enumerate() {
            if !after.contains(&(i, n, p)) {
                self.remove_entry(n, rank(sec, i), p);
            }
        }
    }

    fn add_entry(&mut self, n: u16, r: u32, pmt_pid: u16) {
        let before = self.effective(n);
        self.occurrences.entry(n).or_default().insert(r, pmt_pid);
        let after = self.effective(n);
        self.retarget(n, before, after);
    }

    /// Retire l'occurrence du programme `n` au rang `r` si elle annonce encore `pmt_pid` : un
    /// ajout au même rang (PID de PMT changé) l'a déjà remplacée.
    fn remove_entry(&mut self, n: u16, r: u32, pmt_pid: u16) {
        let before = self.effective(n);
        if let Some(m) = self.occurrences.get_mut(&n) {
            if m.get(&r) != Some(&pmt_pid) {
                return;
            }
            m.remove(&r);
            if m.is_empty() {
                self.occurrences.remove(&n);
            }
        }
        let after = self.effective(n);
        self.retarget(n, before, after);
    }

    /// Le rang effectif ou le PID de PMT du programme `n` change : il est ré-indexé ; sa PMT est
    /// gardée (ré-indexée) si son PID de PMT reste le même, oubliée sinon.
    fn retarget(&mut self, n: u16, before: Option<(u32, u16)>, after: Option<(u32, u16)>) {
        if before == after {
            return;
        }
        self.step(1);
        self.epoch += 1;
        let new_pid = after.map(|a| a.1);
        if before.map(|b| b.1) != new_pid {
            self.program_changes.push((n, new_pid));
        }
        if let Some((r, p)) = before {
            self.ranks.remove(&(r, n));
            self.kept.remove(&(r, n));
            let claims = &mut self.pmt_claims[usize::from(p) % PIDS];
            claims.remove(&(r, n));
            if claims.is_empty() {
                self.pmt_pid_changes.push((p, false));
            }
        }
        if let Some((r, p)) = after {
            self.ranks.insert((r, n));
            let claims = &mut self.pmt_claims[usize::from(p) % PIDS];
            if claims.is_empty() {
                self.pmt_pid_changes.push((p, true));
            }
            claims.insert((r, n));
        }
        if !self.pmts.contains_key(&n) {
            return;
        }
        match (before, after) {
            // Même PID de PMT : la PMT reste, ses déclarations (par programme) ne bougent pas ;
            // seule sa place dans l'ordre du budget suit le nouveau rang.
            (Some((_, p0)), Some((r, p1))) if p0 == p1 => {
                self.kept.insert((r, n));
            }
            _ => {
                if let Some(info) = self.pmts.remove(&n) {
                    self.declare(n, &info, false);
                    self.declarations -= info.cost();
                }
            }
        }
    }

    /// Déclare (`on`) ou retire les flux et le PID de PCR d'une PMT. Chaque PID touché est
    /// signalé ([`Programs::take_declared_changes`]) : sa déclaration, son genre ou son rôle de
    /// PID de PCR ont pu changer. Coût : la taille de la PMT.
    fn declare(&mut self, key: u16, info: &ProgramInfo, on: bool) {
        self.step(info.cost());
        self.epoch += 1;
        for &(pid, kind) in &info.streams {
            let d = &mut self.declarers[usize::from(pid) % PIDS];
            if on {
                d.insert(key, Some(kind));
            } else {
                d.remove(&key);
            }
            self.declared_changed(pid);
        }
        if let Some(pcr) = info.pcr_pid {
            let at = usize::from(pcr) % PIDS;
            let d = &mut self.declarers[at];
            if on {
                d.entry(key).or_insert(None);
                self.pcr_refs[at] += 1;
            } else {
                d.remove(&key);
                self.pcr_refs[at] = self.pcr_refs[at].saturating_sub(1);
            }
            self.declared_changed(pcr);
        }
    }

    /// La déclaration de `pid` a pu changer : signalé une fois jusqu'au prochain relevé.
    fn declared_changed(&mut self, pid: u16) {
        let at = usize::from(pid) % PIDS;
        if !self.declared_dirty[at] {
            self.declared_dirty[at] = true;
            self.declared_changes.push(pid % 0x2000);
        }
    }

    /// PMT d'un programme de la PAT sur son PID de PMT : ne revisite que ses anciens et nouveaux
    /// PID. Refusée si elle ferait dépasser le budget de déclarations ou le plafond d'un PID sans
    /// pouvoir évincer une PMT placée après elle.
    fn on_pmt(&mut self, pid: u16, s: &Section) -> bool {
        let number = s.table_id_ext;
        let Some((rank, pmt_pid)) = self.effective(number) else {
            return false;
        };
        if pmt_pid != pid {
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
        let old = self.pmts.get(&number);
        if old == Some(&info) {
            return false;
        }
        let key = (rank, number);
        // Plafond par PID, sans rien modifier : une PMT qui n'a personne à évincer sur un de ses
        // PID est refusée entière.
        let mut capped = false;
        for pid in info.pids() {
            match self.cap_victim(pid, key) {
                Ok(None) => {}
                Ok(Some(_)) => capped = true,
                Err(()) => {
                    self.report(number);
                    return false;
                }
            }
        }
        let need = info.cost();
        let own = self.pmts.get(&number).map_or(0, ProgramInfo::cost);
        // Budget dans l'ordre de la PAT : les PMT placées après celle-ci cèdent leur place.
        while self.declarations - own + need > MAX_DECLARATIONS {
            let Some(&last) = self.kept.last() else {
                break;
            };
            if last <= key {
                break;
            }
            self.evict(last);
        }
        if self.declarations - own + need > MAX_DECLARATIONS {
            self.report(number);
            return false;
        }
        // Plafond par PID : le dernier déclarant dans l'ordre de la PAT cède sa place (il existe
        // encore, ou le budget l'a déjà évincé).
        if capped {
            for pid in info.pids() {
                if let Ok(Some(victim)) = self.cap_victim(pid, key) {
                    self.evict(victim);
                }
            }
        }
        if let Some(old) = self.pmts.remove(&number) {
            self.declare(number, &old, false);
            self.declarations -= old.cost();
        }
        self.declare(number, &info, true);
        self.declarations += need;
        self.kept.insert(key);
        self.pmts.insert(number, info);
        true
    }

    /// Plafond de [`MAX_DECLARERS`] sur `pid` pour la PMT du programme `key` : `Ok(None)` s'il
    /// reste une place (ou si le programme le déclare déjà), `Ok(Some(k))` si le déclarant `k`,
    /// le dernier dans l'ordre de la PAT, doit céder la sienne, `Err` si tous les déclarants
    /// gardés sont placés avant `key`. Coût : O(1) sous le plafond, O([`MAX_DECLARERS`] × log)
    /// au plafond.
    fn cap_victim(&mut self, pid: u16, key: Key) -> Result<Option<Key>, ()> {
        let d = &self.declarers[usize::from(pid) % PIDS];
        if d.len() < MAX_DECLARERS || d.contains_key(&key.1) {
            return Ok(None);
        }
        let last = d
            .keys()
            .filter_map(|&n| self.effective(n).map(|(r, _)| (r, n)))
            .max();
        self.step(MAX_DECLARERS);
        match last {
            Some(k) if k > key => Ok(Some(k)),
            _ => Err(()),
        }
    }

    /// Évince la PMT gardée du programme `key` (budget ou plafond par PID), et le signale.
    fn evict(&mut self, key: Key) {
        self.kept.remove(&key);
        if let Some(evicted) = self.pmts.remove(&key.1) {
            self.declare(key.1, &evicted, false);
            self.declarations -= evicted.cost();
            self.report(key.1);
        }
    }

    /// Retient le premier programme dont la PMT est refusée ou évincée (signalé une fois).
    fn report(&mut self, number: u16) {
        if !self.refusal_reported {
            self.refusal_reported = true;
            self.refused = Some(number);
        }
    }
}

#[cfg(test)]
mod tests {
    use ma_ts::testutil::{descriptor, pat, pmt, section_of};
    use ma_ts::{AudioKind, crc32_mpeg2};

    use std::collections::BTreeSet;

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
        let distinct: BTreeSet<u16> = p.pmt_pids().map(|(_, pid)| pid).collect();
        assert_eq!(distinct.len(), 8_000);
        assert_eq!(p.take_pmt_pid_changes().len(), 8_000);
        assert_eq!(p.reference_program(), Some(1));
        // Une application de la version complète (ajouts, retraits, ré-indexation de chaque
        // programme) ; les 19 répétitions ne coûtent que leurs comparaisons.
        let built = p.work;
        assert_eq!(built, 3 * entries as u64);
        assert_eq!(p.program_of(0x30), Some(17));
    }

    #[test]
    fn changed_pat_section_costs_its_own_size() {
        use ma_ts::testutil::pat_section;
        let mut p = with_huge_pat();
        p.take_pmt_pid_changes();
        let built = p.work;
        // Section 7 (253 programmes) remplacée par un programme, puis alternée 1 000 fois entre
        // deux contenus d'un programme, à version constante.
        let a = section_of(&pat_section(1, 0, 7, 255, &[(60_000, 0x1F70)]));
        let b = section_of(&pat_section(1, 0, 7, 255, &[(60_001, 0x1F71)]));
        assert!(sec(&mut p, 0, &a));
        // Différence de la section : 2 × (253 + 1) entrées lues, 254 programmes ré-indexés.
        assert_eq!(p.work - built, 2 * 254 + 254);
        let first = p.work;
        for _ in 0..1_000 {
            assert!(sec(&mut p, 0, &b));
            assert!(sec(&mut p, 0, &a));
        }
        // Chaque bascule : 2 × 2 entrées lues, 2 programmes ré-indexés ; rien de la PAT entière.
        assert_eq!(p.work - first, 2_000 * 6);
        assert_eq!(p.program_of(0x1F70), Some(60_000));
        assert_eq!(p.program_of(0x1F71), None);
        // L'analyseur ne reçoit que les PID de PMT apparus ou disparus.
        let changes = p.take_pmt_pid_changes();
        assert_eq!(changes.len(), 1 + 2 * 2_000);
        assert!(
            changes
                .iter()
                .all(|&(pid, _)| pid == 0x1F70 || pid == 0x1F71)
        );
    }

    #[test]
    fn pmt_toggle_under_huge_pat_revisits_only_its_pids() {
        let mut p = with_huge_pat();
        let built = p.work;
        // Programme 1 (PID de PMT 0x20) : PMT v0 et v1 alternées, 5 flux chacune.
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
    fn pmt_accumulation_is_bounded_by_the_budget() {
        let mut p = with_huge_pat();
        let built = p.work;
        // Une PMT de 10 flux (11 déclarations) pour chacun des 64 768 programmes : gardées
        // jusqu'au budget, y compris celles qui partagent un PID de PMT.
        let mut kept = 0;
        for n in 1..=(256 * 253u16) {
            let pid = 0x20 + (n - 1) % 8_000;
            if sec(&mut p, pid, &pmt_of(n, 0, 0x1000 + (n % 4_000), 10)) {
                kept += 1;
            }
        }
        assert_eq!(kept, MAX_DECLARATIONS / 11);
        assert_eq!(p.pmts.len(), kept);
        assert_eq!(p.declarations, kept * 11);
        assert_eq!(p.work - built, kept as u64 * 11);
        let last = u16::try_from(kept).unwrap();
        assert!(p.program(last).is_some());
        assert!(p.program(last + 1).is_none());
    }

    #[test]
    fn pmt_pid_change_at_the_same_rank_keeps_the_program() {
        let mut p = Programs::new();
        assert!(sec(
            &mut p,
            0,
            &section_of(&pat(1, 0, &[(1, 0x1000), (2, 0x1001)]))
        ));
        assert!(sec(&mut p, 0x1000, &pmt_of(1, 0, 0x100, 2)));
        p.take_pmt_pid_changes();
        // Même version, même place, autre PID de PMT.
        assert!(sec(
            &mut p,
            0,
            &section_of(&pat(1, 0, &[(1, 0x1002), (2, 0x1001)]))
        ));
        assert_eq!(p.pmt_pids().collect::<Vec<_>>(), [(1, 0x1002), (2, 0x1001)]);
        assert_eq!(p.take_pmt_pid_changes(), [(0x1000, false), (0x1002, true)]);
        assert_eq!(p.program_of(0x1002), Some(1));
        assert_eq!(p.program_of(0x1000), None);
        // L'ancienne PMT est oubliée ; celle du nouveau PID est acceptée et cartographiée.
        assert!(p.program(1).is_none());
        assert_eq!(p.program_of(0x100), None);
        assert!(!sec(&mut p, 0x1000, &pmt_of(1, 0, 0x100, 2)));
        assert!(sec(&mut p, 0x1002, &pmt_of(1, 0, 0x100, 2)));
        assert_eq!(p.program_of(0x101), Some(1));
        assert_eq!(p.declarations, 3);
    }

    #[test]
    fn budget_follows_the_pat_order() {
        let mut p = with_huge_pat();
        // PMT de programmes placés en fin de PAT d'abord (dans l'ordre), jusqu'au refus. Leurs
        // flux sont répartis (au plus 21 déclarants par PID) : seul le budget global joue.
        let late = |n: u16| pmt_of(n, 0, 0x1000 + n % 4_000, 10);
        let first = 50_000u16;
        let mut n = first;
        while sec(&mut p, 0x20 + (n - 1) % 8_000, &late(n)) {
            n += 1;
        }
        let refused = n;
        let kept = usize::from(refused - first);
        assert_eq!(kept, MAX_DECLARATIONS / 11);
        assert_eq!(p.take_budget_refusal(), Some(refused));
        // Programme de référence : accepté, la PMT du programme placé en dernier est évincée.
        assert!(sec(&mut p, 0x20, &pmt_of(1, 0, 0x1F70, 10)));
        assert!(p.program(1).is_some());
        assert!(p.program(refused - 1).is_none());
        assert!(p.program(first).is_some());
        assert_eq!(p.program_of(0x1F70), Some(1));
        assert!(p.declarations <= MAX_DECLARATIONS);
        assert_eq!(p.pmts.len(), kept);
        // Un refus suivant n'est plus signalé.
        assert!(!sec(
            &mut p,
            0x20 + (refused - 2) % 8_000,
            &late(refused - 1)
        ));
        assert_eq!(p.take_budget_refusal(), None);
    }

    /// Section unique de 253 programmes (PMT 0x20 + n), PMT gardées de `streams` flux communs à
    /// un programme sur 9 (les programmes 1, 10, …, 253 déclarent 0x1000… : 29 déclarants, sous
    /// le plafond), puis 100 inversions de l'ordre de la section : (pas, déclarants lus).
    fn reorder_cost(streams: u16) -> (u64, u64) {
        let order: Vec<(u16, u16)> = (1..=253u16).map(|n| (n, 0x20 + n)).collect();
        let reversed: Vec<(u16, u16)> = order.iter().rev().copied().collect();
        let a = section_of(&pat(1, 0, &order));
        let b = section_of(&pat(1, 0, &reversed));
        let mut p = Programs::new();
        assert!(sec(&mut p, 0, &a));
        for n in 1..=253u16 {
            let first = 0x1000 + (n - 1) % 9 * 200;
            assert!(sec(&mut p, 0x20 + n, &pmt_of(n, 0, first, streams)));
        }
        assert_eq!(p.pmts.len(), 253);
        assert_eq!(p.program_of(0x1000), Some(1));
        let (work, reads) = (p.work, p.reads.get());
        for _ in 0..100 {
            assert!(sec(&mut p, 0, &b));
            assert_eq!(p.program_of(0x1000), Some(253));
            assert!(sec(&mut p, 0, &a));
            assert_eq!(p.program_of(0x1000), Some(1));
            // Lecture en cache : aucun déclarant relu.
            let r = p.reads.get();
            assert_eq!(p.program_of(0x1000), Some(1));
            assert_eq!(p.reads.get(), r);
        }
        // Aucune PMT renvoyée, aucune perdue.
        assert_eq!(p.pmts.len(), 253);
        assert_eq!(p.kept.len(), 253);
        (p.work - work, p.reads.get() - reads)
    }

    #[test]
    fn reordered_section_costs_its_size_whatever_the_pmts() {
        let (big, big_reads) = reorder_cost(200);
        let (small, small_reads) = reorder_cost(1);
        // Le coût d'une section réordonnée ne dépend pas de la taille des PMT gardées.
        assert_eq!(big, small);
        // Par bascule : 4 × 253 entrées de section lues, 252 programmes ré-indexés (celui du
        // milieu garde sa place). Avant correction : 20 513 600 pas avec des PMT de 200 flux.
        assert_eq!(big, 200 * (4 * 253 + 252));
        // Lecture : une résolution par bascule, les 29 déclarants du PID (bornés par le plafond).
        assert_eq!(big_reads, 200 * 29);
        assert_eq!(small_reads, big_reads);
    }

    #[test]
    fn hostile_read_is_bounded_by_the_declarers_cap() {
        let mut p = with_huge_pat();
        // 2 000 PMT sans flux, toutes à PCR_PID = 0x1000 (une déclaration chacune).
        for n in 1..=2_000u16 {
            sec(&mut p, 0x20 + (n - 1), &pmt_of(n, 0, 0x1000, 0));
        }
        // La PMT du programme de référence alterne entre deux versions (la carte change, le
        // cache est périmé), et chaque bascule est suivie d'une lecture du PID.
        let (v0, v1) = (pmt_of(1, 0, 0x1000, 0), pmt_of(1, 1, 0x1000, 0));
        let mut worst = 0;
        for _ in 0..100 {
            for v in [&v1, &v0] {
                assert!(sec(&mut p, 0x20, v));
                let before = p.reads.get();
                assert_eq!(p.program_of(0x1000), Some(1));
                worst = worst.max(p.reads.get() - before);
            }
        }
        // Au plus `MAX_DECLARERS` déclarants relus par lecture, cache périmé compris.
        assert!(worst <= MAX_DECLARERS as u64, "{worst} déclarants relus");
        assert_eq!(p.declarers[0x1000].len(), MAX_DECLARERS);
        assert_eq!(p.pmts.len(), MAX_DECLARERS);
    }

    #[test]
    fn declarers_cap_evicts_the_last_program_of_the_pat() {
        let count = u16::try_from(MAX_DECLARERS).unwrap() + 1;
        let order: Vec<(u16, u16)> = (1..=count).map(|n| (n, 0x20 + n)).collect();
        let mut p = Programs::new();
        assert!(sec(&mut p, 0, &section_of(&pat(1, 0, &order))));
        // Les programmes 2 à K + 1 déclarent le flux 0x1000 ; le premier de la PAT arrive après.
        for n in 2..=count {
            assert!(sec(&mut p, 0x20 + n, &pmt_of(n, 0, 0x1000, 1)));
        }
        assert_eq!(p.program_of(0x1000), Some(2));
        assert_eq!(p.take_budget_refusal(), None);
        assert!(sec(&mut p, 0x21, &pmt_of(1, 0, 0x1000, 1)));
        // Le premier est gardé, le dernier par rang est évincé, et l'éviction est signalée.
        assert!(p.program(1).is_some());
        assert_eq!(p.program_of(0x1000), Some(1));
        assert!(p.program(count).is_none());
        assert!(p.program(count - 1).is_some());
        assert_eq!(p.declarers[0x1000].len(), MAX_DECLARERS);
        assert_eq!(p.pmts.len(), MAX_DECLARERS);
        assert_eq!(p.kept.len(), MAX_DECLARERS);
        assert_eq!(p.declarations, 2 * MAX_DECLARERS);
        assert_eq!(p.take_budget_refusal(), Some(count));
        // Le dernier programme de la PAT n'a personne à évincer : sa PMT est refusée entière, et
        // ce refus (le signalement a déjà eu lieu) n'est plus signalé.
        assert!(!sec(&mut p, 0x20 + count, &pmt_of(count, 0, 0x1000, 1)));
        assert!(p.program(count).is_none());
        assert_eq!(p.declarers[0x1000].len(), MAX_DECLARERS);
        assert_eq!(p.take_budget_refusal(), None);
        // Un PID sous le plafond reste libre pour lui.
        assert!(sec(&mut p, 0x20 + count, &pmt_of(count, 0, 0x1100, 1)));
        assert_eq!(p.program_of(0x1100), Some(count));
    }

    #[test]
    fn programs_sharing_a_pmt_pid_keep_their_streams() {
        let mut p = Programs::new();
        assert!(sec(
            &mut p,
            0,
            &section_of(&pat(1, 0, &[(1, 0x1000), (2, 0x1000)]))
        ));
        assert_eq!(p.take_pmt_pid_changes(), [(0x1000, true)]);
        let p1 = pmt(1, 0, 0x100, &[], &[(0x1B, 0x100, &[]), (0x0F, 0x101, &[])]);
        let p2 = pmt(2, 0, 0x200, &[], &[(0x1B, 0x200, &[]), (0x0F, 0x201, &[])]);
        assert!(sec(&mut p, 0x1000, &section_of(&p1)));
        assert!(sec(&mut p, 0x1000, &section_of(&p2)));
        for (pid, prog) in [(0x100, 1), (0x101, 1), (0x200, 2), (0x201, 2), (0x1000, 1)] {
            assert_eq!(p.program_of(pid), Some(prog), "{pid:#x}");
        }
        assert_eq!(
            p.kind_of(0x201),
            Some(StreamKind::Audio(Some(AudioKind::Aac)))
        );
        assert_eq!(p.program(2).and_then(|i| i.pcr_pid), Some(0x200));
        // Nouvelle version où le programme 1 change de place : sa PMT est gardée (ré-indexée).
        assert!(sec(
            &mut p,
            0,
            &section_of(&pat(1, 1, &[(2, 0x1000), (1, 0x1000)]))
        ));
        assert_eq!(p.program_of(0x1000), Some(2));
        assert_eq!(p.program_of(0x100), Some(1));
        assert!(p.program(1).is_some());
        assert_eq!(p.declarations, 6);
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
