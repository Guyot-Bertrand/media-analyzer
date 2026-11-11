//! Pistes autres que la vidéo de référence et leurs unités horodatées (spec M2b §3.2, §10.3,
//! §10.5) : nature de la piste, unités, repère temporel, règle et résultat de l'alignement.

use crate::PtsOrder;

/// Codec audio reconnu par le découpeur de trames (`ma-es`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AudioCodec {
    AacAdts,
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

/// Unité horodatée d'une piste.
///
/// Convention (lue par `ma_store::Store::unaligned_count` et les statuts d'alignement) :
/// - **alignée** : `time` et `seg` présents ;
/// - **non alignée** (segment ambigu près d'une discontinuité, spec §10.5) : `pts33` présent,
///   `time` et `seg` absents ;
/// - **sans instant** : `pts33` absent (et `time_kind == TimeKind::None`) ; `time` et `seg`
///   absents ; elle n'est jamais comptée « non alignée ».
///
/// Une unité d'un programme sans vidéo de référence (PTS brut seul) a aussi `pts33` présent et
/// `time` absent : `unaligned_count` n'a de sens que pour un programme qui a une vidéo de
/// référence.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Unit {
    pub pid: u16,
    /// Rang de l'unité dans sa piste (clé avec `pid`).
    pub seq: u64,
    /// Offset du paquet où elle commence.
    pub offset: u64,
    pub size: u32,
    pub kind: UnitKind,
    pub time_kind: TimeKind,
    /// Instant brut sur 33 bits (90 kHz), avant passage dans le repère de l'index.
    pub pts33: Option<u64>,
    /// Durée en ticks de 90 kHz (trames audio).
    pub duration: Option<u32>,
    /// Instant dans le repère de l'index ; `None` : non alignée ou sans instant.
    pub time: Option<i64>,
    /// Segment retenu de la vidéo de référence.
    pub seg: Option<u32>,
    /// Segment courant de la vidéo de référence à l'extraction de l'unité.
    pub seg_hint: u32,
    pub damaged: bool,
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
    pub pid: u16,
    pub kind: TrackKind,
    pub rule: AlignRule,
    pub status: AlignStatus,
    pub units: Vec<Unit>,
    /// Unités sans instant (`pts33` absent : trames après un paquet perdu) qui peuvent tomber
    /// dans l'image ; non nul ⇒ `Partial`, jamais `Complete`.
    pub unplaced: u32,
}

/// « Une image et tout ce qui l'accompagne » : unités des autres pistes du programme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alignment {
    pub video_pid: u16,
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
    pub tracks: Vec<TrackUnits>,
}
