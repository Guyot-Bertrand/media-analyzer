//! Cache de blocs alignés (LRU) avec lecture anticipée.
//!
//! Ressource segmentée dont un segment est illisible ([`ReadAt::failure_start`]) : la source refuse
//! toute lecture qui le touche. Le cache ne lit alors que les blocs entiers situés devant lui ; dans
//! un bloc qui le touche, il lit seulement les octets demandés, sans les garder. Une source saine
//! n'est pas concernée.

use std::sync::{Mutex, MutexGuard};

use crate::locality::Locality;
use crate::{IoError, ReadAt};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CacheConfig {
    pub block_size: u32,
    pub max_blocks: usize,
    pub read_ahead: u32,
}

impl CacheConfig {
    /// Local : 1 Mio, 64 blocs, 1 anticipé. Distant : 4 Mio, 32 blocs, 2 anticipés.
    #[must_use]
    pub fn for_locality(l: Locality) -> CacheConfig {
        match l {
            Locality::Local => CacheConfig {
                block_size: 1 << 20,
                max_blocks: 64,
                read_ahead: 1,
            },
            Locality::Remote => CacheConfig {
                block_size: 4 << 20,
                max_blocks: 32,
                read_ahead: 2,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IoStats {
    /// Appels `read_at` à la source.
    pub syscalls: u64,
    pub bytes_read: u64,
    /// Blocs servis depuis le cache.
    pub hits: u64,
}

#[derive(Default)]
struct Inner {
    /// Blocs `(index, données)`, le plus récemment utilisé en dernier.
    blocks: Vec<(u64, Vec<u8>)>,
    stats: IoStats,
}

impl Inner {
    /// Copie depuis le bloc `idx` s'il est en cache (le rend le plus récent, compte un hit).
    fn read_cached(&mut self, idx: u64, from: usize, dst: &mut [u8]) -> Option<usize> {
        let pos = self.blocks.iter().position(|(i, _)| *i == idx)?;
        let entry = self.blocks.remove(pos);
        self.blocks.push(entry);
        self.stats.hits += 1;
        self.blocks.last().map(|(_, d)| copy_out(d, from, dst))
    }

    fn insert(&mut self, idx: u64, data: Vec<u8>, max_blocks: usize) {
        self.blocks.retain(|(i, _)| *i != idx);
        if self.blocks.len() >= max_blocks {
            let excess = self.blocks.len() + 1 - max_blocks;
            self.blocks.drain(..excess);
        }
        self.blocks.push((idx, data));
    }
}

pub struct BlockCache<S: ReadAt> {
    src: S,
    cfg: CacheConfig,
    inner: Mutex<Inner>,
}

impl<S: ReadAt> BlockCache<S> {
    #[must_use]
    pub fn new(src: S, mut cfg: CacheConfig) -> Self {
        cfg.block_size = cfg.block_size.max(1);
        cfg.max_blocks = cfg.max_blocks.max(1);
        Self {
            src,
            cfg,
            inner: Mutex::new(Inner::default()),
        }
    }

    #[must_use]
    pub fn source(&self) -> &S {
        &self.src
    }

    #[must_use]
    pub fn stats(&self) -> IoStats {
        self.lock().stats
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Lit le bloc `idx` et les `read_ahead` suivants (bornés à la fin) en un seul appel,
    /// sans tenir le verrou. Renvoie les blocs entiers reçus `(index, données)`, le bloc
    /// demandé en premier ; aucun si le bloc demandé touche un segment illisible connu de la
    /// source. Seule l'illisibilité du bloc demandé est une erreur : en cas de lecture courte ou
    /// d'erreur avec anticipation, on garde ce qui est entier, ou on retente le bloc demandé seul.
    fn fetch(&self, idx: u64) -> Result<Vec<(u64, Vec<u8>)>, IoError> {
        let bs = u64::from(self.cfg.block_size);
        let len = self.src.len();
        let total_blocks = len.div_ceil(bs);
        let count = (1 + u64::from(self.cfg.read_ahead)).min(total_blocks.saturating_sub(idx));
        // Blocs entiers devant le 1er segment illisible connu.
        let start = idx * bs;
        let readable = |count: u64| match self.src.failure_start(start) {
            Some(s) => count.min(s.saturating_sub(start) / bs),
            None => count,
        };
        let mut count = readable(count);
        let mut run = if count == 0 {
            return Ok(Vec::new());
        } else {
            self.fetch_run(idx, count)
        };
        if run.is_err() {
            // Segment dont l'échec vient d'être constaté.
            let left = readable(count);
            if left == 0 {
                return Ok(Vec::new());
            }
            if left < count {
                count = left;
                run = self.fetch_run(idx, count);
            }
        }
        match run {
            Err(IoError::Os(_) | IoError::Truncated { .. } | IoError::Modified) if count > 1 => {
                self.fetch_run(idx, 1)
            }
            other => other,
        }
    }

    fn fetch_run(&self, idx: u64, count: u64) -> Result<Vec<(u64, Vec<u8>)>, IoError> {
        let bs = u64::from(self.cfg.block_size);
        let len = self.src.len();
        let start = idx * bs;
        let want = (count * bs).min(len - start);
        let mut buf =
            vec![0u8; usize::try_from(want).map_err(|_| IoError::InvalidData("block-too-large"))?];
        let res = self.src.read_at(start, &mut buf);
        {
            let mut inner = self.lock();
            inner.stats.syscalls += 1;
            if let Ok(n) = &res {
                inner.stats.bytes_read += *n as u64;
            }
        }
        let got = res? as u64;
        let mut blocks = Vec::new();
        for k in 0..count {
            let off = k * bs;
            let size = bs.min(len - (start + off));
            if got < off + size {
                break;
            }
            // Les indices et tailles sont bornés par `want`, déjà converti en `usize`.
            let (Ok(o), Ok(z)) = (usize::try_from(off), usize::try_from(size)) else {
                break;
            };
            blocks.push((idx + k, buf[o..o + z].to_vec()));
        }
        if blocks.is_empty() {
            return Err(IoError::Truncated {
                expected_len: len,
                actual_len: start + got,
            });
        }
        Ok(blocks)
    }

    /// Lit `buf` à `pos` sans passer par les blocs (bloc qui touche un segment illisible).
    fn read_direct(&self, pos: u64, buf: &mut [u8]) -> Result<(), IoError> {
        let mut done = 0;
        while done < buf.len() {
            let at = pos + done as u64;
            let res = self.src.read_at(at, &mut buf[done..]);
            let mut inner = self.lock();
            inner.stats.syscalls += 1;
            let n = res?;
            inner.stats.bytes_read += n as u64;
            if n == 0 {
                return Err(IoError::Truncated {
                    expected_len: self.src.len(),
                    actual_len: at,
                });
            }
            done += n;
        }
        Ok(())
    }

    /// Lit exactement `buf.len()` octets ; au-delà de `len()` : erreur `UnexpectedEof`.
    /// Le verrou n'est jamais tenu pendant une lecture de la source : deux fils qui
    /// manquent le même bloc le lisent chacun une fois (tolérée).
    pub fn read_exact_at(&self, offset: u64, buf: &mut [u8]) -> Result<(), IoError> {
        let end = offset
            .checked_add(buf.len() as u64)
            .ok_or(IoError::InvalidData("offset-overflow"))?;
        if end > self.src.len() {
            return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
        }
        let bs = u64::from(self.cfg.block_size);
        let mut pos = offset;
        let mut done = 0;
        while done < buf.len() {
            let idx = pos / bs;
            let in_block = usize::try_from(pos - idx * bs).unwrap_or(usize::MAX);
            let cached = self.lock().read_cached(idx, in_block, &mut buf[done..]);
            let n = if let Some(n) = cached {
                n
            } else {
                let mut blocks = self.fetch(idx)?;
                if let Some((_, block)) = blocks.first() {
                    let n = copy_out(block, in_block, &mut buf[done..]);
                    let mut inner = self.lock();
                    // Anticipés d'abord : le bloc demandé finit le plus récent.
                    blocks.rotate_left(1);
                    for (i, data) in blocks {
                        inner.insert(i, data, self.cfg.max_blocks);
                    }
                    n
                } else {
                    let left = usize::try_from(bs).unwrap_or(usize::MAX) - in_block;
                    let n = left.min(buf.len() - done);
                    self.read_direct(pos, &mut buf[done..done + n])?;
                    n
                }
            };
            if n == 0 {
                return Err(IoError::InvalidData("block-short"));
            }
            done += n;
            pos += n as u64;
        }
        Ok(())
    }
}

/// Copie `block[from..]` dans `dst` (au plus `dst.len()` octets) ; renvoie le nombre copié.
fn copy_out(block: &[u8], from: usize, dst: &mut [u8]) -> usize {
    let Some(avail) = block.get(from..) else {
        return 0;
    };
    let n = avail.len().min(dst.len());
    dst[..n].copy_from_slice(&avail[..n]);
    n
}

impl<S: ReadAt> ReadAt for BlockCache<S> {
    fn len(&self) -> u64 {
        self.src.len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        let Some(avail) = self.src.len().checked_sub(offset) else {
            return Ok(0);
        };
        let n = usize::try_from(avail).map_or(buf.len(), |a| a.min(buf.len()));
        self.read_exact_at(offset, &mut buf[..n])?;
        Ok(n)
    }

    fn resume_point(&self, failed_offset: u64) -> Option<u64> {
        self.src.resume_point(failed_offset)
    }

    fn failure_start(&self, offset: u64) -> Option<u64> {
        self.src.failure_start(offset)
    }
}

#[cfg(test)]
#[allow(clippy::cast_possible_truncation)]
mod tests {
    use super::*;
    use crate::testing::{LatencySource, MemSource, TruncatingSource};
    use std::time::{Duration, Instant};

    const MI: u64 = 1 << 20;
    const KI: usize = 1 << 10;

    fn pattern(n: usize) -> Vec<u8> {
        (0..n)
            .map(|i| (i.wrapping_mul(131) ^ (i >> 9)) as u8)
            .collect()
    }

    fn cfg(block_size: u32, max_blocks: usize, read_ahead: u32) -> CacheConfig {
        CacheConfig {
            block_size,
            max_blocks,
            read_ahead,
        }
    }

    #[test]
    fn config_values_follow_locality() {
        assert_eq!(
            CacheConfig::for_locality(Locality::Local),
            cfg(1 << 20, 64, 1)
        );
        assert_eq!(
            CacheConfig::for_locality(Locality::Remote),
            cfg(4 << 20, 32, 2)
        );
    }

    #[test]
    fn overlapping_reads_share_one_block() {
        let data = pattern(3 * MI as usize);
        let c = BlockCache::new(MemSource::new(data.clone()), cfg(1 << 20, 64, 0));
        let mut a = vec![0u8; 1000];
        let mut b = vec![0u8; 1000];
        c.read_exact_at(100, &mut a).unwrap();
        c.read_exact_at(500, &mut b).unwrap();
        assert_eq!(a, data[100..1100]);
        assert_eq!(b, data[500..1500]);
        let s = c.stats();
        assert_eq!(s.syscalls, 1);
        assert_eq!(s.hits, 1);
        assert_eq!(s.bytes_read, MI);
        assert_eq!(c.source().calls(), 1);
    }

    #[test]
    fn sequential_reads_amplification_bounded() {
        let len = 8 * MI as usize;
        let data = pattern(len);
        let config = CacheConfig::for_locality(Locality::Local);
        let c = BlockCache::new(MemSource::new(data.clone()), config);
        let mut buf = vec![0u8; 64 * KI];
        for off in (0..len).step_by(64 * KI) {
            c.read_exact_at(off as u64, &mut buf).unwrap();
            assert_eq!(buf, data[off..off + 64 * KI]);
        }
        let s = c.stats();
        assert!(
            s.bytes_read
                <= len as u64 + u64::from(config.block_size) * u64::from(config.read_ahead),
            "{s:?}"
        );
        assert_eq!(s.bytes_read, len as u64);
    }

    #[test]
    fn read_spanning_blocks_and_tail() {
        let len = 5 * KI + 123;
        let data = pattern(len);
        let c = BlockCache::new(MemSource::new(data.clone()), cfg(KI as u32, 2, 1));
        let mut buf = vec![0u8; len - 700];
        c.read_exact_at(700, &mut buf).unwrap();
        assert_eq!(buf, data[700..]);
        // Dernier bloc partiel, lu seul.
        let mut tail = vec![0u8; 123];
        c.read_exact_at(5 * KI as u64, &mut tail).unwrap();
        assert_eq!(tail, data[5 * KI..]);
        // Lecture vide.
        c.read_exact_at(len as u64, &mut []).unwrap();
    }

    #[test]
    fn lru_evicts_oldest_block() {
        let data = pattern(4 * KI);
        let c = BlockCache::new(MemSource::new(data), cfg(KI as u32, 2, 0));
        let mut b = [0u8; 8];
        let rd = |blk: u64, b: &mut [u8]| c.read_exact_at(blk * KI as u64, b).unwrap();
        rd(0, &mut b);
        rd(1, &mut b);
        rd(0, &mut b); // rafraîchit le bloc 0
        assert_eq!(c.stats().syscalls, 2);
        rd(2, &mut b); // évince le bloc 1
        assert_eq!(c.stats().syscalls, 3);
        rd(0, &mut b); // toujours en cache
        assert_eq!(c.stats().syscalls, 3);
        rd(1, &mut b); // évincé : relu
        assert_eq!(c.stats().syscalls, 4);
    }

    #[test]
    fn zero_max_blocks_is_clamped() {
        let c = BlockCache::new(MemSource::new(pattern(3000)), cfg(1024, 0, 0));
        let mut b = [0u8; 2000];
        c.read_exact_at(500, &mut b).unwrap();
    }

    #[test]
    fn read_beyond_len_is_an_error() {
        let c = BlockCache::new(MemSource::new(pattern(1000)), cfg(256, 4, 1));
        let mut b = [0u8; 10];
        let e = c.read_exact_at(995, &mut b).unwrap_err();
        assert!(
            matches!(&e, IoError::Os(x) if x.kind() == std::io::ErrorKind::UnexpectedEof),
            "{e:?}"
        );
        let e = c.read_exact_at(u64::MAX - 3, &mut b).unwrap_err();
        assert!(matches!(e, IoError::InvalidData(_)));
    }

    #[test]
    fn read_at_trait_clamps_to_len() {
        let data = pattern(1000);
        let c = BlockCache::new(MemSource::new(data.clone()), cfg(256, 4, 1));
        assert_eq!(c.len(), 1000);
        assert!(!c.is_empty());
        let mut b = [0u8; 100];
        assert_eq!(c.read_at(950, &mut b).unwrap(), 50);
        assert_eq!(b[..50], data[950..]);
        assert_eq!(c.read_at(2000, &mut b).unwrap(), 0);
        assert_eq!(c.read_at(0, &mut b).unwrap(), 100);
    }

    #[test]
    fn source_short_read_is_truncated() {
        let data = pattern(4 * KI);
        let src = TruncatingSource::new(MemSource::new(data.clone()), 2 * KI as u64 + 10);
        let c = BlockCache::new(src, cfg(KI as u32, 8, 0));
        let mut b = [0u8; 4];
        c.read_exact_at(0, &mut b).unwrap();
        let e = c.read_exact_at(2 * KI as u64, &mut b).unwrap_err();
        assert!(
            matches!(e, IoError::Truncated { expected_len, actual_len }
                if expected_len == 4 * KI as u64 && actual_len == 2 * KI as u64 + 10),
            "{e:?}"
        );
        let e = c.read_exact_at(3 * KI as u64, &mut b).unwrap_err();
        assert!(matches!(e, IoError::Truncated { .. }));
    }

    #[test]
    fn mem_source_basics() {
        let m = MemSource::new(pattern(10));
        assert_eq!(m.len(), 10);
        let mut b = [0u8; 4];
        assert_eq!(m.read_at(8, &mut b).unwrap(), 2);
        assert_eq!(m.read_at(50, &mut b).unwrap(), 0);
        assert_eq!(m.calls(), 2);
    }

    #[ma_trace::covers("PERF.NET.01")]
    #[test]
    fn remote_read_ahead_reduces_round_trips() {
        let len = 16 * MI as usize;
        let data = pattern(len);
        let run = |locality| {
            let src = LatencySource::new(MemSource::new(data.clone()), Duration::from_millis(5));
            let c = BlockCache::new(src, CacheConfig::for_locality(locality));
            let mut buf = vec![0u8; 64 * KI];
            let t = Instant::now();
            for off in (0..len).step_by(64 * KI) {
                c.read_exact_at(off as u64, &mut buf).unwrap();
                assert_eq!(buf, data[off..off + 64 * KI]);
            }
            (c.stats(), t.elapsed())
        };
        let (remote, t_remote) = run(Locality::Remote);
        let (local, t_local) = run(Locality::Local);
        assert!(remote.syscalls <= 2, "{remote:?}");
        assert!(local.syscalls <= 8, "{local:?}");
        assert!(remote.syscalls < local.syscalls);
        // La latence simulée est réellement payée.
        assert!(t_local >= Duration::from_millis(5 * local.syscalls));
        assert!(t_remote < t_local + Duration::from_millis(100));
    }

    #[test]
    fn latency_source_delegates() {
        let l = LatencySource::new(MemSource::new(pattern(10)), Duration::ZERO);
        assert_eq!(l.len(), 10);
        let mut b = [0u8; 3];
        assert_eq!(l.read_at(0, &mut b).unwrap(), 3);
    }

    #[test]
    fn lock_not_held_during_source_read() {
        use std::sync::Arc;
        let latency = Duration::from_millis(200);
        let data = pattern(4 * KI);
        let src = LatencySource::new(MemSource::new(data.clone()), latency);
        let c = Arc::new(BlockCache::new(src, cfg(KI as u32, 8, 0)));
        let mut a = [0u8; 16];
        c.read_exact_at(0, &mut a).unwrap(); // bloc A en cache
        let c2 = Arc::clone(&c);
        let slow = std::thread::spawn(move || {
            let mut b = [0u8; 16];
            c2.read_exact_at(2 * KI as u64, &mut b).unwrap();
            b
        });
        std::thread::sleep(Duration::from_millis(50)); // le fil lent est dans la source
        let t = Instant::now();
        c.read_exact_at(0, &mut a).unwrap();
        assert!(t.elapsed() < latency / 4, "hit bloqué {:?}", t.elapsed());
        assert_eq!(a, data[..16]);
        assert_eq!(slow.join().unwrap(), data[2 * KI..2 * KI + 16]);
    }

    #[test]
    fn truncating_source_with_read_ahead_serves_valid_block() {
        let data = pattern(4 * KI);
        let src = TruncatingSource::new(MemSource::new(data.clone()), KI as u64 + 10);
        let c = BlockCache::new(src, cfg(KI as u32, 8, 2));
        let mut b = [0u8; 8];
        // Bloc 0 entier ; l'anticipation (blocs 1, 2) déborde sur la zone coupée.
        c.read_exact_at(5, &mut b).unwrap();
        assert_eq!(b, data[5..13]);
        // Le bloc 1 est partiel : illisible.
        let e = c.read_exact_at(KI as u64, &mut b).unwrap_err();
        assert!(
            matches!(e, IoError::Truncated { expected_len, actual_len }
            if expected_len == 4 * KI as u64 && actual_len == KI as u64 + 10),
            "{e:?}"
        );
    }

    #[test]
    fn source_error_with_read_ahead_retries_requested_block_alone() {
        // Source qui échoue sur toute lecture de plus d'un bloc.
        struct Picky(MemSource);
        impl ReadAt for Picky {
            fn len(&self) -> u64 {
                self.0.len()
            }
            fn read_at(&self, o: u64, b: &mut [u8]) -> Result<usize, IoError> {
                if b.len() > KI {
                    return Err(IoError::Modified);
                }
                self.0.read_at(o, b)
            }
        }
        let data = pattern(4 * KI);
        let c = BlockCache::new(Picky(MemSource::new(data.clone())), cfg(KI as u32, 8, 1));
        let mut b = [0u8; 8];
        c.read_exact_at(KI as u64, &mut b).unwrap();
        assert_eq!(b, data[KI..KI + 8]);
        assert_eq!(c.stats().syscalls, 2);
    }

    /// Source segmentée : `[lost.start, lost.end)` illisible (connu après un 1er échec), erreur
    /// pour toute lecture qui le touche. Lectures comptées.
    struct Segments {
        inner: MemSource,
        lost: std::ops::Range<u64>,
        known: std::sync::atomic::AtomicBool,
        hits: std::sync::atomic::AtomicU64,
    }

    impl ReadAt for Segments {
        fn len(&self) -> u64 {
            self.inner.len()
        }

        fn read_at(&self, o: u64, b: &mut [u8]) -> Result<usize, IoError> {
            use std::sync::atomic::Ordering::SeqCst;
            if o < self.lost.end && o + b.len() as u64 > self.lost.start {
                self.known.store(true, SeqCst);
                self.hits.fetch_add(1, SeqCst);
                return Err(IoError::Net {
                    kind: crate::NetErrorKind::Status(404),
                    url: "http://127.0.0.1/s1".into(),
                });
            }
            self.inner.read_at(o, b)
        }

        fn failure_start(&self, offset: u64) -> Option<u64> {
            (self.known.load(std::sync::atomic::Ordering::SeqCst) && offset < self.lost.end)
                .then_some(self.lost.start)
        }
    }

    /// Un segment illisible ne fait refuser que les lectures qui le touchent : ses voisins se
    /// lisent, dans le même bloc, devant (anticipation comprise) ou derrière lui, et il n'est pas
    /// redemandé pour eux.
    #[ma_trace::covers("SEG.MISSING.01")]
    #[test]
    fn healthy_bytes_around_an_unreadable_segment_are_served() {
        let data = pattern(16 * KI);
        let lost = 5 * KI as u64 + 100..5 * KI as u64 + 300;
        let src = Segments {
            inner: MemSource::new(data.clone()),
            lost: lost.clone(),
            known: std::sync::atomic::AtomicBool::new(false),
            hits: std::sync::atomic::AtomicU64::new(0),
        };
        let c = BlockCache::new(src, cfg(KI as u32, 32, 2));
        let mut b = [0u8; 50];
        for round in 0..2 {
            for at in (0..(16 * KI - 50) as u64).step_by(50) {
                let r = c.read_exact_at(at, &mut b);
                if at < lost.end && at + 50 > lost.start {
                    assert!(matches!(r, Err(IoError::Net { .. })), "{round} {at}");
                } else {
                    r.unwrap_or_else(|e| panic!("{round} {at} : {e:?}"));
                    assert_eq!(b, data[at as usize..at as usize + 50], "{round} {at}");
                }
            }
        }
        // Un 1er échec, puis ceux des 5 lectures refusées de chaque tour.
        let hits = c.source().hits.load(std::sync::atomic::Ordering::SeqCst);
        assert_eq!(hits, 1 + 2 * 5);
    }
}
