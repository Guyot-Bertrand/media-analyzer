//! Enregistrements du mock de M6 (`contract/recordings/`, D8) : forme dans les types du contrat,
//! réponses prêtes et normalisées, fichiers du corpus généré seulement, taille bornée, et
//! fraîcheur (le scénario de `record_mock` rejoué sur `ts_ref` redonne le fichier commité, au
//! calme comme sous charge avec des réponses différées).

#[path = "../examples/record_mock.rs"]
#[allow(dead_code, reason = "exemple inclus : `main` n'y sert pas")]
mod record_mock;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ma_engine::api::{
    API_VERSION, AlignmentRequest, AnalysesRequest, ApiError, BitrateSeriesRequest,
    BitrateStatsRequest, CancelJobRequest, CloseRequest, DecodeModeRequest, EngineRequest, Event,
    FrameDataRequest, FramesWindowRequest, GotoFrameRequest, JobResultRequest, JobsRequest,
    LifecycleRequest, NavTargetsRequest, OpenRequest, PcrInfoRequest, ReportCountsRequest,
    ReportGroupsRequest, ReportOfFrameRequest, ReportPageRequest, ReportTargetRequest,
    RequestFrameRequest, RequestThumbnailsRequest, SelectVideoRequest, SeqStatsRequest,
    SessionRequest, SetSettingsRequest, SettingsRequest, StartAnalysisRequest, StructureRequest,
    SyntaxFrameRequest, TrDashboardRequest, TrHistogramRequest, WaitFrameRequest, ts,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

fn recordings_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../contract/recordings")
}

/// Enregistrements commités : (nom, texte). Dossier absent ou vide ⇒ échec explicite.
fn recordings() -> Vec<(String, String)> {
    let dir = recordings_dir();
    let mut out: Vec<(String, String)> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| {
            panic!(
                "{} illisible ({e}) : cargo xtask mock record",
                dir.display()
            )
        })
        .map(|e| e.expect("entrée du dossier").path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .map(|p| {
            let name = p.file_stem().unwrap().to_string_lossy().into_owned();
            (
                name,
                std::fs::read_to_string(&p).expect("enregistrement lisible"),
            )
        })
        .collect();
    out.sort();
    let names: Vec<&str> = out.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        {
            let mut r = record_mock::RECORDED.to_vec();
            r.sort_unstable();
            r
        },
        "enregistrements attendus : cargo xtask mock record"
    );
    out
}

fn parse(text: &str) -> Value {
    serde_json::from_str(text).expect("JSON valide")
}

/// Relit `v` dans `T` et le réécrit : même JSON.
fn same_in<T: Serialize + DeserializeOwned>(what: &str, v: &Value) {
    let typed: T = serde_json::from_value(v.clone())
        .unwrap_or_else(|e| panic!("{what} : pas dans le type du contrat : {e}\n{v}"));
    let back: Value = serde_json::from_str(&serde_json::to_string(&typed).unwrap()).unwrap();
    assert_eq!(
        record_mock::to_text(&back),
        record_mock::to_text(v),
        "{what} : réécrit autrement"
    );
}

/// Relit la requête et la réponse (ou l'erreur) d'un appel dans les types de la requête `R`.
fn check_call<R>(what: &str, call: &serde_json::Map<String, Value>)
where
    R: EngineRequest + Serialize + DeserializeOwned,
    R::Response: Serialize + DeserializeOwned,
{
    same_in::<R>(&format!("{what} (requête)"), &call["request"]);
    match (call.get("response"), call.get("error")) {
        (Some(r), None) => same_in::<R::Response>(&format!("{what} (réponse)"), r),
        (None, Some(e)) => same_in::<ApiError>(&format!("{what} (erreur)"), e),
        _ => panic!("{what} : ni réponse ni erreur, ou les deux"),
    }
}

