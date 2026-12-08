//! Réglages persistés (SET.PERSIST.01, décision D7) : `settings.toml` dans
//! `$XDG_CONFIG_HOME/media-analyzer` (à défaut `~/.config/media-analyzer`), versionné, écrit de
//! façon atomique (fichier temporaire du même dossier, `fsync`, `rename`).
//!
//! Aucun fichier, quel qu'il soit, n'empêche le démarrage : absent, vide, invalide ou plus récent,
//! il donne les valeurs par défaut (et, hors absent et vide, un message ; le fichier est mis de
//! côté sous un autre nom pour ne pas être écrasé sans que l'utilisateur le sache).

use std::ffi::OsString;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::api::{
    ApiError, IoKind, LifecycleMessage, MsgRef, ParamValue, SETTINGS_VERSION, Settings, Severity,
};
use crate::messages;

/// Nom du fichier de réglages.
pub const SETTINGS_FILE: &str = "settings.toml";
const INVALID_FILE: &str = "settings.invalid.toml";
const TEMP_FILE: &str = "settings.toml.tmp";

/// Dossier de configuration : `<xdg>/media-analyzer`, sinon `<home>/.config/media-analyzer`.
/// Une valeur vide vaut une valeur absente (XDG Base Directory).
#[must_use]
pub fn config_dir_from(xdg_config: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    let non_empty = |v: Option<OsString>| v.filter(|v| !v.is_empty());
    if let Some(xdg) = non_empty(xdg_config) {
        return Some(PathBuf::from(xdg).join("media-analyzer"));
    }
    non_empty(home).map(|h| PathBuf::from(h).join(".config").join("media-analyzer"))
}

/// Message du cycle de vie. Le numéro est donné par le journal du moteur (0 ici).
fn lifecycle(
    severity: Severity,
    def: ma_core::MsgDef,
    params: Vec<(&str, ParamValue)>,
) -> LifecycleMessage {
    LifecycleMessage {
        seq: 0,
        severity,
        message: MsgRef::with(def, params),
    }
}

fn text(s: &str) -> ParamValue {
    ParamValue::Text(s.to_owned())
}

/// Ramène chaque valeur à ses bornes ; rend `(clé, valeur d'origine)` de celles qui ont bougé.
/// Les extensions sont mises en minuscules, sans point (sans message).
fn clamp(s: &mut Settings) -> Vec<(&'static str, u64)> {
    let mut out = Vec::new();
    let mut bound = |key: &'static str, v: &mut u32, lo: u32, hi: u32| {
        let kept = (*v).clamp(lo, hi);
        if kept != *v {
            out.push((key, u64::from(*v)));
            *v = kept;
        }
    };
    let mut gops = u32::from(s.video.jump_gops);
    bound("video.jump_gops", &mut gops, 1, 4);
    s.video.jump_gops = u8::try_from(gops).unwrap_or(4);
    let t = &mut s.tr101290;
    bound(
        "tr101290.pat_interval_ms",
        &mut t.pat_interval_ms,
        1,
        u32::MAX,
    );
    bound(
        "tr101290.pmt_interval_ms",
        &mut t.pmt_interval_ms,
        1,
        u32::MAX,
    );
    bound(
        "tr101290.pid_missing_ms",
        &mut t.pid_missing_ms,
        1,
        u32::MAX,
    );
    bound(
        "tr101290.pcr_interval_ms",
        &mut t.pcr_interval_ms,
        1,
        u32::MAX,
    );
    bound(
        "tr101290.pcr_discontinuity_ms",
        &mut t.pcr_discontinuity_ms,
        1,
        u32::MAX,
    );
    bound(
        "tr101290.pcr_accuracy_ns",
        &mut t.pcr_accuracy_ns,
        1,
        u32::MAX,
    );
    bound(
        "tr101290.pts_interval_ms",
        &mut t.pts_interval_ms,
        1,
        u32::MAX,
    );
    bound(
        "tr101290.mean_rate_window_s",
        &mut t.mean_rate_window_s,
        1,
        600,
    );
    s.version = SETTINGS_VERSION;
    let normalized = std::mem::take(&mut s.formats.extensions)
        .into_iter()
        .map(|(k, v)| (k.trim_start_matches('.').to_lowercase(), v))
        .collect();
    s.formats.extensions = normalized;
    out
}

