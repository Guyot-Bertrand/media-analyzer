//! Contrôles d'accès du pont, appliqués à toutes les routes avant leur traitement :
//!
//! - `Host` doit être l'adresse du pont (`127.0.0.1:<port>`) ou celle de l'origine Vite donnée
//!   par `--dev-origin` (proxy de développement) : refus 403 sinon (rebinding DNS) ;
//! - `Origin`, quand il est présent, doit être `http://127.0.0.1:<port>` ou l'origine Vite :
//!   refus 403 sinon (autre page du navigateur). Absent, il n'est pas exigé : un navigateur
//!   l'envoie toujours sur un WebSocket et sur une requête d'une autre origine, son absence
//!   désigne donc un client hors navigateur ou une requête de même origine ;
//! - jeton : pour `/ws`, sous-protocole `ma-token.<jeton>` de `Sec-WebSocket-Protocol` (celui du
//!   navigateur : le jeton n'apparaît pas dans l'URL) ou paramètre `token` (clients hors
//!   navigateur, tests) ; en-tête `x-ma-token` pour `/bytes/…` et `/host/…` ; comparé en temps
//!   constant ; refus 401 sinon. Les fichiers statiques n'en demandent pas. Jeton désactivé
//!   (`Auth::Disabled`, binaire installé par défaut) : ces gardes laissent tout passer, `Host` et
//!   `Origin` restent contrôlés.

use std::fmt::Write as _;
use std::io::Read;
use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::server::Shared;

/// Sous-protocole WebSocket retenu par le pont (le client le propose avec celui du jeton).
pub const WS_PROTOCOL: &str = "ma-bridge";

/// Préfixe du sous-protocole qui porte le jeton (`ma-token.<jeton hexadécimal>`).
pub const WS_TOKEN_PREFIX: &str = "ma-token.";

/// Taille du jeton tiré au lancement, en octets (64 caractères hexadécimaux).
pub const TOKEN_BYTES: usize = 32;

/// En-tête du jeton des routes HTTP.
pub const TOKEN_HEADER: &str = "x-ma-token";

/// Ce que le contrôle accepte : valeurs exactes de `Host` et `Origin`, jeton (`None` : aucun
/// jeton exigé).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Access {
    pub hosts: Vec<String>,
    pub origins: Vec<String>,
    pub token: Option<String>,
}

impl Access {
    /// Règles d'un pont écoutant sur `port`, avec l'origine Vite facultative (`http://hôte:port`,
    /// sans chemin).
    pub fn new(
        port: u16,
        dev_origin: Option<&str>,
        token: Option<String>,
    ) -> std::io::Result<Access> {
        let mut hosts = vec![format!("127.0.0.1:{port}")];
        let mut origins = vec![format!("http://127.0.0.1:{port}")];
        if let Some(origin) = dev_origin {
            let origin = origin.trim_end_matches('/');
            let authority = origin
                .strip_prefix("http://")
                .filter(|a| !a.is_empty() && !a.contains('/'))
                .ok_or_else(|| {
                    std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        format!("origine de développement invalide : « {origin} » (http://hôte:port attendu)"),
                    )
                })?;
            hosts.push(authority.to_owned());
            origins.push(origin.to_owned());
        }
        Ok(Access {
            hosts,
            origins,
            token,
        })
    }

    /// Refus selon `Host` et `Origin` (toutes les routes), `None` si la requête passe.
    fn site_refusal(&self, headers: &HeaderMap) -> Option<StatusCode> {
        let host = headers.get(header::HOST).and_then(|h| h.to_str().ok());
        if !host.is_some_and(|h| self.hosts.iter().any(|a| a == h)) {
            return Some(StatusCode::FORBIDDEN);
        }
        if let Some(origin) = headers.get(header::ORIGIN) {
            let ok = origin
                .to_str()
                .is_ok_and(|o| self.origins.iter().any(|a| a == o));
            if !ok {
                return Some(StatusCode::FORBIDDEN);
            }
        }
        None
    }

    /// Refus selon le jeton donné (401 s'il manque ou diffère) ; aucun si le jeton est désactivé.
    fn token_refusal(&self, given: Option<&str>) -> Option<StatusCode> {
        let Some(token) = &self.token else {
            return None;
        };
        if given.is_some_and(|t| same_secret(t.as_bytes(), token.as_bytes())) {
            None
        } else {
            Some(StatusCode::UNAUTHORIZED)
        }
    }
}

/// Valeur du paramètre `token` d'une chaîne de requête (le jeton est hexadécimal : aucun
/// décodage d'URL n'est nécessaire ; un jeton encodé ne correspond simplement pas).
fn query_token(query: Option<&str>) -> Option<&str> {
    query?.split('&').find_map(|kv| kv.strip_prefix("token="))
}

/// Jeton porté par un sous-protocole `ma-token.<jeton>` de `Sec-WebSocket-Protocol`.
fn protocol_token(headers: &HeaderMap) -> Option<&str> {
    protocol_value(headers, WS_TOKEN_PREFIX)
}

/// Valeur du premier sous-protocole `<prefix><valeur>` de `Sec-WebSocket-Protocol`.
pub(crate) fn protocol_value<'a>(headers: &'a HeaderMap, prefix: &str) -> Option<&'a str> {
    headers
        .get_all(header::SEC_WEBSOCKET_PROTOCOL)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .find_map(|p| p.trim().strip_prefix(prefix))
}

