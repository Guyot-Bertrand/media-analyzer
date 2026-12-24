//! Téléchargement d'une ressource puis ouverture comme un fichier local (M8c, `NET.DL.01`) :
//! `download_start`, `download_cancel`, `download_info`, événement `Event::Download` ; copie
//! locale d'un contenu HLS (`NET.DL.02`) : `download_plan`, `DownloadRequest::hls`.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{ApiError, NetFailure};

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
    /// Copie locale HLS (`NET.DL.02`) : playlists et segments choisis, rangés sous
    /// `<destination>/<hôte>/<chemin du serveur>` ; `None` : ressource seule (une playlist est
    /// alors refusée, `download-is-playlist`). Ajout de la Tâche 9c (le contrat ne fait que
    /// grandir).
    #[serde(default)]
    #[ts(optional = nullable)]
    pub hls: Option<HlsCopyChoice>,
}

/// Choix d'une copie locale HLS (`NET.DL.02`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
pub struct HlsCopyChoice {
    /// Rangs des variantes du maître ; `null` : toutes.
    pub variants: Option<Vec<u32>>,
    /// Rendus audio (`EXT-X-MEDIA`) des groupes des variantes choisies.
    pub audio: bool,
    /// Playlists I-frame (`EXT-X-I-FRAME-STREAM-INF`).
    pub iframe: bool,
}

/// Variante proposée dans la fenêtre de choix d'une copie HLS.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct HlsVariantChoice {
    /// Rang dans le maître (0 pour une playlist média seule).
    pub rank: u32,
    /// `BANDWIDTH` déclaré, en bit/s (0 s'il manque).
    #[ts(type = "number")]
    pub bandwidth: u64,
    pub resolution: Option<(u32, u32)>,
    /// Somme des `EXTINF` de sa playlist, en secondes (0 si elle n'a pas pu être lue).
    pub duration_s: f64,
}

/// Plan d'une copie HLS (`download_plan`) : variantes proposées (toutes, choisies ou non),
/// estimation de la taille des choisies et place disponible dans la destination.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct HlsCopyPlanView {
    pub variants: Vec<HlsVariantChoice>,
    /// Σ `BANDWIDTH` × durée / 8 des variantes (et playlists I-frame) choisies, en octets ;
    /// le débit d'une variante couvre ses rendus audio. 0 pour une playlist média seule.
    #[ts(type = "number")]
    pub estimate_bytes: u64,
    /// Place disponible : disque moins la marge, borne restante de l'espace de travail, moins
    /// les téléchargements en cours. `download_start` refuse une estimation au-delà.
    #[ts(type = "number")]
    pub free_bytes: u64,
    /// Une playlist choisie est en direct : la copie sera un instantané.
    pub live: bool,
    /// Le manifeste copié (maître, ou playlist média demandée) sera réécrit : une de ses URI
    /// (variante, rendu, playlist I-frame non choisis, URI absolue…) change, il n'est donc pas
    /// copié octet pour octet et son original est gardé sous `<nom>.orig`. Calculé par la
    /// réécriture du plan elle-même. Ajout de la Tâche 9d, ronde 1 (le contrat ne fait que
    /// grandir).
    #[serde(default)]
    #[ts(optional = nullable)]
    pub master_rewritten: Option<bool>,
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
    /// Taille entière, si le serveur la donne ; pour une copie HLS en cours, l'estimation
    /// (débit déclaré × durée), puis les octets reçus une fois finie.
    #[ts(type = "number | null")]
    pub total: Option<u64>,
    /// Fichiers finis (1 pour une ressource seule, une fois finie ; pour une copie HLS, fichiers
    /// traités : copiés, sautés car déjà complets, ou notés absents).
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
    /// Ressources absentes d'une copie HLS finie, avec leur raison (même ordre que `missing`) ;
    /// `null` pour une ressource seule. Ajout de la Tâche 9c, ronde 1.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub missing_detail: Option<Vec<MissingResource>>,
    /// Ressources absentes d'une copie HLS finie au-delà des 10 000 listées dans `missing` :
    /// comptées, non listées (Ruling 13) ; `null` pour une ressource seule. Ajout de la
    /// Tâche 9c, ronde 3.
    #[serde(default)]
    #[ts(optional = nullable, type = "number | null")]
    pub missing_more: Option<u64>,
    /// Cause d'un échec (`Failed`).
    pub error: Option<ApiError>,
}

/// Ressource absente d'une copie HLS (`DownloadInfo::missing_detail`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct MissingResource {
    /// URL entière (identifiants compris, décision du porteur du 2026-12-22).
    pub url: String,
    pub cause: MissingCause,
}

/// Raison d'une ressource absente d'une copie HLS.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MissingCause {
    /// URI refusée : fichier local (`file:`), ou chemin qui sortirait de la destination.
    Refused,
    /// Échec réseau après les reprises.
    Unreachable { net: NetFailure },
    /// Ressource au-delà du plafond d'un segment (`limit` octets).
    TooLarge {
        #[ts(type = "number")]
        limit: u64,
    },
    /// Corps d'un segment ou d'un init qui est une playlist ou un MPD : jamais rangé.
    NotMedia,
    /// Même nom local qu'une autre ressource : gardée distante dans la copie.
    NameCollision,
    /// Emplacement local inutilisable (dossier, lien…).
    Unwritable,
    /// Playlist choisie illisible (pas une playlist média HLS).
    Unreadable,
}
