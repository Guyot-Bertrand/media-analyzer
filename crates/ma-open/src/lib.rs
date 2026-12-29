//! Ouverture d'un média, hors de tout conteneur supposé.
//!
//! - Registre de formats ([`Registry`], spec M2b §3.3) : détection par le contenu, lecteurs
//!   ([`FormatReader`]) qui rendent un [`MediaFile`] ; ressources désignées par une
//!   [`Location`] et ouvertes par un [`Resolver`] (rien ne suppose un fichier local unique ni du
//!   TS : M8 y ajoute HLS, DASH, fMP4, MP4/MOV sans refonte). Erreurs d'ouverture identifiées
//!   par une clé Fluent ([`OpenError::message_id`], STRUCT.OPEN.04).
//! - Lecteurs du MVP : TS ([`TsReader`], sur `ma_ts::TsFile`), MP4/MOV ([`BmffReader`], index
//!   tiré des tables, AU en Annex B : module [`bmff`]) et ES bruts ([`EsReader`]).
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
//!   état observable, fichier pris sans attendre ([`OpenTask::take_ready`]), abandon qui
//!   n'attend jamais un `open(2)` bloqué ; format imposé ([`ForcedFormat`],
//!   [`Registry::probe_as`], [`Opener::start_as`]). Le fichier courant (SET.WORK.01) est tenu par
//!   la session de `ma-engine`.
//! - Fichier ouvert pilotable sans attente : informations d'une image ([`FrameInfo`],
//!   [`MediaFile::frame_info`]), arrêt de l'indexation sans fermer
//!   ([`MediaFile::cancel_index`]), structure d'un TS et sa génération
//!   ([`MediaFile::ts_structure`]), lecteur des passes de fond enveloppé
//!   ([`OpenOptions::background_reader`]).
//! - Les erreurs d'indexation sont celles de `ma-ts` ([`IndexError`], réexportée).

pub mod bmff;
mod buffers;
mod check;
mod conform;
mod es_file;
mod messages;
pub mod ott;
mod pass_reader;
mod readers;
mod registry;
mod syntax;
mod task;
mod timing;

pub use bmff::{
    AnnexBError, BMFF_RECORD_BYTES, BmffAuSource, BmffKind, BmffMedia, BmffReader, BmffSample,
    BmffStructure, BoxBytesData, BoxDetailData, BoxEntry, BoxError, BoxField, BoxKnown, BoxNote,
    BoxScope, DeclaredOptions, EMSG_TRACK, FileLayout, FragmentList, FragmentOnly, FragmentRow,
    GROUP_BYTES, InitMismatch, MAX_FRAGMENTS, MAX_LIST, MAX_MP4_EVENTS, MovieInfo, TrackInfo,
    TrackStats, UntrackedStats, detect_bmff, suggest_init, to_annex_b,
};
pub use bmff::{
    BOX_GROUP_COUNT, BoxGroup, BoxLocation, BoxMapData, BoxPlace, GAP_TOLERANCE_S, GotoTarget,
    GroupKind, INTERLEAVE_SLICE_S, InterleaveData, InterleaveSliceData, MAX_INTERLEAVE_SLICES,
    MAX_SEARCH_HITS, MAX_TIMELINE_BLOCKS, MapBlock, ROWS_BATCH, SEARCH_PAGE, SearchPage,
    TimelineAggregate, TimelineBlock, TimelineData,
};
pub use buffers::{BuffersAnalysis, FineCurves, MAX_FINE, PictureMark, Removal};
pub use check::{CheckError, CheckOptions, CheckState, CheckStatus, SyntaxAnalysis};
pub use conform::Gap;
pub use es_file::{ES_PTS_STEP, ES_RECORD_BYTES, ES_TRACK, EsAuInfo, EsAuSource, EsFile, EsIndex};
pub use ma_conform::{
    ConfRule, Enabled, Needs, RULES, SubFamily, Why, Wrapping, fact_of_syntax_rule, judges,
    knows_profile,
};
pub use ma_io::{PROBE_BYTES, Source};
pub use ma_timing::Families;
pub use ma_tr101290::Launch;
pub use ma_ts::IndexError;
pub use messages::{MESSAGES, MP4_INIT_INCOMPATIBLE};
pub use readers::{EsReader, TsReader};
pub use registry::{
    AlignError, BackgroundReader, DEFAULT_SYNTAX_LAUNCH, ForcedFormat, FormatKind, FormatReader,
    FrameAt, FrameInfo, FsResolver, Input, LOCATION_UNSUPPORTED, LOCATION_VARIANT, Location,
    MediaFile, OpenError, OpenOptions, RangeBody, ReadIf, Registry, Resolver, RootKind, SizedHead,
    VariantInput, VariantRef, VideoTrack,
};
pub use syntax::{
    FactsQuality, FrameData, FrameSyntax, MAX_POC_WALK, RatedFacts, SeqStats, SyntaxAccess,
    SyntaxError,
};
pub use task::{OpenStatus, OpenTask, Opener};
pub use timing::{PictureRow, PictureTimes, TimingAnalysis, TimingOptions};
