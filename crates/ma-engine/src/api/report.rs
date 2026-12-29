//! Rapport (RPT.TABLE.01) : pages filtrées, par curseur (`seq`) ou par rang, compteurs et groupes
//! des analyses courantes, messages d'une image, image d'un message (RPT.NAV.01, côté moteur).
//!
//! Une ligne porte les six colonnes du tableau : Type (`severity`), Famille (`family`),
//! Sous-famille (`sub_family`), Image (`frame`), Position (`offset`, octet) et Description
//! (`description`, identifiant Fluent et paramètres : aucun texte).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{ArrivalSource, ManifestPos, MsgRef, Severity, TrIndicatorCode, TrPriority};

/// Lignes au plus par page (`report_page`, `report_of_frame`) : une page différée est gardée par
/// sa tâche jusqu'à `job_result`, elle reste donc petite.
pub const MAX_PAGE: u32 = 500;

/// Groupes au plus rendus par `report_groups` (les premiers par première occurrence) : une
/// réponse différée est gardée par sa tâche, elle reste petite. Les clés `(id, pid)` d'un fichier
/// réel sont bien moins nombreuses.
pub const MAX_GROUPS: u32 = 1_000;

/// Famille d'un message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum FamilyName {
    File,
    Transport,
    Video,
    Decode,
    /// Contrôles ETSI TR 101 290 (sous-famille : priorité de l'indicateur, « p1 » ou « p2 » ;
    /// indicateur : `ReportRow::indicator`).
    Tr101290,
    /// Syntaxe vidéo (sous-famille : la norme, « h264 », « hevc » ou « mpeg2 »).
    Syntax,
    /// Manifestes HLS (sous-famille : « Parsing » pour la lecture et la syntaxe).
    Hls,
    /// Ajout v1 (M8b, MP4.CHECK.01) : fichiers MP4, MOV, fMP4 (sous-familles « Structure »,
    /// « Samples », « Fragments », « Cmaf » ; position : `ReportRow::box_pos`).
    Mp4,
    /// Ajout v1 (M8d, DASH.CHECK.01) : manifestes MPEG-DASH (sous-familles « Mpd », « Period »,
    /// « Addressing », « `SegmentTimeline` », « Profile », « Reachability », « Alignment »,
    /// « Declared », « Events », « Protection », « Live »).
    Dash,
}

/// Position d'un message MP4 dans l'arbre des boîtes (MP4.CHECK.01) : chemin de la boîte en
/// cause (« `moov/trak[1]/mdia/minf/stbl/stsz` », rangs entre crochets quand ils sont non nuls)
/// et son offset. Le segment éventuel est celui de `ReportRow::segment` (son rang), jamais répété
/// ici ; `unit` en donne le numéro à montrer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BoxPosView {
    pub path: String,
    /// Offset de la boîte : relatif au début du segment de `ReportRow::segment` s'il y en a un,
    /// absolu sinon.
    #[ts(type = "number")]
    pub offset: u64,
    /// Ajout v1 (M8b, Tâche 19) : segment de `ReportRow::segment` tel qu'il se montre
    /// (« seg. 392 + 0x9C », « fragment 4 + 0x9C ») ; absent avec `ReportRow::segment`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub unit: Option<SegmentUnit>,
}

/// Segment d'une position MP4 : segment d'une variante (numéro de séquence de sa table) ou
/// fragment d'un fMP4 local (`sequence_number` de son `mfhd`, sinon son rang), comme dans la
/// table des segments. DASH : `$Number$`, sinon `$Time$`, sinon rang dans sa Period (à partir de
/// 0), avec la Period.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SegmentUnit {
    pub kind: SegmentUnitKind,
    #[ts(type = "number")]
    pub number: u64,
    /// Ajout v1 (M8d, DASH) : Period du segment (rang à partir de 0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub period: Option<u32>,
}

/// Nature d'un [`SegmentUnit`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SegmentUnitKind {
    Segment,
    Fragment,
}

/// PID retenu par un filtre.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PidFilter {
    Pid {
        pid: u16,
    },
    /// Messages sans PID.
    None,
}

