//! Binaire `media-analyzer` : réglages, espace de travail et dossier Téléchargements temporaires
//! (`XDG_CONFIG_HOME`, `MA_WORK_DIR`). Mode de la 0.6 (`--browser`) : port libre choisi par le système, jeton aléatoire
//! de session lu sur la ligne `URL:`, jamais de navigateur (`--no-browser`). Fenêtre : voir
//! « Fenêtre » plus bas.

use std::io::{BufRead, BufReader};
use std::os::unix::fs::DirBuilderExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use futures_util::{SinkExt as _, StreamExt as _};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

/// Port et jeton d'une URL `http://127.0.0.1:<port>/media-analyzer/?token=<64 hex>`.
fn url_parts(url: &str) -> (u16, String) {
    let rest = url.strip_prefix("http://127.0.0.1:").expect(url);
    let (port, rest) = rest.split_once("/media-analyzer/?token=").expect(url);
    (port.parse().expect(url), rest.to_owned())
}

/// Environnement isolé d'un test.
struct Env {
    config: tempfile::TempDir,
    work: tempfile::TempDir,
    app: tempfile::TempDir,
}

impl Env {
    fn new() -> Env {
        let app = tempfile::tempdir().unwrap();
        std::fs::write(app.path().join("index.html"), "<!doctype html>").unwrap();
        let config = tempfile::tempdir().unwrap();
        // Téléchargements du test : le lancement les lit, jamais le vrai dossier.
        let downloads = config.path().join("telechargements");
        std::fs::create_dir(&downloads).unwrap();
        std::fs::write(
            config.path().join("user-dirs.dirs"),
            format!("XDG_DOWNLOAD_DIR=\"{}\"\n", downloads.display()),
        )
        .unwrap();
        Env {
            config,
            work: tempfile::tempdir().unwrap(),
            app,
        }
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_media-analyzer"));
        c.args(args)
            .env("XDG_CONFIG_HOME", self.config.path())
            .env("MA_WORK_DIR", self.work.path())
            // Sortie d'erreur hors terminal : jamais de notification du bureau en test.
            .env("MA_NO_NOTIFY", "1")
            .stdin(Stdio::null());
        c
    }

    fn output(&self, args: &[&str]) -> Output {
        self.cmd(args).output().unwrap()
    }

    fn static_dir(&self) -> &str {
        self.app.path().to_str().unwrap()
    }

    /// Lance `args` et attend la ligne `URL: <url>` ; rend le processus et l'URL.
    fn spawn_until_url(&self, args: &[&str]) -> (Running, String) {
        let (running, url, _) = self.spawn_logged(args, Stdio::inherit());
        (running, url)
    }

    /// Comme [`Env::spawn_until_url`], sortie d'erreur vers `stderr` ; rend aussi la sortie
    /// standard (lignes déjà lues comprises) à lire jusqu'au bout.
    fn spawn_logged(
        &self,
        args: &[&str],
        stderr: impl Into<Stdio>,
    ) -> (Running, String, Box<dyn FnOnce() -> String>) {
        let mut child = self
            .cmd(args)
            .stdout(Stdio::piped())
            .stderr(stderr)
            .spawn()
            .unwrap();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        let mut running = Running(Some(child));
        let mut seen = String::new();
        let mut line = String::new();
        loop {
            line.clear();
            if out.read_line(&mut line).unwrap() == 0 {
                let status = running.wait();
                panic!("sorti sans imprimer son URL : {status}");
            }
            seen.push_str(&line);
            if let Some(url) = line.trim_end().strip_prefix("URL: ") {
                let url = url.to_owned();
                let rest = Box::new(move || {
                    let mut all = seen;
                    std::io::Read::read_to_string(&mut out, &mut all).unwrap();
                    all
                });
                return (running, url, rest);
            }
        }
    }
}

/// WebSocket du pont sur `port`, jeton en sous-protocole `ma-token.<jeton>` comme l'interface.
async fn ws_connect(
    port: u16,
    token: &str,
) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>> {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
    let mut req = format!("ws://127.0.0.1:{port}/media-analyzer/ws")
        .into_client_request()
        .unwrap();
    req.headers_mut().insert(
        "sec-websocket-protocol",
        format!("ma-bridge, ma-token.{token}").parse().unwrap(),
    );
    tokio_tungstenite::connect_async(req).await.unwrap().0
}

/// Code HTTP de `GET /media-analyzer/host/info` sur `port`, avec `token` s'il est donné.
async fn host_info_status(port: u16, token: Option<&str>) -> u16 {
    let mut req = reqwest::Client::new()
        .get(format!("http://127.0.0.1:{port}/media-analyzer/host/info"))
        .header("x-ma-client", "1");
    if let Some(t) = token {
        req = req.header("x-ma-token", t);
    }
    req.send().await.unwrap().status().as_u16()
}

/// Processus lancé par le test, tué s'il survit au test (échec en cours de route).
struct Running(Option<Child>);

impl Running {
    fn pid(&self) -> u32 {
        self.0.as_ref().unwrap().id()
    }

    fn sigterm(&self) {
        let ok = Command::new("kill")
            .args(["-TERM", &self.pid().to_string()])
            .status()
            .unwrap();
        assert!(ok.success());
    }

