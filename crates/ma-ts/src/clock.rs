//! Horloge d'arrivée des analyses (TR 101 290, débits) : temps en ticks de 27 MHz donné par les PCR
//! du PID de référence sur chaque intervalle valide (ISO/IEC 13818-1 §2.4.2.2), extrapolé entre
//! deux PCR au débit médian des 15 derniers intervalles valides (leur moyenne sous trois), et à ce
//! même débit sur un intervalle invalide (un PCR faux ne déplace pas l'horloge).

use std::cell::Cell;
use std::cmp::Ordering;
use std::collections::HashMap;

use ma_core::Pcr;

/// Période de bouclage d'une valeur de PCR (base sur 33 bits, extension de 300), en ticks.
pub(crate) const PCR_WRAP: u64 = (1 << 33) * 300;
/// Plus grand écart de PCR d'un intervalle valide : 100 ms.
const MAX_INTERVAL_TICKS: u64 = 2_700_000;
/// Nombre d'intervalles valides gardés par PID ; le débit courant est leur médiane.
const MEDIAN_OF: usize = 15;
/// Silence du PID de référence (en arrivée) au-delà duquel un autre PID de PCR le remplace : 1 s.
const SWITCH_AFTER_TICKS: u128 = 27_000_000;
/// Octets sans PCR de référence au-delà desquels le plafond se lève, en nombre de fois la plus
/// grosse rafale vue (octets du plus gros intervalle valide) : une image I jusqu'à 3 fois la
/// plus grosse déjà vue passe (ruling 13 de M8a : `bars_vbr` demande environ 1 fois).
const BURSTS_PER_RELEASE: u64 = 3;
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
    /// Temps des PCR écoulé sur ce PID (intervalles valides cumulés) depuis son premier PCR qui
    /// suit l'ancre de l'horloge d'offset `.0` : preuve que le temps avance quand la référence
    /// se tait.
    evidence: (u64, u64),
    /// Discontinuités déclarées déjà prises en compte par ce PID (voir
    /// [`ArrivalClock::declare`]).
    declared: u64,
    /// Plus grand nombre d'octets d'un intervalle valide de ce PID (rafale vue la plus grosse).
    burst: u64,
}

impl PidPcr {
    /// Prend un PCR ; renvoie l'intervalle qu'il ferme s'il est valide (sans
    /// `discontinuity_indicator`, 0 < ΔPCR ≤ 100 ms, Δoffset > 0). L'écart de PCR est déroulé
    /// modulo `PCR_WRAP` : le bouclage de la base n'invalide pas l'intervalle.
    fn see(&mut self, offset: u64, ticks: u64, discontinuity: bool) -> Option<Interval> {
        let interval = self
            .last
            .and_then(|(o0, t0)| Interval::between(o0, t0, offset, ticks, discontinuity));
        self.last = Some((offset, ticks));
        if let Some(iv) = interval {
            self.burst = self.burst.max(iv.bytes);
            if self.intervals.len() < MEDIAN_OF {
                self.intervals.push(iv);
            } else {
                self.intervals[self.next] = iv;
            }
            self.next = (self.next + 1) % MEDIAN_OF;
        }
        interval
    }

    /// Débit médian (médiane basse) des derniers intervalles valides, connu à partir de deux ;
    /// avec deux seulement, leur débit moyen.
    fn median(&self) -> Option<Interval> {
        let n = self.intervals.len();
        if n < 2 {
            return None;
        }
        if n < 3 {
            // Deux intervalles : leur débit moyen (une médiane basse rendrait le plus rapide).
            return Some(Interval {
                ticks: self.intervals.iter().map(|i| i.ticks).sum(),
                bytes: self.intervals.iter().map(|i| i.bytes).sum(),
            });
        }
        let mut sorted = [Interval { ticks: 0, bytes: 1 }; MEDIAN_OF];
        sorted[..n].copy_from_slice(&self.intervals);
        sorted[..n].sort_unstable_by(|a, b| a.cmp_rate(*b));
        Some(sorted[(n - 1) / 2])
    }
}

