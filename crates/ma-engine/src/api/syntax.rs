//! Syntaxe d'une image (arbres des jeux en vigueur et des unités), données Séquence et Image,
//! statistiques de la piste, alignement des autres pistes.
//!
//! Chaque type de `ma-core::syntax` et de `ma-core::track` a ici son miroir, champ pour champ,
//! noms des champs gardés : structures en `…View`, énumérations en `…Name`. Aucune chaîne n'est
//! un texte : noms d'éléments de norme, noms normatifs (`InterpView::Name`, `nal_unit_name`, non
//! traduits) et messages (`MsgRef`).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{
    CodecName, EventView, LeadingName, MsgRef, ParamSetName, PictureKind, RapName, SegmentBrief,
    Severity,
};

/// Interprétation d'une valeur lue : nom normatif non traduit (« High »), ou message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum InterpView {
    Name { name: String },
    Msg { message: MsgRef },
}

/// Valeur d'un champ. `U` est un `number` en TypeScript : une valeur au-delà de 2^53 (champ
/// de 64 bits lu d'un flux hostile) y perd sa précision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum NodeValue {
    U {
        #[ts(type = "number")]
        value: u64,
    },
    S {
        #[ts(type = "number")]
        value: i64,
    },
    Flag {
        value: bool,
    },
    /// Champ non détaillé (`slice_data`, charge d'une SEI listée, suite d'un arbre borné).
    Opaque,
}

/// Nœud d'un arbre aplati (ordre de lecture, parent avant enfants). Offsets en bits depuis le
/// début de l'unité désemballée (sans ses octets d'émulation).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct SyntaxNodeView {
    /// Nom de l'élément de syntaxe de la norme.
    pub name: String,
    /// Indices du champ ou du groupe (`offset_for_ref_frame[i]`), au plus 3.
    pub idx: Vec<u32>,
    #[ts(type = "number")]
    pub bit_offset: u64,
    #[ts(type = "number")]
    pub bit_len: u64,
    /// `None` pour un groupe.
    pub value: Option<NodeValue>,
    pub interp: Option<InterpView>,
    /// Règle violée : message à paramètres `clause`, `value`. `value` est la valeur fautive d'un
    /// champ (`Int`, ou `UInt` pour un champ non signé au-delà de `i64::MAX`) ; sur un groupe
    /// (`value` du nœud absente), il ne veut rien dire (0 quand aucune faute de la règle ne porte
    /// de valeur pour lui, par exemple un groupe traversé par un arrêt de lecture, dont la faute
    /// est celle de la règle qui a arrêté).
    pub fault: Option<MsgRef>,
    /// Autres règles violées par le nœud que celle de `fault` (un nœud ne garde que la dernière
    /// règle posée), une par règle, dans l'ordre où elles ont été relevées, mêmes paramètres que
    /// `fault`. Champ : fautes relevées à son bit de début, sauf celles posées sur un groupe qui
    /// commence au même bit (avant son premier champ). Groupe : toutes les règles posées sur lui
    /// avant son premier champ. Vide pour un nœud sans `fault`.
    pub more_faults: Vec<MsgRef>,
    /// Gravité la plus haute des règles du nœud (`fault` et `more_faults`) ; `None` sans faute.
    pub severity: Option<Severity>,
    /// Rangs des enfants dans `nodes` : `[first, end)` (tout le sous-arbre, contigu ; vide pour
    /// une feuille).
    pub children: (u32, u32),
    /// `Some(true)` : nœud d'un jeu de paramètres **inséré** par la conversion d'un échantillon
    /// MP4/MOV en Annex B (jeu de l'entrée d'échantillon, `avcC`/`hvcC`, pas lu dans le flux à
    /// cette place) ; `None` partout ailleurs (TS, ES brut, unités lues dans l'échantillon),
    /// alors omis (un champ par nœud : les réponses des autres formats restent inchangées).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub inserted: Option<bool>,
}

/// Fin de la lecture d'une unité.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum TreeEnd {
    Complete,
    /// Borne d'octets atteinte (unité gardée en partie).
    Cut,
    Truncated,
    Unreadable,
}

