//! Signal de réveil partagé entre fils : un fil attend qu'un état change, borné par un délai ;
//! un autre change l'état puis appelle [`Signal::notify`]. Sert aux attentes des sources réseau
//! (données arrivées, annulation) sans attente active.

use std::sync::{Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Réveil d'attentes bornées (`Mutex` + `Condvar`). L'état attendu appartient à l'appelant
/// (atomiques, verrou propre) : le signal ne porte que le réveil.
#[derive(Debug, Default)]
pub struct Signal {
    lock: Mutex<()>,
    cond: Condvar,
}

impl Signal {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Réveille toutes les attentes en cours. À appeler **après** avoir changé l'état attendu.
    pub fn notify(&self) {
        let _guard = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        self.cond.notify_all();
    }

    /// Attend tant que `pending()` est vrai, au plus `timeout` ; rend `pending()` final inversé
    /// (vrai = prêt).
    ///
    /// `pending` est évalué sous le verrou du signal : un `notify` fait après un changement d'état
    /// n'est jamais perdu. Il ne doit donc pas appeler `notify` sur ce même signal.
    pub fn wait_while(&self, timeout: Duration, mut pending: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now().checked_add(timeout);
        let mut guard = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if !pending() {
                return true;
            }
            // Délai irreprésentable : attente par tranches d'une heure.
            let left = deadline.map_or(Duration::from_secs(3600), |d| {
                d.saturating_duration_since(Instant::now())
            });
            if left.is_zero() {
                return !pending();
            }
            guard = self
                .cond
                .wait_timeout(guard, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn signal_wakes_waiter() {
        let sig = Arc::new(Signal::new());
        let ready = Arc::new(AtomicBool::new(false));
        let (s, r) = (Arc::clone(&sig), Arc::clone(&ready));
        let waiter = std::thread::spawn(move || {
            let t0 = Instant::now();
            let ok = s.wait_while(Duration::from_secs(1), || !r.load(Ordering::SeqCst));
            (ok, t0)
        });
        std::thread::sleep(Duration::from_millis(20));
        let woke_at = Instant::now();
        ready.store(true, Ordering::SeqCst);
        sig.notify();
        let (ok, _) = waiter.join().unwrap();
        assert!(ok);
        assert!(
            woke_at.elapsed() < Duration::from_millis(50),
            "{:?}",
            woke_at.elapsed()
        );
    }

    #[test]
    fn signal_times_out() {
        let sig = Signal::new();
        let t0 = Instant::now();
        assert!(!sig.wait_while(Duration::from_millis(50), || true));
        let dt = t0.elapsed();
        assert!(
            dt >= Duration::from_millis(50) && dt < Duration::from_millis(500),
            "{dt:?}"
        );
    }

    #[test]
    fn signal_ready_returns_at_once() {
        let sig = Signal::new();
        assert!(sig.wait_while(Duration::from_secs(10), || false));
        sig.notify(); // sans attente : sans effet
    }
}
