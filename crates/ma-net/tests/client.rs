//! Client HTTP et source HTTP contre le serveur de test local (`ma_testkit::http`) : aucune
//! requête ne sort de la machine.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ma_io::{IoError, Locality, NetErrorKind, ReadAt, SourceImpl};
use ma_net::{HttpClient, HttpConfig, HttpSource, MAX_UNRANGED_BYTES};
use ma_testkit::http::{Fault, TestServer};

/// Contenu reconnaissable : l'octet `i` vaut `i * 7 + i / 251` (mod 256).
fn pattern(len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| u8::try_from((i * 7 + i / 251) % 256).unwrap())
        .collect()
}

fn server_with(name: &str, data: &[u8]) -> (tempfile::TempDir, TestServer) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(name), data).unwrap();
    let server = TestServer::start(dir.path().to_path_buf());
    (dir, server)
}

fn client() -> Arc<HttpClient> {
    Arc::new(HttpClient::new(HttpConfig::default()).unwrap())
}

fn client_with(f: impl FnOnce(&mut HttpConfig)) -> Arc<HttpClient> {
    let mut cfg = HttpConfig::default();
    f(&mut cfg);
    Arc::new(HttpClient::new(cfg).unwrap())
}

fn no_cancel() -> AtomicBool {
    AtomicBool::new(false)
}

fn gets(server: &TestServer, path: &str) -> usize {
    server
        .requests()
        .iter()
        .filter(|(m, p, _)| m == "GET" && p == path)
        .count()
}

/// Lève `flag` après `after`, depuis un autre fil ; rend l'instant de la levée.
fn raise_after(flag: Arc<AtomicBool>, after: Duration) -> std::thread::JoinHandle<Instant> {
    std::thread::spawn(move || {
        std::thread::sleep(after);
        let at = Instant::now();
        flag.store(true, Ordering::SeqCst);
        at
    })
}

#[ma_trace::covers("NET.HTTP.01")]
#[test]
fn range_reads_exact_bytes() {
    let data = pattern(10_000);
    let (_dir, server) = server_with("a.ts", &data);
    let cancel = Arc::new(AtomicBool::new(false));
    let src = HttpSource::open(client(), server.url("/a.ts"), cancel).unwrap();
    assert_eq!(src.len(), 10_000);
    assert_eq!(src.locality(), Locality::Remote);
    let before = server.requests().len();
    let mut buf = [0u8; 188];
    assert_eq!(src.read_at(1000, &mut buf).unwrap(), 188);
    assert_eq!(&buf[..], &data[1000..1188]);
    let log = server.requests();
    assert_eq!(
        log.len(),
        before + 1,
        "une seule requête pour la lecture : {log:?}"
    );
    let (method, path, range) = log.last().unwrap();
    assert_eq!((method.as_str(), path.as_str()), ("GET", "/a.ts"));
    assert_eq!(range.as_deref(), Some("bytes=1000-1187"));
    // Lecture au-delà de la fin : courte, puis vide.
    let mut tail = [0u8; 100];
    assert_eq!(src.read_at(9950, &mut tail).unwrap(), 50);
    assert_eq!(&tail[..50], &data[9950..]);
    assert_eq!(src.read_at(10_000, &mut tail).unwrap(), 0);
    src.check_unchanged().unwrap();
}

#[ma_trace::covers("NET.HTTP.08")]
#[test]
fn user_agent_is_generic() {
    let (_dir, server) = server_with("a.ts", &pattern(500));
    let c = client();
    c.get(&server.url("/a.ts"), None, 1000, &no_cancel())
        .unwrap();
    c.head(&server.url("/a.ts"), &no_cancel()).unwrap();
    let agents = server.user_agents();
    assert_eq!(agents.len(), 2);
    let expected = format!("media-analyzer/{}", env!("CARGO_PKG_VERSION"));
    for ua in agents {
        assert_eq!(ua.as_deref(), Some(expected.as_str()));
    }
}

#[ma_trace::covers("NET.HTTP.02")]
#[test]
fn no_range_falls_back_to_full_read() {
    let data = pattern(50_000);
    let (_dir, server) = server_with("a.ts", &data);
    server.fault("/a.ts", Fault::NoRange);
    server.fault("/a.ts", Fault::NoHead);
    let src = HttpSource::open(client(), server.url("/a.ts"), Arc::default()).unwrap();
    assert_eq!(src.len(), 50_000);
    let mut buf = vec![0u8; 188];
    for off in [0u64, 1000, 49_900] {
        let n = src.read_at(off, &mut buf).unwrap();
        let o = usize::try_from(off).unwrap();
        let end = (o + 188).min(data.len());
        assert_eq!(&buf[..n], &data[o..end]);
    }
    assert_eq!(gets(&server, "/a.ts"), 1, "{:?}", server.requests());
    // Un seul GET (celui du 1er octet, auquel le serveur répond par la ressource entière) : les
    // lectures sont servies depuis la copie.
    assert_eq!(server.requests().len(), 2, "HEAD refusé puis un GET");
}

