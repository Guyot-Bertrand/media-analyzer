//! Route `/ws` : appels et événements. Un seul client à la fois (409 pour le suivant tant que le
//! premier est ouvert). Chaque appel s'exécute sur `spawn_blocking` et sa réponse rejoint la file
//! du client quand il finit. Bornes : [`MAX_MESSAGE`] par message reçu (au-delà, la connexion se
//! ferme), [`MAX_CALLS`] appels en cours (au-delà, le pont cesse de lire le client jusqu'à ce
//! qu'un appel finisse), [`OUT_QUEUE`] messages et [`OUT_BYTES`] octets en attente d'envoi
//! (au-delà, pour un événement, la connexion se ferme ; une réponse attend sa place). Un appel qui panique ferme la connexion :
//! le client rejette ses appels en cours.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use ma_engine::api::dispatch::{DispatchError, call_json};
use serde_json::Value;
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, watch};

use crate::protocol::{BridgeError, ClientMsg, ServerMsg};
use crate::server::{ClientSlot, Outbox, OutboxRx, Shared, deliver, outbox};

/// Taille maximale d'un message (et d'une trame) du client.
pub const MAX_MESSAGE: usize = 1 << 20;

/// Appels d'un client exécutés en même temps, au plus.
pub const MAX_CALLS: usize = 32;

/// Messages (réponses et événements) en attente d'envoi au client, au plus.
pub const OUT_QUEUE: usize = 1024;

/// Octets (réponses et événements) en attente d'envoi au client, au plus (un événement qui les
/// dépasserait ferme la connexion, comme une file pleine).
pub const OUT_BYTES: usize = 64 << 20;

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

/// Connexion réservée : créneau, file sortante, signal de fermeture.
struct Conn {
    claim: Claim,
    tx: Outbox,
    rx: OutboxRx,
    kill: Arc<Notify>,
}

/// Réserve le créneau du client ; `None` s'il est pris.
fn claim(shared: &Arc<Shared>) -> Option<Conn> {
    let mut slot = shared.slot();
    if slot.is_some() {
        return None;
    }
    let conn = shared.next_conn.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = outbox(OUT_QUEUE, OUT_BYTES);
    let kill = Arc::new(Notify::new());
    *slot = Some(ClientSlot {
        conn,
        tx: tx.clone(),
        kill: Arc::clone(&kill),
    });
    let claim = Claim {
        shared: Arc::clone(shared),
        conn,
    };
    Some(Conn {
        claim,
        tx,
        rx,
        kill,
    })
}

/// `GET /ws` (jeton vérifié par `security::guard_query_token`) : mise à niveau en WebSocket si aucun client n'est connecté.
pub async fn upgrade(State(shared): State<Arc<Shared>>, ws: WebSocketUpgrade) -> Response {
    let Some(conn) = claim(&shared) else {
        return (StatusCode::CONFLICT, "un client est déjà connecté au pont").into_response();
    };
    // Le client propose `ma-bridge` et le sous-protocole du jeton : `ma-bridge` est retenu (un
    // navigateur exige qu'un des sous-protocoles proposés le soit).
    ws.protocols([crate::security::WS_PROTOCOL])
        .max_message_size(MAX_MESSAGE)
        .max_frame_size(MAX_MESSAGE)
        .on_upgrade(move |socket| serve(shared, conn, socket))
}

/// Attend l'arrêt du pont.
async fn stopped(stop: &mut watch::Receiver<bool>) {
    let _ = stop.wait_for(|s| *s).await;
}

/// Connexion du client : lit ses appels, écrit réponses et événements, jusqu'à sa fermeture, une
/// erreur (message trop grand compris), un signal de fermeture ou l'arrêt du pont.
async fn serve(shared: Arc<Shared>, conn: Conn, mut socket: WebSocket) {
    let Conn {
        claim,
        tx,
        mut rx,
        kill,
    } = conn;
    let calls = Arc::new(Semaphore::new(MAX_CALLS));
    let mut permit: Option<OwnedSemaphorePermit> = None;
    let mut stop = shared.stop.clone();
    loop {
        tokio::select! {
            p = Arc::clone(&calls).acquire_owned(), if permit.is_none() => permit = p.ok(),
            incoming = socket.recv(), if permit.is_some() => match incoming {
                Some(Ok(Message::Text(text))) => {
                    let p = permit.take().expect("lecture seulement avec une place");
                    call(&shared, &tx, &kill, p, text.as_str());
                }
                Some(Ok(Message::Binary(_))) => {
                    let msg = ServerMsg::Bridge {
                        id: 0,
                        bridge_error: BridgeError::bad_message("message binaire"),
                    };
                    deliver(&tx, &kill, msg.to_text());
                }
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                Some(Ok(Message::Close(_)) | Err(_)) | None => break,
            },
            Some(out) = rx.recv() => {
                // L'envoi reste interruptible : un client qui ne lit plus ne retient pas l'arrêt.
                tokio::select! {
                    sent = socket.send(Message::Text(out.into())) => if sent.is_err() { break },
                    () = kill.notified() => break,
                    () = stopped(&mut stop) => break,
                }
            }
            () = kill.notified() => break,
            () = stopped(&mut stop) => break,
        }
    }
    // Le créneau est libéré avant la fermeture de la socket : un client qui a vu la connexion se
    // fermer peut se reconnecter aussitôt.
    drop(claim);
    drop(socket);
}

/// Lance l'appel `text` ; sa réponse rejoint la file du client.
fn call(
    shared: &Arc<Shared>,
    tx: &Outbox,
    kill: &Arc<Notify>,
    permit: OwnedSemaphorePermit,
    text: &str,
) {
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
            deliver(tx, kill, reply.to_text());
            return;
        }
    };
    let engine = Arc::clone(&shared.engine);
    spawn_call(tx.clone(), Arc::clone(kill), permit, msg.id, move || {
        call_json(&engine, &msg.method, msg.request)
    });
}

/// Exécute `f` sur `spawn_blocking` et met sa réponse dans la file (en attendant sa place) ;
/// rend la place `permit` ensuite. Si `f` panique, `kill` ferme la connexion.
fn spawn_call<F>(tx: Outbox, kill: Arc<Notify>, permit: OwnedSemaphorePermit, id: u64, f: F)
where
    F: FnOnce() -> Result<Value, DispatchError> + Send + 'static,
{
    tokio::spawn(async move {
        match tokio::task::spawn_blocking(f).await {
            Ok(result) => {
                let _ = tx.send(ServerMsg::reply(id, result).to_text()).await;
            }
            Err(_) => kill.notify_one(),
        }
        drop(permit);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn a_panicking_call_closes_the_connection() {
        let (tx, mut rx) = outbox(4, usize::MAX);
        let kill = Arc::new(Notify::new());
        let calls = Arc::new(Semaphore::new(1));
        let permit = Arc::clone(&calls).acquire_owned().await.unwrap();
        spawn_call(tx.clone(), Arc::clone(&kill), permit, 1, || {
            panic!("méthode en panique (test)")
        });
        kill.notified().await;
        // Aucune réponse ; la place est rendue.
        let _ = calls.acquire().await.unwrap();
        assert!(rx.try_recv().is_none());

        let permit = Arc::clone(&calls).acquire_owned().await.unwrap();
        spawn_call(tx, Arc::clone(&kill), permit, 2, || Ok(json!(5)));
        assert_eq!(rx.recv().await.unwrap(), r#"{"id":2,"ok":5}"#);
    }
}
