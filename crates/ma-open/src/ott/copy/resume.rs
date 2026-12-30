//! Copie à reprendre, et balayage des copies interrompues (M8g, `COPY.RESUME.01`, `NET.DL.01`).
//!
//! Une copie se reprend si elle a la même adresse demandée, à l'octet près (identifiants compris), et les
//! mêmes manifestes : [`same_manifests`]. Un MPD en direct n'est jamais repris : ses segments dépendent
//! de l'heure. Le choix se cumule ; rien n'est renommé ni retiré.

use std::collections::{HashMap, HashSet};
use std::io::{self, BufReader};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use ma_io::NetErrorKind;
use url::Url;

use super::dir::CopyDir;
use super::names::{CopyName, LocalName, Names};
use super::run::CopyTarget;
use super::table::{Entry, Head, ManifestLine, Read, Table, TableChoice, Why, read, read_head};
use super::{CopyError, CopyPlan, ManifestKind, Ticker, cancelled, key, net_error, place};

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

/// La copie `head`, dans `path`, est de la même adresse que `plan`, et les manifestes qu'ils ont en commun sont les
/// mêmes : mêmes octets, reçus du même endroit (l'adresse finale, où les URI relatives se résolvent ; sa
/// requête, souvent un jeton, n'y change rien). Jamais pour un MPD en direct.
///
/// # Errors
/// `LostPlaylist` : un manifeste de la copie, demandé par le plan, n'a pas été rendu par le serveur. Rien
/// ne dit s'il a changé : ni reprise, qui le perdrait, ni copie neuve.
pub fn same_manifests(plan: &CopyPlan, path: &Path, head: &Head) -> Result<bool, CopyError> {
    let live = plan.format == ManifestKind::Dash && (plan.live || head.live);
    // Le manifeste demandé est toujours en commun.
    let root = |m: &ManifestLine| key(&m.url) == key(&plan.origin);
    if live
        || plan.format != head.format
        || plan.origin != head.url
        || !head.manifests.iter().any(root)
    {
        return Ok(false);
    }
    let base = |u: &Url| u[..url::Position::AfterPath].to_owned();
    let pages = plan.pages.iter().map(|p| (key(&p.line.url), &p.line));
    let pages: HashMap<&str, &ManifestLine> = pages.collect();
    let mut lost: HashSet<&str> = HashSet::new();
    for m in &head.manifests {
        match pages.get(key(&m.url)) {
            Some(l) if l.sha256 == m.sha256 && base(&l.last) == base(&m.last) => {}
            Some(_) => return Ok(false),
            None => {
                lost.insert(key(&m.url));
            }
        }
    }
    if lost.is_empty() {
        return Ok(true);
    }
    match plan.absent.iter().find(|a| lost.contains(key(&a.url))) {
        Some(a) => {
            let (kind, page) = match &a.why {
                Why::Net(kind) => (kind.clone(), false),
                _ => (NetErrorKind::Protocol, true),
            };
            Err(CopyError::LostPlaylist {
                copy: path.to_owned(),
                net: net_error(kind, &a.url, "manifeste de la copie à reprendre"),
                page,
            })
        }
        // Pas demandé par ce plan ; s'il le couvre, son maître ne le cite pas : une autre copie.
        None => Ok(!plan.choice.covers(&head.choice)),
    }
}

/// Copie à lancer.
#[derive(Debug)]
pub struct Launch {
    pub plan: CopyPlan,
    pub target: CopyTarget,
    /// Octets du plan déjà dans le dossier repris.
    pub present_bytes: u64,
}

/// Forme le plan d'un choix, avec les noms déjà donnés.
pub type Make<'a> = dyn Fn(&TableChoice, Names) -> Result<CopyPlan, CopyError> + 'a;

/// Copie à compléter.
struct Twin {
    path: PathBuf,
    dir: CopyDir,
    table: Table,
    /// Plan de son choix cumulé avec celui demandé, sous ses noms, si le plan demandé ne suffit pas.
    wide: Option<CopyPlan>,
}

