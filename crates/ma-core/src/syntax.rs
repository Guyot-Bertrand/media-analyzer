//! Interprétation d'un champ de syntaxe : nom normatif ou message traduisible.

/// Identifiant Fluent et au plus deux paramètres entiers, dans l'ordre de `MsgDef::params`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Label {
    pub id: &'static str,
    pub args: [i64; 2],
}

/// Interprétation d'une valeur lue (« High », « 4.0 », « réservé »…).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interp {
    /// Nom normatif, non traduit (D7).
    Name(&'static str),
    Msg(Label),
}

/// Code temporel d'une image (horodatage d'horloge d'une SEI `pic_timing` H.264, ou
/// `time_code` HEVC et MPEG-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Timecode {
    pub hours: u8,
    pub minutes: u8,
    pub seconds: u8,
    pub frames: u16,
    /// Images sautées pour compenser une cadence NTSC (« drop frame »).
    pub drop_frame: bool,
}

/// Genre d'un jeu de paramètres vidéo (D3) ; MPEG-2 : bloc de séquence (en-tête et extensions
/// qui le suivent) et en-tête de GOP.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ParamKind {
    Vps,
    Sps,
    Pps,
    Mpeg2Sequence,
    Mpeg2Gop,
}

impl ParamKind {
    /// Code stable (0 à 4), pour la base de travail.
    #[must_use]
    pub fn code(self) -> u8 {
        match self {
            ParamKind::Vps => 0,
            ParamKind::Sps => 1,
            ParamKind::Pps => 2,
            ParamKind::Mpeg2Sequence => 3,
            ParamKind::Mpeg2Gop => 4,
        }
    }

    /// Inverse de [`ParamKind::code`] ; `None` pour un code inconnu.
    #[must_use]
    pub fn from_code(c: u8) -> Option<ParamKind> {
        Some(match c {
            0 => ParamKind::Vps,
            1 => ParamKind::Sps,
            2 => ParamKind::Pps,
            3 => ParamKind::Mpeg2Sequence,
            4 => ParamKind::Mpeg2Gop,
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn param_kind_codes_roundtrip() {
        let all = [
            ParamKind::Vps,
            ParamKind::Sps,
            ParamKind::Pps,
            ParamKind::Mpeg2Sequence,
            ParamKind::Mpeg2Gop,
        ];
        for (i, k) in all.into_iter().enumerate() {
            assert_eq!(usize::from(k.code()), i);
            assert_eq!(ParamKind::from_code(k.code()), Some(k));
        }
        assert_eq!(ParamKind::from_code(5), None);
    }
}
