//! HTTPS contre le serveur de test local à certificat auto-signé.

use std::sync::atomic::AtomicBool;

use ma_io::NetErrorKind;
use ma_net::{HttpClient, HttpConfig};
use ma_testkit::http::{Fault, TestServer};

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

/// URL de `path` sur `server`, au nom `localhost` (autre hôte que `127.0.0.1`).
fn localhost_url(server: &TestServer, path: &str) -> url::Url {
    let mut u = server.url(path);
    u.set_host(Some("localhost")).unwrap();
    u
}

#[ma_trace::covers("NET.TLS.02", "NET.HTTP.03")]
#[test]
fn redirect_records_the_host_actually_reached() {
    // A (127.0.0.1, autorité connue) redirige vers B (`localhost`, autorité inconnue).
    let (_da, a, ca_a) = tls_server();
    let (_db, b, _ca_b) = tls_server();
    a.fault(
        "/r.ts",
        Fault::Redirect(localhost_url(&b, "/a.ts").to_string()),
    );
    let strict = HttpClient::new(HttpConfig {
        ca_file: Some(ca_a.clone()),
        ..HttpConfig::default()
    })
    .unwrap();
    let cancel = AtomicBool::new(false);
    let err = strict.get(&a.url("/r.ts"), None, 100, &cancel).unwrap_err();
    assert_eq!(err.kind, NetErrorKind::Certificate, "{err:?}");
    assert!(err.url.contains("localhost"), "{err:?}");

    let lax = HttpClient::new(HttpConfig {
        ca_file: Some(ca_a),
        insecure: true,
        ..HttpConfig::default()
    })
    .unwrap();
    let body = lax.get(&a.url("/r.ts"), None, 100, &cancel).unwrap();
    assert_eq!(body, b"0123456789abcdef");
    assert_eq!(lax.insecure_hosts(), vec!["localhost".to_string()]);
    let events = lax.insecure_events();
    assert_eq!(events.len(), 1);
    assert!(events[0].1.len() > 3, "{events:?}");
    // A reste vérifié : une lecture directe n'ajoute rien.
    lax.get(&a.url("/a.ts"), None, 100, &cancel).unwrap();
    assert_eq!(lax.insecure_hosts(), vec!["localhost".to_string()]);
    let meta = lax.head(&a.url("/r.ts"), &cancel).unwrap();
    assert_eq!(meta.final_url, localhost_url(&b, "/a.ts"));
}

#[ma_trace::covers("NET.TLS.02", "NET.HTTP.03")]
#[test]
fn plain_redirect_to_bad_certificate() {
    let dir = tempfile::tempdir().unwrap();
    let plain = TestServer::start(dir.path().to_path_buf());
    let (_db, b, _ca) = tls_server();
    plain.fault(
        "/r.ts",
        Fault::Redirect(localhost_url(&b, "/a.ts").to_string()),
    );
    let lax = HttpClient::new(HttpConfig {
        insecure: true,
        ..HttpConfig::default()
    })
    .unwrap();
    lax.get(&plain.url("/r.ts"), None, 100, &AtomicBool::new(false))
        .unwrap();
    assert_eq!(lax.insecure_hosts(), vec!["localhost".to_string()]);
}

#[ma_trace::covers("NET.TLS.02", "NET.HTTP.03")]
#[test]
fn https_to_http_redirect_refused_unless_insecure() {
    let (_da, a, ca_a) = tls_server();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("c.ts"), b"clair").unwrap();
    let plain = TestServer::start(dir.path().to_path_buf());
    a.fault("/r.ts", Fault::Redirect(plain.url("/c.ts").to_string()));
    let cancel = AtomicBool::new(false);
    let strict = HttpClient::new(HttpConfig {
        ca_file: Some(ca_a.clone()),
        ..HttpConfig::default()
    })
    .unwrap();
    let err = strict.get(&a.url("/r.ts"), None, 100, &cancel).unwrap_err();
    assert_eq!(err.kind, NetErrorKind::Protocol, "{err:?}");
    assert!(err.detail.contains("HTTP"), "{err:?}");
    assert!(
        plain.requests().is_empty(),
        "la cible en clair n'est pas contactée"
    );

    let lax = HttpClient::new(HttpConfig {
        ca_file: Some(ca_a),
        insecure: true,
        ..HttpConfig::default()
    })
    .unwrap();
    let body = lax.get(&a.url("/r.ts"), None, 100, &cancel).unwrap();
    assert_eq!(body, b"clair");
    let events = lax.insecure_events();
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].0, "127.0.0.1");
    assert!(events[0].1.contains("HTTPS"), "{events:?}");
}