/// Horloge du temps d'arrivée des analyses, une par passe, partagée par tous les observateurs.
///
/// L'horloge suit un PID de PCR de référence : le premier PID qui porte un PCR. Origine 0 au
/// premier PCR de référence ; `None` tant que ce PID n'a pas eu deux intervalles valides (sans
/// `discontinuity_indicator`, 0 < ΔPCR ≤ 100 ms, Δoffset > 0).
///
/// - **Débit** : le débit médian des 15 derniers intervalles valides de la référence (avec deux
///   intervalles seulement, leur débit moyen), jamais celui d'un seul intervalle.
/// - **Temps des PCR** (ISO/IEC 13818-1 §2.4.2.2). À chaque PCR de référence k dont l'intervalle
///   avec le précédent est valide, le temps des PCR avance de ΔPCR : `T_k = T_{k-1} + ΔPCR`, et
///   la droite d'extrapolation repart de `(o_k, T_k)` (voir la monotonie).
/// - **Intervalle invalide** (saut, recul, plus de 100 ms, indicateur) : `T_k = T_{k-1} + Δo ×
///   débit`, comme si le PCR manquait. Un PCR faux ne déplace donc pas l'horloge ; un saut de PCR
///   n'en déplace pas l'origine, puisque seuls les écarts de PCR comptent. Le temps gardé pour
///   l'intervalle suivant est `T_{k-2} + (PCR_k − PCR_{k-2})` si l'intervalle k−2 → k est valide
///   (le PCR k−1 était un aberrant isolé). **Limite en VBR** : à travers un intervalle invalide,
///   le temps n'est qu'approché au débit médian ; l'erreur suit l'écart entre le débit réel de
///   cet intervalle et le médian, et n'est pas bornée par la norme. Un saut de PCR qui reste
///   valide (moins de 100 ms en avant) est indiscernable d'un débit variable et déplace
///   l'horloge d'autant ; un recul permanent de moins de 100 ms la fait attendre (plancher)
///   d'autant.
/// - **Entre deux PCR de référence** : `arrival(o) = T_k + (o − o_k) × débit`, plafonnée et
///   relevée au plancher.
/// - **Plafond** : l'extrapolation ne dépasse pas `T_k + 100 ms` (au-delà, le PCR suivant est
///   forcément invalide ou absent). Il se lève par le temps des PCR d'un autre PID de PCR écoulé
///   depuis l'ancre (la référence se tait), ou, à défaut, quand les octets reçus depuis l'ancre
///   dépassent 1 s au débit médian et 3 fois la plus grosse rafale vue sur la référence (PCR
///   perdu sans autre PID de PCR : l'arrivée reste au plafond le plus long de ces deux temps au
///   débit médian, environ 1 s à débit constant, puis avance). Voir `ArrivalClock::ceiling`
///   (privé) et son hypothèse.
/// - **Arrivée non décroissante** : si une arrivée déjà rendue dépasse `T_k` quand le PCR k
///   arrive, l'arrivée ne recule pas : elle reste au plancher (la plus grande arrivée rendue)
///   jusqu'à ce que la droite le rattrape. Le plancher ne sert qu'à la valeur rendue : le temps
///   des PCR `T` n'en hérite jamais. **Bornes**, sous l'hypothèse qu'aucune rafale ne dépasse à
///   la fois 1 s au débit médian et 3 fois la plus grosse rafale déjà vue (une image I comme les
///   précédentes passe, quel que soit son poids face aux P), et hors intervalle invalide :
///   l'arrivée rendue dans le segment k vaut au plus `max(plancher, temps réel + 100 ms)`, le
///   plancher au plus `T_k + 100 ms` ; l'avance sur le temps des PCR est donc d'au
///   plus 100 ms, sans cumul, et l'arrivée ne reste au plancher qu'au plus 100 ms de temps des
///   PCR. Au-delà de l'hypothèse, l'avance peut dépasser 100 ms de l'excès de la rafale. Une
///   arrivée demandée seulement aux PCR vaut exactement le temps des PCR (intervalles valides).
/// - **Bascule** : si le PID de référence n'a plus de PCR pendant 1 s d'arrivée alors qu'un autre
///   PID en porte, la référence passe à celui-ci (le PID qui porte le PCR le plus récent), sans
///   saut ni recul : le temps de bascule est l'arrivée rendue en ce point (plafonnée, relevée par
///   le temps des PCR de ce PID depuis l'ancre). De même, si la référence n'a toujours pas de
///   débit 1 s après son premier PCR (mesurée au débit du PID candidat) alors qu'un autre PID de
///   PCR a un débit établi, la référence passe à ce PID ; aucune arrivée n'existait, l'origine
///   reste au premier PCR de l'ancienne référence.
/// - **Temps de référence** ([`ArrivalClock::reference_time`]) : le PID de référence et le temps
///   des PCR `T` de son dernier PCR, borne basse honnête du temps réel à ce PCR ; les analyses
///   s'en servent pour juger un autre PID sans dépendre de l'extrapolation.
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
    /// Débit courant (ticks par octet, en fraction) : le débit médian des 15 derniers intervalles
    /// valides du PID de référence (leur moyenne sous trois), connu à partir de deux intervalles
    /// valides ; jamais celui d'un seul intervalle.
    rate: Option<Interval>,
    /// Débit médian des 15 derniers intervalles valides du PID de référence : lève le plafond
    /// quand les octets reçus depuis l'ancre dépassent 1 s à ce débit et 3 fois `burst` (PCR
    /// perdu).
    median: Option<Interval>,
    /// Plus grande rafale du PID de référence : octets de son plus gros intervalle valide.
    burst: u64,
    /// Plus grand temps des PCR écoulé sur un autre PID de PCR depuis l'ancre (virgule fixe) :
    /// le plafond le suit (la référence se tait, le temps avance).
    evidence: i128,
    /// Deux derniers PCR de référence : (offset, valeur ramenée sous `PCR_WRAP`, temps des PCR
    /// `T` en virgule fixe s'il est connu). `[0]` : le dernier.
    history: [Option<RefPcr>; 2],
    /// Discontinuités déclarées vues ([`ArrivalClock::declare`]).
    declared: u64,
}

