//! Épisodes : un défaut qui se répète sur des images voisines ne donne qu'un constat, avec son début,
//! sa fin, sa pire valeur et son compte.

use crate::{AxisTime, Codec, MsgDef, Severity, TICKS_PER_SECOND};

/// Épisodes gardés au plus par règle. Au-delà, seul leur nombre est tenu ([`Episodes::totals`]).
pub const MAX_EPISODES: usize = 1_000;

/// Règle dont les défauts se regroupent en épisodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EpisodeRule {
    pub def: MsgDef,
    /// Clé Fluent de la piste de solution : `<def.id>-hint`, sans paramètre.
    pub hint: &'static str,
    pub severity: Severity,
    /// Sous-famille : « timing » ou « buffer ».
    pub sub: &'static str,
    pub clause: Clause,
    pub worst: Worst,
}

/// Clause normative d'une règle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clause {
    /// Aucune exigence.
    None,
    Any(&'static str),
    PerCodec {
        mpeg2: &'static str,
        h264: &'static str,
        hevc: &'static str,
    },
}

impl Clause {
    /// Clause qui s'applique à `codec` ; `""` sans exigence.
    #[must_use]
    pub const fn of(self, codec: Codec) -> &'static str {
        match (self, codec) {
            (Clause::None, _) => "",
            (Clause::Any(clause), _)
            | (Clause::PerCodec { mpeg2: clause, .. }, Codec::Mpeg2)
            | (Clause::PerCodec { h264: clause, .. }, Codec::H264)
            | (Clause::PerCodec { hevc: clause, .. }, Codec::Hevc) => clause,
        }
    }
}

/// Laquelle des valeurs d'un épisode est la pire. À égalité, la première.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Worst {
    Lowest,
    Highest,
    /// La plus éloignée de zéro, dans un sens ou dans l'autre.
    Farthest,
    /// Valeurs qui ne se comparent pas : celle de la 1re image.
    First,
}

impl Worst {
    fn beats(self, new: i64, old: i64) -> bool {
        match self {
            Worst::Lowest => new < old,
            Worst::Highest => new > old,
            Worst::Farthest => new.unsigned_abs() > old.unsigned_abs(),
            Worst::First => false,
        }
    }
}

/// Place d'une image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct At {
    pub decode_idx: u32,
    pub segment: u32,
    pub axis: AxisTime,
}

/// Suite de défauts d'une même règle, dans un seul tronçon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Episode {
    pub rule: &'static EpisodeRule,
    pub segment: u32,
    /// Première et dernière images en défaut.
    pub first_idx: u32,
    pub last_idx: u32,
    /// Instants de ces deux images : `end` n'attend pas la seconde sans défaut qui ferme l'épisode.
    pub start: AxisTime,
    pub end: AxisTime,
    /// Pire valeur ([`EpisodeRule::worst`]) et son image. Unité : celle de la règle.
    pub worst: i64,
    pub worst_idx: u32,
    /// Images en défaut.
    pub count: u64,
}

/// Épisodes d'une vidéo.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Episodes {
    /// Dans l'ordre de leur ouverture, [`MAX_EPISODES`] au plus par règle.
    pub list: Vec<Episode>,
    /// Nombre d'épisodes de chaque règle en défaut, ceux qui ne sont pas gardés compris.
    pub totals: Vec<(&'static EpisodeRule, u64)>,
}

/// Regroupe les défauts, images données en ordre de décodage.
///
/// Un épisode s'ouvre au premier défaut et se ferme après plus d'une seconde de temps de décodage
/// sans défaut, à la fin du tronçon, ou par [`EpisodeTracker::close`].
#[derive(Debug, Clone, Default)]
pub struct EpisodeTracker {
    done: Episodes,
    open: Vec<Open>,
}

/// Épisode ouvert.
#[derive(Debug, Clone, Copy)]
struct Open {
    rule: &'static EpisodeRule,
    /// Dernier défaut.
    last: At,
    /// Rang dans `Episodes::list` ; `None` au-delà de [`MAX_EPISODES`].
    slot: Option<usize>,
}

impl Open {
    fn reaches(&self, at: &At) -> bool {
        self.last.segment == at.segment
            && at.axis.0.saturating_sub(self.last.axis.0) <= TICKS_PER_SECOND
    }
}

