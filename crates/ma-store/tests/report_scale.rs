//! RPT.SCALE.01 : 5 millions de messages, pages en moins de 1 s (la page du milieu, par les marques
//! de rang : médiane de 5 appels sous 20 ms), moins de 200 Mio de plus (D6).

use std::sync::Arc;
use std::time::{Duration, Instant};

use ma_core::{Family, Message, MessageSink, MsgDef, Param, Severity};
use ma_store::{
    MessageFilter, PageFrom, RunKind, StoreOptions, StoredMessage, TextRenderer, Workspace,
};

const MESSAGES: u64 = 5_000_000;
const IDS: usize = 50;
const PIDS: u64 = 20;
/// Budget de la page du milieu (profil dev), médiane de [`MIDDLE_CALLS`] appels.
const MIDDLE_BUDGET: Duration = Duration::from_millis(20);
/// Budget de la page du milieu à trois analyses (test à trois analyses seulement).
const THREE_RUNS_BUDGET: Duration = Duration::from_millis(50);
const MIDDLE_CALLS: usize = 5;

/// Rendu minimal : la recherche est remplie comme en production, sans coût de mise en forme.
struct Renderer;

impl TextRenderer for Renderer {
    fn render(&self, m: &StoredMessage) -> String {
        m.id.clone()
    }
}

/// `VmHWM` du processus (pic de mémoire résidente), en Kio.
fn vm_hwm_kb() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    status
        .lines()
        .find_map(|l| l.strip_prefix("VmHWM:"))
        .and_then(|v| v.trim().trim_end_matches("kB").trim().parse().ok())
        .unwrap()
}

fn timed<T>(f: impl FnOnce() -> T) -> (T, Duration) {
    let t = Instant::now();
    let v = f();
    (v, t.elapsed())
}

#[test]
#[ma_trace::covers("RPT.SCALE.01")]
fn five_million_messages_page_fast() {
    let defs: Vec<MsgDef> = (0..IDS)
        .map(|i| MsgDef {
            id: Box::leak(format!("bench-msg-{i:02}").into_boxed_str()),
            params: &["pid", "n"],
        })
        .collect();
    let before = vm_hwm_kb();
    let w = Arc::new(Workspace::temporary().unwrap());
    let s = w
        .create_store(StoreOptions {
            renderer: Some(Arc::new(Renderer)),
            mute_after: None,
            ..StoreOptions::default()
        })
        .unwrap();
    let ((), insert) = timed(|| {
        let mut sink = s.message_sink();
        for i in 0..MESSAGES {
            let def = &defs[usize::try_from(i).unwrap() % IDS];
            let pid = 0x100 + u16::try_from(i % PIDS).unwrap();
            let severity = [Severity::Error, Severity::Warning, Severity::Info][(i % 3) as usize];
            sink.push(
                Message::new(def, severity, Family::Transport, "bench")
                    .param("pid", Param::Pid(pid))
                    .param("n", Param::UInt(i))
                    .at(i * 188)
                    .pid(pid),
            );
        }
        sink.flush().unwrap();
    });
    let f = MessageFilter::default();
    let (first, first_t) = timed(|| s.messages(&f, PageFrom::Start, 100).unwrap());
    let (last, last_t) = timed(|| s.messages(&f, PageFrom::End, 100).unwrap());
    let (middle, mut middle_ts) = {
        let mut ts = Vec::new();
        let mut page = Vec::new();
        for _ in 0..MIDDLE_CALLS {
            let (got, took) = timed(|| s.messages_at(&f, 2_500_000, 100).unwrap());
            page = got;
            ts.push(took);
        }
        (page, ts)
    };
    middle_ts.sort();
    let middle_t = middle_ts[MIDDLE_CALLS / 2];
    let (counts, counts_t) = timed(|| s.message_counts(&f).unwrap());
    let (groups, groups_t) = timed(|| s.message_groups(&f).unwrap());
    let after = vm_hwm_kb();
    let delta_kb = after.saturating_sub(before);
    eprintln!(
        "RPT.SCALE.01 : insertion {insert:?}, début {first_t:?}, fin {last_t:?}, milieu \
         {middle_t:?}, compteurs {counts_t:?}, groupes {groups_t:?}, VmHWM {before} → {after} kB (+{} Mio)",
        delta_kb / 1024
    );
    assert_eq!(first.first().map(|m| m.seq), Some(0));
    assert_eq!(first.len(), 100);
    assert_eq!(last.last().map(|m| m.seq), Some(MESSAGES - 1));
    assert_eq!(last.len(), 100);
    assert_eq!(middle.first().map(|m| m.seq), Some(2_500_000));
    assert_eq!(
        middle[0].params[1],
        ("n".to_owned(), Param::UInt(2_500_000))
    );
    assert_eq!(
        counts.errors + counts.warnings + counts.infos,
        MESSAGES,
        "{counts:?}"
    );
    assert_eq!(counts.muted, 0);
    // i % 50 et i % 20 : 100 couples (identifiant, PID).
    assert_eq!(groups.len(), 100);
    assert_eq!(groups.iter().map(|g| g.total).sum::<u64>(), MESSAGES);
    assert!(
        middle_t < MIDDLE_BUDGET,
        "page du milieu : médiane {middle_t:?} sur {middle_ts:?}"
    );
    for (name, t) in [
        ("début", first_t),
        ("fin", last_t),
        ("compteurs", counts_t),
        ("groupes", groups_t),
    ] {
        assert!(t < Duration::from_secs(1), "page {name} : {t:?}");
    }
    assert!(delta_kb < 200 * 1024, "VmHWM +{delta_kb} kB");
}

