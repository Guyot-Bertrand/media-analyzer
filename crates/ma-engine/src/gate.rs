//! Barrière de navigation (décision D5) : en décodage logiciel, les lectures de fichier des passes
//! de fond cèdent à la navigation.
//!
//! Une navigation est active tant qu'une demande d'image est en attente (une [`NavGuard`] rendue
//! par [`NavGate::nav_begin`] est tenue), puis pendant [`NAV_HOLD`] après la dernière servie. En
//! décodage logiciel et pendant une navigation active, chaque lecture d'une passe de fond attend
//! à la barrière, au plus [`MAX_YIELD`] : la passe ralentit mais avance, et son annulation reste
//! sous 500 ms. En décodage matériel, la barrière ne retient rien (une lecture atomique, sans
//! verrou).
//!
//! La barrière enveloppe le lecteur ([`NavGate::wrap`]) donné aux analyses : aucun code d'analyse
//! ne change.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use ma_io::{IoError, ReadAt};

/// Durée pendant laquelle une navigation reste active après la dernière image servie.
pub const NAV_HOLD: Duration = Duration::from_millis(150);
/// Attente maximale d'une lecture de fond à la barrière.
pub const MAX_YIELD: Duration = Duration::from_millis(100);

/// Demandes d'image en cours et fin de la dernière.
#[derive(Default)]
struct Nav {
    active: usize,
    last_end: Option<Instant>,
}

impl Nav {
    /// Instant jusqu'où la navigation reste active vue de `now` (`deadline` si une demande est en
    /// cours), `None` si elle ne l'est plus.
    fn held_until(&self, now: Instant, deadline: Instant) -> Option<Instant> {
        if self.active > 0 {
            return Some(deadline);
        }
        let end = self.last_end? + NAV_HOLD;
        (now < end).then_some(end.min(deadline))
    }
}

/// Barrière partagée entre le service d'images (qui signale la navigation) et les lecteurs des
/// passes de fond (qui y attendent).
#[derive(Default)]
pub(crate) struct NavGate {
    software: AtomicBool,
    nav: Mutex<Nav>,
    changed: Condvar,
}

impl NavGate {
    fn lock(&self) -> MutexGuard<'_, Nav> {
        // Aucun invariant ne reste rompu au milieu d'une section : un verrou empoisonné se relit.
        self.nav.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Mode de décodage effectif du service d'images : logiciel (`true`) ou matériel.
    pub fn set_software(&self, on: bool) {
        // Sous le verrou : un lecteur qui vient de lire `true` attend déjà quand on le réveille.
        let nav = self.lock();
        self.software.store(on, Ordering::Release);
        drop(nav);
        self.changed.notify_all();
    }

    /// Mode logiciel en vigueur (crochet de test).
    #[cfg(test)]
    pub(crate) fn is_software(&self) -> bool {
        self.software.load(Ordering::Acquire)
    }

    /// Une demande d'image commence ; elle finit quand la garde rendue est lâchée (même par une
    /// panique).
    pub fn nav_begin(self: &Arc<Self>) -> NavGuard {
        self.lock().active += 1;
        NavGuard {
            gate: Arc::clone(self),
        }
    }

    /// Une demande d'image est servie (ou abandonnée) : la navigation reste active [`NAV_HOLD`].
    fn nav_end(&self) {
        let mut nav = self.lock();
        nav.active = nav.active.saturating_sub(1);
        nav.last_end = Some(Instant::now());
        drop(nav);
        self.changed.notify_all();
    }

