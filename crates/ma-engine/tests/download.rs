//! Télécharger une ressource puis l'ouvrir (M8c, `NET.DL.01`, moteur) : `download_start`,
//! `download_cancel`, `download_info`, événements `Download`. Serveur HTTP local
//! (`TestServer`), jamais Internet ; dossiers temporaires supprimés à la fin.

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use common::{TestEngine, WAIT};
use ma_engine::api::{
    ApiError, CopyFolder, CopyPathRisk, DashContentName, DashCopyChoiceView, DashRepKey,
    DownloadDest, DownloadId, DownloadInfo, DownloadRequest, DownloadState, Event, HlsCopyChoice,
    HlsVariantChoice, JobResult, LogSettings, ManifestRef, MissingCause, NetworkSettings,
    ParamValue, Reply, ReportFilter, ReportFrom, ReportPage, RequestField, SessionId, SessionState,
    Settings, Severity,
};
use ma_engine::events::EventReceiver;
use ma_net::{HttpClient, HttpConfig};
use ma_open::ott::copy::names::{CopyDate, CopyName, Names};
use ma_open::ott::copy::{CopyBudget, CopyChoice, CopyTarget, plan_hls, run_copy};
use ma_store::{TempWorkspace, Workspace};
use ma_testkit::dash::{DashFixture, DashSpec, MpdEdit};
use ma_testkit::hls::{HlsFixture, HlsSpec};
use ma_testkit::http::{Fault, TestServer};

const FIVE_MIB: usize = 5 << 20;

/// Contenu reconnaissable : l'octet `i` vaut `i * 7 + i / 251` (mod 256).
fn pattern(len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| u8::try_from((i * 7 + i / 251) % 256).unwrap())
        .collect()
}

/// Moteur dont l'espace de travail est `ws`, dossier Téléchargements `downloads`.
fn engine(ws: &Arc<Workspace>, downloads: Option<PathBuf>) -> TestEngine {
    let ws = Arc::clone(ws);
    common::engine_with_options(move |o| {
        o.workspace = Some(ws);
        o.downloads_dir = downloads;
    })
}

fn workspace() -> TempWorkspace {
    TempWorkspace::new().expect("espace temporaire")
}

/// Nom du fichier partiel d'un téléchargement (simple ou copie).
fn is_app_part(name: &str) -> bool {
    name.starts_with(".media-analyzer-copy-")
        && Path::new(name).extension().is_some_and(|e| e == "part")
}

/// Serveur d'un dossier temporaire qui contient `name` (`data`).
fn serve(name: &str, data: &[u8]) -> (tempfile::TempDir, TestServer) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(name), data).unwrap();
    let server = TestServer::start(dir.path().to_path_buf());
    (dir, server)
}

/// États successifs de `id` jusqu'à un état final, et l'information finale.
fn wait_download(rx: &EventReceiver, id: DownloadId) -> (Vec<DownloadState>, DownloadInfo) {
    let deadline = Instant::now() + WAIT;
    let mut states = Vec::new();
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let e = rx
            .recv_timeout(left)
            .unwrap_or_else(|| panic!("téléchargement {id:?} pas fini en {WAIT:?}"));
        if let Event::Download { info } = e
            && info.id == id
        {
            if states.last() != Some(&info.state) {
                states.push(info.state);
            }
            if info.state != DownloadState::Running {
                return (states, *info);
            }
        }
    }
}

/// Prochain téléchargement fini, quel qu'il soit.
fn wait_any_end(rx: &EventReceiver) -> DownloadInfo {
    let deadline = Instant::now() + WAIT;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Some(Event::Download { info }) if info.state != DownloadState::Running => return *info,
            Some(_) => {}
            None => panic!("aucun téléchargement fini en {WAIT:?}"),
        }
    }
}

/// Attend une session `Ready` et rend sa racine.
fn ready_root(t: &TestEngine) -> ma_engine::api::RootInfo {
    let id = common::wait_state(&t.rx, SessionState::Ready, WAIT).expect("session prête");
    let s = t.session();
    assert_eq!(s.session, Some(id));
    s.file.expect("fichier").root
}

/// Fichiers d'un dossier (noms), triés.
fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|r| {
            r.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// Dossier de la copie dont `path` est le manifeste : sous `dest`, au nom de l'hôte et du jour.
fn copy_folder(dest: &Path, server: &TestServer, path: &Path) -> PathBuf {
    let folder = path.parent().unwrap();
    assert_eq!(folder.parent().unwrap(), dest.canonicalize().unwrap());
    let name = folder.file_name().unwrap().to_str().unwrap();
    let host = format!("127.0.0.1-{}-", server.port());
    let date = name.strip_prefix(&host).expect("nom de l'hôte");
    assert!(date.starts_with("20") && date.len() >= 10, "{name}");
    folder.to_owned()
}

/// Seul dossier de `dest` : celui d'une copie qui n'a pas fini.
fn only_folder(dest: &Path) -> PathBuf {
    let all = names(dest);
    assert_eq!(all.len(), 1, "{all:?}");
    dest.join(&all[0])
}

fn no_part(dir: &Path) {
    let n = names(dir);
    assert!(
        n.iter()
            .all(|f| f.rsplit_once('.').is_none_or(|(_, e)| e != "part")),
        "{n:?}"
    );
}

fn error_id(info: &DownloadInfo) -> String {
    info.error.as_ref().expect("erreur").message().id
}

fn request(url: &str, dest: DownloadDest) -> DownloadRequest {
    DownloadRequest {
        url: url.to_owned(),
        dest,
        hls: None,
        dash: None,
        folder: None,
    }
}

/// Copie HLS (`NET.DL.02`) de `url`.
fn hls_request(url: &str, dest: DownloadDest, choice: HlsCopyChoice) -> DownloadRequest {
    DownloadRequest {
        url: url.to_owned(),
        dest,
        hls: Some(choice),
        dash: None,
        folder: None,
    }
}

/// Réglages réseau courts (délai de lecture, reprises).
fn set_network(t: &TestEngine, read_timeout_ms: u32, retries: u8) {
    let mut s: Settings = t.settings();
    let mut n = s.network.unwrap_or_default();
    n.read_timeout_ms = read_timeout_ms;
    n.retries = retries;
    s.network = Some(NetworkSettings { ..n });
    t.set_settings(s).expect("réglages");
}

#[ma_trace::covers("NET.DL.01")]
#[test]
fn download_then_open_local() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 1));
    let server = TestServer::start(fx.dir().to_owned());
    let ws = workspace();
    let t = engine(&ws, None);
    let url = server.url(&fx.segment(0, 0));
    let id = t
        .download_start(request(url.as_str(), DownloadDest::Workspace))
        .expect("download_start");
    let (states, info) = wait_download(&t.rx, id);
    assert_eq!(
        states,
        [DownloadState::Running, DownloadState::Done],
        "{info:?}"
    );
    let path = PathBuf::from(info.path.clone().expect("chemin"));
    assert_eq!(path, ws.dir().join("downloads").join("seg0.ts"));
    assert_eq!(info.received, std::fs::metadata(&path).unwrap().len());
    assert_eq!(info.total, Some(info.received));
    assert_eq!(info.url, url.as_str());
    assert_eq!(t.download_info(id).unwrap(), info);
    no_part(path.parent().unwrap());
    // Ouvert comme un fichier local : même racine qu'une ouverture du fichier d'origine.
    t.open(&path, None);
    let downloaded = ready_root(&t);
    t.open(&fx.dir().join(fx.segment(0, 0)), None);
    let local = ready_root(&t);
    assert_eq!(downloaded, local);
    // Une seconde copie ne remplace pas la première.
    let id = t
        .download_start(request(url.as_str(), DownloadDest::Workspace))
        .unwrap();
    let (_, info) = wait_download(&t.rx, id);
    assert!(
        info.path.as_deref().unwrap().ends_with("seg0 (1).ts"),
        "{info:?}"
    );
    // Identifiant inconnu, URL refusée.
    assert!(matches!(
        t.download_info(DownloadId(999)),
        Err(ApiError::InvalidRequest { .. })
    ));
    assert!(matches!(
        t.download_cancel(DownloadId(999)),
        Err(ApiError::InvalidRequest { .. })
    ));
    for bad in ["ftp://h/a.ts", "file:///home/demo/a.ts", "pas une url"] {
        assert!(matches!(
            t.download_start(request(bad, DownloadDest::Workspace)),
            Err(ApiError::InvalidRequest { .. })
        ));
    }
}

#[ma_trace::covers("NET.DL.01")]
#[test]
fn download_refused_when_no_space() {
    let (_src, server) = serve("big.ts", &pattern(FIVE_MIB));
    let ws = workspace();
    let t = engine(&ws, None);
    ws.set_max_bytes(Some(1 << 20));
    let id = t
        .download_start(request(
            server.url("/big.ts").as_str(),
            DownloadDest::Workspace,
        ))
        .unwrap();
    let (_, info) = wait_download(&t.rx, id);
    assert_eq!(info.state, DownloadState::Failed);
    assert_eq!(error_id(&info), "download-no-space");
    let params = info.error.as_ref().unwrap().message().params;
    assert!(params.iter().any(|(k, _)| k == "needed"), "{params:?}");
    assert!(params.iter().any(|(k, _)| k == "free"), "{params:?}");
    assert_eq!(info.received, 0);
    assert_eq!(names(&ws.dir().join("downloads")), Vec::<String>::new());
    // Aucun corps lu : un seul HEAD, aucun GET.
    let reqs = server.requests();
    assert_eq!(
        reqs.iter().filter(|(m, _, _)| m == "GET").count(),
        0,
        "{reqs:?}"
    );
}

#[ma_trace::covers("NET.DL.01")]
#[test]
fn download_without_length_stops_when_space_runs_out() {
    let (_src, server) = serve("big.ts", &pattern(FIVE_MIB));
    server.fault("/big.ts", Fault::NoLength);
    let ws = workspace();
    let t = engine(&ws, None);
    ws.set_max_bytes(Some(1 << 20));
    let id = t
        .download_start(request(
            server.url("/big.ts").as_str(),
            DownloadDest::Workspace,
        ))
        .unwrap();
    let (_, info) = wait_download(&t.rx, id);
    assert_eq!(info.state, DownloadState::Failed, "{info:?}");
    assert_eq!(error_id(&info), "download-no-space");
    assert!(info.path.is_none());
    assert_eq!(names(&ws.dir().join("downloads")), Vec::<String>::new());
}

#[ma_trace::covers("NET.DL.01")]
#[test]
fn download_failures_remove_partial() {
    let (_src, server) = serve("a.ts", &pattern(FIVE_MIB));
    let ws = workspace();
    let t = engine(&ws, None);
    set_network(&t, 300, 2);
    let dl = ws.dir().join("downloads");
    for (fault, want) in [
        (Fault::CutAfter(1000), "download-length-mismatch"),
        (Fault::StallAfter(1000), "download-stalled"),
        (Fault::Status(404), "net-status"),
    ] {
        server.clear_faults("/a.ts");
        server.fault("/a.ts", fault.clone());
        let id = t
            .download_start(request(
                server.url("/a.ts").as_str(),
                DownloadDest::Workspace,
            ))
            .unwrap();
        let (_, info) = wait_download(&t.rx, id);
        assert_eq!(info.state, DownloadState::Failed, "{fault:?} : {info:?}");
        assert_eq!(error_id(&info), want, "{fault:?}");
        assert!(info.path.is_none());
        assert!(names(&dl).is_empty(), "{fault:?} : {:?}", names(&dl));
    }
    server.clear_faults("/a.ts");
}

#[ma_trace::covers("NET.DL.01")]
#[test]
fn download_cancel_removes_partial() {
    let (_src, server) = serve("a.ts", &pattern(FIVE_MIB));
    // HEAD servi, GET retenu : le fichier partiel existe pendant l'attente.
    server.fault("/a.ts", Fault::OnGet(Box::new(Fault::Hold)));
    let ws = workspace();
    let t = engine(&ws, None);
    let id = t
        .download_start(request(
            server.url("/a.ts").as_str(),
            DownloadDest::Workspace,
        ))
        .unwrap();
    // Attendre le GET retenu.
    let deadline = Instant::now() + WAIT;
    while !server.requests().iter().any(|(m, _, _)| m == "GET") {
        assert!(Instant::now() < deadline, "GET jamais reçu");
        std::thread::sleep(Duration::from_millis(10));
    }
    let at = Instant::now();
    t.download_cancel(id).expect("download_cancel");
    let (_, info) = wait_download(&t.rx, id);
    let took = at.elapsed();
    assert_eq!(info.state, DownloadState::Cancelled);
    assert!(info.error.is_none());
    assert!(took < Duration::from_millis(500), "{took:?}");
    assert_eq!(names(&ws.dir().join("downloads")), Vec::<String>::new());
    // Annuler un téléchargement fini ne fait rien.
    t.download_cancel(id).expect("déjà fini");
    server.clear_faults("/a.ts");
}

