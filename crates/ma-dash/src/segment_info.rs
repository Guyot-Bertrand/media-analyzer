//! Déclarations d'information de segment (`SegmentBase`, `SegmentList`, `SegmentTemplate`,
//! `SegmentTimeline`) telles qu'écrites à chaque niveau ; leur héritage et le calcul des
//! segments viennent après (Tâche 4).

use std::sync::Arc;

use crate::Pos;

/// Plage d'octets `start-end` incluse : `end_incl >= start` et `end_incl < u64::MAX` (longueur
/// et octet suivant tiennent dans un `u64`), sinon `dash-malformed-attribute`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ByteRange {
    pub start: u64,
    pub end_incl: u64,
}

/// Information de segment déclarée à un niveau (`Period`, `AdaptationSet`, `Representation`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SegmentInfoDecl {
    pub base: Option<SegmentBaseDecl>,
    pub list: Option<SegmentListDecl>,
    pub template: Option<SegmentTemplateDecl>,
}

/// Attributs communs de `SegmentList` et `SegmentTemplate` (`MultipleSegmentBaseType`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MultiCommon {
    pub timescale: Option<u32>,
    pub duration: Option<u64>,
    pub start_number: Option<u64>,
    pub presentation_time_offset: Option<u64>,
    pub timeline: Option<Arc<Timeline>>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct SegmentTemplateDecl {
    pub pos: Pos,
    pub common: MultiCommon,
    pub media: Option<String>,
    /// `@initialization` : modèle d'URL.
    pub initialization: Option<String>,
    /// Élément `Initialization` : lu à défaut de `@initialization`, s'il désigne quelque chose.
    pub init_element: Option<UrlRange>,
    pub index: Option<String>,
    pub bitstream_switching: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct SegmentListDecl {
    pub pos: Pos,
    pub common: MultiCommon,
    pub urls: Vec<SegmentUrl>,
    pub initialization: Option<UrlRange>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct SegmentBaseDecl {
    pub pos: Pos,
    pub timescale: Option<u32>,
    pub presentation_time_offset: Option<u64>,
    pub index_range: Option<ByteRange>,
    pub index_range_exact: bool,
    pub initialization: Option<UrlRange>,
}

/// `SegmentURL` : ligne seule, sans chemin (mémoire bornée).
#[derive(Debug, Clone, PartialEq)]
pub struct SegmentUrl {
    pub line: u32,
    pub media: Option<String>,
    pub media_range: Option<ByteRange>,
    /// `@mediaRange` déclarée mais inutilisable (signalée à la lecture) : l'entrée ne désigne
    /// rien, surtout pas la ressource entière.
    pub bad_range: bool,
}

/// `Initialization` (`@sourceURL`, `@range`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct UrlRange {
    pub url: Option<String>,
    pub range: Option<ByteRange>,
    /// `@range` déclarée mais inutilisable, comme [`SegmentUrl::bad_range`].
    pub bad_range: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Timeline {
    pub pos: Pos,
    pub entries: Vec<S>,
}

/// Entrée `S` d'une `SegmentTimeline` : ligne seule, sans chemin (mémoire bornée).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct S {
    pub line: u32,
    pub t: Option<u64>,
    pub d: u64,
    pub r: i64,
}
