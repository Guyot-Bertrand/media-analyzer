//! Injecteur de défauts déterministe des fichiers `tr_*` du corpus (spec M3 §3.5).
//!
//! Toutes les opérations sont **en place** : la taille du fichier, le nombre de paquets et la
//! cadence du multiplex CBR sont conservés. Un paquet « retiré » devient un paquet nul (les PCR
//! des autres paquets gardent leur position), les copies d'une duplication prennent la place des
//! paquets nuls qui suivent, et le compteur de continuité est renuméroté sur le reste du PID quand
//! l'opération ne vise pas 1.4 (`Cut`, `KeepOneIn`, `PtsGap`). `at` est un instant en secondes :
//! paquet de départ = `round(at × muxrate / 1504)`, puis le premier paquet du PID à partir de là
//! qui convient à l'opération.
//!
//! [`forecast`] calcule, sur un fichier injecté, les occurrences TR 101 290 que les règles des
//! Tâches 7 à 9 du plan M3 prévoient (hors 2.4) : `cargo xtask corpus inject-report` les imprime
//! pour écrire les attendus du manifeste, et la vérification du corpus les compare au manifeste.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;

use anyhow::{Context, bail};
use ma_ts::{ArrivalClock, StreamKind, crc32_mpeg2, parse_pat, parse_pes_header, parse_pmt};
use serde::Deserialize;

/// Taille d'un paquet TS.
pub const PACKET: usize = 188;
/// PID des paquets nuls.
pub const NULL_PID: u16 = 0x1FFF;
/// Période de bouclage d'une valeur de PCR (base sur 33 bits, extension de 300).
const PCR_WRAP: i128 = (1 << 33) * 300;
/// Ticks de 27 MHz par milliseconde.
const TICKS_PER_MS: i64 = 27_000;
/// Octet de synchronisation écrit par `Sync` à la place de 0x47.
const BAD_SYNC: u8 = 0x00;

/// Une opération d'injection (`[[file.inject]]` du manifeste, champ `op`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Inject {
    /// `count` octets de synchro faux à partir du créneau `at` (créneaux consécutifs).
    Sync { at: f64, count: u32 },
    /// Un paquet du PID devient nul ; compteur non renuméroté (vise 1.4).
    Drop { pid: u16, at: f64, select: Select },
    /// Un paquet (charge utile, sans PUSI ni PCR) copié `times` fois dans les paquets nuls qui le
    /// suivent, avant le paquet suivant du PID.
    Dup { pid: u16, at: f64, times: u32 },
    /// Deux paquets consécutifs du PID (charge utile, sans PUSI ni PCR) échangent leur place.
    Swap { pid: u16, at: f64 },
    /// `discontinuity_indicator` posé sur un paquet qui a déjà un champ d'adaptation (et une charge
    /// utile, sans PCR), compteur avancé de `skip` sur ce paquet et le reste du PID.
    Discontinuity { pid: u16, at: f64, skip: u8 },
    /// Paquets du PID retirés pendant `seconds` ; `whole_pes` : du premier début de PES à `at` ou
    /// après jusqu'au premier début de PES à `at + seconds` ou après (exclu). Compteur renuméroté.
    Cut {
        pid: u16,
        at: f64,
        seconds: f64,
        whole_pes: bool,
    },
    /// Pendant `seconds`, une unité (paquet à PUSI et ses suites) gardée sur `n`, les autres
    /// retirées ; compteur renuméroté.
    KeepOneIn {
        pid: u16,
        at: f64,
        seconds: f64,
        n: u32,
    },
    /// `table_id` de la première section du premier paquet à PUSI du PID remplacé, CRC recalculé.
    TableId { pid: u16, at: f64, table_id: u8 },
    /// `scrambling_control = 10` sur les paquets à charge utile du PID pendant `seconds` (sur le
    /// premier seulement si `seconds` vaut 0).
    Scramble { pid: u16, at: f64, seconds: f64 },
    /// TEI = 1 sur un paquet à charge utile sans PCR, compteur de ce seul paquet avancé de
    /// `cc_shift`.
    Tei { pid: u16, at: f64, cc_shift: u8 },
    /// Dernier octet du CRC inversé, sur la première section `table_id` à `at` ou après.
    Crc { pid: u16, table_id: u8, at: f64 },
    /// PCR retiré : indicateur à 0, ses 6 octets passent en bourrage en fin de champ d'adaptation.
    PcrRemove { pid: u16, at: f64 },
    /// Un PCR décalé de `ticks` (27 MHz).
    PcrShift { pid: u16, at: f64, ticks: i64 },
    /// Ce PCR et tous les suivants du PID décalés de `ms` ; `discontinuity` : indicateur posé sur
    /// le premier.
    PcrJump {
        pid: u16,
        at: f64,
        ms: i64,
        discontinuity: bool,
    },
    /// PES entiers retirés après le premier PES horodaté à `at` ou après, pour que l'intervalle
    /// de PTS restant soit le plus proche de `ms` (un PES retiré au moins) ; compteur renuméroté.
    PtsGap { pid: u16, at: f64, ms: u32 },
    /// Tous les paquets du PID retirés.
    RemoveAll { pid: u16 },
    /// `random_access_indicator` effacé sur tous les paquets du PID (M8e, `ts_no_rai`).
    RandomAccessClear { pid: u16 },
    /// Un paquet à charge utile du PID sur `every`, à partir du premier à `at` ou après : son seul
    /// compteur avancé de `cc_shift` (charge intacte, compteur non renuméroté). Vise 1.4 en masse
    /// (`tr_flood`) : chaque défaut donne une occurrence sur le paquet décalé et une sur le
    /// suivant du PID. `every` ≥ 2 et `cc_shift` dans 2..=14 (ni doublon du précédent, ni doublon
    /// pris pour le suivant) ; le paquet de départ n'est pas le premier du PID.
    CcEvery {
        pid: u16,
        at: f64,
        every: u32,
        cc_shift: u8,
    },
}

/// Paquet visé par `Drop`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Select {
    /// N'importe quel paquet du PID.
    Any,
    /// Charge utile, sans PUSI ni PCR.
    NoPusi,
    /// Début d'unité (PUSI) avec charge utile.
    Pusi,
    /// Porteur d'un PCR, avec charge utile.
    Pcr,
    /// Champ d'adaptation d'au moins un octet, charge utile, sans PCR.
    Adaptation,
}

/// Effet d'une opération : paquets touchés (positions réelles) et leur PID (même rang).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    /// Rang de l'opération dans la liste.
    pub op: usize,
    pub packets: Vec<u64>,
    pub pids: Vec<u16>,
}

/// PID d'un paquet (en-tête lu sans regarder l'octet de synchronisation).
#[must_use]
pub fn pid(p: &[u8]) -> u16 {
    u16::from(p[1] & 0x1F) << 8 | u16::from(p[2])
}

fn has_payload(p: &[u8]) -> bool {
    p[3] & 0x10 != 0
}

fn pusi(p: &[u8]) -> bool {
    p[1] & 0x40 != 0
}

/// Longueur du champ d'adaptation, s'il y en a un.
fn af_len(p: &[u8]) -> Option<usize> {
    (p[3] & 0x20 != 0).then(|| usize::from(p[4]))
}

/// Début de la charge utile.
fn payload_start(p: &[u8]) -> usize {
    af_len(p).map_or(4, |l| 5 + l)
}

/// `discontinuity_indicator` du champ d'adaptation.
fn discontinuity(p: &[u8]) -> bool {
    af_len(p).is_some_and(|l| l >= 1 && p[5] & 0x80 != 0)
}

/// `random_access_indicator` du champ d'adaptation.
pub fn random_access(p: &[u8]) -> bool {
    af_len(p).is_some_and(|l| l >= 1 && p[5] & 0x40 != 0)
}

/// Valeur du PCR (ticks de 27 MHz), s'il y en a un.
#[must_use]
pub fn pcr_of(p: &[u8]) -> Option<u64> {
    if af_len(p).is_none_or(|l| l < 7) || p[5] & 0x10 == 0 {
        return None;
    }
    let b = &p[6..12];
    let base = u64::from(b[0]) << 25
        | u64::from(b[1]) << 17
        | u64::from(b[2]) << 9
        | u64::from(b[3]) << 1
        | u64::from(b[4] >> 7);
    Some(base * 300 + (u64::from(b[4] & 1) << 8 | u64::from(b[5])))
}

/// Écrit la valeur `ticks` dans le PCR du paquet (qui en porte un).
#[allow(clippy::cast_possible_truncation, reason = "champs de bits masqués")]
fn set_pcr(p: &mut [u8], ticks: u64) {
    let (base, ext) = (ticks / 300, ticks % 300);
    p[6] = (base >> 25) as u8;
    p[7] = (base >> 17) as u8;
    p[8] = (base >> 9) as u8;
    p[9] = (base >> 1) as u8;
    p[10] = ((base & 1) as u8) << 7 | 0x7E | (ext >> 8) as u8;
    p[11] = ext as u8;
}

/// PTS de l'en-tête PES d'un paquet à PUSI, s'il en porte un.
#[must_use]
pub fn pes_pts(p: &[u8]) -> Option<u64> {
    if !pusi(p) || !has_payload(p) {
        return None;
    }
    parse_pes_header(p.get(payload_start(p)..)?).ok()?.pts
}

