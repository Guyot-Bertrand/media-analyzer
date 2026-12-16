//! Sonde d'instance : un `media-analyzer` répond-il déjà sur le port ?
//!
//! `GET /media-analyzer/host/info` en HTTP/1.1 écrit à la main sur une connexion TCP (en-têtes
//! `x-ma-client: 1`, exigé par le pont, et `x-ma-token` si le jeton est activé). La connexion
//! reste ouverte (pas de `Connection: close`) : la réponse est lue jusqu'à sa longueur
//! (`Content-Length`), la socket du serveur reste `ESTABLISHED` et son propriétaire se relit.
//!
//! - connexion refusée : [`Probe::Free`] ;
//! - réponse 200 portant le JSON `{ version, mode, token }` du pont dans le délai :
//!   [`Probe::Ours`] ;
//! - toute autre réponse (autre statut, 401 d'un jeton non reconnu, autre corps), connexion
//!   acceptée sans réponse dans le délai, autre erreur : [`Probe::Foreign`].
//!
//! Jeton désactivé ou non, une écoute sur le port qu'on lit dans `/proc/net/tcp[6]` comme celle
//! d'un autre compte rend [`Probe::Foreign`] sans se connecter ; propriétaire introuvable, sans
//! jeton : la sonde se connecte comme ci-dessus.
//!
//! Jeton activé, la sonde échoue fermée : le propriétaire des sockets du port est lu dans
//! `/proc/net/tcp` et `/proc/net/tcp6`.
//! - Écoute sur `127.0.0.1:<port>` d'un autre compte : [`Probe::Foreign`] sans se connecter ;
//!   écoute introuvable : connexion tentée (refusée : [`Probe::Free`]), sinon
//!   [`Probe::Foreign`] sans rien envoyer.
//! - Connexion établie : la socket acceptée pour **notre** connexion (locale `127.0.0.1:<port>`,
//!   distante notre port éphémère, état `01`, inode non nul : prise par `accept`, ligne relue
//!   tant qu'elle manque ou que l'inode vaut 0) doit appartenir à notre UID **avant** l'envoi de la
//!   requête qui porte le jeton, et encore avant de rendre [`Probe::Ours`] ; propriétaire
//!   introuvable ou autre : [`Probe::Foreign`], rien n'est envoyé.

use std::fmt::Write as _;
use std::time::Duration;

use serde::Deserialize;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;

/// Délai de la sonde au lancement.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(2);

/// Taille maximale de la réponse lue (la réponse du pont fait moins de 1 Kio).
const MAX_RESPONSE: usize = 64 * 1024;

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

/// Propriétaires des sockets du port (injectés en test).
pub trait SocketOwners: Sync {
    /// UID de l'écoute qui reçoit les connexions vers `127.0.0.1:<port>`.
    fn listener(&self, port: u16) -> Option<u32>;
    /// Socket établie du serveur `127.0.0.1:<port>` ↔ `127.0.0.1:<peer>`.
    fn accepted(&self, port: u16, peer: u16) -> Option<Accepted>;
}

/// Socket établie du serveur lue dans `/proc/net/tcp[6]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Accepted {
    pub uid: u32,
    /// 0 tant que le serveur ne l'a pas prise (`accept`) : sans propriétaire, l'UID lu (0) ne
    /// signifie rien.
    pub inode: u64,
}

/// Lecture de `/proc/net/tcp` et `/proc/net/tcp6`.
pub struct ProcNet;

impl ProcNet {
    fn find(f: impl Fn(&str) -> Option<u32>) -> Option<u32> {
        ["/proc/net/tcp", "/proc/net/tcp6"]
            .iter()
            .find_map(|p| f(&std::fs::read_to_string(p).ok()?))
    }
}

impl SocketOwners for ProcNet {
    fn listener(&self, port: u16) -> Option<u32> {
        ProcNet::find(|t| listener_uid(t, port))
    }

    fn accepted(&self, port: u16, peer: u16) -> Option<Accepted> {
        ["/proc/net/tcp", "/proc/net/tcp6"]
            .iter()
            .find_map(|p| accepted_socket(&std::fs::read_to_string(p).ok()?, port, peer))
    }
}

/// Sonde `127.0.0.1:<port>` en au plus `timeout`.
pub async fn probe(port: u16, token: Option<&str>, timeout: Duration) -> Probe {
    probe_with(port, token, timeout, &ProcNet).await
}

