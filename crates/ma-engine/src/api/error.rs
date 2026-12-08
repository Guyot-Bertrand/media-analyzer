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
    NoAnalysis,
    /// Tâche différée pas encore finie.
    JobRunning,
    /// Octets d'une AU pas chargés : `syntax_bytes` ne rend que ceux qu'une réponse de
    /// `syntax_frame` a lus (l'image et les AU qui portent ses jeux en vigueur), gardés pour
    /// quelques images.
    AuNotLoaded,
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
    UnknownFrame {
        video: u32,
        index: u32,
    },
    UnknownJob {
        job: JobId,
    },
    InvalidRequest {
        field: String,
    },
    Cancelled,
    Io {
        kind: IoKind,
    },
    Decode {
        message: MsgRef,
    },
    /// Opération non prise en charge pour ce fichier ; aussi l'alignement d'une vidéo qui n'est
    /// la vidéo de référence d'aucun programme.
    Unsupported,
    Workspace {
        message: MsgRef,
    },
    Internal {
        message: MsgRef,
    },
}

impl ApiError {
    /// Message à afficher : identifiant `api-…` de la variante, ou le message porté par
    /// `Decode`, `Workspace` et `Internal`.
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
            Self::UnknownFrame { video, index } => MsgRef::with(
                messages::API_UNKNOWN_FRAME,
                vec![
                    ("video", ParamValue::UInt(u64::from(*video))),
                    ("index", ParamValue::UInt(u64::from(*index))),
                ],
            ),
            Self::UnknownJob { .. } => MsgRef::plain(messages::API_UNKNOWN_JOB),
            Self::InvalidRequest { field } => MsgRef::with(
                messages::API_INVALID_REQUEST,
                vec![("field", ParamValue::Text(field.clone()))],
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
            Self::Unsupported => MsgRef::plain(messages::API_UNSUPPORTED),
            Self::Decode { message } | Self::Workspace { message } | Self::Internal { message } => {
                message.clone()
            }
        }
    }
}
