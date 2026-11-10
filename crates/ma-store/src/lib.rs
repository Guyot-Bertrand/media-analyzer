//! Espace de travail SQLite temporaire du fichier courant (spec M2b §3.1).
//!
//! - [`Workspace`] : dossier de travail, verrou d'instance, nettoyage des bases laissées par une
//!   instance arrêtée, création des bases ;
//! - [`Store`] : une base jetable, supprimée à la fermeture ([`Store::discard`] ou `Drop`) ;
//! - [`work_dir_from`], [`default_work_dir`] : choix du dossier ;
//! - [`TextRenderer`], [`StoredMessage`] : le moteur n'émet aucun texte, l'appelant le rend.
//!
//! Noms dans le dossier : `ma-<pid>-<nonce hex>.lock` (verrou de l'instance), puis
//! `ma-<pid>-<nonce hex>-<n>.sqlite` et ses `-wal`, `-shm`. Aucun autre fichier n'est supprimé.

mod error;
mod messages;
mod schema;
mod store;
mod workspace;

pub use error::StoreError;
pub use messages::MESSAGES;
pub use store::{Store, StoreOptions, StoredMessage, TextRenderer};
pub use workspace::{
    CleanupReport, WORK_DIR_ENV, Workspace, default_work_dir, is_remote_fs_type,
    path_is_on_remote_fs, release_shared_workspace, shared_workspace, work_dir_from,
};
