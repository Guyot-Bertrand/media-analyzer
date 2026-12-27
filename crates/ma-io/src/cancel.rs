//! Arrêt demandé d'une lecture ou d'une requête ([`Cancel`]).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Jeton d'annulation consulté pendant une attente.
pub trait Cancel: Send + Sync {
    /// L'arrêt est demandé.
    fn is_cancelled(&self) -> bool;
}

impl Cancel for AtomicBool {
    fn is_cancelled(&self) -> bool {
        self.load(Ordering::SeqCst)
    }
}

impl<T: Cancel + ?Sized> Cancel for Arc<T> {
    fn is_cancelled(&self) -> bool {
        (**self).is_cancelled()
    }
}

impl<T: Cancel + ?Sized> Cancel for &T {
    fn is_cancelled(&self) -> bool {
        (**self).is_cancelled()
    }
}

/// L'un ou l'autre des deux jetons.
#[derive(Debug, Clone, Copy)]
pub struct EitherCancel<A, B>(pub A, pub B);

impl<A: Cancel, B: Cancel> Cancel for EitherCancel<A, B> {
    fn is_cancelled(&self) -> bool {
        self.0.is_cancelled() || self.1.is_cancelled()
    }
}