/// Arbre d'une unité.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct UnitTreeView {
    pub nodes: Vec<SyntaxNodeView>,
    pub end: TreeEnd,
    /// Octets de l'unité dans le flux, octets d'émulation compris.
    pub stream_len: u32,
    /// Arbre borné : suite en feuilles opaques.
    pub capped: bool,
    /// Positions des octets d'émulation (`0x03` de `00 00 03`, H.264 et HEVC) retirés avant la
    /// lecture, croissantes : en octets depuis le 1er octet de l'unité dans le flux (après le
    /// code de début, en-tête de NAL compris), octets d'émulation comptés. Avec l'`offset` de
    /// l'unité dans son AU, `syntax_bytes[offset + p] == 0x03` pour chaque `p`. Les offsets en
    /// bits des nœuds comptent dans l'unité désemballée : un octet du flux d'indice `i` porte
    /// l'octet désemballé `i − (positions < i)`. Vide pour MPEG-2, qui n'en a pas.
    pub emulation: Vec<u32>,
}

/// Unité d'un jeu de paramètres en vigueur.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct ParamUnitView {
    /// 1er octet de l'unité (après le code de début) dans l'AU de l'image qui porte le jeu
    /// (`ActiveParamView::decode_idx`, octets rendus par `syntax_bytes`), comme
    /// `AuUnitView::offset` ; `None` si le jeu n'est pas dans les octets de cette AU (jeu porté
    /// par un PES que l'entrée ne contient pas).
    pub offset: Option<u32>,
    pub tree: UnitTreeView,
}

/// Jeu de paramètres en vigueur à la fin de l'entrée (arbre de gauche).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct ActiveParamView {
    /// `SeqHeader` : bloc de séquence MPEG-2 (en-tête et extensions qui le suivent) ;
    /// `GopHeader` : en-tête de GOP.
    pub kind: ParamSetName,
    pub id: u8,
    /// Image qui porte le jeu.
    pub decode_idx: u32,
    /// Octet du fichier (TS : octet 0x47 du paquet) de l'AU qui porte le jeu, toujours connu ;
    /// MP4/MOV : celui de la boîte `avcC`/`hvcC` pour un jeu inséré (nœuds `inserted`).
    #[ts(type = "number")]
    pub offset: u64,
    /// Faux : les unités du jeu n'ont pas pu être situées dans l'AU qui le porte (lecture de
    /// cette AU ou de la base des jeux en échec, noté au journal du cycle de vie) ; toutes ses
    /// `ParamUnitView::offset` sont alors `None`, les arbres restent rendus. Vrai : la lecture a
    /// réussi (une unité peut encore être `None` si le jeu n'est pas trouvé dans l'AU).
    pub offset_known: bool,
    /// Un arbre par unité, avec sa place dans l'AU qui porte le jeu : un, sauf `SeqHeader`
    /// (en-tête et extensions).
    pub trees: Vec<ParamUnitView>,
}

/// Unité de l'image (arbre de droite).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct AuUnitView {
    /// 1er octet de l'unité dans l'AU (après le code de début).
    pub offset: u32,
    /// Type de NAL (H.264, HEVC) ou octet de code de début (MPEG-2).
    pub unit_type: u8,
    pub tree: UnitTreeView,
}

/// Syntaxe d'une image (`Engine::syntax_frame`) ; ses octets se lisent par
/// `Engine::syntax_bytes`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct SyntaxFrame {
    pub video: u32,
    pub decode_idx: u32,
    pub pres_idx: u32,
    /// Des octets de l'entrée ont été perdus (TS : rupture de continuité, TEI, brouillage).
    pub damaged: bool,
    /// Faux si le jeu de paramètres de la 1re tranche manque ou n'est pas lisible.
    pub interpretable: bool,
    /// Jeux en vigueur à la fin de l'entrée.
    pub active: Vec<ActiveParamView>,
    /// Unités de l'image, dans l'ordre du flux (les premières, au plus `MAX_DETAILED_UNITS`).
    pub units: Vec<AuUnitView>,
    /// Unités qui suivent, ni lues ni listées.
    pub omitted: u32,
    /// Octets de l'entrée.
    pub size: u32,
}

/// Entrée d'index d'une image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct FrameEntryView {
    pub decode_idx: u32,
    pub pres_idx: u32,
    /// Instant de l'index (90 kHz, PTS), clé de l'image ; ES brut : clé interne, jamais un
    /// horodatage (`PtsOrderName::Decode`). 0, sans objet, si `pts_unknown`.
    #[ts(type = "number")]
    pub time: i64,
    /// Image perdue dont le PTS n'a pas pu être déduit ; absent : faux.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub pts_unknown: bool,
    pub picture: PictureKind,
    pub rap: RapName,
    pub leading: LeadingName,
}