/// Paquet de départ d'un instant : `round(at × muxrate / 1504)`.
#[must_use]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "instants du manifeste : quelques secondes, positifs"
)]
pub fn start_packet(at: f64, muxrate: u64) -> usize {
    (at * muxrate as f64 / (PACKET as f64 * 8.0))
        .round()
        .max(0.0) as usize
}

/// Paquet nul.
fn null_packet() -> [u8; PACKET] {
    ma_ts::testutil::packet(NULL_PID, false, 0, None, &[])
}

/// Sections qui commencent et finissent dans le paquet (à PUSI) : (début, longueur) en octets.
fn sections_in(p: &[u8]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    if !pusi(p) || !has_payload(p) {
        return out;
    }
    let start = payload_start(p);
    let Some(&pointer) = p.get(start) else {
        return out;
    };
    let mut off = start + 1 + usize::from(pointer);
    while off + 3 <= PACKET && p[off] != 0xFF {
        let len = 3 + (usize::from(p[off + 1] & 0x0F) << 8 | usize::from(p[off + 2]));
        if off + len > PACKET {
            break;
        }
        out.push((off, len));
        off += len;
    }
    out
}

/// Vue en paquets d'un TS de 188 octets.
struct Ts<'a> {
    bytes: &'a mut [u8],
    count: usize,
    muxrate: u64,
}

impl Ts<'_> {
    fn slot(&self, i: usize) -> &[u8] {
        &self.bytes[i * PACKET..(i + 1) * PACKET]
    }

    fn slot_mut(&mut self, i: usize) -> &mut [u8] {
        &mut self.bytes[i * PACKET..(i + 1) * PACKET]
    }

    fn is(&self, i: usize, pid_: u16) -> bool {
        self.slot(i)[0] == 0x47 && pid(self.slot(i)) == pid_
    }

    fn start(&self, at: f64) -> usize {
        start_packet(at, self.muxrate)
    }

    /// Paquets du PID dans `[from, to)`.
    fn of_pid(&self, pid_: u16, from: usize, to: usize) -> Vec<usize> {
        (from..to.min(self.count))
            .filter(|&i| self.is(i, pid_))
            .collect()
    }

    /// Premier paquet du PID à `from` ou après qui satisfait `ok`.
    fn find(&self, pid_: u16, from: usize, ok: impl Fn(&[u8]) -> bool) -> Option<usize> {
        (from..self.count).find(|&i| self.is(i, pid_) && ok(self.slot(i)))
    }

    /// Paquet suivant du PID après `i`.
    fn next_of(&self, pid_: u16, i: usize) -> Option<usize> {
        (i + 1..self.count).find(|&j| self.is(j, pid_))
    }

    fn set_cc(&mut self, i: usize, cc: u8) {
        let p = self.slot_mut(i);
        p[3] = p[3] & 0xF0 | (cc & 0x0F);
    }

    fn cc(&self, i: usize) -> u8 {
        self.slot(i)[3] & 0x0F
    }

    /// Compteurs du PID avancés de `delta` (modulo 16) à partir du paquet `from`.
    fn shift_cc(&mut self, pid_: u16, from: usize, delta: u8) {
        for i in self.of_pid(pid_, from, self.count) {
            let cc = self.cc(i).wrapping_add(delta);
            self.set_cc(i, cc);
        }
    }

    /// Paquets `removed` du PID remplacés par des paquets nuls ; les compteurs des paquets
    /// suivants du PID sont renumérotés (reculés du nombre de paquets à charge utile retirés).
    fn remove_renumbered(&mut self, pid_: u16, removed: &[usize]) {
        let Some(&first) = removed.first() else {
            return;
        };
        let gone: BTreeSet<usize> = removed.iter().copied().collect();
        let mut back = 0u8;
        for i in self.of_pid(pid_, first, self.count) {
            if gone.contains(&i) {
                back = back.wrapping_add(u8::from(has_payload(self.slot(i))));
                self.slot_mut(i).copy_from_slice(&null_packet());
            } else if !back.is_multiple_of(16) {
                let cc = self.cc(i).wrapping_sub(back);
                self.set_cc(i, cc);
            }
        }
    }
}

fn hex(pid_: u16) -> String {
    format!("{pid_:#06x}")
}

fn none_found(pid_: u16, at: f64, what: &str) -> anyhow::Error {
    anyhow::anyhow!(
        "aucun paquet du PID {} ne convient ({what}) à partir de {at} s",
        hex(pid_)
    )
}

/// Applique les opérations dans l'ordre ; renvoie les paquets touchés par chacune.
///
/// # Errors
/// Taille qui n'est pas un multiple de 188, ou aucun paquet ne convient à une opération.
pub fn apply(ts: &mut [u8], muxrate: u64, ops: &[Inject]) -> anyhow::Result<Vec<Applied>> {
    if !ts.len().is_multiple_of(PACKET) {
        bail!("taille {} : pas un multiple de 188 octets", ts.len());
    }
    let count = ts.len() / PACKET;
    let mut t = Ts {
        bytes: ts,
        count,
        muxrate,
    };
    ops.iter()
        .enumerate()
        .map(|(k, op)| {
            let packets =
                apply_one(&mut t, op).with_context(|| format!("opération {k} : {op:?}"))?;
            Ok(Applied {
                op: k,
                pids: packets
                    .iter()
                    .map(|&i| op_pid(op).unwrap_or_else(|| pid(t.slot(i))))
                    .collect(),
                packets: packets.iter().map(|&i| i as u64).collect(),
            })
        })
        .collect()
}

/// [`Inject::CcEvery`] : paquets décalés, un sur `every` parmi ceux à charge utile du PID.
fn cc_every(t: &mut Ts<'_>, op: &Inject) -> anyhow::Result<Vec<usize>> {
    let Inject::CcEvery {
        pid: pid_,
        at,
        every,
        cc_shift,
    } = *op
    else {
        bail!("{op:?} : CcEvery attendu");
    };
    if every < 2 || !(2..=14).contains(&cc_shift) {
        bail!("every ≥ 2 et cc_shift dans 2..=14 attendus (every {every}, cc_shift {cc_shift})");
    }
    let payload: Vec<usize> = t
        .of_pid(pid_, 0, t.count)
        .into_iter()
        .filter(|&i| has_payload(t.slot(i)))
        .collect();
    let start = t.start(at);
    let first = payload
        .iter()
        .position(|&i| i >= start)
        .ok_or_else(|| none_found(pid_, at, "charge utile"))?;
    if first == 0 {
        bail!(
            "premier paquet du PID {} : aucun compteur attendu avant lui",
            hex(pid_)
        );
    }
    let step = usize::try_from(every)?;
    let hit: Vec<usize> = payload[first..].iter().step_by(step).copied().collect();
    for &i in &hit {
        let cc = t.cc(i).wrapping_add(cc_shift);
        t.set_cc(i, cc);
    }
    Ok(hit)
}

fn matches(p: &[u8], select: Select) -> bool {
    let plain = has_payload(p) && pcr_of(p).is_none();
    match select {
        Select::Any => true,
        Select::NoPusi => plain && !pusi(p),
        Select::Pusi => pusi(p) && has_payload(p),
        Select::Pcr => pcr_of(p).is_some() && has_payload(p),
        Select::Adaptation => plain && af_len(p).is_some_and(|l| l >= 1),
    }
}

/// PID visé par l'opération (`None` pour `Sync`, qui touche des créneaux de tout PID). Chaque
/// opération ne touche que des paquets de son PID (les copies d'une duplication en sont).
fn op_pid(op: &Inject) -> Option<u16> {
    match *op {
        Inject::Sync { .. } => None,
        Inject::Drop { pid, .. }
        | Inject::Dup { pid, .. }
        | Inject::Swap { pid, .. }
        | Inject::Discontinuity { pid, .. }
        | Inject::Cut { pid, .. }
        | Inject::KeepOneIn { pid, .. }
        | Inject::TableId { pid, .. }
        | Inject::Scramble { pid, .. }
        | Inject::Tei { pid, .. }
        | Inject::Crc { pid, .. }
        | Inject::PcrRemove { pid, .. }
        | Inject::PcrShift { pid, .. }
        | Inject::PcrJump { pid, .. }
        | Inject::PtsGap { pid, .. }
        | Inject::CcEvery { pid, .. }
        | Inject::RandomAccessClear { pid }
        | Inject::RemoveAll { pid } => Some(pid),
    }
}

