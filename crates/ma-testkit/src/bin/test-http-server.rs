//! Serveur HTTP(S) de test lançable depuis un autre processus (tests e2e de l'interface) :
//! enveloppe mince de `ma_testkit::http::TestServer`.
//!
//! `test-http-server --root <dossier> [--tls] [--fault <chemin>=<faute>]…`
//!
//! Écrit `PORT <n>` (et `CA <chemin>` en TLS) sur la sortie standard, puis sert jusqu'à la
//! fermeture de l'entrée standard. Fautes : voir `ma_testkit::http::parse_fault`.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use ma_testkit::http::{TestServer, parse_fault};

fn main() -> ExitCode {
    let mut root = None;
    let mut tls = false;
    let mut faults = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--root" => root = args.next().map(PathBuf::from),
            "--tls" => tls = true,
            "--fault" => {
                let Some(spec) = args.next() else {
                    eprintln!("--fault : <chemin>=<faute> attendu");
                    return ExitCode::from(2);
                };
                let Some((path, fault)) = spec.split_once('=') else {
                    eprintln!("--fault : <chemin>=<faute> attendu, reçu {spec}");
                    return ExitCode::from(2);
                };
                match parse_fault(fault) {
                    Ok(f) => faults.push((path.to_string(), f)),
                    Err(e) => {
                        eprintln!("{e}");
                        return ExitCode::from(2);
                    }
                }
            }
            _ => {
                eprintln!("argument inconnu : {a}");
                return ExitCode::from(2);
            }
        }
    }
    let Some(root) = root else {
        eprintln!("usage : test-http-server --root <dossier> [--tls] [--fault <chemin>=<faute>]…");
        return ExitCode::from(2);
    };
    let (server, ca) = if tls {
        let (s, ca) = TestServer::start_tls(root);
        (s, Some(ca))
    } else {
        (TestServer::start(root), None)
    };
    for (path, f) in faults {
        server.fault(&path, f);
    }
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "PORT {}", server.port());
    if let Some(ca) = ca {
        let _ = writeln!(out, "CA {}", ca.display());
    }
    let _ = out.flush();
    drop(out);
    // Sert jusqu'à la fermeture de l'entrée standard.
    let mut sink = [0u8; 256];
    let mut stdin = std::io::stdin().lock();
    while matches!(stdin.read(&mut sink), Ok(n) if n > 0) {}
    drop(server);
    ExitCode::SUCCESS
}
