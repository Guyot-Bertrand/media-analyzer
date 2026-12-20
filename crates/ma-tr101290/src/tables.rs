//! Contrôles des tables : PAT (1.3), PMT (1.5), PID manquant (1.6), CRC (2.2) et CAT (2.6).
//!
//! **Intervalles** (1.3, 1.5, 1.6). Un compteur par PAT, par programme de la PAT en vigueur et
//! par PID déclaré par une PMT gardée (flux et PID de PCR, D7). Une occurrence par trou, au
//! premier créneau dont l'arrivée dépasse strictement `dernier + seuil`, avec `since_packet`
//! (paquet du dernier événement). Les échéances sont rangées dans un ensemble ordonné
//! ([`Deadlines`]) : un créneau ne lit que la plus proche (O(log)), un événement ne déplace que
//! la sienne (O(log)) ; aucun parcours des compteurs, quel que soit leur nombre. Le temps est
//! celui de l'arrivée ; un compteur créé avant la première arrivée part de celle-ci (armement
//! unique de tous les compteurs, une fois par analyse). Le compteur de la PAT existe dès la
//! première arrivée, même sans PAT.
//! - 1.3 : une section complète de `table_id` 0x00 sur le PID 0 remet le compteur à zéro, CRC bon
//!   ou non ;
//! - 1.5 : le compteur d'un programme part de la PAT qui l'annonce (ou qui change son PID de
//!   PMT) ; une section complète de `table_id` 0x02 du programme sur son PID de PMT le remet à
//!   zéro ;
//! - 1.6 : le compteur d'un PID part de la PMT qui le déclare ; tout paquet analysé du PID le remet
//!   à zéro, embrouillé ou non. Un PID qui n'est plus déclaré n'est plus surveillé. Par défaut
//!   seuls les ES vidéo et audio et les PID de PCR le sont (`pid_missing_all_streams`).
//!
//! Un paquet embrouillé n'est pas lu comme section (l'assembleur l'abandonne) : il ne remet aucun
//! compteur de table à zéro.
//!
//! **Contenu** : 1.3 (`table_id` ≠ 0x00 sur le PID 0, paquet du PID 0 embrouillé), 1.5 (paquet de
//! PMT embrouillé), 2.6 (`table_id` ≠ 0x01 sur le PID 1 ; premier paquet embrouillé de chaque PID
//! tant qu'aucune CAT valide n'a été vue, confirmé seulement si aucune CAT valide n'arrive dans
//! la seconde d'arrivée qui suit — [`CAT_GRACE`] — ou à la fin du flux ; l'occurrence garde sa
//! position d'origine), 2.2 (sections longues de la PAT, de la CAT, des PMT, de
//! la NIT, de la SDT, de la BAT et de l'EIT à CRC faux ; TOT à CRC faux ; la TDT et les tables
//! hors de cette liste ne sont pas contrôlées). Une occurrence de section est placée sur le
//! paquet où la section commence (C15).
//!
//! **Sans base de temps** (aucune arrivée) : 1.3 et 1.5 restent « non évaluables » sauf occurrence
//! de contenu, 1.6 est « non évaluable », et `tr-no-timebase` est donné une fois, à la fin.
//!
//! Mémoire bornée : tableaux de 8 192 par PID, un état par numéro de programme (65 536 au plus),
//! une échéance par compteur.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::time::Duration;

use ma_core::{Indicator, IndicatorState, Message, Param};
use ma_store::TrStateRow;
use ma_ts::{PacketHeader, Section};

use crate::analyzer::{Counts, Slot, TrOutput, place};
use crate::config::TrConfig;
use crate::continuity::PIDS;
use crate::messages::{
    CAT_MISSING, CAT_TABLE_ID, CRC, NO_TIMEBASE, PAT_INTERVAL, PAT_SCRAMBLED, PAT_TABLE_ID,
    PID_MISSING, PMT_INTERVAL, PMT_SCRAMBLED, info, occurrence,
};
use crate::programs::Programs;

const PAT_PID: u16 = 0x0000;
const CAT_PID: u16 = 0x0001;
const NULL_PID: u16 = 0x1FFF;
const TABLE_PAT: u8 = 0x00;
const TABLE_CAT: u8 = 0x01;
const TABLE_PMT: u8 = 0x02;
const TABLE_TOT: u8 = 0x73;

/// Délai d'arrivée accordé à une CAT après le premier paquet embrouillé d'un PID (2.6) : une
/// capture qui commence juste avant sa première CAT ne donne pas d'occurrence. Les CAT sont
/// émises bien plus souvent en pratique (ETSI TR 101 154 : au moins toutes les 10 s, usuellement
/// toutes les 100 à 500 ms).
pub(crate) const CAT_GRACE: Duration = Duration::from_secs(1);

/// Compteur d'intervalle : PAT, programme (numéro), PID.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Key {
    Pat,
    Pmt(u16),
    Pid(u16),
}

/// Dernier événement d'un compteur.
#[derive(Debug, Clone, Copy)]
struct Timer {
    /// Paquet du dernier événement (`since_packet`).
    since: u64,
    /// Arrivée du dernier événement ; `None` avant la première arrivée du flux.
    at: Option<i64>,
    /// Occurrence déjà donnée pour ce trou.
    fired: bool,
}

impl Timer {
    /// Échéance en file : armé et pas encore échu.
    fn queued(&self, limit: i64) -> Option<i64> {
        match self.at {
            Some(a) if !self.fired => Some(a.saturating_add(limit)),
            _ => None,
        }
    }
}

pub(crate) fn ticks(d: Duration) -> i64 {
    i64::try_from(d.as_nanos().saturating_mul(27) / 1_000).unwrap_or(i64::MAX)
}

pub(crate) fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

/// Échéances des compteurs d'intervalle, rangées par instant : un créneau ne lit que la plus
/// proche, un événement ne déplace que la sienne.
#[derive(Debug)]
pub(crate) struct Deadlines {
    /// Seuils (ticks) de la PAT, des PMT et des PID.
    limits: [i64; 3],
    queue: BTreeSet<(i64, Key)>,
    pat: Option<Timer>,
    pmt: HashMap<u16, Timer>,
    pid: Vec<Option<Timer>>,
    /// Dernière arrivée vue ; `None` tant qu'aucune.
    now: Option<i64>,
    /// Pas de travail : échéances lues, insérées ou retirées (borne de coût des tests).
    #[cfg(test)]
    pub(crate) steps: u64,
}

impl Deadlines {
    /// Compteurs par PID seuls ([`Key::Pid`]), de seuil `limit` (2.3a, 2.5).
    pub(crate) fn per_pid(limit: Duration) -> Deadlines {
        Deadlines::new(limit, limit, limit)
    }

    pub(crate) fn new(pat: Duration, pmt: Duration, pid: Duration) -> Deadlines {
        Deadlines {
            limits: [ticks(pat), ticks(pmt), ticks(pid)],
            queue: BTreeSet::new(),
            pat: None,
            pmt: HashMap::new(),
            pid: vec![None; PIDS],
            now: None,
            #[cfg(test)]
            steps: 0,
        }
    }

    #[cfg(test)]
    fn step(&mut self) {
        self.steps += 1;
    }

    #[cfg(not(test))]
    #[allow(clippy::unused_self, reason = "compteur de pas des seuls tests")]
    fn step(&mut self) {}

    fn limit(&self, k: Key) -> i64 {
        match k {
            Key::Pat => self.limits[0],
            Key::Pmt(_) => self.limits[1],
            Key::Pid(_) => self.limits[2],
        }
    }

    fn get(&self, k: Key) -> Option<Timer> {
        match k {
            Key::Pat => self.pat,
            Key::Pmt(n) => self.pmt.get(&n).copied(),
            Key::Pid(p) => self.pid[usize::from(p) % PIDS],
        }
    }

    fn set(&mut self, k: Key, t: Option<Timer>) {
        match k {
            Key::Pat => self.pat = t,
            Key::Pmt(n) => {
                if let Some(t) = t {
                    self.pmt.insert(n, t);
                } else {
                    self.pmt.remove(&n);
                }
            }
            Key::Pid(p) => self.pid[usize::from(p) % PIDS] = t,
        }
    }

    pub(crate) fn has(&self, k: Key) -> bool {
        self.get(k).is_some()
    }

    /// Retire l'échéance en file du compteur `k`.
    fn dequeue(&mut self, k: Key) {
        let limit = self.limit(k);
        if let Some(d) = self.get(k).and_then(|t| t.queued(limit)) {
            self.step();
            self.queue.remove(&(d, k));
        }
    }

    /// Crée ou remet à zéro le compteur `k` au paquet `packet` d'arrivée `arrival`.
    pub(crate) fn start(&mut self, k: Key, packet: u64, arrival: Option<i64>) {
        self.dequeue(k);
        let t = Timer {
            since: packet,
            // Après la première arrivée, un créneau sans arrivée garde la dernière connue.
            at: arrival.or(self.now),
            fired: false,
        };
        if let Some(d) = t.queued(self.limit(k)) {
            self.step();
            self.queue.insert((d, k));
        }
        self.set(k, Some(t));
    }

    /// Remet à zéro le compteur `k` s'il existe.
    pub(crate) fn reset(&mut self, k: Key, packet: u64, arrival: Option<i64>) {
        if self.has(k) {
            self.start(k, packet, arrival);
        }
    }

