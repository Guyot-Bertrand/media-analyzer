//! Banc du suivi des couleurs déclarées (M7, Tâche 17a) : coût de `ColorTracker::au` par AU de
//! `uhd_big` (HEVC Main 10 2160p50), dans l'ordre de décodage, comme le navigateur à chaque AU
//! envoyée au décodeur. Lancé à la main seulement (`#[ignore]`, `uhd_big` exigé) :
//!
//! ```text
//! cargo test --release -p ma-ffmpeg --features ffmpeg6 --test color_bench -- --ignored --nocapture
//! ```

mod common;

use std::time::Instant;

use common::source;
use ma_decode::{AuSource as _, RapKind};
use ma_testkit::corpus_file_if_present;

// Tailles et nombres d'AU bornés (200 AU de quelques centaines de Kio) : conversions exactes.
#[expect(clippy::cast_precision_loss)]
#[test]
#[ignore = "banc à la main : uhd_big exigé"]
fn uhd_color_tracker_cost_per_au() {
    if corpus_file_if_present("uhd_big").is_none() {
        eprintln!("uhd_big absent : banc sauté");
        return;
    }
    let src = source("uhd_big");
    // Quatre GOP de 50 à partir de l'image 31 000 (place des pas de l'interface).
    let first = src.entry(src.decode_idx_of(31_000).unwrap()).unwrap();
    let start = (0..=first.decode_idx)
        .rev()
        .find(|&d| src.entry(d).unwrap().rap != RapKind::None)
        .unwrap();
    let mut aus = Vec::new();
    for d in start..start + 200 {
        let mut buf = Vec::new();
        src.read_au(d, &mut buf).unwrap();
        aus.push(buf);
    }
    let bytes: usize = aus.iter().map(Vec::len).sum();
    let mut per_au = Vec::new();
    for _ in 0..5 {
        let mut t = ma_es::ColorTracker::new(src.codec());
        let t0 = Instant::now();
        for au in &aus {
            std::hint::black_box(t.au(au));
        }
        per_au.push(t0.elapsed().as_secs_f64() * 1e6 / aus.len() as f64);
    }
    per_au.sort_by(f64::total_cmp);
    println!(
        "color_bench {} AU, {:.0} Kio par AU en moyenne : ColorTracker::au {:.1} µs par AU (médiane de 5 passes, min {:.1}, max {:.1})",
        aus.len(),
        bytes as f64 / aus.len() as f64 / 1024.0,
        per_au[2],
        per_au[0],
        per_au[4]
    );
}
