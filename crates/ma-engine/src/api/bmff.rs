//! Contrat MP4 (M8b Tâche 17) : arbre des boîtes (`boxes`), détail d'une boîte (`box_detail`),
//! octets d'une boîte (`box_bytes`), résumé (`mp4_summary`), échantillon d'une image
//! (`FrameData::mp4`). Ajouts v1 (le contrat ne fait que grandir).
//!
//! Une boîte est désignée par sa portée ([`BoxScopeRef`]) et son chemin de rangs (rang dans son
//! parent à chaque niveau, à partir de 0) ; ses offsets sont relatifs au début de la portée
//! (F25 : ceux d'une boîte de segment comptent depuis le début du segment, comme
//! `ReportRow::box_pos`).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{EventView, MsgRef, ParamValue, Severity, StreamKindName};

/// Boîtes rendues au plus par `boxes`.
pub const MAX_BOX_PAGE: u32 = 2_000;
/// Entrées de table rendues au plus par `box_detail`.
pub const MAX_BOX_ENTRIES: u32 = ma_bmff::MAX_TABLE_PAGE;
/// Octets rendus au plus par `box_bytes`.
pub const MAX_BOX_BYTES_PAGE: u32 = ma_bmff::HEX_PAGE;

/// Forme d'un fichier ISO BMFF.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum BmffKindName {
    /// MP4 (ISO) non fragmenté.
    Mp4,
    /// MOV (`QuickTime`).
    Mov,
    /// MP4 fragmenté (`mvex`, `moof`).
    Fragmented,
    /// Fragment seul, sans `moov`.
    Fragment,
}

/// Portée d'un chemin de boîtes : le fichier (pour une variante : la ressource virtuelle de ses
/// segments), un segment (ligne de la table d'une variante, ou fragment d'un fMP4 local), un
/// segment d'initialisation d'une variante.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BoxScopeRef {
    File,
    Segment { index: u32 },
    Init { index: u32 },
}

/// État d'une boîte dans l'arbre.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum BoxStateName {
    Ok,
    /// Coupée par la fin du fichier (ou de la portée).
    Truncated,
    /// Déborde de son parent.
    Overflow,
    /// Charge non parcourue : type hors du registre pour ce parent (type, offset et taille
    /// seulement).
    Opaque,
    /// Profondeur ou nombre de boîtes au-delà des limites de lecture.
    LimitReached,
    /// Ajout (M8b, Tâche 19) : reste d'une région qui ne se lit pas en boîtes (taille annoncée
    /// inférieure à l'en-tête, ou en-tête illisible) ; rendu `opaque` avant cet ajout.
    Invalid,
}

/// Ce que le registre sait d'une boîte.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum BoxKnownName {
    /// Décodée champ par champ.
    Decoded,
    /// Au registre (nom, norme), sans décodeur.
    Recognized,
    Unknown,
}

/// Boîte d'un niveau de l'arbre.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct BoxView {
    /// Chemin de rangs depuis la portée.
    pub path: Vec<u32>,
    /// Type (quatre caractères, octets non imprimables en `\xNN`).
    pub kind: String,
    /// Nom au registre.
    pub name: Option<String>,
    pub known: BoxKnownName,
    #[ts(type = "number")]
    pub offset: u64,
    #[ts(type = "number")]
    pub size: u64,
    pub header_len: u8,
    pub has_children: bool,
    pub state: BoxStateName,
    /// Boîte du chiffrement commun (entrée chiffrée, protection, informations auxiliaires).
    pub encrypted: bool,
    /// Note (marques, piste, nombre d'échantillons ou d'entrées, séquence) : clé `box-note-*`.
    pub note: Option<MsgRef>,
    /// Pire gravité des messages placés dans la boîte (descendants compris).
    pub led: Option<Severity>,
}

/// Page d'un niveau de l'arbre (au plus [`MAX_BOX_PAGE`] boîtes).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct BoxPage {
    pub boxes: Vec<BoxView>,
    /// D'autres boîtes suivent, non rendues.
    pub truncated: bool,
}

/// Champ décodé d'une boîte : nom de la norme, valeur ; note (clé `box-field-*` ou
/// `box-note-*`) et gravité du message qui le désigne.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct BoxFieldView {
    pub name: String,
    pub value: ParamValue,
    pub note: Option<MsgRef>,
    pub led: Option<Severity>,
}

/// Page d'une table d'entrées (au plus [`MAX_BOX_ENTRIES`] lignes).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct BoxEntriesView {
    /// Entrées annoncées.
    #[ts(type = "number")]
    pub total: u64,
    #[ts(type = "number")]
    pub from: u64,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<ParamValue>>,
}

/// Détail d'une boîte (`box_detail`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct BoxDetail {
    pub kind: String,
    pub name: Option<String>,
    /// Norme qui la définit.
    pub spec: Option<String>,
    pub known: BoxKnownName,
    pub state: BoxStateName,
    #[ts(type = "number")]
    pub offset: u64,
    #[ts(type = "number")]
    pub size: u64,
    pub header_len: u8,
    /// Taille sur 64 bits.
    pub large: bool,
    pub version: Option<u8>,
    pub flags: Option<u32>,
    pub fields: Vec<BoxFieldView>,
    pub entries: Option<BoxEntriesView>,
    /// Événements portés par la boîte (`emsg`).
    pub events: Vec<EventView>,
    /// Message placé à l'offset de la boîte (rang `seq` du rapport).
    #[ts(type = "number | null")]
    pub message: Option<u64>,
}