/// Filtre du rapport : chaque liste vide ne filtre pas ; les critères se combinent par ET, les
/// valeurs d'une même liste par OU. `text` : recherche dans le texte rendu dans la langue des
/// réglages (mots en préfixe, par ET, accents ignorés). Toujours restreint aux analyses
/// courantes (l'indexation et la dernière analyse de chaque genre). Champ absent du JSON : sa
/// valeur par défaut (liste vide, pas de texte).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct ReportFilter {
    #[ts(optional = nullable)]
    pub severities: Vec<Severity>,
    #[ts(optional = nullable)]
    pub families: Vec<FamilyName>,
    #[ts(optional = nullable)]
    pub sub_families: Vec<String>,
    #[ts(optional = nullable)]
    pub pids: Vec<PidFilter>,
    /// Identifiants Fluent.
    #[ts(optional = nullable)]
    pub ids: Vec<String>,
    #[ts(optional = nullable)]
    pub text: Option<String>,
    /// Ajout v1 (M8a, Tâche 17c, UI.MANIFEST.01) : messages de cette ligne de cette playlist
    /// seulement (ceux dont `ReportRow::manifest` la désigne). Les compteurs gardent la sourdine
    /// de la ligne (`muted` : ses occurrences non enregistrées ; groupes : `total` les compte) :
    /// enregistrés plus en sourdine égalent le compteur de la ligne dans `ManifestLine`.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub manifest: Option<ManifestPos>,
}

/// Début d'une page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ReportFrom {
    /// Premières lignes.
    Start,
    /// Dernières lignes.
    End,
    /// Lignes de `seq` strictement supérieur.
    After {
        #[ts(type = "number")]
        seq: u64,
    },
    /// Lignes de `seq` strictement inférieur (les plus proches).
    Before {
        #[ts(type = "number")]
        seq: u64,
    },
    /// À partir de la ligne de rang `row` sous le filtre (0 : la première) : position d'une
    /// barre de défilement.
    Row {
        #[ts(type = "number")]
        row: u64,
    },
}

/// Image d'un message : `decode_idx` dans la piste `video` (identifiant des requêtes d'image) ;
/// `pres_idx` tant que l'image n'est pas publiée : `None`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct FrameRef {
    pub video: u32,
    pub decode_idx: u32,
    pub pres_idx: Option<u32>,
}

/// Cause d'une occurrence TR 101 290.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CauseRef {
    /// L'occurrence de l'indicateur `indicator` au paquet `packet`.
    Indicator {
        indicator: TrIndicatorCode,
        #[ts(type = "number")]
        packet: u64,
    },
    /// Octets perdus dans le transport, au paquet `packet`.
    TransportLoss {
        #[ts(type = "number")]
        packet: u64,
    },
}

