//! Pistes autres que la vidéo par défaut et leurs unités horodatées (spec M2b §3.2, §10.3,
//! §10.5) : nature de la piste, unités, repère temporel, règle et résultat de l'alignement.

use crate::{LostWhy, PtsOrder};

/// Codec audio reconnu par le découpeur de trames (`ma-es`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AudioCodec {
    AacAdts,
    /// AAC brut d'un échantillon MP4 (une trame par échantillon, sans ADTS ni LATM) : jamais
    /// découpé dans un flux d'octets.
    Aac,
    AacLatm,
    Ac3,
    Eac3,
    MpegAudio,
}

/// Nature d'une piste.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrackKind {
    /// `None` : codec non reconnu (AC-4…) ; ses unités sont alors des PES.
    Audio(Option<AudioCodec>),
    Subtitles,
    Teletext,
    Scte35,
    /// Vidéo non analysée (codec hors H.264, HEVC, MPEG-2, ou vidéo secondaire).
    VideoOther,
    Data,
}

/// Unité d'une piste.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnitKind {
    /// Trame audio d'un codec reconnu : elle couvre une durée.
    AudioFrame,
    /// PES entier, du PUSI au PUSI suivant.
    Pes,
    /// Section PSI complète.
    Section,
}

/// Origine de l'instant d'une unité.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TimeKind {
    /// PTS du flux.
    Pts,
    /// PTS du PES plus les durées des trames précédentes du même PES.
    Derived,
    /// Instant d'arrivée, interpolé sur le PCR du programme (« arrivée », pas « effet »).
    Arrival,
    /// Aucun instant connu.
    None,
}

/// Règle de rattachement des unités d'une piste à une image `[T, T + D)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AlignRule {
    /// Unités dont l'intervalle chevauche celui de l'image.
    Overlap,
    /// Dernière unité commencée à l'instant de l'image ou avant (dans le même segment).
    LastAtOrBefore,
    /// Unités qui commencent pendant l'image.
    StartsIn,
}

impl TrackKind {
    /// Règle d'alignement d'une unité `unit` de cette piste.
    ///
    /// | unité | piste | règle |
    /// |---|---|---|
    /// | `AudioFrame` | toutes | `Overlap` |
    /// | `Pes` | `Audio`, `Subtitles`, `Teletext` | `LastAtOrBefore` |
    /// | `Pes` | `Scte35`, `Data`, `VideoOther` | `StartsIn` |
    /// | `Section` | toutes | `StartsIn` |
    #[must_use]
    pub fn rule(self, unit: UnitKind) -> AlignRule {
        match (unit, self) {
            (UnitKind::AudioFrame, _) => AlignRule::Overlap,
            (UnitKind::Pes, TrackKind::Audio(_) | TrackKind::Subtitles | TrackKind::Teletext) => {
                AlignRule::LastAtOrBefore
            }
            (UnitKind::Pes, TrackKind::Scte35 | TrackKind::Data | TrackKind::VideoOther)
            | (UnitKind::Section, _) => AlignRule::StartsIn,
        }
    }
}

/// Durée exacte : `count / rate` secondes. TS : échantillons de la trame et leur fréquence ; MP4/MOV :
/// durée de l'échantillon dans la timescale de la piste.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Samples {
    pub count: u32,
    /// Jamais nul.
    pub rate: u32,
}

impl Samples {
    /// `count / rate` secondes, si `duration` (90 kHz) l'arrondit ; `None` si elle est exacte, ou si l'une
    /// ou l'autre est inconnue (0).
    ///
    /// Un TS compte des centaines de milliers de trames, et presque toutes sont exactes (48 kHz) : ne
    /// ranger que les autres garde l'index petit et rapide.
    #[must_use]
    pub fn rounded(count: u32, rate: u32, duration: Option<u32>) -> Option<Samples> {
        let exact = u64::from(count) * 90_000 == u64::from(duration?) * u64::from(rate);
        (count > 0 && rate > 0 && !exact).then_some(Samples { count, rate })
    }
}

