//! Mesure du rapport en base (RPT.SCALE.01) : insertion de `n` messages par le puits du magasin
//! (50 identifiants, 20 PID, rendu factice ; gravités erreur, avertissement, information,
//! information, en boucle : la moitié des messages sont des informations), puis pages de 100 au
//! début, à la fin et au milieu, compteurs, groupes, une page filtrée sur un PID rare, des
//! recherches et la reconstruction de l'index de recherche.
//!
//! `cargo run --release -p ma-store --example report_bench -- --messages <n> --json <sortie>`
//! écrit `{messages, insert_ms, first_page_ms, last_page_ms, middle_page_ms,
//! middle_page_with_counts_ms, severity_rows, severity_middle_page_ms, count_ms, groups_ms,
//! search_ms, rare_pid_page_ms, search_frequent_ms, search_frequent_end_ms, search_pid_ms,
//! search_frequent_rare_pid_ms, rebuild_ms, vm_hwm_before_rebuild_delta_kb, vm_hwm_delta_kb,
//! db_bytes}` :
//! - `middle_page_ms` : `messages_at` à la ligne `n / 2`, sans filtre : rang résolu par les
//!   marques de `message_marks` (D9 de M5) ; `middle_page_with_counts_ms` : la même page et les
//!   compteurs en une transaction (`page_with_counts`, `PageAt::Row`), chemin de
//!   `report_page` du moteur ;
//! - `severity_middle_page_ms` : page du milieu sous le filtre « informations » (`severity_rows`
//!   lignes, la moitié), rang résolu par `OFFSET` sur l'ensemble filtré (limite de D9) ;
//! - `search_ms` : « msg 07 » (un message sur 50) ;
//! - `search_frequent_ms`, `search_frequent_end_ms` : « bench » (tous les messages), page du début
//!   et de la fin ;
//! - `rare_pid_page_ms` : page filtrée sur le PID 0x1FF0 (un message sur 100 000) ;
//! - `search_pid_ms` : « msg 07 » sur le PID 0x107 (un message sur 100) ;
//! - `search_frequent_rare_pid_ms` : « bench » sur le PID 0x1FF0 (un message sur 100 000) ;
//! - `vm_hwm_before_rebuild_delta_kb` : pic de mémoire atteint avant la reconstruction (insertion,
//!   pages et recherches comprises ; la mémoire juste après l'insertion n'est pas relevée) ;
//! - `rebuild_ms` : `rebuild_search` sur tous les messages (après les autres mesures).

use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use ma_core::{Family, Message, MessageSink, MsgDef, Param, Severity};
use ma_store::{
    MessageFilter, PageAt, PageFrom, PidSel, Store, StoreError, StoreOptions, StoredMessage,
    TextRenderer, Workspace,
};

const IDS: u64 = 50;
const PIDS: u64 = 20;
const PAGE: u32 = 100;
/// PID rare : un message sur `RARE_EVERY`.
const RARE_PID: u16 = 0x1FF0;
const RARE_EVERY: u64 = 100_000;

/// Rendu factice : l'identifiant et le PID (le vrai rendu est Fluent, côté appelant).
struct Renderer;

impl TextRenderer for Renderer {
    fn render(&self, m: &StoredMessage) -> String {
        format!("{} sur le PID {:?}", m.id, m.pid)
    }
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

struct Args {
    messages: u64,
    json: String,
}

fn parse_args() -> Result<Args, String> {
    let mut messages = None;
    let mut json = None;
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--messages" => {
                messages = it.next().and_then(|v| v.replace('_', "").parse().ok());
            }
            "--json" => json = it.next(),
            other => return Err(format!("argument inconnu : {other}")),
        }
    }
    Ok(Args {
        messages: messages.ok_or("--messages <n> attendu")?,
        json: json.ok_or("--json <sortie> attendu")?,
    })
}

fn file_len(path: &std::path::Path, suffix: &str) -> u64 {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    std::fs::metadata(name).map_or(0, |m| m.len())
}

/// Recherche combinée à un PID : « msg 07 » sur 0x107, puis « bench » sur le PID rare (ms).
fn combined_searches(s: &Store) -> Result<(f64, f64), StoreError> {
    let search_pid = MessageFilter {
        text: Some("msg 07".into()),
        pids: vec![PidSel::Pid(0x107)],
        ..MessageFilter::default()
    };
    let t = Instant::now();
    s.messages(&search_pid, PageFrom::Start, PAGE)?;
    let search_pid_ms = ms(t);
    let frequent_rare = MessageFilter {
        text: Some("bench".into()),
        pids: vec![PidSel::Pid(RARE_PID)],
        ..MessageFilter::default()
    };
    let t = Instant::now();
    s.messages(&frequent_rare, PageFrom::Start, PAGE)?;
    Ok((search_pid_ms, ms(t)))
}

/// Page du milieu de `n` messages avec ses compteurs (chemin du moteur), puis page du milieu
/// sous le filtre « informations » (`OFFSET`) : (ms, lignes filtrées, ms).
fn rank_pages(s: &Store, n: u64) -> Result<(f64, u64, f64), StoreError> {
    let t = Instant::now();
    s.page_with_counts(&MessageFilter::default(), PageAt::Row(n / 2), PAGE)?;
    let with_counts_ms = ms(t);
    let infos = MessageFilter {
        severities: vec![Severity::Info],
        ..MessageFilter::default()
    };
    let rows = s.message_counts(&infos)?.infos;
    let t = Instant::now();
    s.messages_at(&infos, rows / 2, PAGE)?;
    Ok((with_counts_ms, rows, ms(t)))
}