/// Égalité de deux secrets en temps constant (pour une longueur donnée : la longueur du jeton
/// n'est pas secrète).
#[must_use]
pub fn same_secret(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Jeton aléatoire du lancement : [`TOKEN_BYTES`] octets de `/dev/urandom`, en hexadécimal.
pub fn random_token() -> std::io::Result<String> {
    let mut bytes = [0u8; TOKEN_BYTES];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes
        .iter()
        .fold(String::with_capacity(2 * TOKEN_BYTES), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        }))
}

/// Rend `next` sauf refus.
async fn pass(refusal: Option<StatusCode>, req: Request, next: Next) -> Response {
    match refusal {
        Some(status) => status.into_response(),
        None => next.run(req).await,
    }
}

/// Couche de toutes les routes (statiques comprises) : `Host` et `Origin`.
pub(crate) async fn guard_site(
    State(shared): State<Arc<Shared>>,
    req: Request,
    next: Next,
) -> Response {
    let refusal = shared.access.site_refusal(req.headers());
    pass(refusal, req, next).await
}

/// Couche de `/ws` : jeton en sous-protocole `ma-token.<jeton>`, sinon en paramètre `token`.
pub(crate) async fn guard_query_token(
    State(shared): State<Arc<Shared>>,
    req: Request,
    next: Next,
) -> Response {
    let given = protocol_token(req.headers()).or_else(|| query_token(req.uri().query()));
    let refusal = shared.access.token_refusal(given);
    pass(refusal, req, next).await
}

/// Couche de `/bytes/…` et `/host/…` : jeton en en-tête `x-ma-token`.
pub(crate) async fn guard_header_token(
    State(shared): State<Arc<Shared>>,
    req: Request,
    next: Next,
) -> Response {
    let given = req
        .headers()
        .get(TOKEN_HEADER)
        .and_then(|t| t.to_str().ok());
    let refusal = shared.access.token_refusal(given);
    pass(refusal, req, next).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn headers(host: Option<&str>, origin: Option<&str>, token: Option<&str>) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (name, v) in [("host", host), ("origin", origin), (TOKEN_HEADER, token)] {
            if let Some(v) = v {
                h.insert(name, HeaderValue::from_str(v).unwrap());
            }
        }
        h
    }

    #[test]
    fn access_rules_check_host_origin_and_token() {
        let a = Access::new(8000, Some("http://127.0.0.1:5173/"), Some("ab".into())).unwrap();
        assert_eq!(a.hosts, ["127.0.0.1:8000", "127.0.0.1:5173"]);
        assert_eq!(
            a.origins,
            ["http://127.0.0.1:8000", "http://127.0.0.1:5173"]
        );
        let ok = Some("127.0.0.1:8000");
        let site = |host, origin| a.site_refusal(&headers(host, origin, None));
        assert_eq!(site(ok, None), None);
        assert_eq!(site(ok, Some("http://127.0.0.1:5173")), None);
        assert_eq!(
            site(Some("127.0.0.1:5173"), Some("http://127.0.0.1:8000")),
            None
        );
        assert_eq!(site(None, None), Some(StatusCode::FORBIDDEN));
        assert_eq!(
            site(Some("localhost:8000"), None),
            Some(StatusCode::FORBIDDEN)
        );
        assert_eq!(site(ok, Some("null")), Some(StatusCode::FORBIDDEN));
        assert_eq!(a.token_refusal(Some("ab")), None);
        assert_eq!(a.token_refusal(Some("ac")), Some(StatusCode::UNAUTHORIZED));
        assert_eq!(a.token_refusal(None), Some(StatusCode::UNAUTHORIZED));
        // Jeton désactivé : tout passe (le contrôle du site reste, voir `site_refusal`).
        let open = Access::new(8000, None, None).unwrap();
        assert_eq!(open.token_refusal(None), None);
        assert_eq!(open.token_refusal(Some("ab")), None);
        assert_eq!(query_token(Some("x=1&token=ab")), Some("ab"));
        assert_eq!(query_token(Some("x=1")), None);
        assert_eq!(query_token(None), None);
        // Revue finale M6a C-m8 : jeton porté par un sous-protocole.
        let mut h = HeaderMap::new();
        h.insert(
            header::SEC_WEBSOCKET_PROTOCOL,
            HeaderValue::from_static("ma-bridge, ma-token.ab"),
        );
        assert_eq!(protocol_token(&h), Some("ab"));
        assert_eq!(protocol_token(&HeaderMap::new()), None);
        for bad in [
            "127.0.0.1:5173",
            "https://127.0.0.1:5173",
            "http://",
            "http://a/b",
        ] {
            assert!(Access::new(1, Some(bad), None).is_err(), "{bad}");
        }
        assert_eq!(Access::new(1, None, None).unwrap().hosts, ["127.0.0.1:1"]);
    }

    #[test]
    fn secrets_compare_whole_values() {
        assert!(same_secret(b"abc", b"abc"));
        assert!(!same_secret(b"abc", b"abd"));
        assert!(!same_secret(b"abc", b"ab"));
        let t = random_token().unwrap();
        assert_eq!(t.len(), 2 * TOKEN_BYTES);
        assert!(t.bytes().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(t, random_token().unwrap());
    }
}
