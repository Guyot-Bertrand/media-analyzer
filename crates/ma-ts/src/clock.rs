//! Horloge d'arrivée des analyses (TR 101 290, débits) : temps en ticks de 27 MHz intégré par le
//! débit du multiplex, et non lu dans les PCR.

use std::cmp::Ordering;
use std::collections::HashMap;

use ma_core::Pcr;

/// Période de bouclage d'une valeur de PCR (base sur 33 bits, extension de 300), en ticks.
const PCR_WRAP: u64 = (1 << 33) * 300;
/// Plus grand écart de PCR d'un intervalle valide : 100 ms.
const MAX_INTERVAL_TICKS: u64 = 2_700_000;
/// Nombre d'intervalles valides gardés par PID ; le débit courant est leur médiane.
const MEDIAN_OF: usize = 15;
/// Silence du PID de référence (en arrivée) au-delà duquel un autre PID de PCR le remplace : 1 s.
const SWITCH_AFTER_TICKS: u128 = 27_000_000;
/// Bits de fraction de l'arrivée gardée en virgule fixe : l'arrondi ne s'accumule pas d'un PCR
/// de référence à l'autre.
const FRAC_BITS: u32 = 32;
/// PID sur 13 bits.
const PID_MASK: u16 = 0x1FFF;

/// Intervalle valide entre deux PCR consécutifs d'un PID : écart de PCR et d'offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Interval {
    ticks: u64,
    bytes: u64,
}

impl Interval {
    /// Compare les débits (ticks par octet) sans division.
    fn cmp_rate(self, other: Interval) -> Ordering {
        (u128::from(self.ticks) * u128::from(other.bytes))
            .cmp(&(u128::from(other.ticks) * u128::from(self.bytes)))
    }
}

/// État d'un PID de PCR : dernier PCR (brut, modulo le bouclage) et derniers intervalles valides.
#[derive(Debug, Default)]
struct PidPcr {
    /// (offset, valeur en ticks ramenée sous `PCR_WRAP`) du dernier PCR.
    last: Option<(u64, u64)>,
    /// Anneau des `MEDIAN_OF` derniers intervalles valides.
    intervals: Vec<Interval>,
    next: usize,
}

impl PidPcr {
    /// Prend un PCR ; renvoie vrai si l'intervalle qu'il ferme est valide (sans
    /// `discontinuity_indicator`, 0 < ΔPCR ≤ 100 ms, Δoffset > 0). L'écart de PCR est déroulé
    /// modulo `PCR_WRAP` : le bouclage de la base n'invalide pas l'intervalle.
    fn see(&mut self, offset: u64, ticks: u64, discontinuity: bool) {
        let interval = self.last.and_then(|(o0, t0)| {
            let dt = (ticks + PCR_WRAP - t0) % PCR_WRAP;
            (!discontinuity && dt > 0 && dt <= MAX_INTERVAL_TICKS && offset > o0).then_some(
                Interval {
                    ticks: dt,
                    bytes: offset - o0,
                },
            )
        });
        self.last = Some((offset, ticks));
        if let Some(iv) = interval {
            if self.intervals.len() < MEDIAN_OF {
                self.intervals.push(iv);
            } else {
                self.intervals[self.next] = iv;
            }
            self.next = (self.next + 1) % MEDIAN_OF;
        }
    }

    /// Débit médian (médiane basse), connu à partir de deux intervalles valides.
    fn median(&self) -> Option<Interval> {
        if self.intervals.len() < 2 {
            return None;
        }
        let mut sorted = self.intervals.clone();
        sorted.sort_unstable_by(|a, b| a.cmp_rate(*b));
        Some(sorted[(sorted.len() - 1) / 2])
    }
}