/// [`probe`] avec la lecture des propriétaires `owners`.
pub async fn probe_with(
    port: u16,
    token: Option<&str>,
    timeout: Duration,
    owners: &dyn SocketOwners,
) -> Probe {
    probe_as(
        port,
        token,
        timeout,
        owners,
        rustix::process::geteuid().as_raw(),
    )
    .await
}

/// [`probe_with`] pour l'UID `me`.
async fn probe_as(
    port: u16,
    token: Option<&str>,
    timeout: Duration,
    owners: &dyn SocketOwners,
    me: u32,
) -> Probe {
    tokio::time::timeout(timeout, ask(port, token, owners, me))
        .await
        .unwrap_or(Probe::Foreign)
}

async fn ask(port: u16, token: Option<&str>, owners: &dyn SocketOwners, me: u32) -> Probe {
    // Écoute d'un autre compte, lue à coup sûr : rien de plus, jeton activé ou non. Jeton : l'écoute
    // doit en outre être à nous, vérifié ; introuvable : connexion tentée pour distinguer un port
    // libre, rien n'est envoyé. Sans jeton, une écoute introuvable ne change rien.
    let listener = owners.listener(port);
    if listener.is_some_and(|uid| uid != me) {
        return Probe::Foreign;
    }
    let mut stream = match TcpStream::connect(("127.0.0.1", port)).await {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => return Probe::Free,
        Err(_) => return Probe::Foreign,
    };
    if token.is_some() && listener.is_none() {
        return Probe::Foreign;
    }
    // Jeton : la socket du serveur pour cette connexion doit être à nous (échec fermé).
    let peer = match stream.local_addr() {
        Ok(a) => a.port(),
        Err(_) => return Probe::Foreign,
    };
    let verified = || {
        owners
            .accepted(port, peer)
            .is_some_and(|a| a.inode != 0 && a.uid == me)
    };
    if token.is_some() && accepted_owner(owners, port, peer).await != me {
        return Probe::Foreign;
    }
    let mut req = format!(
        "GET {}/host/info HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{}: {}\r\n",
        ma_bridge::URL_PREFIX,
        ma_bridge::security::CLIENT_HEADER,
        ma_bridge::security::CLIENT_VALUE,
    );
    if let Some(t) = token {
        let _ = write!(req, "{}: {t}\r\n", ma_bridge::security::TOKEN_HEADER);
    }
    req.push_str("Accept: application/json\r\n\r\n");
    if stream.write_all(req.as_bytes()).await.is_err() {
        return Probe::Foreign;
    }
    let Some(raw) = read_response(&mut stream).await else {
        return Probe::Foreign;
    };
    match parse(&raw) {
        // Connexion encore ouverte : la socket du serveur est toujours établie.
        Some(ours) if token.is_none() || verified() => ours,
        _ => Probe::Foreign,
    }
}

/// Propriétaire de la socket acceptée pour la connexion partie de `peer`. Ligne pas encore
/// visible juste après `connect`, ou socket pas encore prise par le serveur (`accept` : inode
/// 0, sans propriétaire) : relue toutes les 10 ms, sans limite ici (bornée par le délai de la
/// sonde, qui rend alors `Foreign`).
async fn accepted_owner(owners: &dyn SocketOwners, port: u16, peer: u16) -> u32 {
    loop {
        match owners.accepted(port, peer) {
            Some(a) if a.inode != 0 => return a.uid,
            _ => tokio::time::sleep(Duration::from_millis(10)).await,
        }
    }
}

/// Lit une réponse : en-têtes, puis `Content-Length` octets (ou jusqu'à la fin de la connexion
/// sans cette longueur) ; `None` au-delà de `MAX_RESPONSE` ou sur erreur.
async fn read_response(stream: &mut TcpStream) -> Option<Vec<u8>> {
    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        if let Some(split) = raw.windows(4).position(|w| w == b"\r\n\r\n")
            && let Some(len) = content_length(&raw[..split])
            && raw.len() >= split + 4 + len
        {
            raw.truncate(split + 4 + len);
            return Some(raw);
        }
        let n = stream.read(&mut buf).await.ok()?;
        if n == 0 {
            return Some(raw);
        }
        raw.extend_from_slice(&buf[..n]);
        if raw.len() > MAX_RESPONSE {
            return None;
        }
    }
}

