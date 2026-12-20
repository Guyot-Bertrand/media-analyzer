//! Tests de la colle Tauri sur le runtime simulé (`tauri::test`) : commandes appelées comme par
//! l'interface (`get_ipc_response`), événements écoutés côté Rust.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::time::Duration;

use ma_engine::Engine;
use ma_engine::api::dispatch::call_json;
use serde_json::{Value, json};
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{
    INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder, mock_context, noop_assets,
};
use tauri::webview::InvokeRequest;
use tauri::{App, Listener, Manager, WebviewWindow, WebviewWindowBuilder};

use crate::events::{DRAG_EVENT, DROP_EVENT, ENGINE_EVENT, OPEN_PATH_EVENT};
use crate::test_support::{EVENT_WAIT, engine, ts_ref};
use crate::{DesktopConfig, MAIN_WINDOW, events, setup};

struct Harness {
    app: App<MockRuntime>,
    window: WebviewWindow<MockRuntime>,
    engine: Arc<Engine>,
    _config: tempfile::TempDir,
}

/// Application simulée montée par `setup`, avec sa fenêtre.
fn mock_app(
    initial_path: Option<&str>,
) -> (
    App<MockRuntime>,
    WebviewWindow<MockRuntime>,
    Arc<Engine>,
    tempfile::TempDir,
) {
    let (engine, events, config) = engine();
    let cfg = DesktopConfig {
        static_dir: "/nulle-part".into(),
        initial_path: initial_path.map(Into::into),
        version: "9.9.9".into(),
    };
    let mut app = setup(mock_builder(), Arc::clone(&engine), events, cfg)
        .build(mock_context(noop_assets()))
        .expect("application simulée");
    // Le crochet `setup` (fil des événements) ne s'exécute qu'au démarrage de la boucle : une
    // itération du runtime simulé (sans effet) le déclenche.
    #[allow(deprecated)]
    app.run_iteration(|_, _| {});
    let window = WebviewWindowBuilder::new(&app, MAIN_WINDOW, tauri::WebviewUrl::default())
        .build()
        .expect("fenêtre simulée");
    (app, window, engine, config)
}

fn harness(initial_path: Option<&str>) -> Harness {
    let (app, window, engine, config) = mock_app(initial_path);
    Harness {
        app,
        window,
        engine,
        _config: config,
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        events::stop(self.app.handle());
    }
}

