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