/// Aiguille un appel enregistré vers les types de sa méthode ; `false` si la méthode est inconnue.
macro_rules! dispatch {
    ($method:expr, $what:expr, $call:expr, $($r:ty),* $(,)?) => {{
        let mut known = false;
        $(if $method == <$r as EngineRequest>::METHOD {
            check_call::<$r>($what, $call);
            known = true;
        })*
        known
    }};
}

#[test]
fn recordings_deserialize_into_contract_types() {
    // Méthodes de la table du contrat (`EngineMethods`).
    let table: BTreeSet<&str> = ts::JSON_METHODS.iter().map(|m| m.method).collect();
    let mut called = BTreeSet::new();
    for (name, text) in recordings() {
        let doc = parse(&text);
        let keys: Vec<&str> = doc
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, ["api_version", "file", "calls", "events"], "{name}");
        assert_eq!(doc["api_version"], Value::from(API_VERSION), "{name}");
        for (i, call) in doc["calls"].as_array().unwrap().iter().enumerate() {
            let call = call.as_object().unwrap();
            let method = call["method"].as_str().unwrap();
            let what = format!("{name} calls[{i}] {method}");
            assert!(
                table.contains(method),
                "{what} : méthode absente de EngineMethods"
            );
            called.insert(method.to_owned());
            let known = dispatch!(
                method,
                &what,
                call,
                OpenRequest,
                CloseRequest,
                SessionRequest,
                LifecycleRequest,
                JobsRequest,
                CancelJobRequest,
                JobResultRequest,
                SettingsRequest,
                SetSettingsRequest,
                StructureRequest,
                SelectVideoRequest,
                FramesWindowRequest,
                NavTargetsRequest,
                GotoFrameRequest,
                RequestFrameRequest,
                RequestThumbnailsRequest,
                WaitFrameRequest,
                DecodeModeRequest,
                SyntaxFrameRequest,
                FrameDataRequest,
                SeqStatsRequest,
                AlignmentRequest,
                StartAnalysisRequest,
                AnalysesRequest,
                ReportPageRequest,
                ReportCountsRequest,
                ReportGroupsRequest,
                ReportOfFrameRequest,
                ReportTargetRequest,
                TrDashboardRequest,
                TrHistogramRequest,
                PcrInfoRequest,
                BitrateStatsRequest,
                BitrateSeriesRequest,
            );
            assert!(known, "{what} : aucune requête Rust de ce nom");
        }
        for (i, event) in doc["events"].as_array().unwrap().iter().enumerate() {
            same_in::<Event>(&format!("{name} events[{i}]"), event);
        }
        // Le fichier entier est dans la forme de l'enregistreur.
        assert_eq!(record_mock::to_text(&doc), text, "{name} : mise en forme");
    }
    // Les méthodes appelées par `record_mock` : celles du scénario, toutes dans la table.
    let expected: BTreeSet<String> = [
        "set_settings",
        "open",
        "session",
        "settings",
        "jobs",
        "analyses",
        "structure",
        "frames_window",
        "nav_targets",
        "request_frame",
        "syntax_frame",
        "frame_data",
        "seq_stats",
        "alignment",
        "tr_dashboard",
        "tr_histogram",
        "bitrate_stats",
        "bitrate_series",
        "report_page",
        "report_counts",
        "report_groups",
    ]
    .map(str::to_owned)
    .into();
    assert_eq!(called, expected);
}

/// Toutes les valeurs de la clé `key` dans `v`.
fn values_of<'a>(v: &'a Value, key: &str, out: &mut Vec<&'a Value>) {
    match v {
        Value::Array(items) => items.iter().for_each(|i| values_of(i, key, out)),
        Value::Object(map) => {
            for (k, x) in map {
                if k == key {
                    out.push(x);
                }
                values_of(x, key, out);
            }
        }
        _ => {}
    }
}

