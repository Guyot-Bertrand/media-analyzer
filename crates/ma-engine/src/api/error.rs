//! Erreurs de l'API.

use ma_io::NotCopied;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{JobId, MsgRef, NetErrorName, NetFailure, ParamValue, SessionId};
use crate::messages;

/// Genre d'erreur d'entrée/sortie.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum IoKind {
    Truncated,
    Modified,
    Discarded,
    NotFound,
    AccessDenied,
    Other,
    /// Le chemin désigne un dossier là où un fichier est attendu (toute entrée/sortie du
    /// moteur : export du rapport, ouverture d'un média, écriture des réglages).
    IsDirectory,
    /// Le fichier à écrire est le contenu ouvert, désigné par le même chemin, un autre chemin, un lien
    /// symbolique ou un lien dur : l'export est refusé, rien n'est écrit.
    OpenedMedia,
}

impl IoKind {
    /// Nom du genre, celui du JSON (« `access_denied` »).
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Truncated => "truncated",
            Self::Modified => "modified",
            Self::Discarded => "discarded",
            Self::NotFound => "not_found",
            Self::AccessDenied => "access_denied",
            Self::Other => "other",
            Self::IsDirectory => "is_directory",
            Self::OpenedMedia => "opened_media",
        }
    }
}

/// Raison pour laquelle une donnée n'est pas encore disponible.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum NotReadyReason {
    Opening,
    NotPublished,
    NotCommitted,
    IndexIncomplete,
    /// Tâche différée pas encore finie.
    JobRunning,
    /// Octets d'une AU pas chargés : `syntax_bytes` ne rend que ceux qu'une réponse de
    /// `syntax_frame` a lus (l'image et les AU qui portent ses jeux en vigueur), gardés pour
    /// quelques images.
    AuNotLoaded,
}

/// Raison d'un `ApiError::Unsupported` : ce que le fichier n'a pas pour l'opération demandée.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum UnsupportedReason {
    /// Ouverture : fichier vide.
    EmptyFile,
    /// Ouverture : format non reconnu.
    Unrecognized,
    /// Ouverture : aucune piste vidéo.
    NoVideo,
    /// Analyse de transport (TR 101 290, débits) demandée sur un fichier sans transport (ES
    /// brut).
    NoTransport,
    /// Alignement d'une vidéo qu'aucun programme ne déclare. Depuis M8-0, toute vidéo d'un
    /// programme est alignée dans son propre repère.
    NotReferenceVideo,
    /// Ajout v1 (M7) : image d'une vidéo secondaire sans image de même PTS dans la vidéo de
    /// référence du programme. Plus jamais rendue depuis M8-0 (alignement dans le repère de
    /// chaque vidéo) ; gardée pour le contrat.
    NoReferenceFrame,
    /// Codec ou profil que le décodeur ne prend pas en charge.
    Codec,
    /// Arbres syntaxiques ou contrôle de syntaxe demandés sur un format qui n'en a pas.
    NoSyntax,
    /// Ouverture : chemin qui n'est pas de l'UTF-8 (il ne passerait pas le contrat sans perte).
    PathNotUtf8,
    /// Ajout v1 (M8a) : requête OTT (segments, variantes, manifeste) sur un contenu qui n'est
    /// pas un manifeste, ou sans variante ouverte pour les requêtes de la table des segments.
    NotOtt,
    /// Ajout v1 (M8a) : image demandée sur une variante chiffrée (SAMPLE-AES) : indexée et
    /// navigable, jamais décodée.
    Encrypted,
    /// Ajout v1 (M8b) : requête MP4 (boîtes, résumé) sur un contenu qui n'est pas ISO BMFF.
    NotMp4,
    /// Ajout v1 (M8b) : segment d'initialisation désigné pour un contenu qui n'est pas un
    /// fragment seul.
    NotFragment,
    /// Ajout v1 (M8d) : variante, rendu ou Representation absent de la copie locale ouverte : pas
    /// choisi à la copie, ou aucun de ses fichiers reçu.
    NotCopied,
}

