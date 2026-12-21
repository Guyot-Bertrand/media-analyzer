//! Mesure de l'indexation sur la base de travail (M2b, Tâche 7) : ouverture, 1re publication,
//! indexation complète (validation en base comprise), écrivain, mémoire et taille de la base.
//!
//! ```text
//! cargo run --release -p ma-ts --example index_bench -- --file <ts> [--work-dir <d>]
//!     [--align-steps <n>] [--syntax full|index] --json <out>
//! ```
//!
//! écrit `{bytes, syntax, open_ms, first_publish_ms, index_ms, frames, units, pcrs, messages,
//! syntax_messages, param_sets, writer: {rows, commits, max_queue, busy_ms, rows_per_s},
//! vm_hwm_kb, frame_index_heap_bytes, db_bytes}` :
//! - `syntax` : niveau de lecture de la syntaxe vidéo (M4, Tâche 17) : `full` (défaut, contrôle
//!   complet, comme `TsFile::start`) ou `index` (`SyntaxLevel::IndexOnly`, aucune faute rendue) ;
//! - `open_ms` : `probe`, espace de travail, base et lancement de l'indexation ;
//! - `first_publish_ms` : retour de `TsFile::wait_first_frame` ;
//! - `index_ms` : fin de `join` (tout est validé en base) ;
//! - `units` : unités des autres pistes (trames audio, PES, sections), validées en base ;
//! - `rows_per_s` : lignes écrites par seconde de travail de l'écrivain (`busy_ms`) ;
//! - `syntax_messages` : messages de famille `Syntax` en base (sourdine comprise) ;
//! - `param_sets` : lignes de la table `param_sets` (une par changement de contenu d'un jeu) ;
//! - `db_bytes` : `.sqlite` et `-wal` à la fin.
//!
//! Avec `--align-steps <n>` (Tâche 13), le banc mesure aussi le coût de `TsIndex::aligned` sur la
//! 1re vidéo alignable, comme à chaque pas de navigation : `align: {video_pid, tracks,
//! during_index, far, near}`, chacun `{n, p50_us, p95_us, max_us}` (`null` si sans objet) :
//! - `during_index` : images 0 à n−1, juste après la 1re publication (écrivain au travail) ;
//! - `far` : n images consécutives depuis le milieu du 1er segment, index complet ;
//! - `near` : n images centrées sur le début du 2e segment (épissure), index complet.
//!
//! Sans `--work-dir`, la base est dans l'espace partagé (`MA_WORK_DIR`, sinon le cache de
//! l'utilisateur). `--json -` écrit sur la sortie standard.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ma_core::Family;
use ma_io::ReadAt;
use ma_store::{
    MessageFilter, StoreOptions, Workspace, release_shared_workspace, shared_workspace,
};
use ma_ts::{SyntaxLevel, TsFile, TsIndex, VideoIndex, probe};

/// Fenêtre d'offsets des relectures de PCR en base (mémoire bornée quelle que soit la durée).
const PCR_WINDOW: u64 = 64 << 20;

struct Args {
    file: PathBuf,
    work_dir: Option<PathBuf>,
    align_steps: u32,
    syntax: SyntaxLevel,
    json: String,
}