/// Ligne du rapport.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct ReportRow {
    /// Identifiant du message (croissant dans l'ordre d'arrivée, avec des trous).
    #[ts(type = "number")]
    pub seq: u64,
    /// Analyse du message (0 : indexation).
    pub run: u32,
    pub severity: Severity,
    pub family: FamilyName,
    pub sub_family: String,
    /// Indicateur TR 101 290 d'un message de cette famille ; `None` pour les autres messages
    /// (et les informations TR). Identifiant, pas texte à afficher.
    pub indicator: Option<TrIndicatorCode>,
    /// Priorité de `indicator` (la sous-famille `sub_family` de la ligne, typée) ; `None` avec
    /// lui.
    pub tr_priority: Option<TrPriority>,
    /// Colonne « Image » ; `None` pour un message global ou une position sans image.
    pub frame: Option<FrameRef>,
    /// Colonne « Position » : octet du fichier.
    #[ts(type = "number | null")]
    pub offset: Option<u64>,
    /// Colonne « Description ».
    pub description: MsgRef,
    pub pid: Option<u16>,
    /// Numéro du paquet (rang dans le fichier, à partir de 0).
    #[ts(type = "number | null")]
    pub packet: Option<u64>,
    pub program: Option<u16>,
    /// Instant d'arrivée, en ticks de 27 MHz. Toute heure d'arrivée est **estimée** d'après les
    /// PCR (l'outil n'en lit aucune dans le fichier) : voir `RootInfo::TransportStream.arrival`.
    #[ts(type = "number | null")]
    pub arrival: Option<i64>,
    pub cause: Option<CauseRef>,
    /// Présent si le **contrôle** qui a levé ce message dépend de l'heure d'arrivée (1.3, 1.5,
    /// 1.6, 2.6, 2.3a, 2.5) : il dit l'origine de cette heure, aujourd'hui toujours estimée
    /// d'après les PCR (`RootInfo::TransportStream.arrival`). Absent si le contrôle n'en dépend
    /// pas, même quand `arrival` est renseigné (cette heure-là est estimée elle aussi, mais le
    /// verdict ne la lit pas) ; absent aussi d'un 2.6 confirmé sans aucune base de temps
    /// (RPT.ARRIVAL.01, ajout v1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub arrival_source: Option<ArrivalSource>,
    /// Ajout v1 (M8a, RPT.POS.01) : segment de la variante (rang dans la table) du message,
    /// d'après sa position ou son paramètre `segment` ; absent hors OTT.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub segment: Option<u32>,
    /// Ajout v1 (M8a, RPT.POS.01) : playlist et ligne d'un message de manifeste (paramètres
    /// `playlist` et `line`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub manifest: Option<ManifestPos>,
    /// Ajout v1 (M8b, MP4.CHECK.01) : boîte d'un message MP4 (paramètre de contexte `box` et
    /// position du message) ; colonne Position « chemin @ 0x… » ou « seg. n + 0x… ».
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub box_pos: Option<BoxPosView>,
    /// Ajout v1 (M8f) : clé Fluent de la piste de solution, sans paramètre ; absente si le message n'en a
    /// pas.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub hint: Option<String>,
}

/// Page du rapport.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct ReportPage {
    /// Par `seq` croissant.
    pub rows: Vec<ReportRow>,
    /// Lignes sous le filtre.
    #[ts(type = "number")]
    pub total: u64,
    /// Rang de la 1re ligne, pour `Start` et `Row`.
    #[ts(type = "number | null")]
    pub first_row: Option<u64>,
    /// Analyses dont viennent les lignes : l'indexation (0) et l'analyse courante de chaque
    /// genre, par numéro croissant.
    pub runs: Vec<u32>,
}

/// Groupe de messages d'une même clé `(id, pid)` (RPT.GROUP.01) : gravité et famille de sa
/// première occurrence ; `stored` messages enregistrés sur `total` occurrences (sourdine) ;
/// `first_seq` : premier message enregistré (où naviguer), `None` si tous sont en sourdine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ReportGroup {
    pub id: String,
    pub pid: Option<u16>,
    pub severity: Severity,
    pub family: FamilyName,
    #[ts(type = "number")]
    pub stored: u64,
    #[ts(type = "number")]
    pub total: u64,
    #[ts(type = "number | null")]
    pub first_seq: Option<u64>,
}

/// Groupes du rapport (`Engine::report_groups`) : les `MAX_GROUPS` premiers par première
/// occurrence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ReportGroups {
    pub groups: Vec<ReportGroup>,
    /// D'autres groupes suivent, au-delà de `MAX_GROUPS`.
    pub truncated: bool,
    /// Analyses dont viennent les groupes (comme `ReportPage::runs`).
    pub runs: Vec<u32>,
}

/// Messages de l'image `decode_idx` de la piste `video` (`Engine::report_of_frame`, rappelées
/// comme dans les autres réponses par image), par `seq` : exactement ceux dont `ReportRow::frame`
/// est cette image (rattachés à l'image, ou situés par leur seule position dans un programme
/// dont `video` est la vidéo par défaut).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct ReportOfFrame {
    pub video: u32,
    pub decode_idx: u32,
    pub rows: Vec<ReportRow>,
    /// D'autres messages de l'image suivent, au-delà de `limit`.
    pub more: bool,
}

/// Langue d'un rendu Fluent côté moteur (recherche, exports texte).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Locale {
    Fr,
    En,
}
