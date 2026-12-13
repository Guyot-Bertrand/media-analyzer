//! Contrôles ETSI TR 101 290 (priorités 1 et 2) d'un flux de transport MPEG-2.
//!
//! [`TrAnalyzer`] est un analyseur pur : il reçoit chaque événement du scanner de `ma-ts`
//! ([`ma_ts::ScanEvent`]) avec son instant d'arrivée, et rend des occurrences d'indicateurs et des
//! informations ([`TrOutput`]), messages identifiés par une clé Fluent. Ses réglages
//! ([`TrConfig`]) suivent les valeurs de la norme. Aucun `unsafe`, aucun texte en langue
//! naturelle, aucune panique sur une donnée invalide.
//!
//! Indicateurs évalués ici : synchronisation (1.1, 1.2, avec hystérésis), continuité (1.4),
//! erreur de transport (2.1, avec l'option TEI), tables (1.3, 1.5, 1.6, 2.2, 2.6), PCR (2.3a,
//! 2.3b, 2.4, avec la mesure informative du débit moyen d'une minute) et PTS (2.5).
//!
//! [`TrObserver`] branche l'analyseur sur les passes de `ma-ts` ([`ma_ts::PacketObserver`]) et
//! écrit en base, sous l'identifiant de son analyse, les occurrences (position, programme,
//! arrivée, image courante, cause), le résumé et l'histogramme (hors sourdine) et les états.
//!
//! [`BitrateMeter`] compte les paquets par PID en tranches de 100 ms d'arrivée ;
//! [`BitrateObserver`] le branche sur les passes et écrit tranches, totaux et base de temps du
//! multiplex : parts en paquets, débit moyen, minimum et maximum sur fenêtre glissante et série du
//! graphe sont calculés à la requête par `ma-store`.
//!
//! [`TransportAnalysis`] tient l'analyse de transport d'un fichier ouvert : greffons lancés avec
//! l'indexation ou à la demande ([`Launch`], [`AnalysisOptions`]), réanalyse qui remplace la
//! précédente (D4), annulable, attendant l'index complet, et requêtes sur les résultats courants.

mod analyzer;
mod bitrate;
mod config;
mod continuity;
mod messages;
mod observer;
mod pcr;
mod programs;
mod pts;
mod session;
mod sync;
mod tables;
#[cfg(any(test, feature = "testutil"))]
pub mod testmux;

pub use analyzer::{TrAnalyzer, TrOutput};
pub use bitrate::{BitrateMeter, BitrateObserver};
pub use config::{MAX_MEAN_RATE_WINDOW, TeiPolicy, TrConfig, TrConfigError};
pub use messages::{MESSAGES, indicator_of};
pub use observer::{MAX_HELD_OUTPUTS, MAX_PENDING_OCCURRENCES, TrObserver, TrObserverStats};
pub use pcr::{
    ACCURACY_HALF_WINDOW, ACCURACY_MIN_INTERVALS, MEAN_RATE_DECIMATION_TICKS, VBR_TOLERANCE_PPM,
};
pub use session::{
    AnalysisOptions, AnalyzeError, DEFAULT_BITRATE_LAUNCH, DEFAULT_TR_LAUNCH, Launch,
    TransportAnalysis, TransportFailure,
};
#[cfg(any(test, feature = "testutil"))]
pub use testmux::SynthMux;
