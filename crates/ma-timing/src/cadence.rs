//! Écart à la cadence.

use std::num::NonZeroU8;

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

impl CadenceSource {
    /// Code rangé en base, jamais montré.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            CadenceSource::Declared => "declared",
            CadenceSource::Recognised { .. } => "recognised",
            CadenceSource::Measured => "measured",
        }
    }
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
    last: Option<Pending>,
    known: Steps,
    unknown: Steps,
}

/// Dernière image à PTS sûr, et ce qui la suit.
#[derive(Debug, Clone, Copy)]
struct Pending {
    t: i64,
    /// Pas jusqu'à la prochaine image sûre, et trames affichées.
    count: u64,
    fields: u64,
    unknown: bool,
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
        let next = Pending {
            t,
            count: 1,
            fields: fields.into(),
            unknown: fields == 0,
        };
        if let Some(last) = self.last.replace(next) {
            let steps = if last.unknown {
                &mut self.unknown
            } else {
                &mut self.known
            };
            steps.count = steps.count.saturating_add(last.count);
            steps.fields = steps.fields.saturating_add(last.fields);
            steps.ticks = steps.ticks.saturating_add(t.saturating_sub(last.t));
        }
    }

    /// Image suivante dont le PTS n'est pas sûr : seule sa durée affichée compte.
    pub fn pass(&mut self, fields: u8) {
        if let Some(last) = &mut self.last {
            last.count += 1;
            last.fields = last.fields.saturating_add(fields.into());
            last.unknown |= fields == 0;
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
/// Durée affichée inconnue (`fields` = 0) : dès cette image et jusqu'à la fin du tronçon, seuls les
/// PTS comptent, même si des durées sont connues ensuite. Chaque écart est ramené, par un nombre
/// entier de trames, au plus près de la moyenne glissante de l'écart : à une demi-trame au plus. Rien
/// ne s'additionne d'une image à l'autre, donc ni la gigue, ni un pas à mi-chemin de deux nombres de
/// trames, ni un PTS isolé faux n'inventent une dérive. Une dérive réelle reste lue jusqu'à 1/64 de
/// trame par image, soit 28 s par heure à deux trames par image.
///
/// Ce que ces points ne montrent pas :
/// - une image répétée ou absente ; seule paraît, sur le point même, une image qui n'avance pas d'une
///   trame au moins sur la précédente ;
/// - une cadence de référence fausse au-delà de cette limite (25 déclaré, 24 ou 50 réel) ;
/// - une marche survenue juste avant : confirmée par moins de deux images, ou d'une seule trame dans
///   les quelque 20 images d'avant, elle peut être défaite.
///
/// Une gigue qui atteint une demi-trame de part et d'autre (5 ms à 50 images/s) ne dit plus à quelle
/// trame est l'image : la moyenne peut alors glisser. Ces points ne se jugent pas ;
/// [`CadenceGap::deduced`] dit lesquels.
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
    /// Trames de la dernière image ; `None` dès la 1re durée inconnue du tronçon.
    shown: Option<NonZeroU8>,
    /// Trois derniers écarts à durée connue.
    recent: [i64; 3],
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
                shown: NonZeroU8::new(fields),
                recent: [0; 3],
                level: Level::at(0),
            });
            return 0;
        };
        let since = span(i128::from(pres_pts) - i128::from(run.first), time_base);
        let level = run.level.mean();
        let gap_at = |fields| since.saturating_sub(fields_span(fields, self.rate));
        let Some(shown) = run.shown else {
            self.deduced += 1;
            let least = run.before.saturating_add(1);
            run.before = nearest_fields(since.saturating_sub(level), self.rate);
            run.level.add(gap_at(run.before));
            return gap_at(run.before.max(least));
        };
        run.before = run.before.saturating_add(shown.get().into());
        run.shown = NonZeroU8::new(fields);
        let gap = gap_at(run.before);
        // Niveau de départ des déductions à venir. La médiane écarte un PTS isolé faux ; une marche
        // confirmée, de plus d'une trame et demie (en dessous, ce peut être la gigue), est suivie d'un
        // coup.
        run.recent = [run.recent[1], run.recent[2], gap];
        let mut sorted = run.recent;
        sorted.sort_unstable();
        let median = sorted[1];
        if median.abs_diff(level) > fields_span(3, self.rate).unsigned_abs() / 2 {
            run.level = Level::at(median);
        } else {
            run.level.add(median);
        }
        gap
    }

    /// Nouveau tronçon : l'image suivante est la nouvelle référence.
    pub fn restart(&mut self) {
        self.run = None;
    }

    /// Points placés d'après leurs seuls PTS, depuis la création : tous ceux qui suivent, dans son
    /// tronçon, une image de durée inconnue. Comparer le compte avant et après chaque
    /// [`CadenceGap::push`] dit lesquels.
    #[must_use]
    pub fn deduced(&self) -> u64 {
        self.deduced
    }
}
