//! Types partagés du moteur de Media Analyzer : codec et entrées d'index (`media`), horodatages
//! et déroulement des compteurs 33 bits (`time`), messages identifiés par une clé Fluent
//! (`message`), présence des horodatages ([`StampFlags`]), indicateurs TR 101 290 (`tr`), pistes et
//! unités horodatées (`track`),
//! interprétations des champs de syntaxe et code temporel (`syntax`), discontinuités déclarées
//! d'une ressource segmentée (`discontinuities`), délais des SEI de timing ([`SeiTiming`]), faits typés d'une vidéo ([`facts`]), métadonnées
//! HDR et Dolby Vision ([`hdr`]), débit max sur une seconde ([`SlidingMax`]), défauts regroupés en
//! épisodes ([`EpisodeTracker`]). Aucune dépendance, aucun `unsafe`, aucun texte en langue naturelle.

mod delays;
pub mod descriptors;
mod discontinuities;
mod episodes;
pub mod facts;
pub mod hdr;
mod integrity;
mod media;
mod message;
mod rates;
mod refs;
mod signal;
mod stamps;
mod syntax;
mod time;
mod tr;
mod track;
mod userinfo;

pub use delays::{BufferingPeriod, InitialDelay, SeiTiming};
pub use discontinuities::{DiscCursor, Discontinuities};
pub use episodes::{
    At, Clause, Episode, EpisodeRule, EpisodeTracker, Episodes, MAX_EPISODES, MAX_START_WAIT,
    Unjudged, UnjudgedWhy, Worst,
};
pub use integrity::{CountDoubt, DependsOn, Integrity, LostCount, LostStart, LostWhy, StampSource};
pub use media::{
    AuReadError, AuSource, Codec, FrameEntry, Leading, PictureType, PtsOrder, RapKind,
};
pub use message::{
    ArrivalSource, CONTEXT_PARAMS, Family, Message, MessageSink, MsgDef, Param, Severity, VecSink,
};
pub use rates::SlidingMax;
pub use refs::{KeptRef, Marking, Mmco, Mpeg2Cadence, PictureRefs};
pub use signal::Signal;
pub use stamps::StampFlags;
pub use syntax::{
    BlockRun, Chroma, Interp, Label, MAX_GRID_BLOCKS, ParamKind, PicInfo, PicStructure, PixelRect,
    Ratio, Rational, Scan, SeqInfo, SliceArea, SliceGrid, SliceShape, TileGrid, Timecode,
};
pub use time::{AxisTime, PCR_HZ, PCR_TOLERANCE, PTS_HZ, Pcr, STAMP_TOLERANCE, TsUnwrapper};
pub use tr::{Cause, CauseKind, Indicator, IndicatorState, TICKS_PER_SECOND};
pub use track::{
    AlignRule, AlignStatus, Alignment, AudioCodec, Samples, TimeKind, TrackHorizon, TrackKind,
    TrackSegment, TrackUnits, Unit, UnitKind,
};
pub use userinfo::mask_userinfo;

/// Avancement de l'indexation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Progress {
    /// Fin du dernier paquet traité (offset dans le fichier).
    pub bytes_done: u64,
    pub bytes_total: u64,
    /// L'indexation est allée jusqu'à la fin du fichier.
    pub complete: bool,
}
