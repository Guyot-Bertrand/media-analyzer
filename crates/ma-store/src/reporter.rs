//! Compte rendu d'une analyse par l'observateur d'une passe (contrôles, débits) : il vérifie que
//! son analyse est toujours la courante de son genre, publie son avancement et la clôt une fois.
//!
//! - **détachement** : dès que [`RunReporter::check`] constate qu'une autre analyse du même genre
//!   a été lancée ([`Store::current_run`]), le rapporteur est détaché pour de bon : plus aucune
//!   écriture, pas même la fin (l'écrivain jetterait de toute façon les lots d'une analyse
//!   remplacée ; l'observateur s'épargne aussi le travail) ;
//! - **une seule fin** : [`RunReporter::complete`] ou [`RunReporter::abort`], la première qui
//!   arrive ; les suivantes sont sans effet. Toutes deux attendent la validation, pour que
//!   l'état soit lisible dès le retour de la passe.

use std::sync::Arc;

use crate::error::StoreError;
use crate::runs::{RunId, RunKind, RunStatus};
use crate::store::Store;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Live,
    Detached,
    Ended,
}

/// Avancement et fin de l'analyse `run` du genre `kind`.
pub struct RunReporter {
    store: Arc<Store>,
    kind: RunKind,
    track: Option<u32>,
    run: RunId,
    phase: Phase,
}

impl std::fmt::Debug for RunReporter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunReporter")
            .field("kind", &self.kind)
            .field("track", &self.track)
            .field("run", &self.run)
            .field("phase", &self.phase)
            .finish_non_exhaustive()
    }
}

impl RunReporter {
    #[must_use]
    pub fn new(store: Arc<Store>, kind: RunKind, run: RunId) -> RunReporter {
        RunReporter {
            store,
            kind,
            track: None,
            run,
            phase: Phase::Live,
        }
    }

    /// Pour une analyse par piste ([`Store::begin_track_run`]).
    #[must_use]
    pub fn for_track(store: Arc<Store>, kind: RunKind, track: u32, run: RunId) -> RunReporter {
        RunReporter {
            track: Some(track),
            ..RunReporter::new(store, kind, run)
        }
    }

    #[must_use]
    pub fn store(&self) -> &Arc<Store> {
        &self.store
    }

    #[must_use]
    pub fn run(&self) -> RunId {
        self.run
    }

    /// Vrai si l'analyse est toujours la courante de son genre et pas encore close. Le premier
    /// constat contraire détache le rapporteur pour de bon.
    pub fn check(&mut self) -> bool {
        let current = match self.track {
            Some(track) => self.store.current_track_run(self.kind, track),
            None => self.store.current_run(self.kind),
        };
        if self.phase == Phase::Live && current != Some(self.run) {
            self.phase = Phase::Detached;
        }
        self.phase == Phase::Live
    }

    /// Octets parcourus (sans effet une fois détaché ou clos).
    ///
    /// # Errors
    /// `Discarded`, `WriterStopped`, `WriterFailed`.
    pub fn progress(&self, done: u64) -> Result<(), StoreError> {
        if self.phase != Phase::Live {
            return Ok(());
        }
        self.store.set_run_progress(self.run, done)
    }

    /// Fin de passe allée au bout : avancement `end`, état `Complete`, validation attendue.
    /// Sans effet si le rapporteur est détaché (vérifié ici) ou déjà clos.
    ///
    /// # Errors
    /// `Discarded`, `WriterStopped`, `WriterFailed`.
    pub fn complete(&mut self, end: u64) -> Result<(), StoreError> {
        if !self.check() {
            return Ok(());
        }
        self.phase = Phase::Ended;
        self.store.set_run_progress(self.run, end)?;
        self.store.end_run(self.run, RunStatus::Complete)?;
        self.store.flush()
    }

    /// Passe interrompue (`Cancelled`, `Failed`) : état écrit et validation attendue, erreurs
    /// ignorées (la base peut être la cause de l'arrêt). Ne panique pas. Sans effet si le
    /// rapporteur est détaché ou déjà clos.
    pub fn abort(&mut self, status: RunStatus) {
        if !self.check() {
            return;
        }
        self.phase = Phase::Ended;
        if self.store.end_run(self.run, status).is_ok() {
            let _ = self.store.flush();
        }
    }
}