/// Une opération ; renvoie les paquets touchés.
fn apply_one(t: &mut Ts<'_>, op: &Inject) -> anyhow::Result<Vec<usize>> {
    match *op {
        Inject::Sync { at, count } => sync(t, at, count),
        Inject::Drop { pid, at, select } => {
            let i = t
                .find(pid, t.start(at), |p| matches(p, select))
                .ok_or_else(|| none_found(pid, at, &format!("{select:?}")))?;
            t.slot_mut(i).copy_from_slice(&null_packet());
            Ok(vec![i])
        }
        Inject::Dup { pid, at, times } => dup(t, pid, at, times),
        Inject::Swap { pid, at } => swap(t, pid, at),
        Inject::Discontinuity { pid, at, skip } => {
            let i = t
                .find(pid, t.start(at), |p| matches(p, Select::Adaptation))
                .ok_or_else(|| none_found(pid, at, "champ d'adaptation"))?;
            t.slot_mut(i)[5] |= 0x80;
            t.shift_cc(pid, i, skip);
            Ok(vec![i])
        }
        Inject::Cut {
            pid,
            at,
            seconds,
            whole_pes,
        } => cut(t, pid, at, seconds, whole_pes),
        Inject::KeepOneIn {
            pid,
            at,
            seconds,
            n,
        } => keep_one_in(t, pid, at, seconds, n),
        Inject::TableId { pid, at, table_id } => table_id_op(t, pid, at, table_id),
        Inject::Scramble { pid, at, seconds } => scramble(t, pid, at, seconds),
        Inject::Tei { pid, at, cc_shift } => {
            let i = t
                .find(pid, t.start(at), |p| has_payload(p) && pcr_of(p).is_none())
                .ok_or_else(|| none_found(pid, at, "charge utile sans PCR"))?;
            t.slot_mut(i)[1] |= 0x80;
            let cc = t.cc(i).wrapping_add(cc_shift);
            t.set_cc(i, cc);
            Ok(vec![i])
        }
        Inject::Crc { pid, table_id, at } => crc(t, pid, table_id, at),
        Inject::CcEvery { .. } => cc_every(t, op),
        Inject::PcrRemove { pid, at } => {
            let i = t
                .find(pid, t.start(at), |p| pcr_of(p).is_some())
                .ok_or_else(|| none_found(pid, at, "PCR"))?;
            let p = t.slot_mut(i);
            let end = 5 + usize::from(p[4]);
            p[5] &= !0x10;
            p.copy_within(12..end, 6);
            p[end - 6..end].fill(0xFF);
            Ok(vec![i])
        }
        Inject::PcrShift { pid, at, ticks } => {
            let i = t
                .find(pid, t.start(at), |p| pcr_of(p).is_some())
                .ok_or_else(|| none_found(pid, at, "PCR"))?;
            shift_pcr(t.slot_mut(i), ticks);
            Ok(vec![i])
        }
        Inject::PcrJump {
            pid,
            at,
            ms,
            discontinuity,
        } => {
            let first = t
                .find(pid, t.start(at), |p| pcr_of(p).is_some())
                .ok_or_else(|| none_found(pid, at, "PCR"))?;
            let all: Vec<usize> = t
                .of_pid(pid, first, t.count)
                .into_iter()
                .filter(|&i| pcr_of(t.slot(i)).is_some())
                .collect();
            for &i in &all {
                shift_pcr(t.slot_mut(i), ms * TICKS_PER_MS);
            }
            if discontinuity {
                t.slot_mut(first)[5] |= 0x80;
            }
            Ok(all)
        }
        Inject::PtsGap { pid, at, ms } => pts_gap(t, pid, at, ms),
        Inject::RandomAccessClear { pid } => clear_random_access(t, pid),
        Inject::RemoveAll { pid } => {
            let all = t.of_pid(pid, 0, t.count);
            if all.is_empty() {
                bail!("aucun paquet du PID {}", hex(pid));
            }
            for &i in &all {
                t.slot_mut(i).copy_from_slice(&null_packet());
            }
            Ok(all)
        }
    }
}

/// [`Inject::RandomAccessClear`] ; erreur si aucun paquet ne porte l'indicateur.
fn clear_random_access(t: &mut Ts<'_>, pid_: u16) -> anyhow::Result<Vec<usize>> {
    let mut set = t.of_pid(pid_, 0, t.count);
    set.retain(|&i| random_access(t.slot(i)));
    if set.is_empty() {
        bail!(
            "aucun indicateur d'accès aléatoire sur le PID {}",
            hex(pid_)
        );
    }
    for &i in &set {
        t.slot_mut(i)[5] &= !0x40;
    }
    Ok(set)
}

fn shift_pcr(p: &mut [u8], ticks: i64) {
    let v = pcr_of(p).map_or(0, i128::from);
    let shifted = (v + i128::from(ticks)).rem_euclid(PCR_WRAP);
    set_pcr(p, u64::try_from(shifted).unwrap_or(0));
}

fn sync(t: &mut Ts<'_>, at: f64, count: u32) -> anyhow::Result<Vec<usize>> {
    let s = t.start(at);
    let n = usize::try_from(count)?;
    if s + n > t.count {
        bail!("créneaux {s}..{} hors du fichier", s + n);
    }
    let list: Vec<usize> = (s..s + n).collect();
    for &i in &list {
        if t.slot(i)[0] != 0x47 {
            bail!("créneau {i} : octet de synchro déjà faux");
        }
        t.slot_mut(i)[0] = BAD_SYNC;
    }
    Ok(list)
}

fn dup(t: &mut Ts<'_>, pid_: u16, at: f64, times: u32) -> anyhow::Result<Vec<usize>> {
    let times = usize::try_from(times)?;
    let mut from = t.start(at);
    loop {
        let i = t
            .find(pid_, from, |p| matches(p, Select::NoPusi))
            .ok_or_else(|| none_found(pid_, at, "duplication"))?;
        let next = t.next_of(pid_, i).unwrap_or(t.count);
        let nulls: Vec<usize> = (i + 1..next).filter(|&j| t.is(j, NULL_PID)).collect();
        if nulls.len() >= times {
            let copy: [u8; PACKET] = t.slot(i).try_into()?;
            let mut out = vec![i];
            for &j in &nulls[..times] {
                t.slot_mut(j).copy_from_slice(&copy);
                out.push(j);
            }
            return Ok(out);
        }
        from = i + 1;
    }
}

fn swap(t: &mut Ts<'_>, pid_: u16, at: f64) -> anyhow::Result<Vec<usize>> {
    let mut from = t.start(at);
    loop {
        let i = t
            .find(pid_, from, |p| matches(p, Select::NoPusi))
            .ok_or_else(|| none_found(pid_, at, "permutation"))?;
        if let Some(j) = t.next_of(pid_, i)
            && matches(t.slot(j), Select::NoPusi)
        {
            let a: [u8; PACKET] = t.slot(i).try_into()?;
            let b: [u8; PACKET] = t.slot(j).try_into()?;
            t.slot_mut(i).copy_from_slice(&b);
            t.slot_mut(j).copy_from_slice(&a);
            return Ok(vec![i, j]);
        }
        from = i + 1;
    }
}

fn cut(
    t: &mut Ts<'_>,
    pid_: u16,
    at: f64,
    seconds: f64,
    whole_pes: bool,
) -> anyhow::Result<Vec<usize>> {
    let (mut s, mut e) = (t.start(at), t.start(at + seconds));
    if whole_pes {
        s = t
            .find(pid_, s, pusi)
            .ok_or_else(|| none_found(pid_, at, "début de PES"))?;
        e = t.find(pid_, e, pusi).unwrap_or(t.count);
    }
    let removed = t.of_pid(pid_, s, e);
    if removed.is_empty() {
        bail!("aucun paquet du PID {} entre {s} et {e}", hex(pid_));
    }
    t.remove_renumbered(pid_, &removed);
    Ok(removed)
}

fn keep_one_in(
    t: &mut Ts<'_>,
    pid_: u16,
    at: f64,
    seconds: f64,
    n: u32,
) -> anyhow::Result<Vec<usize>> {
    let n = usize::try_from(n)?.max(1);
    let (s, e) = (t.start(at), t.start(at + seconds));
    let list = t.of_pid(pid_, s, e);
    // Unités : un paquet à PUSI et ses suites.
    let mut units: Vec<Vec<usize>> = Vec::new();
    for i in list {
        if pusi(t.slot(i)) || units.is_empty() {
            units.push(vec![i]);
        } else if let Some(u) = units.last_mut() {
            u.push(i);
        }
    }
    let removed: Vec<usize> = units
        .iter()
        .enumerate()
        .filter(|(k, _)| k % n != 0)
        .flat_map(|(_, u)| u.iter().copied())
        .collect();
    if removed.is_empty() {
        bail!("aucune unité du PID {} à retirer", hex(pid_));
    }
    t.remove_renumbered(pid_, &removed);
    Ok(removed)
}

fn table_id_op(t: &mut Ts<'_>, pid_: u16, at: f64, table_id: u8) -> anyhow::Result<Vec<usize>> {
    let i = t
        .find(pid_, t.start(at), |p| !sections_in(p).is_empty())
        .ok_or_else(|| none_found(pid_, at, "section"))?;
    let (off, len) = sections_in(t.slot(i))[0];
    let p = t.slot_mut(i);
    if p[off + 1] & 0x80 == 0 {
        bail!("paquet {i} : section courte, CRC non recalculable");
    }
    p[off] = table_id;
    let crc = crc32_mpeg2(&p[off..off + len - 4]);
    p[off + len - 4..off + len].copy_from_slice(&crc.to_be_bytes());
    Ok(vec![i])
}

fn scramble(t: &mut Ts<'_>, pid_: u16, at: f64, seconds: f64) -> anyhow::Result<Vec<usize>> {
    let s = t.start(at);
    let list: Vec<usize> = if seconds > 0.0 {
        t.of_pid(pid_, s, t.start(at + seconds))
            .into_iter()
            .filter(|&i| has_payload(t.slot(i)))
            .collect()
    } else {
        t.find(pid_, s, has_payload).into_iter().collect()
    };
    if list.is_empty() {
        return Err(none_found(pid_, at, "charge utile"));
    }
    for &i in &list {
        let p = t.slot_mut(i);
        p[3] = p[3] & 0x3F | 0x80;
    }
    Ok(list)
}

