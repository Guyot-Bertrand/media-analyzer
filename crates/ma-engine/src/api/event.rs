//! Événements du moteur.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{
    AnalysisKind, ApiError, DecodeModeName, DecodeNotice, DownloadInfo, FrameOutcome, FrameTicket,
    IndexInfo, JobInfo, MsgRef, ReportCounts, SessionId, SessionState, Severity,
};

/// Message du cycle de vie (ouverture, réglages…), numéroté.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct LifecycleMessage {
    #[ts(type = "number")]
    pub seq: u64,
    pub severity: Severity,
    pub message: MsgRef,
}

/// Journal du cycle de vie (`Engine::lifecycle`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
pub struct Lifecycle {
    /// Les `LIFECYCLE_CAP` derniers messages, par numéro croissant.
    pub messages: Vec<LifecycleMessage>,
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
    /// Avancement de l'indexation (fusionné par session ; la fin, `index.complete`, n'est pas
    /// fusionnée et n'est jamais retirée par la fermeture de la session qui la suit), de même
    /// forme que `FileInfo::index` ;
    /// `frames` : images publiées de chaque piste vidéo (partie indexée, NAV.BAR.02). Accesseur :
    /// `session()`.
    IndexProgress {
        session: SessionId,
        index: IndexInfo,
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
    /// Analyses disponibles mais pas lancées : la décision de lancement (option C, à la fin de
    /// l'indexation, le mode de décodage connu) les laisse à la demande (`Engine::start_analysis`).
    /// Émis une fois par session au plus ; l'état se relit par `analyses()` (`auto == Some(false)`).
    AnalysisAvailable {
        session: SessionId,
        kinds: Vec<AnalysisKind>,
    },
    /// Compteurs du rapport sous les analyses courantes (fusionné par session), relevés par la
    /// tâche d'indexation et par les tâches d'analyse à chaque tranche de leur suivi, et à leur
    /// fin. Accesseur : `report_counts()` sous le filtre vide ; lu entre deux tranches, il peut
    /// rendre brièvement des compteurs plus récents qu'un événement qui arrive après lui, ce que
    /// la tranche suivante corrige.
    ReportCounts {
        session: SessionId,
        counts: ReportCounts,
    },
    /// Ajout v1 (M8a, NET.TLS.02) : l'hôte `host` a été ouvert malgré une erreur de
    /// certificat (`network.insecure_tls`) ; une fois par hôte et par session, avec un
    /// avertissement `net-tls-insecure` au rapport (marque de la barre d'état).
    TlsInsecure { session: SessionId, host: String },
    /// Ajout v1 (M8c, NET.DL.01) : état d'un téléchargement ; `running` au plus 4 fois par
    /// seconde (fusionné par téléchargement), chaque changement d'état en file. Accesseur :
    /// `download_info()`.
    Download { info: Box<DownloadInfo> },
    /// File d'événements débordée : relire `jobs()`, `session()`, `lifecycle()`, `structure()`,
    /// `decode_mode()` et `report_counts()`, `download_info()` de chaque téléchargement suivi, et
    /// l'issue de chaque ticket d'image encore attendu par `wait_frame`.
    Resync,
}