/// Rapport `num:den` (rapport d'aspect, fréquence d'images).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct RatioView {
    pub num: u32,
    pub den: u32,
}

/// Balayage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ScanName {
    Progressive,
    Interlaced,
    Unknown,
}

/// Format de chrominance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ChromaName {
    Monochrome,
    C420,
    C422,
    C444,
}

/// Structure d'une entrée d'index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PicStructureName {
    Frame,
    TopField,
    BottomField,
    /// Entrée faite de deux champs.
    FieldPair,
    /// H.264 : trames et champs adaptatifs par macrobloc.
    Mbaff,
}

/// Code temporel d'une image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TimecodeView {
    pub hours: u8,
    pub minutes: u8,
    pub seconds: u8,
    pub frames: u16,
    /// Images sautées pour compenser une cadence NTSC.
    pub drop_frame: bool,
}

/// Données de séquence (DATA.SEQ.01), tirées des jeux de paramètres actifs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct SeqInfoView {
    pub codec: CodecName,
    pub profile: InterpView,
    /// `None` en MPEG-1.
    pub level: Option<InterpView>,
    /// HEVC.
    pub tier: Option<InterpView>,
    /// Rognage appliqué.
    pub width: u32,
    pub height: u32,
    /// Taille codée, avant rognage.
    pub coded_width: u32,
    pub coded_height: u32,
    /// Images par seconde.
    pub frame_rate: Option<RatioView>,
    pub scan: ScanName,
    pub sar: Option<RatioView>,
    pub dar: Option<RatioView>,
    pub chroma: ChromaName,
    pub bit_depth_luma: u8,
    pub bit_depth_chroma: u8,
    /// HEVC : taille d'un CTB en échantillons de luminance.
    pub ctb_size: Option<u16>,
}

/// Données de l'image (DATA.PIC.01).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct PicInfoView {
    /// Type de la 1re tranche.
    pub picture: PictureKind,
    /// H.264 et HEVC : type de NAL de la 1re tranche.
    pub nal_unit_type: Option<u8>,
    /// Nom normatif du type de NAL, non traduit.
    pub nal_unit_name: Option<String>,
    /// MPEG-2.
    pub temporal_reference: Option<u16>,
    pub structure: PicStructureName,
    pub scan: ScanName,
    /// Unités de tranche, des deux champs d'une paire.
    pub slices: u32,
    /// HEVC ; 1 sans tiles.
    pub tiles: Option<u32>,
    /// Jeux de paramètres présents dans l'entrée (`SeqHeader`, `GopHeader` en MPEG-2) ; le SEI y figure
    /// quand l'image en porte (H.264 type 6, HEVC 39 et 40).
    pub param_sets: Vec<ParamSetName>,
    pub timecode: Option<TimecodeView>,
    /// `active_format` (AFD).
    pub afd: Option<u8>,
}

/// Suite de blocs d'une même ligne : colonnes `x0..x1` de la ligne `y`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BlockRunView {
    pub y: u32,
    pub x0: u32,
    pub x1: u32,
}

/// Forme des tranches d'une grille.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SliceShapeName {
    /// `runs` couvre la tranche.
    Runs,
    /// H.264 FMO : forme non calculée.
    Fmo,
    /// MPEG-2 : lignes connues, abscisse de début inconnue.
    Rows,
}

/// Tranche d'une image.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SliceAreaView {
    /// Rang dans l'ordre des adresses : S0, S1…
    pub index: u32,
    /// Adresse du 1er bloc, telle que lue.
    pub first_block: u32,
    pub picture: PictureKind,
    /// HEVC : nombre de segments dépendants rattachés.
    pub dependent_segments: u32,
    /// H.264 FMO : groupe de la tranche, s'il est calculé.
    pub slice_group: Option<u8>,
    pub runs: Vec<BlockRunView>,
}

/// Grille des tranches d'une image codée (image ou champ).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SliceGridView {
    /// 16, ou la taille du CTB.
    pub block: u16,
    pub width_blocks: u32,
    pub height_blocks: u32,
    /// Champ : les lignes de blocs sont celles de ce champ.
    pub structure: PicStructureName,
    pub shape: SliceShapeName,
    pub slices: Vec<SliceAreaView>,
}

