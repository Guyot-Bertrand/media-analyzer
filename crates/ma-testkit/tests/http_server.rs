//! Binaire `test-http-server` : lancé, il annonce son port, sert un fichier et s'arrête à la
//! fermeture de son entrée standard.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[test]
fn binary_serves_and_stops_on_stdin_close() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.ts"), b"0123456789").unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_test-http-server"))
        .arg("--root")
        .arg(dir.path())
        .args(["--fault", "/gone.ts=404"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    out.read_line(&mut line).unwrap();
    let port: u16 = line.trim().strip_prefix("PORT ").unwrap().parse().unwrap();

    let get = |path: &str| {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        write!(
            s,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nRange: bytes=2-5\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut resp = String::new();
        s.read_to_string(&mut resp).unwrap();
        resp
    };
    let resp = get("/a.ts");
    assert!(resp.starts_with("HTTP/1.1 206"), "{resp}");
    assert!(resp.ends_with("2345"), "{resp}");
    assert!(get("/gone.ts").starts_with("HTTP/1.1 404"));

    drop(child.stdin.take());
    let t = Instant::now();
    loop {
        if child.try_wait().unwrap().is_some() {
            break;
        }
        assert!(t.elapsed() < Duration::from_secs(1), "arrêt trop lent");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn binary_tls_announces_ca() {
    let dir = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_test-http-server"))
        .arg("--root")
        .arg(dir.path())
        .arg("--tls")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut port = String::new();
    out.read_line(&mut port).unwrap();
    assert!(port.starts_with("PORT "));
    let mut ca = String::new();
    out.read_line(&mut ca).unwrap();
    let ca = std::path::PathBuf::from(ca.trim().strip_prefix("CA ").unwrap());
    assert!(
        std::fs::read_to_string(&ca)
            .unwrap()
            .contains("BEGIN CERTIFICATE")
    );
    drop(child.stdin.take());
    let status = child.wait().unwrap();
    assert!(status.success());
    assert!(!ca.exists(), "PEM de l'autorité supprimé à l'arrêt");
}

/// Une faute posée sur `*` vaut pour toutes les requêtes, en plus de celles du chemin.
#[test]
fn fault_on_every_path() {
    use ma_testkit::http::{Fault, TestServer};
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.ts"), b"0123456789").unwrap();
    std::fs::write(dir.path().join("b.ts"), b"0123456789").unwrap();
    let server = TestServer::start(dir.path().to_path_buf());
    server.fault("*", Fault::Status(503));
    server.fault("/b.ts", Fault::NoHead);
    let status = |method: &str, path: &str| {
        let mut s = TcpStream::connect(("127.0.0.1", server.port())).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        write!(
            s,
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut resp = String::new();
        s.read_to_string(&mut resp).unwrap();
        resp.lines().next().unwrap_or_default().to_owned()
    };
    assert_eq!(status("GET", "/a.ts"), "HTTP/1.1 503 Service Unavailable");
    assert_eq!(status("GET", "/b.ts"), "HTTP/1.1 503 Service Unavailable");
    server.clear_faults("*");
    assert_eq!(status("GET", "/a.ts").split(' ').nth(1), Some("200"));
    assert_eq!(status("HEAD", "/b.ts").split(' ').nth(1), Some("405"));
}

/// `Fault::Hold` : la requête attend tant que la faute est posée, puis elle est servie.
#[test]
fn hold_serves_once_cleared() {
    use ma_testkit::http::{Fault, TestServer};
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.ts"), b"0123456789").unwrap();
    let server = TestServer::start(dir.path().to_path_buf());
    server.fault("/a.ts", Fault::Hold);
    let url = server.url("/a.ts");
    let port = url.port().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        write!(
            s,
            "GET /a.ts HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut resp = String::new();
        s.read_to_string(&mut resp).unwrap();
        tx.send(resp).unwrap();
    });
    assert!(
        rx.recv_timeout(Duration::from_millis(300)).is_err(),
        "réponse rendue pendant la retenue"
    );
    server.clear_faults("/a.ts");
    let resp = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
    assert!(resp.ends_with("0123456789"), "{resp}");
}
