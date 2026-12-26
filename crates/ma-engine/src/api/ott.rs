//! Sources OTT (M8a) : table des segments, événements, marques de la barre de position, texte
//! des manifestes, résumé des variantes, alignement des segments entre variantes, espace de
//! travail. Tous ces types sont des ajouts v1 (le contrat ne fait que grandir).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::NodeState;

/// État d'un segment de la table (`SEG.TABLE.01`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SegmentStateName {
    /// Pas encore lu.
    Unread,
    /// Dans le cache de l'espace de travail.
    Cached,
    /// Lu, plus en cache.
    Read,
    /// Injoignable : `SegmentView.error` dit pourquoi.
    Missing,
}

/// Marque d'un segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SegmentMarkName {
    /// `EXT-X-DISCONTINUITY`.
    Discontinuity,
    /// Changement de section d'initialisation (jamais en M8a : TS seul).
    InitChange,
    /// Changement de période (DASH, M8d).
    PeriodChange,
    /// Suit un segment absent.
    AfterMissing,
}

/// Ligne de l'onglet Segments.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct SegmentView {
    /// Rang dans la table (à partir de 0).
    pub index: u32,
    /// Numéro de séquence (média séquence HLS).
    #[ts(type = "number")]
    pub seq: u64,
    /// URI résolue, entière (identifiants et chaîne de requête compris).
    pub uri: String,
    /// Segment reconstitué (absent de la playlist, HLS.RECON.07).
    pub reconstructed: bool,
    /// Début dans la variante (s) : déclaré (somme des `EXTINF`) ; `None` pour un segment
    /// reconstitué dont le début n'est pas encore connu.
    pub start_s: Option<f64>,
    /// Durée (s) : `EXTINF` d'un segment listé ; mesurée (`measured`) pour un reconstitué
    /// indexé ; `None` sinon.
    pub duration_s: Option<f64>,
    /// `duration_s` est mesurée (segment reconstitué), pas déclarée.
    pub measured: bool,
    /// Taille (octets) ; `None` tant qu'elle n'est pas connue.
    #[ts(type = "number | null")]
    pub size: Option<u64>,
    pub state: SegmentStateName,
    /// Échec d'un segment `missing` : statut HTTP (« 404 ») ou genre (`timeout`,
    /// `unreachable`, `certificate`, `protocol`, `too_large`, `cancelled`, `refused`).
    pub error: Option<String>,
    /// État agrégé du segment (messages qu'il porte).
    pub led: NodeState,
    #[ts(type = "number")]
    pub errors: u64,
    #[ts(type = "number")]
    pub warnings: u64,
    /// Événements du segment (d'octets et de manifeste).
    pub events: u32,
    /// 1re image (ordre de décodage, piste montrée) qui commence dans le segment ; `None` tant
    /// qu'aucune n'est indexée.
    pub first_frame: Option<u32>,
    pub marks: Vec<SegmentMarkName>,
}

/// Page de la table des segments (`Engine::segments`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct SegmentPage {
    /// Segments de la table.
    pub total: u32,
    pub rows: Vec<SegmentView>,
}

/// Paquet marquant d'un segment TS (PAT et PMT en tête, paquets d'événements).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct PsiPacketView {
    /// Octet du paquet dans la ressource virtuelle.
    #[ts(type = "number")]
    pub offset: u64,
    /// Rang du paquet dans la ressource virtuelle.
    #[ts(type = "number")]
    pub packet: u64,
    /// PID du paquet (`u32` : numéro de piste d'une source d'octets, sans troncature).
    pub pid: u32,
    /// Nom normatif : « PAT », « PMT », « SCTE-35 », « ID3 ».
    pub table: String,
    /// `version_number` d'une section ; `None` pour un PES.
    pub version: Option<u8>,
}

/// Détail d'un segment (`Engine::segment_detail`) : paquets marquants (les 64 premiers) et
/// événements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct SegmentDetail {
    pub index: u32,
    pub psi: Vec<PsiPacketView>,
    pub events: Vec<EventView>,
    /// Ajout v1 (M8b) : premier niveau des boîtes du segment (fMP4 ; absent pour un TS).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub boxes: Option<super::BoxPage>,
}

