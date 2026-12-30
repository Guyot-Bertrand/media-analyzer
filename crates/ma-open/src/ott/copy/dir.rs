//! Dossier d'une copie locale, confiné par descripteur (M8g, `COPY.SAFE.01`) : toute lecture,
//! écriture, renommage et suppression part du dossier ouvert, refuse les liens et n'en sort pas. Un
//! lien posé par un autre programme, même entre un contrôle et l'usage, n'est jamais suivi.
//!
//! Deux moyens ([`Confinement`]) : `openat2` du noyau, ou, là où il manque, `openat` sans suivre de
//! lien, un étage à la fois (un [`LocalName`] en a deux au plus). Limites : le repli ne voit pas un
//! montage du même système de fichiers, ni celui d'un fichier seul ; aucun des deux ne distingue un
//! lien dur. Un sous-dossier déplacé pendant une écriture la reçoit là où il est ; le fichier en est
//! retiré et l'opération échoue. Remplacer un fichier vu au contrôle remplace ce qui en tient la place à
//! l'instant du renommage : le noyau n'offre pas de remplacement conditionnel ([`CopyDir::commit`]).

use std::fs::{File, TryLockError};
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};

use rustix::fs::{
    AtFlags, Dir, FileType, Mode, OFlags, RenameFlags, ResolveFlags, Stat, StatxAttributes,
    StatxFlags, fstat, linkat, mkdirat, openat, openat2, renameat, renameat_with, statat, statx,
    unlinkat,
};
use rustix::io::{Errno, retry_on_intr};

use super::names::{CopyName, LocalName};
use super::table::TABLE;
use super::{CREATE_ATTEMPTS, MAX_SWEPT_ENTRIES, abandoned, orphan_pid, part_name};

/// Fichier verrouillé tant qu'une copie s'écrit, et son journal ([`super::journal`]) ; gardé ensuite.
const LOCK: &str = ".verrou";
/// Noms essayés au plus par [`CopyDir::create`].
const MAX_NUMBERED: usize = 10_000;

/// Moyen de rester dans le dossier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confinement {
    /// `openat2` : le noyau refuse liens, sorties et montages.
    Kernel,
    /// `openat` sans suivre de lien, étage par étage, sur le même système de fichiers.
    Walk,
}

/// Façon de donner un nom sans rien remplacer, de la plus sûre à la moins sûre.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Naming {
    /// `RENAME_NOREPLACE`.
    Exclusive,
    /// Lien dur, puis suppression du nom partiel.
    HardLink,
    /// Contrôle puis renommage, sous le verrou de la copie : un autre programme peut encore créer
    /// le fichier entre les deux.
    #[cfg_attr(not(test), expect(dead_code))] // premier moyen essayé dans les seuls essais
    Checked,
}

/// Échec d'une opération dans le dossier d'une copie ; les chemins sont ceux à montrer.
#[derive(Debug)]
pub enum DirError {
    /// `path` est un lien ; `outside` : il mène hors de la copie (un lien sans cible lisible n'est
    /// pas dit « hors »).
    Link { path: PathBuf, outside: bool },
    /// `path` est déjà pris, ou n'est pas un fichier ordinaire ; `folder` : c'est un dossier.
    Occupied { path: PathBuf, folder: bool },
    /// `path` est sur un autre système de fichiers : un montage posé dans la copie.
    Mount { path: PathBuf },
    /// La copie `path` est en cours d'écriture par une autre instance.
    Busy { path: PathBuf },
    /// Toute autre erreur, dont un fichier absent (`NotFound`).
    Io(io::Error),
}

impl From<io::Error> for DirError {
    fn from(e: io::Error) -> Self {
        DirError::Io(e)
    }
}

impl From<Errno> for DirError {
    fn from(e: Errno) -> Self {
        DirError::Io(e.into())
    }
}

/// Dossier d'une copie, tenu ouvert.
pub struct CopyDir {
    root: Arc<OwnedFd>,
    /// Système de fichiers du dossier.
    dev: u64,
    shown: PathBuf,
    how: Confinement,
    naming: Naming,
    /// Fichier de verrou que ce [`CopyDir`] a créé lui-même, tenu ouvert : son inœud ne peut pas
    /// resservir à un autre.
    lock: OnceLock<OwnedFd>,
    /// Appelé entre le contrôle d'un emplacement et son usage.
    #[cfg(test)]
    hook: Option<Box<dyn Fn() + Send + Sync>>,
    /// Appelé entre le renommage de [`CopyDir::commit`] et la relecture du nom.
    #[cfg(test)]
    placed_hook: Option<Box<dyn Fn() + Send + Sync>>,
    /// Appelé juste après un lien dur : les essais y donnent au fichier un autre inœud.
    #[cfg(test)]
    linked_hook: Option<Box<dyn Fn() + Send + Sync>>,
}

