//! Banc commun des tests du pont : moteur réel (`FFmpeg` en logiciel, réglages et espace de
//! travail temporaires), clients WebSocket (`tokio-tungstenite`) et HTTP (`reqwest`). Aucune
//! attente fixe : les tests attendent des messages.

#![allow(dead_code)]

use std::collections::VecDeque;
use std::sync::Arc;

use futures_util::{SinkExt, StreamExt};
use ma_bridge::{Auth, Bridge, BridgeConfig, URL_PREFIX};
use ma_core::Codec;
use ma_decode::{DecodeError, Decoder, DecoderFactory, ModePref};
use ma_engine::events::EventReceiver;
use ma_engine::{Engine, EngineOptions, TestHooks};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

pub type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Fabrique `FFmpeg` forcée en logiciel (résultats identiques avec ou sans VA-API).
struct SoftwareFfmpeg(ma_ffmpeg::FfmpegFactory);

impl DecoderFactory for SoftwareFfmpeg {
    fn open(&self, codec: Codec, _pref: ModePref) -> Result<Box<dyn Decoder>, DecodeError> {
        self.0.open(codec, ModePref::SoftwareOnly)
    }
}

/// Jeton imposé des tests.
pub fn token() -> String {
    "t".repeat(64)
}

/// Réglages des tests : jeton imposé [`token`].
pub fn cfg() -> BridgeConfig {
    BridgeConfig {
        auth: Auth::Fixed(token()),
        ..BridgeConfig::default()
    }
}

/// Dossiers d'un moteur de test, à garder en vie : supprimés avec cette valeur, même si un fil
/// tient encore le moteur à la fin du test.
pub struct TestDirs {
    _config: tempfile::TempDir,
    workspace: Option<ma_store::TempWorkspace>,
}

/// Moteur neuf (réglages et espace de travail temporaires) et son récepteur d'événements.
pub fn engine() -> (Arc<Engine>, EventReceiver, TestDirs) {
    let workspace = ma_store::TempWorkspace::new().expect("espace de travail temporaire");
    let (engine, events, mut dirs) = engine_in(Arc::clone(&workspace));
    dirs.workspace = Some(workspace);
    (engine, events, dirs)
}

/// Moteur neuf sur l'espace de travail `workspace`, que l'appelant supprime (réglages
/// temporaires).
pub fn engine_in(workspace: Arc<ma_store::Workspace>) -> (Arc<Engine>, EventReceiver, TestDirs) {
    let config = tempfile::tempdir().expect("dossier des réglages");
    let opts = EngineOptions {
        config_dir: Some(config.path().to_owned()),
        workspace: Some(workspace),
        decoders: Arc::new(SoftwareFfmpeg(ma_ffmpeg::FfmpegFactory::default())),
        resolver: Arc::new(ma_open::FsResolver),
        downloads_dir: None,
        versions: ma_engine::Versions::default(),
        test: TestHooks::default(),
    };
    let (engine, events) = Engine::start(opts).expect("démarrage du moteur");
    let dirs = TestDirs {
        _config: config,
        workspace: None,
    };
    (Arc::new(engine), events, dirs)
}

pub struct Harness {
    pub bridge: Bridge,
    pub engine: Arc<Engine>,
    pub dirs: TestDirs,
}

/// Pont neuf sur un moteur neuf.
pub async fn start(cfg: BridgeConfig) -> Harness {
    start_on(engine(), cfg).await
}

/// Pont neuf sur le moteur `engine` (voir [`engine`], [`engine_in`]).
pub async fn start_on(
    (engine, events, dirs): (Arc<Engine>, EventReceiver, TestDirs),
    cfg: BridgeConfig,
) -> Harness {
    let bridge = Bridge::start(Arc::clone(&engine), events, cfg)
        .await
        .expect("démarrage du pont");
    Harness {
        bridge,
        engine,
        dirs,
    }
}

/// Ouvre `/media-analyzer/ws` avec le jeton `token` en sous-protocole (`ma-bridge,
/// ma-token.<token>`, comme l'interface) et les en-têtes donnés (`Host` remplacé s'il y figure ;
/// un `Sec-WebSocket-Protocol` donné est complété du jeton).
pub async fn connect(b: &Bridge, token: &str, headers: &[(&str, &str)]) -> Result<Ws, WsError> {
    const PROTOCOL: &str = "sec-websocket-protocol";
    let given = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(PROTOCOL))
        .map_or("ma-bridge", |(_, v)| *v);
    let protocols = format!("{given}, ma-token.{token}");
    let mut all: Vec<(&str, &str)> = headers
        .iter()
        .copied()
        .filter(|(k, _)| !k.eq_ignore_ascii_case(PROTOCOL))
        .collect();
    all.push((PROTOCOL, &protocols));
    connect_url(&ws_url(b, "/ws", ""), &all)
        .await
        .map(|(ws, _)| ws)
}

/// URL WebSocket de `path` sous le préfixe du pont, suivie de `query` (`""` ou `?…`).
pub fn ws_url(b: &Bridge, path: &str, query: &str) -> String {
    format!("ws://{}{URL_PREFIX}{path}{query}", b.addr())
}

/// Poignée de main sur `url` avec `headers` ; rend aussi la réponse du pont.
pub async fn connect_url(
    url: &str,
    headers: &[(&str, &str)],
) -> Result<
    (
        Ws,
        tokio_tungstenite::tungstenite::handshake::client::Response,
    ),
    WsError,
> {
    let mut req = url.into_client_request().expect("URL du WebSocket");
    for (k, v) in headers {
        req.headers_mut().insert(
            tokio_tungstenite::tungstenite::http::HeaderName::from_bytes(k.as_bytes()).unwrap(),
            HeaderValue::from_str(v).unwrap(),
        );
    }
    tokio_tungstenite::connect_async(req).await
}