#[ma_trace::covers("NET.TLS.02")]
#[test]
fn downgrade_target_stays_verified_over_https() {
    // A (autorité connue) redirige vers P, en clair, sur le même hôte 127.0.0.1.
    let (_da, a, ca_a) = tls_server();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("c.ts"), b"clair").unwrap();
    let plain = TestServer::start(dir.path().to_path_buf());
    a.fault("/r.ts", Fault::Redirect(plain.url("/c.ts").to_string()));
    let (_dc, c, _ca_c) = tls_server();
    let (_dd, d, _ca_d) = tls_server();
    let lax = HttpClient::new(HttpConfig {
        ca_file: Some(ca_a),
        insecure: true,
        ..HttpConfig::default()
    })
    .unwrap();
    let cancel = AtomicBool::new(false);
    lax.get(&a.url("/r.ts"), None, 100, &cancel).unwrap();
    assert_eq!(lax.insecure_events().len(), 1);
    // C, en HTTPS sur le même hôte, passe d'abord par la vérification : l'erreur de
    // certificat est retenue, avec l'origine.
    lax.get(&c.url("/a.ts"), None, 100, &cancel).unwrap();
    let events = lax.insecure_events();
    assert_eq!(events.len(), 2, "{events:?}");
    assert!(
        events[1]
            .1
            .contains(&format!("https://127.0.0.1:{}", c.port())),
        "{events:?}"
    );
    // D, autre port du même hôte : vérifié à son tour, sa propre erreur est retenue.
    lax.get(&d.url("/a.ts"), None, 100, &cancel).unwrap();
    assert_eq!(lax.insecure_events().len(), 3);
    // A, certificat valide : vérifié, rien de plus.
    lax.get(&a.url("/a.ts"), None, 100, &cancel).unwrap();
    assert_eq!(lax.insecure_events().len(), 3);
    assert_eq!(lax.insecure_hosts(), vec!["127.0.0.1".to_string()]);
}

/// URL lue par le processus fils de [`system_certificates_stay_accepted`].
const CHILD_URL: &str = "MA_TEST_TLS_URL";
/// Fichier de CA donné en plus au processus fils, s'il y en a un.
const CHILD_CA: &str = "MA_TEST_TLS_CA";

/// Les autorités du système valent sans fichier de CA, et en plus de celui des réglages. Elles se
/// lisent dans `SSL_CERT_FILE`, propre à un processus : la lecture se fait dans un processus fils
/// (ce même test, relancé avec l'URL à lire).
#[ma_trace::covers("NET.TLS.01")]
#[test]
fn system_certificates_stay_accepted() {
    if let Ok(url) = std::env::var(CHILD_URL) {
        let c = HttpClient::new(HttpConfig {
            ca_file: std::env::var_os(CHILD_CA).map(Into::into),
            ..HttpConfig::default()
        })
        .unwrap();
        let url = url.parse().unwrap();
        let body = c.get(&url, None, 100, &AtomicBool::new(false)).unwrap();
        assert_eq!(body, b"0123456789abcdef");
        return;
    }
    let (_dir, server, ca) = tls_server();
    let (_other_dir, _other, other_ca) = tls_server();
    let child = |system: &std::path::Path, extra: Option<&std::path::Path>| {
        let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
        cmd.args(["--exact", "system_certificates_stay_accepted"])
            .env(CHILD_URL, server.url("/a.ts").to_string())
            .env("SSL_CERT_FILE", system)
            .env_remove("SSL_CERT_DIR")
            .env_remove(CHILD_CA);
        if let Some(extra) = extra {
            cmd.env(CHILD_CA, extra);
        }
        cmd.output().unwrap().status.success()
    };
    assert!(child(&ca, None), "autorité du système seule");
    assert!(child(&ca, Some(&other_ca)), "avec un autre fichier de CA");
    // Témoin : une autre autorité du système ne suffit pas.
    assert!(!child(&other_ca, None), "autorité inconnue acceptée");
}
