//! Téléchargement d'une ressource puis ouverture comme un fichier local (M8c, `NET.DL.01`) :
//! `download_start`, `download_cancel`, `download_info`, événement `Event::Download`.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::ApiError;

/// Destination d'un téléchargement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum DownloadDest {
    /// `<espace de travail>/downloads` : compté dans la taille maximale de l'espace, supprimé
    /// par « Vider ».
    Workspace,
    /// Dossier Téléchargements de l'utilisateur (`XDG_DOWNLOAD_DIR`, sinon `~/Téléchargements`
    /// ou `~/Downloads`) : gardé.
    Downloads,
}

/// Téléchargement : compteur du processus à partir de 1, jamais réutilisé.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
pub struct DownloadId(pub u32);

/// Requête d'un téléchargement (`download_start`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct DownloadRequest {
    /// URL `http` ou `https` (identifiants `user:pass@` permis).
    pub url: String,
    pub dest: DownloadDest,
}

/// État d'un téléchargement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum DownloadState {
    Running,
    Done,
    /// Annulé : aucun fichier partiel ne reste.
    Cancelled,
    /// Échec (`error`) : aucun fichier partiel ne reste.
    Failed,
}

/// État d'un téléchargement (`download_info`, `Event::Download`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct DownloadInfo {
    pub id: DownloadId,
    /// URL telle que demandée, identifiants compris (décision du porteur du 2026-12-22), comme
    /// `NetFailure::url`.
    pub url: String,
    pub state: DownloadState,
    /// Octets reçus (écrits).
    #[ts(type = "number")]
    pub received: u64,
    /// Taille entière, si le serveur la donne.
    #[ts(type = "number | null")]
    pub total: Option<u64>,
    /// Fichiers finis (1 pour une ressource seule, une fois finie).
    pub files_done: u32,
    /// Fichiers à télécharger, si connu.
    pub files_total: Option<u32>,
    /// Débit récent, en octets par seconde.
    #[ts(type = "number")]
    pub rate_bps: u64,
    /// Fichier (ou manifeste local) à ouvrir, fini.
    pub path: Option<String>,
    /// Ressources absentes (copie HLS, Tâche 9c) ; vide pour une ressource seule.
    pub missing: Vec<String>,
    /// Cause d'un échec (`Failed`).
    pub error: Option<ApiError>,
}