#[test]
fn recorded_replies_are_ready_and_name_session_1() {
    for (name, text) in recordings() {
        let doc = parse(&text);
        for call in doc["calls"].as_array().unwrap() {
            if let Some(Value::Object(r)) = call.get("response")
                && let Some(t) = r.get("type")
            {
                assert_ne!(t, "deferred", "{name} : réponse différée enregistrée");
            }
        }
        let mut sessions = Vec::new();
        values_of(&doc, "session", &mut sessions);
        assert!(!sessions.is_empty(), "{name}");
        for s in sessions {
            assert_eq!(s, &Value::from(1), "{name} : session ≠ 1");
        }
        // Tâches renumérotées 1, 2, 3… sans trou, dans l'ordre de première apparition.
        let mut jobs = Vec::new();
        values_of(&doc, "job", &mut jobs);
        let mut seen: Vec<u64> = Vec::new();
        for j in jobs.iter().filter_map(|j| j.as_u64()) {
            if !seen.contains(&j) {
                assert_eq!(j, seen.len() as u64 + 1, "{name} : tâche {j} hors ordre");
                seen.push(j);
            }
        }
        assert!(!seen.is_empty(), "{name} : aucune tâche");
        // Aucun chemin absolu (dossiers de la machine).
        assert!(!text.contains("\"/"), "{name} : chemin absolu");
    }
}

#[test]
fn recordings_come_from_the_generated_corpus_only() {
    let public: Vec<&str> = ma_testkit::all().iter().map(|e| e.file.as_str()).collect();
    for (name, text) in recordings() {
        let doc = parse(&text);
        let file = doc["file"].as_str().unwrap();
        assert_eq!(file, ma_testkit::manifest(&name).file, "{name}");
        assert!(
            public.contains(&file),
            "{name} : {file} hors de corpus/manifest.toml"
        );
        assert!(
            !file.contains('/') && !ma_testkit::manifest(&name).big,
            "{name}"
        );
        assert!(!file.to_lowercase().ends_with(".pdf"), "{name}");
    }
}

#[test]
fn recordings_are_small() {
    let total: usize = recordings().iter().map(|(_, t)| t.len()).sum();
    assert!(
        total < 2_000_000,
        "enregistrements : {total} octets (2 Mo au plus)"
    );
}

/// Fil de fond qui occupe un cœur tant qu'il vit.
struct Burner(Arc<AtomicBool>, Option<std::thread::JoinHandle<()>>);

impl Burner {
    fn start() -> Burner {
        let stop = Arc::new(AtomicBool::new(false));
        let s = Arc::clone(&stop);
        let handle = std::thread::spawn(move || {
            let mut x = 0_u64;
            while !s.load(Ordering::Relaxed) {
                x = std::hint::black_box(x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1));
            }
        });
        Burner(stop, Some(handle))
    }
}

impl Drop for Burner {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
        if let Some(h) = self.1.take() {
            let _ = h.join();
        }
    }
}

/// Le scénario rejoué sur `ts_ref` redonne le fichier commité : une fois au calme, une fois
/// sous charge (un cœur occupé) avec les réponses bornées forcées en différé (`stall`).
#[test]
fn recording_of_the_reference_ts_is_fresh() {
    let entry = ma_testkit::manifest("ts_ref");
    let path = ma_testkit::corpus_dir().join(&entry.file);
    if !path.is_file() {
        eprintln!("corpus absent : lancer cargo xtask corpus gen (ts_ref) : test non exécuté");
        return;
    }
    let committed = std::fs::read_to_string(recordings_dir().join("ts_ref.json"))
        .expect("contract/recordings/ts_ref.json : cargo xtask mock record");
    let (calm, _) = record_mock::record(&path, false);
    assert!(
        calm == committed,
        "enregistrement périmé : cargo xtask mock record (ou --check pour l'écart)"
    );
    let burner = Burner::start();
    let (loaded, deferred) = record_mock::record(&path, true);
    drop(burner);
    assert!(
        deferred > 0,
        "aucune réponse différée sous blocage de la voie"
    );
    assert!(
        loaded == committed,
        "rejoué sous charge et en différé : autre fichier"
    );
}
