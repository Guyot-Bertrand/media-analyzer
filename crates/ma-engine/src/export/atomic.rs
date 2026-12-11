//! Fichier écrit d'un bloc : temporaire `.<nom>.<pid>.<n>.part` du dossier cible, `fsync`, puis
//! `rename` sur le chemin demandé (et `fsync` du dossier). Lâché sans [`AtomicFile::commit`]
//! (annulation, échec), le temporaire est supprimé : le chemin demandé n'est jamais touché, ni
//! créé, ni tronqué.
//!
//! - **Destination** : un dossier est refusé d'emblée (`Io { IsDirectory }`). Un lien
//!   symbolique est remplacé par le fichier (sa cible n'est pas touchée), un fichier en lecture
//!   seule aussi (le `rename` ne demande que le droit d'écrire dans le dossier).
//! - **Temporaires orphelins** (processus tué pendant un export) : à la création, les
//!   `.<nom>.<pid>.<n>.part` du même nom dont le processus `pid` n'existe plus (`/proc/<pid>`
//!   absent), ou d'un autre processus et plus vieux que [`ORPHAN_AGE`] (numéro de processus
//!   réutilisé), sont supprimés. Ceux du processus courant ne le sont jamais (export en cours).

use std::fs::{self, File, OpenOptions};
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use crate::api::{ApiError, IoKind};
use crate::convert;

/// Tampon d'écriture.
const BUFFER: usize = 64 * 1024;
/// Âge au-delà duquel le temporaire d'un autre processus vivant est tenu pour orphelin.
pub(crate) const ORPHAN_AGE: Duration = Duration::from_hours(24);

/// Erreur d'entrée/sortie du contrat.
pub(crate) fn io(e: &std::io::Error) -> ApiError {
    ApiError::Io {
        kind: convert::io_kind(e.kind()),
    }
}

/// Fichier en cours d'écriture, publié par [`AtomicFile::commit`].
pub(crate) struct AtomicFile {
    path: PathBuf,
    temp: PathBuf,
    /// `None` une fois publié.
    out: Option<BufWriter<File>>,
}

/// Nom du temporaire de `name` (unique dans le processus).
fn temp_name(name: &str) -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    format!(
        ".{name}.{}.{}.part",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

/// Processus `pid` vivant (`/proc/<pid>` présent).
fn alive(pid: u32) -> bool {
    Path::new("/proc").join(pid.to_string()).exists()
}

/// `pid` d'un temporaire `.<name>.<pid>.<n>.part`, `None` pour un autre fichier.
fn temp_pid(file: &str, name: &str) -> Option<u32> {
    let rest = file
        .strip_prefix('.')?
        .strip_prefix(name)?
        .strip_prefix('.')?;
    let rest = rest.strip_suffix(".part")?;
    let (pid, n) = rest.split_once('.')?;
    n.parse::<u64>().ok()?;
    pid.parse().ok()
}

/// Supprime les temporaires orphelins de `name` dans `dir` (voir la documentation du module) ;
/// rend leur nombre. Un échec de lecture ou de suppression est ignoré.
fn sweep(dir: &Path, name: &str, now: SystemTime) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let own = std::process::id();
    let mut removed = 0;
    for entry in entries.flatten() {
        let file = entry.file_name();
        let Some(pid) = file.to_str().and_then(|f| temp_pid(f, name)) else {
            continue;
        };
        if pid == own {
            continue;
        }
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|m| now.duration_since(m).ok())
            .is_some_and(|age| age > ORPHAN_AGE);
        if (!alive(pid) || old) && fs::remove_file(entry.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}

impl AtomicFile {
    /// Crée le temporaire dans le dossier de `path` (qui doit exister), après avoir supprimé
    /// les temporaires orphelins du même nom.
    ///
    /// # Errors
    /// `Io { NotFound }` (dossier absent), `Io { AccessDenied }` (droits, système en lecture
    /// seule), `Io { IsDirectory }` (la destination est un dossier), `Io { Other }` (chemin sans
    /// nom de fichier, autre erreur).
    pub fn create(path: &Path) -> Result<AtomicFile, ApiError> {
        let (Some(dir), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str()))
        else {
            return Err(ApiError::Io {
                kind: IoKind::Other,
            });
        };
        match fs::symlink_metadata(path) {
            Ok(m) if m.is_dir() => {
                return Err(ApiError::Io {
                    kind: IoKind::IsDirectory,
                });
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(io(&e)),
        }
        sweep(dir, name, SystemTime::now());
        let temp = dir.join(temp_name(name));
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|e| io(&e))?;
        Ok(AtomicFile {
            path: path.to_owned(),
            temp,
            out: Some(BufWriter::with_capacity(BUFFER, file)),
        })
    }

    /// Écrivain du temporaire.
    pub fn writer(&mut self) -> &mut BufWriter<File> {
        self.out.as_mut().expect("fichier pas encore publié")
    }

    /// Vide le tampon, `fsync`, puis `rename` sur le chemin demandé (remplacé en entier s'il
    /// existe) ; enfin `fsync` du dossier, dont l'échec ne défait pas l'écriture.
    ///
    /// # Errors
    /// Celles de l'écriture, du `fsync` ou du `rename` (`Io`) ; le temporaire est alors
    /// supprimé.
    pub fn commit(mut self) -> Result<(), ApiError> {
        let out = self.out.take().expect("fichier pas encore publié");
        let published = out
            .into_inner()
            .map_err(|e| io(e.error()))
            .and_then(|f| f.sync_all().map_err(|e| io(&e)))
            .and_then(|()| fs::rename(&self.temp, &self.path).map_err(|e| io(&e)));
        if published.is_err() {
            let _ = fs::remove_file(&self.temp);
            return published;
        }
        if let Some(d) = self.path.parent().and_then(|d| File::open(d).ok()) {
            let _ = d.sync_all();
        }
        Ok(())
    }
}

