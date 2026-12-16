//! Routes `/media-analyzer/bytes/…` : méthodes de `EngineByteMethods`, octets bruts hors JSON.
//! 200 : corps (pixels : plans bout à bout dans l'ordre de `FrameDescriptor.planes`) ; 204 :
//! pixels du ticket plus gardés ; 409 : `ApiError` de la méthode, en JSON ; 400 : requête que le
//! répartiteur ne relit pas (`BridgeError`). Même forme que les URL `frame://` de M6b.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use ma_engine::api::dispatch::{DispatchError, call_bytes};
use serde_json::{Value, json};

use crate::protocol::BridgeError;
use crate::server::Shared;

/// `GET /bytes/frame_pixels/{session}/{ticket}`.
pub async fn frame_pixels(
    State(shared): State<Arc<Shared>>,
    Path((session, ticket)): Path<(u64, u64)>,
) -> Response {
    let request = json!({ "session": session, "ticket": ticket });
    serve(&shared, "frame_pixels", request).await
}

/// `GET /bytes/syntax_bytes/{session}/{video}/{decode_idx}`.
pub async fn syntax_bytes(
    State(shared): State<Arc<Shared>>,
    Path((session, video, decode_idx)): Path<(u64, u64, u64)>,
) -> Response {
    let request = json!({ "session": session, "video": video, "decode_idx": decode_idx });
    serve(&shared, "syntax_bytes", request).await
}

/// Appelle la méthode d'octets sur `spawn_blocking` et rend sa réponse HTTP.
async fn serve(shared: &Arc<Shared>, method: &'static str, request: Value) -> Response {
    let engine = Arc::clone(&shared.engine);
    let result = tokio::task::spawn_blocking(move || {
        call_bytes(&engine, method, request).map(|body| {
            body.map(|b| {
                let mut out = Vec::with_capacity(b.len());
                b.write_to(&mut out);
                out
            })
        })
    })
    .await;
    respond(result)
}

/// Réponse HTTP d'un appel d'octets ; 500 si l'appel n'a pas abouti (panique du moteur pendant
/// la méthode) : la connexion reste servie, l'interface y voit un échec de transport.
fn respond(
    result: Result<Result<Option<Vec<u8>>, DispatchError>, tokio::task::JoinError>,
) -> Response {
    match result {
        Ok(Ok(Some(body))) => {
            ([(header::CONTENT_TYPE, "application/octet-stream")], body).into_response()
        }
        Ok(Ok(None)) => StatusCode::NO_CONTENT.into_response(),
        Ok(Err(DispatchError::Api(e))) => (StatusCode::CONFLICT, Json(e)).into_response(),
        Ok(Err(e)) => (
            StatusCode::BAD_REQUEST,
            Json(BridgeError::from_dispatch(&e)),
        )
            .into_response(),
        Err(e) => {
            eprintln!("ma-bridge : appel d'octets du moteur interrompu : {e}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Revue finale M6a R-m7 : un appel d'octets qui panique répond 500 au lieu de faire paniquer
    /// le gestionnaire de la route.
    #[tokio::test]
    async fn interrupted_byte_call_answers_500() {
        let err = tokio::task::spawn_blocking(|| -> Result<Option<Vec<u8>>, DispatchError> {
            panic!("panique simulée du moteur")
        })
        .await
        .unwrap_err();
        assert_eq!(
            respond(Err(err)).status(),
            StatusCode::INTERNAL_SERVER_ERROR
        );
        assert_eq!(respond(Ok(Ok(None))).status(), StatusCode::NO_CONTENT);
    }
}