impl EpisodeTracker {
    /// Défaut de l'image `at`. Compté une fois par image et par règle. Faux si son épisode n'est pas
    /// gardé ([`MAX_EPISODES`]) : rien ne dira ce défaut, hors du nombre d'épisodes.
    pub fn hit(&mut self, rule: &'static EpisodeRule, at: &At, value: i64) -> bool {
        if let Some(open) = self.open.iter_mut().find(|o| o.rule.def.id == rule.def.id) {
            if open.reaches(at) {
                let again = open.last.decode_idx == at.decode_idx;
                open.last = *at;
                if let Some(e) = open.slot.and_then(|i| self.done.list.get_mut(i)) {
                    e.last_idx = at.decode_idx;
                    e.end = e.end.max(at.axis);
                    e.count += u64::from(!again);
                    if rule.worst.beats(value, e.worst) {
                        (e.worst, e.worst_idx) = (value, at.decode_idx);
                    }
                }
                return open.slot.is_some();
            }
            self.close(rule);
        }
        let slot = self.count(rule).then_some(self.done.list.len());
        self.open.push(Open {
            rule,
            last: *at,
            slot,
        });
        if slot.is_some() {
            self.done.list.push(Episode {
                rule,
                segment: at.segment,
                first_idx: at.decode_idx,
                last_idx: at.decode_idx,
                start: at.axis,
                end: at.axis,
                worst: value,
                worst_idx: at.decode_idx,
                count: 1,
            });
        }
        slot.is_some()
    }

    /// Image `at`, en défaut ou non : ferme les épisodes qu'elle ne peut plus prolonger.
    pub fn advance(&mut self, at: &At) {
        self.open.retain(|o| o.reaches(at));
    }

    /// Ferme l'épisode ouvert de `rule` : son prochain défaut en ouvre un autre.
    pub fn close(&mut self, rule: &'static EpisodeRule) {
        self.open.retain(|o| o.rule.def.id != rule.def.id);
    }

    /// Compte un épisode de plus ; `true` s'il est à garder.
    fn count(&mut self, rule: &'static EpisodeRule) -> bool {
        let totals = &mut self.done.totals;
        let i = totals
            .iter()
            .position(|t| t.0.def.id == rule.def.id)
            .unwrap_or_else(|| {
                totals.push((rule, 0));
                totals.len() - 1
            });
        totals[i].1 += 1;
        totals[i].1 <= MAX_EPISODES as u64
    }

    #[must_use]
    pub fn finish(self) -> Episodes {
        self.done
    }
}

/// Règle qui n'a pas jugé toutes les images qu'elle concerne, ou qui est sans objet pour elles
/// ([`UnjudgedWhy::is_exempt`]).
///
/// Une règle coupée (seuil à 0, sous-famille) ou qui n'a rien à comparer n'y paraît pas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unjudged {
    pub rule: &'static EpisodeRule,
    pub why: UnjudgedWhy,
    /// Elle a jugé d'autres images.
    pub partial: bool,
    /// Images concernées et non jugées, pour cette cause.
    pub count: u64,
}

/// Pourquoi une image n'est pas jugée.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnjudgedWhy {
    /// Première image après une perte, ou perte dans l'intervalle de PCR qui la date.
    Loss,
    /// Des octets de l'image sont perdus.
    Damaged,
    /// Avant le premier point d'accès, qui vient en 10 s de flux au plus.
    BeforeAccess,
    /// Avant le premier point d'accès, qui vient après plus de 10 s de flux.
    AccessLate,
    /// Avant le premier PCR : arrivée inconnue.
    BeforePcr,
    /// Après le dernier PCR, d'une seconde au plus : arrivée extrapolée. Vaut pour la fin de tout TS.
    AfterLastPcr,
    /// Plus d'une seconde de flux sans PCR : ils cessent avant la fin, ou commencent trop tard.
    PcrAbsent,
    /// L'image, ou l'intervalle de PCR qui la date, est à cheval sur une rupture de l'horloge.
    ClockBreak,
    /// Trop de tronçons : plus rien n'est daté.
    TooManySegments,
    /// L'image ne porte pas d'horodatage : le sien est déduit.
    NoStamp,
    /// Durée affichée d'une image d'avant inconnue : l'écart est déduit des seuls PTS.
    UnknownDuration,
    /// Le dernier octet de l'image n'est connu qu'au paquet près, et la réponse en dépend.
    UnknownByte,
    /// Paire de champs : le second a son propre instant de décodage, inconnu.
    SecondField,
    /// Le flux annonce des images de 24 heures, qui ne portent pas de PTS : celle-ci en est peut-être une.
    Picture24h,
    /// Sans cadence déclarée : cadence variable dans ce tronçon, alors que d'autres se jugent, ou image
    /// absente plus tôt dans la suite, qui décale tout ce qui la suit.
    VariableRate,
    /// Cadence seulement mesurée dans ce tronçon : l'écart audio/vidéo n'y a pas de référence.
    UnknownRate,
    /// Faible délai déclaré : une image peut arriver après son DTS.
    LowDelay,
    /// Mode « trick » : une image peut arriver après son DTS.
    TrickMode,
    /// Trop de données en attente dans un modèle de buffer : il est reparti vide.
    Backlog,
    /// Instant d'entrée dans le buffer (HRD ou `vbv_delay`) inconnu.
    NoSchedule,
    /// Aucun message `buffering_period` n'a encore initialisé le HRD.
    BeforeBuffering,
    /// Le délai de retrait du HRD n'avance pas, ou saute sans mesure.
    HrdDelay,
    /// HRD par unité de décodage (HEVC) : seul le HRD par access unit est simulé.
    DecodingUnit,
}

