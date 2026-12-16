//! Protocole `frame://` : méthodes de `EngineByteMethods` par
//! `frame://localhost/<méthode>?q=<requête JSON encodée>` (mêmes noms que `/bytes/<méthode>`
//! du pont), servies par `call_bytes`.
//!
//! La réponse est **toujours 200** : `WebKitGTK` rend toute autre réponse d'un protocole maison en
//! `TypeError: Load failed`, sans corps ni statut lisibles (spike, §3.3). L'état est dans
//! l'en-tête [`STATUS_HEADER`] :
//! - `ok` : corps = octets (pixels : plans bout à bout dans l'ordre de `FrameDescriptor.planes`) ;
//! - `not-ready` : corps vide (pixels du ticket plus gardés ; `null` côté interface) ;
//! - `error` : corps JSON, `ApiError` de la méthode (clé `type`) ou erreur de transport
//!   `{ kind, detail }` (clé `kind`), mêmes formes que les réponses 409 et 400 du pont.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use ma_engine::Engine;
use ma_engine::api::dispatch::{DispatchError, call_bytes};
use serde_json::Value;
use tauri::http::{Response, header};

use crate::MAIN_WINDOW;
use crate::commands::{ErrorKind, TransportError};

/// En-tête de l'état d'une réponse de `frame://` : `ok`, `not-ready` ou `error`.
pub const STATUS_HEADER: &str = "x-ma-status";

/// Réponse de `frame://` pour `uri` (URL complète).
///
/// # Panics
/// Jamais en pratique : `ApiError` et les erreurs de transport se sérialisent toujours.
#[must_use]
pub fn respond(engine: &Engine, uri: &str) -> Response<Vec<u8>> {
    let (method, request) = match parse(uri) {
        Ok(parsed) => parsed,
        Err(e) => return error(&e),
    };
    match call_bytes(engine, &method, request) {
        Ok(Some(body)) => {
            let mut out = Vec::with_capacity(body.len());
            body.write_to(&mut out);
            reply("ok", "application/octet-stream", out)
        }
        Ok(None) => reply("not-ready", "application/octet-stream", Vec::new()),
        Err(DispatchError::Api(e)) => {
            let body = serde_json::to_vec(&e).expect("ApiError sérialisable en JSON");
            reply("error", "application/json", body)
        }
        Err(e) => error(&TransportError::from_dispatch(&e)),
    }
}

/// Réponse du gestionnaire du protocole : [`respond`] pour la fenêtre de l'application, une
/// erreur de transport pour toute autre vue ou si le moteur a été lâché (sortie) ; une panique
/// du moteur pendant l'appel devient une erreur de transport (`other`) au lieu d'une réponse
/// perdue.
pub(crate) fn serve(engine: Option<&Engine>, webview: &str, uri: &str) -> Response<Vec<u8>> {
    if webview != MAIN_WINDOW {
        return error(&TransportError::new(
            ErrorKind::BadRequest,
            format!("frame:// refusé hors de la fenêtre de l'application ({webview})"),
        ));
    }
    match engine {
        Some(engine) => guarded(|| respond(engine, uri)),
        None => error(&crate::stopped()),
    }
}

/// [`serve`] sur un fil bloquant (l'appel peut attendre le moteur), réponse passée à `respond`.
pub(crate) fn serve_blocking(
    engine: Option<Arc<Engine>>,
    webview: String,
    uri: String,
    respond: impl FnOnce(Response<Vec<u8>>) + Send + 'static,
) {
    tauri::async_runtime::spawn_blocking(move || {
        respond(serve(engine.as_deref(), &webview, &uri));
    });
}

/// Réponse de `f` ; une panique devient une erreur de transport `other`.
fn guarded(f: impl FnOnce() -> Response<Vec<u8>>) -> Response<Vec<u8>> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| {
        error(&TransportError::new(
            ErrorKind::Other,
            "appel d'octets du moteur interrompu".into(),
        ))
    })
}

/// Méthode (chemin sans `/`) et requête (paramètre `q`, JSON) de `uri`.
fn parse(uri: &str) -> Result<(String, Value), TransportError> {
    let url =
        tauri::Url::parse(uri).map_err(|e| TransportError::bad_message(format!("URL : {e}")))?;
    let method = url.path().trim_start_matches('/').to_owned();
    let q = url
        .query_pairs()
        .find_map(|(k, v)| (k == "q").then_some(v))
        .ok_or_else(|| TransportError::bad_message("paramètre q absent"))?;
    let request = serde_json::from_str(&q).map_err(TransportError::bad_message)?;
    Ok((method, request))
}

/// Réponse `error` portant `e` en JSON.
fn error(e: &TransportError) -> Response<Vec<u8>> {
    let body = serde_json::to_vec(e).expect("erreur de transport sérialisable en JSON");
    reply("error", "application/json", body)
}

