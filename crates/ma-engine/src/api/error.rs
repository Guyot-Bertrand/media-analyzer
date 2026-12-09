//! Erreurs de l'API.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{JobId, MsgRef, ParamValue, SessionId};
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
    /// Alignement d'une vidéo qui n'est la vidéo de référence d'aucun programme.
    NotReferenceVideo,
    /// Codec ou profil que le décodeur ne prend pas en charge.
    Codec,
    /// Arbres syntaxiques ou contrôle de syntaxe demandés sur un format qui n'en a pas.
    NoSyntax,
    /// Ouverture : chemin qui n'est pas de l'UTF-8 (il ne passerait pas le contrat sans perte).
    PathNotUtf8,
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
    /// Liste des vignettes trop longue.
    Pres,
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
}

impl RequestField {
    /// Nom du paramètre, celui du JSON (« `out_width` »).
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Count => "count",
            Self::Kinds => "kinds",
            Self::Limit => "limit",
            Self::Pres => "pres",
            Self::Region => "region",
            Self::Ticket => "ticket",
            Self::Tr101290 => "tr101290",
            Self::OutWidth => "out_width",
            Self::OutHeight => "out_height",
        }
    }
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
    /// Image inconnue dans la piste `video` : un seul des deux numéros est rempli, celui de la
    /// requête (`pres_idx` pour une image à rendre, `decode_idx` pour la syntaxe d'une image).
    UnknownFrame {
        video: u32,
        pres_idx: Option<u32>,
        decode_idx: Option<u32>,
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
    },
    /// Image que le décodeur ne peut pas rendre, par construction du flux.
    NotDecodable {
        reason: NotDecodableReason,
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
    Internal {
        message: MsgRef,
    },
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
            Self::UnknownFrame {
                video,
                pres_idx,
                decode_idx,
            } => {
                // `order` : ordre du numéro rendu (`pres`, `decode`) ; `none` si aucun (jamais
                // produit par le moteur).
                let (order, index) = match (pres_idx, decode_idx) {
                    (Some(p), _) => ("pres", *p),
                    (None, Some(d)) => ("decode", *d),
                    (None, None) => ("none", 0),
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
            Self::Io { kind } => MsgRef::plain(match kind {
                IoKind::Truncated => messages::API_IO_TRUNCATED,
                IoKind::Modified => messages::API_IO_MODIFIED,
                IoKind::Discarded => messages::API_IO_DISCARDED,
                IoKind::NotFound => messages::API_IO_NOT_FOUND,
                IoKind::AccessDenied => messages::API_IO_ACCESS_DENIED,
                IoKind::Other => messages::API_IO_OTHER,
            }),
            Self::NotDecodable { reason } => MsgRef::plain(match reason {
                NotDecodableReason::BeforeFirstRap => messages::API_NOT_DECODABLE_BEFORE_FIRST_RAP,
                NotDecodableReason::LeadingOfFirstRap => {
                    messages::API_NOT_DECODABLE_LEADING_OF_FIRST_RAP
                }
                NotDecodableReason::BrokenLink => messages::API_NOT_DECODABLE_BROKEN_LINK,
                NotDecodableReason::OutOfRange => messages::API_NOT_DECODABLE_OUT_OF_RANGE,
            }),
            Self::Unsupported { reason } => MsgRef::plain(match reason {
                UnsupportedReason::EmptyFile => messages::API_UNSUPPORTED_EMPTY_FILE,
                UnsupportedReason::Unrecognized => messages::API_UNSUPPORTED_UNRECOGNIZED,
                UnsupportedReason::NoVideo => messages::API_UNSUPPORTED_NO_VIDEO,
                UnsupportedReason::NoTransport => messages::API_UNSUPPORTED_NO_TRANSPORT,
                UnsupportedReason::NotReferenceVideo => {
                    messages::API_UNSUPPORTED_NOT_REFERENCE_VIDEO
                }
                UnsupportedReason::Codec => messages::API_UNSUPPORTED_CODEC,
                UnsupportedReason::NoSyntax => messages::API_UNSUPPORTED_NO_SYNTAX,
                UnsupportedReason::PathNotUtf8 => messages::API_UNSUPPORTED_PATH_NOT_UTF8,
            }),
            Self::Decode { message } | Self::Workspace { message } | Self::Internal { message } => {
                message.clone()
            }
        }
    }
}
