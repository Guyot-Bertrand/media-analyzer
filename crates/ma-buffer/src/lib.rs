//! Buffers du décodeur de référence, sans lecture, ni base, ni phrase : T-STD d'une vidéo dans un flux
//! de transport ([`Tstd`]), H.222.0 §2.4.2 (MPEG-2), §2.14.3.1 (H.264) et §2.17.2 (HEVC).
//!
//! Les limites de niveau et les HRD arrivent en nombres ([`AvcLimits`], [`HevcLimits`],
//! [`Mpeg2Limits`]) ; les fautes sortent par un [`Sink`], à regrouper en épisodes
//! ([`ma_core::EpisodeTracker`]) par l'appelant.

pub mod messages;
mod params;
mod state;
mod steps;
mod tstd;
mod wire;

pub use params::{
    AvcLimits, Cpb, HevcLimits, Mpeg2Limits, NoModel, TB_BYTES, Tolerance, Transfer, TstdParams,
};
pub use tstd::{Au, Buf, Entry, MAX_WAITING, Sink, Tstd};
