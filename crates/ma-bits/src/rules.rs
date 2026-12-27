//! Règles communes aux trois normes et interprétations partagées.
//!
//! Chaque règle a un message de paramètres `clause` (section de la norme) et `value` (valeur
//! lue). Les clauses citent H.264 (édition 2021) et H.265 ; MPEG-2 n'a pas d'octets
//! d'émulation ni d'Exp-Golomb, mais partage la troncature et l'arrêt de lecture.
//!
//! Interprétations : [`RATIO`] (« num:den ») pour un rapport d'aspect (SAR, DAR,
//! `aspect_ratio_idc`, `aspect_ratio_information`) ; [`RATE`] (« num/den ») pour une fréquence
//! d'images ou de champs (`frame_rate_code`, `time_scale`/`num_units_in_tick`).

use crate::syntax::Rule;
use ma_core::{MsgDef, Severity};

const CV: &[&str] = &["clause", "value"];

const TRUNCATED_DEF: MsgDef = MsgDef {
    id: "syn-unit-truncated",
    params: CV,
};
const EXP_GOLOMB_DEF: MsgDef = MsgDef {
    id: "syn-exp-golomb-too-long",
    params: CV,
};
const UNREADABLE_DEF: MsgDef = MsgDef {
    id: "syn-unreadable-beyond",
    params: CV,
};
const TRAILING_DEF: MsgDef = MsgDef {
    id: "syn-trailing-bits",
    params: CV,
};
const UNIT_TOO_LONG_DEF: MsgDef = MsgDef {
    id: "syn-unit-too-long",
    params: CV,
};
const NOT_INTERPRETABLE_DEF: MsgDef = MsgDef {
    id: "syn-not-interpretable",
    params: CV,
};

/// Unité plus courte que sa syntaxe : `value` = nombre de bits demandés.
pub static TRUNCATED: Rule = Rule {
    def: TRUNCATED_DEF,
    clause: "H.264 §7.2, H.265 §7.2",
    severity: Severity::Error,
};

/// Code Exp-Golomb de plus de 31 zéros de tête : `value` = 32 (au moins 32 zéros).
pub static EXP_GOLOMB: Rule = Rule {
    def: EXP_GOLOMB_DEF,
    clause: "H.264 §9.1, H.265 §9.2",
    severity: Severity::Error,
};

/// Étiquette des groupes que traverse un arrêt de lecture (`Syntax::stop`) ; la faute
/// poussée est celle de la règle qui a arrêté la lecture.
pub static UNREADABLE: Rule = Rule {
    def: UNREADABLE_DEF,
    clause: "H.264 §7.4, H.265 §7.4",
    severity: Severity::Error,
};

/// `rbsp_trailing_bits` faux : bit d'arrêt nul, bit d'alignement non nul, ou octets après ;
/// octets dans un RBSP vide (fin de séquence, de flux : `Syntax::empty_rbsp`).
pub static TRAILING: Rule = Rule {
    def: TRAILING_DEF,
    clause: "H.264 §7.3.2.11, H.265 §7.3.2.11",
    severity: Severity::Error,
};

/// Unité qui atteint la borne de lecture de l'indexeur : lue jusqu'à la borne, comme coupée ;
/// `value` = taille réelle en octets.
pub static UNIT_TOO_LONG: Rule = Rule {
    def: UNIT_TOO_LONG_DEF,
    clause: "H.264 §7.3.2, H.265 §7.3.2",
    severity: Severity::Warning,
};

/// Tranche non interprétable (jeu de paramètres absent ou illisible) : `value` = identifiant
/// du jeu.
pub static NOT_INTERPRETABLE: Rule = Rule {
    def: NOT_INTERPRETABLE_DEF,
    clause: "H.264 §7.4.1.2.1, H.265 §7.4.2.4.2",
    severity: Severity::Warning,
};

/// Messages des règles communes (vérifiés contre `locales/{fr,en}/engine.ftl`).
pub const MESSAGES: &[MsgDef] = &[
    TRUNCATED_DEF,
    EXP_GOLOMB_DEF,
    UNREADABLE_DEF,
    TRAILING_DEF,
    UNIT_TOO_LONG_DEF,
    NOT_INTERPRETABLE_DEF,
];

/// Niveau « major.minor » (`Interp::Msg`).
pub const LEVEL: MsgDef = MsgDef {
    id: "syn-level",
    params: &["major", "minor"],
};

/// Rapport d'aspect « num:den » (`Interp::Msg`) : rapport d'échantillon (SAR), d'affichage
/// (DAR). Pour une fréquence, voir [`RATE`].
pub const RATIO: MsgDef = MsgDef {
    id: "syn-ratio",
    params: &["num", "den"],
};

/// Fréquence « num/den » (`Interp::Msg`) : fréquence d'images ou de champs (24000/1001).
/// Pour un rapport d'aspect, voir [`RATIO`].
pub const RATE: MsgDef = MsgDef {
    id: "syn-rate",
    params: &["num", "den"],
};

/// Valeur réservée (`Interp::Msg`).
pub const RESERVED: MsgDef = MsgDef {
    id: "syn-reserved",
    params: &[],
};

/// Valeur non spécifiée (`Interp::Msg`).
pub const UNSPECIFIED: MsgDef = MsgDef {
    id: "syn-unspecified",
    params: &[],
};

/// Unité que la norme laisse non spécifiée, employée par Dolby Vision pour ses métadonnées
/// dynamiques (RPU) : HEVC 62, H.264 28 (`Interp::Msg`).
pub const DOVI_RPU: MsgDef = MsgDef {
    id: "syn-dovi-rpu",
    params: &[],
};

/// Unité que la norme laisse non spécifiée, employée par Dolby Vision pour sa couche
/// d'amélioration : HEVC 63 (`Interp::Msg`).
pub const DOVI_EL: MsgDef = MsgDef {
    id: "syn-dovi-el",
    params: &[],
};

/// Fournisseur T.35 inconnu (`Interp::Msg`) ; son code est la valeur du champ.
pub const T35_UNKNOWN_PROVIDER: MsgDef = MsgDef {
    id: "syn-t35-unknown-provider",
    params: &[],
};

/// Interprétations communes (vérifiées contre `locales/{fr,en}/engine.ftl`).
pub const LABELS: &[MsgDef] = &[
    LEVEL,
    RATIO,
    RATE,
    RESERVED,
    UNSPECIFIED,
    DOVI_RPU,
    DOVI_EL,
    T35_UNKNOWN_PROVIDER,
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn catalog_is_complete() {
        let locales = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
        let mut defs = MESSAGES.to_vec();
        defs.extend_from_slice(LABELS);
        let issues = ma_testkit::check_catalog(&defs, &locales);
        assert!(issues.is_empty(), "{issues:?}");
        for d in MESSAGES {
            assert_eq!(d.params, ["clause", "value"], "{}", d.id);
        }
        assert_eq!(MESSAGES.len(), 6);
        assert_eq!(LABELS.len(), 8);
        assert!(LABELS.contains(&RATE));
    }
}
