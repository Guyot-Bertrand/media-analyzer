//! Contrôles d'accès du pont, appliqués à toutes les routes avant leur traitement :
//!
//! - `Host` doit être l'adresse du pont (`127.0.0.1:<port>`) ou celle de l'origine Vite donnée
//!   par `--dev-origin` (proxy de développement) : refus 403 sinon (rebinding DNS) ;
//! - `Origin`, quand il est présent, doit être `http://127.0.0.1:<port>` ou l'origine Vite :
//!   refus 403 sinon (autre page du navigateur). Absent, il n'est pas exigé : un navigateur
//!   l'envoie toujours sur un WebSocket et sur un `fetch` ou une requête `POST` d'une autre
//!   origine, mais **pas** sur une sous-ressource `GET` (`<img>`, `<script>`, `<link>`), qui
//!   passe donc ce contrôle ; d'où les deux suivants ;
//! - `Sec-Fetch-Site` (navigateurs récents), quand il vaut `cross-site` ou `same-site` : refus
//!   403 sur toutes les routes, sauf la navigation de premier niveau (`Sec-Fetch-Mode: navigate`
//!   et `Sec-Fetch-Dest: document`) vers l'application ou ses redirections (lien, favori) ;
//! - en-tête `x-ma-client: 1` exigé par `/media-analyzer/bytes/…` et `/media-analyzer/host/…`
//!   (refus 403) : seule l'interface l'envoie ; une page d'un autre site ne peut pas poser cet
//!   en-tête sans requête préalable CORS, que le pont n'accepte pas (aucun en-tête CORS) : ni
//!   sous-ressource ni `fetch` d'une autre page ne sert d'oracle d'existence d'un fichier, jeton
//!   activé ou non ;
//! - jeton : pour `/media-analyzer/ws`, sous-protocole `ma-token.<jeton>` de
//!   `Sec-WebSocket-Protocol`, seul canal (le jeton n'apparaît jamais dans l'URL : un paramètre
//!   `token` est refusé) ; en-tête `x-ma-token` pour `/media-analyzer/bytes/…` et
//!   `/media-analyzer/host/…` ; comparé en temps constant ; refus 401 sinon. Les fichiers
//!   statiques n'en demandent pas. Jeton désactivé (`Auth::Disabled`, binaire installé par
//!   défaut) : ces gardes laissent tout passer, `Host` et `Origin` restent contrôlés.
//!
//! Un `Host` refusé reçoit un court texte qui donne l'adresse à utiliser (`localhost:<port>`
//! est refusé : seule `127.0.0.1:<port>` est acceptée).
//!
//! Toute réponse porte `Cross-Origin-Resource-Policy: same-origin` (aucune autre origine ne peut
//! la lire en sous-ressource), `Cross-Origin-Opener-Policy: same-origin` (aucune fenêtre d'une
//! autre origine ne garde de lien vers l'application), `Content-Security-Policy:
//! frame-ancestors 'none'` et `X-Frame-Options: DENY` (aucun affichage dans un cadre :
//! détournement de clic), et une politique de cache ([`cache_policy`]) : les fichiers de
//! `assets/` (noms qui changent avec leur contenu) sont gardés un an, `index.html` et les autres
//! fichiers de l'interface sont revalidés à chaque chargement (une mise à jour du paquet est vue
//! aussitôt), les routes du pont, les redirections et les refus ne sont jamais gardés.

use std::fmt::Write as _;
use std::io::Read;
use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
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

/// En-tête exigé par `/media-analyzer/bytes/…` et `/media-analyzer/host/…` (valeur
/// [`CLIENT_VALUE`]), posé par l'interface.
pub const CLIENT_HEADER: &str = "x-ma-client";

/// Valeur de [`CLIENT_HEADER`].
pub const CLIENT_VALUE: &str = "1";

