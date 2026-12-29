//! Alignement des segments d'une Representation sur sa base (`DASH.CHECK.06`) : instants déclarés
//! et mesurés, en ticks à 90 kHz depuis le début de la Period.

use crate::ott::dash::DashSegments;
use crate::ott::head_probe::ts_diff;

/// Écarts égaux à cela près (1 ms) d'un segment au suivant : un seul défaut.
const SAME: i64 = 90;

/// Début d'un segment. `measured` : modulo 2^33.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Start {
    pub(super) declared: Option<i64>,
    pub(super) measured: Option<i64>,
}

/// Débuts des segments d'une Representation vidéo.
#[derive(Clone, Default)]
pub(super) struct Starts {
    pub(super) all: Vec<Start>,
    /// Durée d'image mesurée.
    pub(super) frame: Option<i64>,
    /// Pour leurs numéros ; `None` : le rang.
    pub(super) segs: Option<DashSegments>,
}

impl Starts {
    pub(super) fn number(&self, rank: u64) -> u64 {
        let s = self.segs.as_ref().and_then(|s| s.get(rank));
        s.and_then(|s| s.number).unwrap_or(rank)
    }

    /// Donne aux segments non mesurés (absents) l'instant que leurs voisins mesurés, avant et
    /// après, permettent : leur début déclaré, plus l'écart du mesuré au déclaré de ces deux
    /// voisins, s'il est le même à `tolerance` près. Pour la base d'un groupe seulement : un début déduit sert à
    /// juger les autres, il n'est jamais jugé.
    pub(super) fn fill_gaps(&mut self, tolerance: i64) {
        let drift = |s: &Start| Some(ts_diff(s.measured?, s.declared?));
        let mut before: Option<(usize, i64)> = None;
        for k in 0..self.all.len() {
            let Some(after) = drift(&self.all[k]) else {
                continue;
            };
            if let Some((from, d)) = before
                && ts_diff(after, d).abs() <= tolerance
            {
                for s in &mut self.all[from + 1..k] {
                    if s.measured.is_none() {
                        s.measured = s.declared.map(|t| t + d);
                    }
                }
            }
            before = Some((k, after));
        }
    }
}

/// Écart déclaré de `s` à `base`.
pub(super) fn declared_offset(s: &Start, base: &Start) -> Option<i64> {
    s.declared?.checked_sub(base.declared?)
}

/// Écart mesuré de `s` à `base`. `said` : l'écart déclaré de l'un des deux a déjà été dit ; `None` si
/// la mesure ne fait que le confirmer, à cette tolérance près.
pub(super) fn measured_offset(s: &Start, base: &Start, said: Option<i64>) -> Option<i64> {
    let offset = ts_diff(s.measured?, base.measured?);
    let confirmed = said
        .zip(declared_offset(s, base))
        .is_some_and(|(tolerance, d)| ts_diff(offset, d).abs() <= tolerance);
    (!confirmed).then_some(offset)
}

/// Suite de segments décalés du même côté.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Shift {
    pub(super) rank: u64,
    /// Écart du premier.
    pub(super) offset: i64,
    /// Le plus grand.
    pub(super) worst: i64,
    /// Le même tout du long ; sinon, il dérive.
    pub(super) steady: bool,
    pub(super) count: u64,
}

/// Regroupe les écarts de segments successifs, donnés dans l'ordre de leurs rangs.
#[derive(Default)]
pub(super) struct Shifts(Option<Shift>);

impl Shifts {
    /// Écart du segment `rank` (`None` : aligné ou inconnu) ; rend la suite qu'il termine.
    pub(super) fn push(&mut self, rank: u64, offset: Option<i64>) -> Option<Shift> {
        if let (Some(s), Some(o)) = (&mut self.0, offset)
            && s.offset.signum() == o.signum()
        {
            s.count += 1;
            s.steady &= s.offset.abs_diff(o) <= SAME.unsigned_abs();
            if o.unsigned_abs() > s.worst.unsigned_abs() {
                s.worst = o;
            }
            return None;
        }
        let next = offset.map(|offset| Shift {
            rank,
            offset,
            worst: offset,
            steady: true,
            count: 1,
        });
        std::mem::replace(&mut self.0, next)
    }

    /// Dernière suite.
    pub(super) fn end(self) -> Option<Shift> {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use ma_trace::covers;

    use super::*;

    fn start(declared: i64, measured: impl Into<Option<i64>>) -> Start {
        Start {
            declared: Some(declared),
            measured: measured.into(),
        }
    }

    #[covers("DASH.CHECK.06")]
    #[test]
    fn missing_base_is_placed_between_its_neighbours() {
        let mut s = Starts {
            all: vec![
                start(0, None),
                start(100, 1_100),
                start(200, None),
                start(300, None),
                start(400, 1_401),
                start(500, None),
                start(600, 9_000),
                start(700, None),
            ],
            ..Starts::default()
        };
        s.fill_gaps(10);
        let got: Vec<_> = s.all.iter().map(|s| s.measured).collect();
        // Bords, et voisins qui se contredisent : inconnus.
        let want = [
            None,
            Some(1_100),
            Some(1_200),
            Some(1_300),
            Some(1_401),
            None,
            Some(9_000),
            None,
        ];
        assert_eq!(got, want);
    }

    #[covers("DASH.CHECK.06")]
    #[test]
    fn a_run_of_offsets_makes_one_fault() {
        let mut s = Shifts::default();
        let offsets = [
            None,
            Some(900),
            Some(950),
            None,
            Some(900),
            Some(1_800),
            Some(2_700),
            Some(1_000),
            Some(-900),
            Some(-300),
        ];
        let mut got: Vec<_> = (0..)
            .zip(offsets)
            .filter_map(|(k, o)| s.push(k, o))
            .collect();
        got.extend(s.end());
        let got: Vec<_> = got
            .iter()
            .map(|s| (s.rank, s.offset, s.worst, s.steady, s.count))
            .collect();
        let want = [
            (1, 900, 950, true, 2),
            (4, 900, 2_700, false, 4),
            (8, -900, -900, false, 2),
        ];
        assert_eq!(got, want);
    }

    /// Un écart déjà dit d'après les instants déclarés ne l'est pas une seconde fois ; un
    /// horodatage de 33 bits qui repasse par zéro n'est pas un écart.
    #[covers("DASH.CHECK.06")]
    #[test]
    fn measured_offset_not_said_twice() {
        let (base, late) = (start(0, 0), start(18_000, 18_000));
        assert_eq!(declared_offset(&late, &base), Some(18_000));
        assert_eq!(measured_offset(&late, &base, Some(1_800)), None);
        assert_eq!(measured_offset(&late, &base, None), Some(18_000));
        assert_eq!(
            measured_offset(&start(0, 18_000), &base, Some(1_800)),
            Some(18_000)
        );
        let wrapped = start(0, (1 << 33) - 90);
        assert_eq!(measured_offset(&wrapped, &base, None), Some(-90));
    }
}