/// Découpage d'une image HEVC en tiles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TileGridView {
    /// Taille d'un CTB en échantillons de luminance.
    pub ctb_size: u16,
    /// Bornes en CTB, de 0 à la largeur : `colonnes + 1` valeurs.
    pub col_bd: Vec<u32>,
    pub row_bd: Vec<u32>,
    /// Taille de l'image décodée, avant rognage.
    pub width: u32,
    pub height: u32,
}

/// Données d'une image (`Engine::frame_data`, DATA.PIC.01) et de sa séquence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct FrameData {
    pub video: u32,
    pub entry: FrameEntryView,
    /// Octets de l'entrée.
    pub size: u32,
    /// `PicOrderCntVal` ; `None` en MPEG-2, pour une image non interprétable, ou trop loin du
    /// point de reprise.
    pub poc: Option<i32>,
    pub pic: PicInfoView,
    /// Séquence active de l'image (`seq` est réservé aux numéros d'ordre : messages, journal).
    pub sequence: Option<SeqInfoView>,
    /// Une grille par image codée de l'entrée (deux pour une paire de champs).
    pub grids: Vec<SliceGridView>,
    /// HEVC : tiles de l'image.
    pub tiles: Option<TileGridView>,
    /// Ajout v1 (M8a) : segment de la variante où l'image commence (SEG.TABLE.03) ; absent
    /// hors OTT.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub segment: Option<SegmentBrief>,
    /// Ajout v1 (M8a) : événements actifs pour l'image (SEG.EVENT.01, SEG.EVENT.02) : unités
    /// ID3 et SCTE-35 rendues par l'alignement de l'image, événements de manifeste de son
    /// segment ; absent sans événement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub events: Option<Vec<EventView>>,
    /// Ajout v1 (M8b) : échantillon MP4 de l'image (piste, numéro, temps, place) ; absent hors
    /// MP4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub mp4: Option<super::Mp4SampleView>,
}

/// Données de séquence de la piste `video` (`Engine::seq_stats`, DATA.SEQ.01).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SeqStats {
    pub video: u32,
    /// Entrées publiées.
    pub published: u32,
    /// 90 kHz ; `None` sans horodatage ni fréquence d'images.
    #[ts(type = "number | null")]
    pub duration: Option<i64>,
    /// Débit moyen, en bit/s.
    #[ts(type = "number | null")]
    pub mean_bps: Option<u64>,
    /// Images au début perdu, comprises dans `published`, sans type ni taille d'image à compter ; leurs
    /// octets reçus comptent dans `mean_bps`. Absent : aucune.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub start_lost: Option<u32>,
}

/// Ordre des instants des images.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PtsOrderName {
    /// Instants de l'index, croissants avec l'ordre de présentation (TS).
    Presentation,
    /// Aucun horodatage (ES brut) : clés internes en ordre de décodage, jamais à présenter.
    Decode,
}

/// Codec audio reconnu (`StreamKindName::Audio`, `TrackKindName::Audio`). `Ac4` n'est reconnu
/// que dans la PMT (aucune trame AC-4 n'est découpée : une piste AC-4 a `codec` absent).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum AudioCodecName {
    AacAdts,
    /// AAC brut d'un échantillon MP4/MOV (sans ADTS ni LATM).
    Aac,
    AacLatm,
    Ac3,
    Eac3,
    Ac4,
    MpegAudio,
}

/// Nature d'une piste.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TrackKindName {
    /// `codec` absent : codec non reconnu (ses unités sont alors des PES).
    Audio {
        codec: Option<AudioCodecName>,
    },
    Subtitles,
    Teletext,
    Scte35,
    /// Vidéo non analysée.
    VideoOther,
    Data,
}

/// Unité d'une piste.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum UnitKindName {
    /// Trame audio d'un codec reconnu : elle couvre une durée.
    AudioFrame,
    /// PES entier.
    Pes,
    /// Section PSI complète.
    Section,
}

/// Origine de l'instant d'une unité.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum TimeKindName {
    Pts,
    /// PTS du PES plus les durées des trames précédentes du même PES.
    Derived,
    /// Instant d'arrivée, interpolé sur le PCR.
    Arrival,
    None,
}

