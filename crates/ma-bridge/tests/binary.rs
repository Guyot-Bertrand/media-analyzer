//! Binaire `ma-bridge` : imprime `URL: <url>`, sert, s'arrête proprement sur SIGTERM ; refuse
//! une option inconnue.

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};

#[test]
fn binary_prints_its_url_and_stops_on_sigterm() {
    let config = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_ma-bridge"))
        .args(["--port", "0"])
        .env("XDG_CONFIG_HOME", config.path())
        .env("MA_WORK_DIR", work.path())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let url = line
        .trim_end()
        .strip_prefix("URL: ")
        .unwrap_or_else(|| panic!("{line}"));
    let (base, token) = url.split_once("/?token=").unwrap();
    assert!(base.starts_with("http://127.0.0.1:"), "{url}");
    assert!(base.ends_with("/media-analyzer"), "{url}");
    assert_eq!(token.len(), 64);

    // Le pont répond (statique absent : 404) ; puis SIGTERM l'arrête avec succès.
    let rt = tokio::runtime::Runtime::new().unwrap();
    let status = rt.block_on(async { reqwest::get(format!("{base}/")).await.unwrap().status() });
    assert_eq!(status.as_u16(), 404);
    let killed = Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(killed.success());
    assert!(child.wait().unwrap().success());
}

#[test]
fn binary_refuses_unknown_options() {
    let out = Command::new(env!("CARGO_BIN_EXE_ma-bridge"))
        .arg("--bogus")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.contains("option inconnue : « --bogus »"), "{err}");
    assert!(err.contains(ma_bridge::USAGE), "{err}");
}