#[ma_trace::covers("NET.HTTP.02")]
#[test]
fn no_range_with_head_reads_once() {
    let data = pattern(4000);
    let (_dir, server) = server_with("a.ts", &data);
    server.fault("/a.ts", Fault::NoRange);
    let src = HttpSource::open(client(), server.url("/a.ts"), Arc::default()).unwrap();
    let mut buf = vec![0u8; 4000];
    assert_eq!(src.read_at(0, &mut buf).unwrap(), 4000);
    assert_eq!(buf, data);
    assert_eq!(gets(&server, "/a.ts"), 1);
}

#[ma_trace::covers("NET.HTTP.02")]
#[test]
fn unranged_over_cap_refused() {
    let dir = tempfile::tempdir().unwrap();
    // Fichier creux : rien n'occupe le disque.
    let f = std::fs::File::create(dir.path().join("big.ts")).unwrap();
    f.set_len(MAX_UNRANGED_BYTES + 1).unwrap();
    drop(f);
    let server = TestServer::start(dir.path().to_path_buf());
    server.fault("/big.ts", Fault::NoRange);
    server.fault("/big.ts", Fault::NoHead);
    ma_testkit::reset_vm_hwm();
    let base = ma_testkit::vm_hwm();
    let err = HttpSource::open(client(), server.url("/big.ts"), Arc::default()).unwrap_err();
    assert!(
        matches!(
            err,
            IoError::Net {
                kind: NetErrorKind::TooLarge,
                ..
            }
        ),
        "{err:?}"
    );
    let grown = ma_testkit::vm_hwm().saturating_sub(base);
    assert!(
        grown <= MAX_UNRANGED_BYTES + (16 << 20),
        "mémoire : {grown} octets de plus"
    );
}

#[ma_trace::covers("NET.HTTP.02")]
#[test]
fn unknown_length_read_stops_at_cap() {
    // Ni HEAD ni Content-Length : seule la lecture du corps peut constater le dépassement.
    let dir = tempfile::tempdir().unwrap();
    let f = std::fs::File::create(dir.path().join("big.ts")).unwrap();
    f.set_len(MAX_UNRANGED_BYTES + (8 << 20)).unwrap();
    drop(f);
    let server = TestServer::start(dir.path().to_path_buf());
    for fault in [Fault::NoRange, Fault::NoHead, Fault::NoLength] {
        server.fault("/big.ts", fault);
    }
    ma_testkit::reset_vm_hwm();
    let base = ma_testkit::vm_hwm();
    let err = HttpSource::open(client(), server.url("/big.ts"), Arc::default()).unwrap_err();
    assert!(
        matches!(
            err,
            IoError::Net {
                kind: NetErrorKind::TooLarge,
                ..
            }
        ),
        "{err:?}"
    );
    let grown = ma_testkit::vm_hwm().saturating_sub(base);
    assert!(
        grown <= MAX_UNRANGED_BYTES + (16 << 20),
        "mémoire : {grown} octets de plus"
    );
    // Sans longueur annoncée, un corps entier sous le plafond se lit jusqu'à la fermeture.
    std::fs::write(dir.path().join("small.ts"), pattern(3000)).unwrap();
    server.fault("/small.ts", Fault::NoLength);
    server.fault("/small.ts", Fault::NoHead);
    let src = HttpSource::open(client(), server.url("/small.ts"), Arc::default()).unwrap();
    assert_eq!(src.len(), 3000);
}

#[ma_trace::covers("NET.HTTP.02")]
#[test]
/// Longueur annoncée au-delà du plafond, `Range` ignoré : refus après une seule sonde `GET Range`
/// d'un octet, dont le corps est abandonné (revue de la Tâche 21 ; avant : aucun `GET`).
fn announced_length_over_cap_refused_after_one_byte_probe() {
    let dir = tempfile::tempdir().unwrap();
    let f = std::fs::File::create(dir.path().join("big.ts")).unwrap();
    f.set_len(MAX_UNRANGED_BYTES + 1).unwrap();
    drop(f);
    let server = TestServer::start(dir.path().to_path_buf());
    server.fault("/big.ts", Fault::NoRange);
    let err = HttpSource::open(client(), server.url("/big.ts"), Arc::default()).unwrap_err();
    assert!(matches!(
        err,
        IoError::Net {
            kind: NetErrorKind::TooLarge,
            ..
        }
    ));
    assert_eq!(gets(&server, "/big.ts"), 1, "{:?}", server.requests());
}

