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
use std::sync::atomic::{AtomicU64, Ordering};

use crate::api::settings::{JUMP_GOPS, MEAN_RATE_WINDOW_S};
use crate::api::{
    ApiError, IoKind, LifecycleMessage, MsgRef, ParamValue, SETTINGS_VERSION, Settings, Severity,
};
use crate::messages;

/// Nom du fichier de réglages.
pub const SETTINGS_FILE: &str = "settings.toml";
const INVALID_FILE: &str = "settings.invalid.toml";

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

/// Entiers bornés : `(section, clé, borne basse, borne haute)`. Les durées valent au moins 1
/// (`TrConfig::validate` refuse une durée nulle).
fn bounds() -> Vec<(&'static str, &'static str, i64, i64)> {
    let max = i64::from(u32::MAX);
    let mut v = vec![
        (
            "video",
            "jump_gops",
            i64::from(*JUMP_GOPS.start()),
            i64::from(*JUMP_GOPS.end()),
        ),
        ("report", "mute_after", 0, max),
        (
            "tr101290",
            "mean_rate_window_s",
            i64::from(*MEAN_RATE_WINDOW_S.start()),
            i64::from(*MEAN_RATE_WINDOW_S.end()),
        ),
    ];
    for key in [
        "pat_interval_ms",
        "pmt_interval_ms",
        "pid_missing_ms",
        "pcr_interval_ms",
        "pcr_discontinuity_ms",
        "pcr_accuracy_ns",
        "pts_interval_ms",
    ] {
        v.push(("tr101290", key, 1, max));
    }
    v
}

/// Ramène à leurs bornes les entiers connus d'un fichier, avant la lecture typée : un entier
/// hors d'un type Rust (`jump_gops = 300`, `-1`) est une valeur hors bornes, pas un fichier
/// invalide. Rend `(clé, valeur d'origine)` de celles qui ont bougé.
fn clamp_table(table: &mut toml::Table) -> Vec<(String, i64)> {
    let mut out = Vec::new();
    for (section, key, lo, hi) in bounds() {
        let Some(toml::Value::Table(sec)) = table.get_mut(section) else {
            continue;
        };
        if let Some(toml::Value::Integer(v)) = sec.get_mut(key) {
            let kept = (*v).clamp(lo, hi);
            if kept != *v {
                out.push((format!("{section}.{key}"), *v));
                *v = kept;
            }
        }
    }
    out
}

/// Ramène chaque valeur à ses bornes ; rend `(clé, valeur d'origine)` de celles qui ont bougé.
/// Les extensions sont mises en minuscules, sans point (sans message).
fn clamp(s: &mut Settings) -> Vec<(String, i64)> {
    let mut out = Vec::new();
    let mut bound = |key: &str, v: &mut u32, range: &std::ops::RangeInclusive<u32>| {
        let kept = (*v).clamp(*range.start(), *range.end());
        if kept != *v {
            out.push((key.to_owned(), i64::from(*v)));
            *v = kept;
        }
    };
    let positive = 1..=u32::MAX;
    let mut gops = u32::from(s.video.jump_gops);
    bound("video.jump_gops", &mut gops, &JUMP_GOPS);
    s.video.jump_gops = u8::try_from(gops).unwrap_or(4);
    let t = &mut s.tr101290;
    bound(
        "tr101290.pat_interval_ms",
        &mut t.pat_interval_ms,
        &positive,
    );
    bound(
        "tr101290.pmt_interval_ms",
        &mut t.pmt_interval_ms,
        &positive,
    );
    bound("tr101290.pid_missing_ms", &mut t.pid_missing_ms, &positive);
    bound(
        "tr101290.pcr_interval_ms",
        &mut t.pcr_interval_ms,
        &positive,
    );
    bound(
        "tr101290.pcr_discontinuity_ms",
        &mut t.pcr_discontinuity_ms,
        &positive,
    );
    bound(
        "tr101290.pcr_accuracy_ns",
        &mut t.pcr_accuracy_ns,
        &positive,
    );
    bound(
        "tr101290.pts_interval_ms",
        &mut t.pts_interval_ms,
        &positive,
    );
    bound(
        "tr101290.mean_rate_window_s",
        &mut t.mean_rate_window_s,
        &MEAN_RATE_WINDOW_S,
    );
    s.version = SETTINGS_VERSION;
    let normalized = std::mem::take(&mut s.formats.extensions)
        .into_iter()
        .map(|(k, v)| (k.trim_start_matches('.').to_lowercase(), v))
        .collect();
    s.formats.extensions = normalized;
    out
}

