//! Chiffres clés d'une courbe.

use crate::{AxisTime, CadenceSource, TICKS};

/// Millisecondes par heure.
const MS_PER_HOUR: f64 = 3_600_000.0;
/// Durée du plus long tronçon sous laquelle la pente n'est pas donnée : l'arrondi des horodatages
/// d'un flux parfait y paraîtrait comme une dérive (jusqu'à 1 200 ms/h sur deux images à 59,94
/// images/s et 90 kHz).
const MIN_SLOPE_SPAN: u64 = 10 * TICKS.unsigned_abs();

/// Chiffres clés d'une courbe, dans l'unité de ses valeurs (ticks de 27 MHz pour une dérive).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stats {
    pub min: i64,
    pub max: i64,
    /// Pente des moindres carrés, pour des valeurs en ticks de 27 MHz ; affichage seulement. `None` :
    /// cadence mesurée, ou aucun tronçon ne dure 10 s dans la fenêtre.
    pub slope_ms_per_hour: Option<f64>,
    /// Écart le plus grand entre deux points voisins d'un même tronçon, avec son signe.
    pub max_step: i64,
}

/// Calcule des [`Stats`] au fil des points, en mémoire constante.
///
/// Chaque tronçon est centré sur ses propres moyennes : une rupture ne compte ni dans la pente, ni
/// comme une marche.
#[derive(Debug, Clone, Default)]
pub struct StatsBuilder {
    no_slope: bool,
    range: Option<(i64, i64)>,
    max_step: i64,
    run: Option<Run>,
    /// Durée du plus long tronçon qui compte dans la pente.
    longest: u64,
    /// Sommes centrées des tronçons finis : t·v, t·t.
    done: (f64, f64),
}

/// Tronçon en cours : instants et valeurs comptés depuis son 1er point.
#[derive(Debug, Clone, Copy)]
struct Run {
    segment: u32,
    first: (i64, i64),
    last: i64,
    count: f64,
    mean: (f64, f64),
    tv: f64,
    tt: f64,
}

impl StatsBuilder {
    #[must_use]
    pub fn new() -> StatsBuilder {
        StatsBuilder::default()
    }

    /// Pour un écart à la cadence : sans pente si la cadence est mesurée ([`StatsBuilder::set_cadence`]).
    #[must_use]
    pub fn for_cadence(source: CadenceSource) -> StatsBuilder {
        StatsBuilder {
            no_slope: source == CadenceSource::Measured,
            ..StatsBuilder::default()
        }
    }

    /// Origine de la cadence des points à venir, à donner au début d'un tronçon. Mesurée : sa pente, nulle
    /// par construction, ne compte pas.
    pub fn set_cadence(&mut self, source: CadenceSource) {
        self.close();
        self.no_slope = source == CadenceSource::Measured;
    }

    /// Point suivant ; les points d'un tronçon se suivent. Rend son écart avec celui d'avant dans son
    /// tronçon, 0 pour le premier.
    pub fn push(&mut self, segment: u32, t: AxisTime, v: i64) -> i64 {
        let (min, max) = self.range.unwrap_or((v, v));
        self.range = Some((min.min(v), max.max(v)));
        if self.run.is_some_and(|r| r.segment != segment) {
            self.close();
        }
        let run = self.run.get_or_insert(Run {
            segment,
            first: (t.0, v),
            last: v,
            count: 0.0,
            mean: (0.0, 0.0),
            tv: 0.0,
            tt: 0.0,
        });
        let step = v.saturating_sub(run.last);
        if step.unsigned_abs() > self.max_step.unsigned_abs() {
            self.max_step = step;
        }
        run.last = v;
        if !self.no_slope {
            self.longest = self.longest.max(t.0.abs_diff(run.first.0));
        }
        // Méthode de Welford : aucune grande somme, donc aucune perte de précision sur 24 h.
        let (x, y) = (since(t.0, run.first.0), since(v, run.first.1));
        run.count += 1.0;
        let dx = x - run.mean.0;
        run.mean.0 += dx / run.count;
        run.mean.1 += (y - run.mean.1) / run.count;
        run.tt += dx * (x - run.mean.0);
        run.tv += dx * (y - run.mean.1);
        step
    }

    /// Marche connue par ailleurs, quand les points donnés en résument plusieurs.
    pub fn step(&mut self, step: i64) {
        if step.unsigned_abs() > self.max_step.unsigned_abs() {
            self.max_step = step;
        }
    }

    /// `None` sans aucun point.
    #[must_use]
    pub fn finish(mut self) -> Option<Stats> {
        self.close();
        let (min, max) = self.range?;
        let (tv, tt) = self.done;
        let slope = self.longest >= MIN_SLOPE_SPAN;
        Some(Stats {
            min,
            max,
            slope_ms_per_hour: (slope && tt > 0.0).then(|| tv / tt * MS_PER_HOUR),
            max_step: self.max_step,
        })
    }

    fn close(&mut self) {
        if let Some(run) = self.run.take().filter(|_| !self.no_slope) {
            self.done.0 += run.tv;
            self.done.1 += run.tt;
        }
    }
}

#[allow(
    clippy::cast_precision_loss,
    reason = "pente affichée : exact sous 2^53 ticks, soit dix ans"
)]
fn since(v: i64, first: i64) -> f64 {
    (i128::from(v) - i128::from(first)) as f64
}