/// Appel de la commande `cmd` avec les arguments `args`, comme `invoke` de l'interface.
fn invoke(w: &WebviewWindow<MockRuntime>, cmd: &str, args: Value) -> Result<Value, Value> {
    get_ipc_response(
        w,
        InvokeRequest {
            cmd: cmd.into(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            url: "tauri://localhost".parse().unwrap(),
            body: InvokeBody::Json(args),
            headers: tauri::http::HeaderMap::default(),
            invoke_key: INVOKE_KEY.to_string(),
        },
    )
    .map(|b| b.deserialize::<Value>().expect("réponse JSON"))
}

/// Charges de l'événement `name`, reçues côté Rust.
fn listen(app: &App<MockRuntime>, name: &str) -> mpsc::Receiver<Value> {
    let (tx, rx) = mpsc::channel();
    app.listen_any(name, move |e| {
        let _ = tx.send(serde_json::from_str(e.payload()).expect("charge JSON"));
    });
    rx
}

#[test]
fn engine_call_returns_contract_json() {
    let h = harness(None);
    for (method, request) in [("settings", json!({})), ("session", json!({}))] {
        let expected = call_json(&h.engine, method, request.clone()).expect(method);
        let got = invoke(
            &h.window,
            "engine_call",
            json!({ "method": method, "request": request }),
        );
        assert_eq!(got, Ok(expected), "{method}");
    }
}

#[test]
fn engine_call_error_has_bridge_shape() {
    let h = harness(None);
    let call = |method: &str, request: Value| {
        invoke(
            &h.window,
            "engine_call",
            json!({ "method": method, "request": request }),
        )
        .expect_err(method)
    };
    let e = call("nope", json!({}));
    assert_eq!(e["bridge_error"]["kind"], "unknown_method", "{e}");
    assert!(e["bridge_error"]["detail"].is_string(), "{e}");
    let e = call("frame_pixels", json!({ "session": 1, "ticket": 1 }));
    assert_eq!(e["bridge_error"]["kind"], "bytes_method", "{e}");
    let e = call("open", json!({}));
    assert_eq!(e["bridge_error"]["kind"], "bad_request", "{e}");
    // Erreur de la méthode : l'`ApiError` du contrat, telle quelle.
    let e = call("close", json!({ "session": 99 }));
    assert!(e["error"]["type"].is_string(), "{e}");
    assert_eq!(e.as_object().unwrap().len(), 1, "{e}");
}

#[test]
fn events_are_relayed_as_ma_engine() {
    let h = harness(None);
    let rx = listen(&h.app, ENGINE_EVENT);
    let session = invoke(
        &h.window,
        "engine_call",
        json!({ "method": "open", "request": { "path": ts_ref() } }),
    )
    .expect("open");
    loop {
        let e = rx.recv_timeout(EVENT_WAIT).expect("événement du moteur");
        if e["type"] == "session" && e["session"] == session && e["state"] == "ready" {
            break;
        }
    }
}

#[test]
fn host_info_is_window_mode() {
    let h = harness(None);
    assert_eq!(
        invoke(&h.window, "host_info", json!({})),
        Ok(json!({ "version": "9.9.9", "mode": "window", "token": false }))
    );
}

#[test]
fn host_services_reuse_the_bridge_functions() {
    let h = harness(None);
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.ts"), b"0123").unwrap();
    std::fs::create_dir(dir.path().join("b")).unwrap();
    let root = dir.path().to_str().unwrap();
    let file = format!("{root}/a.ts");

    let stat = invoke(&h.window, "host_stat", json!({ "path": file })).unwrap();
    assert_eq!(
        (stat["is_file"].clone(), stat["size"].clone()),
        (json!(true), json!(4))
    );
    let absent = format!("{root}/absent");
    assert_eq!(
        invoke(&h.window, "host_stat", json!({ "path": absent })),
        Ok(Value::Null)
    );

    let entries = invoke(
        &h.window,
        "host_complete",
        json!({ "prefix": format!("{root}/") }),
    );
    assert_eq!(
        entries,
        Ok(json!([{ "name": "a.ts", "is_dir": false }, { "name": "b", "is_dir": true }]))
    );

    let listing = invoke(&h.window, "host_list", json!({ "dir": root })).unwrap();
    assert_eq!(listing["truncated"], false);
    assert_eq!(listing["entries"].as_array().unwrap().len(), 2);
    let e = invoke(&h.window, "host_list", json!({ "dir": absent })).unwrap_err();
    assert_eq!(e["kind"], "missing", "{e}");

    // Chemins relatifs refusés.
    for (cmd, arg) in [
        ("host_stat", "path"),
        ("host_complete", "prefix"),
        ("host_list", "dir"),
    ] {
        let e = invoke(&h.window, cmd, json!({ arg: "relatif" })).unwrap_err();
        assert_eq!(e["kind"], "bad_request", "{cmd} : {e}");
    }

    let home = invoke(&h.window, "host_home", json!({})).unwrap();
    assert_eq!(
        home.as_str(),
        std::env::var("HOME")
            .ok()
            .filter(|p| p.starts_with('/'))
            .as_deref()
    );
}

#[test]
fn host_list_of_an_unreadable_dir_is_denied() {
    let h = harness(None);
    let dir = tempfile::tempdir().unwrap();
    let locked = dir.path().join("fermé");
    std::fs::create_dir(&locked).unwrap();
    std::fs::set_permissions(&locked, std::os::unix::fs::PermissionsExt::from_mode(0o000)).unwrap();
    // root lit tout : rien à vérifier.
    if std::fs::read_dir(&locked).is_ok() {
        return;
    }
    let e = invoke(&h.window, "host_list", json!({ "dir": locked })).unwrap_err();
    assert_eq!(e["kind"], "denied", "{e}");
    std::fs::set_permissions(&locked, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
}

#[test]
fn initial_path_is_taken_once() {
    let h = harness(Some("/tmp/« dossier é »/l'essai 1.ts"));
    assert_eq!(
        invoke(&h.window, "take_initial_path", json!({})),
        Ok(json!("/tmp/« dossier é »/l'essai 1.ts"))
    );
    assert_eq!(
        invoke(&h.window, "take_initial_path", json!({})),
        Ok(Value::Null)
    );
    let h = harness(None);
    assert_eq!(
        invoke(&h.window, "take_initial_path", json!({})),
        Ok(Value::Null)
    );
}

#[test]
fn open_path_and_drops_are_emitted_to_the_window() {
    let h = harness(None);
    let opened = listen(&h.app, OPEN_PATH_EVENT);
    let dropped = listen(&h.app, DROP_EVENT);
    invoke(&h.window, "take_initial_path", json!({})).unwrap();
    events::open_path(h.app.handle(), std::path::Path::new("/a b/é.ts"));
    assert_eq!(
        opened.recv_timeout(Duration::from_secs(5)).unwrap(),
        json!({ "path": "/a b/é.ts" })
    );
    // Seul le dépôt terminé compte.
    let drop = tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Drop {
        paths: vec!["/x/1.ts".into(), "/x/2.ts".into()],
        position: tauri::PhysicalPosition::new(0.0, 0.0),
    });
    let over = tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Over {
        position: tauri::PhysicalPosition::new(0.0, 0.0),
    });
    assert_eq!(events::dropped_paths(&over), None);
    assert_eq!(
        events::dropped_paths(&tauri::WindowEvent::Focused(true)),
        None
    );
    let window = h.window.as_ref().window();
    crate::on_window_event(&window, &over);
    crate::on_window_event(&window, &drop);
    // Un seul `ma-drop` : celui du dépôt terminé.
    assert_eq!(
        dropped.recv_timeout(Duration::from_secs(5)).unwrap(),
        json!({ "paths": ["/x/1.ts", "/x/2.ts"] })
    );
    assert!(dropped.recv_timeout(Duration::from_millis(200)).is_err());
}

