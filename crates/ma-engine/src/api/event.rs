//! Événements du moteur.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{ApiError, JobInfo, MsgRef, SessionId, SessionState, Severity};

/// Message du cycle de vie (ouverture, réglages…), numéroté.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct LifecycleMessage {
    #[ts(type = "number")]
    pub seq: u64,
    pub severity: Severity,
    pub message: MsgRef,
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
    /// Avancement de l'indexation.
    IndexProgress {
        session: SessionId,
        #[ts(type = "number")]
        bytes_done: u64,
        #[ts(type = "number")]
        bytes_total: u64,
        complete: bool,
    },
    /// État d'une tâche.
    Job { job: JobInfo },
    /// Message du cycle de vie.
    Lifecycle { message: LifecycleMessage },
    /// La structure du fichier a changé (fusionné par session) : `structure()` rend la
    /// génération `generation` ou une plus récente.
    StructureChanged { session: SessionId, generation: u32 },
    /// File d'événements débordée : relire `jobs()`, `session()`, `lifecycle()` et
    /// `structure()`.
    Resync,
}