#[ma_trace::covers("NET.HTTP.03")]
#[test]
fn redirect_followed() {
    let data = pattern(3000);
    let (_dir, server) = server_with("b.ts", &data);
    server.fault("/a.ts", Fault::Redirect("/b.ts".into()));
    let c = client();
    let meta = c.head(&server.url("/a.ts"), &no_cancel()).unwrap();
    assert_eq!(meta.final_url, server.url("/b.ts"));
    assert_eq!(meta.len, Some(3000));
    assert!(meta.accept_ranges);
    let body = c
        .get(&server.url("/a.ts"), Some(10..20), 10, &no_cancel())
        .unwrap();
    assert_eq!(&body[..], &data[10..20]);
}

#[ma_trace::covers("NET.HTTP.03")]
#[test]
fn redirect_loop_is_typed_error() {
    let (_dir, server) = server_with("b.ts", &pattern(10));
    server.fault("/loop", Fault::Redirect("/loop".into()));
    let err = client()
        .get(&server.url("/loop"), None, 1000, &no_cancel())
        .unwrap_err();
    assert_eq!(err.kind, NetErrorKind::Protocol, "{err:?}");
    // 1 requête et 5 redirections suivies, sans nouvel essai.
    assert_eq!(gets(&server, "/loop"), 6, "{:?}", server.requests());
}

#[ma_trace::covers("NET.HTTP.06", "NET.HTTP.05")]
#[test]
fn status_404_typed() {
    let (_dir, server) = server_with("a.ts", &pattern(10));
    let err = client()
        .get(&server.url("/absent.ts"), None, 1000, &no_cancel())
        .unwrap_err();
    assert_eq!(err.kind, NetErrorKind::Status(404));
    assert!(err.url.ends_with("/absent.ts"), "{err:?}");
    assert_eq!(server.requests().len(), 1, "aucun nouvel essai sur un 4xx");
    let io: IoError = err.into();
    assert!(matches!(
        io,
        IoError::Net {
            kind: NetErrorKind::Status(404),
            ..
        }
    ));
}

#[ma_trace::covers("NET.HTTP.06")]
#[test]
fn unreachable_typed() {
    // Port libéré juste après sa réservation : rien n'y écoute.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let url = url::Url::parse(&format!("http://127.0.0.1:{port}/a.ts")).unwrap();
    let c = client_with(|c| c.retries = 0);
    let err = c.get(&url, None, 1000, &no_cancel()).unwrap_err();
    assert_eq!(err.kind, NetErrorKind::Unreachable, "{err:?}");
}

#[ma_trace::covers("NET.HTTP.05")]
#[test]
fn retry_on_503() {
    let data = pattern(2000);
    let (_dir, server) = server_with("a.ts", &data);
    server.fault("/a.ts", Fault::StatusOnce(503));
    let body = client()
        .get(&server.url("/a.ts"), None, 10_000, &no_cancel())
        .unwrap();
    assert_eq!(body, data);
    assert_eq!(gets(&server, "/a.ts"), 2);
}

#[ma_trace::covers("NET.HTTP.05", "NET.HTTP.06")]
#[test]
fn status_5xx_exhausts_retries() {
    let (_dir, server) = server_with("a.ts", &pattern(10));
    server.fault("/a.ts", Fault::Status(503));
    let err = client()
        .get(&server.url("/a.ts"), None, 1000, &no_cancel())
        .unwrap_err();
    assert_eq!(err.kind, NetErrorKind::Status(503));
    assert_eq!(gets(&server, "/a.ts"), 3, "1 essai et 2 reprises");
}

#[ma_trace::covers("NET.CANCEL.01")]
#[test]
fn stall_cancel_under_500ms() {
    let (_dir, server) = server_with("a.ts", &pattern(1000));
    server.fault("/a.ts", Fault::Stall);
    let cancel = Arc::new(AtomicBool::new(false));
    let lifter = raise_after(Arc::clone(&cancel), Duration::from_millis(100));
    let err = client()
        .get(&server.url("/a.ts"), None, 10_000, &cancel)
        .unwrap_err();
    let done = Instant::now();
    let raised = lifter.join().unwrap();
    assert_eq!(err.kind, NetErrorKind::Cancelled);
    assert!(
        done.duration_since(raised) < Duration::from_millis(500),
        "{:?}",
        done.duration_since(raised)
    );
}

#[ma_trace::covers("NET.CANCEL.01")]
#[test]
fn cancel_interrupts_retries() {
    let (_dir, server) = server_with("a.ts", &pattern(10));
    server.fault("/a.ts", Fault::Status(503));
    server.fault("/a.ts", Fault::Latency(Duration::from_millis(150)));
    let cancel = Arc::new(AtomicBool::new(false));
    let lifter = raise_after(Arc::clone(&cancel), Duration::from_millis(250));
    let c = client_with(|c| c.retries = 50);
    let err = c
        .get(&server.url("/a.ts"), None, 1000, &cancel)
        .unwrap_err();
    let done = Instant::now();
    let raised = lifter.join().unwrap();
    assert_eq!(err.kind, NetErrorKind::Cancelled);
    assert!(done.duration_since(raised) < Duration::from_millis(500));
    // Un appel déjà annulé ne part pas.
    let before = server.requests().len();
    let err = c
        .get(&server.url("/a.ts"), None, 1000, &cancel)
        .unwrap_err();
    assert_eq!(err.kind, NetErrorKind::Cancelled);
    assert_eq!(server.requests().len(), before);
}