    fn wait(&mut self) -> std::process::ExitStatus {
        self.0.take().unwrap().wait().unwrap()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(mut c) = self.0.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// Fichiers de l'instance `pid` dans le dossier de travail (verrou et bases de session).
fn instance_files(work: &Path, pid: u32) -> Vec<String> {
    let prefix = format!("ma-{pid}-");
    std::fs::read_dir(work)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(&prefix))
        .collect()
}

fn has_ext(name: &str, ext: &str) -> bool {
    Path::new(name).extension().is_some_and(|e| e == ext)
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

#[test]
fn version_flag_prints_version_and_ffmpeg_feature() {
    let o = Env::new().output(&["--version"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(
        stdout(&o),
        format!(
            "media-analyzer {} (FFmpeg {})\n",
            env!("CARGO_PKG_VERSION"),
            ma_ffmpeg::FFMPEG_FEATURE
        )
    );
    assert_eq!(env!("CARGO_PKG_VERSION"), "0.10.0");
}

/// Reports de la 0.6 : erreurs d'usage et aide de clap en français ; usage invalide : code 2,
/// message sur la sortie d'erreur ; aide : code 0, sur la sortie standard.
#[test]
fn usage_errors_are_french() {
    let env = Env::new();
    // Textes anglais de clap qui ne doivent plus paraître.
    let english = [
        "error:",
        "Usage:",
        "For more information",
        "unexpected argument",
        "a value is required",
        "invalid value",
        "required arguments",
        "cannot be used with",
        "unrecognized subcommand",
        "invalid digit",
        "Print help",
        "Print version",
        "[OPTIONS]",
        "Options:",
        "Commands:",
        "Arguments:",
        "tip:",
    ];
    let no_english = |text: &str| {
        for e in english {
            assert!(!text.contains(e), "« {e} » dans :\n{text}");
        }
    };
    // Arguments, message attendu, ligne d'utilisation donnée (clap n'en joint pas aux erreurs de
    // valeur).
    let cases: [(&[&str], &str, bool); 6] = [
        (&["--inconnue"], "argument inattendu « --inconnue »", true),
        (&["--port", "1234"], "argument inattendu « --port »", true),
        (
            &["--no-browser"],
            "arguments obligatoires absents :\n  --browser",
            true,
        ),
        (
            &["--browser", "f.ts"],
            "ne peut pas être utilisé avec",
            true,
        ),
        (
            &["serve"],
            "valeur « serve » invalide pour « [FICHIER] » : sous-commande retirée",
            false,
        ),
        (
            &["url"],
            "valeur « url » invalide pour « [FICHIER] » : sous-commande retirée",
            false,
        ),
    ];
    for (args, want, usage) in cases {
        let o = env.output(args);
        let err = stderr(&o);
        assert_eq!(o.status.code(), Some(2), "{args:?} : {err}");
        assert!(err.starts_with("erreur : "), "{args:?} : {err}");
        assert!(err.contains(want), "{args:?} : {err}");
        assert_eq!(
            err.contains("Utilisation : media-analyzer"),
            usage,
            "{args:?} : {err}"
        );
        assert!(
            err.contains("Pour en savoir plus, essayer « --help »."),
            "{args:?} : {err}"
        );
        no_english(&err);
        assert_eq!(stdout(&o), "", "{args:?}");
    }
    // Suggestion d'une option proche, en français.
    let err = stderr(&env.output(&["--brower"]));
    assert!(err.contains("vouliez-vous dire « --browser » ?"), "{err}");
    no_english(&err);
}

/// Reports de la 0.6 : aide en français, code 0, sur la sortie standard ; plus de sous-commande.
#[test]
fn help_is_french() {
    let env = Env::new();
    // Aide : français, code 0, sur la sortie standard ; celle des sous-commandes aussi.
    for (args, want) in [(&["--help"][..], "Arguments :"), (&["-h"], "Options :")] {
        let o = env.output(args);
        assert!(o.status.success(), "{args:?} : {}", stderr(&o));
        let out = stdout(&o);
        assert!(out.contains("Utilisation : "), "{args:?} : {out}");
        assert!(out.contains("Options :"), "{args:?} : {out}");
        assert!(out.contains("Affiche l'aide"), "{args:?} : {out}");
        assert!(out.contains(want), "{args:?} : {out}");
        for e in [
            "Usage:",
            "Options:",
            "Commands:",
            "Arguments:",
            "Print help",
            "Print version",
            "[OPTIONS]",
        ] {
            assert!(!out.contains(e), "« {e} » dans :\n{out}");
        }
    }
    let out = stdout(&env.output(&["--help"]));
    assert!(out.contains("Affiche la version"), "{out}");
    assert!(out.contains("media-analyzer --browser"), "{out}");
    for gone in ["--port", "Commandes", "serve", "url"] {
        assert!(!out.contains(gone), "« {gone} » dans :\n{out}");
    }
}

/// Revue finale (couverture) : moteur impossible à démarrer (dossier de travail inutilisable,
/// ici un fichier) : échec en clair, code 1, sans URL imprimée.
#[test]
fn an_unusable_work_dir_fails_naming_the_engine() {
    let env = Env::new();
    let file = env.work.path().join("not-a-dir");
    std::fs::write(&file, "").unwrap();
    let o = env
        .cmd(&["--browser", "--no-browser", "--static", env.static_dir()])
        .env("MA_WORK_DIR", &file)
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    let err = stderr(&o);
    assert!(
        err.contains("démarrage du moteur : dossier de travail indisponible ("),
        "{err}"
    );
    assert!(!stdout(&o).contains("URL:"), "{}", stdout(&o));
}

/// `--browser --no-browser` : URL éphémère (port libre, jeton aléatoire de session de 64
/// chiffres hexadécimaux) ; le jeton est exigé par les routes du pont, pas par les fichiers de
/// l'interface.
#[test]
fn browser_mode_prints_an_ephemeral_url_with_its_token() {
    let env = Env::new();
    let (mut app, url) =
        env.spawn_until_url(&["--browser", "--no-browser", "--static", env.static_dir()]);
    let (port, token) = url_parts(&url);
    assert_ne!(port, 27820);
    assert_eq!(token.len(), 64, "{token}");
    assert!(token.chars().all(|c| c.is_ascii_hexdigit()), "{token}");
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        assert_eq!(reqwest::get(&url).await.unwrap().status().as_u16(), 200);
        assert_eq!(host_info_status(port, Some(&token)).await, 200);
        assert_eq!(host_info_status(port, None).await, 401);
        assert_eq!(host_info_status(port, Some("faux")).await, 401);
    });
    app.sigterm();
    assert!(app.wait().success());
}

/// Au lancement, l'application retire les fichiers partiels d'une instance tuée, et eux seuls
/// (décision du porteur, 2026-12-26 ; `NET.DL.01`).
#[test]
fn launch_sweeps_unfinished_downloads() {
    let env = Env::new();
    let user = env.config.path().join("telechargements");
    let work = env.work.path().join("downloads");
    std::fs::create_dir(&work).unwrap();
    let part = ".media-analyzer-copy-999999999-1a2b-0-0.part";
    let dead = [user.join(part), work.join(part)];
    let other = user.join("film.ts.part");
    for f in dead.iter().chain([&other]) {
        std::fs::write(f, b"x").unwrap();
    }
    let (_app, _url) =
        env.spawn_until_url(&["--browser", "--no-browser", "--static", env.static_dir()]);
    let deadline = Instant::now() + Duration::from_secs(10);
    while dead.iter().any(|f| f.exists()) {
        assert!(Instant::now() < deadline, "partiels gardés");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(other.exists());
}

/// Deux lancements simultanés : ports et jetons différents, tous deux servis, plus de reste.
#[test]
fn two_browser_launches_are_independent() {
    let env_a = Env::new();
    let env_b = Env::new();
    let (mut a, url_a) =
        env_a.spawn_until_url(&["--browser", "--no-browser", "--static", env_a.static_dir()]);
    let (mut b, url_b) =
        env_b.spawn_until_url(&["--browser", "--no-browser", "--static", env_b.static_dir()]);
    let ((port_a, token_a), (port_b, token_b)) = (url_parts(&url_a), url_parts(&url_b));
    assert_ne!(port_a, port_b);
    assert_ne!(token_a, token_b);
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        assert_eq!(host_info_status(port_a, Some(&token_a)).await, 200);
        assert_eq!(host_info_status(port_b, Some(&token_b)).await, 200);
        // Le jeton d'une instance n'ouvre pas l'autre.
        assert_eq!(host_info_status(port_a, Some(&token_b)).await, 401);
    });
    let (pid_a, pid_b) = (a.pid(), b.pid());
    a.sigterm();
    b.sigterm();
    assert!(a.wait().success());
    assert!(b.wait().success());
    assert_eq!(
        instance_files(env_a.work.path(), pid_a),
        Vec::<String>::new()
    );
    assert_eq!(
        instance_files(env_b.work.path(), pid_b),
        Vec::<String>::new()
    );
}

/// Deux `--browser` lancés à la suite (navigateur « ouvert » par un faux `xdg-open` qui note sa
/// cible) : une page de lancement par processus, chacune vers sa propre instance ; retirées à
/// l'arrêt.
#[test]
fn two_launch_pages_point_each_to_its_own_instance() {
    use std::os::unix::fs::PermissionsExt as _;
    let (env_a, env_b) = (Env::new(), Env::new());
    let bin = tempfile::tempdir().unwrap();
    let runtime = tempfile::tempdir().unwrap();
    let log = bin.path().join("targets");
    let fake = bin.path().join("xdg-open");
    std::fs::write(
        &fake,
        format!("#!/bin/sh\necho \"$1\" >> {}\n", log.display()),
    )
    .unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}",
        bin.path().display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let launch = |env: &Env| {
        let mut c = env.cmd(&["--browser", "--static", env.static_dir()]);
        c.env("PATH", &path).env("XDG_RUNTIME_DIR", runtime.path());
        let mut child = c
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        let url = line
            .trim_end()
            .strip_prefix("URL: ")
            .expect(&line)
            .to_owned();
        (Running(Some(child)), url, out)
    };
    let (mut a, url_a, _out_a) = launch(&env_a);
    let (mut b, url_b, _out_b) = launch(&env_b);
    let deadline = Instant::now() + Duration::from_secs(10);
    let targets = loop {
        let t = std::fs::read_to_string(&log).unwrap_or_default();
        if t.lines().count() >= 2 || Instant::now() > deadline {
            break t;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let pages: Vec<&str> = targets.lines().collect();
    assert_eq!(pages.len(), 2, "{targets}");
    assert_ne!(pages[0], pages[1]);
    let (url_a, url_b) = (url_a.as_str(), url_b.as_str());
    let read = |name: &str| std::fs::read_to_string(name).unwrap();
    let (p0, p1) = (read(pages[0]), read(pages[1]));
    for url in [url_a, url_b] {
        let hits = [&p0, &p1].iter().filter(|p| p.contains(url)).count();
        assert_eq!(hits, 1, "{url}");
    }
    a.sigterm();
    b.sigterm();
    assert!(a.wait().success());
    assert!(b.wait().success());
    for page in pages {
        assert!(!Path::new(page).exists(), "{page} restée");
    }
}

/// Sous-commandes et option du service retirées (0.7 : service de session, port fixe) : erreurs
/// d'usage en français, code 2 ; `serve` et `url` ne sont jamais pris pour un fichier à ouvrir.
#[test]
fn removed_subcommands_are_usage_errors() {
    let env = Env::new();
    for args in [
        &["serve"][..],
        &["url"],
        &["--port", "1234"],
        &["serve", "--port", "1"],
    ] {
        let o = env.output(args);
        let err = stderr(&o);
        assert_eq!(o.status.code(), Some(2), "{args:?} : {err}");
        assert!(err.starts_with("erreur : "), "{args:?} : {err}");
        assert!(err.contains("Pour en savoir plus"), "{args:?} : {err}");
        assert_eq!(stdout(&o), "", "{args:?}");
    }
    let err = stderr(&env.output(&["serve"]));
    assert!(err.contains("sous-commande retirée"), "{err}");
    // Un fichier nommé ainsi reste ouvrable par un chemin explicite.
    assert!(ma_app::Cli::try_parse_fr(["media-analyzer", "./serve"]).is_ok());
}

/// Un `launcher.toml` (réglages de la 0.7) laissé dans le dossier des réglages est ignoré, même
/// invalide : ni erreur, ni port, ni jeton changés.
#[test]
fn launcher_toml_is_ignored() {
    let env = Env::new();
    let dir = env.config.path().join("media-analyzer");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(
        dir.join("launcher.toml"),
        "porte = 1\nport = 50123\ntoken = oui\n",
    )
    .unwrap();
    std::fs::write(dir.join("token"), "s3cr3t\n").unwrap();
    let (mut app, url) =
        env.spawn_until_url(&["--browser", "--no-browser", "--static", env.static_dir()]);
    let (port, token) = url_parts(&url);
    assert_ne!(port, 50123);
    assert_ne!(token, "s3cr3t");
    app.sigterm();
    assert!(app.wait().success());
}

#[test]
fn starting_without_an_interface_directory_is_a_usage_error() {
    if option_env!("MA_APP_DIR").is_some() {
        return;
    }
    let env = Env::new();
    let o = env.output(&["--browser", "--no-browser"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(stderr(&o).contains("--static DIR"), "{}", stderr(&o));
    let missing = env.app.path().join("absent");
    let o = env.output(&[
        "--browser",
        "--no-browser",
        "--static",
        missing.to_str().unwrap(),
    ]);
    assert_eq!(o.status.code(), Some(2));
    assert!(
        stderr(&o).contains(&missing.display().to_string()),
        "{}",
        stderr(&o)
    );
}

/// Revue de la tâche 3 : le binaire ne sort qu'après le nettoyage de la session (bases
/// temporaires supprimées par les fils de fermeture du moteur) et la libération du verrou.
#[test]
fn foreground_serves_a_file_then_stops_on_sigterm_without_leftovers() {
    let env = Env::new();
    let (mut app, url) =
        env.spawn_until_url(&["--browser", "--no-browser", "--static", env.static_dir()]);
    let (port, token) = url_parts(&url);
    let pid = app.pid();

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        // Interface servie sous le préfixe.
        let page = reqwest::get(&url).await.unwrap();
        assert_eq!(page.status().as_u16(), 200);
        // Fichier de l'interface : aucun jeton exigé.
        let bare = format!("http://127.0.0.1:{port}/media-analyzer/");
        assert_eq!(reqwest::get(&bare).await.unwrap().status().as_u16(), 200);
        // Fichier du corpus généré ouvert par le WebSocket, jusqu'à `ready`.
        let mut ws = ws_connect(port, &token).await;
        let path = ma_testkit::corpus_file("ts_ref");
        let req = json!({ "id": 1, "method": "open", "request": { "path": path } });
        ws.send(Message::text(req.to_string())).await.unwrap();
        let mut ready = false;
        while let Some(msg) = ws.next().await {
            let Message::Text(t) = msg.unwrap() else {
                continue;
            };
            let v: Value = serde_json::from_str(&t).unwrap();
            if v["id"] == 1 {
                assert!(v.get("ok").is_some(), "{v}");
            }
            let e = &v["event"];
            if e["type"] == "session" && e["state"] == "ready" {
                ready = true;
                break;
            }
        }
        assert!(ready);
        // Session ouverte : sa base est dans le dossier de travail.
        let files = instance_files(env.work.path(), pid);
        assert!(files.iter().any(|f| has_ext(f, "sqlite")), "{files:?}");
        assert!(files.iter().any(|f| has_ext(f, "lock")), "{files:?}");
        // Connexion laissée ouverte : l'arrêt la ferme.
        app.sigterm();
        assert!(app.wait().success());
        drop(ws);
    });
    let left = instance_files(env.work.path(), pid);
    assert_eq!(left, Vec::<String>::new(), "fichiers restés");
}

/// Reports de la 0.6 : dossier de travail personnalisé (`logs.work_dir` des réglages) : la
/// base de la session y est créée, et rien n'y reste après l'arrêt (base supprimée, verrou
/// rendu), comme pour le dossier partagé. L'attente elle-même (fermeture plus lente que l'arrêt
/// du moteur) est vérifiée par `custom_work_dir_is_cleaned_before_exit` (tests de `ma-app`).
#[test]
fn foreground_with_a_custom_work_dir_leaves_nothing() {
    let env = Env::new();
    let custom = tempfile::tempdir().unwrap();
    let settings = env.config.path().join("media-analyzer");
    std::fs::create_dir_all(&settings).unwrap();
    std::fs::write(
        settings.join("settings.toml"),
        format!(
            "version = 1\n[logs]\nwork_dir = {:?}\n",
            custom.path().to_str().unwrap()
        ),
    )
    .unwrap();
    let (mut app, url) =
        env.spawn_until_url(&["--browser", "--no-browser", "--static", env.static_dir()]);
    let (port, token) = url_parts(&url);
    let pid = app.pid();
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let mut ws = ws_connect(port, &token).await;
        let path = ma_testkit::corpus_file("ts_ref");
        let req = json!({ "id": 1, "method": "open", "request": { "path": path } });
        ws.send(Message::text(req.to_string())).await.unwrap();
        let mut ready = false;
        while let Some(msg) = ws.next().await {
            let Message::Text(t) = msg.unwrap() else {
                continue;
            };
            let v: Value = serde_json::from_str(&t).unwrap();
            let e = &v["event"];
            if e["type"] == "session" && e["state"] == "ready" {
                ready = true;
                break;
            }
        }
        assert!(ready);
        // Base de la session dans le dossier personnalisé, pas dans le dossier partagé.
        let files = instance_files(custom.path(), pid);
        assert!(files.iter().any(|f| has_ext(f, "sqlite")), "{files:?}");
        assert!(files.iter().any(|f| has_ext(f, "lock")), "{files:?}");
        let shared = instance_files(env.work.path(), pid);
        assert!(!shared.iter().any(|f| has_ext(f, "sqlite")), "{shared:?}");
        // Session laissée ouverte : l'arrêt la ferme.
        app.sigterm();
        assert!(app.wait().success());
        drop(ws);
    });
    assert_eq!(
        instance_files(custom.path(), pid),
        Vec::<String>::new(),
        "fichiers restés dans le dossier personnalisé"
    );
    assert_eq!(instance_files(env.work.path(), pid), Vec::<String>::new());
}