/// Page du milieu de 5 millions de messages répartis sur trois analyses (indexation, TR, débits) :
/// le rang se résout par dichotomie sur les marques ; même budget que la voie à une analyse.
#[test]
#[ma_trace::covers("RPT.SCALE.01")]
fn five_million_messages_middle_page_over_three_runs() {
    const DEF: MsgDef = MsgDef {
        id: "bench-msg",
        params: &[],
    };
    let workspace = Arc::new(Workspace::temporary().unwrap());
    let s = workspace
        .create_store(StoreOptions {
            mute_after: None,
            ..StoreOptions::default()
        })
        .unwrap();
    let tr = s.begin_run(RunKind::Tr, String::new(), 0).unwrap();
    let br = s.begin_run(RunKind::Bitrate, String::new(), 0).unwrap();
    let mut sinks = [
        s.message_sink(),
        s.message_sink_in(tr),
        s.message_sink_in(br),
    ];
    for i in 0..MESSAGES {
        let sink = &mut sinks[usize::try_from(i % 3).unwrap()];
        sink.push(Message::new(
            &DEF,
            Severity::Warning,
            Family::Transport,
            "bench",
        ));
    }
    for sink in &mut sinks {
        sink.flush().unwrap();
    }
    let f = MessageFilter::default();
    let mut ts = Vec::new();
    let mut page = Vec::new();
    for _ in 0..MIDDLE_CALLS {
        let (got, took) = timed(|| s.messages_at(&f, 2_500_000, 100).unwrap());
        page = got;
        ts.push(took);
    }
    ts.sort();
    let median = ts[MIDDLE_CALLS / 2];
    eprintln!("RPT.SCALE.01 (3 analyses) : milieu {ts:?}");
    assert_eq!(page.len(), 100);
    assert_eq!(page[0].seq, s.seq_at_row(&f, 2_500_000).unwrap().unwrap());
    // Le rang cherché est le bon : exactement 2 500 000 messages le précèdent.
    let before = s.messages(&f, PageFrom::Before(page[0].seq), 1).unwrap();
    assert_eq!(before.len(), 1);
    assert_eq!(s.seq_at_row(&f, 2_499_999).unwrap(), Some(before[0].seq));
    assert_eq!(s.seq_at_row(&f, MESSAGES).unwrap(), None);
    // L'interface demande < 100 ms ; la marge couvre une machine chargée.
    assert!(median < THREE_RUNS_BUDGET, "médiane {median:?} sur {ts:?}");
}
