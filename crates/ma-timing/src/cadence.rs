//! Écart à la cadence.

pub use ma_core::Rational;

use crate::exact::{fields_span, nearest_fields, span, to_ticks};
use crate::{NotApplicable, TICKS};

/// Cadences normalisées, en images par seconde.
const STANDARD: [Rational; 12] = [
    rate(24_000, 1001),
    rate(24, 1),
    rate(25, 1),
    rate(30_000, 1001),
    rate(30, 1),
    rate(48, 1),
    rate(50, 1),
    rate(60_000, 1001),
    rate(60, 1),
    rate(100, 1),
    rate(120_000, 1001),
    rate(120, 1),
];
/// Écart le plus grand entre la moyenne et la cadence reconnue.
const MAX_PPM: u128 = 200;
const MILLION: u128 = 1_000_000;

const fn rate(num: u64, den: u64) -> Rational {
    Rational { num, den }
}

/// D'où vient la cadence de référence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CadenceSource {
    Declared,
    /// Cadence normalisée la plus proche de la moyenne, qui la dépasse de `ppm` (arrondi).
    Recognised {
        ppm: i32,
    },
    /// La moyenne elle-même : la pente serait nulle par construction, elle n'est pas donnée, et
    /// l'écart audio/vidéo est sans objet ([`crate::AudioCurve::new`]).
    Measured,
}

/// Cadence de référence de [`CadenceGap`], et son origine.
///
/// - `declared` : cadence des images **affichées** (`SeqInfo::frame_rate`), pas des images codées
///   (`VideoFacts::picture_rate`, double en HEVC codé en trames). `None` si le flux ne la dit pas
///   fixe : un H.264 sans `fixed_frame_rate_flag` = 1 n'est pas variable pour autant.
/// - `variable` : cadence déclarée variable.
/// - `mean` : moyenne mesurée ([`MeanRate::rate`]), à donner même avec une cadence déclarée. `None`
///   veut dire « moins de deux images à des instants différents » : rien à comparer.
pub fn cadence(
    declared: Option<Rational>,
    variable: bool,
    mean: Option<Rational>,
) -> Result<(Rational, CadenceSource), NotApplicable> {
    if variable {
        return Err(NotApplicable::VariableRate);
    }
    let mean = mean.ok_or(NotApplicable::TooFewPictures)?;
    let valid = |r: &Rational| r.num != 0 && r.den != 0;
    if let Some(declared) = declared.filter(valid) {
        return Ok((declared, CadenceSource::Declared));
    }
    if !valid(&mean) {
        return Err(NotApplicable::UnknownRate);
    }
    // Les cadences normalisées sont à plus de 400 ppm l'une de l'autre : une seule convient.
    let known = STANDARD
        .into_iter()
        .find_map(|s| Some((s, CadenceSource::Recognised { ppm: ppm(mean, s)? })));
    Ok(known.unwrap_or((mean, CadenceSource::Measured)))
}

/// Écart de `mean` à `standard`, arrondi ; `None` au-delà de [`MAX_PPM`], jugé sans arrondi.
fn ppm(mean: Rational, standard: Rational) -> Option<i32> {
    let (a, b) = (
        u128::from(mean.num) * u128::from(standard.den),
        u128::from(standard.num) * u128::from(mean.den),
    );
    let gap = a.abs_diff(b) * MILLION;
    if gap > MAX_PPM * b {
        return None;
    }
    let ppm = i32::try_from((gap + b / 2) / b).ok()?;
    Some(if a < b { -ppm } else { ppm })
}

/// Cadence moyenne d'une vidéo, en images affichées (deux trames) par seconde.
///
/// Seuls comptent les pas dont la durée affichée est connue. Si elle manque à la plupart (piste
/// chiffrée, MP4 en champs), c'est la cadence des images de l'index.
#[derive(Debug, Clone, Default)]
pub struct MeanRate {
    last: Option<(i64, u8)>,
    known: Steps,
    unknown: Steps,
}

#[derive(Debug, Clone, Copy, Default)]
struct Steps {
    count: u64,
    fields: u64,
    ticks: i64,
}

impl MeanRate {
    /// Image suivante, en ordre de présentation ; arguments de [`CadenceGap::push`].
    pub fn push(&mut self, pres_pts: i64, fields: u8, time_base: Rational) {
        let t = to_ticks(pres_pts, time_base);
        if let Some((last, shown)) = self.last.replace((t, fields)) {
            let steps = if shown == 0 {
                &mut self.unknown
            } else {
                &mut self.known
            };
            steps.count += 1;
            steps.fields = steps.fields.saturating_add(shown.into());
            steps.ticks = steps.ticks.saturating_add(t.saturating_sub(last));
        }
    }

    /// Nouveau tronçon : le pas qui le sépare du précédent ne compte pas.
    pub fn restart(&mut self) {
        self.last = None;
    }

