//! Téléchargement d'une ressource dans un fichier (`HttpClient::get_to`) et noms locaux
//! (`ma_net::download`), contre le serveur de test local : aucune requête ne sort de la machine.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ma_net::download::{MAX_NAME_BYTES, local_name, unique_path, user_downloads_dir};
use ma_net::{HttpClient, HttpConfig, NetErrorKind};
use ma_testkit::http::{Fault, TestServer};
use url::Url;

/// Contenu reconnaissable : l'octet `i` vaut `i * 7 + i / 251` (mod 256).
fn pattern(len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| u8::try_from((i * 7 + i / 251) % 256).unwrap())
        .collect()
}

const FIVE_MIB: usize = 5 << 20;

fn server_with(name: &str, data: &[u8]) -> (tempfile::TempDir, TestServer) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(name), data).unwrap();
    let server = TestServer::start(dir.path().to_path_buf());
    (dir, server)
}

fn client_with(f: impl FnOnce(&mut HttpConfig)) -> HttpClient {
    let mut cfg = HttpConfig::default();
    f(&mut cfg);
    HttpClient::new(cfg).unwrap()
}

fn gets(server: &TestServer, path: &str) -> Vec<Option<String>> {
    server
        .requests()
        .into_iter()
        .filter(|(m, p, _)| m == "GET" && p == path)
        .map(|(_, _, r)| r)
        .collect()
}

/// Compare le fichier à `data` par blocs, sans le lire entier en mémoire.
fn same_bytes(file: &mut std::fs::File, data: &[u8]) -> bool {
    let len = file.metadata().unwrap().len();
    if len != data.len() as u64 {
        return false;
    }
    file.seek(SeekFrom::Start(0)).unwrap();
    let mut buf = vec![0u8; 64 << 10];
    let mut at = 0usize;
    loop {
        let n = file.read(&mut buf).unwrap();
        if n == 0 {
            return at == data.len();
        }
        if buf[..n] != data[at..at + n] {
            return false;
        }
        at += n;
    }
}

fn part_file(dir: &Path) -> std::fs::File {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(dir.join("x.part"))
        .unwrap()
}

#[ma_trace::covers("NET.DL.01")]
#[test]
fn local_name_from_path_and_disposition() {
    let u = |s: &str| Url::parse(s).unwrap();
    assert_eq!(
        local_name(&u("http://h/a/b/seg%201.ts?x=1"), None, None),
        "seg 1.ts"
    );
    assert_eq!(
        local_name(
            &u("http://h/a/b/seg.ts"),
            Some("attachment; filename=\"x.mp4\""),
            None
        ),
        "x.mp4"
    );
    assert_eq!(
        local_name(
            &u("http://h/a.ts"),
            Some("attachment; filename=\"../../etc/passwd\""),
            None
        ),
        "passwd"
    );
    assert_eq!(
        local_name(&u("http://h/"), None, Some("ts")),
        "telechargement.ts"
    );
    assert_eq!(local_name(&u("http://h"), None, None), "telechargement.bin");
    assert_eq!(
        local_name(&u("http://h/.."), None, None),
        "telechargement.bin"
    );
    let long = format!("http://h/{}.ts", "a".repeat(400));
    let n = local_name(&u(&long), None, None);
    assert!(n.len() <= MAX_NAME_BYTES, "{} octets", n.len());
    assert!(n.rsplit_once('.').is_some_and(|(_, e)| e == "ts"), "{n}");
    // Nom multi-octet coupé sur une frontière de caractère.
    let long_utf8 = format!("http://h/{}.mp4", "é".repeat(300));
    let n = local_name(&u(&long_utf8), None, None);
    assert!(n.len() <= MAX_NAME_BYTES, "{n}");
    assert!(n.rsplit_once('.').is_some_and(|(_, e)| e == "mp4"), "{n}");
    assert_eq!(
        local_name(&u("http://alice:secret@h/a.ts?token=t"), None, None),
        "a.ts"
    );
    // Caractères de contrôle retirés ; `/` et `\` séparent : dernier composant.
    assert_eq!(local_name(&u("http://h/a%0Ab.ts"), None, None), "ab.ts");
    assert_eq!(local_name(&u("http://h/a%2F..%5Cc.ts"), None, None), "c.ts");
    assert_eq!(local_name(&u("http://h/a..b.ts"), None, None), "a.b.ts");
    // `filename*` (RFC 6266, UTF-8 encodé).
    assert_eq!(
        local_name(
            &u("http://h/a.ts"),
            Some("attachment; filename*=UTF-8''t%C3%A9l%C3%A9.ts"),
            None
        ),
        "télé.ts"
    );
}