/// Octets d'une boîte (`box_bytes`), en hexadécimal (au plus [`MAX_BOX_BYTES_PAGE`] octets).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BoxBytes {
    /// Depuis le 1er octet de la boîte (en-tête compris).
    #[ts(type = "number")]
    pub from: u64,
    /// Taille de la boîte.
    #[ts(type = "number")]
    pub total: u64,
    pub hex: String,
}

/// Piste du résumé MP4.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct Mp4TrackRow {
    pub track_id: u32,
    pub kind: StreamKindName,
    pub handler: String,
    pub codec: Option<String>,
    pub duration_s: Option<f64>,
    #[ts(type = "number")]
    pub samples: u64,
    /// Débit moyen (octets des échantillons sur la durée), bits par seconde.
    #[ts(type = "number | null")]
    pub mean_bps: Option<u64>,
    pub encrypted: bool,
    /// Ajout v1 (M8b, Tâche 18) : timescale de la piste (`mdhd`) ; absent pour une piste d'un
    /// fragment seul (sans `moov`).
    #[ts(optional = nullable)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timescale: Option<u32>,
    /// Ajout v1 (M8b, Tâche 18) : entrées de la liste d'édition (`edts/elst`, 0 sans liste) ;
    /// absent sans `moov`.
    #[ts(optional = nullable)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edits: Option<u32>,
}

/// Fragments du résumé MP4 : nombre, durées extrêmes, `sidx` vu, marque CMAF.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct Mp4FragmentSummary {
    pub count: u32,
    pub min_s: Option<f64>,
    pub max_s: Option<f64>,
    pub sidx: bool,
    pub cmaf: bool,
    /// Ajout v1 (M8b, Tâche 18) : discontinuités de `tfdt` relevées (messages `mp4-tfdt-gap`
    /// des analyses courantes).
    #[ts(optional = nullable, type = "number | null")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tfdt_gaps: Option<u64>,
    /// Ajout v1 (M8b, Tâche 18) : événements relevés (`emsg`, `emib` ; d'une variante, aussi
    /// ceux de son manifeste).
    #[ts(optional = nullable, type = "number | null")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub events: Option<u64>,
}

/// Disposition des boîtes de premier niveau d'un fichier MP4 (`Mp4Summary::layout`) : `moov`
/// (offset, taille, placé après un `mdat` : fichier sans `+faststart`) et `mdat` (nombre, taille
/// totale ; d'un MP4 fragmenté, ceux d'avant le `moov` seulement).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct Mp4Layout {
    #[ts(type = "number | null")]
    pub moov_offset: Option<u64>,
    #[ts(type = "number | null")]
    pub moov_size: Option<u64>,
    pub moov_after_mdat: bool,
    pub mdat_count: u32,
    #[ts(type = "number")]
    pub mdat_bytes: u64,
}

/// Résumé d'un MP4 (`mp4_summary`) : pistes (sans la pseudo-piste des événements), fragments.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct Mp4Summary {
    pub kind: BmffKindName,
    pub tracks: Vec<Mp4TrackRow>,
    pub fragments: Option<Mp4FragmentSummary>,
    /// Échantillons des `traf` d'aucune piste suivie (`track_ID` absent du film, ou au-delà de
    /// la limite de pistes) ; `None` s'il n'y en a pas.
    pub untracked: Option<Mp4Untracked>,
    /// Ajout v1 (M8b, Tâche 18) : disposition des boîtes de premier niveau du fichier ; absent
    /// pour un fragment seul (aucun `moov`) ; d'une variante fMP4, celle de sa ressource lue
    /// (segment d'initialisation en tête : son `moov`, aucun `mdat` compté).
    #[ts(optional = nullable)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<Mp4Layout>,
}

/// Échantillons comptés hors des pistes (`Mp4Summary::untracked`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct Mp4Untracked {
    #[ts(type = "number")]
    pub trafs: u64,
    #[ts(type = "number")]
    pub samples: u64,
    #[ts(type = "number")]
    pub bytes: u64,
}

/// Échantillon MP4 d'une image (`FrameData::mp4`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct Mp4SampleView {
    pub track_id: u32,
    /// Numéro de l'échantillon, à partir de 1.
    pub sample: u32,
    /// Temps de décodage, en timescale de la piste.
    #[ts(type = "number")]
    pub dts: i64,
    pub timescale: u32,
    pub cts_offset: i32,
    #[ts(type = "number")]
    pub offset: u64,
    pub size: u32,
    /// Morceau (`stco`, à partir de 1) d'un MP4 non fragmenté.
    pub chunk: Option<u32>,
    /// Fragment (rang à partir de 0, celui de `segments`) d'un MP4 fragmenté.
    pub fragment: Option<u32>,
}
