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
use axum::middleware::from_fn_with_state;
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::get;
use ma_engine::Engine;
use ma_engine::api::dispatch::event_json;
use ma_engine::events::EventReceiver;
use tokio::net::TcpListener;
use tokio::sync::{Notify, mpsc, watch};
use tower_http::services::ServeDir;

use crate::protocol::ServerMsg;
use crate::security::{Access, guard_header_token, guard_query_token, guard_site, random_token};
use crate::{URL_PREFIX, bytes, host, ws};

/// Attente d'un événement par le fil `ma-bridge-events` avant de relire le signal d'arrêt.
const EVENT_POLL: Duration = Duration::from_millis(100);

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
    /// Jeton imposé (tests seulement) ; `None` : tiré au lancement.
    pub token: Option<String>,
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
    token: String,
    stop: watch::Sender<bool>,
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
        let token = match cfg.token {
            Some(t) => t,
            None => random_token()?,
        };
        let access = Access::new(addr.port(), cfg.dev_origin.as_deref(), token.clone())?;
        let (stop, stop_rx) = watch::channel(false);
        let shared = Arc::new(Shared {
            engine,
            access,
            slot: Mutex::new(None),
            next_conn: AtomicU64::new(1),
            instance: random_token()?[..16].to_owned(),
            superseded: Mutex::new(VecDeque::new()),
            stop: stop_rx.clone(),
        });

        // Routes protégées : le jeton est exigé par construction (couche de chaque sous-routeur).
        let ws_routes = Router::new()
            .route("/ws", get(ws::upgrade))
            .route_layer(from_fn_with_state(Arc::clone(&shared), guard_query_token));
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
            .route_layer(from_fn_with_state(Arc::clone(&shared), guard_header_token));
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

    /// Jeton du lancement.
    #[must_use]
    pub fn token(&self) -> &str {
        &self.token
    }

    /// URL à ouvrir dans le navigateur (`http://127.0.0.1:<port>/media-analyzer/?token=<hex>`).
    #[must_use]
    pub fn url(&self) -> String {
        format!("http://{}{URL_PREFIX}/?token={}", self.addr, self.token)
    }

    /// Arrête le pont : ferme la connexion du client, cesse d'écouter, arrête le fil des
    /// événements.
    pub async fn shutdown(mut self) {
        self.signal_stop();
        if let Some(server) = self.server.take() {
            let _ = server.await;
        }
        if let Some(events) = self.events.take() {
            let _ = tokio::task::spawn_blocking(move || events.join()).await;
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
