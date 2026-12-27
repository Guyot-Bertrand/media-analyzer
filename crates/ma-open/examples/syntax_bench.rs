//! Mesures de la syntaxe vidéo (M4, Tâche 17) : contrôle à la demande, accès aux arbres et aux
//! données d'image, indexation d'un ES brut.
//!
//! ```text
//! cargo run --release -p ma-open --example syntax_bench -- --file <f> --mode <m> [options]
//!     --json <out>
//! ```
//!
//! Modes :
//! - `check` (TS ou ES brut) : ouverture par le registre en `Launch::OnDemand`, indexation
//!   complète (`index_ms`), puis `SyntaxAnalysis::check` jusqu'à sa fin (`check_ms`, du lancement
//!   au retour de `wait`, messages de syntaxe en base ensuite : `check_messages`). Puis un second
//!   contrôle, annulé `--cancel-after-ms` (1 000 par défaut) après son lancement : `cancel_ms`
//!   va jusqu'au retour de `cancel` (état `Cancelled` validé et lisible), `cancel_idle_ms`
//!   jusqu'au retour de `wait` (fil arrêté) ; `cancel_status`, `cancel_bytes_done`.
//!   Avec `--cold` (M5, Tâche 21) : le cache de pages du fichier est vidé
//!   (`dd if=<f> iflag=nocache count=0`) avant l'ouverture (`index_ms` est alors l'indexation à
//!   froid) et à nouveau avant le 1er contrôle (`check_ms` : contrôle à froid) ; un 2e contrôle
//!   suit, fichier dans le cache (`warm_check_ms`, `null` sans `--cold`).
//!   Avec `--conformance` (M8e) : la conformité vidéo est jugée dans la même lecture, sous-familles
//!   par défaut ; `conf_messages` : messages `vid-*`.
//! - `access` : indexation complète, puis sur la 1re piste vidéo, `--steps` images (200 par
//!   défaut) tirées au hasard (graine `--seed`, 17 par défaut), puis `--steps` pas consécutifs
//!   depuis le milieu de la piste : durées de `SyntaxAccess::frame` et de `SyntaxAccess::data`
//!   (POC compris, jamais annulé) de chaque image, `{n, p50_ms, p95_ms, max_ms}`, et AU lues par
//!   l'accès. Avant, le 1er appel de `SyntaxAccess::stats` (`stats_ms`, en temps constant depuis
//!   M5 : total d'octets tenu par l'index).
//! - `es-index` (ES brut) : indexation seule par `EsFile::start_with_syntax`, au niveau
//!   `--syntax full|index` (`full` par défaut) : `index_ms` de l'ouverture au retour de `join`,
//!   `frames`, `syntax_messages`, `vm_hwm_kb`, `db_bytes`.
//!
//! Sans `--work-dir`, la base est dans l'espace partagé (`MA_WORK_DIR`, sinon le cache de
//! l'utilisateur). `--json -` écrit sur la sortie standard.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ma_core::Family;
use ma_es::{SyntaxLevel, detect_es};
use ma_io::FileSource;
use ma_open::{
    CheckOptions, Enabled, EsFile, FsResolver, Launch, Location, MediaFile, OpenOptions, Registry,
};
use ma_store::{
    MessageFilter, RunKind, RunStatus, Store, StoreOptions, Workspace, release_shared_workspace,
    shared_workspace,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Check,
    Access,
    EsIndex,
}

struct Args {
    file: PathBuf,
    mode: Mode,
    work_dir: Option<PathBuf>,
    syntax: SyntaxLevel,
    cancel_after_ms: u64,
    cold: bool,
    conformance: bool,
    steps: u32,
    seed: u64,
    json: String,
}

fn number<T: std::str::FromStr>(v: Option<std::ffi::OsString>, what: &str) -> Result<T, String> {
    v.and_then(|v| v.to_str().and_then(|v| v.parse().ok()))
        .ok_or_else(|| format!("{what} attendu"))
}

