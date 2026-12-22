//! Banc de l'analyse de transport (M3, Tâche 14) : surcoût des contrôles TR 101 290 et des débits
//! sur la passe d'indexation, réanalyse, annulation, requêtes de navigation pendant la
//! réanalyse, mémoire et base.
//!
//! ```text
//! cargo run --release -p ma-tr101290 --example tr_bench -- --file <ts> --tr on|off \
//!     --bitrate on|off [--reanalyze] [--cancel-after-ms <n>] [--nav-probe] [--work-dir <d>] \
//!     --json <out>
//! ```
//!
//! écrit `{bytes, index_ms, analysis_ms, reanalyze_ms, cancel_ms, cancel_idle_ms, cancel_during,
//! nav_probe: {count, p50, p90, p99, max, over_100}, lane_reads, occurrences, summary_total, summary,
//! unresolved, pending_peak, vm_hwm_kb, db_bytes, writer: {rows, commits, max_queue, busy_ms}}`
//! (durées en ms, `null` si sans objet ; `summary` : les 20 plus gros totaux du résumé de
//! l'analyse TR courante, par indicateur et PID) :
//! - `index_ms` : de la sonde du fichier au retour de `TsFile::join` (index complet, `finish` des
//!   observateurs fait) ;
//! - `analysis_ms` : jusqu'au retour de `Store::flush` qui suit (résultats des analyses validés) ;
//! - `--reanalyze` : `TransportAnalysis::analyze` des genres actifs (les deux si aucun), après
//!   l'indexation ; `reanalyze_ms` va du lancement à la fin du travail (`wait_idle`) et au
//!   `flush` qui suit ;
//! - `--nav-probe` : pendant la réanalyse, requêtes d'index en boucle, comme le test
//!   `index_queries_stay_under_100ms_during_reanalysis` (`au`, `frame_at`, `aligned`, page de
//!   100 messages, à tour de rôle) ; percentiles par rang le plus proche. `frame_at` et la page
//!   de messages passent par la voie des requêtes de l'écran (`ReadLane::Query`), l'analyse par
//!   la sienne (`ReadLane::Analysis`, M5) : `lane_reads` (lectures de chaque voie pendant la
//!   réanalyse, `{nav, query, analysis}`) montre qu'elles ne se partagent pas une connexion ;
//! - `--cancel-after-ms <n>` : `TransportAnalysis::cancel` `n` ms après le lancement de la
//!   réanalyse (avec `--reanalyze`, `cancel_during = "reanalysis"`) ou de l'ouverture (sans,
//!   `cancel_during = "opening"` : analyses d'ouverture greffées sur l'indexation, écrivain
//!   chargé) ; `cancel_ms` : retour de `cancel` (état `Cancelled` validé et lisible),
//!   `cancel_idle_ms` : jusqu'à la fin des fils (`wait_idle`).
//!
//! **Observateurs de la passe d'indexation.** Sans `--cancel-after-ms` à l'ouverture, le banc
//! fait lui-même ce que fait `TransportAnalysis::prepare` pour un greffon `WithIndex`
//! (`begin_run`, `TrObserver::new` sur `start..len`, `BitrateObserver::new`), sans la barrière
//! d'annulation de la session (une lecture atomique par événement), pour relever les compteurs de
//! l'observateur TR (`occurrences`, `pending_peak`, `unresolved`). L'analyse de transport est
//! préparée à la demande (aucun greffon) et attachée au fichier pour les réanalyses. Avec
//! `--cancel-after-ms` sans `--reanalyze`, l'ouverture passe par `TransportAnalysis::prepare`
//! (chemin de production, annulable) : ces compteurs sont alors `null`.
//!
//! Sans `--work-dir`, la base est dans l'espace partagé (`MA_WORK_DIR`, sinon le cache de
//! l'utilisateur). `--json -` écrit sur la sortie standard.

use std::fmt::Write as _;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use ma_io::ReadAt;
use ma_store::{
    MessageFilter, PageFrom, ReadLane, RunKind, RunStatus, Store, StoreError, StoreOptions,
    Workspace, release_shared_workspace, shared_workspace,
};
use ma_tr101290::{
    AnalysisOptions, BitrateObserver, Launch, TrConfig, TrObserver, TrObserverStats,
    TransportAnalysis,
};
use ma_ts::{PacketFormat, PacketObserver, ScanEvent, TsFile, TsIndex, probe};

/// Attente maximale de la fin d'une réanalyse ou d'une annulation.
const IDLE: Duration = Duration::from_secs(600);