fn crc(t: &mut Ts<'_>, pid_: u16, table_id: u8, at: f64) -> anyhow::Result<Vec<usize>> {
    let has = |p: &[u8]| sections_in(p).iter().any(|&(o, _)| p[o] == table_id);
    let i = t
        .find(pid_, t.start(at), has)
        .ok_or_else(|| none_found(pid_, at, &format!("table {table_id:#04x}")))?;
    let (off, len) = sections_in(t.slot(i))
        .into_iter()
        .find(|&(o, _)| t.slot(i)[o] == table_id)
        .context("section introuvable")?;
    t.slot_mut(i)[off + len - 1] ^= 0xFF;
    Ok(vec![i])
}

/// Débuts de PES horodatés du PID : (paquet, PTS).
fn pes_starts(t: &Ts<'_>, pid_: u16, from: usize) -> Vec<(usize, u64)> {
    t.of_pid(pid_, from, t.count)
        .into_iter()
        .filter_map(|i| pes_pts(t.slot(i)).map(|v| (i, v)))
        .collect()
}

fn pts_gap(t: &mut Ts<'_>, pid_: u16, at: f64, ms: u32) -> anyhow::Result<Vec<usize>> {
    const PTS_WRAP: u64 = 1 << 33;
    let starts = pes_starts(t, pid_, t.start(at));
    let Some(&(_, pts0)) = starts.first() else {
        return Err(none_found(pid_, at, "PES horodaté"));
    };
    let want = u64::from(ms) * 90;
    let gap = |k: usize| (starts[k].1 + PTS_WRAP - pts0) % PTS_WRAP;
    let k = (2..starts.len())
        .take_while(|&k| gap(k - 1) <= 2 * want)
        .min_by_key(|&k| gap(k).abs_diff(want))
        .ok_or_else(|| none_found(pid_, at, "intervalle de PTS"))?;
    let removed = t.of_pid(pid_, starts[1].0, starts[k].0);
    t.remove_renumbered(pid_, &removed);
    Ok(removed)
}

// ---------------------------------------------------------------------------------------------
// Prévision des occurrences (aide à l'écriture des attendus, contrôle du manifeste)
// ---------------------------------------------------------------------------------------------

/// Occurrence TR 101 290 prévue : code de l'indicateur, PID (`None` pour 1.1 et 1.2), paquet,
/// paquet du dernier événement pour un indicateur à intervalle, cause (« 1.1@1002 »).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Occurrence {
    pub ind: &'static str,
    pub pid: Option<u16>,
    pub packet: u64,
    pub since: Option<u64>,
    pub cause: Option<String>,
}

impl std::fmt::Display for Occurrence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} paquet {}", self.ind, self.packet)?;
        if let Some(p) = self.pid {
            write!(f, " PID {}", hex(p))?;
        }
        if let Some(s) = self.since {
            write!(f, " depuis {s}")?;
        }
        if let Some(c) = &self.cause {
            write!(f, " cause {c}")?;
        }
        Ok(())
    }
}

/// Seuils de la norme (ticks de 27 MHz) : PAT et PMT 500 ms, PID manquant 5 s, PCR 40 ms,
/// discontinuité de PCR 100 ms, PTS 700 ms.
const PAT_TICKS: i64 = 500 * TICKS_PER_MS;
const PMT_TICKS: i64 = 500 * TICKS_PER_MS;
const PID_TICKS: i64 = 5_000 * TICKS_PER_MS;
const PCR_TICKS: i64 = 40 * TICKS_PER_MS;
const PCR_DISC_TICKS: i128 = 100 * 27_000;
const PTS_TICKS: i64 = 700 * TICKS_PER_MS;
/// Hystérésis de synchro : 3 octets faux pour perdre, 5 corrects pour acquérir.
const LOSE_AFTER: u32 = 3;
const GAIN_AFTER: u32 = 5;

/// Compteur d'un indicateur à intervalle : dernier événement (paquet, arrivée).
#[derive(Debug, Clone, Copy)]
struct Timer {
    since: u64,
    at: Option<i64>,
    limit: i64,
    fired: bool,
}

/// État de continuité d'un PID.
#[derive(Debug, Default)]
struct CcState {
    last: Option<u8>,
    dups: u32,
    /// Paquet du 1.1 à citer au premier paquet contrôlé après la perte de synchro.
    after_loss: Option<u64>,
    /// Paquet TEI à citer, et nombre de paquets contrôlés qui le citent encore.
    tei: Option<(u64, u8)>,
}

/// Prévision : les règles des Tâches 7 à 9 du plan M3, sur un fichier où chaque section tient
/// dans un paquet (le cas de `ts_tr` et de ses dérivés). 2.4 n'est pas prévu (droite des moindres
/// carrés sur 17 PCR) : ses attendus sont écrits à la main.
#[derive(Default)]
struct Forecast {
    out: Vec<Occurrence>,
    clock: ArrivalClock,
    out_of_sync: bool,
    bad: u32,
    good: u32,
    cc: HashMap<u16, CcState>,
    timers: BTreeMap<(&'static str, u16), Timer>,
    /// PID de PMT → programme.
    pmt_pids: BTreeMap<u16, u16>,
    /// PID d'ES → vidéo ou audio (contrôlé par 2.5).
    es: BTreeMap<u16, bool>,
    pcr_pids: BTreeSet<u16>,
    /// Dernier PCR de chaque PID de PCR : (paquet, valeur).
    last_pcr: HashMap<u16, (u64, u64)>,
    cat_seen: bool,
    scrambled_seen: BTreeSet<u16>,
}

/// Occurrences prévues d'un fichier (triées par paquet, puis code).
#[must_use]
pub fn forecast(ts: &[u8]) -> Vec<Occurrence> {
    let mut f = Forecast::default();
    for (i, raw) in ts.as_chunks::<PACKET>().0.iter().enumerate() {
        f.slot(i as u64, raw);
    }
    let mut out = f.out;
    out.sort_by(|a, b| (a.packet, a.ind, a.pid).cmp(&(b.packet, b.ind, b.pid)));
    out
}

impl Forecast {
    fn emit(&mut self, ind: &'static str, pid_: Option<u16>, packet: u64) {
        self.out.push(Occurrence {
            ind,
            pid: pid_,
            packet,
            since: None,
            cause: None,
        });
    }

    fn reset(&mut self, ind: &'static str, pid_: u16, i: u64, at: Option<i64>, limit: i64) {
        self.timers.insert(
            (ind, pid_),
            Timer {
                since: i,
                at,
                limit,
                fired: false,
            },
        );
    }

    /// Premier 1.4 du PID dans `[from, to]`.
    fn cc_error_in(&self, pid_: u16, from: u64, to: u64) -> Option<u64> {
        self.out
            .iter()
            .find(|o| o.ind == "1.4" && o.pid == Some(pid_) && (from..=to).contains(&o.packet))
            .map(|o| o.packet)
    }

    /// Hystérésis de synchro ; renvoie vrai si le créneau est analysé par les autres contrôles.
    fn sync(&mut self, i: u64, byte: u8) -> bool {
        let ok = byte == 0x47;
        if self.out_of_sync {
            self.good = if ok { self.good + 1 } else { 0 };
            if self.good < GAIN_AFTER {
                return false;
            }
            // Reprise au 5e créneau correct, analysé (choix consigné, préflight C4 a).
            self.out_of_sync = false;
            self.bad = 0;
            return true;
        }
        if ok {
            self.bad = 0;
            return true;
        }
        self.emit("1.2", None, i);
        self.bad += 1;
        if self.bad < LOSE_AFTER {
            return true;
        }
        self.emit("1.1", None, i);
        self.out_of_sync = true;
        self.good = 0;
        for st in self.cc.values_mut() {
            st.after_loss = Some(i);
        }
        false
    }

    fn timers(&mut self, i: u64, arrival: Option<i64>) {
        let Some(now) = arrival else {
            return;
        };
        // Aucune PAT avant la première arrivée : le compteur de 1.3 part de ce créneau (arbitrage
        // de T8, comme l'analyseur).
        if !self.timers.contains_key(&("1.3", 0)) {
            self.reset("1.3", 0, i, Some(now), PAT_TICKS);
        }
        let mut fired = Vec::new();
        for (&(ind, pid_), t) in &mut self.timers {
            match t.at {
                None => t.at = Some(now),
                Some(a) if !t.fired && now > a + t.limit => {
                    t.fired = true;
                    fired.push((ind, pid_, t.since));
                }
                Some(_) => {}
            }
        }
        for (ind, pid_, since) in fired {
            // 2.3a juste après une perte de continuité du PID de PCR : cause 1.4 (C18 : intervalle
            // [PCR précédent, paquet de l'occurrence]).
            let cause = (ind == "2.3a")
                .then(|| self.cc_error_in(pid_, since, i))
                .flatten()
                .map(|p| format!("1.4@{p}"));
            self.out.push(Occurrence {
                ind,
                pid: Some(pid_),
                packet: i,
                since: Some(since),
                cause,
            });
        }
    }

    fn slot(&mut self, i: u64, raw: &[u8]) {
        let analyzed = self.sync(i, raw[0]);
        let offset = i * PACKET as u64;
        if raw[0] == 0x47
            && let Some(v) = pcr_of(raw)
        {
            let pcr = ma_core::Pcr {
                base: v / 300,
                ext: u16::try_from(v % 300).unwrap_or(0),
            };
            self.clock.see(pid(raw), offset, pcr, discontinuity(raw));
        }
        let arrival = self.clock.arrival(offset);
        self.timers(i, arrival);
        let pid_ = pid(raw);
        if !analyzed {
            return;
        }
        // 2.1 : la norme n'exclut aucun PID, le paquet nul compris (comme l'analyseur).
        if raw[1] & 0x80 != 0 {
            self.emit("2.1", Some(pid_), i);
            self.cc.entry(pid_).or_default().tei = Some((i, 2));
        }
        if pid_ == NULL_PID {
            return;
        }
        self.continuity(i, raw);
        self.content(i, raw, arrival);
    }

