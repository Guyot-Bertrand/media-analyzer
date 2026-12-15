//! Sonde d'instance : un `media-analyzer` répond-il déjà sur le port ?
//!
//! `GET /media-analyzer/host/info` en HTTP/1.1 écrit à la main sur une connexion TCP (en-têtes
//! `x-ma-client: 1`, exigé par le pont, et `x-ma-token` si le jeton est activé ;
//! `Connection: close`, réponse lue jusqu'à la fin) :
//!
//! - jeton activé : avant tout envoi, le propriétaire de la socket en écoute sur
//!   `127.0.0.1:<port>` est lu dans `/proc/net/tcp` et `/proc/net/tcp6` ; un autre compte que le
//!   nôtre : [`Probe::Foreign`] sans rien envoyer (le jeton ne part jamais chez un autre compte
//!   qui occuperait le port) ; écoute introuvable : la requête part sans jeton ;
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
    let token = match token {
        None => None,
        Some(t) => match listener_uid_now(port) {
            Some(uid) if uid != rustix::process::geteuid().as_raw() => return Probe::Foreign,
            Some(_) => Some(t),
            None => None,
        },
    };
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

/// Propriétaire de l'écoute sur `127.0.0.1:<port>` d'après `/proc/net/tcp` et `/proc/net/tcp6`.
fn listener_uid_now(port: u16) -> Option<u32> {
    ["/proc/net/tcp", "/proc/net/tcp6"]
        .iter()
        .find_map(|f| listener_uid(&std::fs::read_to_string(f).ok()?, port))
}

/// UID de la socket en écoute (état `0A`) qui reçoit les connexions vers `127.0.0.1:<port>`
/// dans `table`, texte de `/proc/net/tcp` ou `/proc/net/tcp6` : adresse locale `127.0.0.1`,
/// `0.0.0.0`, `::` ou `::ffff:127.0.0.1`. Les adresses y sont des mots de 32 bits écrits dans
/// l'ordre de la machine, le port en hexadécimal.
#[must_use]
pub fn listener_uid(table: &str, port: u16) -> Option<u32> {
    table.lines().skip(1).find_map(|line| {
        let f: Vec<&str> = line.split_whitespace().collect();
        let (local, state, uid) = (f.get(1)?, f.get(3)?, f.get(7)?);
        if *state != "0A" {
            return None;
        }
        let (addr, p) = local.split_once(':')?;
        if u16::from_str_radix(p, 16).ok()? != port || !accepts_loopback(addr)? {
            return None;
        }
        uid.parse().ok()
    })
}

/// L'adresse hexadécimale de `/proc/net/tcp[6]` reçoit-elle les connexions vers 127.0.0.1 ?
fn accepts_loopback(hex: &str) -> Option<bool> {
    let words = (0..hex.len() / 8)
        .map(|i| {
            let w = u32::from_str_radix(hex.get(8 * i..8 * i + 8)?, 16).ok()?;
            Some(w.to_ne_bytes())
        })
        .collect::<Option<Vec<[u8; 4]>>>()?;
    Some(match words.as_slice() {
        [v4] => *v4 == [127, 0, 0, 1] || *v4 == [0; 4],
        [a, b, c, d] => {
            *a == [0; 4]
                && *b == [0; 4]
                && ((*c == [0; 4] && *d == [0; 4])
                    || (*c == [0, 0, 0xff, 0xff] && *d == [127, 0, 0, 1]))
        }
        _ => return None,
    })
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

    const TCP: &str = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0100007F:BAAC 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 111 1 0 100 0 0 10 0
   1: 0100007F:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1001        0 112 1 0 100 0 0 10 0
   2: 0100007F:1F91 0100007F:9C40 01 00000000:00000000 00:00000000 00000000  1002        0 113 1 0 100 0 0 10 0
   3: 00000000:1F92 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1003        0 114 1 0 100 0 0 10 0
   4: 0200007F:1F93 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1004        0 115 1 0 100 0 0 10 0
";

    const TCP6: &str = "  sl  local_address                         remote_address                        st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0000000000000000FFFF00000100007F:BAAC 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1005        0 121 1 0
   1: 00000000000000000000000001000000:BAAD 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1006        0 122 1 0
   2: 00000000000000000000000000000000:BAAE 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1007        0 123 1 0
";

    #[test]
    #[cfg(target_endian = "little")]
    fn listener_uid_reads_the_loopback_listener() {
        // 0xBAAC = 47788 ; 0x1F90 = 8080.
        assert_eq!(listener_uid(TCP, 47788), Some(1000));
        assert_eq!(listener_uid(TCP, 8080), Some(1001));
        // Connexion établie (état 01), pas une écoute.
        assert_eq!(listener_uid(TCP, 8081), None);
        // 0.0.0.0 reçoit aussi 127.0.0.1 ; 127.0.0.2 non.
        assert_eq!(listener_uid(TCP, 8082), Some(1003));
        assert_eq!(listener_uid(TCP, 8083), None);
        // Aucune entrée.
        assert_eq!(listener_uid(TCP, 47820), None);
        assert_eq!(listener_uid("", 47820), None);
    }

    #[test]
    #[cfg(target_endian = "little")]
    fn listener_uid_reads_ipv6_and_ipv4_mapped_listeners() {
        // ::ffff:127.0.0.1.
        assert_eq!(listener_uid(TCP6, 47788), Some(1005));
        // ::1 ne reçoit pas 127.0.0.1.
        assert_eq!(listener_uid(TCP6, 47789), None);
        // :: (toutes adresses, double pile).
        assert_eq!(listener_uid(TCP6, 47790), Some(1007));
    }

    #[test]
    fn listener_uid_of_our_bridge_is_ours() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        assert_eq!(
            listener_uid_now(port),
            Some(rustix::process::geteuid().as_raw())
        );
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
