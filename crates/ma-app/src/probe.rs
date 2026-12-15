//! Sonde d'instance : un `media-analyzer` répond-il déjà sur le port ?
//!
//! `GET /media-analyzer/host/info` en HTTP/1.1 écrit à la main sur une connexion TCP (en-têtes
//! `x-ma-client: 1`, exigé par le pont, et `x-ma-token` si le jeton est activé ;
//! `Connection: close`, réponse lue jusqu'à la fin) :
//!
//! - connexion refusée : [`Probe::Free`] ;
//! - réponse 200 portant le JSON `{ version, mode, token }` du pont dans le délai :
//!   [`Probe::Ours`] ;
//! - toute autre réponse (autre statut, 401 d'un jeton non reconnu, autre corps), connexion
//!   acceptée sans réponse dans le délai, autre erreur : [`Probe::Foreign`].

use std::fmt::Write as _;
use std::time::Duration;

use serde::Deserialize;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;

/// Délai de la sonde au lancement.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(2);

/// Taille maximale de la réponse lue (la réponse du pont fait moins de 1 Kio).
const MAX_RESPONSE: u64 = 64 * 1024;

/// Ce qui occupe le port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Probe {
    /// Rien n'écoute.
    Free,
    /// Une instance de `media-analyzer` (version et mode rendus par `/host/info`).
    Ours { version: String, mode: String },
    /// Un autre programme, ou une instance qui ne reconnaît pas le jeton.
    Foreign,
}

/// Corps de `/host/info`.
#[derive(Deserialize)]
struct Info {
    version: String,
    mode: String,
    #[allow(
        dead_code,
        reason = "exigé pour reconnaître la réponse du pont, sans autre usage"
    )]
    token: bool,
}

/// Sonde `127.0.0.1:<port>` en au plus `timeout`.
pub async fn probe(port: u16, token: Option<&str>, timeout: Duration) -> Probe {
    tokio::time::timeout(timeout, ask(port, token))
        .await
        .unwrap_or(Probe::Foreign)
}

async fn ask(port: u16, token: Option<&str>) -> Probe {
    let mut stream = match TcpStream::connect(("127.0.0.1", port)).await {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => return Probe::Free,
        Err(_) => return Probe::Foreign,
    };
    let mut req = format!(
        "GET {}/host/info HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{}: {}\r\n",
        ma_bridge::URL_PREFIX,
        ma_bridge::security::CLIENT_HEADER,
        ma_bridge::security::CLIENT_VALUE,
    );
    if let Some(t) = token {
        let _ = write!(req, "{}: {t}\r\n", ma_bridge::security::TOKEN_HEADER);
    }
    req.push_str("Accept: application/json\r\nConnection: close\r\n\r\n");
    if stream.write_all(req.as_bytes()).await.is_err() {
        return Probe::Foreign;
    }
    let mut raw = Vec::new();
    if (&mut stream)
        .take(MAX_RESPONSE + 1)
        .read_to_end(&mut raw)
        .await
        .is_err()
        || raw.len() as u64 > MAX_RESPONSE
    {
        return Probe::Foreign;
    }
    parse(&raw).unwrap_or(Probe::Foreign)
}

