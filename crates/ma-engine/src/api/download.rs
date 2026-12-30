//! Téléchargement d'une ressource puis ouverture comme un fichier local (M8c, `NET.DL.01`) :
//! `download_start`, `download_cancel`, `download_info`, événement `Event::Download` ; copie
//! locale d'un contenu HLS (`NET.DL.02`) : `download_plan`, `DownloadRequest::hls`, ou DASH
//! (`NET.DL.03`) : `download_plan_dash`, `DownloadRequest::dash`.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{ApiError, DashContentName, NetFailure};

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
    /// Copie locale HLS (`NET.DL.02`) : playlists et segments choisis, rangés dans un
    /// dossier de la destination au nom de l'hôte et du jour ; `None` : ressource seule (une playlist est
    /// alors refusée, `download-is-playlist`). Ajout de la Tâche 9c (le contrat ne fait que
    /// grandir).
    #[serde(default)]
    #[ts(optional = nullable)]
    pub hls: Option<HlsCopyChoice>,
    /// Copie locale DASH (`NET.DL.03`) : MPD et segments choisis, rangés de même. Avec `hls` : requête
    /// refusée. Ajout de M8d (Tâche 17).
    #[serde(default)]
    #[ts(optional = nullable)]
    pub dash: Option<DashCopyChoiceView>,
    /// Copie locale : nom de dossier annoncé par le plan ([`CopyFolder::name`]), pour une copie neuve ; s'il
    /// est pris entre-temps, le suivant libre. Une copie de la même adresse à compléter garde son dossier,
    /// quel que soit ce nom. `DownloadInfo::folder` dit le vrai dossier. `None` : nom fabriqué au
    /// lancement, à la date UTC. Sans effet sur une ressource seule. Ajout de M8g.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub folder: Option<String>,
}

/// Dossier d'une copie, annoncé avant de la lancer (`COPY.PATH.01`). Ajout de M8g.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct CopyFolder {
    /// Chemin complet.
    pub path: String,
    /// Nom à rendre dans [`DownloadRequest::folder`] : celui du dossier, sauf une copie reprise que
    /// l'utilisateur a renommée hors de l'alphabet de l'application ; c'est alors le nom qu'aurait une
    /// copie neuve, si elle ne pouvait plus être reprise au lancement.
    pub name: String,
    /// Copie de la même adresse, déjà là, qui sera complétée ; sinon le dossier sera créé.
    pub resumed: bool,
    /// Ce que d'autres lecteurs peuvent faire du chemin ; n'empêche rien.
    pub risks: Vec<CopyPathRisk>,
}

/// Risque du chemin d'une copie DASH : `FFmpeg` peut lire un dossier voisin au lieu de la copie. Ajout de
/// M8g.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum CopyPathRisk {
    /// Le chemin contient « & », qu'il peut retirer.
    Ampersand,
    /// Le chemin contient « $$ », qu'il peut lire « $ ».
    Dollars,
}

/// Representation d'un MPD, par ses rangs dans le document (à partir de 0).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
pub struct DashRepKey {
    pub period: u32,
    pub aset: u32,
    pub rep: u32,
}

/// Choix d'une copie locale DASH (`NET.DL.03`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
pub struct DashCopyChoiceView {
    /// Representations à copier ; `null` : toutes les vidéos.
    pub reps: Option<Vec<DashRepKey>>,
    /// Toutes les Representations audio, en plus.
    pub audio: bool,
    /// Tous les sous-titres.
    pub text: bool,
    /// Toutes les images (vignettes).
    pub images: bool,
}

/// Representation proposée dans la fenêtre de choix d'une copie DASH.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct DashRepChoice {
    pub key: DashRepKey,
    /// `@id` (vide s'il manque).
    pub id: String,
    pub kind: DashContentName,
    /// `@bandwidth` déclaré, en bit/s.
    #[ts(type = "number | null")]
    pub bandwidth: Option<u64>,
    pub resolution: Option<(u32, u32)>,
    pub lang: Option<String>,
    /// Retenue par le choix demandé.
    pub chosen: bool,
}

