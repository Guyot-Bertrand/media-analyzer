//! Copies faites par `run_copy` dans les essais, et leur ouverture par leur table.
#![allow(dead_code)] // chaque essai n'en prend qu'une partie

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use ma_net::{HttpClient, HttpConfig};
use ma_open::ott::copy::names::{CopyDate, CopyName};
use ma_open::ott::copy::open::{CopyResolver, Found, find};
use ma_open::ott::copy::table::{Read, TABLE, Table, read};
use ma_open::ott::copy::{
    CopyBudget, CopyError, CopyOutcome, CopyPlan, CopyProgress, CopyTarget, run_copy,
};
use ma_open::ott::{NET_CONNECTIONS, NetResolver, OttManifest, open_dash_manifest, open_manifest};
use ma_open::{FsResolver, Location, OpenError, Resolver};
use url::Url;

/// Budget d'octets sans effet (copies de quelques Mio).
pub const NO_LIMIT: u64 = 1 << 40;

pub fn client() -> HttpClient {
    HttpClient::new(HttpConfig::default()).unwrap()
}

/// Dossier neuf au nom de l'hôte de `url`.
pub fn fresh(url: &Url) -> CopyTarget {
    CopyTarget::New(CopyName::new(url, &CopyDate::parse("2026-12-30").unwrap()))
}

pub fn copy(plan: &CopyPlan, dest: &Path) -> CopyOutcome {
    try_copy(plan, dest, NO_LIMIT).expect("copie")
}

pub fn try_copy(plan: &CopyPlan, dest: &Path, budget: u64) -> Result<CopyOutcome, CopyError> {
    let new = fresh(&plan.origin);
    let none = AtomicBool::new(false);
    copy_with(plan, dest, &new, NET_CONNECTIONS, &budget, &none, &|_| {})
}

/// Copie `folder`, complétée ou reprise.
pub fn again(plan: &CopyPlan, folder: &Path, budget: u64) -> Result<CopyOutcome, CopyError> {
    let old = CopyTarget::Existing(folder.to_owned());
    let (dest, none) = (folder.parent().unwrap(), AtomicBool::new(false));
    copy_with(plan, dest, &old, NET_CONNECTIONS, &budget, &none, &|_| {})
}

pub fn copy_with(
    plan: &CopyPlan,
    dest: &Path,
    target: &CopyTarget,
    connections: usize,
    budget: &dyn CopyBudget,
    cancel: &AtomicBool,
    progress: &(dyn Fn(CopyProgress) + Sync),
) -> Result<CopyOutcome, CopyError> {
    run_copy(
        &client(),
        plan,
        dest,
        target,
        connections,
        budget,
        cancel,
        progress,
    )
}

/// Le seul dossier que contient `dest` : celui d'une copie qui n'a pas fini.
pub fn only_folder(dest: &Path) -> PathBuf {
    let all: Vec<_> = std::fs::read_dir(dest).unwrap().collect();
    assert_eq!(all.len(), 1, "{all:?}");
    all[0].as_ref().unwrap().path()
}

/// Fichiers sous `dir`, relatifs à lui, triés, « / » compris.
pub fn walk(dir: &Path) -> Vec<String> {
    let (mut out, mut stack) = (Vec::new(), vec![dir.to_path_buf()]);
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let e = e.unwrap();
            if e.file_type().unwrap().is_dir() {
                stack.push(e.path());
            } else {
                let p = e.path();
                out.push(p.strip_prefix(dir).unwrap().to_str().unwrap().to_owned());
            }
        }
    }
    out.sort();
    out
}

/// Ressources reçues sous `dir` : ni manifestes, ni originaux, ni table, ni verrou.
pub fn received(dir: &Path) -> Vec<String> {
    let mut all = walk(dir);
    all.retain(|f| {
        let manifest = f.contains(".m3u8") || f.contains(".mpd");
        !(manifest || f == TABLE || f == ".verrou")
    });
    all
}

pub fn table(folder: &Path) -> Table {
    let file = std::fs::File::open(folder.join(TABLE)).unwrap();
    match read(std::io::BufReader::new(file)) {
        Read::Good(t) => t,
        other => panic!("{other:?}"),
    }
}

/// Copie de manifeste `path`, ouverte par sa table, et son résolveur.
pub fn opened(path: &Path) -> Result<(Arc<OttManifest>, Arc<dyn Resolver>), OpenError> {
    let Found::Copy(copy) = find(path).expect("table lue") else {
        panic!("copie attendue : {}", path.display());
    };
    let dash = copy.head.format == ma_open::ott::copy::ManifestKind::Dash;
    let net = NetResolver::remote(
        Arc::new(client()),
        Arc::new(AtomicBool::new(false)),
        Arc::new(FsResolver),
    );
    let r: Arc<dyn Resolver> = Arc::new(CopyResolver::new(copy, net));
    let (loc, no) = (Location::File(path.to_owned()), AtomicBool::new(false));
    let m = if dash {
        open_dash_manifest(&loc, &r, &no)
    } else {
        open_manifest(&loc, &r, &no)
    }?;
    Ok((m, r))
}
