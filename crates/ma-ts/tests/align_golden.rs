//! Garde de l'extraction du cœur d'alignement (`ma-align`, plan M8b Tâche 7) : pour chaque image
//! de fichiers TS représentatifs, l'empreinte de `TsIndex::aligned` est celle relevée sur le code
//! **avant** l'extraction (`tests/fixtures/align_before_core.tsv`), index terminé comme pendant
//! l'indexation (index arrêté à 60 % et à 85 %, horizon figé).
//!
//! Régénérer la fixture (seulement sur un code dont le comportement fait foi) :
//! `cargo nextest run -p ma-ts --test align_golden --run-ignored only regen_align_golden`.

// Positions et tailles de tests : bornées par construction.
#![allow(clippy::cast_possible_truncation)]

use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ma_core::VecSink;
use ma_io::ReadAt;
use ma_io::testing::MemSource;
use ma_testkit::corpus_file;
use ma_ts::{IndexOptions, PacketFormat, TsIndex, detect_format, index};

mod common;

use common::{TWO_AUDIO, pusi_offset, two_videos_streams, with_pmt_update};

const TWO: u16 = 0x110;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/align_before_core.tsv")
}

/// FNV-1a sur 64 bits.
fn fnv1a(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Source qui demande l'annulation de l'indexation dès qu'une lecture atteint `at`.
struct CancelAt {
    inner: MemSource,
    at: u64,
    cancel: Arc<AtomicBool>,
}

impl ReadAt for CancelAt {
    fn len(&self) -> u64 {
        self.inner.len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, ma_io::IoError> {
        if offset + buf.len() as u64 >= self.at {
            self.cancel.store(true, Ordering::SeqCst);
        }
        self.inner.read_at(offset, buf)
    }
}

/// Index de `data`, complet (`stop = None`) ou arrêté par annulation quand une lecture atteint
/// `stop` (publication à chaque point de contrôle, blocs de 16 Kio : déterministe) ; lots
/// envoyés validés.
fn indexed(data: &[u8], stop: Option<u64>) -> TsIndex {
    let (format, start) = detect_format(data).unwrap_or((PacketFormat::Ts188, 0));
    let cancel = Arc::new(AtomicBool::new(false));
    let src = CancelAt {
        at: stop.unwrap_or(u64::MAX),
        inner: MemSource::new(data.to_vec()),
        cancel: Arc::clone(&cancel),
    };
    let out = TsIndex::for_test(format, src.len());
    let opts = IndexOptions {
        chunk_size: 16 << 10,
        publish_every: Duration::ZERO,
        ..IndexOptions::default()
    };
    let mut sink = VecSink::default();
    let r = index(&src, start as u64, &out, &opts, &mut sink, &cancel);
    assert_eq!(r.is_ok(), stop.is_none(), "{r:?}");
    assert_eq!(out.progress().complete, stop.is_none());
    out.store().flush().unwrap();
    out
}

/// Fichiers de la garde : nom et octets.
fn cases() -> Vec<(&'static str, Vec<u8>)> {
    let file = |n: &str| std::fs::read(corpus_file(n)).unwrap();
    let one = file("ts_tracks");
    // Compteurs de la vidéo à la suite : la jonction n'en perd rien (sinon une image perdue de plus).
    let mut again = one.clone();
    let video = |p: &&[u8]| (u16::from(p[1] & 0x1F) << 8 | u16::from(p[2])) == 0x100;
    let counter = |p: &[u8]| p[3] & 0x0F;
    let last = one.chunks(188).rfind(video).map(counter).unwrap();
    let first = one.chunks(188).find(video).map(counter).unwrap();
    let shift = last.wrapping_add(1).wrapping_sub(first);
    for p in again.as_chunks_mut::<188>().0 {
        if video(&&p[..]) {
            p[3] = (p[3] & 0xF0) | (p[3].wrapping_add(shift) & 0x0F);
        }
    }
    let splice = [one, again].concat();
    // Jonction par mise à jour de PMT : l'audio n'apparaît qu'à la 125e PUSI de 0x100.
    let two = file("ts_two_videos");
    let at = pusi_offset(&two, 0x100, 125);
    let (late_audio, _) = with_pmt_update(
        &two,
        at,
        TWO_AUDIO,
        &two_videos_streams(&[0x100, TWO]),
        &two_videos_streams(&[0x100, TWO, TWO_AUDIO]),
    );
    vec![
        ("ts_tracks", file("ts_tracks")),
        ("ts_two_videos", two),
        ("mpts_tracks", file("mpts_tracks")),
        ("ts_tracks_wrap", file("ts_tracks_wrap")),
        ("ts_tracks_splice", splice),
        ("ts_two_videos_late_audio", late_audio),
    ]
}

/// Empreintes : une ligne `cas  phase  vidéo  image  empreinte` par image publiée de chaque
/// vidéo, plus l'image suivante (non publiée : erreur).
fn fingerprints() -> String {
    let mut out = String::new();
    for (name, data) in cases() {
        let at = |tenths: u64| Some(data.len() as u64 * tenths / 100);
        for (phase, stop) in [("complete", None), ("stop60", at(60)), ("stop85", at(85))] {
            let idx = indexed(&data, stop);
            let mut videos: Vec<u16> = idx.videos().into_iter().map(|(p, _)| p).collect();
            videos.sort_unstable();
            for v in videos {
                let n = idx.with_video(v, ma_ts::VideoIndex::published).unwrap();
                for pres in 0..=n {
                    let al = format!("{:?}", idx.aligned(v, pres));
                    writeln!(out, "{name}\t{phase}\t{v:#x}\t{pres}\t{:016x}", fnv1a(&al)).unwrap();
                }
            }
        }
    }
    out
}

/// Écrit la fixture (code avant extraction).
#[test]
#[ignore = "régénère la fixture : seulement sur un code dont le comportement fait foi"]
fn regen_align_golden() {
    let path = fixture();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, fingerprints()).unwrap();
}

#[ma_trace::covers("DATA.ALIGN.01")]
#[test]
fn alignment_identical_after_core_extraction() {
    let want = std::fs::read_to_string(fixture()).unwrap();
    let got = fingerprints();
    let (want, got): (Vec<&str>, Vec<&str>) = (want.lines().collect(), got.lines().collect());
    let diff: Vec<_> = want
        .iter()
        .zip(&got)
        .filter(|(w, g)| w != g)
        .take(10)
        .collect();
    assert!(diff.is_empty(), "empreintes différentes : {diff:#?}");
    assert_eq!(want.len(), got.len(), "nombre d'images");
}

/// La même jonction que `ts_tracks_splice`, compteurs de la vidéo non recalés : l'index ajoute l'image
/// perdue, sans unité et avec sa raison ; les autres gardent leur empreinte d'avant l'extraction.
#[ma_trace::covers("LOST.ANA.01")]
#[test]
fn splice_with_a_loss_adds_only_the_lost_picture() {
    let one = std::fs::read(corpus_file("ts_tracks")).unwrap();
    let idx = indexed(&[one.clone(), one].concat(), None);
    let mut got: Vec<_> = (0..)
        .map_while(|pres| idx.aligned(0x100, pres).ok())
        .collect();
    let lost: Vec<usize> = (0..got.len())
        .filter(|&i| got[i].start_lost.is_some())
        .collect();
    let [at] = lost[..] else {
        panic!("images perdues : {lost:?}");
    };
    let added = got.remove(at);
    assert_ne!(added.tracks, []);
    assert!(added.tracks.iter().all(|t| t.units.is_empty()));
    let want = std::fs::read_to_string(fixture()).unwrap();
    let want = want
        .lines()
        .filter_map(|l| l.strip_prefix("ts_tracks_splice\tcomplete\t0x100\t"))
        .map(|l| l.split('\t').nth(1).unwrap());
    // La fixture finit par l'image d'après la dernière, non publiée.
    let mut compared = 0;
    for ((i, al), want) in (0u32..).zip(&mut got).zip(want) {
        al.pres_idx = i;
        let print = format!(
            "{:016x}",
            fnv1a(&format!("{:?}", Ok::<_, ma_ts::AlignError>(&*al)))
        );
        assert_eq!(print, want, "image {i} : {al:?}");
        compared += 1;
    }
    assert_eq!((compared, at), (got.len(), 100));
}