#[test]
fn foreground_stops_on_quit_request() {
    let env = Env::new();
    let (mut app, url) =
        env.spawn_until_url(&["--browser", "--no-browser", "--static", env.static_dir()]);
    let (port, token) = url_parts(&url);
    let pid = app.pid();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let status = rt.block_on(async {
        reqwest::Client::new()
            .post(format!("http://127.0.0.1:{port}/media-analyzer/host/quit"))
            .header("x-ma-client", "1")
            .header("x-ma-token", &token)
            .send()
            .await
            .unwrap()
            .status()
    });
    assert_eq!(status.as_u16(), 202);
    assert!(app.wait().success());
    assert_eq!(instance_files(env.work.path(), pid), Vec::<String>::new());
}

// --- Fenêtre (mode par défaut) ---------------------------------------------------------------
//
// Binaire des tests construit avec les crochets de `ma-desktop` (dépendance de développement,
// feature `test-hooks`) : chaque chemin reçu et chaque événement du moteur relayé est écrit dans
// `MA_TEST_LOG`. La fenêtre tourne sous `xvfb-run -a` (jamais sur l'affichage de la machine),
// avec un bus D-Bus de session privé (instance unique isolée des autres tests et de
// l'application de l'utilisateur). Interface de test : une page qui ouvre le fichier de la
// commande et ferme la fenêtre (« Quitter l'application ») dès que le fichier `quit` existe.