/// Réponse HTTP/1.1 complète (corps de longueur fixe ou délimité par la fin de la connexion) ;
/// `None` si ce n'est pas celle du pont.
fn parse(raw: &[u8]) -> Option<Probe> {
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&raw[..split]).ok()?;
    let body = &raw[split + 4..];
    let mut lines = head.split("\r\n");
    let status = lines.next()?;
    let mut parts = status.split(' ');
    if !parts.next()?.starts_with("HTTP/1.") || parts.next()? != "200" {
        return None;
    }
    for line in lines {
        let (name, value) = line.split_once(':')?;
        let value = value.trim();
        if name.eq_ignore_ascii_case("transfer-encoding") && !value.eq_ignore_ascii_case("identity")
        {
            // Le pont rend une longueur fixe ; un corps découpé n'est pas le sien.
            return None;
        }
        if name.eq_ignore_ascii_case("content-type")
            && !value.to_ascii_lowercase().starts_with("application/json")
        {
            return None;
        }
    }
    let info: Info = serde_json::from_slice(body).ok()?;
    Some(Probe::Ours {
        version: info.version,
        mode: info.mode,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ma_bridge::{Auth, Bridge, BridgeConfig, Mode};
    use ma_engine::{Engine, EngineOptions, TestHooks};
    use tokio::net::TcpListener;

    use super::*;

    /// Port libre : lié puis relâché.
    fn free_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    /// Pont réel (mode `Serve`, version `version`) sur un port libre.
    async fn bridge(auth: Auth, version: &str) -> (Bridge, tempfile::TempDir) {
        let config = tempfile::tempdir().unwrap();
        let opts = EngineOptions {
            config_dir: Some(config.path().to_owned()),
            workspace: Some(Arc::new(ma_store::Workspace::temporary().unwrap())),
            decoders: Arc::new(ma_ffmpeg::FfmpegFactory::default()),
            resolver: Arc::new(ma_open::FsResolver),
            test: TestHooks::default(),
        };
        let (engine, events) = Engine::start(opts).unwrap();
        let cfg = BridgeConfig {
            port: 0,
            auth,
            mode: Mode::Serve,
            version: version.to_owned(),
            ..BridgeConfig::default()
        };
        let b = Bridge::start(Arc::new(engine), events, cfg).await.unwrap();
        (b, config)
    }

    #[tokio::test]
    async fn probe_free_port() {
        assert_eq!(probe(free_port(), None, PROBE_TIMEOUT).await, Probe::Free);
    }

    #[tokio::test]
    async fn probe_our_instance() {
        let (b, _config) = bridge(Auth::Disabled, env!("CARGO_PKG_VERSION")).await;
        let got = probe(b.addr().port(), None, PROBE_TIMEOUT).await;
        assert_eq!(
            got,
            Probe::Ours {
                version: env!("CARGO_PKG_VERSION").to_owned(),
                mode: "serve".to_owned()
            }
        );
        b.shutdown().await;
    }

    #[tokio::test]
    async fn probe_our_instance_with_its_token() {
        let t = "k".repeat(64);
        let (b, _config) = bridge(Auth::Fixed(t.clone()), "0.6.0").await;
        let port = b.addr().port();
        assert!(matches!(
            probe(port, Some(&t), PROBE_TIMEOUT).await,
            Probe::Ours { .. }
        ));
        // Jeton absent ou faux : 401, l'instance n'est pas reconnue.
        assert_eq!(probe(port, None, PROBE_TIMEOUT).await, Probe::Foreign);
        assert_eq!(
            probe(port, Some("faux"), PROBE_TIMEOUT).await,
            Probe::Foreign
        );
        b.shutdown().await;
    }

    #[tokio::test]
    async fn probe_reports_a_different_version() {
        let (b, _config) = bridge(Auth::Disabled, "0.0.1-autre").await;
        let got = probe(b.addr().port(), None, PROBE_TIMEOUT).await;
        assert_eq!(
            got,
            Probe::Ours {
                version: "0.0.1-autre".to_owned(),
                mode: "serve".to_owned()
            }
        );
        b.shutdown().await;
    }

    #[tokio::test]
    async fn probe_foreign_http_server() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 1024];
            let _ = s.read(&mut buf).await;
            let _ = s
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 5\r\n\
                      Connection: close\r\n\r\nhello",
                )
                .await;
        });
        assert_eq!(probe(port, None, PROBE_TIMEOUT).await, Probe::Foreign);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn probe_silent_server_times_out_as_foreign() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        // Accepte et garde la connexion ouverte sans jamais répondre.
        let server = tokio::spawn(async move {
            let (s, _) = listener.accept().await.unwrap();
            tokio::time::sleep(Duration::from_secs(5)).await;
            drop(s);
        });
        let t0 = std::time::Instant::now();
        let got = probe(port, None, Duration::from_millis(200)).await;
        assert_eq!(got, Probe::Foreign);
        assert!(t0.elapsed() < Duration::from_secs(2), "{:?}", t0.elapsed());
        server.abort();
    }

    #[test]
    fn parse_rejects_other_answers() {
        let ok = b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 50\r\n\r\n\
                   {\"version\":\"0.6.0\",\"mode\":\"foreground\",\"token\":false}";
        assert_eq!(
            parse(ok),
            Some(Probe::Ours {
                version: "0.6.0".to_owned(),
                mode: "foreground".to_owned()
            })
        );
        assert_eq!(parse(b"HTTP/1.1 401 Unauthorized\r\n\r\n"), None);
        assert_eq!(
            parse(b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\r\n{\"a\":1}"),
            None
        );
        assert_eq!(parse(b"SSH-2.0-OpenSSH_9.6\r\n"), None);
    }
}
