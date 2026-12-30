//! Règles d'horodatage, image par image.

use ma_core::{
    At, AxisTime, EpisodeRule, EpisodeTracker, STAMP_TOLERANCE, StampFlags, Unjudged, UnjudgedWhy,
};

use crate::exact::fields_span;
use crate::messages::{
    AV_DRIFT, CADENCE_DRIFT, CADENCE_STEP, DTS_NOT_INCREASING, DTS_REDUNDANT, DTS_WITHOUT_PTS,
    LATE, MARGIN_LOW, PTS_BEFORE_DTS, PTS_MISSING, RULES,
};
use crate::{Rational, TICKS};

/// Valeur d'une image sur une courbe, en ticks de 27 MHz.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Reading {
    /// Rien à juger : courbe sans objet, ou première image d'un tronçon.
    #[default]
    NotApplicable,
    Value(i64),
    /// Il y a de quoi juger, mais la valeur est inconnue ou n'est pas sûre.
    Unjudged(UnjudgedWhy),
}

/// Horodatages et mesures d'une image.
#[allow(
    clippy::struct_excessive_bools,
    reason = "drapeaux du flux, indépendants les uns des autres"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AuTimes {
    pub decode_idx: u32,
    pub segment: u32,
    pub axis: AxisTime,
    /// En 90 kHz, déroulés ou non. Lus seulement si `stamps` les dit présents.
    pub pts: Option<i64>,
    pub dts: Option<i64>,
    /// `None` hors d'un TS : les règles d'horodatage sont sans objet.
    pub stamps: Option<StampFlags>,
    /// L'image entière n'est pas jugée : endommagée, première après une perte, ou avant le premier
    /// point d'accès.
    pub unjudged: Option<UnjudgedWhy>,
    /// Marge avant décodage ([`crate::margin`]).
    pub margin: Reading,
    /// Écart à la cadence ([`crate::CadenceGap`]).
    pub cadence_gap: Reading,
    /// Cet écart moins celui de l'image précédente du tronçon, en ordre de **présentation**.
    /// `Unjudged(NoStamp)` aussi quand cette image précédente a un PTS estimé.
    pub cadence_step: Reading,
    /// Écart audio/vidéo ([`crate::av_gap`]).
    pub av_gap: Reading,
    /// Première image après une discontinuité de décodage.
    pub decode_discontinuity: bool,
    /// Faible délai déclaré : `low_delay_hrd_flag` = 1 (H.264, HEVC), `low_delay` = 1 (MPEG-2).
    pub low_delay: bool,
    /// Mode « trick » (`DSM_trick_mode_flag` = 1) : une discontinuité n'exige pas de PTS (§2.7.5), et
    /// l'image peut arriver après son DTS (§2.4.2.7). Ce dernier point n'est pas répété pour l'AVC
    /// (§2.14.3.1) ; dans le doute, rien n'est reproché.
    pub trick_mode: bool,
    /// Le flux annonce des images AVC de 24 heures, qui ne portent jamais de PTS (§2.7.5) : une image
    /// sans PTS en est peut-être une.
    pub avc_24h: bool,
}

/// Juge les images d'une vidéo, données en ordre de décodage.
#[derive(Debug, Clone)]
pub struct TimingRules {
    threshold: i64,
    /// Retard qui n'est pas une faute.
    tolerance: i64,
    half_picture: i64,
    started: bool,
    /// Tronçon et instant de décodage (90 kHz) de la dernière image datée.
    last_dts: Option<(u32, i64)>,
    /// Le début du PES en cours a pu être perdu : vrai au début du flux et après une perte, jusqu'à
    /// la prochaine image qui commence un PES.
    after_loss: bool,
    /// Dernière image en retard.
    last_late: Option<At>,
    /// Règles qui ont jugé au moins une image, dans l'ordre de [`RULES`].
    judged: [bool; RULES.len()],
    unjudged: Vec<Unjudged>,
    families: Families,
    /// Suites d'images dont une règle dit déjà que le PTS manque.
    pts_said: Vec<(u32, u32)>,
}

/// Sous-familles de règles à juger ; une sous-famille coupée n'a ni défaut, ni bilan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Families {
    pub timing: bool,
    pub buffer: bool,
}

impl Default for Families {
    fn default() -> Families {
        Families {
            timing: true,
            buffer: true,
        }
    }
}

