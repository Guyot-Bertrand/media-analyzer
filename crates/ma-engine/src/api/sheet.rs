//! Fiche d'une vidéo (M8e) : séquences, puis une ligne par fait déclaré ou mesuré d'une séquence, avec le
//! verdict des règles de conformité qui le jugent. Aucun texte : codes, valeurs, noms normatifs.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{AnalysisWait, ChromaName, CodecName, InterpView, NodeValue, RatioView, ScanName};

/// Suite d'images codées sous les mêmes paramètres de séquence, par rangs de décodage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct VideoSequenceView {
    /// Rang, donné à `Engine::video_sheet`.
    pub index: u32,
    pub first: u32,
    /// Comprise.
    pub last: u32,
}

/// Séquences d'une vidéo (`Engine::video_sequences`), dans l'ordre de décodage : celles des images
/// indexées jusqu'ici.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct VideoSequences {
    pub video: u32,
    pub sequences: Vec<VideoSequenceView>,
    /// La vidéo en compte davantage : la dernière absorbe les suivantes, et n'est pas jugée
    /// (`sequences_cut`).
    pub truncated: bool,
}

/// Où en est le contrôle de conformité de la vidéo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PassState {
    /// Aucun contrôle de conformité, ni demandé ni prévu : `VideoSheet::wait` dit pourquoi.
    Off,
    /// Demandé, ou prévu à la fin de l'indexation, ou au tour d'une autre vidéo.
    Waiting,
    Running {
        percent: u8,
    },
    /// Arrêté : les résultats lus jusque-là restent.
    Cancelled {
        percent: u8,
    },
    /// En échec : la cause est celle de sa tâche (`AnalysisStatus`, `JobInfo`).
    Failed {
        percent: u8,
    },
    Done,
}

/// Ce que valent les faits lus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SheetFacts {
    /// Ce qui est absent de la fiche l'est du flux.
    Sure,
    /// Une perte a pu emporter des métadonnées HDR : leur absence ne dit rien du flux.
    Partial,
    /// Lus dans des paramètres qu'une perte a pu fausser : aucune règle ne les juge.
    Doubtful,
    /// Aucune image de la séquence n'est interprétable : aucune ligne.
    Unread,
}

/// Fiche d'une séquence (`Engine::video_sheet`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct VideoSheet {
    pub video: u32,
    pub sequence: u32,
    pub codec: CodecName,
    pub pass: PassState,
    /// Pourquoi il n'y a pas de contrôle de conformité (`pass` = `off`) ; absent sinon. `on_demand`,
    /// `remote_media`, `conformance_off` : `Engine::start_analysis` (`syntax`) le lance.
    #[ts(optional = nullable)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait: Option<AnalysisWait>,
    /// Sous-familles de règles qui valent pour ce contenu, telles que ce contrôle les a prises : des réglages
    /// changés depuis se voient ici. Absent sans contrôle commencé.
    #[ts(optional = nullable)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules: Option<Vec<RuleFamilyState>>,
    pub facts: SheetFacts,
    /// Messages de conformité de toute la vidéo (sept sous-familles), comme le rapport filtré sur elle.
    #[ts(type = "number")]
    pub errors: u64,
    #[ts(type = "number")]
    pub warnings: u64,
    /// Ajout v1 (M8e) : règles activées et valant pour ce contenu que le contrôle n'a pas pu juger, dans
    /// toute la vidéo : vide, tout l'a été, et l'absence de message dit la vidéo saine. Une règle peut y
    /// être pour plusieurs raisons. Absent tant que le contrôle de cette vidéo n'est pas fini.
    #[ts(optional = nullable)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unjudged: Option<Vec<UnjudgedRule>>,
    /// Dans l'ordre des thèmes ; seulement les faits qui existent pour ce codec et ce conteneur.
    pub rows: Vec<SheetRow>,
}

/// Contrôle de conformité d'une vidéo, sans sa fiche (`Analyses::videos`) : ce qu'il faut pour dire
/// « saine » d'une vidéo qui n'est pas choisie. Lu en mémoire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct VideoCheck {
    pub video: u32,
    pub pass: PassState,
    /// Comme `VideoSheet::wait`.
    #[ts(optional = nullable)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait: Option<AnalysisWait>,
    /// Comme `VideoSheet::unjudged`.
    #[ts(optional = nullable)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unjudged: Option<Vec<UnjudgedRule>>,
}

