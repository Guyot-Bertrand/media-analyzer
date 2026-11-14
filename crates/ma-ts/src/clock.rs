//! Horloge d'arrivée des analyses (TR 101 290, débits) : temps en ticks de 27 MHz donné par les PCR
//! du PID de référence sur chaque intervalle valide (ISO/IEC 13818-1 §2.4.2.2), extrapolé au débit
//! du dernier intervalle valide entre deux PCR, et au débit sur un intervalle invalide (un PCR faux
//! ne déplace pas l'horloge).

use std::cell::Cell;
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

/// Intervalle valide entre deux PCR d'un PID : écart de PCR et d'offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Interval {
    ticks: u64,
    bytes: u64,
}

impl Interval {
    /// Intervalle de `(o0, t0)` à `(offset, ticks)` s'il est valide : sans
    /// `discontinuity_indicator`, 0 < ΔPCR ≤ 100 ms (bouclage déroulé), Δoffset > 0.
    fn between(o0: u64, t0: u64, offset: u64, ticks: u64, discontinuity: bool) -> Option<Interval> {
        let dt = (ticks + PCR_WRAP - t0) % PCR_WRAP;
        (!discontinuity && dt > 0 && dt <= MAX_INTERVAL_TICKS && offset > o0).then_some(Interval {
            ticks: dt,
            bytes: offset - o0,
        })
    }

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
        let interval = self
            .last
            .and_then(|(o0, t0)| Interval::between(o0, t0, offset, ticks, discontinuity));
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
/// L'horloge suit un PID de PCR de référence : le premier PID qui porte un PCR. Origine 0 au
/// premier PCR de référence ; `None` tant que ce PID n'a pas eu deux intervalles valides (sans
/// `discontinuity_indicator`, 0 < ΔPCR ≤ 100 ms, Δoffset > 0).
///
/// - **Temps des PCR** (ISO/IEC 13818-1 §2.4.2.2). À chaque PCR de référence k dont l'intervalle
///   avec le précédent est valide, le temps des PCR avance de ΔPCR : `T_k = T_{k-1} + ΔPCR`, et
///   l'ancre devient `A_k = T_k` (voir la monotonie).
/// - **Intervalle invalide** (saut, recul, plus de 100 ms, indicateur) : `A_k = A_{k-1} + Δo ×
///   débit`, comme si le PCR manquait. Un PCR faux ne déplace donc pas l'horloge ; un saut de PCR
///   n'en déplace pas l'origine, puisque seuls les écarts de PCR comptent. Le temps des PCR gardé
///   pour l'intervalle suivant est alors `T_{k-2} + (PCR_k − PCR_{k-2})` si l'intervalle k−2 → k
///   est valide (le PCR k−1 était un aberrant isolé : un PCR qui recule n'avance pas l'horloge
///   au PCR suivant), sinon l'extrapolation. Limite connue : un saut de PCR qui reste valide
///   (moins de 100 ms en avant) est indiscernable d'un débit variable et déplace l'horloge
///   d'autant ; un recul permanent de moins de 100 ms la fait attendre (plancher) d'autant.
/// - **Entre deux PCR de référence** : `arrival(o) = A_k + (o − o_k) × débit`, au débit du dernier
///   intervalle valide du PID de référence qui ne part pas d'un PCR aberrant (exact sur un CBR, au plus près du débit local sur un
///   VBR ; une médiane, plus lente à suivre un débit variable, extrapolerait plus mal).
/// - **Arrivée non décroissante** : si une arrivée déjà rendue (extrapolée dans l'intervalle
///   précédent) dépasse `T_k` quand le PCR k arrive, l'arrivée ne recule pas : `A_k = max(T_k,
///   dernière arrivée rendue)`, et elle reste à ce plancher jusqu'à ce que la droite `T_k + (o −
///   o_k) × débit` le rattrape. La droite part toujours du temps des PCR, l'écart ne s'accumule
///   donc pas : `0 ≤ arrivée − (T_k + (o − o_k) × débit) ≤ (Δo × débit − ΔPCR)⁺`, l'erreur
///   d'extrapolation du seul intervalle précédent (moins de 100 ms ; quelques millisecondes sur un
///   VBR ordinaire), qui décroît jusqu'à zéro dans l'intervalle suivant. Une arrivée demandée
///   seulement aux PCR (sans position intermédiaire) vaut donc exactement le temps des PCR.
/// - **Bascule** : si le PID de référence n'a plus de PCR pendant 1 s d'arrivée alors qu'un autre
///   PID en porte, la référence passe à celui-ci (le PID qui porte le PCR le plus récent), sans
///   saut d'arrivée. De même, si la référence n'a toujours pas de débit 1 s après son premier PCR
///   (mesurée au débit du PID candidat) alors qu'un autre PID de PCR a un débit établi, la
///   référence passe à ce PID ; aucune arrivée n'existait, l'origine reste au premier PCR de
///   l'ancienne référence.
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
    /// (offset `o_k`, temps `T_k` en virgule fixe `FRAC_BITS`) du dernier point d'ancrage : la
    /// droite d'extrapolation part de lui.
    anchor: (u64, i128),
    /// Plancher de l'arrivée à partir de `o_k` (virgule fixe) : la plus grande arrivée déjà
    /// rendue avant ce point d'ancrage, pour que l'arrivée ne recule pas quand `T_k` est sous
    /// l'extrapolation précédente.
    floor: i128,
    /// Plus grande arrivée rendue (virgule fixe) depuis le point d'ancrage, pour une position
    /// qui le suit.
    returned: Cell<Option<i128>>,
    /// Débit courant (ticks par octet, en fraction) : celui du dernier intervalle valide du PID
    /// de référence, connu à partir de deux intervalles valides.
    rate: Option<Interval>,
    /// Deux derniers PCR de référence : (offset, valeur ramenée sous `PCR_WRAP`, temps des PCR
    /// `T` en virgule fixe s'il est connu). `[0]` : le dernier.
    history: [Option<RefPcr>; 2],
}

