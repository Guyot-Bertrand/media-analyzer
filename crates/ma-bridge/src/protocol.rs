//! Messages du WebSocket du pont. Client → pont : [`ClientMsg`] (`{ id, method, request }`).
//! Pont → client : [`ServerMsg`], d'abord le salut `{ hello: { conn } }` (identifiant de la
//! connexion, voir `ws`), puis des réponses portant l'`id` de leur appel (`{ id, ok }`,
//! `{ id, error: ApiError }`, `{ id, bridge_error }`) et des événements (`{ event }`). Les réponses
//! arrivent dans l'ordre où les appels finissent, pas dans celui des demandes : l'`id` les relie.

use ma_engine::api::dispatch::DispatchError;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Appel du client : méthode de `EngineMethods` et sa requête JSON.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ClientMsg {
    pub id: u64,
    pub method: String,
    pub request: Value,
}

/// Message du pont vers le client.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum ServerMsg {
    /// Réponse de la méthode.
    Ok { id: u64, ok: Value },
    /// Erreur de la méthode : l'`ApiError` du contrat, structurée (ses textes passent par Fluent
    /// côté interface).
    Err { id: u64, error: Value },
    /// Appel que le pont n'a pas pu transmettre au moteur.
    Bridge { id: u64, bridge_error: BridgeError },
    /// Événement du moteur (`Event` du contrat).
    Event { event: Value },
    /// Premier message d'une connexion acceptée : son identifiant, que le client présente à sa
    /// reconnexion automatique (sous-protocole `ma-prev.<conn>`).
    Hello { hello: Hello },
}

/// Contenu du salut [`ServerMsg::Hello`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Hello {
    /// Identifiant de la connexion, unique d'un lancement du pont à l'autre.
    pub conn: String,
}

/// Erreur du pont (hors contrat) : l'appel n'a pas atteint de méthode du moteur.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BridgeError {
    pub kind: BridgeErrorKind,
    /// Phrase courte en français, pour le journal du développeur (jamais montrée telle quelle).
    pub detail: String,
}

/// Nature d'une [`BridgeError`] (`TransportFailure` côté interface).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BridgeErrorKind {
    /// Méthode absente de `EngineMethods`.
    UnknownMethod,
    /// Message ou requête qui ne se relit pas.
    BadRequest,
    /// Méthode de `EngineByteMethods` appelée par le WebSocket (elle se lit par
    /// `/media-analyzer/bytes/…`).
    BytesMethod,
}

impl ServerMsg {
    /// Réponse à l'appel `id` d'après le résultat du répartiteur.
    ///
    /// # Panics
    /// Jamais en pratique : `ApiError` se sérialise toujours (clés de chaînes, garanti par les
    /// tests du contrat).
    #[must_use]
    pub fn reply(id: u64, result: Result<Value, DispatchError>) -> ServerMsg {
        match result {
            Ok(ok) => ServerMsg::Ok { id, ok },
            Err(DispatchError::Api(e)) => ServerMsg::Err {
                id,
                error: serde_json::to_value(e).expect("ApiError sérialisable en JSON"),
            },
            Err(e) => ServerMsg::Bridge {
                id,
                bridge_error: BridgeError::from_dispatch(&e),
            },
        }
    }

    /// Texte JSON du message.
    ///
    /// # Panics
    /// Jamais en pratique : le message n'est fait que de valeurs JSON et de chaînes.
    #[must_use]
    pub fn to_text(&self) -> String {
        serde_json::to_string(self).expect("message du pont sérialisable en JSON")
    }
}

impl BridgeError {
    /// Erreur du pont pour un échec du répartiteur autre qu'une erreur de la méthode
    /// ([`DispatchError::Api`] se transmet structurée, voir [`ServerMsg::reply`]).
    #[must_use]
    pub fn from_dispatch(e: &DispatchError) -> BridgeError {
        let kind = match e {
            DispatchError::UnknownMethod(_) => BridgeErrorKind::UnknownMethod,
            DispatchError::BytesMethod(_) => BridgeErrorKind::BytesMethod,
            DispatchError::BadRequest { .. } | DispatchError::Api(_) => BridgeErrorKind::BadRequest,
        };
        BridgeError {
            kind,
            detail: e.to_string(),
        }
    }

    /// Message illisible (JSON invalide ou champs manquants).
    #[must_use]
    pub fn bad_message(detail: impl std::fmt::Display) -> BridgeError {
        BridgeError {
            kind: BridgeErrorKind::BadRequest,
            detail: format!("message mal formé : {detail}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ma_engine::api::ApiError;
    use serde_json::json;

    #[test]
    fn replies_serialize_to_the_bridge_protocol() {
        let ok = ServerMsg::reply(1, Ok(json!({"a": 1})));
        assert_eq!(
            serde_json::to_value(&ok).unwrap(),
            json!({"id": 1, "ok": {"a": 1}})
        );
        let api = ServerMsg::reply(2, Err(DispatchError::Api(ApiError::NoSession)));
        assert_eq!(
            serde_json::to_value(&api).unwrap(),
            json!({"id": 2, "error": {"type": "no_session"}})
        );
        let cases = [
            (DispatchError::UnknownMethod("x".into()), "unknown_method"),
            (DispatchError::BytesMethod("frame_pixels"), "bytes_method"),
            (
                DispatchError::BadRequest {
                    method: "jobs",
                    detail: "session: missing".into(),
                },
                "bad_request",
            ),
        ];
        for (e, kind) in cases {
            let detail = e.to_string();
            let v = serde_json::to_value(ServerMsg::reply(3, Err(e))).unwrap();
            assert_eq!(
                v,
                json!({"id": 3, "bridge_error": {"kind": kind, "detail": detail}})
            );
        }
        // Une erreur de la méthode passée seule à `from_dispatch` reste une erreur de requête.
        assert_eq!(
            BridgeError::from_dispatch(&DispatchError::Api(ApiError::NoSession)).kind,
            BridgeErrorKind::BadRequest
        );
        let ev = ServerMsg::Event {
            event: json!({"type": "resync"}),
        };
        assert_eq!(ev.to_text(), r#"{"event":{"type":"resync"}}"#);
        assert_eq!(
            BridgeError::bad_message("eof").detail,
            "message mal formé : eof"
        );
    }

    #[test]
    fn client_messages_need_id_method_and_request() {
        let m: ClientMsg =
            serde_json::from_str(r#"{"id":4,"method":"settings","request":{}}"#).unwrap();
        assert_eq!(
            m,
            ClientMsg {
                id: 4,
                method: "settings".into(),
                request: json!({})
            }
        );
        assert!(serde_json::from_str::<ClientMsg>(r#"{"id":4,"method":"settings"}"#).is_err());
    }
}