/// Raison d'un `ApiError::NotDecodable`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum NotDecodableReason {
    /// L'image précède le premier point d'accès aléatoire.
    BeforeFirstRap,
    /// Image de tête du premier point d'accès : elle dépend d'images absentes.
    LeadingOfFirstRap,
    /// Elle dépend d'images remplacées par un raccordement (lien rompu).
    BrokenLink,
    /// Numéro d'image hors du fichier.
    OutOfRange,
    /// Le début de l'image n'a pas été lu (perdu, ou reçu avant la PMT) : le reste ne se décode pas.
    StartLost,
    /// Le décodeur ne rend pas l'image, elle-même entière, qui peut dépendre d'une image perdue ou abîmée
    /// (`missing`) : dépendance possible, pas démontrée.
    MissingReference,
    /// Comme `MissingReference`, mais ce qui manque est dans un segment absent (HLS, DASH) : aucune image à nommer.
    AbsentSegment,
}

/// Paramètre refusé d'un `ApiError::InvalidRequest` (ensemble fermé : union de chaînes en
/// TypeScript).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum RequestField {
    /// Nombre d'images demandé (fenêtre de la liste des images).
    Count,
    /// Liste des genres d'analyse vide.
    Kinds,
    /// Taille de page.
    Limit,
    /// Liste des vignettes (`pres_idx` de `request_thumbnails`) trop longue.
    PresIdx,
    /// Partie d'image vide ou hors de l'image.
    Region,
    /// Ticket inconnu ou oublié.
    Ticket,
    /// Réglages TR 101 290 refusés.
    Tr101290,
    /// Largeur de sortie nulle.
    OutWidth,
    /// Hauteur de sortie nulle.
    OutHeight,
    /// Chemin d'export qui n'est pas absolu ; ajout M8b : chemin de boîtes qui ne mène à
    /// aucune boîte, chemin ou URL d'un segment d'initialisation illisible.
    Path,
    /// Ajout v1 (M8a) : URL illisible, ou d'un schéma autre que `http`, `https`, `file`.
    Url,
    /// Ajout v1 (M8a) : variante absente du manifeste.
    Variant,
    /// Ajout v1 (M8a) : rendu absent du manifeste.
    Rendition,
    /// Ajout v1 (M8a) : segment absent de la table ; ajout M8b : portée de boîtes absente
    /// (segment, fragment ou segment d'initialisation).
    Segment,
    /// Ajout v1 (M8a) : nombre de cases nul ou trop grand (`ott_marks`).
    Buckets,
    /// Ajout v1 (M8a) : playlist absente ou non lue (`manifest_text`).
    Playlist,
    /// Ajout v1 (M8b) : page d'octets trop longue (`box_bytes`).
    Len,
    /// Ajout v1 (M8c) : téléchargement inconnu (`download_info`, `download_cancel`).
    Download,
    /// Ajout v1 (M8d) : copie DASH demandée en même temps qu'une copie HLS (`download_start`).
    Dash,
    /// Ajout v1 (M8e) : séquence inconnue de la vidéo (`video_sheet`).
    Sequence,
    /// Ajout v1 (M8f) : piste audio qui n'est pas du programme de la vidéo (`timing_series`).
    Audio,
    /// Ajout v1 (M8f) : liste de courbes vide ou trop longue (`timing_series`).
    Curves,
    /// Ajout v1 (M8f) : nombre de points nul ou trop grand (`timing_series`).
    Points,
    /// Ajout v1 (M8f) : fenêtre qui finit avant de commencer (`timing_series`).
    To,
    /// Ajout v1 (M8g) : date qui n'est pas un jour « AAAA-MM-JJ » (`download_plan`, `download_plan_dash`).
    Date,
    /// Ajout v1 (M8g) : nom de dossier de copie que l'application n'a pas pu annoncer (`download_start`).
    Folder,
}

