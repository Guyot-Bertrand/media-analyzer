//! Dossier de travail, verrou d'instance et nettoyage au démarrage.
//!
//! Le dossier effectif (principal, ou repli local `/var/tmp/media-analyzer-<uid>/work` quand le
//! principal est sur un système de fichiers réseau) est vérifié à l'ouverture, lui et chacun de
//! ses ancêtres jusqu'à `/` (voir [`Workspace::open`]). L'espace garde ensuite le dossier ouvert ;
//! [`Workspace::create_store`] compare `(dev, ino)` de ce descripteur à ceux du chemin et refuse
//! (`store-workdir-unsafe`, motif `replaced`) un dossier renommé puis remplacé depuis
//! l'ouverture.
//!
//! **Fenêtre restante** : entre cette comparaison et l'ouverture de la base par SQLite, qui ouvre
//! la base, `-wal` et `-shm` par leur chemin, le dossier peut encore être remplacé. Seul
//! l'utilisateur (ou root) le peut : les ancêtres vérifiés n'admettent pas d'autre écrivain, hors
//! dossiers à bit sticky, où un tiers ne peut ni renommer ni supprimer nos entrées.

use std::collections::HashSet;
use std::collections::hash_map::RandomState;
use std::ffi::{CStr, CString, OsStr, OsString};
use std::fs::{self, DirBuilder, File, TryLockError};
use std::hash::{BuildHasher, Hasher};
use std::ops::ControlFlow;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, SystemTime};

use ma_core::{Family, Message, Param, Severity};
use rustix::io::Errno;

use crate::error::StoreError;
use crate::messages::{
    WORKDIR_FALLBACK_REMOTE, WORKDIR_REMOTE, WORKDIR_UNSAFE, WORKSPACE_LOW_DISK,
};
use crate::seg_cache::SegCache;
use crate::store::{Store, StoreOptions};

/// Variable d'environnement qui fixe le dossier de travail.
pub const WORK_DIR_ENV: &str = "MA_WORK_DIR";

/// Borne par défaut de l'espace de travail (réglage `workspace.max_size_mib`) : 20 Gio.
pub const DEFAULT_MAX_BYTES: u64 = 20 * 1024 * 1024 * 1024;

/// Valeur de [`Workspace::max_bytes`] pour « sans borne ».
const NO_LIMIT: u64 = u64::MAX;

const MIB: u64 = 1024 * 1024;

/// Sous-dossier des téléchargements (`NET.DL.01`), dans le dossier de l'espace.
const DOWNLOADS: &str = "downloads";

/// Place occupée par l'espace de travail ([`Workspace::usage`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkspaceUsage {
    /// Octets des fichiers de l'espace dans le dossier de travail : bases (`.sqlite`, `-wal`,
    /// `-shm`, `-journal`) et caches de segments de **toutes** les instances (celle-ci, les
    /// autres instances vivantes, les restes d'instances arrêtées), verrous compris (vides).
    /// C'est ce qu'occupe le dossier ; [`Workspace::empty`] en libère tout sauf la part des
    /// instances vivantes.
    pub used_bytes: u64,
    /// Octets de cette instance seule : ses bases ouvertes (`.sqlite`, `-wal`, `-shm`) et ses
    /// caches. C'est ce que la borne limite ([`Workspace::over_budget`] ne compte que cela).
    pub instance_bytes: u64,
    /// Borne de l'instance (`None` : sans borne).
    pub max_bytes: Option<u64>,
    /// Place libre sur le disque du dossier pour un utilisateur ordinaire (`statvfs`) ; `None`
    /// si elle ne se lit pas.
    pub free_disk_bytes: Option<u64>,
}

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
    /// Verrous d'autres instances (`.lock` du dossier lu) trouvés tenus, une fois par instance :
    /// leurs fichiers sont conservés. Une base dont le verrou n'apparaît qu'après la lecture du
    /// dossier est conservée aussi si ce verrou est tenu, sans être comptée ici.
    pub kept_live: usize,
    /// Accès refusé (jamais avalé) : dossier ou verrou que l'on n'a pas le droit de lire
    /// (`PermissionDenied`). Retentés au prochain nettoyage.
    pub refused: Vec<PathBuf>,
    /// Autre dossier (principal ou repli) existant mais refusé par les vérifications de sûreté
    /// (droits trop larges, autre propriétaire, lien…) : jamais touché tant que ses droits ne
    /// sont pas corrigés.
    pub unsafe_dirs: Vec<PathBuf>,
    /// Dossier ou entrée illisible pour une autre cause (jamais avalé) : liste du dossier en
    /// échec, entrée de la liste illisible (le dossier est noté), verrou qui ne s'ouvre ou ne se
    /// sonde pas (ex. un dossier porte son nom). Retentés au prochain nettoyage.
    pub unreadable: Vec<PathBuf>,
    /// Suppressions en échec (jamais avalées) : ces fichiers seront retentés au prochain
    /// nettoyage.
    pub failed: Vec<PathBuf>,
    /// Messages du moteur produits à l'ouverture (ex. `store-workdir-remote`).
    pub messages: Vec<Message>,
}

/// Espace de travail d'une instance de l'application : un dossier, un verrou, des bases.
///
/// Le dossier doit être un vrai dossier (pas un lien symbolique) de l'utilisateur courant, où les
/// autres ne peuvent pas écrire, et le groupe seulement si c'est le groupe privé de l'utilisateur,
/// sans ACL et avec des comptes locaux ; sinon l'ouverture est refusée (`store-workdir-unsafe`,
/// voir [`Workspace::open`]).
#[derive(Debug)]
pub struct Workspace {
    dir: PathBuf,
    instance: String,
    lock_path: PathBuf,
    /// Tient le verrou (`flock`) tant que l'espace existe : jamais lu, seulement gardé ouvert.
    #[allow(
        dead_code,
        reason = "le descripteur ouvert est le verrou : le garder suffit, il n'est jamais lu"
    )]
    lock: File,
    /// Le dossier, ouvert à l'ouverture de l'espace (sans suivre de lien) : sert à reconnaître un
    /// dossier remplacé depuis ([`Workspace::create_store`]).
    dir_handle: File,
    next_db: AtomicU32,
    /// Messages produits à l'ouverture (ex. `store-workdir-remote`).
    startup_messages: Vec<Message>,
    /// Dossier créé par [`Workspace::temporary`], supprimé au `Drop` avec ses téléchargements.
    owned_dir: bool,
    /// Borne des bases et des caches de l'instance, en octets ([`NO_LIMIT`] : sans borne).
    max_bytes: AtomicU64,
    /// Chemins des bases ouvertes de l'instance (de [`Workspace::create_store`] à
    /// [`Store::discard`]).
    open_bases: Mutex<Vec<PathBuf>>,
    /// Caches de segments ouverts de l'instance (de [`Workspace::create_seg_cache`] à leur `Drop`).
    caches: Mutex<Vec<(PathBuf, Weak<SegCache>)>>,
    /// Horloge des lectures de segments, commune aux caches (ordre « moins récemment lu »).
    seg_clock: AtomicU64,
    /// Sérialise les mises en cache et les libérations (compte de la place cohérent).
    budget: Mutex<()>,
    /// Durée de chaque parcours de `downloads` ([`Workspace::downloads_walks`]).
    #[cfg(feature = "bench")]
    walks: Mutex<Vec<std::time::Duration>>,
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
    /// `ma-<pid>-<nonce>-<n>.sqlite[-wal|-shm|-journal]`
    Db(&'a str),
    /// `ma-<pid>-<nonce>-<n>.segs` : dossier d'un cache de segments ([`SegCache`]).
    Segs(&'a str),
}

impl<'a> Kind<'a> {
    /// Instance d'une base ou d'un cache (données de l'instance, pas son verrou).
    fn data_of(&self) -> Option<&'a str> {
        match *self {
            Kind::Db(i) | Kind::Segs(i) => Some(i),
            Kind::Lock(_) | Kind::LockNew(_) => None,
        }
    }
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
    if let Some(base) = rest.strip_suffix(".segs") {
        let (inst, n) = base.rsplit_once('-')?;
        if !all(n, dec) {
            return None;
        }
        let len = instance_of(inst)?;
        return Some(Kind::Segs(&name[..3 + len]));
    }
    // `-journal` : journal d'annulation que SQLite laisse si l'instance meurt pendant le passage
    // de la base en WAL (à sa création).
    let base = rest
        .strip_suffix(".sqlite")
        .or_else(|| rest.strip_suffix(".sqlite-wal"))
        .or_else(|| rest.strip_suffix(".sqlite-shm"))
        .or_else(|| rest.strip_suffix(".sqlite-journal"))?;
    let (inst, n) = base.rsplit_once('-')?;
    if !all(n, dec) {
        return None;
    }
    let len = instance_of(inst)?;
    Some(Kind::Db(&name[..3 + len]))
}

