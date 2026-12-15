//! Réglages du lancement : `launcher.toml` et jeton persistant, dans le dossier des réglages
//! (`$XDG_CONFIG_HOME/media-analyzer`, défaut `~/.config/media-analyzer`).
//!
//! - `launcher.toml` absent : défauts (`port = 27820`, `token = false`) ; clé inconnue ou valeur
//!   invalide : erreur qui cite le fichier. Priorité du port : `--port` > `port` > 27820.
//! - `token = true` : jeton du fichier `token`, créé en 0600 s'il manque (64 caractères
//!   hexadécimaux) ; refusé s'il est illisible ou accessible au groupe ou aux autres (l'erreur
//!   donne `chmod 600 <chemin>`) ; jamais régénéré en silence. Son contenu, remplaçable par
//!   l'utilisateur, est pris tel quel (blancs de début et de fin retirés).

use std::fmt;
use std::io::Write as _;
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// Port par défaut du binaire installé : hors de la plage éphémère de Linux (32768–60999), où
/// une connexion sortante peut le prendre (auto-connexion TCP).
pub const DEFAULT_PORT: u16 = 27820;

/// Nom du fichier des réglages du lancement.
pub const LAUNCHER_FILE: &str = "launcher.toml";

/// Nom du fichier du jeton persistant.
pub const TOKEN_FILE: &str = "token";

/// Réglages retenus pour ce lancement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launcher {
    pub port: u16,
    /// `None` : jeton désactivé (défaut).
    pub token: Option<String>,
}

/// Échec de la lecture des réglages du lancement ; le message cite le fichier en cause.
#[derive(Debug)]
pub enum LaunchError {
    /// `launcher.toml` illisible.
    Read {
        path: PathBuf,
        error: std::io::Error,
    },
    /// `launcher.toml` invalide (syntaxe, clé inconnue, valeur hors bornes) ; `message` (sortie
    /// d'erreur seulement) cite le passage du fichier en cause, `line` (1 pour la première) le
    /// situe.
    Parse {
        path: PathBuf,
        line: Option<usize>,
        message: String,
    },
    /// Jeton illisible, ou fichier accessible à d'autres que l'utilisateur.
    TokenAccess { path: PathBuf, reason: String },
    /// Jeton vide (`empty`) ou fait de caractères qui ne passent ni dans l'URL ni dans un en-tête.
    /// Le message ne cite jamais le contenu du fichier.
    TokenInvalid { path: PathBuf, empty: bool },
    /// Création du jeton impossible.
    TokenCreate {
        path: PathBuf,
        error: std::io::Error,
    },
}

impl fmt::Display for LaunchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LaunchError::Read { path, error } => {
                write!(f, "{} illisible : {error}", path.display())
            }
            LaunchError::Parse { path, message, .. } => {
                write!(f, "{} invalide : {}", path.display(), message.trim_end())
            }
            LaunchError::TokenAccess { path, reason } => write!(
                f,
                "jeton {} refusé ({reason}) : corriger avec « chmod 600 {} »",
                path.display(),
                path.display()
            ),
            LaunchError::TokenInvalid { path, empty: true } => {
                write!(f, "jeton {} invalide : fichier vide", path.display())
            }
            LaunchError::TokenInvalid { path, empty: false } => write!(
                f,
                "jeton {} invalide : caractères non permis (permis : A-Z, a-z, 0-9, « . », « _ », \
                 « ~ », « - »)",
                path.display()
            ),
            LaunchError::TokenCreate { path, error } => {
                write!(
                    f,
                    "création du jeton {} impossible : {error}",
                    path.display()
                )
            }
        }
    }
}

impl LaunchError {
    /// Texte de la notification du bureau : les arguments de `notify-send` sont lisibles par les
    /// autres comptes (`/proc/<pid>/cmdline`), il ne cite donc jamais le contenu d'un fichier
    /// (`launcher.toml` invalide : chemin et ligne seulement ; jeton : chemin et genre du
    /// problème).
    #[must_use]
    pub fn notice(&self) -> String {
        match self {
            LaunchError::Parse {
                path,
                line: Some(line),
                ..
            } => format!("{} invalide (ligne {line})", path.display()),
            LaunchError::Parse {
                path, line: None, ..
            } => {
                format!("{} invalide", path.display())
            }
            other => other.to_string(),
        }
    }
}

impl std::error::Error for LaunchError {}

/// Contenu de `launcher.toml`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct LauncherFile {
    port: Option<u16>,
    #[serde(default)]
    token: bool,
}

