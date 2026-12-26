//! Copie d'un MPD hostile par l'entrée publique [`run_copy`] (`NET.DL.03`) : le contrôle final
//! suit la chaîne des `BaseURL`. Serveur de test local, dossier temporaire supprimé à la fin.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use ma_net::{HttpClient, HttpConfig};
use ma_open::ott::NET_CONNECTIONS;
use ma_open::ott::copy::ManifestKind;
use ma_open::ott::copy::{
    CopyError, CopyItem, CopyKind, CopyPlan, LocationCause, MissingReason, REFUSED_URI, run_copy,
    safe_rel,
};
use ma_testkit::dash::{DashFixture, DashSpec};
use ma_testkit::http::TestServer;
use url::Url;

/// Fichiers sous `dir`, relatifs à lui, triés.
fn walk(dir: &Path) -> Vec<PathBuf> {
    let (mut out, mut stack) = (Vec::new(), vec![dir.to_path_buf()]);
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push(p.strip_prefix(dir).unwrap().to_owned());
            }
        }
    }
    out.sort();
    out
}

#[ma_trace::covers("NET.DL.03")]
#[test]
fn run_copy_confines_mpd() {
    let fx = DashFixture::build(&DashSpec::new("dash_template_number"));
    let server = TestServer::start(fx.dir.path().to_path_buf());
    // MPD forgé : aucun plan ne l'écrirait, seul le contrôle final le retient.
    let orig = std::fs::read_to_string(&fx.mpd).unwrap();
    let forged = orig
        .replacen(
            "<Period ",
            "<Location>file:///etc/passwd</Location><Period ",
            1,
        )
        .replacen(
            "<AdaptationSet id=\"1\"",
            "<AdaptationSet id=\"9\"><BaseURL>../../../etc/</BaseURL><Representation id=\"x\"><BaseURL>passwd</BaseURL></Representation></AdaptationSet><AdaptationSet id=\"1\"",
            1,
        );
    let url = |name: &str| -> Url { server.url(name) };
    let item = |name: &str, kind| CopyItem {
        url: url(name),
        rel: safe_rel(&url(name)).unwrap(),
        expected_len: None,
        kind,
        ranged: false,
    };
    let mut items = vec![item("manifest.mpd", CopyKind::Manifest)];
    for rep in 0..3 {
        items.push(item(&format!("init-{rep}.m4s"), CopyKind::Init));
        for n in 1..=6 {
            items.push(item(&format!("seg-{rep}-{n}.m4s"), CopyKind::Segment));
        }
    }
    let manifest = items[0].rel.clone();
    let plan = CopyPlan {
        replace: false,
        reps: Vec::new(),
        online: 0,
        xlinks: 0,
        raw: std::collections::HashMap::new(),
        at: None,
        format: ManifestKind::Dash,
        rewrites: vec![(manifest.clone(), forged.clone(), orig.clone())],
        estimate_bytes: 0,
        live: false,
        manifest: manifest.clone(),
        origin: url("manifest.mpd"),
        missing: Vec::new(),
        missing_more: 0,
        variants: Vec::new(),
        items,
    };
    // La destination est à deux dossiers sous le dossier du test : une sortie s'y verrait.
    let outer = tempfile::tempdir().unwrap();
    let dest = outer.path().join("un/deux");
    std::fs::create_dir_all(&dest).unwrap();
    let out = run_copy(
        &HttpClient::new(HttpConfig::default()).unwrap(),
        &plan,
        &dest,
        NET_CONNECTIONS,
        &(1u64 << 40),
        &AtomicBool::new(false),
        &|_| {},
    )
    .unwrap();
    let written = std::fs::read_to_string(dest.join(&manifest)).unwrap();
    assert_eq!(
        written,
        forged
            .replace("file:///etc/passwd", REFUSED_URI)
            .replace("../../../etc/", REFUSED_URI)
            .replace(">passwd<", &format!(">{REFUSED_URI}<")),
    );
    assert_eq!(out.missing.len(), 3, "{:?}", out.missing);
    assert!(
        out.missing
            .iter()
            .all(|m| m.reason == MissingReason::Refused)
    );
    // Rien hors de la destination ; dedans, le plan, l'original et l'origine.
    let mut want: Vec<PathBuf> = plan.items.iter().map(|i| i.rel.clone()).collect();
    for suffix in [".orig", ma_open::ott::copy::ORIGIN_SUFFIX] {
        let mut p = manifest.clone().into_os_string();
        p.push(suffix);
        want.push(p.into());
    }
    want.sort();
    assert_eq!(walk(&dest), want);
    assert_eq!(walk(outer.path()).len(), want.len());
    for i in &plan.items[1..] {
        let name = i.rel.file_name().unwrap();
        assert_eq!(
            std::fs::read(dest.join(&i.rel)).unwrap(),
            std::fs::read(fx.dir.path().join(name)).unwrap()
        );
    }
}

