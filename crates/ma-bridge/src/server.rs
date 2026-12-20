//! Serveur du pont : écoute, routes, état partagé, fil des événements, arrêt.

use std::collections::VecDeque;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use axum::Router;
use axum::extract::Request;
use axum::http::{StatusCode, Uri};
use axum::middleware::{from_fn, from_fn_with_state};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use ma_engine::Engine;
use ma_engine::api::dispatch::event_json;
use ma_engine::events::EventReceiver;
use tokio::net::TcpListener;
use tokio::sync::{Notify, mpsc, oneshot, watch};
use tower_http::services::ServeDir;

use crate::protocol::ServerMsg;
use crate::security::{
    Access, guard_client, guard_header_token, guard_site, guard_ws_token, random_token,
};
use crate::{URL_PREFIX, bytes, host, ws};

/// Attente d'un événement par le fil `ma-bridge-events` avant de relire le signal d'arrêt.
const EVENT_POLL: Duration = Duration::from_millis(100);

/// Attente, au plus, de la fin des connexions (qui tiennent le moteur) à l'arrêt du pont.
const RELEASE_WAIT: Duration = Duration::from_secs(2);

/// Jeton exigé par `/media-analyzer/ws`, `/media-analyzer/bytes/…` et `/media-analyzer/host/…`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Auth {
    /// Jeton tiré au lancement (binaire `ma-bridge`, `cargo xtask ui serve`, tests).
    #[default]
    Random,
    /// Jeton imposé (tests : jeton connu d'avance) ; absent du binaire livré (feature
    /// `test-hooks`).
    #[cfg(feature = "test-hooks")]
    Fixed(String),
    /// Aucun jeton : les gardes de jeton laissent passer ; `Host` et `Origin` restent contrôlés
    /// sur toutes les routes.
    Disabled,
}

/// Mode de lancement, rendu par `GET /host/info` ; seul le premier plan accepte
/// `POST /host/quit`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Binaire installé lancé au premier plan (menu des applications, terminal).
    Foreground,
    /// Développement : binaire `ma-bridge`, `cargo xtask ui serve`, tests.
    #[default]
    Dev,
}

/// Réglages du pont.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BridgeConfig {
    /// Port d'écoute sur 127.0.0.1 ; 0 : port libre choisi par le système.
    pub port: u16,
    /// Dossier servi sous `/media-analyzer/` pour les chemins hors `ws`, `bytes/…` et `host/…`
    /// (`app/dist`).
    pub static_dir: Option<PathBuf>,
    /// Origine du serveur Vite (`http://127.0.0.1:5173`) acceptée en plus de celle du pont.
    pub dev_origin: Option<String>,
    /// Jeton exigé (tiré au lancement par défaut).
    pub auth: Auth,
    /// Mode de lancement (`GET /host/info`, `POST /host/quit`).
    pub mode: Mode,
    /// Version rendue par `GET /host/info` (`env!("CARGO_PKG_VERSION")` de l'appelant).
    pub version: String,
}

/// Client WebSocket courant : file bornée de ses messages sortants et signal de fermeture.
pub(crate) struct ClientSlot {
    pub conn: u64,
    /// Identifiant dit au client (salut), gardé dans [`Shared::superseded`] s'il perd la main.
    pub id: String,
    pub tx: Outbox,
    /// Ferme la connexion (file pleine, appel en panique).
    pub kill: Arc<Notify>,
    /// Ferme la connexion avec la trame `ws::TAKEN_OVER` : un autre client a pris la main.
    pub taken: Arc<Notify>,
}

impl ClientSlot {
    /// Pousse un événement sans attendre. File pleine (client qui ne lit plus) : la connexion
    /// est fermée plutôt que l'événement perdu en silence ; le client relit l'état à sa
    /// reconnexion.
    pub fn deliver(&self, text: String) {
        deliver(&self.tx, &self.kill, text);
    }
}

/// File sortante d'un client, bornée en messages (`mpsc`) et en octets ([`Outbox::limit`]) :
/// les octets en attente sont comptés à l'entrée et décomptés à la sortie ([`OutboxRx::recv`]).
#[derive(Clone)]
pub(crate) struct Outbox {
    tx: mpsc::Sender<String>,
    bytes: Arc<AtomicUsize>,
    limit: usize,
}

/// Côté lecture d'une [`Outbox`].
pub(crate) struct OutboxRx {
    rx: mpsc::Receiver<String>,
    bytes: Arc<AtomicUsize>,
}

