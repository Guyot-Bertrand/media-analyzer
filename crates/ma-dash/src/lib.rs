//! Lecture sûre et tolérante des MPD MPEG-DASH (ISO/IEC 23009-1) en modèle typé, sans réseau :
//! [`parse`] reçoit les octets du MPD (déjà lus par l'appelant) et son emplacement.
//!
//! - **Sûreté** : `DOCTYPE` refusé ([`DashError::Doctype`]), aucune entité définie par le
//!   document n'est étendue (entités prédéfinies et références numériques seules) ; au plus
//!   [`MAX_MPD_BYTES`] octets, [`MAX_XML_DEPTH`] niveaux et [`MAX_XML_ELEMENTS`] éléments.
//! - **Encodages** : UTF-8 (avec ou sans BOM), UTF-16 LE/BE avec BOM, `ISO-8859-1` déclaré,
//!   décodés à la main avant la lecture ; tout autre encodage est refusé
//!   ([`DashError::Encoding`]).
//! - **Positions** : chaque élément modélisé garde sa ligne de début et de fin et son chemin
//!   ([`ElementPath`]) ; `S` et `SegmentURL` ne gardent que leur ligne (mémoire bornée).
//! - **Tolérance** : préfixes d'espace de noms, commentaires, CDATA et éléments inconnus
//!   n'arrêtent pas la lecture ; un élément inconnu est gardé dans [`Mpd::elements`] et signalé
//!   une fois par nom (`dash-unknown-element`).
//! - **Constats** typés ([`Finding`] : clé Fluent et paramètres, jamais de phrase ; voir
//!   [`messages`]), de famille [`ma_core::Family::Dash`] et d'une sous-famille de [`sub`].

mod addressing;
mod base_url;
mod finding;
mod live;
pub mod messages;
mod model;
mod offline;
mod parse;
mod plain;
mod profile;
mod protection;
mod reps;
mod rules;
mod segment_info;
mod template;
mod time;
mod uris;
mod xml;

pub use addressing::{
    AddressingKind, INVALID_SCHEME, MAX_SEGMENTS_PER_REPRESENTATION, PreparedCounts, ROUNDING_NS,
    SegmentIter, SegmentRef, Segmenter, UriShape, segments,
};
pub use base_url::{
    RepRef, base_url, base_url_findings, base_url_findings_cancellable, resolve_base,
};
pub use finding::{ElementPath, Finding, Pos};
pub use live::{LiveWindow, live_segments, live_window};
pub use model::{
    AdaptationSet, BaseUrl, ContentKind, ContentProtection, Descriptor, Event, EventStream, Mpd,
    MpdType, Period, Representation, Xlink,
};
pub use offline::{OfflineMpd, offline_mpd};
pub use parse::{content_kind, parse, parse_str, parse_str_cancellable};
pub use plain::plain_mpd;
pub use profile::KNOWN_PROFILES;
pub use protection::{drm_system_of_uuid, hex_uuid};
pub use reps::{InfoPlace, RepPlace, mpd_reps};
pub use rules::{
    CheckWork, IOP_RULES, MAX_TIMELINE_WORK, check, check_cancellable, closed_periods,
    duration_mismatch, mixed_profiles,
};
pub use segment_info::{
    ByteRange, MultiCommon, S, SegmentBaseDecl, SegmentInfoDecl, SegmentListDecl,
    SegmentTemplateDecl, SegmentUrl, Timeline, UrlRange,
};
pub use template::{MAX_FORMAT_WIDTH, Template};
pub use time::{DateTime, Nanos, format_datetime, parse_datetime, parse_duration};
pub use uris::{
    MAX_MPD_URIS, MAX_URI_SCOPE_BYTES, MAX_URIS_PER_ELEMENT, MpdUri, mpd_uris,
    mpd_uris_cancellable, path_safe_id, reads_as_file, uri_value,
};
pub use url::Url;
pub use xml::{declare_utf8, decode, is_mpd};

