//! Fichier en mémoire à barrière (tests de `ma-open`) : les lectures qui dépassent `gate`
//! attendent sa levée ([`Gated::release`]) ; ouverture directe par un [`BmffReader`] ;
//! avancée de la barrière sur état ([`advance_until`]).

// Chaque test n'en emploie qu'une partie.
#![allow(dead_code)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use ma_io::{IoError, Locality, ReadAt, Source, SourceImpl};
use ma_open::{BmffMedia, BmffReader, FsResolver, Input, Location};
use ma_store::{StoreOptions, Workspace};

/// Délai de garde d'une lecture bloquée par la barrière.
const GATE_WAIT: Duration = Duration::from_secs(60);

/// Délai de garde d'une attente d'état de [`advance_until`].
const STATE_WAIT: Duration = Duration::from_secs(30);

/// Cadence de publication de l'indexation BMFF (`PUBLISH_EVERY` de `ma-open`, 100 ms), avec
/// une marge.
const PUBLISH_CADENCE: Duration = Duration::from_millis(130);

/// Fichier en mémoire, local ; les lectures qui dépassent `gate` attendent la levée de la
/// barrière.
#[derive(Debug)]
pub struct Gated {
    pub data: Vec<u8>,
    pub gate: AtomicU64,
    /// Lectures bloquées en ce moment à la barrière.
    stalled: AtomicUsize,
    /// Barrière vue par la dernière lecture bloquée.
    stalled_at: AtomicU64,
}

impl Gated {
    /// Fichier `data`, barrière à `gate`.
    pub fn new(data: Vec<u8>, gate: u64) -> Self {
        Self {
            data,
            gate: AtomicU64::new(gate),
            stalled: AtomicUsize::new(0),
            stalled_at: AtomicU64::new(u64::MAX),
        }
    }

    /// Une lecture attend en ce moment à la barrière `gate` : la passe a consommé tout ce qui
    /// est lisible avant `gate`.
    pub fn stalled_at(&self, gate: u64) -> bool {
        self.stalled.load(Ordering::SeqCst) > 0 && self.stalled_at.load(Ordering::SeqCst) == gate
    }

    /// Barrière levée : toutes les lectures passent.
    pub fn release(&self) {
        self.gate.store(u64::MAX, Ordering::SeqCst);
    }
}

impl ReadAt for Gated {
    fn len(&self) -> u64 {
        self.data.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        let t0 = Instant::now();
        let mut blocked = false;
        loop {
            let gate = self.gate.load(Ordering::SeqCst);
            if offset + buf.len() as u64 <= gate {
                break;
            }
            self.stalled_at.store(gate, Ordering::SeqCst);
            if !blocked {
                blocked = true;
                self.stalled.fetch_add(1, Ordering::SeqCst);
            }
            assert!(t0.elapsed() < GATE_WAIT, "barrière jamais levée");
            std::thread::sleep(Duration::from_millis(2));
        }
        if blocked {
            self.stalled.fetch_sub(1, Ordering::SeqCst);
        }
        let from = usize::try_from(offset)
            .unwrap_or(usize::MAX)
            .min(self.data.len());
        let n = buf.len().min(self.data.len() - from);
        buf[..n].copy_from_slice(&self.data[from..from + n]);
        Ok(n)
    }
}

impl SourceImpl for Gated {
    fn check_unchanged(&self) -> Result<(), IoError> {
        Ok(())
    }

    fn locality(&self) -> Locality {
        Locality::Local
    }
}

/// Ouverture directe par `reader` d'un fichier en mémoire à barrière.
pub fn open_gated(src: &Arc<Gated>, reader: &BmffReader) -> BmffMedia {
    open_gated_head(src, reader, 64 << 10)
}

/// [`open_gated`], tête de `head` octets.
pub fn open_gated_head(src: &Arc<Gated>, reader: &BmffReader, head: usize) -> BmffMedia {
    let input = Input {
        location: Location::File("gated.mp4".into()),
        source: Source::Http(Arc::clone(src) as Arc<dyn SourceImpl>),
        head: src.data[..head.min(src.data.len())].to_vec(),
        resolver: Arc::new(FsResolver),
        workspace: None,
    };
    let store = Arc::new(Workspace::temporary().unwrap())
        .create_store(StoreOptions::default())
        .unwrap();
    reader.open_media(input, store).unwrap()
}

/// Avance la barrière de `src` d'une fin de fragment de `ends` à la fois, à partir de `ends[k]`
/// (barrière en place), jusqu'à `done` ; rend le rang de la dernière fin ouverte.
///
/// Sur état, jamais sur une attente fixe seule : à chaque pas, le fragment `k` est lu (`read(k)`)
/// **et** la passe est bloquée à la barrière (elle a consommé tout ce qui est lisible). Gelée,
/// elle ne peut plus rien publier ; on laisse alors passer une cadence de publication, si bien que
/// le fragment suivant, une fois la barrière avancée, déclenche une publication de tout ce qui est
/// publiable, quelle que soit la charge de la machine. `done` est jugé passe bloquée. La barrière
/// ne dépasse jamais `ends[last]`.
pub fn advance_until(
    src: &Gated,
    ends: &[u64],
    mut k: usize,
    last: usize,
    read: impl Fn(usize) -> bool,
    done: impl Fn() -> bool,
) -> usize {
    loop {
        let t0 = Instant::now();
        while !(read(k) && src.stalled_at(ends[k])) {
            assert!(
                t0.elapsed() < STATE_WAIT,
                "fragment {k} jamais lu ou passe jamais bloquée à la barrière"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        if done() {
            return k;
        }
        std::thread::sleep(PUBLISH_CADENCE);
        assert!(
            k < last,
            "barrière au fragment {k} sans que l'état attendu arrive"
        );
        k += 1;
        src.gate.store(ends[k], Ordering::SeqCst);
    }
}
