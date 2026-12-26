//! Positions dans le MPD et constats de la lecture.
//!
//! Libellés des sous-familles dans l'interface : `report-sub-dash-` suivi du nom de
//! [`crate::sub`] en minuscules (`locales/*/ui.ftl`).

use ma_core::{Family, Message, MsgDef, Param, Severity};

/// Chemin d'un élément du MPD : `"MPD"` pour la racine, sinon à partir de ses enfants
/// (`"Period[0]/AdaptationSet[1]/Representation[v720]"`) ; `Period` et `AdaptationSet` par rang à
/// partir de 0, `Representation` et `Event` par `@id` (rang à défaut), les autres par nom et rang
/// parmi leurs frères de même nom ; un attribut suit son élément (`"MPD@type"`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct ElementPath(pub String);

/// Position d'un élément : lignes de début et de fin (à partir de 1), octet du texte où il commence
/// et chemin.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Pos {
    pub line: u32,
    pub end_line: u32,
    /// Octet du « < » de l'élément dans le texte lu ; 0 pour la position formée d'un constat.
    pub start: u32,
    pub path: ElementPath,
}

/// Constat de la lecture : position, message, gravité, sous-famille ([`crate::sub`]) et
/// paramètres déclarés par `def`, dans leur ordre.
#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub pos: Pos,
    pub def: &'static MsgDef,
    pub severity: Severity,
    pub sub_family: &'static str,
    pub params: Vec<(&'static str, Param)>,
}

impl Finding {
    /// Message du rapport : famille DASH, sous-famille du constat, mêmes paramètres, situé dans
    /// le manifeste (paramètres de contexte `playlist` = `"master"`, `line` et `path`).
    #[must_use]
    pub fn to_message(&self) -> Message {
        self.params
            .iter()
            .fold(
                Message::new(self.def, self.severity, Family::Dash, self.sub_family),
                |m, (name, value)| m.param(name, value.clone()),
            )
            .at_manifest("master", self.pos.line)
            .param("path", Param::Text(self.pos.path.0.clone()))
    }
}
