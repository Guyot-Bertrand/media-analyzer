//! Lectures bornées du contrôle : tête d'un segment ([`Reads::head`]), init ([`Reads::init`]), délai
//! d'un index ([`Deadline`]).

use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use ma_bmff::Movie;
use ma_io::{IoError, NetErrorKind, Source};
use url::Url;

use crate::ott::copy::open::LocalCopy;
use crate::ott::dash::Container;
use crate::ott::dash::sidx::header;
use crate::ott::dash::variant::ticks_ns;
use crate::ott::head_probe::{probe_head_final, probe_head_fmp4_final, read_movie};
use crate::ott::{
    ByteRange, HEAD_PROBE_BYTES, HEAD_PROBE_FIRST, HeadProbe, InitInfo, NeedMore, WholeFiles,
    probe_head, probe_head_fmp4, shown_url,
};
use crate::registry::{Location, RangeBody, Resolver, SizedHead};

/// Octets lus en tête d'un segment pour y trouver son seul `sidx` (`styp`, `emsg` le précèdent).
const SIDX_BYTES: u64 = 4 << 10;

/// Octets lus au plus d'un segment d'initialisation : `moov` et ses `pssh`.
pub(super) const MAX_INIT_BYTES: u64 = 4 << 20;

/// Segment à lire par sa tête.
#[allow(clippy::struct_excessive_bools)] // choix indépendants
pub(super) struct HeadJob {
    pub(super) url: Url,
    /// Plage du segment dans `url` ; `None` : la ressource entière.
    pub(super) range: Option<ByteRange>,
    /// Init de sa Representation ; `own_init` : elle n'en déclare pas, il est dans le segment.
    pub(super) init: Option<Arc<InitInfo>>,
    pub(super) own_init: bool,
    /// Lire la 1re image (sinon, la durée seule).
    pub(super) video: bool,
    /// Un point d'accès est annoncé : lire jusqu'à la 1re tranche.
    pub(super) sap: bool,
    /// Lire la durée du `sidx` de tête.
    pub(super) measure: bool,
}

/// Ce que dit la tête d'un segment ; ses octets ne sont pas gardés.
#[derive(Default)]
pub(super) struct Head {
    /// Taille du segment, si le serveur la donne ; 0 : lu, et sans aucun octet.
    pub(super) size: Option<u64>,
    /// Durée en nanosecondes ([`head_duration`]).
    pub(super) duration: Option<u64>,
    /// Conteneur reconnu à ses octets.
    pub(super) container: Option<Container>,
    pub(super) probe: HeadProbe,
    pub(super) own_init: Option<Arc<InitInfo>>,
    /// 1re image, ou sa 1re tranche si un point d'accès est annoncé, hors des [`HEAD_PROBE_BYTES`]
    /// premiers octets.
    pub(super) cut: bool,
    /// Le serveur ignore `Range` : lire une plage lointaine fait tout lire avant elle.
    pub(super) unranged: bool,
}

/// Init lu : son film, ou `cut` s'il dépasse [`MAX_INIT_BYTES`].
#[derive(Default)]
pub(super) struct Init {
    pub(super) movie: Option<Arc<Movie>>,
    pub(super) cut: bool,
    /// Plage d'un serveur qui ignore `Range` ([`Head::unranged`]).
    pub(super) unranged: bool,
    /// Lu, et ce n'est pas l'en-tête d'un MP4 : sans `moov` lisible avant les données ou la fin.
    pub(super) unreadable: bool,
}

fn is_kind(e: &IoError, k: &NetErrorKind) -> bool {
    matches!(e, IoError::Net { kind, .. } if kind == k)
}

/// Lectures d'un fil du contrôle.
pub(super) struct Reads<'a> {
    pub(super) resolver: &'a dyn Resolver,
    /// Fichiers entiers de la session : une plage d'un serveur sans `Range` s'y lit.
    pub(super) files: Option<&'a WholeFiles>,
    pub(super) stop: &'a AtomicBool,
}