impl RequestField {
    /// Nom du paramètre, celui du JSON (« `out_width` »).
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Count => "count",
            Self::Kinds => "kinds",
            Self::Limit => "limit",
            Self::PresIdx => "pres_idx",
            Self::Region => "region",
            Self::Ticket => "ticket",
            Self::Tr101290 => "tr101290",
            Self::OutWidth => "out_width",
            Self::OutHeight => "out_height",
            Self::Path => "path",
            Self::Url => "url",
            Self::Variant => "variant",
            Self::Rendition => "rendition",
            Self::Segment => "segment",
            Self::Buckets => "buckets",
            Self::Playlist => "playlist",
            Self::Len => "len",
            Self::Download => "download",
            Self::Dash => "dash",
            Self::Sequence => "sequence",
            Self::Audio => "audio",
            Self::Curves => "curves",
            Self::Points => "points",
            Self::To => "to",
            Self::Date => "date",
            Self::Folder => "folder",
        }
    }
}

/// Numéro d'une image dans sa piste, dans l'ordre de présentation ou de décodage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "order", rename_all = "snake_case")]
pub enum FrameIndex {
    Pres { pres_idx: u32 },
    Decode { decode_idx: u32 },
}

/// Erreur d'une méthode du moteur.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ApiError {
    NoSession,
    SessionClosed {
        session: SessionId,
    },
    NotReady {
        reason: NotReadyReason,
    },
    UnknownVideo {
        video: u32,
    },
    /// Image inconnue dans la piste `video`, numérotée comme dans la requête
    /// ([`FrameIndex::Pres`] pour une image à rendre, [`FrameIndex::Decode`] pour la syntaxe
    /// d'une image).
    UnknownFrame {
        video: u32,
        frame: FrameIndex,
    },
    UnknownJob {
        job: JobId,
    },
    InvalidRequest {
        field: RequestField,
    },
    Cancelled,
    Io {
        kind: IoKind,
        /// Ajout v1 (M8a) : échec réseau (ouverture ou lecture d'une ressource HTTP(S), d'une
        /// playlist ou d'un segment) ; `kind` vaut alors `other`. Absent pour une erreur locale.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        net: Option<NetFailure>,
    },
    /// Image que le décodeur ne peut pas rendre, par construction du flux.
    NotDecodable {
        reason: NotDecodableReason,
        /// `MissingReference` : `pres_idx` de l'image perdue ou abîmée.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        missing: Option<u32>,
    },
    /// Échec du décodeur (`decode-failed`) ou image non identifiable (`decode-ambiguous`).
    Decode {
        message: MsgRef,
    },
    /// Opération non prise en charge pour ce fichier.
    Unsupported {
        reason: UnsupportedReason,
    },
    Workspace {
        message: MsgRef,
    },
    /// Écriture conditionnelle des réglages (`set_settings` avec `expected`) refusée : les
    /// réglages courants ne sont plus ceux sur lesquels la nouvelle valeur a été calculée (le
    /// moteur ou un autre appel les a changés entre-temps). Rien n'est écrit ; relire et refaire.
    SettingsChanged,
    Internal {
        message: MsgRef,
    },
    /// Ajout v1 (M8b) : segment d'initialisation désigné refusé (`mp4-init-incompatible`,
    /// raison `reason`, piste `track`) ; la session du fragment reste ouverte.
    InitIncompatible {
        message: MsgRef,
    },
    /// Ajout v1 (M8c) : téléchargement interrompu : arrêt du flux plus long que le délai de
    /// lecture (`download-stalled`), taille reçue différente de `Content-Length`
    /// (`download-length-mismatch`). Les erreurs HTTP restent `Io` (`net`), la place qui manque
    /// et le dossier Téléchargements introuvable `Workspace`.
    Download {
        message: MsgRef,
    },
    /// Ajout v1 (M8d) : MPD reconnu mais refusé par sa lecture (`dash-xml-malformed`,
    /// `dash-not-mpd`, `dash-doctype-refused`, `dash-too-large`, `dash-encoding-unsupported`).
    Manifest {
        message: MsgRef,
    },
}

