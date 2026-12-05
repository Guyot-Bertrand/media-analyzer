//! Ouverture d'un média, hors de tout conteneur supposé.
//!
//! - Registre de formats ([`Registry`], spec M2b §3.3) : détection par le contenu, lecteurs
//!   ([`FormatReader`]) qui rendent un [`MediaFile`] ; ressources désignées par une
//!   [`Location`] et ouvertes par un [`Resolver`] (rien ne suppose un fichier local unique ni du
//!   TS : M8 y ajoute HLS, DASH, fMP4, MP4/MOV sans refonte). Erreurs d'ouverture identifiées
//!   par une clé Fluent ([`OpenError::message_id`], STRUCT.OPEN.04).
//! - Lecteurs du MVP : TS ([`TsReader`], sur `ma_ts::TsFile`) et ES bruts ([`EsReader`]).
//!   Un TS expose son analyse de transport ([`MediaFile::transport`],
//!   `ma_tr101290::TransportAnalysis`) : greffons lancés avec l'indexation ou à la demande selon
//!   les réglages du registre ([`Registry::mvp_with`]), réanalyse, annulée par `close`.
//! - [`EsFile`] : flux élémentaire vidéo brut (H.264, HEVC, MPEG-2 sans conteneur,
//!   STRUCT.OPEN.03, détecté par `ma_es::detect_es`) indexé sur sa base de travail ; sa source
//!   ([`EsAuSource`]) est en **ordre de décodage, sans horodatage** (`PtsOrder::Decode`,
//!   spec M2b §10.2).
//! - Arbres syntaxiques d'une image à la demande ([`SyntaxAccess`], [`MediaFile::syntax`]) :
//!   jeux de paramètres en vigueur et unités de l'image, pour un TS et pour un ES brut.
//! - Contrôle de syntaxe vidéo ([`SyntaxAnalysis`], [`MediaFile::syntax_analysis`]) : lancé avec
//!   l'indexation ou à la demande selon [`OpenOptions::syntax`] ([`Registry::mvp_opts`]),
//!   relancé par [`SyntaxAnalysis::check`], annulé par `close`.
//! - Ouverture hors du fil appelant ([`Opener`], [`OpenTask`], spec M2b §3.4, PERF.JOB.01) :
//!   état observable, abandon qui n'attend jamais un `open(2)` bloqué ; fichier courant
//!   ([`Current`]) dont le changement supprime la base précédente (SET.WORK.01).
//! - Les erreurs d'indexation sont celles de `ma-ts` ([`IndexError`], réexportée).

mod check;
mod es_file;
mod messages;
mod readers;
mod registry;
mod syntax;
mod task;

pub use check::{CheckError, SyntaxAnalysis};
pub use es_file::{ES_PTS_STEP, ES_RECORD_BYTES, ES_TRACK, EsAuInfo, EsAuSource, EsFile, EsIndex};
pub use ma_io::{PROBE_BYTES, Source};
pub use ma_tr101290::Launch;
pub use ma_ts::IndexError;
pub use messages::MESSAGES;
pub use readers::{EsReader, TsReader};
pub use registry::{
    AlignError, DEFAULT_SYNTAX_LAUNCH, FormatKind, FormatReader, FsResolver, Input, Location,
    MediaFile, OpenError, OpenOptions, Registry, Resolver, RootKind, VideoTrack,
};
pub use syntax::{FrameData, FrameSyntax, MAX_POC_WALK, SeqStats, SyntaxAccess, SyntaxError};
pub use task::{Current, OpenStatus, OpenTask, Opener};
