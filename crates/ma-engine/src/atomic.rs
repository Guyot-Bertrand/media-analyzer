//! Fichier écrit d'un bloc : temporaire `.<nom>.<pid>.<n>.part` du dossier cible, `fsync`, puis
//! `rename` sur le chemin demandé (et `fsync` du dossier). Lâché sans [`AtomicFile::commit`]
//! (annulation, échec), le temporaire est supprimé : le chemin demandé n'est jamais touché, ni
//! créé, ni tronqué. Sert aux exports ([`crate::export`]) et au fichier de réglages
//! ([`crate::settings`]).
//!
//! - **Destination** : un dossier est refusé d'emblée (`Io { IsDirectory }`). Un lien
//!   symbolique est remplacé par le fichier (sa cible n'est pas touchée), un fichier en lecture
//!   seule aussi (le `rename` ne demande que le droit d'écrire dans le dossier). Un export refuse le
//!   contenu ouvert ([`Opened`]), par quelque chemin ou lien qu'il soit désigné, renommé depuis
//!   l'ouverture ou non : vérifié avant d'écrire, puis juste avant le `rename` ([`AtomicFile::export`]).
//! - **Vie du temporaire** : un verrou exclusif `flock` est tenu sur le temporaire de sa
//!   création jusqu'à la publication ou l'abandon (fermeture du fichier). Il est pris sur la
//!   description de fichier ouverte : deux exports du même processus s'excluent aussi.
//! - **Temporaires orphelins** (processus tué pendant un export : le noyau a rendu son verrou) :
//!   à la création, chaque `.<nom>.<pid>.<n>.part` du même nom qui est un fichier ordinaire
//!   (ni tube nommé, ni lien symbolique suivi, ni dossier) est ouvert (`O_NOFOLLOW`,
//!   `O_NONBLOCK`) et verrouillé sans attendre ; s'il est libre, il est supprimé verrou tenu,
//!   après avoir vérifié que le nom désigne toujours le fichier verrouillé (même périphérique,
//!   même inœud). Un temporaire verrouillé (export en cours, de ce processus ou d'un autre)
//!   n'est jamais touché ; le numéro de processus du nom ne sert qu'à l'unicité.
//! - **Course à la création** : le temporaire est créé (`create_new`) puis verrouillé ; si un
//!   balayage l'a pris entre les deux (verrou occupé, ou nom qui ne désigne plus le fichier), ou
//!   si le nom existe déjà, le numéro suivant est essayé ([`CREATE_ATTEMPTS`] essais au plus).

use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write as _};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use ma_open::ott::{OttMedia, SegmentTable};

use crate::api::{ApiError, IoKind};
use crate::convert;

/// Tampon d'écriture.
const BUFFER: usize = 64 * 1024;
/// Essais de création d'un temporaire (nom déjà pris, temporaire balayé avant d'être verrouillé).
pub(crate) const CREATE_ATTEMPTS: u32 = 64;

/// Erreur d'entrée/sortie du contrat.
pub(crate) fn io(e: &std::io::Error) -> ApiError {
    ApiError::Io {
        kind: convert::io_kind(e.kind()),
        net: None,
    }
}

/// Fichier en cours d'écriture, publié par [`AtomicFile::commit`]. Le fichier ouvert tient le
/// verrou du temporaire.
pub(crate) struct AtomicFile {
    path: PathBuf,
    temp: PathBuf,
    /// `None` une fois publié.
    out: Option<BufWriter<File>>,
    /// Ce que la publication ne remplace pas.
    opened: Option<Opened>,
}

/// Périphérique et inœud d'un fichier.
pub(crate) type FileId = (u64, u64);

/// Fichier que `path` désigne, liens suivis ; `None` : aucun (une URL, un chemin disparu).
pub(crate) fn file_id(path: &Path) -> Option<FileId> {
    fs::metadata(path).ok().map(|m| (m.dev(), m.ino()))
}

/// Contenu ouvert, qu'aucun export ne remplace.
pub(crate) struct Opened {
    /// Chemin (ou URL) de la session.
    pub path: PathBuf,
    /// Fichier que `path` désignait à l'ouverture : il a pu être renommé depuis.
    pub id: Option<FileId>,
    /// Manifeste de la session, et ses fichiers locaux.
    pub ott: Option<OttMedia>,
    /// Fragment seul et son init désigné, sans manifeste.
    pub table: Option<Arc<SegmentTable>>,
}

