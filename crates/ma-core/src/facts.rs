//! Faits typés tirés des paramètres d'une vidéo, communs aux codecs.

/// Débit et taille de CPB déclarés par une entrée `SchedSelIdx` d'un HRD (H.264 §E.2.2,
/// H.265 §E.3.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HrdRate {
    /// `BitRate`, en bits/s.
    pub bit_rate: u64,
    /// `CpbSize`, en bits.
    pub cpb_size: u64,
    /// `cbr_flag`.
    pub cbr: bool,
}

impl HrdRate {
    /// Valeurs de la syntaxe, mêmes équations en H.264 et en HEVC :
    /// `(bit_rate_value_minus1 + 1) × 2^(6 + bit_rate_scale)` et
    /// `(cpb_size_value_minus1 + 1) × 2^(4 + cpb_size_scale)`. Les échelles tiennent sur 4 bits
    /// (bornées à 15) : le résultat tient toujours sur 53 bits.
    #[must_use]
    pub fn from_syntax(
        (bit_rate_value_minus1, bit_rate_scale): (u32, u8),
        (cpb_size_value_minus1, cpb_size_scale): (u32, u8),
        cbr: bool,
    ) -> Self {
        Self {
            bit_rate: (u64::from(bit_rate_value_minus1) + 1) << (6 + bit_rate_scale.min(15)),
            cpb_size: (u64::from(cpb_size_value_minus1) + 1) << (4 + cpb_size_scale.min(15)),
            cbr,
        }
    }
}
