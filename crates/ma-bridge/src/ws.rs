//! Route `/media-analyzer/ws` : appels et événements. Un seul client à la fois : le suivant prend la main, le
//! précédent reçoit une trame de fermeture [`TAKEN_OVER`] (`taken-over`) et n'est plus servi.
//! Chaque connexion acceptée commence par un salut qui dit son identifiant ; une reconnexion
//! automatique le présente (sous-protocole [`WS_PREV_PREFIX`]) : elle ne prend la main que si le
//! créneau est libre ou tenu par cette même connexion ; sinon (connexion remplacée par une prise
//! de main, ou autre client connecté) elle est acceptée puis aussitôt fermée avec [`TAKEN_OVER`],
//! sans prendre la main (un navigateur ne voit pas le statut HTTP d'un refus de mise à niveau :
//! un 409 ne se distinguerait pas d'un pont absent). Sans identifiant (« Reprendre ici », page
//! neuve), la connexion prend la main. Le client précédent perd le créneau dès que la mise à
//! niveau du nouveau est acceptée, avant qu'elle aboutisse : si elle échoue, le créneau reste
//! libre et l'ancien onglet le reprend par « Reprendre ici ».
//! Chaque appel s'exécute sur `spawn_blocking` et sa réponse rejoint la file du client quand il
//! finit. Bornes : [`MAX_MESSAGE`] par message reçu (au-delà, la connexion se ferme),
//! [`MAX_CALLS`] appels en cours (au-delà, le pont cesse de lire le client jusqu'à ce qu'un appel
//! finisse), [`OUT_QUEUE`] messages et [`OUT_BYTES`] octets en attente d'envoi (au-delà, pour un
//! événement, la connexion se ferme ; une réponse attend sa place). Un appel qui panique ferme la
//! connexion : le client rejette ses appels en cours.
//! Maintien : le pont envoie un Ping toutes les [`PING_EVERY`] (un navigateur y répond seul par un
//! Pong) ; toute trame du client compte comme signe de vie, Pong compris. Un client muet depuis
//! [`IDLE_TIMEOUT`] (onglet gelé, machine en veille, connexion à moitié ouverte) reçoit une trame
//! [`IDLE_CLOSE`] (1001) et libère le créneau ; l'interface se reconnecte d'elle-même à son réveil.
//! Le silence n'est mesuré que pendant que le pont lit le client (pas au-delà de [`MAX_CALLS`]
//! appels en cours) ; la fermeture tombe [`IDLE_TIMEOUT`] après la dernière trame, et non au tic
//! de Ping qui suit.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::State;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::http::HeaderMap;
use axum::response::Response;
use ma_engine::api::dispatch::{DispatchError, call_json};
use serde_json::Value;
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, watch};
use tokio::time::{Instant, MissedTickBehavior};

use crate::protocol::{BridgeError, ClientMsg, Hello, ServerMsg};
use crate::security::protocol_value;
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

/// Préfixe du sous-protocole qui porte l'identifiant de la connexion précédente du client
/// (reconnexion automatique).
pub const WS_PREV_PREFIX: &str = "ma-prev.";

/// Identifiants de connexions remplacées gardés, au plus (les plus anciens sont oubliés).
pub const SUPERSEDED_KEEP: usize = 256;

/// Intervalle entre deux Ping du pont (maintien de la connexion).
pub const PING_EVERY: Duration = Duration::from_secs(20);

/// Silence du client (aucune trame reçue, Pong compris) au-delà duquel le pont ferme la connexion
/// avec [`IDLE_CLOSE`].
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(60);

/// Code de fermeture d'un client muet (1001, « going away »), raison [`IDLE_CLOSE_REASON`].
pub const IDLE_CLOSE: u16 = 1001;

/// Raison de la fermeture [`IDLE_CLOSE`].
pub const IDLE_CLOSE_REASON: &str = "idle";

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
    id: String,
    tx: Outbox,
    rx: OutboxRx,
    kill: Arc<Notify>,
    taken: Arc<Notify>,
}

