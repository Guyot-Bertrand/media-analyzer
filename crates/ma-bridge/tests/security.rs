//! Sécurité du pont : boucle locale seulement, jeton, origine, hôte, un seul client, taille des
//! messages.

mod common;

use std::net::Ipv4Addr;

use common::{
    Client, cfg, close, connect, connect_url, get, get_raw, refused, start, token, ws_url,
};
use futures_util::{SinkExt, StreamExt};
use ma_bridge::{BridgeConfig, MAX_MESSAGE};
use tokio_tungstenite::tungstenite::Message;

#[tokio::test]
async fn listens_on_loopback_only() {
    let h = start(cfg()).await;
    let b = &h.bridge;
    assert_eq!(b.addr().ip(), Ipv4Addr::LOCALHOST);
    assert_ne!(b.addr().port(), 0);
    assert_eq!(b.token(), token());
    assert_eq!(
        b.url(),
        format!(
            "http://127.0.0.1:{}/media-analyzer/?token={}",
            b.addr().port(),
            token()
        )
    );
    h.bridge.shutdown().await;
}

#[tokio::test]
async fn token_is_drawn_at_start_when_not_given() {
    let h = start(BridgeConfig::default()).await;
    let b = &h.bridge;
    assert_eq!(b.token().len(), 64);
    assert!(b.token().bytes().all(|c| c.is_ascii_hexdigit()));
    assert_ne!(b.token(), token());
    assert_eq!(refused(connect(b, &token(), &[]).await), 401);
    let ws = connect(b, b.token(), &[]).await.unwrap();
    close(ws).await;
    h.bridge.shutdown().await;
}

/// Revue finale M6a C-m8 : le navigateur passe le jeton en sous-protocole (hors de l'URL) ; le
/// pont retient `ma-bridge` et refuse un jeton faux.
#[tokio::test]
async fn token_travels_as_a_websocket_subprotocol() {
    let h = start(cfg()).await;
    let b = &h.bridge;
    let url = ws_url(b, "/ws", "");
    let good = format!("ma-bridge, ma-token.{}", token());
    let (ws, resp) = connect_url(&url, &[("sec-websocket-protocol", good.as_str())])
        .await
        .unwrap();
    assert_eq!(
        resp.headers()
            .get("sec-websocket-protocol")
            .and_then(|v| v.to_str().ok()),
        Some("ma-bridge")
    );
    close(ws).await;
    let bad = "ma-bridge, ma-token.faux";
    let r = connect_url(&url, &[("sec-websocket-protocol", bad)])
        .await
        .map(|(ws, _)| ws);
    assert_eq!(refused(r), 401);
    h.bridge.shutdown().await;
}

#[tokio::test]
async fn refuses_missing_or_wrong_token() {
    let h = start(cfg()).await;
    let b = &h.bridge;
    let url = |q: &str| ws_url(b, "/ws", q);
    for q in ["", "?token=", "?token=nope"] {
        let r = tokio_tungstenite::connect_async(url(q))
            .await
            .map(|(ws, _)| ws);
        assert_eq!(refused(r), 401, "{q}");
    }
    assert_eq!(refused(connect(b, &"u".repeat(64), &[]).await), 401);
    for path in [
        "/bytes/frame_pixels/1/1",
        "/bytes/syntax_bytes/1/256/0",
        "/host/stat?path=/",
        "/host/complete?prefix=/",
        "/host/list?dir=/",
        "/host/home",
    ] {
        let r = get(b, path).send().await.unwrap();
        assert_eq!(r.status().as_u16(), 401, "{path} sans jeton");
        let r = get(b, path)
            .header("x-ma-token", "faux")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status().as_u16(), 401, "{path} jeton faux");
    }
    let r = get(b, "/host/stat?path=/")
        .header("x-ma-token", token())
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 200);
    h.bridge.shutdown().await;
}