/// Quitter pendant un téléchargement, dans les deux destinations : à l'arrêt du moteur, le fichier
/// partiel est déjà supprimé ; un fichier fini reste, dans le dossier de travail du produit
/// comme dans Téléchargements.
#[ma_trace::covers("NET.DL.01")]
#[test]
fn quit_during_download_removes_partial_and_keeps_finished() {
    let (src, server) = serve("a.ts", &pattern(FIVE_MIB));
    std::fs::write(src.path().join("k.ts"), pattern(10_000)).unwrap();
    server.fault("/a.ts", Fault::OnGet(Box::new(Fault::Hold)));
    let root = tempfile::tempdir().unwrap();
    let user = tempfile::tempdir().unwrap();
    let (ws, _) = Workspace::open(&root.path().join("work")).unwrap();
    let ws = Arc::new(ws);
    let in_ws = ws.dir().join("downloads");
    let t = engine(&ws, Some(user.path().to_owned()));
    for (dest, dir) in [
        (DownloadDest::Workspace, in_ws.as_path()),
        (DownloadDest::Downloads, user.path()),
    ] {
        let id = t
            .download_start(request(server.url("/k.ts").as_str(), dest))
            .unwrap();
        let (_, info) = wait_download(&t.rx, id);
        assert_eq!(info.state, DownloadState::Done, "{info:?}");
        t.download_start(request(server.url("/a.ts").as_str(), dest))
            .unwrap();
        let deadline = Instant::now() + WAIT;
        // Fichier partiel au nom propre à l'application, caché : jamais `a.ts.part`.
        while !matches!(&names(dir)[..], [part, done] if is_app_part(part) && done == "k.ts") {
            assert!(Instant::now() < deadline, "{:?}", names(dir));
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    drop(t);
    assert_eq!(names(&in_ws), ["k.ts"]);
    assert_eq!(names(user.path()), ["k.ts"]);
    drop(ws);
    assert_eq!(names(&in_ws), ["k.ts"]);
    server.clear_faults("/a.ts");
}

/// Dossiers et adresse du processus de [`child_downloads_until_killed`].
const CHILD_ROOT: &str = "MA_TEST_DOWNLOAD_ROOT";
const CHILD_URL: &str = "MA_TEST_DOWNLOAD_URL";

/// Processus tué (`SIGKILL`) et attendu à la fin du test.
struct Killed(std::process::Child);

impl Drop for Killed {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Autre instance : télécharge `url` dans l'espace de travail `root/work` et dans `root/user`, sans
/// jamais finir (le serveur se tait).
fn other_instance(root: &Path, url: &str) -> Killed {
    Killed(
        std::process::Command::new(std::env::current_exe().unwrap())
            .args(["child_downloads_until_killed", "--ignored", "--exact"])
            .env(CHILD_ROOT, root)
            .env(CHILD_URL, url)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap(),
    )
}

/// Processus lancé par [`killed_downloads_are_swept_at_launch`], qui le tue ; seul, ne fait rien.
#[test]
#[ignore = "processus fils d'un autre test"]
fn child_downloads_until_killed() {
    let (Some(root), Ok(url)) = (std::env::var_os(CHILD_ROOT), std::env::var(CHILD_URL)) else {
        return;
    };
    let root = PathBuf::from(root);
    let ws = Arc::new(Workspace::open(&root.join("work")).unwrap().0);
    let t = engine(&ws, Some(root.join("user")));
    for dest in [DownloadDest::Workspace, DownloadDest::Downloads] {
        let copy = Path::new(&url).extension().is_some_and(|e| e == "m3u8");
        let r = if copy {
            hls_request(&url, dest, HlsCopyChoice::default())
        } else {
            request(&url, dest)
        };
        t.download_start(r).unwrap();
    }
    std::thread::sleep(WAIT * 2);
}

/// Copie tuée (`kill -9`) : au lancement suivant, ses fichiers partiels disparaissent, dans l'espace de
/// travail et dans Téléchargements ; elle se reprend ensuite dans son dossier.
#[ma_trace::covers("COPY.RESUME.01", "NET.DL.01")]
#[test]
fn killed_copy_is_swept_at_launch() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 2));
    let server = TestServer::start(fx.dir().to_owned());
    let stalled = fx.segment(0, 1);
    server.fault(&stalled, Fault::OnGet(Box::new(Fault::StallAfter(1000))));
    let root = tempfile::tempdir().unwrap();
    let user = root.path().join("user");
    std::fs::create_dir(&user).unwrap();
    let mut dead = other_instance(root.path(), server.url(fx.master()).as_str());
    let of = format!(".media-analyzer-copy-{}-", dead.0.id());
    let deadline = Instant::now() + WAIT;
    // Partiels à la racine de chaque copie, une fois le segment bloqué commencé.
    let parts = |d: &Path| -> Vec<PathBuf> {
        let copies = std::fs::read_dir(d).into_iter().flatten().flatten();
        let copies = copies.map(|e| e.path()).filter(|p| p.is_dir());
        let files = copies.flat_map(|c| names(&c).into_iter().map(move |n| c.join(n)));
        let ours = |p: &PathBuf| p.file_name().unwrap().to_string_lossy().starts_with(&of);
        files.filter(ours).collect()
    };
    let in_ws = root.path().join("work/downloads");
    let stuck = |d: &Path| {
        let found = parts(d);
        let ready = found.iter().any(|p| {
            let first = p.with_file_name("v1").join("seg-00001.ts");
            first.exists() && std::fs::metadata(p).is_ok_and(|m| m.len() > 0)
        });
        ready.then_some(found)
    };
    let left = loop {
        if let (Some(a), Some(b)) = (stuck(&in_ws), stuck(&user)) {
            break [a, b].concat();
        }
        assert!(Instant::now() < deadline, "{:?}", names(&user));
        std::thread::sleep(Duration::from_millis(10));
    };
    dead.0.kill().unwrap();
    dead.0.wait().unwrap();
    assert!(left.iter().all(|p| p.exists()), "{left:?}");
    server.clear_faults(&stalled);

    let ws = Arc::new(Workspace::open(&root.path().join("work")).unwrap().0);
    let t = engine(&ws, Some(user.clone()));
    t.sweep_unfinished_downloads();
    let deadline = Instant::now() + WAIT;
    while left.iter().any(|p| p.exists()) {
        assert!(Instant::now() < deadline, "{left:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
    let r = hls_request(
        server.url(fx.master()).as_str(),
        DownloadDest::Downloads,
        HlsCopyChoice::default(),
    );
    let info = wait_download(&t.rx, t.download_start(r).unwrap()).1;
    assert_eq!(info.state, DownloadState::Done, "{info:?}");
    assert_eq!(info.missing_detail, Some(vec![]));
    let folder = left[1].parent().unwrap();
    assert!(Path::new(&info.path.unwrap()).starts_with(folder.canonicalize().unwrap()));
}

/// Décision du porteur (2026-12-26) : au lancement, les fichiers partiels d'une instance tuée
/// (`kill -9`) disparaissent de l'espace de travail et de Téléchargements (premier niveau seul) ;
/// ceux d'une instance vivante, les fichiers finis ou d'un autre programme, les liens et les
/// dossiers restent.
#[ma_trace::covers("NET.DL.01")]
#[test]
fn killed_downloads_are_swept_at_launch() {
    let (_src, server) = serve("a.ts", &pattern(FIVE_MIB));
    server.fault("/a.ts", Fault::OnGet(Box::new(Fault::StallAfter(100_000))));
    let url = server.url("/a.ts").to_string();
    let root = tempfile::tempdir().unwrap();
    let user = root.path().join("user");
    let in_ws = root.path().join("work/downloads");
    std::fs::create_dir(&user).unwrap();
    // Noms des partiels d'un processus, une fois tous deux écrits.
    let parts = |pid: u32| -> [PathBuf; 2] {
        let of = format!(".media-analyzer-copy-{pid}-");
        let deadline = Instant::now() + WAIT;
        loop {
            let found: Vec<PathBuf> = [&in_ws, &user]
                .into_iter()
                .flat_map(|d| names(d).into_iter().map(|n| d.join(n)))
                .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with(&of))
                .filter(|p| std::fs::metadata(p).is_ok_and(|m| m.len() > 0))
                .collect();
            if let Ok(both) = <[PathBuf; 2]>::try_from(found) {
                return both;
            }
            assert!(Instant::now() < deadline, "{:?}", names(&user));
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let mut dead = other_instance(root.path(), &url);
    let left = parts(dead.0.id());
    dead.0.kill().unwrap();
    dead.0.wait().unwrap();
    assert!(left.iter().all(|p| p.exists()));
    let alive = other_instance(root.path(), &url);
    let running = parts(alive.0.id());

    let name = left[1].file_name().unwrap().to_owned();
    let other = |suffix: &str| {
        let n = name.to_string_lossy().replace("-0.part", suffix);
        assert_ne!(*n, *name);
        user.join(n)
    };
    // D'un autre programme, ou fini : gardés.
    let kept = [
        user.join("a.ts.part"),
        user.join("fini.ts"),
        user.join("sous").join(&name),
    ];
    std::fs::create_dir(user.join("sous")).unwrap();
    for k in &kept {
        std::fs::write(k, b"garde").unwrap();
    }
    // Lien et dossier au nom d'un partiel mort.
    let (link, dir) = (other("-1.part"), other("-2.part"));
    std::os::unix::fs::symlink(&kept[1], &link).unwrap();
    std::fs::create_dir(&dir).unwrap();

    let ws = Arc::new(Workspace::open(&root.path().join("work")).unwrap().0);
    let t = engine(&ws, Some(user.clone()));
    let start = Instant::now();
    t.sweep_unfinished_downloads();
    assert!(start.elapsed() < Duration::from_millis(500));
    while left.iter().any(|p| p.exists()) {
        assert!(start.elapsed() < WAIT, "{:?}", names(&user));
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(running.iter().all(|p| p.exists()));
    for k in &kept {
        assert_eq!(std::fs::read(k).unwrap(), b"garde", "{}", k.display());
    }
    assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink() && dir.is_dir());
}

/// Dossier de travail choisi dans les réglages : balayé aussi, sans être créé ; dossiers absents :
/// rien, sans erreur.
#[ma_trace::covers("NET.DL.01")]
#[test]
fn chosen_work_dir_is_swept_at_launch() {
    let root = tempfile::tempdir().unwrap();
    let dead = root
        .path()
        .join("choisi/downloads/.media-analyzer-copy-999999999-1a2b-0-0.part");
    std::fs::create_dir_all(dead.parent().unwrap()).unwrap();
    std::fs::write(&dead, b"x").unwrap();
    let ws = workspace();
    let t = engine(&ws, Some(root.path().join("absent")));
    let work_dir = |d: &str| Settings {
        logs: Some(LogSettings {
            work_dir: Some(root.path().join(d).to_string_lossy().into_owned()),
            ..LogSettings::default()
        }),
        ..Settings::default()
    };
    t.set_settings(work_dir("choisi")).unwrap();
    t.sweep_unfinished_downloads();
    let deadline = Instant::now() + WAIT;
    while dead.exists() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    t.set_settings(work_dir("jamais")).unwrap();
    t.sweep_unfinished_downloads();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(names(root.path()), ["choisi"]);
}

/// Relecture z1-m1 : la réponse n'annonce ni longueur ni découpage (sa fin est la fermeture de la
/// connexion) et s'arrête avant la longueur donnée par `HEAD` : le fichier est incomplet.
#[ma_trace::covers("NET.DL.01")]
#[test]
fn body_shorter_than_announced_by_head_is_refused() {
    let (_dir, server) = serve("a.ts", &pattern(200_000));
    server.fault("/a.ts", Fault::OnGet(Box::new(Fault::NoLength)));
    let ws = workspace();
    let t = engine(&ws, None);
    let url = server.url("/a.ts").to_string();
    let get = || {
        let id = t
            .download_start(request(&url, DownloadDest::Workspace))
            .unwrap();
        wait_download(&t.rx, id).1
    };
    // Entier : accepté.
    assert_eq!(get().state, DownloadState::Done);
    server.fault("/a.ts", Fault::OnGet(Box::new(Fault::CutAfter(50_000))));
    let info = get();
    assert_eq!(info.state, DownloadState::Failed, "{info:?}");
    assert_eq!(error_id(&info), "download-length-mismatch");
    assert_eq!(names(&ws.dir().join("downloads")), ["a.ts"]);
}

#[ma_trace::covers("NET.DL.01")]
#[test]
fn download_https_settings_apply() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.ts"), pattern(10_000)).unwrap();
    let (server, ca) = TestServer::start_tls(dir.path().to_path_buf());
    let ws = workspace();
    let t = engine(&ws, None);
    let url = server.url("/a.ts");
    let id = t
        .download_start(request(url.as_str(), DownloadDest::Workspace))
        .unwrap();
    let (_, info) = wait_download(&t.rx, id);
    assert_eq!(info.state, DownloadState::Failed);
    assert_eq!(error_id(&info), "net-certificate");
    no_part(&ws.dir().join("downloads"));
    let mut s = t.settings();
    let mut n = s.network.unwrap_or_default();
    n.ca_file = Some(ca.to_string_lossy().into_owned());
    s.network = Some(n);
    t.set_settings(s).unwrap();
    let id = t
        .download_start(request(url.as_str(), DownloadDest::Workspace))
        .unwrap();
    let (_, info) = wait_download(&t.rx, id);
    assert_eq!(info.state, DownloadState::Done, "{info:?}");
    assert_eq!(info.received, 10_000);
}

/// Relecture z1-I4 : un certificat ignoré pendant un téléchargement ou une copie laisse un
/// avertissement au journal, échec compris, puis au rapport et en événement `TlsInsecure` du fichier
/// ouvert, comme une ouverture à distance.
#[ma_trace::covers("NET.DL.01", "NET.DL.02", "NET.TLS.02")]
#[test]
fn ignored_certificate_leaves_a_trace() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 2));
    let (server, _ca) = TestServer::start_tls(fx.dir().to_owned());
    let ws = workspace();
    let t = engine(&ws, None);
    let mut s = t.settings();
    s.network = Some(NetworkSettings {
        insecure_tls: true,
        ..NetworkSettings::default()
    });
    t.set_settings(s).unwrap();
    let logged = || {
        let m = t.lifecycle().messages;
        let m = m.iter().filter(|m| m.message.id == "net-tls-insecure");
        m.map(|m| (m.severity, m.message.params[0].clone()))
            .collect::<Vec<_>>()
    };
    let one = (
        Severity::Warning,
        ("host".to_owned(), ParamValue::Text("127.0.0.1".to_owned())),
    );
    let url = |p: &str| server.url(p).to_string();
    let requests = [
        request(&url(&fx.segment(0, 0)), DownloadDest::Workspace),
        hls_request(
            &url(fx.master()),
            DownloadDest::Workspace,
            HlsCopyChoice::default(),
        ),
        request(&url("/absent.ts"), DownloadDest::Workspace),
    ];
    for (k, r) in requests.into_iter().enumerate() {
        let id = t.download_start(r).unwrap();
        let (_, info) = wait_download(&t.rx, id);
        assert_eq!(logged(), vec![one.clone(); k + 1], "{info:?}");
        let Some(path) = info.path else {
            assert_eq!(info.state, DownloadState::Failed);
            continue;
        };
        let session = t.open(Path::new(&path), None);
        assert_eq!(insecure_hosts(&t, session), ["127.0.0.1"], "{path}");
        assert_eq!(
            report_of(&t, session, &["net-tls-insecure"]).total,
            1,
            "{path}"
        );
        // Un autre fichier local n'hérite de rien.
        let session = t.open(&fx.dir().join(fx.segment(0, 1)), None);
        assert_eq!(insecure_hosts(&t, session), [""; 0]);
    }
}

/// Hôtes des événements `TlsInsecure` de `session`, jusqu'à la fin de l'index.
fn insecure_hosts(t: &TestEngine, session: SessionId) -> Vec<String> {
    let mut hosts = Vec::new();
    let mut quiet = false;
    let end = Instant::now() + WAIT;
    loop {
        assert!(Instant::now() < end, "index pas fini");
        let done = t.session().file.is_some_and(|f| f.index.complete);
        match t.rx.recv_timeout(Duration::from_millis(100)) {
            Some(Event::TlsInsecure { session: s, host }) if s == session => hosts.push(host),
            Some(_) => {}
            // Index fini, puis plus rien : les derniers événements sont passés.
            None if quiet => return hosts,
            None => quiet = done,
        }
    }
}

