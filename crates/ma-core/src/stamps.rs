//! Horodatages qu'une access unit porte réellement dans son PES (H.222.0 §2.4.3.7).

/// Présence des horodatages d'une access unit et mode « trick » de son PES, sur un octet (rangé tel
/// quel dans l'index).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct StampFlags(u8);

impl StampFlags {
    /// Aucun horodatage à elle : access unit à l'intérieur d'un PES, ou séparée du début du sien par
    /// une perte.
    pub const NONE: StampFlags = StampFlags(0);
    /// PTS présent (`PTS_DTS_flags` = 10 ou 11) et lisible : absent si l'en-tête est trop court.
    pub const PTS: StampFlags = StampFlags(1);
    /// DTS présent (`PTS_DTS_flags` = 11) et lisible, de même.
    pub const DTS: StampFlags = StampFlags(1 << 1);
    /// `PTS_DTS_flags` = 01, valeur interdite.
    pub const FORBIDDEN: StampFlags = StampFlags(1 << 2);
    /// L'access unit commence un PES.
    pub const OWN_PES: StampFlags = StampFlags(1 << 3);
    /// `DSM_trick_mode_flag` = 1 dans le PES de l'access unit, qu'elle le commence ou non. Ce n'est pas
    /// un horodatage.
    pub const TRICK: StampFlags = StampFlags(1 << 4);
    /// HEVC : image entière affichée trame par trame (`pic_struct` de 3 à 6), dont dépend la durée
    /// élémentaire d'une cadence fixe. Ce n'est pas un horodatage.
    pub const AS_FIELDS: StampFlags = StampFlags(1 << 5);

    const ALL: u8 = Self::PTS.0
        | Self::DTS.0
        | Self::FORBIDDEN.0
        | Self::OWN_PES.0
        | Self::TRICK.0
        | Self::AS_FIELDS.0;

    #[must_use]
    pub const fn with(self, other: StampFlags) -> StampFlags {
        StampFlags(self.0 | other.0)
    }

    #[must_use]
    pub const fn pts(self) -> bool {
        self.0 & Self::PTS.0 != 0
    }

    #[must_use]
    pub const fn dts(self) -> bool {
        self.0 & Self::DTS.0 != 0
    }

    #[must_use]
    pub const fn forbidden(self) -> bool {
        self.0 & Self::FORBIDDEN.0 != 0
    }

    #[must_use]
    pub const fn own_pes(self) -> bool {
        self.0 & Self::OWN_PES.0 != 0
    }

    #[must_use]
    pub const fn trick(self) -> bool {
        self.0 & Self::TRICK.0 != 0
    }

    #[must_use]
    pub const fn as_fields(self) -> bool {
        self.0 & Self::AS_FIELDS.0 != 0
    }

    #[must_use]
    pub const fn bits(self) -> u8 {
        self.0
    }

    /// Octet relu ; les bits sans signification sont ignorés.
    #[must_use]
    pub const fn from_bits(bits: u8) -> StampFlags {
        StampFlags(bits & Self::ALL)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_survive_their_byte() {
        let both = StampFlags::PTS
            .with(StampFlags::DTS)
            .with(StampFlags::OWN_PES);
        assert!(both.pts() && both.dts() && both.own_pes() && !both.forbidden());
        assert_eq!(StampFlags::from_bits(both.bits()), both);
        assert!(StampFlags::FORBIDDEN.forbidden() && !StampFlags::FORBIDDEN.pts());
        assert_eq!(StampFlags::from_bits(0xC0), StampFlags::NONE);
        let trick = StampFlags::from_bits(StampFlags::TRICK.bits());
        assert!(trick.trick() && !trick.own_pes() && !both.trick());
        let fields = StampFlags::from_bits(StampFlags::AS_FIELDS.bits());
        assert!(fields.as_fields() && !fields.trick() && !both.as_fields());
        assert_eq!(StampFlags::default(), StampFlags::NONE);
    }
}
