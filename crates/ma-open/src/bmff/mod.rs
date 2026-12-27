//! Fichiers ISO BMFF (MP4, MOV, fMP4 ; spec M8 §3.4, MP4.OPEN.01, MP4.DEMUX.01) : lecteur du registre
//! ([`BmffReader`], détection [`detect_bmff`]), index tiré des tables ([`BmffIndex`],
//! PERF.MP4.OPEN.01), source d'AU en Annex B ([`BmffAuSource`], [`to_annex_b`]), média ouvert
//! ([`BmffMedia`]).
//!
//! Fichier non fragmenté (Tâches 8 et 9 de M8b) et film fragmenté (fMP4, CMAF ; Tâche 10) : les
//! fragments sont lus un à un après le `moov` et versés aux pistes (module `media`), chacun listé
//! ([`FragmentList`]) ; un fragment seul (sans `moov`) s'ouvre sans image, et se rouvre avec
//! un init désigné (module `fragment_only`, Tâche 16). Une piste vidéo de codec non
//! pris en charge est signalée (`mp4-codec-unsupported`) et listée comme piste `VideoOther`. Les
//! pistes audio, de sous-titres et de données ont leurs unités, tirées des tables ou des
//! fragments (module `tracks`), alignées par période (module `align`) ; un fichier sans vidéo lue (`.m4a`)
//! s'ouvre (`mp4-no-video`).
//!
//! Aucune entrée de l'index ni aucune unité n'est sans instant : les tables donnent le PTS exact
//! de chaque échantillon (l'alignement par période de `ma-align`, `PeriodPicker`, sans borne en
//! position, n'a donc jamais d'unité sans temps à compter).

mod aggregate;
mod align;
mod annexb;
mod bytes;
mod declared;
mod events;
mod fragment_only;
mod fragments;
mod head;
mod index;
mod inspect;
mod media;
mod pass;
mod reader;
mod report;
mod source;
mod tracks;

pub use aggregate::{
    BOX_GROUP_COUNT, BoxGroup, BoxLocation, BoxMapData, BoxPlace, GAP_TOLERANCE_S, GotoTarget,
    GroupKind, INTERLEAVE_SLICE_S, InterleaveData, InterleaveSliceData, MAX_INTERLEAVE_SLICES,
    MAX_SEARCH_HITS, MAX_TIMELINE_BLOCKS, MapBlock, ROWS_BATCH, SEARCH_PAGE, SearchPage,
    TimelineAggregate, TimelineBlock, TimelineData,
};
pub(crate) use annexb::START_CODE;
pub use annexb::{AnnexBError, to_annex_b};
pub use declared::DeclaredOptions;
pub(crate) use events::bounded_text;
pub use events::{EMSG_TRACK, MAX_MP4_EVENTS};
pub use fragment_only::{
    FragmentOnly, InitMismatch, MAX_CHECKED_FRAGMENTS, MAX_LISTED, MAX_LONE_TRACKS, suggest_init,
};
pub(crate) use fragment_only::{check_init, fragment_tracks};
pub use fragments::{FragmentList, FragmentRow, MAX_FRAGMENTS};
pub use head::HEAD_BYTES;
pub use index::{BMFF_RECORD_BYTES, BmffIndex, BmffSample};
pub use inspect::{
    BmffStructure, BoxBytesData, BoxDetailData, BoxEntry, BoxError, BoxField, BoxKnown, BoxNote,
    BoxScope, FileLayout, GROUP_BYTES, MAX_LIST, MovieInfo, TrackInfo, TrackStats, UntrackedStats,
};
pub(crate) use media::BmffExtras;
pub use media::BmffMedia;
pub(crate) use pass::{BmffFile, SampleMap};
pub use reader::{BmffKind, BmffReader, detect_bmff};
pub use source::BmffAuSource;
