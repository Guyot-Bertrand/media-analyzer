//! Axe commun des courbes, et écart entre un horodatage et une arrivée.

pub use ma_core::AxisTime;

/// Période du compteur de 33 bits à 90 kHz, en ticks de 27 MHz.
const PERIOD: i64 = (1 << 33) * 300;

/// Marge avant décodage, en ticks de 27 MHz : horodatage `stamp90` (90 kHz ; DTS, ou PTS sans DTS)
/// moins `arrival`. Négative : l'image arrive trop tard.
///
/// Les deux valeurs peuvent être déroulées ou non, chacune à sa façon : l'écart est ramené à
/// ±2^32 périodes de 90 kHz, soit une demi-période du compteur de 33 bits.
#[must_use]
pub fn margin(arrival: i64, stamp90: i64) -> i64 {
    let gap = stamp90.rem_euclid(PERIOD / 300) * 300 - arrival.rem_euclid(PERIOD);
    (gap + PERIOD / 2).rem_euclid(PERIOD) - PERIOD / 2
}