impl NetFailure {
    /// Message de l'échec : la clé `net-…` de son genre (`ma_net::messages`), avec l'URL (et le
    /// statut).
    #[must_use]
    pub fn message(&self) -> MsgRef {
        // URL telle que saisie, identifiants compris (décision du porteur du 2026-12-22).
        let url = ("url", ParamValue::Text(self.url.clone()));
        let detail = ("detail", ParamValue::Text(String::new()));
        let not_copied = |why| {
            let why = ma_net::messages::not_copied_code(why).to_owned();
            let params = vec![url.clone(), ("why", ParamValue::Text(why))];
            (ma_net::messages::NET_NOT_COPIED, params)
        };
        let (def, params) = match self.kind {
            NetErrorName::Unreachable => (ma_net::messages::NET_UNREACHABLE, vec![url, detail]),
            NetErrorName::Timeout => (ma_net::messages::NET_TIMEOUT, vec![url, detail]),
            NetErrorName::Status => (
                ma_net::messages::NET_STATUS,
                vec![
                    (
                        "status",
                        ParamValue::UInt(u64::from(self.status.unwrap_or(0))),
                    ),
                    url,
                    detail,
                ],
            ),
            NetErrorName::Certificate => (ma_net::messages::NET_CERTIFICATE, vec![url, detail]),
            NetErrorName::Protocol => (ma_net::messages::NET_PROTOCOL, vec![url, detail]),
            NetErrorName::TooLarge => (
                ma_net::messages::NET_TOO_LARGE,
                vec![url, ("limit", ParamValue::UInt(ma_net::MAX_UNRANGED_BYTES))],
            ),
            NetErrorName::Cancelled => (ma_net::messages::NET_CANCELLED, vec![url]),
            NetErrorName::Refused => (ma_net::messages::NET_REFUSED, vec![url]),
            NetErrorName::NotCopied => not_copied(NotCopied::Unlisted),
            NetErrorName::NotCopiedPending => not_copied(NotCopied::Pending),
            NetErrorName::NotCopiedNotMedia => not_copied(NotCopied::NotMedia),
            NetErrorName::NotCopiedUnreadable => not_copied(NotCopied::Unreadable),
            NetErrorName::NotCopiedPlace => not_copied(NotCopied::Place),
            NetErrorName::NotCopiedUncopiable => not_copied(NotCopied::Uncopiable),
            NetErrorName::CopyAltered => (ma_net::messages::NET_COPY_ALTERED, vec![url]),
        };
        MsgRef::with(def, params)
    }
}