/// Lignes du rapport de `session` aux identifiants `ids`.
fn report_of(t: &TestEngine, session: SessionId, ids: &[&str]) -> ReportPage {
    let filter = ReportFilter {
        ids: ids.iter().map(|&i| i.to_owned()).collect(),
        ..ReportFilter::default()
    };
    match t
        .report_page(session, filter, ReportFrom::Start, 10)
        .expect("report_page")
    {
        Reply::Ready { value, .. } => value,
        Reply::Deferred { session, job } => {
            let deadline = Instant::now() + WAIT;
            loop {
                match t.job_result(session, job) {
                    Ok(a) => break JobResult::into_report_page(a.value).expect("page"),
                    Err(ApiError::NotReady { .. }) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(e) => panic!("{e:?}"),
                }
            }
        }
    }
}

#[ma_trace::covers("NET.DL.01")]
#[test]
fn download_redirect_and_url_credentials() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("b.ts"), pattern(20_000)).unwrap();
    let server = TestServer::start(dir.path().to_path_buf());
    server.fault("/a.ts", Fault::Redirect("/b.ts".into()));
    let ws = workspace();
    let t = engine(&ws, None);
    let mut url = server.url("/a.ts?token=t0k");
    url.set_username("alice").unwrap();
    url.set_password(Some("secret")).unwrap();
    let id = t
        .download_start(request(url.as_str(), DownloadDest::Workspace))
        .unwrap();
    let (_, info) = wait_download(&t.rx, id);
    assert_eq!(info.state, DownloadState::Done, "{info:?}");
    let path = PathBuf::from(info.path.clone().unwrap());
    // Nom de l'URL demandée, octets de la cible de la redirection.
    assert_eq!(path.file_name().unwrap(), "a.ts");
    assert_eq!(std::fs::read(&path).unwrap(), pattern(20_000));
    // URL montrée entière (décision du porteur, comme `credentials_shown_in_failures`).
    assert!(info.url.contains("alice:secret@"));
    // Erreur d'une URL de mêmes identifiants : montrée entière.
    let mut absent = server.url("/absent.ts?token=t0k");
    absent.set_username("alice").unwrap();
    absent.set_password(Some("secret")).unwrap();
    let id = t
        .download_start(request(absent.as_str(), DownloadDest::Workspace))
        .unwrap();
    let (_, info) = wait_download(&t.rx, id);
    let err = info.error.clone().expect("erreur");
    assert_eq!(err.message().id, "net-status");
    assert!(
        err.message()
            .params
            .iter()
            .any(|(k, v)| k == "url" && format!("{v:?}").contains("alice:secret@"))
    );
    // Journal du moteur (cycle de vie : `download-done`) : chemins et tailles, jamais l'URL.
    for m in t.lifecycle().messages {
        let log = format!("{m:?}");
        assert!(!log.contains("alice") && !log.contains("secret"), "{log}");
    }
    assert!(
        t.lifecycle()
            .messages
            .iter()
            .any(|m| m.message.id == "download-done")
    );
}

#[ma_trace::covers("NET.DL.01")]
#[test]
fn download_dest_downloads_dir() {
    let (_src, server) = serve("a.ts", &pattern(10_000));
    let user = tempfile::tempdir().unwrap();
    std::fs::write(user.path().join("a.ts"), b"ancien").unwrap();
    let ws = workspace();
    let t = engine(&ws, Some(user.path().to_path_buf()));
    let id = t
        .download_start(request(
            server.url("/a.ts").as_str(),
            DownloadDest::Downloads,
        ))
        .unwrap();
    let (_, info) = wait_download(&t.rx, id);
    assert_eq!(info.state, DownloadState::Done, "{info:?}");
    let path = PathBuf::from(info.path.unwrap());
    // Jamais d'écrasement.
    assert_eq!(path, user.path().join("a (1).ts"));
    assert_eq!(std::fs::read(user.path().join("a.ts")).unwrap(), b"ancien");
    t.empty_workspace().expect("vider");
    assert!(path.exists(), "gardé après le vidage de l'espace");
    // Dossier absent.
    let gone = user.path().join("absent");
    let ws2 = workspace();
    let t2 = engine(&ws2, Some(gone.clone()));
    let id = t2
        .download_start(request(
            server.url("/a.ts").as_str(),
            DownloadDest::Downloads,
        ))
        .unwrap();
    let (_, info) = wait_download(&t2.rx, id);
    assert_eq!(info.state, DownloadState::Failed);
    assert_eq!(error_id(&info), "download-no-dir");
    assert!(!gone.exists());
}

/// Attend que le serveur ait reçu un `GET` entier de `path` (pas le sondage de sa tête).
fn wait_get(server: &TestServer, path: &str) {
    wait_get_after(server, path, 0);
}

/// Comme [`wait_get`], sans compter les `seen` premières requêtes du serveur.
fn wait_get_after(server: &TestServer, path: &str, seen: usize) {
    let deadline = Instant::now() + WAIT;
    while !server
        .requests()
        .iter()
        .skip(seen)
        .any(|(m, p, range)| m == "GET" && p == path && range.is_none())
    {
        assert!(Instant::now() < deadline, "GET {path} jamais reçu");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[ma_trace::covers("NET.DL.01")]
#[test]
fn downloaded_playlist_is_refused_never_opened() {
    // Playlist hostile servie comme une ressource seule : jamais rendue à ouvrir (ses URI
    // désigneraient des fichiers locaux, point d'attention 7).
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("p.m3u8"),
        "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2,\n../../../etc/passwd\n#EXTINF:2,\nfile:///etc/passwd\n#EXT-X-ENDLIST\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("m.xml"),
        "<?xml version=\"1.0\"?>\n<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\"></MPD>\n",
    )
    .unwrap();
    // Contenu de playlist sous un nom anodin.
    std::fs::copy(dir.path().join("p.m3u8"), dir.path().join("x.ts")).unwrap();
    let server = TestServer::start(dir.path().to_path_buf());
    let ws = workspace();
    let t = engine(&ws, None);
    for (path, kind) in [("/p.m3u8", "hls"), ("/m.xml", "dash"), ("/x.ts", "hls")] {
        let id = t
            .download_start(request(server.url(path).as_str(), DownloadDest::Workspace))
            .unwrap();
        let (_, info) = wait_download(&t.rx, id);
        assert_eq!(info.state, DownloadState::Failed, "{path} : {info:?}");
        assert_eq!(error_id(&info), "download-is-playlist", "{path}");
        // Le genre, tiré du contenu lu : l'interface propose l'ouverture directe, et la copie
        // locale pour HLS seulement.
        let msg = info.error.as_ref().unwrap().message();
        assert_eq!(
            msg.params,
            vec![("kind".to_owned(), ParamValue::Text(kind.to_owned()))],
            "{path}"
        );
        assert!(info.path.is_none());
        assert_eq!(names(&ws.dir().join("downloads")), Vec::<String>::new());
    }
    // Rien n'a été ouvert.
    assert_eq!(t.session().session, None);
}

#[ma_trace::covers("NET.DL.01")]
#[test]
fn concurrent_downloads_share_the_workspace_budget() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.ts"), pattern(FIVE_MIB)).unwrap();
    std::fs::write(dir.path().join("b.ts"), pattern(FIVE_MIB)).unwrap();
    let server = TestServer::start(dir.path().to_path_buf());
    server.fault("/a.ts", Fault::OnGet(Box::new(Fault::Hold)));
    let ws = workspace();
    let t = engine(&ws, None);
    ws.set_max_bytes(Some(8 << 20));
    // A (5 Mio) réserve sa place puis attend son corps.
    let a = t
        .download_start(request(
            server.url("/a.ts").as_str(),
            DownloadDest::Workspace,
        ))
        .unwrap();
    wait_get(&server, "/a.ts");
    // Pendant A, la vidange de l'espace est refusée.
    assert!(matches!(
        t.empty_workspace(),
        Err(ApiError::Workspace { .. })
    ));
    // B (5 Mio) : 5 + 5 > 8 Mio, refusé avant tout corps.
    let b = t
        .download_start(request(
            server.url("/b.ts").as_str(),
            DownloadDest::Workspace,
        ))
        .unwrap();
    let (_, info) = wait_download(&t.rx, b);
    assert_eq!(info.state, DownloadState::Failed, "{info:?}");
    assert_eq!(error_id(&info), "download-no-space");
    assert!(
        !server
            .requests()
            .iter()
            .any(|(m, p, _)| m == "GET" && p == "/b.ts")
    );
    // A annulé : sa réservation est rendue, B passe.
    t.download_cancel(a).unwrap();
    let (_, info) = wait_download(&t.rx, a);
    assert_eq!(info.state, DownloadState::Cancelled);
    server.clear_faults("/a.ts");
    let b = t
        .download_start(request(
            server.url("/b.ts").as_str(),
            DownloadDest::Workspace,
        ))
        .unwrap();
    let (_, info) = wait_download(&t.rx, b);
    assert_eq!(info.state, DownloadState::Done, "{info:?}");
}

#[ma_trace::covers("NET.DL.02")]
#[test]
fn estimate_and_refusal() {
    // Deux variantes (1 et 2 Mbit/s) de 3 segments de 2 s.
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 2, 3));
    let server = TestServer::start(fx.dir().to_owned());
    let ws = workspace();
    let t = engine(&ws, None);
    let url = server.url(fx.master()).to_string();
    let view = t
        .download_plan(
            url.clone(),
            HlsCopyChoice::default(),
            DownloadDest::Workspace,
            None,
        )
        .expect("download_plan");
    // Σ BANDWIDTH × durée / 8 : (1 + 2) Mbit/s × 6 s / 8.
    assert_eq!(view.estimate_bytes, 2_250_000);
    assert_eq!(
        view.variants,
        [
            HlsVariantChoice {
                rank: 0,
                bandwidth: 1_000_000,
                resolution: Some((1280, 720)),
                duration_s: 6.0,
            },
            HlsVariantChoice {
                rank: 1,
                bandwidth: 2_000_000,
                resolution: Some((1280, 720)),
                duration_s: 6.0,
            },
        ]
    );
    assert!(!view.live);
    // La copie a ses propres noms.
    assert_eq!(view.master_rewritten, Some(true));
    assert!(view.free_bytes > view.estimate_bytes);
    let one = t
        .download_plan(
            url.clone(),
            HlsCopyChoice {
                variants: Some(vec![0]),
                ..HlsCopyChoice::default()
            },
            DownloadDest::Workspace,
            None,
        )
        .unwrap();
    assert_eq!(one.estimate_bytes, 750_000);
    assert_eq!(
        one.variants.len(),
        2,
        "toutes les variantes restent proposées"
    );
    // URL refusée.
    assert!(matches!(
        t.download_plan(
            "file:///home/demo/a.m3u8".to_owned(),
            HlsCopyChoice::default(),
            DownloadDest::Workspace,
            None
        ),
        Err(ApiError::InvalidRequest { .. })
    ));
    // Estimation au-delà de la borne restante de l'espace : refus avant tout segment entier.
    ws.set_max_bytes(Some(1 << 20));
    let view = t
        .download_plan(
            url.clone(),
            HlsCopyChoice::default(),
            DownloadDest::Workspace,
            None,
        )
        .unwrap();
    assert!(view.free_bytes < view.estimate_bytes, "{view:?}");
    let id = t
        .download_start(hls_request(
            &url,
            DownloadDest::Workspace,
            HlsCopyChoice::default(),
        ))
        .unwrap();
    let (states, info) = wait_download(&t.rx, id);
    assert_eq!(
        states,
        [DownloadState::Running, DownloadState::Failed],
        "{info:?}"
    );
    assert_eq!(error_id(&info), "download-no-space");
    assert!(
        !server.requests().iter().any(|(_, p, range)| Path::new(p)
            .extension()
            .is_some_and(|e| e == "ts")
            && range.is_none()),
        "{:?}",
        server.requests()
    );
    assert_eq!(names(&ws.dir().join("downloads")), Vec::<String>::new());
}

#[ma_trace::covers("NET.DL.02")]
#[test]
fn hls_copy_opens_as_local_manifest() {
    let spec = HlsSpec {
        removed: vec![(0, 2)],
        ..HlsSpec::new("ts_ref", 1, 4)
    };
    let fx = HlsFixture::build(&spec);
    let server = TestServer::start(fx.dir().to_owned());
    let ws = workspace();
    let t = engine(&ws, None);
    let url = server.url(fx.master()).to_string();
    let id = t
        .download_start(hls_request(
            &url,
            DownloadDest::Workspace,
            HlsCopyChoice::default(),
        ))
        .unwrap();
    let (states, info) = wait_download(&t.rx, id);
    assert_eq!(
        states,
        [DownloadState::Running, DownloadState::Done],
        "{info:?}"
    );
    let path = PathBuf::from(info.path.clone().expect("manifeste local"));
    let folder = copy_folder(&ws.dir().join("downloads"), &server, &path);
    assert_eq!(path, folder.join("master.m3u8"));
    // Maître, playlist, 4 segments (dont un absent).
    assert_eq!(info.files_total, Some(6));
    assert_eq!(info.files_done, 6);
    let seg2 = server.url(&fx.segment(0, 2)).to_string();
    assert_eq!(info.missing, std::slice::from_ref(&seg2));
    let detail = info.missing_detail.clone().expect("raisons des absents");
    assert_eq!(detail.len(), 1);
    assert_eq!(detail[0].url, seg2);
    assert_eq!(info.missing_more, Some(0));
    assert!(
        matches!(&detail[0].cause, MissingCause::Unreachable { net } if net.status == Some(404)),
        "{detail:?}"
    );
    assert!(info.received > 0);
    assert_eq!(t.download_info(id).unwrap(), info);
    no_part(&folder);
    // Ouverte comme un manifeste local : message « copie locale de <URL d'origine> ».
    t.open(&path, None);
    let session = common::wait_state(&t.rx, SessionState::Ready, WAIT).expect("session prête");
    let page = report_of(&t, session, &["ott-local-copy", "ott-local-copy-live"]);
    assert_eq!(page.rows.len(), 1, "{:?}", page.rows);
    let row = &page.rows[0];
    assert_eq!(row.description.id, "ott-local-copy");
    assert_eq!(
        row.description.params,
        [("url".to_owned(), ParamValue::Text(url))]
    );
}