impl Drop for AtomicFile {
    /// Lâché sans être publié : temporaire supprimé.
    fn drop(&mut self) {
        if self.out.take().is_some() {
            let _ = fs::remove_file(&self.temp);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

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
                kind: IoKind::NotFound
            })
        );
        assert_eq!(
            AtomicFile::create(Path::new("/")).err(),
            Some(ApiError::Io {
                kind: IoKind::Other
            })
        );
        // Destination qui est un dossier : refusée d'emblée, rien de créé.
        let target = dir.path().join("dossier");
        fs::create_dir(&target).unwrap();
        assert_eq!(
            AtomicFile::create(&target).err(),
            Some(ApiError::Io {
                kind: IoKind::IsDirectory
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

    /// Un numéro de processus libre (processus mort).
    fn dead_pid() -> u32 {
        (4_000_000..4_100_000).find(|p| !alive(*p)).unwrap()
    }

    #[test]
    fn orphan_temporaries_are_swept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rapport.csv");
        let dead = format!(".rapport.csv.{}.3.part", dead_pid());
        let own = format!(".rapport.csv.{}.9.part", std::process::id());
        // Processus vivant (pid 1) : gardé tant qu'il est récent.
        let live = ".rapport.csv.1.0.part";
        let other = format!(".autre.csv.{}.0.part", dead_pid());
        for n in [
            dead.as_str(),
            own.as_str(),
            live,
            other.as_str(),
            ".rapport.csv.x.0.part",
        ] {
            fs::write(dir.path().join(n), "").unwrap();
        }
        assert_eq!(temp_pid(&dead, "rapport.csv"), Some(dead_pid()));
        assert_eq!(temp_pid(".rapport.csv.x.0.part", "rapport.csv"), None);
        assert_eq!(temp_pid(&other, "rapport.csv"), None);
        let f = AtomicFile::create(&path).unwrap();
        let mut left = parts(dir.path());
        left.sort();
        let mut want = vec![
            own.clone(),
            live.to_owned(),
            other.clone(),
            ".rapport.csv.x.0.part".to_owned(),
        ];
        want.push(f.temp.file_name().unwrap().to_str().unwrap().to_owned());
        want.sort();
        assert_eq!(left, want);
        drop(f);
        // Vivant mais plus vieux que `ORPHAN_AGE` : supprimé ; celui du processus courant, jamais.
        let later = SystemTime::now() + ORPHAN_AGE + Duration::from_secs(60);
        assert_eq!(sweep(dir.path(), "rapport.csv", later), 1);
        assert!(!dir.path().join(live).exists());
        assert!(dir.path().join(&own).exists());
    }
}