impl Reads<'_> {
    /// Octets `range` de `url` ; `part` : la ressource est lue par plages.
    fn read(&self, url: &Url, range: Range<u64>, part: bool) -> Result<SizedHead, IoError> {
        let Some(files) = self.files.filter(|_| part) else {
            return self.resolver.read_sized(&Location::Url(url.clone()), range);
        };
        let bytes = match files.request(url, &range, self.resolver, self.stop)? {
            RangeBody::Range(b) => b,
            RangeBody::Whole(b) => {
                let at = |n: u64| usize::try_from(n).unwrap_or(usize::MAX).min(b.len());
                b.get(at(range.start)..at(range.end))
                    .unwrap_or_default()
                    .to_vec()
            }
        };
        Ok(SizedHead {
            bytes,
            size: None,
            ranged: true,
        })
    }

    /// Tête d'un segment, en une requête si elle suffit : présence, taille, durée et 1re image. Sans
    /// taille dans la réponse, `HEAD` la demande ; son échec la laisse inconnue.
    pub(super) fn head(&self, job: &HeadJob) -> Result<Head, IoError> {
        let (base, len) = job.range.map_or((0, None), |r| (r.offset, Some(r.len)));
        let first = if job.video {
            HEAD_PROBE_FIRST
        } else {
            SIDX_BYTES
        };
        let to =
            |want: u64, size: Option<u64>| base.saturating_add(size.map_or(want, |s| want.min(s)));
        let mut out = Head {
            size: len,
            ..Head::default()
        };
        if len == Some(0) {
            return Ok(out);
        }
        let mut buf = match self.read(&job.url, base..to(first, len), job.range.is_some()) {
            Ok(h) => {
                out.unranged = !h.ranged;
                out.size = len.or(h.size);
                h.bytes
            }
            // Plage lointaine d'un serveur sans `Range` : présente, rien de lu.
            Err(e) if job.range.is_some() && is_kind(&e, &NetErrorKind::TooLarge) => {
                out.unranged = true;
                return Ok(out);
            }
            // Ressource vide : aucune plage n'y est satisfaisable.
            Err(e) if job.range.is_none() && is_kind(&e, &NetErrorKind::Status(416)) => {
                out.size = self.size(&job.url)?.or(Some(0));
                return Ok(out);
            }
            Err(e) => return Err(e),
        };
        // Jamais plus que demandé (résolveur hostile).
        buf.truncate(usize::try_from(first).unwrap_or(usize::MAX));
        if job.range.is_none() && buf.is_empty() {
            out.size = Some(0);
            return Ok(out);
        }
        if out.size.is_none() {
            // « 0 » contredit les octets lus : inconnue.
            out.size = self.size(&job.url)?.filter(|&s| s > 0);
        }
        if job.measure {
            out.duration = out.size.and_then(|s| head_duration(&buf, s));
        }
        if !job.video {
            return Ok(out);
        }
        out.container = container_of_bytes(&buf);
        let mut want = first;
        loop {
            // Rien après ces octets : plus de tête à attendre.
            let whole = (buf.len() as u64) < want || out.size.is_some_and(|s| s <= want);
            let last = whole || want >= HEAD_PROBE_BYTES || self.stop.load(Ordering::SeqCst);
            if Self::probe(job, &buf, last, &mut out) {
                // Init absent ou illisible : déjà dit, ou rien à y chercher.
                let readable = out.container == Some(Container::Mp2t)
                    || (out.container == Some(Container::Mp4) && job.init.is_some());
                let unread = job.sap && out.probe.first_sap_unread;
                out.cut = !whole && (unread || (readable && out.probe.first_pts.is_none()));
                return Ok(out);
            }
            let from = buf.len() as u64;
            want = (want * 2).min(HEAD_PROBE_BYTES);
            match self.read(
                &job.url,
                base.saturating_add(from)..to(want, out.size),
                job.range.is_some(),
            ) {
                Ok(h) => {
                    let room = usize::try_from(want - from).unwrap_or(usize::MAX);
                    buf.extend_from_slice(&h.bytes[..h.bytes.len().min(room)]);
                }
                Err(e) if is_kind(&e, &NetErrorKind::Cancelled) => return Err(e),
                // Joignable, suite illisible : ce qui est connu.
                Err(_) => {
                    Self::probe(job, &buf, true, &mut out);
                    return Ok(out);
                }
            }
        }
    }

    /// Lit `buf` dans `out` ; faux s'il faut plus d'octets (jamais si `last`).
    fn probe(job: &HeadJob, buf: &[u8], last: bool, out: &mut Head) -> bool {
        let read = match out.container {
            Some(Container::Mp2t) if last => Ok(probe_head_final(buf)),
            Some(Container::Mp2t) => probe_head(buf),
            Some(Container::Mp4) => {
                if job.own_init && out.own_init.is_none() {
                    match own_movie(buf) {
                        Ok(m) => out.own_init = m.and_then(InitInfo::of).map(Arc::new),
                        Err(NeedMore) if !last => return false,
                        Err(NeedMore) => {}
                    }
                }
                match out.own_init.as_deref().or(job.init.as_deref()) {
                    Some(i) if last => Ok(probe_head_fmp4_final(buf, i)),
                    Some(i) => probe_head_fmp4(buf, i),
                    // Init absent ou illisible : rien à en dire de plus.
                    None => Ok(HeadProbe::default()),
                }
            }
            _ => Ok(HeadProbe::default()),
        };
        match read {
            Ok(p) if job.sap && p.first_sap_unread && !last => false,
            Ok(p) => {
                out.probe = p;
                true
            }
            Err(NeedMore) => false,
        }
    }

    /// Taille par `HEAD` d'une ressource déjà lue ; seule l'annulation est un échec.
    fn size(&self, url: &Url) -> Result<Option<u64>, IoError> {
        match self.resolver.probe_size(&Location::Url(url.clone())) {
            Err(e) if is_kind(&e, &NetErrorKind::Cancelled) => Err(e),
            r => Ok(r.unwrap_or(None)),
        }
    }

    /// Init `url` (plage `range`), lu par doublement à partir de [`HEAD_PROBE_FIRST`] : une plage
    /// prise au début d'un fichier de média peut aller bien au-delà de lui.
    pub(super) fn init(&self, url: &Url, range: Option<ByteRange>) -> Result<Init, IoError> {
        let (base, len) = range.map_or((0, None), |r| (r.offset, Some(r.len)));
        let most = len.map_or(MAX_INIT_BYTES, |l| l.min(MAX_INIT_BYTES));
        let mut bytes = Vec::new();
        let (mut unranged, mut refused) = (false, false);
        let mut want = most.min(HEAD_PROBE_FIRST);
        while (bytes.len() as u64) < want {
            let from = bytes.len() as u64;
            let part = base.saturating_add(from)..base.saturating_add(want);
            match self.read(url, part, range.is_some()) {
                Ok(h) => {
                    unranged |= range.is_some() && !h.ranged;
                    let room = usize::try_from(want - from).unwrap_or(usize::MAX);
                    bytes.extend_from_slice(&h.bytes[..h.bytes.len().min(room)]);
                }
                Err(e) if range.is_some() && is_kind(&e, &NetErrorKind::TooLarge) => {
                    (unranged, refused) = (true, true);
                    break;
                }
                // Ressource vide, ou finie juste à la lecture précédente.
                Err(e)
                    if (range.is_none() || from > 0) && is_kind(&e, &NetErrorKind::Status(416)) =>
                {
                    break;
                }
                Err(e) => return Err(e),
            }
            if let Ok(movie) = own_movie(&bytes) {
                return Ok(Init {
                    unreadable: movie.is_none(),
                    movie,
                    cut: false,
                    unranged,
                });
            }
            if bytes.len() as u64 == want {
                want = (want * 2).min(most);
            } else {
                // Lecture courte : fin de la ressource.
                break;
            }
        }
        let cut = bytes.len() as u64 == MAX_INIT_BYTES;
        Ok(Init {
            movie: None,
            cut,
            unranged,
            unreadable: !cut && !refused,
        })
    }
}