/// Revue I1 : le serveur sert bien plus que le débit déclaré ; la copie s'arrête à la borne de
/// l'espace de travail (`download-no-space`), sans `.part` ni manifeste à ouvrir, fichiers complets gardés.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn hls_copy_stops_at_workspace_budget() {
    let mut spec = HlsSpec::new("ts_ref", 1, 4);
    spec.variants[0].bandwidth = 1_000;
    let fx = HlsFixture::build(&spec);
    let server = TestServer::start(fx.dir().to_owned());
    let ws = workspace();
    let t = engine(&ws, None);
    let total: u64 = fx.segment_sizes(0).iter().sum();
    let used = ws.usage().map_or(0, |u| u.instance_bytes);
    ws.set_max_bytes(Some(used + total / 2));
    let url = server.url(fx.master()).to_string();
    let view = t
        .download_plan(
            url.clone(),
            HlsCopyChoice::default(),
            DownloadDest::Workspace,
            None,
        )
        .unwrap();
    assert!(view.estimate_bytes < view.free_bytes, "{view:?}");
    let id = t
        .download_start(hls_request(
            &url,
            DownloadDest::Workspace,
            HlsCopyChoice::default(),
        ))
        .unwrap();
    let (states, info) = wait_download(&t.rx, id);
    assert_eq!(
        states,
        [DownloadState::Running, DownloadState::Failed],
        "{info:?}"
    );
    assert_eq!(error_id(&info), "download-no-space");
    assert!(info.path.is_none());
    let folder = only_folder(&ws.dir().join("downloads"));
    no_part(&folder);
    assert!(!folder.join("master.m3u8").exists());
    let v1 = folder.join("v1");
    let kept: u64 = names(&v1)
        .iter()
        .map(|n| std::fs::metadata(v1.join(n)).unwrap().len())
        .sum();
    assert!(kept <= total / 2, "{kept} > {}", total / 2);
}

/// Copie dont les 4 segments sont demandés ensemble : chacun tient seul dans la borne
/// `total × 3 / 4` posée au départ, leur somme non. Les réponses sont retenues jusqu'à ce que les
/// 4 requêtes soient parties (longueurs jugées sur la place d'avant les écritures), puis libérées
/// une fois la borne passée à `then(total)`. La copie finit `download-no-space`, et les fichiers
/// gardés tiennent dans la dernière borne.
fn parallel_copy_stays_within(then: impl FnOnce(u64) -> u64) {
    let mut spec = HlsSpec::new("ts_ref", 1, 4);
    spec.variants[0].bandwidth = 1_000;
    let fx = HlsFixture::build(&spec);
    let server = TestServer::start(fx.dir().to_owned());
    let segments: Vec<String> = (0..4).map(|k| format!("/{}", fx.segment(0, k))).collect();
    for s in &segments {
        server.fault(s, Fault::OnWhole(Box::new(Fault::Hold)));
    }
    let ws = workspace();
    let t = engine(&ws, None);
    let sizes = fx.segment_sizes(0);
    let total: u64 = sizes.iter().sum();
    let start = total * 3 / 4;
    // 64 Kio : blocs comptés pour les fichiers et les dossiers.
    assert!(sizes.iter().all(|n| n + (64 << 10) < start), "{sizes:?}");
    assert_eq!(ws.usage().unwrap().instance_bytes, 0);
    ws.set_max_bytes(Some(start));
    let id = t
        .download_start(hls_request(
            server.url(fx.master()).as_str(),
            DownloadDest::Workspace,
            HlsCopyChoice::default(),
        ))
        .unwrap();
    for s in &segments {
        wait_get(&server, s);
    }
    let bound = then(total);
    ws.set_max_bytes(Some(bound));
    for s in &segments {
        server.clear_faults(s);
    }
    let (states, info) = wait_download(&t.rx, id);
    assert_eq!(
        states,
        [DownloadState::Running, DownloadState::Failed],
        "{info:?}"
    );
    assert_eq!(error_id(&info), "download-no-space");
    let dir = only_folder(&ws.dir().join("downloads"));
    no_part(&dir);
    let kept = ws.usage().unwrap().instance_bytes;
    assert!(kept <= bound, "{kept} > {bound} : {:?}", names(&dir));
}

/// Des segments reçus ensemble, chacun sous la borne, ne la dépassent pas à eux tous.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn hls_copy_parallel_segments_share_the_workspace_budget() {
    parallel_copy_stays_within(|total| total * 3 / 4);
}

/// Une borne abaissée pendant la copie, près de sa fin de permission (plafond de départ si petit
/// que chaque bloc redemande de la place), vaut dès le bloc suivant. Une grosse copie la voit au
/// pas suivant : `big_copy_sees_a_lowered_budget_within_one_step`.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn hls_copy_obeys_a_budget_lowered_while_it_runs() {
    parallel_copy_stays_within(|total| total / 10);
}

/// Serveur d'une playlist média seule (`/media.m3u8`) de `count` segments de `len` octets
/// (`/s0.ts`…), d'une demi-seconde chacun, et de `/other.ts` (`other` octets) ; `bandwidth` :
/// aussi un maître `/master.m3u8` qui la déclare à ce débit.
struct Flat {
    _dir: tempfile::TempDir,
    server: TestServer,
    segments: Vec<String>,
}

impl Flat {
    fn new(count: usize, len: usize, other: usize, bandwidth: Option<u64>) -> Flat {
        let dir = tempfile::tempdir().unwrap();
        let mut text = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:1\n");
        let mut segments = Vec::new();
        for k in 0..count {
            std::fs::write(dir.path().join(format!("s{k}.ts")), vec![0x47u8; len]).unwrap();
            segments.push(format!("/s{k}.ts"));
            text += "#EXTINF:0.500,\n";
            text += segments[k].trim_start_matches('/');
            text.push('\n');
        }
        text.push_str("#EXT-X-ENDLIST\n");
        std::fs::write(dir.path().join("media.m3u8"), &text).unwrap();
        std::fs::write(dir.path().join("other.ts"), pattern(other)).unwrap();
        if let Some(b) = bandwidth {
            std::fs::write(
                dir.path().join("master.m3u8"),
                format!("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH={b}\nmedia.m3u8\n"),
            )
            .unwrap();
        }
        let server = TestServer::start(dir.path().to_path_buf());
        Flat {
            _dir: dir,
            server,
            segments,
        }
    }

    /// Place dont une copie de `/media.m3u8` a besoin, comme elle la compte (corps, et un bloc par
    /// fichier et dossier) : mesurée sur une copie du même plan.
    fn copy_bytes(&self) -> u64 {
        /// Accorde tout juste ce qui est écrit : redemandée à chaque écriture.
        struct Peak(AtomicU64);
        impl CopyBudget for Peak {
            fn allow(&self, written: u64, _: u64) -> u64 {
                self.0.fetch_max(written, Ordering::SeqCst);
                written
            }
            fn ceiling(&self) -> u64 {
                u64::MAX
            }
        }
        let client = HttpClient::new(HttpConfig::default()).unwrap();
        let url = self.server.url("/media.m3u8");
        let (all, no) = (CopyChoice::default(), AtomicBool::new(false));
        let plan = plan_hls(&client, &url, &all, Names::new(), true, &no).unwrap();
        let dest = tempfile::tempdir().unwrap();
        let new = CopyTarget::New(CopyName::new(&url, &CopyDate::parse("2026-12-30").unwrap()));
        let peak = Peak(AtomicU64::new(0));
        // Une connexion : la place la plus grande est celle de la fin.
        run_copy(&client, &plan, dest.path(), &new, 1, &peak, &no, &|_| {}).unwrap();
        peak.0.into_inner()
    }

    /// Retient les `GET` entiers de `path` jusqu'à [`Flat::release`].
    fn hold(&self, path: &str) {
        let hold = Fault::OnWhole(Box::new(Fault::Hold));
        self.server.fault(path, hold);
    }

    fn release(&self, path: &str) {
        self.server.clear_faults(path);
    }

    fn hold_segments(&self) {
        self.segments.iter().for_each(|s| self.hold(s));
    }

    fn release_segments(&self) {
        self.segments.iter().for_each(|s| self.release(s));
    }

    /// Lance la copie HLS de `path` dans l'espace de travail.
    fn copy(&self, t: &TestEngine, path: &str) -> DownloadId {
        t.download_start(hls_request(
            self.server.url(path).as_str(),
            DownloadDest::Workspace,
            HlsCopyChoice::default(),
        ))
        .unwrap()
    }

    /// Lance le téléchargement de `/other.ts` dans l'espace de travail.
    fn other(&self, t: &TestEngine) -> DownloadId {
        t.download_start(request(
            self.server.url("/other.ts").as_str(),
            DownloadDest::Workspace,
        ))
        .unwrap()
    }
}

/// Relecture I1 : une copie qui dépasse ce qu'elle avait réservé (aucun débit déclaré) ne prend
/// jamais la place promise à un téléchargement lancé après elle : elle s'arrête, l'autre finit.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn copy_never_takes_the_room_promised_to_another_download() {
    let fx = Flat::new(20, 1 << 20, 7 << 20, None);
    fx.hold_segments();
    fx.hold("/other.ts");
    let ws = workspace();
    let t = engine(&ws, None);
    let max = 24 << 20;
    ws.set_max_bytes(Some(max));
    let copy = fx.copy(&t, "/media.m3u8");
    wait_get(&fx.server, "/s0.ts");
    let other = fx.other(&t);
    wait_get(&fx.server, "/other.ts");
    fx.release_segments();
    let (_, info) = wait_download(&t.rx, copy);
    fx.release("/other.ts");
    let (_, oinfo) = wait_download(&t.rx, other);
    let now = ws.usage().unwrap().instance_bytes;
    assert!(now <= max, "{now} > {max} ({info:?}, {oinfo:?})");
    assert_eq!(info.state, DownloadState::Failed, "{info:?}");
    assert_eq!(error_id(&info), "download-no-space");
    assert_eq!(oinfo.state, DownloadState::Done, "{oinfo:?}");
}

/// Relecture I2 : une copie estimée à 64 Mio garde cette place réservée, mais redemande de la
/// place tous les 16 Mio : une borne abaissée à 24 Mio en cours de copie est tenue.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn big_copy_sees_a_lowered_budget_within_one_step() {
    // 16 segments de 0,5 s à 64 Mib/s : 64 Mio, estimés et réels.
    let fx = Flat::new(16, 4 << 20, 0, Some(64 << 20));
    fx.hold_segments();
    let ws = workspace();
    let t = engine(&ws, None);
    ws.set_max_bytes(Some(100 << 20));
    let copy = fx.copy(&t, "/master.m3u8");
    wait_get(&fx.server, "/s0.ts");
    assert_eq!(t.download_info(copy).unwrap().total, Some(64 << 20));
    let max = 24 << 20;
    ws.set_max_bytes(Some(max));
    fx.release_segments();
    let (_, info) = wait_download(&t.rx, copy);
    let now = ws.usage().unwrap().instance_bytes;
    assert!(now <= max, "{now} > {max} ({info:?})");
    assert_eq!(info.state, DownloadState::Failed, "{info:?}");
    assert_eq!(error_id(&info), "download-no-space");
}

/// Relecture I2 : la place estimée reste réservée en entier pendant que la copie écrit par pas de
/// 16 Mio : un téléchargement qui n'y tient pas est refusé.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn big_copy_keeps_its_whole_estimate_reserved() {
    let fx = Flat::new(16, 4 << 20, 8 << 20, Some(64 << 20));
    // Le dernier segment retenu : le reste (60 Mio) est écrit, par pas.
    fx.hold("/s15.ts");
    let ws = workspace();
    let t = engine(&ws, None);
    ws.set_max_bytes(Some(70 << 20));
    let copy = fx.copy(&t, "/master.m3u8");
    wait_get(&fx.server, "/s15.ts");
    let (_, oinfo) = wait_download(&t.rx, fx.other(&t));
    assert_eq!(oinfo.state, DownloadState::Failed, "{oinfo:?}");
    assert_eq!(error_id(&oinfo), "download-no-space");
    fx.release("/s15.ts");
    let (_, info) = wait_download(&t.rx, copy);
    assert_eq!(info.state, DownloadState::Done, "{info:?}");
}

/// Une copie qui remplit exactement la borne réussit à chaque fois, ses fichiers étant validés
/// (lien dur, puis `.part` retiré) pendant que d'autres fils mesurent la place.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn copy_that_fills_the_budget_exactly_succeeds() {
    let fx = Flat::new(12, 1 << 20, 0, None);
    let needed = fx.copy_bytes();
    for round in 0..15 {
        let ws = workspace();
        let t = engine(&ws, None);
        ws.set_max_bytes(Some(needed));
        let (_, info) = wait_download(&t.rx, fx.copy(&t, "/media.m3u8"));
        assert_eq!(info.state, DownloadState::Done, "tour {round} : {info:?}");
    }
}

/// Un octet de moins que la place d'une copie ne suffit pas.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn copy_is_refused_one_byte_short() {
    let fx = Flat::new(12, 1 << 20, 0, None);
    let ws = workspace();
    let t = engine(&ws, None);
    ws.set_max_bytes(Some(fx.copy_bytes() - 1));
    let (_, info) = wait_download(&t.rx, fx.copy(&t, "/media.m3u8"));
    assert_eq!(info.state, DownloadState::Failed, "{info:?}");
    assert_eq!(error_id(&info), "download-no-space");
}

/// Un téléchargement voisin qui écrit en même temps ne fait jamais arrêter à tort une copie : il
/// y a exactement la place des deux, ils finissent tous deux, à chaque fois.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn copy_and_neighbour_that_both_fit_both_succeed() {
    let other = 12 << 20;
    let fx = Flat::new(12, 1 << 20, other, None);
    let needed = fx.copy_bytes();
    for round in 0..15 {
        fx.hold_segments();
        fx.hold("/other.ts");
        let ws = workspace();
        let t = engine(&ws, None);
        ws.set_max_bytes(Some(needed + other as u64));
        // Le voisin d'abord : sa longueur est réservée, la copie a le reste.
        let seen = fx.server.requests().len();
        let neighbour = fx.other(&t);
        wait_get_after(&fx.server, "/other.ts", seen);
        let copy = fx.copy(&t, "/media.m3u8");
        wait_get_after(&fx.server, "/s0.ts", seen);
        fx.release("/other.ts");
        fx.release_segments();
        let (mut info, mut oinfo) = (None, None);
        while info.is_none() || oinfo.is_none() {
            let i = wait_any_end(&t.rx);
            if i.id == copy {
                info = Some(i);
            } else if i.id == neighbour {
                oinfo = Some(i);
            }
        }
        let (info, oinfo) = (info.unwrap(), oinfo.unwrap());
        assert_eq!(info.state, DownloadState::Done, "tour {round} : {info:?}");
        assert_eq!(oinfo.state, DownloadState::Done, "tour {round} : {oinfo:?}");
    }
}