/// File sortante de `messages` messages et `limit` octets au plus.
pub(crate) fn outbox(messages: usize, limit: usize) -> (Outbox, OutboxRx) {
    let (tx, rx) = mpsc::channel(messages);
    let bytes = Arc::new(AtomicUsize::new(0));
    (
        Outbox {
            tx,
            bytes: Arc::clone(&bytes),
            limit,
        },
        OutboxRx { rx, bytes },
    )
}

impl Outbox {
    /// Réponse à un appel : attend sa place dans la file (en messages). Ses octets sont comptés
    /// sans attendre de place en octets : les réponses en attente sont déjà bornées par le nombre
    /// d'appels en cours (`ws::MAX_CALLS`). Faux si la connexion est finie.
    pub async fn send(&self, text: String) -> bool {
        let len = text.len();
        self.bytes.fetch_add(len, Ordering::Relaxed);
        if self.tx.send(text).await.is_err() {
            self.bytes.fetch_sub(len, Ordering::Relaxed);
            return false;
        }
        true
    }
}

impl OutboxRx {
    pub async fn recv(&mut self) -> Option<String> {
        let text = self.rx.recv().await?;
        self.bytes.fetch_sub(text.len(), Ordering::Relaxed);
        Some(text)
    }

    #[cfg(test)]
    pub fn try_recv(&mut self) -> Option<String> {
        let text = self.rx.try_recv().ok()?;
        self.bytes.fetch_sub(text.len(), Ordering::Relaxed);
        Some(text)
    }
}

/// Met `text` dans la file `tx` sans attendre ; file pleine, en messages ou en octets : `kill`
/// est signalé (la connexion se ferme). File fermée (connexion finie) : le message est abandonné.
pub(crate) fn deliver(tx: &Outbox, kill: &Notify, text: String) {
    let len = text.len();
    let queued = tx.bytes.fetch_add(len, Ordering::Relaxed);
    if queued.saturating_add(len) > tx.limit {
        tx.bytes.fetch_sub(len, Ordering::Relaxed);
        kill.notify_one();
        return;
    }
    match tx.tx.try_send(text) {
        Ok(()) => {}
        Err(mpsc::error::TrySendError::Full(_)) => {
            tx.bytes.fetch_sub(len, Ordering::Relaxed);
            kill.notify_one();
        }
        Err(mpsc::error::TrySendError::Closed(_)) => {
            tx.bytes.fetch_sub(len, Ordering::Relaxed);
        }
    }
}

/// État partagé des routes.
pub(crate) struct Shared {
    pub engine: Arc<Engine>,
    pub access: Access,
    /// Un seul client à la fois (le dernier connecté).
    pub slot: Mutex<Option<ClientSlot>>,
    pub next_conn: AtomicU64,
    /// Préfixe aléatoire du lancement : les identifiants de connexion ne se répètent pas d'un
    /// lancement du pont à l'autre.
    pub instance: String,
    /// Identifiants des dernières connexions remplacées par une prise de main (au plus
    /// `ws::SUPERSEDED_KEEP`) : leur reconnexion automatique est refusée.
    pub superseded: Mutex<VecDeque<String>>,
    /// Passe à `true` à l'arrêt du pont : les connexions WebSocket se ferment.
    pub stop: watch::Receiver<bool>,
    pub mode: Mode,
    pub version: String,
    /// Passe à `true` à la demande « Quitter » (`POST /host/quit`, premier plan).
    pub quit: watch::Sender<bool>,
    /// Lâché avec le dernier `Arc<Shared>` : `Bridge::shutdown` attend que plus rien ne tienne
    /// le moteur par le pont.
    _released: oneshot::Sender<()>,
}