/// Sous-famille de règles, du nom de son réglage (`ConformanceSettings`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum RuleFamilyName {
    Order,
    Profile,
    Level,
    Output,
    Systems,
    Dvb,
    Hdr,
}

/// Une sous-famille, jugée (`on`) ou coupée lors d'un contrôle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct RuleFamilyState {
    pub family: RuleFamilyName,
    pub on: bool,
}

/// Thème d'une ligne, dans l'ordre de la fiche.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SheetTheme {
    Image,
    Rate,
    Coding,
    Colour,
    Hdr,
    Access,
    Bitrate,
}

/// Fait d'une ligne.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum FactName {
    Size,
    Scan,
    Aspect,
    Crop,
    FrameRate,
    PicStruct,
    OutputOrder,
    Profile,
    Level,
    Chroma,
    BitDepth,
    Entropy,
    References,
    Tiles,
    Primaries,
    Transfer,
    Matrix,
    Range,
    ChromaLoc,
    HdrNature,
    Mastering,
    ContentLight,
    DynamicHdr,
    RapInterval,
    RandomAccess,
    Delimiters,
    Bitrate,
}

/// Ligne de la fiche.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct SheetRow {
    pub theme: SheetTheme,
    pub fact: FactName,
    pub value: SheetValue,
    /// Ajout v1 (M8e) : la valeur est déclarée par le conteneur (PMT, boîtes du MP4), pas par le flux ; `raw`
    /// est alors vide.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub container: bool,
    /// Champs dont vient la valeur, tels que codés ; le premier est celui de `target`. Vide : valeur
    /// mesurée, déduite, ou absente.
    pub raw: Vec<RawField>,
    pub verdict: Verdict,
    /// Messages des règles qui jugent cette ligne dans cette séquence, informations comprises.
    #[ts(type = "number")]
    pub messages: u64,
    /// `seq` du 1er au rapport ; absent sans message, ou s'ils sont tous en sourdine.
    #[ts(type = "number | null")]
    pub first_message: Option<u64>,
    pub target: Option<FieldTarget>,
    /// Règles qui jugeraient cette ligne et ne l'ont pas pu : jamais « tenues ».
    pub unjudged: Vec<UnjudgedRule>,
}

/// Verdict d'une ligne. Il vient toujours des règles : la fiche ne juge rien.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// Une règle au moins a comparé la valeur, toutes celles qui la jugent l'ont pu, aucune n'a de reproche.
    Ok,
    Warning,
    Error,
    /// Une règle n'a pas fini (contrôle en cours, annulé, ou pas lancé) et rien n'est encore en faute.
    Pending,
    /// Aucune règle ne juge cette valeur, ou l'une n'a pas pu l'être (`SheetRow::unjudged`).
    NotApplicable,
    /// Le flux ne porte pas la valeur, et aucune règle ne le lui reproche.
    NotDeclared,
}

/// Règle qui n'a pas pu juger une ligne.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct UnjudgedRule {
    /// Identifiant de son message (`vid-level-rate`) ; absent : la valeur elle-même a pu être perdue.
    pub rule: Option<String>,
    pub why: UnjudgedReason,
    /// Elle a jugé les images intactes de la séquence, sans rien trouver ; les autres ont été perdues ou
    /// sautées.
    pub partial: bool,
}