/// Attente maximale d'une étape de la fenêtre (démarrage de `WebKitGTK` sous Xvfb compris).
const WINDOW_WAIT: Duration = Duration::from_secs(60);

/// Processus lancé dans son propre groupe (`xvfb-run` lance Xvfb et le binaire) : tout le
/// groupe est tué s'il survit au test.
struct Group(Option<Child>);

impl Group {
    fn spawn(mut cmd: Command) -> Group {
        Group(Some(cmd.process_group(0).spawn().unwrap()))
    }

    /// Code de sortie, attendu au plus [`WINDOW_WAIT`].
    fn wait(&mut self) -> std::process::ExitStatus {
        let deadline = Instant::now() + WINDOW_WAIT;
        let child = self.0.as_mut().unwrap();
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                // Restes du groupe (Xvfb qui finit de s'arrêter) : tués aussi, ils tiendraient
                // les sorties du test ouvertes.
                kill_group(child.id());
                self.0 = None;
                return status;
            }
            assert!(Instant::now() < deadline, "processus toujours là");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// Tue le groupe de processus `pgid` (lancé par [`Group::spawn`]) ; groupe vide : sans effet.
fn kill_group(pgid: u32) {
    let _ = Command::new("kill")
        .args(["-KILL", "--", &format!("-{pgid}")])
        .stderr(Stdio::null())
        .status();
}

impl Drop for Group {
    fn drop(&mut self) {
        if let Some(mut c) = self.0.take() {
            kill_group(c.id());
            let _ = c.wait();
        }
    }
}

/// Vrai si `program` est dans `PATH`.
fn in_path(program: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(program).is_file()))
}

