//! Dossier de travail, verrou d'instance et nettoyage au démarrage.

use std::collections::hash_map::RandomState;
use std::ffi::OsString;
use std::fs::{self, File, TryLockError};
use std::hash::{BuildHasher, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use ma_core::{Family, Message, Param, Severity};

use crate::error::StoreError;
use crate::messages::WORKDIR_REMOTE;
use crate::store::{Store, StoreOptions};

/// Variable d'environnement qui fixe le dossier de travail.
pub const WORK_DIR_ENV: &str = "MA_WORK_DIR";

fn non_empty(v: Option<OsString>) -> Option<OsString> {
    v.filter(|s| !s.is_empty())
}

/// Dossier de travail : `ma_work` s'il est fourni, sinon `<xdg_cache>/media-analyzer/work`,
/// sinon `<home>/.cache/media-analyzer/work` ; `None` si rien n'est fourni. Une valeur vide
/// équivaut à une valeur absente.
#[must_use]
pub fn work_dir_from(
    ma_work: Option<OsString>,
    xdg_cache: Option<OsString>,
    home: Option<OsString>,
) -> Option<PathBuf> {
    if let Some(w) = non_empty(ma_work) {
        return Some(PathBuf::from(w));
    }
    if let Some(x) = non_empty(xdg_cache) {
        return Some(PathBuf::from(x).join("media-analyzer").join("work"));
    }
    non_empty(home).map(|h| {
        PathBuf::from(h)
            .join(".cache")
            .join("media-analyzer")
            .join("work")
    })
}

/// Dossier de travail selon l'environnement (`MA_WORK_DIR`, `XDG_CACHE_HOME`, `HOME`).
#[must_use]
pub fn default_work_dir() -> Option<PathBuf> {
    work_dir_from(
        std::env::var_os(WORK_DIR_ENV),
        std::env::var_os("XDG_CACHE_HOME"),
        std::env::var_os("HOME"),
    )
}

/// Vrai si `f_type` (champ `f_type` de `statfs`) désigne un système de fichiers réseau : NFS,
/// SMB, SMB2, CIFS ou FUSE (les montages FUSE ne se distinguent pas par `statfs` : sshfs et
/// consorts sont traités comme réseau, par prudence).
#[must_use]
pub fn is_remote_fs_type(f_type: u64) -> bool {
    matches!(
        f_type,
        0x6969          // NFS_SUPER_MAGIC
        | 0x517B        // SMB_SUPER_MAGIC
        | 0xFF53_4D42   // CIFS_MAGIC_NUMBER
        | 0xFE53_4D42   // SMB2_MAGIC_NUMBER
        | 0x6573_5546   // FUSE_SUPER_MAGIC
        | 0x00C3_6400   // CEPH_SUPER_MAGIC
        | 0x5346_414F   // AFS_SUPER_MAGIC
        | 0x0102_1997 // V9FS_MAGIC
    )
}

/// Vrai si `path` est sur un système de fichiers réseau (`statfs` ; en cas d'échec : faux).
#[must_use]
pub fn path_is_on_remote_fs(path: &Path) -> bool {
    rustix::fs::statfs(path).is_ok_and(|s| {
        #[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
        let t = (s.f_type as u64) & 0xFFFF_FFFF;
        is_remote_fs_type(t)
    })
}

/// Dossier de repli local : `/var/tmp/media-analyzer-<uid>/work`.
fn fallback_dir() -> PathBuf {
    PathBuf::from(format!(
        "/var/tmp/media-analyzer-{}",
        rustix::process::getuid().as_raw()
    ))
    .join("work")
}

/// Résultat du nettoyage au démarrage.
#[derive(Debug, Default)]
pub struct CleanupReport {
    /// Fichiers supprimés (bases et verrous d'instances mortes, bases orphelines).
    pub removed: Vec<PathBuf>,
    /// Instances vivantes rencontrées (leurs fichiers sont conservés).
    pub kept_live: usize,
    /// Messages du moteur produits à l'ouverture (ex. `store-workdir-remote`).
    pub messages: Vec<Message>,
}

/// Espace de travail d'une instance de l'application : un dossier, un verrou, des bases.
#[derive(Debug)]
pub struct Workspace {
    dir: PathBuf,
    instance: String,
    lock_path: PathBuf,
    /// Tient le verrou ; fermé avec le processus.
    lock: File,
    next_db: AtomicU32,
    /// Dossier créé par [`Workspace::temporary`], supprimé au `Drop`.
    owned_dir: bool,
}

fn nonce() -> u64 {
    RandomState::new().build_hasher().finish()
}

fn ignore_not_found(r: std::io::Result<()>) -> std::io::Result<()> {
    match r {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// Crée le verrou de l'instance : fichier sous un nom temporaire, verrouillé, puis renommé, pour
/// qu'aucun nettoyage ne voie un `.lock` libre d'une instance vivante.
fn create_lock(dir: &Path, instance: &str) -> Result<(File, PathBuf), StoreError> {
    let tmp = dir.join(format!("{instance}.lock.new"));
    let lock_path = dir.join(format!("{instance}.lock"));
    let file = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&tmp)?;
    let locked = file.try_lock().map_err(|e| match e {
        TryLockError::Error(e) => e,
        TryLockError::WouldBlock => std::io::ErrorKind::WouldBlock.into(),
    });
    if let Err(e) = locked.and_then(|()| fs::rename(&tmp, &lock_path)) {
        let _ = fs::remove_file(&tmp);
        return Err(e.into());
    }
    Ok((file, lock_path))
}

/// Instance et rôle d'un nom de fichier du dossier de travail.
#[derive(Debug, PartialEq, Eq)]
enum Kind<'a> {
    /// `ma-<pid>-<nonce>.lock`
    Lock(&'a str),
    /// `ma-<pid>-<nonce>-<n>.sqlite[-wal|-shm]`
    Db(&'a str),
}

fn parse_name(name: &str) -> Option<Kind<'_>> {
    let rest = name.strip_prefix("ma-")?;
    let all = |s: &str, f: fn(&char) -> bool| !s.is_empty() && s.chars().all(|c| f(&c));
    let dec: fn(&char) -> bool = char::is_ascii_digit;
    let hex: fn(&char) -> bool = |c| matches!(c, '0'..='9' | 'a'..='f');
    let instance_of = |s: &str| -> Option<usize> {
        let (pid, nonce) = s.split_once('-')?;
        (all(pid, dec) && all(nonce, hex)).then_some(s.len())
    };
    if let Some(inst) = rest.strip_suffix(".lock") {
        let n = instance_of(inst)?;
        return Some(Kind::Lock(&name[..3 + n]));
    }
    let base = rest
        .strip_suffix(".sqlite")
        .or_else(|| rest.strip_suffix(".sqlite-wal"))
        .or_else(|| rest.strip_suffix(".sqlite-shm"))?;
    let (inst, n) = base.rsplit_once('-')?;
    if !all(n, dec) {
        return None;
    }
    let len = instance_of(inst)?;
    Some(Kind::Db(&name[..3 + len]))
}

fn remove_logged(path: PathBuf, report: &mut CleanupReport) {
    if fs::remove_file(&path).is_ok() {
        report.removed.push(path);
    }
}

/// Supprime les fichiers des instances mortes et les bases orphelines ; conserve les vivantes.
fn cleanup(dir: &Path, own_instance: &str, report: &mut CleanupReport) -> std::io::Result<()> {
    let mut names: Vec<String> = fs::read_dir(dir)?
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort();
    let mut locks: Vec<&str> = Vec::new();
    for n in &names {
        if let Some(Kind::Lock(inst)) = parse_name(n) {
            locks.push(inst);
        }
    }
    let files_of = |inst: &str| {
        names
            .iter()
            .filter(|n| matches!(parse_name(n), Some(Kind::Db(i)) if i == inst))
            .cloned()
            .collect::<Vec<_>>()
    };
    for &inst in &locks {
        if inst == own_instance {
            continue;
        }
        let lock_path = dir.join(format!("{inst}.lock"));
        let Ok(file) = File::options().read(true).write(true).open(&lock_path) else {
            continue; // disparu entre-temps : traité par l'instance qui l'a supprimé
        };
        match file.try_lock() {
            Ok(()) => {
                for f in files_of(inst) {
                    remove_logged(dir.join(f), report);
                }
                remove_logged(lock_path, report);
            }
            Err(TryLockError::WouldBlock) => report.kept_live += 1,
            Err(TryLockError::Error(_)) => {}
        }
    }
    // Bases dont le verrou n'existe plus : orphelines (le verrou précède toujours la première base).
    for n in &names {
        if let Some(Kind::Db(inst)) = parse_name(n)
            && inst != own_instance
            && !locks.contains(&inst)
        {
            remove_logged(dir.join(n), report);
        }
    }
    Ok(())
}

impl Workspace {
    /// Ouvre l'espace dans `dir` (créé au besoin) : prend le verrou de l'instance, puis nettoie
    /// les fichiers des instances mortes. Un dossier sur système de fichiers réseau est remplacé
    /// par `/var/tmp/media-analyzer-<uid>/work` (message `store-workdir-remote` dans le rapport).
    pub fn open(dir: &Path) -> Result<(Workspace, CleanupReport), StoreError> {
        Self::open_with_fs(dir, &path_is_on_remote_fs, &fallback_dir())
    }

    /// Comme [`Workspace::open`], avec le test « système de fichiers réseau » et le dossier de
    /// repli injectés (tests).
    pub fn open_with_fs(
        dir: &Path,
        is_remote: &dyn Fn(&Path) -> bool,
        fallback: &Path,
    ) -> Result<(Workspace, CleanupReport), StoreError> {
        fs::create_dir_all(dir)?;
        if !is_remote(dir) {
            return Self::open_in(dir, false, Vec::new());
        }
        let msg = Message::new(&WORKDIR_REMOTE, Severity::Warning, Family::File, "store")
            .param("dir", Param::Text(dir.to_string_lossy().into_owned()))
            .param(
                "fallback",
                Param::Text(fallback.to_string_lossy().into_owned()),
            );
        fs::create_dir_all(fallback)?;
        Self::open_in(fallback, false, vec![msg])
    }

    fn open_in(
        dir: &Path,
        owned_dir: bool,
        messages: Vec<Message>,
    ) -> Result<(Workspace, CleanupReport), StoreError> {
        let instance = format!("ma-{}-{:016x}", std::process::id(), nonce());
        let (lock, lock_path) = create_lock(dir, &instance)?;
        let ws = Workspace {
            dir: dir.to_owned(),
            instance,
            lock_path,
            lock,
            next_db: AtomicU32::new(0),
            owned_dir,
        };
        let mut report = CleanupReport {
            messages,
            ..CleanupReport::default()
        };
        cleanup(dir, &ws.instance, &mut report)?;
        Ok((ws, report))
    }

    /// Espace dans un dossier neuf sous `temp_dir()`, supprimé au `Drop` (tests, fuzz).
    pub fn temporary() -> Result<Workspace, StoreError> {
        let dir =
            std::env::temp_dir().join(format!("ma-store-{}-{:016x}", std::process::id(), nonce()));
        fs::create_dir_all(&dir)?;
        match Self::open_in(&dir, true, Vec::new()) {
            Ok((ws, _)) => Ok(ws),
            Err(e) => {
                let _ = fs::remove_dir(&dir);
                Err(e)
            }
        }
    }

    /// Dossier de travail effectif.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Nom de l'instance, `ma-<pid>-<nonce hex>`.
    #[must_use]
    pub fn instance(&self) -> &str {
        &self.instance
    }

    /// Crée une base neuve `<instance>-<n>.sqlite` dans le dossier de l'espace.
    pub fn create_store(self: &Arc<Self>, opts: StoreOptions) -> Result<Arc<Store>, StoreError> {
        let n = self.next_db.fetch_add(1, Ordering::SeqCst);
        let path = self.dir.join(format!("{}-{n}.sqlite", self.instance));
        Store::create(Arc::clone(self), path, opts).map(Arc::new)
    }

    /// Supprime le fichier de verrou (le verrou reste tenu jusqu'à la fermeture du processus).
    /// Idempotent.
    fn remove_lock_file(&self) {
        let _ = &self.lock;
        let _ = ignore_not_found(fs::remove_file(&self.lock_path));
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        self.remove_lock_file();
        if self.owned_dir {
            let _ = fs::remove_dir(&self.dir);
        }
    }
}

static SHARED: OnceLock<Mutex<Result<Arc<Workspace>, String>>> = OnceLock::new();

/// Espace de l'application : un seul par processus, dans [`default_work_dir`].
pub fn shared_workspace() -> Result<Arc<Workspace>, StoreError> {
    let cell = SHARED.get_or_init(|| Mutex::new(Err(String::new())));
    let mut guard = cell.lock().unwrap_or_else(PoisonError::into_inner);
    if let Ok(w) = &*guard {
        return Ok(Arc::clone(w));
    }
    let dir = default_work_dir().ok_or_else(|| {
        StoreError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "dossier de travail introuvable (ni MA_WORK_DIR, ni XDG_CACHE_HOME, ni HOME)",
        ))
    })?;
    let (ws, _report) = Workspace::open(&dir)?;
    let ws = Arc::new(ws);
    *guard = Ok(Arc::clone(&ws));
    Ok(ws)
}

