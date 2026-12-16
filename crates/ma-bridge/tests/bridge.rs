//! Le pont transporte le contrat : appels et réponses par `id`, erreurs du moteur structurées,
//! erreurs du pont, événements poussés, octets par HTTP, services d'hôte, fichiers statiques.

mod common;

use common::{Client, cfg, connect_url, get, get_raw, refused, start, token};
use futures_util::{SinkExt, StreamExt};
use ma_bridge::{
    BridgeConfig, IDLE_CLOSE, IDLE_CLOSE_REASON, IDLE_TIMEOUT, PING_EVERY, URL_PREFIX,
};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::{Error as WsError, Message};

#[tokio::test]
async fn call_round_trip_reports_ok_and_api_errors() {
    let h = start(cfg()).await;
    let mut c = Client::connect(&h.bridge).await;
    let r = c.call(1, "settings", json!({})).await;
    assert_eq!(r["id"], 1);
    assert_eq!(r["ok"]["version"], 1, "{r}");
    let r = c.call(2, "jobs", json!({ "session": 99 })).await;
    assert_eq!(r["id"], 2);
    assert!(r.get("ok").is_none(), "{r}");
    let kind = r["error"]["type"].as_str().unwrap();
    assert!(["no_session", "session_closed"].contains(&kind), "{r}");
    h.bridge.shutdown().await;
}

