//! Routes `/bytes/…` : méthodes de `EngineByteMethods`, octets bruts hors JSON. 200 : corps
//! (pixels : plans bout à bout dans l'ordre de `FrameDescriptor.planes`) ; 204 : pixels du ticket
//! plus gardés ; 409 : `ApiError` de la méthode, en JSON ; 400 : requête que le répartiteur ne
//! relit pas (`BridgeError`). Même forme que les URL `frame://` de M6b.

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
    .await
    .expect("appel d'octets du moteur");
    match result {
        Ok(Some(body)) => {
            ([(header::CONTENT_TYPE, "application/octet-stream")], body).into_response()
        }
        Ok(None) => StatusCode::NO_CONTENT.into_response(),
        Err(DispatchError::Api(e)) => (StatusCode::CONFLICT, Json(e)).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(BridgeError::from_dispatch(&e)),
        )
            .into_response(),
    }
}