/// `Content-Length` des en-têtes `head`.
fn content_length(head: &[u8]) -> Option<usize> {
    std::str::from_utf8(head).ok()?.split("\r\n").find_map(|l| {
        let (name, value) = l.split_once(':')?;
        name.eq_ignore_ascii_case("content-length")
            .then(|| value.trim().parse().ok())
            .flatten()
    })
}

/// Champs d'une ligne de `/proc/net/tcp[6]` : adresse et port locaux, adresse et port distants,
/// état, UID.
struct Row<'a> {
    local: (Addr, u16),
    remote: (Addr, u16),
    state: &'a str,
    uid: u32,
    inode: u64,
}

/// Adresse de `/proc/net/tcp[6]` (mots de 32 bits écrits dans l'ordre de la machine).
#[derive(PartialEq, Eq)]
enum Addr {
    V4([u8; 4]),
    V6([[u8; 4]; 4]),
}

const ZERO: [u8; 4] = [0; 4];
const LOOPBACK: [u8; 4] = [127, 0, 0, 1];
const MAPPED: [u8; 4] = [0, 0, 0xff, 0xff];

impl Addr {
    fn parse(hex: &str) -> Option<Addr> {
        let word = |i: usize| {
            let w = u32::from_str_radix(hex.get(8 * i..8 * i + 8)?, 16).ok()?;
            Some(w.to_ne_bytes())
        };
        match hex.len() {
            8 => Some(Addr::V4(word(0)?)),
            32 => Some(Addr::V6([word(0)?, word(1)?, word(2)?, word(3)?])),
            _ => None,
        }
    }

    /// Exactement 127.0.0.1 (ou `::ffff:127.0.0.1`).
    fn is_loopback(&self) -> bool {
        match self {
            Addr::V4(a) => *a == LOOPBACK,
            Addr::V6([a, b, c, d]) => *a == ZERO && *b == ZERO && *c == MAPPED && *d == LOOPBACK,
        }
    }

    /// Écoute qui reçoit les connexions vers 127.0.0.1 : `127.0.0.1`, `0.0.0.0`, `::`,
    /// `::ffff:127.0.0.1`, `::ffff:0.0.0.0`.
    fn accepts_loopback(&self) -> bool {
        match self {
            Addr::V4(a) => *a == LOOPBACK || *a == ZERO,
            Addr::V6([a, b, c, d]) => {
                *a == ZERO
                    && *b == ZERO
                    && ((*c == ZERO && *d == ZERO)
                        || (*c == MAPPED && (*d == LOOPBACK || *d == ZERO)))
            }
        }
    }
}

fn rows(table: &str) -> impl Iterator<Item = Row<'_>> {
    let endpoint = |s: &str| {
        let (a, p) = s.split_once(':')?;
        Some((Addr::parse(a)?, u16::from_str_radix(p, 16).ok()?))
    };
    table.lines().skip(1).filter_map(move |line| {
        let f: Vec<&str> = line.split_whitespace().collect();
        Some(Row {
            local: endpoint(f.get(1)?)?,
            remote: endpoint(f.get(2)?)?,
            state: f.get(3)?,
            uid: f.get(7)?.parse().ok()?,
            inode: f.get(9)?.parse().ok()?,
        })
    })
}

/// UID de la socket en écoute (état `0A`) qui reçoit les connexions vers `127.0.0.1:<port>`
/// dans `table`, texte de `/proc/net/tcp` ou `/proc/net/tcp6`.
#[must_use]
pub fn listener_uid(table: &str, port: u16) -> Option<u32> {
    rows(table)
        .find(|r| r.state == "0A" && r.local.1 == port && r.local.0.accepts_loopback())
        .map(|r| r.uid)
}

/// Socket établie (état `01`) `127.0.0.1:<port>` ↔ `127.0.0.1:<peer>` dans `table` : celle du
/// serveur pour la connexion partie de `peer` (UID et inode).
#[must_use]
pub fn accepted_socket(table: &str, port: u16, peer: u16) -> Option<Accepted> {
    rows(table)
        .find(|r| {
            r.state == "01"
                && r.local.1 == port
                && r.remote.1 == peer
                && r.local.0.is_loopback()
                && r.remote.0.is_loopback()
        })
        .map(|r| Accepted {
            uid: r.uid,
            inode: r.inode,
        })
}