/// Survol d'un glisser-déposer : `ma-drag` à l'entrée (`over` vrai) et à la sortie ou au dépôt
/// (faux), rien tant que le survol se poursuit.
#[test]
fn drag_enter_and_leave_are_emitted_for_the_highlight() {
    let h = harness(None);
    let dragged = listen(&h.app, DRAG_EVENT);
    let pos = tauri::PhysicalPosition::new(0.0, 0.0);
    let window = h.window.as_ref().window();
    for event in [
        tauri::DragDropEvent::Enter {
            paths: vec!["/x/1.ts".into()],
            position: pos,
        },
        tauri::DragDropEvent::Over { position: pos },
        tauri::DragDropEvent::Leave,
        tauri::DragDropEvent::Drop {
            paths: vec![],
            position: pos,
        },
    ] {
        crate::on_window_event(&window, &tauri::WindowEvent::DragDrop(event));
    }
    for over in [true, false, false] {
        assert_eq!(
            dragged.recv_timeout(Duration::from_secs(5)).unwrap(),
            json!({ "over": over })
        );
    }
    assert!(dragged.recv_timeout(Duration::from_millis(200)).is_err());
}

/// 2e commande `media-analyzer <fichier>` : son fichier part vers la fenêtre (`ma-open-path`) ;
/// sans fichier, rien n'est émis (la fenêtre est seulement passée au premier plan).
#[test]
fn second_instance_forwards_its_file_to_the_window() {
    let h = harness(None);
    let opened = listen(&h.app, OPEN_PATH_EVENT);
    // Interface prête (elle a lu le fichier de la commande) : les fichiers reçus sont émis.
    invoke(&h.window, "take_initial_path", json!({})).unwrap();
    crate::second_instance(h.app.handle(), None);
    assert!(opened.recv_timeout(Duration::from_millis(200)).is_err());
    crate::second_instance(
        h.app.handle(),
        Some(std::path::Path::new("/« dossier é »/l'essai 1.ts")),
    );
    assert_eq!(
        opened.recv_timeout(Duration::from_secs(5)).unwrap(),
        json!({ "path": "/« dossier é »/l'essai 1.ts" })
    );
}