/// Unité horodatée d'une piste.
///
/// Repère (spec M8-0 §6.1) : chaque piste a ses propres segments de PTS ([`TrackSegment`]) ;
/// une unité est datée dans le repère de **sa** piste, à son extraction, sans attendre aucune
/// vidéo.
///
/// - **horodatée** : `pts33`, `time` et `seg` présents ; `time` = instant dans le repère de sa
///   piste (`anchor + wrap_diff(pts33, anchor_raw33)` du segment `seg`, à moins de 2^32 ticks
///   de l'ancre) ;
/// - **sans instant** : `pts33` absent (et `time_kind == TimeKind::None`) ; `time` et `seg`
///   absents ;
/// - `seg_hint` : segment de la piste qui contient le paquet de début de l'unité (égal à `seg`
///   quand `seg` est présent), y compris pour une unité sans instant. Un segment ouvert par une
///   unité sans instant (nouvelle époque) et qui n'a encore aucune unité horodatée n'a pas
///   d'ancre : il n'est pas publié (`Store::track_segments` ne le rend pas), et le `seg_hint` de
///   ses unités désigne un segment absent ; un lecteur doit le tolérer (aucun repère, rien à
///   traduire).
///
/// Une unité « non alignée » (`pts33` présent, `time` absent) n'est plus produite par
/// l'extraction : l'ambiguïté près d'une jonction se calcule à la requête d'alignement.
///
/// MP4/MOV (D2, F4) : `pts33` toujours absent (aucun instant n'est ramené à 33 bits), instant
/// brut dans `raw_time` et `time` toujours présent (`time_kind == Pts`).
///
/// `Debug` : `raw_time` n'est écrit que s'il est présent, `samples` ne l'est jamais (texte d'une
/// unité de TS inchangé, empreintes des tests de garde).
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Unit {
    /// Identifiant de piste : PID d'un TS, `track_ID` d'un MP4.
    pub pid: u32,
    /// Rang de l'unité dans sa piste (clé avec `pid`).
    pub seq: u64,
    /// Offset du paquet où elle commence.
    pub offset: u64,
    pub size: u32,
    pub kind: UnitKind,
    pub time_kind: TimeKind,
    /// Instant brut sur 33 bits (90 kHz), avant passage dans le repère de la piste.
    pub pts33: Option<u64>,
    /// Instant brut d'un échantillon MP4/MOV dans le repère de sa piste (timescale de la piste,
    /// liste d'édition appliquée, signé : un instant avant zéro reste négatif) ; `None` pour un
    /// TS. Affichage seulement.
    pub raw_time: Option<i64>,
    /// Durée en ticks de 90 kHz (trames audio).
    pub duration: Option<u32>,
    /// Durée exacte d'une trame audio, à lire par [`Unit::exact_duration`]. TS : seulement si `duration`
    /// l'arrondit ([`Samples::rounded`]). MP4/MOV : toujours, sa fréquence étant l'unité de `raw_time`.
    pub samples: Option<Samples>,
    /// Instant dans le repère de sa piste ; `None` : sans instant.
    pub time: Option<i64>,
    /// Segment de sa piste ; `None` : sans instant.
    pub seg: Option<u32>,
    /// Segment de sa piste qui contient son paquet de début.
    pub seg_hint: u32,
    pub damaged: bool,
}

impl Unit {
    /// Durée exacte ; `None` : inconnue.
    #[must_use]
    pub fn exact_duration(&self) -> Option<Samples> {
        let whole = |count| Samples {
            count,
            rate: 90_000,
        };
        self.samples
            .or_else(|| self.duration.filter(|&d| d > 0).map(whole))
    }
}

#[allow(clippy::missing_fields_in_debug, reason = "`samples` : voir le type")]
impl std::fmt::Debug for Unit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut d = f.debug_struct("Unit");
        d.field("pid", &self.pid)
            .field("seq", &self.seq)
            .field("offset", &self.offset)
            .field("size", &self.size)
            .field("kind", &self.kind)
            .field("time_kind", &self.time_kind)
            .field("pts33", &self.pts33);
        if let Some(raw) = &self.raw_time {
            d.field("raw_time", raw);
        }
        d.field("duration", &self.duration)
            .field("time", &self.time)
            .field("seg", &self.seg)
            .field("seg_hint", &self.seg_hint)
            .field("damaged", &self.damaged)
            .finish()
    }
}

/// Horizon des unités d'une piste (spec M8-0 §6.3), dans le repère de la piste : ses unités
/// d'un segment antérieur à `seg`, et celles du segment `seg` d'instant inférieur à `time`, sont
/// toutes définitives ; de même toutes celles dont le paquet de début précède `offset`.
/// (`seg`, `time`) ne recule jamais dans l'ordre (segment, instant), `offset` ne recule jamais ;
/// les deux avancent séparément (pas d'ordre entre horizons). Piste sans unité : `seg = 0`,
/// `time = i64::MIN`, seul `offset` renseigne.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TrackHorizon {
    pub seg: u32,
    pub time: i64,
    /// Position dans le fichier : toute unité dont le 1er paquet la précède est envoyée.
    pub offset: u64,
}

