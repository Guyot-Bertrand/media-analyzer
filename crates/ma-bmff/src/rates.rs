//! Débits mesurés sur les tailles et les temps de décodage des échantillons, sans codec : débit
//! max sur fenêtres glissantes d'une seconde ([`SlidingMax`], de `ma-core`) et débit moyen.
//! Comparés par M8c aux débits déclarés (`btrt`, `esds`).

pub use ma_core::SlidingMax;

/// Débit moyen = Σ 8·taille × timescale / Σ durées, en `u128` (saturé à `u64::MAX`) ; 0 si
/// `ticks` est nul.
#[must_use]
pub fn avg_bitrate(bytes: u128, ticks: u128, timescale: u32) -> u64 {
    if ticks == 0 {
        return 0;
    }
    let bps = bytes
        .saturating_mul(8)
        .saturating_mul(u128::from(timescale))
        / ticks;
    u64::try_from(bps).unwrap_or(u64::MAX)
}
