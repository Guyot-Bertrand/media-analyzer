//! Sécurité du pont : boucle locale seulement, jeton, origine, hôte, taille des messages (un
//! seul client à la fois : `bridge.rs`, prise de main par un 2e client).

mod common;

use std::net::Ipv4Addr;

use common::{
    Client, cfg, close, connect, connect_url, get, get_bare, get_raw, post, refused, start, token,
    ws_url,
};
use futures_util::{SinkExt, StreamExt};
use ma_bridge::{Auth, BridgeConfig, MAX_MESSAGE, Mode};
use tokio_tungstenite::tungstenite::Message;

#[tokio::test]
async fn listens_on_loopback_only() {
    let h = start(cfg()).await;
    let b = &h.bridge;
    assert_eq!(b.addr().ip(), Ipv4Addr::LOCALHOST);
    assert_ne!(b.addr().port(), 0);
    assert_eq!(b.token(), Some(token().as_str()));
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
    assert_eq!(BridgeConfig::default().auth, Auth::Random);
    let h = start(BridgeConfig::default()).await;
    let b = &h.bridge;
    let drawn = b.token().expect("jeton tiré").to_owned();
    assert_eq!(drawn.len(), 64);
    assert!(drawn.bytes().all(|c| c.is_ascii_hexdigit()));
    assert_ne!(drawn, token());
    assert_eq!(refused(connect(b, &token(), &[]).await), 401);
    let ws = connect(b, &drawn, &[]).await.unwrap();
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
    // Revue finale (paquets 0.6) : le refus dit l'adresse à utiliser, en texte brut.
    assert_eq!(
        r.headers()["content-type"].to_str().unwrap(),
        "text/plain; charset=utf-8"
    );
    assert_eq!(
        r.text().await.unwrap(),
        format!(
            "Utiliser http://127.0.0.1:{}/media-analyzer/ (pas localhost)\n",
            b.addr().port()
        )
    );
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
async fn oversized_message_closes_the_connection() {
    let h = start(cfg()).await;
    let b = &h.bridge;
    let mut ws = connect(b, &token(), &[]).await.unwrap();
    common::hello(&mut ws).await;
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

/// Routes protégées par le jeton (hors `/ws`) : requêtes `GET` sauf `/host/quit`.
const GUARDED: [(&str, &str); 8] = [
    ("GET", "/bytes/frame_pixels/1/1"),
    ("GET", "/bytes/syntax_bytes/1/256/0"),
    ("GET", "/host/stat?path=/"),
    ("GET", "/host/complete?prefix=/"),
    ("GET", "/host/list?dir=/"),
    ("GET", "/host/home"),
    ("GET", "/host/info"),
    ("POST", "/host/quit"),
];

fn request(b: &ma_bridge::Bridge, method: &str, path: &str) -> reqwest::RequestBuilder {
    if method == "POST" {
        post(b, path)
    } else {
        get(b, path)
    }
}

/// Paquets 0.6 : jeton désactivé (binaire installé, `token = false`) : `/ws`, `/bytes/…` et
/// `/host/…` passent sans jeton, mais `Host` et `Origin` restent contrôlés partout.
#[tokio::test]
async fn disabled_auth_needs_no_token_but_still_checks_origin_and_host() {
    let h = start(BridgeConfig {
        auth: Auth::Disabled,
        ..BridgeConfig::default()
    })
    .await;
    let b = &h.bridge;
    assert_eq!(b.token(), None);
    assert_eq!(
        b.url(),
        format!("http://127.0.0.1:{}/media-analyzer/", b.addr().port())
    );
    // `/ws` sans jeton : ni paramètre, ni sous-protocole de jeton.
    let (ws, resp) = connect_url(
        &ws_url(b, "/ws", ""),
        &[("sec-websocket-protocol", "ma-bridge")],
    )
    .await
    .unwrap();
    assert_eq!(
        resp.headers()
            .get("sec-websocket-protocol")
            .and_then(|v| v.to_str().ok()),
        Some("ma-bridge")
    );
    let mut c = Client::from_ws(ws).await;
    assert!(
        c.call(1, "settings", serde_json::json!({}))
            .await
            .get("ok")
            .is_some()
    );
    close(c.ws).await;
    for (method, path) in GUARDED {
        let r = request(b, method, path).send().await.unwrap();
        let status = r.status().as_u16();
        if path == "/host/quit" {
            // Mode `dev` : la route répond elle-même (403 `not_foreground`), sans refus du jeton.
            assert_eq!(status, 403, "{path}");
            assert_eq!(r.text().await.unwrap(), r#"{"kind":"not_foreground"}"#);
        } else {
            assert!(
                ![401, 403].contains(&status),
                "{path} sans jeton : {status}"
            );
        }
    }
    let r = get(b, "/host/stat?path=/").send().await.unwrap();
    assert_eq!(r.status().as_u16(), 200);
    // Origine ou hôte étrangers : refusés, sur le WebSocket comme en HTTP.
    let evil = [("origin", "http://evil.example")];
    let r = connect_url(&ws_url(b, "/ws", ""), &evil)
        .await
        .map(|(ws, _)| ws);
    assert_eq!(refused(r), 403);
    let evil_host = format!("evil.example:{}", b.addr().port());
    let r = connect_url(&ws_url(b, "/ws", ""), &[("host", evil_host.as_str())])
        .await
        .map(|(ws, _)| ws);
    assert_eq!(refused(r), 403);
    for (method, path) in GUARDED {
        let r = request(b, method, path)
            .header("origin", "http://evil.example")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status().as_u16(), 403, "{path} origine étrangère");
        let r = request(b, method, path)
            .header("host", evil_host.as_str())
            .send()
            .await
            .unwrap();
        assert_eq!(r.status().as_u16(), 403, "{path} hôte étranger");
    }
    h.bridge.shutdown().await;
}

/// Jeton imposé (binaire installé, `token = true`) : lui seul passe.
#[tokio::test]
async fn a_fixed_token_is_the_only_one_accepted() {
    let h = start(BridgeConfig {
        auth: Auth::Fixed("abc".into()),
        mode: Mode::Serve,
        ..BridgeConfig::default()
    })
    .await;
    let b = &h.bridge;
    assert_eq!(b.token(), Some("abc"));
    assert!(
        b.url().ends_with("/media-analyzer/?token=abc"),
        "{}",
        b.url()
    );
    let ws = connect(b, "abc", &[]).await.unwrap();
    close(ws).await;
    for bad in ["", "abd", "abcd", &token()] {
        assert_eq!(refused(connect(b, bad, &[]).await), 401, "« {bad} »");
    }
    let r = connect_url(&ws_url(b, "/ws", ""), &[])
        .await
        .map(|(ws, _)| ws);
    assert_eq!(refused(r), 401);
    for (method, path) in GUARDED {
        let r = request(b, method, path).send().await.unwrap();
        assert_eq!(r.status().as_u16(), 401, "{path} sans jeton");
        let r = request(b, method, path)
            .header("x-ma-token", "abd")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status().as_u16(), 401, "{path} jeton faux");
    }
    let r = get(b, "/host/info")
        .header("x-ma-token", "abc")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 200);
    h.bridge.shutdown().await;
}