/// Film du `moov` de premier niveau de `bytes`, s'il précède tout fragment et toutes données.
/// [`NeedMore`] : les octets finissent avant lui, ou en lui.
fn own_movie(bytes: &[u8]) -> Result<Option<Arc<Movie>>, NeedMore> {
    let mut at = 0u64;
    // Chaque boîte avance d'au moins 8 octets.
    loop {
        let b = usize::try_from(at)
            .ok()
            .and_then(|a| bytes.get(a..))
            .ok_or(NeedMore)?;
        let (kind, len, hlen) = header(b).ok_or(NeedMore)?;
        // Taille 0 : jusqu'à la fin de la ressource, que ces octets ne montrent peut-être pas.
        if len < hlen || matches!(&kind, b"moof" | b"mdat") {
            return Ok(None);
        }
        at = at.checked_add(len).ok_or(NeedMore)?;
        if kind == *b"moov" {
            let end = usize::try_from(at).ok().filter(|e| *e <= bytes.len());
            let head = bytes.get(..end.ok_or(NeedMore)?).ok_or(NeedMore)?;
            return Ok(read_movie(head).map(Arc::new));
        }
    }
}

/// Conteneur d'un segment d'après ses premiers octets.
fn container_of_bytes(b: &[u8]) -> Option<Container> {
    let kind = b.get(4..8);
    if b.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        Some(Container::WebM)
    } else if matches!(
        kind,
        Some(
            b"styp"
                | b"sidx"
                | b"moof"
                | b"ftyp"
                | b"emsg"
                | b"prft"
                | b"moov"
                | b"mdat"
                | b"free"
                | b"skip"
        )
    ) {
        Some(Container::Mp4)
    } else {
        ma_ts::detect_format(b).map(|_| Container::Mp2t)
    }
}

