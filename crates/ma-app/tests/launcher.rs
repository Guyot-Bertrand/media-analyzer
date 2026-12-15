//! Binaire `media-analyzer` : réglages et espace de travail temporaires (`XDG_CONFIG_HOME`,
//! `MA_WORK_DIR`), port libre choisi par le test, jamais de navigateur (`--no-browser`, `serve`).

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};

use futures_util::{SinkExt as _, StreamExt as _};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

/// Port libre : lié puis relâché.
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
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
        Env {
            config: tempfile::tempdir().unwrap(),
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
    assert_eq!(env!("CARGO_PKG_VERSION"), "0.6.0");
}

#[test]
fn url_prints_the_fixed_url() {
    let env = Env::new();
    let o = env.output(&["url", "--port", "50123"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(stdout(&o), "http://127.0.0.1:50123/media-analyzer/\n");
    // Défaut sans launcher.toml : 27820 ; aucun fichier créé (jeton désactivé).
    let o = env.output(&["url"]);
    assert_eq!(stdout(&o), "http://127.0.0.1:27820/media-analyzer/\n");
    assert!(!env.config.path().join("media-analyzer").exists());
}

#[test]
fn url_with_token_enabled_carries_the_persistent_token() {
    let env = Env::new();
    let dir = env.config.path().join("media-analyzer");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("launcher.toml"), "port = 50124\ntoken = true\n").unwrap();
    let o = env.output(&["url", "--with-token"]);
    assert_eq!(stderr(&o), "cette URL porte le jeton : la garder secrète\n");
    let first = stdout(&o);
    let token = std::fs::read_to_string(dir.join("token")).unwrap();
    assert_eq!(
        first,
        format!(
            "http://127.0.0.1:50124/media-analyzer/?token={}\n",
            token.trim()
        )
    );
    // Stable d'un lancement à l'autre.
    assert_eq!(stdout(&env.output(&["url", "--with-token"])), first);
    // Sans `--with-token` : URL sans jeton.
    assert_eq!(
        stdout(&env.output(&["url"])),
        "http://127.0.0.1:50124/media-analyzer/\n"
    );
}

/// Revue de sécurité : le jeton n'est jamais imprimé au lancement (la sortie d'un service finit
/// dans le journal) ; sans jeton, une ligne d'avertissement, une seule fois.
#[test]
fn token_is_never_printed_and_the_no_token_notice_is_printed_once() {
    let notice = "jeton désactivé : tout compte local de cette machine peut utiliser \
                  l'application (token = true dans launcher.toml pour l'exiger)";
    for (token, args) in [
        (true, vec!["--no-browser"]),
        (false, vec!["--no-browser"]),
        (false, vec!["serve"]),
    ] {
        let env = Env::new();
        let dir = env.config.path().join("media-analyzer");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("launcher.toml"), format!("token = {token}\n")).unwrap();
        let port = free_port().to_string();
        let err_path = env.work.path().join("stderr.txt");
        let err_file = std::fs::File::create(&err_path).unwrap();
        let mut full: Vec<&str> = args.clone();
        if full[0] == "serve" {
            full.push("--port");
        } else {
            full.insert(0, "--port");
        }
        let at = full.iter().position(|a| *a == "--port").unwrap() + 1;
        full.insert(at, &port);
        full.extend(["--static", env.static_dir()]);
        let (mut app, url, rest) = env.spawn_logged(&full, err_file);
        assert_eq!(url, format!("http://127.0.0.1:{port}/media-analyzer/"));
        app.sigterm();
        assert!(app.wait().success());
        let out = rest();
        let err = std::fs::read_to_string(&err_path).unwrap();
        if token {
            let t = std::fs::read_to_string(dir.join("token")).unwrap();
            assert!(!out.contains(t.trim()), "{out}");
            assert!(!err.contains(t.trim()), "{err}");
            assert!(out.contains("jeton exigé"), "{out}");
            assert!(!err.contains("jeton désactivé"), "{err}");
        } else {
            assert_eq!(err.matches(notice).count(), 1, "{args:?} : {err}");
            assert!(!out.contains("jeton exigé"), "{out}");
        }
    }
}

#[test]
fn url_with_token_without_a_token_says_so() {
    let o = Env::new().output(&["url", "--with-token", "--port", "50125"]);
    assert!(o.status.success());
    assert_eq!(stdout(&o), "http://127.0.0.1:50125/media-analyzer/\n");
    assert_eq!(
        stderr(&o),
        "aucun jeton configuré (token = false dans launcher.toml)\n"
    );
}

#[test]
fn bad_launcher_toml_fails_naming_the_file() {
    let env = Env::new();
    let dir = env.config.path().join("media-analyzer");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("launcher.toml"), "porte = 1\n").unwrap();
    let o = env.output(&["url"]);
    assert_eq!(o.status.code(), Some(1));
    let err = stderr(&o);
    assert!(
        err.contains(&dir.join("launcher.toml").display().to_string()),
        "{err}"
    );
}

