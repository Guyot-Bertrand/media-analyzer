//! Flux H.264 fabriqués, posés à des instants exacts ; ouverture par le registre ; fichier en mémoire qui
//! compte ses lectures.

// Chaque test n'en emploie qu'une partie.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use ma_bits::{BitWriter, escape};
use ma_core::{Codec, StampFlags};
use ma_io::{IoError, Locality, ReadAt, Source, SourceImpl};
use ma_open::{FsResolver, Launch, Location, MediaFile, OpenOptions, Registry, Resolver};
use ma_store::{StoreOptions, Workspace};
use ma_testkit::tstd_mux::{PacketPlan, TestAu, TstdMux, VIDEO_PID as PID, slot_tick};

pub const VIDEO: u32 = PID as u32;
/// Débit des flux fabriqués : un paquet toutes les 7,52 ms.
pub const RATE: u64 = 200_000;
pub const OWN: StampFlags = StampFlags::PTS.with(StampFlags::OWN_PES);

// ------------------------------------------------------------------ flux fabriqués

pub fn nal(header: u8, w: BitWriter) -> Vec<u8> {
    let mut v = vec![0, 0, 0, 1, header];
    v.extend(escape(&w.finish()));
    v
}

/// SPS 0 et PPS 0 ; `fixed` : images par seconde (numérateur, dénominateur), déclarées fixes.
pub fn sets(fixed: Option<(u64, u64)>) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(24, 0x4D_00_28);
    w.ue(0);
    w.ue(0); // log2_max_frame_num_minus4
    w.ue(0); // pic_order_cnt_type
    w.ue(2); // log2_max_pic_order_cnt_lsb_minus4
    w.ue(1);
    w.u(1, 0);
    w.ue(7);
    w.ue(7);
    w.u(2, 0b11); // frame_mbs_only_flag, direct_8x8_inference_flag
    w.u(1, 0); // rognage
    w.u(1, u64::from(fixed.is_some()));
    if let Some((num, den)) = fixed {
        w.u(4, 0); // aspect, overscan, signal, chroma
        w.u(1, 1);
        w.u(32, den);
        w.u(32, 2 * num);
        w.u(1, 1); // fixed_frame_rate_flag
        w.u(4, 0); // nal_hrd, vcl_hrd, pic_struct, restriction
    }
    let sps = nal(0x67, w);
    let mut w = BitWriter::new();
    w.ue(0);
    w.ue(0);
    w.u(2, 0);
    w.ue(0);
    w.ue(0);
    w.ue(0);
    w.u(3, 0);
    w.se(0);
    w.se(0);
    w.se(0);
    w.u(3, 0b100); // deblocking_filter_control_present_flag
    [sps, nal(0x68, w)].concat()
}

/// Access unit : IDR et ses jeux, sinon P de référence ; rangs depuis l'IDR, en décodage et en
/// présentation.
pub fn picture(fixed: Option<(u64, u64)>, decode: u64, shown: u64) -> Vec<u8> {
    let idr = decode == 0;
    let mut w = BitWriter::new();
    w.ue(0);
    w.ue(if idr { 7 } else { 5 });
    w.ue(0);
    w.u(4, decode % 16);
    if idr {
        w.ue(0);
    }
    w.u(6, (2 * shown) % 64);
    w.u(if idr { 2 } else { 3 }, 0);
    w.se(0);
    w.ue(1);
    w.u(16, 0xA5A5);
    let mut au = vec![0, 0, 0, 1, 0x09, 0xF0];
    if idr {
        au.extend(sets(fixed));
    }
    au.extend(nal(if idr { 0x65 } else { 0x41 }, w));
    au
}

pub const GOP: u64 = 100;

/// `n` images sans réordonnancement ; `pts` : horodatage (90 kHz) de chacune.
pub fn plain(n: u64, fixed: Option<(u64, u64)>, pts: impl Fn(i64) -> i64) -> Vec<TestAu> {
    (0..n)
        .map(|i| TestAu {
            bytes: picture(fixed, i % GOP, i % GOP),
            pts: pts(i64::try_from(i).unwrap()),
            dts: None,
            stamps: OWN,
        })
        .collect()
}

/// PTS à 25 images par seconde depuis 1 s, en retard de `ppm`.
pub fn at_25(ppm: i64) -> impl Fn(i64) -> i64 {
    move |i| 90_000 + i * 3_600 + (i * 3_600 * ppm).div_euclid(1_000_000)
}