fn clamped_messages(moved: Vec<(String, i64)>) -> Vec<LifecycleMessage> {
    moved
        .into_iter()
        .map(|(key, value)| {
            lifecycle(
                Severity::Warning,
                messages::SETTINGS_CLAMPED,
                vec![("key", text(&key)), ("value", ParamValue::Int(value))],
            )
        })
        .collect()
}

/// Résultat d'une lecture : valeur, messages, et destination du fichier d'origine si sa mise de
/// côté a échoué (il est alors toujours en place, jamais lu).
type Read = (Settings, Vec<LifecycleMessage>, Option<String>);

/// Réglages courants et leur fichier. `load` et `set` ne bloquent que le temps d'une lecture ou
/// d'une écriture de fichier local.
pub(crate) struct SettingsStore {
    dir: PathBuf,
    current: Mutex<Settings>,
    /// Sérialise les écritures (le fichier suit l'ordre des `set`) sans bloquer `get`. Porte la
    /// destination d'une mise de côté qui a échoué : tant qu'elle n'a pas réussi, aucune écriture
    /// ne remplace le fichier d'origine.
    write: Mutex<Option<String>>,
}

impl SettingsStore {
    /// Ne rend jamais d'erreur : un fichier absent, invalide ou étranger donne les valeurs par
    /// défaut et des messages.
    pub fn load(dir: &Path) -> (SettingsStore, Vec<LifecycleMessage>) {
        let (settings, messages, pending) = read(dir);
        let store = SettingsStore {
            dir: dir.to_owned(),
            current: Mutex::new(settings),
            write: Mutex::new(pending),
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
    /// messages (`settings-write-failed`). Si le fichier d'origine n'a pas pu être mis de côté au
    /// chargement, la mise de côté est retentée d'abord ; si elle échoue encore, rien n'est écrit.
    ///
    /// # Errors
    /// `ApiError::Io` si le fichier ne peut pas être écrit.
    pub fn set(&self, s: Settings) -> Written {
        self.update(|cur| *cur = s)
    }

    /// Comme [`SettingsStore::set`], la nouvelle valeur étant `f` appliquée à la valeur courante,
    /// lue sous le verrou des écritures : aucune écriture concurrente n'est perdue entre la
    /// lecture et l'écriture.
    ///
    /// # Errors
    /// `ApiError::Io` si le fichier ne peut pas être écrit.
    pub fn update(&self, f: impl FnOnce(&mut Settings)) -> Written {
        let mut pending = self
            .write
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut s = self.get();
        f(&mut s);
        let mut messages = clamped_messages(clamp(&mut s));
        *self
            .current
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = s.clone();
        let written = match pending.as_deref() {
            Some(to) => set_aside(&self.dir, to).and_then(|()| {
                *pending = None;
                write_atomic(&self.dir, &s)
            }),
            None => write_atomic(&self.dir, &s),
        };
        match written {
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

/// Issue d'une écriture : valeur gardée et messages, ou erreur et messages.
pub(crate) type Written =
    Result<(Settings, Vec<LifecycleMessage>), (ApiError, Vec<LifecycleMessage>)>;

/// Nom d'un fichier temporaire unique (processus et compteur) : deux instances de l'application
/// ou deux écritures ne s'entremêlent pas.
fn temp_name() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    format!(
        "{SETTINGS_FILE}.{}.{}.tmp",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

/// Écrit `s` : fichier temporaire du même dossier, `fsync`, `rename` puis `fsync` du dossier.
fn write_atomic(dir: &Path, s: &Settings) -> std::io::Result<()> {
    write_via(dir, s, &dir.join(temp_name()))
}

/// [`write_atomic`] avec le chemin du fichier temporaire donné.
fn write_via(dir: &Path, s: &Settings, tmp: &Path) -> std::io::Result<()> {
    let body = toml::to_string(s).map_err(std::io::Error::other)?;
    fs::create_dir_all(dir)?;
    let result = (|| {
        let mut f = fs::File::create(tmp)?;
        f.write_all(body.as_bytes())?;
        f.sync_all()?;
        fs::rename(tmp, dir.join(SETTINGS_FILE))
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
        return result;
    }
    // Durabilité du rename ; un échec ici ne défait pas l'écriture.
    if let Ok(d) = fs::File::open(dir) {
        let _ = d.sync_all();
    }
    Ok(())
}

/// Met le fichier de côté sous `to` (remplace le précédent).
fn set_aside(dir: &Path, to: &str) -> std::io::Result<()> {
    fs::rename(dir.join(SETTINGS_FILE), dir.join(to))
}

/// Met de côté et rend le nom où se trouve le fichier ensuite (l'original si la mise de côté
/// échoue : la destination est alors rendue pour qu'un `set` la retente).
fn put_aside(dir: &Path, to: &str) -> (String, Option<String>) {
    match set_aside(dir, to) {
        Ok(()) => (to.to_owned(), None),
        Err(_) => (SETTINGS_FILE.to_owned(), Some(to.to_owned())),
    }
}

fn invalid(dir: &Path) -> Read {
    let (kept_as, pending) = put_aside(dir, INVALID_FILE);
    let msg = lifecycle(
        Severity::Warning,
        messages::SETTINGS_INVALID,
        vec![("file", text(SETTINGS_FILE)), ("kept_as", text(&kept_as))],
    );
    (Settings::default(), vec![msg], pending)
}

fn read(dir: &Path) -> Read {
    let bytes = match fs::read(dir.join(SETTINGS_FILE)) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return (Settings::default(), Vec::new(), None);
        }
        Err(_) => return invalid(dir),
    };
    let Some(mut table) = String::from_utf8(bytes)
        .ok()
        .and_then(|t| t.parse::<toml::Table>().ok())
    else {
        return invalid(dir);
    };
    match table.get("version") {
        None => {}
        Some(toml::Value::Integer(v)) if *v >= i64::from(SETTINGS_VERSION) => {
            if *v > i64::from(SETTINGS_VERSION) {
                let (kept_as, pending) = put_aside(dir, &format!("settings.v{v}.toml"));
                let msg = lifecycle(
                    Severity::Warning,
                    messages::SETTINGS_NEWER_VERSION,
                    vec![
                        ("version", ParamValue::Int(*v)),
                        ("kept_as", text(&kept_as)),
                    ],
                );
                return (Settings::default(), vec![msg], pending);
            }
        }
        Some(_) => return invalid(dir),
    }
    // Un entier hors bornes (ou hors d'un type Rust) est ramené, il n'invalide pas le fichier.
    let mut moved = clamp_table(&mut table);
    match table.try_into::<Settings>() {
        Ok(mut s) => {
            moved.extend(clamp(&mut s));
            (s, clamped_messages(moved), None)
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
    use crate::api::{FormatChoice, Theme, TrSettings};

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
        assert_eq!(param(&m[0], "value"), &ParamValue::Int(3600));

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

    /// Un entier hors bornes ou hors du type Rust est ramené sans perdre le reste du fichier.
    fn assert_clamped_keeps_theme(
        line: &str,
        key: &str,
        value: i64,
        check: fn(&Settings) -> u32,
        kept: u32,
    ) {
        let section = key.split('.').next().unwrap();
        let name = key.split('.').nth(1).unwrap();
        let (dir, s, m) = load_str(&format!("[ui]\ntheme = \"light\"\n[{section}]\n{line}\n"));
        assert_eq!(s.ui.theme, Theme::Light, "{line}");
        assert_eq!(check(&s), kept, "{line}");
        assert_eq!(ids(&m), ["settings-clamped"], "{line}");
        assert_eq!(param(&m[0], "key"), &ParamValue::Text(key.into()));
        assert_eq!(param(&m[0], "value"), &ParamValue::Int(value));
        assert!(dir.path().join(SETTINGS_FILE).exists(), "{name}");
        assert!(!dir.path().join("settings.invalid.toml").exists());
    }

    #[test]
    fn out_of_type_integers_are_clamped_not_invalid() {
        let gops = |s: &Settings| u32::from(s.video.jump_gops);
        assert_clamped_keeps_theme("jump_gops = 300", "video.jump_gops", 300, gops, 4);
        assert_clamped_keeps_theme("jump_gops = 9", "video.jump_gops", 9, gops, 4);
        assert_clamped_keeps_theme(
            "mean_rate_window_s = -1",
            "tr101290.mean_rate_window_s",
            -1,
            |s| s.tr101290.mean_rate_window_s,
            1,
        );
        assert_clamped_keeps_theme(
            "pat_interval_ms = -5",
            "tr101290.pat_interval_ms",
            -5,
            |s| s.tr101290.pat_interval_ms,
            1,
        );
        assert_clamped_keeps_theme(
            "mute_after = 5000000000",
            "report.mute_after",
            5_000_000_000,
            |s| s.report.mute_after,
            u32::MAX,
        );
    }

    #[test]
    fn failed_set_aside_never_lets_set_replace_the_original() {
        let raw = "ceci n'est pas du toml [";
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(SETTINGS_FILE), raw).unwrap();
        // Le renommage vers `settings.invalid.toml` échoue : c'est un dossier.
        let blocker = dir.path().join("settings.invalid.toml");
        fs::create_dir(&blocker).unwrap();
        fs::write(blocker.join("x"), b"x").unwrap();
        let (store, m) = SettingsStore::load(dir.path());
        assert_eq!(ids(&m), ["settings-invalid"]);
        assert_eq!(
            param(&m[0], "kept_as"),
            &ParamValue::Text(SETTINGS_FILE.into())
        );

        let mut s = Settings::default();
        s.video.jump_gops = 2;
        let (error, messages) = store.set(s.clone()).unwrap_err();
        assert!(matches!(error, ApiError::Io { .. }), "{error:?}");
        assert!(ids(&messages).contains(&"settings-write-failed"));
        assert_eq!(
            fs::read(dir.path().join(SETTINGS_FILE)).unwrap(),
            raw.as_bytes()
        );
        assert_eq!(store.get(), s);

        // Une fois l'obstacle levé, le prochain `set` met l'original de côté puis écrit.
        fs::remove_dir_all(&blocker).unwrap();
        store.set(s.clone()).unwrap();
        assert_eq!(fs::read(&blocker).unwrap(), raw.as_bytes());
        assert_eq!(SettingsStore::load(dir.path()).0.get(), s);
    }

    #[test]
    fn failure_before_rename_keeps_the_previous_file() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = SettingsStore::load(dir.path());
        store.set(Settings::default()).unwrap();
        let before = fs::read(dir.path().join(SETTINGS_FILE)).unwrap();
        // Création du fichier temporaire impossible : le chemin est un dossier. Une écriture sur
        // place réussirait et changerait le fichier ; une écriture atomique échoue, intact.
        let tmp = dir.path().join("tmp-is-a-dir");
        fs::create_dir(&tmp).unwrap();
        let mut s = Settings::default();
        s.ui.hex_uppercase = false;
        assert!(write_via(dir.path(), &s, &tmp).is_err());
        assert_eq!(fs::read(dir.path().join(SETTINGS_FILE)).unwrap(), before);
    }

    #[test]
    fn concurrent_updates_are_never_lost() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = SettingsStore::load(dir.path());
        let store = std::sync::Arc::new(store);
        // Chaque fil ajoute son extension pendant que d'autres réécrivent la valeur entière : une
        // lecture suivie d'une écriture hors du verrou en perdrait.
        let workers: Vec<_> = (0..16)
            .map(|i| {
                let store = std::sync::Arc::clone(&store);
                std::thread::spawn(move || {
                    store
                        .update(|s| {
                            s.formats
                                .extensions
                                .insert(format!("e{i}"), FormatChoice::Ts);
                        })
                        .unwrap();
                    let mut s = store.get();
                    s.ui.hex_uppercase = i % 2 == 0;
                    store.update(|cur| cur.ui = s.ui).unwrap();
                })
            })
            .collect();
        for w in workers {
            w.join().unwrap();
        }
        let expected: Vec<String> = {
            let mut v: Vec<String> = (0..16).map(|i| format!("e{i}")).collect();
            v.sort();
            v
        };
        let keys = |s: &Settings| s.formats.extensions.keys().cloned().collect::<Vec<_>>();
        assert_eq!(keys(&store.get()), expected);
        let (again, _) = SettingsStore::load(dir.path());
        assert_eq!(keys(&again.get()), expected, "fichier");
    }

    #[test]
    fn update_starts_from_the_latest_value() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = SettingsStore::load(dir.path());
        let mut s = store.get();
        s.report.mute_after = 9;
        store.set(s).unwrap();
        let (kept, _) = store
            .update(|s| {
                assert_eq!(s.report.mute_after, 9);
                s.video.jump_gops = 9;
            })
            .unwrap();
        assert_eq!(kept.report.mute_after, 9);
        assert_eq!(kept.video.jump_gops, 4, "ramené aux bornes");
    }

    #[test]
    fn temp_names_are_unique() {
        assert_ne!(temp_name(), temp_name());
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
