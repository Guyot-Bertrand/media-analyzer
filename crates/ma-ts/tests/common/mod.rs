//! Outils communs des tests d'intégration de `ma-ts` (alignement, discontinuités déclarées) :
//! indexation d'un tampon en mémoire, PUSI d'un PID, mise à jour de PMT, décalage des PTS.

// Positions et compteurs de tests : bornés par construction. Chaque binaire de test n'utilise
// qu'une partie de ces outils.
#![allow(
    dead_code,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

use std::sync::atomic::AtomicBool;

use ma_bits::BitWriter;
use ma_core::VecSink;
use ma_io::ReadAt;
use ma_io::testing::MemSource;
use ma_ts::testutil::{pmt, psi_packets};
use ma_ts::{IndexOptions, PacketFormat, TsIndex, detect_format, index};

pub const MASK_33: u64 = (1 << 33) - 1;
/// PID de la PMT du programme 1 de `ts_two_videos` (et des flux synthétiques).
pub const PMT_PID: u16 = 0x1000;
/// Audio du programme 1 de `ts_two_videos`.
pub const TWO_AUDIO: u16 = 0x101;

/// Index complet de `data` (en mémoire) avec `opts`, et ses messages.
pub fn index_bytes(data: Vec<u8>, opts: &IndexOptions) -> (TsIndex, VecSink) {
    let (format, start) = detect_format(&data).unwrap_or((PacketFormat::Ts188, 0));
    let src = MemSource::new(data);
    let out = TsIndex::for_test(format, src.len());
    let mut sink = VecSink::default();
    index(
        &src,
        start as u64,
        &out,
        opts,
        &mut sink,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert!(out.progress().complete);
    (out, sink)
}

pub fn pid_of(p: &[u8]) -> u16 {
    u16::from(p[1] & 0x1F) << 8 | u16::from(p[2])
}

/// Offset du `k`-ième paquet à PUSI (0 : le premier) du PID `pid`.
pub fn pusi_offset(data: &[u8], pid: u16, k: usize) -> u64 {
    let i = data
        .chunks(188)
        .enumerate()
        .filter(|(_, p)| pid_of(p) == pid && p[1] & 0x40 != 0)
        .nth(k)
        .unwrap()
        .0;
    i as u64 * 188
}

/// Flux du programme 1 de `ts_two_videos` (PCR sur 0x100) : `(stream_type, PID)` ; un PID autre
/// que les vidéos 0x100 et 0x110 est un audio MPEG.
pub fn two_videos_streams(pids: &[u16]) -> Vec<(u8, u16, &'static [u8])> {
    pids.iter()
        .map(|&pid| {
            let video = pid == 0x100 || pid == 0x110;
            (if video { 0x1B } else { 0x03 }, pid, &[][..])
        })
        .collect()
}

/// `data` (programme 1, PMT d'un paquet sur `PMT_PID`) dont les PMT sont remplacées : avant
/// l'octet `at`, une PMT de version 0 qui déclare `before`, et aucun paquet du PID `late` ; à
/// partir de `at`, une PMT de version 1 qui déclare `after`. Rend le flux et la position de `at`
/// dans ce flux.
pub fn with_pmt_update(
    data: &[u8],
    at: u64,
    late: u16,
    before: &[(u8, u16, &[u8])],
    after: &[(u8, u16, &[u8])],
) -> (Vec<u8>, u64) {
    let mut out = Vec::with_capacity(data.len());
    let mut at_out = 0;
    for (i, p) in data.chunks(188).enumerate() {
        let early = (i as u64 * 188) < at;
        if i as u64 * 188 == at {
            at_out = out.len() as u64;
        }
        match pid_of(p) {
            PMT_PID => {
                // PMT d'un seul paquet, `pointer_field` nul.
                assert!(p[1] & 0x40 != 0 && p[4] == 0);
                let (version, streams) = if early { (0, before) } else { (1, after) };
                let pkts = psi_packets(PMT_PID, &pmt(1, version, 0x100, &[], streams), p[3] & 0x0F);
                assert_eq!(pkts.len(), 1);
                out.extend(pkts[0]);
            }
            pid if pid == late && early => {}
            _ => out.extend_from_slice(p),
        }
    }
    (out, at_out)
}

/// Décale de `shift` ticks (modulo 2^33) le PTS et le DTS de chaque PES du PID `pid`, en place
/// (en-tête PES entier dans le paquet à PUSI).
pub fn shift_pes_pts(data: &mut [u8], pid: u16, shift: u64) {
    for p in data.chunks_mut(188) {
        if pid_of(p) != pid || p[1] & 0x40 == 0 {
            continue;
        }
        let start = match (p[3] >> 4) & 3 {
            1 => 4,
            3 => 5 + usize::from(p[4]),
            _ => continue,
        };
        let h = &mut p[start..];
        assert_eq!(h[..3], [0, 0, 1]);
        let fields = match h[7] >> 6 {
            2 => 1,
            3 => 2,
            _ => 0,
        };
        for f in 0..fields {
            let b = &mut h[9 + 5 * f..14 + 5 * f];
            let v = u64::from(b[0] >> 1 & 7) << 30
                | u64::from(b[1]) << 22
                | u64::from(b[2] >> 1) << 15
                | u64::from(b[3]) << 7
                | u64::from(b[4] >> 1);
            let v = (v + shift) & MASK_33;
            b[0] = (b[0] & 0xF1) | ((v >> 29) as u8 & 0x0E);
            b[1] = (v >> 22) as u8;
            b[2] = ((v >> 14) as u8 & 0xFE) | 1;
            b[3] = (v >> 7) as u8;
            b[4] = ((v << 1) as u8 & 0xFE) | 1;
        }
    }
}

/// Décale de `shift` ticks de 90 kHz (modulo 2^33) la base de chaque PCR, en place.
pub fn shift_pcr(data: &mut [u8], shift: u64) {
    for p in data.chunks_mut(188) {
        if p[3] & 0x20 == 0 || p[4] < 7 || p[5] & 0x10 == 0 {
            continue;
        }
        let b = &mut p[6..12];
        let base = u64::from(b[0]) << 25
            | u64::from(b[1]) << 17
            | u64::from(b[2]) << 9
            | u64::from(b[3]) << 1
            | u64::from(b[4] >> 7);
        let v = (base + shift) & MASK_33;
        b[0] = (v >> 25) as u8;
        b[1] = (v >> 17) as u8;
        b[2] = (v >> 9) as u8;
        b[3] = (v >> 1) as u8;
        b[4] = (b[4] & 0x7F) | ((v as u8 & 1) << 7);
    }
}

/// Avance de `n` le compteur de continuité de chaque paquet (sauf les paquets nuls) : les
/// compteurs ne suivent plus ceux du flux qui précède.
pub fn bump_cc(data: &mut [u8], n: u8) {
    for p in data.chunks_mut(188) {
        if pid_of(p) != 0x1FFF {
            p[3] = (p[3] & 0xF0) | (p[3].wrapping_add(n) & 0x0F);
        }
    }
}

const SH: [u8; 9] = [0xB3, 0x2D, 0x02, 0x40, 0x13, 0xFF, 0xFF, 0xE0, 0x18];
const SEQ_EXT: [u8; 7] = [0xB5, 0x14, 0x8A, 0x00, 0x01, 0x00, 0x00];
const SLICE: [u8; 4] = [0x01, 0x2B, 0x7E, 0x7F];

pub fn start_code(bytes: &[u8]) -> Vec<u8> {
    let mut v = vec![0, 0, 1];
    v.extend_from_slice(bytes);
    v
}

/// AU MPEG-2 intra avec en-tête de séquence et GOP fermé (chaque image est un RAP).
pub fn mpeg2_intra(pad: usize) -> Vec<u8> {
    let mut v = Vec::new();
    let mut w = BitWriter::new();
    w.u(25, 0x0800);
    w.u(1, 1);
    w.u(1, 0);
    w.u(5, 0);
    let mut gop = vec![0xB8];
    gop.extend(w.finish());
    v.extend(start_code(&SH));
    v.extend(start_code(&SEQ_EXT));
    v.extend(start_code(&gop));
    let mut w = BitWriter::new();
    w.u(10, 5);
    w.u(3, 1);
    w.u(16, 0xFFFF);
    let mut pic = vec![0x00];
    pic.extend(w.finish());
    v.extend(start_code(&pic));
    let mut w = BitWriter::new();
    w.u(4, 8);
    w.u(16, 0xFFFF);
    w.u(2, 0);
    w.u(2, 3);
    w.u(8, 0x80);
    let mut pce = vec![0xB5];
    pce.extend(w.finish());
    v.extend(start_code(&pce));
    v.extend(start_code(&SLICE));
    v.extend(std::iter::repeat_n(0x55, pad));
    v
}
