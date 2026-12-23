//! Réponses et état de session.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{ApiError, FormatChoice, JobId, SessionId};

/// Réponse d'une requête bornée ou différée ; cite toujours la session qui l'a produite.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Reply<T> {
    /// Réponse arrivée dans le budget.
    Ready { session: SessionId, value: T },
    /// La requête continue comme tâche ; son résultat se prend par `job_result`.
    Deferred { session: SessionId, job: JobId },
}

/// Réponse d'une méthode qui rend sa donnée directement (sans différé) ; cite la session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct Answer<T> {
    pub session: SessionId,
    pub value: T,
}

/// État de la session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    /// Aucun fichier.
    Idle,
    Opening,
    /// Extension inconnue : le format est à choisir.
    NeedsFormat,
    /// Première image publiée (l'indexation peut continuer).
    Ready,
    Failed,
    Closed,
}

/// Codec d'une piste vidéo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum CodecName {
    H264,
    Hevc,
    Mpeg2,
}

/// Origine de l'heure d'arrivée des paquets (RPT.ARRIVAL.01). Une seule valeur aujourd'hui :
/// l'outil ne lit l'heure d'arrivée dans aucun fichier (l'horodatage d'un TS de 192 octets
/// n'est pas lu), il l'estime toujours d'après les PCR. Prête pour « lue dans le fichier ».
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ArrivalSource {
    /// Estimée d'après les PCR (débit médian des derniers intervalles).
    Estimated,
}

/// Nature de la racine de l'arbre du fichier (le libellé est rendu par l'interface).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RootInfo {
    /// Flux de transport, paquets de `packet_size` octets (188, 192, 204 ou 208) ; `arrival` :
    /// origine de l'heure d'arrivée des paquets (ajout v1).
    TransportStream {
        packet_size: u16,
        arrival: ArrivalSource,
    },
    /// Flux élémentaire vidéo brut.
    RawEs { codec: CodecName },
    /// Format d'un autre lecteur, nommé par lui (identifiant, jamais affiché tel quel).
    Other { name: String },
    /// Fichier ISO BMFF (M8b) : MP4, MOV, fMP4 ou fragment seul (forme décidée après la lecture
    /// du `moov`).
    Bmff { kind: super::BmffKindName },
}

/// Avancement de l'indexation du fichier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct IndexInfo {
    #[ts(type = "number")]
    pub bytes_done: u64,
    #[ts(type = "number")]
    pub bytes_total: u64,
    /// Indexation allée jusqu'à la fin du fichier.
    pub complete: bool,
    /// Indexation arrêtée par l'annulation de sa tâche : l'index publié reste lisible, il ne
    /// sera jamais complet.
    pub cancelled: bool,
}

/// Piste vidéo du fichier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct VideoInfo {
    /// Piste vidéo (identifiant des requêtes d'images) : PID d'un TS ; identifiant interne de la
    /// piste pour un ES brut.
    pub video: u32,
    pub codec: CodecName,
    /// Programme (TS) ; `None` hors programme ou sans programme.
    pub program: Option<u16>,
    /// Images publiées à cet instant (le nombre grandit pendant l'indexation).
    pub published: u32,
}

/// Fichier ouvert par la session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct FileInfo {
    pub path: String,
    /// Nom du fichier, sans dossier.
    pub name: String,
    /// Taille en octets.
    #[ts(type = "number")]
    pub size: u64,
    pub root: RootInfo,
    pub index: IndexInfo,
    pub videos: Vec<VideoInfo>,
    /// Piste montrée.
    pub video: Option<u32>,
}

/// Réponse de `session()` : session courante, ou la dernière (fermée ou en échec, avec son
/// erreur) jusqu'à l'ouverture suivante.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct Session {
    /// `None` : aucune session n'a encore été ouverte (`Idle`).
    pub session: Option<SessionId>,
    pub state: SessionState,
    /// Présent une fois le fichier `Ready`.
    pub file: Option<FileInfo>,
    /// Erreur d'une session `Failed`.
    pub error: Option<ApiError>,
    /// `NeedsFormat` : format reconnu dans le contenu, s'il y en a un.
    pub suggested: Option<FormatChoice>,
}
