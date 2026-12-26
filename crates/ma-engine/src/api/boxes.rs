//! Contrat des requêtes agrégées de l'onglet Boîtes (M8b Tâche 17b) : carte des boîtes
//! (`box_map`, G1), entrelacement des pistes (`interleave`, G2), frise des fragments
//! (`fragment_timeline`, G3), groupes de l'arbre d'un fMP4 local (`box_groups`, Q4 · B),
//! « Aller à » (`box_goto`) et recherche (`box_search`). Ajouts v1 (le contrat ne fait que
//! grandir) ; offsets relatifs au début de la portée, comme `BoxView`.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{BoxKnownName, Severity};

/// Durée d'une tranche de l'entrelacement, en secondes.
pub const INTERLEAVE_SLICE_S: f64 = ma_open::INTERLEAVE_SLICE_S;
/// Tranches de l'entrelacement au plus (`truncated` au-delà).
pub const MAX_INTERLEAVE_SLICES: u32 = ma_open::MAX_INTERLEAVE_SLICES;
/// Blocs de la frise au plus (agrégats au-delà).
pub const MAX_TIMELINE_BLOCKS: u32 = ma_open::MAX_TIMELINE_BLOCKS;
/// Fragments d'un groupe par nombre ; seuil de groupement de l'arbre.
pub const BOX_GROUP_COUNT: u32 = ma_open::BOX_GROUP_COUNT;
/// Occurrences comptées au plus par `box_search`.
pub const MAX_SEARCH_HITS: u32 = ma_open::MAX_SEARCH_HITS;
/// Chemins rendus par page de `box_search`.
pub const SEARCH_PAGE: u32 = ma_open::SEARCH_PAGE;

/// Bloc de la carte des boîtes : boîte d'un niveau, sa LED (pire gravité des messages placés
/// dans sa plage) et le nombre d'événements (`emsg`) qu'elle contient.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct BoxMapBlock {
    pub path: Vec<u32>,
    pub kind: String,
    #[ts(type = "number")]
    pub offset: u64,
    #[ts(type = "number")]
    pub size: u64,
    pub known: BoxKnownName,
    pub led: Option<Severity>,
    pub events: u32,
}

/// Carte des boîtes (`box_map`, G1) : bande des boîtes de 1er niveau et un étage (filles) par
/// boîte du chemin demandé ; au plus `MAX_BOX_PAGE` boîtes par étage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct BoxMap {
    /// Taille de la portée.
    #[ts(type = "number")]
    pub total: u64,
    pub top: Vec<BoxMapBlock>,
    pub levels: Vec<Vec<BoxMapBlock>>,
    /// Un étage au moins est coupé (boîtes non rendues).
    pub truncated: bool,
}

/// Tranche de l'entrelacement : octets par piste des morceaux qui y commencent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct InterleaveSlice {
    pub start_s: f64,
    /// `[track_ID, octets]`, par `track_ID` croissant.
    #[ts(type = "Array<[number, number]>")]
    pub bytes: Vec<(u32, u64)>,
    /// Plus petit offset d'un morceau de la tranche et fin du dernier (0 et 0 : vide).
    #[ts(type = "number")]
    pub first_offset: u64,
    #[ts(type = "number")]
    pub end_offset: u64,
}

/// Entrelacement des pistes dans le `mdat` (`interleave`, G2) d'un MP4 non fragmenté, d'après
/// `stsc`, `stco`/`co64`, `stsz` et `stts` (jamais le `mdat`) ; vide pour un fMP4.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct Interleave {
    pub slice_s: f64,
    /// Tranches contiguës depuis 0.
    pub slices: Vec<InterleaveSlice>,
    /// Au-delà de `MAX_INTERLEAVE_SLICES` tranches, ou table illisible ou coupée.
    pub truncated: bool,
}

