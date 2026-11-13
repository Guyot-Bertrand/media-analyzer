//! Espace de travail SQLite temporaire du fichier courant (spec M2b §3.1).
//!
//! - [`Workspace`] : dossier de travail, verrou d'instance, nettoyage des bases laissées par une
//!   instance arrêtée, création des bases ;
//! - [`Store`] : une base jetable, supprimée à la fermeture ([`Store::discard`] ou `Drop`) ;
//!   écriture par un fil dédié à file bornée ([`WRITE_QUEUE`]), lectures sur deux connexions
//!   (navigation, requêtes) qui n'attendent jamais l'écrivain ;
//! - [`FrameIndex`] : table d'images compacte en mémoire (≤ 16 octets par image) et détail non
//!   encore validé ;
//! - [`PcrRow`], [`TrackRow`], unités ([`ma_core::Unit`]) : PCR, pistes et unités horodatées ;
//! - [`work_dir_from`], [`default_work_dir`] : choix du dossier ;
//! - rapport ([`Store::message_sink`], [`Store::messages`], [`MessageFilter`]…) : messages en base,
//!   mise en sourdine par `(analyse, id, pid)` ([`DEFAULT_MUTE_AFTER`]), groupes, pagination par
//!   curseur, recherche plein texte ;
//! - analyses successives ([`Store::begin_run`], [`RunKind`], [`RunInfo`]) : remplacement au
//!   lancement, lots d'une analyse périmée jetés ;
//! - [`TextRenderer`], [`StoredMessage`] : le moteur n'émet aucun texte, l'appelant le rend.
//!
//! Noms dans le dossier : `ma-<pid>-<nonce hex>.lock` (verrou de l'instance), puis
//! `ma-<pid>-<nonce hex>-<n>.sqlite` et ses `-wal`, `-shm`. Aucun autre fichier n'est supprimé.

mod error;
mod frames;
mod messages;
mod report;
mod runs;
mod schema;
mod search;
mod store;
mod units;
mod workspace;
mod writer;

pub use error::StoreError;
pub use frames::{BLOCK, Detail, FrameIndex};
pub use messages::MESSAGES;
pub use report::{MESSAGE_BATCH, MessageCounts, MessageFilter, MessageGroup, PageFrom, StoreSink};
pub use runs::{RunId, RunInfo, RunKind, RunStatus};
pub use store::{DEFAULT_MUTE_AFTER, Store, StoreOptions, StoredMessage, TextRenderer};
pub use units::{MAX_UNIT_TICKS, PcrRow, TrackRow, Untimed};
pub use workspace::{
    CleanupReport, WORK_DIR_ENV, Workspace, default_work_dir, is_remote_fs_type,
    path_is_on_remote_fs, release_shared_workspace, shared_workspace, work_dir_from,
};
pub use writer::{
    MAX_BATCH_ROWS, MAX_BATCHES_PER_COMMIT, MAX_UNCOMMITTED_BATCHES, WRITE_QUEUE, WriterStats,
};