#[ma_trace::covers("NET.HTTP.04")]
#[test]
fn stall_times_out() {
    let (_dir, server) = server_with("a.ts", &pattern(1000));
    server.fault("/a.ts", Fault::Stall);
    let c = client_with(|c| c.read_timeout = Duration::from_millis(300));
    let t = Instant::now();
    let err = c
        .get(&server.url("/a.ts"), None, 10_000, &no_cancel())
        .unwrap_err();
    assert_eq!(err.kind, NetErrorKind::Timeout, "{err:?}");
    assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
}

#[ma_trace::covers("NET.HTTP.04")]
#[test]
fn default_delays() {
    let cfg = HttpConfig::default();
    assert_eq!(cfg.connect_timeout, Duration::from_secs(3));
    assert_eq!(cfg.read_timeout, Duration::from_secs(10));
    assert_eq!(cfg.retries, 2);
    assert!(cfg.ca_file.is_none());
    assert!(!cfg.insecure);
}

#[ma_trace::covers("NET.HTTP.05", "NET.HTTP.06")]
#[test]
fn cut_body_is_protocol_error() {
    let (_dir, server) = server_with("a.ts", &pattern(5000));
    server.fault("/a.ts", Fault::CutAfter(1000));
    let err = client()
        .get(&server.url("/a.ts"), None, 10_000, &no_cancel())
        .unwrap_err();
    assert_eq!(err.kind, NetErrorKind::Protocol, "{err:?}");
    assert_eq!(gets(&server, "/a.ts"), 3, "1 essai et 2 reprises");
}

#[ma_trace::covers("NET.HTTP.05", "NET.HTTP.06")]
#[test]
fn cut_once_retried() {
    let data = pattern(5000);
    let (_dir, server) = server_with("a.ts", &data);
    server.fault("/a.ts", Fault::CutOnce(1000));
    let body = client()
        .get(&server.url("/a.ts"), None, 10_000, &no_cancel())
        .unwrap();
    assert_eq!(body, data);
    assert_eq!(gets(&server, "/a.ts"), 2);
}

#[ma_trace::covers("NET.HTTP.02", "NET.HTTP.06")]
#[test]
fn text_body_capped() {
    let (_dir, server) = server_with("p.m3u8", &pattern(2048));
    let err = client()
        .get(&server.url("/p.m3u8"), None, 1024, &no_cancel())
        .unwrap_err();
    assert_eq!(err.kind, NetErrorKind::TooLarge);
    assert_eq!(gets(&server, "/p.m3u8"), 1, "pas de nouvel essai");
}

#[ma_trace::covers("NET.CANCEL.01")]
#[test]
fn source_cancel_token_stops_read() {
    let (_dir, server) = server_with("a.ts", &pattern(10_000));
    let cancel = Arc::new(AtomicBool::new(false));
    let src = HttpSource::open(client(), server.url("/a.ts"), Arc::clone(&cancel)).unwrap();
    server.fault("/a.ts", Fault::Stall);
    let lifter = raise_after(Arc::clone(&cancel), Duration::from_millis(100));
    let mut buf = [0u8; 188];
    let err = src.read_at(0, &mut buf).unwrap_err();
    let done = Instant::now();
    let raised = lifter.join().unwrap();
    assert!(
        matches!(
            err,
            IoError::Net {
                kind: NetErrorKind::Cancelled,
                ..
            }
        ),
        "{err:?}"
    );
    assert!(done.duration_since(raised) < Duration::from_millis(500));
}

#[ma_trace::covers("NET.HTTP.01")]
#[test]
fn rate_fault_throttles() {
    let data = pattern(2 << 20);
    let (_dir, server) = server_with("a.ts", &data);
    server.fault("/a.ts", Fault::Rate(1 << 20));
    let t = Instant::now();
    let body = client()
        .get(&server.url("/a.ts"), None, 4 << 20, &no_cancel())
        .unwrap();
    let took = t.elapsed();
    assert_eq!(body.len(), data.len());
    assert!(
        took >= Duration::from_millis(1800) && took <= Duration::from_secs(3),
        "{took:?}"
    );
}

#[ma_trace::covers("NET.HTTP.04")]
#[test]
fn slow_body_is_not_a_timeout() {
    // Le délai de lecture vaut par lecture du corps, pas pour la réponse entière.
    let data = pattern(600 << 10);
    let (_dir, server) = server_with("a.ts", &data);
    server.fault("/a.ts", Fault::Rate(400 << 10));
    let c = client_with(|c| c.read_timeout = Duration::from_millis(500));
    let body = c
        .get(&server.url("/a.ts"), None, 1 << 20, &no_cancel())
        .unwrap();
    assert_eq!(body, data);
}

