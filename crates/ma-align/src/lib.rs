//! Cœur d'alignement commun aux conteneurs (spec M2b §3.2, §5 ; spec M8-0 §6 ; spec M8 §3.4 ;
//! DATA.ALIGN.01, MP4.ALIGN.01) : « une image et tout ce qui l'accompagne ».
//!
//! Le cœur interroge la base (`ma-store`) sans connaître le conteneur : un lecteur lui donne
//! l'image à aligner ([`FrameSpan`], dans le repère de sa vidéo), les pistes à aligner et un
//! [`SegmentPicker`] qui choisit, pour chaque piste, les segments candidats et dit si l'ensemble
//! est définitif ; le cœur fait le reste ([`align`]) :
//!
//! - **requêtes par règle** sur le candidat rendu ;
//! - **statuts** (`Partial`, `NearDiscontinuity`, `Complete`) ;
//! - **fenêtre des unités sans instant**.
//!
//! Deux choix de segments :
//!
//! - TS (`ma-ts`, `TsPicker`) : table de correspondance entre segments de PTS de la vidéo et de la
//!   piste, par la position du paquet de l'image, l'écart de multiplexage, le temps et les
//!   ruptures de PCR ;
//! - conteneurs à horloge commune (MP4, fMP4) : [`PeriodPicker`], le segment de piste de la
//!   période de l'image, sans décalage.

mod core;
mod facts;
mod period;

pub use crate::core::{
    Candidate, FrameSpan, MAX_ALIGN_UNITS, MAX_TRACK_UNITS, Picked, SegmentPicker, align,
};
pub use facts::{FactsCache, TrackFacts};
pub use period::PeriodPicker;
