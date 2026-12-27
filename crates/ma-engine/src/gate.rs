//! Barrière de navigation (décision D5) : les lectures de fichier des passes de fond cèdent à la
//! navigation, en décodage logiciel comme matériel.
//!
//! Une navigation est active tant qu'une demande d'image est en attente (une [`NavGuard`] rendue
//! par [`NavGate::nav_begin`] est tenue), puis pendant [`NAV_HOLD`] après la dernière servie.
//! Pendant une navigation active, une lecture d'une passe de fond attend à la barrière, au plus
//! [`MAX_YIELD`] : la passe ralentit mais avance, et son annulation reste sous 500 ms. Hors
//! navigation, la barrière ne retient rien.
//!
//! **Plancher de progression** : après chaque attente, le lecteur enveloppé a une fenêtre libre où
//! il n'attend plus, jusqu'à [`FREE_BYTES`] lus ou [`FREE_TIME`] écoulé (le premier atteint). Le
//! compte se fait au volume lu, pas à l'appel : des lectures de 64 Kio et de 1 Mio sont traitées de
//! même. Le plancher vaut **par lecteur partagé du média**, pas par passe : un même lecteur
//! enveloppé sert les passes transport, syntaxe et syntaxe de fond du média, qui se partagent donc
//! sa fenêtre libre. Sans ce plancher, une passe à petites lectures (syntaxe) ne progressait
//! presque plus pendant un parcours image par image continu (0,6 Mio/s, `docs/11-mesures-m5.md`
//! §1).
//!
//! Retenue d'abord au seul décodage logiciel, la barrière vaut aussi en matériel depuis la mesure
//! de D8 (Tâche 21 de M5, `docs/11-mesures-m5.md` §1) : en VA-API, les passes de fond relisant le
//! fichier pendant un parcours image par image ralentissaient les pas avant (p90 × 1,18), le
//! processeur et le GPU intégré se partageant la mémoire.
//!
//! La barrière enveloppe le lecteur ([`NavGate::wrap`]) donné aux analyses : aucun code d'analyse
//! ne change.

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use ma_io::{IoError, ReadAt};

/// Durée pendant laquelle une navigation reste active après la dernière image servie.
pub const NAV_HOLD: Duration = Duration::from_millis(150);
/// Attente maximale d'une lecture de fond à la barrière.
pub const MAX_YIELD: Duration = Duration::from_millis(100);
/// Fenêtre libre d'un lecteur après une attente : volume lu sans attendre de nouveau. Avec
/// [`FREE_TIME`], réglé par la mesure (`docs/11-mesures-m5.md` §1.7) : sous navigation continue,
/// les passes de `uhd_big` gardent environ le quart de leur débit au repos.
pub const FREE_BYTES: u64 = 32 << 20;
/// Fenêtre libre d'un lecteur après une attente : durée sans attendre de nouveau.
pub const FREE_TIME: Duration = Duration::from_millis(100);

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
pub(crate) struct NavGate {
    nav: Mutex<Nav>,
    changed: Condvar,
    /// Fenêtre libre d'un lecteur après une attente : volume, durée (la 1re atteinte la ferme).
    free_bytes: u64,
    free_time: Duration,
}

impl Default for NavGate {
    fn default() -> Self {
        Self::with_free(FREE_BYTES, FREE_TIME)
    }
}