#[tokio::test]
async fn unknown_method_gets_a_bridge_error() {
    let h = start(cfg()).await;
    let mut c = Client::connect(&h.bridge).await;
    let r = c.call(7, "no_such_method", json!({})).await;
    assert_eq!(r["bridge_error"]["kind"], "unknown_method", "{r}");
    assert_eq!(r["id"], 7);
    let r = c
        .call(8, "frame_pixels", json!({ "session": 1, "ticket": 1 }))
        .await;
    assert_eq!(r["bridge_error"]["kind"], "bytes_method", "{r}");
    let r = c.call(9, "jobs", json!({ "session": "x" })).await;
    assert_eq!(r["bridge_error"]["kind"], "bad_request", "{r}");
    assert!(
        r["bridge_error"]["detail"]
            .as_str()
            .unwrap()
            .contains("jobs"),
        "{r}"
    );
    // Message illisible : `id` rendu s'il se relit, 0 sinon.
    c.ws.send(Message::text(r#"{"id":10,"method":"jobs"}"#))
        .await
        .unwrap();
    let r = c.reply(10).await;
    assert_eq!(r["bridge_error"]["kind"], "bad_request", "{r}");
    c.ws.send(Message::text("pas du JSON")).await.unwrap();
    let r = c.reply(0).await;
    assert_eq!(r["bridge_error"]["kind"], "bad_request", "{r}");
    c.ws.send(Message::binary(vec![1, 2, 3])).await.unwrap();
    let r = c.reply(0).await;
    assert_eq!(r["bridge_error"]["kind"], "bad_request", "{r}");
    h.bridge.shutdown().await;
}

#[tokio::test]
async fn replies_carry_their_request_id() {
    // L'ordre des réponses n'est pas imposé (appels sur `spawn_blocking`) : chaque réponse porte
    // l'`id` de son appel, quel que soit l'ordre d'arrivée.
    let h = start(cfg()).await;
    let mut c = Client::connect(&h.bridge).await;
    c.send(1, "settings", json!({})).await;
    c.send(2, "jobs", json!({ "session": 99 })).await;
    let second = c.reply(2).await;
    let first = c.reply(1).await;
    assert!(first.get("ok").is_some(), "{first}");
    assert!(second.get("error").is_some(), "{second}");
    h.bridge.shutdown().await;
}

/// Ouvre `ts_ref` du corpus généré et attend `Ready` ; rend la session et sa vidéo.
async fn open_ts_ref(c: &mut Client) -> (u64, u64) {
    let path = ma_testkit::corpus_file("ts_ref");
    let r = c
        .call(1, "open", json!({ "path": path.to_str().unwrap() }))
        .await;
    let session = r["ok"].as_u64().unwrap_or_else(|| panic!("open : {r}"));
    c.event(|e| e["type"] == "session" && e["session"] == session && e["state"] == "ready")
        .await;
    let r = c.call(2, "session", json!({})).await;
    let video = r["ok"]["file"]["video"].as_u64().unwrap();
    (session, video)
}

#[tokio::test]
async fn events_are_pushed_to_the_client() {
    let h = start(cfg()).await;
    let mut c = Client::connect(&h.bridge).await;
    let path = ma_testkit::corpus_file("ts_ref");
    let r = c
        .call(1, "open", json!({ "path": path.to_str().unwrap() }))
        .await;
    let session = r["ok"].clone();
    let e = c.event(|e| e["type"] == "session").await;
    assert_eq!(e["session"], session, "{e}");
    h.bridge.shutdown().await;
}

#[tokio::test]
async fn frame_pixels_over_http_match_the_descriptor() {
    let h = start(cfg()).await;
    let b = &h.bridge;
    let mut client = Client::connect(b).await;
    let (session, video) = open_ts_ref(&mut client).await;
    let request = json!({
        "session": session,
        "request": { "video": video, "pres_idx": 0, "out_width": 640, "out_height": 360, "region": null }
    });
    let r = client.call(3, "request_frame", request).await;
    let ticket = r["ok"]["value"]
        .as_u64()
        .unwrap_or_else(|| panic!("request_frame : {r}"));
    let frame = client
        .event(|e| e["type"] == "frame" && e["ticket"] == ticket)
        .await;
    let byte_len = frame["outcome"]["descriptor"]["byte_len"]
        .as_u64()
        .unwrap_or_else(|| panic!("image : {frame}"));

    let fetch = |path: String| get(b, &path).header("x-ma-token", token()).send();
    let r = fetch(format!("/bytes/frame_pixels/{session}/{ticket}"))
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 200);
    assert_eq!(
        r.headers()["content-type"].to_str().unwrap(),
        "application/octet-stream"
    );
    assert_eq!(r.bytes().await.unwrap().len() as u64, byte_len);
    let r = fetch(format!("/bytes/frame_pixels/{session}/999999"))
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 204);

    // Octets d'une entrée de la syntaxe, gardés par `syntax_frame` (réponse différée : attendre
    // la fin de sa tâche) ; requête hors des types du contrat : 400.
    let syntax = json!({ "session": session, "video": video, "decode_idx": 0 });
    let r = client.call(5, "syntax_frame", syntax).await;
    if r["ok"]["type"] == "deferred" {
        let job = r["ok"]["job"].clone();
        client
            .event(|e| e["type"] == "job" && e["job"]["job"] == job && e["job"]["state"] == "done")
            .await;
    } else {
        assert_eq!(r["ok"]["type"], "ready", "{r}");
    }
    let r = fetch(format!("/bytes/syntax_bytes/{session}/{video}/0"))
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 200);
    assert!(!r.bytes().await.unwrap().is_empty());
    let r = fetch(format!("/bytes/syntax_bytes/{session}/{video}/99999999999"))
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 400);
    let body: Value = r.json().await.unwrap();
    assert_eq!(body["kind"], "bad_request", "{body}");

    let r = client.call(4, "close", json!({ "session": session })).await;
    assert!(r.get("ok").is_some(), "{r}");
    let r = fetch(format!("/bytes/frame_pixels/{session}/{ticket}"))
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 409);
    let body: Value = r.json().await.unwrap();
    assert_eq!(body["type"], "session_closed", "{body}");
    h.bridge.shutdown().await;
}