impl ApiError {
    /// Message à afficher : identifiant `api-…` de la variante (une par raison pour
    /// `NotDecodable` et `Unsupported`), ou le message porté par `Decode`, `Workspace` et
    /// `Internal`.
    #[must_use]
    pub fn message(&self) -> MsgRef {
        match self {
            Self::NoSession => MsgRef::plain(messages::API_NO_SESSION),
            Self::SessionClosed { .. } => MsgRef::plain(messages::API_SESSION_CLOSED),
            Self::NotReady {
                reason: NotReadyReason::AuNotLoaded,
            } => MsgRef::plain(messages::API_NOT_READY_AU_NOT_LOADED),
            Self::NotReady { .. } => MsgRef::plain(messages::API_NOT_READY),
            Self::UnknownVideo { video } => MsgRef::with(
                messages::API_UNKNOWN_VIDEO,
                vec![("video", ParamValue::UInt(u64::from(*video)))],
            ),
            Self::UnknownFrame { video, frame } => {
                let (order, index) = match *frame {
                    FrameIndex::Pres { pres_idx } => ("pres", pres_idx),
                    FrameIndex::Decode { decode_idx } => ("decode", decode_idx),
                };
                MsgRef::with(
                    messages::API_UNKNOWN_FRAME,
                    vec![
                        ("video", ParamValue::UInt(u64::from(*video))),
                        ("index", ParamValue::UInt(u64::from(index))),
                        ("order", ParamValue::Text(order.to_owned())),
                    ],
                )
            }
            Self::UnknownJob { .. } => MsgRef::plain(messages::API_UNKNOWN_JOB),
            Self::InvalidRequest { field } => MsgRef::with(
                messages::API_INVALID_REQUEST,
                vec![("field", ParamValue::Text(field.name().to_owned()))],
            ),
            Self::Cancelled => MsgRef::plain(messages::API_CANCELLED),
            Self::Io { net: Some(n), .. } => n.message(),
            Self::Io { kind, net: None } => MsgRef::plain(match kind {
                IoKind::Truncated => messages::API_IO_TRUNCATED,
                IoKind::Modified => messages::API_IO_MODIFIED,
                IoKind::Discarded => messages::API_IO_DISCARDED,
                IoKind::NotFound => messages::API_IO_NOT_FOUND,
                IoKind::AccessDenied => messages::API_IO_ACCESS_DENIED,
                IoKind::Other => messages::API_IO_OTHER,
                IoKind::IsDirectory => messages::API_IO_IS_DIRECTORY,
                IoKind::OpenedMedia => messages::API_IO_OPENED_MEDIA,
            }),
            Self::NotDecodable {
                reason: NotDecodableReason::MissingReference,
                missing,
            } => MsgRef::with(
                messages::API_NOT_DECODABLE_MISSING_REFERENCE,
                vec![(
                    "missing",
                    missing.map_or_else(
                        || ParamValue::Text("unknown".to_owned()),
                        |p| ParamValue::UInt(u64::from(p)),
                    ),
                )],
            ),
            Self::NotDecodable { reason, .. } => MsgRef::plain(match reason {
                NotDecodableReason::BeforeFirstRap => messages::API_NOT_DECODABLE_BEFORE_FIRST_RAP,
                NotDecodableReason::LeadingOfFirstRap => {
                    messages::API_NOT_DECODABLE_LEADING_OF_FIRST_RAP
                }
                NotDecodableReason::BrokenLink => messages::API_NOT_DECODABLE_BROKEN_LINK,
                NotDecodableReason::OutOfRange => messages::API_NOT_DECODABLE_OUT_OF_RANGE,
                NotDecodableReason::StartLost => messages::API_NOT_DECODABLE_START_LOST,
                NotDecodableReason::MissingReference => {
                    messages::API_NOT_DECODABLE_MISSING_REFERENCE
                }
                NotDecodableReason::AbsentSegment => messages::API_NOT_DECODABLE_ABSENT_SEGMENT,
            }),
            Self::Unsupported { reason } => MsgRef::plain(match reason {
                UnsupportedReason::EmptyFile => messages::API_UNSUPPORTED_EMPTY_FILE,
                UnsupportedReason::Unrecognized => messages::API_UNSUPPORTED_UNRECOGNIZED,
                UnsupportedReason::NoVideo => messages::API_UNSUPPORTED_NO_VIDEO,
                UnsupportedReason::NoTransport => messages::API_UNSUPPORTED_NO_TRANSPORT,
                UnsupportedReason::NotReferenceVideo => {
                    messages::API_UNSUPPORTED_NOT_REFERENCE_VIDEO
                }
                UnsupportedReason::NoReferenceFrame => messages::API_UNSUPPORTED_NO_REFERENCE_FRAME,
                UnsupportedReason::Codec => messages::API_UNSUPPORTED_CODEC,
                UnsupportedReason::NoSyntax => messages::API_UNSUPPORTED_NO_SYNTAX,
                UnsupportedReason::PathNotUtf8 => messages::API_UNSUPPORTED_PATH_NOT_UTF8,
                UnsupportedReason::NotOtt => messages::API_UNSUPPORTED_NOT_OTT,
                UnsupportedReason::Encrypted => messages::API_UNSUPPORTED_ENCRYPTED,
                UnsupportedReason::NotMp4 => messages::API_UNSUPPORTED_NOT_MP4,
                UnsupportedReason::NotFragment => messages::API_UNSUPPORTED_NOT_FRAGMENT,
                UnsupportedReason::NotCopied => messages::API_UNSUPPORTED_NOT_COPIED,
            }),
            Self::SettingsChanged => MsgRef::plain(messages::API_SETTINGS_CHANGED),
            Self::Decode { message }
            | Self::Workspace { message }
            | Self::Internal { message }
            | Self::InitIncompatible { message }
            | Self::Download { message }
            | Self::Manifest { message } => message.clone(),
        }
    }
}
