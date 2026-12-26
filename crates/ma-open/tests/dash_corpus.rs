//! Exactitude du corpus DASH (`DASH.CORPUS.01`) : dans une entrée propre, le MPD et les fichiers
//! concordent.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use ma_open::ott::open_dash_manifest;
use ma_open::{FsResolver, Location, Resolver};
use ma_testkit::corpus_file;
use ma_trace::covers;

/// Fichiers de `dir`, sous-dossiers compris, sauf le MPD.
fn files(dir: &Path, out: &mut BTreeSet<PathBuf>) {
    for d in std::fs::read_dir(dir).unwrap() {
        let p = d.unwrap().path();
        if p.is_dir() {
            files(&p, out);
        } else if p.extension().is_none_or(|x| x != "mpd") {
            out.insert(p);
        }
    }
}

/// Fichiers que désigne le MPD de l'entrée `name` : inits, segments, fichiers `SegmentBase`.
fn addressed(name: &str) -> BTreeSet<PathBuf> {
    let resolver: Arc<dyn Resolver> = Arc::new(FsResolver);
    let m = open_dash_manifest(
        &Location::File(corpus_file(name)),
        &resolver,
        &AtomicBool::new(false),
    )
    .unwrap();
    let d = m.dash().unwrap();
    let mut out = BTreeSet::new();
    for &r in d.variant_reps.iter().chain(&d.rendition_reps) {
        let segs = d.segments(r).unwrap();
        let urls = segs.init().map(|(u, _)| u).into_iter();
        let urls = urls.chain(segs.file()).chain(segs.iter().map(|s| s.uri));
        out.extend(urls.map(|u| u.to_file_path().unwrap()));
    }
    out
}

/// Une entrée propre n'a ni segment déclaré sans fichier, ni fichier hors du MPD. `dash_faults` a
/// son segment retiré, `dash_dynamic` ceux d'avant et d'après sa fenêtre.
#[covers("DASH.CORPUS.01")]
#[test]
fn clean_entries_match_their_files() {
    let mut wrong = Vec::new();
    for e in ma_testkit::all().iter().filter(|e| e.dash().is_some()) {
        let (want, mut have) = (addressed(&e.name), BTreeSet::new());
        files(corpus_file(&e.name).parent().unwrap(), &mut have);
        let short = |p: &PathBuf| p.file_name().unwrap().to_string_lossy().into_owned();
        let missing: Vec<_> = want.difference(&have).map(short).collect();
        let extra: Vec<_> = have.difference(&want).map(short).collect();
        let (missing_ok, extra_ok) = match e.name.as_str() {
            "dash_faults" => (missing == ["seg-0-3.m4s"], extra.is_empty()),
            // Fenêtre : 6 à 10.
            "dash_dynamic" => (missing.is_empty(), !extra.is_empty()),
            _ => (missing.is_empty(), extra.is_empty()),
        };
        if !missing_ok || !extra_ok {
            wrong.push((e.name.clone(), missing, extra));
        }
    }
    assert!(
        wrong.is_empty(),
        "(entrée, sans fichier, hors du MPD) : {wrong:#?}"
    );
}