impl NavGate {
    /// Barrière dont la fenêtre libre d'un lecteur, après chaque attente, va jusqu'à `free_bytes`
    /// lus ou `free_time` écoulé.
    pub fn with_free(free_bytes: u64, free_time: Duration) -> Self {
        Self {
            nav: Mutex::default(),
            changed: Condvar::new(),
            free_bytes,
            free_time,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Nav> {
        // Aucun invariant ne reste rompu au milieu d'une section : un verrou empoisonné se relit.
        self.nav.lock().unwrap_or_else(PoisonError::into_inner)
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

    /// Appelé avant une lecture d'une passe de fond (hors de sa fenêtre libre) et avant le
    /// démarrage d'un travail de fond : en navigation active, attend au plus [`MAX_YIELD`].
    /// Rend `true` si l'appel a attendu.
    pub fn yield_point(&self) -> bool {
        let deadline = Instant::now() + MAX_YIELD;
        let mut nav = self.lock();
        let mut waited = false;
        loop {
            let now = Instant::now();
            if now >= deadline {
                return waited;
            }
            let Some(until) = nav.held_until(now, deadline) else {
                return waited;
            };
            waited = true;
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
            window: Mutex::default(),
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

/// Fenêtre libre d'un lecteur : ouverte après une attente, fermée au premier des deux plafonds.
#[derive(Default)]
struct Window {
    until: Option<Instant>,
    bytes_left: u64,
}

impl Window {
    fn open(&self, now: Instant) -> bool {
        self.bytes_left > 0 && self.until.is_some_and(|until| now < until)
    }
}

/// Lecteur d'une passe de fond, retenu à la barrière hors de sa fenêtre libre.
struct GatedReader {
    gate: Arc<NavGate>,
    inner: Arc<dyn ReadAt>,
    window: Mutex<Window>,
}

impl GatedReader {
    /// Attend si la navigation est active et que la fenêtre de progression est fermée.
    fn wait(&self) {
        if !self.window().open(Instant::now()) && self.gate.yield_point() {
            // Plancher de progression : après une attente, `free_bytes` lus ou `free_time`
            // écoulé sans attendre de nouveau, quelle que soit la taille des lectures.
            *self.window() = Window {
                until: Some(Instant::now() + self.gate.free_time),
                bytes_left: self.gate.free_bytes,
            };
        }
    }

    fn counted(&self, read: Result<usize, IoError>) -> Result<usize, IoError> {
        let n = read?;
        let mut w = self.window();
        w.bytes_left = w.bytes_left.saturating_sub(n as u64);
        Ok(n)
    }

    fn window(&self) -> MutexGuard<'_, Window> {
        self.window.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl ReadAt for GatedReader {
    fn len(&self) -> u64 {
        self.inner.len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        self.wait();
        self.counted(self.inner.read_at(offset, buf))
    }

    fn read_until(
        &self,
        offset: u64,
        buf: &mut [u8],
        stop: &Arc<AtomicBool>,
    ) -> Result<usize, IoError> {
        self.wait();
        self.counted(self.inner.read_until(offset, buf, stop))
    }

    fn resume_point(&self, failed_offset: u64) -> Option<u64> {
        self.inner.resume_point(failed_offset)
    }

    fn failure_start(&self, offset: u64) -> Option<u64> {
        self.inner.failure_start(offset)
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
    fn gate_holds_background_reads_during_navigation() {
        let gate = Arc::new(NavGate::default());
        // Hors navigation : rien n'est retenu.
        let t = timed(|| {
            gate.yield_point();
        });
        assert!(t < Duration::from_millis(5), "hors navigation : {t:?}");
        let nav = gate.nav_begin();
        let t = timed(|| {
            gate.yield_point();
        });
        assert!(
            (Duration::from_millis(90)..Duration::from_millis(250)).contains(&t),
            "en navigation : {t:?}"
        );
        drop(nav);
        // Encore active pendant `NAV_HOLD` après la dernière image servie.
        let t = timed(|| {
            gate.yield_point();
        });
        assert!(t >= Duration::from_millis(50), "pendant NAV_HOLD : {t:?}");
        std::thread::sleep(NAV_HOLD);
        let t = timed(|| {
            gate.yield_point();
        });
        assert!(t < Duration::from_millis(5), "navigation finie : {t:?}");
    }

    #[test]
    fn end_of_navigation_releases_a_waiting_read_after_nav_hold() {
        let gate = Arc::new(NavGate::default());
        // Une demande servie il y a 100 ms : la navigation finit 50 ms plus tard, bien avant
        // `MAX_YIELD`. Bornes larges des deux côtés (30 ms d'avance et 50 ms de retard du réveil
        // tolérés) ; la borne haute, `MAX_YIELD`, est la seule qui distingue un réveil par la fin de
        // navigation d'une attente menée à son plafond.
        drop(gate.nav_begin());
        std::thread::sleep(Duration::from_millis(100));
        let t = timed(|| {
            gate.yield_point();
        });
        assert!(t < MAX_YIELD, "relâché à {t:?}, pas avant MAX_YIELD");
        assert!(t >= Duration::from_millis(20), "relâché trop tôt : {t:?}");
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

    /// Source à segment perdu `[4, 6)` : reprise après lui, préfixe sain jusqu'à lui.
    struct Lossy;

    impl ReadAt for Lossy {
        fn len(&self) -> u64 {
            10
        }

        fn read_at(&self, _offset: u64, _buf: &mut [u8]) -> Result<usize, IoError> {
            Ok(0)
        }

        /// Dit par son nombre d'octets si l'arrêt lui est parvenu.
        fn read_until(
            &self,
            _: u64,
            _: &mut [u8],
            stop: &Arc<AtomicBool>,
        ) -> Result<usize, IoError> {
            Ok(usize::from(stop.load(std::sync::atomic::Ordering::SeqCst)))
        }

        fn resume_point(&self, failed_offset: u64) -> Option<u64> {
            (failed_offset < 6).then_some(6)
        }

        fn failure_start(&self, offset: u64) -> Option<u64> {
            (offset < 6).then_some(4)
        }
    }

    /// La barrière transmet les points de reprise : la réanalyse TR, qui lit par elle, saute un
    /// segment perdu au lieu de s'arrêter (SEG.MISSING.01).
    #[ma_trace::covers("SEG.MISSING.01")]
    #[test]
    fn wrapped_reader_forwards_resume_hooks() {
        let gate = Arc::new(NavGate::default());
        let reader = gate.wrap(Arc::new(Lossy));
        assert_eq!(reader.resume_point(5), Some(6));
        assert_eq!(reader.resume_point(7), None);
        assert_eq!(reader.failure_start(2), Some(4));
        assert_eq!(reader.failure_start(8), None);
    }

    /// Et l'arrêt d'une lecture : l'annulation du contrôle vidéo n'attend pas le serveur.
    #[ma_trace::covers("VCONF.RUN.02")]
    #[test]
    fn wrapped_reader_forwards_the_stop() {
        let reader = Arc::new(NavGate::default()).wrap(Arc::new(Lossy));
        for raised in [false, true] {
            let stop = Arc::new(AtomicBool::new(raised));
            let got = reader.read_until(0, &mut [0; 4], &stop).expect("lecture");
            assert_eq!(got, usize::from(raised));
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
        assert!(t < Duration::from_millis(5), "hors navigation : {t:?}");
        let _nav = gate.nav_begin();
        let t = timed(|| assert_eq!(reader.read_at(8, &mut buf).expect("lecture"), 2));
        assert_eq!(buf[..2], [8, 9]);
        assert!(t >= Duration::from_millis(90), "en navigation : {t:?}");
    }

    /// Lit `chunk` octets en boucle par `reader` pendant `span` ; rend les octets lus et le nombre
    /// de lectures.
    fn read_for(reader: &Arc<dyn ReadAt>, chunk: usize, span: Duration) -> (u64, u32) {
        let mut buf = vec![0_u8; chunk];
        let (mut bytes, mut reads) = (0_u64, 0_u32);
        let start = Instant::now();
        while start.elapsed() < span {
            bytes += reader.read_at(0, &mut buf).expect("lecture") as u64;
            reads += 1;
        }
        (bytes, reads)
    }

    const MIB: usize = 1 << 20;

    #[test]
    fn continuous_navigation_keeps_a_progress_floor_counted_per_volume() {
        // Fenêtre bornée par le volume seul (durée très longue) : 1 Mio après chaque attente.
        let gate = Arc::new(NavGate::with_free(MIB as u64, Duration::from_secs(10)));
        let _nav = gate.nav_begin();
        let source: Arc<dyn ReadAt> = Arc::new(Bytes(vec![7; MIB]));
        let reader = gate.wrap(Arc::clone(&source));
        // Environ 5 attentes de `MAX_YIELD` en 550 ms, chacune suivie d'1 Mio lu sans attendre.
        let span = Duration::from_millis(550);
        let (small, small_reads) = read_for(&reader, 64 << 10, span);
        let (large, _) = read_for(&reader, MIB, span);
        let floor = 4 * MIB as u64;
        assert!(small >= floor, "lectures de 64 Kio : {small} octets");
        assert!(large >= floor, "lectures de 1 Mio : {large} octets");
        // Compté au volume, pas à l'appel : même progression quelle que soit la taille des
        // lectures (à une fenêtre près).
        assert!(
            small.abs_diff(large) <= 2 * MIB as u64,
            "{small} contre {large}"
        );
        assert!(small_reads > 16, "{small_reads} lectures de 64 Kio");
    }

    struct Slow(Duration);

    impl ReadAt for Slow {
        fn len(&self) -> u64 {
            u64::MAX
        }

        fn read_at(&self, _: u64, buf: &mut [u8]) -> Result<usize, IoError> {
            std::thread::sleep(self.0);
            Ok(buf.len())
        }
    }

    #[test]
    fn free_window_also_ends_after_its_duration() {
        // Fenêtre bornée par la durée seule : 30 ms de lectures de 10 ms après chaque attente.
        let gate = Arc::new(NavGate::with_free(u64::MAX, Duration::from_millis(30)));
        let _nav = gate.nav_begin();
        let reader = gate.wrap(Arc::new(Slow(Duration::from_millis(10))));
        let (_, reads) = read_for(&reader, 4096, Duration::from_millis(420));
        // Cycles d'environ 140 ms (100 ms d'attente, 3 ou 4 lectures) : une dizaine de lectures,
        // contre une quarantaine sans barrière.
        assert!((6..=20).contains(&reads), "{reads} lectures");
    }

    #[test]
    fn without_navigation_a_reader_never_waits() {
        let gate = Arc::new(NavGate::default());
        let reader = gate.wrap(Arc::new(Bytes(vec![7; MIB])));
        let mut buf = vec![0_u8; 64 << 10];
        let t = timed(|| {
            for _ in 0..1_000 {
                reader.read_at(0, &mut buf).expect("lecture");
            }
        });
        assert!(t < Duration::from_millis(200), "1 000 lectures en {t:?}");
    }

    #[test]
    fn panic_while_navigating_still_releases_the_gate() {
        let gate = Arc::new(NavGate::default());
        let navigator = {
            let gate = Arc::clone(&gate);
            std::thread::spawn(move || {
                let _nav = gate.nav_begin();
                panic!("demande d'image en échec");
            })
        };
        assert!(navigator.join().is_err());
        std::thread::sleep(NAV_HOLD);
        let t = timed(|| {
            gate.yield_point();
        });
        assert!(t < Duration::from_millis(5), "barrière tenue : {t:?}");
    }
}
