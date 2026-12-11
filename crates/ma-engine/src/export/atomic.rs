//! Fichier écrit d'un bloc : temporaire `.<nom>.<pid>.<n>.part` du dossier cible, `fsync`, puis
//! `rename` sur le chemin demandé (et `fsync` du dossier). Lâché sans [`AtomicFile::commit`]
//! (annulation, échec), le temporaire est supprimé : le chemin demandé n'est jamais touché, ni
//! créé, ni tronqué.

use std::fs::{self, File, OpenOptions};
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::api::{ApiError, IoKind};
use crate::convert;

/// Tampon d'écriture.
const BUFFER: usize = 64 * 1024;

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

impl AtomicFile {
    /// Crée le temporaire dans le dossier de `path` (qui doit exister).
    ///
    /// # Errors
    /// `Io { NotFound }` (dossier absent), `Io { AccessDenied }` (droits, système en lecture
    /// seule), `Io { Other }` (chemin sans nom de fichier, autre erreur).
    pub fn create(path: &Path) -> Result<AtomicFile, ApiError> {
        let (Some(dir), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str()))
        else {
            return Err(ApiError::Io {
                kind: IoKind::Other,
            });
        };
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
        // Destination qui est un dossier : le `rename` échoue, le temporaire est supprimé.
        let target = dir.path().join("dossier");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("x"), "").unwrap();
        let f = AtomicFile::create(&target).unwrap();
        assert!(matches!(f.commit(), Err(ApiError::Io { .. })));
        assert_eq!(parts(dir.path()), Vec::<String>::new());
    }
}