/// Pourquoi une règle n'a pas été jugée dans la séquence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum UnjudgedReason {
    /// Profil ou niveau sans limites connues.
    NoLimits,
    /// Aucune cadence déclarée.
    NoRate,
    /// Aucun temps de décodage, et une cadence déclarée qui n'est pas sûre.
    NoClock,
    /// Des images ne sont pas situées dans le temps.
    Unplaced,
    /// Séquence trop courte pour la mesure.
    TooShort,
    /// Trop près de la limite pour l'affirmer.
    Margin,
    /// Jeux de paramètres perdus, jamais revenus.
    SetsLost,
    /// Limites des access units incertaines (SVC, MVC, ordre des slices libre).
    Boundaries,
    /// La PMT change pendant la séquence.
    PmtChanged,
    /// Aucun descripteur vidéo dans la PMT : rien à comparer. C'est permis : n'empêche pas « conforme ».
    NoDescriptor,
    /// Le descripteur de la PMT ne décrit que des sous-couches du flux.
    SubLayers,
    /// Rien ne dit si le profil du flux entre dans celui du descripteur.
    Undecided,
    /// Taille permise seulement si l'image s'affiche plus petite que l'écran, ce que le flux ne dit pas.
    SmallerPicture,
    /// Format que ces règles DVB ne décrivent pas.
    OutOfScope,
    /// Aucun point d'accès lu.
    NoAccessPoint,
    /// Indicateur d'accès aléatoire inconnu à tous les points d'accès.
    NoIndicator,
    /// Transfert 14 sans SEI : HLG ou SDR, le flux ne le dit pas.
    HlgOrSdr,
    /// La PMT annonce des images fixes : la cadence n'est pas imposée.
    StillPictures,
    /// Rien à comparer : flux tout IDR, une seule image. Sans objet : n'empêche pas « conforme » pour la vidéo.
    NotCompared,
    /// Des images étaient à comparer, et n'ont pas pu l'être : PTS tous égaux, images sans suite sûre.
    Uncomparable,
    /// Images illisibles sautées.
    AuSkipped,
    /// Images de trop d'unités, lues en partie.
    AuCut,
    /// Séquences au-delà de la borne.
    SequencesCut,
    /// Aucune image de la séquence n'est interprétable.
    NoFacts,
    /// Perte de transport dans la séquence.
    Damaged,
    /// Segment distant injoignable.
    SegmentUnreachable,
    /// Piste chiffrée.
    Encrypted,
    /// Profil que les règles ne connaissent pas (message `vid-profile-unjudged`).
    ProfileUnjudged,
    /// Des images de la séquence ont perdu leur début : ni lues, ni jugées.
    StartLost,
    /// La première image est coupée par le début de la capture. Bord normal : n'empêche pas « conforme ».
    CaptureStart,
    /// Le début de la première image est avant la PMT qui déclare la vidéo : pas lu, qu'il ait été reçu ou non.
    BeforePmt,
    /// Ajout v1 (M8g) : de même, et cette PMT arrive moins de 0,5 s après le début de la capture. Bord normal :
    /// n'empêche pas « conforme ».
    NearPmt,
    /// Ajout v1 (M8g) : images d'avant le premier point d'accès, dont les paramètres sont d'avant la capture. Bord
    /// normal : n'empêche pas « conforme ».
    BeforeAccess,
    /// Règle coupée dans les réglages au moment du contrôle.
    Disabled,
    /// Raison que cette version du contrat ne nomme pas.
    Other,
}

/// Champ codé : nom et valeur des arbres de syntaxe.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct RawField {
    pub name: String,
    /// Indices du champ, au plus 3.
    pub idx: Vec<u32>,
    pub value: NodeValue,
}

/// Unité d'où vient un champ.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum FactUnitName {
    Vps,
    Sps,
    Pps,
    /// MPEG-2 ; cette unité et les deux suivantes sont des arbres du jeu `seq_header`.
    SequenceHeader,
    SequenceExtension,
    SequenceDisplayExtension,
    /// MPEG-2 : `picture_coding_extension`, dans l'image.
    PictureExtension,
    /// Message SEI, dans l'image.
    Sei,
}

/// Champ à montrer dans la vue brute (`Engine::syntax_frame` de `decode_idx`) : dans les paramètres en
/// vigueur, ou dans l'image pour `sei` et `picture_extension`. Il y existe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct FieldTarget {
    pub decode_idx: u32,
    pub kind: FactUnitName,
    /// Identifiant du jeu ; `sei` : `payloadType` ; 0 ailleurs.
    pub id: u8,
    pub field: String,
}

/// Façon dont la séquence code ses images.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PictureCodingName {
    Frames,
    /// Images entières ou paires de champs, au choix de chaque image.
    FramesOrFields,
    Mbaff,
    /// HEVC : un champ par image codée.
    Fields,
}

/// Codage entropique (`vlc` : MPEG-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum EntropyName {
    Cavlc,
    Cabac,
    Vlc,
}

/// Nature du signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum HdrNatureName {
    Sdr,
    /// PQ sans métadonnée.
    Pq,
    Hdr10,
    Hdr10Plus,
    Hlg,
    DolbyVision,
}

/// Débit et tampon d'une entrée de HRD.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct HrdRateView {
    #[ts(type = "number")]
    pub bit_rate: u64,
    /// En bits.
    #[ts(type = "number")]
    pub cpb_size: u64,
    pub cbr: bool,
}

/// Débit et tampon MPEG-2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct VbvView {
    #[ts(type = "number")]
    pub bit_rate: u64,
    /// En bits.
    #[ts(type = "number")]
    pub buffer: u64,
}

/// Configuration Dolby Vision déclarée par le conteneur.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct DoviView {
    pub profile: u8,
    pub level: u8,
    /// `dv_bl_signal_compatibility_id`.
    pub compatibility: u8,
}

