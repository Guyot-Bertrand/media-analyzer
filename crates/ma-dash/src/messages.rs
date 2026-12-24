//! Messages de la lecture des MPD (identifiants Fluent, jamais de phrase). Famille
//! [`ma_core::Family::Dash`] ; sous-famille de chacun : [`sub_family`].
//!
//! Paramètres texte absents : la valeur `"none"`.

use ma_core::MsgDef;

use crate::sub;

/// Erreur : encodage non pris en charge ([`crate::DashError::Encoding`]).
pub const DASH_ENCODING_UNSUPPORTED: MsgDef = MsgDef {
    id: "dash-encoding-unsupported",
    params: &[],
};
/// Erreur : XML mal formé ([`crate::DashError::Xml`] ; ligne en paramètre de contexte).
pub const DASH_XML_MALFORMED: MsgDef = MsgDef {
    id: "dash-xml-malformed",
    params: &[],
};
/// Erreur : racine autre que `MPD` ([`crate::DashError::NotMpd`]).
pub const DASH_NOT_MPD: MsgDef = MsgDef {
    id: "dash-not-mpd",
    params: &["root"],
};
/// Erreur : `DOCTYPE` refusé ([`crate::DashError::Doctype`]).
pub const DASH_DOCTYPE_REFUSED: MsgDef = MsgDef {
    id: "dash-doctype-refused",
    params: &[],
};
/// Erreur : borne dépassée ([`crate::DashError::TooLarge`]) ; `limit` : `MAX_MPD_BYTES`,
/// `MAX_XML_DEPTH` ou `MAX_XML_ELEMENTS`.
pub const DASH_TOO_LARGE: MsgDef = MsgDef {
    id: "dash-too-large",
    params: &["limit"],
};
/// Information : élément inconnu (espace DASH non modélisé ou espace de noms inconnu), gardé
/// dans `Mpd::elements` et signalé une fois par nom qualifié.
pub const DASH_UNKNOWN_ELEMENT: MsgDef = MsgDef {
    id: "dash-unknown-element",
    params: &["element"],
};
/// Erreur : attribut mal formé, ignoré. `reason` : `syntax`, `calendar` (durée en années ou en
/// mois), `entity` (entité inconnue), `range` (plage d'octets inversée), `missing` (attribut
/// requis absent d'un `S`), `unsafe_id` (`Representation@id` « . », « .. », ou avec « / » ou un
/// blanc : aucun modèle développé), `zero` (`@duration` ou `@timescale` nul).
pub const DASH_MALFORMED_ATTRIBUTE: MsgDef = MsgDef {
    id: "dash-malformed-attribute",
    params: &["attribute", "value", "reason"],
};
/// Information : plus de [`crate::MAX_FINDINGS_PER_MESSAGE`] constats d'un même message.
pub const DASH_FINDINGS_CAPPED: MsgDef = MsgDef {
    id: "dash-findings-capped",
    params: &["message", "omitted"],
};
/// Erreur : deux types d'adressage (`SegmentBase`, `SegmentList`, `SegmentTemplate`) au même
/// niveau ; `level` : `Period`, `AdaptationSet` ou `Representation`.
pub const DASH_SEGMENT_INFO_CONFLICT: MsgDef = MsgDef {
    id: "dash-segment-info-conflict",
    params: &["level"],
};
/// Erreur : modèle d'URL invalide (identifiant inconnu ou format mal formé), aucun segment.
pub const DASH_TEMPLATE_INVALID: MsgDef = MsgDef {
    id: "dash-template-invalid",
    params: &["template"],
};
/// Avertissement : plus de [`crate::MAX_SEGMENTS_PER_REPRESENTATION`] segments, liste bornée.
pub const DASH_SEGMENT_COUNT_CAPPED: MsgDef = MsgDef {
    id: "dash-segment-count-capped",
    params: &["limit"],
};
/// Information : `BaseURL` de remplacement au même niveau, non suivie.
pub const DASH_BASEURL_ALTERNATE: MsgDef = MsgDef {
    id: "dash-baseurl-alternate",
    params: &["url"],
};

/// Tous les messages de la crate (vérifiés contre `locales/{fr,en}/engine.ftl`).
pub const MESSAGES: &[MsgDef] = &[
    DASH_ENCODING_UNSUPPORTED,
    DASH_XML_MALFORMED,
    DASH_NOT_MPD,
    DASH_DOCTYPE_REFUSED,
    DASH_TOO_LARGE,
    DASH_UNKNOWN_ELEMENT,
    DASH_MALFORMED_ATTRIBUTE,
    DASH_FINDINGS_CAPPED,
    DASH_SEGMENT_INFO_CONFLICT,
    DASH_TEMPLATE_INVALID,
    DASH_SEGMENT_COUNT_CAPPED,
    DASH_BASEURL_ALTERNATE,
];

/// Sous-famille de chaque message de [`MESSAGES`] (les contrôles des tâches suivantes y ajoutent
/// les leurs).
const SUB_FAMILIES: &[(&str, &str)] = &[
    ("dash-encoding-unsupported", sub::MPD),
    ("dash-xml-malformed", sub::MPD),
    ("dash-not-mpd", sub::MPD),
    ("dash-doctype-refused", sub::MPD),
    ("dash-too-large", sub::MPD),
    ("dash-unknown-element", sub::MPD),
    ("dash-malformed-attribute", sub::MPD),
    ("dash-findings-capped", sub::MPD),
    ("dash-segment-info-conflict", sub::ADDRESSING),
    ("dash-template-invalid", sub::ADDRESSING),
    ("dash-segment-count-capped", sub::ADDRESSING),
    ("dash-baseurl-alternate", sub::ADDRESSING),
];

/// Sous-famille d'un message de la crate (une de [`sub::ALL`]) ; [`sub::MPD`] pour un message
/// inconnu de la crate.
#[must_use]
pub fn sub_family(def: &MsgDef) -> &'static str {
    SUB_FAMILIES
        .iter()
        .find(|(id, _)| *id == def.id)
        .map_or(sub::MPD, |(_, s)| s)
}