impl Opened {
    /// `Io { OpenedMedia }` si `dest` désigne un fichier du contenu ouvert.
    fn check(&self, dest: &Path) -> Result<(), ApiError> {
        // Rien à cet endroit : rien n'est remplacé, et le contenu n'est pas parcouru.
        let Some(dest) = file_id(dest) else {
            return Ok(());
        };
        let mut same = |p: &Path| file_id(p) == Some(dest);
        if self.id == Some(dest)
            || same(&self.path)
            || (self.ott.as_ref()).is_some_and(|o| o.any_local_file(&mut same))
            || (self.table.as_ref()).is_some_and(|t| t.any_local_file(&mut same))
        {
            return Err(ApiError::Io {
                kind: IoKind::OpenedMedia,
                net: None,
            });
        }
        Ok(())
    }
}

/// Compteur des noms de temporaires du processus.
static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Nom du temporaire de `name`, numéroté par `counter` (unique dans le processus pour
/// [`COUNTER`]).
fn temp_name(name: &str, counter: &AtomicU64) -> String {
    format!(
        ".{name}.{}.{}.part",
        std::process::id(),
        counter.fetch_add(1, Ordering::Relaxed)
    )
}

/// `file` est un temporaire `.<name>.<pid>.<n>.part`.
fn is_temp(file: &str, name: &str) -> bool {
    let Some(rest) = file
        .strip_prefix('.')
        .and_then(|r| r.strip_prefix(name))
        .and_then(|r| r.strip_prefix('.'))
        .and_then(|r| r.strip_suffix(".part"))
    else {
        return false;
    };
    rest.split_once('.')
        .is_some_and(|(pid, n)| pid.parse::<u32>().is_ok() && n.parse::<u64>().is_ok())
}

/// `path` désigne encore le fichier ouvert `file` (même périphérique, même inœud).
fn same_file(path: &Path, file: &File) -> bool {
    match (fs::symlink_metadata(path), file.metadata()) {
        (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}

/// Ouvre un temporaire candidat au balayage sans suivre de lien symbolique ni attendre (un
/// tube nommé remplacé entre `lstat` et l'ouverture ne bloque pas), fermé à l'`exec`.
fn open_candidate(path: &Path) -> std::io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
}

/// Supprime les temporaires orphelins (non verrouillés) de `name` dans `dir` (voir la
/// documentation du module), et dans le même parcours les fichiers que `also` désigne : un nom
/// pour lequel `also` rend un âge minimal est supprimé comme un orphelin s'il est libre et si sa
/// date de modification a au moins cet âge. Rend leur nombre. Un échec d'ouverture, de verrou
/// ou de suppression laisse le fichier.
fn sweep(dir: &Path, name: &str, also: &dyn Fn(&str) -> Option<Duration>) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let Some(min_age) = entry.file_name().to_str().and_then(|f| {
            if is_temp(f, name) {
                Some(Duration::ZERO)
            } else {
                also(f)
            }
        }) else {
            continue;
        };
        // Fichier ordinaire seulement (`lstat`) : ni tube nommé (ouverture bloquante), ni lien
        // symbolique (verrou sur la cible), ni dossier.
        if !entry.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        let path = entry.path();
        let Ok(file) = open_candidate(&path) else {
            continue;
        };
        // Libre (et assez vieux) : orphelin. Supprimé verrou tenu, s'il porte encore ce nom.
        if file
            .metadata()
            .is_ok_and(|m| m.is_file() && old_enough(&m, min_age))
            && file.try_lock().is_ok()
            && same_file(&path, &file)
            && fs::remove_file(&path).is_ok()
        {
            removed += 1;
        }
    }
    removed
}

/// La date de modification de `m` a au moins `min_age` (toujours vrai pour un âge nul ; une
/// date illisible ou dans le futur n'est pas assez vieille).
fn old_enough(m: &fs::Metadata, min_age: Duration) -> bool {
    min_age.is_zero()
        || m.modified()
            .ok()
            .and_then(|t| SystemTime::now().duration_since(t).ok())
            .is_some_and(|age| age >= min_age)
}

/// Crée et verrouille un temporaire de `name` dans `dir`, numéroté par `counter` ; essaie le
/// numéro suivant si le nom existe ou si le temporaire a été balayé avant d'être verrouillé.
fn create_temp(dir: &Path, name: &str, counter: &AtomicU64) -> Result<(PathBuf, File), ApiError> {
    for _ in 0..CREATE_ATTEMPTS {
        let temp = dir.join(temp_name(name, counter));
        let file = match OpenOptions::new().write(true).create_new(true).open(&temp) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(io(&e)),
        };
        // Verrou occupé ou nom qui ne désigne plus le fichier : pris par un balayage entre la
        // création et le verrou, qui le supprime.
        if file.try_lock().is_ok() && same_file(&temp, &file) {
            return Ok((temp, file));
        }
    }
    Err(ApiError::Io {
        kind: IoKind::Other,
        net: None,
    })
}