fn parse_args() -> Result<Args, String> {
    let (mut file, mut mode, mut work_dir, mut json) = (None, None, None, None);
    let mut syntax = SyntaxLevel::Full;
    let (mut cancel_after_ms, mut steps, mut seed) = (1_000, 200, 17);
    let mut cold = false;
    let mut conformance = false;
    let mut it = std::env::args_os().skip(1);
    while let Some(a) = it.next() {
        match a.to_str() {
            Some("--file") => file = it.next().map(PathBuf::from),
            Some("--work-dir") => work_dir = it.next().map(PathBuf::from),
            Some("--json") => json = it.next().and_then(|v| v.into_string().ok()),
            Some("--mode") => {
                mode = Some(match it.next().as_ref().and_then(|v| v.to_str()) {
                    Some("check") => Mode::Check,
                    Some("access") => Mode::Access,
                    Some("es-index") => Mode::EsIndex,
                    _ => return Err("--mode check|access|es-index attendu".into()),
                });
            }
            Some("--syntax") => {
                syntax = match it.next().as_ref().and_then(|v| v.to_str()) {
                    Some("full") => SyntaxLevel::Full,
                    Some("index") => SyntaxLevel::IndexOnly,
                    _ => return Err("--syntax full|index attendu".into()),
                };
            }
            Some("--cancel-after-ms") => cancel_after_ms = number(it.next(), "--cancel-after-ms")?,
            Some("--cold") => cold = true,
            Some("--conformance") => conformance = true,
            Some("--steps") => steps = number(it.next(), "--steps <n>")?,
            Some("--seed") => seed = number(it.next(), "--seed <n>")?,
            _ => return Err(format!("argument inconnu : {}", a.to_string_lossy())),
        }
    }
    Ok(Args {
        file: file.ok_or("--file <f> attendu")?,
        mode: mode.ok_or("--mode attendu")?,
        work_dir,
        syntax,
        cancel_after_ms,
        cold,
        conformance,
        steps,
        seed,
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

fn workspace(args: &Args) -> Result<Arc<Workspace>, String> {
    match &args.work_dir {
        Some(d) => Workspace::open(d).map(|(w, _)| Arc::new(w)),
        None => shared_workspace().map(|(w, _)| w),
    }
    .map_err(|e| format!("espace de travail : {e}"))
}

/// Vide le cache de pages de `file` (`dd iflag=nocache count=0` : tout le fichier).
fn drop_cache(file: &Path) -> Result<(), String> {
    let mut input = std::ffi::OsString::from("if=");
    input.push(file);
    let st = std::process::Command::new("dd")
        .arg(input)
        .args(["iflag=nocache", "count=0", "status=none"])
        .status()
        .map_err(|e| format!("dd : {e}"))?;
    if st.success() {
        Ok(())
    } else {
        Err(format!("dd : {st}"))
    }
}

/// Messages de famille `Syntax` en base (sourdine comprise).
fn syntax_messages(store: &Store) -> Result<u64, String> {
    count(store, Family::Syntax)
}

fn count(store: &Store, family: Family) -> Result<u64, String> {
    let c = store
        .message_counts(&MessageFilter {
            families: vec![family],
            ..MessageFilter::default()
        })
        .map_err(|e| format!("messages : {e}"))?;
    Ok(c.errors + c.warnings + c.infos + c.muted)
}

/// Média ouvert par le registre en `launch`, indexé jusqu'au bout ; rend aussi la durée de
/// l'ouverture à la fin de l'indexation.
fn open_indexed(args: &Args, launch: Launch) -> Result<(Box<dyn MediaFile>, f64), String> {
    let ws = workspace(args)?;
    let t0 = Instant::now();
    let media = Registry::mvp_opts(OpenOptions {
        syntax: launch,
        ..OpenOptions::default()
    })
    .open(
        Location::File(args.file.clone()),
        Arc::new(FsResolver),
        &ws,
        StoreOptions::default(),
    )
    .map_err(|e| format!("ouverture : {e}"))?;
    while !media.progress().complete {
        std::thread::sleep(Duration::from_millis(1));
    }
    Ok((media, ms(t0)))
}

fn status(s: Option<RunStatus>) -> String {
    s.map_or_else(|| "null".into(), |s| format!("\"{s:?}\""))
}

/// Contrôle complet ; rend sa durée.
fn full_check(sa: &ma_open::SyntaxAnalysis, o: CheckOptions) -> Result<f64, String> {
    let t = Instant::now();
    sa.check_with(o).map_err(|e| format!("contrôle : {e}"))?;
    let done = sa.wait(Duration::from_secs(3_600));
    let check_ms = ms(t);
    if done != Some(RunStatus::Complete) {
        return Err(format!("contrôle : {}", status(done)));
    }
    Ok(check_ms)
}

fn check(args: &Args) -> Result<String, String> {
    if args.cold {
        drop_cache(&args.file)?;
    }
    let (media, index_ms) = open_indexed(args, Launch::OnDemand)?;
    let sa = media.syntax_analysis().ok_or("aucune analyse de syntaxe")?;
    if args.cold {
        drop_cache(&args.file)?;
    }
    let options = CheckOptions {
        conformance: args.conformance.then(Enabled::default),
        first: None,
    };
    let before = count(media.store(), Family::Video)?;
    let check_ms = full_check(&sa, options)?;
    let check_messages = syntax_messages(media.store())?;
    // Ceux de l'index, déjà là, ne comptent pas.
    let conf_messages = count(media.store(), Family::Video)?.saturating_sub(before);
    let warm_check_ms = if args.cold {
        format!("{:.1}", full_check(&sa, options)?)
    } else {
        "null".into()
    };
    // Contrôle annulé en cours de route.
    let t = Instant::now();
    let run = sa
        .check_with(options)
        .map_err(|e| format!("contrôle : {e}"))?;
    std::thread::sleep(Duration::from_millis(args.cancel_after_ms));
    let t_cancel = Instant::now();
    sa.cancel();
    let cancel_ms = ms(t_cancel);
    let info = sa
        .info()
        .map_err(|e| format!("analyse : {e}"))?
        .filter(|i| i.run == run && i.kind == RunKind::Syntax)
        .ok_or("analyse annulée introuvable")?;
    let idle = sa.wait(Duration::from_secs(60));
    let cancel_idle_ms = ms(t_cancel);
    let launched_ms = t_cancel.duration_since(t).as_secs_f64() * 1e3;
    let vm = vm_hwm_kb();
    media.close();
    Ok(format!(
        "{{\"mode\": \"check\", \"cold\": {}, \"conformance\": {}, \"index_ms\": {index_ms:.1}, \"check_ms\": {check_ms:.1}, \
         \"warm_check_ms\": {warm_check_ms}, \
         \"check_messages\": {check_messages}, \"conf_messages\": {conf_messages}, \"cancel_after_ms\": {launched_ms:.1}, \
         \"cancel_ms\": {cancel_ms:.2}, \"cancel_idle_ms\": {cancel_idle_ms:.2}, \
         \"cancel_status\": \"{:?}\", \"cancel_wait\": {}, \"cancel_bytes_done\": {}, \
         \"bytes_total\": {}, \"vm_hwm_kb\": {vm}}}\n",
        args.cold,
        args.conformance,
        info.status,
        status(idle),
        info.bytes_done,
        info.bytes_total
    ))
}

/// `{n, p50_ms, p95_ms, max_ms}` des durées `ms`.
fn stats(ms: &mut [f64]) -> String {
    if ms.is_empty() {
        return "null".into();
    }
    ms.sort_by(f64::total_cmp);
    let at = |q: f64| {
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let k = ((ms.len() - 1) as f64 * q).round() as usize;
        ms[k]
    };
    format!(
        "{{\"n\": {}, \"p50_ms\": {:.3}, \"p95_ms\": {:.3}, \"max_ms\": {:.3}}}",
        ms.len(),
        at(0.5),
        at(0.95),
        ms[ms.len() - 1]
    )
}

/// Générateur congruentiel (Knuth, MMIX) : tirage reproductible sans dépendance.
struct Lcg(u64);

impl Lcg {
    fn below(&mut self, n: u32) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        u32::try_from((self.0 >> 33) % u64::from(n)).unwrap_or(0)
    }
}

/// Durées de `frame` et de `data` (ms) sur `images`, et AU lues par l'accès pendant ce temps.
fn walk(
    syn: &ma_open::SyntaxAccess,
    images: impl Iterator<Item = u32>,
) -> Result<(Vec<f64>, Vec<f64>, u64, u32), String> {
    let (mut frame, mut data) = (Vec::new(), Vec::new());
    let reads = syn.au_reads();
    let mut no_poc = 0;
    for i in images {
        let t = Instant::now();
        syn.frame(i, &|| false)
            .map_err(|e| format!("arbre {i} : {e}"))?;
        frame.push(ms(t));
        let t = Instant::now();
        let d = syn
            .data(i, &|| false)
            .map_err(|e| format!("données {i} : {e}"))?;
        data.push(ms(t));
        no_poc += u32::from(d.poc.is_none());
    }
    Ok((frame, data, syn.au_reads() - reads, no_poc))
}

fn access(args: &Args) -> Result<String, String> {
    let (media, index_ms) = open_indexed(args, Launch::OnDemand)?;
    let video = media.videos().first().ok_or("aucune piste vidéo")?.id;
    let syn = media.syntax(video).ok_or("aucun accès à la syntaxe")?;
    let frames = media.source(video).ok_or("aucune source")?.len();
    if frames == 0 {
        return Err("piste vide".into());
    }
    let t = Instant::now();
    syn.stats().map_err(|e| format!("statistiques : {e}"))?;
    let stats_ms = ms(t);
    let mut rng = Lcg(args.seed);
    let random: Vec<u32> = (0..args.steps).map(|_| rng.below(frames)).collect();
    let (mut rf, mut rd, r_reads, r_nopoc) = walk(&syn, random.into_iter())?;
    let from = frames / 2;
    let to = from.saturating_add(args.steps).min(frames);
    let (mut sf, mut sd, s_reads, s_nopoc) = walk(&syn, from..to)?;
    let vm = vm_hwm_kb();
    media.close();
    Ok(format!(
        "{{\"mode\": \"access\", \"index_ms\": {index_ms:.1}, \"frames\": {frames}, \
         \"stats_ms\": {stats_ms:.3}, \
         \"seed\": {}, \"random\": {{\"frame\": {}, \"data\": {}, \"au_reads\": {r_reads}, \
         \"no_poc\": {r_nopoc}}}, \"steps\": {{\"from\": {from}, \"frame\": {}, \"data\": {}, \
         \"au_reads\": {s_reads}, \"no_poc\": {s_nopoc}}}, \"vm_hwm_kb\": {vm}}}\n",
        args.seed,
        stats(&mut rf),
        stats(&mut rd),
        stats(&mut sf),
        stats(&mut sd)
    ))
}

fn es_index(args: &Args) -> Result<String, String> {
    let t0 = Instant::now();
    let mut head = vec![0; 1 << 16];
    let n = std::fs::File::open(&args.file)
        .and_then(|mut f| f.read(&mut head))
        .map_err(|e| format!("lecture : {e}"))?;
    let codec = detect_es(&head[..n]).ok_or("ES brut non reconnu")?;
    let file = FileSource::open(&args.file)
        .map(ma_io::Source::File)
        .map_err(|e| format!("ouverture : {e}"))?;
    let store = workspace(args)?
        .create_store(StoreOptions::default())
        .map_err(|e| format!("base : {e}"))?;
    let mut es = EsFile::start_with_syntax(file, codec, Arc::clone(&store), args.syntax);
    es.join().map_err(|e| format!("indexation : {e}"))?;
    let index_ms = ms(t0);
    let frames = es.index().published();
    let syntax_messages = syntax_messages(&store)?;
    let db_bytes = file_len(store.path(), "") + file_len(store.path(), "-wal");
    let vm = vm_hwm_kb();
    drop(es);
    drop(store);
    let level = match args.syntax {
        SyntaxLevel::Full => "full",
        SyntaxLevel::IndexOnly => "index",
    };
    Ok(format!(
        "{{\"mode\": \"es-index\", \"syntax\": \"{level}\", \"codec\": \"{codec:?}\", \
         \"index_ms\": {index_ms:.1}, \"frames\": {frames}, \"syntax_messages\": \
         {syntax_messages}, \"vm_hwm_kb\": {vm}, \"db_bytes\": {db_bytes}}}\n"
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
    let result = match args.mode {
        Mode::Check => check(&args),
        Mode::Access => access(&args),
        Mode::EsIndex => es_index(&args),
    };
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