/// Segment de PTS d'une piste (spec M8-0 §6.1) : repère de ses unités et bornes, en temps et en
/// position dans le fichier. Seuls les segments ancrés (au moins une unité horodatée) sont
/// publiés : les numéros d'une piste peuvent donc avoir des trous (voir [`Unit::seg_hint`]).
///
/// Pour un PTS 33 bits `u` d'une unité du segment : son instant est `anchor + wrap_diff(u,
/// anchor_raw33)` (à moins de 2^32 ticks de l'ancre ; au-delà, le déroulement continue d'unité
/// en unité).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TrackSegment {
    /// Identifiant de piste : PID d'un TS, `track_ID` d'un MP4.
    pub pid: u32,
    /// Numéro du segment dans la piste (0, 1, …).
    pub seg: u32,
    /// PTS brut (33 bits) de l'unité qui ancre le segment, et son instant dans le repère.
    pub anchor_raw33: u64,
    pub anchor: i64,
    /// Instants min et max des unités du segment.
    pub lo: i64,
    pub hi: i64,
    /// Offset du paquet de début de la 1re unité du segment.
    pub first_offset: u64,
    /// `min(1er paquet du segment suivant, fin de l'époque PCR du segment)` ; `None` : ouvert.
    pub end_offset: Option<u64>,
}

/// État de l'alignement d'une piste sur une image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AlignStatus {
    Complete,
    /// L'indexation n'a pas encore validé les unités jusqu'à la fin de l'image, ou des unités
    /// sans instant ([`TrackUnits::unplaced`]) peuvent tomber dans l'image : la liste peut être
    /// incomplète.
    Partial,
    /// Près d'une discontinuité, `unaligned` unités voisines n'ont pas pu être rattachées.
    NearDiscontinuity {
        unaligned: u32,
    },
}

/// Unités d'une piste rattachées à une image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackUnits {
    /// Identifiant de piste : PID d'un TS, `track_ID` d'un MP4.
    pub pid: u32,
    pub kind: TrackKind,
    /// Unité de la piste (celle de ses lignes, même sans unité dans l'image) : `Pes` pour des
    /// données ID3 (`stream_type` 0x15), `Section` pour des sections.
    pub unit: UnitKind,
    pub rule: AlignRule,
    pub status: AlignStatus,
    pub units: Vec<Unit>,
    /// Unités sans instant (`pts33` absent : trames après un paquet perdu) qui peuvent tomber
    /// dans l'image ; non nul ⇒ `Partial`, jamais `Complete`.
    pub unplaced: u32,
}

/// « Une image et tout ce qui l'accompagne » : unités des autres pistes du programme.
///
/// `Debug` n'écrit `start_lost` que s'il est présent : des tests prennent l'empreinte des autres.
#[derive(Clone, PartialEq, Eq)]
pub struct Alignment {
    /// Identifiant de la piste vidéo : PID d'un TS, `track_ID` d'un MP4.
    pub video_pid: u32,
    pub pres_idx: u32,
    /// Sens de `time` et `duration` : `Presentation` ⇒ instant et durée de l'image dans le
    /// repère de l'index (ticks de 90 kHz) ; `Decode` (ES brut, sans horodatage) ⇒ **clé
    /// interne** de l'image et son pas, jamais un horodatage à présenter (spec M2b §10.2, C25).
    pub order: PtsOrder,
    /// Instant de l'image dans le repère de l'index (clé interne si `order` vaut `Decode`).
    pub time: i64,
    /// Durée de l'image (ticks de 90 kHz ; pas de la clé interne si `order` vaut `Decode`).
    pub duration: i64,
    /// L'image porte des sous-titres CEA-608/708.
    pub captions: bool,
    /// Le début de l'image est perdu, son instant n'est pas lu : aucune unité ne lui est rattachée
    /// (pistes `Partial`, sans unité), et pourquoi le début manque.
    pub start_lost: Option<LostWhy>,
    pub tracks: Vec<TrackUnits>,
}

impl std::fmt::Debug for Alignment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut d = f.debug_struct("Alignment");
        d.field("video_pid", &self.video_pid)
            .field("pres_idx", &self.pres_idx)
            .field("order", &self.order)
            .field("time", &self.time)
            .field("duration", &self.duration)
            .field("captions", &self.captions);
        if let Some(why) = &self.start_lost {
            d.field("start_lost", why);
        }
        d.field("tracks", &self.tracks).finish()
    }
}
