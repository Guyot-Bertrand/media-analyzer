//! Arbre de structure du fichier et état agrégé de chaque nœud (STRUCT.TREE.07).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{
    AddressingName, AudioCodecName, BmffKindName, CodecName, DashContentName, DashRepInfo,
    OttFormatName, RenditionKindName,
};

/// État agrégé d'un nœud (« Choix de conception ») : `Error` si un message d'erreur ou un
/// indicateur en erreur concerne le nœud ou un descendant ; sinon `Warning` de même ; sinon
/// `Pending` tant que l'indexation n'est pas finie ; sinon `Ok`.
///
/// Une indexation annulée n'est jamais complète : les nœuds sans erreur ni avertissement restent
/// alors `Pending` (le fichier n'a pas été parcouru en entier).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum NodeState {
    Error,
    Warning,
    Ok,
    Pending,
    /// Ajout v1 (M8g) : ni faute, ni conformité : une partie n'est pas dans la copie locale ouverte, donc
    /// pas jugée.
    Partial,
}

/// Nature d'un flux élémentaire (le libellé est rendu par l'interface) ; l'audio a la forme de
/// `TrackKindName::Audio`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StreamKindName {
    /// Vidéo ; son codec est dans `NodeKind::Stream::codec` s'il est analysé.
    Video,
    /// `codec` absent : audio de codec non reconnu.
    Audio {
        codec: Option<AudioCodecName>,
    },
    Subtitles,
    Teletext,
    Scte35,
    Data,
}

/// Ce que le moteur analyse d'un flux élémentaire (STRUCT.TREE.04).
///
/// - `Indexed` : piste vidéo indexée (images, syntaxe, données d'image, navigation).
/// - `Frames` : flux audio découpé en trames (unités audio rattachées aux images, DATA.ALIGN.01).
/// - `Transport` : flux reconnu dont seul le transport est analysé (paquets, PES ou sections,
///   indicateurs TR 101 290) ; l'analyse détaillée de son contenu n'est pas prise en charge.
///
/// Même règle que le découpage réel des pistes (`ma_ts::stream_unit`) et que l'index des pistes
/// vidéo ; ajouté à la v1 (le contrat ne fait que grandir).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum StreamAnalysisName {
    Indexed,
    Frames,
    Transport,
}

