//! Interface servie depuis le disque (`tauri://localhost/…`) : le dossier de l'interface
//! construite (`--static`, sinon `MA_APP_DIR`), le même qu'en mode navigateur. Rien n'est
//! embarqué dans le binaire : la compilation ne dépend jamais de `app/dist`.
//!
//! L'interface est construite pour la base `/media-analyzer/` du pont (`URL_PREFIX`) : ce
//! préfixe est retiré des chemins demandés. Seuls les noms ordinaires sont suivis (`..`, `.`
//! refusés) et le fichier résolu (liens suivis) doit rester dans le dossier : rien d'autre du
//! disque n'est lisible par la page.

use std::borrow::Cow;
use std::path::PathBuf;

use tauri::utils::assets::{AssetKey, AssetsIter, CspHash};
use tauri::{Assets, Runtime};

/// Fichiers de l'interface lus dans un dossier.
pub struct DiskAssets {
    dir: PathBuf,
}

impl DiskAssets {
    #[must_use]
    pub fn new(dir: PathBuf) -> DiskAssets {
        DiskAssets { dir }
    }

    /// Contenu du fichier de chemin `key` (`/assets/a.js`, `/media-analyzer/index.html`).
    fn read(&self, key: &str) -> Option<Vec<u8>> {
        let prefix = ma_bridge::URL_PREFIX.trim_start_matches('/');
        let mut segments: Vec<&str> = key.split('/').filter(|s| !s.is_empty()).collect();
        if segments.first() == Some(&prefix) {
            segments.remove(0);
        }
        if segments.is_empty() || segments.iter().any(|s| matches!(*s, "." | "..")) {
            return None;
        }
        let root = self.dir.canonicalize().ok()?;
        let file = segments
            .iter()
            .fold(root.clone(), |p, s| p.join(s))
            .canonicalize()
            .ok()?;
        if !file.starts_with(&root) || !file.is_file() {
            return None;
        }
        std::fs::read(file).ok()
    }
}

impl<R: Runtime> Assets<R> for DiskAssets {
    fn get(&self, key: &AssetKey) -> Option<Cow<'_, [u8]>> {
        self.read(key.as_ref()).map(Cow::Owned)
    }

    fn iter(&self) -> Box<AssetsIter<'_>> {
        Box::new(std::iter::empty())
    }

    fn csp_hashes(&self, _html_path: &AssetKey) -> Box<dyn Iterator<Item = CspHash<'_>> + '_> {
        Box::new(std::iter::empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tauri::test::MockRuntime;

    fn get(a: &DiskAssets, key: &str) -> Option<Vec<u8>> {
        <DiskAssets as Assets<MockRuntime>>::get(a, &AssetKey::from(key)).map(Cow::into_owned)
    }

    /// Dossier de l'interface (`app/index.html`, `app/assets/a.js`) à côté d'un secret.
    fn sample() -> (tempfile::TempDir, DiskAssets) {
        let root = tempfile::tempdir().unwrap();
        let app = root.path().join("app");
        std::fs::create_dir_all(app.join("assets")).unwrap();
        std::fs::write(app.join("index.html"), b"<html></html>").unwrap();
        std::fs::write(app.join("assets/a.js"), b"js").unwrap();
        std::fs::write(root.path().join("secret"), b"s").unwrap();
        std::os::unix::fs::symlink(root.path().join("secret"), app.join("dehors")).unwrap();
        std::os::unix::fs::symlink(root.path(), app.join("parent")).unwrap();
        std::os::unix::fs::symlink(app.join("assets/a.js"), app.join("dedans.js")).unwrap();
        let assets = DiskAssets::new(app);
        (root, assets)
    }

    #[test]
    fn disk_assets_serve_index() {
        let (_root, a) = sample();
        assert_eq!(
            get(&a, "index.html").as_deref(),
            Some(&b"<html></html>"[..])
        );
        assert_eq!(
            get(&a, "/index.html").as_deref(),
            Some(&b"<html></html>"[..])
        );
        assert_eq!(get(&a, "/assets/a.js").as_deref(), Some(&b"js"[..]));
        // Base de l'interface (`/media-analyzer/`, celle du mode navigateur) retirée.
        assert_eq!(
            get(&a, "/media-analyzer/assets/a.js").as_deref(),
            Some(&b"js"[..])
        );
        assert_eq!(
            get(&a, "/media-analyzer/index.html").as_deref(),
            Some(&b"<html></html>"[..])
        );
        // Lien qui reste dans le dossier : servi.
        assert_eq!(get(&a, "/dedans.js").as_deref(), Some(&b"js"[..]));
        // Absent, dossier : rien (Tauri se rabat alors sur `index.html`).
        assert_eq!(get(&a, "/absent.js"), None);
        assert_eq!(get(&a, "/assets"), None);
        // Rien n'est énuméré ni haché : tout est lu à la demande.
        assert_eq!(<DiskAssets as Assets<MockRuntime>>::iter(&a).count(), 0);
        let key = AssetKey::from("index.html");
        assert_eq!(
            <DiskAssets as Assets<MockRuntime>>::csp_hashes(&a, &key).count(),
            0
        );
    }

    #[test]
    fn disk_assets_refuse_escape() {
        let (_root, a) = sample();
        assert_eq!(get(&a, "/../secret"), None);
        assert_eq!(get(&a, "/assets/../../secret"), None);
        assert_eq!(get(&a, "/media-analyzer/../secret"), None);
        assert_eq!(get(&a, "/./index.html"), None);
        // Liens vers l'extérieur du dossier.
        assert_eq!(get(&a, "/dehors"), None);
        assert_eq!(get(&a, "/parent/secret"), None);
        // Dossier de l'interface absent : rien.
        let missing = DiskAssets::new(PathBuf::from("/nulle-part/app"));
        assert_eq!(get(&missing, "/index.html"), None);
    }
}