impl Families {
    /// La règle est à juger.
    #[must_use]
    pub fn has(self, rule: &EpisodeRule) -> bool {
        if rule.sub == "buffer" {
            self.buffer
        } else {
            self.timing
        }
    }
}

/// Suites d'images gardées au plus par [`TimingRules::pts_said`].
const MAX_SAID: usize = 65_536;

/// Règles qui lisent les horodatages du PES, hors `tim-pts-missing`.
static STAMPS: [&EpisodeRule; 4] = [
    &PTS_BEFORE_DTS,
    &DTS_NOT_INCREASING,
    &DTS_WITHOUT_PTS,
    &DTS_REDUNDANT,
];

impl TimingRules {
    /// `threshold_ms` : seuil de la marge, de l'écart à la cadence et de l'écart audio/vidéo ; à 0,
    /// ces trois règles sont coupées. `cadence` : cadence de référence de
    /// [`CadenceGap`](crate::CadenceGap) ; `None` si la courbe est sans objet.
    #[must_use]
    pub fn new(threshold_ms: u32, cadence: Option<Rational>) -> TimingRules {
        TimingRules {
            threshold: i64::from(threshold_ms) * (TICKS / 1000),
            tolerance: STAMP_TOLERANCE.into(),
            half_picture: cadence.map_or(0, |rate| fields_span(1, rate)),
            started: false,
            last_dts: None,
            after_loss: true,
            last_late: None,
            judged: [false; RULES.len()],
            unjudged: Vec::new(),
            families: Families::default(),
            pts_said: Vec::new(),
        }
    }

    /// Ne juge que ces sous-familles.
    #[must_use]
    pub fn only(self, families: Families) -> TimingRules {
        TimingRules { families, ..self }
    }

    /// Retard permis, en ticks de 27 MHz, au lieu de [`STAMP_TOLERANCE`] : 0 si les instants sont exacts.
    #[must_use]
    pub fn tolerance(self, ticks: u32) -> TimingRules {
        TimingRules {
            tolerance: ticks.into(),
            ..self
        }
    }

    /// Cadence de référence des images à venir, si elle change d'un tronçon à l'autre.
    pub fn set_cadence(&mut self, cadence: Rational) {
        self.half_picture = fields_span(1, cadence);
    }

    /// Image suivante : ses défauts vont dans `out`.
    pub fn push(&mut self, au: &AuTimes, out: &mut EpisodeTracker) {
        let at = At {
            decode_idx: au.decode_idx,
            segment: au.segment,
            axis: au.axis,
        };
        out.advance(&at);
        if let Some(stamps) = au.stamps {
            self.stamps(au, stamps, &at, out);
            self.pts_missing(au, stamps, &at, out);
        }
        self.started = true;
        let lossy = matches!(
            au.unjudged,
            Some(
                UnjudgedWhy::Loss
                    | UnjudgedWhy::Damaged
                    | UnjudgedWhy::StartLost
                    | UnjudgedWhy::CaptureStart
                    | UnjudgedWhy::BeforePmt
                    | UnjudgedWhy::NearPmt
            )
        );
        if lossy {
            self.after_loss = true;
        } else if au.stamps.is_none_or(StampFlags::own_pes) {
            self.after_loss = false;
        }
        self.margin(au, &at, out);

        let beyond = self.threshold;
        if beyond > 0 {
            self.gap(&CADENCE_DRIFT, au, au.cadence_gap, beyond + 1, &at, out);
            self.gap(&AV_DRIFT, au, au.av_gap, beyond + 1, &at, out);
        }
        if self.half_picture > 0 || matches!(au.cadence_step, Reading::Unjudged(_)) {
            let least = self.half_picture;
            self.gap(&CADENCE_STEP, au, au.cadence_step, least, &at, out);
        }
    }

