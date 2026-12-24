//! Fichier en mémoire à barrière (tests de `ma-open`) : les lectures qui dépassent `gate`
//! attendent sa levée ([`Gated::release`]) ; ouverture directe par un [`BmffReader`].

// Chaque test n'en emploie qu'une partie.
#![allow(dead_code)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use ma_io::{IoError, Locality, ReadAt, Source, SourceImpl};
use ma_open::{BmffMedia, BmffReader, FsResolver, Input, Location};
use ma_store::{StoreOptions, Workspace};

/// Délai de garde d'une lecture bloquée par la barrière.
const GATE_WAIT: Duration = Duration::from_secs(60);

/// Fichier en mémoire, local ; les lectures qui dépassent `gate` attendent la levée de la
/// barrière.
#[derive(Debug)]
pub struct Gated {
    pub data: Vec<u8>,
    pub gate: AtomicU64,
}

impl Gated {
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
        while offset + buf.len() as u64 > self.gate.load(Ordering::SeqCst) {
            assert!(t0.elapsed() < GATE_WAIT, "barrière jamais levée");
            std::thread::sleep(Duration::from_millis(2));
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
