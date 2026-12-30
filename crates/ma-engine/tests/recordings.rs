//! Enregistrements du mock de M6 (`contract/recordings/`, D8) : forme dans les types du contrat,
//! réponses prêtes et normalisées, fichiers du corpus généré seulement, taille bornée, et
//! fraîcheur (le scénario de `record_mock` rejoué redonne chaque fichier commité au calme, et
//! ceux de `ts_ref` et `es_h264` aussi sous charge avec des réponses différées).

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
    ExportReportRequest, ExportViewRequest, FrameDataRequest, FramesWindowRequest,
    GotoFrameRequest, JobResultRequest, JobsRequest, LifecycleRequest, NavTargetsRequest,
    OpenRequest, PcrInfoRequest, ReportCountsRequest, ReportGroupsRequest, ReportOfFrameRequest,
    ReportPageRequest, ReportTargetRequest, RequestFrameRequest, RequestThumbnailsRequest,
    SelectVideoRequest, SeqStatsRequest, SessionRequest, SetSettingsRequest, SettingsRequest,
    StartAnalysisRequest, StructureRequest, SyntaxFrameRequest, TimingPictureRequest,
    TimingSeriesRequest, TimingViewRequest, TrDashboardRequest, TrHistogramRequest,
    VideoSequencesRequest, VideoSheetRequest, WaitFrameRequest, ts,
};
use ma_engine::api::{
    BoxBytesRequest, BoxDetailRequest, BoxesRequest, ComputedSegmentsRequest, EventsRequest,
    ManifestCountsRequest, ManifestTextRequest, Mp4SummaryRequest, OpenUrlRequest, OttMarksRequest,
    SegmentAlignmentRequest, SegmentDetailRequest, SegmentsRequest, VariantsRequest,
};
use ma_engine::api::{
    BoxGotoRequest, BoxGroupsRequest, BoxMapRequest, BoxSearchRequest, FragmentTimelineRequest,
    InterleaveRequest,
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
            r.extend(record_mock::MP4_RECORDED);
            r.push(record_mock::LOST);
            r.push(record_mock::HLS);
            r.push(record_mock::DASH);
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

/// Méthodes appelées par le scénario de `record_mock`.
const SCENARIO_METHODS: [&str; 61] = [
    "set_settings",
    "open",
    "close",
    "start_analysis",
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
    "video_sequences",
    "video_sheet",
    "timing_view",
    "timing_series",
    "timing_picture",
    "alignment",
    "tr_dashboard",
    "tr_histogram",
    "bitrate_stats",
    "bitrate_series",
    "report_page",
    "report_counts",
    "report_groups",
    "export_report",
    "export_view",
    // Suite du scénario (revue finale de M5).
    "pcr_info",
    "report_target",
    "report_of_frame",
    "goto_frame",
    "select_video",
    "request_thumbnails",
    "wait_frame",
    "decode_mode",
    "lifecycle",
    "cancel_job",
    "job_result",
    // Scénario OTT (M8a).
    "open_url",
    "variants",
    "segments",
    "segment_detail",
    "events",
    "ott_marks",
    "manifest_text",
    "segment_alignment",
    // Scénario DASH (M8d).
    "computed_segments",
    "manifest_counts",
    // Scénario MP4 (M8b).
    "mp4_summary",
    "boxes",
    "box_detail",
    "box_bytes",
    // Onglet Boîtes (M8b, Tâche 17b).
    "box_map",
    "box_goto",
    "box_search",
    "box_groups",
    "interleave",
    "fragment_timeline",
];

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
        assert_eq!(keys, ["api_version", "calls", "events", "file"], "{name}");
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
                VideoSequencesRequest,
                VideoSheetRequest,
                TimingViewRequest,
                TimingSeriesRequest,
                TimingPictureRequest,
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
                ExportReportRequest,
                ExportViewRequest,
                OpenUrlRequest,
                SegmentsRequest,
                SegmentDetailRequest,
                EventsRequest,
                OttMarksRequest,
                ManifestTextRequest,
                ManifestCountsRequest,
                VariantsRequest,
                SegmentAlignmentRequest,
                ComputedSegmentsRequest,
                Mp4SummaryRequest,
                BoxesRequest,
                BoxDetailRequest,
                BoxBytesRequest,
                BoxMapRequest,
                BoxGotoRequest,
                BoxSearchRequest,
                BoxGroupsRequest,
                InterleaveRequest,
                FragmentTimelineRequest,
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
    let expected: BTreeSet<String> = SCENARIO_METHODS.map(str::to_owned).into();
    assert_eq!(called, expected);
}