/// Horloge du temps d'arrivée des analyses, une par passe, partagée par tous les observateurs.
///
/// Le temps (ticks de 27 MHz) est **intégré par le débit** et non lu dans les PCR. L'horloge
/// suit un PID de PCR de référence : le premier PID qui porte un PCR. Débit courant = médiane des
/// 15 derniers intervalles valides de ce PID (sans `discontinuity_indicator`, 0 < ΔPCR ≤ 100 ms,
/// Δoffset > 0). À chaque PCR de référence k : `A_k = A_{k-1} + (o_k − o_{k-1}) × débit` (débit
/// d'avant la mise à jour) ; `arrival(o) = A_k + (o − o_k) × débit`. Origine 0 au premier PCR de
/// référence ; `None` tant que deux intervalles valides n'ont pas été vus. Si le PID de référence
/// n'a plus de PCR pendant 1 s d'arrivée alors qu'un autre PID en porte, la référence passe à
/// celui-ci (le PID qui porte le PCR le plus récent), sans saut d'arrivée. De même, si la
/// référence n'a toujours pas de débit 1 s après son premier PCR (mesurée au débit du PID
/// candidat) alors qu'un autre PID de PCR a un débit établi, la référence passe à ce PID ; aucune
/// arrivée n'existait, l'origine reste au premier PCR de l'ancienne référence. Un PCR faux
/// (décalé, sauté, qui recule) ne déplace donc pas l'horloge.
///
/// Mémoire bornée : un état de taille fixe par PID de PCR (8 192 au plus).
#[derive(Debug, Default)]
pub struct ArrivalClock {
    pids: HashMap<u16, PidPcr>,
    reference: Option<u16>,
    /// Offset du premier PCR du PID de référence (depuis qu'il l'est).
    reference_first: u64,
    /// Offset du dernier PCR du PID de référence.
    reference_last: u64,
    /// (offset `o_k`, arrivée `A_k` en virgule fixe `FRAC_BITS`) du dernier point d'ancrage.
    anchor: (u64, i128),
    /// Débit courant (ticks par octet, en fraction).
    rate: Option<Interval>,
}

impl ArrivalClock {
    #[must_use]
    pub fn new() -> ArrivalClock {
        ArrivalClock::default()
    }

    /// PCR brut vu sur `pid`, dans le paquet d'offset `offset` (offsets croissants) ;
    /// `discontinuity` : `discontinuity_indicator` du paquet.
    pub fn see(&mut self, pid: u16, offset: u64, pcr: Pcr, discontinuity: bool) {
        let pid = pid & PID_MASK;
        let state = self.pids.entry(pid).or_default();
        state.see(offset, pcr.ticks() % PCR_WRAP, discontinuity);
        let median = state.median();
        match self.reference {
            None => {
                self.reference = Some(pid);
                self.reference_first = offset;
                self.reference_last = offset;
                self.anchor = (offset, 0);
                self.rate = median;
            }
            Some(r) if r == pid => {
                self.move_anchor(offset);
                self.reference_last = offset;
                self.rate = median.or(self.rate);
            }
            Some(_) => {
                // Silence de la référence mesuré au débit courant, à défaut à celui de ce PID.
                let Some(rate) = self.rate.or(median) else {
                    return;
                };
                let since = |from: u64| {
                    u128::from(offset.saturating_sub(from)) * u128::from(rate.ticks)
                        / u128::from(rate.bytes)
                };
                let silent = since(self.reference_last) > SWITCH_AFTER_TICKS;
                // Référence toujours sans débit 1 s après son premier PCR, alors que ce PID en a
                // un : il la remplace (PCR trop espacés ou tous en discontinuité).
                let rateless = self.rate.is_none()
                    && median.is_some()
                    && since(self.reference_first) > SWITCH_AFTER_TICKS;
                if silent || rateless {
                    self.move_anchor(offset);
                    self.reference = Some(pid);
                    self.reference_first = offset;
                    self.reference_last = offset;
                    self.rate = median.or(self.rate);
                }
            }
        }
    }

    /// Nouveau point d'ancrage à `offset`, sur la droite courante (aucun saut). Sans débit,
    /// l'ancrage reste à l'origine.
    fn move_anchor(&mut self, offset: u64) {
        if let Some(a) = self.arrival_fixed(offset) {
            self.anchor = (offset, a);
        }
    }

    /// Arrivée de `offset` en virgule fixe.
    fn arrival_fixed(&self, offset: u64) -> Option<i128> {
        let rate = self.rate?;
        let (o, a) = self.anchor;
        let bytes = i128::from(offset) - i128::from(o);
        let d = ((bytes * i128::from(rate.ticks)) << FRAC_BITS) / i128::from(rate.bytes);
        Some(a + d)
    }

