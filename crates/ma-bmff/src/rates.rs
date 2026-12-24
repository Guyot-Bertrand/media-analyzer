//! Débits mesurés sur les tailles et les temps de décodage des échantillons, sans codec : débit
//! max sur fenêtres glissantes d'une seconde (définition du `maxBitrate` d'ISO/IEC 14496-1
//! §7.2.6.6) et débit moyen. Comparés par M8c aux débits déclarés (`btrt`, `esds`).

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
                self.max = self.max.max(self.sum);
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
        self.max = self.max.max(self.sum);
        self.peak = self.peak.max(self.window.len());
    }

    /// Débit max vu (bits par seconde) ; 0 sans échantillon.
    #[must_use]
    pub fn max_bps(&self) -> u64 {
        self.max
    }

    /// Diagnostic, pas un contrat : entrées gardées au plus à la fois (borne de la mémoire,
    /// observée par les tests).
    #[must_use]
    pub fn peak_len(&self) -> usize {
        self.peak
    }
}

/// Débit moyen = Σ 8·taille × timescale / Σ durées, en `u128` (saturé à `u64::MAX`) ; 0 si
/// `ticks` est nul.
#[must_use]
pub fn avg_bitrate(bytes: u128, ticks: u128, timescale: u32) -> u64 {
    if ticks == 0 {
        return 0;
    }
    let bps = bytes
        .saturating_mul(8)
        .saturating_mul(u128::from(timescale))
        / ticks;
    u64::try_from(bps).unwrap_or(u64::MAX)
}