/// Réglages du lancement lus dans `config_dir` (dossier `media-analyzer` des réglages) ;
/// `cli_port` (`--port`) l'emporte sur `launcher.toml`.
///
/// # Errors
/// [`LaunchError`] : `launcher.toml` illisible ou invalide, jeton refusé ou impossible à créer.
pub fn load(config_dir: &Path, cli_port: Option<u16>) -> Result<Launcher, LaunchError> {
    let path = config_dir.join(LAUNCHER_FILE);
    let file = match std::fs::read_to_string(&path) {
        Ok(text) => toml::from_str::<LauncherFile>(&text).map_err(|e| LaunchError::Parse {
            path: path.clone(),
            line: e
                .span()
                .map(|r| text.get(..r.start).map_or(0, |b| b.matches('\n').count()) + 1),
            message: e.to_string(),
        })?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => LauncherFile::default(),
        Err(error) => return Err(LaunchError::Read { path, error }),
    };
    let port = cli_port.or(file.port).unwrap_or(DEFAULT_PORT);
    let token = if file.token {
        Some(token(&config_dir.join(TOKEN_FILE))?)
    } else {
        None
    };
    Ok(Launcher { port, token })
}

/// Jeton persistant de `path`, créé (0600) s'il manque.
fn token(path: &Path) -> Result<String, LaunchError> {
    match std::fs::metadata(path) {
        Ok(meta) => {
            if !meta.is_file() {
                return Err(LaunchError::TokenAccess {
                    path: path.to_owned(),
                    reason: "pas un fichier ordinaire".to_owned(),
                });
            }
            let mode = meta.permissions().mode() & 0o777;
            if mode & 0o077 != 0 {
                return Err(LaunchError::TokenAccess {
                    path: path.to_owned(),
                    reason: format!("droits {mode:03o}, accessible au groupe ou aux autres"),
                });
            }
            let text = std::fs::read_to_string(path).map_err(|e| LaunchError::TokenAccess {
                path: path.to_owned(),
                reason: format!("illisible : {e}"),
            })?;
            let t = text.trim();
            if t.is_empty() || !t.bytes().all(token_byte) {
                return Err(LaunchError::TokenInvalid {
                    path: path.to_owned(),
                    empty: t.is_empty(),
                });
            }
            Ok(t.to_owned())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => create_token(path),
        Err(e) => Err(LaunchError::TokenAccess {
            path: path.to_owned(),
            reason: format!("illisible : {e}"),
        }),
    }
}

/// Caractère permis dans le jeton : non réservé dans une URL (RFC 3986), valide dans un en-tête
/// et dans un sous-protocole WebSocket.
fn token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'~' | b'-')
}

