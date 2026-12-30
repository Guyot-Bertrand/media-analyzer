//! Intégrité d'une image de l'index : entière, abîmée, ou début perdu avec sa raison et le nombre
//! d'images que la case représente. Rien ici n'est propre à un conteneur.

/// Pourquoi le début de l'image manque.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LostWhy {
    /// PES reçu, début de tranche perdu.
    SliceStart,
    /// Paquet de début de PES perdu.
    PesStart,
    /// Aucun octet reçu.
    Nothing,
    /// La capture commence dans l'image.
    CaptureStart,
    /// Le début de l'image est arrivé avant la PMT qui déclare la vidéo.
    BeforePmt,
    /// De même, et cette PMT arrive moins de 0,5 s après le début de la capture : bord normal.
    NearPmt,
}

/// Pourquoi le nombre d'images perdues ne se déduit pas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CountDoubt {
    /// Saut d'horloge ou discontinuité de PTS à l'endroit de la perte.
    ClockBreak,
    /// Cadence variable ou non établie.
    VariableRate,
    /// Durées d'image inégales : deux comptes restent possibles.
    UnequalDurations,
    /// Plusieurs pertes dans le même trou.
    SeveralLosses,
}

/// Nombre d'images perdues que représente l'entrée.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LostCount {
    One,
    About(u32),
    Unknown(CountDoubt),
}

/// Ce qu'on sait d'une image dont le début est perdu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LostStart {
    pub why: LostWhy,
    pub count: LostCount,
    /// Paquets perdus, au moins : 1 à 15 (compteur modulo 16) ; `None` : inconnu.
    pub packets: Option<u8>,
}

/// Intégrité d'une image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Integrity {
    Whole,
    /// Des octets manquent, mais son en-tête a été lu.
    Damaged,
    StartLost(LostStart),
}

/// Ce dont une image entière peut dépendre, et qui manque ou est abîmé.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DependsOn {
    /// Image perdue ou abîmée, de ce `decode_idx`.
    Picture(u32),
    /// Images d'un segment absent (HLS, DASH) : elles n'ont pas d'entrée, donc pas de rang.
    AbsentSegment,
}

/// Origine d'un horodatage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StampSource {
    Read,
    Estimated,
    Unknown,
}

/// Plus grand nombre de paquets perdus qu'un compteur modulo 16 établit.
const MAX_LOST_PACKETS: u8 = 15;

const CODE_WHOLE: u8 = 0;
const CODE_DAMAGED: u8 = 1;
/// 1er code d'un début perdu : `CODE_LOST + 3 × raison + forme du compte`.
const CODE_LOST: u8 = 2;

const WHYS: [LostWhy; 6] = [
    LostWhy::SliceStart,
    LostWhy::PesStart,
    LostWhy::Nothing,
    LostWhy::CaptureStart,
    LostWhy::BeforePmt,
    LostWhy::NearPmt,
];

impl LostWhy {
    /// Rang dans [`WHYS`].
    fn rank(self) -> u8 {
        match self {
            LostWhy::SliceStart => 0,
            LostWhy::PesStart => 1,
            LostWhy::Nothing => 2,
            LostWhy::CaptureStart => 3,
            LostWhy::BeforePmt => 4,
            LostWhy::NearPmt => 5,
        }
    }

    /// Bord normal d'une capture : rien ne manque au flux, et l'image n'empêche pas « conforme ».
    #[must_use]
    pub const fn is_edge(self) -> bool {
        matches!(self, LostWhy::CaptureStart | LostWhy::NearPmt)
    }
}

impl LostCount {
    /// Forme (0 à 2) et valeur.
    fn to_parts(self) -> (u8, u32) {
        match self {
            LostCount::One => (0, 1),
            LostCount::About(n) => (1, n),
            LostCount::Unknown(doubt) => (
                2,
                match doubt {
                    CountDoubt::ClockBreak => 0,
                    CountDoubt::VariableRate => 1,
                    CountDoubt::UnequalDurations => 2,
                    CountDoubt::SeveralLosses => 3,
                },
            ),
        }
    }

    fn from_parts(form: u8, value: u32) -> Option<LostCount> {
        match (form, value) {
            (0, 1) => Some(LostCount::One),
            (1, n) => Some(LostCount::About(n)),
            (2, 0) => Some(LostCount::Unknown(CountDoubt::ClockBreak)),
            (2, 1) => Some(LostCount::Unknown(CountDoubt::VariableRate)),
            (2, 2) => Some(LostCount::Unknown(CountDoubt::UnequalDurations)),
            (2, 3) => Some(LostCount::Unknown(CountDoubt::SeveralLosses)),
            _ => None,
        }
    }
}