/// Revue de sécurité (paquets 0.6) S1 : sans jeton, une autre page peut charger `/host/…` ou
/// `/bytes/…` en sous-ressource (`<img>`, `<script>` : ni `Origin`, ni en-tête choisi) et en
/// déduire l'existence d'un fichier. Ces routes exigent l'en-tête `x-ma-client: 1`, que seule
/// l'interface envoie (une page d'un autre site ne peut pas le poser sans requête préalable CORS,
/// que le pont n'accepte pas).
#[tokio::test]
async fn host_and_bytes_routes_need_the_client_header() {
    let h = start(BridgeConfig {
        auth: Auth::Disabled,
        ..BridgeConfig::default()
    })
    .await;
    let b = &h.bridge;
    for path in [
        "/host/stat?path=/",
        "/host/list?dir=/",
        "/bytes/frame_pixels/1/1",
    ] {
        let r = get_bare(b, path).send().await.unwrap();
        assert_eq!(r.status().as_u16(), 403, "{path} sans x-ma-client");
        let r = get_bare(b, path)
            .header("x-ma-client", "0")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status().as_u16(), 403, "{path} x-ma-client faux");
        let r = get(b, path).send().await.unwrap();
        assert!(
            ![401, 403].contains(&r.status().as_u16()),
            "{path} avec x-ma-client : {}",
            r.status()
        );
    }
    // Le WebSocket (aucun en-tête choisi possible) reste gardé par `Origin`.
    let ws = connect_url(&ws_url(b, "/ws", ""), &[]).await.unwrap().0;
    close(ws).await;
    h.bridge.shutdown().await;
}