/// Revue de la tâche 2 : un fichier d'une 2e commande reçu avant que l'interface soit prête
/// n'est pas perdu : le dernier est rendu par `take_initial_path`, une seule fois, sans événement
/// (l'interface ne l'ouvrirait pas deux fois). Tâche 10 : il prime sur le fichier de la commande,
/// donné avant lui (le dernier demandé gagne, rien n'est écarté sans que l'utilisateur le voie).
#[test]
fn forwarded_path_before_ui_is_ready_is_taken_once() {
    let h = harness(None);
    let opened = listen(&h.app, OPEN_PATH_EVENT);
    crate::second_instance(h.app.handle(), Some(std::path::Path::new("/a/1.ts")));
    crate::second_instance(h.app.handle(), Some(std::path::Path::new("/a/2.ts")));
    assert!(opened.recv_timeout(Duration::from_millis(200)).is_err());
    assert_eq!(
        invoke(&h.window, "take_initial_path", json!({})),
        Ok(json!("/a/2.ts"))
    );
    assert_eq!(
        invoke(&h.window, "take_initial_path", json!({})),
        Ok(Value::Null)
    );

    let h = harness(Some("/cli.ts"));
    crate::second_instance(h.app.handle(), Some(std::path::Path::new("/a/3.ts")));
    assert_eq!(
        invoke(&h.window, "take_initial_path", json!({})),
        Ok(json!("/a/3.ts"))
    );
    assert_eq!(
        invoke(&h.window, "take_initial_path", json!({})),
        Ok(Value::Null)
    );
}

