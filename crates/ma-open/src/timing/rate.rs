//! Cadence de référence de chaque tronçon.

use ma_timing::{CadenceSource, MeanRate, NotApplicable, Rational, TICKS, cadence, to_ticks};

use super::clock::Segs;
use super::pictures::Declared;

/// Premiers pas d'un tronçon, dont la médiane donne la durée usuelle d'une trame.
const WARM: usize = 32;
/// Points gardés au plus par tronçon ; au-delà, un sur deux.
const MAX_POINTS: usize = 4_096;
/// Écart à une droite au-delà duquel une cadence n'est plus constante, au plus et au moins.
const BEND: (i64, i64) = (TICKS / 1_000, TICKS / 100);
/// Écart, sur toute la durée d'un tronçon, sous lequel deux cadences ne se distinguent pas.
const SAME: u64 = TICKS.unsigned_abs() / 1_000;

/// Durée d'une trame à `rate` images par seconde.
pub(super) fn field(rate: Rational) -> Rational {
    Rational {
        num: rate.den,
        den: rate.num.saturating_mul(2),
    }
}

/// Pas entre deux images sûres : trames affichées, ticks.
type Step = (u64, i64);

/// Mesure la cadence d'un tronçon, et si elle est constante. Mémoire bornée.
///
/// Un pas irrégulier isolé (image absente) n'est pas un changement de cadence : il est laissé de côté.
/// Deux de suite en sont un. Ce qui reste doit suivre une droite, et donne la référence : une moyenne qui
/// compterait les trous ne serait celle d'aucune image.
#[derive(Debug, Default)]
pub(super) struct Meter {
    mean: MeanRate,
    /// Dernière image sûre, et trames affichées depuis ; `None` : une durée est inconnue.
    last: Option<(i64, Option<u64>)>,
    warm: Vec<Step>,
    /// Durée usuelle d'une trame.
    unit: Option<i64>,
    /// Pas irrégulier, pas encore suivi d'un autre.
    held: Option<Step>,
    streak: bool,
    off: u64,
    total: u64,
    sum: Step,
    points: Vec<Step>,
    /// Durée entre deux points ; 0 : la première, d'une seconde.
    window: i64,
    /// Des images n'ont pas compté.
    left: bool,
    /// Des durées affichées manquent : `sum` ne vaut pas pour tout le tronçon.
    unknown: bool,
}

impl Meter {
    /// Image sûre, en ordre de présentation.
    pub(super) fn push(&mut self, pts: i64, shown: u8, time_base: Rational) {
        self.mean.push(pts, shown, time_base);
        let t = to_ticks(pts, time_base);
        let fields = (shown > 0).then_some(u64::from(shown));
        self.unknown |= shown == 0;
        if let Some((before, Some(fields))) = self.last.replace((t, fields)) {
            self.step((fields, t.saturating_sub(before)));
        }
    }

    /// Image présente, mais dont le PTS n'est pas sûr : seule sa durée compte.
    pub(super) fn pass(&mut self, shown: u8) {
        self.left = true;
        self.unknown |= shown == 0;
        self.mean.pass(shown);
        if let Some((_, fields)) = &mut self.last {
            *fields = fields
                .filter(|_| shown > 0)
                .map(|f| f.saturating_add(shown.into()));
        }
    }

    /// Image hors de toute suite.
    pub(super) fn leave(&mut self) {
        self.left = true;
        self.restart();
    }

    /// Nouvelle suite.
    pub(super) fn restart(&mut self) {
        self.mean.restart();
        self.last = None;
        self.held = None;
        self.streak = false;
    }

    fn step(&mut self, step: Step) {
        if let Some(unit) = self.unit {
            self.sort(step, unit);
            return;
        }
        self.warm.push(step);
        if self.warm.len() == WARM {
            self.settle();
        }
    }

    /// Choisit la durée usuelle, et classe les pas qui l'attendaient.
    fn settle(&mut self) {
        let per =
            |&(fields, ticks): &Step| ticks / i64::try_from(fields).unwrap_or(i64::MAX).max(1);
        let mut units: Vec<_> = self.warm.iter().map(per).collect();
        units.sort_unstable();
        let Some(&unit) = units.get(units.len() / 2) else {
            return;
        };
        let unit = unit.max(1);
        self.unit = Some(unit);
        for step in std::mem::take(&mut self.warm) {
            self.sort(step, unit);
        }
    }