#[ma_trace::covers("NET.DL.01")]
#[test]
fn unique_path_never_overwrites() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(unique_path(dir.path(), "a.ts"), dir.path().join("a.ts"));
    std::fs::write(dir.path().join("a.ts"), b"x").unwrap();
    std::fs::write(dir.path().join("a (1).ts"), b"x").unwrap();
    assert_eq!(unique_path(dir.path(), "a.ts"), dir.path().join("a (2).ts"));
    std::fs::write(dir.path().join("sans"), b"x").unwrap();
    assert_eq!(unique_path(dir.path(), "sans"), dir.path().join("sans (1)"));
}

#[ma_trace::covers("NET.DL.01")]
#[test]
fn user_downloads_dir_from_xdg() {
    let home = tempfile::tempdir().unwrap();
    let cfg = tempfile::tempdir().unwrap();
    // Ni user-dirs.dirs ni dossier : rien.
    assert_eq!(user_downloads_dir(home.path(), Some(cfg.path())), None);
    // ~/Downloads seul.
    std::fs::create_dir(home.path().join("Downloads")).unwrap();
    assert_eq!(
        user_downloads_dir(home.path(), None),
        Some(home.path().join("Downloads"))
    );
    // ~/Téléchargements préféré.
    std::fs::create_dir(home.path().join("Téléchargements")).unwrap();
    assert_eq!(
        user_downloads_dir(home.path(), Some(cfg.path())),
        Some(home.path().join("Téléchargements"))
    );
    // XDG_DOWNLOAD_DIR, `$HOME` développé.
    std::fs::write(
        cfg.path().join("user-dirs.dirs"),
        "# commentaire\nXDG_DESKTOP_DIR=\"$HOME/Bureau\"\nXDG_DOWNLOAD_DIR=\"$HOME/Tél\"\n",
    )
    .unwrap();
    assert_eq!(
        user_downloads_dir(home.path(), Some(cfg.path())),
        Some(home.path().join("Tél"))
    );
    // Chemin absolu.
    std::fs::write(
        cfg.path().join("user-dirs.dirs"),
        "XDG_DOWNLOAD_DIR=\"/home/demo/dl\"\n",
    )
    .unwrap();
    assert_eq!(
        user_downloads_dir(home.path(), Some(cfg.path())),
        Some(Path::new("/home/demo/dl").to_path_buf())
    );
}

#[ma_trace::covers("NET.DL.01")]
#[test]
fn get_to_streams_with_progress() {
    let data = pattern(FIVE_MIB);
    let (_dir, server) = server_with("a.ts", &data);
    let out = tempfile::tempdir().unwrap();
    let mut f = part_file(out.path());
    let c = client_with(|_| {});
    let mut seen: Vec<(u64, Option<u64>)> = Vec::new();
    let meta = c
        .get_to(
            &server.url("/a.ts"),
            &mut f,
            u64::MAX,
            &AtomicBool::new(false),
            &mut |r, t| {
                seen.push((r, t));
                true
            },
        )
        .unwrap();
    assert_eq!(meta.len, Some(FIVE_MIB as u64));
    assert!(same_bytes(&mut f, &data));
    assert!(seen.len() > 10, "{} appels", seen.len());
    assert!(seen.windows(2).all(|w| w[0].0 < w[1].0), "croissant");
    assert_eq!(
        seen.last().copied(),
        Some((FIVE_MIB as u64, Some(FIVE_MIB as u64)))
    );
    // Blocs de 64 Kio au plus : aucun corps gardé en mémoire.
    assert!(seen[0].0 <= 64 << 10);
    assert!(seen.windows(2).all(|w| w[1].0 - w[0].0 <= 64 << 10));
}