    /// Supprime le compteur `k`.
    pub(crate) fn stop(&mut self, k: Key) {
        self.dequeue(k);
        self.set(k, None);
    }

    /// Instant `arrival` d'un créneau : arme les compteurs à la première arrivée (une fois), puis
    /// ajoute à `fired` les compteurs échus (strictement dépassés), avec leur `since`. Vrai à la
    /// première arrivée.
    pub(crate) fn tick(&mut self, arrival: Option<i64>, fired: &mut Vec<(Key, u64)>) -> bool {
        let Some(now) = arrival else {
            return false;
        };
        let first = self.now.is_none();
        self.now = Some(now);
        if first {
            self.arm(now);
        }
        self.step();
        while let Some(&(d, k)) = self.queue.first() {
            if now <= d {
                break;
            }
            self.step();
            self.queue.pop_first();
            if let Some(mut t) = self.get(k) {
                t.fired = true;
                fired.push((k, t.since));
                self.set(k, Some(t));
            }
        }
        first
    }

    /// Première arrivée : les compteurs créés avant partent d'elle. Une seule fois par analyse.
    fn arm(&mut self, now: i64) {
        let mut keys: Vec<Key> = Vec::new();
        if self.pat.is_some() {
            keys.push(Key::Pat);
        }
        keys.extend(self.pmt.keys().map(|&n| Key::Pmt(n)));
        keys.extend(
            self.pid
                .iter()
                .zip(0u16..)
                .filter(|(t, _)| t.is_some())
                .map(|(_, p)| Key::Pid(p)),
        );
        for k in keys {
            if let Some(mut t) = self.get(k) {
                t.at = Some(now);
                self.set(k, Some(t));
                if let Some(d) = t.queued(self.limit(k)) {
                    self.queue.insert((d, k));
                }
            }
        }
    }
}

/// Programme de la PAT suivi par 1.5 : PID de PMT (le dernier annoncé), contrôles.
#[derive(Debug, Clone, Copy)]
struct ProgramState {
    pmt_pid: u16,
    counts: Counts,
}

/// État des contrôles de tables d'une analyse.
#[allow(
    clippy::struct_excessive_bools,
    reason = "un drapeau par indicateur actif, et des états une fois vus"
)]
pub(crate) struct Tables {
    pat_on: bool,
    pmt_on: bool,
    pid_on: bool,
    crc_on: bool,
    cat_on: bool,
    /// Un indicateur lié à l'horloge d'arrivée est actif (1.3, 1.5, 1.6, 2.3a, 2.4, 2.5).
    timed_on: bool,
    limits_ms: [u64; 3],
    deadlines: Deadlines,
    pat: Counts,
    programs: HashMap<u16, ProgramState>,
    /// 1.6 par PID : contrôles, surveillé maintenant, surveillé un jour.
    pid: Vec<Counts>,
    watched: Vec<bool>,
    ever_watched: Vec<bool>,
    /// 2.2 par PID de table.
    crc: Vec<Counts>,
    cat: Counts,
    cat_seen: bool,
    scrambled_seen: Vec<bool>,
    /// Candidates 2.6 (premier paquet embrouillé d'un PID sans CAT valide vue), dans l'ordre des
    /// échéances : (échéance d'arrivée, `None` avant la première arrivée ; occurrence placée à sa
    /// position d'origine). Une par PID au plus.
    cat_pending: VecDeque<(Option<i64>, Message)>,
    /// Une arrivée a été vue.
    timebase: bool,
    no_timebase_reported: bool,
    /// `finish` reçu : sans base de temps, un indicateur à intervalle sans occurrence est
    /// « non évaluable », même sans aucun contrôle (flux sans PAT ni PCR).
    finished: bool,
    fired: Vec<(Key, u64)>,
}

impl Tables {
    pub(crate) fn new(cfg: &TrConfig) -> Tables {
        Tables {
            pat_on: cfg.is_enabled(Indicator::Pat),
            pmt_on: cfg.is_enabled(Indicator::Pmt),
            pid_on: cfg.is_enabled(Indicator::PidMissing),
            crc_on: cfg.is_enabled(Indicator::Crc),
            cat_on: cfg.is_enabled(Indicator::Cat),
            timed_on: [
                Indicator::Pat,
                Indicator::Pmt,
                Indicator::PidMissing,
                Indicator::PcrRepetition,
                Indicator::PcrAccuracy,
                Indicator::Pts,
            ]
            .iter()
            .any(|&i| cfg.is_enabled(i)),
            limits_ms: [
                millis(cfg.pat_interval),
                millis(cfg.pmt_interval),
                millis(cfg.pid_missing),
            ],
            deadlines: Deadlines::new(cfg.pat_interval, cfg.pmt_interval, cfg.pid_missing),
            pat: Counts::default(),
            programs: HashMap::new(),
            pid: vec![Counts::default(); PIDS],
            watched: vec![false; PIDS],
            ever_watched: vec![false; PIDS],
            crc: vec![Counts::default(); PIDS],
            cat: Counts::default(),
            cat_seen: false,
            scrambled_seen: vec![false; PIDS],
            cat_pending: VecDeque::new(),
            timebase: false,
            no_timebase_reported: false,
            finished: false,
            fired: Vec::new(),
        }
    }

    #[cfg(test)]
    pub(crate) fn steps(&self) -> u64 {
        self.deadlines.steps
    }

    fn emit(out: &mut Vec<TrOutput>, indicator: Indicator, message: Message) {
        out.push(TrOutput::Occurrence { indicator, message });
    }

    /// Échéances d'un créneau (analysé ou non) : occurrences 1.3, 1.5 et 1.6 des trous, et
    /// candidates 2.6 échues.
    pub(crate) fn tick(&mut self, slot: Slot, programs: &Programs, out: &mut Vec<TrOutput>) {
        let Some(now) = slot.arrival else {
            return;
        };
        if !self.timebase {
            // Première arrivée : les candidates 2.6 nées avant partent d'elle (toutes en tête).
            let due = now.saturating_add(ticks(CAT_GRACE));
            for c in self.cat_pending.iter_mut().filter(|c| c.0.is_none()) {
                c.0 = Some(due);
            }
        }
        self.timebase = true;
        self.settle_cat(Some(now), out);
        let mut fired = std::mem::take(&mut self.fired);
        fired.clear();
        if self.deadlines.tick(slot.arrival, &mut fired)
            && self.pat_on
            && !self.deadlines.has(Key::Pat)
        {
            // Aucune PAT avant la première arrivée : le compteur part de ce créneau.
            self.deadlines.start(Key::Pat, slot.index, slot.arrival);
        }
        for &(k, since) in &fired {
            let since = Param::UInt(since);
            match k {
                Key::Pat => {
                    self.pat.errors += 1;
                    let m = occurrence(&PAT_INTERVAL, Indicator::Pat)
                        .estimated()
                        .param("limit_ms", Param::UInt(self.limits_ms[0]))
                        .param("since_packet", since);
                    Self::emit(out, Indicator::Pat, place(programs, m, slot, Some(PAT_PID)));
                }
                Key::Pmt(n) => {
                    let Some(st) = self.programs.get_mut(&n) else {
                        continue;
                    };
                    st.counts.errors += 1;
                    let m = occurrence(&PMT_INTERVAL, Indicator::Pmt)
                        .estimated()
                        .param("program", Param::UInt(u64::from(n)))
                        .param("limit_ms", Param::UInt(self.limits_ms[1]))
                        .param("since_packet", since);
                    let m = place(programs, m, slot, Some(st.pmt_pid)).program(n);
                    Self::emit(out, Indicator::Pmt, m);
                }
                Key::Pid(p) => {
                    self.pid[usize::from(p) % PIDS].errors += 1;
                    let m = occurrence(&PID_MISSING, Indicator::PidMissing)
                        .estimated()
                        .param("limit_ms", Param::UInt(self.limits_ms[2]))
                        .param("since_packet", since);
                    Self::emit(
                        out,
                        Indicator::PidMissing,
                        place(programs, m, slot, Some(p)),
                    );
                }
            }
        }
        self.fired = fired;
    }