/// Genre d'un événement (`SEG.EVENT`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum EventKindName {
    /// PES ID3 (métadonnées temporisées HLS).
    Id3,
    /// Section SCTE-35 (non décodée).
    Scte35Section,
    /// `EXT-X-DATERANGE`.
    HlsDateRange,
    /// `EXT-X-CUE-OUT`, `EXT-X-CUE-OUT-CONT`, `EXT-X-CUE-IN`.
    HlsCue,
    /// Boîte `emsg` d'un MP4 fragmenté (versions 0 et 1).
    Emsg,
    /// `emib` d'une piste d'événements MP4 (`evte`).
    Emib,
    /// Ajout v1 (M8d) : `Event` d'un `EventStream` d'un MPD (données non décodées).
    DashEvent,
}

/// Source d'un événement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EventSourceView {
    /// Porté par les octets : paquet de début `offset` (ressource virtuelle), piste `track`
    /// (PID d'un TS ; `track_ID` d'un MP4 en M8b, sur 32 bits).
    Bytes {
        #[ts(type = "number")]
        offset: u64,
        track: u32,
    },
    /// Déclaré par la ligne `line` (à partir de 1) de la playlist média.
    Manifest { line: u32 },
    /// Ajout v1 (M8d) : `Event` de rang `event` de l'`EventStream` de rang `stream` de la Period de
    /// rang `period` (à partir de 0 ; `stream` compte ceux de la Period, puis ceux de ses
    /// `AdaptationSet`), à la ligne `line` (à partir de 1) du MPD.
    DashEvent {
        period: u32,
        stream: u32,
        event: u32,
        line: u32,
    },
}

/// Événement relevé.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct EventView {
    /// Rang (à partir de 1), ordre de relevé.
    #[ts(type = "number")]
    pub seq: u64,
    pub kind: EventKindName,
    pub source: EventSourceView,
    /// Segment de la table : par l'octet (événement d'octets), par la balise (manifeste) ;
    /// `None` hors de la table ou pour un événement non placé.
    pub segment: Option<u32>,
    /// Image (ordre de décodage, piste montrée) : TS, celle qui commence au plus tard à l'octet
    /// de l'événement ; MP4 (`emsg`, `emib`), celle de l'alignement qui porte son instant dans
    /// sa période (`None` non placé) ; `Event` d'un MPD : celle affichée à son instant (`None` non
    /// placé, segment absent ou image pas encore indexée) ; `None` pour une balise d'une playlist HLS.
    pub frame: Option<u32>,
    /// Instant dans la variante (s) : événement de manifeste placé ; PTS de l'unité (s) pour
    /// un événement d'octets TS ; instant de l'événement dans l'horloge commune (s) pour un
    /// événement MP4.
    pub time_s: Option<f64>,
    pub duration_s: Option<f64>,
    pub scheme: Option<String>,
    pub value: Option<String>,
    pub id: Option<String>,
    /// Charge utile en hexadécimal (coupée à `MAX_EVENT_PAYLOAD` octets).
    pub payload_hex: String,
    /// Placé dans le temps ; faux : gardé dans la liste, « non placé ».
    pub placed: bool,
    /// `timescale` de l'événement MP4 (`emsg` : le sien ; `emib` : celui de sa piste,
    /// MP4.EVENT.01) ou de l'`EventStream` d'un MPD ; absent pour un événement TS ou d'une playlist
    /// HLS.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub timescale: Option<u32>,
}

/// Page des événements (`Engine::events`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct EventPage {
    /// Événements sous le filtre.
    #[ts(type = "number")]
    pub total: u64,
    pub rows: Vec<EventView>,
    /// Ajout v1 (M8b, Tâche 19) : rang (à partir de 1, dans l'ordre demandé) de la 1re ligne,
    /// rendu pour une page demandée par `EventsRequest::at_seq` ; absent si l'événement n'est
    /// pas dans la liste.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub from: Option<u64>,
}

/// Ajout v1 (M8b, Tâche 19) : ordre de la liste des événements.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum EventOrder {
    /// Ordre de relevé (`seq`) : `from` est un `seq`.
    #[default]
    Seq,
    /// Instant affiché croissant (`EventView::time_s`), ceux sans instant en dernier, `seq` à
    /// égalité : `from` est un rang (à partir de 1).
    Time,
}