/// S1 : `Sec-Fetch-Site` `cross-site` ou `same-site` est refusé partout, sauf la navigation de
/// premier niveau vers l'application ou ses redirections (lien, favori).
#[tokio::test]
async fn cross_site_fetches_are_refused_except_top_level_navigation() {
    let dist = tempfile::tempdir().unwrap();
    std::fs::write(dist.path().join("index.html"), "<p>app</p>").unwrap();
    let h = start(BridgeConfig {
        static_dir: Some(dist.path().to_owned()),
        ..cfg()
    })
    .await;
    let b = &h.bridge;
    for site in ["cross-site", "same-site"] {
        for path in [
            "/host/stat?path=/",
            "/host/info",
            "/bytes/frame_pixels/1/1",
            "/",
            "/index.html",
        ] {
            let r = get(b, path)
                .header("x-ma-token", token())
                .header("sec-fetch-site", site)
                .header("sec-fetch-mode", "no-cors")
                .header("sec-fetch-dest", "image")
                .send()
                .await
                .unwrap();
            assert_eq!(r.status().as_u16(), 403, "{site} {path}");
        }
        // Une navigation vers une route du pont n'est pas une ouverture de l'application.
        let r = get(b, "/host/info")
            .header("x-ma-token", token())
            .header("sec-fetch-site", site)
            .header("sec-fetch-mode", "navigate")
            .header("sec-fetch-dest", "document")
            .send()
            .await
            .unwrap();
        assert_eq!(
            r.status().as_u16(),
            403,
            "{site} navigation vers /host/info"
        );
        let fetch_site = [
            ("sec-fetch-site", site),
            ("sec-fetch-mode", "websocket"),
            ("sec-fetch-dest", "websocket"),
        ];
        assert_eq!(
            refused(connect(b, &token(), &fetch_site).await),
            403,
            "{site} /ws"
        );
        // Lien ou favori : navigation de premier niveau vers l'application et ses redirections.
        let r = get(b, "/")
            .header("sec-fetch-site", site)
            .header("sec-fetch-mode", "navigate")
            .header("sec-fetch-dest", "document")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status().as_u16(), 200, "{site} navigation");
        let r = get_raw(b, "/?token=ab")
            .header("sec-fetch-site", site)
            .header("sec-fetch-mode", "navigate")
            .header("sec-fetch-dest", "document")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status().as_u16(), 308, "{site} redirection");
        // Navigation dans un cadre : refusée (seul le document de premier niveau passe).
        let r = get(b, "/")
            .header("sec-fetch-site", site)
            .header("sec-fetch-mode", "navigate")
            .header("sec-fetch-dest", "iframe")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status().as_u16(), 403, "{site} cadre");
    }
    // Même origine et saisie directe (`none`) : acceptées.
    for site in ["same-origin", "none"] {
        let r = get(b, "/host/info")
            .header("x-ma-token", token())
            .header("sec-fetch-site", site)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status().as_u16(), 200, "{site}");
        let ws = connect(b, &token(), &[("sec-fetch-site", site)])
            .await
            .unwrap();
        close(ws).await;
    }
    h.bridge.shutdown().await;
}

/// S1 et S2 : chaque réponse (statique, API, refus) interdit son chargement par une autre origine
/// et son affichage dans un cadre.
#[tokio::test]
async fn every_response_forbids_framing_and_cross_origin_loading() {
    let dist = tempfile::tempdir().unwrap();
    std::fs::write(dist.path().join("index.html"), "<p>app</p>").unwrap();
    let h = start(BridgeConfig {
        static_dir: Some(dist.path().to_owned()),
        ..cfg()
    })
    .await;
    let b = &h.bridge;
    let responses = [
        ("statique", get(b, "/").send().await.unwrap()),
        (
            "API",
            get(b, "/host/info")
                .header("x-ma-token", token())
                .send()
                .await
                .unwrap(),
        ),
        ("refus du jeton", get(b, "/host/info").send().await.unwrap()),
        (
            "refus du site",
            get(b, "/")
                .header("origin", "http://evil.example")
                .send()
                .await
                .unwrap(),
        ),
        ("redirection", get_raw(b, "/").send().await.unwrap()),
    ];
    for (what, r) in responses {
        let header = |name: &str| {
            r.headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned)
        };
        assert_eq!(
            header("content-security-policy").as_deref(),
            Some("frame-ancestors 'none'"),
            "{what}"
        );
        assert_eq!(header("x-frame-options").as_deref(), Some("DENY"), "{what}");
        assert_eq!(
            header("cross-origin-resource-policy").as_deref(),
            Some("same-origin"),
            "{what}"
        );
        assert_eq!(
            header("cross-origin-opener-policy").as_deref(),
            Some("same-origin"),
            "{what}"
        );
        // Revue de la Tâche 9 de M6b : le jeton de la page ne fuit jamais par `Referer`.
        assert_eq!(
            header("referrer-policy").as_deref(),
            Some("no-referrer"),
            "{what}"
        );
    }
    h.bridge.shutdown().await;
}