    /// Règles de [`STAMPS`].
    fn stamps(&mut self, au: &AuTimes, stamps: StampFlags, at: &At, out: &mut EpisodeTracker) {
        let bare = !stamps.pts() && !stamps.dts() && !stamps.forbidden();
        // Sans rien à elle après une perte, l'image a pu perdre ses horodatages.
        let lost = (bare && !stamps.own_pes() && self.after_loss).then_some(UnjudgedWhy::Loss);
        if let Some(why) = au.unjudged.or(lost) {
            for rule in STAMPS {
                self.skip(rule, why);
            }
            return;
        }
        if bare {
            return;
        }
        for rule in STAMPS {
            self.judge(rule);
        }
        if stamps.forbidden() || !stamps.pts() {
            let kept = self.hit(&DTS_WITHOUT_PTS, at, 0, out);
            if kept && stamps.forbidden() {
                self.say_pts(at.decode_idx);
            }
        }
        let Some(pts) = au.pts.filter(|_| stamps.pts()) else {
            return;
        };
        let dts = au.dts.filter(|_| stamps.dts());
        match dts.map(|dts| gap90(pts, dts)) {
            Some(0) => {
                self.hit(&DTS_REDUNDANT, at, 0, out);
            }
            Some(gap) if gap < 0 => {
                self.hit(&PTS_BEFORE_DTS, at, gap * TICKS_90, out);
            }
            _ => (),
        }
        let decode = dts.unwrap_or(pts);
        if let Some((segment, last)) = self.last_dts.replace((au.segment, decode))
            && segment == au.segment
            && gap90(decode, last) <= 0
        {
            self.hit(&DTS_NOT_INCREASING, at, gap90(decode, last) * TICKS_90, out);
        }
    }

    /// PTS exigé sur la première image et après une discontinuité de décodage.
    fn pts_missing(&mut self, au: &AuTimes, stamps: StampFlags, at: &At, out: &mut EpisodeTracker) {
        let first = !self.started;
        let after_break = au.decode_discontinuity && !au.trick_mode;
        if !(first || after_break) {
            return;
        }
        // Une image sans rien à elle suit une autre image dans son PES, ou une perte la sépare du
        // début de ce PES : seules les images d'avant les distinguent.
        // `PTS_DTS_flags` = 01 : `tim-dts-without-pts` dit déjà que le PTS manque.
        let bare = !stamps.pts() && !stamps.dts() && !stamps.forbidden();
        let lost = bare && !stamps.own_pes() && self.after_loss;
        let unsure = if lost {
            Some(UnjudgedWhy::Loss)
        } else {
            (bare && au.avc_24h).then_some(UnjudgedWhy::Picture24h)
        };
        if let Some(why) = au.unjudged.or(unsure) {
            self.skip(&PTS_MISSING, why);
            return;
        }
        self.judge(&PTS_MISSING);
        if bare {
            if self.hit(&PTS_MISSING, at, i64::from(!first), out) {
                self.say_pts(at.decode_idx);
            }
            out.close(&PTS_MISSING);
        }
    }

    /// Une image en retard n'est que `buf-late`. Tant que cet épisode peut se prolonger, une marge
    /// basse n'ajoute rien : elle n'est pas dite.
    fn margin(&mut self, au: &AuTimes, at: &At, out: &mut EpisodeTracker) {
        let low = self.threshold > 0;
        // Une image peut alors arriver après son DTS : les deux règles sont sans objet.
        let exempt = if au.low_delay {
            Some(UnjudgedWhy::LowDelay)
        } else {
            au.trick_mode.then_some(UnjudgedWhy::TrickMode)
        };
        let (margin, unsure) = match au.margin {
            Reading::NotApplicable => return,
            _ if exempt.is_some() => (0, None),
            Reading::Value(margin) => {
                let dated = au.stamps.is_some_and(StampFlags::pts);
                (margin, (!dated).then_some(UnjudgedWhy::NoStamp))
            }
            Reading::Unjudged(why) => (0, Some(why)),
        };
        if let Some(why) = exempt.or(au.unjudged).or(unsure) {
            self.skip(&LATE, why);
            if low {
                self.skip(&MARGIN_LOW, why);
            }
            return;
        }
        self.judge(&LATE);
        if low {
            self.judge(&MARGIN_LOW);
        }
        if margin < -self.tolerance {
            // Coupée, elle ne dit rien : la marge basse reste dite.
            if self.families.has(&LATE) {
                self.last_late = Some(*at);
            }
            self.hit(&LATE, at, margin, out);
        }
        if low && margin < self.threshold {
            let covered = self.last_late.is_some_and(|l| {
                l.segment == at.segment && at.axis.0.saturating_sub(l.axis.0) <= TICKS
            });
            if !covered {
                // Dans la tolérance, l'image n'est pas en retard : la marge est nulle.
                let late = margin < -self.tolerance;
                self.hit(
                    &MARGIN_LOW,
                    at,
                    if late { margin } else { margin.max(0) },
                    out,
                );
            }
        }
    }

