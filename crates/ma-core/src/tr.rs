//! Indicateurs de la norme ETSI TR 101 290 (priorités 1 et 2), état d'un indicateur et cause
//! d'une occurrence. Aucun texte : un indicateur se désigne par son code normatif (« 1.4 »).

use crate::Severity;

/// Horloge d'arrivée : ticks de 27 MHz par seconde (même base que le PCR).
pub const TICKS_PER_SECOND: i64 = 27_000_000;

/// Indicateur TR 101 290, dans l'ordre de la norme : 1.1 à 1.6, puis 2.1 à 2.6.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Indicator {
    /// 1.1 `TS_sync_loss`.
    SyncLoss,
    /// 1.2 `Sync_byte_error`.
    SyncByte,
    /// 1.3 `PAT_error`.
    Pat,
    /// 1.4 `Continuity_count_error`.
    Continuity,
    /// 1.5 `PMT_error`.
    Pmt,
    /// 1.6 `PID_error`.
    PidMissing,
    /// 2.1 `Transport_error`.
    TransportError,
    /// 2.2 `CRC_error`.
    Crc,
    /// 2.3a `PCR_repetition_error`.
    PcrRepetition,
    /// 2.3b `PCR_discontinuity_indicator_error`.
    PcrDiscontinuity,
    /// 2.4 `PCR_accuracy_error`.
    PcrAccuracy,
    /// 2.5 `PTS_error`.
    Pts,
    /// 2.6 `CAT_error`.
    Cat,
}

impl Indicator {
    /// Les 13 indicateurs, dans l'ordre de la norme.
    pub const ALL: [Indicator; 13] = [
        Indicator::SyncLoss,
        Indicator::SyncByte,
        Indicator::Pat,
        Indicator::Continuity,
        Indicator::Pmt,
        Indicator::PidMissing,
        Indicator::TransportError,
        Indicator::Crc,
        Indicator::PcrRepetition,
        Indicator::PcrDiscontinuity,
        Indicator::PcrAccuracy,
        Indicator::Pts,
        Indicator::Cat,
    ];

    /// Code normatif : « 1.1 » … « 1.6 », « 2.1 », « 2.2 », « 2.3a », « 2.3b », « 2.4 »,
    /// « 2.5 », « 2.6 ».
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Indicator::SyncLoss => "1.1",
            Indicator::SyncByte => "1.2",
            Indicator::Pat => "1.3",
            Indicator::Continuity => "1.4",
            Indicator::Pmt => "1.5",
            Indicator::PidMissing => "1.6",
            Indicator::TransportError => "2.1",
            Indicator::Crc => "2.2",
            Indicator::PcrRepetition => "2.3a",
            Indicator::PcrDiscontinuity => "2.3b",
            Indicator::PcrAccuracy => "2.4",
            Indicator::Pts => "2.5",
            Indicator::Cat => "2.6",
        }
    }

    /// Inverse de [`Indicator::code`] (code exact, sans espace).
    #[must_use]
    pub fn from_code(code: &str) -> Option<Indicator> {
        Indicator::ALL.into_iter().find(|i| i.code() == code)
    }

    /// Priorité de la norme : 1 ou 2.
    #[must_use]
    pub fn priority(self) -> u8 {
        if self < Indicator::TransportError {
            1
        } else {
            2
        }
    }

    /// Gravité d'une occurrence : priorité 1 ⇒ erreur, priorité 2 ⇒ avertissement.
    #[must_use]
    pub fn severity(self) -> Severity {
        if self.priority() == 1 {
            Severity::Error
        } else {
            Severity::Warning
        }
    }
}

/// État d'un indicateur (sur un PID, un programme ou le flux).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndicatorState {
    /// Pas encore assez de données.
    Pending,
    Correct,
    /// Non évaluable (pas de base de temps, format hors périmètre…).
    NotEvaluable,
    Warning,
    Error,
    /// Indicateur désactivé par les réglages.
    Disabled,
}