/// Copie que complète `plan`, sous `dest` : la plus récente aux mêmes manifestes, ceux du choix cumulé
/// compris. Un choix cumulé hors budget ne se complète pas : `plan` y tient, une autre copie l'aura. Une
/// copie dont une playlist est perdue laisse sa chance aux autres ; faute d'autre, c'est l'erreur.
/// Un choix vide ne cumule rien : la liste ne dépend pas des playlists d'une copie. `names` : le plan doit
/// aussi donner les noms de la copie.
fn twin(
    dest: &Path,
    plan: &CopyPlan,
    names: bool,
    make: &Make<'_>,
    cancel: &AtomicBool,
) -> Result<Option<Twin>, CopyError> {
    let url = &plan.origin;
    let mut lost = None;
    let mut same =
        |plan: &CopyPlan, path: &Path, head: &Head| match same_manifests(plan, path, head) {
            Err(e @ CopyError::LostPlaylist { .. }) => {
                lost.get_or_insert(e);
                Ok(false)
            }
            r => r,
        };
    for c in candidates(dest, url, cancel) {
        go_on(url, cancel)?;
        if !same(plan, &c.path, &c.head)? {
            continue;
        }
        let Some((dir, table)) = whole(&c.path, url, cancel)? else {
            continue;
        };
        let enough = plan.choice.is_empty() || plan.choice.covers(&table.head.choice);
        let wide = if enough && (!names || same_names(plan, &table, cancel)?) {
            None
        } else {
            let names = seeded(&table, url, cancel)?;
            match make(&table.head.choice.union(&plan.choice), names) {
                Ok(wide)
                    if same(&wide, &c.path, &table.head)?
                        && wide.choice.covers(&table.head.choice) =>
                {
                    Some(wide)
                }
                Ok(_) | Err(CopyError::ManifestBudget { .. }) => continue,
                Err(e) => return Err(e),
            }
        };
        return Ok(Some(Twin {
            path: c.path,
            dir,
            table,
            wide,
        }));
    }
    go_on(url, cancel)?;
    lost.map_or(Ok(None), Err)
}

fn go_on(url: &Url, cancel: &AtomicBool) -> Result<(), CopyError> {
    if cancel.load(Ordering::SeqCst) {
        return Err(cancelled(url));
    }
    Ok(())
}

/// Plan de la copie de `url` et son dossier sous `dest` : la copie la plus récente aux mêmes manifestes,
/// complétée, ou un dossier neuf `name`. `make` lit les manifestes et forme le plan ; appelé de nouveau
/// si la copie à reprendre a d'autres choix ou d'autres noms. Le verrou est pris par
/// [`super::run_copy`] : une copie en cours d'écriture ailleurs y est `Busy`, jamais doublée.
///
/// # Errors
/// Celles de `make` et de [`same_manifests`] ; `Net` de genre `Cancelled` si `cancel` est levé ; `Io` :
/// `dest` illisible.
pub fn launch(
    dest: &Path,
    url: &Url,
    choice: &TableChoice,
    name: &CopyName,
    make: &Make<'_>,
    cancel: &AtomicBool,
) -> Result<Launch, CopyError> {
    let dest = place::resolved(dest).map_err(CopyError::Io)?;
    let plan = make(choice, Names::new())?;
    go_on(url, cancel)?;
    let Some(found) = twin(&dest, &plan, true, make, cancel)? else {
        return Ok(Launch {
            plan,
            target: CopyTarget::New(name.clone()),
            present_bytes: 0,
        });
    };
    let plan = found.wide.unwrap_or(plan);
    let present_bytes = present(&found.dir, &plan, &found.table, cancel)?;
    Ok(Launch {
        plan,
        target: CopyTarget::Existing(found.path),
        present_bytes,
    })
}

/// Fichier dont la lecture échoue dès que le jeton est levé : une table, longue, le suit ainsi.
pub(super) struct Watched<'a, R>(pub R, pub &'a AtomicBool);

impl<R: io::Read> io::Read for Watched<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.1.load(Ordering::Relaxed) {
            return Err(io::Error::other("annulé"));
        }
        self.0.read(buf)
    }
}

/// Dossier où irait une copie.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    /// Chemin complet, sous la destination résolue.
    pub path: PathBuf,
    /// Nom à donner à [`launch`] : celui du dossier, sauf une copie à reprendre dont le nom n'est pas de
    /// l'alphabet ; c'est alors celui qu'aurait une copie neuve.
    pub name: CopyName,
    /// Copie à compléter ; sinon le dossier n'existe pas encore.
    pub resumed: bool,
}

/// Dossier que prendrait [`launch`] pour la copie `plan`, sans rien créer. `make` : comme pour
/// [`launch`], appelé si la copie à reprendre a d'autres choix.
///
/// # Errors
/// Celles de [`launch`].
pub fn folder(
    dest: &Path,
    plan: &CopyPlan,
    name: &CopyName,
    make: &Make<'_>,
    cancel: &AtomicBool,
) -> Result<Folder, CopyError> {
    let dest = place::resolved(dest).map_err(CopyError::Io)?;
    let free = || CopyDir::free_name(&dest, name);
    if let Some(found) = twin(&dest, plan, false, make, cancel)? {
        let own = found.path.file_name().and_then(|n| n.to_str());
        return Ok(Folder {
            name: own.and_then(CopyName::parse).map_or_else(free, Ok)?,
            path: found.path,
            resumed: true,
        });
    }
    let name = free()?;
    Ok(Folder {
        path: dest.join(name.as_str()),
        name,
        resumed: false,
    })
}