fn remove_logged(path: PathBuf, report: &mut CleanupReport) {
    match remove_entry(&path) {
        Ok(()) => report.removed.push(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => report.failed.push(path),
    }
}

/// Supprime `path` sans suivre de lien : un vrai dossier de cache de segments (`.segs`) avec
/// son contenu (`remove_dir_all` ne suit aucun lien, à aucun niveau), tout le reste (fichier,
/// lien) par `unlink` : un lien est retiré, sa cible n'est jamais touchée ; un dossier qui porte
/// un nom de base ou de verrou n'est pas supprimé (échec rapporté).
fn remove_entry(path: &Path) -> std::io::Result<()> {
    let md = fs::symlink_metadata(path)?;
    if md.is_dir() && path.extension().is_some_and(|e| e == "segs") {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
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
    /// Verrou qui ne s'ouvre ou ne se sonde pas : cause de l'échec.
    Failed(std::io::ErrorKind),
}

fn probe_lock(lock_path: &Path) -> Probe {
    match File::options().read(true).write(true).open(lock_path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Probe::Gone,
        Err(e) => Probe::Failed(e.kind()),
        Ok(file) => match file.try_lock() {
            Ok(()) => Probe::Dead(file),
            Err(TryLockError::WouldBlock) => Probe::Live,
            Err(TryLockError::Error(e)) => Probe::Failed(e.kind()),
        },
    }
}

/// Note `path`, illisible pour la cause `kind` : accès refusé (`refused`) ou autre
/// (`unreadable`).
fn unreadable_logged(path: PathBuf, kind: std::io::ErrorKind, report: &mut CleanupReport) {
    if kind == std::io::ErrorKind::PermissionDenied {
        report.refused.push(path);
    } else {
        report.unreadable.push(path);
    }
}

/// Fichiers d'un `.lock.new` plus anciens que ce délai et déverrouillés : laissés par un arrêt brutal.
const STALE_LOCK_NEW: Duration = Duration::from_secs(60);

/// Nettoie `dir` ; la liste du dossier en échec est rendue (l'appelant décide), une entrée
/// illisible de la liste note le dossier dans `unreadable` (une fois). Les noms qui ne sont pas
/// de l'UTF-8 ne sont jamais les nôtres : ignorés.
fn cleanup(dir: &Path, own_instance: &str, report: &mut CleanupReport) -> std::io::Result<()> {
    let mut entry_failed = false;
    let names: Vec<String> = fs::read_dir(dir)?
        .filter_map(|e| {
            entry_failed |= e.is_err();
            e.ok()
        })
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    if entry_failed {
        report.unreadable.push(dir.to_owned());
    }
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
                    if parse_name(n).and_then(|k| k.data_of()) == Some(inst) {
                        remove_logged(dir.join(n.as_str()), report);
                    }
                }
                remove_logged(lock_path, report);
            }
            Probe::Live => report.kept_live += 1,
            Probe::Failed(kind) => unreadable_logged(lock_path, kind, report),
            Probe::Gone => {} // supprimé entre-temps par une autre instance
        }
    }
    // Bases absentes de la liste des verrous : on ne décide pas sur la liste, on sonde le verrou
    // (une instance vivante a pu le renommer après notre lecture du dossier).
    for n in &sorted {
        let Some(inst) = parse_name(n).and_then(|k| k.data_of()) else {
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
            Probe::Failed(kind) => unreadable_logged(lock_path, kind, report),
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

/// PID d'un dossier `ma-store-<pid>-<nonce hex de 16 chiffres>` de [`Workspace::temporary`].
fn temporary_pid(name: &str) -> Option<u32> {
    let (pid, nonce) = name.strip_prefix("ma-store-")?.split_once('-')?;
    let hex = nonce.len() == 16
        && nonce
            .bytes()
            .all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'));
    if !hex || pid.is_empty() || !pid.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    pid.parse().ok()
}

/// Supprime les dossiers de [`Workspace::temporary`] laissés dans `tmp` par des processus tués
/// (jamais de `Drop`). Un dossier n'est touché que si son PID n'est pas `own_pid` et n'existe
/// plus (`alive` faux : un PID réutilisé par un processus vivant garde son dossier), si sa date de
/// modification a au moins [`STALE_LOCK_NEW`] (un PID vu mort à tort, depuis un autre espace de
/// PID qui partage `/tmp`, peut avoir créé son dossier sans encore son verrou), et s'il passe
/// les vérifications du dossier de repli (`check_private_dir` : pas un lien, à `uid`, 0700). Son
/// contenu passe par le nettoyage du dossier de travail (seuls les fichiers d'instances mortes,
/// verrou sondé, sont supprimés), puis le dossier est supprimé s'il est vide : un fichier
/// étranger le garde. Au mieux : aucune erreur n'est rendue.
fn sweep_temporaries(tmp: &Path, own_pid: u32, uid: u32, alive: &dyn Fn(u32) -> bool) {
    let Ok(entries) = fs::read_dir(tmp) else {
        return;
    };
    for e in entries.filter_map(Result::ok) {
        let Some(pid) = e.file_name().to_str().and_then(temporary_pid) else {
            continue;
        };
        if pid == own_pid || alive(pid) {
            continue;
        }
        let dir = e.path();
        if check_private_dir(&dir, uid).is_err() {
            continue;
        }
        // Dossier récent : peut-être celui d'un processus vivant vu mort (autre espace de PID
        // partageant `/tmp`), encore vide entre sa création et celle de son verrou.
        let old = fs::symlink_metadata(&dir)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| SystemTime::now().duration_since(t).ok())
            .is_some_and(|age| age >= STALE_LOCK_NEW);
        if !old {
            continue;
        }
        let mut report = CleanupReport::default();
        if cleanup(&dir, "", &mut report).is_ok() {
            let _ = fs::remove_dir(&dir);
        }
    }
}

/// Raison pour laquelle un dossier de travail (principal ou de repli) est refusé.
fn unsafe_dir(path: &Path, reason: &'static str) -> StoreError {
    StoreError::UnsafeWorkDir(Box::new(
        Message::new(&WORKDIR_UNSAFE, Severity::Error, Family::File, "store")
            .param("dir", Param::Text(path.to_string_lossy().into_owned()))
            .param("reason", Param::Text(reason.to_owned())),
    ))
}

/// Vérifie (sans suivre les liens) que `path` est un dossier du propriétaire `uid`, puis passe
/// ses métadonnées à `mode_ok`, qui rend le motif d'un refus. Motifs : `symlink`,
/// `not-a-directory`, `owner`, puis ceux de `mode_ok` (`mode`, `accounts`). Les droits ne sont
/// jamais corrigés.
fn check_dir(
    path: &Path,
    uid: u32,
    mode_ok: &dyn Fn(&fs::Metadata) -> Result<(), &'static str>,
) -> Result<(), StoreError> {
    check_dir_md(path, &fs::symlink_metadata(path)?, uid, mode_ok)
}

/// [`check_dir`] sur des métadonnées déjà lues (`lstat` du chemin, ou `fstat` d'un dossier
/// ouvert) ; `path` ne sert qu'au message.
fn check_dir_md(
    path: &Path,
    md: &fs::Metadata,
    uid: u32,
    mode_ok: &dyn Fn(&fs::Metadata) -> Result<(), &'static str>,
) -> Result<(), StoreError> {
    if md.file_type().is_symlink() {
        return Err(unsafe_dir(path, "symlink"));
    }
    if !md.is_dir() {
        return Err(unsafe_dir(path, "not-a-directory"));
    }
    if md.uid() != uid {
        return Err(unsafe_dir(path, "owner"));
    }
    mode_ok(md).map_err(|reason| unsafe_dir(path, reason))
}

/// Droits interdits sur le dossier de repli : aucun pour le groupe ni les autres (0700).
const PRIVATE_FORBIDDEN: u32 = 0o077;

/// Dossier de repli : à `uid`, sans aucun droit pour le groupe ni les autres (0700).
fn check_private_dir(path: &Path, uid: u32) -> Result<(), StoreError> {
    check_dir(path, uid, &private_mode)
}

fn private_mode(md: &fs::Metadata) -> Result<(), &'static str> {
    if md.mode() & PRIVATE_FORBIDDEN == 0 {
        Ok(())
    } else {
        Err("mode")
    }
}

/// Dossier de travail principal : à `uid`, pas un lien, jamais inscriptible par les autres, et
/// inscriptible par le groupe seulement si ce groupe est le groupe privé de l'utilisateur (voir
/// [`main_dir_verdict`]). Les noms des bases sont prévisibles et SQLite ouvre `-wal` et `-shm`
/// par leur chemin en suivant les liens : un tiers qui peut écrire dans le dossier pourrait y
/// poser un lien.
fn check_work_dir(path: &Path, uid: u32) -> Result<(), StoreError> {
    check_work_dir_md(path, &fs::symlink_metadata(path)?, uid, &|| {
        AccountSources::read(AclState::read(path))
    })
}

/// [`check_work_dir`] sur le dossier ouvert `handle` : mode, propriétaire (`fstat`) et ACL
/// (`fgetxattr`) lus sur le descripteur, jamais par le chemin (qui ne sert qu'au message).
fn check_work_dir_fd(path: &Path, handle: &File, uid: u32) -> Result<(), StoreError> {
    check_work_dir_fd_with(path, handle, uid, &AccountSources::read)
}

/// [`check_work_dir_fd`], les comptes lus par `accounts` à partir de l'ACL du descripteur
/// (tests : comptes injectés).
fn check_work_dir_fd_with(
    path: &Path,
    handle: &File,
    uid: u32,
    accounts: &dyn Fn(AclState) -> AccountSources,
) -> Result<(), StoreError> {
    check_work_dir_md(path, &handle.metadata()?, uid, &|| {
        accounts(AclState::of_fd(handle))
    })
}

/// [`check_work_dir`] sur des métadonnées déjà lues ; `sources` : ACL et comptes du même dossier,
/// lus seulement si le groupe peut écrire (cas d'un umask 002).
fn check_work_dir_md(
    path: &Path,
    md: &fs::Metadata,
    uid: u32,
    sources: &dyn Fn() -> AccountSources,
) -> Result<(), StoreError> {
    check_dir_md(path, md, uid, &|md| {
        main_dir_verdict(
            md.mode(),
            md.gid(),
            rustix::process::getegid().as_raw(),
            uid,
            sources,
        )
        .into_result()
    })
}

/// Issue de la vérification du mode du dossier de travail principal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Accepted,
    /// Refus par les bits du mode (motif `mode`).
    Mode,
    /// Écriture du groupe refusée faute de pouvoir établir un groupe privé : comptes, ACL ou
    /// `nsswitch.conf` (motif `accounts`).
    Accounts,
}

impl Verdict {
    fn into_result(self) -> Result<(), &'static str> {
        match self {
            Verdict::Accepted => Ok(()),
            Verdict::Mode => Err("mode"),
            Verdict::Accounts => Err("accounts"),
        }
    }
}

/// ACL d'accès (`system.posix_acl_access`) du dossier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AclState {
    /// Attribut absent, ou attributs étendus non pris en charge.
    Absent,
    Present,
    /// Autre erreur de lecture : vaut refus.
    Unknown,
}

impl AclState {
    /// Lit l'attribut sans suivre les liens. Avec une ACL, les bits du groupe du mode ne montrent
    /// que le masque, pas qui peut écrire.
    fn read(path: &Path) -> AclState {
        Self::from_query(rustix::fs::lgetxattr_query(path, "system.posix_acl_access"))
    }

    /// Lit l'attribut sur le dossier ouvert `handle`.
    fn of_fd(handle: &File) -> AclState {
        Self::from_query(rustix::fs::fgetxattr_query(
            handle,
            "system.posix_acl_access",
        ))
    }

    fn from_query(r: rustix::io::Result<usize>) -> AclState {
        match r {
            Ok(_) => AclState::Present,
            Err(e) if e == rustix::io::Errno::NODATA || e == rustix::io::Errno::NOTSUP => {
                AclState::Absent
            }
            Err(_) => AclState::Unknown,
        }
    }
}

/// Ce qu'il faut lire pour juger un dossier inscriptible par le groupe ; `None` : illisible.
#[derive(Debug, Clone, PartialEq, Eq)]
struct AccountSources {
    acl: AclState,
    nsswitch: Option<String>,
    passwd: Option<String>,
    group: Option<String>,
}

impl AccountSources {
    /// ACL du dossier (`acl`, lue par l'appelant sur le chemin ou le descripteur du dossier jugé),
    /// puis `/etc/nsswitch.conf`, `/etc/passwd` et `/etc/group`. `getpwuid` et `getgrgid`
    /// demanderaient de l'`unsafe` (interdit hors `ma-ffmpeg`) : les comptes sont lus dans les
    /// fichiers, ce qui n'est sûr que si `nsswitch.conf` n'annonce pas d'autre source.
    fn read(acl: AclState) -> AccountSources {
        let text = |p: &str| {
            fs::read(p)
                .ok()
                .map(|b| String::from_utf8_lossy(&b).into_owned())
        };
        AccountSources {
            acl,
            nsswitch: text("/etc/nsswitch.conf"),
            passwd: text("/etc/passwd"),
            group: text("/etc/group"),
        }
    }
}

/// Sources de la base `db` dans `nsswitch.conf` (nom insensible à la casse, commentaires ôtés) :
/// `Ok(None)` si aucune ligne, `Err(())` si plusieurs.
fn nss_line<'a>(text: &'a str, db: &str) -> Result<Option<&'a str>, ()> {
    let mut lines = text.lines().filter_map(|l| {
        let l = l.split('#').next().unwrap_or("").trim();
        let (name, rest) = l.split_once(':')?;
        name.trim().eq_ignore_ascii_case(db).then_some(rest)
    });
    match (lines.next(), lines.next()) {
        (first, None) => Ok(first),
        _ => Err(()),
    }
}

/// Vrai si la liste ne cite que `files` et `systemd`, au moins une fois, actions `[...]` ôtées.
fn nss_sources_are_local(rest: &str) -> bool {
    let mut sources = String::new();
    let mut depth = 0u32;
    for c in rest.chars() {
        match c {
            '[' => depth += 1,
            ']' if depth > 0 => depth -= 1,
            ']' => return false,
            _ if depth == 0 => sources.push(c),
            _ => {}
        }
    }
    let mut words = sources.split_whitespace().peekable();
    depth == 0 && words.peek().is_some() && words.all(|w| w == "files" || w == "systemd")
}

/// Vrai si `nsswitch.conf` a une seule ligne `passwd:` et une seule ligne `group:`, et au plus une
/// ligne `initgroups:` (absente, glibc reprend `group`), chacune limitée aux sources `files` et
/// `systemd` (noms de base insensibles à la casse, commentaires et actions `[...]` ignorés).
/// `systemd` (userdb, utilisateurs dynamiques) est admis sans être lu : ses déclarations ne
/// s'écrivent que par root. Toute autre source (`ldap`, `sss`, `nis`, `compat`…), une ligne
/// `passwd`/`group` absente, une ligne en double ou mal formée : faux.
fn nsswitch_is_local(text: &str) -> bool {
    let required = ["passwd", "group"]
        .iter()
        .all(|db| matches!(nss_line(text, db), Ok(Some(rest)) if nss_sources_are_local(rest)));
    let initgroups = match nss_line(text, "initgroups") {
        Ok(None) => true,
        Ok(Some(rest)) => nss_sources_are_local(rest),
        Err(()) => false,
    };
    required && initgroups
}

/// Vrai si une ligne commence par `+` ou `-` (inclusion NIS de l'ancien mode `compat`).
fn has_compat_lines(text: &str) -> bool {
    text.lines()
        .any(|l| l.starts_with('+') || l.starts_with('-'))
}