    fn continuity(&mut self, i: u64, raw: &[u8]) {
        let pid_ = pid(raw);
        if !has_payload(raw) {
            return;
        }
        let cc = raw[3] & 0x0F;
        let disc = discontinuity(raw);
        let st = self.cc.entry(pid_).or_default();
        let mut cause = st.after_loss.take().map(|p| format!("1.1@{p}"));
        if let Some((p, n)) = st.tei {
            cause = cause.or(Some(format!("2.1@{p}")));
            st.tei = (n > 1).then_some((p, n - 1));
        }
        let error = match st.last {
            None => false,
            Some(_) if disc => false,
            Some(last) if cc == last => {
                st.dups += 1;
                st.dups >= 2
            }
            Some(last) if cc == (last + 1) & 0x0F => false,
            Some(_) => true,
        };
        if st.last.is_none_or(|last| cc != last) || disc {
            st.dups = 0;
        }
        st.last = Some(cc);
        if error {
            self.out.push(Occurrence {
                ind: "1.4",
                pid: Some(pid_),
                packet: i,
                since: None,
                cause,
            });
        }
    }

    fn content(&mut self, i: u64, raw: &[u8], arrival: Option<i64>) {
        let pid_ = pid(raw);
        let scrambled = raw[3] >> 6 != 0;
        if scrambled && !self.cat_seen && self.scrambled_seen.insert(pid_) {
            self.emit("2.6", Some(pid_), i);
        }
        if pid_ == 0 && scrambled {
            self.emit("1.3", Some(0), i);
        }
        if self.pmt_pids.contains_key(&pid_) && scrambled {
            self.emit("1.5", Some(pid_), i);
        }
        if !scrambled {
            for (off, len) in sections_in(raw) {
                self.section(i, pid_, &raw[off..off + len], arrival);
            }
        }
        if let Some(&av) = self.es.get(&pid_) {
            self.reset("1.6", pid_, i, arrival, PID_TICKS);
            if av && pusi(raw) && has_payload(raw) && (scrambled || pes_pts(raw).is_some()) {
                self.reset("2.5", pid_, i, arrival, PTS_TICKS);
            }
        }
        if self.pcr_pids.contains(&pid_)
            && let Some(v) = pcr_of(raw)
        {
            self.pcr(i, pid_, v, discontinuity(raw), arrival);
        }
    }

    fn pcr(&mut self, i: u64, pid_: u16, v: u64, disc: bool, arrival: Option<i64>) {
        if let Some((p, prev)) = self.last_pcr.get(&pid_).copied()
            && !disc
        {
            let mut d = i128::from(v) - i128::from(prev);
            if d > PCR_WRAP / 2 {
                d -= PCR_WRAP;
            } else if d < -PCR_WRAP / 2 {
                d += PCR_WRAP;
            }
            if !(0..=PCR_DISC_TICKS).contains(&d) {
                let cause = self.cc_error_in(pid_, p, i).map(|c| format!("1.4@{c}"));
                self.out.push(Occurrence {
                    ind: "2.3b",
                    pid: Some(pid_),
                    packet: i,
                    since: None,
                    cause,
                });
            }
        }
        self.last_pcr.insert(pid_, (i, v));
        self.reset("2.3a", pid_, i, arrival, PCR_TICKS);
    }

