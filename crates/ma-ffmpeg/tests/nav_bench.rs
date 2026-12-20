//! Banc du navigateur (M7, Tâche 17a) : pas arrière qui traverse une frontière de GOP sur
//! `uhd_big` (HEVC Main 10 2160p50, GOP de 50, VA-API, zoom Ajusté 1920×1080), comme le pas
//! « précédent » de l'interface. Lancé à la main seulement (`#[ignore]`, `uhd_big` exigé) :
//!
//! ```text
//! cargo test --release -p ma-ffmpeg --features ffmpeg6 --test nav_bench -- --ignored --nocapture
//! ```
//!
//! Écrit avec la seule API du navigateur commune aux commits comparés (`Navigator::frame`), pour
//! être copié tel quel dans une copie de travail d'un commit plus ancien.

mod common;

use std::time::Instant;

use common::{navigator, never, source};
use ma_decode::{ModePref, Size, Viewport};
use ma_testkit::{corpus_file_if_present, require_vaapi};

/// Frontières traversées (une toutes les 1 500 images à partir de 2 000, toutes dans le fichier).
const BOUNDARIES: u32 = 40;

fn pct(v: &[f64], q: f64) -> f64 {
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    let i = ((q * s.len() as f64).ceil() as usize).clamp(1, s.len()) - 1;
    s[i]
}

#[test]
#[ignore = "banc à la main : uhd_big et VA-API exigés"]
fn uhd_backward_steps_across_gop_boundaries() {
    if corpus_file_if_present("uhd_big").is_none() || !require_vaapi() {
        eprintln!("uhd_big absent ou VA-API indisponible : banc sauté");
        return;
    }
    let mut nav = navigator(source("uhd_big"), ModePref::Auto);
    let area = Size { w: 1920, h: 1080 };
    let first = nav
        .frame(
            31_000,
            Viewport::fit(Size { w: 3840, h: 2160 }, area),
            None,
            &never,
        )
        .unwrap();
    let vp = Viewport::fit(first.full, area);
    // Pas arrière depuis la 1re image d'un GOP (2 000 + 1 500·k) vers la dernière du GOP
    // précédent, puis deux pas de plus dans ce GOP : ceux-là sont servis par le cache du navigateur
    // (images déjà décodées), leur durée est donc nulle à la milliseconde ; relevés seulement pour
    // le dire (`cache_hits`), pas pour mesurer le moteur.
    let mut cross = Vec::new();
    let mut inside = Vec::new();
    for k in 0..BOUNDARIES {
        let at = 2_000 + 1_500 * k;
        nav.frame(at, vp, Some(first.full), &never).unwrap();
        let t = Instant::now();
        nav.frame(at - 1, vp, Some(first.full), &never).unwrap();
        cross.push(t.elapsed().as_secs_f64() * 1e3);
        for p in [at - 2, at - 3] {
            let t = Instant::now();
            nav.frame(p, vp, Some(first.full), &never).unwrap();
            inside.push(t.elapsed().as_secs_f64() * 1e3);
        }
    }
    println!(
        "nav_bench mode={:?} frontière n={} p50={:.1} p95={:.1} max={:.1} ms ; dans le GOP (cache) n={} p50={:.2} p95={:.2} ms ; stats={:?}",
        nav.mode(),
        cross.len(),
        pct(&cross, 0.5),
        pct(&cross, 0.95),
        pct(&cross, 1.0),
        inside.len(),
        pct(&inside, 0.5),
        pct(&inside, 0.95),
        nav.stats()
    );
}