/// Un paquet par image, le plus près de `at` (ticks de 27 MHz).
pub fn plan(aus: &[TestAu], at: impl Fn(i64) -> i64) -> Vec<PacketPlan> {
    let slot = |t: i64| u64::try_from(t).unwrap() * RATE / (188 * 8 * 27_000_000);
    let pes = |au: &TestAu| {
        let stamps = if au.stamps.dts() {
            10
        } else {
            5 * usize::from(au.stamps.pts())
        };
        9 + stamps + usize::from(au.stamps.trick()) + au.bytes.len()
    };
    let one = |(i, au): (i64, &TestAu)| {
        let payload = pes(au);
        PacketPlan {
            at: slot_tick(RATE, slot(at(i))),
            pid: PID,
            adaptation: u8::try_from(184 - payload).unwrap(),
            payload,
            duplicate: false,
        }
    };
    (0..).zip(aus).map(one).collect()
}

pub fn mux(aus: Vec<TestAu>) -> TstdMux {
    TstdMux::constant(RATE).video(Codec::H264, aus)
}

// ------------------------------------------------------------------ ouverture et lecture

pub struct Open {
    pub media: Box<dyn MediaFile>,
    _dir: tempfile::TempDir,
}

pub fn wait_indexed(media: &dyn MediaFile) {
    let t0 = Instant::now();
    while !media.progress().complete {
        assert!(t0.elapsed() < Duration::from_secs(300), "indexation");
        std::thread::sleep(Duration::from_millis(2));
    }
}

pub fn open_with(path: &Path, resolver: Arc<dyn Resolver>) -> Box<dyn MediaFile> {
    let ws = Arc::new(Workspace::temporary().unwrap());
    let media = Registry::mvp_opts(OpenOptions {
        syntax: Launch::OnDemand,
        ..OpenOptions::default()
    })
    .open(
        Location::File(path.to_path_buf()),
        resolver,
        &ws,
        StoreOptions::default(),
    )
    .unwrap();
    wait_indexed(media.as_ref());
    media
}

pub fn open(name: &str, bytes: &[u8]) -> Open {
    let dir = tempfile::tempdir().unwrap();
    let path: PathBuf = dir.path().join(name);
    std::fs::write(&path, bytes).unwrap();
    Open {
        media: open_with(&path, Arc::new(FsResolver)),
        _dir: dir,
    }
}

pub fn ts(mux: TstdMux) -> Open {
    open("t.ts", &mux.build().0)
}

/// Fichier en mémoire qui compte les octets lus.
pub struct Counted {
    data: Vec<u8>,
    pub read: AtomicU64,
    /// Le contrôle du fichier attend qu'on l'arrête, comme sur un serveur muet.
    pub slow: AtomicBool,
    pub checks: AtomicUsize,
}

impl Counted {
    pub fn new(data: Vec<u8>) -> Arc<Counted> {
        Arc::new(Counted {
            data,
            read: AtomicU64::new(0),
            slow: AtomicBool::new(false),
            checks: AtomicUsize::new(0),
        })
    }
}

impl std::fmt::Debug for Counted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Counted")
    }
}

impl ReadAt for Counted {
    fn len(&self) -> u64 {
        self.data.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        let from = usize::try_from(offset).unwrap().min(self.data.len());
        let n = buf.len().min(self.data.len() - from);
        buf[..n].copy_from_slice(&self.data[from..from + n]);
        self.read.fetch_add(n as u64, Ordering::SeqCst);
        Ok(n)
    }
}

impl SourceImpl for Counted {
    fn check_unchanged(&self) -> Result<(), IoError> {
        Ok(())
    }

    fn check_unchanged_until(&self, stop: &AtomicBool) -> Result<(), IoError> {
        self.checks.fetch_add(1, Ordering::SeqCst);
        let t0 = Instant::now();
        while self.slow.load(Ordering::SeqCst) && t0.elapsed() < Duration::from_secs(5) {
            if stop.load(Ordering::SeqCst) {
                return Err(std::io::Error::other("arrêt").into());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    }

    fn locality(&self) -> Locality {
        Locality::Remote
    }
}

pub struct Served(pub Arc<Counted>);

impl Resolver for Served {
    fn open(&self, _: &Location) -> Result<Source, IoError> {
        Ok(Source::Http(Arc::clone(&self.0) as Arc<dyn SourceImpl>))
    }
}