/// Bloc de la frise : un fragment (`moof`) sur sa piste de référence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct FragmentBlock {
    /// Segment de la variante qui le porte (`None` : fMP4 local).
    pub segment: Option<u32>,
    pub fragment: u32,
    pub track: u32,
    /// Instant de décodage de son 1er échantillon (son `tfdt`), en secondes de l'horloge
    /// commune : la frise est en temps de décodage.
    pub tfdt_s: Option<f64>,
    /// Ajout v1 (M8d, DASH) : place de `tfdt_s` dans la présentation (début de sa Period,
    /// `presentationTimeOffset` retiré) ; absent hors DASH, où `tfdt_s` est la place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub start_s: Option<f64>,
    pub duration_s: Option<f64>,
    /// Son 1er échantillon est un point d'accès.
    pub rap: bool,
    pub emsg: u32,
    /// Un `sidx` le précède.
    pub sidx: bool,
    /// Écart à la fin du précédent de la piste : positif, trou ; négatif, recouvrement.
    pub gap_s: Option<f64>,
    pub reconstructed: bool,
}

/// Fragments consécutifs agrégés au-delà de `MAX_TIMELINE_BLOCKS` blocs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct FragmentAggregate {
    pub from_s: f64,
    pub to_s: f64,
    pub fragments: u32,
    pub gaps: u32,
    pub overlaps: u32,
    pub emsg: u32,
}

/// Frise des fragments (`fragment_timeline`, G3). DASH (M8d) : fenêtre demandée et bornes des
/// agrégats dans la présentation, comme `FragmentBlock.start_s` ; blocs dans l'ordre de lecture.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct FragmentTimeline {
    pub blocks: Vec<FragmentBlock>,
    pub aggregates: Vec<FragmentAggregate>,
}

/// Genre d'un groupe de l'arbre.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum BoxGroupKind {
    Hour,
    TenMinutes,
    /// Par `BOX_GROUP_COUNT` fragments (sans `tfdt`).
    Count,
}

/// Groupe de l'arbre d'un fMP4 local : fragments `first..first + count` (portée
/// `segment` de chacun).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct BoxGroupView {
    pub index: u32,
    pub kind: BoxGroupKind,
    pub start_s: Option<f64>,
    pub first: u32,
    pub count: u32,
    pub led: Option<Severity>,
    /// Ajout (M8b, tour 1) : rangs de 1er niveau (portée `file`) de ses boîtes,
    /// `first_rank..end_rank` : page de l'arbre du groupe par `boxes` (`from` = `first_rank`) ;
    /// `null` si ses fragments ne sont pas rangés.
    pub first_rank: Option<u32>,
    pub end_rank: Option<u32>,
}

/// Place d'une boîte trouvée (`box_search`, `box_goto`) : offset dans la portée, fragment
/// qui la contient (`null` hors de tout fragment listé : `ftyp`, `moov`, `mfra`…) ; son
/// groupe est celui dont `first..first + count` contient le fragment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BoxPlace {
    #[ts(type = "number")]
    pub offset: u64,
    pub fragment: Option<u32>,
}

/// Cible de « Aller à » (`box_goto`) : chemin de la boîte, offset dans la portée, fragment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BoxLocation {
    pub path: Vec<u32>,
    #[ts(type = "number")]
    pub offset: u64,
    pub fragment: Option<u32>,
}

/// Groupes de l'arbre (`box_groups`, Q4 · B) ; vide sans groupement.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct BoxGroups {
    pub groups: Vec<BoxGroupView>,
}

/// Cible de « Aller à » (`box_goto`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BoxTarget {
    /// Offset dans la portée.
    Offset {
        #[ts(type = "number")]
        offset: u64,
    },
    /// Instant de décodage (celui de la frise) : `moof` du fragment qui le contient.
    Time { time_s: f64 },
}

/// Page de la recherche (`box_search`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct BoxSearchPage {
    /// Occurrences, au plus `MAX_SEARCH_HITS`.
    pub total: u32,
    /// Chemins des occurrences `from..from + SEARCH_PAGE`, ordre du fichier.
    pub hits: Vec<Vec<u32>>,
    /// Ajout (M8b, tour 1) : place de chaque occurrence de `hits` (même ordre).
    pub places: Vec<BoxPlace>,
    /// Plus de `MAX_SEARCH_HITS` occurrences.
    pub capped: bool,
}