/// Case de la barre de position qui porte des événements.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
pub struct OttEventBucket {
    /// Position de la case (fraction de la ressource virtuelle, par octet).
    pub fraction: f64,
    pub count: u32,
    /// 1er événement de la case : cible du clic.
    #[ts(type = "number")]
    pub seq: u64,
    /// Au moins un événement de manifeste dans la case.
    pub manifest: bool,
}

/// Marques de la barre de position d'une variante (`Engine::ott_marks`) : fractions de la
/// ressource virtuelle (par octet), dans les mêmes cases que `markerBuckets`
/// (`app/src/components/PositionBar/position.ts`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct OttMarks {
    /// Limites entre segments (une de moins que de segments).
    pub boundaries: Vec<f64>,
    /// Cases qui portent des événements, dans l'ordre.
    pub events: Vec<OttEventBucket>,
    /// Zones `[début, fin)` des segments reconstitués, à teinter (HLS.RECON.07).
    pub reconstructed: Vec<(f64, f64)>,
}

/// Playlist d'un manifeste.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ManifestRef {
    /// Playlist maître.
    Master,
    /// Playlist média de la variante `variant` (rang dans le maître).
    Variant { variant: u32 },
    /// Playlist média du rendu `rendition` (rang dans le maître).
    Rendition { rendition: u32 },
}

/// Position d'un message de manifeste : playlist et ligne (à partir de 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ManifestPos {
    pub playlist: ManifestRef,
    pub line: u32,
}

/// Nature d'une ligne de `ManifestText`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ManifestLineKind {
    /// Ligne du texte d'origine, à ce numéro (à partir de 1).
    Original { line: u32 },
    /// Ligne insérée pour le segment reconstitué `segment` (rang dans la table) : `#EXTINF`
    /// (durée mesurée, ou vide tant qu'elle ne l'est pas) puis son URI.
    Reconstructed { segment: u32 },
}

/// Ligne du texte d'une playlist, avec les messages qui la citent : `errors`, `warnings` et
/// `infos` comptent toutes les occurrences du contrôle, enregistrées au rapport ou en sourdine
/// (le rapport filtré sur la ligne en montre la somme : lignes plus `muted`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ManifestLine {
    pub kind: ManifestLineKind,
    pub text: String,
    pub errors: u32,
    pub warnings: u32,
    pub infos: u32,
}

/// Texte d'une playlist (`Engine::manifest_text`) : texte d'origine intact, lignes
/// reconstituées insérées à leur place (HLS.RECON.07).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ManifestText {
    pub uri: String,
    pub lines: Vec<ManifestLine>,
    /// Copie locale (`NET.DL.02`) : la playlist a un texte d'origine (`<nom>.orig`), que
    /// `manifest_text` rend avec `original` (« Voir l'original » de la vue Manifeste) ; absent
    /// ou `false` sinon. Ajout de la Tâche 9d (M8c).
    #[serde(default)]
    #[ts(optional = nullable)]
    pub has_original: Option<bool>,
}

/// Format d'un manifeste.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum OttFormatName {
    Hls,
}

/// Genre d'un rendu (`EXT-X-MEDIA:TYPE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum RenditionKindName {
    Audio,
    Video,
    Subtitles,
    ClosedCaptions,
}

/// Ligne d'une variante du résumé des variantes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct VariantSummaryRow {
    pub variant: u32,
    /// Libellé technique (résolution, sinon débit ; jamais traduit).
    pub label: String,
    #[ts(type = "number | null")]
    pub bandwidth: Option<u64>,
    pub resolution: Option<(u32, u32)>,
    pub codecs: Option<String>,
    /// Segments listés.
    pub segments: u32,
    /// Durée listée (somme des `EXTINF`, s).
    pub listed_s: f64,
    /// Durée **mesurée** des segments reconstitués (s) ; `None` tant qu'elle n'est pas mesurée
    /// (jamais une estimation présentée comme mesure ; M8a ne la mesure pas encore).
    #[ts(optional = nullable)]
    #[serde(default)]
    pub reconstructed_s: Option<f64>,
    pub led: NodeState,
    #[ts(type = "number")]
    pub errors: u64,
    #[ts(type = "number")]
    pub warnings: u64,
    pub encrypted: bool,
    /// Playlist injoignable : comme `SegmentView.error`.
    pub error: Option<String>,
    /// Variante de la session ouverte.
    pub analyzed: bool,
    /// Segments hors tolérance de l'alignement (contrôle de fond).
    pub misaligned: u32,
}