/// Attend, depuis un autre fil, que la boucle du runtime simulé tourne : une tâche confiée au fil
/// principal y est alors exécutée (avant, le runtime simulé l'exécute sur le fil appelant). Au plus
/// `EVENT_WAIT` ; faux au-delà.
fn wait_loop_running(handle: &tauri::AppHandle<MockRuntime>, main: std::thread::ThreadId) -> bool {
    let deadline = std::time::Instant::now() + EVENT_WAIT;
    while std::time::Instant::now() < deadline {
        let (tx, rx) = mpsc::channel();
        if handle
            .run_on_main_thread(move || {
                let _ = tx.send(std::thread::current().id());
            })
            .is_err()
        {
            return false;
        }
        // Une itération de la boucle simulée dure une seconde.
        if rx.recv_timeout(Duration::from_secs(3)) == Ok(main) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

/// Lance la boucle de `app` ; un autre fil attend qu'elle tourne ([`wait_loop_running`]), puis
/// appelle `close` et rend son résultat. Le runtime simulé retire la fenêtre sans rien dire à la
/// boucle quand la fermeture passe avant son lancement (`RuntimeContext::send_message` hors
/// boucle) : la boucle ne sortirait jamais (machine chargée, couverture). Garde : sans sortie
/// `CLOSE_GUARD` après `close`, la fenêtre est détruite et le test échoue au lieu de rester figé.
fn run_closed_from_another_thread<T: Send + 'static>(
    app: App<MockRuntime>,
    close: impl FnOnce(&tauri::AppHandle<MockRuntime>) -> T + Send + 'static,
) -> T {
    let h = app.handle().clone();
    let main = std::thread::current().id();
    let (ended, stop) = mpsc::channel::<()>();
    let closer = std::thread::spawn(move || {
        let out = wait_loop_running(&h, main).then(|| close(&h));
        let fired = stop.recv_timeout(CLOSE_GUARD).is_err();
        if fired && let Some(w) = h.get_webview_window(MAIN_WINDOW) {
            let _ = w.destroy();
        }
        (out, fired)
    });
    crate::run_app(app, Arc::new(AtomicBool::new(false)));
    let _ = ended.send(());
    let (out, fired) = closer.join().unwrap();
    assert!(!fired, "fermeture sans effet : boucle fermée par la garde");
    out.expect("boucle jamais vue en marche")
}

/// Délai de la garde de [`run_closed_from_another_thread`] (une itération de la boucle simulée
/// dure une seconde).
const CLOSE_GUARD: Duration = Duration::from_secs(20);

/// Revue de la tâche 2 : un signal d'arrêt ferme la fenêtre (même chemin que « Quitter
/// l'application ») ; sans fenêtre (boucle déjà finie), sans effet.
///
/// Tâche 17c : le fil qui ferme attend que la boucle tourne (voir
/// [`run_closed_from_another_thread`]). Une fermeture avant le lancement est le cas de
/// `a_close_requested_before_the_run_ends_it`.
#[test]
fn closing_from_another_thread_ends_the_run() {
    let (app, _window, engine, _config) = mock_app(None);
    let handle = app.handle().clone();
    run_closed_from_another_thread(app, crate::close_main);
    assert_eq!(Arc::strong_count(&engine), 1, "moteur encore tenu");
    // Fenêtre fermée : rien à faire.
    crate::close_main(&handle);
}

/// M7, Tâche 12 : une fermeture demandée avant le lancement de la boucle (signal d'arrêt reçu
/// au démarrage, avant la création de la fenêtre) n'est pas perdue : la boucle ferme la fenêtre
/// dès son lancement et sort.
#[test]
fn a_close_requested_before_the_run_ends_it() {
    let (app, _window, engine, _config) = mock_app(None);
    // Garde : sans la demande, la boucle ne sortirait jamais ; la garde la ferme après 20 s et
    // le test échoue au lieu de rester bloqué.
    let handle = app.handle().clone();
    let (ended, stop) = mpsc::channel::<()>();
    let guard = std::thread::spawn(move || {
        let fired = stop.recv_timeout(Duration::from_secs(20)).is_err();
        if fired {
            crate::close_main(&handle);
        }
        fired
    });
    crate::run_app(app, Arc::new(AtomicBool::new(true)));
    let _ = ended.send(());
    assert!(
        !guard.join().unwrap(),
        "fermeture demandée avant le lancement perdue : boucle fermée par la garde"
    );
    assert_eq!(Arc::strong_count(&engine), 1, "moteur encore tenu");
}

/// Revue de la tâche 1 : la fenêtre ne navigue que dans l'interface (`tauri://localhost`).
#[test]
fn navigation_stays_on_the_app_origin() {
    for (url, allowed) in [
        ("tauri://localhost", true),
        ("tauri://localhost/index.html?x=1#y", true),
        ("tauri://ailleurs/", false),
        ("https://example.com/", false),
        ("http://localhost/", false),
        ("http://tauri.localhost/", false),
        ("frame://localhost/frame_pixels", false),
        ("file:///etc/passwd", false),
        ("about:blank", false),
    ] {
        let url: tauri::Url = url.parse().unwrap();
        assert_eq!(crate::is_app_origin(&url), allowed, "{url}");
    }
}

#[cfg(feature = "test-hooks")]
#[test]
fn test_drop_emits_ma_drop() {
    let h = harness(None);
    let dropped = listen(&h.app, DROP_EVENT);
    assert_eq!(
        invoke(
            &h.window,
            "test_drop",
            json!({ "paths": ["/d/l'essai 1.ts", "/d/b"] })
        ),
        Ok(Value::Null)
    );
    assert_eq!(
        dropped.recv_timeout(Duration::from_secs(5)).unwrap(),
        json!({ "paths": ["/d/l'essai 1.ts", "/d/b"] })
    );
}

#[cfg(not(feature = "test-hooks"))]
#[test]
fn test_drop_exists_only_with_test_hooks() {
    let h = harness(None);
    assert!(invoke(&h.window, "test_drop", json!({ "paths": [] })).is_err());
    assert!(invoke(&h.window, "test_frame_stats", json!({ "session": 1 })).is_err());
}

#[cfg(feature = "test-hooks")]
#[test]
fn test_frame_stats_is_null_without_a_frame_service() {
    let h = harness(None);
    // Session inconnue, ou aucune image demandée : rien à relever (jamais un compteur inventé).
    assert_eq!(
        invoke(&h.window, "test_frame_stats", json!({ "session": 99 })),
        Ok(Value::Null)
    );
}

#[test]
fn quit_closes_the_window_and_ends_the_run() {
    let (app, window, _engine, _config) = mock_app(None);
    let handle = app.handle().clone();
    let quit =
        run_closed_from_another_thread(app, move |_| invoke(&window, "host_quit", json!({})));
    assert_eq!(quit, Ok(Value::Null));
    // Fil des événements arrêté par la sortie.
    let pump = handle.state::<events::Pump>();
    assert!(pump.is_stopped());
}

/// Lancement réel : l'application garde son état après la boucle (fenêtre détruite plus tard,
/// copies de l'application ailleurs) ; la sortie lâche donc le moteur elle-même, pour que son
/// arrêt (job annulé, bases supprimées) n'attende rien. Un appel après la sortie échoue.
#[test]
fn exit_releases_the_engine() {
    let (app, window, engine, _config) = mock_app(None);
    let handle = app.handle().clone();
    let w = window.clone();
    run_closed_from_another_thread(app, move |_| invoke(&w, "host_quit", json!({}))).unwrap();
    assert_eq!(Arc::strong_count(&engine), 1, "moteur encore tenu");
    let e = invoke(
        &window,
        "engine_call",
        json!({ "method": "session", "request": {} }),
    )
    .unwrap_err();
    assert_eq!(e["bridge_error"]["kind"], "other", "{e}");
    drop(handle);
}

/// Lancement réel en deux temps (`Window`) : l'état est posé sur l'application déjà construite
/// (après le greffon de l'instance unique) ; commandes et événements marchent comme avec
/// `setup`.
#[test]
fn state_attached_after_build_serves_calls_and_events() {
    let (engine, events, _config) = engine();
    let mut app = crate::base(mock_builder())
        .build(mock_context(noop_assets()))
        .expect("application simulée");
    let cfg = DesktopConfig {
        initial_path: Some("/a/b.ts".into()),
        ..DesktopConfig::default()
    };
    crate::attach(&app, Arc::clone(&engine), events, cfg);
    #[allow(deprecated)]
    app.run_iteration(|_, _| {});
    let window = WebviewWindowBuilder::new(&app, MAIN_WINDOW, tauri::WebviewUrl::default())
        .build()
        .expect("fenêtre simulée");
    let relayed = listen(&app, ENGINE_EVENT);
    assert_eq!(
        invoke(&window, "take_initial_path", json!({})),
        Ok(json!("/a/b.ts"))
    );
    invoke(
        &window,
        "engine_call",
        json!({ "method": "open", "request": { "path": ts_ref() } }),
    )
    .unwrap();
    let deadline = std::time::Instant::now() + EVENT_WAIT;
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        let e = relayed.recv_timeout(left).expect("événement relayé");
        if e["type"] == "session" && e["state"] == "ready" {
            break;
        }
    }
    events::stop(app.handle());
}