impl IndicatorState {
    /// Rang de gravité (le plus grand l'emporte).
    fn rank(self) -> u8 {
        match self {
            IndicatorState::Pending => 0,
            IndicatorState::Correct => 1,
            IndicatorState::NotEvaluable => 2,
            IndicatorState::Warning => 3,
            IndicatorState::Error => 4,
            IndicatorState::Disabled => 5,
        }
    }

    /// Le pire des deux états : `Disabled` l'emporte (il vaut pour l'indicateur entier) ; sinon
    /// `Error` > `Warning` > `NotEvaluable` > `Correct` > `Pending`.
    #[must_use]
    pub fn worst(self, other: IndicatorState) -> IndicatorState {
        if other.rank() > self.rank() {
            other
        } else {
            self
        }
    }
}

/// Nature d'une cause.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CauseKind {
    /// L'occurrence d'un indicateur TR 101 290.
    Indicator(Indicator),
    /// Octets perdus dans le transport (trou de continuité, PES sauté).
    TransportLoss,
}

/// Cause d'une occurrence : l'occurrence d'un autre indicateur, au paquet `packet`, qui l'a
/// provoquée (par exemple un 1.4 après une perte de synchronisation 1.1), ou une perte de
/// transport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cause {
    pub kind: CauseKind,
    /// Numéro du paquet de l'occurrence cause (rang dans le fichier, à partir de 0).
    pub packet: u64,
}

impl Cause {
    /// Cause : l'occurrence de l'indicateur `i` au paquet `packet`.
    #[must_use]
    pub fn indicator(i: Indicator, packet: u64) -> Cause {
        Cause {
            kind: CauseKind::Indicator(i),
            packet,
        }
    }

    /// Cause : une perte de transport ; `packet` est le premier paquet reçu sur le PID après le
    /// trou.
    #[must_use]
    pub fn loss(packet: u64) -> Cause {
        Cause {
            kind: CauseKind::TransportLoss,
            packet,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indicator_codes_roundtrip() {
        let codes: Vec<&str> = Indicator::ALL.iter().map(|i| i.code()).collect();
        assert_eq!(
            codes,
            [
                "1.1", "1.2", "1.3", "1.4", "1.5", "1.6", "2.1", "2.2", "2.3a", "2.3b", "2.4",
                "2.5", "2.6"
            ]
        );
        for (n, &i) in Indicator::ALL.iter().enumerate() {
            assert_eq!(Indicator::from_code(i.code()), Some(i));
            let (priority, severity) = if n < 6 {
                (1, Severity::Error)
            } else {
                (2, Severity::Warning)
            };
            assert_eq!((i.priority(), i.severity()), (priority, severity), "{i:?}");
        }
        // L'ordre de `ALL` est celui de la norme (et de `Ord`).
        assert!(Indicator::ALL.windows(2).all(|w| w[0] < w[1]));
        for bad in ["", "1.7", "2.3", "2.3A", " 1.1", "1.1 ", "3.1"] {
            assert_eq!(Indicator::from_code(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn state_worst_order() {
        use IndicatorState::{Correct, Disabled, Error, NotEvaluable, Pending, Warning};
        // Du moins grave au plus grave ; `Disabled` l'emporte sur tout.
        let order = [Pending, Correct, NotEvaluable, Warning, Error, Disabled];
        for (i, &a) in order.iter().enumerate() {
            for (j, &b) in order.iter().enumerate() {
                let want = order[i.max(j)];
                assert_eq!(a.worst(b), want, "{a:?} ∨ {b:?}");
            }
        }
    }

    #[test]
    fn cause_constructors() {
        let c = Cause::indicator(Indicator::Continuity, 7);
        assert_eq!(c.kind, CauseKind::Indicator(Indicator::Continuity));
        assert_eq!(c.packet, 7);
        let l = Cause::loss(1_234);
        assert_eq!((l.kind, l.packet), (CauseKind::TransportLoss, 1_234));
        assert_ne!(c, l);
    }

    #[test]
    fn ticks_are_27_mhz() {
        assert_eq!(TICKS_PER_SECOND, 27_000_000);
        assert_eq!(u64::try_from(TICKS_PER_SECOND).unwrap(), crate::PCR_HZ);
    }
}
