//! Horodatages MPEG : fréquences et déroulement des compteurs qui bouclent.

/// Fréquence de l'horloge PTS/DTS (Hz).
pub const PTS_HZ: u64 = 90_000;
/// Fréquence de l'horloge PCR (Hz).
pub const PCR_HZ: u64 = 27_000_000;

/// Erreur permise sur un instant tiré des PCR, en ticks de 27 MHz : ±500 ns, soit 13,5 ticks (H.222.0
/// §2.4.2.3), et le demi-tick d'arrondi d'une arrivée.
pub const PCR_TOLERANCE: u32 = 14;
/// Retard permis à un octet sur un instant de décodage. Un DTS ou un PTS est tronqué à 90 kHz
/// (`DTS = (f × td) DIV 300`, éq. 2-12) : le vrai instant suit `300 × DTS` de moins de 300 ticks, soit
/// 299 en entiers. S'y ajoute [`PCR_TOLERANCE`], celle de l'arrivée.
pub const STAMP_TOLERANCE: u32 = 299 + PCR_TOLERANCE;

/// Position sur l'axe commun des courbes, en ticks de 27 MHz : temps de décodage écoulé dans le
/// tronçon, les tronçons étant mis bout à bout. Ce n'est ni un horodatage ni un instant d'arrivée.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct AxisTime(pub i64);

/// Déroule un compteur de `bits` bits qui boucle (PTS, DTS, base PCR) en une valeur continue.
#[derive(Debug, Clone)]
pub struct TsUnwrapper {
    modulus: i64,
    last: Option<i64>,
}

impl TsUnwrapper {
    /// `bits` vaut 33 pour PTS/DTS et pour la base PCR. Il est ramené dans `1..=62` : le module
    /// `2^bits` doit rester un `i64` positif (`1i64 << 63` est négatif), pour le masque
    /// `modulus - 1` et la demi-période `modulus / 2`.
    #[must_use]
    pub fn new(bits: u32) -> Self {
        Self {
            modulus: 1i64 << bits.clamp(1, 62),
            last: None,
        }
    }

    /// Renvoie `raw + k·2^bits`, avec `k` tel que l'écart au dernier résultat soit minimal. Le
    /// premier appel renvoie `raw` réduit (voir ci-dessous), sans autre changement.
    ///
    /// `raw` est d'abord réduit modulo `2^bits` (bits de poids fort ignorés, comme ceux d'un
    /// champ lu sur plus de bits que le compteur). Une valeur au-delà de `i64::MAX` est ramenée à
    /// `i64::MAX` avant le masque : elle donne donc `2^bits − 1`.
    #[allow(
        clippy::should_implement_trait,
        reason = "interface du plan : méthode d'instance"
    )]
    pub fn unwrap(&mut self, raw: u64) -> i64 {
        let raw = i64::try_from(raw).unwrap_or(i64::MAX) & (self.modulus - 1);
        let v = match self.last {
            None => raw,
            Some(last) => {
                // Écart ramené dans [-modulus/2, modulus/2).
                let half = self.modulus / 2;
                let delta = (raw - last).rem_euclid(self.modulus);
                let delta = if delta >= half {
                    delta - self.modulus
                } else {
                    delta
                };
                last.saturating_add(delta)
            }
        };
        self.last = Some(v);
        v
    }
}

/// Référence d'horloge de programme : base 33 bits (90 kHz) et extension (0..300, 27 MHz).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Pcr {
    /// 33 bits.
    pub base: u64,
    /// Strictement inférieure à 300.
    pub ext: u16,
}

impl Pcr {
    /// Valeur en ticks de 27 MHz : `base × 300 + ext`. La base est masquée à ses 33 bits (une
    /// valeur construite à la main au-delà ne fait jamais déborder le calcul) ; `ext` est pris
    /// tel quel (au plus 65 535 : la somme tient toujours sur 64 bits).
    #[must_use]
    pub fn ticks(&self) -> u64 {
        (self.base & ((1 << 33) - 1)) * 300 + u64::from(self.ext)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pts_unwrap_crosses_33_bits() {
        let mut u = TsUnwrapper::new(33);
        let top = (1u64 << 33) - 90;
        assert_eq!(u.unwrap(top), i64::try_from(top).unwrap());
        assert_eq!(u.unwrap(10), (1i64 << 33) + 10);
    }

    #[test]
    fn small_backward_jump_is_not_a_wrap() {
        let mut u = TsUnwrapper::new(33);
        assert_eq!(u.unwrap(1000), 1000);
        assert_eq!(u.unwrap(900), 900);
    }

    #[test]
    fn pcr_ticks() {
        assert_eq!(Pcr { base: 1, ext: 299 }.ticks(), 599);
    }

    /// Base hors de ses 33 bits (valeur construite à la main) : masquée, jamais de dépassement.
    #[test]
    fn pcr_ticks_masks_base_to_33_bits() {
        let max = (1u64 << 33) - 1;
        assert_eq!(
            Pcr {
                base: max,
                ext: 299
            }
            .ticks(),
            max * 300 + 299
        );
        assert_eq!(
            Pcr {
                base: u64::MAX,
                ext: 0
            }
            .ticks(),
            max * 300
        );
        assert_eq!(
            Pcr {
                base: (1 << 33) + 5,
                ext: 1
            }
            .ticks(),
            1_501
        );
        assert_eq!(
            Pcr {
                base: u64::MAX,
                ext: u16::MAX
            }
            .ticks(),
            max * 300 + u64::from(u16::MAX)
        );
    }
}