/// Plan d'une copie DASH (`download_plan_dash`) : Representations du MPD (toutes, choisies ou non),
/// estimation de la taille des choisies et place disponible dans la destination.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct DashCopyPlanView {
    pub reps: Vec<DashRepChoice>,
    /// Σ `@bandwidth` × durée / 8 des Representations choisies, audio compris, en octets ; taille
    /// annoncée du fichier d'une Representation en `SegmentBase`, si le serveur la donne.
    #[ts(type = "number")]
    pub estimate_bytes: u64,
    /// Place disponible, comme `HlsCopyPlanView::free_bytes`.
    #[ts(type = "number")]
    pub free_bytes: u64,
    /// MPD en direct : la copie sera un instantané.
    pub live: bool,
    /// Le MPD copié est réécrit, toujours : la copie a ses propres noms. L'original est gardé dans
    /// `origine/`.
    pub mpd_rewritten: bool,
    /// Éléments `xlink:href` : ni résolus ni copiés.
    pub xlinks: u32,
    /// Representations choisies lues en ligne (adresses que la copie ne peut pas rendre locales) : elle
    /// ne sera pas lisible entièrement hors ligne. Toujours 0 depuis M8g.
    pub online: u32,
    /// Dossier où la copie s'écrira. Ajout de M8g.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub folder: Option<CopyFolder>,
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
    /// les téléchargements en cours. `download_start` refuse une estimation au-delà, sauf celle d'une copie
    /// complétée ([`CopyFolder::resumed`]) : seul ce qui lui manque compte alors, pour son choix d'avant et
    /// le nouveau.
    #[ts(type = "number")]
    pub free_bytes: u64,
    /// Une playlist choisie est en direct : la copie sera un instantané.
    pub live: bool,
    /// Le manifeste copié est réécrit, toujours : la copie a ses propres noms. L'original est gardé
    /// dans `origine/`. Ajout de la Tâche 9d, ronde 1 (le contrat ne fait que grandir).
    #[serde(default)]
    #[ts(optional = nullable)]
    pub master_rewritten: Option<bool>,
    /// Dossier où la copie s'écrira. Ajout de M8g.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub folder: Option<CopyFolder>,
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
    /// Ressources absentes (copie HLS ou DASH) ; vide pour une ressource seule.
    pub missing: Vec<String>,
    /// Ressources absentes d'une copie finie, avec leur raison (même ordre que `missing`) ;
    /// `null` pour une ressource seule. Ajout de la Tâche 9c, ronde 1.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub missing_detail: Option<Vec<MissingResource>>,
    /// Ressources absentes d'une copie finie au-delà des 10 000 listées dans `missing` :
    /// comptées, non listées (Ruling 13) ; `null` pour une ressource seule. Ajout de la
    /// Tâche 9c, ronde 3.
    #[serde(default)]
    #[ts(optional = nullable, type = "number | null")]
    pub missing_more: Option<u64>,
    /// Representations d'une copie DASH finie lues en ligne (adresses restées
    /// distantes), toujours 0 depuis M8g ; `null` hors d'une telle copie. Ajout de M8d (Tâche 17).
    #[serde(default)]
    #[ts(optional = nullable)]
    pub online: Option<u32>,
    /// Copie finie, relancée sur une précédente : fichiers remplacés, leur taille ayant changé sur
    /// le serveur ; `null` pour une ressource seule. Ajout de M8d (Tâche 19).
    #[serde(default)]
    #[ts(optional = nullable)]
    pub replaced: Option<u32>,
    /// Copie finie, relancée sur une précédente : fichiers que les réponses du serveur n'ont pas permis de
    /// juger (rien ne dit qu'ils sont encore les siens) ; `null` pour une ressource
    /// seule. Ajout de M8d (Tâche 19).
    #[serde(default)]
    #[ts(optional = nullable)]
    pub unverified: Option<u32>,
    /// Copie finie, relancée sur une précédente : fichiers de la copie abîmés depuis (tronqués, vidés,
    /// changés), reçus ou écrits de nouveau à leur place ; `null` pour une ressource seule. Ajout de M8g.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub repaired: Option<u32>,
    /// Dossier de la copie (chemin complet), dès qu'il existe ; `null` pour une ressource seule, ou si
    /// une copie arrêtée n'a rien laissé. Ajout de M8g.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub folder: Option<String>,
    /// Copie finie : fichiers de son dossier qui n'en font pas partie, jamais touchés (chemins dans ce
    /// dossier, 100 au plus) ; `null` sinon. Ajout de M8g.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub foreign: Option<Vec<String>>,
    /// Fichiers de même sorte au-delà de ceux listés ; `null` hors d'une copie finie. Ajout de M8g.
    #[serde(default)]
    #[ts(optional = nullable, type = "number | null")]
    pub foreign_more: Option<u64>,
    /// Cause d'un échec (`Failed`).
    pub error: Option<ApiError>,
}

/// Ressource absente d'une copie (`DownloadInfo::missing_detail`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct MissingResource {
    /// URL entière (identifiants compris, décision du porteur du 2026-12-22).
    pub url: String,
    pub cause: MissingCause,
    /// Vrai : pas reçue, mais son fichier, abîmé ou illisible pour l'instant, est gardé dans la copie. Ajout
    /// de M8g.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub kept: Option<bool>,
}

/// Raison d'une ressource absente d'une copie.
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
    /// Corps d'un segment ou d'un init qui est une playlist, un MPD ou, à la place d'un fichier abîmé, une
    /// page d'erreur, un corps vide ou du texte : jamais rangé.
    NotMedia,
    /// Même nom local qu'une autre ressource : gardée distante dans la copie.
    NameCollision,
    /// Écriture locale impossible.
    Unwritable,
    /// Non écrite : `path`, dans la destination, est un lien symbolique, que la copie ne suit pas ;
    /// `outside` : il mène hors du dossier de destination. Ajout de M8d (Tâche 19).
    Link { path: String, outside: bool },
    /// Non écrite : `path` existe déjà et n'a pas été remplacé (dossier, ou fichier dont rien ne prouve
    /// que la copie l'a écrit tel quel : modifié, tronqué, peut-être à l'utilisateur). Ajout de M8d (Tâche 19).
    Occupied { path: String },
    /// Manifeste illisible : playlist choisie (pas une playlist média HLS), ou MPD.
    Unreadable,
    /// Representation non copiée : ses adresses ne se calculent pas, ou le MPD réécrit ne pourrait pas
    /// désigner ses fichiers. Ajout de M8g.
    Uncopiable,
    /// Non écrite : `path`, dans la copie, est un autre système de fichiers, monté là. Ajout de M8g.
    Mount { path: String },
}
