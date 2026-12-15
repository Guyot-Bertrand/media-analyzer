//! Route `/ws` : appels et événements. Un seul client à la fois : le suivant prend la main, le
//! précédent reçoit une trame de fermeture [`TAKEN_OVER`] (`taken-over`) et n'est plus servi.
//! Chaque appel s'exécute sur `spawn_blocking` et sa réponse rejoint la file du client quand il
//! finit. Bornes : [`MAX_MESSAGE`] par message reçu (au-delà, la connexion se ferme),
//! [`MAX_CALLS`] appels en cours (au-delà, le pont cesse de lire le client jusqu'à ce qu'un appel
//! finisse), [`OUT_QUEUE`] messages et [`OUT_BYTES`] octets en attente d'envoi (au-delà, pour un
//! événement, la connexion se ferme ; une réponse attend sa place). Un appel qui panique ferme la
//! connexion : le client rejette ses appels en cours.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use axum::extract::State;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::response::Response;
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

/// Code de fermeture envoyé au client remplacé par un nouveau (raison [`TAKEN_OVER_REASON`]).
pub const TAKEN_OVER: u16 = 4001;

/// Raison de la fermeture [`TAKEN_OVER`].
pub const TAKEN_OVER_REASON: &str = "taken-over";

/// Attente, au plus, de la fermeture [`TAKEN_OVER`] (envoi de la trame et réponse du client) : un
/// client qui ne lit plus ne retient pas la connexion au-delà.
const CLOSE_WAIT: Duration = Duration::from_secs(1);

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

/// Connexion réservée : créneau, file sortante, signaux de fermeture.
struct Conn {
    claim: Claim,
    tx: Outbox,
    rx: OutboxRx,
    kill: Arc<Notify>,
    taken: Arc<Notify>,
}

/// Réserve le créneau du client ; s'il est pris, le client précédent le perd (prise de main) :
/// ses événements vont désormais au nouveau, et sa connexion se ferme avec [`TAKEN_OVER`].
fn claim(shared: &Arc<Shared>) -> Conn {
    let mut slot = shared.slot();
    if let Some(previous) = slot.take() {
        previous.taken.notify_one();
    }
    let conn = shared.next_conn.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = outbox(OUT_QUEUE, OUT_BYTES);
    let kill = Arc::new(Notify::new());
    let taken = Arc::new(Notify::new());
    *slot = Some(ClientSlot {
        conn,
        tx: tx.clone(),
        kill: Arc::clone(&kill),
        taken: Arc::clone(&taken),
    });
    let claim = Claim {
        shared: Arc::clone(shared),
        conn,
    };
    Conn {
        claim,
        tx,
        rx,
        kill,
        taken,
    }
}

/// `GET /ws` (jeton vérifié par `security::guard_query_token`) : mise à niveau en WebSocket ; un
/// client déjà connecté perd la main.
pub async fn upgrade(State(shared): State<Arc<Shared>>, ws: WebSocketUpgrade) -> Response {
    let conn = claim(&shared);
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
/// erreur (message trop grand compris), un signal de fermeture, la prise de main par un autre
/// client (trame [`TAKEN_OVER`]) ou l'arrêt du pont.
async fn serve(shared: Arc<Shared>, conn: Conn, mut socket: WebSocket) {
    let Conn {
        claim,
        tx,
        mut rx,
        kill,
        taken,
    } = conn;
    let mut taken_over = false;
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
                    () = taken.notified() => { taken_over = true; break }
                    () = stopped(&mut stop) => break,
                }
            }
            () = kill.notified() => break,
            () = taken.notified() => { taken_over = true; break }
            () = stopped(&mut stop) => break,
        }
    }
    // Le créneau est libéré avant la fermeture de la socket : un client qui a vu la connexion se
    // fermer peut se reconnecter aussitôt.
    drop(claim);
    if taken_over {
        let _ = tokio::time::timeout(CLOSE_WAIT, close_taken_over(&mut socket)).await;
    }
    drop(socket);
}

/// Ferme la connexion d'un client remplacé : trame [`TAKEN_OVER`] (il apprend pourquoi et ne se
/// reconnecte pas de lui-même), puis lecture jusqu'à sa réponse (poignée de fermeture complète,
/// RFC 6455 §7.1.1). Sans elle, des messages du client encore non lus font clore la connexion TCP
/// par un `RST` : fermeture brutale côté navigateur (`wasClean` faux), au risque d'y perdre la
/// trame (une fermeture vue `1006` relancerait la reconnexion automatique).
async fn close_taken_over(socket: &mut WebSocket) {
    let frame = CloseFrame {
        code: TAKEN_OVER,
        reason: TAKEN_OVER_REASON.into(),
    };
    if socket.send(Message::Close(Some(frame))).await.is_err() {
        return;
    }
    while let Some(Ok(msg)) = socket.recv().await {
        if matches!(msg, Message::Close(_)) {
            break;
        }
    }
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