#[ma_trace::covers("NET.HTTP.06")]
#[test]
fn modified_resource_detected() {
    let data = pattern(5000);
    let (dir, server) = server_with("a.ts", &data);
    let src = HttpSource::open(client(), server.url("/a.ts"), Arc::default()).unwrap();
    src.check_unchanged().unwrap();
    std::fs::write(dir.path().join("a.ts"), &data[..1000]).unwrap();
    assert!(matches!(
        src.check_unchanged(),
        Err(IoError::Truncated {
            expected_len: 5000,
            actual_len: 1000
        })
    ));
}

#[ma_trace::covers("NET.HTTP.04")]
#[test]
fn stall_mid_body_times_out() {
    let (_dir, server) = server_with("a.ts", &pattern(1 << 20));
    server.fault("/a.ts", Fault::StallAfter(100_000));
    let c = client_with(|c| c.read_timeout = Duration::from_millis(300));
    let t = Instant::now();
    let err = c
        .get(&server.url("/a.ts"), None, 2 << 20, &no_cancel())
        .unwrap_err();
    assert_eq!(err.kind, NetErrorKind::Timeout, "{err:?}");
    assert!(
        t.elapsed() < Duration::from_millis(800),
        "{:?}",
        t.elapsed()
    );
    assert_eq!(
        gets(&server, "/a.ts"),
        1,
        "un délai dépassé n'est pas rejoué"
    );
}

#[ma_trace::covers("NET.CANCEL.01")]
#[test]
fn cancel_during_download_under_500ms() {
    let (_dir, server) = server_with("a.ts", &pattern(1 << 20));
    server.fault("/a.ts", Fault::StallAfter(100_000));
    let cancel = Arc::new(AtomicBool::new(false));
    let lifter = raise_after(Arc::clone(&cancel), Duration::from_millis(200));
    let err = client()
        .get(&server.url("/a.ts"), None, 2 << 20, &cancel)
        .unwrap_err();
    let done = Instant::now();
    let raised = lifter.join().unwrap();
    assert_eq!(err.kind, NetErrorKind::Cancelled);
    assert!(done.duration_since(raised) < Duration::from_millis(500));
}

#[ma_trace::covers("NET.HTTP.02", "NET.HTTP.06")]
#[test]
fn head_404_is_not_a_fallback() {
    let (_dir, server) = server_with("a.ts", &pattern(10));
    let err = HttpSource::open(client(), server.url("/absent.ts"), Arc::default()).unwrap_err();
    assert!(matches!(
        err,
        IoError::Net {
            kind: NetErrorKind::Status(404),
            ..
        }
    ));
    assert_eq!(gets(&server, "/absent.ts"), 0, "{:?}", server.requests());
}

/// Décision du porteur (2026-12-22, M8b Tâche 0b) : l'erreur montrée porte l'URL telle que
/// saisie, identifiants et chaîne de requête compris ; les journaux techniques (`Debug`,
/// `Display`) restent masqués.
#[ma_trace::covers("NET.HTTP.06")]
#[test]
fn credentials_are_shown_in_errors_and_masked_in_logs() {
    let (_dir, server) = server_with("a.ts", &pattern(10));
    let mut url = server.url("/absent.ts?token=t0k");
    url.set_username("alice").unwrap();
    url.set_password(Some("secret")).unwrap();
    let err = client().get(&url, None, 100, &no_cancel()).unwrap_err();
    assert_eq!(err.kind, NetErrorKind::Status(404));
    assert_eq!(err.url, url.as_str());
    assert!(err.url.contains("alice:secret@") && err.url.contains("token=t0k"));
    for log in [format!("{err:?}"), err.to_string()] {
        assert!(!log.contains("alice") && !log.contains("secret"), "{log}");
    }
    // Converti en `IoError` (chemin de toutes les erreurs d'ouverture) : URL gardée entière,
    // formes de journal masquées.
    let io = IoError::from(err.clone());
    assert!(matches!(&io, IoError::Net { url: u, .. } if u.contains("alice:secret@")));
    for log in [format!("{io:?}"), io.to_string()] {
        assert!(!log.contains("alice") && !log.contains("secret"), "{log}");
    }
    // Journal d'ouverture : la source ouverte avec `user:pass@` ne les écrit pas.
    let mut url = server.url("/a.ts");
    url.set_username("alice").unwrap();
    url.set_password(Some("secret")).unwrap();
    let src = HttpSource::open(client(), url, Arc::default()).unwrap();
    let log = format!("{src:?}");
    assert!(
        log.contains("/a.ts") && !log.contains("alice") && !log.contains("secret"),
        "{log}"
    );
}