#[ma_trace::covers("NET.DL.01")]
#[test]
fn get_to_resumes_with_range_after_cut() {
    let data = pattern(FIVE_MIB);
    let (_dir, server) = server_with("a.ts", &data);
    server.fault("/a.ts", Fault::CutOnce(1000));
    let out = tempfile::tempdir().unwrap();
    let mut f = part_file(out.path());
    let c = client_with(|_| {});
    c.get_to(
        &server.url("/a.ts"),
        &mut f,
        u64::MAX,
        &AtomicBool::new(false),
        &mut |_, _| true,
    )
    .unwrap();
    assert!(same_bytes(&mut f, &data));
    let g = gets(&server, "/a.ts");
    assert_eq!(g.len(), 2, "{g:?}");
    assert_eq!(g[0], None);
    assert_eq!(g[1].as_deref(), Some("bytes=1000-"));
}

#[ma_trace::covers("NET.DL.01")]
#[test]
fn get_to_restarts_when_range_ignored() {
    let data = pattern(FIVE_MIB);
    let (_dir, server) = server_with("a.ts", &data);
    server.fault("/a.ts", Fault::CutOnce(1000));
    server.fault("/a.ts", Fault::NoRange);
    let out = tempfile::tempdir().unwrap();
    let mut f = part_file(out.path());
    let c = client_with(|_| {});
    let mut seen: Vec<u64> = Vec::new();
    c.get_to(
        &server.url("/a.ts"),
        &mut f,
        u64::MAX,
        &AtomicBool::new(false),
        &mut |r, _| {
            seen.push(r);
            true
        },
    )
    .unwrap();
    assert!(same_bytes(&mut f, &data));
    assert_eq!(gets(&server, "/a.ts").len(), 2);
    // La progression repart de zéro avec la réponse entière.
    assert!(seen.contains(&1000));
    let reset = seen
        .iter()
        .position(|&r| r == 0)
        .expect("remise à zéro signalée");
    assert!(seen[..reset].contains(&1000), "{:?}", &seen[..reset.min(5)]);
    assert_eq!(seen.last().copied(), Some(FIVE_MIB as u64));
}

#[ma_trace::covers("NET.DL.01")]
#[test]
fn get_to_short_body_is_an_error() {
    let data = pattern(FIVE_MIB);
    let (_dir, server) = server_with("a.ts", &data);
    server.fault("/a.ts", Fault::CutAfter(1000));
    let out = tempfile::tempdir().unwrap();
    let mut f = part_file(out.path());
    let c = client_with(|c| c.retries = 2);
    let e = c
        .get_to(
            &server.url("/a.ts"),
            &mut f,
            u64::MAX,
            &AtomicBool::new(false),
            &mut |_, _| true,
        )
        .unwrap_err();
    assert_eq!(e.kind, NetErrorKind::Protocol, "{e:?}");
    let g = gets(&server, "/a.ts");
    assert_eq!(
        g,
        vec![
            None,
            Some("bytes=1000-".to_string()),
            Some("bytes=2000-".to_string())
        ]
    );
}

