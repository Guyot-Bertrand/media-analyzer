//! Copie d'un MPD hostile par l'entrée publique (`NET.DL.03`), et destination donnée par un lien.
//! Serveur de test local, dossier temporaire supprimé à la fin.

#[path = "common/copying.rs"]
mod copying;

use std::sync::atomic::AtomicBool;

use copying::{client, copy, received, walk};
use ma_open::ott::copy::names::Names;
use ma_open::ott::copy::{DashCopyChoice, MissingReason, REFUSED_URI, plan_dash};
use ma_testkit::dash::{DashFixture, DashSpec};
use ma_testkit::http::TestServer;

const ALL: DashCopyChoice = DashCopyChoice {
    reps: None,
    audio: true,
    text: true,
    images: true,
};

/// `Location` locale et chaîne de `BaseURL` qui remonte : le MPD copié n'en garde rien.
#[ma_trace::covers("NET.DL.03")]
#[test]
fn run_copy_confines_mpd() {
    let fx = DashFixture::build(&DashSpec::new("dash_template_number"));
    let server = TestServer::start(fx.dir.path().to_path_buf());
    let orig = std::fs::read_to_string(&fx.mpd).unwrap();
    let forged = orig
        .replacen(
            "<Period ",
            "<Location>file:///etc/passwd</Location><Period ",
            1,
        )
        .replacen(
            "<AdaptationSet id=\"1\"",
            "<AdaptationSet id=\"9\" contentType=\"video\"><BaseURL>file:///etc/</BaseURL><BaseURL>../../../etc/</BaseURL><Representation id=\"x\"><BaseURL>passwd</BaseURL></Representation></AdaptationSet><AdaptationSet id=\"1\"",
            1,
        );
    assert_eq!(forged.matches("etc/").count(), 3);
    std::fs::write(&fx.mpd, &forged).unwrap();
    let no = AtomicBool::new(false);
    let url = server.url("manifest.mpd");
    let plan = plan_dash(&client(), &url, &ALL, Names::new(), &no).unwrap();
    // La destination est à deux dossiers sous le dossier du test : une sortie s'y verrait.
    let outer = tempfile::tempdir().unwrap();
    let dest = outer.path().join("un/deux");
    std::fs::create_dir_all(&dest).unwrap();
    let out = copy(&plan, &dest);
    let written = std::fs::read_to_string(&out.manifest).unwrap();
    for bad in ["file:/", "..", "etc/"] {
        assert!(!written.contains(bad), "{bad}\n{written}");
    }
    assert!(written.contains(REFUSED_URI), "{written}");
    assert_eq!(written.lines().count(), forged.lines().count());
    let mut missing = out.missing.iter();
    assert!(
        missing.any(|m| m.reason == MissingReason::Refused),
        "{:?}",
        out.missing
    );
    assert_eq!(received(&out.folder).len(), 21);
    let name = out.folder.file_name().unwrap().to_str().unwrap().to_owned();
    let inside = format!("un/deux/{name}/");
    let all = walk(outer.path());
    assert!(all.iter().all(|f| f.starts_with(&inside)), "{all:?}");
}

/// Destination donnée par un lien suivi de « .. » : résolue une fois, la copie et son manifeste
/// rendu sont sous le chemin réel, sans lien ni « .. ».
#[cfg(unix)]
#[ma_trace::covers("NET.DL.03")]
#[test]
fn run_copy_resolves_the_destination_once() {
    let fx = DashFixture::build(&DashSpec::new("dash_template_number"));
    let server = TestServer::start(fx.dir.path().to_path_buf());
    let no = AtomicBool::new(false);
    let url = server.url("manifest.mpd");
    let plan = plan_dash(&client(), &url, &ALL, Names::new(), &no).unwrap();
    let outer = tempfile::tempdir().unwrap();
    let real = std::fs::canonicalize(outer.path()).unwrap();
    std::fs::create_dir_all(real.join("a/b")).unwrap();
    std::fs::create_dir_all(real.join("a/copies")).unwrap();
    std::os::unix::fs::symlink(real.join("a/b"), real.join("lien")).unwrap();
    let out = copy(&plan, &real.join("lien/../copies"));
    assert_eq!(out.folder.parent().unwrap(), real.join("a/copies"));
    assert_eq!(out.manifest, out.folder.join("manifest.mpd"));
    assert!(out.manifest.is_file());
}

/// L'amorce de fuzz à `@refId`, tirée comme `xtask` l'écrit (octet de tête 7), atteint le raccord des
/// citations : sa source part, une citation reçoit son contenu, l'autre la cite toujours.
#[ma_trace::covers("COPY.PLAY.01")]
#[test]
fn the_refid_seed_reaches_the_relinking() {
    let text = include_str!("../../../fuzz/priming/refid.mpd");
    let base = url::Url::parse("https://h.invalid/p/q/manifeste").unwrap();
    let out = ma_open::ott::copy::rewrite_any(text, &base, true, 7 >> 1).unwrap();
    assert_eq!(
        out.text.matches("<AdaptationSet").count(),
        2,
        "{}",
        out.text
    );
    assert_eq!(out.text.matches("AAAA").count(), 1, "{}", out.text);
    assert_eq!(out.text.matches(" ref=").count(), 1, "{}", out.text);
}