fn parse_args() -> Result<Args, String> {
    let (mut file, mut work_dir, mut json) = (None, None, None);
    let mut align_steps = 0;
    let mut syntax = SyntaxLevel::Full;
    let mut it = std::env::args_os().skip(1);
    while let Some(a) = it.next() {
        match a.to_str() {
            Some("--file") => file = it.next().map(PathBuf::from),
            Some("--work-dir") => work_dir = it.next().map(PathBuf::from),
            Some("--json") => json = it.next().and_then(|v| v.into_string().ok()),
            Some("--align-steps") => {
                align_steps = it
                    .next()
                    .and_then(|v| v.to_str().and_then(|v| v.parse().ok()))
                    .ok_or("--align-steps <n> attendu")?;
            }
            Some("--syntax") => {
                syntax = match it.next().as_ref().and_then(|v| v.to_str()) {
                    Some("full") => SyntaxLevel::Full,
                    Some("index") => SyntaxLevel::IndexOnly,
                    _ => return Err("--syntax full|index attendu".into()),
                };
            }
            _ => return Err(format!("argument inconnu : {}", a.to_string_lossy())),
        }
    }
    Ok(Args {
        file: file.ok_or("--file <ts> attendu")?,
        work_dir,
        align_steps,
        syntax,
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

/// `{n, p50_us, p95_us, max_us}` des durées d'appel de `aligned` sur `range`, `null` si vide.
fn align_cost(index: &TsIndex, pid: u16, range: std::ops::Range<u32>) -> Result<String, String> {
    let mut us = Vec::new();
    for i in range {
        let t = Instant::now();
        index
            .aligned(pid, i)
            .map_err(|e| format!("alignement de l'image {i} : {e}"))?;
        us.push(t.elapsed().as_secs_f64() * 1e6);
    }
    if us.is_empty() {
        return Ok("null".into());
    }
    us.sort_by(f64::total_cmp);
    let at = |q: f64| {
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let k = ((us.len() - 1) as f64 * q).round() as usize;
        us[k]
    };
    Ok(format!(
        "{{\"n\": {}, \"p50_us\": {:.1}, \"p95_us\": {:.1}, \"max_us\": {:.1}}}",
        us.len(),
        at(0.5),
        at(0.95),
        us[us.len() - 1]
    ))
}

/// 1re vidéo dont l'image 0 est alignable (vidéo par défaut de son programme).
fn align_video(index: &TsIndex) -> Option<u16> {
    let mut pids: Vec<u16> = index.videos().into_iter().map(|(p, _)| p).collect();
    pids.sort_unstable();
    pids.into_iter().find(|&p| index.aligned(p, 0).is_ok())
}

/// Coût d'`aligned` juste après la 1re publication (`None` sans `--align-steps` ou sans vidéo
/// alignable).
fn align_during(index: &TsIndex, n: u32) -> Result<Option<String>, String> {
    if n == 0 {
        return Ok(None);
    }
    let Some(pid) = align_video(index) else {
        return Ok(None);
    };
    let published = index.with_video(pid, VideoIndex::published).unwrap_or(0);
    align_cost(index, pid, 0..n.min(published)).map(Some)
}

/// Champ `align` du JSON, index complet (vide sans `--align-steps`).
fn align_report(index: &TsIndex, n: u32, during: Option<&str>) -> Result<String, String> {
    if n == 0 {
        return Ok(String::new());
    }
    let Some(pid) = align_video(index) else {
        return Ok(", \"align\": null".into());
    };
    let published = index.with_video(pid, VideoIndex::published).unwrap_or(0);
    let segs = index.segments(pid);
    let first_end = segs.get(1).map_or(published, |s| s.first_decode_idx);
    let far_from = first_end / 2;
    let far = align_cost(
        index,
        pid,
        far_from..far_from.saturating_add(n).min(first_end),
    )?;
    let near = match segs.get(1) {
        Some(s) => {
            let from = s.first_decode_idx.saturating_sub(n / 2);
            align_cost(index, pid, from..from.saturating_add(n).min(published))?
        }
        None => "null".into(),
    };
    let tracks = index
        .aligned(pid, far_from)
        .map_err(|e| format!("alignement de l'image {far_from} : {e}"))?
        .tracks
        .len();
    Ok(format!(
        ", \"align\": {{\"video_pid\": {pid}, \"tracks\": {tracks}, \"segments\": {}, \
         \"during_index\": {}, \"far\": {far}, \"near\": {near}}}",
        segs.len(),
        during.unwrap_or("null")
    ))
}

/// Lignes de la table `param_sets` de la base `path` (lue après la fin de l'indexation).
fn param_set_rows(path: &Path) -> Result<i64, String> {
    let c = rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| format!("base : {e}"))?;
    c.query_row("SELECT COUNT(*) FROM param_sets", [], |r| r.get(0))
        .map_err(|e| format!("param_sets : {e}"))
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
        None => shared_workspace().map(|(w, _)| w),
    }
    .map_err(|e| format!("espace de travail : {e}"))?;
    let store = workspace
        .create_store(StoreOptions::default())
        .map_err(|e| format!("base : {e}"))?;
    let mut ts = TsFile::start_with_syntax(
        file,
        format,
        start,
        Arc::clone(&store),
        Vec::new(),
        args.syntax,
    );
    let open_ms = ms(t0);
    ts.wait_first_frame(Duration::from_secs(600))
        .map_err(|e| format!("1re image : {e}"))?
        .ok_or("1re image : aucune vidéo en 600 s")?;
    let first_publish_ms = ms(t0);
    let n = args.align_steps;
    let during = align_during(ts.index(), n)?;
    ts.join().map_err(|e| format!("indexation : {e}"))?;
    let index_ms = ms(t0);
    let index = ts.index();
    let align = align_report(index, n, during.as_deref())?;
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
    // PCR relus en base par fenêtres d'offsets.
    let mut pcrs = 0;
    for pid in pcr_pids {
        let mut from = 0;
        while from < index.progress().bytes_total {
            let to = from + PCR_WINDOW;
            pcrs += store
                .pcrs(pid, from, to - 1)
                .map_err(|e| format!("PCR : {e}"))?
                .len();
            from = to;
        }
    }
    let c = store
        .message_counts(&MessageFilter::default())
        .map_err(|e| format!("messages : {e}"))?;
    let messages = c.errors + c.warnings + c.infos + c.muted;
    let s = store
        .message_counts(&MessageFilter {
            families: vec![Family::Syntax],
            ..MessageFilter::default()
        })
        .map_err(|e| format!("messages de syntaxe : {e}"))?;
    let syntax_messages = s.errors + s.warnings + s.infos + s.muted;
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
    let param_sets = param_set_rows(store.path())?;
    drop(store);
    let level = match args.syntax {
        SyntaxLevel::Full => "full",
        SyntaxLevel::IndexOnly => "index",
    };
    Ok(format!(
        "{{\"bytes\": {bytes}, \"syntax\": \"{level}\", \"open_ms\": {open_ms:.1}, \"first_publish_ms\": {first_publish_ms:.1}, \
         \"index_ms\": {index_ms:.1}, \"frames\": {frames}, \"units\": {units}, \"pcrs\": {pcrs}, \
         \"messages\": {messages}, \"syntax_messages\": {syntax_messages}, \
         \"param_sets\": {param_sets}, \"writer\": {{\"rows\": {}, \"commits\": {}, \"max_queue\": {}, \
         \"busy_ms\": {busy_ms:.1}, \"rows_per_s\": {rows_per_s:.0}}}, \"vm_hwm_kb\": {vm_hwm_kb}, \
         \"frame_index_heap_bytes\": {heap}, \"db_bytes\": {db_bytes}{align}}}\n",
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