    /// Paquet analysé (hors PID nul) : embrouillage (1.3, 1.5, 2.6) et présence (1.6).
    pub(crate) fn packet(
        &mut self,
        slot: Slot,
        header: PacketHeader,
        programs: &Programs,
        out: &mut Vec<TrOutput>,
    ) {
        let pid = header.pid;
        if pid == NULL_PID {
            return;
        }
        let at = usize::from(pid) % PIDS;
        let scrambled = header.scrambling != 0;
        let scrambling = Param::UInt(u64::from(header.scrambling));
        if self.cat_on {
            self.cat.checks += 1;
            if scrambled && !self.cat_seen && !self.scrambled_seen[at] {
                // Candidate : donnée si aucune CAT valide n'arrive dans `CAT_GRACE`.
                self.scrambled_seen[at] = true;
                let m = place(
                    programs,
                    occurrence(&CAT_MISSING, Indicator::Cat),
                    slot,
                    Some(pid),
                );
                let due = slot
                    .arrival
                    .or(self.deadlines.now)
                    .map(|a| a.saturating_add(ticks(CAT_GRACE)));
                self.cat_pending.push_back((due, m));
            }
        }
        if self.pat_on && pid == PAT_PID {
            self.pat.checks += 1;
            if scrambled {
                self.pat.errors += 1;
                let m = occurrence(&PAT_SCRAMBLED, Indicator::Pat).param("scrambling", scrambling);
                Self::emit(out, Indicator::Pat, place(programs, m, slot, Some(pid)));
            }
        } else if self.pmt_on
            && let Some(n) = programs.pmt_program(pid)
        {
            let st = self.programs.entry(n).or_insert(ProgramState {
                pmt_pid: pid,
                counts: Counts::default(),
            });
            st.counts.checks += 1;
            if scrambled {
                st.counts.errors += 1;
                let m = occurrence(&PMT_SCRAMBLED, Indicator::Pmt)
                    .param("program", Param::UInt(u64::from(n)))
                    .param("scrambling", scrambling);
                let m = place(programs, m, slot, Some(pid)).program(n);
                Self::emit(out, Indicator::Pmt, m);
            }
        }
        if self.pid_on && self.watched[at] {
            self.pid[at].checks += 1;
            self.deadlines
                .reset(Key::Pid(pid), slot.index, slot.arrival);
        }
    }

    /// Section complète du PID `pid`, reçue au créneau `slot`, avant son effet sur la carte des
    /// programmes : `table_id` (1.3, 2.6), CRC (2.2), compteurs de la PAT et des PMT.
    /// `start_arrival` : arrivée du paquet où la section commence (mémorisée par l'analyseur pour
    /// une section sur plusieurs paquets).
    pub(crate) fn section(
        &mut self,
        pid: u16,
        s: &Section,
        slot: Slot,
        start_arrival: Option<i64>,
        programs: &Programs,
        out: &mut Vec<TrOutput>,
    ) {
        // Occurrence au paquet où la section commence (C15), avec l'arrivée de ce paquet.
        let start = Slot {
            offset: s.offset,
            index: s.packet,
            arrival: start_arrival,
        };
        let table_id = || Param::UInt(u64::from(s.table_id));
        match pid {
            PAT_PID if self.pat_on => {
                self.pat.checks += 1;
                if s.table_id == TABLE_PAT {
                    self.deadlines.start(Key::Pat, slot.index, slot.arrival);
                } else {
                    self.pat.errors += 1;
                    let m = occurrence(&PAT_TABLE_ID, Indicator::Pat).param("table_id", table_id());
                    Self::emit(out, Indicator::Pat, place(programs, m, start, Some(pid)));
                }
            }
            CAT_PID if self.cat_on => {
                self.cat.checks += 1;
                if s.table_id != TABLE_CAT {
                    self.cat.errors += 1;
                    let m = occurrence(&CAT_TABLE_ID, Indicator::Cat).param("table_id", table_id());
                    Self::emit(out, Indicator::Cat, place(programs, m, start, Some(pid)));
                } else if s.head[1] & 0x80 != 0 && s.crc_ok {
                    self.cat_seen = true;
                    // CAT arrivée à temps : les candidates en attente tombent.
                    self.cat_pending.clear();
                }
            }
            _ => {}
        }
        if self.pmt_on && s.table_id == TABLE_PMT {
            let n = s.table_id_ext;
            if programs.pmt_pid_of(n) == Some(pid)
                && let Some(st) = self.programs.get_mut(&n)
            {
                st.counts.checks += 1;
                self.deadlines.reset(Key::Pmt(n), slot.index, slot.arrival);
            }
        }
        if self.crc_on
            && let Some(table) = table_name(pid, s.table_id, programs)
        {
            let c = &mut self.crc[usize::from(pid) % PIDS];
            c.checks += 1;
            let long = s.head[1] & 0x80 != 0;
            let bad = if long {
                !s.crc_ok
            } else {
                s.table_id == TABLE_TOT && !s.short_crc_ok()
            };
            if bad {
                c.errors += 1;
                let m = occurrence(&CRC, Indicator::Crc)
                    .param("table", Param::Text(table.to_string()))
                    .param("table_id", table_id());
                Self::emit(out, Indicator::Crc, place(programs, m, start, Some(pid)));
            }
        }
    }

    /// Candidates 2.6 échues à l'arrivée `now` (strictement dépassées), ou toutes (`None`, fin du
    /// flux) : occurrences, à leur position d'origine.
    fn settle_cat(&mut self, now: Option<i64>, out: &mut Vec<TrOutput>) {
        while let Some((due, _)) = self.cat_pending.front() {
            if let (Some(now), Some(d)) = (now, due)
                && now <= *d
            {
                break;
            }
            if let Some((due, m)) = self.cat_pending.pop_front() {
                self.cat.errors += 1;
                // Confirmée faute de CAT dans la seconde d'arrivée qui suit : estimée. Sans aucune
                // base de temps (`due` vide), confirmée à la fin sans heure lue : pas de marque.
                let m = if due.is_some() { m.estimated() } else { m };
                Self::emit(out, Indicator::Cat, m);
            }
        }
    }

    /// Le programme `n` entre dans la PAT ou change de PID de PMT (`Some`), ou la quitte
    /// (`None`) : son compteur 1.5 part du créneau de la PAT, ou s'arrête.
    pub(crate) fn program_changed(&mut self, n: u16, pmt_pid: Option<u16>, slot: Slot) {
        if !self.pmt_on {
            return;
        }
        match pmt_pid {
            Some(p) => {
                self.programs
                    .entry(n)
                    .and_modify(|st| st.pmt_pid = p)
                    .or_insert(ProgramState {
                        pmt_pid: p,
                        counts: Counts::default(),
                    });
                self.deadlines.start(Key::Pmt(n), slot.index, slot.arrival);
            }
            None => self.deadlines.stop(Key::Pmt(n)),
        }
    }

    /// `pid` est (ou n'est plus) à surveiller (déclaré par une PMT gardée et retenu par le réglage
    /// `pid_missing_all_streams`, sinon vidéo, audio ou PCR) : surveillé par 1.6 à partir du
    /// créneau de cette PMT, ou plus du tout.
    pub(crate) fn declared(&mut self, pid: u16, declared: bool, slot: Slot) {
        if !self.pid_on || pid == NULL_PID {
            return;
        }
        let at = usize::from(pid) % PIDS;
        if self.watched[at] == declared {
            return;
        }
        self.watched[at] = declared;
        if declared {
            self.ever_watched[at] = true;
            self.deadlines
                .start(Key::Pid(pid), slot.index, slot.arrival);
        } else {
            self.deadlines.stop(Key::Pid(pid));
        }
    }

    /// Fin du flux : `tr-no-timebase` si un indicateur lié à l'horloge d'arrivée est actif
    /// (1.3, 1.5, 1.6, 2.3a, 2.4, 2.5) et qu'aucune arrivée n'a été vue (une fois).
    pub(crate) fn finish(&mut self, out: &mut Vec<TrOutput>) {
        self.finished = true;
        // Fin du flux sans CAT : les candidates restantes sont confirmées.
        self.settle_cat(None, out);
        if !self.timebase && !self.no_timebase_reported && self.timed_on {
            self.no_timebase_reported = true;
            out.push(TrOutput::Info(info(&NO_TIMEBASE)));
        }
    }

    /// État d'un indicateur à intervalle : sans base de temps, « non évaluable » sauf
    /// occurrence (ou « en attente » sans aucun contrôle, jusqu'à la fin du flux).
    fn timed_state(&self, c: Counts, indicator: Indicator) -> IndicatorState {
        if !self.timebase && c.errors == 0 && (c.checks > 0 || self.finished) {
            IndicatorState::NotEvaluable
        } else {
            c.state(indicator)
        }
    }

    /// Lignes d'état : 1.3 sur le PID 0, 1.5 par programme, 1.6 par PID surveillé, 2.2 par PID
    /// de table, 2.6 sur le PID 1. Un indicateur désactivé a une seule ligne `Disabled`.
    pub(crate) fn rows(&self, programs: &Programs, v: &mut Vec<TrStateRow>) {
        let row = |indicator, pid: u16, program: Option<u16>, state, checks| TrStateRow {
            indicator,
            pid: Some(pid),
            program,
            state,
            checks,
            mean_bps: None,
        };
        let disabled = |indicator| TrStateRow {
            indicator,
            pid: None,
            program: None,
            state: IndicatorState::Disabled,
            checks: 0,
            mean_bps: None,
        };
        // 1.3 a sa ligne dès le départ (`Pending` avant la 1re PAT) : sa clé ne change jamais.
        let i = Indicator::Pat;
        if self.pat_on {
            v.push(row(
                i,
                PAT_PID,
                None,
                self.timed_state(self.pat, i),
                self.pat.checks,
            ));
        } else {
            v.push(disabled(i));
        }
        let i = Indicator::Pmt;
        if self.pmt_on {
            let mut ps: Vec<(&u16, &ProgramState)> = self.programs.iter().collect();
            ps.sort_by_key(|(n, _)| **n);
            v.extend(ps.into_iter().map(|(&n, st)| {
                row(
                    i,
                    st.pmt_pid,
                    Some(n),
                    self.timed_state(st.counts, i),
                    st.counts.checks,
                )
            }));
        } else {
            v.push(disabled(i));
        }
        let i = Indicator::PidMissing;
        if self.pid_on {
            v.extend(
                self.ever_watched
                    .iter()
                    .zip(0u16..)
                    .filter(|(w, _)| **w)
                    .map(|(_, p)| {
                        let c = self.pid[usize::from(p)];
                        let state = if self.timebase {
                            c.state(i)
                        } else {
                            IndicatorState::NotEvaluable
                        };
                        row(i, p, programs.program_of(p), state, c.checks)
                    }),
            );
        } else {
            v.push(disabled(i));
        }
        let i = Indicator::Crc;
        if self.crc_on {
            v.extend(
                self.crc
                    .iter()
                    .zip(0u16..)
                    .filter(|(c, _)| c.checks > 0)
                    .map(|(c, p)| row(i, p, programs.program_of(p), c.state(i), c.checks)),
            );
        } else {
            v.push(disabled(i));
        }
        let i = Indicator::Cat;
        if !self.cat_on {
            v.push(disabled(i));
        } else if self.cat.checks > 0 {
            v.push(row(i, CAT_PID, None, self.cat.state(i), self.cat.checks));
        }
    }
}