    /// Écart en défaut dès `least`, dans un sens ou dans l'autre.
    fn gap(
        &mut self,
        rule: &'static EpisodeRule,
        au: &AuTimes,
        gap: Reading,
        least: i64,
        at: &At,
        out: &mut EpisodeTracker,
    ) {
        let (value, unsure) = match gap {
            Reading::NotApplicable => return,
            Reading::Value(v) => {
                // Dans un TS, l'image sans PTS à elle n'a qu'un PTS estimé par l'index.
                let estimated = au.stamps.is_some_and(|s| !s.pts());
                (v, estimated.then_some(UnjudgedWhy::NoStamp))
            }
            Reading::Unjudged(why) => (0, Some(why)),
        };
        if let Some(why) = au.unjudged.or(unsure) {
            self.skip(rule, why);
            return;
        }
        self.judge(rule);
        if value.unsigned_abs() >= least.unsigned_abs() {
            self.hit(rule, at, value, out);
        }
    }

    /// Défaut de `rule`, si elle n'est pas coupée. Vrai si son épisode est gardé.
    fn hit(
        &self,
        rule: &'static EpisodeRule,
        at: &At,
        value: i64,
        out: &mut EpisodeTracker,
    ) -> bool {
        self.families.has(rule) && out.hit(rule, at, value)
    }

    /// Une règle dit que le PTS de cette image manque.
    fn say_pts(&mut self, idx: u32) {
        if let Some(last) = self.pts_said.last_mut()
            && idx <= last.1.saturating_add(1)
        {
            last.1 = last.1.max(idx);
        } else if self.pts_said.len() < MAX_SAID {
            self.pts_said.push((idx, idx));
        }
    }

    /// Suites d'images (rangs de décodage, dernier compris) dont un épisode gardé dit que le PTS manque :
    /// `tim-pts-missing`, ou `tim-dts-without-pts` pour la valeur interdite. `MAX_SAID` au plus.
    #[must_use]
    pub fn pts_said(&self) -> &[(u32, u32)] {
        &self.pts_said
    }

    /// `rule` a jugé une image.
    fn judge(&mut self, rule: &'static EpisodeRule) {
        if !self.families.has(rule) {
            return;
        }
        let Some(i) = rank(rule) else { return };
        if !std::mem::replace(&mut self.judged[i], true) {
            for u in &mut self.unjudged {
                u.partial |= rank(u.rule) == Some(i);
            }
        }
    }

    /// `rule` n'a pas pu juger une image qu'elle concerne.
    fn skip(&mut self, rule: &'static EpisodeRule, why: UnjudgedWhy) {
        if !self.families.has(rule) {
            return;
        }
        let i = rank(rule);
        let known = self
            .unjudged
            .iter_mut()
            .find(|u| rank(u.rule) == i && u.why == why);
        if let Some(u) = known {
            u.count += 1;
            return;
        }
        self.unjudged.push(Unjudged {
            rule,
            why,
            partial: i.is_some_and(|i| self.judged[i]),
            count: 1,
        });
    }

    /// Règles qui ont jugé au moins une image, dans l'ordre de [`RULES`].
    pub fn judged(&self) -> impl Iterator<Item = &'static EpisodeRule> + '_ {
        let rules = RULES.iter().zip(self.judged);
        rules.filter(|r| r.1).map(|r| *r.0)
    }

    /// Règles qui n'ont pas jugé toutes leurs images : une entrée par règle et par cause.
    #[must_use]
    pub fn unjudged(&self) -> &[Unjudged] {
        &self.unjudged
    }
}

/// Place dans [`RULES`].
fn rank(rule: &EpisodeRule) -> Option<usize> {
    RULES.iter().position(|r| r.def.id == rule.def.id)
}

/// Ticks de 27 MHz par tick de 90 kHz.
const TICKS_90: i64 = 300;

/// `a` − `b`, en 90 kHz, ramené à une demi-période du compteur de 33 bits.
fn gap90(a: i64, b: i64) -> i64 {
    const HALF: i64 = 1 << 32;
    (a.wrapping_sub(b).wrapping_add(HALF)).rem_euclid(2 * HALF) - HALF
}