/// Statut HTTP d'une poignée de main refusée.
pub fn refused(r: Result<Ws, WsError>) -> u16 {
    match r {
        Err(WsError::Http(resp)) => resp.status().as_u16(),
        Err(e) => panic!("refus attendu, autre erreur : {e}"),
        Ok(_) => panic!("refus attendu, connexion acceptée"),
    }
}

/// Ferme `ws` et attend que le pont ait fermé la connexion.
pub async fn close(mut ws: Ws) {
    let _ = ws.close(None).await;
    while let Some(Ok(_)) = ws.next().await {}
}

/// Lit le salut du pont `{ hello: { conn } }` (premier message d'une connexion acceptée) ; rend
/// l'identifiant de la connexion.
pub async fn hello(ws: &mut Ws) -> String {
    loop {
        match ws
            .next()
            .await
            .expect("connexion ouverte")
            .expect("lecture")
        {
            Message::Text(t) => {
                let v: Value = serde_json::from_str(&t).expect("JSON du pont");
                return v["hello"]["conn"]
                    .as_str()
                    .unwrap_or_else(|| panic!("salut attendu en premier : {v}"))
                    .to_owned();
            }
            Message::Ping(_) | Message::Pong(_) => {}
            other => panic!("salut attendu : {other:?}"),
        }
    }
}

/// Ouvre `/ws` en présentant `prev`, identifiant de la connexion précédente (sous-protocole
/// `ma-prev.<prev>`, comme une reconnexion automatique de l'interface).
pub async fn connect_prev(b: &Bridge, prev: &str) -> Ws {
    let protocols = format!("ma-bridge, ma-prev.{prev}");
    connect(b, &token(), &[("sec-websocket-protocol", &protocols)])
        .await
        .expect("mise à niveau acceptée")
}

/// Client du protocole : appels par `id`, événements mis de côté pour [`Client::event`].
pub struct Client {
    pub ws: Ws,
    /// Identifiant de la connexion, dit par le salut du pont.
    pub conn: String,
    events: VecDeque<Value>,
    replies: VecDeque<Value>,
}

impl Client {
    pub async fn connect(b: &Bridge) -> Client {
        Client::from_ws(
            connect(b, &token(), &[])
                .await
                .expect("connexion du client"),
        )
        .await
    }

    /// Client sur `ws`, après le salut du pont (premier message, identifiant de la connexion).
    pub async fn from_ws(mut ws: Ws) -> Client {
        let conn = hello(&mut ws).await;
        Client {
            ws,
            conn,
            events: VecDeque::new(),
            replies: VecDeque::new(),
        }
    }

    pub async fn send(&mut self, id: u64, method: &str, request: Value) {
        let text = json!({ "id": id, "method": method, "request": request }).to_string();
        self.ws.send(Message::text(text)).await.expect("envoi");
    }

    /// Prochain message JSON du pont, rangé dans sa file.
    async fn pump(&mut self) {
        loop {
            match self
                .ws
                .next()
                .await
                .expect("connexion ouverte")
                .expect("lecture")
            {
                Message::Text(t) => {
                    let v: Value = serde_json::from_str(&t).expect("JSON du pont");
                    if v.get("event").is_some() {
                        self.events.push_back(v["event"].clone());
                    } else {
                        self.replies.push_back(v);
                    }
                    return;
                }
                Message::Ping(_) | Message::Pong(_) => {}
                other => panic!("message inattendu : {other:?}"),
            }
        }
    }

    /// Réponse de l'appel `id` (les autres réponses restent en file).
    pub async fn reply(&mut self, id: u64) -> Value {
        loop {
            if let Some(i) = self.replies.iter().position(|r| r["id"] == id) {
                return self.replies.remove(i).unwrap();
            }
            self.pump().await;
        }
    }

    pub async fn call(&mut self, id: u64, method: &str, request: Value) -> Value {
        self.send(id, method, request).await;
        self.reply(id).await
    }

    /// Premier événement qui vérifie `pred` (les précédents sont consommés).
    pub async fn event(&mut self, pred: impl Fn(&Value) -> bool) -> Value {
        loop {
            while let Some(e) = self.events.pop_front() {
                if pred(&e) {
                    return e;
                }
            }
            self.pump().await;
        }
    }
}

/// Requête HTTP vers `path` sous le préfixe du pont (`/media-analyzer{path}`), avec l'en-tête
/// `x-ma-client: 1` de l'interface (exigé par `/bytes/…` et `/host/…`).
pub fn get(b: &Bridge, path: &str) -> reqwest::RequestBuilder {
    get_bare(b, path).header("x-ma-client", "1")
}

/// [`get`] sans l'en-tête `x-ma-client` (requête d'une autre page : `<img>`, `<script>`…).
pub fn get_bare(b: &Bridge, path: &str) -> reqwest::RequestBuilder {
    reqwest::Client::new().get(format!("http://{}{URL_PREFIX}{path}", b.addr()))
}

/// Requête HTTP `POST` vers `path` sous le préfixe du pont (`/media-analyzer{path}`), avec
/// `x-ma-client: 1`.
pub fn post(b: &Bridge, path: &str) -> reqwest::RequestBuilder {
    reqwest::Client::new()
        .post(format!("http://{}{URL_PREFIX}{path}", b.addr()))
        .header("x-ma-client", "1")
}

/// Requête HTTP vers `path` tel quel (hors préfixe), sans suivre les redirections.
pub fn get_raw(b: &Bridge, path: &str) -> reqwest::RequestBuilder {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("client HTTP")
        .get(format!("http://{}{path}", b.addr()))
}