/// Bus D-Bus de session privé, sans activation de services (ni portail ni accessibilité).
struct Bus {
    _daemon: Group,
    address: String,
    _dir: tempfile::TempDir,
}

impl Bus {
    fn start() -> Bus {
        let dir = tempfile::tempdir().unwrap();
        let conf = dir.path().join("bus.conf");
        std::fs::write(
            &conf,
            format!(
                "<!DOCTYPE busconfig PUBLIC \"-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN\" \
                 \"http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd\">\n\
                 <busconfig><type>session</type><listen>unix:dir={}</listen><auth>EXTERNAL</auth>\
                 <policy context=\"default\"><allow send_destination=\"*\" eavesdrop=\"true\"/>\
                 <allow eavesdrop=\"true\"/><allow own=\"*\"/></policy></busconfig>\n",
                dir.path().display()
            ),
        )
        .unwrap();
        let mut cmd = Command::new("dbus-daemon");
        cmd.arg(format!("--config-file={}", conf.display()))
            .args(["--nofork", "--print-address=1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped());
        let mut daemon = Group::spawn(cmd);
        let out = daemon.0.as_mut().unwrap().stdout.take().unwrap();
        let mut address = String::new();
        BufReader::new(out).read_line(&mut address).unwrap();
        let address = address.trim().to_owned();
        assert!(address.starts_with("unix:"), "adresse du bus : {address:?}");
        Bus {
            _daemon: daemon,
            address,
            _dir: dir,
        }
    }
}

/// Environnement d'un test de la fenêtre ; `None` (test sauté avec un message) si `xvfb-run` ou
/// `dbus-daemon` manque, sauf avec `MA_REQUIRE_XVFB=1` (`cargo xtask ci`) : échec.
struct Desk {
    env: Env,
    xdg: tempfile::TempDir,
    bus: Bus,
    log: PathBuf,
    quit: PathBuf,
}

impl Desk {
    fn new(test: &str) -> Option<Desk> {
        let missing: Vec<&str> = ["xvfb-run", "dbus-daemon"]
            .into_iter()
            .filter(|p| !in_path(p))
            .collect();
        if !missing.is_empty() {
            assert!(
                std::env::var_os("MA_REQUIRE_XVFB").is_none_or(|v| v != "1"),
                "{test} : {} absent(s) et MA_REQUIRE_XVFB=1",
                missing.join(", ")
            );
            eprintln!(
                "{test} : sauté, {} absent(s) (paquets xvfb et dbus)",
                missing.join(", ")
            );
            return None;
        }
        let env = Env::new();
        let xdg = tempfile::tempdir().unwrap();
        let log = env.work.path().join("journal.jsonl");
        let quit = xdg.path().join("quit");
        // Journal dans le dossier de travail : il n'y compte pas (`instance_pids` ne lit que
        // les fichiers `ma-<pid>-…`).
        std::fs::write(
            env.app.path().join("index.html"),
            "<!doctype html><html><head><meta charset=\"utf-8\">\
             <script src=\"main.js\"></script></head><body></body></html>",
        )
        .unwrap();
        std::fs::write(
            env.app.path().join("main.js"),
            format!(
                "const invoke = window.__TAURI_INTERNALS__.invoke;\n\
                 const QUIT = {};\n\
                 (async () => {{\n\
                   const path = await invoke(\"take_initial_path\");\n\
                   if (path) await invoke(\"engine_call\", {{ method: \"open\", request: {{ path }} }});\n\
                   setInterval(async () => {{\n\
                     if (await invoke(\"host_stat\", {{ path: QUIT }})) await invoke(\"host_quit\");\n\
                   }}, 100);\n\
                 }})();\n",
                serde_json::to_string(quit.to_str().unwrap()).unwrap()
            ),
        )
        .unwrap();
        Some(Desk {
            env,
            xdg,
            bus: Bus::start(),
            log,
            quit,
        })
    }

    /// `media-analyzer --static <interface de test> args…` sous `xvfb-run -a`.
    fn window(&self, args: &[&str]) -> Command {
        let runtime = self.xdg.path().join("runtime");
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&runtime)
            .unwrap();
        let mut c = Command::new("xvfb-run");
        c.args(["-a", env!("CARGO_BIN_EXE_media-analyzer"), "--static"])
            .arg(self.env.app.path())
            .args(args)
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .env("GDK_BACKEND", "x11")
            .env("NO_AT_BRIDGE", "1")
            .env("DBUS_SESSION_BUS_ADDRESS", &self.bus.address)
            .env("XDG_CONFIG_HOME", self.env.config.path())
            .env("XDG_DATA_HOME", self.xdg.path().join("data"))
            .env("XDG_CACHE_HOME", self.xdg.path().join("cache"))
            .env("XDG_RUNTIME_DIR", &runtime)
            .env("MA_WORK_DIR", self.env.work.path())
            .env("MA_NO_NOTIFY", "1")
            .env("MA_TEST_LOG", &self.log)
            .stdin(Stdio::null());
        c
    }

    /// Lignes du journal, attendues jusqu'à ce que `pred` en vérifie une (au plus
    /// [`WINDOW_WAIT`]) ; panique si `app` sort avant.
    fn wait_log(&self, app: &mut Group, what: &str, pred: impl Fn(&Value) -> bool) -> Vec<Value> {
        let deadline = Instant::now() + WINDOW_WAIT;
        loop {
            let lines = ma_desktop::read_test_log(&self.log);
            if lines.iter().any(&pred) {
                return lines;
            }
            if let Some(status) = app.0.as_mut().unwrap().try_wait().unwrap() {
                kill_group(app.0.take().unwrap().id());
                panic!("sorti ({status}) avant : {what} ; journal : {lines:?}");
            }
            assert!(
                Instant::now() < deadline,
                "attendu : {what} ; journal : {lines:?}"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// « Quitter l'application » par l'interface de test, puis code de sortie.
    fn quit(&self, app: &mut Group) -> std::process::ExitStatus {
        std::fs::write(&self.quit, "").unwrap();
        app.wait()
    }

    /// Processus (PID) qui ont des fichiers dans le dossier de travail (verrou, bases).
    fn instance_pids(&self) -> std::collections::BTreeSet<String> {
        std::fs::read_dir(self.env.work.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter_map(|n| n.strip_prefix("ma-")?.split('-').next().map(str::to_owned))
            .collect()
    }
}

/// Événement du moteur journalisé : session prête.
fn session_ready(l: &Value) -> bool {
    l["event"] == "engine" && l["payload"]["type"] == "session" && l["payload"]["state"] == "ready"
}

/// Numéro d'affichage X11 que rien ne sert : ni socket dans `/tmp/.X11-unix`, ni socket
/// abstraite, ni écoute TCP sur `6000 + n` ; `None` si aucun n'est libre dans la plage.
fn unused_display() -> Option<u32> {
    let abstract_sockets = std::fs::read_to_string("/proc/net/unix").unwrap_or_default();
    (4100..4200).find(|n| {
        let socket = format!("/tmp/.X11-unix/X{n}");
        !Path::new(&socket).exists()
            && !abstract_sockets.contains(&format!("@{socket}\n"))
            && !abstract_sockets.contains(&format!("@{socket} "))
            && std::net::TcpStream::connect(("127.0.0.1", u16::try_from(6000 + n).unwrap()))
                .is_err()
    })
}

/// Revue finale (I1) : affichage désigné mais inutilisable (`DISPLAY=:<n>` sans serveur X).
/// `tao` panique en initialisant GTK ; le lanceur sort avec le code 1 et un message en
/// français qui propose `--browser`, sans texte de panique et sans rien laisser.
#[test]
fn unusable_display_suggests_browser_mode() {
    let Some(n) = unused_display() else {
        eprintln!("unusable_display_suggests_browser_mode : sauté, aucun affichage libre");
        return;
    };
    let env = Env::new();
    let o = env
        .cmd(&["--static", env.static_dir(), "f.ts"])
        .env("DISPLAY", format!(":{n}"))
        .env_remove("WAYLAND_DISPLAY")
        .env("GDK_BACKEND", "x11")
        .env("NO_AT_BRIDGE", "1")
        // Jamais le bus de la session : aucune fenêtre déjà ouverte ne doit répondre.
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            "unix:path=/nonexistent/ma-test-bus",
        )
        .env_remove("RUST_BACKTRACE")
        .output()
        .unwrap();
    let err = stderr(&o);
    assert_eq!(o.status.code(), Some(1), "{err}");
    assert!(err.contains("affichage inutilisable"), "{err}");
    assert!(
        err.contains("relancer avec media-analyzer --browser"),
        "{err}"
    );
    assert!(!err.contains("panicked"), "{err}");
    assert!(!err.contains("gtk backend"), "{err}");
    assert_eq!(std::fs::read_dir(env.work.path()).unwrap().count(), 0);
}

/// Revue (point 6) : sans affichage, code non nul et message qui propose `--browser`, avant
/// toute tentative de Tauri.
#[test]
fn no_display_suggests_browser_mode() {
    let env = Env::new();
    let o = env
        .cmd(&["--static", env.static_dir(), "f.ts"])
        .env_remove("DISPLAY")
        .env("WAYLAND_DISPLAY", "")
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    let err = stderr(&o);
    assert!(
        err.contains("relancer avec media-analyzer --browser"),
        "{err}"
    );
    assert_eq!(std::fs::read_dir(env.work.path()).unwrap().count(), 0);
}

/// Revue (point 1) : chemin avec espaces, accents et apostrophe passé à la commande : la
/// fenêtre le prend et le moteur l'ouvre ; fermeture : code 0, rien ne reste.
#[test]
fn window_opens_path_with_spaces_and_accents() {
    let Some(desk) = Desk::new("window_opens_path_with_spaces_and_accents") else {
        return;
    };
    let dir = desk.xdg.path().join("« dossier é »");
    std::fs::create_dir(&dir).unwrap();
    let file = dir.join("l'essai 1.ts");
    std::fs::copy(ma_testkit::corpus_file("ts_ref"), &file).unwrap();
    let mut app = Group::spawn(desk.window(&[file.to_str().unwrap()]));
    let lines = desk.wait_log(&mut app, "session prête", session_ready);
    assert_eq!(
        lines.iter().find(|l| l["event"] == "initial_path"),
        Some(&json!({ "event": "initial_path", "path": file.to_str().unwrap() })),
        "{lines:?}"
    );
    assert!(desk.quit(&mut app).success());
    assert_eq!(desk.instance_pids().len(), 0, "fichiers restés");
}

/// Revue (point 3) : 2e `media-analyzer <fichier>` (chemin relatif à son dossier courant)
/// pendant qu'une fenêtre est ouverte : code 0, aucun 2e moteur, le chemin absolu passe à la
/// fenêtre existante.
#[test]
fn second_instance_forwards_the_path() {
    let Some(desk) = Desk::new("second_instance_forwards_the_path") else {
        return;
    };
    let mut first =
        Group::spawn(desk.window(&[ma_testkit::corpus_file("ts_ref").to_str().unwrap()]));
    desk.wait_log(&mut first, "session prête", session_ready);
    let pids = desk.instance_pids();
    assert_eq!(pids.len(), 1, "{pids:?}");

    let dir = desk.xdg.path().join("d é");
    std::fs::create_dir(&dir).unwrap();
    let mut cmd = desk.window(&["l'essai 2.ts"]);
    cmd.current_dir(&dir);
    let mut second = Group::spawn(cmd);
    assert!(second.wait().success());
    let expected = dir.join("l'essai 2.ts");
    desk.wait_log(&mut first, "chemin reçu", |l| {
        *l == json!({ "event": "open_path", "path": expected.to_str().unwrap() })
    });
    // Le 2e lancement n'a démarré aucun moteur : un seul processus a des fichiers de travail.
    assert_eq!(desk.instance_pids(), pids);

    assert!(desk.quit(&mut first).success());
    assert_eq!(desk.instance_pids().len(), 0, "fichiers restés");
}

/// Fenêtre ouverte sur `ts_cbr25` dont l'indexation est retenue à mi-parcours, images publiées
/// (crochet `MA_TEST_HOLD_INDEX`, construit avec `test-hooks` : jusqu'à l'annulation de la
/// passe) ; rend le processus une fois l'avancement incomplet journalisé.
fn window_mid_indexing(desk: &Desk) -> Group {
    let file = ma_testkit::corpus_file("ts_cbr25");
    let len = std::fs::metadata(&file).unwrap().len().to_string();
    let mut cmd = desk.window(&[file.to_str().unwrap()]);
    cmd.env("MA_TEST_HOLD_INDEX", &len);
    let mut app = Group::spawn(cmd);
    desk.wait_log(&mut app, "indexation en cours", index_running);
    app
}

/// Avancement d'indexation journalisé, incomplet.
fn index_running(l: &Value) -> bool {
    let index = &l["payload"]["index"];
    l["event"] == "engine"
        && l["payload"]["type"] == "index_progress"
        && index["bytes_done"].as_u64() > Some(0)
        && index["complete"] == false
}

/// Fin de l'instance pendant l'indexation : code 0 en moins de 20 s, l'index n'a jamais été
/// complet (passe arrêtée, pas attendue), dossier de travail vidé.
fn assert_stopped_cleanly(desk: &Desk, status: std::process::ExitStatus, started: Instant) {
    assert!(status.success(), "{status}");
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "{:?}",
        started.elapsed()
    );
    let lines = ma_desktop::read_test_log(&desk.log);
    assert!(
        !lines
            .iter()
            .any(|l| l["payload"]["index"]["complete"] == true),
        "{lines:?}"
    );
    assert_eq!(desk.instance_pids().len(), 0, "fichiers restés");
}

/// Revue (point 5) : fermer la fenêtre pendant une indexation (corpus généré par défaut) :
/// arrêt propre, job annulé, dossier de travail de l'instance retiré.
#[test]
fn closing_during_indexing_cleans_up() {
    let Some(desk) = Desk::new("closing_during_indexing_cleans_up") else {
        return;
    };
    let mut app = window_mid_indexing(&desk);
    let started = Instant::now();
    let status = desk.quit(&mut app);
    assert_stopped_cleanly(&desk, status, started);
}

/// Revue de la tâche 2 : SIGTERM (fin de session, `kill`) ou SIGINT (Ctrl+C) au processus de
/// la fenêtre pendant une indexation : même arrêt propre que la fermeture (code 0, rien ne
/// reste), comme le mode de la 0.6.
#[test]
fn window_stops_on_signals_without_leftovers() {
    for sig in ["-TERM", "-INT", "-HUP"] {
        let Some(desk) = Desk::new("window_stops_on_signals_without_leftovers") else {
            return;
        };
        let mut app = window_mid_indexing(&desk);
        // Le binaire (pas `xvfb-run`) : son PID est dans le nom de ses fichiers de travail.
        let pids = desk.instance_pids();
        assert_eq!(pids.len(), 1, "{pids:?}");
        let pid = pids.first().unwrap();
        let started = Instant::now();
        assert!(
            Command::new("kill")
                .args([sig, pid])
                .status()
                .unwrap()
                .success()
        );
        let status = app.wait();
        assert_stopped_cleanly(&desk, status, started);
    }
}

/// SIGTERM reçu au démarrage, gestionnaires installés mais fenêtre pas encore créée (verrou de
/// l'instance déjà posé par le moteur) : même arrêt propre qu'après l'ouverture (code 0 en moins
/// de 20 s, rien ne reste). Le signal ne doit pas se perdre faute de fenêtre à fermer (M7,
/// Tâche 12 : vu dans `workspace.e2e.ts`). Dépend du temps : le signal part dès que le PID de
/// l'instance est inscrit, et rien ne garantit qu'il arrive avant la fenêtre ; le test peut donc
/// passer par le chemin ordinaire. La branche `Ready` (fermeture demandée avant la boucle) est
/// tenue de façon déterministe par `a_close_requested_before_the_run_ends_it` (`ma-desktop`).
#[test]
fn window_stops_on_a_signal_received_before_it_opens() {
    let Some(desk) = Desk::new("window_stops_on_a_signal_received_before_it_opens") else {
        return;
    };
    let mut app = Group::spawn(desk.window(&[]));
    // Signal dès que le verrou de l'instance existe (moteur démarré, boucle de la fenêtre pas
    // encore lancée).
    let deadline = Instant::now() + WINDOW_WAIT;
    let pid = loop {
        if let Some(pid) = desk.instance_pids().into_iter().next() {
            break pid;
        }
        assert!(
            Instant::now() < deadline,
            "verrou de l'instance jamais posé"
        );
        std::thread::sleep(Duration::from_millis(2));
    };
    let started = Instant::now();
    assert!(
        Command::new("kill")
            .args(["-TERM", &pid])
            .status()
            .unwrap()
            .success()
    );
    let status = app.wait();
    assert!(status.success(), "{status}");
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(desk.instance_pids().len(), 0, "fichiers restés");
}