impl AtomicFile {
    /// Crée le temporaire verrouillé dans le dossier de `path` (qui doit exister), après avoir
    /// supprimé les temporaires orphelins du même nom.
    ///
    /// # Errors
    /// `Io { NotFound }` (dossier absent), `Io { AccessDenied }` (droits, système en lecture
    /// seule), `Io { IsDirectory }` (la destination est un dossier), `Io { Other }` (chemin sans
    /// nom de fichier, noms de temporaires épuisés, autre erreur).
    pub fn create(path: &Path) -> Result<AtomicFile, ApiError> {
        Self::create_with(path, &COUNTER, &|_| None)
    }

    /// [`AtomicFile::create`], sauf si `path` désigne un fichier de `opened`, le contenu ouvert : rien n'est alors
    /// créé. [`AtomicFile::commit`] le revérifie.
    ///
    /// # Errors
    /// `Io { OpenedMedia }`, et celles de [`AtomicFile::create`].
    pub fn export(path: &Path, opened: Opened) -> Result<AtomicFile, ApiError> {
        opened.check(path)?;
        let mut file = Self::create(path)?;
        file.opened = Some(opened);
        Ok(file)
    }

    /// [`AtomicFile::create`], qui balaie en plus, dans le même parcours du dossier, les fichiers
    /// que `also` désigne (avec leur âge minimal ; voir `sweep`) : les temporaires d'un ancien
    /// format, par exemple.
    pub(crate) fn create_also_sweeping(
        path: &Path,
        also: &dyn Fn(&str) -> Option<Duration>,
    ) -> Result<AtomicFile, ApiError> {
        Self::create_with(path, &COUNTER, also)
    }

    /// [`AtomicFile::create`], temporaires numérotés par `counter` : un test qui occupe des
    /// numéros prend son propre compteur, que les autres tests du processus ne font pas avancer.
    #[cfg(test)]
    pub(crate) fn create_numbered(
        path: &Path,
        counter: &AtomicU64,
    ) -> Result<AtomicFile, ApiError> {
        Self::create_with(path, counter, &|_| None)
    }

    fn create_with(
        path: &Path,
        counter: &AtomicU64,
        also: &dyn Fn(&str) -> Option<Duration>,
    ) -> Result<AtomicFile, ApiError> {
        let (Some(dir), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str()))
        else {
            return Err(ApiError::Io {
                kind: IoKind::Other,
                net: None,
            });
        };
        match fs::symlink_metadata(path) {
            Ok(m) if m.is_dir() => {
                return Err(ApiError::Io {
                    kind: IoKind::IsDirectory,
                    net: None,
                });
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(io(&e)),
        }
        sweep(dir, name, also);
        let (temp, file) = create_temp(dir, name, counter)?;
        Ok(AtomicFile {
            path: path.to_owned(),
            temp,
            out: Some(BufWriter::with_capacity(BUFFER, file)),
            opened: None,
        })
    }

    /// Écrivain du temporaire.
    pub fn writer(&mut self) -> &mut BufWriter<File> {
        self.out.as_mut().expect("fichier pas encore publié")
    }

    /// Vide le tampon, `fsync`, puis `rename` sur le chemin demandé (remplacé en entier s'il
    /// existe), verrou tenu jusqu'après le `rename` ; enfin `fsync` du dossier, dont l'échec ne
    /// défait pas l'écriture.
    ///
    /// # Errors
    /// Celles de l'écriture, du `fsync` ou du `rename` (`Io`) ; `Io { OpenedMedia }` si le contenu ouvert est
    /// venu à cet endroit depuis [`AtomicFile::export`]. Le temporaire est alors supprimé.
    pub fn commit(mut self) -> Result<(), ApiError> {
        let mut out = self.out.take().expect("fichier pas encore publié");
        let published = out
            .flush()
            .and_then(|()| out.get_ref().sync_all())
            .map_err(|e| io(&e))
            .and_then(|()| self.opened.as_ref().map_or(Ok(()), |o| o.check(&self.path)))
            .and_then(|()| fs::rename(&self.temp, &self.path).map_err(|e| io(&e)));
        if published.is_err() {
            let _ = fs::remove_file(&self.temp);
        }
        // Fermé (verrou rendu) une fois le temporaire renommé ou supprimé.
        drop(out);
        published?;
        if let Some(d) = self.path.parent().and_then(|d| File::open(d).ok()) {
            let _ = d.sync_all();
        }
        Ok(())
    }
}