/// Ce que les fichiers de comptes disent du groupe d'un dossier et de l'utilisateur courant.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Accounts {
    /// Nom de l'utilisateur courant ; `None` s'il est introuvable ou ambigu.
    user: Option<String>,
    /// Nom et membres déclarés du groupe ; `None` s'il est introuvable ou ambigu.
    group: Option<(String, Vec<String>)>,
    /// Un autre compte a ce groupe pour groupe primaire (membre implicite).
    other_primary: bool,
}

impl Accounts {
    /// Analyse les textes de `passwd` et de `group` : une entrée en double (même uid, même gid)
    /// rend la réponse introuvable.
    fn parse(passwd: &str, group: &str, uid: u32, gid: u32) -> Accounts {
        let mut user = None;
        let mut users = 0;
        let mut other_primary = false;
        for f in passwd.lines().map(|l| l.split(':').collect::<Vec<_>>()) {
            let (Some(name), Some(u), Some(g)) = (f.first(), f.get(2), f.get(3)) else {
                continue;
            };
            let (Ok(u), Ok(g)) = (u.parse::<u32>(), g.parse::<u32>()) else {
                continue;
            };
            if u == uid {
                users += 1;
                user = Some((*name).to_owned());
            } else if g == gid {
                other_primary = true;
            }
        }
        let mut grp = None;
        let mut groups = 0;
        for f in group.lines().map(|l| l.split(':').collect::<Vec<_>>()) {
            let (Some(name), Some(g)) = (f.first(), f.get(2)) else {
                continue;
            };
            if g.parse::<u32>() != Ok(gid) {
                continue;
            }
            groups += 1;
            let members = f
                .get(3)
                .map(|m| {
                    m.split(',')
                        .filter(|x| !x.is_empty())
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            grp = Some(((*name).to_owned(), members));
        }
        Accounts {
            user: user.filter(|_| users == 1),
            group: grp.filter(|_| groups == 1),
            other_primary,
        }
    }
}

/// Vrai si les comptes établissent un groupe privé : même nom que l'utilisateur, aucun membre
/// déclaré autre que lui, groupe primaire d'aucun autre compte.
fn is_private_group(a: &Accounts) -> bool {
    match (&a.user, &a.group) {
        (Some(user), Some((name, members))) => {
            name == user && !a.other_primary && members.iter().all(|m| m == user)
        }
        _ => false,
    }
}

/// Mode du dossier de travail principal. Jamais d'écriture pour les autres (0o002, `Mode`).
/// L'écriture du groupe (0o020) n'est acceptée que si toutes ces conditions tiennent, sinon
/// refus (`Mode` si le groupe du dossier n'est pas l'`egid`, `Accounts` pour le reste) :
/// - le groupe du dossier (`dir_gid`) est le groupe effectif du processus (`egid`) ;
/// - le dossier n'a pas d'ACL d'accès (lecture en erreur : refus) ;
/// - `nsswitch.conf` limite `passwd` et `group` à `files` et `systemd` ;
/// - `/etc/passwd` et `/etc/group` sont lisibles et sans ligne `+` ou `-` (compat NIS) ;
/// - le groupe est un groupe privé de l'utilisateur `uid` ([`is_private_group`]).
fn main_dir_verdict(
    mode: u32,
    dir_gid: u32,
    egid: u32,
    uid: u32,
    sources: impl FnOnce() -> AccountSources,
) -> Verdict {
    if mode & 0o002 != 0 {
        return Verdict::Mode;
    }
    if mode & 0o020 == 0 {
        return Verdict::Accepted;
    }
    if dir_gid != egid {
        return Verdict::Mode;
    }
    let s = sources();
    let (AclState::Absent, Some(ns), Some(pw), Some(gr)) = (
        s.acl,
        s.nsswitch.as_deref(),
        s.passwd.as_deref(),
        s.group.as_deref(),
    ) else {
        return Verdict::Accounts;
    };
    // U+FFFD : octets invalides remplacés par `from_utf8_lossy`, fichier de comptes douteux.
    let lossy = pw.contains('\u{FFFD}') || gr.contains('\u{FFFD}');
    if lossy || !nsswitch_is_local(ns) || has_compat_lines(pw) || has_compat_lines(gr) {
        return Verdict::Accounts;
    }
    if is_private_group(&Accounts::parse(pw, gr, uid, dir_gid)) {
        Verdict::Accepted
    } else {
        Verdict::Accounts
    }
}

/// Bit sticky : dans un tel dossier, seul le propriétaire d'une entrée la renomme ou la supprime.
const STICKY: u32 = 0o1000;

/// Ancêtre du dossier de travail : à root ou à l'utilisateur `uid`, et inscriptible ni par le
/// groupe ni par les autres, sauf bit sticky. Un lien symbolique n'est jugé que sur son
/// propriétaire (ses droits ne servent pas ; sa cible est vérifiée par le chemin canonique). Un
/// dossier de l'utilisateur inscriptible par le groupe est admis aux mêmes conditions que le
/// dossier principal ([`main_dir_verdict`] : groupe privé de l'utilisateur, sans ACL, comptes
/// locaux) : c'est le `~/.cache` en 0775 d'un umask 002 sous Ubuntu.
fn ancestor_is_safe(
    owner: u32,
    mode: u32,
    is_symlink: bool,
    uid: u32,
    group_verdict: impl FnOnce() -> Verdict,
) -> bool {
    if owner != 0 && owner != uid {
        return false;
    }
    if is_symlink || mode & STICKY != 0 || mode & 0o022 == 0 {
        return true;
    }
    owner == uid && group_verdict() == Verdict::Accepted
}

/// Vérifie chaque ancêtre de `dir` (existant) jusqu'à `/`, sur le chemin donné (rendu absolu)
/// puis sur le chemin canonique, sans suivre de lien ; refus `ancestor` (paramètre `dir` :
/// l'ancêtre refusé). Seul l'utilisateur ou root peut alors renommer ou remplacer un composant.
fn check_ancestors(dir: &Path, uid: u32) -> Result<(), StoreError> {
    let literal = std::path::absolute(dir)?;
    let canonical = fs::canonicalize(&literal)?;
    let egid = rustix::process::getegid().as_raw();
    // Chemin canonique parcouru seulement s'il diffère (lien ou `..` dans le chemin donné).
    let resolved = (canonical != literal).then_some(canonical.as_path());
    let all = literal.ancestors().skip(1);
    for p in all.chain(resolved.into_iter().flat_map(|c| c.ancestors().skip(1))) {
        let md = fs::symlink_metadata(p)?;
        let safe = ancestor_is_safe(
            md.uid(),
            md.mode(),
            md.file_type().is_symlink(),
            uid,
            || {
                main_dir_verdict(md.mode(), md.gid(), egid, uid, || {
                    AccountSources::read(AclState::read(p))
                })
            },
        );
        if !safe {
            return Err(unsafe_dir(p, "ancestor"));
        }
    }
    Ok(())
}

/// Ouvre le dossier `dir` sans suivre de lien.
fn open_dir(dir: &Path) -> Result<File, StoreError> {
    use rustix::fs::{Mode, OFlags};
    let fd = rustix::fs::open(
        dir,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(std::io::Error::from)?;
    Ok(File::from(fd))
}

/// Vérifie que `handle` (dossier ouvert) est encore le dossier au chemin `dir` : même
/// `(dev, ino)`, sans suivre de lien ; sinon refus `replaced` (chemin absent compris).
fn check_same_dir(handle: &File, dir: &Path) -> Result<(), StoreError> {
    let held = handle.metadata()?;
    let now = match fs::symlink_metadata(dir) {
        Ok(md) => md,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(unsafe_dir(dir, "replaced"));
        }
        Err(e) => return Err(e.into()),
    };
    if (held.dev(), held.ino()) == (now.dev(), now.ino()) {
        Ok(())
    } else {
        Err(unsafe_dir(dir, "replaced"))
    }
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

/// `dir` sans ses `/` de fin (`/` lui-même reste intact).
fn without_trailing_slashes(dir: &Path) -> &Path {
    use std::os::unix::ffi::OsStrExt;
    let mut b = dir.as_os_str().as_bytes();
    while b.len() > 1 && b.ends_with(b"/") {
        b = &b[..b.len() - 1];
    }
    Path::new(std::ffi::OsStr::from_bytes(b))
}

/// Premier ancêtre existant de `dir` (ou `dir` lui-même) : sert au `statfs` avant toute création.
fn existing_ancestor(dir: &Path) -> &Path {
    dir.ancestors()
        .find(|p| !p.as_os_str().is_empty() && p.exists())
        .unwrap_or_else(|| Path::new("."))
}

/// Dossier de repli sûr (0700 sur lui et son parent, ancêtres, local) : à nettoyer.
fn usable_fallback(fallback: &Path, uid: u32, is_remote: &dyn Fn(&Path) -> bool) -> bool {
    let private = fallback
        .parent()
        .into_iter()
        .filter(|p| !p.as_os_str().is_empty())
        .chain([fallback])
        .all(|p| check_private_dir(p, uid).is_ok());
    private && check_ancestors(fallback, uid).is_ok() && !is_remote(fallback)
}

/// Dossier principal sûr (mêmes règles qu'à l'ouverture) : à nettoyer.
fn usable_main(dir: &Path, uid: u32) -> bool {
    check_work_dir(dir, uid).is_ok() && check_ancestors(dir, uid).is_ok()
}

/// Nettoie aussi `dir`, l'autre dossier (principal ou repli), s'il existe. Existant mais refusé
/// par `usable` : `dir` est compté dans `unsafe_dirs` (jamais touché) ; d'accès refusé : dans
/// `refused` ; illisible pour une autre cause : dans `unreadable` ; jamais avalé.
/// Absent : rien.
fn cleanup_other(
    dir: &Path,
    usable: impl FnOnce() -> bool,
    own_instance: &str,
    report: &mut CleanupReport,
) {
    match fs::symlink_metadata(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Ok(_) if usable() => {
            if let Err(e) = cleanup(dir, own_instance, report) {
                unreadable_logged(dir.to_owned(), e.kind(), report);
            }
        }
        Ok(_) => report.unsafe_dirs.push(dir.to_owned()),
        Err(e) => unreadable_logged(dir.to_owned(), e.kind(), report),
    }
}

/// Taille de l'entrée `path` sans suivre de lien : un fichier, sa longueur ; un vrai dossier
/// (cache de segments), la somme des fichiers qu'il contient ; un lien, 0.
fn entry_bytes(path: &Path) -> u64 {
    let Ok(md) = fs::symlink_metadata(path) else {
        return 0;
    };
    if md.is_file() {
        return md.len();
    }
    if !md.is_dir() {
        return 0;
    }
    fs::read_dir(path).map_or(0, |entries| {
        entries
            .filter_map(Result::ok)
            .filter_map(|e| e.metadata().ok())
            .filter(fs::Metadata::is_file)
            .map(|m| m.len())
            .fold(0u64, u64::saturating_add)
    })
}

/// Ouvre le dossier `name` de `parent`, jamais à travers un lien.
fn open_dir_at(parent: impl AsFd, name: impl rustix::path::Arg) -> Result<OwnedFd, Errno> {
    use rustix::fs::{Mode, OFlags};
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    rustix::fs::openat(parent, name, flags, Mode::empty())
}

/// Noms des entrées du dossier ouvert `dir`, triés.
fn names_in(dir: &OwnedFd) -> Result<Vec<CString>, Errno> {
    let mut names = Vec::new();
    for e in rustix::fs::Dir::read_from(dir)? {
        let e = e?;
        let name = e.file_name();
        if !matches!(name.to_bytes(), b"." | b"..") {
            names.push(name.to_owned());
        }
    }
    names.sort();
    Ok(names)
}

/// Supprime tout le contenu du dossier ouvert `dir`, connu sous le nom `shown` (rapport
/// seulement) : tout part du descripteur, le chemin n'est jamais relu, donc un dossier ou un lien mis
/// à sa place entre-temps n'est pas touché.
fn empty_dir(dir: &OwnedFd, shown: &Path, report: &mut CleanupReport) {
    let Ok(names) = names_in(dir) else {
        report.unreadable.push(shown.to_owned());
        return;
    };
    for name in names {
        let path = shown.join(OsStr::from_bytes(name.to_bytes()));
        match remove_at(dir, &name) {
            Ok(()) => report.removed.push(path),
            Err(Errno::NOENT) => {}
            Err(_) => report.failed.push(path),
        }
    }
}

/// Supprime l'entrée `name` du dossier ouvert `parent` : un dossier avec son contenu, tout le reste
/// (lien compris) par `unlink`. Aucun lien n'est suivi, à aucun niveau.
fn remove_at(parent: &OwnedFd, name: &CStr) -> Result<(), Errno> {
    use rustix::fs::{AtFlags, unlinkat};
    match unlinkat(parent, name, AtFlags::empty()) {
        Err(e @ (Errno::ISDIR | Errno::PERM)) => {
            // `PERM` : aussi un fichier que l'utilisateur ne peut pas supprimer.
            let dir = open_dir_at(parent, name).map_err(|_| e)?;
            for child in names_in(&dir)? {
                match remove_at(&dir, &child) {
                    Ok(()) | Err(Errno::NOENT) => {}
                    Err(e) => return Err(e),
                }
            }
            unlinkat(parent, name, AtFlags::REMOVEDIR)
        }
        r => r,
    }
}

/// Octets des fichiers de l'arborescence `path`, sans suivre de lien ; un fichier lié plusieurs
/// fois (validation d'un `.part` : lien dur, puis suppression) compte une fois. `stat` lit une
/// entrée : `Continue(None)` l'ignore, `Break` arrête le parcours (`None` rendu).
fn tree_bytes(
    path: &Path,
    linked: &mut HashSet<(u64, u64)>,
    stat: &mut dyn FnMut(&Path) -> ControlFlow<(), Option<fs::Metadata>>,
) -> Option<u64> {
    let Ok(entries) = fs::read_dir(path) else {
        return Some(0);
    };
    let mut sum = 0u64;
    for e in entries.filter_map(Result::ok) {
        let path = e.path();
        let ControlFlow::Continue(md) = stat(&path) else {
            return None;
        };
        let n = match md {
            Some(m) if m.is_file() => {
                if m.nlink() > 1 && !linked.insert((m.dev(), m.ino())) {
                    0
                } else {
                    m.len()
                }
            }
            Some(m) if m.is_dir() => tree_bytes(&path, linked, stat)?,
            _ => 0,
        };
        sum = sum.saturating_add(n);
    }
    Some(sum)
}

/// Place libre du disque de `dir` pour un utilisateur ordinaire (`statvfs` : `f_bavail` blocs de
/// `f_frsize` octets) ; `None` si elle ne se lit pas.
#[must_use]
pub fn free_disk_bytes(dir: &Path) -> Option<u64> {
    let s = rustix::fs::statvfs(dir).ok()?;
    Some(s.f_bavail.saturating_mul(s.f_frsize))
}

/// Disque d'un dossier, pour savoir si deux dossiers se partagent la même place libre
/// ([`Disk::may_share`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Disk {
    /// Périphérique (`st_dev`).
    pub device: u64,
    /// Taille entière du système de fichiers, en octets.
    pub size: u64,
}

impl Disk {
    /// Disque de `dir` ; `None` s'il ne se lit pas.
    #[must_use]
    pub fn of(dir: &Path) -> Option<Disk> {
        let device = fs::metadata(dir).ok()?.dev();
        let s = rustix::fs::statvfs(dir).ok()?;
        let size = s.f_blocks.saturating_mul(s.f_frsize);
        Some(Disk { device, size })
    }

    /// Faux seulement si la place des deux est sûrement distincte. Le périphérique ne suffit pas à le
    /// dire : deux sous-volumes btrfs en ont deux, pour une seule place ; ils ont la même taille.
    #[must_use]
    pub fn may_share(&self, other: &Disk) -> bool {
        self.device == other.device || self.size == other.size
    }
}

/// `store-workspace-low-disk` si `free < max` (paramètres en Mio, arrondis vers le bas).
fn low_disk_message(dir: &Path, free: u64, max: u64) -> Option<Message> {
    (free < max).then(|| {
        Message::new(
            &WORKSPACE_LOW_DISK,
            Severity::Warning,
            Family::File,
            "store",
        )
        .param("dir", Param::Text(dir.to_string_lossy().into_owned()))
        .param("free", Param::UInt(free / MIB))
        .param("max", Param::UInt(max / MIB))
    })
}

impl Workspace {
    /// Ouvre l'espace dans `dir` (créé au besoin) : prend le verrou de l'instance, puis nettoie
    /// les fichiers des instances mortes, dans le dossier effectif **et** dans l'autre (le repli
    /// quand l'espace s'ouvre sur le principal, le principal quand il s'ouvre sur le repli), si
    /// celui-ci existe et passe les mêmes vérifications ; existant mais refusé, il n'est pas
    /// touché et figure dans [`CleanupReport::unsafe_dirs`]. Un dossier
    /// sur système de fichiers réseau est remplacé par `/var/tmp/media-analyzer-<uid>/work`
    /// (message `store-workdir-remote` dans le rapport), lui-même vérifié local
    /// ([`path_is_on_remote_fs`]) : distant aussi, l'ouverture est refusée
    /// ([`StoreError::UnsafeWorkDir`], message `store-workdir-fallback-remote`, paramètre `dir`).
    ///
    /// Le dossier effectif est vérifié sans suivre les liens, et refusé
    /// ([`StoreError::UnsafeWorkDir`], message `store-workdir-unsafe`) s'il est un lien
    /// symbolique (`symlink`), n'est pas un dossier (`not-a-directory`), n'appartient pas à
    /// l'utilisateur courant (`owner`), si les autres peuvent y écrire (`mode & 0o002`, `mode`),
    /// ou si le groupe peut y écrire (`mode & 0o020`) sans que toutes ces conditions tiennent :
    /// - le groupe du dossier est le groupe effectif du processus (sinon `mode`) ;
    /// - le dossier n'a pas d'ACL d'accès (`system.posix_acl_access`) ;
    /// - `/etc/nsswitch.conf` limite `passwd`, `group` et `initgroups` (si présente) aux sources
    ///   `files` et `systemd` (`systemd` n'est pas lu : il ne s'écrit que par root) ;
    /// - `/etc/passwd` et `/etc/group` sont lisibles, en UTF-8 valide, sans ligne `+` ou `-` ;
    /// - le groupe porte le nom de l'utilisateur, n'a aucun autre membre déclaré et n'est le
    ///   groupe primaire d'aucun autre compte.
    ///
    /// Ces quatre dernières conditions donnent le motif `accounts`. C'est le cas d'un dossier en
    /// 0775 créé avec un umask 002 sous Ubuntu, sans annuaire. Sur un poste LDAP ou sssd, ou avec
    /// une ACL, un dossier inscriptible par le groupe est refusé : `chmod g-w`, ou un
    /// `MA_WORK_DIR` en 0700. La vérification se fait à l'ouverture, sur `dir` sans ses `/` de
    /// fin. Le repli exige 0700 sur lui et son parent.
    ///
    /// Chaque ancêtre du dossier effectif jusqu'à `/` (chemin donné et chemin canonique) doit
    /// appartenir à root ou à l'utilisateur, et n'être inscriptible ni par le groupe ni par les
    /// autres, sauf bit sticky (`/tmp`, `/var/tmp`) ; un dossier de l'utilisateur inscriptible
    /// par son groupe privé est admis aux conditions du dossier lui-même. Sinon : motif
    /// `ancestor`, paramètre `dir` = l'ancêtre refusé. L'espace garde ensuite le dossier ouvert
    /// (voir [`Workspace::create_store`] et la documentation du module).
    ///
    /// Les dossiers absents sont créés en 0700 ; les droits d'un dossier existant ne sont jamais
    /// corrigés.
    ///
    /// Un disque qui a moins de place libre que la borne par défaut ([`DEFAULT_MAX_BYTES`]) est
    /// signalé (`store-workspace-low-disk`, dans le rapport et [`Workspace::startup_messages`]),
    /// sans échec.
    pub fn open(dir: &Path) -> Result<(Workspace, CleanupReport), StoreError> {
        let (mut ws, mut report) = Self::open_with_fs(dir, &path_is_on_remote_fs, &fallback_dir())?;
        if let Some(m) = ws.low_disk() {
            ws.startup_messages.push(m.clone());
            report.messages.push(m);
        }
        Ok((ws, report))
    }

    /// Comme [`Workspace::open`], avec le test « système de fichiers réseau » et le dossier de
    /// repli injectés (tests).
    pub fn open_with_fs(
        dir: &Path,
        is_remote: &dyn Fn(&Path) -> bool,
        fallback: &Path,
    ) -> Result<(Workspace, CleanupReport), StoreError> {
        // Sans `/` final : `lstat` et `lgetxattr` suivraient un lien sur le dernier composant.
        let dir = without_trailing_slashes(dir);
        let fallback = without_trailing_slashes(fallback);
        let uid = rustix::process::getuid().as_raw();
        // `statfs` avant de créer quoi que ce soit : jamais de dossier créé sur le réseau.
        if !is_remote(existing_ancestor(dir)) {
            // Dossiers absents créés en 0700 ; un dossier existant garde ses droits.
            DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
            check_work_dir(dir, uid)?;
            // Ouvert après la vérification (un lien est refusé avec son motif), puis revérifié
            // sur le descripteur (`fstat`) : un dossier substitué entre `lstat` et `open` ne
            // passe pas. Comparé au chemin une fois les ancêtres vérifiés.
            let handle = open_dir(dir)?;
            check_work_dir_fd(dir, &handle, uid)?;
            check_ancestors(dir, uid)?;
            check_same_dir(&handle, dir)?;
            let (ws, mut report) = Self::open_in(dir, handle, false, Vec::new())?;
            cleanup_other(
                fallback,
                || usable_fallback(fallback, uid, is_remote),
                &ws.instance,
                &mut report,
            );
            return Ok((ws, report));
        }
        if is_remote(existing_ancestor(fallback)) {
            return Err(StoreError::UnsafeWorkDir(Box::new(
                Message::new(
                    &WORKDIR_FALLBACK_REMOTE,
                    Severity::Error,
                    Family::File,
                    "store",
                )
                .param("dir", Param::Text(fallback.to_string_lossy().into_owned())),
            )));
        }
        let msg = Message::new(&WORKDIR_REMOTE, Severity::Warning, Family::File, "store")
            .param("dir", Param::Text(dir.to_string_lossy().into_owned()))
            .param(
                "fallback",
                Param::Text(fallback.to_string_lossy().into_owned()),
            );
        prepare_fallback(fallback, uid)?;
        let handle = open_dir(fallback)?;
        check_dir_md(fallback, &handle.metadata()?, uid, &private_mode)?;
        check_ancestors(fallback, uid)?;
        check_same_dir(&handle, fallback)?;
        let (ws, mut report) = Self::open_in(fallback, handle, false, vec![msg])?;
        // Le principal, distant, n'est jamais créé ; nettoyé s'il existe et reste sûr.
        cleanup_other(dir, || usable_main(dir, uid), &ws.instance, &mut report);
        Ok((ws, report))
    }

    /// Espace dans `dir`, déjà vérifié et ouvert (`handle`).
    fn open_in(
        dir: &Path,
        handle: File,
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
            dir_handle: handle,
            #[cfg(feature = "bench")]
            walks: Mutex::default(),
            next_db: AtomicU32::new(0),
            startup_messages: messages.clone(),
            owned_dir,
            max_bytes: AtomicU64::new(DEFAULT_MAX_BYTES),
            open_bases: Mutex::new(Vec::new()),
            caches: Mutex::new(Vec::new()),
            seg_clock: AtomicU64::new(0),
            budget: Mutex::new(()),
        };
        let mut report = CleanupReport {
            messages,
            ..CleanupReport::default()
        };
        cleanup(dir, &ws.instance, &mut report)?;
        Ok((ws, report))
    }

    /// Espace dans un dossier neuf sous `temp_dir()`, supprimé au `Drop` avec ses
    /// téléchargements (tests, fuzz) ; un test qui démarre un moteur prend [`TempWorkspace`]. Les
    /// dossiers `ma-store-<pid>-<nonce>` laissés par des processus tués sont d'abord supprimés
    /// (voir `sweep_temporaries`).
    pub fn temporary() -> Result<Workspace, StoreError> {
        let tmp = std::env::temp_dir();
        if Path::new("/proc/self").exists() {
            sweep_temporaries(
                &tmp,
                std::process::id(),
                rustix::process::getuid().as_raw(),
                &|pid| Path::new("/proc").join(pid.to_string()).exists(),
            );
        }
        let dir = tmp.join(format!("ma-store-{}-{:016x}", std::process::id(), nonce()));
        // Création exclusive : échoue si le nom existe déjà (lien ou dossier posé par un tiers).
        DirBuilder::new().mode(0o700).create(&dir)?;
        match open_dir(&dir).and_then(|h| Self::open_in(&dir, h, true, Vec::new())) {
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
    ///
    /// # Errors
    /// [`StoreError::UnsafeWorkDir`] (`store-workdir-unsafe`, motif `replaced`) si le dossier au
    /// chemin de l'espace n'est plus celui ouvert à l'ouverture (renommé, remplacé ou supprimé) ;
    /// sinon celles de la création de la base (`Io`, `Sqlite`).
    pub fn create_store(self: &Arc<Self>, opts: StoreOptions) -> Result<Arc<Store>, StoreError> {
        check_same_dir(&self.dir_handle, &self.dir)?;
        let n = self.next_db.fetch_add(1, Ordering::SeqCst);
        let path = self.dir.join(format!("{}-{n}.sqlite", self.instance));
        // Inscrite avant d'exister : un vidage ([`Workspace::empty`]) qui croise la création
        // est refusé (`Busy`) au lieu de supprimer ses fichiers.
        self.open_bases
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(path.clone());
        match Store::create(Arc::clone(self), path.clone(), opts) {
            Ok(store) => Ok(Arc::new(store)),
            Err(e) => {
                self.forget_base(&path);
                Err(e)
            }
        }
    }

    /// Fixe la borne des bases et des caches de l'instance (`None` : sans borne) ; appliquée
    /// aussitôt (les caches cèdent la place à la prochaine mise en cache ou au prochain
    /// [`Workspace::over_budget`]). Par défaut : [`DEFAULT_MAX_BYTES`].
    pub fn set_max_bytes(&self, max: Option<u64>) {
        self.max_bytes.store(
            max.map_or(NO_LIMIT, |m| m.min(NO_LIMIT - 1)),
            Ordering::SeqCst,
        );
    }

    /// Borne courante (`None` : sans borne).
    #[must_use]
    pub fn max_bytes(&self) -> Option<u64> {
        let m = self.max_bytes.load(Ordering::SeqCst);
        (m != NO_LIMIT).then_some(m)
    }

    /// Place occupée dans le dossier (voir [`WorkspaceUsage::used_bytes`]), borne et place libre
    /// du disque. Les tailles se lisent sur les fichiers, sans suivre de lien.
    ///
    /// # Errors
    /// Liste du dossier en échec (`Io`).
    pub fn usage(&self) -> Result<WorkspaceUsage, StoreError> {
        let mut used = 0u64;
        for e in fs::read_dir(&self.dir)? {
            let e = e?;
            let Some(name) = e.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if parse_name(&name).is_some() {
                used = used.saturating_add(entry_bytes(&e.path()));
            }
        }
        let downloads = self.downloads_bytes();
        Ok(WorkspaceUsage {
            used_bytes: used.saturating_add(downloads),
            instance_bytes: self.open_bytes().saturating_add(downloads),
            max_bytes: self.max_bytes(),
            free_disk_bytes: free_disk_bytes(&self.dir),
        })
    }

    /// Message `store-workspace-low-disk` si le disque du dossier a moins de place libre que la
    /// borne ; `None` sans borne, ou si la place libre ne se lit pas.
    #[must_use]
    pub fn low_disk(&self) -> Option<Message> {
        low_disk_message(&self.dir, free_disk_bytes(&self.dir)?, self.max_bytes()?)
    }

    /// Vrai si les bases ouvertes **de l'instance** seules (`.sqlite`, `-wal`, `-shm`) dépassent
    /// la borne : les caches, eux, cèdent toujours la place. Avant de conclure, les segments en
    /// cache sont libérés (les moins récemment lus en premier) jusqu'à ce que bases, caches et
    /// écritures de segments en cours tiennent dans la borne, ou que les caches soient vides.
    /// Les écritures en cours (place réservée, non libérable) ne rendent jamais vrai : elles ne
    /// peuvent pas arrêter l'indexation. Toujours faux sans borne. Quelques `stat` par base
    /// ouverte : à appeler de loin en loin (l'indexeur le fait toutes les 4 096 entrées).
    pub fn over_budget(&self) -> bool {
        let Some(max) = self.max_bytes() else {
            return false;
        };
        let bases = self.bases_bytes();
        let _g = self.budget.lock().unwrap_or_else(PoisonError::into_inner);
        let reserved = self.reserved_bytes();
        self.shrink_caches(max.saturating_sub(bases.saturating_add(reserved)));
        bases > max
    }

    /// Vide l'espace de travail : supprime les bases et caches laissés par l'instance elle-même
    /// et par les instances arrêtées (avec leurs verrous), selon les règles du nettoyage du
    /// démarrage. Le verrou de l'instance et ceux des instances vivantes, leurs fichiers, et tout
    /// fichier dont le nom n'est pas celui d'une base, d'un cache ou d'un verrou restent. Aucun
    /// lien symbolique n'est suivi.
    ///
    /// # Errors
    /// [`StoreError::Busy`] (message `store-workspace-busy`) si une base ou un cache de
    /// l'instance est ouvert ; [`StoreError::UnsafeWorkDir`] (motif `replaced`) si le dossier a
    /// été remplacé depuis l'ouverture ; `Io` si la liste du dossier échoue.
    pub fn empty(&self) -> Result<CleanupReport, StoreError> {
        // Verrous tenus jusqu'au bout : aucune base ni aucun cache ne se crée pendant le vidage.
        let bases = self
            .open_bases
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let caches = self.caches.lock().unwrap_or_else(PoisonError::into_inner);
        if !bases.is_empty() || !caches.is_empty() {
            return Err(StoreError::Busy);
        }
        check_same_dir(&self.dir_handle, &self.dir)?;
        let mut report = CleanupReport::default();
        let mut own: Vec<String> = fs::read_dir(&self.dir)?
            .filter_map(Result::ok)
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| parse_name(n).and_then(|k| k.data_of()) == Some(self.instance.as_str()))
            .collect();
        own.sort();
        for n in own {
            remove_logged(self.dir.join(n), &mut report);
        }
        cleanup(&self.dir, &self.instance, &mut report)?;
        self.empty_downloads(&mut report);
        Ok(report)
    }

    /// Dossier des téléchargements `<espace>/downloads` (0700), créé à la demande ; compté dans
    /// [`WorkspaceUsage::used_bytes`] et [`WorkspaceUsage::instance_bytes`], vidé par
    /// [`Workspace::empty`]. Partagé par les instances : un fichier téléchargé reste jusqu'au
    /// vidage.
    ///
    /// # Errors
    /// [`StoreError::UnsafeWorkDir`] (motif `replaced`) si le dossier de l'espace a été remplacé,
    /// ou si `downloads` existe sans être un dossier (un lien n'est jamais suivi) ; `Io` si la
    /// création échoue.
    pub fn downloads_dir(&self) -> Result<PathBuf, StoreError> {
        check_same_dir(&self.dir_handle, &self.dir)?;
        let path = self.dir.join(DOWNLOADS);
        match DirBuilder::new().mode(0o700).create(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
        let md = fs::symlink_metadata(&path)?;
        if !md.is_dir() {
            return Err(unsafe_dir(&path, "replaced"));
        }
        Ok(path)
    }

    /// Dossier `downloads` d'un espace de travail rangé dans `dir`, sans ouvrir l'espace ni rien
    /// créer ; `None` s'il n'existe pas ou n'est pas un dossier (un lien n'est jamais suivi).
    #[must_use]
    pub fn existing_downloads_dir(dir: &Path) -> Option<PathBuf> {
        let path = dir.join(DOWNLOADS);
        let md = fs::symlink_metadata(&path).ok()?;
        md.is_dir().then_some(path)
    }

    /// Octets des fichiers sous `downloads` (sans suivre de lien) ; 0 s'il n'existe pas ou
    /// n'est pas un dossier.
    fn downloads_bytes(&self) -> u64 {
        self.downloads_bytes_with(&mut |p| ControlFlow::Continue(fs::symlink_metadata(p).ok()))
            .unwrap_or(0)
    }

    /// Octets des fichiers sous `downloads` (0 s'il n'existe pas ou n'est pas un dossier) ; chaque
    /// entrée (fichier ou dossier) est lue par `stat`, qui doit rendre ses métadonnées **sans suivre
    /// de lien** : `Continue(None)` ne la compte pas, `Break` arrête la mesure (`None` rendu).
    /// L'appelant écarte ainsi les fichiers en cours d'écriture, qu'il compte lui-même. Parcourt tout
    /// le dossier : à ne pas refaire à chaque écriture (M-13).
    pub fn downloads_bytes_with(
        &self,
        stat: &mut dyn FnMut(&Path) -> ControlFlow<(), Option<fs::Metadata>>,
    ) -> Option<u64> {
        let path = self.dir.join(DOWNLOADS);
        if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir()) {
            return Some(0);
        }
        #[cfg(feature = "bench")]
        let started = std::time::Instant::now();
        let bytes = tree_bytes(&path, &mut HashSet::new(), stat);
        #[cfg(feature = "bench")]
        self.walks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(started.elapsed());
        bytes
    }

    /// Banc seulement (feature `bench`) : durée de chaque parcours de `downloads` depuis
    /// l'ouverture ([`Workspace::usage`], [`Workspace::downloads_bytes_with`]), dans l'ordre (M-13).
    #[cfg(feature = "bench")]
    pub fn downloads_walks(&self) -> Vec<std::time::Duration> {
        self.walks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Octets des bases et des caches ouverts de l'instance ([`WorkspaceUsage::instance_bytes`] sans
    /// les téléchargements) : quelques `stat`, aucun parcours.
    pub fn open_bytes(&self) -> u64 {
        self.bases_bytes().saturating_add(self.caches_bytes())
    }

    /// Supprime le contenu de `downloads` (dossiers compris, sans suivre de lien) ; le dossier
    /// lui-même reste. Un `downloads` qui n'est pas un dossier n'est pas touché.
    fn empty_downloads(&self, report: &mut CleanupReport) {
        let path = self.dir.join(DOWNLOADS);
        match open_dir_at(&self.dir_handle, DOWNLOADS) {
            Ok(downloads) => empty_dir(&downloads, &path, report),
            // Absent, ou autre chose qu'un dossier (lien compris).
            Err(Errno::NOENT | Errno::NOTDIR | Errno::LOOP) => {}
            Err(_) => report.unreadable.push(path),
        }
    }

    /// Crée un cache de segments vide `<instance>-<n>.segs/` (0700) dans le dossier de l'espace ;
    /// il est supprimé à son `Drop`.
    ///
    /// # Errors
    /// Comme [`Workspace::create_store`] : dossier remplacé (`UnsafeWorkDir`), création (`Io`).
    pub fn create_seg_cache(self: &Arc<Self>) -> Result<Arc<SegCache>, StoreError> {
        let mut caches = self.caches.lock().unwrap_or_else(PoisonError::into_inner);
        check_same_dir(&self.dir_handle, &self.dir)?;
        let n = self.next_db.fetch_add(1, Ordering::SeqCst);
        let path = self.dir.join(format!("{}-{n}.segs", self.instance));
        // Création exclusive : échoue si le nom existe déjà (lien ou dossier posé par un tiers).
        DirBuilder::new().mode(0o700).create(&path)?;
        let cache = Arc::new(SegCache::new(Arc::clone(self), path.clone()));
        caches.push((path, Arc::downgrade(&cache)));
        Ok(cache)
    }

    /// Octets des bases ouvertes de l'instance (`.sqlite`, `-wal`, `-shm`).
    fn bases_bytes(&self) -> u64 {
        let bases = self
            .open_bases
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        bases
            .iter()
            .flat_map(|p| {
                ["", "-wal", "-shm"].map(|suffix| {
                    let mut name = p.clone().into_os_string();
                    name.push(suffix);
                    fs::symlink_metadata(PathBuf::from(name)).map_or(0, |m| m.len())
                })
            })
            .fold(0u64, u64::saturating_add)
    }

    /// Caches ouverts de l'instance.
    fn live_caches(&self) -> Vec<Arc<SegCache>> {
        self.caches
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter_map(|(_, w)| w.upgrade())
            .collect()
    }

    /// Octets des caches ouverts de l'instance (écritures en cours comprises).
    fn caches_bytes(&self) -> u64 {
        self.live_caches()
            .iter()
            .map(|c| c.charged_bytes())
            .fold(0u64, u64::saturating_add)
    }

    /// Libère les segments les moins récemment lus, tous caches confondus, jusqu'à ce que les
    /// segments en cache (hors écritures en cours) tiennent dans `target` octets. À appeler sous
    /// `budget`.
    fn shrink_caches(&self, target: u64) {
        let caches = self.live_caches();
        loop {
            let total = caches
                .iter()
                .map(|c| c.bytes())
                .fold(0u64, u64::saturating_add);
            if total <= target {
                return;
            }
            let oldest = caches
                .iter()
                .filter_map(|c| c.oldest().map(|(key, t)| (t, key, c)))
                .min_by_key(|&(t, key, _)| (t, key));
            let Some((_, key, cache)) = oldest else {
                return;
            };
            cache.evict(key);
        }
    }

    /// Prochain instant de l'horloge des lectures de segments.
    pub(crate) fn seg_tick(&self) -> u64 {
        self.seg_clock.fetch_add(1, Ordering::Relaxed)
    }

    /// Octets réservés par les écritures de segments en cours, tous caches de l'instance.
    fn reserved_bytes(&self) -> u64 {
        self.live_caches()
            .iter()
            .map(|c| c.reserved())
            .fold(0u64, u64::saturating_add)
    }

    /// Fait la place d'un segment de `len` octets dans les caches : rend faux sans rien libérer
    /// si le segment ne tient pas même caches vidés (bases, écritures en cours des caches et
    /// `len` au-delà de la borne). À appeler sous la garde rendue par
    /// [`Workspace::budget_guard`] ; l'appelant réserve `len` sous la même garde.
    pub(crate) fn make_room(&self, len: u64) -> bool {
        let Some(max) = self.max_bytes() else {
            return true;
        };
        let fixed = self
            .bases_bytes()
            .saturating_add(self.reserved_bytes())
            .saturating_add(len);
        let Some(target) = max.checked_sub(fixed) else {
            return false;
        };
        self.shrink_caches(target);
        true
    }

    /// Garde des mises en cache et des libérations.
    pub(crate) fn budget_guard(&self) -> std::sync::MutexGuard<'_, ()> {
        self.budget.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// La base `path` est fermée ([`Store::discard`]). Idempotent.
    pub(crate) fn forget_base(&self, path: &Path) {
        self.open_bases
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|p| p != path);
    }

    /// Le cache `path` est fermé (son `Drop`). Idempotent.
    pub(crate) fn forget_cache(&self, path: &Path) {
        self.caches
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|(p, _)| p != path);
    }

    /// Supprime le dossier de [`Workspace::temporary`] avec tout son contenu, téléchargements
    /// compris ; jamais le dossier de travail du produit ([`Workspace::open`]), ni un dossier
    /// posé à la place du nôtre. Aucun lien n'est suivi. Idempotent.
    fn remove_owned_dir(&self) {
        /// Essais : un fil qui tient encore l'espace peut créer un fichier pendant le parcours.
        const TRIES: usize = 100;
        for _ in 0..TRIES {
            if !self.owned_dir || check_same_dir(&self.dir_handle, &self.dir).is_err() {
                return;
            }
            if fs::remove_dir_all(&self.dir).is_ok() {
                return;
            }
            std::thread::yield_now();
        }
    }

    /// Supprime le fichier de verrou (le verrou reste tenu jusqu'à la fermeture du processus).
    /// Idempotent.
    fn remove_lock_file(&self) {
        let _ = ignore_not_found(fs::remove_file(&self.lock_path));
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        self.remove_lock_file();
        if self.owned_dir {
            // Les téléchargements n'ont pas d'autre propriétaire. Une base ou un cache oublié
            // garde le dossier : les essais du retrait des bases doivent le voir.
            if check_same_dir(&self.dir_handle, &self.dir).is_ok() {
                self.empty_downloads(&mut CleanupReport::default());
                let _ = fs::remove_dir(self.dir.join(DOWNLOADS));
            }
            let _ = fs::remove_dir(&self.dir);
        }
    }
}

/// Espace temporaire d'un test ([`Workspace::temporary`]), dont le dossier est supprimé avec tout
/// son contenu quand cette valeur est lâchée, échec d'une assertion compris, **même si un autre
/// détenteur reste** : un fil détaché (ouverture abandonnée, encore bloquée) peut tenir l'espace
/// jusqu'à la fin du processus, dont les `Drop` ne passent alors jamais. À lâcher après le moteur
/// qui s'en sert.
#[derive(Debug)]
pub struct TempWorkspace(Arc<Workspace>);

impl TempWorkspace {
    /// [`Workspace::temporary`].
    ///
    /// # Errors
    /// Comme [`Workspace::temporary`].
    pub fn new() -> Result<TempWorkspace, StoreError> {
        Workspace::temporary().map(|w| TempWorkspace(Arc::new(w)))
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        self.0.remove_owned_dir();
    }
}

impl std::ops::Deref for TempWorkspace {
    type Target = Arc<Workspace>;
    fn deref(&self) -> &Arc<Workspace> {
        &self.0
    }
}

static SHARED: Mutex<Option<Arc<Workspace>>> = Mutex::new(None);

/// Espace de l'application : un seul à la fois par processus, dans [`default_work_dir`]. Après
/// [`release_shared_workspace`], un nouvel appel ouvre une nouvelle instance (nouveau verrou).
///
/// Ouvre l'espace partagé une fois ; le rapport de nettoyage n'est rendu qu'à la 1re ouverture
/// (`Some`), les appels suivants rendent `None` (les messages restent lisibles par
/// [`Workspace::startup_messages`]).
pub fn shared_workspace() -> Result<(Arc<Workspace>, Option<CleanupReport>), StoreError> {
    let mut guard = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(w) = &*guard {
        return Ok((Arc::clone(w), None));
    }
    let dir = default_work_dir().ok_or_else(|| {
        StoreError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "dossier de travail introuvable (ni MA_WORK_DIR, ni XDG_CACHE_HOME, ni HOME)",
        ))
    })?;
    let (ws, report) = Workspace::open(&dir)?;
    let ws = Arc::new(ws);
    *guard = Some(Arc::clone(&ws));
    Ok((ws, Some(report)))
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
    use std::os::unix::fs::PermissionsExt;

    /// `downloads` remplacé par un lien une fois ouvert : seul le contenu du dossier ouvert est
    /// supprimé, jamais celui de la cible.
    #[ma_trace::covers("WORK.EMPTY.01")]
    #[test]
    fn downloads_replaced_after_opening_never_empties_the_target() {
        let d = tempfile::tempdir().unwrap();
        let (dl, moved, victim) = (
            d.path().join("downloads"),
            d.path().join("moved"),
            d.path().join("victim"),
        );
        fs::create_dir_all(dl.join("a/b")).unwrap();
        fs::write(dl.join("a/b/x.ts"), b"x").unwrap();
        fs::write(dl.join("y.ts"), b"y").unwrap();
        fs::create_dir(&victim).unwrap();
        fs::write(victim.join("keep"), b"k").unwrap();
        std::os::unix::fs::symlink(&victim, dl.join("a/lien")).unwrap();
        let parent = File::open(d.path()).unwrap();
        let open = open_dir_at(&parent, "downloads").unwrap();
        fs::rename(&dl, &moved).unwrap();
        std::os::unix::fs::symlink(&victim, &dl).unwrap();
        let mut report = CleanupReport::default();
        empty_dir(&open, &dl, &mut report);
        assert_eq!(report.removed, [dl.join("a"), dl.join("y.ts")]);
        assert!(report.failed.is_empty() && report.unreadable.is_empty());
        assert_eq!(fs::read_dir(&moved).unwrap().count(), 0);
        assert_eq!(fs::read(victim.join("keep")).unwrap(), b"k");
        // Un lien n'est jamais ouvert.
        assert!(matches!(
            open_dir_at(&parent, "downloads"),
            Err(Errno::LOOP | Errno::NOTDIR)
        ));
    }

    #[test]
    fn disks_are_distinct_only_when_certain() {
        let disk = |device, size| Disk { device, size };
        assert!(disk(1, 10).may_share(&disk(1, 10)));
        // Sous-volumes btrfs : périphériques différents, même système de fichiers.
        assert!(disk(1, 10).may_share(&disk(2, 10)));
        assert!(!disk(1, 10).may_share(&disk(2, 20)));
        let d = tempfile::tempdir().unwrap();
        let here = Disk::of(d.path()).unwrap();
        assert!(here.may_share(&Disk::of(d.path()).unwrap()));
        assert_eq!(Disk::of(&d.path().join("absent")), None);
    }

    /// Revue finale M6a R-m11 : le repli du produit est `/var/tmp/media-analyzer-<uid>/work`
    /// (jamais touché par les tests, qui injectent le leur).
    #[test]
    fn product_fallback_is_under_var_tmp_per_user() {
        let uid = rustix::process::getuid().as_raw();
        assert_eq!(
            fallback_dir(),
            PathBuf::from(format!("/var/tmp/media-analyzer-{uid}/work"))
        );
    }

    #[ma_trace::covers("WORK.MAX.01")]
    #[test]
    fn low_disk_message_when_free_below_max() {
        let dir = Path::new("/w");
        let m = low_disk_message(dir, 10 * MIB, 20 * MIB).unwrap();
        assert_eq!(m.id, "store-workspace-low-disk");
        assert!(
            m.params
                .iter()
                .any(|(k, v)| *k == "free" && *v == Param::UInt(10))
        );
        assert!(
            m.params
                .iter()
                .any(|(k, v)| *k == "max" && *v == Param::UInt(20))
        );
        assert!(low_disk_message(dir, 20 * MIB, 20 * MIB).is_none());
    }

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
            parse_name("ma-12-ab0f-3.sqlite-journal"),
            Some(Kind::Db("ma-12-ab0f"))
        );
        assert_eq!(
            parse_name("ma-12-ab0f.lock.new"),
            Some(Kind::LockNew("ma-12-ab0f"))
        );
        assert_eq!(
            parse_name("ma-12-ab0f-4.segs"),
            Some(Kind::Segs("ma-12-ab0f"))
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
            "ma-12-ab-3.sqlite-journals",
            "ma-12-ab.segs",
            "ma-12-ab-x.segs",
            "ma-12-ab-3.segs.old",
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
        let (ws, _) = open_here(&tempdir(), true).unwrap();
        let ws = Arc::new(ws);
        let store = ws.create_store(StoreOptions::default()).unwrap();
        // Instance « vivante » : un second espace dans le même dossier ; la liste, périmée,
        // ne mentionne que sa base et pas son verrou (renommé après la lecture du dossier).
        let (me, _) = open_here(ws.dir(), false).unwrap();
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

    fn open_here(dir: &Path, owned: bool) -> Result<(Workspace, CleanupReport), StoreError> {
        Workspace::open_in(dir, open_dir(dir).unwrap(), owned, Vec::new())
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

    fn acc(user: &str, group: &str, members: &[&str], other_primary: bool) -> Accounts {
        Accounts {
            user: Some(user.to_owned()),
            group: Some((
                group.to_owned(),
                members.iter().map(|m| (*m).to_owned()).collect(),
            )),
            other_primary,
        }
    }

    const PASSWD: &str = "root:x:0:0:root:/root:/bin/sh\nbob:x:7:7::/home/bob:/bin/sh\n";
    const GROUP: &str = "root:x:0:\nbob:x:7:\nstaff:x:8:bob,eve\n";
    const NSS: &str = "passwd: files systemd\ngroup: files systemd\n";

    fn sources(acl: AclState, nss: &str, passwd: &str, group: &str) -> AccountSources {
        AccountSources {
            acl,
            nsswitch: Some(nss.to_owned()),
            passwd: Some(passwd.to_owned()),
            group: Some(group.to_owned()),
        }
    }

    fn verdict(mode: u32, dir_gid: u32, src: AccountSources) -> Verdict {
        main_dir_verdict(mode, dir_gid, 7, 7, || src)
    }

    #[test]
    fn main_dir_mode_rule() {
        let ok = || sources(AclState::Absent, NSS, PASSWD, GROUP);
        let never = || -> AccountSources { panic!("sources lues sans écriture du groupe") };
        // Sans écriture du groupe ni des autres : accepté sans rien lire.
        for m in [0o700, 0o750, 0o755] {
            assert_eq!(
                main_dir_verdict(m, 7, 7, 7, never),
                Verdict::Accepted,
                "{m:o}"
            );
        }
        // Écriture des autres : toujours refusée, même avec un groupe privé.
        for m in [0o757, 0o777, 0o702] {
            assert_eq!(verdict(m, 7, ok()), Verdict::Mode, "{m:o}");
        }
        // 0775 et 0770 avec le groupe privé de l'utilisateur : acceptés (umask 002).
        assert_eq!(verdict(0o775, 7, ok()), Verdict::Accepted);
        assert_eq!(verdict(0o770, 7, ok()), Verdict::Accepted);
        let self_member = GROUP.replace("bob:x:7:", "bob:x:7:bob");
        assert_eq!(
            verdict(
                0o775,
                7,
                sources(AclState::Absent, NSS, PASSWD, &self_member)
            ),
            Verdict::Accepted
        );
        // Groupe du dossier autre que le groupe effectif : `mode`.
        assert_eq!(main_dir_verdict(0o775, 8, 7, 7, ok), Verdict::Mode);
        // Groupe partagé : membres, autre nom, groupe primaire d'un autre compte.
        let shared = |g: &str| verdict(0o775, 7, sources(AclState::Absent, NSS, PASSWD, g));
        assert_eq!(
            shared(&GROUP.replace("bob:x:7:", "bob:x:7:eve")),
            Verdict::Accounts
        );
        assert_eq!(
            shared(&GROUP.replace("bob:x:7:", "staff2:x:7:")),
            Verdict::Accounts
        );
        let carl = format!("{PASSWD}carl:x:9:7::/:/bin/sh\n");
        assert_eq!(
            verdict(0o775, 7, sources(AclState::Absent, NSS, &carl, GROUP)),
            Verdict::Accounts
        );
        // Utilisateur ou groupe introuvable, fichiers illisibles : `accounts`.
        assert_eq!(
            verdict(
                0o775,
                7,
                sources(AclState::Absent, NSS, "root:x:0:0::/:/bin/sh\n", GROUP)
            ),
            Verdict::Accounts
        );
        assert_eq!(
            verdict(
                0o775,
                7,
                sources(AclState::Absent, NSS, PASSWD, "root:x:0:\n")
            ),
            Verdict::Accounts
        );
        for f in 0..3 {
            let mut s = ok();
            *[&mut s.nsswitch, &mut s.passwd, &mut s.group][f] = None;
            assert_eq!(
                verdict(0o775, 7, s),
                Verdict::Accounts,
                "source {f} illisible"
            );
        }
    }

    #[test]
    fn acl_refuses_group_write() {
        use rustix::io::Errno;
        for acl in [AclState::Present, AclState::Unknown] {
            assert_eq!(
                verdict(0o775, 7, sources(acl, NSS, PASSWD, GROUP)),
                Verdict::Accounts,
                "{acl:?}"
            );
        }
        // Sans écriture du groupe, l'ACL n'est pas lue (le masque borne toute entrée nommée).
        assert_eq!(
            main_dir_verdict(0o755, 7, 7, 7, || panic!("ACL lue")),
            Verdict::Accepted
        );
        assert_eq!(AclState::from_query(Ok(28)), AclState::Present);
        assert_eq!(AclState::from_query(Err(Errno::NODATA)), AclState::Absent);
        assert_eq!(AclState::from_query(Err(Errno::NOTSUP)), AclState::Absent);
        assert_eq!(AclState::from_query(Err(Errno::ACCESS)), AclState::Unknown);
        assert_eq!(AclState::from_query(Err(Errno::RANGE)), AclState::Unknown);
    }

    #[test]
    fn nsswitch_sources_are_checked() {
        for ok in [
            "passwd: files\ngroup: files\n",
            "passwd:         files systemd\ngroup:          files systemd\nshadow: files\n",
            "# commentaire\npasswd: files # ldap\ngroup: systemd files\nhosts: files dns\n",
            "passwd: files [NOTFOUND=return] systemd\ngroup: files [ SUCCESS=return ]\n",
        ] {
            assert!(nsswitch_is_local(ok), "{ok:?}");
            assert_eq!(
                verdict(0o775, 7, sources(AclState::Absent, ok, PASSWD, GROUP)),
                Verdict::Accepted
            );
        }
        for bad in [
            "passwd: files ldap\ngroup: files\n",
            "passwd: files\ngroup: files sss\n",
            "passwd: compat\ngroup: compat\n",
            "passwd: files nis\ngroup: files\n",
            "group: files\n",
            "passwd: files\n",
            "",
            "# passwd: files\n# group: files\n",
            "passwd:\ngroup: files\n",
            "passwd: [NOTFOUND=return]\ngroup: files\n",
            "passwd: files [NOTFOUND=return\ngroup: files\n",
            "passwd: files ]\ngroup: files\n",
            "passwd: files\npasswd: ldap\ngroup: files\n",
        ] {
            assert!(!nsswitch_is_local(bad), "{bad:?}");
            assert_eq!(
                verdict(0o775, 7, sources(AclState::Absent, bad, PASSWD, GROUP)),
                Verdict::Accounts,
                "{bad:?}"
            );
        }
    }

    #[test]
    fn nsswitch_initgroups_and_case() {
        for ok in [
            "passwd: files\ngroup: files\ninitgroups: files\n",
            "passwd: files\ngroup: files\ninitgroups: files systemd\n",
            "passwd:\tfiles\ngroup:\tfiles\tsystemd\n",
            "Passwd: files\nGROUP: files\n",
        ] {
            assert!(nsswitch_is_local(ok), "{ok:?}");
        }
        for bad in [
            "passwd: files\ngroup: files\ninitgroups: sss\n",
            "passwd: files\ngroup: files\ninitgroups: files\ninitgroups: files\n",
            "Passwd: ldap\npasswd: files\ngroup: files\n",
            "passwd: files\ngroup: files\nGroup: files\n",
        ] {
            assert!(!nsswitch_is_local(bad), "{bad:?}");
        }
    }

    #[test]
    fn lossy_account_files_are_refused() {
        let pw = format!("{PASSWD}x\u{FFFD}y:x:9:9::/:/bin/sh\n");
        let gr = format!("{GROUP}g\u{FFFD}:x:9:\n");
        for (p, g) in [(pw.as_str(), GROUP), (PASSWD, gr.as_str())] {
            assert_eq!(
                verdict(0o775, 7, sources(AclState::Absent, NSS, p, g)),
                Verdict::Accounts
            );
        }
        // Le remplacement vient bien de `from_utf8_lossy` sur des octets invalides.
        assert!(String::from_utf8_lossy(b"bob\xff:x:7:").contains('\u{FFFD}'));
    }

    /// Règle des ancêtres : propriétaire root ou l'utilisateur ; ni groupe ni autres en écriture,
    /// sauf bit sticky ; groupe en écriture admis sur un dossier de l'utilisateur seulement si
    /// son groupe est privé.
    #[test]
    fn ancestor_rule() {
        let never = || -> Verdict { panic!("groupe jugé sans raison") };
        for (owner, mode) in [(0, 0o755), (7, 0o700), (7, 0o755), (0, 0o1777), (7, 0o1777)] {
            assert!(
                ancestor_is_safe(owner, mode, false, 7, never),
                "{owner} {mode:o}"
            );
        }
        // Autre propriétaire : refusé, même lien ou sticky.
        assert!(!ancestor_is_safe(8, 0o755, false, 7, never));
        assert!(!ancestor_is_safe(8, 0o1777, false, 7, never));
        assert!(!ancestor_is_safe(8, 0o777, true, 7, never));
        // Lien de root ou de l'utilisateur : ses droits ne comptent pas.
        assert!(ancestor_is_safe(0, 0o777, true, 7, never));
        // Écriture des autres sans sticky : refusée (le verdict du groupe la refuse aussi).
        assert!(!ancestor_is_safe(0, 0o777, false, 7, never));
        assert!(!ancestor_is_safe(7, 0o777, false, 7, || Verdict::Mode));
        // Écriture du groupe : root jamais, l'utilisateur selon le verdict du groupe privé.
        assert!(!ancestor_is_safe(0, 0o775, false, 7, never));
        assert!(ancestor_is_safe(7, 0o775, false, 7, || Verdict::Accepted));
        assert!(!ancestor_is_safe(7, 0o775, false, 7, || Verdict::Accounts));
    }

    #[test]
    fn trailing_slashes_are_removed() {
        assert_eq!(
            without_trailing_slashes(Path::new("/a/b//")),
            Path::new("/a/b")
        );
        assert_eq!(without_trailing_slashes(Path::new("a/")), Path::new("a"));
        assert_eq!(without_trailing_slashes(Path::new("/")), Path::new("/"));
        assert_eq!(without_trailing_slashes(Path::new("//")), Path::new("/"));
        assert_eq!(without_trailing_slashes(Path::new("a")), Path::new("a"));
    }

    #[test]
    fn nis_compat_lines_are_refused() {
        assert!(!has_compat_lines(PASSWD));
        for (pw, gr) in [
            (format!("{PASSWD}+::::::\n"), GROUP.to_owned()),
            (format!("{PASSWD}-eve::::::\n"), GROUP.to_owned()),
            (PASSWD.to_owned(), format!("{GROUP}+:::\n")),
            (PASSWD.to_owned(), format!("-staff:::\n{GROUP}")),
        ] {
            assert!(has_compat_lines(&pw) || has_compat_lines(&gr));
            assert_eq!(
                verdict(0o775, 7, sources(AclState::Absent, NSS, &pw, &gr)),
                Verdict::Accounts
            );
        }
    }

    #[test]
    fn accounts_are_parsed_from_passwd_and_group() {
        let passwd = "root:x:0:0:root:/root:/bin/sh\nbob:x:1000:1000::/home/bob:/bin/sh\n\
                      bad line\neve:x:1001:1001::/home/eve:/bin/sh\n";
        let group = "root:x:0:\nbob:x:1000:\nstaff:x:50:bob,eve\nodd\n";
        assert_eq!(
            Accounts::parse(passwd, group, 1000, 1000),
            acc("bob", "bob", &[], false)
        );
        assert_eq!(
            Accounts::parse(passwd, group, 1000, 50),
            acc("bob", "staff", &["bob", "eve"], false)
        );
        // Un autre compte a ce groupe pour groupe primaire.
        let shared = format!("{passwd}carl:x:1002:1000::/:/bin/sh\n");
        assert!(Accounts::parse(&shared, group, 1000, 1000).other_primary);
        // Introuvable ou en double : `None`.
        let a = Accounts::parse(passwd, group, 4242, 4242);
        assert_eq!((a.user, a.group), (None, None));
        let dup_user = format!("{passwd}alias:x:1000:1000::/:/bin/sh\n");
        assert_eq!(Accounts::parse(&dup_user, group, 1000, 1000).user, None);
        let dup_group = format!("{group}bob2:x:1000:\n");
        assert_eq!(Accounts::parse(passwd, &dup_group, 1000, 1000).group, None);
    }

    /// Test de câblage : un dossier en 0775 de l'utilisateur, avec le groupe primaire réel, est
    /// accepté ou refusé par `check_work_dir` exactement comme la fonction pure le décide sur les
    /// sources de la machine (accepté sur le poste de dev, d'après la dernière exécution).
    #[test]
    fn check_work_dir_applies_the_pure_verdict() {
        let d = tempdir();
        fs::set_permissions(&d, fs::Permissions::from_mode(0o775)).unwrap();
        let uid = rustix::process::getuid().as_raw();
        let gid = fs::metadata(&d).unwrap().gid();
        let egid = rustix::process::getegid().as_raw();
        let expected = main_dir_verdict(0o775, gid, egid, uid, || {
            AccountSources::read(AclState::read(&d))
        })
        .into_result();
        let res = check_work_dir(&d, uid);
        match (expected, &res) {
            (Ok(()), Ok(())) => {}
            (Err(reason), Err(StoreError::UnsafeWorkDir(m))) => {
                assert!(
                    m.params
                        .contains(&("reason", Param::Text(reason.to_owned())))
                );
            }
            other => panic!("{other:?}"),
        }
        fs::remove_dir(&d).unwrap();
    }

    /// Dossier de test supprimé (avec son contenu) à la sortie du test, échec compris.
    struct RemovedOnDrop(PathBuf);

    impl Drop for RemovedOnDrop {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// ACL d'accès qui donne `rwx` à un autre utilisateur (`id`), au format du noyau
    /// (`posix_acl_xattr` version 2 : en-tête, puis `(tag, perm, id)` triés par `tag`).
    fn acl_with_user(id: u32) -> Vec<u8> {
        const UNDEFINED: u32 = u32::MAX;
        let mut b = 2u32.to_le_bytes().to_vec();
        // USER_OBJ, USER, GROUP_OBJ, MASK, OTHER.
        for (tag, perm, id) in [
            (0x01u16, 7u16, UNDEFINED),
            (0x02, 7, id),
            (0x04, 7, UNDEFINED),
            (0x10, 7, UNDEFINED),
            (0x20, 0, UNDEFINED),
        ] {
            b.extend(tag.to_le_bytes());
            b.extend(perm.to_le_bytes());
            b.extend(id.to_le_bytes());
        }
        b
    }

    /// Mineur de revue de M5 : la vérification du dossier ouvert lit l'ACL sur le descripteur,
    /// comme son mode et son propriétaire. Dossier à ACL (groupe en écriture) remplacé au même
    /// chemin par un dossier sans ACL après l'ouverture : refusé (`accounts`) sur l'ACL du
    /// descripteur ; lue par le chemin, celle du remplaçant (aucune) le ferait accepter. Comptes
    /// injectés (groupe privé de l'utilisateur), indépendants de la machine.
    /// Dossier temporaire sans ACL POSIX (tmpfs sans ACL, montage `noacl`) : le cas ne se pose
    /// pas ; sauté avec un message visible, comme les tests VA-API sans GPU, sauf si `required`
    /// (`MA_REQUIRE_ACL=1`, fixé par `cargo xtask ci`) : alors le test échoue.
    fn without_acl(required: bool) {
        assert!(
            !required,
            "ACL POSIX non prises en charge dans {} (TMPDIR) alors que MA_REQUIRE_ACL=1 : \
             pointer TMPDIR vers un système de fichiers à ACL (voir BUILD.md)",
            std::env::temp_dir().display()
        );
        eprintln!(
            "ACL POSIX non prises en charge dans {} (TMPDIR) : test sauté",
            std::env::temp_dir().display()
        );
    }

    /// Revue finale du lot fix/dette-post-m5 : sans ACL POSIX dans TMPDIR, le test de l'ACL du
    /// descripteur est sauté, sauf sous `MA_REQUIRE_ACL=1` (fixé par `cargo xtask ci`) : il
    /// échoue alors au lieu de passer en vert sans rien vérifier.
    #[test]
    fn missing_acl_support_fails_only_when_required() {
        without_acl(false);
        let required = std::panic::catch_unwind(|| without_acl(true));
        assert!(required.is_err(), "MA_REQUIRE_ACL=1 : le saut est un échec");
    }

    #[test]
    fn open_dir_check_reads_the_acl_of_the_descriptor() {
        let uid = rustix::process::getuid().as_raw();
        let gid = rustix::process::getegid().as_raw();
        let base = RemovedOnDrop(tempdir());
        let base = &base.0;
        let d = base.join("work");
        DirBuilder::new().mode(0o770).create(&d).unwrap();
        fs::set_permissions(&d, fs::Permissions::from_mode(0o770)).unwrap();
        match rustix::fs::setxattr(
            &d,
            "system.posix_acl_access",
            &acl_with_user(uid.wrapping_add(1)),
            rustix::fs::XattrFlags::empty(),
        ) {
            Ok(()) => {}
            Err(e) if e == rustix::io::Errno::NOTSUP => {
                without_acl(std::env::var("MA_REQUIRE_ACL").is_ok_and(|v| v == "1"));
                return;
            }
            Err(e) => panic!("ACL non posée : {e}"),
        }
        assert_eq!(AclState::read(&d), AclState::Present);
        let handle = open_dir(&d).unwrap();
        fs::rename(&d, base.join("old")).unwrap();
        DirBuilder::new().mode(0o770).create(&d).unwrap();
        fs::set_permissions(&d, fs::Permissions::from_mode(0o770)).unwrap();
        assert_eq!(AclState::read(&d), AclState::Absent);
        let passwd = format!("me:x:{uid}:{gid}::/:/bin/sh\n");
        let group = format!("me:x:{gid}:\n");
        let accounts = |acl| sources(acl, NSS, &passwd, &group);
        // Sans ACL, le dossier en 0770 du groupe privé est accepté (comptes injectés).
        check_work_dir_fd_with(&d, &open_dir(&d).unwrap(), uid, &accounts).unwrap();
        match check_work_dir_fd_with(&d, &handle, uid, &accounts) {
            Err(StoreError::UnsafeWorkDir(m)) => {
                assert!(
                    m.params
                        .contains(&("reason", Param::Text("accounts".to_owned())))
                );
            }
            other => panic!("{other:?}"),
        }
    }

    /// Mineur de revue de M5 (test d'intégration d'un parent en 0775, absent : la CI met son
    /// dossier en 0700) : un dossier de travail sous un parent de l'utilisateur en 0775 est ouvert
    /// ou refusé (`ancestor`) par `Workspace::open_with_fs` exactement comme la règle pure le
    /// décide sur les sources de la machine (accepté sur le poste de dev : groupe privé, d'après
    /// la dernière exécution ; le cas refusé est couvert par `ancestor_rule`).
    #[test]
    fn group_writable_parent_follows_the_pure_ancestor_rule() {
        let base = RemovedOnDrop(tempdir());
        let base = &base.0;
        let parent = base.join("parent");
        DirBuilder::new().mode(0o775).create(&parent).unwrap();
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o775)).unwrap();
        let uid = rustix::process::getuid().as_raw();
        let egid = rustix::process::getegid().as_raw();
        let gid = fs::metadata(&parent).unwrap().gid();
        let expected = ancestor_is_safe(uid, 0o775, false, uid, || {
            main_dir_verdict(0o775, gid, egid, uid, || {
                AccountSources::read(AclState::read(&parent))
            })
        });
        let work = parent.join("work");
        let r = Workspace::open_with_fs(&work, &|_: &Path| false, &base.join("fallback"));
        match (expected, r) {
            (true, Ok((ws, _))) => assert_eq!(ws.dir(), work),
            (false, Err(StoreError::UnsafeWorkDir(m))) => {
                assert!(
                    m.params
                        .contains(&("reason", Param::Text("ancestor".to_owned())))
                );
            }
            (e, r) => panic!("règle pure : {e}, ouverture : {r:?}"),
        }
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
        assert_eq!(r.unreadable, vec![lock.clone()]);
        assert!(r.failed.is_empty(), "{:?}", r.failed);
        let mut r = CleanupReport::default();
        let names = vec!["ma-1-ab-0.sqlite".to_owned()];
        cleanup_listing(&d, "ma-9-cd", &names, Duration::ZERO, &mut r);
        assert_eq!(r.unreadable, vec![lock.clone()]);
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

    /// Recule la date de modification de `path` de deux minutes (au-delà de `STALE_LOCK_NEW`).
    fn age(path: &Path) {
        let old = SystemTime::now() - Duration::from_secs(120);
        File::open(path).unwrap().set_modified(old).unwrap();
    }

    /// Un dossier orphelin récent est laissé : un processus vivant vu mort (autre espace de PID
    /// partageant `/tmp`) peut être entre la création de son dossier et celle de son verrou. Un
    /// dossier plus ancien que `STALE_LOCK_NEW` est balayé.
    #[test]
    fn recent_orphan_temporary_dirs_are_kept() {
        let root = tempdir();
        let uid = rustix::process::getuid().as_raw();
        let recent = root.join("ma-store-1001-00000000000000aa");
        let old = root.join("ma-store-1002-00000000000000bb");
        for d in [&recent, &old] {
            DirBuilder::new().mode(0o700).create(d).unwrap();
        }
        age(&old);
        sweep_temporaries(&root, 3001, uid, &|_| false);
        assert!(recent.exists(), "dossier récent laissé");
        assert!(!old.exists(), "dossier ancien balayé");
        fs::remove_dir_all(&root).unwrap();
    }

    /// Dossiers `ma-store-<pid>-<nonce>` laissés par des processus tués : supprimés seulement si
    /// le PID n'existe plus, que le dossier est à nous (0700, pas un lien) et qu'il ne reste rien
    /// d'autre que les fichiers d'instances mortes.
    #[test]
    fn orphan_temporary_dirs_of_dead_pids_are_swept() {
        let root = tempdir();
        let uid = rustix::process::getuid().as_raw();
        let mk = |name: &str| {
            let d = root.join(name);
            DirBuilder::new().mode(0o700).create(&d).unwrap();
            d
        };
        let dead = mk("ma-store-1001-00000000000000aa");
        fs::write(dead.join("ma-1001-00000000000000aa.lock"), b"").unwrap();
        fs::write(dead.join("ma-1001-00000000000000aa-0.sqlite"), b"").unwrap();
        let empty_dead = mk("ma-store-1002-00000000000000bb");
        let alive = mk("ma-store-2001-00000000000000cc");
        fs::write(alive.join("ma-2001-00000000000000cc.lock"), b"").unwrap();
        let own = mk("ma-store-3001-00000000000000dd");
        // Fichier étranger : jamais supprimé, le dossier reste.
        let foreign = mk("ma-store-1003-00000000000000ee");
        fs::write(foreign.join("ma-1003-00000000000000ee.lock"), b"").unwrap();
        fs::write(foreign.join("notes.txt"), b"").unwrap();
        // Droits trop ouverts : laissé tel quel.
        let open = mk("ma-store-1004-00000000000000ff");
        fs::set_permissions(&open, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        fs::write(open.join("ma-1004-00000000000000ff.lock"), b"").unwrap();
        // Lien vers un dossier : ni suivi ni supprimé.
        let target = mk("cible");
        fs::write(target.join("ma-1005-0000000000000011.lock"), b"").unwrap();
        let link = root.join("ma-store-1005-0000000000000011");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        // Noms hors du motif.
        let odd = [
            mk("ma-store-1006"),
            mk("ma-store-x-0000000000000022"),
            mk("ma-store-1007-zz"),
            mk("ma-store-ut-0000000000000033"),
        ];

        // Tous anciens : seul l'âge ne les protège pas.
        for e in fs::read_dir(&root).unwrap() {
            age(&e.unwrap().path());
        }
        let alive_pids = |pid: u32| pid == 2001;
        sweep_temporaries(&root, 3001, uid, &alive_pids);

        assert!(!dead.exists(), "dossier d'un PID mort supprimé");
        assert!(!empty_dead.exists());
        assert!(alive.join("ma-2001-00000000000000cc.lock").exists());
        assert!(own.exists());
        assert_eq!(listing(&foreign), ["notes.txt"]);
        assert!(open.join("ma-1004-00000000000000ff.lock").exists());
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(target.join("ma-1005-0000000000000011.lock").exists());
        for d in &odd {
            assert!(d.exists(), "{}", d.display());
        }
        // Autre propriétaire : laissé (vérifié avec un uid qui n'est pas le nôtre).
        let other = mk("ma-store-1008-0000000000000044");
        age(&other);
        sweep_temporaries(&root, 3001, uid + 1, &alive_pids);
        assert!(other.exists());

        fs::remove_dir_all(&root).unwrap();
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
