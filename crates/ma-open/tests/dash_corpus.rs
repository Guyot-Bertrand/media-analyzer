//! Exactitude du corpus DASH (`DASH.CORPUS.01`) : dans une entrée propre, le MPD et les fichiers
//! concordent ; chaque entrée, ouverte et contrôlée contre le serveur de test local, donne
//! exactement les messages `Dash` de ses `[[file.dash_expect]]`. Aucune requête ne sort de la
//! machine.

#[path = "common/dash.rs"]
mod dash;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use ma_core::{Family, Param};
use ma_open::ott::open_dash_manifest;
use ma_open::{FsResolver, Location, Resolver};
use ma_testkit::corpus_file;
use ma_testkit::dash::{DashFixture, DashSpec};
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

/// Heure du contrôle d'un direct : 20 s après le début de `dash_dynamic`.
const NOW: &str = "2026-01-01T00:00:20Z";

/// Messages `Dash` et `Mp4` de `name` : ouverture du MPD, contrôle de fond fini, Representation 0
/// analysée jusqu'au bout ; (identifiant, chemin dans le MPD) et leur compte.
fn measured(name: &str) -> BTreeMap<(String, Option<String>), u64> {
    let env = dash::env_at(DashFixture::build(&DashSpec::new(name)).dir);
    let m = env.manifest();
    let path = |name: &str, v: &Param| match v {
        Param::Text(t) if name == "path" => Some(t.clone()),
        _ => None,
    };
    let mut all = Vec::new();
    for x in m.finding_messages().into_iter().chain(env.control(&m, NOW)) {
        let at = x.params.iter().find_map(|(n, v)| path(n, v));
        all.push((x.family, x.id.to_owned(), at));
    }
    let v = env.indexed(&m, 0);
    for x in dash::stored(&*v) {
        let at = x.params.iter().find_map(|(n, v)| path(n, v));
        all.push((x.family, x.id, at));
    }
    let mut out = BTreeMap::new();
    for (family, id, at) in all {
        if matches!(family, Family::Dash | Family::Mp4) {
            *out.entry((id, at)).or_insert(0) += 1;
        }
    }
    out
}

/// Chaque entrée lève exactement ses `[[file.dash_expect]]` : identifiant, chemin et compte.
#[covers("DASH.CORPUS.01")]
#[test]
fn dash_corpus_messages_exact() {
    let mut wrong = Vec::new();
    for e in ma_testkit::all().iter().filter(|e| e.dash().is_some()) {
        let want: BTreeMap<_, _> = e
            .dash_expects()
            .iter()
            .map(|x| ((x.id.clone(), x.path.clone()), x.count))
            .collect();
        let got = measured(&e.name);
        if got != want {
            wrong.push((e.name.clone(), got, want));
        }
    }
    assert!(wrong.is_empty(), "(entrée, relevés, attendus) : {wrong:#?}");
}