    /// `None` : moins de deux images à des instants différents.
    #[must_use]
    pub fn rate(&self) -> Option<Rational> {
        let (known, unknown) = (self.known, self.unknown);
        let (fields, ticks) = if known.count >= unknown.count {
            (known.fields, known.ticks)
        } else {
            let count = known.count.saturating_add(unknown.count);
            (
                count.saturating_mul(2),
                known.ticks.saturating_add(unknown.ticks),
            )
        };
        let ticks = u64::try_from(ticks).ok()?;
        // fields / 2 / (ticks / 27 MHz)
        let num = fields.saturating_mul(TICKS.unsigned_abs() / 2);
        Rational::reduced(num, ticks)
    }
}

/// Écart à la cadence : PTS moins PTS attendu depuis la 1re image du tronçon, en ticks de 27 MHz.
/// Positif : l'image est en retard.
///
/// L'attendu est la somme des trames affichées depuis le début du tronçon, convertie une seule
/// fois : aucun arrondi ne s'ajoute d'une image à l'autre.
///
/// Durée affichée inconnue (`fields` = 0) : elle est déduite des PTS, au nombre entier de trames (1
/// au moins) qui garde l'écart le plus proche de sa moyenne glissante. Comparer à la moyenne, et non
/// à l'image d'avant, empêche les arrondis de s'ajouter : ni la gigue ni un pas à mi-chemin de deux
/// nombres de trames n'inventent une dérive. Une dérive réelle reste lue jusqu'à 1/64 de trame par
/// image, soit 28 s par heure à deux trames par image.
///
/// À ces images, l'écart ne montre donc ni une image répétée ou absente, ni une cadence de référence
/// fausse au-delà de cette limite (25 déclaré, 24 ou 50 réel) : il reste à une demi-trame près de sa
/// moyenne. Une gigue qui atteint une demi-trame de part et d'autre (5 ms à 50 images/s) ne dit plus
/// à quelle trame est l'image : des décalages d'une trame peuvent alors s'ajouter, et ces points ne
/// se jugent pas. [`CadenceGap::deduced`] dit lesquels.
#[derive(Debug, Clone)]
pub struct CadenceGap {
    rate: Rational,
    run: Option<Run>,
    deduced: u64,
}

/// Tronçon en cours.
#[derive(Debug, Clone, Copy)]
struct Run {
    first: i64,
    /// Trames attendues avant la dernière image.
    before: u64,
    /// Trames de la dernière image.
    shown: u8,
    level: Level,
}

/// Moyenne glissante de l'écart, sur [`SMOOTH`] images au plus.
#[derive(Debug, Clone, Copy)]
struct Level {
    /// Moyenne multipliée par `count`.
    sum: i128,
    count: i128,
}

const SMOOTH: i128 = 32;

impl Level {
    fn at(gap: i64) -> Level {
        Level {
            sum: gap.into(),
            count: 1,
        }
    }

    fn mean(self) -> i64 {
        i64::try_from(self.sum / self.count).unwrap_or(0)
    }

    fn add(&mut self, gap: i64) {
        if self.count == SMOOTH {
            self.sum -= self.sum / SMOOTH;
        } else {
            self.count += 1;
        }
        self.sum += i128::from(gap);
    }
}

impl CadenceGap {
    /// `rate` : images affichées par seconde, une image valant deux trames ([`cadence`]).
    #[must_use]
    pub fn new(rate: Rational) -> CadenceGap {
        CadenceGap {
            rate,
            run: None,
            deduced: 0,
        }
    }

    /// Image suivante, en ordre de présentation : son PTS en ticks de `time_base` secondes, déroulé,
    /// et sa durée affichée en trames (`display_fields` ; 0 : inconnue).
    pub fn push(&mut self, pres_pts: i64, fields: u8, time_base: Rational) -> i64 {
        let Some(run) = &mut self.run else {
            self.run = Some(Run {
                first: pres_pts,
                before: 0,
                shown: fields,
                level: Level::at(0),
            });
            return 0;
        };
        let since = span(i128::from(pres_pts) - i128::from(run.first), time_base);
        let level = run.level.mean();
        let known = run.shown != 0;
        let step = if known {
            run.shown.into()
        } else {
            self.deduced += 1;
            nearest_fields(since.saturating_sub(level), self.rate)
                .saturating_sub(run.before)
                .max(1)
        };
        run.before = run.before.saturating_add(step);
        run.shown = fields;
        let gap = since.saturating_sub(fields_span(run.before, self.rate));
        // Marche certaine, d'une image : la moyenne la suit d'un coup, sinon l'image suivante de
        // durée inconnue la déferait. En dessous d'une trame et demie, ce peut être la gigue.
        let jump = fields_span(3, self.rate).unsigned_abs() / 2;
        if known && gap.abs_diff(level) > jump {
            run.level = Level::at(gap);
        } else {
            run.level.add(gap);
        }
        gap
    }

    /// Nouveau tronçon : l'image suivante est la nouvelle référence.
    pub fn restart(&mut self) {
        self.run = None;
    }

    /// Pas dont la durée affichée était inconnue, depuis la création. Le compte avance au
    /// [`CadenceGap::push`] de l'image qui **suit** celle de durée inconnue : le comparer avant et
    /// après chaque appel dit quels points sont déduits.
    #[must_use]
    pub fn deduced(&self) -> u64 {
        self.deduced
    }
}
