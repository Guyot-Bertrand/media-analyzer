//! Modèle d'un MPD (ISO/IEC 23009-1 §5.3), avec la position de chaque élément.

use crate::{DateTime, Nanos, Pos, SegmentInfoDecl};

/// `MPD@type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MpdType {
    Static,
    Dynamic,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Mpd {
    pub pos: Pos,
    pub kind: MpdType,
    pub profiles: Vec<String>,
    pub media_presentation_duration: Option<Nanos>,
    pub min_buffer_time: Option<Nanos>,
    pub max_segment_duration: Option<Nanos>,
    pub availability_start_time: Option<DateTime>,
    pub publish_time: Option<DateTime>,
    pub minimum_update_period: Option<Nanos>,
    pub time_shift_buffer_depth: Option<Nanos>,
    pub base_urls: Vec<BaseUrl>,
    pub periods: Vec<Period>,
    /// Éléments portant un `xlink:href` (non suivis).
    pub xlinks: Vec<Xlink>,
    /// Éléments **inconnus** seulement.
    pub elements: Vec<Pos>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Period {
    pub pos: Pos,
    pub id: Option<String>,
    pub start: Option<Nanos>,
    pub duration: Option<Nanos>,
    /// Début effectif (§5.3.2.1) : `@start`, sinon fin de la précédente, sinon 0.
    pub resolved_start: Nanos,
    /// Durée effective : `@duration`, sinon début de la suivante moins le sien, sinon (dernière)
    /// `mediaPresentationDuration` moins le sien.
    pub resolved_duration: Option<Nanos>,
    pub base_urls: Vec<BaseUrl>,
    pub segment_info: SegmentInfoDecl,
    pub adaptation_sets: Vec<AdaptationSet>,
    pub event_streams: Vec<EventStream>,
    pub asset_identifier: Option<Descriptor>,
    pub supplemental: Vec<Descriptor>,
}

/// Nature d'un `AdaptationSet` (`@contentType`, sinon `@mimeType`, le sien ou celui de ses
/// Representation).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentKind {
    Video,
    Audio,
    Text,
    Image,
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AdaptationSet {
    pub pos: Pos,
    pub id: Option<u32>,
    pub kind: ContentKind,
    pub content_type: Option<String>,
    pub mime_type: Option<String>,
    pub codecs: Option<String>,
    pub lang: Option<String>,
    pub par: Option<(u32, u32)>,
    pub segment_alignment: Option<bool>,
    pub subsegment_alignment: Option<bool>,
    pub start_with_sap: Option<u8>,
    pub subsegment_starts_with_sap: Option<u8>,
    pub bitstream_switching: Option<bool>,
    pub roles: Vec<Descriptor>,
    pub accessibility: Vec<Descriptor>,
    pub supplemental: Vec<Descriptor>,
    pub content_protection: Vec<ContentProtection>,
    pub inband_event_streams: Vec<Descriptor>,
    pub event_streams: Vec<EventStream>,
    pub base_urls: Vec<BaseUrl>,
    pub segment_info: SegmentInfoDecl,
    pub representations: Vec<Representation>,
}

/// Representation. `codecs`, `mime_type`, `frame_rate`, `sar`, `width`, `height`, `start_with_sap` : valeurs
/// effectives (héritées de l'`AdaptationSet` à défaut). `id` absent : chemin par rang.
#[derive(Debug, Clone, PartialEq)]
pub struct Representation {
    pub pos: Pos,
    pub id: Option<String>,
    /// `@dependencyId` : Representations de la Period sans lesquelles celle-ci ne se décode pas.
    pub dependency_ids: Vec<String>,
    pub bandwidth: Option<u64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub frame_rate: Option<(u32, u32)>,
    pub sar: Option<(u32, u32)>,
    pub start_with_sap: Option<u8>,
    pub scan_type: Option<String>,
    pub codecs: Option<String>,
    pub mime_type: Option<String>,
    pub audio_sampling_rate: Option<u32>,
    pub audio_channels: Option<Descriptor>,
    pub content_protection: Vec<ContentProtection>,
    pub inband_event_streams: Vec<Descriptor>,
    pub base_urls: Vec<BaseUrl>,
    pub segment_info: SegmentInfoDecl,
}

/// Descripteur (`schemeIdUri`, `value`, `id`).
#[derive(Debug, Clone, PartialEq)]
pub struct Descriptor {
    pub pos: Pos,
    pub scheme: String,
    pub value: Option<String>,
    pub id: Option<String>,
}

/// `ContentProtection` : `system_id` d'après `schemeIdUri` (`urn:uuid:…`), `default_kids` d'après
/// `cenc:default_KID` (une liste d'UUID, d'ordinaire un seul), `pssh_system_ids` d'après chaque `cenc:pssh`.
#[derive(Debug, Clone, PartialEq)]
pub struct ContentProtection {
    pub pos: Pos,
    pub scheme: String,
    pub value: Option<String>,
    pub default_kids: Vec<[u8; 16]>,
    pub system_id: Option<[u8; 16]>,
    pub pssh_system_ids: Vec<[u8; 16]>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EventStream {
    pub pos: Pos,
    pub scheme: Option<String>,
    pub value: Option<String>,
    pub timescale: Option<u32>,
    pub presentation_time_offset: u64,
    pub events: Vec<Event>,
}

/// Événement : `data` = `@messageData`, sinon le contenu (texte ou XML enfant brut) tel quel.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub pos: Pos,
    pub presentation_time: u64,
    pub duration: Option<u64>,
    pub id: Option<String>,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BaseUrl {
    pub pos: Pos,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Xlink {
    pub pos: Pos,
    pub href: String,
}