/// Revue S13 : une ligne `///<chemin absolu>` (rejetée par la résolution `http`, mais résolue vers
/// un fichier local depuis un emplacement `file://`) ne fait jamais lire, à
/// l'ouverture de la copie, un fichier hors de la copie : le fichier témoin n'apparaît dans
/// aucune ligne de segment.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn hls_copy_never_reads_outside_files() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 3));
    let outside = tempfile::tempdir().unwrap();
    let sentinel = outside.path().join("sentinel.ts");
    std::fs::copy(fx.dir().join(fx.segment(0, 1)), &sentinel).unwrap();
    let sentinel_len = std::fs::metadata(&sentinel).unwrap().len();
    let media = fx.dir().join(fx.media(0));
    let text = std::fs::read_to_string(&media).unwrap().replacen(
        "seg1.ts\n",
        &format!("//{}\n", sentinel.display()),
        1,
    );
    assert!(text.contains("sentinel"), "{text}");
    std::fs::write(&media, &text).unwrap();
    let server = TestServer::start(fx.dir().to_owned());
    let ws = workspace();
    let t = engine(&ws, None);
    let id = t
        .download_start(hls_request(
            server.url(&fx.media(0)).as_str(),
            DownloadDest::Workspace,
            HlsCopyChoice::default(),
        ))
        .unwrap();
    let (states, info) = wait_download(&t.rx, id);
    assert_eq!(
        states,
        [DownloadState::Running, DownloadState::Done],
        "{info:?}"
    );
    let detail = info.missing_detail.clone().unwrap_or_default();
    assert!(
        detail
            .iter()
            .any(|m| matches!(m.cause, MissingCause::Refused)),
        "{detail:?}"
    );
    let path = PathBuf::from(info.path.clone().expect("manifeste local"));
    let local = std::fs::read_to_string(&path).unwrap();
    assert!(!local.contains("sentinel"), "{local}");
    t.open(&path, None);
    let session = common::wait_state(&t.rx, SessionState::Ready, WAIT).expect("session prête");
    let page = match t.segments(session, 0, 100).expect("segments") {
        Reply::Ready { value, .. } => value,
        Reply::Deferred { session, job } => {
            let deadline = Instant::now() + WAIT;
            loop {
                match t.job_result(session, job) {
                    Ok(a) => break JobResult::into_segments(a.value).expect("page"),
                    Err(ApiError::NotReady { .. }) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(e) => panic!("{e:?}"),
                }
            }
        }
    };
    // Comme en ligne : la ligne illisible n'est pas un segment.
    assert_eq!(page.total, 2, "{:?}", page.rows);
    for r in &page.rows {
        assert!(!r.uri.contains("sentinel"), "{r:?}");
        assert_ne!(r.size, Some(sentinel_len), "{r:?}");
    }
}

/// Une copie s'ouvre par le manifeste reçu : sa vue montre ce texte, adresses du serveur comprises, et
/// aucun « original » à part. L'original et la réécriture sont dans la copie.
#[ma_trace::covers("NET.DL.02", "COPY.OPEN.01")]
#[test]
fn local_copy_manifest_text_is_the_received_one() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 2));
    let server = TestServer::start(fx.dir().to_owned());
    let master = fx.dir().join(fx.master());
    let absolute = server.url(&fx.media(0)).to_string();
    let received = std::fs::read_to_string(&master)
        .unwrap()
        .replacen(&fx.media(0), &absolute, 1);
    assert!(received.contains(&absolute), "{received}");
    std::fs::write(&master, &received).unwrap();
    let ws = workspace();
    let t = engine(&ws, None);
    let url = server.url(fx.master()).to_string();
    let r = hls_request(&url, DownloadDest::Workspace, HlsCopyChoice::default());
    let (_, info) = wait_download(&t.rx, t.download_start(r).unwrap());
    assert_eq!(info.state, DownloadState::Done, "{info:?}");
    let path = PathBuf::from(info.path.clone().expect("manifeste local"));
    let kept = path.with_file_name("origine").join("master.m3u8");
    assert_eq!(std::fs::read_to_string(kept).unwrap(), received);
    let written = std::fs::read_to_string(&path).unwrap();
    assert!(written.contains("\nv1/index.m3u8"), "{written}");
    t.open(&path, None);
    let session = common::wait_state(&t.rx, SessionState::Ready, WAIT).expect("session prête");
    let text = |playlist| match t.manifest_text(session, playlist, false).unwrap() {
        Reply::Ready { value, .. } => value,
        Reply::Deferred { .. } => panic!("manifest_text différé"),
    };
    let shown = text(ManifestRef::Master);
    let lines: Vec<&str> = shown.lines.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(lines, received.lines().collect::<Vec<_>>());
    for playlist in [ManifestRef::Master, ManifestRef::Variant { variant: 0 }] {
        assert_eq!(text(playlist).has_original, Some(false));
        let field = RequestField::Playlist;
        assert_eq!(
            t.manifest_text(session, playlist, true),
            Err(ApiError::InvalidRequest { field })
        );
    }
}

/// Revue finale I-3 : un téléchargement sans longueur réserve sa place et la fait grandir sous le
/// verrou commun : un second téléchargement simultané ne compte pas la même place ; la borne de
/// l'espace de travail tient pour les deux ensemble (`WORK.MAX.01`). Rien n'est mis en file.
#[ma_trace::covers("NET.DL.01")]
#[test]
fn concurrent_unannounced_downloads_keep_the_workspace_bound() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.ts"), pattern(FIVE_MIB)).unwrap();
    std::fs::write(dir.path().join("b.ts"), pattern(FIVE_MIB)).unwrap();
    let server = TestServer::start(dir.path().to_path_buf());
    server.fault("/a.ts", Fault::NoLength);
    server.fault("/a.ts", Fault::OnGet(Box::new(Fault::Hold)));
    server.fault("/b.ts", Fault::NoLength);
    let ws = workspace();
    let t = engine(&ws, None);
    let used = ws.usage().map_or(0, |u| u.instance_bytes);
    ws.set_max_bytes(Some(used + (8 << 20)));
    // A (sans longueur) réserve un pas de place, borné par l'espace, puis attend son corps.
    let a = t
        .download_start(request(
            server.url("/a.ts").as_str(),
            DownloadDest::Workspace,
        ))
        .unwrap();
    wait_get(&server, "/a.ts");
    // B (sans longueur) : plus de place hors de la réservation de A, refusé.
    let b = t
        .download_start(request(
            server.url("/b.ts").as_str(),
            DownloadDest::Workspace,
        ))
        .unwrap();
    let (_, info) = wait_download(&t.rx, b);
    assert_eq!(info.state, DownloadState::Failed, "{info:?}");
    assert_eq!(error_id(&info), "download-no-space");
    // A finit dans la borne.
    server.clear_faults("/a.ts");
    let (_, info) = wait_download(&t.rx, a);
    assert_eq!(info.state, DownloadState::Done, "{info:?}");
    let max = ws.max_bytes().unwrap();
    assert!(ws.usage().unwrap().instance_bytes <= max);
    // A fini (5 Mio écrits) : il reste 3 Mio ; B (5 Mio, sans longueur) s'arrête à la borne,
    // sans la dépasser.
    let b = t
        .download_start(request(
            server.url("/b.ts").as_str(),
            DownloadDest::Workspace,
        ))
        .unwrap();
    let (_, info) = wait_download(&t.rx, b);
    assert_eq!(info.state, DownloadState::Failed, "{info:?}");
    assert_eq!(error_id(&info), "download-no-space");
    assert!(ws.usage().unwrap().instance_bytes <= max);
}

/// Revue finale I-3 : une copie HLS (playlist média, estimation nulle) réserve sa place, qui
/// grandit au fil des écritures ; un téléchargement simultané ne compte pas cette place.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn hls_copy_reserves_its_room_against_concurrent_downloads() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 3));
    std::fs::write(fx.dir().join("one.ts"), pattern(1 << 20)).unwrap();
    let server = TestServer::start(fx.dir().to_owned());
    let first = format!("/{}", fx.segment(0, 0));
    server.fault(&first, Fault::OnWhole(Box::new(Fault::Hold)));
    let ws = workspace();
    let t = engine(&ws, None);
    let used = ws.usage().map_or(0, |u| u.instance_bytes);
    ws.set_max_bytes(Some(used + (8 << 20)));
    let id = t
        .download_start(hls_request(
            server.url(fx.master()).as_str(),
            DownloadDest::Workspace,
            HlsCopyChoice::default(),
        ))
        .unwrap();
    wait_get(&server, &first);
    let one = t
        .download_start(request(
            server.url("/one.ts").as_str(),
            DownloadDest::Workspace,
        ))
        .unwrap();
    let (_, info) = wait_download(&t.rx, one);
    assert_eq!(info.state, DownloadState::Failed, "{info:?}");
    assert_eq!(error_id(&info), "download-no-space");
    server.clear_faults(&first);
    let (_, info) = wait_download(&t.rx, id);
    assert_eq!(info.state, DownloadState::Done, "{info:?}");
    // Copie finie, réservation rendue : le téléchargement passe.
    let one = t
        .download_start(request(
            server.url("/one.ts").as_str(),
            DownloadDest::Workspace,
        ))
        .unwrap();
    let (_, info) = wait_download(&t.rx, one);
    assert_eq!(info.state, DownloadState::Done, "{info:?}");
}

/// Revue de sécurité S18 : la réservation d'une copie HLS suit la place que la copie occupe
/// réellement (son budget), jamais la progression affichée, qui compte aussi les fichiers déjà
/// présents (reprise). Reprise d'une copie dont un gros fichier est déjà là, téléchargement
/// simultané : la borne de l'espace de travail tient.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn resumed_copy_reserves_what_it_writes_not_what_it_skips() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.ts"), vec![0x47u8; 3 << 20]).unwrap();
    std::fs::write(dir.path().join("b.ts"), vec![0x47u8; 2 << 20]).unwrap();
    std::fs::write(dir.path().join("other.ts"), pattern(5 << 19)).unwrap();
    std::fs::write(
        dir.path().join("media.m3u8"),
        "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2.000,\na.ts\n#EXTINF:2.000,\nb.ts\n#EXT-X-ENDLIST\n",
    )
    .unwrap();
    let server = TestServer::start(dir.path().to_path_buf());
    let ws = workspace();
    let t = engine(&ws, None);
    let url = server.url("/media.m3u8").to_string();
    // 1re copie : b absent (404), a copié.
    server.fault("/b.ts", Fault::NotFound);
    let id = t
        .download_start(hls_request(
            &url,
            DownloadDest::Workspace,
            HlsCopyChoice::default(),
        ))
        .unwrap();
    let (_, info) = wait_download(&t.rx, id);
    assert_eq!(info.state, DownloadState::Done, "{info:?}");
    server.clear_faults("/b.ts");
    // Reprise : a sauté (3 Mio de progression), b retenu ; 4 Mio de place.
    server.fault("/b.ts", Fault::OnGet(Box::new(Fault::Hold)));
    let used = ws.usage().unwrap().instance_bytes;
    ws.set_max_bytes(Some(used + (4 << 20)));
    let id = t
        .download_start(hls_request(
            &url,
            DownloadDest::Workspace,
            HlsCopyChoice::default(),
        ))
        .unwrap();
    wait_get(&server, "/b.ts");
    // 2,5 Mio annoncés : la place de la copie (4 Mio, presque rien encore écrit) est réservée.
    let other = t
        .download_start(request(
            server.url("/other.ts").as_str(),
            DownloadDest::Workspace,
        ))
        .unwrap();
    let (_, oinfo) = wait_download(&t.rx, other);
    server.clear_faults("/b.ts");
    let (_, info) = wait_download(&t.rx, id);
    let max = ws.max_bytes().unwrap();
    let now = ws.usage().unwrap().instance_bytes;
    assert!(now <= max, "{now} > {max} ({oinfo:?}, {info:?})");
    assert_eq!(oinfo.state, DownloadState::Failed, "{oinfo:?}");
    assert_eq!(info.state, DownloadState::Done, "{info:?}");
}

/// Relecture z1-I2 : le bilan d'une copie relancée compte les fichiers remplacés et ceux gardés
/// sans vérification.
#[ma_trace::covers("NET.DL.02")]
#[test]
fn relaunched_copy_reports_replaced_and_unverified_files() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 3));
    let server = TestServer::start(fx.dir().to_owned());
    let ws = workspace();
    let t = engine(&ws, None);
    let copy = || {
        let r = hls_request(
            server.url(fx.master()).as_str(),
            DownloadDest::Workspace,
            HlsCopyChoice::default(),
        );
        let info = wait_download(&t.rx, t.download_start(r).unwrap()).1;
        assert_eq!(info.state, DownloadState::Done, "{info:?}");
        (info.replaced, info.unverified)
    };
    assert_eq!(copy(), (Some(0), Some(0)));
    let seg = fx.dir().join(fx.segment(0, 0));
    let bytes = std::fs::read(&seg).unwrap();
    std::fs::write(&seg, &bytes[188..]).unwrap();
    server.fault(&fx.segment(0, 2), Fault::NoHead);
    assert_eq!(copy(), (Some(1), Some(1)));
}

/// Une copie relancée est reprise dans son dossier ; un segment abîmé y est reçu de nouveau et compté ;
/// un fichier que la copie n'a pas écrit y reste, dit à la place d'un segment.
#[ma_trace::covers("NET.DL.02", "COPY.SAFE.01", "COPY.RESUME.01")]
#[test]
fn a_relaunched_copy_keeps_a_file_it_did_not_write() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 3));
    let server = TestServer::start(fx.dir().to_owned());
    let ws = workspace();
    let t = engine(&ws, None);
    let copy = || {
        let r = hls_request(
            server.url(fx.master()).as_str(),
            DownloadDest::Workspace,
            HlsCopyChoice::default(),
        );
        let info = wait_download(&t.rx, t.download_start(r).unwrap()).1;
        assert_eq!(info.state, DownloadState::Done, "{info:?}");
        assert_eq!((info.replaced, info.unverified), (Some(0), Some(0)));
        let path = PathBuf::from(info.path.as_ref().unwrap());
        let folder = copy_folder(&ws.dir().join("downloads"), &server, &path);
        let causes = info.missing_detail.unwrap().into_iter();
        let causes: Vec<_> = causes.map(|m| m.cause).collect();
        (folder, causes, info.repaired.unwrap())
    };
    server.fault(&fx.segment(0, 0), Fault::NotFound);
    let (first, causes, _) = copy();
    assert!(
        matches!(&causes[..], [MissingCause::Unreachable { net }] if net.status == Some(404)),
        "{causes:?}"
    );
    server.clear_faults(&fx.segment(0, 0));
    let seg = first.join("v1/seg-00001.ts");
    std::fs::write(&seg, b"temoin").unwrap();
    let damaged = first.join("v1/seg-00002.ts");
    let whole = std::fs::read(&damaged).unwrap();
    std::fs::write(&damaged, &whole[..100]).unwrap();
    let (second, causes, repaired) = copy();
    assert_eq!((&first, repaired), (&second, 1));
    assert_eq!(std::fs::read(&damaged).unwrap(), whole);
    assert_eq!(std::fs::read(&seg).unwrap(), b"temoin");
    let path = seg.to_str().unwrap().to_owned();
    assert_eq!(causes, [MissingCause::Occupied { path }]);
}

