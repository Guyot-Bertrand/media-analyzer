//! Route `/ws` : appels et événements. Un seul client à la fois (409 pour le suivant tant que le
//! premier est ouvert) ; chaque appel s'exécute sur `spawn_blocking` et sa réponse rejoint la file
//! du client quand il finit ; un message de plus de [`MAX_MESSAGE`] ferme la connexion.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use ma_engine::api::dispatch::call_json;
use serde_json::Value;
use tokio::sync::mpsc;

use crate::protocol::{BridgeError, ClientMsg, ServerMsg};
use crate::server::{ClientSlot, Shared};

/// Taille maximale d'un message (et d'une trame) du client.
pub const MAX_MESSAGE: usize = 1 << 20;

/// Créneau du client, libéré à sa destruction (fin de la connexion ou mise à niveau ratée).
struct Claim {
    shared: Arc<Shared>,
    conn: u64,
}

impl Drop for Claim {
    fn drop(&mut self) {
        let mut slot = self.shared.slot();
        if slot.as_ref().is_some_and(|c| c.conn == self.conn) {
            *slot = None;
        }
    }
}

/// Réserve le créneau du client ; `None` s'il est pris.
fn claim(
    shared: &Arc<Shared>,
) -> Option<(
    Claim,
    mpsc::UnboundedSender<String>,
    mpsc::UnboundedReceiver<String>,
)> {
    let mut slot = shared.slot();
    if slot.is_some() {
        return None;
    }
    let conn = shared.next_conn.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = mpsc::unbounded_channel();
    *slot = Some(ClientSlot {
        conn,
        tx: tx.clone(),
    });
    let claim = Claim {
        shared: Arc::clone(shared),
        conn,
    };
    Some((claim, tx, rx))
}

/// `GET /ws?token=` : mise à niveau en WebSocket si aucun client n'est connecté.
pub async fn upgrade(State(shared): State<Arc<Shared>>, ws: WebSocketUpgrade) -> Response {
    let Some((claim, tx, rx)) = claim(&shared) else {
        return (StatusCode::CONFLICT, "un client est déjà connecté au pont").into_response();
    };
    ws.max_message_size(MAX_MESSAGE)
        .max_frame_size(MAX_MESSAGE)
        .on_upgrade(move |socket| serve(shared, claim, tx, rx, socket))
}

/// Connexion du client : lit ses appels, écrit réponses et événements, jusqu'à sa fermeture, une
/// erreur (message trop grand compris) ou l'arrêt du pont.
async fn serve(
    shared: Arc<Shared>,
    claim: Claim,
    tx: mpsc::UnboundedSender<String>,
    mut rx: mpsc::UnboundedReceiver<String>,
    mut socket: WebSocket,
) {
    let mut stop = shared.stop.clone();
    loop {
        tokio::select! {
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Text(text))) => call(&shared, &tx, text.as_str()),
                Some(Ok(Message::Binary(_))) => {
                    let msg = ServerMsg::Bridge {
                        id: 0,
                        bridge_error: BridgeError::bad_message("message binaire"),
                    };
                    let _ = tx.send(msg.to_text());
                }
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                Some(Ok(Message::Close(_)) | Err(_)) | None => break,
            },
            Some(out) = rx.recv() => {
                if socket.send(Message::Text(out.into())).await.is_err() {
                    break;
                }
            }
            () = stopped(&mut stop) => break,
        }
    }
    // Le créneau est libéré avant la fermeture de la socket : un client qui a vu la connexion se
    // fermer peut se reconnecter aussitôt.
    drop(claim);
    drop(socket);
}

/// Attend l'arrêt du pont.
async fn stopped(stop: &mut tokio::sync::watch::Receiver<bool>) {
    let _ = stop.wait_for(|s| *s).await;
}

/// Lance l'appel `text` sur `spawn_blocking` ; sa réponse rejoint la file du client.
fn call(shared: &Arc<Shared>, tx: &mpsc::UnboundedSender<String>, text: &str) {
    let msg = match serde_json::from_str::<ClientMsg>(text) {
        Ok(msg) => msg,
        Err(e) => {
            // L'`id` est rendu s'il se relit, pour que le client rejette le bon appel.
            let id = serde_json::from_str::<Value>(text)
                .ok()
                .and_then(|v| v.get("id")?.as_u64())
                .unwrap_or(0);
            let reply = ServerMsg::Bridge {
                id,
                bridge_error: BridgeError::bad_message(e),
            };
            let _ = tx.send(reply.to_text());
            return;
        }
    };
    let engine = Arc::clone(&shared.engine);
    let tx = tx.clone();
    tokio::task::spawn_blocking(move || {
        let result = call_json(&engine, &msg.method, msg.request);
        let _ = tx.send(ServerMsg::reply(msg.id, result).to_text());
    });
}
