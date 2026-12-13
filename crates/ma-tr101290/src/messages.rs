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
/// 1.3 : aucune section de PAT pendant plus de `limit_ms` ms depuis le paquet `since_packet`.
pub(crate) const PAT_INTERVAL: MsgDef = MsgDef {
    id: "tr-pat-interval",
    params: &["limit_ms", "since_packet"],
};
/// 1.3 : section de `table_id` autre que 0x00 sur le PID 0x0000.
pub(crate) const PAT_TABLE_ID: MsgDef = MsgDef {
    id: "tr-pat-table-id",
    params: &["table_id"],
};
/// 1.3 : paquet du PID 0x0000 à `transport_scrambling_control` = `scrambling`.
pub(crate) const PAT_SCRAMBLED: MsgDef = MsgDef {
    id: "tr-pat-scrambled",
    params: &["scrambling"],
};
/// 1.5 : aucune PMT du programme `program` pendant plus de `limit_ms` ms depuis le paquet
/// `since_packet`.
pub(crate) const PMT_INTERVAL: MsgDef = MsgDef {
    id: "tr-pmt-interval",
    params: &["program", "limit_ms", "since_packet"],
};
/// 1.5 : paquet de PMT du programme `program` à `transport_scrambling_control` = `scrambling`.
pub(crate) const PMT_SCRAMBLED: MsgDef = MsgDef {
    id: "tr-pmt-scrambled",
    params: &["program", "scrambling"],
};
/// 1.6 : PID déclaré sans paquet pendant plus de `limit_ms` ms depuis le paquet `since_packet`.
pub(crate) const PID_MISSING: MsgDef = MsgDef {
    id: "tr-pid-missing",
    params: &["limit_ms", "since_packet"],
};
/// 2.2 : CRC faux d'une section de la table `table` (nom normatif) de `table_id`.
pub(crate) const CRC: MsgDef = MsgDef {
    id: "tr-crc",
    params: &["table", "table_id"],
};
/// 2.6 : paquet embrouillé alors qu'aucune CAT valide n'a été vue (premier du PID).
pub(crate) const CAT_MISSING: MsgDef = MsgDef {
    id: "tr-cat-missing",
    params: &[],
};
/// 2.6 : section de `table_id` autre que 0x01 sur le PID 0x0001.
pub(crate) const CAT_TABLE_ID: MsgDef = MsgDef {
    id: "tr-cat-table-id",
    params: &["table_id"],
};
/// 2.3a : aucun PCR pendant plus de `limit_ms` ms d'arrivée depuis le PCR du paquet
/// `since_packet`.
pub(crate) const PCR_REPETITION: MsgDef = MsgDef {
    id: "tr-pcr-repetition",
    params: &["limit_ms", "since_packet"],
};
/// 2.3a : aucun PCR sur un PID de PCR depuis la PMT qui le déclare (paquet `since_packet`) ; il
/// n'y a pas d'intervalle à mesurer.
pub(crate) const PCR_ABSENT: MsgDef = MsgDef {
    id: "tr-pcr-absent",
    params: &["limit_ms", "since_packet"],
};
/// 2.3b : écart `delta_ms` (signé) entre deux PCR consécutifs hors de [0, seuil], sans
/// `discontinuity_indicator`.
pub(crate) const PCR_DISCONTINUITY: MsgDef = MsgDef {
    id: "tr-pcr-discontinuity",
    params: &["delta_ms"],
};
/// 2.4 : écart `error_ns` (signé) du PCR à la droite de ses voisins.
pub(crate) const PCR_ACCURACY: MsgDef = MsgDef {
    id: "tr-pcr-accuracy",
    params: &["error_ns"],
};
/// Information : débit local variable, 2.4 non évaluable sur ce PID (une fois par PID).
pub(crate) const PCR_ACCURACY_VBR: MsgDef = MsgDef {
    id: "tr-pcr-accuracy-vbr",
    params: &[],
};
/// 2.5 : aucun PTS pendant plus de `limit_ms` ms d'arrivée depuis le paquet `since_packet` ;
/// `last_pts` : PTS brut (33 bits) du dernier PES lu.
pub(crate) const PTS_REPETITION: MsgDef = MsgDef {
    id: "tr-pts-repetition",
    params: &["limit_ms", "since_packet", "last_pts"],
};
/// 2.5 : aucun PTS lu depuis la PMT qui déclare le flux (paquet `since_packet`) pendant plus de
/// `limit_ms` ms d'arrivée.
pub(crate) const PTS_ABSENT: MsgDef = MsgDef {
    id: "tr-pts-absent",
    params: &["limit_ms", "since_packet"],
};
/// Information : aucune base de temps (aucune arrivée) ; les intervalles ne sont pas évaluables.
pub(crate) const NO_TIMEBASE: MsgDef = MsgDef {
    id: "tr-no-timebase",
    params: &[],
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
    PAT_INTERVAL,
    PAT_TABLE_ID,
    PAT_SCRAMBLED,
    PMT_INTERVAL,
    PMT_SCRAMBLED,
    PID_MISSING,
    CRC,
    CAT_MISSING,
    CAT_TABLE_ID,
    NO_TIMEBASE,
    PCR_REPETITION,
    PCR_ABSENT,
    PCR_DISCONTINUITY,
    PCR_ACCURACY,
    PCR_ACCURACY_VBR,
    PTS_REPETITION,
    PTS_ABSENT,
];

