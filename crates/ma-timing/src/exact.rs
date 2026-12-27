//! Conversions exactes vers 27 MHz, arrondies au plus proche une seule fois.

use crate::{Rational, TICKS};

const HZ: u128 = TICKS.unsigned_abs() as u128;

/// `v` unités de `num/den` ticks, au tick le plus proche ; 0 si `den` est nul. Seule une entrée
/// hostile atteint les bornes.
fn scale(v: i128, num: u128, den: u128) -> i64 {
    if den == 0 {
        return 0;
    }
    let n = v.unsigned_abs().saturating_mul(num).saturating_add(den / 2) / den;
    let n = i64::try_from(n).unwrap_or(i64::MAX);
    if v < 0 { -n } else { n }
}

/// Instant ou durée de `v` ticks de `time_base` secondes (1/90000 pour un TS), en ticks de 27 MHz.
#[must_use]
pub fn to_ticks(v: i64, time_base: Rational) -> i64 {
    span(v.into(), time_base)
}

/// Comme [`to_ticks`], pour une différence ou une somme.
pub(crate) fn span(v: i128, unit: Rational) -> i64 {
    scale(v, HZ * u128::from(unit.num), unit.den.into())
}

/// Durée de `fields` trames à `rate` images par seconde.
pub(crate) fn fields_span(fields: u64, rate: Rational) -> i64 {
    scale(
        fields.into(),
        HZ * u128::from(rate.den),
        2 * u128::from(rate.num),
    )
}

/// Nombre de trames le plus proche de `ticks`, 0 s'il est négatif ; à égale distance, le plus petit.
pub(crate) fn nearest_fields(ticks: i64, rate: Rational) -> u64 {
    let per = HZ * u128::from(rate.den);
    let Ok(ticks) = u128::try_from(ticks) else {
        return 0;
    };
    if per == 0 {
        return 0;
    }
    let n = ticks.saturating_mul(2 * u128::from(rate.num));
    let (q, rest) = (n / per, n % per);
    u64::try_from(q + u128::from(rest > per - rest)).unwrap_or(u64::MAX)
}