/// PCR de référence retenu pour le temps des PCR.
#[derive(Debug, Clone, Copy)]
struct RefPcr {
    offset: u64,
    ticks: u64,
    time: Option<i128>,
}

impl ArrivalClock {
    #[must_use]
    pub fn new() -> ArrivalClock {
        ArrivalClock::default()
    }

    /// Discontinuité déclarée hors bande (ressource segmentée) atteinte au paquet d'offset
    /// `offset` : le PCR suivant de chaque PID de PCR est lu comme s'il portait
    /// `discontinuity_indicator` (aucun intervalle à travers la jonction), et l'arrivée repart
    /// de la plus grande déjà rendue : les octets d'avant `offset` qui ne sont pas arrivés
    /// (segment perdu, sauté par la lecture) ne comptent pas comme du temps écoulé. O(1).
    pub fn declare(&mut self, offset: u64) {
        self.declared = self.declared.wrapping_add(1);
        if offset <= self.anchor.0 {
            return;
        }
        let Some(t) = self
            .returned
            .take()
            .or_else(|| self.arrival_fixed(self.reference_last))
        else {
            return;
        };
        self.anchor = (offset, t);
        self.floor = t;
        self.evidence = 0;
        for p in self.history.iter_mut().flatten() {
            p.time = None;
        }
    }