/// Nom normatif de la table contrôlée par 2.2, ou `None` si la section n'est pas contrôlée.
fn table_name(pid: u16, table_id: u8, programs: &Programs) -> Option<&'static str> {
    match (pid, table_id) {
        (0x0000, 0x00) => Some("PAT"),
        (0x0001, 0x01) => Some("CAT"),
        (0x0010, 0x40 | 0x41) => Some("NIT"),
        (0x0011, 0x42 | 0x46) => Some("SDT"),
        (0x0011, 0x4A) => Some("BAT"),
        (0x0012, 0x4E..=0x6F) => Some("EIT"),
        (0x0014, TABLE_TOT) => Some("TOT"),
        (0x0000 | 0x0001 | 0x0010 | 0x0011 | 0x0012 | 0x0014, _) => None,
        (p, TABLE_PMT) if programs.is_pmt_pid(p) => Some("PMT"),
        _ => None,
    }
}

#[cfg(test)]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::assert_is_empty,
    clippy::many_single_char_names
)]
mod tests {
    use std::time::Duration;

    use ma_core::{ArrivalSource, Indicator, IndicatorState, Message, Param, Severity, VecSink};
    use ma_io::testing::MemSource;
    use ma_ts::{ArrivalClock, PacketFormat, PacketScanner, ScanEvent, crc32_mpeg2};

    use crate::testmux::{SynthKind, SynthProgram, SynthSi, SynthStream};
    use crate::{SynthMux, TrAnalyzer, TrConfig, TrOutput};

    const NULL: u16 = 0x1FFF;
    /// 500 ms et 5 s en ticks de 27 MHz.
    const MS500: i64 = 13_500_000;
    const S5: i64 = 135_000_000;

    fn run(p: &[[u8; 188]], cfg: TrConfig) -> (Vec<TrOutput>, TrAnalyzer) {
        let bytes: Vec<u8> = p.iter().flatten().copied().collect();
        let src = MemSource::new(bytes);
        let mut sink = VecSink::default();
        let mut sc = PacketScanner::new(&src, PacketFormat::Ts188, 0, None);
        let mut clock = ArrivalClock::new();
        let mut a = TrAnalyzer::new(cfg, PacketFormat::Ts188);
        let mut out = Vec::new();
        while let Some(ev) = sc.next_event(&mut sink).expect("source en mémoire") {
            let at = match &ev {
                ScanEvent::Packet(p) => {
                    if let Some(af) = p.packet.adaptation
                        && let Some(pcr) = af.pcr
                    {
                        clock.see(p.packet.header.pid, p.offset, pcr, af.discontinuity);
                    }
                    p.offset
                }
                ScanEvent::BadSync { offset, .. } | ScanEvent::BadAdaptation { offset, .. } => {
                    *offset
                }
                ScanEvent::Resync { lost, .. } => *lost,
            };
            a.reference_time(clock.reference_time());
            a.event(&ev, clock.arrival(at), &mut out);
        }
        a.finish(&mut out);
        (out, a)
    }

    fn pid(p: &[u8; 188]) -> u16 {
        u16::from(p[1] & 0x1F) << 8 | u16::from(p[2])
    }

    fn of_pid(p: &[[u8; 188]], want: u16) -> Vec<usize> {
        (0..p.len()).filter(|&i| pid(&p[i]) == want).collect()
    }

    /// (début, longueur) de la section qui commence dans un paquet à PUSI.
    fn section_at(p: &[u8; 188]) -> (usize, usize) {
        let mut s = 4;
        if p[3] & 0x20 != 0 {
            s += 1 + usize::from(p[4]);
        }
        let start = s + 1 + usize::from(p[s]);
        let len = 3 + (usize::from(p[start + 1] & 0x0F) << 8 | usize::from(p[start + 2]));
        (start, len)
    }

    /// Paquets du PID qui commencent une section de `table_id`.
    fn sections_of(p: &[[u8; 188]], want: u16, table_id: u8) -> Vec<usize> {
        of_pid(p, want)
            .into_iter()
            .filter(|&i| p[i][1] & 0x40 != 0 && p[i][section_at(&p[i]).0] == table_id)
            .collect()
    }

    /// CRC (4 derniers octets de la section) faussé.
    fn break_crc(p: &mut [u8; 188]) {
        let (s, len) = section_at(p);
        p[s + len - 1] ^= 0x5A;
    }

    /// `table_id` réécrit, CRC recalculé (section longue).
    fn set_table_id(p: &mut [u8; 188], table_id: u8) {
        let (s, len) = section_at(p);
        p[s] = table_id;
        let crc = crc32_mpeg2(&p[s..s + len - 4]);
        p[s + len - 4..s + len].copy_from_slice(&crc.to_be_bytes());
    }

    fn scramble(p: &mut [u8; 188]) {
        p[3] = (p[3] & 0x3F) | 0x80;
    }

    /// Paquets du PID dont l'arrivée tombe dans `[from, to)` secondes remplacés par des nuls.
    fn cut(m: &SynthMux, p: &mut [[u8; 188]], want: u16, from: f64, to: f64) {
        let (a, b) = ((from * 27e6) as i64, (to * 27e6) as i64);
        for i in of_pid(p, want) {
            let t = m.arrival(i as u64);
            if (a..b).contains(&t) {
                p[i] = ma_ts::testutil::packet(NULL, false, 0, None, &[]);
            }
        }
    }

    /// Dernier paquet du PID avant l'arrivée `before` (s).
    fn last_before(m: &SynthMux, p: &[[u8; 188]], want: u16, before: f64) -> u64 {
        let b = (before * 27e6) as i64;
        of_pid(p, want)
            .into_iter()
            .filter(|&i| m.arrival(i as u64) < b)
            .max()
            .expect("paquet avant la coupure") as u64
    }

    /// Premier paquet dont l'arrivée dépasse celle de `since` de plus de `limit` ticks.
    fn first_after(m: &SynthMux, since: u64, limit: i64) -> u64 {
        let deadline = m.arrival(since) + limit;
        (since..m.packet_count())
            .find(|&i| m.arrival(i) > deadline)
            .expect("échéance dans le flux")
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

    fn param(m: &Message, name: &str) -> Option<Param> {
        m.params
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| v.clone())
    }

    fn uint(m: &Message, name: &str) -> u64 {
        match param(m, name) {
            Some(Param::UInt(v)) => v,
            other => panic!("{name} : {other:?} dans {m:?}"),
        }
    }

    fn text(m: &Message, name: &str) -> String {
        match param(m, name) {
            Some(Param::Text(v)) => v,
            other => panic!("{name} : {other:?} dans {m:?}"),
        }
    }

    fn state(a: &TrAnalyzer, ind: Indicator, pid: u16) -> Option<IndicatorState> {
        a.states()
            .into_iter()
            .find(|r| r.indicator == ind && r.pid == Some(pid))
            .map(|r| r.state)
    }

    /// Les cinq indicateurs des tables.
    const TABLES: [Indicator; 5] = [
        Indicator::Pat,
        Indicator::Pmt,
        Indicator::PidMissing,
        Indicator::Crc,
        Indicator::Cat,
    ];

    fn assert_no_table_error(out: &[TrOutput]) {
        for i in TABLES {
            assert_none(out, i);
        }
    }

    /// Multiplex à 1 Mb/s, programme 1 (PMT 0x1000, vidéo 0x100 à PCR, audio 0x101).
    fn slow(seconds: f64) -> SynthMux {
        SynthMux::builder()
            .muxrate(1_000_000)
            .seconds(seconds)
            .build()
    }

    // ---------------------------------------------------------------------------------------
    // 1.3 PAT
    // ---------------------------------------------------------------------------------------