/// Réponse 200 d'état `status`. `frame://` est une autre origine que la page
/// ([`APP_ORIGIN`](crate::APP_ORIGIN)) : l'en-tête d'état doit être exposé, et seule cette
/// origine est admise.
fn reply(status: &str, content_type: &str, body: Vec<u8>) -> Response<Vec<u8>> {
    Response::builder()
        .status(200)
        .header(STATUS_HEADER, status)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, crate::APP_ORIGIN)
        .header(header::ACCESS_CONTROL_EXPOSE_HEADERS, STATUS_HEADER)
        .body(body)
        .expect("en-têtes valides")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{engine, first_frame, open_ts_ref};
    use serde_json::json;

    fn uri(method: &str, request: &Value) -> String {
        let q: String = tauri::Url::parse("frame://localhost/x")
            .unwrap()
            .query_pairs_mut()
            .append_pair("q", &request.to_string())
            .finish()
            .to_string();
        q.replace("/x?", &format!("/{method}?"))
    }

    fn status(r: &Response<Vec<u8>>) -> &str {
        r.headers()[STATUS_HEADER].to_str().unwrap()
    }

    fn json_body(r: &Response<Vec<u8>>) -> Value {
        serde_json::from_slice(r.body()).unwrap_or_else(|e| panic!("corps JSON : {e}"))
    }

    #[test]
    fn frame_protocol_is_always_200() {
        let (engine, events, _config) = engine();
        // Méthode inconnue : erreur de transport `unknown_method`.
        let r = respond(&engine, &uri("nope", &json!({})));
        assert_eq!(r.status(), 200);
        assert_eq!(status(&r), "error");
        assert_eq!(json_body(&r)["kind"], "unknown_method");
        // Méthode JSON : pas une méthode d'octets.
        let r = respond(&engine, &uri("session", &json!({})));
        assert_eq!((r.status().as_u16(), status(&r)), (200, "error"));
        assert_eq!(json_body(&r)["kind"], "unknown_method");
        // Requête illisible : `bad_request`, sous trois formes.
        for bad in [
            "frame://localhost/frame_pixels?q=%7Bpas-du-json",
            "frame://localhost/frame_pixels",
            "pas une url",
        ] {
            let r = respond(&engine, bad);
            assert_eq!((r.status().as_u16(), status(&r)), (200, "error"), "{bad}");
            assert_eq!(json_body(&r)["kind"], "bad_request", "{bad}");
        }
        let r = respond(&engine, &uri("frame_pixels", &json!({ "session": 1 })));
        assert_eq!((r.status().as_u16(), status(&r)), (200, "error"));
        assert_eq!(json_body(&r)["kind"], "bad_request");
        // Erreur de la méthode : `ApiError` (aucune session ouverte).
        let r = respond(
            &engine,
            &uri("frame_pixels", &json!({ "session": 1, "ticket": 1 })),
        );
        assert_eq!((r.status().as_u16(), status(&r)), (200, "error"));
        assert!(json_body(&r)["type"].is_string(), "{}", json_body(&r));

        let (session, video) = open_ts_ref(&engine, &events);
        let ticket = first_frame(&engine, &events, session, video);
        // Pixels plus gardés (ticket inconnu) : `not-ready`, corps vide.
        let r = respond(
            &engine,
            &uri(
                "frame_pixels",
                &json!({ "session": session, "ticket": 999_999 }),
            ),
        );
        assert_eq!((r.status().as_u16(), status(&r)), (200, "not-ready"));
        assert_eq!(r.body().len(), 0);
        // Pixels du ticket : `ok`, octets.
        let r = respond(
            &engine,
            &uri(
                "frame_pixels",
                &json!({ "session": session, "ticket": ticket }),
            ),
        );
        assert_eq!((r.status().as_u16(), status(&r)), (200, "ok"));
        assert_ne!(r.body().len(), 0);
        assert_eq!(r.headers()["content-type"], "application/octet-stream");
        assert_eq!(r.headers()["access-control-expose-headers"], STATUS_HEADER);
    }

    #[test]
    fn frame_uri_matches_bridge_bytes() {
        let (engine, events, _config) = engine();
        let (session, video) = open_ts_ref(&engine, &events);
        let ticket = first_frame(&engine, &events, session, video);
        let request = json!({ "session": session, "ticket": ticket });
        let expected = {
            let b = call_bytes(&engine, "frame_pixels", request.clone())
                .unwrap()
                .unwrap();
            let mut out = Vec::new();
            b.write_to(&mut out);
            out
        };
        let r = respond(&engine, &uri("frame_pixels", &request));
        assert_eq!(status(&r), "ok");
        assert_eq!(r.body(), &expected);
        // Même chose par le gestionnaire du protocole (fil bloquant), pour la fenêtre de
        // l'application.
        let (tx, rx) = std::sync::mpsc::channel();
        serve_blocking(
            Some(Arc::clone(&engine)),
            MAIN_WINDOW.into(),
            uri("frame_pixels", &request),
            move |r| tx.send(r).unwrap(),
        );
        let r = rx.recv_timeout(std::time::Duration::from_secs(30)).unwrap();
        assert_eq!(r.body(), &expected);
    }

    /// Revue de la tâche 1 : `frame://` ne répond qu'à l'origine de l'application.
    #[test]
    fn frame_responses_allow_only_the_app_origin() {
        let r = error(&TransportError::bad_message("x"));
        assert_eq!(
            r.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
            crate::APP_ORIGIN
        );
        assert_eq!(crate::APP_ORIGIN, "tauri://localhost");
    }

    #[test]
    fn a_panic_during_the_call_is_a_transport_error() {
        let r = guarded(|| panic!("panique simulée du moteur"));
        assert_eq!((r.status().as_u16(), status(&r)), (200, "error"));
        assert_eq!(json_body(&r)["kind"], "other");
    }

    #[test]
    fn frame_protocol_is_refused_outside_the_main_window() {
        let (engine, _events, _config) = engine();
        let r = serve(Some(&engine), "autre", &uri("frame_pixels", &json!({})));
        assert_eq!((r.status().as_u16(), status(&r)), (200, "error"));
        assert_eq!(json_body(&r)["kind"], "bad_request");
        // Moteur lâché à la sortie : erreur de transport, jamais une réponse perdue.
        let r = serve(None, MAIN_WINDOW, &uri("frame_pixels", &json!({})));
        assert_eq!((r.status().as_u16(), status(&r)), (200, "error"));
        assert_eq!(json_body(&r)["kind"], "other");
    }
}
