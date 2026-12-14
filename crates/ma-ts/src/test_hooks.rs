//! Crochets de test de la passe d'indexation (feature `test-hooks`, jamais en production) :
//! retenir le fil `ma-index` à un point précis jusqu'à un signal du test, pour rendre
//! déterministes des fenêtres que le minutage seul ne garantit pas (annulation lue avant la fin
//! du parcours, index complet dont la passe n'est pas encore finie).
//!
//! Une retenue vise la prochaine passe d'indexation d'une source de `len` octets : une longueur
//! propre au test (fichier modifié pour lui) la réserve à sa passe, même quand d'autres tests
//! indexent dans le même processus. Elle sert une fois.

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
}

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
    /// Attend que le fil soit retenu au point visé (sans limite : le test qui la pose sait que
    /// la passe y arrive).
    pub fn wait_reached(&self) {
        let mut st = self.gate.lock();
        while !st.0 {
            st = self
                .gate
                .changed
                .wait(st)
                .unwrap_or_else(PoisonError::into_inner);
        }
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

/// Appelé par la passe au point `point` : retenue tant que le test ne l'a pas libérée.
pub(crate) fn at(len: u64, point: HoldPoint) {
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
        st = gate
            .changed
            .wait(st)
            .unwrap_or_else(PoisonError::into_inner);
    }
}
