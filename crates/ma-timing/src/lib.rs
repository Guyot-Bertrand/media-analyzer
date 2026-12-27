//! Timing d'un flux, sans lecture, ni base, ni texte : instants d'arrivée des octets d'un TS
//! ([`ArrivalMap`]), tronçons ([`Segment`]) et marge avant décodage ([`margin`]).
//!
//! Un instant d'arrivée est celui de H.222.0 §2.4.2 : interpolation linéaire entre les PCR, sans
//! lissage ni plafond (au contraire de l'horloge de TR 101 290). Tout est calculé en entiers.

mod arrival;
mod axis;
mod segments;

pub use arrival::{ArrivalMap, Certainty, PcrPoint, WINDOW};
pub use axis::{AxisTime, margin};
pub use segments::{BreakCause, MAX_SEGMENTS, Segment};

/// Ticks de 27 MHz par seconde.
pub const TICKS: i64 = ma_core::TICKS_PER_SECOND;