#[ma_trace::covers("NET.HTTP.03", "NET.HTTP.06")]
#[test]
fn invalid_redirects_are_protocol_errors() {
    let (_dir, server) = server_with("a.ts", &pattern(10));
    server.fault("/empty", Fault::Redirect(String::new()));
    server.fault("/ftp", Fault::Redirect("ftp://127.0.0.1/a.ts".into()));
    server.fault("/bare", Fault::Status(302));
    let c = client();
    for path in ["/empty", "/ftp", "/bare"] {
        let err = c
            .get(&server.url(path), None, 100, &no_cancel())
            .unwrap_err();
        assert_eq!(err.kind, NetErrorKind::Protocol, "{path} : {err:?}");
        assert_eq!(gets(&server, path), 1, "{path} : pas de nouvel essai");
    }
}

/// Fils `ma-net-http` vivants dans le processus.
fn helper_threads() -> usize {
    std::fs::read_dir("/proc/self/task")
        .unwrap()
        .filter_map(|t| std::fs::read_to_string(t.ok()?.path().join("comm")).ok())
        .filter(|c| c.trim() == "ma-net-http")
        .count()
}

#[ma_trace::covers("NET.CANCEL.01", "NET.HTTP.04")]
#[test]
fn abandoned_helper_ends_within_read_timeout() {
    let (_dir, server) = server_with("a.ts", &pattern(1 << 20));
    server.fault("/a.ts", Fault::StallAfter(100_000));
    let c = client_with(|c| c.read_timeout = Duration::from_millis(300));
    let cancel = Arc::new(AtomicBool::new(false));
    let lifter = raise_after(Arc::clone(&cancel), Duration::from_millis(100));
    let err = c
        .get(&server.url("/a.ts"), None, 2 << 20, &cancel)
        .unwrap_err();
    lifter.join().unwrap();
    assert_eq!(err.kind, NetErrorKind::Cancelled);
    assert!(
        helper_threads() > 0,
        "le fil est encore bloqué sur sa lecture"
    );
    let t = Instant::now();
    while helper_threads() > 0 {
        assert!(
            t.elapsed() < Duration::from_millis(1000),
            "fil auxiliaire encore vivant"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[ma_trace::covers("NET.HTTP.02")]
#[test]
fn get_range_or_whole_takes_full_body_from_server_without_range() {
    let data = pattern(5000);
    let (_dir, server) = server_with("a.ts", &data);
    let c = client();
    let url = server.url("/a.ts");
    let (body, whole) = c
        .get_range_or_whole(&url, 100..300, MAX_UNRANGED_BYTES, &no_cancel())
        .unwrap();
    assert!(!whole);
    assert_eq!(body, data[100..300]);
    server.fault("/a.ts", Fault::NoRange);
    let (body, whole) = c
        .get_range_or_whole(&url, 100..300, MAX_UNRANGED_BYTES, &no_cancel())
        .unwrap();
    assert!(whole);
    assert_eq!(body, data);
    assert_eq!(gets(&server, "/a.ts"), 2);
    // Ressource entière au-delà du plafond : refusée.
    let e = c
        .get_range_or_whole(&url, 100..300, 1000, &no_cancel())
        .unwrap_err();
    assert_eq!(e.kind, NetErrorKind::TooLarge);
    // `get` garde son refus d'une réponse `200` à une plage.
    let e = c.get(&url, Some(100..300), 200, &no_cancel()).unwrap_err();
    assert_eq!(e.kind, NetErrorKind::Protocol);
}

/// Ressource réécrite à la même taille : `ETag` (taille et date) changé, `Modified` ; la copie en
/// mémoire d'un serveur sans lecture partielle, elle, ne change jamais.
#[ma_trace::covers("NET.HTTP.06")]
#[test]
fn same_length_rewrite_detected_and_memory_copy_unchanged() {
    let data = pattern(5000);
    let (dir, server) = server_with("a.ts", &data);
    std::fs::write(dir.path().join("b.ts"), &data).unwrap();
    server.fault("/b.ts", Fault::NoRange);
    let src = HttpSource::open(client(), server.url("/a.ts"), Arc::default()).unwrap();
    let mem = HttpSource::open(client(), server.url("/b.ts"), Arc::default()).unwrap();
    assert!(mem.is_in_memory());
    src.check_unchanged().unwrap();
    std::thread::sleep(Duration::from_millis(20));
    let mut other = data.clone();
    other[0] ^= 0xFF;
    std::fs::write(dir.path().join("a.ts"), &other).unwrap();
    std::fs::write(dir.path().join("b.ts"), &other).unwrap();
    assert!(matches!(src.check_unchanged(), Err(IoError::Modified)));
    mem.check_unchanged().unwrap();
    let mut buf = [0u8; 1];
    mem.read_at(0, &mut buf).unwrap();
    assert_eq!(buf[0], data[0], "copie en mémoire, pas relue");
}

/// La source garde l'URL atteinte après redirection ; son `Debug` dit l'URL, la taille et le
/// mode, jamais le contenu.
#[ma_trace::covers("NET.HTTP.01", "NET.HTTP.02")]
#[test]
fn source_keeps_final_url_and_debug_shows_mode() {
    let data = pattern(3000);
    let (dir, server) = server_with("b.ts", &data);
    std::fs::write(dir.path().join("c.ts"), &data).unwrap();
    server.fault("/a.ts", Fault::Redirect("/b.ts".into()));
    server.fault("/c.ts", Fault::NoRange);
    let c = client_with(|cfg| cfg.read_timeout = Duration::from_secs(7));
    assert_eq!(c.config().read_timeout, Duration::from_secs(7));
    assert!(format!("{c:?}").contains("HttpClient"));
    let ranged = HttpSource::open(Arc::clone(&c), server.url("/a.ts"), Arc::default()).unwrap();
    assert_eq!(ranged.url(), &server.url("/b.ts"));
    let shown = format!("{ranged:?}");
    assert!(
        shown.contains("/b.ts") && shown.contains("3000") && shown.contains("range"),
        "{shown}"
    );
    let mem = HttpSource::open(c, server.url("/c.ts"), Arc::default()).unwrap();
    assert!(format!("{mem:?}").contains("mémoire"));
}

/// Redirection vers un schéma autre que HTTP(S), ou illisible : erreur typée, sans la suivre.
#[ma_trace::covers("NET.HTTP.03")]
#[test]
fn bad_redirects_are_typed_errors() {
    let (_dir, server) = server_with("b.ts", &pattern(10));
    server.fault("/ftp", Fault::Redirect("ftp://127.0.0.1/b.ts".into()));
    server.fault("/file", Fault::Redirect("file:///etc/passwd".into()));
    server.fault("/bad", Fault::Redirect("http://[::1".into()));
    for path in ["/ftp", "/file", "/bad"] {
        let err = client()
            .get(&server.url(path), None, 1000, &no_cancel())
            .unwrap_err();
        assert_eq!(err.kind, NetErrorKind::Protocol, "{path} : {err:?}");
        assert_eq!(gets(&server, path), 1, "{path}");
    }
}

/// Serveur qui lit les plages mais refuse `HEAD`, ou n'annonce pas la longueur au `HEAD` (bug du
/// porteur, M8b Tâche 21 : TS de 773 Mo ouvert par URL refusé « trop grand pour être lu d'un
/// bloc ») : la longueur vient du `Content-Range` d'un `GET` du 1er octet, les lectures se font
/// par plage, sans copie en mémoire.
#[ma_trace::covers("NET.HTTP.01", "NET.HTTP.02")]
#[test]
fn ranges_without_head_or_length_read_by_range() {
    let dir = tempfile::tempdir().unwrap();
    // Fichier creux au-delà du plafond de la copie en mémoire, avec un motif en tête et en queue.
    let len = MAX_UNRANGED_BYTES + (8 << 20);
    let data = pattern(4096);
    {
        use std::io::{Seek, SeekFrom, Write};
        let mut f = std::fs::File::create(dir.path().join("big.ts")).unwrap();
        f.set_len(len).unwrap();
        f.write_all(&data).unwrap();
        f.seek(SeekFrom::Start(len - 4096)).unwrap();
        f.write_all(&data).unwrap();
    }
    let server = TestServer::start(dir.path().to_path_buf());
    for (path, fault) in [("/big.ts", Fault::NoHead), ("/big.ts", Fault::NoLength)] {
        server.clear_faults(path);
        server.fault(path, fault.clone());
        let src = HttpSource::open(client(), server.url(path), Arc::default())
            .unwrap_or_else(|e| panic!("{fault:?} : {e:?}"));
        assert_eq!(src.len(), len, "{fault:?}");
        assert!(!src.is_in_memory(), "{fault:?}");
        let mut buf = vec![0u8; 4096];
        assert_eq!(src.read_at(0, &mut buf).unwrap(), 4096);
        assert_eq!(buf, data, "{fault:?}");
        assert_eq!(src.read_at(len - 4096, &mut buf).unwrap(), 4096);
        assert_eq!(buf, data, "{fault:?}");
    }
}

/// Revue de la Tâche 21 : `HEAD` complet (longueur) mais sans `Accept-Ranges`, ressource au-delà
/// du plafond de la copie en mémoire. Un serveur qui lit `Range` sans l'annoncer est lu par
/// plages (sonde `GET Range` d'un octet) ; un serveur qui ignore `Range` (type
/// `python -m http.server`) est refusé `TooLarge` sans lire la ressource (corps abandonné après
/// un octet).
#[ma_trace::covers("NET.HTTP.02")]
#[test]
fn length_without_accept_ranges_probes_range_beyond_cap() {
    let dir = tempfile::tempdir().unwrap();
    let len = MAX_UNRANGED_BYTES + (8 << 20);
    let data = pattern(4096);
    {
        use std::io::{Seek, SeekFrom, Write};
        let mut f = std::fs::File::create(dir.path().join("big.ts")).unwrap();
        f.set_len(len).unwrap();
        f.write_all(&data).unwrap();
        f.seek(SeekFrom::Start(len - 4096)).unwrap();
        f.write_all(&data).unwrap();
    }
    let server = TestServer::start(dir.path().to_path_buf());
    server.fault("/big.ts", Fault::NoAcceptRanges);
    let src = HttpSource::open(client(), server.url("/big.ts"), Arc::default()).unwrap();
    assert_eq!(src.len(), len);
    assert!(!src.is_in_memory());
    let mut buf = vec![0u8; 4096];
    assert_eq!(src.read_at(len - 4096, &mut buf).unwrap(), 4096);
    assert_eq!(buf, data);
    // Revue finale (engine m2) : plage servie sans longueur entière (`bytes 0-0/*`) : la
    // longueur du `HEAD` sert, lectures par plage, jamais `TooLarge`.
    server.clear_faults("/big.ts");
    server.fault("/big.ts", Fault::NoTotal);
    let src = HttpSource::open(client(), server.url("/big.ts"), Arc::default())
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(src.len(), len);
    assert!(!src.is_in_memory());
    assert_eq!(src.read_at(len - 4096, &mut buf).unwrap(), 4096);
    assert_eq!(buf, data);
    // `Range` ignoré : refus, sans lecture de la ressource.
    server.clear_faults("/big.ts");
    server.fault("/big.ts", Fault::NoRange);
    let t = Instant::now();
    let Err(err) = HttpSource::open(client(), server.url("/big.ts"), Arc::default()) else {
        panic!("TooLarge attendu");
    };
    assert!(
        matches!(
            err,
            IoError::Net {
                kind: NetErrorKind::TooLarge,
                ..
            }
        ),
        "{err:?}"
    );
    assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
}

/// Tête d'une ressource servie sans lecture partielle : le début du corps, la suite abandonnée,
/// jamais `TooLarge` (reconnaissance d'un manifeste à l'ouverture d'une URL, M8b Tâche 21).
#[ma_trace::covers("NET.HTTP.02")]
#[test]
fn prefix_of_unranged_resource() {
    let data = pattern(200_000);
    let (_dir, server) = server_with("a.ts", &data);
    server.fault("/a.ts", Fault::NoRange);
    let (body, whole) = client()
        .get_range_or_prefix(&server.url("/a.ts"), 0..16, &no_cancel())
        .unwrap();
    assert!(whole);
    assert_eq!(body, data[..16]);
    // Serveur qui lit les plages : la plage seule.
    server.clear_faults("/a.ts");
    let (body, whole) = client()
        .get_range_or_prefix(&server.url("/a.ts"), 100..116, &no_cancel())
        .unwrap();
    assert!(!whole);
    assert_eq!(body, data[100..116]);
}

/// Décision des tests de [`HttpClient::get_if`] : dès 8 octets, la ressource commence par `keep`.
fn keeps(head: &[u8]) -> Option<bool> {
    (head.len() >= 8).then(|| head.starts_with(b"keep"))
}

/// Une seule requête décide sur le début du corps, puis le lit en entier ou l'abandonne.
#[ma_trace::covers("NET.HTTP.01", "DASH.LIVE.01")]
#[test]
fn get_if_reads_whole_or_gives_up_in_one_request() {
    const LEN: usize = 300_000;
    let mut data = pattern(LEN);
    data[..4].copy_from_slice(b"keep");
    let (dir, server) = server_with("a.bin", &data);
    let mut other = data.clone();
    other[..4].copy_from_slice(b"drop");
    std::fs::write(dir.path().join("b.bin"), &other).unwrap();
    std::fs::write(dir.path().join("c.bin"), b"keep").unwrap();
    let get = |name: &str, max| client().get_if(&server.url(name), max, keeps, &no_cancel());
    for no_range in [false, true] {
        if no_range {
            for f in ["/a.bin", "/b.bin", "/c.bin"] {
                server.fault(f, Fault::NoRange);
            }
        }
        let before = gets(&server, "/a.bin");
        let (_, body, whole) = get("a.bin", 1 << 20).unwrap();
        assert!(whole && body == data, "{} octets", body.len());
        assert_eq!(gets(&server, "/a.bin"), before + 1);
        // Refusée : le début seulement, la suite abandonnée, même au-delà du plafond.
        for max in [1 << 20, 1000] {
            let (_, body, whole) = get("b.bin", max).unwrap();
            assert!(!whole && body.len() >= 8 && other.starts_with(&body));
        }
        // Voulue mais trop longue : refus, jamais un corps coupé.
        let e = get("a.bin", 1000).unwrap_err();
        assert_eq!(e.kind, NetErrorKind::TooLarge);
        // Au plafond exact, et plus courte que ce que la décision demande.
        assert_eq!(get("a.bin", LEN as u64).unwrap().1.len(), LEN);
        assert_eq!(get("c.bin", 1000).unwrap().1, b"keep");
    }
    assert!(server.requests().iter().all(|(m, _, _)| m == "GET"));
}