/// Dossier `path` et sa table entière, si elle est valide.
fn whole(
    path: &Path,
    url: &Url,
    cancel: &AtomicBool,
) -> Result<Option<(CopyDir, Table)>, CopyError> {
    let Ok(dir) = CopyDir::open(path) else {
        return Ok(None);
    };
    let Ok(file) = dir.read_table() else {
        return Ok(None);
    };
    let table = read(BufReader::new(Watched(file, cancel)));
    go_on(url, cancel)?;
    Ok(match table {
        Read::Good(table) => Some((dir, table)),
        Read::Bad(_) | Read::NotATable => None,
    })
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

fn seeded(table: &Table, url: &Url, cancel: &AtomicBool) -> Result<Names, CopyError> {
    let mut ticker = Ticker { n: 0, cancel };
    let all = named(table).take_while(|_| !ticker.tick());
    let names = Names::seeded(all.map(|(u, n)| (u.clone(), n.clone())));
    go_on(url, cancel)?;
    Ok(names)
}

/// Le plan donne à chaque adresse de la table un nom qu'elle a déjà, et n'en prend aucun à une autre.
fn same_names(plan: &CopyPlan, table: &Table, cancel: &AtomicBool) -> Result<bool, CopyError> {
    let mut ticker = Ticker { n: 0, cancel };
    let mut urls: HashSet<&str> = HashSet::new();
    let owners: HashMap<&LocalName, &str> = named(table)
        .take_while(|_| !ticker.tick())
        .map(|(u, n)| {
            urls.insert(key(u));
            (n, key(u))
        })
        .collect();
    let items = plan.items.iter().map(|i| (&i.name, &i.url));
    let absent = plan.absent.iter().map(|a| (&a.name, &a.url));
    let same = items.chain(absent).all(|(n, u)| {
        !ticker.tick()
            && match owners.get(n) {
                Some(owner) => *owner == key(u),
                None => !urls.contains(key(u)),
            }
    });
    // Parcours coupés : leur réponse ne vaut rien.
    go_on(&plan.origin, cancel)?;
    Ok(same)
}

/// Octets des ressources du plan que la table cite et dont le fichier est là ; abîmé, il est à recevoir de
/// nouveau, et ne compte pas.
fn present(
    dir: &CopyDir,
    plan: &CopyPlan,
    table: &Table,
    cancel: &AtomicBool,
) -> Result<u64, CopyError> {
    let known: HashMap<_, _> = table
        .entries
        .iter()
        .filter_map(|e| match e {
            Entry::Copied { local, len, .. } => Some((local, Some(*len))),
            Entry::Absent { local, .. } | Entry::Expected { local, .. } => Some((local, None)),
            Entry::Remote { .. } | Entry::Uncopiable { .. } | Entry::Foreign { .. } => None,
        })
        .collect();
    let mut ticker = Ticker { n: 0, cancel };
    let mut sum = 0u64;
    for item in &plan.items {
        if ticker.tick() {
            return Err(cancelled(&plan.origin));
        }
        let Some(noted) = known.get(&item.name) else {
            continue;
        };
        if let Ok(m) = dir.read(&item.name).and_then(|f| Ok(f.metadata()?))
            && noted.is_none_or(|n| n == m.len())
        {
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

#[cfg(test)]
mod tests {
    use super::super::CopyChoice;
    use super::super::table::write;
    use super::*;
    use ma_dash::DateTime;

    fn is_cancelled<T>(r: Result<T, CopyError>) -> bool {
        matches!(r, Err(CopyError::Net(e)) if e.kind == NetErrorKind::Cancelled)
    }

    /// La table d'une longue copie se lit et se parcourt sous le jeton : levé, rien n'en est conclu.
    #[ma_trace::covers("COPY.RESUME.01")]
    #[test]
    fn a_long_table_follows_the_token() {
        let url = Url::parse("http://exemple.invalid/m.m3u8").unwrap();
        let entries = (1..=5000).map(|k| Entry::Expected {
            local: LocalName::parse(&format!("v1/seg-{k:05}.ts")).unwrap(),
            url: url.join(&format!("{k}.ts")).unwrap(),
        });
        let table = Table {
            head: Head {
                done: false,
                format: ManifestKind::Hls,
                url: url.clone(),
                at: DateTime { unix_ns: 0 },
                live: false,
                choice: TableChoice::Hls(CopyChoice::default()),
                manifests: Vec::new(),
            },
            entries: entries.collect(),
        };
        let dir = tempfile::tempdir().unwrap();
        let file = std::fs::File::create(dir.path().join(super::super::table::TABLE)).unwrap();
        write(&table, file).unwrap();
        for raised in [false, true] {
            let cancel = AtomicBool::new(raised);
            let read = whole(dir.path(), &url, &cancel);
            let names = seeded(&table, &url, &cancel);
            if raised {
                assert!(is_cancelled(read) && is_cancelled(names));
            } else {
                assert_eq!(read.unwrap().expect("table").1, table);
                assert!(names.is_ok());
            }
        }
    }
}