    /// PCR brut vu sur `pid`, dans le paquet d'offset `offset` (offsets croissants) ;
    /// `discontinuity` : `discontinuity_indicator` du paquet.
    pub fn see(&mut self, pid: u16, offset: u64, pcr: Pcr, discontinuity: bool) {
        let pid = pid & PID_MASK;
        let ticks = pcr.ticks() % PCR_WRAP;
        let anchor_offset = self.anchor.0;
        let declared = self.declared;
        let state = self.pids.entry(pid).or_default();
        // 1er PCR du PID après une discontinuité déclarée : lu comme s'il portait
        // `discontinuity_indicator`.
        let discontinuity =
            discontinuity || std::mem::replace(&mut state.declared, declared) != declared;
        let interval = state.see(offset, ticks, discontinuity);
        if self.reference.is_some_and(|r| r != pid) {
            // Temps écoulé sur ce PID depuis son premier PCR qui suit l'ancre.
            if state.evidence.0 != anchor_offset {
                state.evidence = (anchor_offset, 0);
            } else if let Some(iv) = interval {
                state.evidence.1 += iv.ticks;
            }
            self.evidence = self.evidence.max(i128::from(state.evidence.1) << FRAC_BITS);
        }
        let median = state.median();
        let burst = state.burst;
        match self.reference {
            None => {
                self.reference = Some(pid);
                self.reference_first = offset;
                self.reference_last = offset;
                self.anchor = (offset, 0);
                self.floor = 0;
                self.rate = median;
                self.median = median;
                self.burst = burst;
                self.history = [
                    Some(RefPcr {
                        offset,
                        ticks,
                        time: Some(0),
                    }),
                    None,
                ];
            }
            Some(r) if r == pid => {
                self.reference_pcr(offset, ticks, discontinuity, median);
                self.median = median.or(self.median);
                self.burst = burst;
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
                    self.reference = Some(pid);
                    self.reference_first = offset;
                    self.reference_last = offset;
                    // Temps de bascule : l'arrivée rendue en ce point (plafonnée, relevée par le
                    // temps des PCR de ce PID depuis l'ancre) : ni saut ni recul. Sans arrivée
                    // jusque-là, la droite part de l'origine au débit du nouveau PID.
                    self.rate = self.rate.or(median);
                    let time = self.arrival_fixed(offset);
                    if let Some(t) = time {
                        self.anchor = (offset, t);
                        self.floor = self.returned.take().map_or(t, |r| r.max(t));
                        self.evidence = 0;
                    }
                    self.rate = median.or(self.rate);
                    self.median = median.or(self.median);
                    self.burst = burst;
                    self.history = [
                        Some(RefPcr {
                            offset,
                            ticks,
                            time,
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
        // Droite d'extrapolation prolongée jusqu'à ce PCR (débit d'avant la mise à jour), sans
        // plancher ni plafond : le temps des PCR d'un intervalle invalide en part, et l'avance de
        // l'arrivée rendue ne s'y reporte pas.
        let line = self.line_fixed(offset);
        let [last, before] = self.history;
        // Intervalle valide avec le PCR précédent, sinon avec l'avant-dernier (PCR k−1 aberrant).
        let timed = |p: Option<RefPcr>| {
            let p = p?;
            let iv = Interval::between(p.offset, p.ticks, offset, ticks, discontinuity)?;
            Some((iv, p.time))
        };
        let direct = timed(last);
        if median.is_some() {
            // Débit d'extrapolation : le médian des derniers intervalles valides, jamais un seul
            // intervalle (ruling T13, tour 3).
            self.rate = median.or(self.rate);
        }
        let time = match direct {
            Some((iv, Some(t))) => Some(t + (i128::from(iv.ticks) << FRAC_BITS)),
            // Temps du PCR précédent inconnu (aucun débit à l'époque) : la droite au débit
            // courant.
            Some((_, None)) => self.line_fixed(offset),
            None => line,
        };
        if let Some(t) = time {
            // Intervalle valide : la droite repart du temps des PCR ; l'arrivée ne passe jamais
            // sous celle déjà rendue en ce point (plancher), jusqu'à ce que la droite la
            // rattrape. Intervalle invalide : la droite continue (t = extrapolation).
            self.anchor = (offset, t);
            self.floor = self.returned.take().unwrap_or(t);
            self.evidence = 0;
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
            }),
            last,
        ];
    }

    /// Droite d'extrapolation en `offset` (virgule fixe) : `T_k + (offset − o_k) × débit`, sans
    /// plancher ni plafond.
    fn line_fixed(&self, offset: u64) -> Option<i128> {
        let rate = self.rate?;
        let (o, t) = self.anchor;
        let bytes = i128::from(offset) - i128::from(o);
        Some(t + ((bytes * i128::from(rate.ticks)) << FRAC_BITS) / i128::from(rate.bytes))
    }

    /// Arrivée rendue de `offset` en virgule fixe : à partir de l'ancre, la droite plafonnée (voir
    /// [`ArrivalClock::ceiling`]), puis relevée au plancher ; avant l'ancre, la droite seule.
    fn arrival_fixed(&self, offset: u64) -> Option<i128> {
        let line = self.line_fixed(offset)?;
        Some(if offset >= self.anchor.0 {
            line.min(self.ceiling(offset)).max(self.floor)
        } else {
            line
        })
    }

    /// Plafond de l'extrapolation en `offset` (≥ ancre) : `T_k + 100 ms + max(preuve, Δo × débit
    /// médian − max(1 s, 3 × rafale × débit médian), 0)`. Un intervalle valide dure au plus
    /// 100 ms : l'extrapolation ne dépasse pas `T_k + 100 ms`. Le plafond ne se lève que de deux
    /// façons : par le temps des PCR d'un autre PID de PCR écoulé depuis l'ancre (la référence se
    /// tait, un autre programme continue : borne basse du temps réel), et, à défaut, quand les
    /// octets reçus depuis l'ancre dépassent à la fois 1 s au débit médian des 15 derniers
    /// intervalles valides de la référence et 3 fois sa plus grande rafale (PCR perdu sans autre
    /// PID de PCR : l'arrivée reste au plafond, puis avance au débit médian).
    ///
    /// **Rafale** : les octets du plus gros intervalle valide vu sur la référence (une image I,
    /// à débit variable), gardés pour toute la vie de la référence. Une rafale jusqu'à 3 fois
    /// celle-ci entre deux PCR (image I suivante) ne lève pas le plafond, même si elle dure bien
    /// plus d'1 s au débit médian (P seules dans la fenêtre des 15 intervalles : RPT.ARRIVAL.02,
    /// `bars_vbr`, image I de 75 fois une P, à peu près 1 fois la rafale vue). À débit constant,
    /// 3 fois un intervalle ordinaire restent sous 1 s : seule compte la seconde au débit médian.
    /// La rafale n'est remise à zéro ni par un `discontinuity_indicator` ni par une discontinuité
    /// déclarée : le débit médian ne l'est pas non plus, et la 1re image I après une jonction
    /// (segment HLS, raccord) serait sinon une 1re rafale qui lève le plafond à tort.
    ///
    /// **Hypothèse** : aucune rafale ne dépasse à la fois 1 s au débit médian et 3 fois la plus
    /// grosse rafale déjà vue sur la référence. Au-delà (en pratique, la 1re image I d'un flux
    /// pris en cours de GOP, plus de 25 fois une P à PCR de 40 ms, quand le débit est déjà
    /// connu), le plafond se lève pendant la rafale, et l'avance sur le temps réel peut dépasser
    /// 100 ms, de l'excès de la rafale sur ce seuil. **Coût, délai borné** : un PCR perdu sans
    /// autre PID de PCR fige l'arrivée au plafond pendant `max(1 s, 3 × rafale)` de flux au débit
    /// médian, puis elle avance ; à débit variable, bien plus d'1 s (`bars_vbr` : 3 × 56 024
    /// octets à 188 kb/s, environ 7,2 s).
    fn ceiling(&self, offset: u64) -> i128 {
        let (o, t) = self.anchor;
        let max = i128::from(MAX_INTERVAL_TICKS) << FRAC_BITS;
        let (low, bursts) = self.median.map_or((0, 0), |f| {
            let at_median =
                |bytes: i128| ((bytes * i128::from(f.ticks)) << FRAC_BITS) / i128::from(f.bytes);
            (
                at_median(i128::from(offset.saturating_sub(o))),
                at_median(i128::from(self.burst) * i128::from(BURSTS_PER_RELEASE)),
            )
        });
        let release = i128::try_from(SWITCH_AFTER_TICKS).unwrap_or(i128::MAX) << FRAC_BITS;
        t + max + self.evidence.max(low - release.max(bursts)).max(0)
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

    /// PID de référence et temps des PCR de son dernier PCR (ticks de 27 MHz, origine de
    /// l'horloge) ; `None` tant que l'arrivée n'est pas connue.
    #[must_use]
    pub fn reference_time(&self) -> Option<(u16, i64)> {
        self.rate?;
        let t = (self.anchor.1 + (1 << (FRAC_BITS - 1))) >> FRAC_BITS;
        Some((self.reference?, i64::try_from(t).unwrap_or(i64::MAX)))
    }

    /// Débit TS médian (bits par seconde) des 15 derniers intervalles valides du PID de
    /// référence (leur moyenne sous trois) ; `None` tant qu'il n'a pas deux intervalles valides.
    #[must_use]
    pub fn median_rate_bps(&self) -> Option<u64> {
        let m = self.median?;
        let bps = u128::from(m.bytes) * 8 * 27_000_000 / u128::from(m.ticks.max(1));
        Some(u64::try_from(bps).unwrap_or(u64::MAX))
    }

    /// PID de PCR que suit l'horloge (tests : `reference_time` le rend avec l'heure).
    #[cfg(test)]
    #[must_use]
    pub(crate) fn reference_pid(&self) -> Option<u16> {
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

    /// Débit médian (M8-0, Tâche 8 : écart de multiplexage de l'alignement) : inconnu avant deux
    /// intervalles valides, puis celui du multiplex (4 Mb/s).
    #[test]
    fn median_rate_needs_two_intervals() {
        let mut c = ArrivalClock::new();
        c.see(0x100, 0, pcr_of(0), false);
        c.see(0x100, 15_000, pcr_of(15_000 * TPB as u64), false);
        assert_eq!(c.median_rate_bps(), None);
        c.see(0x100, 30_000, pcr_of(30_000 * TPB as u64), false);
        assert_eq!(c.median_rate_bps(), Some(4_000_000));
    }

    #[ma_trace::covers("SEG.MISSING.01")]
    #[test]
    fn declared_gap_is_not_elapsed_time() {
        // 1 s de multiplex CBR, puis 2 s d'octets perdus (sautés par la lecture), puis la suite
        // avec une base de PCR quelconque : l'arrivée repart de la dernière rendue.
        let mut c = ArrivalClock::new();
        let mut last = (0, 0);
        for (o, pcr) in cbr(1_000) {
            if pcr.is_some() {
                c.see(0x100, o, pcr_of(o * TPB as u64), false);
            }
            if let Some(a) = c.arrival(o) {
                last = (o, a);
            }
        }
        let gap = 2 * 27_000_000 / TPB as u64 / 188 * 188;
        let resume = last.0 + 188 + gap;
        c.declare(resume);
        for (o, pcr) in cbr(1_000) {
            let o = resume + o;
            if pcr.is_some() {
                c.see(0x100, o, pcr_of(5_000_000_000 + o * TPB as u64), false);
            }
            let a = c.arrival(o).unwrap();
            // Jamais de recul, jamais le temps des octets perdus (2 s).
            assert!(a >= last.1, "offset {o} : {a} < {}", last.1);
            assert!(
                a - last.1 < 27_000_000 + 27_000_000 / 10,
                "offset {o} : {a}"
            );
            last.1 = a;
        }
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
            // de temps. Après l'arrêt de A, B prend aussi les créneaux de A : sinon un de ses
            // intervalles fait 266 paquets (100,016 ms, invalide), et le plafond de 100 ms fige
            // l'arrivée 16 µs (comportement voulu, hors du propos de ce test).
            if (pcr.is_none() || t_ms >= 3_000) && (o / 188) % 80 == 40 {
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
                        // Plancher : au plus 100 ms d'avance sur le temps des PCR (plafond).
                        assert!(a >= v as i64 - 1, "k = {k} : {a} sous {v}");
                        assert!(
                            a <= (v + 100 * MS) as i64,
                            "k = {k} : {a} au-delà de {v} + 100 ms"
                        );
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
                            // Le paquet arrive avant le PCR suivant (v + 40 ms) : au plus 100 ms
                            // d'avance sur le temps des PCR du dernier PCR.
                            assert!(a <= (v + 100 * MS) as i64, "k = {k}, offset {q} : {a}");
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

    /// Arrivée demandée à chaque paquet, comme en production ; rend (temps des PCR, arrivée) à
    /// chaque PCR. `dt_ms(k)`, `bytes(k)` : durée et octets de l'intervalle qui suit le PCR k.
    fn drive(
        n: usize,
        dt_ms: impl Fn(usize) -> u64,
        bytes: impl Fn(usize) -> u64,
    ) -> Vec<(i64, i64)> {
        let mut c = ArrivalClock::new();
        let (mut o, mut v) = (0u64, 0u64);
        let mut last = i64::MIN;
        let mut out = Vec::new();
        for k in 0..n {
            c.see(0x100, o, pcr_of(v), false);
            if let Some(a) = c.arrival(o) {
                assert!(a >= last, "k = {k} : {a} < {last}");
                last = a;
                out.push((v as i64, a));
            }
            let step = bytes(k);
            for q in (o + 188..o + step).step_by(188) {
                if let Some(a) = c.arrival(q) {
                    assert!(a >= last, "k = {k}, offset {q} : {a} < {last}");
                    last = a;
                }
            }
            o += step;
            v += dt_ms(k) * MS;
        }
        out
    }

    /// Ruling T13 (constat 1) : VBR, PCR à 40 ms, un intervalle « I » à 12 fois les octets et un
    /// intervalle invalide de 120 ms tous les 8 PCR. Le temps des PCR d'un intervalle invalide
    /// vient de la droite, sans plancher : l'écart arrivée − temps des PCR reste borné (au plus
    /// 100 ms) et ne grandit pas d'un cycle à l'autre.
    #[test]
    fn invalid_intervals_do_not_accumulate_the_advance() {
        let points = drive(
            64,
            |k| if k % 8 == 5 { 120 } else { 40 },
            |k| match k % 8 {
                3 => 60_000,
                5 => 15_000,
                _ => 5_000,
            },
        );
        let errors: Vec<i64> = points.iter().map(|&(t, a)| a - t).collect();
        assert!(
            errors.iter().all(|&e| (0..=(100 * MS) as i64).contains(&e)),
            "{errors:?}"
        );
        // Mêmes écarts d'un cycle de 8 PCR au suivant (aucun cumul).
        let n = errors.len();
        assert_eq!(errors[n - 8..], errors[n - 16..n - 8], "{errors:?}");
    }

    /// Ruling T13 (constat 2) : un intervalle « I » à 12 fois les octets des intervalles
    /// précédents (le premier du flux, plus dense que tout ce qui précède) : l'avance aux PCR
    /// reste sous 100 ms, et l'arrivée rejoint le temps des PCR dès que celui-ci a dépassé le
    /// temps du PCR de l'image I + 100 ms (gel borné).
    #[test]
    fn dense_burst_advance_is_capped_at_100ms() {
        let points = drive(30, |_| 40, |k| if k == 10 { 60_000 } else { 5_000 });
        let t_i = points
            .iter()
            .map(|p| p.0)
            .find(|&t| t == 10 * 40 * MS as i64)
            .unwrap();
        for &(t, a) in &points {
            assert!(a >= t && a - t <= (100 * MS) as i64, "T = {t} : {a}");
            if t >= t_i + (100 * MS) as i64 {
                assert!((a - t).abs() <= 1, "gel au-delà de 100 ms : T = {t} : {a}");
            }
        }
        assert!(
            points.iter().any(|&(t, a)| a > t + (40 * MS) as i64),
            "aucune avance : {points:?}"
        );
    }

    /// PCR de référence perdu (aucun autre PID de PCR) : l'arrivée ne reste au plafond qu'environ
    /// 1 s d'octets au débit médian, puis avance.
    #[test]
    fn lost_reference_pcr_does_not_freeze_the_clock() {
        let mut c = ArrivalClock::new();
        for (o, pcr) in cbr(5_000) {
            if pcr.is_some() && o * (TPB as u64) < 1_000 * MS {
                c.see(0x100, o, pcr_of(o * TPB as u64), false);
            }
        }
        // Dernier PCR vers 1 s ; 3 s plus tard, l'arrivée a avancé d'au moins 1,9 s.
        let a = c.arrival(4_000 * 500).unwrap();
        assert!(a >= (2_900 * MS) as i64 && a <= (4_000 * MS) as i64, "{a}");
    }

    /// Cas limite documenté (hypothèse de [`ArrivalClock::ceiling`]) : une **première** rafale de
    /// 1,2 s au débit médian (image I de 30 fois une P, PCR à 40 ms, aucune rafale comparable
    /// vue avant) lève le plafond pendant la rafale ; l'avance dépasse alors 100 ms, d'au plus
    /// l'excès de la rafale sur 1 s (200 ms). Les rafales suivantes de même taille ne le lèvent
    /// plus (`periodic_dense_i_frame_does_not_lift_the_ceiling`).
    #[test]
    fn burst_beyond_one_second_at_median_is_the_documented_limit() {
        let points = drive(30, |_| 40, |k| if k == 10 { 150_000 } else { 5_000 });
        let advance = points.iter().map(|&(t, a)| a - t).max().unwrap();
        assert!(
            advance > (100 * MS) as i64 && advance <= (300 * MS) as i64,
            "{advance}"
        );
        // Dans l'hypothèse (25 fois une P au plus) : au plus 100 ms.
        let points = drive(30, |_| 40, |k| if k == 10 { 120_000 } else { 5_000 });
        let advance = points.iter().map(|&(t, a)| a - t).max().unwrap();
        assert!(advance <= (100 * MS) as i64, "{advance}");
    }

    /// Ruling T13 (tour 2) : un intervalle aberrant très rapide (un second PCR un paquet plus
    /// tard, à +1 tick) ne fige pas l'arrivée quand la référence est ensuite perdue sans autre
    /// PID de PCR : le plafond se lève au débit médian, l'arrivée reprend après environ 1 s.
    #[test]
    fn fast_outlier_then_lost_reference_resumes_after_one_second() {
        let mut c = ArrivalClock::new();
        let (mut o, mut v) = (0u64, 0u64);
        for k in 0..30u64 {
            c.see(0x100, o, pcr_of(v), false);
            if k == 15 {
                c.see(0x100, o + 188, pcr_of(v + 1), false);
            }
            o += 15_040;
            v += 30 * MS;
        }
        c.see(0x100, o, pcr_of(v), false);
        let t0 = c.arrival(o).unwrap();
        // 10 s de flux sans PCR (4 Mb/s : 15 040 octets par 30 ms).
        let mut first_move = None;
        let mut last = t0;
        for q in (o..o + 15_040 * 333).step_by(188) {
            let a = c.arrival(q).unwrap();
            assert!(a >= last);
            last = a;
            let real_ms = (q - o) / 15_040 * 30;
            if a > t0 + (100 * MS) as i64 + 27 && first_move.is_none() {
                first_move = Some(real_ms);
            }
        }
        let moved = first_move.expect("arrivée figée");
        assert!((900..=1_100).contains(&moved), "reprise après {moved} ms");
        assert!(last - t0 >= (8_000 * MS) as i64, "{}", last - t0);
    }

    /// Ruling T13 (tour 2) : bascule de référence juste après une rafale dense sur l'ancienne
    /// référence : aucun saut entre deux paquets au-delà de ce que le plafond autorise (il se
    /// lève par paliers d'un intervalle de PCR de B, 30 ms), arrivée non décroissante, avance
    /// d'au plus 100 ms.
    #[test]
    fn switch_after_dense_burst_has_no_jump() {
        let mut c = ArrivalClock::new();
        let (mut o, mut v, mut vb) = (0u64, 0u64, 999_999u64);
        let (mut last, mut max_step, mut real) = (i64::MIN, 0i64, 0i64);
        for k in 0..200u64 {
            let step = if k == 49 { 15_040 * 12 } else { 15_040 };
            if k < 50 {
                c.see(0x100, o, pcr_of(v), false);
            }
            c.see(0x200, o + step / 2, pcr_of(vb + 15 * MS), false);
            for q in (o..o + step).step_by(188) {
                let r = real + (q - o) as i64 * (30 * MS) as i64 / step as i64;
                if let Some(a) = c.arrival(q) {
                    assert!(a >= last, "k = {k} : {a} < {last}");
                    if last != i64::MIN {
                        max_step = max_step.max(a - last);
                    }
                    last = a;
                    assert!(a - r <= (100 * MS) as i64 + 1, "k = {k} : avance {}", a - r);
                }
            }
            o += step;
            v += 30 * MS;
            vb += 30 * MS;
            real += (30 * MS) as i64;
        }
        assert_eq!(c.reference_pid(), Some(0x200));
        assert!(max_step <= (30 * MS) as i64 + 1, "saut de {max_step}");
    }

    /// Ruling T13 (tour 3, a) : l'intervalle aberrant très rapide est le **dernier** avant la
    /// perte de la référence : le débit d'extrapolation est le médian (pas celui de cet
    /// intervalle), l'arrivée reprend après environ 1 s.
    #[test]
    fn fast_outlier_as_last_pcr_does_not_freeze_the_clock() {
        let mut c = ArrivalClock::new();
        let (mut o, mut v) = (0u64, 0u64);
        for _ in 0..30u64 {
            c.see(0x100, o, pcr_of(v), false);
            o += 15_040;
            v += 30 * MS;
        }
        c.see(0x100, o, pcr_of(v), false);
        c.see(0x100, o + 188, pcr_of(v + 1), false);
        let t0 = c.arrival(o + 188).unwrap();
        let end = c.arrival(o + 15_040 * 333).unwrap();
        assert!(end - t0 >= (8_000 * MS) as i64, "{}", end - t0);
    }

    /// Ruling T13 (tour 3, a) : avec deux intervalles valides seulement, le débit est leur
    /// moyenne (une médiane basse rendrait le plus rapide).
    #[test]
    fn two_intervals_give_their_mean_rate() {
        let mut c = ArrivalClock::new();
        c.see(0x100, 0, pcr_of(0), false);
        c.see(0x100, 10_000, pcr_of(30 * MS), false);
        c.see(0x100, 40_000, pcr_of(60 * MS), false);
        // 40 000 octets en 60 ms : 40,5 ticks par octet ; 10 000 octets plus loin, +15 ms.
        let a = c.arrival(50_000).unwrap();
        assert!((a - (75 * MS) as i64).abs() <= 1, "{a}");
    }

    /// RPT.ARRIVAL.02 (M8a, Tâche 9) : TS à débit variable, PCR à 40 ms, une image I de 60 fois
    /// une P toutes les 25 images (la 1re au début du flux, comme `bars_vbr`) : la rafale d'une
    /// image I dure 2,4 s au débit médian (fait de P seules dès que la fenêtre des 15 intervalles
    /// ne contient plus d'image I), mais les PCR qui l'encadrent sont à 40 ms. L'arrivée ne
    /// dépasse pas le temps des PCR de plus de 100 ms (plafond), à chaque image I.
    #[ma_trace::covers("RPT.ARRIVAL.02")]
    #[test]
    fn periodic_dense_i_frame_does_not_lift_the_ceiling() {
        let points = drive(80, |_| 40, |k| if k % 25 == 0 { 60_000 } else { 1_000 });
        assert!(points.len() >= 75, "{}", points.len());
        for &(t, a) in &points {
            assert!(a >= t && a - t <= (100 * MS) as i64, "T = {t} : {a}");
        }
    }

    /// Délai borné à débit variable (ruling 13 de M8a) : images I de 60 fois une P toutes les 25
    /// images, PCR à 40 ms, puis plus aucun PCR de référence et aucun autre PID de PCR. L'arrivée
    /// reste au plafond (`T + 100 ms`) jusqu'à 3 fois la plus grosse rafale d'octets (180 000,
    /// 7,2 s au débit médian des P), puis avance au débit médian.
    #[test]
    fn lost_reference_pcr_on_vbr_resumes_after_three_bursts() {
        let mut c = ArrivalClock::new();
        let (mut o, mut v) = (0u64, 0u64);
        for k in 0..60usize {
            c.see(0x100, o, pcr_of(v), false);
            o += if k % 25 == 0 { 60_000 } else { 1_000 };
            v += 40 * MS;
        }
        // Dernier PCR (k = 60), après une P : rafale la plus grosse 60 000 octets.
        c.see(0x100, o, pcr_of(v), false);
        let cap = (v + 100 * MS) as i64;
        let mut resumed = None;
        let mut last = i64::MIN;
        for q in (o..o + 600_000).step_by(188) {
            let a = c.arrival(q).unwrap();
            assert!(a >= last, "offset {q} : {a} < {last}");
            last = a;
            if a > cap + 1 && resumed.is_none() {
                resumed = Some(q - o);
            }
        }
        let resumed = resumed.expect("arrivée figée");
        assert!(
            (180_000 - 188..=180_000 + 188).contains(&resumed),
            "reprise après {resumed} octets"
        );
        // Ensuite, au débit médian (1 000 octets par 40 ms) : 420 000 octets, 16,8 s.
        let after = last - cap;
        assert!(
            (after - (16_800 * MS) as i64).abs() <= (40 * MS) as i64,
            "{after}"
        );
    }
}