    /// Instant d'arrivée (ticks de 27 MHz, origine 0 au premier PCR de référence) de l'octet
    /// `offset`, arrondi au tick ; `None` tant que le débit n'est pas connu.
    #[must_use]
    pub fn arrival(&self, offset: u64) -> Option<i64> {
        let a = self.arrival_fixed(offset)?;
        let ticks = (a + (1 << (FRAC_BITS - 1))) >> FRAC_BITS;
        Some(i64::try_from(ticks).unwrap_or(if ticks < 0 { i64::MIN } else { i64::MAX }))
    }

    /// PID de PCR que suit l'horloge.
    #[must_use]
    pub fn reference_pid(&self) -> Option<u16> {
        self.reference
    }
}

#[cfg(test)]
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
mod tests {
    use super::*;

    /// 4 Mb/s : 500 000 octets par seconde, 54 ticks de 27 MHz par octet.
    const TPB: i64 = 54;
    const PCR_MS: u64 = 30;
    const MS: u64 = 27_000;
    const WRAP: u64 = (1 << 33) * 300;

    fn pcr_of(ticks: u64) -> Pcr {
        let t = ticks % WRAP;
        Pcr {
            base: t / 300,
            ext: (t % 300) as u16,
        }
    }

    /// Offsets des paquets d'un multiplex CBR à 4 Mb/s pendant `ms` ms, avec le rang du PCR
    /// porté (un toutes les 30 ms, au premier paquet qui franchit l'échéance).
    fn cbr(ms: u64) -> Vec<(u64, Option<u64>)> {
        let packets = ms * 500 / 188;
        let mut next = 0u64;
        (0..packets)
            .map(|k| {
                let o = k * 188;
                if o * TPB as u64 >= next * PCR_MS * MS {
                    next += 1;
                    (o, Some(next - 1))
                } else {
                    (o, None)
                }
            })
            .collect()
    }

    fn on_line(clock: &ArrivalClock, o: u64) {
        let a = clock.arrival(o).expect("arrivée connue");
        let want = o as i64 * TPB;
        assert!((a - want).abs() <= 1, "offset {o} : {a} au lieu de {want}");
    }

    #[test]
    fn no_pcr_no_arrival() {
        let mut c = ArrivalClock::default();
        assert_eq!((c.arrival(0), c.reference_pid()), (None, None));
        c.see(0x100, 0, pcr_of(0), false);
        assert_eq!(c.reference_pid(), Some(0x100));
        assert_eq!(c.arrival(0), None);
        c.see(0x100, 15_000, pcr_of(30 * MS), false);
        assert_eq!(c.arrival(15_000), None, "un seul intervalle valide");
        // Un intervalle à `discontinuity_indicator` ne compte pas.
        c.see(0x100, 30_000, pcr_of(60 * MS), true);
        assert_eq!(c.arrival(30_000), None);
        c.see(0x100, 45_000, pcr_of(90 * MS), false);
        on_line(&c, 45_000);
        on_line(&c, 0);
    }

    #[test]
    fn arrival_follows_a_cbr_mux() {
        let mut c = ArrivalClock::new();
        let mut pcrs = 0;
        for (o, pcr) in cbr(10_000) {
            if let Some(_n) = pcr {
                c.see(0x100, o, pcr_of(o * TPB as u64), false);
                pcrs += 1;
            }
            if pcrs >= 3 {
                on_line(&c, o);
            } else {
                assert_eq!(c.arrival(o), None, "offset {o}");
            }
        }
        // 10 s ⇔ 270 000 000 ticks (±1).
        on_line(&c, 5_000_000);
    }

    #[test]
    fn arrival_ignores_a_bad_pcr() {
        let mut c = ArrivalClock::new();
        for (o, pcr) in cbr(6_000) {
            if let Some(n) = pcr {
                let mut v = o * TPB as u64 + 1_000_000;
                if n == 50 {
                    v += 500 * MS; // PCR décalé de +500 ms
                }
                if n == 80 {
                    v -= 40 * MS; // PCR qui recule
                }
                c.see(0x100, o, pcr_of(v), false);
            }
            if o >= 3 * 15_040 {
                on_line(&c, o);
            }
        }
    }