    /// Appelé avant chaque lecture d'une passe de fond : en logiciel et navigation active, attend
    /// au plus [`MAX_YIELD`].
    pub fn yield_point(&self) {
        if !self.software.load(Ordering::Acquire) {
            return;
        }
        let deadline = Instant::now() + MAX_YIELD;
        let mut nav = self.lock();
        loop {
            let now = Instant::now();
            if !self.software.load(Ordering::Acquire) || now >= deadline {
                return;
            }
            let Some(until) = nav.held_until(now, deadline) else {
                return;
            };
            nav = self
                .changed
                .wait_timeout(nav, until - now)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Enveloppe un lecteur : [`NavGate::yield_point`] avant chaque `read_at`.
    pub fn wrap(self: &Arc<Self>, r: Arc<dyn ReadAt>) -> Arc<dyn ReadAt> {
        Arc::new(GatedReader {
            gate: Arc::clone(self),
            inner: r,
        })
    }
}

/// Demande d'image en cours : la lâcher la finit ([`NavGate::nav_begin`]).
#[must_use = "la navigation finit quand la garde est lâchée"]
pub(crate) struct NavGuard {
    gate: Arc<NavGate>,
}

impl Drop for NavGuard {
    fn drop(&mut self) {
        self.gate.nav_end();
    }
}

/// Lecteur d'une passe de fond, retenu à la barrière.
struct GatedReader {
    gate: Arc<NavGate>,
    inner: Arc<dyn ReadAt>,
}

impl ReadAt for GatedReader {
    fn len(&self) -> u64 {
        self.inner.len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        self.gate.yield_point();
        self.inner.read_at(offset, buf)
    }
}

/// Nommé `sched_gate` pour rester sous le filtre `sched` de nextest.
#[cfg(test)]
mod sched_gate {
    use super::*;

    fn timed(f: impl FnOnce()) -> Duration {
        let start = Instant::now();
        f();
        start.elapsed()
    }

    #[test]
    fn gate_holds_background_reads_only_in_software_during_navigation() {
        let gate = Arc::new(NavGate::default());
        let nav = gate.nav_begin();
        // Matériel : rien n'est retenu, même en pleine navigation.
        let t = timed(|| gate.yield_point());
        assert!(t < Duration::from_millis(5), "matériel : {t:?}");
        gate.set_software(true);
        let t = timed(|| gate.yield_point());
        assert!(
            (Duration::from_millis(90)..Duration::from_millis(250)).contains(&t),
            "logiciel en navigation : {t:?}"
        );
        drop(nav);
        // Encore active pendant `NAV_HOLD` après la dernière image servie.
        let t = timed(|| gate.yield_point());
        assert!(t >= Duration::from_millis(50), "pendant NAV_HOLD : {t:?}");
        std::thread::sleep(NAV_HOLD);
        let t = timed(|| gate.yield_point());
        assert!(t < Duration::from_millis(5), "navigation finie : {t:?}");
        let _nav = gate.nav_begin();
        gate.set_software(false);
        let t = timed(|| gate.yield_point());
        assert!(t < Duration::from_millis(5), "retour au matériel : {t:?}");
    }

    #[test]
    fn switching_to_hardware_releases_a_waiting_read() {
        let gate = Arc::new(NavGate::default());
        gate.set_software(true);
        let _nav = gate.nav_begin();
        let waiter = {
            let gate = Arc::clone(&gate);
            std::thread::spawn(move || timed(|| gate.yield_point()))
        };
        std::thread::sleep(Duration::from_millis(20));
        gate.set_software(false);
        let t = waiter.join().expect("lecteur");
        assert!(t < Duration::from_millis(90), "relâché à {t:?}");
    }

    struct Bytes(Vec<u8>);

    impl ReadAt for Bytes {
        fn len(&self) -> u64 {
            self.0.len() as u64
        }

        fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
            let start = usize::try_from(offset).expect("décalage").min(self.0.len());
            let n = buf.len().min(self.0.len() - start);
            buf[..n].copy_from_slice(&self.0[start..start + n]);
            Ok(n)
        }
    }

    #[test]
    fn wrapped_reader_waits_at_the_gate() {
        let gate = Arc::new(NavGate::default());
        let reader = gate.wrap(Arc::new(Bytes((0..10).collect())));
        assert_eq!(reader.len(), 10);
        let mut buf = [0_u8; 4];
        let t = timed(|| assert_eq!(reader.read_at(3, &mut buf).expect("lecture"), 4));
        assert_eq!(buf, [3, 4, 5, 6]);
        assert!(t < Duration::from_millis(5), "matériel : {t:?}");
        gate.set_software(true);
        let _nav = gate.nav_begin();
        let t = timed(|| assert_eq!(reader.read_at(8, &mut buf).expect("lecture"), 2));
        assert_eq!(buf[..2], [8, 9]);
        assert!(
            t >= Duration::from_millis(90),
            "logiciel en navigation : {t:?}"
        );
    }

    #[test]
    fn panic_while_navigating_still_releases_the_gate() {
        let gate = Arc::new(NavGate::default());
        gate.set_software(true);
        let navigator = {
            let gate = Arc::clone(&gate);
            std::thread::spawn(move || {
                let _nav = gate.nav_begin();
                panic!("demande d'image en échec");
            })
        };
        assert!(navigator.join().is_err());
        std::thread::sleep(NAV_HOLD);
        let t = timed(|| gate.yield_point());
        assert!(t < Duration::from_millis(5), "barrière tenue : {t:?}");
    }
}