impl Shared {
    pub fn slot(&self) -> MutexGuard<'_, Option<ClientSlot>> {
        self.slot.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn superseded(&self) -> MutexGuard<'_, VecDeque<String>> {
        self.superseded
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// Pont en marche.
pub struct Bridge {
    addr: SocketAddr,
    token: Option<String>,
    stop: watch::Sender<bool>,
    quit: watch::Receiver<bool>,
    released: Option<oneshot::Receiver<()>>,
    events_stop: Arc<AtomicBool>,
    server: Option<tokio::task::JoinHandle<std::io::Result<()>>>,
    events: Option<std::thread::JoinHandle<()>>,
}

impl Bridge {
    /// Écoute sur `127.0.0.1:<cfg.port>` et sert le moteur ; les événements de `events` sont
    /// poussés au client connecté (aucun client : l'événement est abandonné, le client relit
    /// l'état à sa connexion).
    pub async fn start(
        engine: Arc<Engine>,
        events: EventReceiver,
        cfg: BridgeConfig,
    ) -> std::io::Result<Bridge> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, cfg.port)).await?;
        let addr = listener.local_addr()?;
        let token = match cfg.auth {
            Auth::Random => Some(random_token()?),
            #[cfg(feature = "test-hooks")]
            Auth::Fixed(t) => Some(t),
            Auth::Disabled => None,
        };
        let access = Access::new(addr.port(), cfg.dev_origin.as_deref(), token.clone())?;
        let (stop, stop_rx) = watch::channel(false);
        let (quit_tx, quit) = watch::channel(false);
        let (released_tx, released) = oneshot::channel();
        let shared = Arc::new(Shared {
            engine,
            access,
            slot: Mutex::new(None),
            next_conn: AtomicU64::new(1),
            instance: random_token()?[..16].to_owned(),
            superseded: Mutex::new(VecDeque::new()),
            stop: stop_rx.clone(),
            mode: cfg.mode,
            version: cfg.version,
            quit: quit_tx,
            _released: released_tx,
        });

        // Routes protégées : le jeton (s'il est activé) est exigé par construction (couche de
        // chaque sous-routeur).
        let ws_routes = Router::new()
            .route("/ws", get(ws::upgrade))
            .route_layer(from_fn_with_state(Arc::clone(&shared), guard_ws_token));
        let http_routes = Router::new()
            .route(
                "/bytes/frame_pixels/{session}/{ticket}",
                get(bytes::frame_pixels),
            )
            .route(
                "/bytes/syntax_bytes/{session}/{video}/{decode_idx}",
                get(bytes::syntax_bytes),
            )
            .route("/host/stat", get(host::stat))
            .route("/host/complete", get(host::complete))
            .route("/host/list", get(host::list))
            .route("/host/home", get(host::home))
            .route("/host/info", get(host::info))
            .route("/host/quit", post(host::quit))
            .route_layer(from_fn_with_state(Arc::clone(&shared), guard_header_token))
            // Couche externe, vue d'abord : `x-ma-client` (voir `security`).
            .route_layer(from_fn(guard_client));
        // Tout vit sous `URL_PREFIX` ; `/` et le préfixe sans `/` final y redirigent ; les autres
        // chemins du préfixe servent l'application construite, le reste est 404.
        let files = cfg.static_dir.map(ServeDir::new);
        let router = Router::new()
            .nest(URL_PREFIX, ws_routes.merge(http_routes))
            .route("/", get(to_prefix))
            .route(URL_PREFIX, get(to_prefix))
            .fallback(move |req: Request| static_file(files.clone(), req));
        // `Host` et `Origin` : toutes les routes, fichiers statiques et redirections compris.
        let app = router
            .layer(from_fn_with_state(Arc::clone(&shared), guard_site))
            .with_state(Arc::clone(&shared));

        let events_stop = Arc::new(AtomicBool::new(false));
        let events = spawn_events(events, Arc::clone(&shared), Arc::clone(&events_stop))?;
        let mut stop_rx = stop_rx;
        let server = tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = stop_rx.wait_for(|s| *s).await;
                })
                .await
        });
        Ok(Bridge {
            addr,
            token,
            stop,
            quit,
            released: Some(released),
            events_stop,
            server: Some(server),
            events: Some(events),
        })
    }

    /// Adresse d'écoute (toujours 127.0.0.1).
    #[must_use]
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Jeton du lancement ; `None` si le jeton est désactivé ([`Auth::Disabled`]).
    #[must_use]
    pub fn token(&self) -> Option<&str> {
        self.token.as_deref()
    }

    /// URL à ouvrir dans le navigateur : `http://127.0.0.1:<port>/media-analyzer/`, suivie de
    /// `?token=<jeton>` si un jeton est exigé.
    #[must_use]
    pub fn url(&self) -> String {
        match &self.token {
            Some(t) => format!("http://{}{URL_PREFIX}/?token={t}", self.addr),
            None => format!("http://{}{URL_PREFIX}/", self.addr),
        }
    }

    /// Se résout à la demande « Quitter l'application » (`POST /host/quit`, premier plan
    /// seulement), aussitôt si elle a déjà eu lieu ; jamais sinon. À l'appelant d'arrêter alors
    /// le pont ([`Bridge::shutdown`]) puis le moteur.
    pub fn quit_requested(&self) -> impl Future<Output = ()> + Send + 'static {
        let mut quit = self.quit.clone();
        async move {
            if quit.wait_for(|q| *q).await.is_err() {
                // Pont détruit sans demande : rien ne viendra.
                std::future::pending::<()>().await;
            }
        }
    }

    /// Arrête le pont : ferme la connexion du client, cesse d'écouter, arrête le fil des
    /// événements, puis attend (au plus `RELEASE_WAIT`) que les connexions aient lâché l'état
    /// partagé : au retour, le pont ne tient plus le moteur, sauf un appel encore en cours
    /// d'exécution (il le lâche en finissant).
    pub async fn shutdown(mut self) {
        self.signal_stop();
        if let Some(server) = self.server.take() {
            let _ = server.await;
        }
        if let Some(events) = self.events.take() {
            let _ = tokio::task::spawn_blocking(move || events.join()).await;
        }
        if let Some(released) = self.released.take() {
            let _ = tokio::time::timeout(RELEASE_WAIT, released).await;
        }
    }

    fn signal_stop(&self) {
        self.stop.send_replace(true);
        self.events_stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.signal_stop();
    }
}