/// Réponse HTTP/1.1 complète ; `None` si ce n'est pas celle du pont.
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
pub(crate) mod tests {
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
    pub(crate) async fn bridge(auth: Auth, version: &str) -> (Bridge, tempfile::TempDir) {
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
   5: 0100007F:1F91 0100007F:9C41 01 00000000:00000000 00:00000000 00000000     0        0 0 1 0 100 0 0 10 0
";

    const TCP6: &str = "  sl  local_address                         remote_address                        st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0000000000000000FFFF00000100007F:BAAC 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1005        0 121 1 0
   1: 00000000000000000000000001000000:BAAD 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1006        0 122 1 0
   2: 00000000000000000000000000000000:BAAE 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1007        0 123 1 0
   3: 0000000000000000FFFF000000000000:BAAF 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1008        0 124 1 0
   4: 0000000000000000FFFF00000100007F:BAAC 0000000000000000FFFF00000100007F:C350 01 00000000:00000000 00:00000000 00000000  1009        0 125 1 0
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
        assert_eq!(listener_uid(TCP, 27820), None);
        assert_eq!(listener_uid("", 27820), None);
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
        // ::ffff:0.0.0.0.
        assert_eq!(listener_uid(TCP6, 47791), Some(1008));
    }

    #[test]
    #[cfg(target_endian = "little")]
    fn accepted_uid_reads_the_established_server_socket() {
        let acc = |uid, inode| Some(Accepted { uid, inode });
        // TCP : 127.0.0.1:8081 ↔ 127.0.0.1:0x9C40 (40000), état 01, UID 1002, inode 113.
        assert_eq!(accepted_socket(TCP, 8081, 40000), acc(1002, 113));
        // ↔ 0x9C41 (40001) : pas encore prise par `accept` (inode 0, UID 0 sans valeur).
        assert_eq!(accepted_socket(TCP, 8081, 40001), acc(0, 0));
        // Autre port distant, ou écoute (0A) : rien.
        assert_eq!(accepted_socket(TCP, 8081, 40002), None);
        assert_eq!(accepted_socket(TCP, 47788, 0), None);
        // TCP6 : ::ffff:127.0.0.1:47788 ↔ ::ffff:127.0.0.1:0xC350 (50000).
        assert_eq!(accepted_socket(TCP6, 47788, 50000), acc(1009, 125));
        assert_eq!(accepted_socket("", 47788, 50000), None);
    }

    #[test]
    fn listener_and_accepted_sockets_of_this_process_are_ours() {
        let me = Some(rustix::process::geteuid().as_raw());
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        assert_eq!(ProcNet.listener(port), me);
        let c = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let peer = c.local_addr().unwrap().port();
        // Avant `accept`, la socket établie n'a pas d'inode ; après, inode et UID : les nôtres.
        assert_eq!(ProcNet.accepted(port, peer).map(|a| a.inode), Some(0));
        let (_server_side, _) = l.accept().unwrap();
        let a = ProcNet.accepted(port, peer).unwrap();
        assert_ne!(a.inode, 0);
        assert_eq!(Some(a.uid), me);
        assert_eq!(ProcNet.accepted(port, peer.wrapping_add(1)), None);
    }

    /// Propriétaires injectés : `accepted` rend ses valeurs dans l'ordre, puis la dernière.
    struct Owners {
        listener: Option<u32>,
        accepted: Vec<Option<Accepted>>,
        calls: std::sync::atomic::AtomicUsize,
    }

    impl Owners {
        fn new(listener: Option<u32>, accepted: Vec<Option<Accepted>>) -> Owners {
            Owners {
                listener,
                accepted,
                calls: std::sync::atomic::AtomicUsize::new(0),
            }
        }
    }

    impl SocketOwners for Owners {
        fn listener(&self, _port: u16) -> Option<u32> {
            self.listener
        }
        fn accepted(&self, _port: u16, _peer: u16) -> Option<Accepted> {
            let i = self
                .calls
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.accepted[i.min(self.accepted.len() - 1)]
        }
    }

    fn acc(uid: u32) -> Accepted {
        Accepted { uid, inode: 42 }
    }