/// Revue de sécurité (vague finale) : un jeton invalide n'est jamais recopié sur la sortie
/// d'erreur.
#[test]
fn an_invalid_token_is_never_echoed() {
    use std::os::unix::fs::PermissionsExt as _;
    let env = Env::new();
    let dir = env.config.path().join("media-analyzer");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("launcher.toml"), "token = true\n").unwrap();
    let token = dir.join("token");
    std::fs::write(&token, "s3cr3t jeton&privé\n").unwrap();
    std::fs::set_permissions(&token, std::fs::Permissions::from_mode(0o600)).unwrap();
    let o = env.output(&["url", "--with-token"]);
    assert_eq!(o.status.code(), Some(1));
    let (err, out) = (stderr(&o), stdout(&o));
    assert!(err.contains(&token.display().to_string()), "{err}");
    for part in ["s3cr3t", "jeton&", "privé"] {
        assert!(!err.contains(part) && !out.contains(part), "{err}{out}");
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
        .cmd(&[
            "serve",
            "--port",
            &free_port().to_string(),
            "--static",
            env.static_dir(),
        ])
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

#[test]
fn serve_refuses_a_busy_port() {
    let env = Env::new();
    // Un autre programme : accepte les connexions (file du noyau) sans jamais répondre.
    let busy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = busy.local_addr().unwrap().port().to_string();
    let o = env.output(&["serve", "--port", &port, "--static", env.static_dir()]);
    assert_eq!(o.status.code(), Some(1));
    assert_eq!(
        stderr(&o),
        format!(
            "port {port} occupé par un autre programme : choisir un autre port avec --port ou \
             launcher.toml\n"
        )
    );
    // Jeton activé : le message évoque aussi une instance lancée avec un autre jeton.
    let dir = env.config.path().join("media-analyzer");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("launcher.toml"), "token = true\n").unwrap();
    // Premier plan : même refus.
    let o = env.output(&[
        "--port",
        &port,
        "--no-browser",
        "--static",
        env.static_dir(),
    ]);
    assert_eq!(o.status.code(), Some(1));
    assert!(
        stderr(&o)
            .contains("occupé par un autre programme ou une instance lancée avec un autre jeton"),
        "{}",
        stderr(&o)
    );
}

#[test]
fn foreground_reuses_a_running_instance() {
    let env = Env::new();
    let port = free_port().to_string();
    let (mut service, url) =
        env.spawn_until_url(&["serve", "--port", &port, "--static", env.static_dir()]);
    assert_eq!(url, format!("http://127.0.0.1:{port}/media-analyzer/"));

    // Premier plan : l'instance est réutilisée, l'URL du service imprimée, code 0.
    let o = env.output(&["--port", &port, "--no-browser"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(
        stdout(&o).contains(&format!("URL: {url}\n")),
        "{}",
        stdout(&o)
    );
    assert!(stdout(&o).contains("mode serve"), "{}", stdout(&o));
    assert_eq!(stderr(&o), "");

    // Un 2e service sur le port : échec explicite.
    let o = env.output(&["serve", "--port", &port, "--static", env.static_dir()]);
    assert_eq!(o.status.code(), Some(1));
    assert!(stderr(&o).contains("y tourne déjà"), "{}", stderr(&o));

    service.sigterm();
    assert!(service.wait().success());
}

#[test]
fn starting_without_an_interface_directory_is_a_usage_error() {
    if option_env!("MA_APP_DIR").is_some() {
        return;
    }
    let env = Env::new();
    let port = free_port().to_string();
    let o = env.output(&["--port", &port, "--no-browser"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(stderr(&o).contains("--static DIR"), "{}", stderr(&o));
    let missing = env.app.path().join("absent");
    let o = env.output(&[
        "serve",
        "--port",
        &port,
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
    let port = free_port().to_string();
    let (mut app, url) = env.spawn_until_url(&[
        "--port",
        &port,
        "--no-browser",
        "--static",
        env.static_dir(),
    ]);
    assert_eq!(url, format!("http://127.0.0.1:{port}/media-analyzer/"));
    let pid = app.pid();

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        // Interface servie sous le préfixe.
        let page = reqwest::get(&url).await.unwrap();
        assert_eq!(page.status().as_u16(), 200);
        // Fichier du corpus généré ouvert par le WebSocket, jusqu'à `ready`.
        let ws_url = format!("ws://127.0.0.1:{port}/media-analyzer/ws");
        let (mut ws, _) = tokio_tungstenite::connect_async(ws_url).await.unwrap();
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

#[test]
fn foreground_stops_on_quit_request() {
    let env = Env::new();
    let port = free_port().to_string();
    let (mut app, url) = env.spawn_until_url(&[
        "--port",
        &port,
        "--no-browser",
        "--static",
        env.static_dir(),
    ]);
    let pid = app.pid();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let status = rt.block_on(async {
        reqwest::Client::new()
            .post(format!("{url}host/quit"))
            .header("x-ma-client", "1")
            .send()
            .await
            .unwrap()
            .status()
    });
    assert_eq!(status.as_u16(), 202);
    assert!(app.wait().success());
    assert_eq!(instance_files(env.work.path(), pid), Vec::<String>::new());
}