impl Integrity {
    #[must_use]
    pub fn is_start_lost(self) -> bool {
        matches!(self, Integrity::StartLost(_))
    }

    /// Code, paquets perdus (0 : inconnu) et détail, pour une ligne de base. Le détail est le compte
    /// d'un début perdu ; il vaut 0 pour les autres, et l'appelant peut y ranger autre chose. Un
    /// nombre de paquets au-delà de 15 est ramené à 15 : c'est un minimum.
    #[must_use]
    pub fn to_parts(self) -> (u8, u8, u32) {
        match self {
            Integrity::Whole => (CODE_WHOLE, 0, 0),
            Integrity::Damaged => (CODE_DAMAGED, 0, 0),
            Integrity::StartLost(lost) => {
                let (form, value) = lost.count.to_parts();
                (
                    CODE_LOST + 3 * lost.why.rank() + form,
                    lost.packets.unwrap_or(0).min(MAX_LOST_PACKETS),
                    value,
                )
            }
        }
    }

    /// Inverse de [`Integrity::to_parts`] ; `None` pour un code, un compte ou un nombre de paquets
    /// impossible. `detail` n'est pas lu quand le début n'est pas perdu.
    #[must_use]
    pub fn from_parts(code: u8, packets: u8, detail: u32) -> Option<Integrity> {
        match (code, packets) {
            (CODE_WHOLE, 0) => Some(Integrity::Whole),
            (CODE_DAMAGED, 0) => Some(Integrity::Damaged),
            (CODE_LOST.., 0..=MAX_LOST_PACKETS) => {
                let rest = code - CODE_LOST;
                Some(Integrity::StartLost(LostStart {
                    why: *WHYS.get(usize::from(rest / 3))?,
                    count: LostCount::from_parts(rest % 3, detail)?,
                    packets: (packets != 0).then_some(packets),
                }))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<Integrity> {
        let counts = [
            LostCount::One,
            LostCount::About(0),
            LostCount::About(1),
            LostCount::About(u32::MAX),
            LostCount::Unknown(CountDoubt::ClockBreak),
            LostCount::Unknown(CountDoubt::VariableRate),
            LostCount::Unknown(CountDoubt::UnequalDurations),
            LostCount::Unknown(CountDoubt::SeveralLosses),
        ];
        let mut out = vec![Integrity::Whole, Integrity::Damaged];
        for why in WHYS {
            for count in counts {
                for packets in [None, Some(1), Some(15)] {
                    out.push(Integrity::StartLost(LostStart {
                        why,
                        count,
                        packets,
                    }));
                }
            }
        }
        out
    }

    #[test]
    fn integrity_survives_its_parts() {
        let all = all();
        let mut seen = std::collections::HashSet::new();
        for i in &all {
            let parts = i.to_parts();
            assert_eq!(
                Integrity::from_parts(parts.0, parts.1, parts.2),
                Some(*i),
                "{i:?}"
            );
            assert!(seen.insert(parts), "{i:?}");
            assert_eq!(i.is_start_lost(), matches!(i, Integrity::StartLost(_)));
        }
        // Codes inconnus, avec tout détail plausible.
        for code in 20..=u8::MAX {
            for detail in 0..4 {
                assert_eq!(Integrity::from_parts(code, 0, detail), None, "{code}");
            }
        }
        // Valeurs impossibles : compte, doute, nombre de paquets.
        assert_eq!(Integrity::from_parts(2, 0, 0), None);
        assert_eq!(Integrity::from_parts(2, 0, 2), None);
        assert_eq!(Integrity::from_parts(4, 0, 4), None);
        assert_eq!(Integrity::from_parts(2, 16, 1), None);
        assert_eq!(Integrity::from_parts(0, 1, 0), None);
        assert_eq!(Integrity::from_parts(1, 1, 0), None);
        // Le détail d'une image entière ou abîmée est à l'appelant.
        assert_eq!(Integrity::from_parts(1, 0, 9), Some(Integrity::Damaged));
        assert_eq!(Integrity::from_parts(0, 0, 9), Some(Integrity::Whole));
    }

    #[test]
    fn lost_packets_are_a_minimum() {
        let lost = |packets| {
            Integrity::StartLost(LostStart {
                why: LostWhy::Nothing,
                count: LostCount::One,
                packets,
            })
        };
        let back = |i: Integrity| {
            let (code, packets, detail) = i.to_parts();
            Integrity::from_parts(code, packets, detail)
        };
        assert_eq!(back(lost(Some(200))), Some(lost(Some(15))));
        assert_eq!(back(lost(Some(0))), Some(lost(None)));
    }
}
