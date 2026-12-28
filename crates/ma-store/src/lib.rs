//! Espace de travail SQLite temporaire du fichier courant (spec M2b §3.1).
//!
//! - [`Workspace`] : dossier de travail, verrou d'instance, nettoyage des bases laissées par une
//!   instance arrêtée, création des bases ;
//! - [`Store`] : une base jetable, supprimée à la fermeture ([`Store::discard`] ou `Drop`) ;
//!   écriture par un fil dédié à file bornée ([`WRITE_QUEUE`]), lectures sur trois connexions,
//!   une par voie ([`ReadLane`] : navigation, requêtes, analyses), qui n'attendent jamais
//!   l'écrivain ni une autre voie ;
//! - [`FrameIndex`] : table d'images compacte en mémoire (≤ 16 octets par image) et détail non
//!   encore validé ;
//! - [`PcrRow`], [`TrackRow`], unités ([`ma_core::Unit`]) : PCR, pistes et unités horodatées ;
//! - [`work_dir_from`], [`default_work_dir`] : choix du dossier ;
//! - borne de l'espace ([`Workspace::set_max_bytes`], [`Workspace::usage`],
//!   [`Workspace::over_budget`]), vidage ([`Workspace::empty`]) et cache de segments sur disque
//!   ([`SegCache`]) ;
//! - rapport ([`Store::message_sink`], [`Store::messages`], [`MessageFilter`]…) : messages en base,
//!   mise en sourdine par `(analyse, id, pid)` ([`DEFAULT_MUTE_AFTER`]), groupes, pagination par
//!   curseur, recherche plein texte ;
//! - analyses successives ([`Store::begin_run`], [`RunKind`], [`RunInfo`]) : remplacement au
//!   lancement, lots d'une analyse périmée jetés ; [`RunReporter`] : avancement, détachement et
//!   fin d'une analyse, pour les observateurs de passe ;
//! - résultats TR 101 290 ([`Store::put_tr`], [`Store::tr_states`], [`Store::tr_summary`],
//!   [`Store::tr_histogram`], [`Store::pcr_info`]) et débits ([`Store::put_bitrate`],
//!   [`Store::bitrate_stats`], [`Store::bitrate_series`]) d'une analyse, ramenés à N points ;
//! - analyses par piste ([`Store::begin_track_run`]) : courbes ([`CurveBuilder`],
//!   [`Store::put_curves`], [`Store::curve`]), tronçons, épisodes ([`StoreSink::push_episode`],
//!   [`Store::episodes`]) et bilan des règles ([`Store::rule_results`]) ;
//! - jeux de paramètres vidéo ([`Store::put_param_sets`], [`Store::param_sets_at`],
//!   [`Store::param_sets_for`], [`ParamSetRow`]) : une ligne par changement, jeux en vigueur à
//!   une image ;
//! - verdicts de la conformité vidéo ([`StoreSink::push_with`], [`Store::verdicts`],
//!   [`Store::unjudged`]), par séquence, fait et règle, indépendants de la sourdine ;
//! - événements des segments et du manifeste ([`Store::put_events`], [`Store::events`],
//!   [`Store::event_count`], [`Store::events_at`], [`EventRow`], [`EventFilter`]) ;
//! - [`TextRenderer`], [`StoredMessage`] : le moteur n'émet aucun texte, l'appelant le rend.
//!
//! Noms dans le dossier : `ma-<pid>-<nonce hex>.lock` (verrou de l'instance), puis
//! `ma-<pid>-<nonce hex>-<n>.sqlite` et ses `-wal`, `-shm`, et les dossiers de cache
//! `ma-<pid>-<nonce hex>-<n>.segs/`. Aucun autre fichier n'est supprimé.

mod bitrate;
mod curves;
mod error;
mod events;
mod frames;
mod messages;
mod params;
mod report;
mod reporter;
mod runs;
mod schema;
mod search;
mod seg_cache;
mod store;
mod tr;
mod units;
mod verdicts;
mod workspace;
mod writer;

pub use bitrate::{
    BitrateStats, BrBatch, BrSlicePos, BrSliceRow, BrTiming, MAX_SERIES_POINTS, PidRate,
    SLICE_TICKS, SeriesPoint,
};
pub use curves::{
    CurveAssumptions, CurveBatch, CurveBlock, CurveBuilder, CurveCheckpoint, CurveId, CurveInfoRow,
    CurveLimit, CurveSegmentRow, CurveSlice, CurveStats, EpisodeRow, MAX_CHECKPOINT_BYTES,
    MAX_CURVE_POINTS, RuleResultRow, RuleUnjudgedRow, TimingInfoRow, curve_points_end,
};
pub use error::StoreError;
pub use events::{
    EVENT_BATCH_BYTES, EventFilter, EventKind, EventRow, EventSource, MAX_EVENT_PAYLOAD,
    MAX_EVENT_TEXT,
};
pub use frames::{BLOCK, Detail, FrameIndex};
pub use messages::{CACHE_FULL, MESSAGES, WORKSPACE_BUSY, WORKSPACE_FULL, WORKSPACE_LOW_DISK};
pub use params::{MAX_OWN_SETS, ParamSetRow, ParamSetsFor};
pub use report::{
    FrameScope, MARK_STEP, MESSAGE_BATCH, ManifestSel, MessageCounts, MessageFilter, MessageGroup,
    NodeCounts, PageAt, PageFrom, PidSel, RangeMark, RunScope, StoreSink, TrackCounts,
};
pub use reporter::RunReporter;
pub use runs::{RunId, RunInfo, RunKind, RunStatus};
pub use schema::SCHEMA_VERSION;
pub use seg_cache::SegCache;
pub use store::{DEFAULT_MUTE_AFTER, ReadLane, Store, StoreOptions, StoredMessage, TextRenderer};
#[cfg(feature = "test-hooks")]
pub use store::{HoldJoined, WriterHold};
pub use tr::{
    HIST_BUCKETS, HistDelta, MAX_PCR_POINTS, OccurrencePos, PcrInfoRow, TrBatch, TrStateRow,
    TrSummaryRow,
};
pub use units::{MAX_UNIT_TICKS, PcrRow, TrackRow, Untimed};
pub use verdicts::{MeasuredRow, SequenceResults, UnjudgedRow, Verdict, VerdictRow};
pub use workspace::{
    CleanupReport, DEFAULT_MAX_BYTES, Disk, TempWorkspace, WORK_DIR_ENV, Workspace, WorkspaceUsage,
    default_work_dir, free_disk_bytes, is_remote_fs_type, path_is_on_remote_fs,
    release_shared_workspace, shared_workspace, work_dir_from,
};
pub use writer::{
    MAX_BATCH_ROWS, MAX_BATCHES_PER_COMMIT, MAX_UNCOMMITTED_BATCHES, WRITE_QUEUE, WriterStats,
};
