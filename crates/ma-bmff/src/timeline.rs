//! Instant de présentation d'un échantillon : liste d'édition et horloge commune (90 kHz).
//!
//! Liste d'édition prise en charge : entrées vides (`media_time = −1`) en tête, puis **une**
//! entrée normale à `media_rate` 1. Ailleurs, la 1re entrée non vide est appliquée et
//! [`Timeline::supported`] est faux (le contrôle et son message sont ceux de la Tâche 11).

use crate::movie::Track;

/// `media_rate` 1 en 16.16.
const RATE_ONE: i32 = 0x0001_0000;

/// Passage du temps d'une piste à son instant de présentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timeline {
    /// Timescale de la piste.
    track_timescale: u32,
    /// Timescale du film (0 : inconnu, le retard des entrées vides est alors ignoré).
    movie_timescale: u32,
    /// `media_time` de l'entrée retenue (timescale de la piste).
    media_time: i64,
    /// Somme des entrées vides de tête (timescale du film).
    empty: u64,
    supported: bool,
}

/// Arrondi au plus proche, moitié vers +∞, sur la valeur exacte `num / den` en ticks de 90 kHz :
/// `floor((num·90 000 + den/2) / den)`, calcul en `i128` saturé, résultat borné à `i64`.
/// `den` nul : 0.
#[must_use]
pub fn to_90k(num: i128, den: u64) -> i64 {
    if den == 0 {
        return 0;
    }
    let den = i128::from(den);
    let v = num
        .saturating_mul(90_000)
        .saturating_add(den / 2)
        .div_euclid(den);
    i64::try_from(v).unwrap_or(if v < 0 { i64::MIN } else { i64::MAX })
}

impl Timeline {
    /// Ligne de temps de `track` dans un film de timescale `movie_timescale`.
    #[must_use]
    pub fn of(track: &Track, movie_timescale: u32) -> Timeline {
        let mut empty = 0u64;
        let mut chosen = None;
        let mut non_empty = 0usize;
        let mut empty_after = false;
        for e in &track.edits {
            if e.media_time == -1 {
                if chosen.is_some() {
                    empty_after = true;
                } else {
                    empty = empty.saturating_add(e.duration);
                }
            } else {
                non_empty += 1;
                chosen.get_or_insert(e);
            }
        }
        let supported = match chosen {
            None => track.edits.is_empty(),
            Some(e) => non_empty == 1 && !empty_after && e.rate == RATE_ONE,
        };
        Timeline {
            track_timescale: track.timescale,
            movie_timescale,
            media_time: chosen.map_or(0, |e| e.media_time),
            empty,
            supported,
        }
    }

    fn raw(&self, dts: u64, cts_offset: i32) -> i128 {
        i128::from(dts) + i128::from(cts_offset) - i128::from(self.media_time)
    }

    /// Instant de présentation brut (timescale de la piste) : `dts + cts_offset − media_time` de
    /// l'entrée retenue, borné à `i64`.
    #[must_use]
    pub fn raw_presentation(&self, dts: u64, cts_offset: i32) -> i64 {
        let v = self.raw(dts, cts_offset);
        i64::try_from(v).unwrap_or(if v < 0 { i64::MIN } else { i64::MAX })
    }

    /// Même instant dans l'horloge commune (ticks de 90 kHz), retard des entrées vides de tête
    /// compris, un seul arrondi :
    /// `to_90k((dts + cts − media_time)·T_film + vide·T_piste, T_piste·T_film)`.
    ///
    /// Erreur ≤ ½ tick par rapport à la valeur exacte (les tests comparent à ½ tick près) ; la
    /// durée d'une unité est `round(fin) − round(début)` ([`Self::duration_common`]), si bien que
    /// les unités d'une piste se suivent sans trou ni recouvrement. Timescale de piste nul : 0.
    #[must_use]
    pub fn common(&self, dts: u64, cts_offset: i32) -> i64 {
        let raw = self.raw(dts, cts_offset);
        if self.movie_timescale == 0 {
            return to_90k(raw, u64::from(self.track_timescale));
        }
        let tf = i128::from(self.movie_timescale);
        let tp = i128::from(self.track_timescale);
        let num = raw
            .saturating_mul(tf)
            .saturating_add(i128::from(self.empty).saturating_mul(tp));
        to_90k(
            num,
            u64::from(self.track_timescale) * u64::from(self.movie_timescale),
        )
    }

    /// Durée de `start_dts` à `end_dts` dans l'horloge commune : `round(fin) − round(début)`.
    #[must_use]
    pub fn duration_common(&self, start_dts: u64, end_dts: u64) -> i64 {
        self.common(end_dts, 0)
            .saturating_sub(self.common(start_dts, 0))
    }

    /// Liste d'édition prise en charge : entrées vides en tête puis une seule entrée normale à
    /// `media_rate` 1 (ou pas de liste). Faux : la 1re entrée non vide est appliquée.
    #[must_use]
    pub fn supported(&self) -> bool {
        self.supported
    }
}