/// Dans le dossier Téléchargements aussi, un segment de la copie dont la taille a changé est remplacé ;
/// les fichiers de l'utilisateur, non.
#[ma_trace::covers("NET.DL.02", "COPY.RESUME.01")]
#[test]
fn changed_size_is_replaced_in_downloads() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 2));
    let server = TestServer::start(fx.dir().to_owned());
    let ws = workspace();
    let downloads = tempfile::tempdir().unwrap();
    let t = engine(&ws, Some(downloads.path().to_owned()));
    let copy = || {
        let r = hls_request(
            server.url(fx.master()).as_str(),
            DownloadDest::Downloads,
            HlsCopyChoice::default(),
        );
        let info = wait_download(&t.rx, t.download_start(r).unwrap()).1;
        assert_eq!(info.state, DownloadState::Done, "{info:?}");
        let path = PathBuf::from(info.path.as_ref().unwrap());
        (copy_folder(downloads.path(), &server, &path), info.replaced)
    };
    let (first, _) = copy();
    std::fs::write(first.join("notes.txt"), b"temoin").unwrap();
    let source = fx.dir().join(fx.segment(0, 1));
    let bytes = std::fs::read(&source).unwrap();
    std::fs::write(&source, &bytes[188..]).unwrap();
    assert_eq!(copy(), (first.clone(), Some(1)));
    let now = std::fs::read(first.join("v1/seg-00002.ts")).unwrap();
    assert_eq!(now, &bytes[188..]);
    assert_eq!(std::fs::read(first.join("notes.txt")).unwrap(), b"temoin");
}

/// Relecture du lot 1 (I1, m1) : dans le dossier Téléchargements, rien n'est remplacé : un dossier ou
/// un fichier au nom de la copie lui en fait prendre un autre.
#[ma_trace::covers("NET.DL.02", "COPY.SAFE.01")]
#[test]
fn copy_to_downloads_never_replaces_a_file() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 2));
    let server = TestServer::start(fx.dir().to_owned());
    let ws = workspace();
    let downloads = tempfile::tempdir().unwrap();
    let t = engine(&ws, Some(downloads.path().to_owned()));
    let copy = || {
        let r = hls_request(
            server.url(fx.master()).as_str(),
            DownloadDest::Downloads,
            HlsCopyChoice::default(),
        );
        let info = wait_download(&t.rx, t.download_start(r).unwrap()).1;
        assert_eq!(info.state, DownloadState::Done, "{info:?}");
        copy_folder(downloads.path(), &server, Path::new(&info.path.unwrap()))
    };
    let first = copy();
    std::fs::remove_dir_all(&first).unwrap();
    std::fs::create_dir(&first).unwrap();
    std::fs::write(first.join("master.m3u8"), b"temoin").unwrap();
    let second = copy();
    assert_ne!(first, second);
    assert_eq!(names(&first), ["master.m3u8"]);
    std::fs::remove_dir_all(&second).unwrap();
    std::fs::write(&second, b"temoin").unwrap();
    let third = copy();
    assert!(third != first && third != second);
    assert_eq!(std::fs::read(&second).unwrap(), b"temoin");
    let kept = std::fs::read(first.join("master.m3u8")).unwrap();
    assert_eq!(kept, b"temoin");
}

/// Copie lancée au nom de dossier annoncé, et son état final.
fn started_in(t: &TestEngine, r: DownloadRequest, folder: &CopyFolder) -> DownloadInfo {
    let r = DownloadRequest {
        folder: Some(folder.name.clone()),
        ..r
    };
    let info = wait_download(&t.rx, t.download_start(r).unwrap()).1;
    assert_eq!(info.state, DownloadState::Done, "{info:?}");
    info
}

/// Dossier annoncé pour la copie HLS de `url`, toutes les variantes.
fn announced(t: &TestEngine, url: &str, dest: DownloadDest, date: Option<&str>) -> CopyFolder {
    let all = HlsCopyChoice::default();
    let view = t.download_plan(url.to_owned(), all, dest, date.map(str::to_owned));
    view.expect("plan").folder.expect("dossier annoncé")
}

/// Le dossier annoncé par le plan est celui de la copie, dit dès qu'il existe, dans les deux
/// destinations, HLS comme DASH ; un plan n'écrit rien.
#[ma_trace::covers("COPY.PATH.01", "NET.DL.02", "NET.DL.03")]
#[test]
fn plan_announces_the_folder_that_is_written() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 2));
    let hls = TestServer::start(fx.dir().to_owned());
    let (_fx, dash) = dash_server("dash_template_number", &[]);
    let (hls_url, mpd) = (hls.url(fx.master()), dash.url("/manifest.mpd"));
    let ws = workspace();
    let downloads = tempfile::tempdir().unwrap();
    let t = engine(&ws, Some(downloads.path().to_owned()));
    let day = Some("2026-12-30");
    for (to, dir) in [
        (DownloadDest::Workspace, ws.dir().join("downloads")),
        (DownloadDest::Downloads, downloads.path().to_owned()),
    ] {
        let told = announced(&t, hls_url.as_str(), to, day);
        let view = t.download_plan_dash(mpd.to_string(), dash_all(), to, day.map(str::to_owned));
        let told_dash = view.unwrap().folder.expect("dossier annoncé");
        assert_eq!(names(&dir), Vec::<String>::new());
        let all = HlsCopyChoice::default();
        for (r, told, server) in [
            (hls_request(hls_url.as_str(), to, all), told, &hls),
            (dash_request(mpd.as_str(), to), told_dash, &dash),
        ] {
            let name = format!("127.0.0.1-{}-2026-12-30", server.port());
            let path = dir.canonicalize().unwrap().join(&name);
            let want = CopyFolder {
                path: path.to_str().unwrap().to_owned(),
                name,
                resumed: false,
                risks: Vec::new(),
            };
            assert_eq!(told, want);
            let info = started_in(&t, r, &told);
            assert_eq!(info.folder, Some(told.path));
            assert_eq!(Path::new(&info.path.unwrap()).parent(), Some(&*path));
            assert_eq!((info.foreign, info.foreign_more), (Some(vec![]), Some(0)));
        }
    }
}

/// Une copie déjà là est annoncée reprise, dans son dossier, même renommé ; un direct DASH, jamais.
#[ma_trace::covers("COPY.PATH.01", "COPY.RESUME.01")]
#[test]
fn plan_says_resumed() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 2));
    let server = TestServer::start(fx.dir().to_owned());
    let url = server.url(fx.master()).to_string();
    let ws = workspace();
    let t = engine(&ws, None);
    let to = DownloadDest::Workspace;
    let first = announced(&t, &url, to, Some("2026-12-29"));
    let r = hls_request(&url, to, HlsCopyChoice::default());
    started_in(&t, r.clone(), &first);
    // Un autre jour : la même copie.
    let again = announced(&t, &url, to, Some("2026-12-30"));
    let resumed = CopyFolder {
        resumed: true,
        ..first.clone()
    };
    assert_eq!(again, resumed);
    let info = started_in(&t, r.clone(), &again);
    assert_eq!(info.folder.as_deref(), Some(&*first.path));
    // Renommé par l'utilisateur hors de l'alphabet : le nom rendu reste accepté, et sert de repli.
    let renamed = Path::new(&first.path).with_file_name("Mes films");
    std::fs::rename(&first.path, &renamed).unwrap();
    let told = announced(&t, &url, to, Some("2026-12-30"));
    assert_eq!(
        (&*told.path, told.resumed),
        (renamed.to_str().unwrap(), true)
    );
    assert_eq!(told.name, format!("127.0.0.1-{}-2026-12-30", server.port()));
    let info = started_in(&t, r, &told);
    assert_eq!(info.folder.as_deref(), renamed.to_str());

    let (_fx, server) = dash_server("dash_dynamic", &[]);
    let mpd = server.url("/manifest.mpd").to_string();
    let plan = || {
        let day = Some("2026-12-30".to_owned());
        let view = t.download_plan_dash(mpd.clone(), dash_all(), to, day);
        view.unwrap().folder.unwrap()
    };
    let one = plan();
    started_in(&t, dash_request(&mpd, to), &one);
    let two = plan();
    assert!(!two.resumed);
    assert_eq!(two.name, format!("{}-2", one.name));
}

/// Une playlist d'une copie déjà là ne se lit plus : la fenêtre s'ouvre quand même sur la liste (choix vide),
/// et le choix qui en a besoin dit quelle copie la demande, et pourquoi.
#[ma_trace::covers("COPY.RESUME.01", "NET.DL.02")]
#[test]
fn a_lost_playlist_does_not_hide_the_list() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 2, 1));
    let server = TestServer::start(fx.dir().to_owned());
    let url = server.url(fx.master()).to_string();
    let ws = workspace();
    let t = engine(&ws, None);
    let to = DownloadDest::Workspace;
    let choice = |v: &[u32]| HlsCopyChoice {
        variants: Some(v.to_vec()),
        audio: false,
        iframe: false,
    };
    let plan = |v: &[u32]| t.download_plan(url.clone(), choice(v), to, None);
    let first = plan(&[0]).unwrap().folder.unwrap();
    started_in(&t, hls_request(&url, to, choice(&[0])), &first);
    let playlist = fx.media(0);
    server.fault(&playlist, Fault::Status(503));
    let from = server.requests().len();
    let view = plan(&[]).expect("liste");
    assert_eq!(view.variants.len(), 2);
    let told = view.folder.expect("dossier annoncé");
    assert_eq!((&told.path, told.resumed), (&first.path, true));
    // Les manifestes ne sont lus qu'une fois.
    let asked = server.requests().split_off(from);
    let master = |r: &&(String, String, Option<_>)| r.0 == "GET" && r.1.ends_with(fx.master());
    assert_eq!(asked.iter().filter(master).count(), 1);
    let e = plan(&[1]).unwrap_err();
    assert_eq!(text_param(&e, "path"), first.path);
    assert_eq!(text_param(&e, "url"), server.url(&playlist).to_string());
    assert_eq!(text_param(&e, "cause"), "status");
}

/// Nom annoncé pris avant le lancement : le suivant libre, et le bilan dit le vrai dossier.
#[ma_trace::covers("COPY.PATH.01", "COPY.SAFE.01")]
#[test]
fn folder_taken_meanwhile_is_told() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 1));
    let server = TestServer::start(fx.dir().to_owned());
    let url = server.url(fx.master()).to_string();
    let ws = workspace();
    let t = engine(&ws, None);
    let to = DownloadDest::Workspace;
    let base = announced(&t, &url, to, Some("2026-12-30"));
    std::fs::create_dir(&base.path).unwrap();
    let second = announced(&t, &url, to, Some("2026-12-30"));
    assert_eq!(second.path, format!("{}-2", base.path));
    std::fs::write(&second.path, b"temoin").unwrap();
    let r = hls_request(&url, to, HlsCopyChoice::default());
    let info = started_in(&t, r, &second);
    assert_eq!(info.folder, Some(format!("{}-3", base.path)));
    assert_eq!(std::fs::read(&second.path).unwrap(), b"temoin");
}

/// Le dossier est dit pendant la copie ; une copie arrêtée ne garde que celui qui existe.
#[ma_trace::covers("COPY.PATH.01")]
#[test]
fn folder_is_told_while_it_exists() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 2));
    let server = TestServer::start(fx.dir().to_owned());
    let url = server.url(fx.master()).to_string();
    let segment = format!("/{}", fx.segment(0, 0));
    server.fault(&segment, Fault::OnWhole(Box::new(Fault::Hold)));
    let ws = workspace();
    let t = engine(&ws, None);
    let r = hls_request(&url, DownloadDest::Workspace, HlsCopyChoice::default());
    let id = t.download_start(r.clone()).unwrap();
    wait_get(&server, &segment);
    let running = t.download_info(id).unwrap();
    let folder = only_folder(&ws.dir().join("downloads").canonicalize().unwrap());
    assert_eq!(running.state, DownloadState::Running);
    assert_eq!(running.folder.as_deref(), folder.to_str());
    t.download_cancel(id).unwrap();
    let info = wait_download(&t.rx, id).1;
    assert_eq!(info.state, DownloadState::Cancelled);
    assert_eq!(info.folder, running.folder);
    assert_eq!(info.foreign, None);
    // Refusée avant d'écrire : aucun dossier.
    std::fs::remove_dir_all(&folder).unwrap();
    ws.set_max_bytes(Some(1));
    let info = wait_download(&t.rx, t.download_start(r).unwrap()).1;
    assert_eq!(error_id(&info), "download-no-space");
    assert_eq!(info.folder, None);
}

/// Le nom du dossier porte la date envoyée, celle de l'utilisateur ; sans elle, la date UTC.
#[ma_trace::covers("COPY.PATH.01", "COPY.NAME.01")]
#[test]
fn folder_carries_the_date_sent() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 1));
    let server = TestServer::start(fx.dir().to_owned());
    let url = server.url(fx.master()).to_string();
    let ws = workspace();
    let t = engine(&ws, None);
    let to = DownloadDest::Workspace;
    let told = announced(&t, &url, to, Some("2031-02-03"));
    assert!(told.name.ends_with("-2031-02-03"), "{told:?}");
    let utc = || {
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
        let now = ma_dash::format_datetime(ma_dash::DateTime {
            unix_ns: i128::try_from(now).unwrap(),
        });
        now[..10].to_owned()
    };
    let before = utc();
    let told = announced(&t, &url, to, None);
    let days = [before, utc()];
    assert!(days.iter().any(|d| told.name.ends_with(&**d)), "{told:?}");
}

/// Date illisible : refusée avant toute requête.
#[ma_trace::covers("COPY.PATH.01")]
#[test]
fn bad_date_is_an_invalid_request() {
    let (_fx, server) = dash_server("dash_template_number", &[]);
    let url = server.url("/manifest.mpd").to_string();
    let ws = workspace();
    let t = engine(&ws, None);
    let to = DownloadDest::Workspace;
    let field = RequestField::Date;
    for bad in [
        "",
        "2026-02-30",
        "30/12/2026",
        "2026-12-30T00:00",
        "../../x-yz",
    ] {
        let day = Some(bad.to_owned());
        let hls = t.download_plan(url.clone(), HlsCopyChoice::default(), to, day.clone());
        assert_eq!(
            hls.unwrap_err(),
            ApiError::InvalidRequest { field },
            "{bad}"
        );
        let dash = t.download_plan_dash(url.clone(), dash_all(), to, day);
        assert_eq!(
            dash.unwrap_err(),
            ApiError::InvalidRequest { field },
            "{bad}"
        );
    }
    assert_eq!(server.requests(), []);
}