/// `GET /` et `GET /media-analyzer` : redirection permanente (308) vers `/media-analyzer/`,
/// chaîne de requête gardée (`?token=` d'un favori).
async fn to_prefix(uri: Uri) -> Redirect {
    let to = match uri.query() {
        Some(q) => format!("{URL_PREFIX}/?{q}"),
        None => format!("{URL_PREFIX}/"),
    };
    Redirect::permanent(&to)
}

/// Fichier de l'application construite pour un chemin `/media-analyzer/…` (préfixe retiré) ;
/// 404 hors du préfixe ou sans dossier statique.
async fn static_file(files: Option<ServeDir>, mut req: Request) -> Response {
    let rest = req
        .uri()
        .path()
        .strip_prefix(URL_PREFIX)
        .filter(|r| r.starts_with('/'));
    let (Some(mut files), Some(rest)) = (files, rest) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    // `/media-analyzer//x` donne un reste `//x` : `http::Uri` le relit comme un chemin (sans
    // schéma, pas d'autorité), et `ServeDir` retire les barres de tête puis joint les composants
    // sous son dossier (`..` décodé ou non : 404) : `//x` sert `dist/x`, rien hors de `dist`
    // (`tests/bridge.rs`, `double_slash_path_serves_nothing_outside_dist`).
    let target = match req.uri().query() {
        Some(q) => format!("{rest}?{q}"),
        None => rest.to_owned(),
    };
    match target.parse::<Uri>() {
        Ok(uri) => *req.uri_mut() = uri,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    }
    match files.try_call(req).await {
        Ok(res) => res.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// Fil `ma-bridge-events` : lit les événements du moteur et les pousse au client courant.
fn spawn_events(
    events: EventReceiver,
    shared: Arc<Shared>,
    stop: Arc<AtomicBool>,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    std::thread::Builder::new()
        .name("ma-bridge-events".into())
        .spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                let Some(event) = events.recv_timeout(EVENT_POLL) else {
                    continue;
                };
                let text = ServerMsg::Event {
                    event: event_json(&event),
                }
                .to_text();
                if let Some(client) = shared.slot().as_ref() {
                    client.deliver(text);
                }
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_client_queue_closes_the_connection() {
        let (tx, mut rx) = outbox(1, usize::MAX);
        let kill = Arc::new(Notify::new());
        let client = ClientSlot {
            conn: 1,
            id: "t-1".into(),
            tx,
            kill: Arc::clone(&kill),
            taken: Arc::new(Notify::new()),
        };
        client.deliver("a".into());
        client.deliver("b".into());
        assert_eq!(rx.try_recv().unwrap(), "a");
        assert!(rx.try_recv().is_none(), "« b » ne doit pas être gardé");
        // Le signal est mémorisé : la connexion le verra à sa prochaine attente.
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        rt.block_on(kill.notified());
    }

    /// Revue finale M6a R-m8 : la file sortante est bornée aussi en octets ; les octets lus
    /// sont rendus.
    #[test]
    fn client_queue_is_bounded_in_bytes() {
        let (tx, mut rx) = outbox(100, 10);
        let kill = Arc::new(Notify::new());
        let client = ClientSlot {
            conn: 1,
            id: "t-1".into(),
            tx,
            kill: Arc::clone(&kill),
            taken: Arc::new(Notify::new()),
        };
        client.deliver("123456".into());
        client.deliver("abcdef".into());
        assert_eq!(rx.try_recv().unwrap(), "123456");
        assert!(rx.try_recv().is_none(), "au-delà de 10 octets : refusé");
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        rt.block_on(kill.notified());
        // File vidée : la place en octets est rendue.
        client.deliver("abcdef".into());
        assert_eq!(rx.try_recv().unwrap(), "abcdef");
    }
}