impl Drop for AtomicFile {
    /// Lâché sans être publié : temporaire supprimé.
    fn drop(&mut self) {
        // Supprimé verrou tenu, puis fermé (le verrou est rendu avec le fichier).
        if let Some(out) = self.out.take() {
            let _ = fs::remove_file(&self.temp);
            drop(out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::unix::fs::FileTypeExt;

    fn parts(dir: &Path) -> Vec<String> {
        fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| Path::new(n).extension().is_some_and(|e| e == "part"))
            .collect()
    }

    #[test]
    fn commit_replaces_the_path_and_drop_leaves_it_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rapport.csv");
        fs::write(&path, "ancien").unwrap();
        let mut f = AtomicFile::create(&path).unwrap();
        f.writer().write_all(b"partiel").unwrap();
        assert_eq!(parts(dir.path()).len(), 1);
        assert!(parts(dir.path())[0].starts_with(".rapport.csv."));
        drop(f);
        assert_eq!(fs::read_to_string(&path).unwrap(), "ancien");
        assert_eq!(parts(dir.path()), Vec::<String>::new());
        let mut f = AtomicFile::create(&path).unwrap();
        f.writer().write_all(b"nouveau").unwrap();
        f.commit().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "nouveau");
        assert_eq!(parts(dir.path()), Vec::<String>::new());
    }

