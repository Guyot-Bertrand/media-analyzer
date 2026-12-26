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
/// mois), `entity` (entité inconnue), `range` (plage d'octets inversée),
/// `overflow` (plage dont la fin ne tient pas dans un entier sur 64 bits), `missing` (attribut
/// requis absent d'un `S`), `unsafe_id` (`Representation@id` « . », « .. », ou avec « / » ou un
/// blanc : aucun modèle développé), `zero` (`@duration` ou `@timescale` nul).
pub const DASH_MALFORMED_ATTRIBUTE: MsgDef = MsgDef {
    id: "dash-malformed-attribute",
    params: &["attribute", "value", "reason"],
};
/// Plus de [`crate::MAX_FINDINGS_PER_MESSAGE`] constats d'un même message : information à la lecture
/// du MPD ; au contrôle de fond, un par Representation, de la gravité la plus haute des messages tus.
pub const DASH_FINDINGS_CAPPED: MsgDef = MsgDef {
    id: "dash-findings-capped",
    params: &["message", "omitted"],
};
/// Information : budget des contrôles de timeline ([`crate::MAX_TIMELINE_WORK`] entrées `S`)
/// épuisé ; `skipped` Representations dont la timeline n'est pas examinée.
pub const DASH_CHECK_BUDGET: MsgDef = MsgDef {
    id: "dash-check-budget",
    params: &["skipped", "limit"],
};
/// Information : URI montrées des Representations (ma-open) au-delà de leur borne totale ;
/// `truncated` URI tronquées, `limit` la borne en octets.
pub const DASH_SHOWN_URIS_TRUNCATED: MsgDef = MsgDef {
    id: "dash-shown-uris-truncated",
    params: &["truncated", "limit"],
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

/// Erreur : attribut requis absent (`MPD@profiles`, `MPD@minBufferTime`, `MPD@mediaPresentationDuration`, `Representation@id`, `Representation@bandwidth`, `EventStream@schemeIdUri`, `InbandEventStream@schemeIdUri`, `S@d`).
pub const DASH_MISSING_ATTRIBUTE: MsgDef = MsgDef {
    id: "dash-missing-attribute",
    params: &["attribute"],
};
/// Information : attribut que l'application ne lit pas et qui change les segments désignés
/// (`SegmentTemplate@endNumber`, `SegmentList@endNumber`, `S@n`, `S@k` : une fois par timeline) ; leur
/// nombre ou leurs numéros peuvent être faux.
pub const DASH_ATTRIBUTE_IGNORED: MsgDef = MsgDef {
    id: "dash-attribute-ignored",
    params: &["attribute"],
};
/// Erreur : `@id` répété (`Period` du MPD, `AdaptationSet` ou `Representation` d'une `Period`).
pub const DASH_DUPLICATE_ID: MsgDef = MsgDef {
    id: "dash-duplicate-id",
    params: &["element", "id"],
};
/// Erreur : Representation sans information de segment ni `BaseURL`.
pub const DASH_NO_SEGMENT_INFO: MsgDef = MsgDef {
    id: "dash-no-segment-info",
    params: &[],
};
/// Avertissement : trou dans une `SegmentTimeline` avant le segment `segment`.
pub const DASH_TIMELINE_GAP: MsgDef = MsgDef {
    id: "dash-timeline-gap",
    params: &["ticks", "ms", "segment"],
};
/// Avertissement : chevauchement dans une `SegmentTimeline` avant le segment `segment`.
pub const DASH_TIMELINE_OVERLAP: MsgDef = MsgDef {
    id: "dash-timeline-overlap",
    params: &["ticks", "ms", "segment"],
};
/// Erreur : `S@r` inférieur à -1, ou -1 suivi d'un `S` sans `@t` ; la timeline s'arrête là.
pub const DASH_TIMELINE_REPEAT_INVALID: MsgDef = MsgDef {
    id: "dash-timeline-repeat-invalid",
    params: &["repeat"],
};
/// Avertissement : segment d'une timeline avant `presentationTimeOffset` (`where` = `before_offset`) ou au-delà de la fin de la Period de plus d'un segment (`after_end`).
pub const DASH_TIMELINE_OUTSIDE_PERIOD: MsgDef = MsgDef {
    id: "dash-timeline-outside-period",
    params: &["segment", "where"],
};
/// Avertissement : segment plus long que `MPD@maxSegmentDuration` (`segment` : numéro, `@startNumber` pour un modèle à `@duration`, dont tous les segments ont cette durée).
pub const DASH_SEGMENT_TOO_LONG: MsgDef = MsgDef {
    id: "dash-segment-too-long",
    params: &["segment"],
};
/// Erreur : Period commençant avant la fin de la précédente.
pub const DASH_PERIOD_OVERLAP: MsgDef = MsgDef {
    id: "dash-period-overlap",
    params: &["ms"],
};
/// Avertissement : trou entre deux Period.
pub const DASH_PERIOD_GAP: MsgDef = MsgDef {
    id: "dash-period-gap",
    params: &["ms"],
};
/// Avertissement : somme des durées des Period différente de `mediaPresentationDuration`.
pub const DASH_PERIOD_SUM_MISMATCH: MsgDef = MsgDef {
    id: "dash-period-sum-mismatch",
    params: &["sum_ms", "total_ms"],
};
/// Avertissement : `Period` sans `AdaptationSet`.
pub const DASH_PERIOD_EMPTY: MsgDef = MsgDef {
    id: "dash-period-empty",
    params: &[],
};
/// Avertissement : règle d'un profil déclaré non suivie (`rule` : `segment_base_index`, `segment_template`).
pub const DASH_PROFILE_VIOLATION: MsgDef = MsgDef {
    id: "dash-profile-violation",
    params: &["profile", "rule"],
};
/// Information : profil non reconnu.
pub const DASH_PROFILE_UNKNOWN: MsgDef = MsgDef {
    id: "dash-profile-unknown",
    params: &["profile"],
};
/// Avertissement : ancien espace de noms `urn:mpeg:DASH:schema:MPD:2011`, accepté (Ruling 9).
pub const DASH_NAMESPACE_LEGACY: MsgDef = MsgDef {
    id: "dash-namespace-legacy",
    params: &["namespace"],
};
/// Avertissement : Representations d'un `AdaptationSet` de familles de codec (`codec`, règle DASH-IF IOP), de types (`content_type`) ou de conteneurs (`container`) différents.
pub const DASH_ADAPTATIONSET_MIXED: MsgDef = MsgDef {
    id: "dash-adaptationset-mixed",
    params: &["what"],
};
/// Information : deux Representations d'un `AdaptationSet` au même `@bandwidth`.
pub const DASH_BANDWIDTH_DUPLICATE: MsgDef = MsgDef {
    id: "dash-bandwidth-duplicate",
    params: &[],
};
/// Information : `xlink:href` non suivi, élément gardé tel que déclaré.
pub const DASH_XLINK_UNRESOLVED: MsgDef = MsgDef {
    id: "dash-xlink-unresolved",
    params: &["href"],
};
/// Avertissement : MPD dynamique (jamais relu) ; durées en millisecondes, `"none"` si absentes.
pub const DASH_LIVE_MPD: MsgDef = MsgDef {
    id: "dash-live-mpd",
    params: &[
        "availability_start",
        "minimum_update_period",
        "time_shift_buffer_depth",
    ],
};
/// Avertissement : protection déclarée (`systems` : UUID séparés par des virgules).
pub const DASH_PROTECTED: MsgDef = MsgDef {
    id: "dash-protected",
    params: &["scheme", "value", "kid", "systems"],
};
/// Avertissement : deux Event de même `@id` aux données ou instants différents.
pub const DASH_EVENT_ID_CONFLICT: MsgDef = MsgDef {
    id: "dash-event-id-conflict",
    params: &["id"],
};
/// Avertissement : Event commençant après la fin de sa Period.
pub const DASH_EVENT_AFTER_PERIOD: MsgDef = MsgDef {
    id: "dash-event-after-period",
    params: &["ms"],
};

/// Information : `InbandEventStream` du schéma `scheme` déclaré pour la Representation analysée, sans
/// aucun `emsg` de ce schéma dans les segments de sa Period, tous lus.
pub const DASH_INBAND_UNUSED: MsgDef = MsgDef {
    id: "dash-inband-unused",
    params: &["scheme"],
};
/// Information : la Representation TS analysée déclare un `InbandEventStream`, mais les `emsg` d'un TS ne
/// sont pas lus : cohérence non contrôlée.
pub const DASH_INBAND_NOT_CHECKED: MsgDef = MsgDef {
    id: "dash-inband-not-checked",
    params: &[],
};
/// Avertissement (DASH-IF IOP) : `count` `emsg` du schéma `scheme` dans la Representation analysée
/// (le 1er dans le segment `segment`, contexte) sans `InbandEventStream` de ce schéma dans la Period.
pub const DASH_EMSG_UNDECLARED: MsgDef = MsgDef {
    id: "dash-emsg-undeclared",
    params: &["scheme", "count"],
};
/// Avertissement (DASH-IF IOP) : segment (autre que le dernier) dont la durée s'écarte de plus de 50 % de `@duration` ; ici la durée déclarée par la timeline (la mesure vient avec les segments).
pub const DASH_SEGMENT_DURATION_DEVIATION: MsgDef = MsgDef {
    id: "dash-segment-duration-deviation",
    params: &["segment", "ms", "declared_ms"],
};
/// Avertissement : somme des durées des segments d'une Representation différente de la durée de sa `Period` de plus d'un segment (`basis` = `total`). D'un direct, dont la fenêtre se raccourcit par le début, une durée plus courte n'est signalée que si la Period est close ([`crate::closed_periods`]) et que son dernier segment finit plus d'un segment avant elle : `basis` = `end`, `ms` = cette fin, depuis le début de la Period.
pub const DASH_REPRESENTATION_DURATION_MISMATCH: MsgDef = MsgDef {
    id: "dash-representation-duration-mismatch",
    params: &["basis", "ms", "period_ms"],
};
/// Avertissement : Representation vidéo d'un `AdaptationSet` de même durée totale que la première mais d'un autre nombre de segments (`reference` : celui de la première).
pub const DASH_SEGMENT_COUNT_MISMATCH: MsgDef = MsgDef {
    id: "dash-segment-count-mismatch",
    params: &["count", "reference"],
};
/// Avertissement (DASH-IF IOP) : `@bitstreamSwitching=true` sur des Representations de profils de codec différents (AVC : `profile_idc` ; HEVC : profil général), inits incompatibles.
pub const DASH_BITSTREAM_SWITCHING_INCOMPATIBLE: MsgDef = MsgDef {
    id: "dash-bitstream-switching-incompatible",
    params: &["codecs"],
};
/// Erreur : index `sidx` d'une Representation `SegmentBase` illisible ; la Representation garde
/// sa ligne, sans segment. `range` : `@indexRange` (`start-end`), `none` sans lui ; `reason` :
/// `not_sidx` (`@indexRange` ne tombe pas sur une boîte `sidx` entière), `not_found` (aucun
/// `sidx` de premier niveau dans la fenêtre lue après l'init), `malformed` (références
/// incohérentes : taille, débordement, `reference_count`, `sidx` fils hors de sa
/// référence ou du fichier), `timescale` (`sidx` fils d'un autre `timescale`), `empty` (aucune
/// référence), `too_deep`, `too_large`, `too_many_segments` (borne `limit` dépassée :
/// nom de la constante) ; `limit` : `none` hors des bornes.
pub const DASH_INDEX_RANGE_INVALID: MsgDef = MsgDef {
    id: "dash-index-range-invalid",
    params: &["range", "reason", "limit"],
};
/// Avertissement : `count` `sidx` fils sans aucune référence parmi d'autres qui en ont : leur
/// durée n'a pas de segment (trou dans la table).
pub const DASH_SIDX_EMPTY_CHILD: MsgDef = MsgDef {
    id: "dash-sidx-empty-child",
    params: &["count"],
};
/// Information : `count` segments du `sidx` laissés de côté, hors de la Period de rang `period`
/// (à partir de 0), dont le fichier sert aussi à d'autres instants.
pub const DASH_SIDX_OUTSIDE_PERIOD: MsgDef = MsgDef {
    id: "dash-sidx-outside-period",
    params: &["count", "period"],
};
/// Information : `count` segments du `sidx` dépassent une limite de la Period de rang `period` (à
/// partir de 0) de plus d'une milliseconde ; ils y sont gardés entiers, et aussi dans une Period
/// voisine s'il y en a une qui les recouvre.
pub const DASH_SIDX_STRADDLES_PERIOD: MsgDef = MsgDef {
    id: "dash-sidx-straddles-period",
    params: &["count", "period"],
};
/// Erreur : l'ouverture d'une Representation demande d'examiner `count` références de `sidx`,
/// toutes Period comprises, au-delà de `limit` : aucune table.
pub const DASH_SIDX_REFERENCES_TOO_MANY: MsgDef = MsgDef {
    id: "dash-sidx-references-too-many",
    params: &["count", "limit"],
};
/// Information : la Period de rang `period` (à partir de 0) n'a aucun segment pour la
/// Representation analysée.
pub const DASH_PERIOD_NO_SEGMENT: MsgDef = MsgDef {
    id: "dash-period-no-segment",
    params: &["period"],
};
/// Erreur : fichier d'une Representation `SegmentBase` dont l'index n'a pas pu être lu. `error`,
/// `status` : comme `ott-segment-lost`.
pub const DASH_INDEX_UNREACHABLE: MsgDef = MsgDef {
    id: "dash-index-unreachable",
    params: &["error", "status", "uri"],
};
/// Information : aucune Representation analysable de la Period de rang `period` (à partir de 0)
/// ne prolonge celle qui est analysée, qui s'arrête à la fin de la Period précédente.
pub const DASH_PERIOD_NO_MATCH: MsgDef = MsgDef {
    id: "dash-period-no-match",
    params: &["period"],
};
/// Erreur : les URL des segments d'une Representation dépassent en tout `limit` octets : aucune
/// table.
pub const DASH_SEGMENT_URIS_TOO_LARGE: MsgDef = MsgDef {
    id: "dash-segment-uris-too-large",
    params: &["limit"],
};
/// Information : fenêtre de numéros d'un direct (modèle à `@duration`, ou à timeline sans fin), calculée à l'heure `now`.
pub const DASH_LIVE_WINDOW: MsgDef = MsgDef {
    id: "dash-live-window",
    params: &["now", "first", "last"],
};
/// Information : aucun segment dans la fenêtre d'un direct (mêmes modèles) à l'heure `now`. `reason` :
/// `none` (Period pas commencée, déjà sortie de la fenêtre, ou horloge décalée), `undated`
/// (`availabilityStartTime` absent : fenêtre incalculable).
pub const DASH_LIVE_WINDOW_EMPTY: MsgDef = MsgDef {
    id: "dash-live-window-empty",
    params: &["now", "reason"],
};

/// Avertissement : élément modélisé trouvé à un niveau qui ne le lit pas (ex. `ContentProtection` d'une `Period`), ignoré (Ruling 12).
pub const DASH_ELEMENT_MISPLACED: MsgDef = MsgDef {
    id: "dash-element-misplaced",
    params: &["element", "parent"],
};
/// Information : `EssentialProperty` déclaré (non lu) ; un client qui ne comprend pas son schéma doit ignorer l'élément qui le porte.
pub const DASH_ESSENTIAL_PROPERTY: MsgDef = MsgDef {
    id: "dash-essential-property",
    params: &["scheme", "value"],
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
    DASH_CHECK_BUDGET,
    DASH_SHOWN_URIS_TRUNCATED,
    DASH_SEGMENT_INFO_CONFLICT,
    DASH_TEMPLATE_INVALID,
    DASH_SEGMENT_COUNT_CAPPED,
    DASH_BASEURL_ALTERNATE,
    DASH_MISSING_ATTRIBUTE,
    DASH_ATTRIBUTE_IGNORED,
    DASH_DUPLICATE_ID,
    DASH_NO_SEGMENT_INFO,
    DASH_TIMELINE_GAP,
    DASH_TIMELINE_OVERLAP,
    DASH_TIMELINE_REPEAT_INVALID,
    DASH_TIMELINE_OUTSIDE_PERIOD,
    DASH_SEGMENT_TOO_LONG,
    DASH_PERIOD_OVERLAP,
    DASH_PERIOD_GAP,
    DASH_PERIOD_SUM_MISMATCH,
    DASH_PERIOD_EMPTY,
    DASH_PROFILE_VIOLATION,
    DASH_PROFILE_UNKNOWN,
    DASH_NAMESPACE_LEGACY,
    DASH_ADAPTATIONSET_MIXED,
    DASH_BANDWIDTH_DUPLICATE,
    DASH_XLINK_UNRESOLVED,
    DASH_LIVE_MPD,
    DASH_PROTECTED,
    DASH_EVENT_ID_CONFLICT,
    DASH_EVENT_AFTER_PERIOD,
    DASH_INBAND_UNUSED,
    DASH_INBAND_NOT_CHECKED,
    DASH_EMSG_UNDECLARED,
    DASH_SEGMENT_DURATION_DEVIATION,
    DASH_REPRESENTATION_DURATION_MISMATCH,
    DASH_SEGMENT_COUNT_MISMATCH,
    DASH_BITSTREAM_SWITCHING_INCOMPATIBLE,
    DASH_LIVE_WINDOW,
    DASH_LIVE_WINDOW_EMPTY,
    DASH_INDEX_RANGE_INVALID,
    DASH_SIDX_EMPTY_CHILD,
    DASH_SIDX_OUTSIDE_PERIOD,
    DASH_SIDX_STRADDLES_PERIOD,
    DASH_SIDX_REFERENCES_TOO_MANY,
    DASH_PERIOD_NO_SEGMENT,
    DASH_INDEX_UNREACHABLE,
    DASH_PERIOD_NO_MATCH,
    DASH_SEGMENT_URIS_TOO_LARGE,
    DASH_ELEMENT_MISPLACED,
    DASH_ESSENTIAL_PROPERTY,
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
    ("dash-check-budget", sub::MPD),
    ("dash-shown-uris-truncated", sub::MPD),
    ("dash-segment-info-conflict", sub::ADDRESSING),
    ("dash-template-invalid", sub::ADDRESSING),
    ("dash-segment-count-capped", sub::ADDRESSING),
    ("dash-baseurl-alternate", sub::ADDRESSING),
    ("dash-missing-attribute", sub::MPD),
    ("dash-attribute-ignored", sub::ADDRESSING),
    ("dash-duplicate-id", sub::MPD),
    ("dash-no-segment-info", sub::ADDRESSING),
    ("dash-timeline-gap", sub::TIMELINE),
    ("dash-timeline-overlap", sub::TIMELINE),
    ("dash-timeline-repeat-invalid", sub::TIMELINE),
    ("dash-timeline-outside-period", sub::TIMELINE),
    ("dash-segment-too-long", sub::ADDRESSING),
    ("dash-period-overlap", sub::PERIOD),
    ("dash-period-gap", sub::PERIOD),
    ("dash-period-sum-mismatch", sub::PERIOD),
    ("dash-period-empty", sub::PERIOD),
    ("dash-profile-violation", sub::PROFILE),
    ("dash-profile-unknown", sub::PROFILE),
    ("dash-namespace-legacy", sub::PROFILE),
    ("dash-adaptationset-mixed", sub::DECLARED),
    ("dash-bandwidth-duplicate", sub::DECLARED),
    ("dash-xlink-unresolved", sub::MPD),
    ("dash-live-mpd", sub::LIVE),
    ("dash-protected", sub::PROTECTION),
    ("dash-event-id-conflict", sub::EVENTS),
    ("dash-event-after-period", sub::EVENTS),
    ("dash-inband-unused", sub::EVENTS),
    ("dash-inband-not-checked", sub::EVENTS),
    ("dash-emsg-undeclared", sub::EVENTS),
    ("dash-segment-duration-deviation", sub::ADDRESSING),
    ("dash-representation-duration-mismatch", sub::ADDRESSING),
    ("dash-segment-count-mismatch", sub::ADDRESSING),
    ("dash-bitstream-switching-incompatible", sub::DECLARED),
    ("dash-live-window", sub::LIVE),
    ("dash-live-window-empty", sub::LIVE),
    ("dash-index-range-invalid", sub::ADDRESSING),
    ("dash-sidx-empty-child", sub::ADDRESSING),
    ("dash-sidx-outside-period", sub::ADDRESSING),
    ("dash-sidx-straddles-period", sub::ADDRESSING),
    ("dash-sidx-references-too-many", sub::ADDRESSING),
    ("dash-period-no-segment", sub::PERIOD),
    ("dash-index-unreachable", sub::REACHABILITY),
    ("dash-period-no-match", sub::PERIOD),
    ("dash-segment-uris-too-large", sub::ADDRESSING),
    ("dash-element-misplaced", sub::MPD),
    ("dash-essential-property", sub::DECLARED),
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