/// Politique de cadre ajoutée à `Content-Security-Policy`.
const FRAME_ANCESTORS: &str = "frame-ancestors 'none'";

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

    /// `Host` est l'une des adresses acceptées.
    fn host_ok(&self, headers: &HeaderMap) -> bool {
        let host = headers.get(header::HOST).and_then(|h| h.to_str().ok());
        host.is_some_and(|h| self.hosts.iter().any(|a| a == h))
    }

    /// Corps du refus d'un `Host` : l'adresse à utiliser.
    fn host_hint(&self) -> String {
        format!(
            "Utiliser http://{}{}/ (pas localhost)\n",
            self.hosts[0],
            crate::URL_PREFIX
        )
    }

    /// Refus selon `Host` et `Origin` (toutes les routes), `None` si la requête passe.
    fn site_refusal(&self, headers: &HeaderMap) -> Option<StatusCode> {
        if !self.host_ok(headers) {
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

/// Chemin d'une route du pont (`/ws`, `/bytes/…`, `/host/…` sous le préfixe), par opposition
/// à l'application construite et aux redirections.
fn is_bridge_route(path: &str) -> bool {
    path.strip_prefix(crate::URL_PREFIX)
        .is_some_and(|r| r == "/ws" || r.starts_with("/bytes/") || r.starts_with("/host/"))
}

/// Refus selon `Sec-Fetch-Site` : `cross-site` ou `same-site` sont refusés (403), sauf une
/// navigation de premier niveau (`navigate`, `document`) hors des routes du pont.
fn fetch_site_refusal(path: &str, headers: &HeaderMap) -> Option<StatusCode> {
    let value = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    if !matches!(value("sec-fetch-site"), Some("cross-site" | "same-site")) {
        return None;
    }
    let top_level =
        value("sec-fetch-mode") == Some("navigate") && value("sec-fetch-dest") == Some("document");
    if top_level && !is_bridge_route(path) {
        None
    } else {
        Some(StatusCode::FORBIDDEN)
    }
}

/// `Cache-Control` des fichiers de `assets/` (noms à empreinte de contenu, construits par Vite).
pub const CACHE_IMMUTABLE: &str = "public, max-age=31536000, immutable";

/// `Cache-Control` des autres fichiers de l'interface (`index.html`…) : revalidés à chaque
/// chargement.
pub const CACHE_REVALIDATE: &str = "no-cache";

/// `Cache-Control` des routes du pont, des redirections et des refus : jamais gardés.
pub const CACHE_NEVER: &str = "no-store";

/// Politique de cache de la réponse `status` au chemin `path` : [`CACHE_NEVER`] pour les routes du
/// pont et toute réponse hors succès (redirection, refus, 404) ; sinon [`CACHE_IMMUTABLE`] sous
/// `/media-analyzer/assets/` et [`CACHE_REVALIDATE`] ailleurs (`index.html`, icônes…).
#[must_use]
pub fn cache_policy(path: &str, status: StatusCode) -> &'static str {
    let served = status.is_success() || status == StatusCode::NOT_MODIFIED;
    if !served || is_bridge_route(path) {
        return CACHE_NEVER;
    }
    let asset = path
        .strip_prefix(crate::URL_PREFIX)
        .is_some_and(|r| r.starts_with("/assets/"));
    if asset {
        CACHE_IMMUTABLE
    } else {
        CACHE_REVALIDATE
    }
}

/// Pose les en-têtes de protection de toute réponse ; une politique `Content-Security-Policy`
/// déjà présente est complétée, jamais remplacée.
fn harden(headers: &mut HeaderMap) {
    headers.insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
    headers.insert(
        "cross-origin-opener-policy",
        HeaderValue::from_static("same-origin"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    // Le jeton de la page (`?token=`) ne fuit jamais par `Referer` vers une autre adresse.
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    let csp = match headers
        .get(header::CONTENT_SECURITY_POLICY)
        .and_then(|v| v.to_str().ok())
    {
        Some(p) if p.contains("frame-ancestors") => return,
        Some(p) => HeaderValue::from_str(&format!("{p}; {FRAME_ANCESTORS}"))
            .unwrap_or(HeaderValue::from_static(FRAME_ANCESTORS)),
        None => HeaderValue::from_static(FRAME_ANCESTORS),
    };
    headers.insert(header::CONTENT_SECURITY_POLICY, csp);
}

/// La chaîne de requête porte un paramètre `token` (refusé sur `/media-analyzer/ws` : le jeton n'y
/// passe que par le sous-protocole).
fn has_query_token(query: Option<&str>) -> bool {
    query.is_some_and(|q| {
        q.split('&')
            .any(|kv| kv == "token" || kv.starts_with("token="))
    })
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

/// Couche de toutes les routes (statiques comprises) : `Host` (refus avec l'adresse à
/// utiliser), `Origin` et `Sec-Fetch-Site` ; en-têtes de protection et politique de cache sur
/// toute réponse, refus compris.
pub(crate) async fn guard_site(
    State(shared): State<Arc<Shared>>,
    req: Request,
    next: Next,
) -> Response {
    let path = req.uri().path().to_owned();
    let mut res = if shared.access.host_ok(req.headers()) {
        let refusal = shared
            .access
            .site_refusal(req.headers())
            .or_else(|| fetch_site_refusal(&path, req.headers()));
        pass(refusal, req, next).await
    } else {
        (
            StatusCode::FORBIDDEN,
            [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
            shared.access.host_hint(),
        )
            .into_response()
    };
    let cache = cache_policy(&path, res.status());
    harden(res.headers_mut());
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    res
}

/// Couche de `/media-analyzer/bytes/…` et `/media-analyzer/host/…` : en-tête [`CLIENT_HEADER`]
/// exigé (403 sinon), quel que soit le réglage du jeton.
pub(crate) async fn guard_client(req: Request, next: Next) -> Response {
    let ok = req
        .headers()
        .get(CLIENT_HEADER)
        .is_some_and(|v| v.as_bytes() == CLIENT_VALUE.as_bytes());
    pass((!ok).then_some(StatusCode::FORBIDDEN), req, next).await
}

/// Couche de `/media-analyzer/ws` : jeton en sous-protocole `ma-token.<jeton>`, seul canal
/// accepté. Un paramètre `token` dans l'URL (accepté jusqu'à 0.6) est refusé (401) dès que le jeton
/// est activé, même juste et même avec le bon sous-protocole : un jeton d'URL finit dans les
/// journaux et l'historique.
pub(crate) async fn guard_ws_token(
    State(shared): State<Arc<Shared>>,
    req: Request,
    next: Next,
) -> Response {
    let given = if has_query_token(req.uri().query()) {
        None
    } else {
        protocol_token(req.headers())
    };
    let refusal = shared.access.token_refusal(given);
    pass(refusal, req, next).await
}

/// Couche de `/media-analyzer/bytes/…` et `/media-analyzer/host/…` : jeton en en-tête
/// `x-ma-token`.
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
        assert!(has_query_token(Some("x=1&token=ab")));
        assert!(has_query_token(Some("token")));
        assert!(has_query_token(Some("token=")));
        assert!(!has_query_token(Some("x=1&tokens=ab")));
        assert!(!has_query_token(Some("x=1")));
        assert!(!has_query_token(None));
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

    /// Revue de sécurité S2 : une politique déjà posée est complétée, jamais remplacée.
    #[test]
    fn hardening_merges_an_existing_content_security_policy() {
        let csp = |given: Option<&'static str>| {
            let mut h = HeaderMap::new();
            if let Some(v) = given {
                h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(v));
            }
            harden(&mut h);
            assert_eq!(h[header::X_FRAME_OPTIONS], "DENY");
            assert_eq!(h["cross-origin-resource-policy"], "same-origin");
            assert_eq!(h["cross-origin-opener-policy"], "same-origin");
            assert_eq!(h[header::REFERRER_POLICY], "no-referrer");
            h[header::CONTENT_SECURITY_POLICY]
                .to_str()
                .unwrap()
                .to_owned()
        };
        assert_eq!(csp(None), "frame-ancestors 'none'");
        assert_eq!(
            csp(Some("default-src 'self'")),
            "default-src 'self'; frame-ancestors 'none'"
        );
        assert_eq!(
            csp(Some("frame-ancestors 'self'")),
            "frame-ancestors 'self'",
            "une politique de cadre déjà choisie est gardée"
        );
        assert!(is_bridge_route("/media-analyzer/ws"));
        assert!(is_bridge_route("/media-analyzer/host/info"));
        assert!(!is_bridge_route("/media-analyzer/"));
        assert!(!is_bridge_route("/media-analyzer/wsx"));
        assert!(!is_bridge_route("/host/info"));
    }

    /// Revue finale (paquets 0.6) I1 : `assets/` gardé un an, le reste de l'interface revalidé,
    /// routes du pont, redirections et refus jamais gardés.
    #[test]
    fn cache_policy_follows_the_path_and_the_status() {
        let ok = StatusCode::OK;
        for (path, status, want) in [
            ("/media-analyzer/assets/index-abc.js", ok, CACHE_IMMUTABLE),
            (
                "/media-analyzer/assets/x.css",
                StatusCode::NOT_MODIFIED,
                CACHE_IMMUTABLE,
            ),
            ("/media-analyzer/", ok, CACHE_REVALIDATE),
            ("/media-analyzer/index.html", ok, CACHE_REVALIDATE),
            ("/media-analyzer/favicon.svg", ok, CACHE_REVALIDATE),
            (
                "/media-analyzer/index.html",
                StatusCode::NOT_MODIFIED,
                CACHE_REVALIDATE,
            ),
            (
                "/media-analyzer/assets/missing.js",
                StatusCode::NOT_FOUND,
                CACHE_NEVER,
            ),
            ("/", StatusCode::PERMANENT_REDIRECT, CACHE_NEVER),
            (
                "/media-analyzer",
                StatusCode::PERMANENT_REDIRECT,
                CACHE_NEVER,
            ),
            ("/media-analyzer/host/info", ok, CACHE_NEVER),
            ("/media-analyzer/bytes/frame_pixels/1/1", ok, CACHE_NEVER),
            (
                "/media-analyzer/ws",
                StatusCode::SWITCHING_PROTOCOLS,
                CACHE_NEVER,
            ),
            ("/media-analyzer/", StatusCode::FORBIDDEN, CACHE_NEVER),
            ("/assets/index-abc.js", StatusCode::NOT_FOUND, CACHE_NEVER),
        ] {
            assert_eq!(cache_policy(path, status), want, "{path} {status}");
        }
    }

    #[test]
    fn host_hint_names_the_address_to_use() {
        let a = Access::new(27820, None, None).unwrap();
        assert_eq!(
            a.host_hint(),
            "Utiliser http://127.0.0.1:27820/media-analyzer/ (pas localhost)\n"
        );
        assert!(!a.host_ok(&headers(Some("localhost:27820"), None, None)));
        assert!(a.host_ok(&headers(Some("127.0.0.1:27820"), None, None)));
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
