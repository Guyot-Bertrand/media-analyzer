//! Services d'hôte du lancement (paquets 0.6) : `GET /host/info` (version, mode, jeton) et
//! `POST /host/quit` (« Quitter l'application », premier plan seulement), arrêt propre pendant
//! une indexation.

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{Client, cfg, engine_in, get, post, start, start_on, token};
use ma_bridge::{Auth, BridgeConfig, Mode};
use serde_json::{Value, json};

/// Attente maximale d'un signal attendu (jamais atteinte quand tout va bien).
const LIMIT: Duration = Duration::from_secs(10);

async fn info(b: &ma_bridge::Bridge, token: Option<&str>) -> Value {
    let mut req = get(b, "/host/info");
    if let Some(t) = token {
        req = req.header("x-ma-token", t);
    }
    let r = req.send().await.unwrap();
    assert_eq!(r.status().as_u16(), 200);
    r.json().await.unwrap()
}

#[tokio::test]
async fn host_info_gives_version_mode_and_whether_a_token_is_needed() {
    for (mode, name) in [(Mode::Foreground, "foreground"), (Mode::Dev, "dev")] {
        let h = start(BridgeConfig {
            mode,
            version: "0.6.0".into(),
            ..cfg()
        })
        .await;
        assert_eq!(
            info(&h.bridge, Some(&token())).await,
            json!({ "version": "0.6.0", "mode": name, "token": true })
        );
        h.bridge.shutdown().await;
    }
    let h = start(BridgeConfig {
        auth: Auth::Disabled,
        mode: Mode::Foreground,
        version: "1.2.3".into(),
        ..BridgeConfig::default()
    })
    .await;
    assert_eq!(
        info(&h.bridge, None).await,
        json!({ "version": "1.2.3", "mode": "foreground", "token": false })
    );
    h.bridge.shutdown().await;
}

#[tokio::test]
async fn quit_is_accepted_in_the_foreground_and_resolves_quit_requested() {
    let h = start(BridgeConfig {
        mode: Mode::Foreground,
        ..cfg()
    })
    .await;
    let b = &h.bridge;
    let requested = b.quit_requested();
    let r = post(b, "/host/quit")
        .header("x-ma-token", token())
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 202);
    tokio::time::timeout(LIMIT, requested)
        .await
        .expect("quit_requested résolu");
    // Demandé après coup : déjà résolu.
    tokio::time::timeout(LIMIT, b.quit_requested())
        .await
        .expect("quit_requested reste résolu");
    // `GET` n'est pas la route : 405, rien n'est demandé de plus.
    let r = get(b, "/host/quit")
        .header("x-ma-token", token())
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 405);
    h.bridge.shutdown().await;
}

#[tokio::test]
async fn quit_is_refused_outside_the_foreground() {
    for mode in [Mode::Dev] {
        let h = start(BridgeConfig { mode, ..cfg() }).await;
        let b = &h.bridge;
        let r = post(b, "/host/quit")
            .header("x-ma-token", token())
            .send()
            .await
            .unwrap();
        assert_eq!(r.status().as_u16(), 403, "{mode:?}");
        assert_eq!(r.text().await.unwrap(), r#"{"kind":"not_foreground"}"#);
        // Aucune demande d'arrêt : `quit_requested` reste en attente.
        assert!(
            tokio::time::timeout(Duration::from_millis(50), b.quit_requested())
                .await
                .is_err(),
            "{mode:?}"
        );
        h.bridge.shutdown().await;
    }
}

/// « Quitter » pendant une indexation : la demande est vue, `Bridge::shutdown` puis l'arrêt du
/// moteur rendent la main en moins de 5 s, et le dossier de travail temporaire est retiré dans ce
/// même délai.
/// L'indexation de `ts_cbr25` est retenue à mi-parcours (crochet `ma_ts::test_hooks`, images
/// publiées) : seule l'annulation par l'arrêt du moteur la libère, sans dépendre du minutage.
#[tokio::test(flavor = "multi_thread")]
async fn quit_during_indexing_stops_cleanly() {
    let path = ma_testkit::corpus_file("ts_cbr25");
    let len = std::fs::metadata(&path).unwrap().len();
    let hold = Arc::new(ma_ts::test_hooks::hold(
        len,
        ma_ts::test_hooks::HoldPoint::Published,
    ));
    // Dossier de travail ouvert comme celui du produit : à l'arrêt, le moteur doit en retirer
    // lui-même sa base et son verrou.
    let root = tempfile::tempdir().unwrap();
    let (workspace, _) = ma_store::Workspace::open(&root.path().join("work")).unwrap();
    let dir = workspace.dir().to_owned();
    let left = || -> Vec<String> {
        std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect()
    };
    let h = start_on(
        engine_in(Arc::new(workspace)),
        BridgeConfig {
            mode: Mode::Foreground,
            ..cfg()
        },
    )
    .await;
    let mut c = Client::connect(&h.bridge).await;
    let r = c
        .call(1, "open", json!({ "path": path.to_str().unwrap() }))
        .await;
    assert!(r["ok"].as_u64().is_some(), "open : {r}");
    let gate = Arc::clone(&hold);
    let reached = tokio::task::spawn_blocking(move || gate.wait_reached(LIMIT))
        .await
        .unwrap();
    assert!(reached, "indexation de ts_cbr25 retenue à mi-parcours");
    assert!(left().iter().any(|n| n.contains(".sqlite")), "{:?}", left());

    let r = post(&h.bridge, "/host/quit")
        .header("x-ma-token", token())
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 202);
    tokio::time::timeout(LIMIT, h.bridge.quit_requested())
        .await
        .expect("quit_requested résolu");

    let started = Instant::now();
    let common::Harness {
        bridge,
        engine,
        dirs: _dirs,
    } = h;
    bridge.shutdown().await;
    // Le pont arrêté ne tient plus le moteur : l'arrêter ici annule l'indexation retenue.
    let engine =
        Arc::try_unwrap(engine).unwrap_or_else(|_| panic!("le pont arrêté tient encore le moteur"));
    tokio::task::spawn_blocking(move || drop(engine))
        .await
        .unwrap();
    let stopped = started.elapsed();
    // La base peut survivre quelques millisecondes au retour de `Engine::drop` : la fermeture
    // de la session se finit sur des fils que le moteur ne joint pas (corvées de `ma-reaper`,
    // `ma-frames-stop`), qui tiennent l'espace de travail jusque-là (mesuré : 0 à 12 ms après,
    // sous la charge de la suite). Elle doit disparaître dans le même budget de 5 s.
    let budget = Duration::from_secs(5);
    while !left().is_empty() && started.elapsed() < budget {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let elapsed = started.elapsed();
    assert!(
        stopped < budget,
        "arrêt du pont et du moteur en {stopped:?}"
    );
    assert!(
        left().is_empty(),
        "fichiers restés dans {} après {elapsed:?} : {:?}",
        dir.display(),
        left()
    );
    assert!(elapsed < budget, "dossier vidé en {elapsed:?}");
    drop(c);
}
