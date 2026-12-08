//! Événements du moteur.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{
    ApiError, DecodeModeName, DecodeNotice, FrameOutcome, FrameTicket, JobInfo, MsgRef, SessionId,
    SessionState, Severity,
};

/// Message du cycle de vie (ouverture, réglages…), numéroté.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct LifecycleMessage {
    #[ts(type = "number")]
    pub seq: u64,
    pub severity: Severity,
    pub message: MsgRef,
}

/// Images publiées d'une piste vidéo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct VideoFrames {
    pub video: u32,
    pub published: u32,
}

/// Événement du canal unique du moteur.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    /// Changement d'état de session, avec l'erreur qui l'a causé le cas échéant.
    Session {
        session: Option<SessionId>,
        state: SessionState,
        error: Option<ApiError>,
    },
    /// Avancement de l'indexation (fusionné par session) ; `frames` : images publiées de chaque
    /// piste vidéo (partie indexée, NAV.BAR.02). Accesseur : `session()`.
    IndexProgress {
        session: SessionId,
        #[ts(type = "number")]
        bytes_done: u64,
        #[ts(type = "number")]
        bytes_total: u64,
        complete: bool,
        frames: Vec<VideoFrames>,
    },
    /// État d'une tâche.
    Job { job: JobInfo },
    /// Message du cycle de vie.
    Lifecycle { message: LifecycleMessage },
    /// La structure du fichier a changé (fusionné par session) : `structure()` rend la
    /// génération `generation` ou une plus récente.
    StructureChanged { session: SessionId, generation: u32 },
    /// Issue d'une demande d'image (vue ou vignette).
    Frame {
        session: SessionId,
        ticket: FrameTicket,
        outcome: FrameOutcome,
    },
    /// Mode de décodage effectif du service d'images de la piste `video` (fusionné par session).
    /// Accesseur : `decode_mode()`.
    DecodeMode {
        session: SessionId,
        video: u32,
        mode: DecodeModeName,
    },
    /// Événement notable du décodage de la piste `video`.
    Decode {
        session: SessionId,
        video: u32,
        notice: DecodeNotice,
    },
    /// File d'événements débordée : relire `jobs()`, `session()`, `lifecycle()`, `structure()`
    /// et `decode_mode()`, et l'issue de chaque ticket d'image encore attendu par `wait_frame`.
    Resync,
}
