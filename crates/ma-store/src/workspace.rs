//! Dossier de travail, verrou d'instance et nettoyage au démarrage.

use std::collections::hash_map::RandomState;
use std::ffi::OsString;
use std::fs::{self, DirBuilder, File, TryLockError};
use std::hash::{BuildHasher, Hasher};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use ma_core::{Family, Message, Param, Severity};

use crate::error::StoreError;
use crate::messages::{WORKDIR_REMOTE, WORKDIR_UNSAFE};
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
    /// Suppressions ou verrous en échec (jamais avalés) : ces fichiers seront retentés au
    /// prochain démarrage.
    pub failed: Vec<PathBuf>,
    /// Messages du moteur produits à l'ouverture (ex. `store-workdir-remote`).
    pub messages: Vec<Message>,
}

/// Espace de travail d'une instance de l'application : un dossier, un verrou, des bases.
///
/// Le dossier doit être un vrai dossier (pas un lien symbolique) de l'utilisateur courant, où ni
/// le groupe ni les autres ne peuvent écrire ; sinon l'ouverture est refusée
/// (`store-workdir-unsafe`, voir [`Workspace::open`]).
#[derive(Debug)]
pub struct Workspace {
    dir: PathBuf,
    instance: String,
    lock_path: PathBuf,
    /// Tient le verrou ; fermé avec le processus.
    lock: File,
    next_db: AtomicU32,
    /// Messages produits à l'ouverture (ex. `store-workdir-remote`).
    startup_messages: Vec<Message>,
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
        .mode(0o600)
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
    /// `ma-<pid>-<nonce>.lock.new` (verrou en cours de création, ou laissé par un arrêt brutal)
    LockNew(&'a str),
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
    if let Some(inst) = rest.strip_suffix(".lock.new") {
        let n = instance_of(inst)?;
        return Some(Kind::LockNew(&name[..3 + n]));
    }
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
    match fs::remove_file(&path) {
        Ok(()) => report.removed.push(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => report.failed.push(path),
    }
}

/// État du verrou d'une instance, sondé au moment de décider (jamais d'après une liste ancienne).
enum Probe {
    /// Pas de fichier de verrou.
    Gone,
    /// Verrou libre : instance morte ; le fichier reste verrouillé par nous pendant le nettoyage.
    Dead(File),
    /// Verrou tenu par une instance vivante.
    Live,
    /// Verrou illisible.
    Failed,
}

fn probe_lock(lock_path: &Path) -> Probe {
    match File::options().read(true).write(true).open(lock_path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Probe::Gone,
        Err(_) => Probe::Failed,
        Ok(file) => match file.try_lock() {
            Ok(()) => Probe::Dead(file),
            Err(TryLockError::WouldBlock) => Probe::Live,
            Err(TryLockError::Error(_)) => Probe::Failed,
        },
    }
}

/// Fichiers d'un `.lock.new` plus anciens que ce délai et déverrouillés : laissés par un arrêt brutal.
const STALE_LOCK_NEW: Duration = Duration::from_secs(60);

fn cleanup(dir: &Path, own_instance: &str, report: &mut CleanupReport) -> std::io::Result<()> {
    let names: Vec<String> = fs::read_dir(dir)?
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    cleanup_listing(dir, own_instance, &names, STALE_LOCK_NEW, report);
    Ok(())
}

/// Nettoyage d'après `names` (liste du dossier, non atomique : chaque décision de suppression
/// sonde le verrou de l'instance au moment de supprimer).
fn cleanup_listing(
    dir: &Path,
    own_instance: &str,
    names: &[String],
    stale_lock_new: Duration,
    report: &mut CleanupReport,
) {
    let mut sorted: Vec<&String> = names.iter().collect();
    sorted.sort();
    let locks: Vec<&str> = sorted
        .iter()
        .filter_map(|n| match parse_name(n) {
            Some(Kind::Lock(inst)) => Some(inst),
            _ => None,
        })
        .collect();
    for &inst in &locks {
        if inst == own_instance {
            continue;
        }
        let lock_path = dir.join(format!("{inst}.lock"));
        match probe_lock(&lock_path) {
            Probe::Dead(_held) => {
                for n in &sorted {
                    if matches!(parse_name(n), Some(Kind::Db(i)) if i == inst) {
                        remove_logged(dir.join(n.as_str()), report);
                    }
                }
                remove_logged(lock_path, report);
            }
            Probe::Live => report.kept_live += 1,
            Probe::Failed => report.failed.push(lock_path),
            Probe::Gone => {} // supprimé entre-temps par une autre instance
        }
    }
    // Bases absentes de la liste des verrous : on ne décide pas sur la liste, on sonde le verrou
    // (une instance vivante a pu le renommer après notre lecture du dossier).
    for n in &sorted {
        let Some(Kind::Db(inst)) = parse_name(n) else {
            continue;
        };
        if inst == own_instance || locks.contains(&inst) {
            continue;
        }
        let lock_path = dir.join(format!("{inst}.lock"));
        match probe_lock(&lock_path) {
            Probe::Gone => remove_logged(dir.join(n.as_str()), report),
            Probe::Dead(_held) => {
                remove_logged(dir.join(n.as_str()), report);
                remove_logged(lock_path, report);
            }
            Probe::Live => {}
            Probe::Failed => report.failed.push(lock_path),
        }
    }
    // Verrous de création abandonnés (arrêt entre la création et le renommage).
    for n in &sorted {
        let Some(Kind::LockNew(inst)) = parse_name(n) else {
            continue;
        };
        if inst == own_instance {
            continue;
        }
        let path = dir.join(n.as_str());
        let old = fs::metadata(&path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| SystemTime::now().duration_since(t).ok())
            .is_some_and(|age| age >= stale_lock_new);
        if old && let Probe::Dead(_held) = probe_lock(&path) {
            remove_logged(path, report);
        }
    }
}

/// Raison pour laquelle un dossier de travail (principal ou de repli) est refusé.
fn unsafe_dir(path: &Path, reason: &'static str) -> StoreError {
    StoreError::UnsafeWorkDir(
        Message::new(&WORKDIR_UNSAFE, Severity::Error, Family::File, "store")
            .param("dir", Param::Text(path.to_string_lossy().into_owned()))
            .param("reason", Param::Text(reason.to_owned())),
    )
}

/// Droits interdits sur le dossier de repli : aucun pour le groupe ni les autres (0700).
const PRIVATE_FORBIDDEN: u32 = 0o077;
/// Droits interdits sur le dossier de travail principal : écriture pour le groupe ou les autres.
const SHARED_WRITE_FORBIDDEN: u32 = 0o022;

/// Vérifie (sans suivre les liens) que `path` est un dossier du propriétaire `uid` dont le mode
/// n'a aucun des bits de `forbidden`. Motifs de refus : `symlink`, `not-a-directory`, `owner`,
/// `mode`. Les droits ne sont jamais corrigés.
fn check_dir(path: &Path, uid: u32, forbidden: u32) -> Result<(), StoreError> {
    let md = fs::symlink_metadata(path)?;
    if md.file_type().is_symlink() {
        return Err(unsafe_dir(path, "symlink"));
    }
    if !md.is_dir() {
        return Err(unsafe_dir(path, "not-a-directory"));
    }
    if md.uid() != uid {
        return Err(unsafe_dir(path, "owner"));
    }
    if md.mode() & forbidden != 0 {
        return Err(unsafe_dir(path, "mode"));
    }
    Ok(())
}

/// Dossier de repli : à `uid`, sans droit pour le groupe ni les autres.
fn check_private_dir(path: &Path, uid: u32) -> Result<(), StoreError> {
    check_dir(path, uid, PRIVATE_FORBIDDEN)
}

/// Dossier de travail principal : à `uid`, pas un lien, sans écriture pour le groupe ni les
/// autres. Les noms des bases sont prévisibles et SQLite ouvre `-wal` et `-shm` par leur chemin
/// en suivant les liens : un tiers qui peut écrire dans le dossier pourrait y poser un lien.
fn check_work_dir(path: &Path, uid: u32) -> Result<(), StoreError> {
    check_dir(path, uid, SHARED_WRITE_FORBIDDEN)
}

/// Crée (0700) puis vérifie le dossier de repli et son parent ; jamais de repli silencieux.
fn prepare_fallback(fallback: &Path, uid: u32) -> Result<(), StoreError> {
    for p in fallback.parent().into_iter().chain([fallback]) {
        if p.as_os_str().is_empty() {
            continue;
        }
        match DirBuilder::new().mode(0o700).create(p) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
        check_private_dir(p, uid)?;
    }
    Ok(())
}

/// Premier ancêtre existant de `dir` (ou `dir` lui-même) : sert au `statfs` avant toute création.
fn existing_ancestor(dir: &Path) -> &Path {
    dir.ancestors()
        .find(|p| !p.as_os_str().is_empty() && p.exists())
        .unwrap_or_else(|| Path::new("."))
}

impl Workspace {
    /// Ouvre l'espace dans `dir` (créé au besoin) : prend le verrou de l'instance, puis nettoie
    /// les fichiers des instances mortes. Un dossier sur système de fichiers réseau est remplacé
    /// par `/var/tmp/media-analyzer-<uid>/work` (message `store-workdir-remote` dans le rapport).
    ///
    /// Le dossier effectif est vérifié sans suivre les liens, et refusé
    /// ([`StoreError::UnsafeWorkDir`], message `store-workdir-unsafe`, motif `symlink`,
    /// `not-a-directory`, `owner` ou `mode`) s'il est un lien symbolique, n'appartient pas à
    /// l'utilisateur courant, ou si le groupe ou les autres peuvent y écrire (`mode & 0o022`) ;
    /// le repli exige en plus 0700 sur lui et son parent. Les droits ne sont jamais corrigés.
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
        // `statfs` avant de créer quoi que ce soit : jamais de dossier créé sur le réseau.
        if !is_remote(existing_ancestor(dir)) {
            // Dossiers absents créés en 0700 ; un dossier existant garde ses droits.
            DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
            check_work_dir(dir, rustix::process::getuid().as_raw())?;
            return Self::open_in(dir, false, Vec::new());
        }
        let msg = Message::new(&WORKDIR_REMOTE, Severity::Warning, Family::File, "store")
            .param("dir", Param::Text(dir.to_string_lossy().into_owned()))
            .param(
                "fallback",
                Param::Text(fallback.to_string_lossy().into_owned()),
            );
        prepare_fallback(fallback, rustix::process::getuid().as_raw())?;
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
            startup_messages: messages.clone(),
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
        DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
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

    /// Messages produits à l'ouverture (ex. `store-workdir-remote`), aussi dans [`CleanupReport`].
    #[must_use]
    pub fn startup_messages(&self) -> &[Message] {
        &self.startup_messages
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

static SHARED: Mutex<Option<Arc<Workspace>>> = Mutex::new(None);

/// Espace de l'application : un seul à la fois par processus, dans [`default_work_dir`]. Après
/// [`release_shared_workspace`], un nouvel appel ouvre une nouvelle instance (nouveau verrou).
pub fn shared_workspace() -> Result<Arc<Workspace>, StoreError> {
    let mut guard = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(w) = &*guard {
        return Ok(Arc::clone(w));
    }
    let dir = default_work_dir().ok_or_else(|| {
        StoreError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "dossier de travail introuvable (ni MA_WORK_DIR, ni XDG_CACHE_HOME, ni HOME)",
        ))
    })?;
    let (ws, _report) = Workspace::open(&dir)?; // messages conservés : `startup_messages`
    let ws = Arc::new(ws);
    *guard = Some(Arc::clone(&ws));
    Ok(ws)
}

/// À appeler à la sortie normale de l'application : supprime le verrou de l'espace partagé et
/// l'oublie (une `static` n'est jamais détruite). **Les bases doivent être fermées avant l'appel** :
/// une base encore ouverte n'a plus de verrou et serait supprimée par le nettoyage d'une autre
/// instance. Après un arrêt brutal, le verrou reste et sera nettoyé au démarrage suivant.
pub fn release_shared_workspace() {
    let taken = SHARED.lock().unwrap_or_else(PoisonError::into_inner).take();
    if let Some(w) = taken {
        w.remove_lock_file();
    }
}

#[cfg(test)]
#[allow(clippy::assert_is_empty)]
mod tests {
    use super::*;
    use crate::store::StoreOptions;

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
        assert_eq!(
            parse_name("ma-12-ab0f.lock.new"),
            Some(Kind::LockNew("ma-12-ab0f"))
        );
        for bad in [
            "ma-foo.sqlite",
            "ma-12-AB.lock",
            "ma-x-ab.lock",
            "ma-12-ab.lock.newer",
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

    fn listing(dir: &Path) -> Vec<String> {
        fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn live_base_missing_from_the_listing_is_never_removed() {
        let (ws, _) = Workspace::open_in(&tempdir(), true, Vec::new()).unwrap();
        let ws = Arc::new(ws);
        let store = ws.create_store(StoreOptions::default()).unwrap();
        // Instance « vivante » : un second espace dans le même dossier ; la liste, périmée,
        // ne mentionne que sa base et pas son verrou (renommé après la lecture du dossier).
        let (me, _) = Workspace::open_in(ws.dir(), false, Vec::new()).unwrap();
        let stale: Vec<String> = listing(ws.dir())
            .into_iter()
            .filter(|n| matches!(parse_name(n), Some(Kind::Db(_))))
            .collect();
        assert!(!stale.is_empty());
        let mut report = CleanupReport::default();
        cleanup_listing(ws.dir(), me.instance(), &stale, Duration::ZERO, &mut report);
        assert_eq!(report.removed, Vec::<PathBuf>::new());
        assert!(store.path().exists());
        // Sans verrou du tout (supprimé) : la base est bien orpheline et supprimée.
        ws.remove_lock_file();
        cleanup_listing(ws.dir(), me.instance(), &stale, Duration::ZERO, &mut report);
        assert!(!report.removed.is_empty());
        assert!(!store.path().exists());
        drop(me);
    }

    fn tempdir() -> PathBuf {
        let d = std::env::temp_dir().join(format!("ma-store-ut-{:016x}", nonce()));
        DirBuilder::new().mode(0o700).create(&d).unwrap();
        d
    }

    #[test]
    fn abandoned_lock_new_is_removed_only_when_old_and_unlocked() {
        let d = tempdir();
        let p = d.join("ma-1-ab.lock.new");
        fs::write(&p, b"").unwrap();
        let names = listing(&d);
        let mut r = CleanupReport::default();
        cleanup_listing(&d, "ma-9-cd", &names, Duration::from_secs(3600), &mut r);
        assert!(p.exists(), "trop récent : conservé");
        // Tenu par une instance vivante : conservé même s'il est vieux.
        let held = File::options().read(true).write(true).open(&p).unwrap();
        held.try_lock().unwrap();
        cleanup_listing(&d, "ma-9-cd", &names, Duration::ZERO, &mut r);
        assert!(p.exists(), "verrouillé : conservé");
        drop(held);
        cleanup_listing(&d, "ma-9-cd", &names, Duration::ZERO, &mut r);
        assert!(!p.exists());
        assert_eq!(r.removed, vec![p]);
        fs::remove_dir(&d).unwrap();
    }

    #[test]
    fn removal_failures_are_reported() {
        let d = tempdir();
        // « Fichier » impossible à supprimer par unlink : un dossier portant un nom de base.
        let p = d.join("ma-1-ab-0.sqlite");
        fs::create_dir(&p).unwrap();
        let mut r = CleanupReport::default();
        cleanup_listing(&d, "ma-9-cd", &listing(&d), Duration::ZERO, &mut r);
        assert_eq!(r.failed, vec![p.clone()]);
        fs::remove_dir(&p).unwrap();
        fs::remove_dir(&d).unwrap();
    }

    #[test]
    fn private_dir_checks() {
        let d = tempdir();
        let uid = rustix::process::getuid().as_raw();
        check_private_dir(&d, uid).unwrap();
        let reason = |r: Result<(), StoreError>| match r {
            Err(StoreError::UnsafeWorkDir(m)) => m
                .params
                .iter()
                .find_map(|(k, v)| match (*k, v) {
                    ("reason", Param::Text(t)) => Some(t.clone()),
                    _ => None,
                })
                .unwrap(),
            other => panic!("{other:?}"),
        };
        assert_eq!(reason(check_private_dir(&d, uid + 1)), "owner");
        let l = d.with_extension("lnk");
        std::os::unix::fs::symlink(&d, &l).unwrap();
        assert_eq!(reason(check_private_dir(&l, uid)), "symlink");
        fs::remove_file(&l).unwrap();
        let f = d.join("f");
        fs::write(&f, b"").unwrap();
        assert_eq!(reason(check_private_dir(&f, uid)), "not-a-directory");
        fs::remove_file(&f).unwrap();
        fs::remove_dir(&d).unwrap();
    }

    #[test]
    fn unreadable_locks_are_reported_not_swallowed() {
        let d = tempdir();
        // Verrou illisible (un dossier porte le nom du verrou), avec une base listée ou non.
        let lock = d.join("ma-1-ab.lock");
        fs::create_dir(&lock).unwrap();
        let mut r = CleanupReport::default();
        cleanup_listing(&d, "ma-9-cd", &listing(&d), Duration::ZERO, &mut r);
        assert_eq!(r.failed, vec![lock.clone()]);
        let mut r = CleanupReport::default();
        let names = vec!["ma-1-ab-0.sqlite".to_owned()];
        cleanup_listing(&d, "ma-9-cd", &names, Duration::ZERO, &mut r);
        assert_eq!(r.failed, vec![lock.clone()]);
        fs::remove_dir(&lock).unwrap();
        fs::remove_dir(&d).unwrap();
    }

    #[test]
    fn dead_unlisted_lock_is_removed_with_its_base() {
        let d = tempdir();
        fs::write(d.join("ma-1-ab.lock"), b"").unwrap();
        fs::write(d.join("ma-1-ab-0.sqlite"), b"").unwrap();
        let mut r = CleanupReport::default();
        let names = vec!["ma-1-ab-0.sqlite".to_owned()];
        cleanup_listing(&d, "ma-9-cd", &names, Duration::ZERO, &mut r);
        assert_eq!(r.removed.len(), 2, "{:?}", r.removed);
        assert_eq!(listing(&d), Vec::<String>::new());
        fs::remove_dir(&d).unwrap();
    }

    #[test]
    fn fallback_creation_error_is_an_io_error() {
        let d = tempdir();
        let file = d.join("f");
        fs::write(&file, b"").unwrap();
        let uid = rustix::process::getuid().as_raw();
        let r = prepare_fallback(&file.join("x/work"), uid);
        assert!(matches!(r, Err(StoreError::Io(_))), "{r:?}");
        fs::remove_file(&file).unwrap();
        fs::remove_dir(&d).unwrap();
    }

    #[test]
    fn lock_creation_failure_leaves_nothing() {
        let d = tempdir();
        let (_l, path) = create_lock(&d, "ma-1-ab").unwrap();
        // Même nom temporaire déjà pris : erreur, le verrou existant est intact.
        fs::write(d.join("ma-1-cd.lock.new"), b"").unwrap();
        assert!(create_lock(&d, "ma-1-cd").is_err());
        assert!(path.exists());
        fs::remove_file(d.join("ma-1-cd.lock.new")).unwrap();
        fs::remove_file(path).unwrap();
        fs::remove_dir(&d).unwrap();
    }
}
