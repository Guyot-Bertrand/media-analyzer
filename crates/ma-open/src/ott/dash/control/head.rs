//! Lectures bornées du contrôle : durée d'un segment par le `sidx` de sa tête, délai d'un index.

use std::ops::Range;
use std::sync::Arc;
use std::time::Instant;

use ma_io::{IoError, NetErrorKind, Source};
use url::Url;

use crate::ott::dash::sidx::header;
use crate::ott::dash::variant::ticks_ns;
use crate::ott::shown_url;
use crate::registry::{Location, RangeBody, Resolver};

/// Octets lus en tête d'un segment pour y trouver son `sidx` (`styp`, `emsg` le précèdent).
const HEAD_BYTES: u64 = 4 << 10;

/// Durée (ns) du segment `url` de `size` octets, d'après le `sidx` qui le précède ; `None` s'il
/// n'en a pas dans ses [`HEAD_BYTES`] premiers octets, ou s'il ne le couvre pas jusqu'au bout.
pub(super) fn own_duration(resolver: &dyn Resolver, url: &Url, size: u64) -> Option<u64> {
    let loc = Location::Url(url.clone());
    let head = resolver.read_head(&loc, 0..size.min(HEAD_BYTES)).ok()?;
    head_duration(&head, size)
}

fn head_duration(head: &[u8], size: u64) -> Option<u64> {
    let mut at = 0u64;
    // Chaque boîte avance d'au moins 8 octets.
    loop {
        let b = head.get(usize::try_from(at).ok()?..)?;
        let (kind, len, hlen) = header(b)?;
        if len < hlen {
            return None;
        }
        match &kind {
            b"styp" | b"emsg" | b"prft" => at = at.checked_add(len)?,
            b"sidx" => {
                let s = ma_bmff::read_sidx(b, at)?;
                if s.timescale == 0 || s.refs.iter().any(|r| r.is_sidx) {
                    return None;
                }
                let (bytes, ticks) = s.refs.iter().fold((0u64, 0u64), |(b, t), r| {
                    (b + u64::from(r.size), t + u64::from(r.duration))
                });
                let end = s.end.checked_add(s.first_offset)?.checked_add(bytes)?;
                let ns = ticks_ns(ticks, s.timescale);
                return (end == size && ticks > 0)
                    .then(|| u64::try_from(ns).ok())
                    .flatten();
            }
            _ => return None,
        }
    }
}

/// Résolveur d'une lecture d'index : plus aucune requête après `until`.
pub(super) struct Deadline {
    pub(super) inner: Arc<dyn Resolver>,
    pub(super) until: Instant,
}

impl Deadline {
    fn check(&self, loc: &Location) -> Result<(), IoError> {
        if Instant::now() < self.until {
            return Ok(());
        }
        Err(IoError::Net {
            kind: NetErrorKind::Timeout,
            url: match loc {
                Location::Url(u) => shown_url(u),
                _ => String::new(),
            },
        })
    }
}

impl Resolver for Deadline {
    fn open(&self, loc: &Location) -> Result<Source, IoError> {
        self.check(loc)?;
        self.inner.open(loc)
    }

    fn allows_local_files(&self) -> bool {
        self.inner.allows_local_files()
    }

    fn read_range(&self, loc: &Location, range: Range<u64>) -> Result<RangeBody, IoError> {
        self.check(loc)?;
        self.inner.read_range(loc, range)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use ma_dash::SegmentBaseDecl;
    use ma_trace::covers;

    use super::*;
    use crate::ott::dash::{SidxError, read_sidx_index};

    /// `sidx` de tête d'un segment : seulement s'il le couvre jusqu'au bout.
    #[covers("DASH.CHECK.04")]
    #[test]
    fn segment_measured_by_its_own_sidx() {
        let mut b = vec![0, 0, 0, 12];
        b.extend(b"stypmsdh");
        b.extend([0, 0, 0, 44]);
        b.extend(b"sidx");
        for v in [0u32, 1, 90_000, 0, 0, 1, 100, 180_000, 0x9000_0000] {
            b.extend(v.to_be_bytes());
        }
        assert_eq!(head_duration(&b, 156), Some(2_000_000_000));
        assert_eq!(head_duration(&b, 157), None);
        for cut in 0..b.len() {
            assert_eq!(head_duration(&b[..cut], 156), None);
        }
        // Taille de boîte nulle ou plus petite que son en-tête.
        for size in [0, 4] {
            b[3] = size;
            assert_eq!(head_duration(&b, 156), None);
        }
    }

    /// Index au-delà de son délai : échec dit, sans autre requête.
    #[covers("DASH.SEG.04")]
    #[test]
    fn index_deadline_stops_its_requests() {
        let limited: Arc<dyn Resolver> = Arc::new(Deadline {
            inner: Arc::new(crate::FsResolver),
            until: Instant::now(),
        });
        let decl = SegmentBaseDecl {
            pos: ma_dash::Pos {
                line: 1,
                end_line: 1,
                path: ma_dash::ElementPath(String::new()),
            },
            timescale: None,
            presentation_time_offset: None,
            index_range: None,
            index_range_exact: false,
            initialization: None,
        };
        let url = Url::parse("file:///home/demo/absent.mp4").unwrap();
        let no = AtomicBool::new(false);
        assert_eq!(
            read_sidx_index(&url, &decl, &limited, None, &no),
            Err(SidxError::Net(NetErrorKind::Timeout))
        );
    }
}
