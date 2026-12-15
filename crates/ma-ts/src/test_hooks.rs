//! Crochets de test de la passe d'indexation (feature `test-hooks`, jamais en production) :
//! retenir le fil `ma-index` à un point précis jusqu'à un signal du test, pour rendre
//! déterministes des fenêtres que le minutage seul ne garantit pas (annulation lue avant la fin
//! du parcours, index complet dont la passe n'est pas encore finie).
//!
//! Une retenue vise la prochaine passe d'indexation d'une source de `len` octets : une longueur
//! propre au test (fichier modifié pour lui) la réserve à sa passe, même quand d'autres tests
//! indexent dans le même processus. Elle sert une fois.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};

/// Point de la passe où le fil est retenu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldPoint {
    /// Premier point de contrôle (avant le test de l'annulation qui le suit) : rien n'est encore
    /// lu, une annulation demandée pendant la retenue est vue aussitôt après.
    FirstCheck,
    /// Index publié complet (`Progress::complete` posé), avant la fin du fil : la passe n'est
    /// pas encore finie (`TsFile::index_end` rend `None`).
    AfterComplete,
    /// Premier point de contrôle, après le premier, où des images sont publiées : à chaque
    /// point de contrôle (cadence de données : blocs et [`crate::PUBLISH_CHECK_PACKETS`]
    /// créneaux, jamais d'horloge), le préfixe stable est publié d'office ; dès qu'une piste a
    /// des images publiées, le fil est retenu jusqu'à la libération **ou l'annulation de la
    /// passe** (vue sans libération, à la consultation suivante de `cancel`). Sert au banc du
    /// pont : une indexation visiblement en cours, fichier prêt (première image publiée), que
    /// seule l'annulation de l'interface arrête. Une source dont aucune image n'est décidée
    /// avant la fin n'est jamais retenue.
    Published,
}

/// Intervalle de consultation de l'annulation pendant une retenue [`HoldPoint::Published`]
/// (aucun signal ne réveille le fil quand `cancel` passe à vrai).
const CANCEL_POLL: std::time::Duration = std::time::Duration::from_millis(5);

#[derive(Default)]
struct Gate {
    state: Mutex<(bool /* atteint */, bool /* libéré */)>,
    changed: Condvar,
}

impl Gate {
    fn lock(&self) -> std::sync::MutexGuard<'_, (bool, bool)> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

type Armed = Vec<(u64, HoldPoint, Arc<Gate>)>;

static ARMED: Mutex<Armed> = Mutex::new(Vec::new());

/// Retenue posée par [`hold`] ; la lâcher libère le fil.
pub struct Hold {
    gate: Arc<Gate>,
}

impl Hold {
    /// Attend que le fil soit retenu au point visé, au plus `limit` : vrai s'il l'est, faux à
    /// l'échéance (le test échoue alors au lieu de rester bloqué si la passe n'y arrive pas).
    #[must_use]
    pub fn wait_reached(&self, limit: std::time::Duration) -> bool {
        let st = self.gate.lock();
        let (st, _) = self
            .gate
            .changed
            .wait_timeout_while(st, limit, |st| !st.0)
            .unwrap_or_else(PoisonError::into_inner);
        st.0
    }

    /// Libère le fil (ou le laisse passer s'il n'est pas encore arrivé au point).
    pub fn release(&self) {
        self.gate.lock().1 = true;
        self.gate.changed.notify_all();
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        self.release();
        ARMED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|(_, _, g)| !Arc::ptr_eq(g, &self.gate));
    }
}

/// Retient la prochaine passe d'indexation d'une source de `len` octets au point `point`.
#[must_use]
pub fn hold(len: u64, point: HoldPoint) -> Hold {
    let gate = Arc::new(Gate::default());
    ARMED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push((len, point, Arc::clone(&gate)));
    Hold { gate }
}

/// Une retenue vise-t-elle la passe d'une source de `len` octets au point `point` ?
pub(crate) fn armed(len: u64, point: HoldPoint) -> bool {
    ARMED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .any(|(l, p, _)| *l == len && *p == point)
}

/// Appelé par la passe au point `point` : retenue tant que le test ne l'a pas libérée, ou (si
/// `cancel` est donné) jusqu'à ce que l'annulation soit demandée.
pub(crate) fn at(len: u64, point: HoldPoint, cancel: Option<&AtomicBool>) {
    let gate = {
        let mut armed = ARMED.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(i) = armed.iter().position(|(l, p, _)| *l == len && *p == point) else {
            return;
        };
        armed.swap_remove(i).2
    };
    let mut st = gate.lock();
    st.0 = true;
    gate.changed.notify_all();
    while !st.1 {
        match cancel {
            None => {
                st = gate
                    .changed
                    .wait(st)
                    .unwrap_or_else(PoisonError::into_inner);
            }
            Some(c) => {
                if c.load(Ordering::Relaxed) {
                    return;
                }
                st = gate
                    .changed
                    .wait_timeout(st, CANCEL_POLL)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Revue finale M6a R-m5 : une retenue jamais atteinte rend faux à l'échéance, une retenue
    /// atteinte rend vrai.
    #[test]
    fn wait_reached_is_bounded() {
        let never = hold(u64::MAX - 1, HoldPoint::FirstCheck);
        assert!(!never.wait_reached(std::time::Duration::from_millis(10)));
        let reached = hold(u64::MAX - 2, HoldPoint::FirstCheck);
        let t = std::thread::spawn(|| at(u64::MAX - 2, HoldPoint::FirstCheck, None));
        assert!(reached.wait_reached(std::time::Duration::from_secs(60)));
        reached.release();
        t.join().unwrap();
    }
}