    fn sort(&mut self, step: Step, unit: i64) {
        self.total += 1;
        let want = i64::try_from(step.0)
            .unwrap_or(i64::MAX)
            .saturating_mul(unit);
        if step.1.abs_diff(want) < unit.unsigned_abs() {
            self.held = None;
            self.streak = false;
            self.add(step);
            return;
        }
        self.off += 1;
        if let Some(before) = self.held.take() {
            self.streak = true;
            self.add(before);
        }
        if self.streak {
            self.add(step);
        } else {
            self.held = Some(step);
        }
    }

    fn add(&mut self, step: Step) {
        self.sum.0 = self.sum.0.saturating_add(step.0);
        self.sum.1 = self.sum.1.saturating_add(step.1);
        let window = self.window.max(TICKS);
        let last = self.points.last().map_or(0, |p| p.1);
        if self.sum.1.abs_diff(last) < window.unsigned_abs() {
            return;
        }
        self.points.push(self.sum);
        if self.points.len() == MAX_POINTS {
            let mut keep = false;
            self.points.retain(|_| {
                keep = !keep;
                !keep
            });
            self.window = window.saturating_mul(2);
        }
    }

    /// `threshold` : seuil des écarts, en ticks.
    pub(super) fn finish(mut self, threshold: i64) -> Found {
        self.settle();
        let beyond = if threshold > 0 {
            (threshold / 4).clamp(BEND.0, BEND.1)
        } else {
            BEND.1
        };
        let (fields, ticks) = self.sum;
        // Écart à la droite qui joint les deux bouts : une dérive constante n'en fait aucun.
        let bent = |p: &Step| {
            let on_line = i128::from(ticks) * i128::from(p.0) / i128::from(fields.max(1));
            (i128::from(p.1) - on_line).unsigned_abs() > u128::from(beyond.unsigned_abs())
        };
        let regular = u64::try_from(ticks)
            .ok()
            .filter(|_| !self.unknown)
            .and_then(|ticks| {
                let num = fields.saturating_mul(TICKS.unsigned_abs() / 2);
                Rational::reduced(num, ticks)
            });
        Found {
            mean: regular.or_else(|| self.mean.rate()),
            sum: self.sum,
            variable: self.off.saturating_mul(10) > self.total || self.points.iter().any(bent),
            left: self.left,
        }
    }
}

/// Cadence mesurée d'un tronçon.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Found {
    mean: Option<Rational>,
    sum: Step,
    variable: bool,
    left: bool,
}

/// Référence d'un tronçon. `Err(None)` : aucune image assez sûre pour en donner une.
pub(super) type Reference = Result<(Rational, CadenceSource), Option<NotApplicable>>;

/// Références de tous les tronçons.
#[derive(Debug)]
pub(super) struct References {
    list: Vec<Reference>,
    /// Celle du plus long tronçon qui en a une.
    pub main: Option<(Rational, CadenceSource)>,
    /// Raison pour laquelle aucun écart à la cadence n'a d'objet, dans toute la vidéo.
    pub absent: Option<NotApplicable>,
}

impl References {
    /// `found` : place de la 1re image d'un tronçon, et ce qu'il a donné, par place croissante.
    pub(super) fn new(
        segs: &Segs,
        found: impl Iterator<Item = (u64, Found)>,
        declared: &Declared,
    ) -> References {
        let mut all = vec![None::<Found>; segs.list.len()];
        let mut i = 0;
        for (place, f) in found {
            i = segs.find(i, place);
            all[i].get_or_insert(f);
        }
        let mut list: Vec<Reference> = all
            .iter()
            .map(|f| reference(f.unwrap_or_default(), declared))
            .collect();
        // Un tronçon trop court pour reconnaître sa cadence suit celle d'un autre, si rien ne l'en
        // distingue.
        let mut known: Vec<(Rational, CadenceSource)> = Vec::new();
        for r in list.iter().flatten() {
            if matches!(r.1, CadenceSource::Recognised { .. }) && known.iter().all(|k| k.0 != r.0) {
                known.push(*r);
            }
        }
        for (r, f) in list.iter_mut().zip(&all) {
            let (Ok((_, CadenceSource::Measured)), Some(f)) = (&*r, f) else {
                continue;
            };
            let fields = i64::try_from(f.sum.0).unwrap_or(i64::MAX);
            let same = |k: &&(Rational, CadenceSource)| {
                to_ticks(fields, field(k.0)).abs_diff(f.sum.1) <= SAME
            };
            if let Some(k) = known.iter().find(same) {
                *r = Ok(*k);
            }
        }
        let length = |i: usize| all[i].map_or(0, |f| f.sum.1);
        let main = (0..list.len())
            .filter(|&i| list[i].is_ok())
            .max_by_key(|&i| (length(i), std::cmp::Reverse(i)))
            .and_then(|i| list[i].ok());
        let unsure = list.contains(&Err(None));
        let absent = (main.is_none() && !unsure).then(|| {
            if list.contains(&Err(Some(NotApplicable::VariableRate))) {
                NotApplicable::VariableRate
            } else {
                NotApplicable::TooFewPictures
            }
        });
        References { list, main, absent }
    }