/// Réserve le créneau du client ; s'il est pris, le client précédent le perd (prise de main) :
/// ses événements vont désormais au nouveau, et sa connexion se ferme avec [`TAKEN_OVER`].
///
/// `prev` : connexion précédente présentée par une reconnexion automatique. Elle ne prend le
/// créneau que s'il est libre ou tenu par cette même connexion (socket morte que le pont n'a pas
/// encore vue), et jamais si `prev` a été remplacée par une prise de main ; sinon `None` (refus).
/// Un identifiant inconnu (autre lancement du pont, ou oublié au-delà de [`SUPERSEDED_KEEP`])
/// est donc refusé dès qu'un autre client tient le créneau.
fn claim(shared: &Arc<Shared>, prev: Option<&str>) -> Option<Conn> {
    let mut slot = shared.slot();
    if let Some(prev) = prev {
        let held_by_other = slot.as_ref().is_some_and(|c| c.id != prev);
        if held_by_other || shared.superseded().iter().any(|id| id == prev) {
            return None;
        }
    }
    if let Some(previous) = slot.take() {
        let mut superseded = shared.superseded();
        if superseded.len() == SUPERSEDED_KEEP {
            superseded.pop_front();
        }
        superseded.push_back(previous.id);
        previous.taken.notify_one();
    }
    let conn = shared.next_conn.fetch_add(1, Ordering::Relaxed);
    let id = format!("{}-{conn}", shared.instance);
    let (tx, rx) = outbox(OUT_QUEUE, OUT_BYTES);
    let kill = Arc::new(Notify::new());
    let taken = Arc::new(Notify::new());
    *slot = Some(ClientSlot {
        conn,
        id: id.clone(),
        tx: tx.clone(),
        kill: Arc::clone(&kill),
        taken: Arc::clone(&taken),
    });
    let claim = Claim {
        shared: Arc::clone(shared),
        conn,
    };
    Some(Conn {
        claim,
        id,
        tx,
        rx,
        kill,
        taken,
    })
}

/// `GET /media-analyzer/ws` (jeton vérifié par `security::guard_ws_token`) : mise à niveau en WebSocket ; un
/// client déjà connecté perd la main, sauf refus d'une reconnexion automatique (voir [`claim`] :
/// la connexion est alors fermée avec [`TAKEN_OVER`]).
pub async fn upgrade(
    State(shared): State<Arc<Shared>>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    let conn = claim(&shared, protocol_value(&headers, WS_PREV_PREFIX));
    // Le client propose `ma-bridge` et le sous-protocole du jeton : `ma-bridge` est retenu (un
    // navigateur exige qu'un des sous-protocoles proposés le soit).
    let ws = ws
        .protocols([crate::security::WS_PROTOCOL])
        .max_message_size(MAX_MESSAGE)
        .max_frame_size(MAX_MESSAGE);
    match conn {
        Some(conn) => ws.on_upgrade(move |socket| serve(shared, conn, socket)),
        None => ws.on_upgrade(|mut socket| async move {
            let _ = tokio::time::timeout(CLOSE_WAIT, close_taken_over(&mut socket)).await;
        }),
    }
}

/// Attend l'arrêt du pont.
async fn stopped(stop: &mut watch::Receiver<bool>) {
    let _ = stop.wait_for(|s| *s).await;
}