/// À appeler à la sortie normale de l'application : supprime le verrou de l'espace partagé (une
/// `static` n'est jamais détruite). Après un arrêt brutal, le verrou reste et sera nettoyé au
/// démarrage suivant.
pub fn release_shared_workspace() {
    if let Some(cell) = SHARED.get()
        && let Ok(w) = &*cell.lock().unwrap_or_else(PoisonError::into_inner)
    {
        w.remove_lock_file();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_parsed_strictly() {
        assert_eq!(
            parse_name("ma-12-ab0f.lock"),
            Some(Kind::Lock("ma-12-ab0f"))
        );
        assert_eq!(
            parse_name("ma-12-ab0f-3.sqlite"),
            Some(Kind::Db("ma-12-ab0f"))
        );
        assert_eq!(
            parse_name("ma-12-ab0f-3.sqlite-wal"),
            Some(Kind::Db("ma-12-ab0f"))
        );
        assert_eq!(
            parse_name("ma-12-ab0f-3.sqlite-shm"),
            Some(Kind::Db("ma-12-ab0f"))
        );
        for bad in [
            "ma-foo.sqlite",
            "ma-12-AB.lock",
            "ma-x-ab.lock",
            "ma-12-ab.lock.new",
            "ma-12-ab-x.sqlite",
            "ma-12-ab.sqlite",
            "ma--ab.lock",
            "ma-12-.lock",
            "x-12-ab.lock",
            "ma-12-ab-3.sqlite-journal",
        ] {
            assert_eq!(parse_name(bad), None, "{bad}");
        }
    }
}
