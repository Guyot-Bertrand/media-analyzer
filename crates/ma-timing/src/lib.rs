//! Timing d'un flux, sans lecture, ni base, ni texte : instants d'arrivée des octets d'un TS
//! ([`ArrivalMap`]), tronçons ([`Segment`]), marge avant décodage ([`margin`]), écart à la cadence
//! ([`CadenceGap`]), écart audio/vidéo ([`av_gap`]), chiffres clés d'une courbe ([`Stats`]) et règles
//! d'horodatage ([`TimingRules`]).
//!
//! Un instant d'arrivée est celui de H.222.0 §2.4.2 : interpolation linéaire entre les PCR, sans
//! lissage ni plafond (au contraire de l'horloge de TR 101 290). Tout est calculé en entiers, sauf
//! la pente, qui ne sert qu'à l'affichage. Marges et écarts sont en ticks de 27 MHz.

mod arrival;
mod av;
mod axis;
mod cadence;
mod exact;
pub mod messages;
mod rules;
mod segments;
mod stats;

pub use arrival::{ArrivalMap, Certainty, PcrPoint, WINDOW};
pub use av::{AudioCurve, AudioGap, AudioPoint, av_gap};
pub use axis::{AxisTime, margin};
pub use cadence::{CadenceGap, CadenceSource, MeanRate, Rational, cadence};
pub use exact::to_ticks;
pub use ma_core::{
    At, Clause, Episode, EpisodeRule, EpisodeTracker, Episodes, MAX_EPISODES, Unjudged, UnjudgedWhy,
};
pub use rules::{AuTimes, Families, Reading, TimingRules};
pub use segments::{BreakCause, MAX_SEGMENTS, Segment};
pub use stats::{Stats, StatsBuilder};

/// Ticks de 27 MHz par seconde.
pub const TICKS: i64 = ma_core::TICKS_PER_SECOND;

/// Raison d'une courbe sans objet : la vraie cause, à montrer telle quelle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NotApplicable {
    /// Le conteneur n'a pas d'instant d'arrivée (MP4, ES).
    NoArrival,
    /// Aucun horodatage (ES).
    NoTimestamps,
    /// Moins de deux images à des instants différents : rien à comparer.
    TooFewPictures,
    /// Cadence déclarée variable.
    VariableRate,
    NoAudio,
    UnknownLevel,
    /// Cadence ni déclarée ni reconnue : pas de référence.
    UnknownRate,
    Encrypted,
}

impl NotApplicable {
    /// Code rangé en base, jamais montré.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            NotApplicable::NoArrival => "no-arrival",
            NotApplicable::NoTimestamps => "no-timestamps",
            NotApplicable::TooFewPictures => "too-few-pictures",
            NotApplicable::VariableRate => "variable-rate",
            NotApplicable::NoAudio => "no-audio",
            NotApplicable::UnknownLevel => "unknown-level",
            NotApplicable::UnknownRate => "unknown-rate",
            NotApplicable::Encrypted => "encrypted",
        }
    }
}