    #[ma_trace::covers("TS.TR1.PAT.01", "RPT.ARRIVAL.01")]
    #[test]
    fn pat_missing_one_second_is_one_interval_error() {
        let m = SynthMux::new(4_000_000, 4.0);
        let mut p = m.packets();
        let last = last_before(&m, &p, 0, 1.0);
        cut(&m, &mut p, 0, 1.0, 2.0);
        let (out, a) = run(&p, TrConfig::default());
        let pat = occ(&out, Indicator::Pat);
        assert_eq!(pat.len(), 1, "{pat:?}");
        let o = pat[0];
        assert_eq!(o.id, "tr-pat-interval");
        assert_eq!(o.pid, Some(0));
        assert_eq!(o.packet, Some(first_after(&m, last, MS500)));
        assert_eq!(uint(o, "since_packet"), last);
        assert_eq!(uint(o, "limit_ms"), 500);
        assert_eq!((o.severity, o.sub_family), (Severity::Error, "p1"));
        assert!(o.arrival.is_some());
        assert_eq!(o.arrival_source, Some(ArrivalSource::Estimated));
        assert_eq!(state(&a, Indicator::Pat, 0), Some(IndicatorState::Error));
    }

    #[ma_trace::covers("TS.TR1.PAT.01")]
    #[test]
    fn pat_every_400ms_is_fine() {
        let m = SynthMux::builder()
            .seconds(4.0)
            .psi_period(Duration::from_millis(400))
            .build();
        let (out, a) = run(&m.packets(), TrConfig::default());
        assert_no_table_error(&out);
        assert_eq!(state(&a, Indicator::Pat, 0), Some(IndicatorState::Correct));
        assert_eq!(
            state(&a, Indicator::Pmt, 0x1000),
            Some(IndicatorState::Correct)
        );
        // 450 ms : toujours sous la limite ; 600 ms : une occurrence par trou.
        let m = SynthMux::builder()
            .seconds(4.0)
            .psi_period(Duration::from_millis(600))
            .build();
        let (out, _) = run(&m.packets(), TrConfig::default());
        let pat = occ(&out, Indicator::Pat);
        assert!(pat.len() >= 5, "{pat:?}");
        assert!(pat.iter().all(|o| o.id == "tr-pat-interval"));
    }

    #[ma_trace::covers("TS.TR1.PAT.01", "RPT.ARRIVAL.01")]
    #[test]
    fn pat_table_id_02_is_an_error() {
        let m = SynthMux::new(4_000_000, 2.0);
        let mut p = m.packets();
        let k = sections_of(&p, 0, 0x00)[5];
        set_table_id(&mut p[k], 0x02);
        let (out, _) = run(&p, TrConfig::default());
        let pat = occ(&out, Indicator::Pat);
        assert_eq!(pat.len(), 1, "{pat:?}");
        assert_eq!(pat[0].id, "tr-pat-table-id");
        assert_eq!(pat[0].packet, Some(k as u64));
        assert_eq!(pat[0].offset, Some(k as u64 * 188));
        assert_eq!(pat[0].pid, Some(0));
        assert_eq!(uint(pat[0], "table_id"), 2);
        // Contenu de table : sans heure d'arrivée.
        assert_eq!(pat[0].arrival_source, None);
        // CRC recalculé : pas de 2.2.
        assert_none(&out, Indicator::Crc);
    }

    #[ma_trace::covers("TS.TR1.PAT.01")]
    #[test]
    fn scrambled_pat_packet_is_an_error() {
        let m = SynthMux::builder()
            .seconds(2.0)
            .si(SynthSi {
                cat: true,
                ..SynthSi::default()
            })
            .build();
        let mut p = m.packets();
        let k = of_pid(&p, 0)[5];
        scramble(&mut p[k]);
        let (out, a) = run(&p, TrConfig::default());
        let pat = occ(&out, Indicator::Pat);
        assert_eq!(pat.len(), 1, "{pat:?}");
        assert_eq!(pat[0].id, "tr-pat-scrambled");
        assert_eq!(pat[0].packet, Some(k as u64));
        assert_eq!(uint(pat[0], "scrambling"), 2);
        // Une CAT valide a été vue : pas de 2.6.
        assert_none(&out, Indicator::Cat);
        assert_eq!(state(&a, Indicator::Pat, 0), Some(IndicatorState::Error));
    }

    // ---------------------------------------------------------------------------------------
    // 1.5 PMT
    // ---------------------------------------------------------------------------------------

    fn two_programs(seconds: f64) -> SynthMux {
        SynthMux::builder()
            .seconds(seconds)
            .program(SynthProgram::standard(1, 0x1000, 0x100, 0x101, 1_000_000))
            .program(SynthProgram::standard(2, 0x1001, 0x200, 0x201, 1_000_000))
            .build()
    }

    #[ma_trace::covers("TS.TR1.PMT.01", "RPT.ARRIVAL.01")]
    #[test]
    fn pmt_missing_affects_only_its_program() {
        let m = two_programs(3.0);
        let mut p = m.packets();
        let last = last_before(&m, &p, 0x1000, 1.0);
        cut(&m, &mut p, 0x1000, 1.0, 2.0);
        let (out, a) = run(&p, TrConfig::default());
        let pmt = occ(&out, Indicator::Pmt);
        assert_eq!(pmt.len(), 1, "{pmt:?}");
        let o = pmt[0];
        assert_eq!(o.id, "tr-pmt-interval");
        assert_eq!(o.arrival_source, Some(ArrivalSource::Estimated));
        assert_eq!(o.pid, Some(0x1000));
        assert_eq!(o.program, Some(1));
        assert_eq!(uint(o, "program"), 1);
        assert_eq!(uint(o, "since_packet"), last);
        assert_eq!(uint(o, "limit_ms"), 500);
        assert_eq!(o.packet, Some(first_after(&m, last, MS500)));
        assert_eq!(
            state(&a, Indicator::Pmt, 0x1000),
            Some(IndicatorState::Error)
        );
        assert_eq!(
            state(&a, Indicator::Pmt, 0x1001),
            Some(IndicatorState::Correct)
        );
        let row = a
            .states()
            .into_iter()
            .find(|r| r.indicator == Indicator::Pmt && r.pid == Some(0x1001))
            .unwrap();
        assert_eq!(row.program, Some(2));
        assert_none(&out, Indicator::Pat);
    }

    #[ma_trace::covers("TS.TR1.PMT.01")]
    #[test]
    fn scrambled_pmt_packet_is_an_error() {
        let m = two_programs(2.0);
        let mut p = m.packets();
        let k = of_pid(&p, 0x1001)[4];
        scramble(&mut p[k]);
        p[k][3] |= 0x40; // 11
        let (out, _) = run(&p, TrConfig::default());
        let pmt = occ(&out, Indicator::Pmt);
        assert_eq!(pmt.len(), 1, "{pmt:?}");
        assert_eq!(pmt[0].id, "tr-pmt-scrambled");
        assert_eq!(pmt[0].packet, Some(k as u64));
        assert_eq!(pmt[0].pid, Some(0x1001));
        assert_eq!(uint(pmt[0], "program"), 2);
        assert_eq!(uint(pmt[0], "scrambling"), 3);
    }

    // ---------------------------------------------------------------------------------------
    // 1.6 PID manquant
    // ---------------------------------------------------------------------------------------

    const AUDIO: u16 = 0x101;

    /// 15 s à 1 Mb/s ; audio coupé 4 s (1 à 5 s) puis 6 s (7 à 13 s).
    fn audio_cuts() -> (SynthMux, Vec<[u8; 188]>, u64, u64) {
        let m = slow(15.0);
        let mut p = m.packets();
        let first = last_before(&m, &p, AUDIO, 1.0);
        let second = last_before(&m, &p, AUDIO, 7.0);
        cut(&m, &mut p, AUDIO, 1.0, 5.0);
        cut(&m, &mut p, AUDIO, 7.0, 13.0);
        (m, p, first, second)
    }

    #[ma_trace::covers("TS.TR1.PID.01", "RPT.ARRIVAL.01")]
    #[test]
    fn audio_missing_6s_is_an_error_4s_is_not() {
        let (m, p, _, second) = audio_cuts();
        let (out, a) = run(&p, TrConfig::default());
        let pid = occ(&out, Indicator::PidMissing);
        assert_eq!(pid.len(), 1, "{pid:?}");
        let o = pid[0];
        assert_eq!(o.id, "tr-pid-missing");
        assert_eq!(o.arrival_source, Some(ArrivalSource::Estimated));
        assert_eq!(o.pid, Some(AUDIO));
        assert_eq!(o.program, Some(1));
        assert_eq!(uint(o, "since_packet"), second);
        assert_eq!(uint(o, "limit_ms"), 5000);
        assert_eq!(o.packet, Some(first_after(&m, second, S5)));
        assert_eq!(
            state(&a, Indicator::PidMissing, AUDIO),
            Some(IndicatorState::Error)
        );
        assert_eq!(
            state(&a, Indicator::PidMissing, 0x100),
            Some(IndicatorState::Correct)
        );
    }