    fn section(&mut self, i: u64, pid_: u16, s: &[u8], arrival: Option<i64>) {
        let table_id = s[0];
        let long = s[1] & 0x80 != 0;
        let crc_ok = crc32_mpeg2(s) == 0;
        match pid_ {
            0 if table_id != 0x00 => self.emit("1.3", Some(0), i),
            0 => {
                self.reset("1.3", 0, i, arrival, PAT_TICKS);
                if crc_ok && let Some(pat) = parse_pat(&ma_ts::testutil::section_of(s)) {
                    for (program, pmt) in pat.programs {
                        if self.pmt_pids.insert(pmt, program).is_none() {
                            self.reset("1.5", pmt, i, arrival, PMT_TICKS);
                        }
                    }
                }
            }
            1 if table_id != 0x01 => self.emit("2.6", Some(1), i),
            1 => self.cat_seen |= crc_ok,
            p if self.pmt_pids.contains_key(&p) && table_id == 0x02 => {
                self.reset("1.5", p, i, arrival, PMT_TICKS);
                if crc_ok && let Some(pmt) = parse_pmt(&ma_ts::testutil::section_of(s)) {
                    self.pcr_pids.insert(pmt.pcr_pid);
                    for st in &pmt.streams {
                        let av = matches!(
                            ma_ts::stream_kind(st.stream_type, &st.descriptors),
                            StreamKind::Video(_) | StreamKind::Audio(_)
                        );
                        if self.es.insert(st.pid, av).is_none() {
                            self.reset("1.6", st.pid, i, arrival, PID_TICKS);
                            if av {
                                self.reset("2.5", st.pid, i, arrival, PTS_TICKS);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        let checked = match pid_ {
            0 => table_id == 0x00,
            1 => table_id == 0x01,
            0x10 => matches!(table_id, 0x40 | 0x41),
            0x11 => matches!(table_id, 0x42 | 0x46 | 0x4A),
            0x12 => (0x4E..=0x6F).contains(&table_id),
            0x14 => table_id == 0x73,
            p => self.pmt_pids.contains_key(&p) && table_id == 0x02,
        };
        // 2.2 : sections longues de ces tables, et la TOT (section courte à CRC).
        if checked && (long || table_id == 0x73) && !crc_ok {
            self.emit("2.2", Some(pid_), i);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Rapport d'injection
// ---------------------------------------------------------------------------------------------

/// Description d'un créneau : PID, compteur, drapeaux.
fn describe(ts: &[u8], i: usize) -> String {
    let p = &ts[i * PACKET..(i + 1) * PACKET];
    let mut d = format!(
        "{i} PID {} cc {:2}{}{}{}",
        hex(pid(p)),
        p[3] & 0x0F,
        if pusi(p) { " PUSI" } else { "" },
        if has_payload(p) { "" } else { " sans charge" },
        if p[0] == 0x47 { "" } else { " synchro fausse" }
    );
    if let Some(v) = pcr_of(p) {
        let _ = write!(d, " PCR {v}");
    }
    if let Some(v) = pes_pts(p) {
        let _ = write!(d, " PTS {v}");
    }
    d
}

/// Rapport d'injection : paquets réels de chaque opération et PID des paquets touchés (état du
/// fichier injecté), créneaux voisins utiles, puis occurrences prévues (hors 2.4).
#[must_use]
pub fn report(ts: &[u8], ops: &[Inject], applied: &[Applied]) -> String {
    const SHOWN: usize = 6;
    let mut r = String::new();
    let count = ts.len() / PACKET;
    let _ = writeln!(r, "{count} paquets");
    for (op, a) in ops.iter().zip(applied) {
        let _ = writeln!(r, "#{} {op:?} : {} paquet(s)", a.op, a.packets.len());
        for (k, (&p, &pid_)) in a.packets.iter().zip(&a.pids).enumerate() {
            if k == SHOWN && a.packets.len() > SHOWN + 1 {
                let _ = writeln!(r, "    … {} de plus", a.packets.len() - SHOWN - 1);
            }
            if k >= SHOWN && k + 1 < a.packets.len() {
                continue;
            }
            let i = usize::try_from(p).unwrap_or(usize::MAX);
            let next = (i + 1..count).find(|&j| pid(&ts[j * PACKET..(j + 1) * PACKET]) == pid_);
            let _ = writeln!(
                r,
                "    {} (PID visé {}) ; suivant du PID : {}",
                describe(ts, i),
                hex(pid_),
                next.map_or_else(|| "aucun".into(), |j| describe(ts, j))
            );
        }
        // Trou de PTS : intervalle entre les PES qui encadrent les PES retirés.
        if let Inject::PtsGap { pid: pid_, .. } = op
            && let (Some(&first), Some(&last)) = (a.packets.first(), a.packets.last())
        {
            let pts_at = |i: usize| {
                let p = &ts[i * PACKET..(i + 1) * PACKET];
                (pid(p) == *pid_).then(|| pes_pts(p)).flatten()
            };
            let (first, last) = (
                usize::try_from(first).unwrap_or(0),
                usize::try_from(last).unwrap_or(0),
            );
            let before = (0..first).rev().find_map(|i| pts_at(i).map(|v| (i, v)));
            let after = (last + 1..count).find_map(|i| pts_at(i).map(|v| (i, v)));
            if let (Some((i, a)), Some((j, b))) = (before, after) {
                let _ = writeln!(
                    r,
                    "    intervalle de PTS : {} ms (PES {i} → {j})",
                    b.wrapping_sub(a) / 90
                );
            }
        }
        // Synchro perdue : créneaux non analysés jusqu'à la reprise (5e correct).
        if let Inject::Sync { count: n, .. } = op
            && *n >= LOSE_AFTER
            && let Some(&first) = a.packets.first()
        {
            let lost = usize::try_from(first).unwrap_or(0) + LOSE_AFTER as usize - 1;
            let _ = writeln!(r, "    créneaux de la perte à la reprise :");
            for j in lost..(lost + GAIN_AFTER as usize + 1).min(count) {
                let _ = writeln!(r, "      {}", describe(ts, j));
            }
        }
    }
    let _ = writeln!(r, "occurrences prévues (hors 2.4) :");
    for o in forecast(ts) {
        let _ = writeln!(r, "    {o}");
    }
    r
}

#[cfg(test)]
#[allow(clippy::cast_possible_truncation)]
mod tests {
    use super::*;
    use ma_ts::testutil::{AfSpec, packet, pat, pes_bytes_with_id, pmt, psi_packets};

    /// Débit du multiplex synthétique : 1 000 paquets par seconde (1 paquet = 1 ms).
    const RATE: u64 = 1_504_000;
    const PACKETS: usize = 4_000;
    const PTS0: u64 = 90_000;

    /// Multiplex synthétique CBR : PAT (paquet 100k) et PMT (100k + 1), vidéo 0x100 sur les
    /// paquets ≡ 3 (mod 4), avec un PCR exact sur les paquets ≡ 5 (mod 30) ; audio 0x101 en PES de
    /// 24 ms (3 paquets : 24k + 2 avec PUSI et PTS, 24k + 6, 24k + 10 avec bourrage d'adaptation),
    /// paquets nuls ailleurs.
    fn synth() -> Vec<u8> {
        let pat = pat(1, 0, &[(1, 0x1000)]);
        let pmt = pmt(
            1,
            0,
            0x100,
            &[],
            &[(0x1B, 0x100, &[][..]), (0x03, 0x101, &[][..])],
        );
        let mut cc = [0u8; 3];
        let mut next = |k: usize| {
            let c = cc[k];
            cc[k] = (c + 1) & 0x0F;
            c
        };
        let (mut pat_counter, mut table_counter) = (0u8, 0u8);
        let mut out = Vec::with_capacity(PACKETS * PACKET);
        for i in 0..PACKETS {
            let p = if i % 100 == 0 {
                pat_counter = (pat_counter + 1) & 0x0F;
                psi_packets(0, &pat, pat_counter)[0]
            } else if i % 100 == 1 {
                table_counter = (table_counter + 1) & 0x0F;
                psi_packets(0x1000, &pmt, table_counter)[0]
            } else if i % 24 == 2 {
                let pts = PTS0 + 90 * i as u64;
                let pes = pes_bytes_with_id(0xC0, Some(pts), None, &[0x55; 400], 0);
                packet(0x101, true, next(1), None, &pes)
            } else if i % 24 == 6 {
                packet(0x101, false, next(1), None, &[0x66; 184])
            } else if i % 24 == 10 {
                packet(0x101, false, next(1), Some(AfSpec::default()), &[0x77; 100])
            } else if i % 30 == 5 {
                let pcr = ma_core::Pcr {
                    base: i as u64 * 27_000 / 300,
                    ext: 0,
                };
                let af = AfSpec {
                    pcr: Some(pcr),
                    ..AfSpec::default()
                };
                packet(0x100, i % 120 == 5, next(0), Some(af), &[0x11; 170])
            } else if i % 4 == 3 {
                packet(0x100, false, next(0), None, &[0x22; 184])
            } else {
                packet(0x1FFF, false, 0, None, &[])
            };
            out.extend_from_slice(&p);
        }
        out
    }

    fn slot(ts: &[u8], i: usize) -> &[u8] {
        &ts[i * PACKET..(i + 1) * PACKET]
    }

    fn slot_mut(ts: &mut [u8], i: usize) -> &mut [u8] {
        &mut ts[i * PACKET..(i + 1) * PACKET]
    }

    fn pid_at(ts: &[u8], i: usize) -> u16 {
        pid(slot(ts, i))
    }

    fn cc_at(ts: &[u8], i: usize) -> u8 {
        slot(ts, i)[3] & 0x0F
    }

    fn pcrs(ts: &[u8], pid_: u16) -> Vec<(usize, u64)> {
        (0..ts.len() / PACKET)
            .filter(|&i| pid_at(ts, i) == pid_)
            .filter_map(|i| pcr_of(slot(ts, i)).map(|v| (i, v)))
            .collect()
    }

    fn packets_of(ts: &[u8], pid_: u16) -> Vec<usize> {
        (0..ts.len() / PACKET)
            .filter(|&i| pid_at(ts, i) == pid_)
            .collect()
    }

    fn run(ops: &[Inject]) -> (Vec<u8>, Vec<Applied>) {
        let mut ts = synth();
        let applied = apply(&mut ts, RATE, ops).unwrap();
        (ts, applied)
    }

    fn all_ops() -> Vec<Inject> {
        vec![
            Inject::Sync { at: 0.05, count: 3 },
            Inject::Drop {
                pid: 0x101,
                at: 0.2,
                select: Select::NoPusi,
            },
            Inject::Dup {
                pid: 0x101,
                at: 0.4,
                times: 2,
            },
            Inject::Swap {
                pid: 0x100,
                at: 0.6,
            },
            Inject::Discontinuity {
                pid: 0x101,
                at: 0.8,
                skip: 5,
            },
            Inject::Cut {
                pid: 0x101,
                at: 1.0,
                seconds: 0.3,
                whole_pes: true,
            },
            Inject::KeepOneIn {
                pid: 0,
                at: 1.5,
                seconds: 0.8,
                n: 4,
            },
            Inject::TableId {
                pid: 0x1000,
                at: 2.4,
                table_id: 0x04,
            },
            Inject::Scramble {
                pid: 0x101,
                at: 2.5,
                seconds: 0.1,
            },
            Inject::Tei {
                pid: 0x100,
                at: 2.7,
                cc_shift: 5,
            },
            Inject::Crc {
                pid: 0,
                table_id: 0,
                at: 2.8,
            },
            Inject::PcrRemove {
                pid: 0x100,
                at: 2.9,
            },
            Inject::PcrShift {
                pid: 0x100,
                at: 3.1,
                ticks: 16,
            },
            Inject::PcrJump {
                pid: 0x100,
                at: 3.3,
                ms: 500,
                discontinuity: false,
            },
            Inject::PtsGap {
                pid: 0x101,
                at: 3.4,
                ms: 100,
            },
            Inject::RemoveAll { pid: 0x1000 },
        ]
    }

    #[test]
    fn injections_preserve_size_and_cadence() {
        let src = synth();
        let (ts, applied) = run(&all_ops());
        assert_eq!(ts.len(), src.len());
        assert_eq!(applied.len(), all_ops().len());
        let touched: std::collections::BTreeSet<u64> =
            applied.iter().flat_map(|a| a.packets.clone()).collect();
        for i in 0..PACKETS {
            let (a, b) = (slot(&src, i), slot(&ts, i));
            if touched.contains(&(i as u64)) {
                continue;
            }
            if a != b {
                // Hors paquets touchés, seuls changent les compteurs renumérotés et les PCR décalés
                // par le saut (le même PID, à la même position).
                assert_eq!(pid(a), pid(b), "paquet {i}");
            }
        }
        // Cadence des PCR : chaque PCR reste à sa position, sauf le PCR retiré.
        let before: Vec<usize> = pcrs(&src, 0x100).iter().map(|p| p.0).collect();
        let after: Vec<usize> = pcrs(&ts, 0x100).iter().map(|p| p.0).collect();
        let removed: Vec<usize> = before
            .iter()
            .copied()
            .filter(|i| !after.contains(i))
            .collect();
        assert_eq!(removed.len(), 1, "{removed:?}");
        assert!(after.iter().all(|i| before.contains(i)));
    }

    /// Seuls les paquets du PID vidéo perdent leur indicateur, et rien d'autre ne change.
    #[test]
    fn rai_cleared_only_on_video_pid() {
        let mut src = synth();
        let mut set = Vec::new();
        for pid_ in [0x100, 0x101] {
            for i in packets_of(&src, pid_) {
                if af_len(slot(&src, i)).is_some_and(|l| l >= 1) {
                    slot_mut(&mut src, i)[5] |= 0x40;
                    set.push((pid_, i));
                }
            }
        }
        let video: Vec<usize> = set.iter().filter(|s| s.0 == 0x100).map(|s| s.1).collect();
        assert!(!video.is_empty() && video.len() < set.len());
        let mut ts = src.clone();
        let applied = apply(&mut ts, RATE, &[Inject::RandomAccessClear { pid: 0x100 }]).unwrap();
        assert_eq!(
            applied[0].packets,
            video.iter().map(|&i| i as u64).collect::<Vec<_>>()
        );
        for i in 0..PACKETS {
            let mut want = slot(&src, i).to_vec();
            if video.contains(&i) {
                want[5] &= !0x40;
            }
            assert_eq!(slot(&ts, i), want, "paquet {i}");
        }
        assert!(apply(&mut ts, RATE, &[Inject::RandomAccessClear { pid: 0x100 }]).is_err());
    }

    #[test]
    fn drop_becomes_null_and_keeps_pcr_cadence() {
        let src = synth();
        let (ts, applied) = run(&[Inject::Drop {
            pid: 0x101,
            at: 0.2,
            select: Select::NoPusi,
        }]);
        assert_eq!(applied[0].pids, vec![0x101]);
        let p = applied[0].packets[0] as usize;
        assert!(p >= 200);
        assert_eq!(pid_at(&src, p), 0x101);
        assert_eq!(slot(&src, p)[1] & 0x40, 0, "sans PUSI");
        assert_eq!(pid_at(&ts, p), NULL_PID);
        for i in (0..PACKETS).filter(|&i| i != p) {
            assert_eq!(slot(&src, i), slot(&ts, i), "paquet {i}");
        }
        assert_eq!(pcrs(&src, 0x100), pcrs(&ts, 0x100));
        // Un PCR retiré avec son paquet : le paquet porteur devient nul, les autres PCR restent.
        let (ts, applied) = run(&[Inject::Drop {
            pid: 0x100,
            at: 1.0,
            select: Select::Pcr,
        }]);
        let p = applied[0].packets[0] as usize;
        assert_eq!(pid_at(&ts, p), NULL_PID);
        let mut want = pcrs(&src, 0x100);
        want.retain(|x| x.0 != p);
        assert_eq!(pcrs(&ts, 0x100), want);
    }

    #[test]
    fn dup_uses_following_nulls() {
        let src = synth();
        let (ts, applied) = run(&[Inject::Dup {
            pid: 0x101,
            at: 0.4,
            times: 2,
        }]);
        let a = &applied[0];
        assert_eq!(a.packets.len(), 3);
        assert_eq!(a.pids, vec![0x101; 3]);
        let [orig, c1, c2] = [0, 1, 2].map(|k| a.packets[k] as usize);
        assert!(orig < c1 && c1 < c2);
        for c in [c1, c2] {
            assert_eq!(pid_at(&src, c), NULL_PID, "un paquet nul est remplacé");
            assert_eq!(slot(&ts, c), slot(&src, orig), "copie identique");
        }
        // Les copies précèdent le paquet suivant du PID : la suite est orig, copie, copie, suivant.
        let list = packets_of(&ts, 0x101);
        let k = list.iter().position(|&i| i == orig).unwrap();
        assert_eq!(&list[k..k + 3], &[orig, c1, c2]);
        assert_eq!(cc_at(&ts, list[k + 3]), (cc_at(&ts, orig) + 1) & 0x0F);
        // Premier paquet convenable après 0,4 s : 414 = 24 × 17 + 6 (nuls en 416 et 417).
        assert_eq!(orig, 414);
    }

    #[test]
    fn cut_renumbers_cc() {
        let src = synth();
        let (ts, applied) = run(&[Inject::Cut {
            pid: 0x101,
            at: 1.0,
            seconds: 0.3,
            whole_pes: true,
        }]);
        let removed: Vec<usize> = applied[0].packets.iter().map(|&p| p as usize).collect();
        assert_eq!(removed.first().map(|p| p % 24), Some(2), "début de PES");
        assert!(removed.iter().all(|&p| pid_at(&ts, p) == NULL_PID));
        assert!(removed.iter().all(|&p| pid_at(&src, p) == 0x101));
        let end = *removed.last().unwrap();
        // Fin : le paquet qui précède le premier début de PES à 1,3 s ou après.
        let resume = (end + 1..PACKETS)
            .find(|&i| pid_at(&ts, i) == 0x101)
            .unwrap();
        assert_eq!(resume % 24, 2);
        assert!((1_300..1_324).contains(&resume));
        // Compteurs continus d'un bout à l'autre du PID.
        let list = packets_of(&ts, 0x101);
        for w in list.windows(2) {
            assert_eq!(cc_at(&ts, w[1]), (cc_at(&ts, w[0]) + 1) & 0x0F, "{w:?}");
        }
        // Sans `whole_pes`, la coupe suit exactement la fenêtre de temps.
        let (_, applied) = run(&[Inject::Cut {
            pid: 0,
            at: 1.0,
            seconds: 0.5,
            whole_pes: false,
        }]);
        assert_eq!(applied[0].packets, vec![1_000, 1_100, 1_200, 1_300, 1_400]);
    }

    #[test]
    fn crc_flips_only_the_crc() {
        let src = synth();
        let (ts, applied) = run(&[Inject::Crc {
            pid: 0,
            table_id: 0x00,
            at: 0.95,
        }]);
        let p = applied[0].packets[0] as usize;
        assert_eq!(p, 1_000);
        let diff: Vec<usize> = (0..PACKET)
            .filter(|&k| slot(&src, p)[k] != slot(&ts, p)[k])
            .collect();
        // PAT : pointer_field en 4, section de 12 + 4 octets à partir de 5 ; CRC aux octets 17 à 20.
        assert_eq!(diff.len(), 1);
        assert!((17..21).contains(&diff[0]), "{diff:?}");
        assert_ne!(ma_ts::crc32_mpeg2(&slot(&ts, p)[5..21]), 0);
        assert_eq!(ma_ts::crc32_mpeg2(&slot(&src, p)[5..21]), 0);
        // Une table absente du PID est une erreur.
        let mut ts = synth();
        assert!(
            apply(
                &mut ts,
                RATE,
                &[Inject::Crc {
                    pid: 0,
                    table_id: 0x4A,
                    at: 0.0
                }]
            )
            .is_err()
        );
    }

    #[test]
    fn table_id_recomputes_crc() {
        let src = synth();
        let (ts, applied) = run(&[Inject::TableId {
            pid: 0,
            at: 0.5,
            table_id: 0x02,
        }]);
        let p = applied[0].packets[0] as usize;
        assert_eq!(p, 500);
        let (a, b) = (slot(&src, p), slot(&ts, p));
        assert_eq!(b[5], 0x02);
        assert_eq!(ma_ts::crc32_mpeg2(&b[5..21]), 0, "CRC recalculé");
        assert_eq!(&a[6..17], &b[6..17], "corps inchangé");
    }

    #[test]
    fn pcr_shift_changes_only_that_pcr() {
        let src = synth();
        let (ts, applied) = run(&[Inject::PcrShift {
            pid: 0x100,
            at: 1.0,
            ticks: 11,
        }]);
        let p = applied[0].packets[0] as usize;
        assert_eq!(p, 1_025);
        let (a, b) = (pcrs(&src, 0x100), pcrs(&ts, 0x100));
        for (x, y) in a.iter().zip(&b) {
            assert_eq!(x.0, y.0);
            let want = if x.0 == p { x.1 + 11 } else { x.1 };
            assert_eq!(y.1, want, "PCR du paquet {}", x.0);
        }
        // Seuls les octets du PCR changent.
        let diff: Vec<usize> = (0..PACKET)
            .filter(|&k| slot(&src, p)[k] != slot(&ts, p)[k])
            .collect();
        assert!(diff.iter().all(|k| (6..12).contains(k)), "{diff:?}");
        // Retrait du PCR : indicateur à 0, octets en bourrage, charge utile intacte.
        let (ts, applied) = run(&[Inject::PcrRemove {
            pid: 0x100,
            at: 1.0,
        }]);
        let p = applied[0].packets[0] as usize;
        let b = slot(&ts, p);
        assert_eq!(pcr_of(b), None);
        assert_eq!(b[5] & 0x10, 0);
        assert!(b[6..12].iter().all(|&x| x == 0xFF));
        assert_eq!(&b[12..], &slot(&src, p)[12..]);
    }

    #[test]
    fn pcr_jump_shifts_all_following() {
        let src = synth();
        let (ts, applied) = run(&[Inject::PcrJump {
            pid: 0x100,
            at: 2.0,
            ms: -200,
            discontinuity: true,
        }]);
        let p = applied[0].packets[0] as usize;
        assert_eq!(p, 2_015);
        for (x, y) in pcrs(&src, 0x100).iter().zip(&pcrs(&ts, 0x100)) {
            let want = if x.0 >= p { x.1 - 200 * 27_000 } else { x.1 };
            assert_eq!(y.1, want, "PCR du paquet {}", x.0);
        }
        assert_ne!(slot(&ts, p)[5] & 0x80, 0, "discontinuity_indicator");
        let flagged = (0..PACKETS)
            .filter(|&i| pid_at(&ts, i) == 0x100)
            .filter(|&i| slot(&ts, i)[3] & 0x20 != 0 && slot(&ts, i)[5] & 0x80 != 0)
            .count();
        assert_eq!(flagged, 1, "seul le paquet du saut porte l'indicateur");
    }

    #[test]
    fn pts_gap_hits_the_requested_interval() {
        for (ms, want_ms) in [(600, 600), (800, 792)] {
            let (ts, applied) = run(&[Inject::PtsGap {
                pid: 0x101,
                at: 1.0,
                ms,
            }]);
            let starts: Vec<(usize, u64)> = packets_of(&ts, 0x101)
                .into_iter()
                .filter_map(|i| pes_pts(slot(&ts, i)).map(|v| (i, v)))
                .collect();
            let gaps: Vec<u64> = starts.windows(2).map(|w| (w[1].1 - w[0].1) / 90).collect();
            assert_eq!(gaps.iter().filter(|&&g| g != 24).count(), 1, "{gaps:?}");
            assert!(gaps.contains(&want_ms), "{ms} : {gaps:?}");
            // PES entiers retirés : tous les paquets retirés sont de 0x101, et le premier ouvre un PES.
            let removed = &applied[0].packets;
            assert_eq!(removed[0] % 24, 2);
            assert_eq!(removed.len() % 3, 0);
            let list = packets_of(&ts, 0x101);
            for w in list.windows(2) {
                assert_eq!(cc_at(&ts, w[1]), (cc_at(&ts, w[0]) + 1) & 0x0F);
            }
        }
    }

    #[test]
    fn apply_is_deterministic() {
        let (a, ra) = run(&all_ops());
        let (b, rb) = run(&all_ops());
        assert_eq!(a, b);
        assert_eq!(ra, rb);
        assert_ne!(a, synth());
    }

    #[test]
    fn other_ops_touch_what_they_say() {
        let src = synth();
        // Synchro : octets 0x47 remplacés, PID des créneaux rapportés.
        let (ts, a) = run(&[Inject::Sync { at: 0.05, count: 3 }]);
        assert_eq!(a[0].packets, vec![50, 51, 52]);
        assert_eq!(a[0].pids, vec![0x101, 0x100, NULL_PID]);
        assert!((50..53).all(|i| slot(&ts, i)[0] != 0x47));
        // Permutation de deux paquets consécutifs du PID.
        let (ts, a) = run(&[Inject::Swap {
            pid: 0x101,
            at: 0.3,
        }]);
        let [p, q] = [0, 1].map(|k| a[0].packets[k] as usize);
        assert_eq!((slot(&ts, p), slot(&ts, q)), (slot(&src, q), slot(&src, p)));
        // Saut annoncé : indicateur posé sur un paquet à champ d'adaptation, compteurs décalés de 5.
        let (ts, a) = run(&[Inject::Discontinuity {
            pid: 0x101,
            at: 0.3,
            skip: 5,
        }]);
        let p = a[0].packets[0] as usize;
        assert_eq!(p % 24, 10);
        assert_ne!(slot(&ts, p)[5] & 0x80, 0);
        for i in packets_of(&ts, 0x101) {
            let want = if i >= p {
                (cc_at(&src, i) + 5) & 0x0F
            } else {
                cc_at(&src, i)
            };
            assert_eq!(cc_at(&ts, i), want);
        }
        // Une PAT sur quatre gardée : compteurs renumérotés.
        let (ts, a) = run(&[Inject::KeepOneIn {
            pid: 0,
            at: 1.0,
            seconds: 1.0,
            n: 4,
        }]);
        assert_eq!(
            a[0].packets,
            vec![1_100, 1_200, 1_300, 1_500, 1_600, 1_700, 1_900]
        );
        let list = packets_of(&ts, 0);
        for w in list.windows(2) {
            assert_eq!(cc_at(&ts, w[1]), (cc_at(&ts, w[0]) + 1) & 0x0F);
        }
        // Embrouillage : paquets à charge utile de la fenêtre, `scrambling_control = 10`.
        let (ts, a) = run(&[Inject::Scramble {
            pid: 0x101,
            at: 1.0,
            seconds: 0.05,
        }]);
        assert_eq!(a[0].packets, vec![1_010, 1_014, 1_018, 1_034, 1_038, 1_042]);
        assert!(
            a[0].packets
                .iter()
                .all(|&p| slot(&ts, p as usize)[3] >> 6 == 2)
        );
        let (_, a) = run(&[Inject::Scramble {
            pid: 0,
            at: 1.0,
            seconds: 0.0,
        }]);
        assert_eq!(a[0].packets, vec![1_000]);
        // TEI et compteur décalé du seul paquet touché.
        let (ts, a) = run(&[Inject::Tei {
            pid: 0x101,
            at: 1.0,
            cc_shift: 5,
        }]);
        let p = a[0].packets[0] as usize;
        assert_ne!(slot(&ts, p)[1] & 0x80, 0);
        assert_eq!(cc_at(&ts, p), (cc_at(&src, p) + 5) & 0x0F);
        let next = packets_of(&ts, 0x101).into_iter().find(|&i| i > p).unwrap();
        assert_eq!(cc_at(&ts, next), cc_at(&src, next));
        // Tout un PID retiré.
        let (ts, a) = run(&[Inject::RemoveAll { pid: 0x1000 }]);
        assert_eq!(a[0].packets.len(), 40);
        assert_eq!(packets_of(&ts, 0x1000), Vec::<usize>::new());
        // Aucun paquet ne convient : erreur explicite.
        let mut ts = synth();
        let err = apply(
            &mut ts,
            RATE,
            &[Inject::Drop {
                pid: 0x555,
                at: 0.0,
                select: Select::Any,
            }],
        )
        .unwrap_err();
        assert!(format!("{err:#}").contains("0x0555"), "{err:#}");
    }

    #[test]
    fn inject_ops_parse_from_toml() {
        #[derive(serde::Deserialize)]
        struct Doc {
            inject: Vec<Inject>,
        }
        let doc: Doc = toml::from_str(
            r#"
            [[inject]]
            op = "sync"
            at = 0.188
            count = 1
            [[inject]]
            op = "drop"
            pid = 0x101
            at = 2.0
            select = "no_pusi"
            [[inject]]
            op = "pcr_jump"
            pid = 0x100
            at = 8.0
            ms = -200
            discontinuity = false
            [[inject]]
            op = "remove_all"
            pid = 0x0001
            "#,
        )
        .unwrap();
        assert_eq!(
            doc.inject,
            vec![
                Inject::Sync {
                    at: 0.188,
                    count: 1
                },
                Inject::Drop {
                    pid: 0x101,
                    at: 2.0,
                    select: Select::NoPusi
                },
                Inject::PcrJump {
                    pid: 0x100,
                    at: 8.0,
                    ms: -200,
                    discontinuity: false
                },
                Inject::RemoveAll { pid: 1 },
            ]
        );
    }

    /// Report de T7 : la norme n'exclut aucun PID de 2.1, et l'analyseur le compte sur 0x1FFF.
    #[test]
    fn forecast_counts_tei_on_null_packets() {
        let mut ts = synth();
        let i = 4;
        assert_eq!(pid_at(&ts, i), NULL_PID);
        ts[i * PACKET + 1] |= 0x80;
        let got: Vec<_> = forecast(&ts)
            .into_iter()
            .filter(|o| o.ind == "2.1")
            .collect();
        assert_eq!(
            got,
            vec![Occurrence {
                ind: "2.1",
                pid: Some(NULL_PID),
                packet: 4,
                since: None,
                cause: None,
            }]
        );
    }

    /// Arbitrage de T8 : sans PAT, le compteur de 1.3 part de la première arrivée (paquet 65,
    /// troisième PCR, arrivée 60 ms), comme dans l'analyseur ; 1.3 au premier paquet dont
    /// l'arrivée dépasse 560 ms.
    #[test]
    fn forecast_pat_counter_starts_at_first_arrival() {
        let mut ts = synth();
        for i in packets_of(&ts, 0) {
            slot_mut(&mut ts, i).copy_from_slice(&null_packet());
        }
        let pat: Vec<_> = forecast(&ts)
            .into_iter()
            .filter(|o| o.ind == "1.3")
            .collect();
        assert_eq!(
            pat.first(),
            Some(&Occurrence {
                ind: "1.3",
                pid: Some(0),
                packet: 566,
                since: Some(65),
                cause: None,
            }),
            "{pat:?}"
        );
        assert_eq!(pat.len(), 1, "{pat:?}");
    }

    /// `tr_flood` : un paquet à charge utile sur `every` a son seul compteur décalé ; chaque
    /// défaut donne deux 1.4 (le paquet décalé, puis le suivant du PID), rien d'autre.
    #[test]
    fn cc_every_shifts_one_payload_packet_in_k() {
        let mut ts = synth();
        let before = ts.clone();
        let ops = [Inject::CcEvery {
            pid: 0x100,
            at: 0.5,
            every: 3,
            cc_shift: 8,
        }];
        let applied = apply(&mut ts, RATE, &ops).unwrap();
        let hit: Vec<usize> = applied[0].packets.iter().map(|&i| i as usize).collect();
        let video: Vec<usize> = packets_of(&before, 0x100)
            .into_iter()
            .filter(|&i| i >= 500)
            .collect();
        let want: Vec<usize> = video.iter().step_by(3).copied().collect();
        assert_eq!(hit, want);
        for &i in &hit {
            assert_eq!(cc_at(&ts, i), (cc_at(&before, i) + 8) & 0x0F);
        }
        // Le multiplex synthétique a ses propres occurrences (2.5 : vidéo sans PTS) : seules
        // s'ajoutent les 1.4 de 0x100, deux par défaut (une si le dernier paquet est touché).
        let (cc, other): (Vec<_>, Vec<_>) = forecast(&ts).into_iter().partition(|o| o.ind == "1.4");
        assert_eq!(other, forecast(&before));
        assert!(cc.iter().all(|o| o.pid == Some(0x100)), "{cc:?}");
        let last = *video.last().unwrap();
        let defects = hit.len() * 2 - usize::from(hit.last() == Some(&last));
        assert_eq!(cc.len(), defects);
        // Garde-fous : un défaut par paquet, décalage qui n'imite ni un doublon ni la suite.
        for (every, cc_shift) in [(1, 8), (3, 1), (3, 15), (3, 0)] {
            let op = Inject::CcEvery {
                pid: 0x100,
                at: 0.5,
                every,
                cc_shift,
            };
            assert!(
                apply(&mut synth(), RATE, &[op]).is_err(),
                "{every} {cc_shift}"
            );
        }
        // Le premier paquet du PID n'a pas de compteur attendu : refusé.
        let op = Inject::CcEvery {
            pid: 0x100,
            at: 0.0,
            every: 3,
            cc_shift: 8,
        };
        assert!(apply(&mut synth(), RATE, &[op]).is_err());
    }

    #[test]
    fn start_packet_rounds_the_time() {
        assert_eq!(start_packet(0.188, 4_000_000), 500);
        assert_eq!(start_packet(0.376, 4_000_000), 1_000);
        assert_eq!(start_packet(7.52, 4_000_000), 20_000);
    }
}