#[ma_trace::covers("NET.DL.01")]
#[test]
fn get_to_stall_times_out() {
    let data = pattern(FIVE_MIB);
    let (_dir, server) = server_with("a.ts", &data);
    server.fault("/a.ts", Fault::StallAfter(1000));
    let out = tempfile::tempdir().unwrap();
    let mut f = part_file(out.path());
    let c = client_with(|c| {
        c.read_timeout = Duration::from_millis(300);
        c.retries = 0;
    });
    let t0 = Instant::now();
    let e = c
        .get_to(
            &server.url("/a.ts"),
            &mut f,
            u64::MAX,
            &AtomicBool::new(false),
            &mut |_, _| true,
        )
        .unwrap_err();
    assert_eq!(e.kind, NetErrorKind::Timeout, "{e:?}");
    assert!(t0.elapsed() < Duration::from_secs(2), "{:?}", t0.elapsed());
}

#[ma_trace::covers("NET.DL.01")]
#[test]
fn get_to_cancel_under_500ms() {
    let data = pattern(10_000);
    let (_dir, server) = server_with("a.ts", &data);
    server.fault("/a.ts", Fault::Hold);
    let out = tempfile::tempdir().unwrap();
    let mut f = part_file(out.path());
    let c = client_with(|_| {});
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&cancel);
    let raiser = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        let at = Instant::now();
        flag.store(true, Ordering::SeqCst);
        at
    });
    let e = c
        .get_to(
            &server.url("/a.ts"),
            &mut f,
            u64::MAX,
            &cancel,
            &mut |_, _| true,
        )
        .unwrap_err();
    let done = Instant::now();
    let at = raiser.join().unwrap();
    assert_eq!(e.kind, NetErrorKind::Cancelled);
    assert!(done - at < Duration::from_millis(500), "{:?}", done - at);
    server.clear_faults("/a.ts");
}

#[ma_trace::covers("NET.DL.01")]
#[test]
fn get_to_caps_unknown_length() {
    let data = pattern(FIVE_MIB);
    let (_dir, server) = server_with("a.ts", &data);
    server.fault("/a.ts", Fault::NoLength);
    let out = tempfile::tempdir().unwrap();
    let mut f = part_file(out.path());
    let c = client_with(|_| {});
    let e = c
        .get_to(
            &server.url("/a.ts"),
            &mut f,
            1 << 20,
            &AtomicBool::new(false),
            &mut |_, _| true,
        )
        .unwrap_err();
    assert_eq!(e.kind, NetErrorKind::TooLarge, "{e:?}");
    assert!(f.metadata().unwrap().len() <= 1 << 20);
    // Annoncée trop grande : refus avant le corps.
    server.clear_faults("/a.ts");
    let mut g = std::fs::File::create(out.path().join("y.part")).unwrap();
    let e = c
        .get_to(
            &server.url("/a.ts"),
            &mut g,
            1 << 20,
            &AtomicBool::new(false),
            &mut |_, _| true,
        )
        .unwrap_err();
    assert_eq!(e.kind, NetErrorKind::TooLarge);
    assert_eq!(g.metadata().unwrap().len(), 0);
}

/// Revue finale M8c (I-3) : l'appelant arrête l'écriture (`on_block` rend `false`) ; erreur
/// `TooLarge` marquée « refusée », ni disque plein, ni écriture locale.
#[ma_trace::covers("NET.DL.01")]
#[test]
fn get_to_stops_when_caller_refuses() {
    let data = pattern(FIVE_MIB);
    let (_dir, server) = server_with("a.ts", &data);
    server.fault("/a.ts", Fault::NoLength);
    let out = tempfile::tempdir().unwrap();
    let mut f = part_file(out.path());
    let c = client_with(|_| {});
    let e = c
        .get_to(
            &server.url("/a.ts"),
            &mut f,
            u64::MAX,
            &AtomicBool::new(false),
            &mut |r, _| r < 1 << 20,
        )
        .unwrap_err();
    assert_eq!(e.kind, NetErrorKind::TooLarge, "{e:?}");
    assert!(e.is_refused(), "{e:?}");
    assert!(!e.is_disk_full());
    assert!(e.local_write().is_none());
    assert!(f.metadata().unwrap().len() < (1 << 20) + (64 << 10));
}