/// PCR de référence retenu pour le temps des PCR.
#[derive(Debug, Clone, Copy)]
struct RefPcr {
    offset: u64,
    ticks: u64,
    time: Option<i128>,
    /// L'intervalle qui mène à ce PCR était valide : un intervalle qui part de lui peut donner
    /// le débit (un intervalle qui part d'un PCR aberrant donnerait un débit faux).
    clean: bool,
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
        let ticks = pcr.ticks() % PCR_WRAP;
        let state = self.pids.entry(pid).or_default();
        state.see(offset, ticks, discontinuity);
        let median = state.median();
        match self.reference {
            None => {
                self.reference = Some(pid);
                self.reference_first = offset;
                self.reference_last = offset;
                self.anchor = (offset, 0);
                self.floor = 0;
                self.rate = median;
                self.history = [
                    Some(RefPcr {
                        offset,
                        ticks,
                        time: Some(0),
                        clean: true,
                    }),
                    None,
                ];
            }
            Some(r) if r == pid => {
                self.reference_pcr(offset, ticks, discontinuity, median);
                self.reference_last = offset;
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
                    // Le temps des PCR du nouveau PID part de l'arrivée de ce PCR (sans saut).
                    let time = self.arrival_fixed(offset);
                    self.history = [
                        Some(RefPcr {
                            offset,
                            ticks,
                            time,
                            clean: false,
                        }),
                        None,
                    ];
                }
            }
        }
    }

    /// PCR du PID de référence (`median` : débit médian de ce PID, connu à partir de deux
    /// intervalles valides) : temps des PCR, débit et ancre (voir la documentation de
    /// [`ArrivalClock`]).
    fn reference_pcr(
        &mut self,
        offset: u64,
        ticks: u64,
        discontinuity: bool,
        median: Option<Interval>,
    ) {
        // Droite rendue jusqu'ici, prolongée jusqu'à ce PCR (débit d'avant la mise à jour).
        let extrapolated = self.arrival_fixed(offset);
        let [last, before] = self.history;
        // Intervalle valide avec le PCR précédent, sinon avec l'avant-dernier (PCR k−1 aberrant).
        let timed = |p: Option<RefPcr>| {
            let p = p?;
            let iv = Interval::between(p.offset, p.ticks, offset, ticks, discontinuity)?;
            Some((iv, p.time))
        };
        let direct = timed(last);
        if median.is_some() {
            let trusted = direct.filter(|_| last.is_some_and(|p| p.clean));
            self.rate = trusted.map(|v| v.0).or(self.rate).or(median);
        }
        let time = match direct {
            Some((iv, Some(t))) => Some(t + (i128::from(iv.ticks) << FRAC_BITS)),
            // Temps du PCR précédent inconnu (aucun débit à l'époque) : la droite au débit
            // courant.
            Some((_, None)) => self.arrival_fixed(offset),
            None => extrapolated,
        };
        if let Some(t) = time {
            // Intervalle valide : la droite repart du temps des PCR ; l'arrivée ne passe jamais
            // sous celle déjà rendue en ce point (plancher), jusqu'à ce que la droite la
            // rattrape. Intervalle invalide : la droite continue (t = extrapolation).
            self.anchor = (offset, t);
            self.floor = self.returned.take().unwrap_or(t);
        }
        // Temps des PCR gardé pour l'intervalle suivant : sur un intervalle invalide, celui que
        // donne l'avant-dernier PCR si l'intervalle qui saute le précédent est valide (le PCR
        // précédent était l'aberrant), sinon l'extrapolation.
        let time = match (direct, timed(before)) {
            (None, Some((iv, Some(t)))) => Some(t + (i128::from(iv.ticks) << FRAC_BITS)),
            _ => time,
        };
        self.history = [
            Some(RefPcr {
                offset,
                ticks,
                time,
                clean: direct.is_some(),
            }),
            last,
        ];
    }

    /// Nouveau point d'ancrage à `offset`, sur la droite courante (aucun saut). Sans débit,
    /// l'ancrage reste à l'origine.
    fn move_anchor(&mut self, offset: u64) {
        if let Some(a) = self.arrival_fixed(offset) {
            self.anchor = (offset, a);
            self.floor = self.returned.take().map_or(a, |r| r.max(a));
        }
    }

    /// Arrivée de `offset` en virgule fixe.
    fn arrival_fixed(&self, offset: u64) -> Option<i128> {
        let rate = self.rate?;
        let (o, a) = self.anchor;
        let bytes = i128::from(offset) - i128::from(o);
        let d = ((bytes * i128::from(rate.ticks)) << FRAC_BITS) / i128::from(rate.bytes);
        // Plancher à partir de l'ancre seulement (une position antérieure suit la droite).
        Some(if bytes >= 0 {
            (a + d).max(self.floor)
        } else {
            a + d
        })
    }

    /// Instant d'arrivée (ticks de 27 MHz, origine 0 au premier PCR de référence) de l'octet
    /// `offset`, arrondi au tick ; `None` tant que le débit n'est pas connu.
    #[must_use]
    pub fn arrival(&self, offset: u64) -> Option<i64> {
        let a = self.arrival_fixed(offset)?;
        if offset >= self.anchor.0 {
            self.returned
                .set(Some(self.returned.get().map_or(a, |r| r.max(a))));
        }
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

    /// Multiplex VBR synthétique, un PCR exactement toutes les 40 ms, octets par intervalle très
    /// variables (5 000 à 60 000) : l'arrivée des PCR avance de 40 ms ±1 tick, qu'on la demande
    /// aux seuls PCR ou à chaque paquet (plancher de monotonie au plus le temps d'un paquet
    /// au-dessus quand l'extrapolation a dépassé, jamais en cumul) ; elle ne décroît jamais.
    #[test]
    fn vbr_pcrs_at_40ms_give_40ms_arrival_intervals() {
        let sizes = [5_000u64, 60_000, 12_000, 30_000, 7_520, 45_000, 20_000];
        for every_packet in [false, true] {
            let mut c = ArrivalClock::new();
            let (mut o, mut v) = (0u64, 0u64);
            let mut prev: Option<i64> = None;
            let mut last = i64::MIN;
            for k in 0..60usize {
                c.see(0x100, o, pcr_of(v), false);
                if let Some(a) = c.arrival(o) {
                    assert!(a >= last, "k = {k} : {a} < {last}");
                    last = a;
                    // Le temps des PCR (origine au premier PCR) est rattrapé à chaque PCR, ou
                    // dans l'intervalle suivant quand l'extrapolation l'a dépassé.
                    if every_packet {
                        assert!(a >= v as i64 - 1, "k = {k} : {a} sous {v}");
                    } else {
                        assert!((a - v as i64).abs() <= 1, "k = {k} : {a} au lieu de {v}");
                        if let Some(p) = prev {
                            assert!((a - p - 40 * MS as i64).abs() <= 1, "k = {k}");
                        }
                    }
                    prev = Some(a);
                }
                let step = sizes[k % sizes.len()];
                if every_packet {
                    for q in (o + 188..o + step).step_by(188) {
                        if let Some(a) = c.arrival(q) {
                            assert!(a >= last, "k = {k}, offset {q} : {a} < {last}");
                            last = a;
                        }
                    }
                }
                o += step;
                v += 40 * MS;
            }
            assert!(prev.is_some());
        }
    }

    /// Un PCR de référence qui saute (+500 ms, puis tous les suivants décalés, intervalle à
    /// `discontinuity_indicator` compris) ne déplace pas l'horloge.
    #[test]
    fn reference_pcr_jump_does_not_move_the_clock() {
        for flagged in [false, true] {
            let mut c = ArrivalClock::new();
            for (o, pcr) in cbr(4_000) {
                if let Some(n) = pcr {
                    let jump = if n >= 40 { 500 * MS } else { 0 };
                    c.see(0x100, o, pcr_of(o * TPB as u64 + jump), flagged && n == 40);
                }
                if o >= 3 * 15_040 {
                    on_line(&c, o);
                }
            }
        }
    }

    /// Ré-ancrage sous la droite déjà rendue (intervalle plus lent que le précédent) : l'arrivée
    /// ne recule pas, reste au plancher puis rejoint le temps des PCR.
    #[test]
    fn arrival_never_decreases_at_reanchoring() {
        let mut c = ArrivalClock::new();
        // Trois intervalles de 30 ms à 15 000 octets, puis 30 000 octets en 30 ms (débit ×2) :
        // l'extrapolation dépasse de 30 ms au PCR suivant.
        let pcrs = [
            (0u64, 0u64),
            (15_000, 30),
            (30_000, 60),
            (45_000, 90),
            (60_000, 120),
            (90_000, 150),
            (105_000, 180),
        ];
        let mut last = i64::MIN;
        let mut idx = 0;
        for o in (0..120_000u64).step_by(188) {
            while idx < pcrs.len() && pcrs[idx].0 <= o {
                c.see(0x100, pcrs[idx].0, pcr_of(pcrs[idx].1 * MS), false);
                idx += 1;
            }
            if let Some(a) = c.arrival(o) {
                assert!(a >= last, "offset {o} : {a} < {last}");
                last = a;
            }
        }
        // À 105 000 (PCR à 180 ms), l'arrivée a rejoint le temps des PCR.
        let a = c.arrival(105_000).unwrap();
        assert!((a - 180 * MS as i64).abs() <= 1, "{a}");
    }
}