#[test]
fn stopping_without_an_event_thread_is_harmless() {
    let (engine, events, _config) = engine();
    let app = setup(mock_builder(), engine, events, DesktopConfig::default())
        .build(mock_context(noop_assets()))
        .expect("application simulée");
    // Boucle jamais démarrée : pas de fil des événements.
    events::stop(app.handle());
    assert!(app.try_state::<events::Pump>().is_none());
}

#[test]
fn context_reads_the_interface_from_disk_with_a_strict_csp() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("index.html"), b"<html></html>").unwrap();
    let ctx = crate::context(dir.path().to_owned());
    let index = ctx
        .assets
        .get(&"index.html".into())
        .expect("index.html lu sur le disque");
    assert_eq!(&*index, b"<html></html>");
    let config = ctx.config();
    assert_eq!(config.app.windows[0].label, MAIN_WINDOW);
    assert!(config.build.frontend_dist.is_none(), "rien d'embarqué");
    assert!(config.build.dev_url.is_none(), "aucune URL distante");
    let csp = config.app.security.csp.as_ref().expect("CSP").to_string();
    assert!(csp.contains("frame-ancestors 'none'"), "{csp}");
    assert!(csp.contains("frame:"), "{csp}");
    assert!(!csp.contains("unsafe-eval"), "{csp}");
    // Le constructeur réel se monte sans afficher de fenêtre.
    let (engine, events, _config) = engine();
    let _builder = crate::build(engine, events, DesktopConfig::default());
}

