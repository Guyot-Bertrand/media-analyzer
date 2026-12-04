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
