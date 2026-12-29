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

/// H.264 à HRD : tick de `tick` / 50 s, deux par image, attente initiale sur 32 bits, délais sur 24.
#[derive(Clone, Copy)]
pub struct HrdStream {
    /// Chaque image est une paire de champs, à deux retraits.
    pub pairs: bool,
    pub fixed: bool,
    pub tick: u32,
    /// CPB NAL et VCL, tous de 4 Mbit/s et 2 Mbit.
    pub cpbs: (u32, u32),
    /// Attente initiale, en 90 kHz.
    pub initial: u32,
    /// Octets de chaque image codée.
    pub bytes: usize,
    /// Images d'une mise en buffer à la suivante.
    pub gop: u32,
    /// Ticks d'une image à la suivante.
    pub step: u32,
}

impl HrdStream {
    fn sets(self) -> Vec<u8> {
        let mut w = BitWriter::new();
        w.u(24, 0x4D_00_28);
        w.ue(0);
        w.ue(0); // log2_max_frame_num_minus4
        w.ue(2); // pic_order_cnt_type
        w.ue(1);
        w.u(1, 0);
        w.ue(39);
        w.ue(if self.pairs { 10 } else { 21 });
        w.u(1, u64::from(!self.pairs));
        if self.pairs {
            w.u(1, 0);
        }
        w.u(1, 1); // direct_8x8_inference_flag
        w.u(1, 0);
        w.u(1, 1);
        w.u(4, 0);
        w.u(1, 1);
        w.u(32, self.tick.into());
        w.u(32, 50);
        w.u(1, u64::from(self.fixed));
        for n in [self.cpbs.0, self.cpbs.1] {
            w.u(1, u64::from(n > 0));
            if n == 0 {
                continue;
            }
            w.ue(n - 1);
            w.u(8, 0);
            for _ in 0..n {
                w.ue(4_000_000 / 64 - 1);
                w.ue(2_000_000 / 16 - 1);
                w.u(1, 0);
            }
            w.u(15, 0b11111_10111_10111);
            w.u(5, 0);
        }
        w.u(1, 0); // low_delay_hrd_flag
        w.u(2, 0);
        let mut pps = BitWriter::new();
        pps.ue(0);
        pps.ue(0);
        pps.u(2, 0);
        pps.ue(0);
        pps.ue(0);
        pps.ue(0);
        pps.u(3, 0);
        pps.se(0);
        pps.se(0);
        pps.se(0);
        pps.u(3, 0);
        [nal(0x67, w), nal(0x68, pps)].concat()
    }

    /// Champ (`bottom`) ou image, et son retrait `delay` après la mise en buffer d'avant.
    fn coded(self, rank: u32, delay: u32, bottom: Option<bool>) -> Vec<u8> {
        let opens = rank == 0 && bottom != Some(true);
        let mut sei = BitWriter::new();
        if opens {
            let n = self.cpbs.0 + self.cpbs.1;
            sei.u(8, 0);
            let size = 1 + 8 * n;
            for _ in 0..size / 255 {
                sei.u(8, 255);
            }
            sei.u(8, u64::from(size % 255));
            sei.ue(0);
            for _ in 0..n {
                sei.u(32, self.initial.into());
                sei.u(32, 0);
            }
            sei.u(7, 0b100_0000);
        }
        sei.u(8, 1);
        sei.u(8, 6);
        sei.u(24, delay.into());
        sei.u(24, 0);
        let mut w = BitWriter::new();
        w.ue(0);
        w.ue(if opens { 7 } else { 5 });
        w.ue(0);
        w.u(4, u64::from(rank % 16));
        if let Some(bottom) = bottom {
            w.u(1, 1);
            w.u(1, u64::from(bottom));
        }
        if opens {
            w.ue(0);
        }
        w.u(if opens { 2 } else { 3 }, 0);
        w.se(0);
        let mut au = Vec::new();
        if bottom != Some(true) {
            au.extend([0, 0, 0, 1, 0x09, 0xF0]);
        }
        if opens {
            au.extend(self.sets());
        }
        au.extend(nal(0x06, sei));
        for _ in 0..self.bytes.saturating_sub(au.len() + 12) {
            w.u(8, 0x5A);
        }
        au.extend(nal(if opens { 0x65 } else { 0x41 }, w));
        au
    }

    /// Images `from..to` d'un codage plus long : la première, si elle ouvre un GOP, garde le retrait qu'elle y a.
    pub fn images(self, from: u32, to: u32) -> Vec<Vec<u8>> {
        let one = |i: u32| {
            let rank = i % self.gop;
            let delay = if rank == 0 && i > 0 { self.gop } else { rank } * self.step;
            if self.pairs {
                let top = self.coded(rank, delay, Some(false));
                let after = rank * self.step + self.step / 2;
                [top, self.coded(rank, after, Some(true))].concat()
            } else {
                self.coded(rank, delay, None)
            }
        };
        (from..to).map(one).collect()
    }

    /// Les mêmes, à un horodatage toutes les 40 ms depuis `start` (90 kHz).
    pub fn aus(self, (from, to): (u32, u32), start: i64) -> Vec<TestAu> {
        let stamped = |(n, bytes): (i64, Vec<u8>)| TestAu {
            bytes,
            pts: start + n * 3_600,
            dts: None,
            stamps: OWN,
        };
        (0..).zip(self.images(from, to)).map(stamped).collect()
    }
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