#[test]
fn desktop_errors_are_spelled_out() {
    use std::error::Error as _;
    let e = crate::DesktopError::Tauri(tauri::Error::AssetNotFound("x".into()));
    assert!(
        e.to_string().starts_with("ouverture de la fenêtre : "),
        "{e}"
    );
    assert!(e.source().is_some());
}

/// Variable qui fait de [`hooks_child`] le processus enfant de
/// [`test_hooks_follow_the_environment`] (l'environnement ne se modifie pas sans `unsafe`).
#[cfg(feature = "test-hooks")]
const HOOKS_CHILD: &str = "MA_DESKTOP_HOOKS_CHILD";

#[cfg(feature = "test-hooks")]
#[test]
fn hooks_child() {
    if std::env::var_os(HOOKS_CHILD).is_none() {
        return;
    }
    let h = harness(Some("/i/l'essai 1.ts"));
    assert_eq!(
        invoke(&h.window, "open_dialog", json!({})),
        Ok(json!("/choisi/« é ».ts"))
    );
    assert_eq!(
        invoke(&h.window, "take_initial_path", json!({})),
        Ok(json!("/i/l'essai 1.ts"))
    );
    invoke(
        &h.window,
        "test_drop",
        json!({ "paths": ["/d/1.ts", "/d/b"] }),
    )
    .unwrap();
    events::open_path(h.app.handle(), std::path::Path::new("/o/2.ts"));
    // Événements du moteur relayés : journalisés aussi (attendus ici avant de sortir).
    let session = invoke(
        &h.window,
        "engine_call",
        json!({ "method": "open", "request": { "path": ts_ref() } }),
    )
    .unwrap();
    let log = std::path::PathBuf::from(std::env::var_os("MA_TEST_LOG").unwrap());
    let deadline = std::time::Instant::now() + EVENT_WAIT;
    while !crate::read_test_log(&log).iter().any(|l| {
        l["event"] == "engine"
            && l["payload"]["session"] == session
            && l["payload"]["state"] == "ready"
    }) {
        assert!(
            std::time::Instant::now() < deadline,
            "session prête non journalisée"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(feature = "test-hooks")]
#[test]
fn test_hooks_follow_the_environment() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("journal.jsonl");
    assert_eq!(crate::read_test_log(&log), Vec::<Value>::new());
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["tests::hooks_child", "--exact", "--nocapture"])
        .env(HOOKS_CHILD, "1")
        .env("MA_TEST_DIALOG", "/choisi/« é ».ts")
        .env("MA_TEST_LOG", &log)
        .status()
        .expect("processus enfant");
    assert!(status.success());
    // Ligne en cours d'écriture : ignorée.
    write!(
        std::fs::OpenOptions::new().append(true).open(&log).unwrap(),
        "{{\"event\":"
    )
    .unwrap();
    let lines = crate::read_test_log(&log);
    assert!(
        lines
            .iter()
            .any(|l| l["event"] == "engine" && l["payload"]["state"] == "ready"),
        "{lines:?}"
    );
    let paths: Vec<Value> = lines
        .into_iter()
        .filter(|l| l["event"] != "engine")
        .collect();
    assert_eq!(
        paths,
        [
            json!({ "event": "files_ready" }),
            json!({ "event": "initial_path", "path": "/i/l'essai 1.ts" }),
            json!({ "event": "drop", "paths": ["/d/1.ts", "/d/b"] }),
            json!({ "event": "open_path", "path": "/o/2.ts" }),
        ]
    );
}
