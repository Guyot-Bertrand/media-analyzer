//! Buffers du décodeur de référence, sans lecture, ni base, ni phrase :
//!
//! - T-STD d'une vidéo dans un flux de transport ([`Tstd`]), H.222.0 §2.4.2 (MPEG-2), §2.14.3.1 (H.264)
//!   et §2.17.2 (HEVC) ;
//! - CPB déclaré par un HRD ([`Cpb`]), H.264 et H.265 annexe C, avec l'accord des horodatages
//!   ([`StampAgreement`]) et la régularité des sorties ([`OutputRegularity`]) ;
//! - DPB en images ([`Dpb`]), H.264 et H.265 annexe C, et VBV MPEG-2 ([`Vbv`]), H.262 annexe C ;
//! - CPB estimé quand rien n'est déclaré ([`EstimatedCpb`]) : des informations, jamais un verdict.
//!
//! Les limites de niveau et les HRD arrivent en nombres ([`AvcLimits`], [`HevcLimits`],
//! [`Mpeg2Limits`], [`CpbParams`], [`Assumptions`]) ; les fautes sortent par un [`Sink`], à regrouper en
//! épisodes ([`ma_core::EpisodeTracker`]) par l'appelant.

mod cpb;
mod dpb;
mod estimate;
mod hrd_output;
pub mod messages;
mod params;
mod state;
mod steps;
mod tstd;
mod vbv;
pub mod wire;

pub use cpb::{Cpb, CpbParams, HRD_UNITS, HrdAu, HrdTest, HrdTimes};
pub use dpb::{Dpb, DpbClock, DpbPicture};
pub use estimate::{Assumptions, EstimatedCpb};
pub use hrd_output::{
    OutputPicture, OutputRegularity, STAMP_DRIFT_PPM, StampAgreement, output_ticks,
};
pub use params::{
    AvcLimits, HevcLimits, Mpeg2Limits, NoModel, STILL_DELAY, TB_BYTES, Tolerance, Transfer,
    TstdParams,
};
pub use tstd::{Au, Buf, Entry, MAX_WAITING, Sink, Tstd};
pub use vbv::{Vbv, VbvIntervals, VbvParams, VbvPicture};