/// Indicateur de chaque message d'occurrence (les messages d'information n'en ont pas).
const INDICATORS: &[(MsgDef, Indicator)] = &[
    (SYNC_LOSS, Indicator::SyncLoss),
    (SYNC_BYTE, Indicator::SyncByte),
    (SYNC_OFFGRID, Indicator::SyncByte),
    (CC_ERROR, Indicator::Continuity),
    (CC_DUPLICATE, Indicator::Continuity),
    (TRANSPORT_ERROR, Indicator::TransportError),
    (PAT_INTERVAL, Indicator::Pat),
    (PAT_TABLE_ID, Indicator::Pat),
    (PAT_SCRAMBLED, Indicator::Pat),
    (PMT_INTERVAL, Indicator::Pmt),
    (PMT_SCRAMBLED, Indicator::Pmt),
    (PID_MISSING, Indicator::PidMissing),
    (CRC, Indicator::Crc),
    (CAT_MISSING, Indicator::Cat),
    (CAT_TABLE_ID, Indicator::Cat),
    (PCR_REPETITION, Indicator::PcrRepetition),
    (PCR_ABSENT, Indicator::PcrRepetition),
    (PCR_DISCONTINUITY, Indicator::PcrDiscontinuity),
    (PCR_ACCURACY, Indicator::PcrAccuracy),
    (PTS_REPETITION, Indicator::Pts),
    (PTS_ABSENT, Indicator::Pts),
];

/// Indicateur dont le message `id` signale une occurrence ; `None` pour un message
/// d'information ou d'une autre famille.
#[must_use]
pub fn indicator_of(id: &str) -> Option<Indicator> {
    INDICATORS
        .iter()
        .find(|(def, _)| def.id == id)
        .map(|(_, i)| *i)
}

/// Sous-famille d'un indicateur : sa priorité.
fn sub_family(priority: u8) -> &'static str {
    if priority == 1 { "p1" } else { "p2" }
}

/// Message d'une occurrence de `indicator`.
pub(crate) fn occurrence(def: &MsgDef, indicator: Indicator) -> Message {
    debug_assert_eq!(indicator_of(def.id), Some(indicator), "{}", def.id);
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
    fn every_occurrence_message_has_one_indicator() {
        let infos = [
            SYNC_REGAINED,
            PMT_BUDGET,
            PCR_ACCURACY_VBR,
            NO_TIMEBASE,
            FORMAT_UNSUPPORTED,
        ];
        for def in MESSAGES {
            assert_eq!(
                indicator_of(def.id).is_none(),
                infos.contains(def),
                "{}",
                def.id
            );
        }
        assert_eq!(indicator_of("tr-cc-error"), Some(Indicator::Continuity));
        assert_eq!(indicator_of("ts-cc-gap"), None);
    }

    #[test]
    fn catalog_is_complete() {
        let locales = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
        let issues = ma_testkit::check_catalog(MESSAGES, &locales);
        assert!(issues.is_empty(), "{issues:?}");
    }
}
