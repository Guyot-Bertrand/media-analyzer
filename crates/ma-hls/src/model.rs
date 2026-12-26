//! Modèle typé d'une playlist HLS. Chaque élément garde le numéro (à partir de 1) de la ligne
//! du texte d'où il vient : la vue Manifeste et les messages y renvoient.

use std::sync::Arc;

use url::Url;

/// URI d'un élément, gardée telle qu'écrite avec l'emplacement de la playlist (partagé par tous
/// ses éléments) : la mémoire du modèle reste proportionnelle au texte lu, quelle que soit la
/// longueur de l'emplacement. Sa résolution (RFC 3986) a été vérifiée à la lecture ([`Uri::url`]
/// la refait à la demande).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Uri {
    written: Box<str>,
    base: Arc<Url>,
}

impl Uri {
    pub(crate) fn new(written: &str, base: &Arc<Url>) -> Uri {
        Uri {
            written: written.into(),
            base: Arc::clone(base),
        }
    }

    /// URI telle qu'écrite dans la playlist.
    #[must_use]
    pub fn as_written(&self) -> &str {
        &self.written
    }

    /// Emplacement de la playlist (le même `Arc` pour tous ses éléments).
    #[must_use]
    pub fn base(&self) -> &Arc<Url> {
        &self.base
    }

    /// URI résolue contre l'emplacement de la playlist. Vérifiée à la lecture : une URI qui
    /// ne se résout pas n'entre pas dans le modèle (`hls-invalid-uri`).
    ///
    /// # Errors
    /// Seulement si la résolution échoue, ce que la lecture a déjà exclu.
    pub fn url(&self) -> Result<Url, url::ParseError> {
        self.base.join(&self.written)
    }
}

/// Playlist lue : maître ou média.
#[derive(Debug, Clone, PartialEq)]
pub enum Playlist {
    Master(MasterPlaylist),
    Media(MediaPlaylist),
}

/// Playlist maître (RFC 8216 §4.3.4).
#[derive(Debug, Clone, PartialEq)]
pub struct MasterPlaylist {
    pub version: Option<u8>,
    /// `EXT-X-STREAM-INF` suivies de leur ligne d'URI, dans l'ordre du texte.
    pub variants: Vec<Variant>,
    /// `EXT-X-I-FRAME-STREAM-INF` (l'URI est un attribut).
    pub iframe_variants: Vec<Variant>,
    /// `EXT-X-MEDIA`.
    pub renditions: Vec<Rendition>,
    /// `EXT-X-SESSION-KEY`.
    pub session_keys: Vec<Key>,
    pub independent_segments: bool,
}

/// Variante d'une playlist maître. `line` : ligne de la balise `EXT-X-STREAM-INF` (ou
/// `EXT-X-I-FRAME-STREAM-INF`).
#[derive(Debug, Clone, PartialEq)]
pub struct Variant {
    pub line: u32,
    pub uri: Uri,
    pub bandwidth: Option<u64>,
    pub average_bandwidth: Option<u64>,
    pub codecs: Option<String>,
    pub resolution: Option<(u32, u32)>,
    pub frame_rate: Option<f64>,
    pub audio: Option<String>,
    pub video: Option<String>,
    pub subtitles: Option<String>,
    /// Groupe `CLOSED-CAPTIONS`, ou `"NONE"` (valeur énumérée).
    pub closed_captions: Option<String>,
}

/// Type d'un rendu (`TYPE` de `EXT-X-MEDIA`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RenditionKind {
    Audio,
    Video,
    Subtitles,
    ClosedCaptions,
}

/// Rendu (`EXT-X-MEDIA`). `GROUP-ID` ou `NAME` absents : chaîne vide (et un constat).
#[derive(Debug, Clone, PartialEq)]
pub struct Rendition {
    pub line: u32,
    pub kind: RenditionKind,
    pub group_id: String,
    pub name: String,
    pub language: Option<String>,
    pub default: bool,
    pub autoselect: bool,
    pub uri: Option<Uri>,
}

/// `EXT-X-PLAYLIST-TYPE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaylistType {
    Vod,
    Event,
}

/// Playlist média (RFC 8216 §4.3.3). Une playlist sans balise de maître est lue comme média,
/// même vide.
#[derive(Debug, Clone, PartialEq)]
pub struct MediaPlaylist {
    pub version: Option<u8>,
    pub target_duration: Option<u32>,
    /// `EXT-X-MEDIA-SEQUENCE` (0 par défaut).
    pub media_sequence: u64,
    /// `EXT-X-DISCONTINUITY-SEQUENCE` (0 par défaut).
    pub discontinuity_sequence: u64,
    pub playlist_type: Option<PlaylistType>,
    pub endlist: bool,
    pub independent_segments: bool,
    /// `EXT-X-I-FRAMES-ONLY` : chaque segment est une I-frame ; un segment fMP4 peut y omettre la
    /// fin de son `mdat` (RFC 8216 §3.3).
    pub iframes_only: bool,
    pub segments: Vec<MediaSegment>,
    pub dateranges: Vec<DateRange>,
    pub cues: Vec<Cue>,
}