/// Valeur d'un fait, sans texte.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SheetValue {
    /// Le flux ne la porte pas ; mesure : pas faite, ou pas possible.
    Absent,
    /// Taille d'affichage, puis taille codée.
    Size {
        width: u32,
        height: u32,
        coded_width: u32,
        coded_height: u32,
        /// HEVC codé en champs : ces hauteurs sont celles d'un champ, moitié de l'image vue.
        one_field: bool,
    },
    Scan {
        scan: ScanName,
        coding: PictureCodingName,
    },
    Aspect {
        sar: Option<RatioView>,
        dar: Option<RatioView>,
    },
    /// Échantillons de luminance ôtés de chaque côté ; MPEG-2 : zone d'affichage.
    Crop {
        left: u32,
        right: u32,
        top: u32,
        bottom: u32,
        display_width: Option<u32>,
        display_height: Option<u32>,
    },
    FrameRate {
        rate: RatioView,
        /// Cadence des images codées, si elle diffère : champs par seconde en HEVC codé en champs.
        picture_rate: Option<RatioView>,
        /// H.264 : `fixed_frame_rate_flag`.
        fixed: Option<bool>,
    },
    /// `pic_struct` (H.264, HEVC) ou `picture_structure` (MPEG-2) de la 1re image.
    PicStruct {
        value: u8,
    },
    OutputOrder {
        /// H.264 : `pic_order_cnt_type`.
        poc_type: Option<u8>,
        /// Images réordonnées au plus.
        max_reorder: Option<u32>,
        /// HEVC : `sps_max_latency_increase_plus1` ; 0 : aucune limite.
        max_latency_plus1: Option<u32>,
        /// MPEG-2.
        low_delay: Option<bool>,
    },
    Profile {
        name: InterpView,
        idc: u8,
    },
    Level {
        /// Absent : non défini par la norme.
        name: Option<InterpView>,
        /// HEVC.
        tier: Option<InterpView>,
        idc: u8,
    },
    Chroma {
        chroma: ChromaName,
    },
    BitDepth {
        luma: u8,
        chroma: u8,
    },
    Entropy {
        mode: EntropyName,
        transform_8x8: Option<bool>,
    },
    /// En images.
    References {
        max_ref_frames: Option<u8>,
        dpb: Option<u32>,
    },
    Tiles {
        columns: u16,
        rows: u16,
        /// Parallélisme par rangées (WPP).
        wavefront: bool,
        ctb_size: Option<u16>,
    },
    /// Primaires, transfert ou matrice (H.273) ; `preferred` : transfert de la SEI
    /// `alternative_transfer_characteristics`.
    Colour {
        code: u8,
        name: Option<InterpView>,
        preferred: Option<u8>,
    },
    Range {
        full: bool,
    },
    ChromaLoc {
        top: u8,
        bottom: u8,
    },
    Hdr {
        nature: HdrNatureName,
        /// Dolby Vision, s'il est déclaré.
        dovi_profile: Option<u8>,
    },
    Mastering {
        /// `[x, y]` du vert, du bleu, du rouge puis du blanc, par pas de 0,00002.
        primaries: Vec<[u16; 2]>,
        /// Par pas de 0,0001 cd/m² ; absente : hors de la plage de la norme, inconnue.
        max_luminance: Option<u32>,
        min_luminance: Option<u32>,
    },
    /// En cd/m² ; absent : 0, non indiqué.
    ContentLight {
        max_cll: Option<u16>,
        max_fall: Option<u16>,
    },
    DynamicHdr {
        hdr10plus: bool,
        dolby_vision: bool,
        dovi: Option<DoviView>,
    },
    /// Intervalle entre points d'accès, mesuré, en 90 kHz ; `mean` absent : un seul point d'accès.
    RapInterval {
        #[ts(type = "number")]
        max: u64,
        #[ts(type = "number | null")]
        mean: Option<u64>,
    },
    /// `random_access_indicator` de la 1re image.
    RandomAccess {
        flag: bool,
    },
    /// Délimiteur (AUD) dans la 1re image.
    Delimiters {
        present: bool,
    },
    Bitrate {
        nal: Vec<HrdRateView>,
        vcl: Vec<HrdRateView>,
        vbv: Option<VbvView>,
        /// Plus grand débit sur une seconde glissante, en bits par seconde.
        #[ts(type = "number | null")]
        measured_max: Option<u64>,
    },
}
