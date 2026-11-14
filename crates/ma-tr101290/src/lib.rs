//! Contrôles ETSI TR 101 290 (priorités 1 et 2) d'un flux de transport MPEG-2.
//!
//! [`TrAnalyzer`] est un analyseur pur : il reçoit chaque événement du scanner de `ma-ts`
//! ([`ma_ts::ScanEvent`]) avec son instant d'arrivée, et rend des occurrences d'indicateurs et des
//! informations ([`TrOutput`]), messages identifiés par une clé Fluent. Ses réglages
//! ([`TrConfig`]) suivent les valeurs de la norme. Aucun `unsafe`, aucun texte en langue
//! naturelle, aucune panique sur une donnée invalide.
//!
//! Indicateurs évalués ici : synchronisation (1.1, 1.2, avec hystérésis), continuité (1.4) et
//! erreur de transport (2.1, avec l'option TEI).

mod analyzer;
mod config;
mod continuity;
mod messages;
mod programs;
mod sync;
mod tables;
#[cfg(any(test, feature = "testutil"))]
pub mod testmux;

pub use analyzer::{TrAnalyzer, TrOutput};
pub use config::{TeiPolicy, TrConfig};
pub use messages::MESSAGES;
#[cfg(any(test, feature = "testutil"))]
pub use testmux::SynthMux;
