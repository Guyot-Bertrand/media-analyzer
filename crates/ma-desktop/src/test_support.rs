//! Banc des tests : moteur réel (`FFmpeg` en logiciel, réglages et espace de travail
//! temporaires) sur le corpus généré, appels par le répartiteur, comme les tests du pont.

use std::sync::Arc;
use std::time::{Duration, Instant};

use ma_core::Codec;
use ma_decode::{DecodeError, Decoder, DecoderFactory, ModePref};
use ma_engine::api::dispatch::{call_json, event_json};
use ma_engine::events::EventReceiver;
use ma_engine::{Engine, EngineOptions, TestHooks};
use serde_json::{Value, json};

/// Attente maximale d'un événement du moteur dans les tests.
pub const EVENT_WAIT: Duration = Duration::from_secs(60);

/// Fabrique `FFmpeg` forcée en logiciel (résultats identiques avec ou sans VA-API).
struct SoftwareFfmpeg(ma_ffmpeg::FfmpegFactory);

impl DecoderFactory for SoftwareFfmpeg {
    fn open(&self, codec: Codec, _pref: ModePref) -> Result<Box<dyn Decoder>, DecodeError> {
        self.0.open(codec, ModePref::SoftwareOnly)
    }
}

/// Dossiers d'un moteur de test, à garder en vie : supprimés avec cette valeur, même si un fil
/// tient encore le moteur à la fin du test.
pub struct TestDirs {
    _config: tempfile::TempDir,
    _workspace: Option<ma_store::TempWorkspace>,
}

/// Moteur neuf, son récepteur d'événements et ses dossiers (à garder en vie).
pub fn engine() -> (Arc<Engine>, EventReceiver, TestDirs) {
    let config = tempfile::tempdir().expect("dossier des réglages");
    let workspace = ma_store::TempWorkspace::new().expect("espace de travail temporaire");
    let opts = EngineOptions {
        config_dir: Some(config.path().to_owned()),
        workspace: Some(Arc::clone(&workspace)),
        decoders: Arc::new(SoftwareFfmpeg(ma_ffmpeg::FfmpegFactory::default())),
        resolver: Arc::new(ma_open::FsResolver),
        downloads_dir: None,
        versions: ma_engine::Versions::default(),
        test: TestHooks::default(),
    };
    let (engine, events) = Engine::start(opts).expect("démarrage du moteur");
    let dirs = TestDirs {
        _config: config,
        _workspace: Some(workspace),
    };
    (Arc::new(engine), events, dirs)
}

/// Premier événement (en JSON) qui vérifie `pred` ; panique après [`EVENT_WAIT`].
pub fn wait_event(events: &EventReceiver, pred: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + EVENT_WAIT;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        assert!(!left.is_zero(), "événement attendu non reçu");
        if let Some(e) = events.recv_timeout(left) {
            let v = event_json(&e);
            if pred(&v) {
                return v;
            }
        }
    }
}

/// Chemin de `ts_ref` du corpus généré.
pub fn ts_ref() -> String {
    ma_testkit::corpus_file("ts_ref")
        .to_str()
        .expect("chemin UTF-8")
        .to_owned()
}

/// Ouvre `ts_ref`, attend `ready` ; rend la session et sa vidéo.
pub fn open_ts_ref(engine: &Engine, events: &EventReceiver) -> (u64, u64) {
    let session = call_json(engine, "open", json!({ "path": ts_ref() }))
        .expect("open")
        .as_u64()
        .expect("numéro de session");
    wait_event(events, |e| {
        e["type"] == "session" && e["session"] == session && e["state"] == "ready"
    });
    let s = call_json(engine, "session", json!({})).expect("session");
    (session, s["file"]["video"].as_u64().expect("vidéo"))
}

/// Demande la première image et attend son décodage ; rend le ticket.
pub fn first_frame(engine: &Engine, events: &EventReceiver, session: u64, video: u64) -> u64 {
    let request = json!({
        "session": session,
        "request": { "video": video, "pres_idx": 0, "out_width": 320, "out_height": 180, "region": null }
    });
    let r = call_json(engine, "request_frame", request).expect("request_frame");
    let ticket = r["value"]
        .as_u64()
        .unwrap_or_else(|| panic!("ticket : {r}"));
    let frame = wait_event(events, |e| e["type"] == "frame" && e["ticket"] == ticket);
    assert!(
        frame["outcome"]["descriptor"]["byte_len"]
            .as_u64()
            .is_some(),
        "image : {frame}"
    );
    ticket
}
