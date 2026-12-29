//! Messages émis par la couche paquets (identifiants Fluent, jamais de phrase).

use ma_core::MsgDef;

/// Octets parasites ignorés avant de retrouver la synchronisation.
pub(crate) const RESYNC: MsgDef = MsgDef {
    id: "ts-resync",
    params: &["skipped"],
};
/// Dernier paquet incomplet en fin de données.
pub(crate) const TRUNCATED_PACKET: MsgDef = MsgDef {
    id: "ts-truncated-packet",
    params: &["bytes"],
};
/// Longueur du champ d'adaptation supérieure à la place disponible (paquet ignoré).
pub(crate) const ADAPTATION_LENGTH: MsgDef = MsgDef {
    id: "ts-adaptation-length",
    params: &["length"],
};

/// Section PSI/SI abandonnée avant sa fin (rupture de compteur, nouveau début de section).
pub(crate) const PSI_INCOMPLETE: MsgDef = MsgDef {
    id: "ts-psi-incomplete",
    params: &["bytes"],
};
/// Section dont le CRC-32 est faux (ignorée).
pub(crate) const PSI_CRC: MsgDef = MsgDef {
    id: "ts-psi-crc",
    params: &["table_id"],
};
/// PMT d'un programme remplacée par un contenu différent (nouvelle version).
pub(crate) const PMT_CHANGED: MsgDef = MsgDef {
    id: "ts-pmt-changed",
    params: &["program", "version"],
};
/// `section_length` supérieure à la limite de la table : section abandonnée.
pub(crate) const PSI_TOO_LONG: MsgDef = MsgDef {
    id: "ts-psi-too-long",
    params: &["length"],
};
/// Section dont la structure est invalide (en-tête ou contenu de table).
pub(crate) const PSI_INVALID: MsgDef = MsgDef {
    id: "ts-psi-invalid",
    params: &["table_id"],
};
/// `pointer_field` au-delà de la charge utile du paquet (`available` octets après lui) : la
/// section en cours et le début de la suivante sont perdus.
pub(crate) const PSI_POINTER: MsgDef = MsgDef {
    id: "ts-psi-pointer",
    params: &["pointer", "available"],
};
/// Table en plusieurs sections (PAT, SDT « actual ») dont une section déjà reçue revient sans
/// que `section` (la 1re manquante, sur `0..=last`) soit arrivée : la table n'est pas appliquée.
/// Une fois par version.
pub(crate) const PSI_SECTION_MISSING: MsgDef = MsgDef {
    id: "ts-psi-section-missing",
    params: &["table_id", "section", "last"],
};

/// Rupture du compteur de continuité d'un PID : paquets perdus ou dupliqués plus d'une fois.
pub(crate) const CC_GAP: MsgDef = MsgDef {
    id: "ts-cc-gap",
    params: &["pid", "expected", "got"],
};
/// Paquets brouillés (`transport_scrambling_control` non nul) : charge ignorée, une fois par PID.
pub const SCRAMBLED: MsgDef = MsgDef {
    id: "ts-scrambled",
    params: &["pid"],
};
/// En-tête PES invalide ou abandonné : le PES est ignoré jusqu'au prochain début de PES.
pub(crate) const PES_INVALID: MsgDef = MsgDef {
    id: "ts-pes-invalid",
    params: &["pid"],
};

/// AU vidéo sans PTS (aucun début de PES ne lui en donne) : PTS estimé.
pub(crate) const AU_NO_PTS: MsgDef = MsgDef {
    id: "ts-au-no-pts",
    params: &["pid"],
};
/// AU vidéo plus grande que `MAX_AU_BYTES` : ignorée, absente de l'index.
pub(crate) const AU_TOO_LARGE: MsgDef = MsgDef {
    id: "ts-au-too-large",
    params: &["pid", "size"],
};
/// AU vidéo dont la position ou le PES n'a pas pu être retrouvé (frontière vide, octets ou PES
/// déjà oubliés) : ignorée, absente de l'index.
pub(crate) const AU_UNRESOLVED: MsgDef = MsgDef {
    id: "ts-au-unresolved",
    params: &["pid"],
};

/// Image dont le PES est reçu et le début de tranche perdu : gardée dans l'index, sans type.
/// `bytes` : ce qui en est reçu ; `packets` : paquets perdus, au moins ; 0, nombre inconnu.
pub(crate) const PICTURE_START_LOST: MsgDef = MsgDef {
    id: "ts-picture-start-lost",
    params: &["pid", "bytes", "packets"],
};

