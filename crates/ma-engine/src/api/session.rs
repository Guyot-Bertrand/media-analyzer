//! Réponses et état de session.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{JobId, SessionId};

/// Réponse d'une requête bornée ou différée ; cite toujours la session qui l'a produite.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Reply<T> {
    /// Réponse arrivée dans le budget.
    Ready { session: SessionId, value: T },
    /// La requête continue comme tâche ; son résultat se prend par `job_result`.
    Deferred { session: SessionId, job: JobId },
}

/// Réponse d'une méthode qui rend sa donnée directement (sans différé) ; cite la session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct Answer<T> {
    pub session: SessionId,
    pub value: T,
}

/// État de la session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    /// Aucun fichier.
    Idle,
    Opening,
    /// Extension inconnue : le format est à choisir.
    NeedsFormat,
    /// Première image publiée (l'indexation peut continuer).
    Ready,
    Failed,
    Closed,
}