/// Revue finale M8c (M-1) : une écriture locale impossible (fichier ouvert en lecture seule)
/// est reconnue comme telle, avec son genre, et n'est jamais un corps tronqué.
#[ma_trace::covers("NET.DL.01")]
#[test]
fn get_to_local_write_error_is_typed() {
    let data = pattern(100_000);
    let (_dir, server) = server_with("a.ts", &data);
    let out = tempfile::tempdir().unwrap();
    let path = out.path().join("ro.part");
    std::fs::write(&path, b"").unwrap();
    let mut f = std::fs::File::open(&path).unwrap();
    let c = client_with(|c| c.retries = 0);
    let e = c
        .get_to(
            &server.url("/a.ts"),
            &mut f,
            u64::MAX,
            &AtomicBool::new(false),
            &mut |_, _| true,
        )
        .unwrap_err();
    assert!(e.local_write().is_some(), "{e:?}");
    assert!(!e.is_disk_full() && !e.is_refused());
}

/// Relecture z1-I1 : une redirection **absolue** vers la même origine garde les identifiants de
/// l'URL demandée (comme une cible relative) ; une autre origine (autre port) ne les reçoit
/// jamais.
#[ma_trace::covers("NET.DL.01", "NET.HTTP.03")]
#[test]
fn absolute_redirect_keeps_credentials_on_the_same_origin_only() {
    let (_dir, server) = server_with("b.ts", b"0123456789");
    let (_other_dir, other) = server_with("b.ts", b"0123456789");
    server.fault("/abs.ts", Fault::Redirect(server.url("/b.ts").to_string()));
    server.fault("/far.ts", Fault::Redirect(other.url("/b.ts").to_string()));
    let mut own = server.url("/b.ts");
    own.set_username("bob").unwrap();
    server.fault("/own.ts", Fault::Redirect(own.to_string()));
    let c = client_with(|_| {});
    let cancel = AtomicBool::new(false);
    let with_user = |path: &str| {
        let mut u = server.url(path);
        u.set_username("alice").unwrap();
        u.set_password(Some("secret")).unwrap();
        u
    };
    let (last, _) = c
        .get_final(&with_user("/abs.ts"), None, 100, &cancel)
        .unwrap();
    let alice = Some("Basic YWxpY2U6c2VjcmV0".to_owned());
    assert_eq!(server.authorizations(), [alice.clone(), alice.clone()]);
    assert_eq!(last, with_user("/b.ts"));
    // Autre origine : rien n'y est envoyé.
    let (last, _) = c
        .get_final(&with_user("/far.ts"), None, 100, &cancel)
        .unwrap();
    assert_eq!(other.authorizations(), [None]);
    assert_eq!(last, other.url("/b.ts"));
    // Identifiants donnés par la redirection elle-même : gardés tels quels.
    let (last, _) = c
        .get_final(&with_user("/own.ts"), None, 100, &cancel)
        .unwrap();
    assert_eq!(last, own);
}

/// Relecture z1-m2 : sans `ETag` ni `Last-Modified`, une ressource remplacée entre deux essais
/// par une autre de longueur différente n'est jamais raccordée à la première.
#[ma_trace::covers("NET.DL.01")]
#[test]
fn resume_without_validators_checks_the_whole_length() {
    let (old, new) = (vec![0xAAu8; 300_000], vec![0xBBu8; 400_000]);
    let (dir, server) = server_with("a.ts", &old);
    server.fault("/a.ts", Fault::NoValidators);
    server.fault("/a.ts", Fault::CutOnce(100_000));
    let out = tempfile::tempdir().unwrap();
    let mut f = part_file(out.path());
    let c = client_with(|_| {});
    c.get_to(
        &server.url("/a.ts"),
        &mut f,
        u64::MAX,
        &AtomicBool::new(false),
        &mut |received, _| {
            if received == 100_000 {
                std::fs::write(dir.path().join("a.ts"), &new).unwrap();
            }
            true
        },
    )
    .unwrap();
    assert!(same_bytes(&mut f, &new), "fichier mêlé");
}