/// MPD ou destination dont des lecteurs coupent le chemin : refusé avant la première requête, rien
/// n'est créé.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn run_copy_refuses_an_unsafe_place_first() {
    let empty = tempfile::tempdir().unwrap();
    let server = TestServer::start(empty.path().to_path_buf());
    let text = "<MPD/>".to_owned();
    for (name, dir, cause, destination) in [
        ("x%3Fy/m.mpd", "copie", '?', false),
        ("x&y;/m.mpd", "copie", '&', false),
        ("a/m.mpd", "copie #1", '#', true),
        ("a;b/m.mpd", "copie & 1", '&', true),
    ] {
        let url = server.url(name);
        let manifest = safe_rel(&url).unwrap();
        let plan = CopyPlan {
            replace: false,
            reps: Vec::new(),
            online: 0,
            xlinks: 0,
            raw: std::collections::HashMap::new(),
            at: None,
            format: ManifestKind::Dash,
            rewrites: vec![(manifest.clone(), text.clone(), text.clone())],
            estimate_bytes: 0,
            live: false,
            manifest: manifest.clone(),
            origin: url.clone(),
            missing: Vec::new(),
            missing_more: 0,
            variants: Vec::new(),
            items: vec![CopyItem {
                url: url.join("i.mp4").unwrap(),
                rel: manifest.with_file_name("i.mp4"),
                expected_len: None,
                kind: CopyKind::Segment,
                ranged: false,
            }],
        };
        let outer = tempfile::tempdir().unwrap();
        let dest = outer.path().join(dir);
        std::fs::create_dir(&dest).unwrap();
        let r = run_copy(
            &HttpClient::new(HttpConfig::default()).unwrap(),
            &plan,
            &dest,
            NET_CONNECTIONS,
            &(1u64 << 40),
            &AtomicBool::new(false),
            &|_| {},
        );
        let cause = LocationCause::Character(cause);
        assert!(
            matches!(r, Err(CopyError::Location { cause: c, destination: d, ref url }) if c == cause && url.0 == plan.origin && d == destination),
            "{name}, {dir} : {r:?}"
        );
        assert_eq!(walk(outer.path()), Vec::<PathBuf>::new());
        assert_eq!(server.requests(), Vec::new());
    }
}

/// Destination donnée par un lien suivi de « .. » : résolue une fois, la copie et son manifeste
/// rendu sont sous le chemin réel, sans lien ni « .. ».
#[cfg(unix)]
#[ma_trace::covers("NET.DL.03")]
#[test]
fn run_copy_resolves_the_destination_once() {
    let empty = tempfile::tempdir().unwrap();
    let server = TestServer::start(empty.path().to_path_buf());
    let text = "<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\"/>".to_owned();
    let url = server.url("a/m.mpd");
    let manifest = safe_rel(&url).unwrap();
    let plan = CopyPlan {
        replace: false,
        reps: Vec::new(),
        online: 0,
        xlinks: 0,
        raw: std::collections::HashMap::new(),
        at: None,
        format: ManifestKind::Dash,
        rewrites: vec![(manifest.clone(), text.clone(), text.clone())],
        estimate_bytes: 0,
        live: false,
        manifest: manifest.clone(),
        origin: url.clone(),
        missing: Vec::new(),
        missing_more: 0,
        variants: Vec::new(),
        items: vec![CopyItem {
            url: url.clone(),
            rel: manifest.clone(),
            expected_len: None,
            kind: CopyKind::Manifest,
            ranged: false,
        }],
    };
    let outer = tempfile::tempdir().unwrap();
    let real = std::fs::canonicalize(outer.path()).unwrap();
    std::fs::create_dir_all(real.join("a/b")).unwrap();
    std::fs::create_dir_all(real.join("a/copies")).unwrap();
    std::os::unix::fs::symlink(real.join("a/b"), real.join("lien")).unwrap();
    let out = run_copy(
        &HttpClient::new(HttpConfig::default()).unwrap(),
        &plan,
        &real.join("lien/../copies"),
        NET_CONNECTIONS,
        &(1u64 << 40),
        &AtomicBool::new(false),
        &|_| {},
    )
    .unwrap();
    assert_eq!(out.manifest, real.join("a/copies").join(&manifest));
    assert_eq!(std::fs::read_to_string(&out.manifest).unwrap(), text);
    assert_eq!(
        ma_open::ott::copy::resolve_destination(&real.join("lien/../copies")).unwrap(),
        real.join("a/copies")
    );
}