/// Verrou d'une copie, rendu à sa destruction.
#[derive(Debug)]
pub struct CopyLock {
    file: File,
}

/// Fichier partiel, verrouillé, à la racine de la copie ; supprimé s'il n'est pas validé par
/// [`CopyDir::commit`].
pub struct Part {
    root: Arc<OwnedFd>,
    name: String,
    file: File,
    shown: PathBuf,
    placed: bool,
}

impl Part {
    #[must_use]
    pub fn file(&self) -> &File {
        &self.file
    }

    pub fn file_mut(&mut self) -> &mut File {
        &mut self.file
    }

    /// Chemin montré : celui des appels à [`super::CopyBudget`].
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.shown
    }

    /// Vrai si le nom partiel désigne encore ce fichier.
    fn named(&self) -> bool {
        same(&self.root, &self.name, &self.file)
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        if !self.placed {
            unlink_ours(&self.root, &self.name, &self.file);
        }
    }
}

/// Vrai si `name`, dans `at`, est `file` lui-même (jamais à travers un lien).
fn same(at: &OwnedFd, name: &str, file: &File) -> bool {
    match (statat(at, name, AtFlags::SYMLINK_NOFOLLOW), file.metadata()) {
        (Ok(a), Ok(b)) => a.st_dev == b.dev() && a.st_ino == b.ino(),
        _ => false,
    }
}

/// Supprime `name`, dans `at`, s'il est encore `file`. Un autre programme peut l'échanger entre ce
/// contrôle et la suppression, et c'est alors son fichier (ou son lien, jamais la cible) qui est
/// supprimé : le noyau n'offre pas de suppression conditionnelle.
fn unlink_ours(at: &OwnedFd, name: &str, file: &File) {
    if same(at, name, file) {
        let _ = unlinkat(at, name, AtFlags::empty());
    }
}

/// Vrai si l'échec `e` d'une relecture dit que le nom ne mène pas au fichier posé.
/// Une panne (trop de fichiers ouverts, disque) ne le dit pas.
fn misplaced(e: &DirError) -> bool {
    match e {
        DirError::Link { .. } | DirError::Occupied { .. } | DirError::Mount { .. } => true,
        DirError::Busy { .. } => false,
        DirError::Io(e) => matches!(Errno::from_io_error(e), Some(Errno::NOENT | Errno::XDEV)),
    }
}

/// Système de fichiers et inœud.
type Identity = (u64, u64);

/// Fichier que [`CopyDir::commit`] vient de poser : [`CopyDir::discard`] ne supprime que lui.
#[derive(Debug)]
pub struct Placed {
    name: String,
    id: Identity,
    /// Taille et date de changement : un autre fichier peut recevoir l'inœud d'un fichier supprimé.
    state: [i128; 3],
}

fn state(s: &Stat) -> [i128; 3] {
    [s.st_size.into(), s.st_ctime.into(), s.st_ctime_nsec.into()]
}

/// Supprime `name`, dans `at`, si c'est encore `file` ; même limite qu'[`unlink_ours`].
fn unlink_placed(at: &OwnedFd, name: &str, file: &Placed) {
    let same = |s: &Stat| identity(s) == file.id && state(s) == file.state;
    if statat(at, name, AtFlags::SYMLINK_NOFOLLOW).is_ok_and(|s| same(&s)) {
        let _ = unlinkat(at, name, AtFlags::empty());
    }
}

fn identity(s: &Stat) -> Identity {
    (s.st_dev, s.st_ino)
}

