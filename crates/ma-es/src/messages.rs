//! Messages de `ma-es` (identifiants Fluent, jamais de phrase) : ceux du découpeur lui-même,
//! émis par les index qui l'emploient (TS et ES brut). Les fautes de syntaxe sont déclarées par
//! les crates de leur norme (`ma-h264`, `ma-h265`, `ma-mpeg2v`, `ma-bits`).

use ma_core::MsgDef;

/// Événements de syntaxe perdus par le découpeur (`AuFramer::dropped_events` : sa file pleine,
/// par exemple plus de 4 096 jeux distincts avant la 1re tranche) : le rapport de syntaxe de la
/// piste est incomplet. Règle : un message par piste vidéo, à sa fin, si le compte est non nul.
/// Émis par l'index TS (`ma-ts`) et par celui d'un ES brut (`ma-open`).
pub const SYNTAX_EVENTS_LOST: MsgDef = MsgDef {
    id: "syn-events-lost",
    params: &["count"],
};

/// Tous les messages de la crate (vérifiés contre `locales/{fr,en}/engine.ftl`).
pub const MESSAGES: &[MsgDef] = &[SYNTAX_EVENTS_LOST];

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn catalog_is_complete() {
        let locales = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
        let issues = ma_testkit::check_catalog(MESSAGES, &locales);
        assert!(issues.is_empty(), "{issues:?}");
    }
}