    #[test]
    fn errors_are_typed() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("absent").join("rapport.csv");
        assert_eq!(
            AtomicFile::create(&missing).err(),
            Some(ApiError::Io {
                kind: IoKind::NotFound,
                net: None
            })
        );
        assert_eq!(
            AtomicFile::create(Path::new("/")).err(),
            Some(ApiError::Io {
                kind: IoKind::Other,
                net: None
            })
        );
        // Destination qui est un dossier : refusée d'emblée, rien de créé.
        let target = dir.path().join("dossier");
        fs::create_dir(&target).unwrap();
        assert_eq!(
            AtomicFile::create(&target).err(),
            Some(ApiError::Io {
                kind: IoKind::IsDirectory,
                net: None
            })
        );
        assert_eq!(parts(dir.path()), Vec::<String>::new());
    }

    /// Un lien symbolique est remplacé par le fichier ; sa cible n'est pas touchée. Un fichier
    /// en lecture seule est remplacé aussi.
    #[test]
    fn symlink_and_read_only_file_are_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("cible.txt");
        fs::write(&target, "cible").unwrap();
        let link = dir.path().join("lien.csv");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let mut f = AtomicFile::create(&link).unwrap();
        f.writer().write_all(b"export").unwrap();
        f.commit().unwrap();
        assert!(
            !fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read_to_string(&link).unwrap(), "export");
        assert_eq!(fs::read_to_string(&target).unwrap(), "cible");
        let ro = dir.path().join("lecture-seule.csv");
        fs::write(&ro, "ancien").unwrap();
        let mut perm = fs::metadata(&ro).unwrap().permissions();
        perm.set_readonly(true);
        fs::set_permissions(&ro, perm).unwrap();
        let mut f = AtomicFile::create(&ro).unwrap();
        f.writer().write_all(b"nouveau").unwrap();
        f.commit().unwrap();
        assert_eq!(fs::read_to_string(&ro).unwrap(), "nouveau");
    }

    #[test]
    fn temp_names_are_recognised() {
        assert!(is_temp(".rapport.csv.12.3.part", "rapport.csv"));
        assert!(!is_temp(".rapport.csv.x.0.part", "rapport.csv"));
        assert!(!is_temp(".autre.csv.12.0.part", "rapport.csv"));
        assert!(!is_temp("rapport.csv.12.0.part", "rapport.csv"));
        assert!(!is_temp(".rapport.csv.12.0", "rapport.csv"));
    }

    /// Un temporaire libre (processus tué : verrou rendu) est balayé, quel que soit le
    /// processus de son nom, y compris le courant ; un autre nom, ou un nom hors motif, non.
    #[test]
    fn unlocked_orphans_are_swept_whatever_their_pid() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rapport.csv");
        let own = format!(".rapport.csv.{}.900000.part", std::process::id());
        let kept = [".autre.csv.7.0.part", ".rapport.csv.x.0.part"];
        for n in [own.as_str(), ".rapport.csv.7.3.part"].iter().chain(&kept) {
            fs::write(dir.path().join(n), "").unwrap();
        }
        let f = AtomicFile::create(&path).unwrap();
        let mut left = parts(dir.path());
        left.sort();
        let mut want: Vec<String> = kept.iter().map(|n| (*n).to_owned()).collect();
        want.push(f.temp.file_name().unwrap().to_str().unwrap().to_owned());
        want.sort();
        assert_eq!(left, want);
    }

    /// Le temporaire d'un export en cours (verrou tenu par un autre `AtomicFile`, ici sur un
    /// autre fil : le verrou est celui de la description ouverte) n'est jamais balayé.
    #[test]
    fn live_temporary_is_never_swept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rapport.csv");
        let (made, publish) = std::sync::mpsc::channel();
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let p = path.clone();
        let live = std::thread::spawn(move || {
            let mut f = AtomicFile::create(&p).unwrap();
            f.writer().write_all(b"premier").unwrap();
            made.send(f.temp.clone()).unwrap();
            wait.recv().unwrap();
            f.commit()
        });
        let temp = publish.recv().unwrap();
        let second = AtomicFile::create(&path).unwrap();
        assert!(temp.exists(), "temporaire vivant balayé");
        assert_eq!(sweep(dir.path(), "rapport.csv", &|_| None), 0);
        go.send(()).unwrap();
        live.join().unwrap().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "premier");
        drop(second);
        assert_eq!(parts(dir.path()), Vec::<String>::new());
    }

    /// Nom de temporaire déjà pris (par un export vivant : verrouillé, donc pas balayé) : le
    /// numéro suivant est essayé.
    #[test]
    fn taken_temp_name_is_retried_with_the_next_number() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rapport.csv");
        // Compteur propre au test : `COUNTER` avance aussi sous les autres tests du processus
        // (`cargo test` les fait tourner ensemble), qui sauteraient les numéros occupés ici.
        let counter = AtomicU64::new(0);
        let held: Vec<File> = (0..3)
            .map(|n| {
                let name = format!(".rapport.csv.{}.{n}.part", std::process::id());
                let f = File::create(dir.path().join(name)).unwrap();
                f.lock().unwrap();
                f
            })
            .collect();
        let f = AtomicFile::create_numbered(&path, &counter).unwrap();
        let n: u64 = f
            .temp
            .extension()
            .and_then(|_| f.temp.file_stem())
            .and_then(|s| s.to_str())
            .and_then(|s| s.rsplit('.').next())
            .and_then(|n| n.parse().ok())
            .unwrap();
        assert_eq!(n, 3, "numéros 0 à 2 occupés");
        assert_eq!(parts(dir.path()).len(), 4);
        drop(held);
        f.commit().unwrap();
    }

    /// Plus de numéro libre : `Io { Other }`, rien de créé.
    #[test]
    fn exhausted_temp_names_fail() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rapport.csv");
        // Compteur propre au test (voir `taken_temp_name_is_retried_with_the_next_number`).
        let counter = AtomicU64::new(0);
        let held: Vec<File> = (0..u64::from(CREATE_ATTEMPTS))
            .map(|n| {
                let name = format!(".rapport.csv.{}.{n}.part", std::process::id());
                let f = File::create(dir.path().join(name)).unwrap();
                f.lock().unwrap();
                f
            })
            .collect();
        assert_eq!(
            AtomicFile::create_numbered(&path, &counter).err(),
            Some(ApiError::Io {
                kind: IoKind::Other,
                net: None
            })
        );
        assert_eq!(parts(dir.path()).len(), held.len());
    }

    /// Tube nommé au nom d'un temporaire : ignoré, le balayage ne bloque pas.
    #[test]
    fn fifo_is_skipped_without_blocking() {
        let dir = tempfile::tempdir().unwrap();
        let fifo = dir.path().join(".rapport.csv.7.0.part");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap();
        assert!(made.success());
        let (done, finished) = std::sync::mpsc::channel();
        let d = dir.path().to_owned();
        std::thread::spawn(move || done.send(sweep(&d, "rapport.csv", &|_| None)).unwrap());
        let removed = finished
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("balayage bloqué sur un tube nommé");
        assert_eq!(removed, 0);
        assert!(fs::symlink_metadata(&fifo).unwrap().file_type().is_fifo());
    }

    /// Lien symbolique au nom d'un temporaire : non suivi, ni lui ni sa cible ne sont touchés.
    #[test]
    fn symlink_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("cible.txt");
        fs::write(&target, "cible").unwrap();
        let link = dir.path().join(".rapport.csv.7.0.part");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let other = dir.path().join(".rapport.csv.7.1.part");
        std::os::unix::fs::symlink(&link, &other).unwrap();
        assert_eq!(sweep(dir.path(), "rapport.csv", &|_| None), 0);
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read_to_string(&target).unwrap(), "cible");
        assert_eq!(
            open_candidate(&link).err().and_then(|e| e.raw_os_error()),
            Some(libc::ELOOP)
        );
    }
}
