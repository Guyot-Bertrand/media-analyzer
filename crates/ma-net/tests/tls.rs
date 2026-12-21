//! HTTPS contre le serveur de test local à certificat auto-signé.

use std::sync::atomic::AtomicBool;

use ma_io::NetErrorKind;
use ma_net::{HttpClient, HttpConfig};
use ma_testkit::http::TestServer;

fn tls_server() -> (tempfile::TempDir, TestServer, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.ts"), b"0123456789abcdef").unwrap();
    let (server, ca) = TestServer::start_tls(dir.path().to_path_buf());
    (dir, server, ca)
}

#[ma_trace::covers("NET.TLS.02")]
#[test]
fn self_signed_refused_by_default() {
    let (_dir, server, _ca) = tls_server();
    let c = HttpClient::new(HttpConfig::default()).unwrap();
    let err = c
        .get(&server.url("/a.ts"), None, 100, &AtomicBool::new(false))
        .unwrap_err();
    assert_eq!(err.kind, NetErrorKind::Certificate, "{err:?}");
    assert_eq!(c.insecure_hosts(), Vec::<String>::new());
}

#[ma_trace::covers("NET.TLS.01")]
#[test]
fn ca_file_accepts() {
    let (_dir, server, ca) = tls_server();
    let c = HttpClient::new(HttpConfig {
        ca_file: Some(ca),
        ..HttpConfig::default()
    })
    .unwrap();
    let body = c
        .get(&server.url("/a.ts"), Some(4..8), 4, &AtomicBool::new(false))
        .unwrap();
    assert_eq!(body, b"4567");
    assert_eq!(c.insecure_hosts(), Vec::<String>::new());
}

#[ma_trace::covers("NET.TLS.02")]
#[test]
fn insecure_accepts_and_records_host() {
    let (_dir, server, _ca) = tls_server();
    let c = HttpClient::new(HttpConfig {
        insecure: true,
        ..HttpConfig::default()
    })
    .unwrap();
    let cancel = AtomicBool::new(false);
    let body = c.get(&server.url("/a.ts"), None, 100, &cancel).unwrap();
    assert_eq!(body, b"0123456789abcdef");
    let meta = c.head(&server.url("/a.ts"), &cancel).unwrap();
    assert_eq!(meta.len, Some(16));
    assert_eq!(c.insecure_hosts(), vec!["127.0.0.1".to_string()]);
}

#[ma_trace::covers("NET.TLS.02")]
#[test]
fn insecure_with_valid_certificate_records_nothing() {
    let (_dir, server, ca) = tls_server();
    let c = HttpClient::new(HttpConfig {
        insecure: true,
        ca_file: Some(ca),
        ..HttpConfig::default()
    })
    .unwrap();
    c.get(&server.url("/a.ts"), None, 100, &AtomicBool::new(false))
        .unwrap();
    assert_eq!(c.insecure_hosts(), Vec::<String>::new());
}

#[ma_trace::covers("NET.TLS.01")]
#[test]
fn unreadable_ca_is_error() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("absent.pem");
    assert!(
        HttpClient::new(HttpConfig {
            ca_file: Some(missing),
            ..HttpConfig::default()
        })
        .is_err()
    );
    let junk = dir.path().join("junk.pem");
    std::fs::write(&junk, b"pas un certificat").unwrap();
    assert!(
        HttpClient::new(HttpConfig {
            ca_file: Some(junk),
            ..HttpConfig::default()
        })
        .is_err()
    );
}