fn clamped_messages(moved: Vec<(&'static str, u64)>) -> Vec<LifecycleMessage> {
    moved
        .into_iter()
        .map(|(key, value)| {
            lifecycle(
                Severity::Warning,
                messages::SETTINGS_CLAMPED,
                vec![("key", text(key)), ("value", ParamValue::UInt(value))],
            )
        })
        .collect()
}

/// Réglages courants et leur fichier. `load` et `set` ne bloquent que le temps d'une lecture ou
/// d'une écriture de fichier local.
// Branché sur le moteur par la tâche suivante.
#[allow(dead_code)]
pub(crate) struct SettingsStore {
    dir: PathBuf,
    current: Mutex<Settings>,
    /// Sérialise les écritures (le fichier suit l'ordre des `set`) sans bloquer `get`.
    write: Mutex<()>,
}

#[allow(dead_code)]
impl SettingsStore {
    /// Ne rend jamais d'erreur : un fichier absent, invalide ou étranger donne les valeurs par
    /// défaut et des messages.
    pub fn load(dir: &Path) -> (SettingsStore, Vec<LifecycleMessage>) {
        let (settings, messages) = read(dir);
        let store = SettingsStore {
            dir: dir.to_owned(),
            current: Mutex::new(settings),
            write: Mutex::new(()),
        };
        (store, messages)
    }

    #[must_use]
    pub fn get(&self) -> Settings {
        self.current
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Valide, ramène aux bornes, écrit de façon atomique ; rend la valeur gardée et les
    /// messages. Échec d'écriture : la nouvelle valeur reste en mémoire, l'erreur porte ses
    /// messages (`settings-write-failed`).
    ///
    /// # Errors
    /// `ApiError::Io` si le fichier ne peut pas être écrit.
    pub fn set(
        &self,
        mut s: Settings,
    ) -> Result<(Settings, Vec<LifecycleMessage>), (ApiError, Vec<LifecycleMessage>)> {
        let mut messages = clamped_messages(clamp(&mut s));
        let _writing = self
            .write
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *self
            .current
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = s.clone();
        match write_atomic(&self.dir, &s) {
            Ok(()) => Ok((s, messages)),
            Err(e) => {
                messages.push(lifecycle(
                    Severity::Error,
                    messages::SETTINGS_WRITE_FAILED,
                    vec![("file", text(SETTINGS_FILE))],
                ));
                let kind = match e.kind() {
                    std::io::ErrorKind::NotFound => IoKind::NotFound,
                    std::io::ErrorKind::PermissionDenied => IoKind::AccessDenied,
                    _ => IoKind::Other,
                };
                Err((ApiError::Io { kind }, messages))
            }
        }
    }
}

/// Écrit `s` : fichier temporaire du même dossier, `fsync`, `rename` puis `fsync` du dossier.
fn write_atomic(dir: &Path, s: &Settings) -> std::io::Result<()> {
    let body = toml::to_string(s).map_err(std::io::Error::other)?;
    fs::create_dir_all(dir)?;
    let tmp = dir.join(TEMP_FILE);
    let result = (|| {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(body.as_bytes())?;
        f.sync_all()?;
        fs::rename(&tmp, dir.join(SETTINGS_FILE))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
        return result;
    }
    // Durabilité du rename ; un échec ici ne défait pas l'écriture.
    if let Ok(d) = fs::File::open(dir) {
        let _ = d.sync_all();
    }
    Ok(())
}

/// Met le fichier de côté sous `to` (remplace le précédent) ; rend le nom sous lequel il se trouve
/// ensuite (l'original si le renommage échoue).
fn set_aside(dir: &Path, to: &str) -> String {
    match fs::rename(dir.join(SETTINGS_FILE), dir.join(to)) {
        Ok(()) => to.to_owned(),
        Err(_) => SETTINGS_FILE.to_owned(),
    }
}

fn invalid(dir: &Path) -> (Settings, Vec<LifecycleMessage>) {
    let kept_as = set_aside(dir, INVALID_FILE);
    let msg = lifecycle(
        Severity::Warning,
        messages::SETTINGS_INVALID,
        vec![("file", text(SETTINGS_FILE)), ("kept_as", text(&kept_as))],
    );
    (Settings::default(), vec![msg])
}

fn read(dir: &Path) -> (Settings, Vec<LifecycleMessage>) {
    let bytes = match fs::read(dir.join(SETTINGS_FILE)) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return (Settings::default(), Vec::new());
        }
        Err(_) => return invalid(dir),
    };
    let Some(table) = String::from_utf8(bytes)
        .ok()
        .and_then(|t| t.parse::<toml::Table>().ok())
    else {
        return invalid(dir);
    };
    match table.get("version") {
        None => {}
        Some(toml::Value::Integer(v)) if *v >= i64::from(SETTINGS_VERSION) => {
            if *v > i64::from(SETTINGS_VERSION) {
                let kept_as = set_aside(dir, &format!("settings.v{v}.toml"));
                let msg = lifecycle(
                    Severity::Warning,
                    messages::SETTINGS_NEWER_VERSION,
                    vec![
                        ("version", ParamValue::Int(*v)),
                        ("kept_as", text(&kept_as)),
                    ],
                );
                return (Settings::default(), vec![msg]);
            }
        }
        Some(_) => return invalid(dir),
    }
    match table.try_into::<Settings>() {
        Ok(mut s) => {
            let moved = clamp(&mut s);
            (s, clamped_messages(moved))
        }
        Err(_) => invalid(dir),
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use ma_tr101290::TrConfig;
    use proptest::prelude::*;

    use super::*;
    use crate::api::{FormatChoice, TrSettings};

    fn ids(messages: &[LifecycleMessage]) -> Vec<&str> {
        messages.iter().map(|m| m.message.id.as_str()).collect()
    }

    fn param<'a>(m: &'a LifecycleMessage, name: &str) -> &'a ParamValue {
        &m.message.params.iter().find(|(k, _)| k == name).unwrap().1
    }

    fn load_str(content: &str) -> (tempfile::TempDir, Settings, Vec<LifecycleMessage>) {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(SETTINGS_FILE), content).unwrap();
        let (store, messages) = SettingsStore::load(dir.path());
        (dir, store.get(), messages)
    }

    #[ma_trace::covers("SET.PERSIST.01")]
    #[test]
    fn modified_setting_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let (store, messages) = SettingsStore::load(dir.path());
        assert_eq!(ids(&messages), Vec::<&str>::new());
        let mut s = store.get();
        s.video.jump_gops = 3;
        s.formats.extensions.insert("xyz".into(), FormatChoice::Ts);
        let (kept, messages) = store.set(s.clone()).unwrap();
        assert_eq!(kept, s);
        assert_eq!(ids(&messages), Vec::<&str>::new());
        let (again, messages) = SettingsStore::load(dir.path());
        assert_eq!(ids(&messages), Vec::<&str>::new());
        assert_eq!(again.get(), s);
        assert_eq!(again.get().video.jump_gops, 3);
        let file = fs::read_to_string(dir.path().join(SETTINGS_FILE)).unwrap();
        assert!(file.contains("version = 1"), "{file}");
        assert!(file.contains("xyz = \"ts\""), "{file}");
    }

    #[ma_trace::covers("SET.PERSIST.01")]
    #[test]
    fn corrupt_file_warns_and_starts_with_defaults() {
        let raw = "ceci n'est pas du toml [";
        let (dir, s, messages) = load_str(raw);
        assert_eq!(s, Settings::default());
        assert_eq!(ids(&messages), ["settings-invalid"]);
        assert_eq!(messages[0].severity, Severity::Warning);
        assert_eq!(
            fs::read(dir.path().join("settings.invalid.toml")).unwrap(),
            raw.as_bytes()
        );
        assert!(!dir.path().join(SETTINGS_FILE).exists());
    }

    #[test]
    fn foreign_settings_never_prevent_startup() {
        // Fichier vide.
        let (_d, s, m) = load_str("");
        assert_eq!(s, Settings::default());
        assert_eq!(ids(&m), Vec::<&str>::new());

        // Version plus récente.
        let (d, s, m) = load_str("version = 7\n[ui]\ntheme = \"light\"\n");
        assert_eq!(s, Settings::default());
        assert_eq!(ids(&m), ["settings-newer-version"]);
        assert_eq!(
            param(&m[0], "kept_as"),
            &ParamValue::Text("settings.v7.toml".into())
        );
        assert!(d.path().join("settings.v7.toml").exists());
        assert!(!d.path().join(SETTINGS_FILE).exists());

        // Fenêtre trop grande.
        let (_d, s, m) = load_str("[tr101290]\nmean_rate_window_s = 3600\n");
        assert_eq!(s.tr101290.mean_rate_window_s, 600);
        assert_eq!(ids(&m), ["settings-clamped"]);
        assert_eq!(
            param(&m[0], "key"),
            &ParamValue::Text("tr101290.mean_rate_window_s".into())
        );
        assert_eq!(param(&m[0], "value"), &ParamValue::UInt(3600));

        // Nombre de GOP nul.
        let (_d, s, m) = load_str("[video]\njump_gops = 0\n");
        assert_eq!(s.video.jump_gops, 1);
        assert_eq!(ids(&m), ["settings-clamped"]);

        // Clé inconnue.
        let (_d, s, m) = load_str("[ui]\nzoom = 2\n");
        assert_eq!(s, Settings::default());
        assert_eq!(ids(&m), Vec::<&str>::new());

        // Type faux.
        let (d, s, m) = load_str("[ui]\nlanguage = 12\n");
        assert_eq!(s, Settings::default());
        assert_eq!(ids(&m), ["settings-invalid"]);
        assert!(d.path().join("settings.invalid.toml").exists());

        // Dossier illisible (sans effet pour un processus privilégié).
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(SETTINGS_FILE), "[ui]\ntheme = \"light\"\n").unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o000)).unwrap();
        let readable = fs::read(dir.path().join(SETTINGS_FILE)).is_ok();
        let (store, m) = SettingsStore::load(dir.path());
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
        if readable {
            eprintln!("dossier lisible malgré 0o000 (processus privilégié) : cas non vérifié");
        } else {
            assert_eq!(store.get(), Settings::default());
            assert_eq!(ids(&m), ["settings-invalid"]);
        }
    }

    #[test]
    fn write_is_atomic() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = SettingsStore::load(dir.path());
        let mut s = Settings::default();
        s.ui.hex_uppercase = false;
        store.set(s).unwrap();
        let names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, [OsString::from(SETTINGS_FILE)]);

        // Dossier en lecture seule.
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555)).unwrap();
        let writable = fs::File::create(dir.path().join("probe")).is_ok();
        let mut s = store.get();
        s.video.jump_gops = 4;
        let result = store.set(s.clone());
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
        if writable {
            eprintln!("dossier inscriptible malgré 0o555 (processus privilégié) : cas non vérifié");
            return;
        }
        let (error, messages) = result.unwrap_err();
        assert!(matches!(error, ApiError::Io { .. }), "{error:?}");
        assert!(ids(&messages).contains(&"settings-write-failed"));
        assert_eq!(store.get(), s);
    }

    #[test]
    fn config_dir_respects_xdg() {
        let o = |s: &str| Some(OsString::from(s));
        assert_eq!(
            config_dir_from(o("/x"), o("/h")),
            Some(PathBuf::from("/x/media-analyzer"))
        );
        assert_eq!(
            config_dir_from(None, o("/h")),
            Some(PathBuf::from("/h/.config/media-analyzer"))
        );
        assert_eq!(
            config_dir_from(o(""), o("/h")),
            Some(PathBuf::from("/h/.config/media-analyzer"))
        );
        assert_eq!(config_dir_from(None, None), None);
    }

    #[test]
    fn tr_settings_map_to_a_valid_config() {
        assert_eq!(TrSettings::default().to_config(), TrConfig::default());
        assert_eq!(TrSettings::default().enabled.len(), 13);
    }

    proptest! {
        #[test]
        fn clamped_tr_settings_always_validate(
            ms in proptest::array::uniform7(any::<u32>()),
            window in any::<u32>(),
            tei in any::<bool>(),
        ) {
            let mut s = Settings {
                tr101290: TrSettings {
                pat_interval_ms: ms[0],
                pmt_interval_ms: ms[1],
                pid_missing_ms: ms[2],
                pcr_interval_ms: ms[3],
                pcr_discontinuity_ms: ms[4],
                pcr_accuracy_ns: ms[5],
                pts_interval_ms: ms[6],
                mean_rate_window_s: window,
                ignore_tei: tei,
                ..TrSettings::default()
                },
                ..Settings::default()
            };
            clamp(&mut s);
            prop_assert!(s.tr101290.to_config().validate().is_ok());
        }

        #[test]
        fn zero_values_are_raised_to_one(zero in 0usize..8) {
            let mut s = Settings::default();
            match zero {
                0 => s.tr101290.pat_interval_ms = 0,
                1 => s.tr101290.pmt_interval_ms = 0,
                2 => s.tr101290.pid_missing_ms = 0,
                3 => s.tr101290.pcr_interval_ms = 0,
                4 => s.tr101290.pcr_discontinuity_ms = 0,
                5 => s.tr101290.pcr_accuracy_ns = 0,
                6 => s.tr101290.pts_interval_ms = 0,
                _ => s.tr101290.mean_rate_window_s = 0,
            }
            prop_assert_eq!(clamp(&mut s).len(), 1);
            prop_assert!(s.tr101290.to_config().validate().is_ok());
        }
    }
}