/// Connexion du client : lit ses appels, écrit réponses et événements, envoie un Ping toutes les
/// [`PING_EVERY`], jusqu'à sa fermeture, une erreur (message trop grand compris), un signal de
/// fermeture, la prise de main par un autre client (trame [`TAKEN_OVER`]), un silence de
/// [`IDLE_TIMEOUT`] (trame [`IDLE_CLOSE`]) ou l'arrêt du pont.
async fn serve(shared: Arc<Shared>, conn: Conn, mut socket: WebSocket) {
    let Conn {
        claim,
        id,
        tx,
        mut rx,
        kill,
        taken,
    } = conn;
    let mut stop = shared.stop.clone();
    // Salut d'abord : le client ne se dit connecté qu'à sa réception.
    let hello = ServerMsg::Hello {
        hello: Hello { conn: id },
    }
    .to_text();
    let mut end = tokio::select! {
        biased;
        () = taken.notified() => End::TakenOver,
        () = stopped(&mut stop) => End::Closed,
        sent = socket.send(Message::Text(hello.into())) => {
            if sent.is_ok() { End::Open } else { End::Closed }
        }
    };
    let calls = Arc::new(Semaphore::new(MAX_CALLS));
    let mut permit: Option<OwnedSemaphorePermit> = None;
    // Premier Ping une période après le salut ; un retard (pont occupé) décale les suivants.
    let mut ping = tokio::time::interval_at(Instant::now() + PING_EVERY, PING_EVERY);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut last_seen = Instant::now();
    while end == End::Open {
        // Signaux d'abord (`biased`) : une prise de main signalée en même temps qu'un autre
        // signal envoie toujours sa trame [`TAKEN_OVER`].
        tokio::select! {
            biased;
            () = taken.notified() => end = End::TakenOver,
            () = kill.notified() => end = End::Closed,
            () = stopped(&mut stop) => end = End::Closed,
            _ = ping.tick() => {
                // Pont qui ne lit plus le client (appels au plafond) : son silence ne compte pas.
                if permit.is_none() {
                    last_seen = Instant::now();
                }
                end = if last_seen.elapsed() >= IDLE_TIMEOUT {
                    End::Idle
                } else {
                    let ping = Message::Ping(Bytes::new());
                    let idle_at = last_seen + IDLE_TIMEOUT;
                    send(&mut socket, ping, &taken, &kill, &mut stop, idle_at).await
                };
            }
            // Lecture reprise : le temps passé sans lire le client ne compte pas comme silence.
            p = Arc::clone(&calls).acquire_owned(), if permit.is_none() => {
                permit = p.ok();
                last_seen = Instant::now();
            }
            // Fin du délai de silence, au plus juste (les tics de Ping ne la voient qu'au
            // suivant, jusqu'à `PING_EVERY` plus tard).
            () = tokio::time::sleep_until(last_seen + IDLE_TIMEOUT), if permit.is_some() => {
                end = End::Idle;
            }
            incoming = socket.recv(), if permit.is_some() => {
                if matches!(incoming, Some(Ok(_))) {
                    last_seen = Instant::now();
                }
                match incoming {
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
                    Some(Ok(Message::Close(_)) | Err(_)) | None => end = End::Closed,
                }
            }
            Some(out) = rx.recv() => {
                let msg = Message::Text(out.into());
                // Le pont ne lit pas le client pendant l'envoi : une grosse réponse qu'il ne lit
                // pas (onglet gelé) est abandonnée à la fin de son délai de silence, comme un
                // client muet ; elle ne retient pas la connexion au-delà.
                let idle_at = last_seen + IDLE_TIMEOUT;
                end = send(&mut socket, msg, &taken, &kill, &mut stop, idle_at).await;
            }
        }
    }
    // Le créneau est libéré avant la fermeture de la socket : un client qui a vu la connexion se
    // fermer peut se reconnecter aussitôt.
    drop(claim);
    let closing = match end {
        End::TakenOver => Some((TAKEN_OVER, TAKEN_OVER_REASON)),
        End::Idle => Some((IDLE_CLOSE, IDLE_CLOSE_REASON)),
        End::Open | End::Closed => None,
    };
    if let Some((code, reason)) = closing {
        let _ = tokio::time::timeout(CLOSE_WAIT, close_with(&mut socket, code, reason)).await;
    }
    drop(socket);
}

/// Issue d'une connexion, ou d'un envoi ([`send`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    /// Toujours ouverte (envoi réussi).
    Open,
    /// Fermée sans trame du pont : client parti, erreur, signal `kill`, arrêt du pont.
    Closed,
    /// Un autre client a pris la main : trame [`TAKEN_OVER`].
    TakenOver,
    /// Client muet depuis [`IDLE_TIMEOUT`] : trame [`IDLE_CLOSE`].
    Idle,
}

/// Envoie `msg`, interruptible : un client qui ne lit plus ne retient ni l'arrêt, ni une prise de
/// main, ni la fermeture pour silence (à `idle_at`, fin de son délai de silence : le pont ne lit
/// pas le client pendant l'envoi).
async fn send(
    socket: &mut WebSocket,
    msg: Message,
    taken: &Notify,
    kill: &Notify,
    stop: &mut watch::Receiver<bool>,
    idle_at: Instant,
) -> End {
    tokio::select! {
        biased;
        () = taken.notified() => End::TakenOver,
        () = kill.notified() => End::Closed,
        () = stopped(stop) => End::Closed,
        sent = socket.send(msg) => if sent.is_ok() { End::Open } else { End::Closed },
        () = tokio::time::sleep_until(idle_at) => End::Idle,
    }
}

/// Ferme la connexion d'un client remplacé : trame [`TAKEN_OVER`] (il apprend pourquoi et ne se
/// reconnecte pas de lui-même), puis lecture jusqu'à sa réponse (poignée de fermeture complète,
/// RFC 6455 §7.1.1). Sans elle, des messages du client encore non lus font clore la connexion TCP
/// par un `RST` : fermeture brutale côté navigateur (`wasClean` faux), au risque d'y perdre la
/// trame (une fermeture vue `1006` relancerait la reconnexion automatique).
async fn close_taken_over(socket: &mut WebSocket) {
    close_with(socket, TAKEN_OVER, TAKEN_OVER_REASON).await;
}

/// Envoie la trame de fermeture `code` (`reason`), puis lit jusqu'à la réponse du client (voir
/// [`close_taken_over`]).
async fn close_with(socket: &mut WebSocket, code: u16, reason: &str) {
    let frame = CloseFrame {
        code,
        reason: reason.into(),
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
