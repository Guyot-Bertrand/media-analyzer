//! Copie à reprendre, et balayage des copies interrompues (M8g, `COPY.RESUME.01`, `NET.DL.01`).
//!
//! Une copie se reprend si elle a la même adresse demandée, à l'octet près (identifiants compris), et les
//! mêmes manifestes : [`same_manifests`]. Un MPD en direct n'est jamais repris : ses segments dépendent
//! de l'heure. Le choix se cumule ; rien n'est renommé ni retiré.

use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use url::Url;

use super::dir::CopyDir;
use super::names::{CopyName, LocalName, Names};
use super::run::CopyTarget;
use super::table::{Entry, Head, Read, Table, TableChoice, read, read_head};
use super::{CopyError, CopyPlan, ManifestKind, Ticker, cancelled, key, place};

/// Dossiers d'une destination examinés au plus.
const MAX_FOLDERS: usize = 10_000;
/// Entrées d'une destination lues au plus.
const MAX_ENTRIES: usize = 100_000;

/// Copie de la même adresse, trouvée dans la destination.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub path: PathBuf,
    pub head: Head,
}

/// Sous-dossiers directs de `dest`, sans les liens.
fn folders(dest: &Path) -> impl Iterator<Item = PathBuf> {
    let entries = std::fs::read_dir(dest).into_iter().flatten();
    entries
        .take(MAX_ENTRIES)
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .take(MAX_FOLDERS)
        .map(|e| e.path())
}

/// Copies de `url` au premier étage de `dest`, la plus récente d'abord ; seuls les en-têtes sont lus. Un
/// dossier renommé vers un chemin que d'autres lecteurs liraient mal n'en est pas. Liste incomplète si
/// `cancel` est levé.
#[must_use]
pub fn candidates(dest: &Path, url: &Url, cancel: &AtomicBool) -> Vec<Candidate> {
    let mut found: Vec<Candidate> = folders(dest)
        .take_while(|_| !cancel.load(Ordering::SeqCst))
        .filter_map(|path| {
            let table = CopyDir::open(&path).ok()?.read_table().ok()?;
            let Read::Good(head) = read_head(BufReader::new(table)) else {
                return None;
            };
            let same = head.url == *url && place::check(head.format, &path).is_ok();
            same.then_some(Candidate { path, head })
        })
        .collect();
    found.sort_by(|a, b| {
        let newest = b.head.at.unix_ns.cmp(&a.head.at.unix_ns);
        newest.then_with(|| a.path.cmp(&b.path))
    });
    found
}

/// La copie `head` est de la même adresse que `plan`, et les manifestes qu'ils ont en commun sont les
/// mêmes : mêmes octets, reçus du même endroit (l'adresse finale, où les URI relatives se résolvent ; sa
/// requête, souvent un jeton, n'y change rien). Jamais pour un MPD en direct.
#[must_use]
pub fn same_manifests(plan: &CopyPlan, head: &Head) -> bool {
    let live = plan.format == ManifestKind::Dash && (plan.live || head.live);
    let base = |u: &Url| u[..url::Position::AfterPath].to_owned();
    let same = |m: &super::ManifestLine| {
        let twin = plan.pages.iter().map(|p| &p.line);
        let mut twin = twin.filter(|l| key(&l.url) == key(&m.url));
        twin.all(|l| l.sha256 == m.sha256 && base(&l.last) == base(&m.last))
    };
    // Le manifeste demandé est toujours en commun.
    let root = |m: &super::ManifestLine| key(&m.url) == key(&plan.origin);
    !live
        && plan.format == head.format
        && plan.origin == head.url
        && head.manifests.iter().any(root)
        && head.manifests.iter().all(same)
}

/// Copie à lancer.
#[derive(Debug)]
pub struct Launch {
    pub plan: CopyPlan,
    pub target: CopyTarget,
    /// Octets du plan déjà dans le dossier repris.
    pub present_bytes: u64,
}