/// Le lancement à la demande a son exemple : `AnalysisAvailable` dans l'enregistrement de
/// `ON_DEMAND`, et dans celui de `DASH`, dont le contrôle vidéo attend parce que le média est distant,
/// ce que dit son `wait` ; dans eux seuls (`Always` ne l'émet pas sur les autres).
#[test]
fn analysis_available_is_recorded_on_demand_only() {
    for (name, text) in recordings() {
        let doc = parse(&text);
        let available = doc["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["type"] == "analysis_available")
            .count();
        let remote = name == record_mock::DASH;
        let expected = usize::from(name == record_mock::ON_DEMAND || remote);
        assert_eq!(available, expected, "{name}");
        assert_eq!(text.contains("\"remote_media\""), remote, "{name}");
    }
}

/// Les derniers états des clés fusionnées et le journal ont leur exemple dans chaque
/// enregistrement : compteurs du rapport, mode de décodage, cycle de vie ; génération de la
/// structure dans ceux d'un TS.
#[test]
fn merged_and_lifecycle_events_are_recorded() {
    for (name, text) in recordings() {
        let doc = parse(&text);
        let types: BTreeSet<&str> = doc["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|e| e["type"].as_str())
            .collect();
        let mut expected = vec!["report_counts", "decode_mode", "lifecycle"];
        if name != record_mock::ON_DEMAND {
            expected.push("structure_changed");
        }
        for t in expected {
            assert!(types.contains(t), "{name} : aucun événement {t}");
        }
    }
}

/// Les numéros de `ids` apparaissent dans l'ordre 1, 2, 3… sans trou ; rend combien.
fn in_order(name: &str, what: &str, ids: &[&Value]) -> usize {
    let mut seen: Vec<u64> = Vec::new();
    for id in ids.iter().filter_map(|j| j.as_u64()) {
        if !seen.contains(&id) {
            assert_eq!(id, seen.len() as u64 + 1, "{name} : {what} {id} hors ordre");
            seen.push(id);
        }
    }
    seen.len()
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

/// Réponses prêtes, sauf l'exemple de réponse différée (une `report_page` tenue par le
/// scénario, suivie du `job_result` de sa tâche) ; sessions et tâches renumérotées 1, 2, 3… sans
/// trou, dans l'ordre de première apparition (une seule session, sauf la réouverture de
/// `ON_DEMAND`).
#[test]
fn recorded_replies_are_ready_and_renumbered() {
    for (name, text) in recordings() {
        let doc = parse(&text);
        let calls = doc["calls"].as_array().unwrap();
        let deferred: Vec<usize> = calls
            .iter()
            .enumerate()
            .filter(|(_, c)| c["response"]["type"] == "deferred")
            .map(|(i, _)| i)
            .collect();
        assert_eq!(
            deferred.len(),
            1,
            "{name} : un seul exemple de réponse différée"
        );
        let (example, result) = (&calls[deferred[0]], &calls[deferred[0] + 1]);
        assert_eq!(example["method"], "report_page", "{name}");
        assert_eq!(result["method"], "job_result", "{name}");
        assert_eq!(
            result["request"]["job"], example["response"]["job"],
            "{name} : job_result d'une autre tâche"
        );
        assert_eq!(result["response"]["value"]["type"], "report_page", "{name}");
        let mut sessions = Vec::new();
        values_of(&doc, "session", &mut sessions);
        let sessions = in_order(&name, "session", &sessions);
        let expected = if name == record_mock::ON_DEMAND { 2 } else { 1 };
        assert_eq!(sessions, expected, "{name} : sessions");
        let opened: Vec<&Value> = doc["calls"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["method"] == "open" || c["method"] == "open_url")
            .map(|c| &c["response"])
            .collect();
        assert_eq!(in_order(&name, "open", &opened), expected, "{name} : open");
        let mut jobs = Vec::new();
        values_of(&doc, "job", &mut jobs);
        assert!(in_order(&name, "tâche", &jobs) > 0, "{name} : aucune tâche");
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
        // Scénario OTT : fixture HLS tirée de `ts_ref` (corpus généré), servie en local.
        if name == record_mock::HLS {
            assert_eq!(file, record_mock::HLS_FILE);
            assert!(
                !text.contains("127.0.0.1"),
                "{name} : origine du serveur gardée"
            );
            continue;
        }
        // Scénario DASH : dossier du corpus généré, servi en local.
        if name == record_mock::DASH {
            assert_eq!(file, record_mock::DASH_FILE);
            let entry = ma_testkit::manifest(&name);
            assert_eq!(entry.file, format!("{name}/{file}"));
            assert!(!entry.big);
            assert!(!text.contains("127.0.0.1"), "{name} : origine gardée");
            continue;
        }
        // Images perdues : fichier du corpus généré, amputé en mémoire.
        if name == record_mock::LOST {
            assert_eq!(file, format!("{name}.ts"));
            assert!(!ma_testkit::manifest(record_mock::LOST_BASE).big);
            continue;
        }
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
        total < 3_000_000,
        "enregistrements : {total} octets (3 Mo au plus)"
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

/// Première ligne qui diffère, avec son contexte (diagnostic d'un enregistrement périmé).
fn first_difference(committed: &str, fresh: &str) -> String {
    let (a, b): (Vec<&str>, Vec<&str>) = (committed.lines().collect(), fresh.lines().collect());
    let i = a
        .iter()
        .zip(&b)
        .position(|(x, y)| x != y)
        .unwrap_or(a.len().min(b.len()));
    let around = |v: &[&str]| v[i.saturating_sub(12)..(i + 4).min(v.len())].join("\n");
    format!(
        "ligne {} :\n--- commité\n{}\n--- rejoué\n{}",
        i + 1,
        around(&a),
        around(&b)
    )
}

/// Le scénario rejoué redonne chaque fichier commité, au calme ; ceux de `ts_ref` et `es_h264`
/// aussi sous charge (un cœur occupé) avec les réponses bornées forcées en différé (`stall`).
/// Corpus absent : échec (`cargo xtask corpus gen`), comme tout test du corpus généré.
#[test]
fn recordings_are_fresh() {
    let committed: std::collections::HashMap<String, String> = recordings().into_iter().collect();
    for name in record_mock::RECORDED {
        let (calm, _) = record_mock::record(&ma_testkit::corpus_file(name), false);
        assert!(
            calm == committed[name],
            "{name} : enregistrement périmé : cargo xtask mock record (--check : l'écart)\n{}",
            first_difference(&committed[name], &calm)
        );
    }
    for (name, fresh) in [
        (record_mock::LOST, record_mock::record_lost()),
        (record_mock::HLS, record_mock::record_hls()),
        (record_mock::DASH, record_mock::record_dash()),
    ] {
        assert!(
            fresh == committed[name],
            "{name} : enregistrement périmé (`cargo xtask mock record`)\n{}",
            first_difference(&committed[name], &fresh)
        );
    }
    for name in record_mock::MP4_RECORDED {
        let fresh = record_mock::record_mp4(name);
        assert!(
            fresh == committed[name],
            "{name} : enregistrement périmé : cargo xtask mock record\n{}",
            first_difference(&committed[name], &fresh)
        );
    }
    // Sous charge, réponses différées : `ts_ref` (scénario principal) et `es_h264` (suite à la
    // demande : fermeture, réouverture, `start_analysis`).
    for name in ["ts_ref", record_mock::ON_DEMAND] {
        let burner = Burner::start();
        let (loaded, deferred) = record_mock::record(&ma_testkit::corpus_file(name), true);
        drop(burner);
        assert!(
            deferred > 0,
            "{name} : aucune réponse différée sous blocage de la voie"
        );
        assert!(
            loaded == committed[name],
            "{name} rejoué sous charge et en différé : autre fichier\n{}",
            first_difference(&committed[name], &loaded)
        );
    }
}