/// Nom de dossier que l'application n'a pas pu fabriquer : refusé avant tout téléchargement.
#[ma_trace::covers("COPY.PATH.01", "COPY.SAFE.01")]
#[test]
fn bad_folder_name_is_an_invalid_request() {
    let (_fx, server) = dash_server("dash_template_number", &[]);
    let url = server.url("/manifest.mpd").to_string();
    let ws = workspace();
    let t = engine(&ws, None);
    let to = DownloadDest::Workspace;
    for bad in ["../x", "A", "", "..", "a/b", ".x", "/tmp"] {
        for r in [dash_request(&url, to), request(&url, to)] {
            let folder = Some(bad.to_owned());
            let r = t.download_start(DownloadRequest { folder, ..r });
            let field = RequestField::Folder;
            assert_eq!(r.unwrap_err(), ApiError::InvalidRequest { field }, "{bad}");
        }
    }
    assert_eq!(server.requests(), []);
}

/// Copie DASH vers un chemin à « & » ou « $$ » : le risque est dit et la copie se fait ; rien à dire
/// d'une copie HLS.
#[ma_trace::covers("COPY.PATH.01")]
#[test]
fn path_risks_are_told_and_do_not_refuse() {
    let (_fx, dash) = dash_server("dash_template_number", &[]);
    let mpd = dash.url("/manifest.mpd").to_string();
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 1));
    let hls = TestServer::start(fx.dir().to_owned());
    let home = tempfile::tempdir().unwrap();
    let to = DownloadDest::Downloads;
    for (name, risks) in [
        ("Tom & Jerry", vec![CopyPathRisk::Ampersand]),
        ("a$$b", vec![CopyPathRisk::Dollars]),
        (
            "a&b$$",
            vec![CopyPathRisk::Ampersand, CopyPathRisk::Dollars],
        ),
    ] {
        let dir = home.path().join(name);
        std::fs::create_dir(&dir).unwrap();
        let ws = workspace();
        let t = engine(&ws, Some(dir));
        let view = t.download_plan_dash(mpd.clone(), dash_all(), to, None);
        let told = view.unwrap().folder.unwrap();
        assert_eq!(told.risks, risks, "{name}");
        started_in(&t, dash_request(&mpd, to), &told);
        let told = announced(&t, hls.url(fx.master()).as_str(), to, None);
        assert_eq!(told.risks, [], "{name}");
    }
}

/// Fichiers du dossier qui ne sont pas de la copie : dits, jamais touchés.
#[ma_trace::covers("COPY.SAFE.01", "COPY.RESUME.01")]
#[test]
fn foreign_files_are_told() {
    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 1, 1));
    let server = TestServer::start(fx.dir().to_owned());
    let url = server.url(fx.master()).to_string();
    let ws = workspace();
    let t = engine(&ws, None);
    let to = DownloadDest::Workspace;
    let told = announced(&t, &url, to, None);
    let r = hls_request(&url, to, HlsCopyChoice::default());
    started_in(&t, r.clone(), &told);
    let folder = PathBuf::from(&told.path);
    std::fs::write(folder.join("notes.txt"), b"temoin").unwrap();
    for k in 0..100 {
        std::fs::write(folder.join(format!("v1/z{k:03}.txt")), b"").unwrap();
    }
    let info = started_in(&t, r, &told);
    assert_eq!(info.foreign.as_ref().map(Vec::len), Some(100));
    assert_eq!(info.foreign_more, Some(1));
    assert_eq!(std::fs::read(folder.join("notes.txt")).unwrap(), b"temoin");
    // Une ressource seule n'a ni dossier ni fichiers étrangers.
    let segment = server.url(&fx.segment(0, 0));
    let id = t.download_start(request(segment.as_str(), to)).unwrap();
    let info = wait_download(&t.rx, id).1;
    assert_eq!(info.state, DownloadState::Done, "{info:?}");
    assert_eq!(
        (info.folder, info.foreign, info.foreign_more),
        (None, None, None)
    );
}

/// Dossier de segments remplacé par un lien : la copie relancée ne le suit pas et le donne comme la
/// raison, avec son chemin, qu'un manifeste ou seulement des segments y aillent. La copie elle-même
/// remplacée par un lien n'est pas reprise : un dossier neuf.
#[ma_trace::covers("NET.DL.02", "NET.DL.03", "COPY.SAFE.01")]
#[test]
fn linked_folder_is_named_as_the_reason() {
    let outside = tempfile::tempdir().unwrap();
    let link = |dir: &Path, name: &str| {
        std::fs::rename(dir, outside.path().join(name)).unwrap();
        std::os::unix::fs::symlink(outside.path().join(name), dir).unwrap();
        dir.to_str().unwrap().to_owned()
    };
    let ws = workspace();
    let t = engine(&ws, None);
    let to = DownloadDest::Workspace;
    let copy = |r: &DownloadRequest| wait_download(&t.rx, t.download_start(r.clone()).unwrap()).1;

    let (_fx, server) = dash_server("dash_template_number", &[]);
    let dash = dash_request(server.url("/manifest.mpd").as_str(), to);
    let folder = PathBuf::from(copy(&dash).folder.unwrap());
    let path = link(&folder.join("v1"), "dash-v1");
    let before = names(&outside.path().join("dash-v1"));
    let info = copy(&dash);
    assert_eq!(info.state, DownloadState::Done, "{info:?}");
    let detail = info.missing_detail.unwrap();
    // L'init et les segments de la vidéo.
    assert_eq!(detail.len(), before.len(), "{detail:?}");
    let outside_yes = true;
    for m in &detail {
        let (path, outside) = (path.clone(), outside_yes);
        assert_eq!(m.cause, MissingCause::Link { path, outside });
    }
    assert_eq!(names(&outside.path().join("dash-v1")), before);

    let fx = HlsFixture::build(&HlsSpec::new("ts_ref", 2, 2));
    let server = TestServer::start(fx.dir().to_owned());
    let hls = hls_request(
        server.url(fx.master()).as_str(),
        to,
        HlsCopyChoice::default(),
    );
    let folder = PathBuf::from(copy(&hls).folder.unwrap());
    let path = link(&folder.join("v1"), "hls-v1");
    let info = copy(&hls);
    let e = info.error.expect("refus");
    assert_eq!(e.message().id, "download-link");
    assert_eq!(text_param(&e, "path"), path);
    assert_eq!(text_param(&e, "outside"), "yes");

    link(&folder, "copie");
    let info = copy(&hls);
    assert_eq!(info.state, DownloadState::Done, "{info:?}");
    let name = folder.file_name().unwrap().to_str().unwrap();
    let next = folder.with_file_name(format!("{name}-2"));
    assert_eq!(info.folder.as_deref(), next.to_str());
}

/// MPD du corpus servi, avec ses éditions `(de, vers)`.
fn dash_server(source: &str, edits: &[(&str, &str)]) -> (DashFixture, TestServer) {
    let mut spec = DashSpec::new(source);
    spec.edits = edits
        .iter()
        .map(|(from, to)| MpdEdit::Replace {
            from: (*from).to_owned(),
            to: (*to).to_owned(),
        })
        .collect();
    let fx = DashFixture::build(&spec);
    let server = TestServer::start(fx.dir.path().to_owned());
    (fx, server)
}

/// Copie DASH (`NET.DL.03`) de `url`, toutes les Representations.
fn dash_request(url: &str, dest: DownloadDest) -> DownloadRequest {
    DownloadRequest {
        url: url.to_owned(),
        dest,
        hls: None,
        dash: Some(dash_all()),
        folder: None,
    }
}

fn dash_all() -> DashCopyChoiceView {
    DashCopyChoiceView {
        reps: None,
        audio: true,
        text: true,
        images: true,
    }
}

/// Message d'une erreur et valeur de son paramètre texte `name`.
fn text_param(e: &ApiError, name: &str) -> String {
    let params = e.message().params;
    match params.iter().find(|(k, _)| k == name) {
        Some((_, ParamValue::Text(t))) => t.clone(),
        other => panic!("{name} : {other:?} dans {params:?}"),
    }
}

/// `download_plan_dash` : Representations proposées, estimation du choix, place.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn dash_plan_view() {
    let (_fx, server) = dash_server("dash_template_number", &[]);
    let ws = workspace();
    let t = engine(&ws, None);
    let url = server.url("/manifest.mpd").to_string();
    let plan = |choice: DashCopyChoiceView| {
        t.download_plan_dash(url.clone(), choice, DownloadDest::Workspace, None)
            .expect("plan")
    };
    let view = plan(DashCopyChoiceView::default());
    let reps: Vec<_> = view
        .reps
        .iter()
        .map(|r| (r.key.aset, r.key.rep, r.kind, r.bandwidth, r.chosen))
        .collect();
    assert_eq!(
        reps,
        [
            (0, 0, DashContentName::Video, Some(1_000_000), true),
            (0, 1, DashContentName::Video, Some(400_000), true),
            (1, 0, DashContentName::Audio, Some(64_000), false),
        ]
    );
    assert_eq!(view.reps[0].id, "0");
    assert_eq!(view.reps[0].resolution, Some((640, 360)));
    assert_eq!(view.estimate_bytes, 1_400_000 * 12 / 8);
    assert!(view.free_bytes > 0 && !view.live);
    assert_eq!((view.online, view.xlinks), (0, 0));
    assert!(view.mpd_rewritten);
    let one = plan(DashCopyChoiceView {
        reps: Some(vec![DashRepKey {
            period: 0,
            aset: 0,
            rep: 1,
        }]),
        ..dash_all()
    });
    assert_eq!(one.estimate_bytes, 464_000 * 12 / 8);
    // Aucun segment demandé par un plan.
    assert!(
        server
            .requests()
            .iter()
            .all(|(_, p, _)| p == "/manifest.mpd")
    );
}

/// Copie DASH finie : manifeste local rouvert, absents listés, rien de lu en ligne (un modèle à
/// requête est copié comme les autres).
#[ma_trace::covers("NET.DL.03")]
#[test]
fn dash_copy_opens_as_local_manifest() {
    let media = "seg-$RepresentationID$-$Number$.m4s";
    let (fx, server) = dash_server(
        "dash_template_number",
        &[(media, "seg-$RepresentationID$-1.m4s?n=$Number$")],
    );
    std::fs::remove_file(fx.dir.path().join("seg-1-3.m4s")).unwrap();
    let ws = workspace();
    let t = engine(&ws, None);
    let url = server.url("/manifest.mpd").to_string();
    let id = t
        .download_start(dash_request(&url, DownloadDest::Workspace))
        .unwrap();
    let (_, info) = wait_download(&t.rx, id);
    assert_eq!(info.state, DownloadState::Done, "{info:?}");
    assert_eq!(info.files_total, Some(22));
    let lost = server.url("/seg-1-3.m4s").to_string();
    assert_eq!(info.missing, std::slice::from_ref(&lost));
    assert_eq!(info.online, Some(0));
    let path = PathBuf::from(info.path.expect("manifeste local"));
    assert!(path.starts_with(ws.dir().join("downloads")));
    t.open(&path, None);
    common::wait_state(&t.rx, SessionState::Ready, WAIT).expect("session prête");
}

/// Seule vidéo d'un MPD hors du choix : le manifeste s'ouvre quand même ; la
/// demander dit qu'elle n'est pas copiée.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn dash_copy_without_its_video_still_opens() {
    let (_fx, server) = dash_server("dash_multiperiod", &[]);
    let ws = workspace();
    let t = engine(&ws, None);
    let url = server.url("/manifest.mpd").to_string();
    let audio = DashCopyChoiceView {
        reps: Some(Vec::new()),
        ..dash_all()
    };
    let r = DownloadRequest {
        dash: Some(audio),
        ..dash_request(&url, DownloadDest::Workspace)
    };
    let id = t.download_start(r).unwrap();
    let (_, info) = wait_download(&t.rx, id);
    assert_eq!(info.state, DownloadState::Done, "{info:?}");
    let path = PathBuf::from(info.path.expect("manifeste local"));
    let s = t.open(&path, None);
    assert_eq!(
        common::wait_state(&t.rx, SessionState::Ready, WAIT),
        Some(s)
    );
    t.analyze_variant(s, Some(0)).expect("analyze_variant");
    common::wait_state(&t.rx, SessionState::Failed, WAIT).expect("variante refusée");
}

/// Horloge arrêtée bien après la copie.
struct Later;

impl ma_open::ott::DashClock for Later {
    fn now(&self) -> ma_dash::DateTime {
        ma_dash::parse_datetime("2036-01-01T00:00:00Z").unwrap()
    }
}

/// Copie d'un direct, rouverte bien plus tard : la fenêtre est celle de l'heure de la copie, ses
/// segments calculés sont les segments copiés.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn live_copy_keeps_its_window() {
    let start = std::time::SystemTime::now() - Duration::from_secs(9);
    let start = start.duration_since(std::time::UNIX_EPOCH).unwrap();
    let start = ma_dash::format_datetime(ma_dash::DateTime {
        unix_ns: i128::try_from(start.as_nanos()).unwrap(),
    });
    let (_fx, server) = dash_server(
        "dash_template_number",
        &[(
            "type=\"static\"\n\tmediaPresentationDuration=\"PT12.0S\"",
            &format!(
                "type=\"dynamic\"\n\tavailabilityStartTime=\"{start}\" timeShiftBufferDepth=\"PT4S\""
            ),
        )],
    );
    let ws = workspace();
    let t = engine(&ws, None);
    let url = server.url("/manifest.mpd").to_string();
    let id = t
        .download_start(dash_request(&url, DownloadDest::Workspace))
        .unwrap();
    let (_, info) = wait_download(&t.rx, id);
    assert_eq!(info.state, DownloadState::Done, "{info:?}");
    let path = PathBuf::from(info.path.expect("manifeste local"));
    let mut copied: Vec<u64> = std::fs::read_dir(path.with_file_name("v1"))
        .unwrap()
        .map(|f| f.unwrap().file_name().into_string().unwrap())
        .filter_map(|f| f.strip_prefix("seg-")?.strip_suffix(".m4s")?.parse().ok())
        .collect();
    copied.sort_unstable();
    assert!((1..=3).contains(&copied.len()), "{copied:?}");
    drop(server);
    let t = common::engine_with_hooks(ma_engine::TestHooks {
        dash_clock: Some(Arc::new(Later)),
        ..ma_engine::TestHooks::default()
    });
    t.open(&path, None);
    let session = common::wait_state(&t.rx, SessionState::Ready, WAIT).expect("session prête");
    let page = match t.computed_segments(session, 0, None, 0, 100).unwrap() {
        Reply::Ready { value, .. } => value,
        Reply::Deferred { .. } => panic!("page attendue"),
    };
    let listed: Vec<u64> = page.rows.iter().filter_map(|r| r.number).collect();
    assert_eq!(listed, copied);
}

