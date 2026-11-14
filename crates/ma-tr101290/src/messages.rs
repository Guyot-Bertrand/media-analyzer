//! Messages de l'analyse TR 101 290 (identifiants Fluent, jamais de phrase). Famille
//! `Tr101290`, sous-famille « p1 » ou « p2 » (priorité de l'indicateur), gravité de
//! l'indicateur ; les informations sont de gravité `Info`.

use ma_core::{Family, Indicator, Message, MsgDef, Severity};

/// 1.1 : troisième octet de synchro faux consécutif, perte de synchronisation.
pub(crate) const SYNC_LOSS: MsgDef = MsgDef {
    id: "tr-sync-loss",
    params: &[],
};
/// 1.2 : octet de synchro `value` au lieu de 0x47.
pub(crate) const SYNC_BYTE: MsgDef = MsgDef {
    id: "tr-sync-byte",
    params: &["value"],
};
/// 1.2 d'une reprise hors grille : `skipped` octets parasites à la place du paquet attendu
/// (l'octet lu n'est pas connu).
pub(crate) const SYNC_OFFGRID: MsgDef = MsgDef {
    id: "tr-sync-offgrid",
    params: &["skipped"],
};
/// Information : synchronisation retrouvée (5e créneau correct consécutif).
pub(crate) const SYNC_REGAINED: MsgDef = MsgDef {
    id: "tr-sync-regained",
    params: &[],
};
/// 1.4 : compteur reçu (`got`) différent de l'attendu (`expected` = précédent + 1).
pub(crate) const CC_ERROR: MsgDef = MsgDef {
    id: "tr-cc-error",
    params: &["expected", "got"],
};
/// 1.4 : deuxième doublon consécutif du compteur `cc`.
pub(crate) const CC_DUPLICATE: MsgDef = MsgDef {
    id: "tr-cc-duplicate",
    params: &["cc"],
};
/// 2.1 : `transport_error_indicator` à 1.
pub(crate) const TRANSPORT_ERROR: MsgDef = MsgDef {
    id: "tr-transport-error",
    params: &[],
};
/// Information : PMT du programme `program` refusée ou évincée, le budget de déclarations des PMT
/// est plein ou un de ses PID a atteint son plafond de programmes déclarants (signalé une fois).
pub(crate) const PMT_BUDGET: MsgDef = MsgDef {
    id: "tr-pmt-budget",
    params: &["program"],
};
/// Information : format de paquet hors du périmètre de la norme (`format` : taille du paquet).
pub(crate) const FORMAT_UNSUPPORTED: MsgDef = MsgDef {
    id: "tr-format-unsupported",
    params: &["format"],
};

/// Tous les messages de la crate (vérifiés contre `locales/{fr,en}/engine.ftl`).
pub const MESSAGES: &[MsgDef] = &[
    SYNC_LOSS,
    SYNC_BYTE,
    SYNC_OFFGRID,
    SYNC_REGAINED,
    CC_ERROR,
    CC_DUPLICATE,
    TRANSPORT_ERROR,
    FORMAT_UNSUPPORTED,
    PMT_BUDGET,
];

/// Sous-famille d'un indicateur : sa priorité.
fn sub_family(priority: u8) -> &'static str {
    if priority == 1 { "p1" } else { "p2" }
}

/// Message d'une occurrence de `indicator`.
pub(crate) fn occurrence(def: &MsgDef, indicator: Indicator) -> Message {
    Message::new(
        def,
        indicator.severity(),
        Family::Tr101290,
        sub_family(indicator.priority()),
    )
}

/// Message d'information, rangé avec les indicateurs de priorité 1.
pub(crate) fn info(def: &MsgDef) -> Message {
    Message::new(def, Severity::Info, Family::Tr101290, sub_family(1))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn catalog_is_complete() {
        let locales = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
        let issues = ma_testkit::check_catalog(MESSAGES, &locales);
        assert!(issues.is_empty(), "{issues:?}");
    }
}