/// Durée (ns) d'un segment de `size` octets d'après le `sidx` qui le précède dans `head` ; `None`
/// s'il n'y en a pas, ou s'il ne le couvre pas jusqu'au bout.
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

    fn local_copy(&self) -> Option<&Arc<LocalCopy>> {
        self.inner.local_copy()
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
                start: 0,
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

    /// `moov` cherché dans des octets distants : coupés, sans `moov`, tailles mensongères.
    #[covers("DASH.CHECK.08")]
    #[test]
    fn movie_of_hostile_bytes() {
        let boxed = |size: u32, kind: &[u8; 4]| [&size.to_be_bytes()[..], kind].concat();
        let cut = [boxed(8, b"free"), boxed(100, b"moov"), vec![0; 20]].concat();
        for n in 0..=cut.len() {
            assert_eq!(own_movie(&cut[..n]), Err(NeedMore), "{n}");
        }
        for (bytes, what) in [
            (boxed(4, b"free"), "plus petite que son en-tête"),
            (boxed(50, b"mdat"), "données avant"),
            (boxed(16, b"moof"), "fragment avant"),
        ] {
            assert_eq!(own_movie(&bytes), Ok(None), "{what}");
        }
        let huge = [boxed(1, b"free"), u64::MAX.to_be_bytes().to_vec()].concat();
        assert_eq!(own_movie(&huge), Err(NeedMore));
    }

    #[covers("DASH.CHECK.08")]
    #[test]
    fn container_read_in_the_bytes() {
        let ts: Vec<u8> = (0..188 * 8)
            .map(|i| if i % 188 == 0 { 0x47 } else { 0 })
            .collect();
        assert_eq!(container_of_bytes(&ts), Some(Container::Mp2t));
        assert_eq!(
            container_of_bytes(b"\0\0\0\x18stypmsdh"),
            Some(Container::Mp4)
        );
        let webm = [0x1A, 0x45, 0xDF, 0xA3, 0, 0, 0, 0];
        assert_eq!(container_of_bytes(&webm), Some(Container::WebM));
        assert_eq!(container_of_bytes(b"<html><body>"), None);
        assert_eq!(container_of_bytes(b""), None);
    }
}
