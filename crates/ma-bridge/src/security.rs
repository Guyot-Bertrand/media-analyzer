//! Contrôles d'accès du pont, appliqués à toutes les routes avant leur traitement :
//!
//! - `Host` doit être l'adresse du pont (`127.0.0.1:<port>`) ou celle de l'origine Vite donnée
//!   par `--dev-origin` (proxy de développement) : refus 403 sinon (rebinding DNS) ;
//! - `Origin`, quand il est présent, doit être `http://127.0.0.1:<port>` ou l'origine Vite :
//!   refus 403 sinon (autre page du navigateur). Absent, il n'est pas exigé : un navigateur
//!   l'envoie toujours sur un WebSocket et sur une requête d'une autre origine, son absence
//!   désigne donc un client hors navigateur ou une requête de même origine ;
//! - jeton : paramètre `token` pour `/ws`, en-tête `x-ma-token` pour `/bytes/…` et `/host/…`,
//!   comparé en temps constant ; refus 401 sinon. Les fichiers statiques n'en demandent pas.

use std::fmt::Write as _;
use std::io::Read;
use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::server::Shared;

/// Taille du jeton tiré au lancement, en octets (64 caractères hexadécimaux).
pub const TOKEN_BYTES: usize = 32;

/// En-tête du jeton des routes HTTP.
pub const TOKEN_HEADER: &str = "x-ma-token";

/// Ce que le contrôle accepte : valeurs exactes de `Host` et `Origin`, jeton.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Access {
    pub hosts: Vec<String>,
    pub origins: Vec<String>,
    pub token: String,
}

impl Access {
    /// Règles d'un pont écoutant sur `port`, avec l'origine Vite facultative (`http://hôte:port`,
    /// sans chemin).
    pub fn new(port: u16, dev_origin: Option<&str>, token: String) -> std::io::Result<Access> {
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

    /// Statut de refus de la requête, `None` si elle passe.
    fn refusal(&self, path: &str, query: Option<&str>, headers: &HeaderMap) -> Option<StatusCode> {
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
        let given = if path == "/ws" {
            query_token(query)
        } else if path.starts_with("/bytes/") || path.starts_with("/host/") {
            headers
                .get(TOKEN_HEADER)
                .and_then(|t| t.to_str().ok())
                .map(str::to_owned)
        } else {
            return None;
        };
        if given.is_some_and(|t| same_secret(t.as_bytes(), self.token.as_bytes())) {
            None
        } else {
            Some(StatusCode::UNAUTHORIZED)
        }
    }
}

/// Valeur du paramètre `token` d'une chaîne de requête (le jeton est hexadécimal : aucun
/// décodage d'URL n'est nécessaire ; un jeton encodé ne correspond simplement pas).
fn query_token(query: Option<&str>) -> Option<String> {
    query?
        .split('&')
        .find_map(|kv| kv.strip_prefix("token="))
        .map(str::to_owned)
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

/// Couche de contrôle de toutes les routes.
pub(crate) async fn guard(State(shared): State<Arc<Shared>>, req: Request, next: Next) -> Response {
    let refusal = shared
        .access
        .refusal(req.uri().path(), req.uri().query(), req.headers());
    match refusal {
        Some(status) => status.into_response(),
        None => next.run(req).await,
    }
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
        let a = Access::new(8000, Some("http://127.0.0.1:5173/"), "ab".into()).unwrap();
        assert_eq!(a.hosts, ["127.0.0.1:8000", "127.0.0.1:5173"]);
        assert_eq!(
            a.origins,
            ["http://127.0.0.1:8000", "http://127.0.0.1:5173"]
        );
        let ok = Some("127.0.0.1:8000");
        // Fichiers statiques : ni jeton ni origine exigés, mais l'hôte l'est.
        assert_eq!(a.refusal("/", None, &headers(ok, None, None)), None);
        assert_eq!(
            a.refusal("/", None, &headers(None, None, None)),
            Some(StatusCode::FORBIDDEN)
        );
        assert_eq!(
            a.refusal(
                "/ws",
                Some("x=1&token=ab"),
                &headers(ok, Some("http://127.0.0.1:5173"), None)
            ),
            None
        );
        assert_eq!(
            a.refusal("/ws", Some("token=ac"), &headers(ok, None, None)),
            Some(StatusCode::UNAUTHORIZED)
        );
        assert_eq!(
            a.refusal("/ws", None, &headers(ok, None, None)),
            Some(StatusCode::UNAUTHORIZED)
        );
        assert_eq!(
            a.refusal("/host/stat", None, &headers(ok, None, Some("ab"))),
            None
        );
        assert_eq!(
            a.refusal("/bytes/x", Some("token=ab"), &headers(ok, None, None)),
            Some(StatusCode::UNAUTHORIZED)
        );
        assert_eq!(
            a.refusal("/", None, &headers(ok, Some("null"), None)),
            Some(StatusCode::FORBIDDEN)
        );
        for bad in [
            "127.0.0.1:5173",
            "https://127.0.0.1:5173",
            "http://",
            "http://a/b",
        ] {
            assert!(Access::new(1, Some(bad), String::new()).is_err(), "{bad}");
        }
        assert_eq!(
            Access::new(1, None, String::new()).unwrap().hosts,
            ["127.0.0.1:1"]
        );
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