/// Ligne d'un rendu du résumé.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct RenditionSummaryRow {
    pub rendition: u32,
    pub kind: RenditionKindName,
    pub name: String,
    pub language: Option<String>,
    pub group_id: String,
    pub led: NodeState,
    pub analyzed: bool,
}

/// Résumé des variantes et rendus du manifeste (`Engine::variants`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct VariantsSummary {
    pub variants: Vec<VariantSummaryRow>,
    pub renditions: Vec<RenditionSummaryRow>,
    /// Tolérance de l'alignement des segments en vigueur (ms ; 0 : automatique).
    pub tolerance_ms: f64,
}

/// Ligne de l'alignement des segments entre variantes : une séquence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct AlignmentRow {
    #[ts(type = "number")]
    pub seq: u64,
    /// Hors de la fenêtre listée par la variante de base.
    pub reconstructed: bool,
    /// 1er PTS mesuré (s), par colonne (ordre de `AlignmentPage.variants`).
    pub starts_s: Vec<Option<f64>>,
    /// Écart au début du segment de la variante de base (ms), par colonne.
    pub offsets_ms: Vec<Option<f64>>,
    pub out_of_tolerance: Vec<bool>,
}

/// Page de l'alignement des segments entre variantes (`Engine::segment_alignment`,
/// HLS.CHECK.07). N'a rien à voir avec l'alignement des pistes d'un programme sur une image.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct AlignmentPage {
    /// Une colonne par playlist vidéo distincte : sa 1re variante.
    pub variants: Vec<u32>,
    /// Autres variantes de la playlist de chaque colonne (mêmes mesures).
    pub shared: Vec<Vec<u32>>,
    /// Variante de base (1re variante vidéo analysable).
    pub base: u32,
    /// Séquences mesurées.
    pub total: u32,
    pub rows: Vec<AlignmentRow>,
    /// Tolérance en vigueur (ms ; 0 : automatique, demi-durée d'image).
    pub tolerance_ms: f64,
}

/// Occupation de l'espace de travail (`Engine::workspace_usage`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct WorkspaceUsageView {
    /// Octets des bases et caches du dossier, toutes instances comprises.
    #[ts(type = "number")]
    pub used_bytes: u64,
    /// Borne de l'instance (`workspace.max_size_mib`).
    #[ts(type = "number | null")]
    pub max_bytes: Option<u64>,
    #[ts(type = "number | null")]
    pub free_disk_bytes: Option<u64>,
    /// « Vider l'espace de travail » permis : aucun contenu ouvert (WORK.EMPTY.01).
    pub can_empty: bool,
}

/// Bilan de `Engine::empty_workspace`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct CleanupSummary {
    pub removed_files: u32,
    #[ts(type = "number")]
    pub freed_bytes: u64,
}

/// Segment d'une image (`FrameData.segment`, SEG.TABLE.03).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SegmentBrief {
    pub index: u32,
    #[ts(type = "number")]
    pub seq: u64,
    pub uri: String,
}

/// Genre d'échec réseau (`ApiError::Io.net`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum NetErrorName {
    Unreachable,
    Timeout,
    /// Statut HTTP d'échec (`NetFailure.status`).
    Status,
    Certificate,
    Protocol,
    TooLarge,
    Cancelled,
    /// URI refusée sans requête (un manifeste distant ne désigne que du HTTP(S)).
    Refused,
}

/// Échec réseau d'une ouverture ou d'une lecture (`ApiError::Io.net`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct NetFailure {
    pub kind: NetErrorName,
    /// Statut HTTP pour `status`.
    pub status: Option<u16>,
    /// URL entière (identifiants et chaîne de requête compris).
    pub url: String,
}