/// Plan de la copie de `url` et son dossier sous `dest` : la copie la plus récente aux mêmes manifestes,
/// complétée, ou un dossier neuf `name`. `make` lit les manifestes et forme le plan d'un choix, avec les
/// noms déjà donnés ; appelé de nouveau si la copie à reprendre a d'autres choix ou d'autres noms. Si les
/// manifestes changent entre les deux lectures, la copie est neuve. Le verrou est pris par
/// [`super::run_copy`] : une copie en cours d'écriture ailleurs y est `Busy`, jamais doublée.
///
/// # Errors
/// Celles de `make` ; `Net` de genre `Cancelled` si `cancel` est levé ; `Io` : `dest` illisible.
pub fn launch(
    dest: &Path,
    url: &Url,
    choice: &TableChoice,
    name: &CopyName,
    make: &dyn Fn(&TableChoice, Names) -> Result<CopyPlan, CopyError>,
    cancel: &AtomicBool,
) -> Result<Launch, CopyError> {
    let dest = place::resolved(dest).map_err(CopyError::Io)?;
    let plan = make(choice, Names::new())?;
    let go_on = || {
        if cancel.load(Ordering::SeqCst) {
            return Err(cancelled(url));
        }
        Ok(())
    };
    for c in candidates(&dest, url, cancel) {
        go_on()?;
        if !same_manifests(&plan, &c.head) {
            continue;
        }
        let Some((dir, table)) = whole(&c.path) else {
            continue;
        };
        let fits = plan.choice.covers(&table.head.choice) && same_names(&plan, &table);
        let plan = if fits {
            plan
        } else {
            let wide = make(&table.head.choice.union(&plan.choice), seeded(&table))?;
            if !same_manifests(&wide, &table.head) || !wide.choice.covers(&table.head.choice) {
                go_on()?;
                return Ok(new(plan, name));
            }
            wide
        };
        let present_bytes = present(&dir, &plan, &table, cancel)?;
        return Ok(Launch {
            plan,
            target: CopyTarget::Existing(c.path),
            present_bytes,
        });
    }
    go_on()?;
    Ok(new(plan, name))
}

fn new(plan: CopyPlan, name: &CopyName) -> Launch {
    Launch {
        plan,
        target: CopyTarget::New(name.clone()),
        present_bytes: 0,
    }
}

/// Dossier `path` et sa table entière, si elle est valide.
fn whole(path: &Path) -> Option<(CopyDir, Table)> {
    let dir = CopyDir::open(path).ok()?;
    match read(BufReader::new(dir.read_table().ok()?)) {
        Read::Good(table) => Some((dir, table)),
        Read::Bad(_) | Read::NotATable => None,
    }
}

/// Noms que donne la table, avec leur adresse.
fn named(table: &Table) -> impl Iterator<Item = (&Url, &LocalName)> {
    table.entries.iter().filter_map(|e| match e {
        Entry::Copied { local, url, .. }
        | Entry::Absent { local, url, .. }
        | Entry::Expected { local, url } => Some((url, local)),
        Entry::Remote { .. } | Entry::Uncopiable { .. } | Entry::Foreign { .. } => None,
    })
}

fn seeded(table: &Table) -> Names {
    Names::seeded(named(table).map(|(u, n)| (u.clone(), n.clone())))
}

/// Le plan donne à chaque adresse de la table un nom qu'elle a déjà, et n'en prend aucun à une autre.
fn same_names(plan: &CopyPlan, table: &Table) -> bool {
    use std::collections::{HashMap, HashSet};
    let mut urls: HashSet<&str> = HashSet::new();
    let owners: HashMap<&LocalName, &str> = named(table)
        .map(|(u, n)| {
            urls.insert(key(u));
            (n, key(u))
        })
        .collect();
    let items = plan.items.iter().map(|i| (&i.name, &i.url));
    let absent = plan.absent.iter().map(|a| (&a.name, &a.url));
    items.chain(absent).all(|(n, u)| match owners.get(n) {
        Some(owner) => *owner == key(u),
        None => !urls.contains(key(u)),
    })
}

/// Octets des ressources du plan que la table cite et dont le fichier est là.
fn present(
    dir: &CopyDir,
    plan: &CopyPlan,
    table: &Table,
    cancel: &AtomicBool,
) -> Result<u64, CopyError> {
    let known: std::collections::HashSet<_> = named(table).map(|(_, n)| n).collect();
    let mut ticker = Ticker { n: 0, cancel };
    let mut sum = 0u64;
    for item in plan.items.iter().filter(|i| known.contains(&i.name)) {
        if ticker.tick() {
            return Err(cancelled(&plan.origin));
        }
        if let Ok(m) = dir.read(&item.name).and_then(|f| Ok(f.metadata()?)) {
            sum = sum.saturating_add(m.len());
        }
    }
    Ok(sum)
}

/// Au lancement de l'application, après [`super::sweep_dead_parts`] sur `dest` : retire les fichiers
/// partiels d'instances disparues à la racine de chaque copie de `dest`. Une copie est un sous-dossier
/// direct, jamais un lien, dont la table est valide ; une copie qui s'écrit est laissée. Toute erreur est
/// ignorée.
pub fn sweep_copies(dest: &Path) {
    for path in folders(dest) {
        // La table n'est lue que s'il y a quelque chose à retirer.
        if let Ok(dir) = CopyDir::open(&path)
            && dir.sweep(None, true)
            && !dir.held()
            && dir
                .read_table()
                .is_ok_and(|t| matches!(read(BufReader::new(t)), Read::Good(_)))
        {
            dir.sweep(None, false);
        }
    }
}