    pub(super) fn of(&self, segment: usize) -> Reference {
        self.list
            .get(segment)
            .copied()
            .unwrap_or(Err(Some(NotApplicable::TooFewPictures)))
    }

    /// Origine à donner à l'écart audio/vidéo : mesurée si elle l'est partout.
    pub(super) fn source(&self) -> CadenceSource {
        let measured = |r: &Reference| matches!(r, Ok((_, CadenceSource::Measured)));
        let better = |r: &Reference| r.is_ok() && !measured(r);
        if self.list.iter().any(measured) && !self.list.iter().any(better) {
            CadenceSource::Measured
        } else {
            CadenceSource::Declared
        }
    }
}

fn reference(found: Found, declared: &Declared) -> Reference {
    if found.mean.is_none() && found.left && !declared.several {
        return declared
            .rate
            .map(|r| (r, CadenceSource::Declared))
            .ok_or(None);
    }
    let (rate, source) = cadence(declared.rate, declared.several, found.mean)?;
    if source != CadenceSource::Declared && found.variable {
        return Err(Some(NotApplicable::VariableRate));
    }
    Ok((rate, source))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HZ: Rational = Rational {
        num: 1,
        den: 90_000,
    };

    fn measure(steps: impl IntoIterator<Item = i64>) -> Found {
        let mut m = Meter::default();
        let mut t = 0;
        m.push(t, 2, HZ);
        for s in steps {
            t += s;
            m.push(t, 2, HZ);
        }
        m.finish(40 * TICKS / 1_000)
    }

    /// Quelques images absentes ne font pas une cadence variable ; une sur dix, si.
    #[test]
    fn isolated_holes_are_not_a_variable_rate() {
        let every = |n: i64| (0..1_000).map(move |i| if i % n == n - 1 { 7_200 } else { 3_600 });
        let some = measure(every(20));
        assert!(!some.variable);
        let (rate, source) = reference(some, &Declared::default()).unwrap();
        assert_eq!(rate, Rational { num: 25, den: 1 });
        assert_eq!(source, CadenceSource::Recognised { ppm: 0 });
        assert!(measure(every(8)).variable);
    }

    #[test]
    fn a_constant_drift_is_not_a_bend() {
        // 300 ppm, et l'arrondi à la milliseconde d'un conteneur.
        let exact = |i: i64| i * 3_600 * 10_003 / 10_000;
        let ms = |i: i64| (exact(i) + 45).div_euclid(90) * 90;
        assert!(!measure((0..90_000).map(|i| exact(i + 1) - exact(i))).variable);
        assert!(!measure((0..90_000).map(|i| ms(i + 1) - ms(i))).variable);
        // 23,976 puis 24 images par seconde, une minute chacune.
        let two = (0..2_880).map(|i| if i < 1_440 { 3_754 } else { 3_750 });
        assert!(measure(two).variable);
    }

    /// Tronçon de plusieurs jours : la mémoire ne suit pas.
    #[test]
    fn points_stay_bounded() {
        let mut m = Meter::default();
        for i in 0..20_000 {
            m.push(i * 90_000, 50, HZ);
        }
        assert!(m.points.len() < MAX_POINTS);
        assert!(!m.finish(0).variable);
    }

    /// Images à PTS incertain : elles comptent pour leur durée, jamais pour leur instant.
    #[test]
    fn unsure_pictures_only_count_their_fields() {
        let mut m = Meter::default();
        for i in 0..400 {
            if i % 20 < 15 {
                m.pass(2);
            } else {
                // 24000/1001 : 3 753,75 ticks.
                m.push(i * 15_015 / 4, 2, HZ);
            }
        }
        let f = m.finish(0);
        assert!(f.left && !f.variable);
        let got = reference(f, &Declared::default()).unwrap();
        let film = Rational {
            num: 24_000,
            den: 1_001,
        };
        assert_eq!(got.0, film);
    }

    #[test]
    fn hostile_steps_do_not_overflow() {
        for t in [i64::MIN, i64::MAX, 0] {
            let mut m = Meter::default();
            for i in 0..100 {
                m.push(if i % 2 == 0 { t } else { -(t / 2) }, u8::MAX, HZ);
                m.pass(0);
                m.push(t, 1, HZ);
            }
            let _ = m.finish(i64::MAX);
        }
    }
}