    const FAKE_INFO: &[u8] = b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\
          content-length: 53\r\n\r\n{\"version\":\"0.6.0\",\"mode\":\"foreground\",\"token\":false}";

    /// Faux pont : rend `FAKE_INFO` à la première connexion ; rend ce qu'il a reçu.
    async fn fake_bridge() -> (u16, tokio::task::JoinHandle<Vec<u8>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut got = Vec::new();
            let mut buf = [0u8; 1024];
            // Lit ce qui arrive en 300 ms, puis répond quand même (un attaquant le ferait).
            let _ = tokio::time::timeout(Duration::from_millis(300), async {
                while let Ok(n) = s.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    got.extend_from_slice(&buf[..n]);
                    if got.windows(4).any(|w| w == b"\r\n\r\n") {
                        break;
                    }
                }
            })
            .await;
            let _ = s.write_all(FAKE_INFO).await;
            got
        });
        (port, server)
    }

    #[tokio::test]
    async fn token_and_unknown_owner_is_foreign_and_sends_nothing() {
        let (port, server) = fake_bridge().await;
        let me = rustix::process::geteuid().as_raw();
        // Écoute introuvable : refus, même si la socket acceptée paraît à nous.
        let unknown = Owners::new(None, vec![Some(acc(me))]);
        let got = probe_with(port, Some("secret-token"), PROBE_TIMEOUT, &unknown).await;
        assert_eq!(got, Probe::Foreign);
        let received = server.await.unwrap();
        assert!(
            received.is_empty(),
            "{}",
            String::from_utf8_lossy(&received)
        );
    }

    #[tokio::test]
    async fn token_and_another_owner_of_the_accepted_socket_is_foreign() {
        let (port, server) = fake_bridge().await;
        let me = rustix::process::geteuid().as_raw();
        let other = Owners::new(Some(me), vec![Some(acc(me + 1))]);
        let got = probe_with(port, Some("secret-token"), PROBE_TIMEOUT, &other).await;
        assert_eq!(got, Probe::Foreign);
        assert_eq!(server.await.unwrap(), b"");
    }

    #[tokio::test]
    async fn token_and_verified_owner_sends_the_token() {
        let (port, server) = fake_bridge().await;
        let me = rustix::process::geteuid().as_raw();
        // Ligne pas encore visible, puis pas encore prise (inode 0), puis la nôtre.
        let ours = Owners::new(
            Some(me),
            vec![
                None,
                None,
                Some(Accepted { uid: 0, inode: 0 }),
                Some(acc(me)),
            ],
        );
        let got = probe_with(port, Some("secret-token"), PROBE_TIMEOUT, &ours).await;
        assert!(matches!(got, Probe::Ours { .. }), "{got:?}");
        let received = String::from_utf8(server.await.unwrap()).unwrap();
        assert!(
            received.contains("x-ma-token: secret-token\r\n"),
            "{received}"
        );
    }

    #[tokio::test]
    async fn as_root_an_unaccepted_socket_is_never_trusted() {
        let (port, server) = fake_bridge().await;
        // Root : UID 0 lu sur une socket sans inode ne vaut pas « à nous ».
        let root = Owners::new(Some(0), vec![Some(Accepted { uid: 0, inode: 0 })]);
        let got = probe_as(
            port,
            Some("secret-token"),
            Duration::from_millis(200),
            &root,
            0,
        )
        .await;
        assert_eq!(got, Probe::Foreign);
        assert_eq!(server.await.unwrap(), b"");
    }

    /// Revue finale (paquets 0.6) m5 : sans jeton, une écoute qu'on sait à un autre compte n'est
    /// pas réutilisée (rien n'est envoyé) ; propriétaire introuvable : comportement d'avant.
    #[tokio::test]
    async fn without_token_another_owner_of_the_listener_is_foreign() {
        let (port, server) = fake_bridge().await;
        let me = rustix::process::geteuid().as_raw();
        let other = Owners::new(Some(me + 1), vec![None]);
        assert_eq!(
            probe_with(port, None, PROBE_TIMEOUT, &other).await,
            Probe::Foreign
        );
        server.abort();
        let (port, server) = fake_bridge().await;
        let unknown = Owners::new(None, vec![None]);
        let got = probe_with(port, None, PROBE_TIMEOUT, &unknown).await;
        assert!(matches!(got, Probe::Ours { .. }), "{got:?}");
        let received = String::from_utf8(server.await.unwrap()).unwrap();
        assert!(!received.contains("x-ma-token"), "{received}");
        let (port, _server) = fake_bridge().await;
        let mine = Owners::new(Some(me), vec![None]);
        let got = probe_with(port, None, PROBE_TIMEOUT, &mine).await;
        assert!(matches!(got, Probe::Ours { .. }), "{got:?}");
    }

    #[tokio::test]
    async fn token_and_no_listener_is_still_free() {
        let owners = Owners::new(None, vec![None]);
        assert_eq!(
            probe_with(free_port(), Some("t"), PROBE_TIMEOUT, &owners).await,
            Probe::Free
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
