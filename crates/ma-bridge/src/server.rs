//! Serveur du pont : écoute, routes, état partagé, fil des événements, arrêt.

use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use axum::Router;
use axum::middleware::from_fn_with_state;
use axum::routing::get;
use ma_engine::Engine;
use ma_engine::api::dispatch::event_json;
use ma_engine::events::EventReceiver;
use tokio::net::TcpListener;
use tokio::sync::{Notify, mpsc, watch};
use tower_http::services::ServeDir;

use crate::protocol::ServerMsg;
use crate::security::{Access, guard_header_token, guard_query_token, guard_site, random_token};
use crate::{bytes, host, ws};

/// Attente d'un événement par le fil `ma-bridge-events` avant de relire le signal d'arrêt.
const EVENT_POLL: Duration = Duration::from_millis(100);

/// Réglages du pont.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BridgeConfig {
    /// Port d'écoute sur 127.0.0.1 ; 0 : port libre choisi par le système.
    pub port: u16,
    /// Dossier servi pour les chemins hors `/ws`, `/bytes/…` et `/host/…` (`app/dist`).
    pub static_dir: Option<PathBuf>,
    /// Origine du serveur Vite (`http://127.0.0.1:5173`) acceptée en plus de celle du pont.
    pub dev_origin: Option<String>,
    /// Jeton imposé (tests seulement) ; `None` : tiré au lancement.
    pub token: Option<String>,
}

/// Client WebSocket courant : file bornée de ses messages sortants et signal de fermeture.
pub(crate) struct ClientSlot {
    pub conn: u64,
    pub tx: mpsc::Sender<String>,
    /// Ferme la connexion (file pleine, appel en panique).
    pub kill: Arc<Notify>,
}

impl ClientSlot {
    /// Pousse un événement sans attendre. File pleine (client qui ne lit plus) : la connexion
    /// est fermée plutôt que l'événement perdu en silence ; le client relit l'état à sa
    /// reconnexion.
    pub fn deliver(&self, text: String) {
        deliver(&self.tx, &self.kill, text);
    }
}

/// Met `text` dans la file `tx` sans attendre ; file pleine : `kill` est signalé (la connexion
/// se ferme). File fermée (connexion finie) : le message est abandonné.
pub(crate) fn deliver(tx: &mpsc::Sender<String>, kill: &Notify, text: String) {
    if let Err(mpsc::error::TrySendError::Full(_)) = tx.try_send(text) {
        kill.notify_one();
    }
}

/// État partagé des routes.
pub(crate) struct Shared {
    pub engine: Arc<Engine>,
    pub access: Access,
    /// Un seul client à la fois.
    pub slot: Mutex<Option<ClientSlot>>,
    pub next_conn: AtomicU64,
    /// Passe à `true` à l'arrêt du pont : les connexions WebSocket se ferment.
    pub stop: watch::Receiver<bool>,
}

impl Shared {
    pub fn slot(&self) -> MutexGuard<'_, Option<ClientSlot>> {
        self.slot.lock().unwrap_or_else(PoisonError::into_inner)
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
            .route_layer(from_fn_with_state(Arc::clone(&shared), guard_header_token));
        let mut router = ws_routes.merge(http_routes);
        if let Some(dir) = cfg.static_dir {
            router = router.fallback_service(ServeDir::new(dir));
        }
        // `Host` et `Origin` : toutes les routes, fichiers statiques compris.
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

    /// URL à ouvrir dans le navigateur (`http://127.0.0.1:<port>/?token=<hex>`).
    #[must_use]
    pub fn url(&self) -> String {
        format!("http://{}/?token={}", self.addr, self.token)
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
        let (tx, mut rx) = mpsc::channel(1);
        let kill = Arc::new(Notify::new());
        let client = ClientSlot {
            conn: 1,
            tx,
            kill: Arc::clone(&kill),
        };
        client.deliver("a".into());
        client.deliver("b".into());
        assert_eq!(rx.try_recv().unwrap(), "a");
        assert!(rx.try_recv().is_err(), "« b » ne doit pas être gardé");
        // Le signal est mémorisé : la connexion le verra à sa prochaine attente.
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        rt.block_on(kill.notified());
    }
}
