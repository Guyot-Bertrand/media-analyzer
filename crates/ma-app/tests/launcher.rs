//! Binaire `media-analyzer` : réglages et espace de travail temporaires (`XDG_CONFIG_HOME`,
//! `MA_WORK_DIR`). Mode de la 0.6 (`--browser`, `serve`) : port libre choisi par le test, jamais
//! de navigateur (`--no-browser`, `serve`). Fenêtre : voir « Fenêtre » plus bas.

use std::io::{BufRead, BufReader};
use std::os::unix::fs::DirBuilderExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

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
    assert_eq!(env!("CARGO_PKG_VERSION"), "0.7.0");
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
    let cases: [(&[&str], &str, bool); 7] = [
        (&["--inconnue"], "argument inattendu « --inconnue »", true),
        (
            &["--browser", "--port"],
            "une valeur est exigée pour « --port <N> »",
            false,
        ),
        (
            &["--browser", "--port", "abc"],
            "valeur « abc » invalide pour « --port <N> » : nombre entier de 0 à 65535 attendu",
            false,
        ),
        (
            &["--browser", "--port", "70000"],
            "valeur « 70000 » invalide pour « --port <N> »",
            false,
        ),
        (
            &["--port", "1"],
            "arguments obligatoires absents :\n  --browser",
            true,
        ),
        (
            &["--browser", "f.ts"],
            "ne peut pas être utilisé avec",
            true,
        ),
        (
            &["serve", "--with-token"],
            "argument inattendu « --with-token »",
            true,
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

/// Reports de la 0.6 : aide en français (binaire et sous-commandes), code 0, sur la sortie
/// standard.
#[test]
fn help_is_french() {
    let env = Env::new();
    // Aide : français, code 0, sur la sortie standard ; celle des sous-commandes aussi.
    for (args, want) in [
        (&["--help"][..], "Commandes :"),
        (&["-h"], "Arguments :"),
        (
            &["serve", "--help"],
            "media-analyzer serve [--port N] [--static DIR]",
        ),
        (
            &["url", "-h"],
            "media-analyzer url [--port N] [--with-token]",
        ),
    ] {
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
        (true, vec!["--browser", "--no-browser"]),
        (false, vec!["--browser", "--no-browser"]),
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
        "--browser",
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
    let o = env.output(&["--browser", "--port", &port, "--no-browser"]);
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
    let o = env.output(&["--browser", "--port", &port, "--no-browser"]);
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
        "--browser",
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
    let port = free_port().to_string();
    let (mut app, _url) = env.spawn_until_url(&[
        "--browser",
        "--port",
        &port,
        "--no-browser",
        "--static",
        env.static_dir(),
    ]);
    let pid = app.pid();
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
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
    let port = free_port().to_string();
    let (mut app, url) = env.spawn_until_url(&[
        "--browser",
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