/// Nature de `name` dans `at`, lien compris ; `None` : absent.
fn kind_of(at: &OwnedFd, name: &str) -> Result<Option<FileType>, Errno> {
    match statat(at, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(s) => Ok(Some(FileType::from_raw_mode(s.st_mode))),
        Err(Errno::NOENT) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Donne à `each` chaque nom de `at` et sa nature, tant qu'il rend vrai.
fn list(at: &OwnedFd, mut each: impl FnMut(String, FileType) -> bool) -> Result<(), DirError> {
    for entry in Dir::read_from(at)? {
        let entry = entry?;
        let name = entry.file_name();
        if matches!(name.to_bytes(), b"." | b"..") {
            continue;
        }
        let kind = match entry.file_type() {
            // Certains systèmes de fichiers ne la donnent pas en listant.
            FileType::Unknown => match statat(at, name, AtFlags::SYMLINK_NOFOLLOW) {
                Ok(s) => FileType::from_raw_mode(s.st_mode),
                Err(Errno::NOENT) => continue,
                Err(e) => return Err(e.into()),
            },
            kind => kind,
        };
        if !each(name.to_string_lossy().into_owned(), kind) {
            break;
        }
    }
    Ok(())
}

/// Sous-dossier qu'une copie fabrique : « origine », ou une lettre de groupe et son rang.
fn made_here(folder: &str) -> bool {
    folder == "origine"
        || folder
            .strip_prefix(['v', 'a', 'i', 't', 'm', 'o'])
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// `openat2` dans `at`, sans lien, sortie ni montage.
fn confined(at: &OwnedFd, name: &str, flags: OFlags, mode: Mode) -> Result<OwnedFd, Errno> {
    let resolve = ResolveFlags::BENEATH
        | ResolveFlags::NO_SYMLINKS
        | ResolveFlags::NO_MAGICLINKS
        | ResolveFlags::NO_XDEV;
    openat2(at, name, flags, mode, resolve)
}

const FOLDER: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

impl CopyDir {
    /// Crée dans `dest` (dossier existant, déjà résolu : ses liens sont ceux de l'utilisateur) le
    /// dossier `wanted`, ou « -2 », « -3 »… si le nom est pris, par quoi que ce soit ; rend le nom
    /// retenu.
    ///
    /// # Errors
    /// `Io` : `dest` absent ou protégé, ou aucun nom libre ; `Link` : le dossier créé a été remplacé
    /// aussitôt par un lien ; `Occupied` : par un dossier qui n'est pas vide.
    pub fn create(dest: &Path, wanted: &CopyName) -> Result<(CopyDir, CopyName), DirError> {
        CopyDir::create_then(dest, wanted, |_| {})
    }

    /// [`CopyDir::create`] ; `made` est appelé entre la création du dossier et son ouverture, où les
    /// essais le remplacent.
    fn create_then(
        dest: &Path,
        wanted: &CopyName,
        made: impl Fn(&Path),
    ) -> Result<(CopyDir, CopyName), DirError> {
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
        let parent = retry_on_intr(|| rustix::fs::open(dest, flags, Mode::empty()))?;
        for name in wanted.tries().take(MAX_NUMBERED) {
            match mkdirat(&parent, name.as_str(), Mode::from_raw_mode(0o777)) {
                Ok(()) => {
                    let shown = dest.join(name.as_str());
                    made(&shown);
                    let dir = CopyDir::enter_root(&parent, name.as_str(), shown.clone())
                        .inspect_err(|_| {
                            // Ne retire qu'un dossier vide, jamais un lien ni ce qu'un autre a mis là.
                            let _ = unlinkat(&parent, name.as_str(), AtFlags::REMOVEDIR);
                        })?;
                    let mut empty = true;
                    list(&dir.root, |_, _| {
                        empty = false;
                        false
                    })?;
                    if !empty {
                        return Err(DirError::Occupied {
                            path: shown,
                            folder: true,
                        });
                    }
                    return Ok((dir, name));
                }
                Err(Errno::EXIST) => {}
                Err(e) => return Err(e.into()),
            }
        }
        Err(io::Error::from(io::ErrorKind::AlreadyExists).into())
    }

    /// Nom que prendrait maintenant [`CopyDir::create`] ; rien n'est créé.
    ///
    /// # Errors
    /// `Io` : `dest` illisible, ou aucun nom libre.
    pub fn free_name(dest: &Path, wanted: &CopyName) -> Result<CopyName, DirError> {
        for name in wanted.tries().take(MAX_NUMBERED) {
            match std::fs::symlink_metadata(dest.join(name.as_str())) {
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(name),
                Err(e) => return Err(e.into()),
            }
        }
        Err(io::Error::from(io::ErrorKind::AlreadyExists).into())
    }

    /// Ouvre le dossier `path` ; les liens de son chemin sont suivis, sauf le dernier dossier.
    ///
    /// # Errors
    /// `Link` si `path` est lui-même un lien ; `Occupied` si ce n'est pas un dossier ; `Io`.
    pub fn open(path: &Path) -> Result<CopyDir, DirError> {
        // Recomposé : avec un « / » final, le noyau suivrait le lien.
        let path: PathBuf = path.components().collect();
        CopyDir::enter_root(rustix::fs::CWD, &path, path.clone())
    }

    fn enter_root(
        at: impl std::os::fd::AsFd,
        name: impl rustix::path::Arg + Copy,
        shown: PathBuf,
    ) -> Result<CopyDir, DirError> {
        let root = match retry_on_intr(|| openat(&at, name, FOLDER, Mode::empty())) {
            Ok(fd) => fd,
            Err(e @ (Errno::NOTDIR | Errno::LOOP)) => {
                let kind = statat(&at, name, AtFlags::SYMLINK_NOFOLLOW)
                    .map(|s| FileType::from_raw_mode(s.st_mode));
                return Err(match kind {
                    Ok(FileType::Symlink) => DirError::Link {
                        outside: std::fs::canonicalize(&shown).is_ok(),
                        path: shown,
                    },
                    Ok(FileType::Directory) | Err(_) => e.into(),
                    Ok(_) => DirError::Occupied {
                        path: shown,
                        folder: false,
                    },
                });
            }
            Err(e) => return Err(e.into()),
        };
        // Le noyau, son filtre d'appels ou le système de fichiers peuvent refuser `openat2`.
        let probe = retry_on_intr(|| confined(&root, ".", FOLDER, Mode::empty()));
        let how = match probe {
            Ok(_) => Confinement::Kernel,
            Err(Errno::NOSYS | Errno::PERM | Errno::INVAL | Errno::OPNOTSUPP) => Confinement::Walk,
            Err(e) => return Err(e.into()),
        };
        Ok(CopyDir {
            dev: fstat(&root)?.st_dev,
            root: Arc::new(root),
            shown,
            how,
            naming: Naming::Exclusive,
            lock: OnceLock::new(),
            #[cfg(test)]
            hook: None,
            #[cfg(test)]
            placed_hook: None,
            #[cfg(test)]
            linked_hook: None,
        })
    }

    #[must_use]
    pub fn shown(&self) -> &Path {
        &self.shown
    }

    /// Moyen retenu à l'ouverture.
    #[must_use]
    pub fn confinement(&self) -> Confinement {
        self.how
    }

    /// Réserve la copie à cette instance. `None` : le système de fichiers ne sait pas verrouiller,
    /// rien n'empêche alors une autre instance d'écrire ici.
    ///
    /// # Errors
    /// `Busy` : tenue ailleurs, ou par un autre [`CopyDir`] de ce processus ; `Link` ou `Occupied`
    /// si autre chose tient la place du fichier de verrou ; `Io`.
    pub fn lock(&self) -> Result<Option<CopyLock>, DirError> {
        // En exclusif d'abord : seul un fichier créé ici sera retiré par [`CopyDir::discard`].
        let new = OFlags::RDWR | OFlags::CREATE | OFlags::EXCL;
        if let Ok(fd) = self.open_at(&self.root, LOCK, new) {
            let _ = self.lock.set(fd);
        }
        let flags = OFlags::RDWR | OFlags::CREATE;
        for _ in 0..CREATE_ATTEMPTS {
            let file = self.open_file(&self.root, LOCK, LOCK, flags)?;
            match file.try_lock() {
                // Effacé ou remplacé avant le verrou : un autre pourrait verrouiller le nouveau.
                Ok(()) if !same(&self.root, LOCK, &file) => {}
                Ok(()) => return Ok(Some(CopyLock { file })),
                Err(TryLockError::WouldBlock) => {
                    return Err(DirError::Busy {
                        path: self.shown.clone(),
                    });
                }
                Err(TryLockError::Error(_)) => return Ok(None),
            }
        }
        Err(io::Error::from(io::ErrorKind::AlreadyExists).into())
    }

    /// Fichier de verrou, à lire et compléter : celui que tient `lock`, seul lisible là où un verrou
    /// interdit toute autre lecture (SMB).
    ///
    /// # Errors
    /// Celles de [`CopyDir::lock`], sauf `Busy`.
    pub(super) fn lock_file(&self, lock: Option<&CopyLock>) -> Result<File, DirError> {
        match lock {
            Some(lock) => Ok(lock.file.try_clone()?),
            None => self.open_file(&self.root, LOCK, LOCK, OFlags::RDWR | OFlags::CREATE),
        }
    }

    /// Chemin montré du fichier de verrou.
    pub(super) fn lock_path(&self) -> PathBuf {
        self.shown.join(LOCK)
    }

    /// Une copie s'écrit dans le dossier. Ne crée rien : sans fichier de verrou, personne ne le tient.
    pub(super) fn held(&self) -> bool {
        let file = self.open_file(&self.root, LOCK, LOCK, OFlags::RDWR);
        file.is_ok_and(|f| matches!(f.try_lock(), Err(TryLockError::WouldBlock)))
    }

    /// Retire de la racine les fichiers partiels abandonnés, selon la règle [`abandoned`] ; `dry` :
    /// dit seulement s'il y en a.
    pub(super) fn sweep(&self, max_age: Option<Duration>, dry: bool) -> bool {
        let mut names = Vec::new();
        let mut left = MAX_SWEPT_ENTRIES;
        let _ = list(&self.root, |name, kind| {
            left -= 1;
            if kind == FileType::RegularFile && orphan_pid(&name).is_some() {
                names.push(name);
            }
            left > 0
        });
        let mut found = false;
        for name in names {
            let Ok(s) = statat(&self.root, &name, AtFlags::SYMLINK_NOFOLLOW) else {
                continue;
            };
            let secs = u64::try_from(s.st_mtime).unwrap_or(0);
            let modified = SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(secs));
            if !abandoned(&name, modified, max_age) {
                continue;
            }
            found = true;
            // En écriture aussi : NFS ne donne pas de verrou exclusif à une lecture.
            if !dry
                && let Ok(file) = self.open_file(&self.root, &name, &name, OFlags::RDWR)
                && file.try_lock().is_ok()
            {
                unlink_ours(&self.root, &name, &file);
            }
        }
        found
    }

    /// Ouvre en lecture un fichier ordinaire.
    ///
    /// # Errors
    /// `Link` ; `Occupied` si ce n'est pas un fichier ordinaire ; `Mount` ; `Io`, dont `NotFound`.
    pub fn read(&self, n: &LocalName) -> Result<File, DirError> {
        self.read_at(n.as_str())
    }

    /// [`CopyDir::read`] de la table.
    ///
    /// # Errors
    /// Celles de [`CopyDir::read`].
    pub fn read_table(&self) -> Result<File, DirError> {
        self.read_at(TABLE)
    }

    fn read_at(&self, rel: &str) -> Result<File, DirError> {
        let (at, name) = self.enter(rel)?;
        self.open_file(&at, name, rel, OFlags::RDONLY)
    }

    /// Crée un fichier partiel à la racine, en exclusif, et le verrouille : un balayage ne prend que
    /// ce qui n'est pas verrouillé.
    ///
    /// # Errors
    /// `Io` : création impossible.
    pub fn part(&self) -> Result<Part, DirError> {
        let flags = OFlags::RDWR | OFlags::CREATE | OFlags::EXCL;
        for _ in 0..CREATE_ATTEMPTS {
            let name = part_name();
            let file = match self.open_at(&self.root, &name, flags) {
                Ok(fd) => File::from(fd),
                Err(Errno::EXIST) => continue,
                Err(e) => return Err(e.into()),
            };
            let locked = file.try_lock();
            let part = Part {
                root: Arc::clone(&self.root),
                shown: self.shown.join(&name),
                name,
                file,
                placed: false,
            };
            match locked {
                Ok(()) if part.named() => return Ok(part),
                Err(TryLockError::Error(_)) => return Ok(part),
                // Pris par un balayage entre la création et le verrou : il le supprime.
                Ok(()) | Err(TryLockError::WouldBlock) => {}
            }
        }
        Err(io::Error::from(io::ErrorKind::AlreadyExists).into())
    }

    /// Donne à `p` son nom final, en créant son sous-dossier. Sans `replace`, rien n'est jamais
    /// remplacé ; avec, seul un fichier ordinaire présent au contrôle l'est. En cas d'échec, `p` est
    /// supprimé, sauf si son nom désigne désormais autre chose. Une fois `p` renommé, une panne
    /// (trop de fichiers ouverts, disque) qui empêche de le relire n'est pas un échec : il est posé.
    ///
    /// Limite de `replace` : si un autre programme échange le fichier présent entre le contrôle et le
    /// renommage, c'est le sien (fichier, ou lien lui-même, jamais sa cible) qui est remplacé.
    ///
    /// # Errors
    /// `Link` ou `Occupied`, sur la place voulue, son dossier ou le fichier partiel ; `Mount` ; `Io`.
    pub fn commit(&self, p: Part, n: &LocalName, replace: bool) -> Result<Placed, DirError> {
        self.commit_at(p, n.as_str(), replace)
    }

    /// [`CopyDir::commit`] de la table ; `replace` : la copie en a déjà une. Sinon, ce qui porte son
    /// nom n'est pas à elle.
    ///
    /// # Errors
    /// Celles de [`CopyDir::commit`].
    pub fn commit_table(&self, p: Part, replace: bool) -> Result<Placed, DirError> {
        self.commit_at(p, TABLE, replace)
    }

    fn commit_at(&self, mut p: Part, rel: &str, replace: bool) -> Result<Placed, DirError> {
        if let Some((folder, _)) = rel.split_once('/') {
            match mkdirat(&*self.root, folder, Mode::from_raw_mode(0o777)) {
                Ok(()) | Err(Errno::EXIST) => {}
                Err(e) => return Err(e.into()),
            }
        }
        let (at, name) = self.enter(rel)?;
        let over = match kind_of(&at, name)? {
            None => false,
            Some(FileType::RegularFile) if replace => true,
            Some(kind) => return Err(self.taken(rel, kind)),
        };
        self.checked();
        // Le nom partiel a pu être remplacé, par un lien surtout : seul notre fichier est placé.
        if !p.named() {
            return Err(match kind_of(&p.root, &p.name)? {
                Some(kind) => self.taken(&p.name, kind),
                None => Errno::NOENT.into(),
            });
        }
        // Rien au contrôle : rien n'est remplacé, même un fichier créé depuis.
        let placed = if over {
            renameat(&*p.root, &p.name, &*at, name)
        } else {
            self.name_new(&p, &at, name)
        };
        placed.map_err(|e| self.why(&at, name, rel, e))?;
        p.placed = true;
        // Relevée sous le nom final, pas sur `p` : là où un lien dur a remplacé le renommage, des
        // systèmes de fichiers (sshfs) lui donnent un autre inœud.
        let found = match statat(&*at, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(s) => s,
            Err(Errno::NOENT) => return Err(Errno::NOENT.into()),
            Err(_) => fstat(&p.file)?,
        };
        let id = identity(&found);
        #[cfg(test)]
        if let Some(hook) = &self.placed_hook {
            hook();
        }
        match self.leads_to(rel, &at, id) {
            // Le fichier est dans un dossier déplacé depuis : retiré, s'il y est encore.
            Err(e) if misplaced(&e) => {
                unlink_ours(&at, name, &p.file);
                Err(e)
            }
            Ok(()) | Err(_) => Ok(Placed {
                name: rel.to_owned(),
                id,
                state: state(&found),
            }),
        }
    }

    /// Vérifie que `rel`, relu depuis la racine, mène au dossier tenu `held` et au fichier `id` qui
    /// vient d'y être posé : ni l'un ni l'autre n'ont été remplacés.
    fn leads_to(&self, rel: &str, held: &OwnedFd, id: Identity) -> Result<(), DirError> {
        let (at, name) = self.enter(rel)?;
        let found = statat(&*at, name, AtFlags::SYMLINK_NOFOLLOW)?;
        let kind = FileType::from_raw_mode(found.st_mode);
        if kind == FileType::RegularFile
            && identity(&found) == id
            && identity(&fstat(&at)?) == identity(&fstat(held)?)
        {
            Ok(())
        } else {
            Err(self.taken(rel, kind))
        }
    }

    /// Nomme `p` sans rien remplacer, par le meilleur moyen que le système de fichiers connaît.
    fn name_new(&self, p: &Part, at: &OwnedFd, name: &str) -> Result<(), Errno> {
        if self.naming <= Naming::Exclusive {
            match renameat_with(&*p.root, &p.name, at, name, RenameFlags::NOREPLACE) {
                Err(Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP | Errno::PERM) => {}
                done => return done,
            }
        }
        if self.naming <= Naming::HardLink {
            match linkat(&*p.root, &p.name, at, name, AtFlags::empty()) {
                Ok(()) => {
                    #[cfg(test)]
                    if let Some(hook) = &self.linked_hook {
                        hook();
                    }
                    // Le fichier est en place ; un nom partiel resté là sera balayé.
                    unlink_ours(&p.root, &p.name, &p.file);
                    return Ok(());
                }
                Err(
                    Errno::PERM | Errno::ACCESS | Errno::OPNOTSUPP | Errno::NOSYS | Errno::MLINK,
                ) => {}
                Err(e) => return Err(e),
            }
        }
        match kind_of(at, name)? {
            None => renameat(&*p.root, &p.name, at, name),
            Some(_) => Err(Errno::EXIST),
        }
    }

    /// Supprime un fichier ordinaire.
    ///
    /// # Errors
    /// `Link` ; `Occupied` si ce n'est pas un fichier ordinaire ; `Mount` ; `Io`, dont `NotFound`.
    pub fn remove(&self, n: &LocalName) -> Result<(), DirError> {
        let rel = n.as_str();
        let (at, name) = self.enter(rel)?;
        match kind_of(&at, name)? {
            Some(FileType::RegularFile) => {}
            Some(kind) => return Err(self.taken(rel, kind)),
            None => return Err(Errno::NOENT.into()),
        }
        self.checked();
        // `unlinkat` retire un nom, jamais la cible d'un lien.
        unlinkat(&*at, name, AtFlags::empty()).map_err(|e| self.why(&at, name, rel, e))
    }

    /// Supprime `n` si c'est encore `file` ; même limite qu'[`unlink_ours`].
    pub(super) fn remove_same(&self, n: &LocalName, file: &File) {
        if let Ok((at, name)) = self.enter(n.as_str()) {
            unlink_ours(&at, name, file);
        }
    }

    /// Retire ce que l'application a mis dans une copie qu'elle vient de créer et qui échoue avant sa
    /// table : les fichiers `made` et le verrou, tant que ce sont encore les siens, `origine/`, puis
    /// le dossier. Ce qu'un autre programme y a posé reste, et le dossier avec : seul un dossier vide
    /// est supprimé.
    pub fn discard(&self, made: &[Placed]) {
        for f in made {
            if let Ok((at, name)) = self.enter(&f.name) {
                unlink_placed(&at, name, f);
            }
        }
        let _ = unlinkat(&*self.root, "origine", AtFlags::REMOVEDIR);
        if let Some(lock) = self.lock.get()
            && let (Ok(here), Ok(held)) = (
                statat(&self.root, LOCK, AtFlags::SYMLINK_NOFOLLOW),
                fstat(lock),
            )
            && identity(&here) == identity(&held)
        {
            let _ = unlinkat(&self.root, LOCK, AtFlags::empty());
        }
        let cwd = rustix::fs::CWD;
        let here = statat(cwd, &self.shown, AtFlags::SYMLINK_NOFOLLOW);
        if let (Ok(here), Ok(held)) = (here, fstat(&self.root))
            && identity(&here) == identity(&held)
        {
            let _ = unlinkat(cwd, &self.shown, AtFlags::REMOVEDIR);
        }
    }

    /// Noms présents, triés, `max` au plus ([`CopyDir::visit`]).
    ///
    /// # Errors
    /// `Io` : dossier illisible.
    pub fn files(&self, max: usize) -> Result<Vec<String>, DirError> {
        let mut found = Vec::new();
        self.visit(&mut |name| {
            if found.len() < max {
                found.push(name);
            }
            found.len() < max
        })?;
        found.sort_unstable();
        Ok(found)
    }

    /// Donne chaque nom présent à `each`, tant qu'il rend vrai : « v1/x.ts », et tels quels les liens,
    /// les dossiers que la copie ne fabrique pas et tout ce qui n'est pas un fichier, sans y descendre.
    /// La table, le verrou et les fichiers partiels de l'application n'y sont pas.
    ///
    /// # Errors
    /// `Io` : dossier illisible.
    pub fn visit(&self, each: &mut dyn FnMut(String) -> bool) -> Result<(), DirError> {
        let mut folders = Vec::new();
        let mut go = true;
        list(&self.root, |name, kind| {
            if kind == FileType::Directory && made_here(&name) {
                folders.push(name);
            } else if kind != FileType::RegularFile
                || !(name == TABLE || name == LOCK || orphan_pid(&name).is_some())
            {
                go = each(name);
            }
            go
        })?;
        for folder in folders {
            if !go {
                break;
            }
            self.visit_folder(folder, &mut |name| {
                go = each(name);
                go
            })?;
        }
        Ok(())
    }

    /// [`CopyDir::visit`] du sous-dossier `folder`.
    fn visit_folder(
        &self,
        folder: String,
        each: &mut dyn FnMut(String) -> bool,
    ) -> Result<(), DirError> {
        match self.enter(&format!("{folder}/")) {
            Ok((at, _)) => list(&at, |name, _| each(format!("{folder}/{name}"))),
            // Monté, ou remplacé depuis la lecture de la racine : dit sous son nom.
            Err(DirError::Link { .. } | DirError::Occupied { .. } | DirError::Mount { .. }) => {
                each(folder);
                Ok(())
            }
            // Disparu depuis.
            Err(DirError::Io(e)) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Dossier ouvert où se trouve `rel`, et son nom dans ce dossier.
    fn enter<'a>(&self, rel: &'a str) -> Result<(Arc<OwnedFd>, &'a str), DirError> {
        let Some((folder, name)) = rel.split_once('/') else {
            return Ok((Arc::clone(&self.root), rel));
        };
        let fd = self
            .open_at(&self.root, folder, FOLDER)
            .map_err(|e| self.why(&self.root, folder, folder, e))?;
        if self.how == Confinement::Walk && fstat(&fd)?.st_dev != self.dev {
            return Err(self.why(&self.root, folder, folder, Errno::XDEV));
        }
        Ok((Arc::new(fd), name))
    }

    /// Ouvre le fichier ordinaire `name` de `at` (`rel` depuis la copie). Jugé avant l'ouverture
    /// (ouvrir un périphérique agit sur lui), puis sur le descripteur ; un tube posé entre les deux
    /// ne bloque pas.
    fn open_file(
        &self,
        at: &OwnedFd,
        name: &str,
        rel: &str,
        flags: OFlags,
    ) -> Result<File, DirError> {
        match kind_of(at, name)? {
            None | Some(FileType::RegularFile) => {}
            Some(kind) => return Err(self.taken(rel, kind)),
        }
        self.checked();
        let fd = self
            .open_at(at, name, flags | OFlags::NONBLOCK)
            .map_err(|e| self.why(at, name, rel, e))?;
        match FileType::from_raw_mode(fstat(&fd)?.st_mode) {
            FileType::RegularFile => Ok(fd.into()),
            kind => Err(self.taken(rel, kind)),
        }
    }

    /// Ouvre `name`, un seul étage, dans `at`, sans suivre de lien.
    fn open_at(&self, at: &OwnedFd, name: &str, flags: OFlags) -> Result<OwnedFd, Errno> {
        let flags = flags | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let mode = if flags.contains(OFlags::CREATE) {
            Mode::from_raw_mode(0o666)
        } else {
            Mode::empty()
        };
        retry_on_intr(|| match self.how {
            Confinement::Kernel => confined(at, name, flags, mode),
            Confinement::Walk => openat(at, name, flags, mode),
        })
    }

    /// Cause de l'échec `e` sur `name` de `at` (`rel` depuis la copie), d'après ce qui s'y trouve.
    fn why(&self, at: &OwnedFd, name: &str, rel: &str, e: Errno) -> DirError {
        let kind = kind_of(at, name).ok().flatten();
        match (e, kind) {
            // Le noyau dit de même un montage et un dossier déplacé hors de la copie à l'instant.
            (Errno::XDEV, _) if self.mounted(at, name) => DirError::Mount {
                path: self.shown.join(rel),
            },
            // Vu par le noyau, même s'il n'y est déjà plus.
            (Errno::LOOP, _) => self.taken(rel, FileType::Symlink),
            // « Pas un dossier », et c'en est un : remplacé entre-temps.
            (Errno::NOTDIR, Some(FileType::Directory)) => e.into(),
            (Errno::NOTDIR | Errno::EXIST | Errno::ISDIR | Errno::NXIO, Some(kind)) => {
                self.taken(rel, kind)
            }
            _ => e.into(),
        }
    }

    /// Vrai si `name` de `at` est un montage : autre système de fichiers, ou racine d'un montage du
    /// même (noyau 5.8 ou plus).
    fn mounted(&self, at: &OwnedFd, name: &str) -> bool {
        let flags = AtFlags::SYMLINK_NOFOLLOW;
        statat(at, name, flags).is_ok_and(|s| s.st_dev != self.dev)
            || statx(at, name, flags, StatxFlags::empty())
                .is_ok_and(|s| s.stx_attributes.contains(StatxAttributes::MOUNT_ROOT))
    }

    /// Erreur d'une place `rel` tenue par autre chose.
    fn taken(&self, rel: &str, kind: FileType) -> DirError {
        let path = self.shown.join(rel);
        if kind == FileType::Symlink {
            DirError::Link {
                path,
                outside: self.leads_outside(rel),
            }
        } else {
            DirError::Occupied {
                path,
                folder: kind == FileType::Directory,
            }
        }
    }

    /// Vrai si le lien `rel` mène hors de la copie. Pour le message seulement : la cible est
    /// située, jamais ouverte. Part du dossier tenu, pas de `shown`, qui a pu changer.
    fn leads_outside(&self, rel: &str) -> bool {
        let root = PathBuf::from(format!("/proc/self/fd/{}", self.root.as_raw_fd()));
        match (
            std::fs::canonicalize(root.join(rel)),
            std::fs::canonicalize(&root),
        ) {
            (Ok(target), Ok(root)) => !target.starts_with(root),
            _ => false,
        }
    }

    /// Point entre un contrôle et son usage, où les essais posent un lien.
    #[allow(clippy::unused_self)] // vide hors des essais
    fn checked(&self) {
        #[cfg(test)]
        if let Some(hook) = &self.hook {
            hook();
        }
    }
}

#[cfg(test)]
mod tests;