impl UnjudgedWhy {
    /// Toutes les causes, dans l'ordre de leur déclaration.
    pub const ALL: [UnjudgedWhy; 23] = [
        UnjudgedWhy::Loss,
        UnjudgedWhy::Damaged,
        UnjudgedWhy::BeforeAccess,
        UnjudgedWhy::AccessLate,
        UnjudgedWhy::BeforePcr,
        UnjudgedWhy::AfterLastPcr,
        UnjudgedWhy::PcrAbsent,
        UnjudgedWhy::ClockBreak,
        UnjudgedWhy::TooManySegments,
        UnjudgedWhy::NoStamp,
        UnjudgedWhy::UnknownDuration,
        UnjudgedWhy::UnknownByte,
        UnjudgedWhy::SecondField,
        UnjudgedWhy::Picture24h,
        UnjudgedWhy::VariableRate,
        UnjudgedWhy::UnknownRate,
        UnjudgedWhy::LowDelay,
        UnjudgedWhy::TrickMode,
        UnjudgedWhy::Backlog,
        UnjudgedWhy::NoSchedule,
        UnjudgedWhy::BeforeBuffering,
        UnjudgedWhy::HrdDelay,
        UnjudgedWhy::DecodingUnit,
    ];

    /// Code rangé en base, jamais montré.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            UnjudgedWhy::Loss => "loss",
            UnjudgedWhy::Damaged => "damaged",
            UnjudgedWhy::BeforeAccess => "before-access",
            UnjudgedWhy::AccessLate => "access-late",
            UnjudgedWhy::BeforePcr => "before-pcr",
            UnjudgedWhy::AfterLastPcr => "after-last-pcr",
            UnjudgedWhy::PcrAbsent => "pcr-absent",
            UnjudgedWhy::ClockBreak => "clock-break",
            UnjudgedWhy::TooManySegments => "too-many-segments",
            UnjudgedWhy::NoStamp => "no-stamp",
            UnjudgedWhy::UnknownDuration => "unknown-duration",
            UnjudgedWhy::UnknownByte => "unknown-byte",
            UnjudgedWhy::SecondField => "second-field",
            UnjudgedWhy::Picture24h => "picture-24h",
            UnjudgedWhy::VariableRate => "variable-rate",
            UnjudgedWhy::UnknownRate => "unknown-rate",
            UnjudgedWhy::LowDelay => "low-delay",
            UnjudgedWhy::TrickMode => "trick-mode",
            UnjudgedWhy::Backlog => "backlog",
            UnjudgedWhy::NoSchedule => "no-schedule",
            UnjudgedWhy::BeforeBuffering => "before-buffering",
            UnjudgedWhy::HrdDelay => "hrd-delay",
            UnjudgedWhy::DecodingUnit => "decoding-unit",
        }
    }

    /// La règle est sans objet pour ces images : ce n'est pas une lacune, mais elle n'est pas « conforme »
    /// pour autant.
    #[must_use]
    pub const fn is_exempt(self) -> bool {
        matches!(self, UnjudgedWhy::LowDelay | UnjudgedWhy::TrickMode)
    }

    /// Bord normal d'une capture : avant le premier PCR, le premier point d'accès ou la première mise en
    /// buffer du HRD, ou après le dernier PCR. Seul, il n'empêche pas « conforme » si la règle a jugé d'autres images ; il est dit
    /// quand même.
    #[must_use]
    pub const fn is_edge(self) -> bool {
        matches!(
            self,
            UnjudgedWhy::BeforeAccess
                | UnjudgedWhy::BeforePcr
                | UnjudgedWhy::AfterLastPcr
                | UnjudgedWhy::BeforeBuffering
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_cause_is_listed_at_its_rank() {
        for (n, why) in UnjudgedWhy::ALL.into_iter().enumerate() {
            assert_eq!(why as usize, n, "{}", why.code());
        }
    }

    const fn rule(id: &'static str, worst: Worst) -> EpisodeRule {
        EpisodeRule {
            def: MsgDef { id, params: &[] },
            hint: "",
            severity: Severity::Error,
            sub: "timing",
            clause: Clause::None,
            worst,
        }
    }

    static LOW: EpisodeRule = rule("low", Worst::Lowest);
    static HIGH: EpisodeRule = rule("high", Worst::Highest);
    static FAR: EpisodeRule = rule("far", Worst::Farthest);
    static FIRST: EpisodeRule = rule("first", Worst::First);

    fn at(decode_idx: u32, segment: u32, axis: i64) -> At {
        At {
            decode_idx,
            segment,
            axis: AxisTime(axis),
        }
    }

    #[test]
    fn episode_closes_after_1s() {
        for (gap, episodes) in [(TICKS_PER_SECOND, 1), (TICKS_PER_SECOND + 1, 2)] {
            for advanced in [false, true] {
                let mut t = EpisodeTracker::default();
                t.hit(&LOW, &at(0, 0, 5), -1);
                if advanced {
                    t.advance(&at(1, 0, 5 + gap));
                }
                t.hit(&LOW, &at(1, 0, 5 + gap), -2);
                let e = t.finish();
                assert_eq!(e.list.len(), episodes, "{gap}");
                assert_eq!(e.totals, vec![(&LOW, episodes as u64)]);
                assert_eq!(e.list[0].start, AxisTime(5));
            }
        }
    }

    #[test]
    fn break_closes_episode() {
        let mut t = EpisodeTracker::default();
        t.hit(&LOW, &at(3, 0, 10), -1);
        t.hit(&LOW, &at(4, 1, 11), -2);
        let e = t.finish();
        assert_eq!(e.list.len(), 2);
        assert_eq!((e.list[0].end, e.list[0].segment), (AxisTime(10), 0));
        assert_eq!((e.list[1].start, e.list[1].segment), (AxisTime(11), 1));
    }

    #[test]
    fn worst_value_follows_the_rule() {
        let mut t = EpisodeTracker::default();
        for (i, v) in (0..).zip([3, -7, 7, 5]) {
            for r in [&LOW, &HIGH, &FAR, &FIRST] {
                t.hit(r, &at(i, 0, i.into()), v);
            }
        }
        let e = t.finish();
        let worst: Vec<_> = e.list.iter().map(|e| (e.worst, e.worst_idx)).collect();
        assert_eq!(worst, [(-7, 1), (7, 2), (-7, 1), (3, 0)]);
        for e in &e.list {
            assert_eq!((e.first_idx, e.last_idx, e.count), (0, 3, 4));
            assert_eq!((e.start, e.end), (AxisTime(0), AxisTime(3)));
        }
    }

    #[test]
    fn one_picture_counts_once() {
        let mut t = EpisodeTracker::default();
        t.hit(&HIGH, &at(0, 0, 0), 1);
        t.hit(&HIGH, &at(0, 0, 0), 4);
        let e = t.finish();
        assert_eq!((e.list[0].count, e.list[0].worst), (1, 4));
    }

    #[test]
    fn closed_episode_does_not_resume() {
        let mut t = EpisodeTracker::default();
        t.hit(&LOW, &at(0, 0, 0), -1);
        t.hit(&HIGH, &at(0, 0, 0), 1);
        t.close(&LOW);
        t.hit(&LOW, &at(1, 0, 1), -1);
        t.hit(&HIGH, &at(1, 0, 1), 1);
        assert_eq!(t.finish().totals, vec![(&LOW, 2), (&HIGH, 1)]);
    }

    #[test]
    fn episodes_capped_with_total() {
        let mut t = EpisodeTracker::default();
        // Chaque épisode a deux images : le compte reste juste au-delà du plafond aussi.
        for i in 0..1_001_u32 {
            let start = i64::from(i) * 3 * TICKS_PER_SECOND;
            t.hit(&LOW, &at(2 * i, 0, start), -1);
            t.hit(&LOW, &at(2 * i + 1, 0, start + 1), -1);
        }
        t.hit(&HIGH, &at(3_000, 0, i64::MAX), 1);
        let e = t.finish();
        assert_eq!(e.totals, vec![(&LOW, 1_001), (&HIGH, 1)]);
        assert_eq!(e.list.len(), MAX_EPISODES + 1);
        assert!(e.list[..MAX_EPISODES].iter().all(|e| e.count == 2));
    }

    /// Axe hostile : aucun débordement, et la fin ne précède jamais le début.
    #[test]
    fn hostile_axis_stays_bounded() {
        let mut t = EpisodeTracker::default();
        for (i, axis) in (0..).zip([0, i64::MIN, i64::MAX, i64::MIN]) {
            t.advance(&at(i, 0, axis));
            t.hit(&FAR, &at(i, 0, axis), axis);
        }
        assert!(t.finish().list.iter().all(|e| e.start <= e.end));
    }
}
