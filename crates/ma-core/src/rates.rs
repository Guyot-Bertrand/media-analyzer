//! Débit max d'un flux sur fenêtres glissantes d'une seconde, d'après les tailles et les temps de
//! décodage (définition du `maxBitrate` d'ISO/IEC 14496-1 §7.2.6.6).

use std::collections::VecDeque;

/// Débit max sur fenêtres glissantes d'une seconde : max sur `k` de `Σ 8·taille_j` pour
/// `dts_k − T < dts_j ≤ dts_k` (`T` = timescale), en bits par seconde. Échantillons poussés dans
/// l'ordre de décodage. Un `dts` qui recule (fMP4 hostile, `tfdt` remis à zéro) est une
/// discontinuité : la fenêtre est vidée et la mesure repart, le max déjà vu est gardé (le max est
/// celui de chaque suite de `dts` non décroissants). Les échantillons de même `dts` sont fondus
/// en une entrée : la mémoire est bornée par les `dts` distincts d'une fenêtre, quel que soit le
/// fichier. Timescale nul : 0.
#[derive(Debug, Clone)]
pub struct SlidingMax {
    timescale: u64,
    /// `(dts, bits)` de la fenêtre courante.
    window: VecDeque<(u64, u64)>,
    sum: u64,
    max: u64,
    /// `dts` de l'échantillon qui a atteint `max`.
    at: Option<u64>,
    peak: usize,
}

impl SlidingMax {
    #[must_use]
    pub fn new(timescale: u32) -> SlidingMax {
        SlidingMax {
            timescale: u64::from(timescale),
            window: VecDeque::new(),
            sum: 0,
            max: 0,
            at: None,
            peak: 0,
        }
    }

    /// Ajoute l'échantillon de temps de décodage `dts` et de `size` octets.
    pub fn push(&mut self, dts: u64, size: u32) {
        if self.timescale == 0 {
            return;
        }
        let bits = 8 * u64::from(size);
        match self.window.back_mut() {
            // Discontinuité : la fenêtre repart.
            Some(back) if dts < back.0 => {
                self.window.clear();
                self.sum = 0;
            }
            // Même `dts` : fondu dans la dernière entrée (la fenêtre n'a rien à retirer).
            Some(back) if dts == back.0 => {
                back.1 = back.1.saturating_add(bits);
                self.sum = self.sum.saturating_add(bits);
                self.keep(dts);
                return;
            }
            _ => {}
        }
        while let Some(&(d, old)) = self.window.front() {
            if d.saturating_add(self.timescale) > dts {
                break;
            }
            self.window.pop_front();
            self.sum = self.sum.saturating_sub(old);
        }
        self.window.push_back((dts, bits));
        self.sum = self.sum.saturating_add(bits);
        self.keep(dts);
        self.peak = self.peak.max(self.window.len());
    }

    fn keep(&mut self, dts: u64) {
        if self.at.is_none() || self.sum > self.max {
            self.max = self.sum;
            self.at = Some(dts);
        }
    }

    /// Débit max vu (bits par seconde) ; 0 sans échantillon.
    #[must_use]
    pub fn max_bps(&self) -> u64 {
        self.max
    }

    /// `dts` de l'échantillon qui ferme la 1re fenêtre de débit [`Self::max_bps`] ; `None` sans
    /// échantillon.
    #[must_use]
    pub fn max_at(&self) -> Option<u64> {
        self.at
    }

    /// Diagnostic, pas un contrat : entrées gardées au plus à la fois (borne de la mémoire,
    /// observée par les tests).
    #[must_use]
    pub fn peak_len(&self) -> usize {
        self.peak
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn max_is_dated() {
        let mut m = SlidingMax::new(1_000);
        assert_eq!((m.max_bps(), m.max_at()), (0, None));
        for (dts, size) in [
            (0, 10),
            (500, 20),
            (999, 30),
            (1_000, 10),
            (1_900, 20),
            (2_500, 1),
        ] {
            m.push(dts, size);
        }
        // 0 à 999 : 60 octets ; les fenêtres suivantes n'y reviennent qu'à égalité.
        assert_eq!((m.max_bps(), m.max_at()), (480, Some(999)));
        // Même `dts` : fondu, l'instant est le sien.
        m.push(2_500, 100);
        assert_eq!((m.max_bps(), m.max_at()), (8 * 121, Some(2_500)));
        // Un `dts` qui recule vide la fenêtre et garde le max.
        m.push(0, 50);
        assert_eq!((m.max_bps(), m.max_at()), (8 * 121, Some(2_500)));
    }
}
