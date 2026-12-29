//! Binaire du pont local : `ma-bridge [--port N] [--static DIR] [--dev-origin URL]`. Démarre le
//! moteur (réglages et dossier de travail de l'environnement : `XDG_CONFIG_HOME`, `MA_WORK_DIR`),
//! imprime `URL: <url>` et sert jusqu'à SIGINT ou SIGTERM.
//!
//! Feature `test-hooks` (banc Playwright seulement) : `MA_TEST_HOLD_INDEX=<taille>` retient la
//! première passe d'indexation d'un fichier de cette taille à mi-parcours, images publiées
//! (`ma_ts::test_hooks::HoldPoint::Published`), jusqu'à son annulation : une indexation en cours
//! que le test observe et annule sans dépendre du minutage. Avec `MA_TEST_HOLD_RELEASE=<fichier>`,
//! la retenue est aussi levée dès que ce fichier existe : l'indexation reprend jusqu'au bout.

use std::io::Write;
use std::process::ExitCode;
use std::sync::Arc;

use ma_engine::{Engine, EngineOptions, TestHooks};
use tokio::signal::unix::{SignalKind, signal};

#[tokio::main]
async fn main() -> ExitCode {
    // Jeton aléatoire, mode `dev` (`BridgeConfig::default`) : comportement inchangé.
    let cfg = match ma_bridge::parse_args(std::env::args().skip(1)) {
        Ok(cfg) => ma_bridge::BridgeConfig {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            ..cfg
        },
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    #[cfg(feature = "test-hooks")]
    #[allow(clippy::single_match_else)] // lint vu seulement avec la feature (dev-dépendance)
    let _hold = match std::env::var("MA_TEST_HOLD_INDEX") {
        Ok(v) => match v.parse::<u64>() {
            Ok(len) => {
                // Lu par le banc avant l'URL : un pont construit sans la feature est signalé.
                println!("HOLD: {len}");
                let hold = Arc::new(ma_ts::test_hooks::hold(
                    len,
                    ma_ts::test_hooks::HoldPoint::Published,
                ));
                // `MA_TEST_HOLD_RELEASE=<fichier>` : la retenue est levée dès que le test crée ce
                // fichier (un seul fil, qui finit à la levée ou avec le pont).
                if let Some(path) = std::env::var_os("MA_TEST_HOLD_RELEASE") {
                    let hold = Arc::clone(&hold);
                    std::thread::spawn(move || {
                        let path = std::path::PathBuf::from(path);
                        while !path.exists() {
                            std::thread::sleep(std::time::Duration::from_millis(10));
                        }
                        hold.release();
                    });
                }
                Some(hold)
            }
            Err(_) => {
                eprintln!("MA_TEST_HOLD_INDEX : taille en octets attendue ({v})");
                return ExitCode::from(2);
            }
        },
        Err(_) => None,
    };
    let opts = EngineOptions {
        config_dir: None,
        workspace: None,
        decoders: Arc::new(ma_ffmpeg::FfmpegFactory::default()),
        resolver: Arc::new(ma_open::FsResolver),
        downloads_dir: None,
        versions: ma_engine::Versions {
            app: env!("CARGO_PKG_VERSION").to_owned(),
            ffmpeg: ma_ffmpeg::version(),
        },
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
