//! Banc du clone de `TsStructure` (report de M5 vers M6b) : la tâche d'indexation
//! (`index_work`) relit `MediaFile::ts_structure` toutes les `INDEX_POLL` (50 ms), et cette
//! lecture clone la structure du TS sous le verrou de l'index (`TsIndex::structure_marked`).
//!
//! ```text
//! cargo build --release -p ma-engine --example structure_clone_bench
//! MA_WORK_DIR=target/work target/release/examples/structure_clone_bench --file <ts> \
//!     [--after <n>]
//! ```
//!
//! Le moteur part d'un dossier de réglages temporaire ; ses bases vont dans l'espace partagé
//! (`MA_WORK_DIR`). Le média de la session est pris par le crochet `Engine::test_media`. Deux
//! séries, chacune chronométrée appel par appel (`Instant` autour de `ts_structure`) :
//!
//! - `during` : pendant l'indexation, un appel toutes les 50 ms, comme `index_work` (à côté de
//!   la tâche d'indexation elle-même, qui fait les mêmes appels) ;
//! - `after` : index complet, `--after` appels enchaînés (1 000 par défaut), structure finale.
//!
//! Imprime un objet JSON : nombre d'appels, p50, p95 et maximum en µs de chaque série, nombre de
//! programmes et de flux élémentaires de la structure finale, durée de l'indexation.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use ma_decode::fake::{FakeFactory, FakeSource};
use ma_engine::api::SessionState;
use ma_engine::{Engine, EngineOptions, TestHooks};
use ma_open::{FsResolver, MediaFile};

/// Intervalle des appels pendant l'indexation (celui d'`index_work`).
const POLL: Duration = Duration::from_millis(50);
/// Attente au plus de l'ouverture et de l'indexation.
const LONG_WAIT: Duration = Duration::from_secs(3_600);

struct Args {
    file: PathBuf,
    after: usize,
}

fn parse_args() -> Result<Args, String> {
    let mut file = None;
    let mut after = 1_000;
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--file" => file = it.next().map(PathBuf::from),
            "--after" => {
                after = it
                    .next()
                    .and_then(|v| v.parse().ok())
                    .ok_or("--after <n> attendu")?;
            }
            other => return Err(format!("argument inconnu : {other}")),
        }
    }
    Ok(Args {
        file: file.ok_or("--file <ts> attendu")?,
        after,
    })
}

/// p50, p95 et maximum (µs) de `d`, triées sur place.
fn summary(d: &mut [Duration]) -> serde_json::Value {
    d.sort_unstable();
    let at = |q: f64| {
        if d.is_empty() {
            return 0.0;
        }
        // Rang le plus proche (nearest rank).
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let i = ((q * d.len() as f64).ceil() as usize).clamp(1, d.len()) - 1;
        d[i].as_secs_f64() * 1e6
    };
    serde_json::json!({
        "n": d.len(),
        "p50_us": at(0.50),
        "p95_us": at(0.95),
        "max_us": d.last().map_or(0.0, |m| m.as_secs_f64() * 1e6),
    })
}

/// Un appel de `ts_structure` chronométré ; rend aussi la structure lue.
fn timed(media: &dyn MediaFile) -> (Duration, Option<(ma_ts::TsStructure, u32)>) {
    let t0 = Instant::now();
    let s = media.ts_structure();
    let d = t0.elapsed();
    (d, std::hint::black_box(s))
}

fn run(args: &Args) -> Result<serde_json::Value, String> {
    let config = tempfile::tempdir().map_err(|e| e.to_string())?;
    let src = FakeSource::closed_gops(1, 1, 0);
    let (engine, _events) = Engine::start(EngineOptions {
        config_dir: Some(config.path().to_owned()),
        workspace: None,
        decoders: Arc::new(FakeFactory::new(&src)),
        resolver: Arc::new(FsResolver),
        downloads_dir: None,
        versions: ma_engine::Versions::default(),
        test: TestHooks::default(),
    })
    .map_err(|e| format!("démarrage du moteur : {e:?}"))?;
    let t_open = Instant::now();
    let session = engine.open(&args.file, None);
    let media = loop {
        if let Some(m) = engine.test_media(session) {
            break m;
        }
        let s = engine.session();
        if matches!(s.state, SessionState::Failed | SessionState::NeedsFormat) {
            return Err(format!("ouverture : {s:?}"));
        }
        if t_open.elapsed() > LONG_WAIT {
            return Err("ouverture trop longue".into());
        }
        thread::sleep(Duration::from_millis(1));
    };
    let mut during = Vec::new();
    while !media.progress().complete {
        let (d, s) = timed(media.as_ref());
        if s.is_none() {
            return Err("pas un TS".into());
        }
        during.push(d);
        if t_open.elapsed() > LONG_WAIT {
            return Err("indexation trop longue".into());
        }
        thread::sleep(POLL);
    }
    let index_ms = t_open.elapsed().as_secs_f64() * 1e3;
    let mut after = Vec::with_capacity(args.after);
    let mut last = None;
    for _ in 0..args.after {
        let (d, s) = timed(media.as_ref());
        after.push(d);
        last = s;
    }
    let (programs, es) = last.map_or((0, 0), |(s, _)| {
        (
            s.programs.len(),
            s.programs.iter().map(|p| p.streams.len()).sum::<usize>(),
        )
    });
    drop(media);
    drop(engine);
    Ok(serde_json::json!({
        "file": args.file.display().to_string(),
        "index_ms": index_ms,
        "programs": programs,
        "streams": es,
        "during": summary(&mut during),
        "after": summary(&mut after),
    }))
}

fn main() -> ExitCode {
    let result = parse_args().and_then(|a| run(&a));
    ma_store::release_shared_workspace();
    match result {
        Ok(j) => {
            println!("{j}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("structure_clone_bench : {e}");
            ExitCode::FAILURE
        }
    }
}