/// Nature d'un nœud de l'arbre.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum NodeKind {
    /// Racine d'un flux de transport ; `ts_id` de la PAT, paquets de `packet_size` octets.
    TransportStream {
        ts_id: Option<u16>,
        packet_size: u16,
    },
    Pat,
    Cat,
    Sdt,
    /// Programme de la PAT ; service et fournisseur lus dans la SDT (texte du flux, non traduit).
    Program {
        /// `program_number` de la PAT.
        program: u16,
        pmt_pid: u16,
        pcr_pid: Option<u16>,
        service_name: Option<String>,
        provider: Option<String>,
    },
    /// Flux élémentaire d'un programme ; `video` : piste vidéo du moteur, si le flux en est une.
    Stream {
        pid: u16,
        stream_type: u8,
        kind: StreamKindName,
        codec: Option<CodecName>,
        carries_pcr: bool,
        /// Flux analysé : piste vidéo de l'index (`video` présent). Voir `analysis` pour ce qui
        /// est analysé du flux.
        analyzed: bool,
        video: Option<u32>,
        /// Ce que le moteur analyse du flux ([`StreamAnalysisName`]).
        analysis: StreamAnalysisName,
    },
    /// Racine d'un flux élémentaire vidéo brut (nœud `video:<video>`) ; `video` : sa piste
    /// vidéo, celle des requêtes d'images.
    RawEs {
        codec: CodecName,
        video: u32,
    },
    /// Racine d'un format d'un autre lecteur, nommé par lui (identifiant, jamais affiché).
    Other {
        name: String,
    },
    /// Ajout v1 (M8a) : racine d'une session de manifeste OTT (nœud `manifest`).
    Manifest {
        format: OttFormatName,
        /// Une playlist média au moins est en direct.
        live: bool,
        /// Une clé d'une méthode autre que `NONE`.
        encrypted: bool,
        /// Ajout v1 (M8d, DASH) : nombre de Period.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional = nullable)]
        periods: Option<u32>,
    },
    /// Ajout v1 (M8d) : Period d'un MPD (nœud `period:<p>`), au début `start_s` de la
    /// présentation ; durée absente : Period ouverte d'un direct.
    Period {
        period: u32,
        id: Option<String>,
        start_s: f64,
        duration_s: Option<f64>,
    },
    /// Ajout v1 (M8d) : `AdaptationSet` (nœud `aset:<p>:<a>`), comme `SetSummary`. Ses
    /// Representations vidéo et audio sont des nœuds `variant:<n>` et `rendition:<n>`.
    AdaptationSet {
        period: u32,
        aset: u32,
        content: DashContentName,
        codecs: Option<String>,
        addressing: Option<AddressingName>,
        lang: Option<String>,
        protected: bool,
    },
    /// Ajout v1 (M8d) : Representation de texte ou d'images, qui n'est ni variante ni rendu
    /// (nœud `rep:<p>:<a>:<r>`).
    DashRepresentation {
        period: u32,
        aset: u32,
        rep_id: String,
        #[ts(type = "number | null")]
        bandwidth: Option<u64>,
        codecs: Option<String>,
    },
    /// Ajout v1 (M8d) : `EventStream` d'une Period (nœud `events:<p>:<s>`), de rang `stream` comme
    /// `EventSourceView::DashEvent` ; `events` : ses `Event`.
    EventStream {
        period: u32,
        stream: u32,
        scheme: Option<String>,
        events: u32,
    },
    /// Ajout v1 (M8a) : variante du manifeste (nœud `variant:<n>`) ; la variante analysée porte
    /// son sous-arbre TS (`ts`, programmes, PID). Compteurs : messages dont le paramètre
    /// `variant` vaut `variant`.
    Variant {
        variant: u32,
        #[ts(type = "number | null")]
        bandwidth: Option<u64>,
        resolution: Option<(u32, u32)>,
        codecs: Option<String>,
        /// Variante de la session ouverte.
        analyzed: bool,
        encrypted: bool,
        /// Playlist injoignable (comme `SegmentView.error`).
        error: Option<String>,
        /// Durée listée (somme des `EXTINF`, s). DASH : durée des segments de `dash.segments`,
        /// `None` tant qu'ils ne sont pas connus (index à lire ou illisible).
        listed_s: Option<f64>,
        /// Segments reconstitués connus.
        reconstructed: Option<u32>,
        /// Durée **mesurée** des segments reconstitués (s) ; `None` tant qu'elle n'est pas
        /// mesurée (jamais une estimation ; M8a ne la mesure pas encore).
        reconstructed_s: Option<f64>,
        /// Ajout v1 (M8d) : sa Representation (DASH).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional = nullable)]
        dash: Option<DashRepInfo>,
    },
    /// Ajout v1 (M8a) : rendu du manifeste (`EXT-X-MEDIA`, nœud `rendition:<n>`).
    Rendition {
        rendition: u32,
        kind: RenditionKindName,
        language: Option<String>,
        name: String,
        analyzed: bool,
        /// Ajout v1 (M8d) : sa Representation (DASH).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional = nullable)]
        dash: Option<DashRepInfo>,
        /// Ajout v1 (M8d) : playlist injoignable ou illisible (HLS), comme `VariantSummaryRow.error` ;
        /// absent sinon, et pour un rendu absent d'une copie locale.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional = nullable)]
        error: Option<String>,
    },
    /// Ajout v1 (M8b) : racine d'un fichier ISO BMFF (`bmff`) : forme, marques du `ftyp` (ou du
    /// 1er `styp`), marque CMAF, nombre de fragments (fMP4) ; fragment seul : init manquant et
    /// init suggéré (chemin).
    Bmff {
        kind: BmffKindName,
        major_brand: Option<String>,
        compatible: Vec<String>,
        cmaf: bool,
        fragments: Option<u32>,
        init_missing: bool,
        suggested_init: Option<String>,
    },
    /// Ajout v1 (M8b) : film (`moov`) : timescale et durée.
    Movie {
        timescale: u32,
        duration_s: Option<f64>,
    },
    /// Ajout v1 (M8b) : segment d'initialisation `init:<index>` d'une variante fMP4 (URL
    /// complète).
    InitSegment {
        index: u32,
        uri: String,
    },
    /// Ajout v1 (M8b) : piste MP4 `track:<track_id>` : handler, codec (format de l'entrée),
    /// langue, nature, vidéo indexée, chiffrement, échantillons lus, durée.
    Track {
        track_id: u32,
        handler: String,
        codec: Option<String>,
        language: Option<String>,
        kind: StreamKindName,
        video: Option<u32>,
        encrypted: bool,
        #[ts(type = "number")]
        samples: u64,
        duration_s: Option<f64>,
    },
}

/// Nœud de l'arbre : identifiant stable (`ts`, `pat`, `cat`, `sdt`, `prog:1`, `pid:256`,
/// `video:0`, `file` ; M8a : `manifest`, `variant:1`, `rendition:0` ; M8d : `period:0`,
/// `aset:0:1`, `rep:0:1:0`, `events:0:0`), nature, état agrégé et
/// compteurs des messages enregistrés des analyses courantes qui le concernent, lui ou un
/// descendant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct StructureNode {
    pub id: String,
    pub kind: NodeKind,
    pub state: NodeState,
    #[ts(type = "number")]
    pub errors: u64,
    #[ts(type = "number")]
    pub warnings: u64,
    pub children: Vec<StructureNode>,
}

/// Arbre de structure du fichier ; `generation` avance à chaque changement de la structure
/// (`Event::StructureChanged`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct Structure {
    /// Se compare en égalité seulement (changée ou non) : elle boucle modulo 2^32, une
    /// génération plus petite n'est pas plus ancienne.
    pub generation: u32,
    pub root: StructureNode,
}