fn run(args: &Args) -> Result<String, StoreError> {
    let defs: Vec<MsgDef> = (0..IDS)
        .map(|i| MsgDef {
            id: Box::leak(format!("bench-msg-{i:02}").into_boxed_str()),
            params: &["pid", "n"],
        })
        .collect();
    let before = vm_hwm_kb();
    let w = Arc::new(Workspace::temporary()?);
    let s = w.create_store(StoreOptions {
        renderer: Some(Arc::new(Renderer)),
        mute_after: None,
        ..StoreOptions::default()
    })?;
    let t = Instant::now();
    let mut sink = s.message_sink();
    for i in 0..args.messages {
        let def = &defs[usize::try_from(i % IDS).unwrap_or(0)];
        let pid = if i % RARE_EVERY == RARE_EVERY / 2 {
            RARE_PID
        } else {
            0x100 + u16::try_from(i % PIDS).unwrap_or(0)
        };
        let severity = match i % 4 {
            0 => Severity::Error,
            1 => Severity::Warning,
            _ => Severity::Info,
        };
        sink.push(
            Message::new(def, severity, Family::Transport, "bench")
                .param("pid", Param::Pid(pid))
                .param("n", Param::UInt(i))
                .at(i * 188)
                .pid(pid),
        );
    }
    sink.flush()?;
    let insert_ms = ms(t);
    let f = MessageFilter::default();
    let t = Instant::now();
    s.messages(&f, PageFrom::Start, PAGE)?;
    let first_page_ms = ms(t);
    let t = Instant::now();
    s.messages(&f, PageFrom::End, PAGE)?;
    let last_page_ms = ms(t);
    let t = Instant::now();
    s.messages_at(&f, args.messages / 2, PAGE)?;
    let middle_page_ms = ms(t);
    let (middle_page_with_counts_ms, severity_rows, severity_middle_page_ms) =
        rank_pages(&s, args.messages)?;
    let t = Instant::now();
    s.message_counts(&f)?;
    let count_ms = ms(t);
    let t = Instant::now();
    s.message_groups(&f)?;
    let groups_ms = ms(t);
    let t = Instant::now();
    let search = MessageFilter {
        text: Some("msg 07".into()),
        ..MessageFilter::default()
    };
    s.messages(&search, PageFrom::Start, PAGE)?;
    let search_ms = ms(t);
    let rare = MessageFilter {
        pids: vec![PidSel::Pid(RARE_PID)],
        ..MessageFilter::default()
    };
    let t = Instant::now();
    s.messages(&rare, PageFrom::Start, PAGE)?;
    let rare_pid_page_ms = ms(t);
    let frequent = MessageFilter {
        text: Some("bench".into()),
        ..MessageFilter::default()
    };
    let t = Instant::now();
    s.messages(&frequent, PageFrom::Start, PAGE)?;
    let search_frequent_ms = ms(t);
    let t = Instant::now();
    s.messages(&frequent, PageFrom::End, PAGE)?;
    let search_frequent_end_ms = ms(t);
    let (search_pid_ms, search_frequent_rare_pid_ms) = combined_searches(&s)?;
    let db_bytes = file_len(s.path(), "") + file_len(s.path(), "-wal");
    let vm_hwm_before_rebuild_delta_kb = vm_hwm_kb().saturating_sub(before);
    let t = Instant::now();
    s.rebuild_search(Arc::new(Renderer))?;
    let rebuild_ms = ms(t);
    let vm_hwm_delta_kb = vm_hwm_kb().saturating_sub(before);
    Ok(format!(
        "{{\"messages\": {}, \"insert_ms\": {insert_ms:.1}, \"first_page_ms\": {first_page_ms:.3}, \
         \"last_page_ms\": {last_page_ms:.3}, \"middle_page_ms\": {middle_page_ms:.3}, \
         \"middle_page_with_counts_ms\": {middle_page_with_counts_ms:.3}, \
         \"severity_rows\": {severity_rows}, \"severity_middle_page_ms\": {severity_middle_page_ms:.3}, \
         \"count_ms\": {count_ms:.3}, \"groups_ms\": {groups_ms:.3}, \"search_ms\": {search_ms:.3}, \
         \"rare_pid_page_ms\": {rare_pid_page_ms:.3}, \"search_frequent_ms\": {search_frequent_ms:.3}, \
         \"search_frequent_end_ms\": {search_frequent_end_ms:.3}, \"search_pid_ms\": {search_pid_ms:.3}, \
         \"search_frequent_rare_pid_ms\": {search_frequent_rare_pid_ms:.3}, \"rebuild_ms\": {rebuild_ms:.1}, \
         \"vm_hwm_before_rebuild_delta_kb\": {vm_hwm_before_rebuild_delta_kb}, \
         \"vm_hwm_delta_kb\": {vm_hwm_delta_kb}, \"db_bytes\": {db_bytes}}}\n",
        args.messages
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
    // `-` ou `/dev/stdout` : sortie standard (sans tronquer un fichier vers lequel elle pointe).
    let to_stdout = args.json == "-" || args.json == "/dev/stdout";
    match run(&args).map(|json| {
        if to_stdout {
            print!("{json}");
            Ok(())
        } else {
            std::fs::write(&args.json, json)
        }
    }) {
        Ok(Ok(())) => ExitCode::SUCCESS,
        Ok(Err(e)) => {
            eprintln!("écriture de {} : {e}", args.json);
            ExitCode::FAILURE
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