/// Crée le jeton (0600 dès la création : jamais lisible par d'autres, même un instant).
fn create_token(path: &Path) -> Result<String, LaunchError> {
    let fail = |error| LaunchError::TokenCreate {
        path: path.to_owned(),
        error,
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(fail)?;
    }
    let t = ma_bridge::security::random_token().map_err(fail)?;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(fail)?;
    writeln!(f, "{t}").map_err(fail)?;
    f.sync_all().map_err(fail)?;
    Ok(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, text: &str) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, text).unwrap();
        p
    }

    #[test]
    fn defaults_without_launcher_toml() {
        let d = tempfile::tempdir().unwrap();
        let l = load(&d.path().join("media-analyzer"), None).unwrap();
        assert_eq!(
            l,
            Launcher {
                port: 27820,
                token: None
            }
        );
        // Aucun fichier créé quand le jeton est désactivé.
        assert!(!d.path().join("media-analyzer").exists());
    }

    #[test]
    fn port_is_read_from_the_file() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), LAUNCHER_FILE, "port = 50001\n");
        assert_eq!(load(d.path(), None).unwrap().port, 50001);
    }

    #[test]
    fn cli_port_wins_over_file() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), LAUNCHER_FILE, "port = 50001\ntoken = false\n");
        assert_eq!(load(d.path(), Some(50002)).unwrap().port, 50002);
    }

    #[test]
    fn unknown_key_is_an_error_naming_the_file() {
        let d = tempfile::tempdir().unwrap();
        let p = write(d.path(), LAUNCHER_FILE, "prot = 1\n");
        let e = load(d.path(), None).unwrap_err().to_string();
        assert!(e.contains(&p.display().to_string()), "{e}");
        assert!(e.contains("prot"), "{e}");
    }

    #[test]
    fn invalid_port_is_an_error_naming_the_file() {
        let d = tempfile::tempdir().unwrap();
        let p = write(d.path(), LAUNCHER_FILE, "port = 70000\n");
        let e = load(d.path(), None).unwrap_err().to_string();
        assert!(e.contains(&p.display().to_string()), "{e}");
    }

    #[test]
    fn token_true_creates_a_0600_file() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("media-analyzer");
        std::fs::create_dir(&dir).unwrap();
        write(&dir, LAUNCHER_FILE, "token = true\n");
        let t = load(&dir, None).unwrap().token.unwrap();
        assert_eq!(t.len(), 64);
        assert!(t.bytes().all(|b| b.is_ascii_hexdigit()), "{t}");
        let meta = std::fs::metadata(dir.join(TOKEN_FILE)).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        // Relu tel quel au lancement suivant (jamais régénéré).
        assert_eq!(load(&dir, None).unwrap().token.unwrap(), t);
    }

    #[test]
    fn world_readable_token_is_refused() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), LAUNCHER_FILE, "token = true\n");
        let p = write(d.path(), TOKEN_FILE, "abc\n");
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
        let e = load(d.path(), None).unwrap_err().to_string();
        assert!(e.contains(&format!("chmod 600 {}", p.display())), "{e}");
        // Rien n'a été réécrit.
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "abc\n");
    }

    #[test]
    fn token_file_content_is_used_as_is() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), LAUNCHER_FILE, "token = true\n");
        let p = write(d.path(), TOKEN_FILE, "mon-jeton_2\n");
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(load(d.path(), None).unwrap().token.unwrap(), "mon-jeton_2");
    }

    /// Revue finale (couverture) : chaque refus du jeton cite le fichier et le genre du problème,
    /// jamais son contenu.
    #[test]
    fn token_file_problems_are_named() {
        use std::os::unix::fs::PermissionsExt as _;
        let d = tempfile::tempdir().unwrap();
        write(d.path(), LAUNCHER_FILE, "token = true\n");
        let p = d.path().join(TOKEN_FILE);
        let err = || load(d.path(), None).unwrap_err().to_string();
        // Dossier à la place du fichier.
        std::fs::create_dir(&p).unwrap();
        assert_eq!(
            err(),
            format!(
                "jeton {0} refusé (pas un fichier ordinaire) : corriger avec « chmod 600 {0} »",
                p.display()
            )
        );
        std::fs::remove_dir(&p).unwrap();
        // Illisible par son propriétaire (0200) : refusé, jamais régénéré.
        write(d.path(), TOKEN_FILE, "abc\n");
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o200)).unwrap();
        let e = err();
        assert!(e.contains("refusé (illisible : "), "{e}");
        assert!(!e.contains("abc"), "{e}");
        std::fs::remove_file(&p).unwrap();
        // Lien qui boucle : `metadata` échoue autrement que par « absent ».
        std::os::unix::fs::symlink(&p, &p).unwrap();
        let e = err();
        assert!(
            e.starts_with(&format!("jeton {} refusé (illisible : ", p.display())),
            "{e}"
        );
        std::fs::remove_file(&p).unwrap();
        // Dossier des réglages en lecture seule : création impossible.
        std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o500)).unwrap();
        let e = err();
        std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(
            e.starts_with(&format!("création du jeton {} impossible : ", p.display())),
            "{e}"
        );
        assert!(!p.exists());
    }

    #[test]
    fn an_unreadable_launcher_toml_is_named() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join(LAUNCHER_FILE);
        std::fs::create_dir(&p).unwrap();
        let e = load(d.path(), None).unwrap_err();
        assert!(matches!(e, LaunchError::Read { .. }), "{e:?}");
        assert!(
            e.to_string()
                .starts_with(&format!("{} illisible : ", p.display())),
            "{e}"
        );
        // Aucun contenu de fichier : la notification est le message lui-même.
        assert_eq!(e.notice(), e.to_string());
    }

    #[test]
    fn a_parse_notice_names_the_line_when_known() {
        let path = PathBuf::from("/c/launcher.toml");
        let at = |line| LaunchError::Parse {
            path: path.clone(),
            line,
            message: "passage du fichier".into(),
        };
        assert_eq!(at(Some(3)).notice(), "/c/launcher.toml invalide (ligne 3)");
        assert_eq!(at(None).notice(), "/c/launcher.toml invalide");
        assert_eq!(
            at(None).to_string(),
            "/c/launcher.toml invalide : passage du fichier"
        );
    }

    #[test]
    fn token_with_unsafe_characters_is_refused() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), LAUNCHER_FILE, "token = true\n");
        let p = write(d.path(), TOKEN_FILE, "a b&c\n");
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
        let e = load(d.path(), None).unwrap_err().to_string();
        assert!(e.contains(&p.display().to_string()), "{e}");
    }
}