#[tokio::test]
async fn refuses_foreign_origin() {
    let h = start(cfg()).await;
    let b = &h.bridge;
    let before = serde_json::to_value(h.engine.session()).unwrap();
    let evil = [("origin", "http://evil.example")];
    assert_eq!(refused(connect(b, &token(), &evil).await), 403);
    // Même requête d'octets, même jeton : avec l'origine du pont, le moteur répond (409, pas de
    // session) ; avec une origine étrangère, le pont refuse avant tout appel (403, corps vide).
    let own = format!("http://127.0.0.1:{}", b.addr().port());
    let bytes = |origin: String| {
        get(b, "/bytes/frame_pixels/1/1")
            .header("x-ma-token", token())
            .header("origin", origin)
            .send()
    };
    let r = bytes(own.clone()).await.unwrap();
    assert_eq!(r.status().as_u16(), 409);
    assert_eq!(r.text().await.unwrap(), r#"{"type":"no_session"}"#);
    let r = bytes("http://evil.example".into()).await.unwrap();
    assert_eq!(r.status().as_u16(), 403);
    assert!(r.bytes().await.unwrap().is_empty());
    let stat = |origin: &str| {
        get(b, "/host/stat?path=/")
            .header("x-ma-token", token())
            .header("origin", origin)
            .send()
    };
    let r = stat(&own).await.unwrap();
    assert_eq!(r.status().as_u16(), 200);
    let r = stat("http://evil.example").await.unwrap();
    assert_eq!(r.status().as_u16(), 403);
    assert!(r.bytes().await.unwrap().is_empty());
    assert_eq!(serde_json::to_value(h.engine.session()).unwrap(), before);
    // L'origine du pont est acceptée sur le WebSocket.
    let ws = connect(b, &token(), &[("origin", own.as_str())])
        .await
        .unwrap();
    close(ws).await;
    h.bridge.shutdown().await;
}

#[tokio::test]
async fn refuses_foreign_host_header() {
    let h = start(cfg()).await;
    let b = &h.bridge;
    let evil = format!("evil.example:{}", b.addr().port());
    assert_eq!(
        refused(connect(b, &token(), &[("host", evil.as_str())]).await),
        403
    );
    let r = get(b, "/host/stat?path=/")
        .header("x-ma-token", token())
        .header("host", evil.as_str())
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 403);
    let localhost = format!("localhost:{}", b.addr().port());
    let r = get(b, "/").header("host", &localhost).send().await.unwrap();
    assert_eq!(r.status().as_u16(), 403);
    // Les redirections vers le préfixe sont gardées comme le reste.
    let r = get_raw(b, "/")
        .header("host", localhost)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 403);
    h.bridge.shutdown().await;
}

#[tokio::test]
async fn dev_origin_is_accepted_only_when_configured() {
    let vite = [("origin", "http://127.0.0.1:5173")];
    let h = start(cfg()).await;
    assert_eq!(refused(connect(&h.bridge, &token(), &vite).await), 403);
    h.bridge.shutdown().await;

    let h = start(BridgeConfig {
        dev_origin: Some("http://127.0.0.1:5173".into()),
        ..cfg()
    })
    .await;
    let ws = connect(&h.bridge, &token(), &vite).await.unwrap();
    close(ws).await;
    // Proxy de Vite : l'hôte reçu est celui de Vite.
    let proxied = [
        ("origin", "http://127.0.0.1:5173"),
        ("host", "127.0.0.1:5173"),
    ];
    let ws = connect(&h.bridge, &token(), &proxied).await.unwrap();
    close(ws).await;
    h.bridge.shutdown().await;

    // Origine de développement sans `http://` ni port : refusée au démarrage.
    let (engine, events, _config) = common::engine();
    let bad = ma_bridge::Bridge::start(
        engine,
        events,
        BridgeConfig {
            dev_origin: Some("127.0.0.1:5173".into()),
            ..cfg()
        },
    )
    .await;
    assert_eq!(
        bad.err().map(|e| e.kind()),
        Some(std::io::ErrorKind::InvalidInput)
    );
}

#[tokio::test]
async fn second_client_is_refused_while_the_first_is_open() {
    let h = start(cfg()).await;
    let b = &h.bridge;
    let mut first = Client::connect(b).await;
    assert_eq!(refused(connect(b, &token(), &[]).await), 409);
    // Le premier client reste servi.
    let r = first.call(1, "settings", serde_json::json!({})).await;
    assert!(r.get("ok").is_some(), "{r}");
    close(first.ws).await;
    let mut second = Client::connect(b).await;
    let r = second.call(2, "settings", serde_json::json!({})).await;
    assert!(r.get("ok").is_some(), "{r}");
    h.bridge.shutdown().await;
}

#[tokio::test]
async fn oversized_message_closes_the_connection() {
    let h = start(cfg()).await;
    let b = &h.bridge;
    let mut ws = connect(b, &token(), &[]).await.unwrap();
    let big = format!(
        r#"{{"id":1,"method":"settings","request":{{"pad":"{}"}}}}"#,
        "x".repeat(MAX_MESSAGE)
    );
    let _ = ws.send(Message::text(big)).await;
    // Aucune réponse : la connexion se ferme (trame de fermeture, erreur ou fin du flux).
    loop {
        match ws.next().await {
            Some(Ok(Message::Close(_)) | Err(_)) | None => break,
            Some(Ok(m)) => assert!(!m.is_text(), "réponse inattendue : {m:?}"),
        }
    }
    // Le pont reste joignable, et le créneau du client est libre.
    let mut again = Client::connect(b).await;
    let r = again.call(2, "settings", serde_json::json!({})).await;
    assert!(r.get("ok").is_some(), "{r}");
    h.bridge.shutdown().await;
}