/// Taille maximale d'un MPD, en octets : la valeur de `ma_net::MAX_TEXT_BYTES` (`ma-dash` ne
/// dépend pas de `ma-net` ; l'égalité est vérifiée dans `ma-open`).
pub const MAX_MPD_BYTES: u64 = 16 << 20;
/// Profondeur maximale d'imbrication des éléments.
pub const MAX_XML_DEPTH: u32 = 64;
/// Nombre maximal d'éléments d'un MPD.
pub const MAX_XML_ELEMENTS: u32 = 1_000_000;
/// Octets de chemins d'éléments ([`ElementPath`]) formés au plus pour un MPD ; au-delà,
/// [`DashError::TooLarge`] (`MAX_PATH_BYTES`). Chaque partie de chemin est elle-même bornée (nom
/// local de 64 caractères au plus, `@id` de [`MAX_PARAM_CHARS`] caractères au plus).
pub const MAX_PATH_BYTES: usize = 32 << 20;
/// Constats gardés au plus par message ; les suivants sont comptés dans `dash-findings-capped`.
pub const MAX_FINDINGS_PER_MESSAGE: usize = 1_000;
/// Caractères gardés au plus d'une valeur du MPD citée dans un constat.
pub const MAX_PARAM_CHARS: usize = 120;
/// Octets au plus d'une URL développée depuis un `SegmentTemplate` (16 Kio), vérifiés pendant le
/// développement ([`Template::expand`]) ; au-delà, `dash-template-invalid` au lieu d'une URL.
/// La plupart des serveurs HTTP refusent déjà une ligne de requête de plus de 8 Kio (414) : 16 Kio
/// laisse une marge pour les URL longues mais réelles (jetons signés) et borne le travail et la
/// mémoire de chaque segment calculé.
pub const MAX_URL_BYTES: usize = 16 << 10;
/// Identifiants (`$Number$`, `$RepresentationID$`…) au plus dans un modèle ; au-delà,
/// `dash-template-invalid`.
pub const MAX_TEMPLATE_IDENTIFIERS: usize = 16;
/// Octets au plus d'un `Representation@id` utilisable (chemin, modèle) ; au-delà,
/// `dash-malformed-attribute` (`unsafe_id`).
pub const MAX_REP_ID_BYTES: usize = 256;

/// Sous-familles des messages DASH (noms d'API ; libellés `report-sub-dash-<nom en minuscules>`).
pub mod sub {
    pub const MPD: &str = "Mpd";
    pub const PERIOD: &str = "Period";
    pub const ADDRESSING: &str = "Addressing";
    pub const TIMELINE: &str = "SegmentTimeline";
    pub const PROFILE: &str = "Profile";
    pub const REACHABILITY: &str = "Reachability";
    pub const ALIGNMENT: &str = "Alignment";
    pub const DECLARED: &str = "Declared";
    pub const EVENTS: &str = "Events";
    pub const PROTECTION: &str = "Protection";
    pub const LIVE: &str = "Live";
    /// Toutes, dans l'ordre du rapport.
    pub const ALL: &[&str] = &[
        MPD,
        PERIOD,
        ADDRESSING,
        TIMELINE,
        PROFILE,
        REACHABILITY,
        ALIGNMENT,
        DECLARED,
        EVENTS,
        PROTECTION,
        LIVE,
    ];
}

/// MPD refusé.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DashError {
    /// Encodage autre que UTF-8, UTF-16 avec BOM ou ISO-8859-1, ou octets invalides.
    #[error("encodage du MPD non pris en charge")]
    Encoding,
    /// XML mal formé (ligne de l'erreur, à partir de 1).
    #[error("XML mal formé, ligne {line}")]
    Xml { line: u32 },
    /// Racine autre que `MPD` (nom local de la racine).
    #[error("pas un MPD (racine {root})")]
    NotMpd { root: String },
    /// `DOCTYPE` présent (refusé : entités externes et en cascade).
    #[error("DOCTYPE refusé, ligne {line}")]
    Doctype { line: u32 },
    /// Borne dépassée : `MAX_MPD_BYTES`, `MAX_XML_DEPTH`, `MAX_XML_ELEMENTS` ou `MAX_PATH_BYTES`.
    #[error("MPD trop grand ({limit})")]
    TooLarge { limit: &'static str },
}

impl DashError {
    /// Identifiant Fluent du message correspondant.
    #[must_use]
    pub fn id(&self) -> &'static str {
        self.def().id
    }

    /// Déclaration du message correspondant (paramètres : `root`, `limit`).
    #[must_use]
    pub fn def(&self) -> &'static ma_core::MsgDef {
        match self {
            DashError::Encoding => &messages::DASH_ENCODING_UNSUPPORTED,
            DashError::Xml { .. } => &messages::DASH_XML_MALFORMED,
            DashError::NotMpd { .. } => &messages::DASH_NOT_MPD,
            DashError::Doctype { .. } => &messages::DASH_DOCTYPE_REFUSED,
            DashError::TooLarge { .. } => &messages::DASH_TOO_LARGE,
        }
    }
}