#[tokio::test]
async fn host_stat_and_complete_list_the_directory() {
    let h = start(cfg()).await;
    let b = &h.bridge;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.ts"), b"0123").unwrap();
    std::fs::create_dir(dir.path().join("b")).unwrap();
    std::fs::write(dir.path().join(".hidden"), b"").unwrap();
    let root = dir.path().to_str().unwrap();
    let fetch = |path: String| get(b, &path).header("x-ma-token", token()).send();

    let r = fetch(format!("/host/complete?prefix={root}/"))
        .await
        .unwrap();
    let v: Value = r.json().await.unwrap();
    assert_eq!(
        v,
        json!({ "entries": [{ "name": "a.ts", "is_dir": false }, { "name": "b", "is_dir": true }] })
    );
    let v: Value = fetch(format!("/host/complete?prefix={root}/a"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        v,
        json!({ "entries": [{ "name": "a.ts", "is_dir": false }] })
    );
    let v: Value = fetch(format!("/host/complete?prefix={root}/.h"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        v,
        json!({ "entries": [{ "name": ".hidden", "is_dir": false }] })
    );
    let v: Value = fetch(format!("/host/complete?prefix={root}/absent/x"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v, json!({ "entries": [] }));

    let r = fetch(format!("/host/stat?path={root}/a.ts")).await.unwrap();
    assert_eq!(r.status().as_u16(), 200);
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["is_file"], true);
    assert_eq!(v["size"], 4);
    assert!(v["modified_ms"].as_u64().unwrap() > 0, "{v}");
    let v: Value = fetch(format!("/host/stat?path={root}/b"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["is_file"], false);
    let r = fetch(format!("/host/stat?path={root}/absent"))
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 404);
    // Chemins relatifs refusés (revue finale M6a R-m9) : ils dépendraient du dossier du pont.
    for path in [
        "/host/complete?prefix=a",
        "/host/complete?prefix=",
        "/host/stat?path=a.ts",
        "/host/list?dir=a",
    ] {
        let r = fetch(path.to_owned()).await.unwrap();
        assert_eq!(r.status().as_u16(), 400, "{path}");
        let v: Value = r.json().await.unwrap();
        assert_eq!(v["kind"], "bad_request", "{path}");
    }
    h.bridge.shutdown().await;
}

#[tokio::test]
async fn host_list_and_home_serve_the_folder() {
    let h = start(cfg()).await;
    let b = &h.bridge;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.ts"), b"0123").unwrap();
    std::fs::create_dir(dir.path().join("b")).unwrap();
    std::fs::write(dir.path().join(".hidden"), b"").unwrap();
    let root = dir.path().to_str().unwrap();
    let fetch = |path: String| get(b, &path).header("x-ma-token", token()).send();

    // Liste d'un dossier : entrées complètes, cachées comprises.
    let v: Value = fetch(format!("/host/list?dir={root}"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let mut expected = json!({ "entries": [], "truncated": false });
    for (name, is_dir, size) in [
        (".hidden", false, Some(0)),
        ("a.ts", false, Some(4)),
        ("b", true, None),
    ] {
        let md = std::fs::metadata(dir.path().join(name)).unwrap();
        let ms = md
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis();
        expected["entries"].as_array_mut().unwrap().push(
            json!({ "name": name, "is_dir": is_dir, "size": size, "modified_ms": u64::try_from(ms).unwrap() }),
        );
    }
    assert_eq!(v, expected);
    let r = fetch(format!("/host/list?dir={root}/absent"))
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 404);
    assert_eq!(
        r.json::<Value>().await.unwrap(),
        json!({ "kind": "missing" })
    );
    // Dossier illisible : 403 (sauté en root, où les droits ne s'appliquent pas).
    if !rustix::process::geteuid().is_root() {
        use std::os::unix::fs::PermissionsExt;
        let locked = dir.path().join("b");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        let r = fetch(format!("/host/list?dir={root}/b")).await.unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(r.status().as_u16(), 403);
        assert_eq!(
            r.json::<Value>().await.unwrap(),
            json!({ "kind": "denied" })
        );
    }
    let r = fetch("/host/home".to_owned()).await.unwrap();
    assert_eq!(r.status().as_u16(), 200);
    let v: Value = r.json().await.unwrap();
    assert!(
        std::path::Path::new(v["path"].as_str().unwrap()).is_absolute(),
        "{v}"
    );
    h.bridge.shutdown().await;
}

#[test]
fn completion_is_sorted_and_capped() {
    let dir = tempfile::tempdir().unwrap();
    for i in (0..210).rev() {
        std::fs::write(dir.path().join(format!("f{i:03}")), b"").unwrap();
    }
    let prefix = format!("{}/f", dir.path().to_str().unwrap());
    let entries = ma_bridge::complete_path(&prefix);
    assert_eq!(entries.len(), ma_bridge::MAX_ENTRIES);
    assert_eq!(entries[0].name, "f000");
    assert_eq!(entries[199].name, "f199");
    // Sans `/` : dossier courant du pont (celui du test : la crate).
    let here = ma_bridge::complete_path("Cargo.to");
    assert_eq!(here.len(), 1);
    assert_eq!(here[0].name, "Cargo.toml");
}

#[tokio::test]
async fn static_files_are_served_without_token() {
    let dist = tempfile::tempdir().unwrap();
    std::fs::write(dist.path().join("index.html"), "<!doctype html><p>app</p>").unwrap();
    std::fs::create_dir(dist.path().join("assets")).unwrap();
    std::fs::write(dist.path().join("assets/app.js"), "export {};").unwrap();
    let h = start(BridgeConfig {
        static_dir: Some(dist.path().to_owned()),
        ..cfg()
    })
    .await;
    let r = get(&h.bridge, "/").send().await.unwrap();
    assert_eq!(r.status().as_u16(), 200);
    assert_eq!(r.text().await.unwrap(), "<!doctype html><p>app</p>");
    let r = get(&h.bridge, "/assets/app.js").send().await.unwrap();
    assert_eq!(r.status().as_u16(), 200);
    assert_eq!(r.text().await.unwrap(), "export {};");
    // Hors du préfixe : rien n'est servi.
    for path in [
        "/index.html",
        "/assets/app.js",
        "/media-analyzerx/index.html",
    ] {
        let r = get_raw(&h.bridge, path).send().await.unwrap();
        assert_eq!(r.status().as_u16(), 404, "{path}");
    }
    h.bridge.shutdown().await;
    // Sans dossier statique : 404 hors des routes du pont.
    let h = start(cfg()).await;
    let r = get(&h.bridge, "/").send().await.unwrap();
    assert_eq!(r.status().as_u16(), 404);
    h.bridge.shutdown().await;
}

/// Tout vit sous `/media-analyzer/` : `/` et `/media-analyzer` y redirigent (308, requête
/// gardée) ; les routes du pont sans préfixe n'existent pas.
#[tokio::test]
async fn routes_live_under_the_url_prefix() {
    assert_eq!(URL_PREFIX, "/media-analyzer");
    let h = start(cfg()).await;
    let b = &h.bridge;
    assert!(
        b.url()
            .ends_with(&format!("/media-analyzer/?token={}", token())),
        "{}",
        b.url()
    );
    for (path, to) in [
        ("/", "/media-analyzer/"),
        ("/media-analyzer", "/media-analyzer/"),
        ("/?token=ab", "/media-analyzer/?token=ab"),
        (
            "/media-analyzer?token=ab&x=1",
            "/media-analyzer/?token=ab&x=1",
        ),
    ] {
        let r = get_raw(b, path).send().await.unwrap();
        assert_eq!(r.status().as_u16(), 308, "{path}");
        assert_eq!(r.headers()["location"].to_str().unwrap(), to, "{path}");
    }
    // Sans préfixe : 404, jeton valide ou non.
    for path in [
        "/ws?token=x",
        "/host/stat?path=/",
        "/bytes/frame_pixels/1/1",
    ] {
        let r = get_raw(b, path)
            .header("x-ma-token", token())
            .send()
            .await
            .unwrap();
        assert_eq!(r.status().as_u16(), 404, "{path}");
    }
    let bare = format!("ws://{}/ws?token={}", b.addr(), token());
    assert_eq!(
        refused(connect_url(&bare, &[]).await.map(|(ws, _)| ws)),
        404
    );
    // Sous le préfixe : comme avant.
    let r = get(b, "/host/stat?path=/")
        .header("x-ma-token", token())
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 200);
    let r = get(b, "/bytes/frame_pixels/1/1")
        .header("x-ma-token", token())
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 409);
    let mut c = Client::connect(b).await;
    assert!(c.call(1, "settings", json!({})).await.get("ok").is_some());
    h.bridge.shutdown().await;
}

#[tokio::test]
async fn shutdown_closes_the_open_client() {
    let h = start(cfg()).await;
    let mut c = Client::connect(&h.bridge).await;
    let r = c.call(1, "settings", json!({})).await;
    assert!(r.get("ok").is_some());
    h.bridge.shutdown().await;
    loop {
        match c.ws.next().await {
            Some(Ok(Message::Close(_)) | Err(_)) | None => break,
            Some(Ok(_)) => {}
        }
    }
}

/// Décision du porteur (paquets 0.6) : un 2e client prend la main. Il est accepté (101) ; le 1er
/// reçoit une trame de fermeture 4001 `taken-over`, puis plus rien ; les événements vont au 2e.
#[tokio::test]
async fn a_second_client_takes_over_the_first() {
    use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
    let h = start(cfg()).await;
    let b = &h.bridge;
    let mut first = Client::connect(b).await;
    assert!(
        first
            .call(1, "settings", json!({}))
            .await
            .get("ok")
            .is_some()
    );

    let protocols = format!("ma-bridge, ma-token.{}", token());
    let (ws, resp) = connect_url(
        &common::ws_url(b, "/ws", ""),
        &[("sec-websocket-protocol", &protocols)],
    )
    .await
    .expect("2e client accepté");
    assert_eq!(resp.status().as_u16(), 101);
    let mut second = Client::from_ws(ws).await;

    // Le 1er : trame de fermeture 4001 `taken-over`, puis fin du flux.
    let frame = loop {
        match first.ws.next().await {
            Some(Ok(Message::Close(frame))) => break frame,
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
            other => panic!("fermeture attendue : {other:?}"),
        }
    };
    let frame = frame.expect("trame de fermeture avec code");
    assert_eq!(frame.code, CloseCode::Library(4001));
    assert_eq!(frame.reason.as_str(), "taken-over");

    // Les événements vont au 2e (`open_ts_ref` attend l'événement `session` prête).
    open_ts_ref(&mut second).await;
    // Le 1er ne reçoit plus rien.
    loop {
        match first.ws.next().await {
            None | Some(Err(_)) => break,
            Some(Ok(Message::Close(_) | Message::Ping(_) | Message::Pong(_))) => {}
            Some(Ok(other)) => panic!("rien après la prise de main : {other:?}"),
        }
    }

    // Le 1er reprend la main à son tour : le 2e est fermé de même.
    let mut again = Client::connect(b).await;
    assert!(
        again
            .call(9, "settings", json!({}))
            .await
            .get("ok")
            .is_some()
    );
    let frame = loop {
        match second.ws.next().await {
            Some(Ok(Message::Close(frame))) => break frame,
            Some(Ok(_)) => {}
            other => panic!("fermeture attendue : {other:?}"),
        }
    };
    assert_eq!(frame.expect("code").code, CloseCode::Library(4001));
    h.bridge.shutdown().await;
}

/// Prise de main sous charge, répétée : le client remplacé, qui envoie encore des appels, reçoit
/// toujours la trame 4001 `taken-over` avant la fin du flux.
#[tokio::test]
async fn a_takeover_always_delivers_the_close_frame() {
    use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
    let h = start(cfg()).await;
    let b = &h.bridge;
    let mut old = Client::connect(b).await;
    for round in 0..200 {
        let (mut sink, mut stream) = old.ws.split();
        // Appels envoyés sans relâche jusqu'à la fermeture.
        let sender = tokio::spawn(async move {
            for id in 0u64.. {
                let text = json!({ "id": id, "method": "settings", "request": {} }).to_string();
                if sink.send(Message::text(text)).await.is_err() {
                    break;
                }
                tokio::task::yield_now().await;
            }
        });
        let new = Client::connect(b).await;
        let end = loop {
            match stream.next().await {
                Some(Ok(Message::Close(frame))) => break Ok(frame),
                Some(Ok(_)) => {}
                other => break Err(format!("{other:?}")),
            }
        };
        // Fermeture propre : le pont attend la réponse du client avant de clore la connexion TCP
        // (pas de `RST`, qui peut faire perdre la trame au navigateur).
        let after = stream.next().await;
        sender.abort();
        assert!(
            after.is_none()
                || matches!(
                    after,
                    Some(Err(WsError::ConnectionClosed | WsError::AlreadyClosed))
                ),
            "tour {round} : fin brutale après la trame : {after:?}"
        );
        let frame = end.unwrap_or_else(|e| panic!("tour {round} : fermeture 4001 attendue, {e}"));
        let frame = frame.unwrap_or_else(|| panic!("tour {round} : trame sans code"));
        assert_eq!(frame.code, CloseCode::Library(4001), "tour {round}");
        assert_eq!(frame.reason.as_str(), "taken-over", "tour {round}");
        old = new;
    }
    h.bridge.shutdown().await;
}

/// Une reconnexion automatique qui présente une connexion remplacée par une prise de main est
/// fermée aussitôt avec 4001, sans salut ni prise de main ; sans identifiant précédent (ou avec
/// celui d'une connexion perdue autrement), la connexion prend la main.
#[tokio::test]
async fn a_superseded_reconnection_is_refused_and_a_fresh_one_takes_over() {
    use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
    let h = start(cfg()).await;
    let b = &h.bridge;
    let first = Client::connect(b).await;
    let replaced = first.conn.clone();
    let mut second = Client::connect(b).await;
    assert_ne!(second.conn, replaced);
    // Le 1er a perdu la main ; sa reconnexion automatique est refusée par une trame 4001.
    let mut ws = common::connect_prev(b, &replaced).await;
    let frame = loop {
        match ws.next().await {
            Some(Ok(Message::Close(frame))) => break frame,
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
            other => panic!("fermeture 4001 attendue, sans salut : {other:?}"),
        }
    };
    assert_eq!(frame.expect("code").code, CloseCode::Library(4001));
    // Le 2e garde la main.
    assert!(
        second
            .call(1, "settings", json!({}))
            .await
            .get("ok")
            .is_some()
    );

    // Connexion du 2e perdue sans prise de main (fermée par le client) : sa reconnexion
    // automatique avec son identifiant prend la main.
    let lost = second.conn.clone();
    common::close(second.ws).await;
    let mut back = Client::from_ws(common::connect_prev(b, &lost).await).await;
    assert!(
        back.call(1, "settings", json!({}))
            .await
            .get("ok")
            .is_some()
    );

    // Sans identifiant (« Reprendre ici », page neuve) : prise de main, même pour le 1er.
    let mut fresh = Client::connect(b).await;
    assert!(
        fresh
            .call(1, "settings", json!({}))
            .await
            .get("ok")
            .is_some()
    );
    let frame = loop {
        match back.ws.next().await {
            Some(Ok(Message::Close(frame))) => break frame,
            Some(Ok(_)) => {}
            other => panic!("fermeture 4001 attendue : {other:?}"),
        }
    };
    assert_eq!(frame.expect("code").code, CloseCode::Library(4001));
    drop(first);
    h.bridge.shutdown().await;
}

/// Attend la trame de fermeture 4001 sur `ws`, sans salut ni autre message texte avant.
async fn refused_with_4001(ws: &mut common::Ws) {
    use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
    let frame = loop {
        match ws.next().await {
            Some(Ok(Message::Close(frame))) => break frame,
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
            other => panic!("fermeture 4001 attendue, sans salut : {other:?}"),
        }
    };
    assert_eq!(frame.expect("code").code, CloseCode::Library(4001));
}

/// Une reconnexion automatique ne prend le créneau que s'il est libre ou tenu par sa propre
/// connexion précédente : un identifiant inconnu (pont relancé entre-temps) ne prend jamais la
/// main à un autre onglet vivant.
#[tokio::test]
async fn an_automatic_reconnection_never_takes_over_another_live_client() {
    let h = start(cfg()).await;
    let b = &h.bridge;
    // Créneau tenu par X : identifiant inconnu (d'un autre lancement) refusé, X reste servi.
    let mut x = Client::connect(b).await;
    let mut ws = common::connect_prev(b, "0123456789abcdef-1").await;
    refused_with_4001(&mut ws).await;
    assert!(x.call(1, "settings", json!({})).await.get("ok").is_some());

    // Identifiant de la connexion qui tient le créneau (sa socket morte, pas encore vue par le
    // pont) : acceptée, elle reprend le créneau.
    let mut again = Client::from_ws(common::connect_prev(b, &x.conn).await).await;
    assert!(
        again
            .call(1, "settings", json!({}))
            .await
            .get("ok")
            .is_some()
    );
    common::close(again.ws).await;
    drop(x);

    // Créneau libre (pont relancé, aucun autre onglet) : identifiant inconnu accepté.
    let mut alone = Client::from_ws(common::connect_prev(b, "0123456789abcdef-2").await).await;
    assert!(
        alone
            .call(1, "settings", json!({}))
            .await
            .get("ok")
            .is_some()
    );
    h.bridge.shutdown().await;
}

/// Au-delà de `SUPERSEDED_KEEP` (256) prises de main, les plus anciens identifiants remplacés sont
/// oubliés : ils tombent sous la règle de l'identifiant inconnu, refusé tant qu'un autre client
/// tient le créneau.
#[tokio::test]
async fn a_forgotten_superseded_id_is_still_refused_while_another_client_holds_the_slot() {
    let h = start(cfg()).await;
    let b = &h.bridge;
    let first = Client::connect(b).await;
    let oldest = first.conn.clone();
    let mut holder = first;
    for _ in 0..300 {
        holder = Client::connect(b).await;
    }
    let mut ws = common::connect_prev(b, &oldest).await;
    refused_with_4001(&mut ws).await;
    assert!(
        holder
            .call(1, "settings", json!({}))
            .await
            .get("ok")
            .is_some()
    );
    h.bridge.shutdown().await;
}

/// Reports M6a et paquets 0.6 : maintien de la connexion. Le pont envoie un Ping toutes les
/// [`PING_EVERY`] ; un client qui répond (Pong automatique d'un navigateur) reste servi ; un
/// client muet pendant [`IDLE_TIMEOUT`] reçoit une trame de fermeture [`IDLE_CLOSE`] (1001). Temps
/// simulé : aucune attente réelle.
#[tokio::test(start_paused = true)]
async fn ws_ping_is_answered_and_idle_client_closed() {
    use tokio::time::{Instant, sleep, sleep_until};
    use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
    assert_eq!(PING_EVERY, std::time::Duration::from_secs(20));
    assert_eq!(IDLE_TIMEOUT, std::time::Duration::from_secs(60));
    assert_eq!(IDLE_CLOSE, 1001);
    let h = start(cfg()).await;
    let b = &h.bridge;

    // Client qui lit : chaque Ping reçoit son Pong (tungstenite répond en lisant, comme un
    // navigateur) ; la connexion vit bien au-delà de `IDLE_TIMEOUT`.
    let mut c = Client::connect(b).await;
    let end = Instant::now() + IDLE_TIMEOUT * 5;
    let mut pings = 0;
    loop {
        tokio::select! {
            () = sleep_until(end) => break,
            msg = c.ws.next() => match msg {
                Some(Ok(Message::Ping(_))) => pings += 1,
                other => panic!("Ping attendu : {other:?}"),
            },
        }
    }
    assert!(pings >= 14, "{pings} Ping en 300 s");
    let r = c.call(1, "settings", json!({})).await;
    assert!(r.get("ok").is_some(), "{r}");
    common::close(c.ws).await;

    // Client muet (ne lit rien, donc ne répond à rien) : fermé 1001 après `IDLE_TIMEOUT`, après
    // deux Ping (20 s, 40 s). Lu sous tungstenite, octet par octet : lire une trame Ping avec lui
    // y répondrait (Pong), sur une connexion déjà fermée.
    let mut c = Client::connect(b).await;
    sleep(IDLE_TIMEOUT + PING_EVERY / 2).await;
    let tokio_tungstenite::MaybeTlsStream::Plain(tcp) = c.ws.get_mut() else {
        panic!("connexion TCP simple attendue");
    };
    let mut raw = Vec::new();
    tokio::io::AsyncReadExt::read_to_end(tcp, &mut raw)
        .await
        .expect("lecture jusqu'à la fin");
    // Trames du serveur, non masquées : Ping vide (0x89 0x00) deux fois, puis fermeture (0x88)
    // portant le code 1001 et la raison.
    let mut want = vec![0x89, 0x00, 0x89, 0x00, 0x88];
    want.push(u8::try_from(2 + IDLE_CLOSE_REASON.len()).unwrap());
    want.extend_from_slice(&IDLE_CLOSE.to_be_bytes());
    want.extend_from_slice(IDLE_CLOSE_REASON.as_bytes());
    assert_eq!(raw, want);
    assert_eq!(CloseCode::from(IDLE_CLOSE), CloseCode::Away);
    // Le créneau est libre : un nouveau client est servi.
    let mut c = Client::connect(b).await;
    assert!(c.call(2, "settings", json!({})).await.get("ok").is_some());
    common::close(c.ws).await;
    h.bridge.shutdown().await;
}

/// Revue de la Tâche 9 de M6b : le silence se mesure depuis la dernière trame du client, pas
/// seulement aux tics de Ping. Dernière trame 5 s après le salut : la fin du silence (65 s) tombe
/// entre les Ping de 60 et 80 s ; la trame de fermeture arrive `IDLE_TIMEOUT` après elle, à 1 s
/// près (et non au tic suivant, 75 s après). Temps simulé.
#[tokio::test(start_paused = true)]
async fn idle_close_comes_idle_timeout_after_the_last_frame() {
    use tokio::io::AsyncReadExt as _;
    use tokio::time::{Instant, sleep};
    let h = start(cfg()).await;
    let mut c = Client::connect(&h.bridge).await;
    sleep(std::time::Duration::from_secs(5)).await;
    let before = Instant::now();
    assert!(c.call(1, "settings", json!({})).await.get("ok").is_some());
    let after = Instant::now();
    // Client muet ensuite : trames du serveur lues octet par octet (sans répondre aux Ping).
    let tokio_tungstenite::MaybeTlsStream::Plain(tcp) = c.ws.get_mut() else {
        panic!("connexion TCP simple attendue");
    };
    let mut raw = Vec::new();
    let mut buf = [0u8; 256];
    let closed_at = loop {
        let n = tcp.read(&mut buf).await.expect("lecture");
        assert!(n > 0, "connexion close sans trame de fermeture : {raw:?}");
        raw.extend_from_slice(&buf[..n]);
        // Ping vides (0x89 0x00) jusqu'à la trame de fermeture (0x88).
        let mut rest = raw.as_slice();
        while let [0x89, 0x00, tail @ ..] = rest {
            rest = tail;
        }
        if rest.first() == Some(&0x88) {
            break Instant::now();
        }
    };
    let idle = idle_window(before, after, closed_at);
    assert!(
        idle,
        "fermeture {:?} après la dernière trame",
        closed_at - before
    );
    h.bridge.shutdown().await;
}

/// La fermeture tombe dans `[IDLE_TIMEOUT, IDLE_TIMEOUT + 1 s]` après la dernière trame (reçue
/// entre `before` et `after`).
fn idle_window(
    before: tokio::time::Instant,
    after: tokio::time::Instant,
    closed_at: tokio::time::Instant,
) -> bool {
    closed_at >= before + IDLE_TIMEOUT
        && closed_at <= after + IDLE_TIMEOUT + std::time::Duration::from_secs(1)
}

/// Revue des paquets 0.6 : `/media-analyzer//x` donnait un reste `//x`. `http::Uri` le lit comme
/// un chemin (jamais comme une autorité : c'est déjà le chemin d'une requête) ; les barres en
/// tête sont ramenées à une, et les barres encodées (`%2F`) ne remontent pas non plus : rien
/// n'est servi hors de `dist`.
#[tokio::test]
async fn double_slash_path_serves_nothing_outside_dist() {
    let root = tempfile::tempdir().unwrap();
    let dist = root.path().join("dist");
    std::fs::create_dir(&dist).unwrap();
    std::fs::write(dist.join("index.html"), "<!doctype html><p>app</p>").unwrap();
    std::fs::write(root.path().join("secret.txt"), "secret").unwrap();
    let h = start(BridgeConfig {
        static_dir: Some(dist.clone()),
        ..cfg()
    })
    .await;
    let b = &h.bridge;
    let secret = root.path().join("secret.txt");
    let secret = secret.to_str().unwrap();
    for path in [
        format!("/media-analyzer/{secret}"),
        format!("/media-analyzer//{secret}"),
        format!("/media-analyzer///{secret}"),
        "/media-analyzer//../secret.txt".to_owned(),
        "/media-analyzer//%2e%2e/secret.txt".to_owned(),
        "/media-analyzer//etc/passwd".to_owned(),
        "/media-analyzer//secret.txt".to_owned(),
        "/media-analyzer/%2F%2Fetc/passwd".to_owned(),
        "/media-analyzer/%2F..%2Fsecret.txt".to_owned(),
    ] {
        let r = get_raw(b, &path).send().await.unwrap();
        let status = r.status().as_u16();
        let body = r.text().await.unwrap();
        assert_ne!(status, 200, "{path} : {body}");
        assert!(
            !body.contains("secret") && !body.contains("root:"),
            "{path}"
        );
    }
    // Les barres en trop ne changent pas le fichier servi.
    for path in [
        "/media-analyzer//index.html",
        "/media-analyzer///index.html",
    ] {
        let r = get_raw(b, path).send().await.unwrap();
        assert_eq!(r.status().as_u16(), 200, "{path}");
        assert_eq!(
            r.text().await.unwrap(),
            "<!doctype html><p>app</p>",
            "{path}"
        );
    }
    h.bridge.shutdown().await;
}
