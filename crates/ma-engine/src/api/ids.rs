//! Identifiants de session et de tâche.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Session du moteur : compteur du processus à partir de 1, jamais réutilisé.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
pub struct SessionId(#[ts(type = "number")] pub u64);

/// Tâche de l'ordonnanceur ; ordonnée par ordre de soumission.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, TS)]
pub struct JobId(#[ts(type = "number")] pub u64);