#[allow(clippy::struct_excessive_bools)] // options de la ligne de commande
struct Args {
    file: PathBuf,
    work_dir: Option<PathBuf>,
    tr: bool,
    bitrate: bool,
    reanalyze: bool,
    cancel_after: Option<Duration>,
    nav_probe: bool,
    json: String,
}

fn on_off(v: Option<&str>, flag: &str) -> Result<bool, String> {
    match v {
        Some("on") => Ok(true),
        Some("off") => Ok(false),
        _ => Err(format!("{flag} on|off attendu")),
    }
}

fn parse_args() -> Result<Args, String> {
    let (mut file, mut work_dir, mut json, mut tr, mut bitrate) = (None, None, None, None, None);
    let (mut reanalyze, mut nav_probe, mut cancel_after) = (false, false, None);
    let mut it = std::env::args_os().skip(1);
    while let Some(a) = it.next() {
        let mut value = || it.next().and_then(|v| v.into_string().ok());
        match a.to_str() {
            Some("--file") => file = value().map(PathBuf::from),
            Some("--work-dir") => work_dir = value().map(PathBuf::from),
            Some("--json") => json = value(),
            Some("--tr") => tr = Some(on_off(value().as_deref(), "--tr")?),
            Some("--bitrate") => bitrate = Some(on_off(value().as_deref(), "--bitrate")?),
            Some("--reanalyze") => reanalyze = true,
            Some("--nav-probe") => nav_probe = true,
            Some("--cancel-after-ms") => {
                let ms = value()
                    .and_then(|v| v.parse().ok())
                    .ok_or("--cancel-after-ms <n> attendu")?;
                cancel_after = Some(Duration::from_millis(ms));
            }
            _ => return Err(format!("argument inconnu : {}", a.to_string_lossy())),
        }
    }
    if nav_probe && !reanalyze {
        return Err("--nav-probe demande --reanalyze".into());
    }
    Ok(Args {
        file: file.ok_or("--file <ts> attendu")?,
        work_dir,
        tr: tr.ok_or("--tr on|off attendu")?,
        bitrate: bitrate.ok_or("--bitrate on|off attendu")?,
        reanalyze,
        cancel_after,
        nav_probe,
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

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

fn file_len(path: &Path, suffix: &str) -> u64 {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    std::fs::metadata(name).map_or(0, |m| m.len())
}

fn opt(v: Option<f64>) -> String {
    v.map_or("null".into(), |v| format!("{v:.1}"))
}

fn opt_u(v: Option<u64>) -> String {
    v.map_or("null".into(), |v| v.to_string())
}

/// Observateur TR enveloppé : ses compteurs sont recopiés à chaque lot et à la fin.
struct Counted {
    inner: TrObserver,
    stats: Arc<Mutex<TrObserverStats>>,
}

impl Counted {
    fn copy(&self) {
        *self.stats.lock().unwrap_or_else(PoisonError::into_inner) = self.inner.stats();
    }
}

impl PacketObserver for Counted {
    fn event(&mut self, ev: &ScanEvent<'_>, arrival: Option<i64>) {
        self.inner.event(ev, arrival);
    }

    fn reference_time(&mut self, time: Option<(u16, i64)>) {
        self.inner.reference_time(time);
    }

    fn checkpoint(&mut self, index: &TsIndex, done: u64) -> Result<(), StoreError> {
        self.inner.checkpoint(index, done)
    }

    fn publish(&mut self, index: &TsIndex, done: u64) -> Result<(), StoreError> {
        let r = self.inner.publish(index, done);
        self.copy();
        r
    }

    fn finish(&mut self, index: &TsIndex, end: u64) -> Result<(), StoreError> {
        let r = self.inner.finish(index, end);
        self.copy();
        r
    }

    fn abort(&mut self, status: RunStatus) {
        self.inner.abort(status);
        self.copy();
    }
}

/// Observateurs d'ouverture faits par le banc (voir la documentation du module).
fn bench_observers(
    store: &Arc<Store>,
    args: &Args,
    format: PacketFormat,
    span: Range<u64>,
    stats: &Arc<Mutex<TrObserverStats>>,
) -> Result<Vec<Box<dyn PacketObserver>>, String> {
    let format_of = |e: StoreError| format!("analyse : {e}");
    let bytes = span.end;
    let mut out: Vec<Box<dyn PacketObserver>> = Vec::new();
    if args.tr {
        let cfg = TrConfig::default();
        let run = store
            .begin_run(RunKind::Tr, cfg.to_text(), bytes)
            .map_err(format_of)?;
        out.push(Box::new(Counted {
            inner: TrObserver::new(Arc::clone(store), run, cfg, format, span.clone()),
            stats: Arc::clone(stats),
        }));
    }
    if args.bitrate {
        let run = store
            .begin_run(RunKind::Bitrate, String::new(), bytes)
            .map_err(format_of)?;
        out.push(Box::new(BitrateObserver::new(
            Arc::clone(store),
            run,
            format,
        )));
    }
    Ok(out)
}

fn launch(on: bool) -> Launch {
    if on {
        Launch::WithIndex
    } else {
        Launch::OnDemand
    }
}

/// Percentile en millièmes (500 = médiane), par rang le plus proche vers le haut.
fn percentile(sorted: &[f64], permille: usize) -> f64 {
    let rank = (permille * sorted.len()).div_ceil(1000).max(1);
    sorted[rank.min(sorted.len()) - 1]
}

/// Requêtes d'index pendant la réanalyse.
struct NavProbe<'a> {
    index: &'a TsIndex,
    store: &'a Store,
    pid: u16,
    frames: u32,
    program: u16,
    len: u64,
    ms: Vec<f64>,
}

impl<'a> NavProbe<'a> {
    fn new(index: &'a TsIndex, store: &'a Store) -> Result<NavProbe<'a>, String> {
        let (pid, _) = *index.videos().first().ok_or("aucune vidéo")?;
        let frames = index
            .with_video(pid, ma_ts::VideoIndex::published)
            .unwrap_or(0);
        if frames == 0 {
            return Err("aucune image publiée".into());
        }
        Ok(NavProbe {
            index,
            store,
            pid,
            frames,
            program: index
                .structure()
                .programs
                .first()
                .map(|p| p.number)
                .ok_or("aucun programme")?,
            len: index.progress().bytes_total,
            ms: Vec::new(),
        })
    }

    /// Une requête, à tour de rôle `au`, `frame_at`, `aligned`, page de messages.
    fn step(&mut self) -> Result<(), String> {
        let i = u32::try_from(self.ms.len() % (1 << 30)).unwrap_or(0);
        let k = i.wrapping_mul(7_919) % self.frames;
        let t = Instant::now();
        match i % 4 {
            0 => {
                self.index
                    .au(self.pid, k)
                    .map_err(|e| format!("au : {e}"))?;
            }
            1 => {
                self.index
                    .frame_at(
                        ReadLane::Query,
                        self.program,
                        u64::from(i) * 7_919 % self.len,
                        true,
                    )
                    .map_err(|e| format!("frame_at : {e}"))?;
            }
            2 => {
                self.index
                    .aligned(self.pid, k)
                    .map_err(|e| format!("aligned : {e}"))?;
            }
            _ => {
                self.store
                    .messages_on(
                        ReadLane::Query,
                        &MessageFilter::default(),
                        PageFrom::Start,
                        100,
                    )
                    .map_err(|e| format!("messages : {e}"))?;
            }
        }
        self.ms.push(ms(t.elapsed()));
        Ok(())
    }

    fn json(&self) -> String {
        if self.ms.is_empty() {
            return "null".into();
        }
        let mut v = self.ms.clone();
        v.sort_by(f64::total_cmp);
        format!(
            "{{\"count\": {}, \"p50\": {:.3}, \"p90\": {:.3}, \"p99\": {:.3}, \"max\": {:.3}, \
             \"over_100\": {}}}",
            v.len(),
            percentile(&v, 500),
            percentile(&v, 900),
            percentile(&v, 990),
            v[v.len() - 1],
            v.iter().filter(|&&x| x >= 100.0).count()
        )
    }
}

/// Annule et mesure : retour de `cancel`, puis fin des fils.
fn cancel(ta: &TransportAnalysis) -> Result<(f64, f64), String> {
    let t = Instant::now();
    ta.cancel();
    let cancel_ms = ms(t.elapsed());
    if !ta.wait_idle(IDLE) {
        return Err("annulation : le travail ne s'arrête pas".into());
    }
    Ok((cancel_ms, ms(t.elapsed())))
}

#[derive(Default)]
struct Out {
    index_ms: f64,
    analysis_ms: f64,
    reanalyze_ms: Option<f64>,
    cancel_ms: Option<f64>,
    cancel_idle_ms: Option<f64>,
    cancel_during: Option<&'static str>,
    nav_probe: String,
    /// Lectures de chaque voie de la base pendant la réanalyse (`{nav, query, analysis}`).
    lane_reads: String,
    reanalyses: Vec<String>,
}

/// Lectures de chaque voie de la base depuis l'ouverture (`[nav, query, analysis]`).
fn lane_reads(store: &Store) -> [u64; 3] {
    [ReadLane::Nav, ReadLane::Query, ReadLane::Analysis].map(|l| store.lane_reads(l))
}

/// Réanalyse des genres actifs (les deux si aucun), sonde et annulation éventuelles.
fn reanalyze(
    args: &Args,
    ta: &TransportAnalysis,
    index: &TsIndex,
    store: &Store,
    out: &mut Out,
) -> Result<(), String> {
    let mut kinds = Vec::new();
    if args.tr {
        kinds.push(RunKind::Tr);
    }
    if args.bitrate {
        kinds.push(RunKind::Bitrate);
    }
    if kinds.is_empty() {
        kinds = vec![RunKind::Tr, RunKind::Bitrate];
    }
    let mut probe = if args.nav_probe {
        Some(NavProbe::new(index, store)?)
    } else {
        None
    };
    let lanes = lane_reads(store);
    let t = Instant::now();
    let runs = ta
        .analyze(&kinds, TrConfig::default())
        .map_err(|e| format!("réanalyse : {e}"))?;
    loop {
        if ta.wait_idle(Duration::ZERO) {
            break;
        }
        if let Some(after) = args.cancel_after
            && t.elapsed() >= after
        {
            let (c, idle) = cancel(ta)?;
            out.cancel_ms = Some(c);
            out.cancel_idle_ms = Some(idle);
            out.cancel_during = Some("reanalysis");
            break;
        }
        match probe.as_mut() {
            Some(p) => p.step()?,
            None => std::thread::sleep(Duration::from_millis(1)),
        }
    }
    store.flush().map_err(|e| format!("validation : {e}"))?;
    out.reanalyze_ms = Some(ms(t.elapsed()));
    let [nav, query, analysis] = lane_reads(store);
    out.lane_reads = format!(
        "{{\"nav\": {}, \"query\": {}, \"analysis\": {}}}",
        nav - lanes[0],
        query - lanes[1],
        analysis - lanes[2]
    );
    if let Some(p) = &probe {
        out.nav_probe = p.json();
    }
    // État des analyses lancées ici (identifiées par `analyze`), jamais d'une autre.
    for (k, run) in runs {
        let status = ta
            .run(k)
            .map_err(|e| format!("état : {e}"))?
            .filter(|r| r.run == run)
            .map_or("none".into(), |r| format!("{:?}", r.status));
        out.reanalyses.push(format!("\"{k:?}\": \"{status}\""));
    }
    Ok(())
}

#[allow(clippy::too_many_lines)]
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
    let stats = Arc::new(Mutex::new(TrObserverStats::default()));
    let cancel_opening = args.cancel_after.is_some() && !args.reanalyze;
    let (ta, observers) = if cancel_opening {
        let opts = AnalysisOptions {
            config: TrConfig::default(),
            tr: launch(args.tr),
            bitrate: launch(args.bitrate),
            ..AnalysisOptions::default()
        };
        TransportAnalysis::prepare(Arc::clone(&store), format, start, bytes, opts)
            .map_err(|e| format!("analyse : {e}"))?
    } else {
        let opts = AnalysisOptions {
            config: TrConfig::default(),
            tr: Launch::OnDemand,
            bitrate: Launch::OnDemand,
            ..AnalysisOptions::default()
        };
        let (ta, none) = TransportAnalysis::prepare(Arc::clone(&store), format, start, bytes, opts)
            .map_err(|e| format!("analyse : {e}"))?;
        debug_assert!(none.is_empty());
        (
            ta,
            bench_observers(&store, args, format, start..bytes, &stats)?,
        )
    };
    let mut ts = TsFile::start_observed(file, format, start, Arc::clone(&store), observers);
    ta.attach(Arc::clone(ts.index()), ts.reader());
    let mut out = Out {
        nav_probe: "null".into(),
        lane_reads: "null".into(),
        ..Out::default()
    };
    if cancel_opening && let Some(after) = args.cancel_after {
        std::thread::sleep(after.saturating_sub(t0.elapsed()));
        // L'annulation ne mesure quelque chose que si les analyses d'ouverture tournent encore.
        for (kind, on) in [(RunKind::Tr, args.tr), (RunKind::Bitrate, args.bitrate)] {
            let current = ta
                .run(kind)
                .map_err(|e| format!("état : {e}"))?
                .map(|r| r.status);
            if on && current != Some(RunStatus::Running) {
                return Err(format!(
                    "annulation à l'ouverture : analyse {kind:?} déjà {current:?} après {} ms",
                    after.as_millis()
                ));
            }
        }
        let (c, idle) = cancel(&ta)?;
        out.cancel_ms = Some(c);
        out.cancel_idle_ms = Some(idle);
        out.cancel_during = Some("opening");
    }
    ts.join().map_err(|e| format!("indexation : {e}"))?;
    out.index_ms = ms(t0.elapsed());
    store.flush().map_err(|e| format!("validation : {e}"))?;
    out.analysis_ms = ms(t0.elapsed());
    let opening: Vec<String> = [RunKind::Tr, RunKind::Bitrate]
        .into_iter()
        .map(|k| {
            let s = store
                .run_info(k)
                .ok()
                .flatten()
                .map_or("none".into(), |r| format!("{:?}", r.status));
            format!("\"{k:?}\": \"{s}\"")
        })
        .collect();
    let index = Arc::clone(ts.index());
    if args.reanalyze {
        reanalyze(args, &ta, &index, &store, &mut out)?;
    }
    let vm_hwm_kb = vm_hwm_kb();
    let (occurrences, pending_peak, unresolved) = if cancel_opening || !args.tr {
        (None, None, None)
    } else {
        let s = *stats.lock().unwrap_or_else(PoisonError::into_inner);
        (
            Some(s.occurrences),
            Some(s.pending_peak as u64),
            Some(s.unresolved),
        )
    };
    let summary = ta.summary(&[]).map_err(|e| format!("résumé : {e}"))?;
    let summary_total: u64 = summary.iter().map(|s| s.total).sum();
    // Occurrences par (indicateur, PID) du résumé, triées par total décroissant.
    let mut by: Vec<_> = summary
        .iter()
        .map(|s| (s.total, format!("{:?}", s.indicator), s.pid))
        .collect();
    by.sort_by_key(|x| std::cmp::Reverse(x.0));
    let by_indicator = by
        .iter()
        .take(20)
        .map(|(n, i, pid)| {
            let pid = pid.map_or("null".into(), |p| p.to_string());
            format!("{{\"indicator\": \"{i}\", \"pid\": {pid}, \"total\": {n}}}")
        })
        .collect::<Vec<_>>()
        .join(", ");
    let w = store.writer_stats();
    let db_bytes = file_len(store.path(), "") + file_len(store.path(), "-wal");
    drop(ts);
    drop(ta);
    drop(store);
    let mut j = String::new();
    let _ = writeln!(
        j,
        "{{\"file\": \"{}\", \"tr\": {}, \"bitrate\": {}, \"bytes\": {bytes}, \
         \"index_ms\": {:.1}, \"analysis_ms\": {:.1}, \"reanalyze_ms\": {}, \"cancel_ms\": {}, \
         \"cancel_idle_ms\": {}, \"cancel_during\": {}, \"nav_probe\": {}, \"lane_reads\": {}, \
         \"occurrences\": {}, \"summary_total\": {summary_total}, \"summary\": [{by_indicator}], \"unresolved\": {}, \
         \"pending_peak\": {}, \"vm_hwm_kb\": {vm_hwm_kb}, \"db_bytes\": {db_bytes}, \
         \"writer\": {{\"rows\": {}, \"commits\": {}, \"max_queue\": {}, \"busy_ms\": {:.1}}}, \
         \"opening_runs\": {{{}}}, \"reanalysis_runs\": {{{}}}}}",
        args.file.display().to_string().replace('"', "\\\""),
        args.tr,
        args.bitrate,
        out.index_ms,
        out.analysis_ms,
        opt(out.reanalyze_ms),
        opt(out.cancel_ms),
        opt(out.cancel_idle_ms),
        out.cancel_during
            .map_or("null".into(), |s| format!("\"{s}\"")),
        out.nav_probe,
        out.lane_reads,
        opt_u(occurrences),
        opt_u(unresolved),
        opt_u(pending_peak),
        w.rows,
        w.commits,
        w.max_queue,
        ms(w.busy),
        opening.join(", "),
        out.reanalyses.join(", "),
    );
    Ok(j)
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
    if args.json == "-" || args.json == "/dev/stdout" {
        print!("{json}");
    } else if let Err(e) = std::fs::write(&args.json, json) {
        eprintln!("écriture de {} : {e}", args.json);
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