/// Règle de rattachement des unités d'une piste à une image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum AlignRuleName {
    Overlap,
    LastAtOrBefore,
    StartsIn,
}

/// État de l'alignement d'une piste sur une image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AlignStatusName {
    Complete,
    /// La liste peut être incomplète (indexation en cours, unités sans instant).
    Partial,
    /// Près d'une discontinuité, `unaligned` unités voisines n'ont pas pu être rattachées.
    NearDiscontinuity {
        unaligned: u32,
    },
}

/// Unité horodatée d'une piste.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct UnitView {
    /// Identifiant de piste : PID d'un TS, `track_ID` d'un MP4.
    pub pid: u32,
    /// Rang de l'unité dans sa piste. `unit_idx` et `offset` sont des `number` en TypeScript :
    /// exacts sous 2^53 (au-delà de tout fichier réel).
    #[ts(type = "number")]
    pub unit_idx: u64,
    /// Offset du paquet où elle commence.
    #[ts(type = "number")]
    pub offset: u64,
    pub size: u32,
    pub kind: UnitKindName,
    pub time_kind: TimeKindName,
    /// Instant brut sur 33 bits (90 kHz) ; toujours absent pour un MP4/MOV.
    #[ts(type = "number | null")]
    pub pts33: Option<u64>,
    /// Instant brut d'un échantillon MP4/MOV dans le repère de sa piste (timescale de la piste,
    /// liste d'édition appliquée, signé) ; absent pour un TS (champ omis : réponses d'un TS
    /// inchangées). Affichage seulement.
    #[ts(optional = nullable, type = "number | null")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_time: Option<i64>,
    /// Durée en ticks de 90 kHz (trames audio).
    pub duration: Option<u32>,
    /// Instant dans le repère de la vidéo choisie (celle de l'alignement demandé) ; `None` :
    /// non alignée ou sans instant.
    #[ts(type = "number | null")]
    pub time: Option<i64>,
    /// Segment retenu dans le repère de la vidéo choisie.
    pub seg: Option<u32>,
    /// Segment courant de la piste à l'extraction de l'unité.
    pub seg_hint: u32,
    pub damaged: bool,
}

/// Unités d'une piste rattachées à une image.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TrackUnitsView {
    /// Identifiant de piste : PID d'un TS, `track_ID` d'un MP4.
    pub pid: u32,
    pub kind: TrackKindName,
    /// Unité de la piste, même sans unité dans l'image (une piste de données ID3 est faite de
    /// PES, pas de sections).
    pub unit: UnitKindName,
    pub rule: AlignRuleName,
    pub status: AlignStatusName,
    pub units: Vec<UnitView>,
    /// Unités sans instant qui peuvent tomber dans l'image.
    pub unplaced: u32,
}

/// Pourquoi le début d'une image manque.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum LostWhyName {
    /// Son début de tranche est perdu, d'autres de ses octets sont reçus.
    SliceStart,
    /// Son début de PES est perdu.
    PesStart,
    /// Rien d'elle n'est reçu.
    Nothing,
    /// Elle commence avant le début du fichier.
    CaptureStart,
    /// Son début est arrivé avant la PMT qui déclare la vidéo.
    BeforePmt,
}

/// « Une image et tout ce qui l'accompagne » (`Engine::alignment`) : unités des autres pistes
/// du programme.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct Alignment {
    pub video: u32,
    pub pres_idx: u32,
    /// `Decode` (ES brut) : `time` et `duration` sont une clé interne et son pas, jamais un
    /// horodatage à présenter.
    pub order: PtsOrderName,
    /// Instant de l'image dans le repère de l'index (ticks de 90 kHz). 0, sans objet, comme `duration`, si
    /// `pts_unknown`.
    #[ts(type = "number")]
    pub time: i64,
    #[ts(type = "number")]
    pub duration: i64,
    /// Image perdue dont le PTS n'a pas pu être déduit ; absent : faux.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub pts_unknown: bool,
    /// L'image porte des sous-titres CEA-608/708.
    pub captions: bool,
    /// Le début de l'image est perdu et son instant n'est pas lu : aucune unité ne lui est rattachée, et
    /// pourquoi.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub start_lost: Option<LostWhyName>,
    pub tracks: Vec<TrackUnitsView>,
}