/// `hls` et `dash` posés ensemble : requête refusée.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn hls_and_dash_refused() {
    let ws = workspace();
    let t = engine(&ws, None);
    let r = t.download_start(DownloadRequest {
        hls: Some(HlsCopyChoice::default()),
        ..dash_request("http://127.0.0.1:1/m.mpd", DownloadDest::Workspace)
    });
    let field = RequestField::Dash;
    assert_eq!(r.unwrap_err(), ApiError::InvalidRequest { field });
}

/// Un MPD téléchargé comme une ressource seule est refusé, genre tiré du contenu.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn dash_resource_is_playlist_kind() {
    let (fx, server) = dash_server("dash_template_number", &[]);
    std::fs::copy(&fx.mpd, fx.dir.path().join("flux")).unwrap();
    let ws = workspace();
    let t = engine(&ws, None);
    let id = t
        .download_start(request(
            server.url("/flux").as_str(),
            DownloadDest::Workspace,
        ))
        .unwrap();
    let (_, info) = wait_download(&t.rx, id);
    assert_eq!(error_id(&info), "download-is-playlist");
    assert_eq!(text_param(info.error.as_ref().unwrap(), "kind"), "dash");
}

/// Dossier choisi que des lecteurs liraient autrement : refusé dès le plan, HLS comme DASH, avec sa
/// cause, avant toute requête ; et refusé de même au lancement. L'adresse du serveur n'y change rien.
#[ma_trace::covers("NET.DL.02", "NET.DL.03", "COPY.PATH.01")]
#[test]
fn refused_location_is_named_at_plan() {
    let (fx, server) = dash_server("dash_template_number", &[]);
    let root = fx.dir.path();
    // Le serveur de test ne décode pas les chemins.
    let odd = root.join("a%23b");
    std::fs::create_dir(&odd).unwrap();
    std::fs::copy(root.join("manifest.mpd"), odd.join("manifest.mpd")).unwrap();
    std::fs::write(
        odd.join("m.m3u8"),
        "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2,\nseg.m4s\n#EXT-X-ENDLIST\n",
    )
    .unwrap();
    let mpd = server.url("/a%23b/manifest.mpd").to_string();
    let hls = server.url("/a%23b/m.m3u8").to_string();
    let home = tempfile::tempdir().unwrap();
    for (name, cause, character) in [
        ("Quoi ?", "cut", "?"),
        ("n#1", "cut", "#"),
        ("a&b;", "ampersand", "&"),
        ("a\\b", "character", "\\"),
        ("%2e", "dots", ""),
        ("$Number$", "identifier", ""),
    ] {
        let dir = home.path().join(name);
        std::fs::create_dir(&dir).unwrap();
        let ws = workspace();
        let t = engine(&ws, Some(dir.clone()));
        let to = DownloadDest::Downloads;
        let start = t.download_start(dash_request(&mpd, to)).unwrap();
        let mut refused = vec![
            t.download_plan_dash(mpd.clone(), dash_all(), to, None)
                .unwrap_err(),
            wait_download(&t.rx, start).1.error.expect("refus"),
        ];
        // Un modèle d'adresses n'existe qu'en DASH.
        if cause != "identifier" {
            let all = HlsCopyChoice::default();
            refused.push(t.download_plan(hls.clone(), all, to, None).unwrap_err());
        }
        for e in refused {
            assert_eq!(e.message().id, "download-location-refused", "{e:?}");
            assert_eq!(text_param(&e, "cause"), cause);
            assert_eq!(text_param(&e, "character"), character);
        }
        assert_eq!(server.requests(), [], "{name}");
        assert_eq!(names(&dir), Vec::<String>::new());
    }
    let ws = workspace();
    let t = engine(&ws, None);
    let to = DownloadDest::Workspace;
    t.download_plan_dash(mpd, dash_all(), to, None)
        .expect("plan");
    t.download_plan(hls, HlsCopyChoice::default(), to, None)
        .expect("plan");
}

/// Budget d'un MPD : son genre et la borne atteinte.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn dash_budget_names_the_mpd() {
    let (_fx, server) = dash_server(
        "dash_template_number",
        &[(
            "mediaPresentationDuration=\"PT12.0S\"",
            "mediaPresentationDuration=\"PT9999999S\"",
        )],
    );
    let ws = workspace();
    let t = engine(&ws, None);
    let url = server.url("/manifest.mpd").to_string();
    let e = t
        .download_plan_dash(url, dash_all(), DownloadDest::Workspace, None)
        .expect_err("trop de segments");
    assert_eq!(e.message().id, "download-manifest-budget");
    assert_eq!(text_param(&e, "kind"), "dash");
    assert_eq!(text_param(&e, "cause"), "segments");
    assert_eq!(text_param(&e, "fewer"), "yes");
}

/// Trop de Representations (Tâche 17, Important 2) : refusé dès le plan d'un choix vide, avec sa
/// cause.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn too_many_representations_are_refused() {
    let many = "<AdaptationSet>".to_owned()
        + &"<Representation/>".repeat(10_000)
        + "</AdaptationSet></Period>";
    let (_fx, server) = dash_server("dash_template_number", &[("</Period>", &many)]);
    let ws = workspace();
    let t = engine(&ws, None);
    let url = server.url("/manifest.mpd").to_string();
    let none = DashCopyChoiceView {
        reps: Some(Vec::new()),
        ..DashCopyChoiceView::default()
    };
    let r = t.download_plan_dash(url, none, DownloadDest::Workspace, None);
    let e = r
        .map(|p| p.reps.len())
        .expect_err("trop de Representations");
    assert_eq!(e.message().id, "download-manifest-budget");
    assert_eq!(text_param(&e, "cause"), "representations");
    assert_eq!(text_param(&e, "fewer"), "no");
}

/// Chaque case cochée redemande un plan, pas la taille des fichiers déjà connue (Tâche 17,
/// mineur 4) ; un autre MPD redemande les siennes.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn file_sizes_are_asked_once() {
    let (fx, server) = dash_server("dash_single_file", &[]);
    std::fs::copy(&fx.mpd, fx.dir.path().join("autre.mpd")).unwrap();
    let ws = workspace();
    let t = engine(&ws, None);
    let plan = |path: &str| {
        let url = server.url(path).to_string();
        let p = t.download_plan_dash(url, dash_all(), DownloadDest::Workspace, None);
        p.unwrap().estimate_bytes
    };
    let heads = || {
        let all = server.requests();
        all.iter().filter(|(m, _, _)| m == "HEAD").count()
    };
    let first = plan("/manifest.mpd");
    assert_eq!(heads(), 3);
    assert_eq!(plan("/manifest.mpd"), first);
    assert_eq!(heads(), 3);
    assert_eq!(plan("/autre.mpd"), first);
    assert_eq!(heads(), 6);
}

/// Une panne n'est pas retenue (Tâche 17, tour 2) : le plan suivant redemande la taille et la
/// montre ; rouvrir la fenêtre (choix vide) les oublie toutes.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn failed_file_sizes_are_asked_again() {
    let (_fx, server) = dash_server("dash_single_file", &[]);
    let paths: Vec<String> = (0..3).map(|n| format!("/manifest-stream{n}.mp4")).collect();
    let ws = workspace();
    let t = engine(&ws, None);
    let plan = |choice: DashCopyChoiceView| {
        let url = server.url("/manifest.mpd").to_string();
        let p = t.download_plan_dash(url, choice, DownloadDest::Workspace, None);
        p.unwrap().estimate_bytes
    };
    let heads = || {
        let all = server.requests();
        all.iter().filter(|(m, _, _)| m == "HEAD").count()
    };
    for p in &paths {
        server.fault(p, Fault::OnHead(Box::new(Fault::Stall)));
    }
    let rate = plan(dash_all());
    for p in &paths {
        server.clear_faults(p);
    }
    let size = plan(dash_all());
    assert_ne!(size, rate, "taille jamais redemandée");
    let asked = heads();
    assert_eq!(plan(dash_all()), size);
    assert_eq!(heads(), asked);
    let none = DashCopyChoiceView {
        reps: Some(Vec::new()),
        ..DashCopyChoiceView::default()
    };
    assert_eq!(plan(none), 0);
    assert_eq!(plan(dash_all()), size);
    assert_eq!(heads(), asked + 3);
}

/// Un partiel qu'un second descripteur ne peut pas lire (sur SMB, le verrou est obligatoire ; ici,
/// droits retirés) est jugé quand même : une playlist sans extension reste refusée (Tâche 17,
/// tour 2).
#[ma_trace::covers("NET.DL.01")]
#[test]
fn playlist_is_refused_even_if_its_partial_cannot_be_reopened() {
    let root = tempfile::tempdir().unwrap();
    let body = format!("#EXTM3U\n{}", "# remplissage\n".repeat(2_000));
    std::fs::write(root.path().join("live"), body).unwrap();
    let server = TestServer::start(root.path().to_path_buf());
    server.fault("/live", Fault::OnGet(Box::new(Fault::Rate(30_000))));
    let user = tempfile::tempdir().unwrap();
    let ws = workspace();
    let t = engine(&ws, Some(user.path().to_owned()));
    let r = request(server.url("/live").as_str(), DownloadDest::Downloads);
    let id = t.download_start(r).unwrap();
    let deadline = Instant::now() + WAIT;
    let part = loop {
        let mut found = names(user.path()).into_iter().filter(|n| is_app_part(n));
        if let Some(n) = found.next() {
            break user.path().join(n);
        }
        assert!(Instant::now() < deadline, "aucun partiel");
        std::thread::sleep(Duration::from_millis(5));
    };
    std::fs::set_permissions(&part, std::fs::Permissions::from_mode(0o000)).unwrap();
    assert!(
        std::fs::File::open(&part).is_err(),
        "test sans effet en root"
    );
    let (_, info) = wait_download(&t.rx, id);
    let e = info.error.expect("playlist refusée");
    assert_eq!(e.message().id, "download-is-playlist");
    assert_eq!(names(user.path()), Vec::<String>::new());
}

/// Le partiel d'un téléchargement, simple ou copie, est verrouillé tant qu'il s'écrit (Tâche 17,
/// Important 1) : le balayage d'une autre instance ne le prend pas, où qu'elle tourne.
#[ma_trace::covers("NET.DL.01", "NET.DL.03")]
#[test]
fn partial_files_are_locked() {
    let (_fx, server) = dash_server("dash_template_number", &[]);
    server.fault(
        "/seg-0-2.m4s",
        Fault::OnGet(Box::new(Fault::StallAfter(100))),
    );
    let user = tempfile::tempdir().unwrap();
    let ws = workspace();
    for copy in [true, false] {
        let t = engine(&ws, Some(user.path().to_owned()));
        let r = if copy {
            dash_request(
                server.url("/manifest.mpd").as_str(),
                DownloadDest::Downloads,
            )
        } else {
            request(server.url("/seg-0-2.m4s").as_str(), DownloadDest::Downloads)
        };
        t.download_start(r).unwrap();
        let deadline = Instant::now() + WAIT;
        let part = loop {
            // Ceux d'une copie sont dans son dossier.
            let dirs = names(user.path()).into_iter().map(|n| user.path().join(n));
            let mut dirs: Vec<PathBuf> = dirs.filter(|d| d.is_dir()).collect();
            dirs.push(user.path().to_owned());
            let mut found = dirs
                .iter()
                .flat_map(|d| names(d).into_iter().map(|n| (d.join(&n), n)))
                .filter(|(_, n)| is_app_part(n));
            let part = found.next().map(|(p, _)| p);
            // Le seul qui reste écrit ses 100 octets et attend.
            if let Some(p) = part
                && std::fs::metadata(&p).is_ok_and(|m| m.len() == 100)
            {
                break p;
            }
            assert!(Instant::now() < deadline, "{:?}", names(user.path()));
            std::thread::sleep(Duration::from_millis(10));
        };
        let other = std::fs::File::options().read(true).write(true).open(&part);
        assert!(other.unwrap().try_lock().is_err(), "copie : {copy}");
    }
}

/// Annulée pendant la copie, une copie DASH finit `cancelled` en moins de 500 ms.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn dash_copy_cancels_quickly() {
    let (_fx, server) = dash_server("dash_template_number", &[]);
    server.fault("/seg-0-2.m4s", Fault::Stall);
    let ws = workspace();
    let t = engine(&ws, None);
    let url = server.url("/manifest.mpd").to_string();
    let id = t
        .download_start(dash_request(&url, DownloadDest::Workspace))
        .unwrap();
    wait_get(&server, "/seg-0-2.m4s");
    let at = Instant::now();
    t.download_cancel(id).unwrap();
    let (_, info) = wait_download(&t.rx, id);
    assert_eq!(info.state, DownloadState::Cancelled, "{info:?}");
    assert!(
        at.elapsed() < Duration::from_millis(500),
        "{:?}",
        at.elapsed()
    );
    no_part(&only_folder(&ws.dir().join("downloads")));
}

/// Banc M-13 (M8d, Tâche 18 ; `docs/21-mesures-m8d.md`), hors de la CI : copie du MPD de 3 h du banc
/// (`number.mpd`, 5 Representations de 1 800 segments) vers l'espace de travail, durée cumulée des
/// parcours de `downloads`. Une ligne JSON sur la sortie. Lancement, en release :
/// `MA_BENCH_DASH_DIR=<dash-open> cargo test --release -p ma-engine --features
/// ma-engine/bench,ma-ffmpeg/<ffmpegN> --test download -- --ignored --nocapture dash_copy_walks_bench`.
#[cfg(feature = "bench")]
#[ignore = "banc : 9 000 fichiers et 2,7 Go copiés"]
#[test]
fn dash_copy_walks_bench() {
    let dir = std::env::var_os("MA_BENCH_DASH_DIR").expect("MA_BENCH_DASH_DIR");
    let server = TestServer::start(PathBuf::from(dir));
    let ws = workspace();
    let t = engine(&ws, None);
    let started = Instant::now();
    let id = t
        .download_start(dash_request(
            server.url("/number.mpd").as_str(),
            DownloadDest::Workspace,
        ))
        .unwrap();
    let info = loop {
        assert!(
            started.elapsed() < Duration::from_mins(15),
            "copie trop longue"
        );
        let info = t.download_info(id).unwrap();
        if info.state != DownloadState::Running {
            break info;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let elapsed = started.elapsed();
    assert_eq!(info.state, DownloadState::Done, "{info:?}");
    assert!(info.missing.is_empty(), "{:?}", info.missing.first());
    let during = ws.downloads_walks();
    ws.usage().unwrap();
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    println!(
        "{{\"files\":{},\"bytes\":{},\"copy_ms\":{:.0},\"walks\":{},\"walks_ms\":{:.1},\"walk_max_ms\":{:.1},\"usage_after_ms\":{:.1}}}",
        info.files_done,
        info.received,
        ms(elapsed),
        during.len(),
        ms(during.iter().sum()),
        during.iter().max().map_or(0.0, |d| ms(*d)),
        ws.downloads_walks().last().map_or(0.0, |d| ms(*d)),
    );
}