/// La vidéo commence dans une image : `bytes` octets de celle-ci, dans `packets` paquets, avant le premier
/// début de PES. `why` : `capture_start` ; `before_pmt` si son début est arrivé avant la PMT ; `pes_start` si
/// quelque chose a pu être perdu ou n'a pas pu être lu avant eux.
pub(crate) const CAPTURE_STARTS_MID_PICTURE: MsgDef = MsgDef {
    id: "ts-capture-starts-mid-picture",
    params: &["pid", "bytes", "packets", "why"],
};
/// `pictures` débuts de PES d'une vidéo (autant que d'images à un PES par image), et `packets` paquets, reçus
/// avant la PMT qui la déclare : ils ne sont pas dans l'index.
pub(crate) const PICTURES_BEFORE_PMT: MsgDef = MsgDef {
    id: "ts-pictures-before-pmt",
    params: &["pid", "pictures", "packets"],
};

/// `count` images perdues d'affilée, dont le début n'a pas été reçu : une entrée chacune, au PTS déduit.
pub(crate) const PICTURE_MISSING: MsgDef = MsgDef {
    id: "ts-picture-missing",
    params: &["pid", "count"],
};
/// Environ `count` images perdues (plus de 10 s) : une seule entrée, numéros suivants approchés.
pub(crate) const PICTURE_MISSING_ABOUT: MsgDef = MsgDef {
    id: "ts-picture-missing-about",
    params: &["pid", "count"],
};
/// Images perdues en nombre inconnu : une seule entrée, numéros suivants approchés. `why` :
/// `clock_break`, `variable_rate`, `unequal_durations` ou `several_losses`.
pub(crate) const PICTURE_MISSING_UNKNOWN: MsgDef = MsgDef {
    id: "ts-picture-missing-unknown",
    params: &["pid", "why"],
};

/// Discontinuité de PTS (recul d'un RAP ou `discontinuity_indicator` du PCR) : nouveau
/// segment de présentation.
pub(crate) const PTS_DISCONTINUITY: MsgDef = MsgDef {
    id: "ts-pts-discontinuity",
    params: &["pid"],
};
/// Trop d'images en attente de publication (pas de RAP, point de reprise jamais résolu) :
/// publication forcée de `count` images.
pub(crate) const FORCED_PUBLISH: MsgDef = MsgDef {
    id: "ts-index-forced-publish",
    params: &["pid", "count"],
};

/// Octets d'une piste audio qui n'appartiennent à aucune trame (resynchronisation du découpeur).
pub(crate) const AUDIO_RESYNC: MsgDef = MsgDef {
    id: "ts-audio-resync",
    params: &["pid", "skipped"],
};

/// Plus de `max` événements (ID3, SCTE-35) dans le fichier : les suivants ne sont pas relevés.
pub(crate) const EVENTS_CAPPED: MsgDef = MsgDef {
    id: "ts-events-capped",
    params: &["max"],
};

/// Tous les messages de la crate (vérifiés contre `locales/{fr,en}/engine.ftl`).
pub const MESSAGES: &[MsgDef] = &[
    RESYNC,
    TRUNCATED_PACKET,
    ADAPTATION_LENGTH,
    PSI_INCOMPLETE,
    PSI_CRC,
    PMT_CHANGED,
    PSI_TOO_LONG,
    PSI_INVALID,
    PSI_POINTER,
    PSI_SECTION_MISSING,
    CC_GAP,
    SCRAMBLED,
    PES_INVALID,
    AU_NO_PTS,
    AU_TOO_LARGE,
    AU_UNRESOLVED,
    PICTURE_START_LOST,
    CAPTURE_STARTS_MID_PICTURE,
    PICTURES_BEFORE_PMT,
    PICTURE_MISSING,
    PICTURE_MISSING_ABOUT,
    PICTURE_MISSING_UNKNOWN,
    PTS_DISCONTINUITY,
    FORCED_PUBLISH,
    AUDIO_RESYNC,
    EVENTS_CAPPED,
];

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

    /// Chaque message défini dans ce fichier est dans [`MESSAGES`], une fois : absent, il échapperait au
    /// contrôle du catalogue.
    #[test]
    fn every_definition_is_listed_once() {
        let defined: Vec<&str> = include_str!("messages.rs")
            .lines()
            .filter_map(|l| l.strip_prefix("    id: \"")?.strip_suffix("\","))
            .collect();
        assert!(defined.len() > 20, "{defined:?}");
        let wrong: Vec<&str> = defined
            .iter()
            .copied()
            .filter(|id| MESSAGES.iter().filter(|m| m.id == *id).count() != 1)
            .collect();
        assert_eq!(wrong, Vec::<&str>::new());
        assert_eq!(defined.len(), MESSAGES.len());
    }
}