    #[ma_trace::covers("TS.TR1.PID.01")]
    #[ma_trace::covers("TS.TR.CFG.01")]
    #[test]
    fn three_second_limit_flags_the_4s_cut() {
        let (m, p, first, second) = audio_cuts();
        let cfg = TrConfig {
            pid_missing: Duration::from_secs(3),
            ..TrConfig::default()
        };
        let (out, _) = run(&p, cfg);
        let pid = occ(&out, Indicator::PidMissing);
        let s3 = 81_000_000;
        let got: Vec<(u64, u64, u64)> = pid
            .iter()
            .map(|o| {
                (
                    o.packet.unwrap(),
                    uint(o, "since_packet"),
                    uint(o, "limit_ms"),
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                (first_after(&m, first, s3), first, 3000),
                (first_after(&m, second, s3), second, 3000)
            ]
        );
    }

    #[test]
    fn pmt_change_updates_watched_pids() {
        // v1 à 1 s : l'audio 0x101 est retiré, 0x102 ajouté.
        let mut v1 = SynthProgram::standard(1, 0x1000, 0x100, 0x101, 500_000);
        v1.pmt_version = 1;
        v1.streams[1] = SynthStream {
            pid: 0x102,
            kind: SynthKind::Audio {
                period: Duration::from_millis(24),
                packets: 2,
            },
        };
        let m = SynthMux::builder()
            .muxrate(1_000_000)
            .seconds(13.0)
            .change_program_at(1.0, v1)
            .build();
        let mut p = m.packets();
        assert!(
            of_pid(&p, 0x101)
                .iter()
                .all(|&i| m.arrival(i as u64) < 27_000_000),
            "0x101 émis après la PMT v1"
        );
        let last = last_before(&m, &p, 0x102, 5.0);
        cut(&m, &mut p, 0x102, 5.0, 11.0);
        let (out, a) = run(&p, TrConfig::default());
        let missing = occ(&out, Indicator::PidMissing);
        // 0x101 absent 12 s : rien ; 0x102 absent 6 s : un 1.6.
        assert_eq!(missing.len(), 1, "{missing:?}");
        assert_eq!(missing[0].pid, Some(0x102));
        assert_eq!(uint(missing[0], "since_packet"), last);
        assert_eq!(missing[0].packet, Some(first_after(&m, last, S5)));
        assert_ne!(
            state(&a, Indicator::PidMissing, 0x101),
            Some(IndicatorState::Error)
        );
        // Un PID ajouté sans aucun paquet : compté dès la PMT qui le déclare.
        let mut v1 = SynthProgram::standard(1, 0x1000, 0x100, 0x101, 500_000);
        v1.pmt_version = 1;
        v1.streams.push(SynthStream {
            pid: 0x103,
            kind: SynthKind::Data {
                period: Duration::from_secs(100),
            },
        });
        let m = SynthMux::builder()
            .muxrate(1_000_000)
            .seconds(8.0)
            .change_program_at(1.0, v1)
            .build();
        let mut p = m.packets();
        for i in of_pid(&p, 0x103) {
            p[i] = ma_ts::testutil::packet(NULL, false, 0, None, &[]);
        }
        let pmt_v1 = (0..p.len())
            .find(|&i| m.arrival(i as u64) >= 27_000_000 && pid(&p[i]) == 0x1000)
            .unwrap() as u64;
        let (out, _) = run(&p, all_streams());
        let missing = occ(&out, Indicator::PidMissing);
        assert_eq!(missing.len(), 1, "{missing:?}");
        assert_eq!(missing[0].pid, Some(0x103));
        assert_eq!(uint(missing[0], "since_packet"), pmt_v1);
    }

    const EXTRA: u16 = 0x102;

    /// Programme 1 standard, plus un flux `kind` sur 0x102 (un paquet toutes les 20 ms au moins).
    fn program_with(kind: SynthKind, pcr_pid: Option<u16>) -> SynthProgram {
        let mut v = SynthProgram::standard(1, 0x1000, 0x100, AUDIO, 500_000);
        v.streams.push(SynthStream { pid: EXTRA, kind });
        if pcr_pid.is_some() {
            v.pcr_pid = pcr_pid;
        }
        v
    }

    fn all_streams() -> TrConfig {
        TrConfig {
            pid_missing_all_streams: true,
            ..TrConfig::default()
        }
    }

    /// 15 s à 1 Mb/s, programme `v`, `pid` coupé de 7 à 13 s (6 s) ; ses 1.6.
    fn missing_after_cut(v: SynthProgram, pid: u16, cfg: TrConfig) -> Vec<Option<u16>> {
        let m = SynthMux::builder()
            .muxrate(1_000_000)
            .seconds(15.0)
            .program(v)
            .build();
        let mut p = m.packets();
        assert!(!of_pid(&p, pid).is_empty(), "0x{pid:X} émis");
        cut(&m, &mut p, pid, 7.0, 13.0);
        let (out, _) = run(&p, cfg);
        occ(&out, Indicator::PidMissing)
            .iter()
            .map(|o| o.pid)
            .collect()
    }

    #[ma_trace::covers("TS.TR1.PID.01")]
    #[test]
    fn silent_non_av_pids_are_not_watched_by_default() {
        let period = Duration::from_millis(20);
        let kinds = [SynthKind::Subtitles { period }, SynthKind::Data { period }];
        for kind in kinds {
            let v = program_with(kind, None);
            assert_eq!(
                missing_after_cut(v.clone(), EXTRA, TrConfig::default()),
                [],
                "{kind:?}"
            );
            assert_eq!(
                missing_after_cut(v, EXTRA, all_streams()),
                [Some(EXTRA)],
                "{kind:?}"
            );
        }
    }

    #[ma_trace::covers("TS.TR1.PID.01")]
    #[test]
    fn silent_pcr_pid_is_watched_even_if_not_av() {
        // PID de PCR qui n'est pas un ES.
        let v = program_with(
            SynthKind::Data {
                period: Duration::from_millis(20),
            },
            Some(0x200),
        );
        assert_eq!(
            missing_after_cut(v, 0x200, TrConfig::default()),
            [Some(0x200)]
        );
        // PID de PCR dont l'ES est de type données.
        let v = program_with(
            SynthKind::Data {
                period: Duration::from_millis(20),
            },
            Some(EXTRA),
        );
        assert_eq!(
            missing_after_cut(v, EXTRA, TrConfig::default()),
            [Some(EXTRA)]
        );
    }

    #[ma_trace::covers("TS.TR1.PID.01")]
    #[test]
    fn audio_to_data_pmt_change_stops_watching_the_pid() {
        let mut v1 = SynthProgram::standard(1, 0x1000, 0x100, AUDIO, 500_000);
        v1.pmt_version = 1;
        v1.streams[1].kind = SynthKind::Data {
            period: Duration::from_millis(20),
        };
        let build = || {
            SynthMux::builder()
                .muxrate(1_000_000)
                .seconds(15.0)
                .change_program_at(1.0, v1.clone())
                .build()
        };
        for (cfg, want) in [
            (TrConfig::default(), vec![]),
            (all_streams(), vec![Some(AUDIO)]),
        ] {
            let m = build();
            let mut p = m.packets();
            cut(&m, &mut p, AUDIO, 7.0, 13.0);
            let (out, _) = run(&p, cfg);
            let got: Vec<_> = occ(&out, Indicator::PidMissing)
                .iter()
                .map(|o| o.pid)
                .collect();
            assert_eq!(got, want);
        }
    }

    #[ma_trace::covers("TS.TR1.PID.01")]
    #[test]
    fn data_to_audio_pmt_change_starts_watching_the_pid() {
        let v0 = program_with(
            SynthKind::Data {
                period: Duration::from_millis(20),
            },
            None,
        );
        let mut v1 = v0.clone();
        v1.pmt_version = 1;
        v1.streams[2].kind = SynthKind::Audio {
            period: Duration::from_millis(24),
            packets: 2,
        };
        let m = SynthMux::builder()
            .muxrate(1_000_000)
            .seconds(15.0)
            .program(v0)
            .change_program_at(1.0, v1)
            .build();
        let mut p = m.packets();
        cut(&m, &mut p, EXTRA, 7.0, 13.0);
        let (out, _) = run(&p, TrConfig::default());
        let got: Vec<_> = occ(&out, Indicator::PidMissing)
            .iter()
            .map(|o| o.pid)
            .collect();
        assert_eq!(got, [Some(EXTRA)]);
    }

    // ---------------------------------------------------------------------------------------
    // 2.2 CRC
    // ---------------------------------------------------------------------------------------

    fn crc_of(out: &[TrOutput]) -> Vec<(u16, u64, String, u64)> {
        occ(out, Indicator::Crc)
            .iter()
            .map(|o| {
                assert_eq!(o.id, "tr-crc");
                assert_eq!(o.arrival_source, None);
                assert_eq!((o.severity, o.sub_family), (Severity::Warning, "p2"));
                (
                    o.pid.unwrap(),
                    o.packet.unwrap(),
                    text(o, "table"),
                    uint(o, "table_id"),
                )
            })
            .collect()
    }

    #[ma_trace::covers("TS.TR2.CRC.01")]
    #[test]
    fn bad_crc_on_pat_pmt_sdt_names_the_table() {
        let m = SynthMux::builder()
            .seconds(2.0)
            .si(SynthSi {
                sdt: true,
                ..SynthSi::default()
            })
            .build();
        let mut p = m.packets();
        let picks = [
            (0x0000, 0x00, "PAT"),
            (0x1000, 0x02, "PMT"),
            (0x0011, 0x42, "SDT"),
        ];
        let mut want = Vec::new();
        for (k, &(q, t, name)) in picks.iter().enumerate() {
            let i = sections_of(&p, q, t)[3 + k];
            break_crc(&mut p[i]);
            want.push((q, i as u64, name.to_string(), u64::from(t)));
        }
        want.sort_by_key(|w| w.1);
        let (out, a) = run(&p, TrConfig::default());
        assert_eq!(crc_of(&out), want);
        assert_eq!(
            state(&a, Indicator::Crc, 0x11),
            Some(IndicatorState::Warning)
        );
        assert_none(&out, Indicator::Pat);
        assert_none(&out, Indicator::Pmt);
    }

    #[test]
    fn bad_crc_on_every_table_type() {
        let m = SynthMux::builder().seconds(2.0).si(SynthSi::all()).build();
        let mut p = m.packets();
        let picks = [
            (0x0001, 0x01, "CAT"),
            (0x0010, 0x40, "NIT"),
            (0x0011, 0x4A, "BAT"),
            (0x0012, 0x4E, "EIT"),
            (0x0014, 0x73, "TOT"),
        ];
        let mut want = Vec::new();
        for (k, &(q, t, name)) in picks.iter().enumerate() {
            let i = sections_of(&p, q, t)[2 + k];
            break_crc(&mut p[i]);
            want.push((q, i as u64, name.to_string(), u64::from(t)));
        }
        want.sort_by_key(|w| w.1);
        let (out, _) = run(&p, TrConfig::default());
        assert_eq!(crc_of(&out), want);
        // Une CAT à CRC faux n'est pas « une CAT valide », mais les autres le sont.
        assert_none(&out, Indicator::Cat);
    }

    #[ma_trace::covers("TS.TR2.CRC.01")]
    #[test]
    fn valid_sections_produce_nothing() {
        let m = SynthMux::builder().seconds(3.0).si(SynthSi::all()).build();
        let (out, a) = run(&m.packets(), TrConfig::default());
        assert!(out.is_empty(), "{out:?}");
        for q in [0x0000, 0x0001, 0x0010, 0x0011, 0x0012, 0x0014, 0x1000] {
            assert_eq!(
                state(&a, Indicator::Crc, q),
                Some(IndicatorState::Correct),
                "PID {q:#x}"
            );
        }
        assert_eq!(state(&a, Indicator::Cat, 1), Some(IndicatorState::Correct));
    }

    #[test]
    fn tdt_is_not_crc_checked() {
        let m = SynthMux::builder()
            .seconds(2.0)
            .si(SynthSi {
                tdt: true,
                ..SynthSi::default()
            })
            .build();
        let mut p = m.packets();
        for i in sections_of(&p, 0x14, 0x70) {
            break_crc(&mut p[i]);
        }
        let (out, a) = run(&p, TrConfig::default());
        assert_none(&out, Indicator::Crc);
        assert_eq!(state(&a, Indicator::Crc, 0x14), None);
    }

    /// Section sur trois paquets (NIT de 400 octets, CRC faux, dans des créneaux nuls passé
    /// 1 s) : le 2.2 est placé au paquet où elle commence (C15), avec l'arrivée de ce paquet.
    #[test]
    fn multi_packet_section_occurrence_has_its_start_arrival() {
        let m = SynthMux::new(4_000_000, 2.0);
        let mut p = m.packets();
        let slots: Vec<usize> = of_pid(&p, NULL)
            .into_iter()
            .filter(|&i| m.arrival(i as u64) > 27_000_000)
            .take(3)
            .collect();
        let len: usize = 400;
        let mut sec = vec![
            0x40,
            0xB0 | (((len - 3) >> 8) as u8),
            ((len - 3) & 0xFF) as u8,
        ];
        sec.extend_from_slice(&[0x00, 0x01, 0xC1, 0x00, 0x00]);
        sec.resize(len - 4, 0x00);
        let crc = crc32_mpeg2(&sec) ^ 0x5A5A_5A5A;
        sec.extend_from_slice(&crc.to_be_bytes());
        let mut payload = vec![0x00];
        payload.extend_from_slice(&sec);
        for (k, chunk) in payload.chunks(184).enumerate() {
            p[slots[k]] = ma_ts::testutil::packet(0x10, k == 0, k as u8, None, chunk);
        }
        let (out, _) = run(&p, TrConfig::default());
        let start = slots[0] as u64;
        assert_eq!(crc_of(&out), [(0x10, start, "NIT".to_string(), 0x40)]);
        let at = occ(&out, Indicator::Crc)[0]
            .arrival
            .expect("arrivée du paquet où la section commence");
        // Horloge à débit constant : l'arrivée du paquet de début, à une milliseconde près.
        assert!(
            (at - m.arrival(start)).abs() < 27_000,
            "{at} / {}",
            m.arrival(start)
        );
    }

    #[test]
    fn crc_error_does_not_reset_into_an_interval_error() {
        // PAT toutes les 400 ms : une PAT à CRC faux remet le compteur à zéro (sinon 800 ms).
        let m = SynthMux::builder()
            .seconds(3.0)
            .psi_period(Duration::from_millis(400))
            .build();
        let mut p = m.packets();
        let k = sections_of(&p, 0, 0x00)[3];
        break_crc(&mut p[k]);
        let (out, _) = run(&p, TrConfig::default());
        assert_eq!(crc_of(&out), [(0, k as u64, "PAT".to_string(), 0)]);
        assert_none(&out, Indicator::Pat);
    }

    // ---------------------------------------------------------------------------------------
    // 2.6 CAT
    // ---------------------------------------------------------------------------------------

    #[ma_trace::covers("TS.TR2.CAT.01", "RPT.ARRIVAL.01")]
    #[test]
    fn scrambled_without_cat_is_an_error() {
        let m = SynthMux::new(4_000_000, 2.0);
        let mut p = m.packets();
        let video = of_pid(&p, 0x100);
        let audio = of_pid(&p, AUDIO);
        let picks = [video[100], video[200], audio[50]];
        for &i in &picks {
            scramble(&mut p[i]);
        }
        let (out, a) = run(&p, TrConfig::default());
        let cat = occ(&out, Indicator::Cat);
        let got: Vec<(u16, u64)> = cat
            .iter()
            .map(|o| {
                assert_eq!(o.id, "tr-cat-missing");
                assert!(o.params.is_empty());
                // Confirmé faute de CAT dans la seconde d'arrivée qui suit.
                assert_eq!(o.arrival_source, Some(ArrivalSource::Estimated));
                (o.pid.unwrap(), o.packet.unwrap())
            })
            .collect();
        let mut want = vec![(0x100, picks[0] as u64), (AUDIO, picks[2] as u64)];
        want.sort_by_key(|w| w.1);
        assert_eq!(got, want);
        assert_eq!(state(&a, Indicator::Cat, 1), Some(IndicatorState::Warning));
    }

    #[ma_trace::covers("TS.TR2.CAT.01")]
    #[test]
    fn scrambled_with_cat_is_fine() {
        let m = SynthMux::builder()
            .seconds(2.0)
            .si(SynthSi {
                cat: true,
                ..SynthSi::default()
            })
            .build();
        let mut p = m.packets();
        for i in of_pid(&p, 0x100).into_iter().skip(1000) {
            scramble(&mut p[i]);
        }
        let (out, a) = run(&p, TrConfig::default());
        assert_no_table_error(&out);
        assert_eq!(state(&a, Indicator::Cat, 1), Some(IndicatorState::Correct));
    }

    /// Capture qui commence avant sa première CAT : des paquets embrouillés avant la CAT ne sont
    /// pas un 2.6 si une CAT valide arrive dans la seconde (d'arrivée) qui suit le premier ; sans
    /// CAT, ou avec une CAT trop tardive, une occurrence par PID, au premier paquet embrouillé.
    #[test]
    fn scrambled_before_first_cat_waits_for_it() {
        let m = SynthMux::builder()
            .seconds(4.0)
            .si(SynthSi {
                cat: true,
                ..SynthSi::default()
            })
            .build();
        let base = m.packets();
        // CAT retirées avant `cat_from` s ; dix paquets vidéo embrouillés à partir de 0,2 s.
        let case = |cat_from: f64| {
            let mut p = base.clone();
            cut(&m, &mut p, 1, 0.0, cat_from);
            let video: Vec<usize> = of_pid(&p, 0x100)
                .into_iter()
                .filter(|&i| m.arrival(i as u64) > 5_400_000)
                .take(10)
                .collect();
            for &i in &video {
                scramble(&mut p[i]);
            }
            let (out, a) = run(&p, TrConfig::default());
            (out, a, video[0] as u64)
        };
        // CAT à 0,7 s : rien.
        let (out, a, _) = case(0.7);
        assert_none(&out, Indicator::Cat);
        assert_eq!(state(&a, Indicator::Cat, 1), Some(IndicatorState::Correct));
        // CAT à 2,5 s : plus d'une seconde après le premier paquet embrouillé.
        let (out, a, first) = case(2.5);
        let cat = occ(&out, Indicator::Cat);
        assert_eq!(cat.len(), 1, "{cat:?}");
        assert_eq!((cat[0].pid, cat[0].packet), (Some(0x100), Some(first)));
        // Occurrence à sa position et à son arrivée d'origine (comme le 2.3a).
        let at = cat[0].arrival.expect("arrivée");
        assert!((at - m.arrival(first)).abs() < 27_000, "{at}");
        assert_eq!(state(&a, Indicator::Cat, 1), Some(IndicatorState::Warning));
        // Aucune CAT : une occurrence.
        let (out, _, first) = case(10.0);
        let cat = occ(&out, Indicator::Cat);
        assert_eq!(cat.len(), 1, "{cat:?}");
        assert_eq!((cat[0].pid, cat[0].packet), (Some(0x100), Some(first)));
    }

    /// Flux embrouillé sans base de temps (aucun PCR) : la candidate 2.6 est donnée à la fin.
    #[ma_trace::covers("RPT.ARRIVAL.01")]
    #[test]
    fn scrambled_without_cat_nor_timebase_is_reported_at_the_end() {
        let m = SynthMux::new(4_000_000, 1.0);
        let mut p = m.packets();
        // Plus aucun PCR : champs d'adaptation des paquets vidéo remplacés par des nuls.
        for i in of_pid(&p, 0x100) {
            if p[i][3] & 0x20 != 0 {
                p[i] = ma_ts::testutil::packet(NULL, false, 0, None, &[]);
            }
        }
        let k = of_pid(&p, 0x101)[20];
        scramble(&mut p[k]);
        let (out, _) = run(&p, TrConfig::default());
        let cat = occ(&out, Indicator::Cat);
        assert_eq!(cat.len(), 1, "{cat:?}");
        assert_eq!((cat[0].pid, cat[0].packet), (Some(0x101), Some(k as u64)));
        // Aucune heure d'arrivée : le délai de grâce n'a rien lu, le message n'est pas « estimé ».
        assert_eq!((cat[0].arrival, cat[0].arrival_source), (None, None));
    }

    #[ma_trace::covers("TS.TR2.CAT.01")]
    #[test]
    fn table_id_02_on_cat_pid_is_an_error() {
        let m = SynthMux::builder()
            .seconds(2.0)
            .si(SynthSi {
                cat: true,
                ..SynthSi::default()
            })
            .build();
        let mut p = m.packets();
        let k = sections_of(&p, 1, 0x01)[4];
        set_table_id(&mut p[k], 0x02);
        let (out, _) = run(&p, TrConfig::default());
        let cat = occ(&out, Indicator::Cat);
        assert_eq!(cat.len(), 1, "{cat:?}");
        assert_eq!(cat[0].id, "tr-cat-table-id");
        assert_eq!(cat[0].pid, Some(1));
        assert_eq!(cat[0].packet, Some(k as u64));
        assert_eq!(uint(cat[0], "table_id"), 2);
        assert_none(&out, Indicator::Crc);
    }

    // ---------------------------------------------------------------------------------------
    // Sans base de temps
    // ---------------------------------------------------------------------------------------

    /// Flux sans PAT ni PCR : 1.3 `Pending` pendant la passe, `NotEvaluable` à la fin (Review
    /// Focus 1) ; de même 1.5 d'un programme dont la PMT n'est jamais vue, et 1.6.
    #[test]
    fn no_pat_and_no_pcr_end_not_evaluable() {
        use ma_ts::testutil::{packet, pat, psi_packets};
        let p: Vec<[u8; 188]> = (0..200u64)
            .map(|i| packet(0x100, false, (i & 0x0F) as u8, None, &[0xFF; 184]))
            .collect();
        let (_, a) = run(&p, TrConfig::default());
        assert_eq!(
            state(&a, Indicator::Pat, 0),
            Some(IndicatorState::NotEvaluable)
        );
        // PAT seule (PMT 0x1000 jamais vue), sans PCR.
        let mut p = psi_packets(0, &pat(1, 0, &[(1, 0x1000)]), 0);
        p.extend((0..200u64).map(|i| packet(0x100, false, (i & 0x0F) as u8, None, &[0xFF; 184])));
        let (_, a) = run(&p, TrConfig::default());
        assert_eq!(
            state(&a, Indicator::Pat, 0),
            Some(IndicatorState::NotEvaluable)
        );
        let pmt = a
            .states()
            .into_iter()
            .filter(|r| r.indicator == Indicator::Pmt)
            .map(|r| r.state)
            .collect::<Vec<_>>();
        assert!(
            pmt.iter().all(|&s| s == IndicatorState::NotEvaluable),
            "{pmt:?}"
        );
        // Pendant la passe (avant `finish`), 1.3 sans contrôle reste `Pending`.
        let a = TrAnalyzer::new(TrConfig::default(), PacketFormat::Ts188);
        assert_eq!(state(&a, Indicator::Pat, 0), Some(IndicatorState::Pending));
    }

    #[test]
    fn interval_checks_without_timebase_are_not_evaluable() {
        let mut prog = SynthProgram::standard(1, 0x1000, 0x100, 0x101, 2_000_000);
        prog.pcr_pid = None;
        let m = SynthMux::builder().seconds(3.0).program(prog).build();
        let mut p = m.packets();
        // PAT et PMT coupées 1 s, audio coupé jusqu'à la fin : rien n'est mesurable.
        cut(&m, &mut p, 0, 1.0, 2.0);
        cut(&m, &mut p, 0x1000, 1.0, 2.0);
        cut(&m, &mut p, AUDIO, 0.5, 3.0);
        let (out, a) = run(&p, TrConfig::default());
        assert_no_table_error(&out);
        let info: Vec<&Message> = out
            .iter()
            .filter_map(|o| match o {
                TrOutput::Info(m) => Some(m),
                TrOutput::Occurrence { .. } => None,
            })
            .collect();
        assert_eq!(info.len(), 1, "{info:?}");
        assert_eq!(info[0].id, "tr-no-timebase");
        assert_eq!(info[0].severity, Severity::Info);
        let ne = Some(IndicatorState::NotEvaluable);
        assert_eq!(state(&a, Indicator::Pat, 0), ne);
        assert_eq!(state(&a, Indicator::Pmt, 0x1000), ne);
        assert_eq!(state(&a, Indicator::PidMissing, 0x100), ne);
        assert_eq!(state(&a, Indicator::PidMissing, AUDIO), ne);
        // Les contrôles de contenu restent : une PAT embrouillée est une erreur.
        let k = of_pid(&p, 0)[2];
        scramble(&mut p[k]);
        let (out, a) = run(&p, TrConfig::default());
        let pat = occ(&out, Indicator::Pat);
        assert_eq!(pat.len(), 1, "{pat:?}");
        assert_eq!(pat[0].id, "tr-pat-scrambled");
        assert_eq!(state(&a, Indicator::Pat, 0), Some(IndicatorState::Error));
        assert_eq!(state(&a, Indicator::Pmt, 0x1000), ne);
    }

    /// Pas de travail des échéances pour `packets` créneaux d'un PID surveillé (sans échéance
    /// atteinte), avec `watched` PID surveillés.
    fn deadline_steps(watched: u16, armed_before: bool) -> u64 {
        use crate::analyzer::Slot;
        use crate::programs::Programs;
        // Sans PAT, le compteur de la PAT échoirait à 500 ms.
        let mut t = super::Tables::new(&TrConfig::default().with(Indicator::Pat, false));
        let programs = Programs::new();
        let mut out = Vec::new();
        let slot = |i: u64| Slot {
            offset: i * 188,
            index: i,
            // 1 ms par créneau : 5 s ne sont jamais atteintes.
            arrival: Some(i as i64 * 27_000),
        };
        if armed_before {
            t.tick(slot(0), &programs, &mut out);
        }
        for p in 0..watched {
            t.declared(0x100 + p, true, slot(0));
        }
        t.tick(slot(0), &programs, &mut out);
        let header = ma_ts::parse_header(&ma_ts::testutil::packet(0x100, false, 0, None, &[1]));
        let before = t.steps();
        for i in 1..=4_000u64 {
            t.tick(slot(i), &programs, &mut out);
            t.packet(slot(i), header, &programs, &mut out);
        }
        assert!(out.is_empty(), "{out:?}");
        t.steps() - before
    }

    #[test]
    fn deadline_cost_per_packet_does_not_depend_on_watched_pids() {
        for armed in [false, true] {
            let one = deadline_steps(1, armed);
            // Lecture de la plus proche échéance, puis retrait et insertion de celle du PID.
            assert_eq!(one, 4_000 * 3, "armé avant : {armed}");
            assert_eq!(deadline_steps(4_000, armed), one, "armé avant : {armed}");
        }
    }

    #[test]
    fn disabled_table_indicators_are_not_checked() {
        let m = SynthMux::new(4_000_000, 2.0);
        let mut p = m.packets();
        cut(&m, &mut p, 0, 0.5, 1.5);
        let k = of_pid(&p, 0x100)[300];
        scramble(&mut p[k]);
        let (all, _) = run(&p, TrConfig::default());
        assert!(!occ(&all, Indicator::Pat).is_empty());
        assert!(!occ(&all, Indicator::Cat).is_empty());
        let mut cfg = TrConfig::default();
        for i in TABLES {
            cfg = cfg.with(i, false);
        }
        let (out, a) = run(&p, cfg);
        assert_no_table_error(&out);
        for i in TABLES {
            let rows: Vec<_> = a
                .states()
                .into_iter()
                .filter(|r| r.indicator == i)
                .collect();
            assert_eq!(rows.len(), 1, "{i:?}");
            assert_eq!(rows[0].state, IndicatorState::Disabled);
        }
    }
}
