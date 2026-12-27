//! Écart audio/vidéo.

use crate::exact::span;
use crate::{CadenceSource, NotApplicable, Rational};

/// Écart de l'audio à sa propre durée : PTS moins PTS attendu depuis la 1re trame du tronçon, d'après
/// la durée que portent les trames, en ticks de 27 MHz. Positif : l'audio est en retard.
///
/// Trame de durée inconnue (0) : l'écart est gardé tel quel à la trame suivante, faute de pouvoir le
/// mesurer ; [`AudioGap::deduced`] compte ces pas.
#[derive(Debug, Clone)]
pub struct AudioGap {
    unit: Rational,
    run: Option<Run>,
    deduced: u64,
}

/// Tronçon en cours.
#[derive(Debug, Clone, Copy)]
struct Run {
    first: i64,
    /// Durées connues avant la dernière trame, en `unit`.
    before: u64,
    /// Durées inconnues avant la dernière trame, prises aux PTS, en ticks de PTS.
    taken: i128,
    last: i64,
    /// Durée de la dernière trame.
    duration: u32,
}

impl AudioGap {
    /// `unit` : secondes par unité de durée. Compter en échantillons (1/fréquence) : une durée
    /// arrondie à 90 kHz peut se tromper de 380 ppm à 44,1 kHz (1 024 échantillons), soit plus d'une
    /// seconde par heure.
    #[must_use]
    pub fn new(unit: Rational) -> AudioGap {
        AudioGap {
            unit,
            run: None,
            deduced: 0,
        }
    }

    /// Trame suivante : son PTS en ticks de `time_base` secondes, déroulé, et sa durée (0 :
    /// inconnue).
    pub fn push(&mut self, pts: i64, duration: u32, time_base: Rational) -> i64 {
        let Some(run) = &mut self.run else {
            self.run = Some(Run {
                first: pts,
                before: 0,
                taken: 0,
                last: pts,
                duration,
            });
            return 0;
        };
        if run.duration == 0 {
            self.deduced += 1;
            run.taken += i128::from(pts) - i128::from(run.last);
        }
        run.before = run.before.saturating_add(run.duration.into());
        run.last = pts;
        run.duration = duration;
        let since = i128::from(pts) - i128::from(run.first) - run.taken;
        span(since, time_base).saturating_sub(span(run.before.into(), self.unit))
    }

    /// Nouveau tronçon : la trame suivante est la nouvelle référence.
    pub fn restart(&mut self) {
        self.run = None;
    }

    /// Pas dont la durée était inconnue, depuis la création. Le compte avance au
    /// [`AudioGap::push`] de la trame qui suit celle de durée inconnue.
    #[must_use]
    pub fn deduced(&self) -> u64 {
        self.deduced
    }
}

/// Point de l'écart de l'audio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioPoint {
    pub segment: u32,
    /// Ticks de 27 MHz, dans le même repère que les images ([`crate::to_ticks`]).
    pub pts: i64,
    /// [`AudioGap::push`].
    pub gap: i64,
}

/// Écart de l'audio à l'instant d'une image, interpolé entre les deux trames voisines.
///
/// Les trames sont lues au fil des questions, deux à la fois : tronçons et PTS croissants, dans les
/// trames comme dans les questions (images en ordre de présentation).
#[derive(Debug, Clone)]
pub struct AudioCurve<I> {
    points: I,
    before: Option<AudioPoint>,
    after: Option<AudioPoint>,
}

impl<I: Iterator<Item = AudioPoint>> AudioCurve<I> {
    /// `source` : origine de la cadence de la vidéo ([`cadence`](crate::cadence)).
    ///
    /// `Err(NoAudio)` sans aucune trame. `Err(UnknownRate)` si la cadence n'est que mesurée : contre
    /// sa propre moyenne, l'écart de la vidéo est nul par construction, et l'écart audio/vidéo
    /// inventerait une dérive ou en cacherait une.
    pub fn new(mut points: I, source: CadenceSource) -> Result<AudioCurve<I>, NotApplicable> {
        let after = Some(points.next().ok_or(NotApplicable::NoAudio)?);
        if source == CadenceSource::Measured {
            return Err(NotApplicable::UnknownRate);
        }
        Ok(AudioCurve {
            points,
            before: None,
            after,
        })
    }

    /// Écart de l'audio à l'instant `pts` du tronçon `segment` ; `None` avant la 1re trame du
    /// tronçon ou après sa dernière : rien n'est prolongé.
    pub fn at(&mut self, segment: u32, pts: i64) -> Option<i64> {
        while let Some(p) = self.after.filter(|p| (p.segment, p.pts) <= (segment, pts)) {
            self.before = Some(p);
            self.after = self.points.next();
        }
        let a = self
            .before
            .filter(|a| a.segment == segment && a.pts <= pts)?;
        if a.pts == pts {
            return Some(a.gap);
        }
        let b = self.after.filter(|b| b.segment == segment)?;
        // Facteurs sous 2^64 : le produit tient dans un `u128`. Arrondi au plus proche.
        let whole = u128::from(b.pts.abs_diff(a.pts));
        let part = u128::from(pts.abs_diff(a.pts));
        let rise = (u128::from(b.gap.abs_diff(a.gap)) * part + whole / 2) / whole;
        let rise = i128::try_from(rise).ok()?;
        let rise = if b.gap < a.gap { -rise } else { rise };
        i64::try_from(i128::from(a.gap) + rise).ok()
    }
}

/// Écart audio/vidéo : `audio` − `video`, chacun compté depuis le début du tronçon ([`AudioGap`],
/// [`CadenceGap`](crate::CadenceGap)). Positif : l'audio est en retard. Un décalage constant donne 0.
#[must_use]
pub fn av_gap(video: i64, audio: i64) -> i64 {
    audio.saturating_sub(video)
}