/// Revue finale (paquets 0.6) I1 : après une mise à jour du paquet, le navigateur ne doit pas
/// garder un `index.html` qui pointe vers des fichiers `assets/` disparus. `assets/` (noms à
/// empreinte) : gardé un an ; le reste de l'interface : revalidé ; routes du pont, redirections et
/// refus : jamais gardés.
#[tokio::test]
async fn responses_carry_a_cache_policy() {
    let dist = tempfile::tempdir().unwrap();
    std::fs::write(dist.path().join("index.html"), "<p>app</p>").unwrap();
    std::fs::write(dist.path().join("favicon.svg"), "<svg/>").unwrap();
    std::fs::create_dir(dist.path().join("assets")).unwrap();
    std::fs::write(dist.path().join("assets/index-abc123.js"), "export {};").unwrap();
    let h = start(BridgeConfig {
        static_dir: Some(dist.path().to_owned()),
        ..cfg()
    })
    .await;
    let b = &h.bridge;
    let cache = |r: &reqwest::Response| {
        r.headers()
            .get("cache-control")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
    };
    let immutable = "public, max-age=31536000, immutable";
    for (path, status, want) in [
        ("/", 200, "no-cache"),
        ("/index.html", 200, "no-cache"),
        ("/favicon.svg", 200, "no-cache"),
        ("/assets/index-abc123.js", 200, immutable),
        ("/assets/gone-000000.js", 404, "no-store"),
        ("/bytes/frame_pixels/1/1", 401, "no-store"),
        ("/host/info", 401, "no-store"),
    ] {
        let r = get(b, path).send().await.unwrap();
        assert_eq!(r.status().as_u16(), status, "{path}");
        assert_eq!(cache(&r).as_deref(), Some(want), "{path}");
    }
    for path in ["/host/info", "/host/home", "/bytes/frame_pixels/1/1"] {
        let r = get(b, path)
            .header("x-ma-token", token())
            .send()
            .await
            .unwrap();
        assert!([200, 409].contains(&r.status().as_u16()), "{path}");
        assert_eq!(cache(&r).as_deref(), Some("no-store"), "{path}");
    }
    for path in ["/", "/media-analyzer", "/?token=ab"] {
        let r = get_raw(b, path).send().await.unwrap();
        assert_eq!(r.status().as_u16(), 308, "{path}");
        assert_eq!(cache(&r).as_deref(), Some("no-store"), "{path}");
    }
    // Revalidation de `index.html` : 304, toujours `no-cache`.
    let r = get(b, "/").send().await.unwrap();
    let modified = r.headers()["last-modified"].to_str().unwrap().to_owned();
    let r = get(b, "/")
        .header("if-modified-since", modified)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 304);
    assert_eq!(cache(&r).as_deref(), Some("no-cache"));
    // Refus du site : jamais gardé.
    let r = get(b, "/")
        .header("origin", "http://evil.example")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 403);
    assert_eq!(cache(&r).as_deref(), Some("no-store"));
    h.bridge.shutdown().await;
}

/// Choix du contrôleur (M6b) : le jeton ne passe plus dans l'URL de `/ws` (journaux, historique) ;
/// seul le sous-protocole `ma-token.<jeton>` le porte. `?token=` est refusé (401), même juste et
/// même accompagné du bon sous-protocole.
#[tokio::test]
async fn token_query_parameter_is_refused() {
    let h = start(cfg()).await;
    let b = &h.bridge;
    let good = format!("ma-bridge, ma-token.{}", token());
    let with_query = ws_url(b, "/ws", &format!("?token={}", token()));
    let r = connect_url(&with_query, &[]).await.map(|(ws, _)| ws);
    assert_eq!(refused(r), 401, "jeton juste en paramètre");
    let r = connect_url(&with_query, &[("sec-websocket-protocol", good.as_str())])
        .await
        .map(|(ws, _)| ws);
    assert_eq!(refused(r), 401, "paramètre en plus du sous-protocole");
    let other = ws_url(b, "/ws", &format!("?x=1&token={}", token()));
    let r = connect_url(&other, &[]).await.map(|(ws, _)| ws);
    assert_eq!(refused(r), 401, "paramètre après un autre");
    // Le sous-protocole reste le canal du jeton.
    let (ws, resp) = connect_url(
        &ws_url(b, "/ws", ""),
        &[("sec-websocket-protocol", good.as_str())],
    )
    .await
    .expect("jeton en sous-protocole accepté");
    assert_eq!(resp.status().as_u16(), 101);
    close(ws).await;
    h.bridge.shutdown().await;
}
