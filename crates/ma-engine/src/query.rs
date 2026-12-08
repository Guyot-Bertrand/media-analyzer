//! Requêtes bornées (décision D3) : exécutées sur un fil interactif, attendues au plus
//! [`QUERY_BUDGET`] sur le fil appelant, puis rendues en différé (la tâche continue, annulable, et
//! son résultat se prend par [`Scheduler::take_result`]).
#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "branchées par les requêtes du moteur (Tâches 11 à 17)"
    )
)]

use std::time::{Duration, Instant};

use crate::api::{ApiError, Reply, SessionId};
use crate::sched::{Awaited, JobCtx, Scheduler, downcast};

/// Attente sur le fil appelant avant de différer : 80 ms, pour que l'appelant reprenne la main en
/// moins de 100 ms.
pub const QUERY_BUDGET: Duration = Duration::from_millis(80);

impl Scheduler {
    /// Exécute `run` sur un fil interactif ; attend au plus [`QUERY_BUDGET`], puis rend
    /// `Deferred { session, job }` (la tâche continue). `Ready` et `Deferred` portent `session`.
    ///
    /// `slot` identifie la méthode : une requête différée encore en cours du même
    /// `(session, slot)` est annulée, et celles qui sont finies sont retirées.
    pub fn query<T: Send + 'static>(
        &self,
        session: SessionId,
        slot: &'static str,
        run: impl FnOnce(&JobCtx) -> Result<T, ApiError> + Send + 'static,
    ) -> Result<Reply<T>, ApiError> {
        let deadline = Instant::now() + QUERY_BUDGET;
        let job = self.enqueue_query(session, slot, run);
        match self.await_query(session, job, deadline) {
            Awaited::Finished(outcome) => {
                downcast(outcome).map(|value| Reply::Ready { session, value })
            }
            Awaited::Deferred => Ok(Reply::Deferred { session, job }),
        }
    }
}
