//! Mesure de l'indexation sur la base de travail (M2b, Tâche 7) : ouverture, 1re publication,
//! indexation complète (validation en base comprise), écrivain, mémoire et taille de la base.
//!
//! ```text
//! cargo run --release -p ma-ts --example index_bench -- --file <ts> [--work-dir <d>] --json <out>
//! ```
//!
//! écrit `{bytes, open_ms, first_publish_ms, index_ms, frames, units, pcrs, messages,
//! writer: {rows, commits, max_queue, busy_ms, rows_per_s}, vm_hwm_kb, frame_index_heap_bytes,
//! db_bytes}` :
//! - `open_ms` : `probe`, espace de travail, base et lancement de l'indexation ;
//! - `first_publish_ms` : retour de `TsFile::wait_first_frame` ;
//! - `index_ms` : fin de `join` (tout est validé en base) ;
//! - `units` : unités des autres pistes (trames audio, PES, sections), validées en base ;
//! - `rows_per_s` : lignes écrites par seconde de travail de l'écrivain (`busy_ms`) ;
//! - `db_bytes` : `.sqlite` et `-wal` à la fin.
//!
//! Sans `--work-dir`, la base est dans l'espace partagé (`MA_WORK_DIR`, sinon le cache de
//! l'utilisateur). `--json -` écrit sur la sortie standard.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use ma_io::ReadAt;
use ma_store::{
    MessageFilter, StoreOptions, Workspace, release_shared_workspace, shared_workspace,
};
use ma_ts::{TsFile, probe};

struct Args {
    file: PathBuf,
    work_dir: Option<PathBuf>,
    json: String,
}

fn parse_args() -> Result<Args, String> {
    let (mut file, mut work_dir, mut json) = (None, None, None);
    let mut it = std::env::args_os().skip(1);
    while let Some(a) = it.next() {
        match a.to_str() {
            Some("--file") => file = it.next().map(PathBuf::from),
            Some("--work-dir") => work_dir = it.next().map(PathBuf::from),
            Some("--json") => json = it.next().and_then(|v| v.into_string().ok()),
            _ => return Err(format!("argument inconnu : {}", a.to_string_lossy())),
        }
    }
    Ok(Args {
        file: file.ok_or("--file <ts> attendu")?,
        work_dir,
        json: json.ok_or("--json <sortie> attendu")?,
    })
}

/// `VmHWM` du processus, en Kio (0 si illisible).
fn vm_hwm_kb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix("VmHWM:"))
                .and_then(|v| v.trim().trim_end_matches("kB").trim().parse().ok())
        })
        .unwrap_or(0)
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

fn file_len(path: &Path, suffix: &str) -> u64 {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    std::fs::metadata(name).map_or(0, |m| m.len())
}

#[allow(clippy::cast_precision_loss)]
fn run(args: &Args) -> Result<String, String> {
    let t0 = Instant::now();
    let (file, format, start) = probe(&args.file).map_err(|e| format!("ouverture : {e}"))?;
    let bytes = file.len();
    let workspace = match &args.work_dir {
        Some(d) => Workspace::open(d).map(|(w, _)| Arc::new(w)),
        None => shared_workspace(),
    }
    .map_err(|e| format!("espace de travail : {e}"))?;
    let store = workspace
        .create_store(StoreOptions::default())
        .map_err(|e| format!("base : {e}"))?;
    let mut ts = TsFile::start(file, format, start, Arc::clone(&store));
    let open_ms = ms(t0);
    ts.wait_first_frame()
        .map_err(|e| format!("1re image : {e}"))?;
    let first_publish_ms = ms(t0);
    ts.join().map_err(|e| format!("indexation : {e}"))?;
    let index_ms = ms(t0);
    let index = ts.index();
    let (mut frames, mut heap) = (0u64, 0usize);
    for (pid, _) in index.videos() {
        if let Some((n, h)) = index.with_video(pid, |v| (v.published(), v.heap_bytes())) {
            frames += u64::from(n);
            heap += h;
        }
    }
    let mut pcr_pids: Vec<u16> = index
        .structure()
        .programs
        .iter()
        .filter_map(|p| p.pcr_pid)
        .collect();
    pcr_pids.sort_unstable();
    pcr_pids.dedup();
    let mut pcrs = 0;
    for pid in pcr_pids {
        pcrs += index.pcrs(pid).map_err(|e| format!("PCR : {e}"))?.len();
    }
    let c = store
        .message_counts(&MessageFilter::default())
        .map_err(|e| format!("messages : {e}"))?;
    let messages = c.errors + c.warnings + c.infos + c.muted;
    let w = store.writer_stats();
    let busy_ms = w.busy.as_secs_f64() * 1e3;
    let rows_per_s = if busy_ms > 0.0 {
        w.rows as f64 / (busy_ms / 1e3)
    } else {
        0.0
    };
    let db_bytes = file_len(store.path(), "") + file_len(store.path(), "-wal");
    let vm_hwm_kb = vm_hwm_kb();
    // Compte relu après la mesure de la mémoire (la relecture charge les unités).
    let mut units = 0;
    for t in index.tracks().map_err(|e| format!("pistes : {e}"))? {
        units += store
            .units(t.pid, 0..u64::MAX)
            .map_err(|e| format!("unités : {e}"))?
            .len();
    }
    drop(ts);
    drop(store);
    Ok(format!(
        "{{\"bytes\": {bytes}, \"open_ms\": {open_ms:.1}, \"first_publish_ms\": {first_publish_ms:.1}, \
         \"index_ms\": {index_ms:.1}, \"frames\": {frames}, \"units\": {units}, \"pcrs\": {pcrs}, \
         \"messages\": {messages}, \"writer\": {{\"rows\": {}, \"commits\": {}, \"max_queue\": {}, \
         \"busy_ms\": {busy_ms:.1}, \"rows_per_s\": {rows_per_s:.0}}}, \"vm_hwm_kb\": {vm_hwm_kb}, \
         \"frame_index_heap_bytes\": {heap}, \"db_bytes\": {db_bytes}}}\n",
        w.rows, w.commits, w.max_queue
    ))
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let result = run(&args);
    // Verrou de l'espace partagé supprimé à la sortie normale (C32).
    release_shared_workspace();
    let json = match result {
        Ok(j) => j,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    // `-` ou `/dev/stdout` : sortie standard (sans tronquer un fichier vers lequel elle pointe).
    if args.json == "-" || args.json == "/dev/stdout" {
        print!("{json}");
    } else if let Err(e) = std::fs::write(&args.json, json) {
        eprintln!("écriture de {} : {e}", args.json);
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
