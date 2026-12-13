//! Requêtes bornées (décision D3) : exécutées sur un fil interactif, attendues au plus
//! [`QUERY_BUDGET`] sur le fil appelant, puis rendues en différé (la tâche continue, annulable, et
//! son résultat se prend par [`Scheduler::take_result`]).

use std::time::{Duration, Instant};

use crate::api::{ApiError, JobResult, MsgRef, Reply, SessionId};
use crate::messages;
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
    ///
    /// Une requête annulée pendant `run` finit `Cancelled` (`job_result` rend `Cancelled`), même
    /// si `run` a fini sa lecture : la plupart des requêtes ne consultent pas le jeton pendant
    /// la lecture, leur résultat est relabellisé après elle.
    pub fn query<T: Send + 'static>(
        &self,
        session: SessionId,
        slot: &'static str,
        run: impl FnOnce(&JobCtx) -> Result<T, ApiError> + Send + 'static,
    ) -> Result<Reply<T>, ApiError> {
        let deadline = Instant::now() + QUERY_BUDGET;
        let job = self.enqueue_query(session, slot, move |ctx: &JobCtx| {
            let out = run(ctx);
            if ctx.cancel.is_cancelled() {
                return Err(ApiError::Cancelled);
            }
            out
        });
        match self.await_query(session, job, deadline) {
            Awaited::Finished(outcome) => {
                downcast(outcome).map(|value| Reply::Ready { session, value })
            }
            Awaited::Deferred => Ok(Reply::Deferred { session, job }),
        }
    }

    /// Comme [`Scheduler::query`], pour une méthode de l'API : la valeur d'une réponse différée
    /// se prend par `job_result`, qui rend un [`JobResult`]. La tâche garde donc
    /// `wrap(valeur)` ; une réponse dans le budget est rendue par `unwrap`.
    pub fn query_api<T: Send + 'static>(
        &self,
        session: SessionId,
        slot: &'static str,
        wrap: fn(T) -> JobResult,
        unwrap: fn(JobResult) -> Option<T>,
        run: impl FnOnce(&JobCtx) -> Result<T, ApiError> + Send + 'static,
    ) -> Result<Reply<T>, ApiError> {
        match self.query(session, slot, move |ctx| run(ctx).map(wrap))? {
            Reply::Ready { session, value } => unwrap(value)
                .map(|value| Reply::Ready { session, value })
                .ok_or(ApiError::Internal {
                    message: MsgRef::plain(messages::API_INTERNAL),
                }),
            Reply::Deferred { session, job } => Ok(Reply::Deferred { session, job }),
        }
    }
}