    #[test]
    fn reference_switches_without_jump() {
        let mut c = ArrivalClock::new();
        let mut switched_at = None;
        for (o, pcr) in cbr(8_000) {
            let t_ms = o * TPB as u64 / MS;
            if pcr.is_some() && t_ms < 3_000 {
                c.see(0x100, o, pcr_of(o * TPB as u64), false);
            }
            // PID B : un PCR tous les 80 paquets (30,08 ms), entre ceux de A, sur une autre base
            // de temps.
            if pcr.is_none() && (o / 188) % 80 == 40 {
                c.see(0x200, o, pcr_of(o * TPB as u64 + 987_654_321), false);
            }
            if o >= 3 * 15_040 {
                on_line(&c, o);
            }
            if switched_at.is_none() && c.reference_pid() == Some(0x200) {
                switched_at = Some(t_ms);
            }
            if t_ms < 3_900 {
                assert_eq!(c.reference_pid(), Some(0x100), "{t_ms} ms");
            }
        }
        let at = switched_at.expect("référence passée à B");
        assert!((3_960..=4_050).contains(&at), "bascule à {at} ms");
        assert_eq!(c.reference_pid(), Some(0x200));
    }

    #[test]
    fn reference_without_rate_switches_to_pid_with_rate() {
        // PID A : premier PCR, puis un toutes les 150 ms (intervalles jamais valides), sans
        // jamais se taire 1 s ; PID B : PCR toutes les 30 ms, débit établi.
        let mut c = ArrivalClock::new();
        let mut switched_at = None;
        for (o, pcr) in cbr(4_000) {
            let t_ms = o * TPB as u64 / MS;
            if let Some(n) = pcr
                && n % 5 == 0
            {
                c.see(0x100, o, pcr_of(o * TPB as u64), false);
            }
            if pcr.is_none() && (o / 188) % 80 == 40 {
                c.see(0x200, o, pcr_of(o * TPB as u64 + 555), false);
            }
            if switched_at.is_none() && c.reference_pid() == Some(0x200) {
                switched_at = Some(t_ms);
            }
            if switched_at.is_some() {
                on_line(&c, o);
            } else {
                assert_eq!(c.reference_pid(), Some(0x100), "{t_ms} ms");
                assert_eq!(c.arrival(o), None, "{t_ms} ms");
            }
        }
        let at = switched_at.expect("référence passée à B");
        assert!((990..=1_060).contains(&at), "bascule à {at} ms");
        // Tous à `discontinuity_indicator` : même bascule.
        let mut c = ArrivalClock::new();
        for (o, pcr) in cbr(3_000) {
            if pcr.is_some() {
                c.see(0x100, o, pcr_of(o * TPB as u64), true);
            }
            if pcr.is_none() && (o / 188) % 80 == 40 {
                c.see(0x200, o, pcr_of(o * TPB as u64), false);
            }
        }
        assert_eq!(c.reference_pid(), Some(0x200));
        on_line(&c, 3_000 * 500 - 188);
    }

    #[test]
    fn arrival_is_continuous_across_pcr_wrap() {
        let mut c = ArrivalClock::new();
        let start = WRAP - 2_000 * MS;
        let mut last = None;
        for (o, pcr) in cbr(5_000) {
            if pcr.is_some() {
                c.see(0x100, o, pcr_of(start + o * TPB as u64), false);
            }
            if let Some(a) = c.arrival(o) {
                on_line(&c, o);
                if let Some(l) = last {
                    assert!(a > l, "offset {o} : {a} ≤ {l}");
                }
                last = Some(a);
            }
        }
        assert!(last.is_some_and(|l| l > 4_900 * MS as i64));
    }

    #[test]
    fn median_resists_a_burst_of_wrong_intervals() {
        // Débit réel 54 ticks/octet ; 5 intervalles valides mais faux (débit ×1,5) sur 15.
        let mut c = ArrivalClock::new();
        let mut v = 0u64;
        let mut o = 0u64;
        for k in 0..40u64 {
            let step = 15_000u64;
            let dv = if (20..25).contains(&k) {
                step * 81
            } else {
                step * 54
            };
            c.see(0x100, o, pcr_of(v), false);
            if k >= 3 {
                on_line(&c, o);
            }
            o += step;
            v += dv;
        }
    }
}
