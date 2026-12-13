//! Binaire du pont local : `ma-bridge [--port N] [--static DIR] [--dev-origin URL]`. Démarre le
//! moteur (réglages et dossier de travail de l'environnement : `XDG_CONFIG_HOME`, `MA_WORK_DIR`),
//! imprime `URL: <url>` et sert jusqu'à SIGINT ou SIGTERM.

use std::io::Write;
use std::process::ExitCode;
use std::sync::Arc;

use ma_engine::{Engine, EngineOptions, TestHooks};
use tokio::signal::unix::{SignalKind, signal};

#[tokio::main]
async fn main() -> ExitCode {
    let cfg = match ma_bridge::parse_args(std::env::args().skip(1)) {
        Ok(cfg) => cfg,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let opts = EngineOptions {
        config_dir: None,
        workspace: None,
        decoders: Arc::new(ma_ffmpeg::FfmpegFactory::default()),
        resolver: Arc::new(ma_open::FsResolver),
        test: TestHooks::default(),
    };
    let (engine, events) = match Engine::start(opts) {
        Ok(started) => started,
        Err(e) => {
            eprintln!("démarrage du moteur : {e:?}");
            return ExitCode::FAILURE;
        }
    };
    let bridge = match ma_bridge::Bridge::start(Arc::new(engine), events, cfg).await {
        Ok(b) => b,
        Err(e) => {
            eprintln!("démarrage du pont : {e}");
            return ExitCode::FAILURE;
        }
    };
    // Signaux installés avant l'impression de l'URL : un SIGTERM reçu dès qu'elle est lue
    // arrête le pont proprement.
    let mut term = signal(SignalKind::terminate()).expect("signal SIGTERM");
    let mut int = signal(SignalKind::interrupt()).expect("signal SIGINT");
    println!("URL: {}", bridge.url());
    let _ = std::io::stdout().flush();
    tokio::select! {
        _ = int.recv() => {}
        _ = term.recv() => {}
    }
    bridge.shutdown().await;
    ExitCode::SUCCESS
}