impl MediaPlaylist {
    /// Playlist en direct : sans `EXT-X-ENDLIST`, ou de type `EVENT` (décision 3 de la spec M8).
    #[must_use]
    pub fn is_live(&self) -> bool {
        !self.endlist || self.playlist_type == Some(PlaylistType::Event)
    }
}

/// Segment d'une playlist média. `line` : ligne de son `EXTINF` (ou de son URI s'il n'en a
/// pas).
#[derive(Debug, Clone, PartialEq)]
pub struct MediaSegment {
    pub line: u32,
    /// Numéro de séquence : `EXT-X-MEDIA-SEQUENCE` + rang dans la playlist (segments écartés à
    /// la lecture compris).
    pub seq: u64,
    pub uri: Uri,
    /// Durée déclarée (`EXTINF`), en secondes.
    pub duration: f64,
    pub byterange: Option<ByteRange>,
    /// `EXT-X-DISCONTINUITY` précède ce segment.
    pub discontinuity: bool,
    /// `EXT-X-GAP` précède ce segment : déclaré absent, à ne pas charger (révision de la RFC 8216,
    /// §4.4.4.7).
    pub gap: bool,
    /// `EXT-X-MAP` en vigueur, partagée par les segments qu'elle couvre.
    pub map: Option<Arc<MapRef>>,
    /// Dernière `EXT-X-KEY` en vigueur, partagée par les segments qu'elle couvre (`None` sans clé
    /// ou après `METHOD=NONE` ; une clé illisible laisse la précédente en vigueur). Plusieurs clés
    /// de suite (plusieurs `KEYFORMAT`) : la dernière ; toutes sont signalées.
    pub key: Option<Arc<Key>>,
    /// `EXT-X-PROGRAM-DATE-TIME` posée sur ce segment, telle qu'écrite.
    pub program_date_time: Option<String>,
}

/// Plage d'octets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteRange {
    pub len: u64,
    /// Offset implicite (`EXT-X-BYTERANGE:<n>` sans `@<o>`) résolu à la lecture : à la suite de
    /// la plage du segment précédent.
    pub offset: u64,
}

/// `EXT-X-MAP` : section d'initialisation.
#[derive(Debug, Clone, PartialEq)]
pub struct MapRef {
    pub uri: Uri,
    pub byterange: Option<ByteRange>,
}

/// `METHOD` d'une clé.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyMethod {
    None,
    Aes128,
    SampleAes,
    /// Autre méthode, telle qu'écrite (`SAMPLE-AES-CTR`…).
    Other(String),
}

/// `EXT-X-KEY` ou `EXT-X-SESSION-KEY`.
#[derive(Debug, Clone, PartialEq)]
pub struct Key {
    pub line: u32,
    pub method: KeyMethod,
    pub uri: Option<Uri>,
    pub iv: Option<[u8; 16]>,
    pub keyformat: Option<String>,
}

/// `EXT-X-DATERANGE`. `ID` ou `START-DATE` absents : chaîne vide (et un constat). Les dates
/// sont gardées telles qu'écrites.
#[derive(Debug, Clone, PartialEq)]
pub struct DateRange {
    pub line: u32,
    pub id: String,
    pub class: Option<String>,
    pub start_date: String,
    pub end_date: Option<String>,
    pub duration: Option<f64>,
    pub planned_duration: Option<f64>,
    pub scte35_out: Option<Vec<u8>>,
    pub scte35_in: Option<Vec<u8>>,
    pub scte35_cmd: Option<Vec<u8>>,
    pub end_on_next: bool,
    /// Rang du segment qui suit la balise (le nombre de segments s'il n'y en a plus).
    pub segment: u32,
}

/// Genre d'une balise de coupure.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CueKind {
    /// `EXT-X-CUE-OUT[:<durée>|:DURATION=<durée>]`.
    Out { duration: Option<f64> },
    /// `EXT-X-CUE-OUT-CONT`.
    OutCont,
    /// `EXT-X-CUE-IN`.
    In,
}

/// Balise de coupure (`EXT-X-CUE-*`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cue {
    pub line: u32,
    pub kind: CueKind,
    /// Rang du segment qui suit la balise (le nombre de segments s'il n'y en a plus).
    pub segment: u32,
}
