//! Réglages persistés (SET.PERSIST.01, décision D7) : `settings.toml` dans
//! `$XDG_CONFIG_HOME/media-analyzer` (à défaut `~/.config/media-analyzer`), versionné, écrit de
//! façon atomique par le fil `ma-settings`, jamais sur le fil appelant (la dernière valeur
//! demandée gagne). L'écriture passe par `AtomicFile` (comme les exports) : temporaire
//! verrouillé du même dossier, `fsync`, `rename`, `fsync` du dossier ; le temporaire d'une
//! écriture interrompue par un arrêt brutal (verrou rendu par le noyau) est balayé par l'écriture
//! suivante, comme ceux de l'ancien format (`settings.toml.<pid>.<n>.tmp`, sans verrou) dont le
//! processus n'existe plus et qui ont au moins une minute.
//!
//! Les clés inconnues d'un fichier lu (D7 : ignorées) sont gardées telles quelles et réécrites
//! avec les réglages : une clé d'une version mineure plus récente, ou d'un réglage retiré,
//! n'est jamais perdue par une écriture.
//!
//! Aucun fichier, quel qu'il soit, n'empêche le démarrage : absent, vide, invalide ou plus récent,
//! il donne les valeurs par défaut (et, hors absent et vide, un message ; le fichier est mis de
//! côté sous un autre nom pour ne pas être écrasé sans que l'utilisateur le sache).

use std::ffi::OsString;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use ma_open::{Enabled, SubFamily, TimingOptions};
use ma_timing::Families;

use crate::api::ApiError;
use crate::api::settings::{
    ALIGN_TOLERANCE_MS, BITRATE_TOLERANCE_PCT, CONNECT_TIMEOUT_MS, DRIFT_THRESHOLD_MS, JUMP_GOPS,
    MAX_SIZE_MIB, MEAN_RATE_WINDOW_S, READ_TIMEOUT_MS, RETRIES,
};
use crate::api::{
    IoKind, LifecycleMessage, MsgRef, ParamValue, SETTINGS_VERSION, Settings, Severity,
    TrIndicatorCode,
};
use crate::atomic::AtomicFile;
use crate::convert;
use crate::hooks::SettingsWriteHook;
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
    let range = |r: &std::ops::RangeInclusive<u32>| (i64::from(*r.start()), i64::from(*r.end()));
    for (section, key, r) in [
        ("network", "connect_timeout_ms", &CONNECT_TIMEOUT_MS),
        ("network", "read_timeout_ms", &READ_TIMEOUT_MS),
        ("network", "retries", &RETRIES),
        ("workspace", "max_size_mib", &MAX_SIZE_MIB),
        ("ott", "align_tolerance_ms", &ALIGN_TOLERANCE_MS),
        ("mp4", "bitrate_tolerance_pct", &BITRATE_TOLERANCE_PCT),
        ("timing", "drift_threshold_ms", &DRIFT_THRESHOLD_MS),
    ] {
        let (lo, hi) = range(r);
        v.push((section, key, lo, hi));
    }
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

/// Retire de `tr101290.enabled` les codes d'indicateur inconnus (fichier d'une autre version) :
/// ignorés, ils n'invalident pas le fichier ; rend alors `settings-unknown-codes` (nombre de
/// codes ignorés, nombre de codes gardés). Une liste non vide dont aucun code n'est connu est
/// retirée : la valeur par défaut s'applique (une liste vidée désactiverait tous les
/// indicateurs, ce que le fichier ne demandait pas).
fn forget_unknown_codes(table: &mut toml::Table) -> Option<LifecycleMessage> {
    let Some(toml::Value::Table(sec)) = table.get_mut("tr101290") else {
        return None;
    };
    let Some(toml::Value::Array(codes)) = sec.get_mut("enabled") else {
        return None;
    };
    let before = codes.len();
    codes.retain(|c| {
        c.as_str()
            .is_some_and(|c| TrIndicatorCode::ALL.iter().any(|k| k.code() == c))
    });
    let kept = codes.len();
    if kept == before {
        return None;
    }
    if kept == 0 {
        sec.remove("enabled");
    }
    let count = |n: usize| ParamValue::UInt(u64::try_from(n).unwrap_or(u64::MAX));
    Some(lifecycle(
        Severity::Warning,
        messages::SETTINGS_UNKNOWN_CODES,
        vec![
            ("key", text("tr101290.enabled")),
            ("count", count(before - kept)),
            ("kept", count(kept)),
        ],
    ))
}

/// Extension rangée dans `formats.extensions` : sans espaces autour, sans point de tête, en
/// minuscules (« .TS » ⇒ « ts »). Même règle que `normalizeExtension` de l'interface
/// (`app/src/settings/extensions.ts`) ; les deux tests portent la même table de cas.
#[must_use]
pub fn normalize_extension(ext: &str) -> String {
    ext.trim().trim_start_matches('.').trim().to_lowercase()
}

/// Options des contrôles déclaré/mesuré d'une ouverture (M8c) : tolérance des débits de
/// `mp4.bitrate_tolerance_pct` (défaut sans la section), en vigueur à l'ouverture.
pub(crate) fn declared_options(s: &Settings) -> ma_open::DeclaredOptions {
    ma_open::DeclaredOptions {
        bitrate_tolerance_pct: s.mp4.clone().unwrap_or_default().bitrate_tolerance_pct,
        ..ma_open::DeclaredOptions::default()
    }
}

/// Sous-familles de conformité à juger ; `None` : aucune.
pub(crate) fn conformance(s: &Settings) -> Option<Enabled> {
    let c = s.conformance.unwrap_or_default();
    let on = [
        (SubFamily::Order, c.order),
        (SubFamily::Profile, c.profile),
        (SubFamily::Level, c.level),
        (SubFamily::Output, c.output),
        (SubFamily::Systems, c.systems),
        (SubFamily::Dvb, c.dvb),
        (SubFamily::Hdr, c.hdr),
    ];
    let enabled = (on.into_iter()).fold(Enabled::none(), |e, (sub, on)| e.with(sub, on));
    on.iter().any(|x| x.1).then_some(enabled)
}

/// Règles de l'analyse de timing.
pub(crate) fn timing(s: &Settings) -> TimingOptions {
    let t = s.timing.unwrap_or_default();
    TimingOptions {
        threshold_ms: t.drift_threshold_ms,
        families: Families {
            timing: t.timing,
            buffer: t.buffer,
        },
    }
}

/// Ramène chaque valeur à ses bornes ; rend `(clé, valeur d'origine)` de celles qui ont bougé.
/// Les extensions sont rangées par [`normalize_extension`], une clé vide une fois rangée écartée
/// (sans message).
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
    if let Some(n) = &mut s.network {
        bound(
            "network.connect_timeout_ms",
            &mut n.connect_timeout_ms,
            &CONNECT_TIMEOUT_MS,
        );
        bound(
            "network.read_timeout_ms",
            &mut n.read_timeout_ms,
            &READ_TIMEOUT_MS,
        );
        let mut retries = u32::from(n.retries);
        bound("network.retries", &mut retries, &RETRIES);
        n.retries = u8::try_from(retries).unwrap_or(5);
    }
    if let Some(w) = &mut s.workspace {
        bound("workspace.max_size_mib", &mut w.max_size_mib, &MAX_SIZE_MIB);
    }
    if let Some(o) = &mut s.ott {
        bound(
            "ott.align_tolerance_ms",
            &mut o.align_tolerance_ms,
            &ALIGN_TOLERANCE_MS,
        );
    }
    if let Some(m) = &mut s.mp4 {
        let mut pct = u32::from(m.bitrate_tolerance_pct);
        bound(
            "mp4.bitrate_tolerance_pct",
            &mut pct,
            &BITRATE_TOLERANCE_PCT,
        );
        m.bitrate_tolerance_pct = u8::try_from(pct).unwrap_or(100);
    }
    if let Some(t) = &mut s.timing {
        bound(
            "timing.drift_threshold_ms",
            &mut t.drift_threshold_ms,
            &DRIFT_THRESHOLD_MS,
        );
    }
    s.version = SETTINGS_VERSION;
    let normalized = std::mem::take(&mut s.formats.extensions)
        .into_iter()
        .map(|(k, v)| (normalize_extension(&k), v))
        // Une clé vide une fois rangée ne désigne aucun fichier : écartée.
        .filter(|(k, _)| !k.is_empty())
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

/// Résultat d'une lecture : valeur, messages, destination du fichier d'origine si sa mise de
/// côté a échoué (il est alors toujours en place, jamais lu), et clés inconnues du fichier
/// ([`unknown_keys`]).
type Read = (Settings, Vec<LifecycleMessage>, Option<String>, toml::Table);

/// Clés de `file` que les réglages `known` (relus en table) n'ont pas : clés du haut du fichier,
/// et clés d'une section connue (un niveau ; une table sous une clé inconnue est gardée
/// entière). La valeur d'une clé connue (`formats.extensions`, ses extensions comprises) n'en
/// fait jamais partie.
fn unknown_keys(file: &toml::Table, known: &toml::Table) -> toml::Table {
    let mut out = toml::Table::new();
    for (key, value) in file {
        match (known.get(key), value) {
            (None, _) => {
                out.insert(key.clone(), value.clone());
            }
            (Some(toml::Value::Table(sec)), toml::Value::Table(fsec)) => {
                let extra: toml::Table = fsec
                    .iter()
                    .filter(|(k, _)| !sec.contains_key(*k))
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                if !extra.is_empty() {
                    out.insert(key.clone(), toml::Value::Table(extra));
                }
            }
            (Some(_), _) => {}
        }
    }
    out
}

/// Texte du fichier : les réglages `s`, puis les clés inconnues `extra` gardées du fichier lu
/// (jamais à la place d'une clé connue).
fn file_body(s: &Settings, extra: &toml::Table) -> Result<String, toml::ser::Error> {
    let mut table = toml::Table::try_from(s)?;
    for (key, value) in extra {
        match (table.get_mut(key), value) {
            (None, _) => {
                table.insert(key.clone(), value.clone());
            }
            (Some(toml::Value::Table(sec)), toml::Value::Table(more)) => {
                for (k, v) in more {
                    sec.entry(k.clone()).or_insert_with(|| v.clone());
                }
            }
            (Some(_), _) => {}
        }
    }
    toml::to_string(&table)
}

/// Reçoit les messages d'une écriture de fond qui a échoué (`settings-write-failed`) : le journal
/// du moteur.
pub(crate) type WriteSink = Arc<dyn Fn(Vec<LifecycleMessage>) + Send + Sync>;

/// Réglages courants et leur fichier. `get` et `set` ne touchent pas au disque : la valeur est
/// mise à jour en mémoire et son écriture confiée au fil `ma-settings`.
pub(crate) struct SettingsStore {
    /// Valeur courante. Tenu pendant tout un `update` (lecture, retouche, mise en file) : aucune
    /// mise à jour concurrente n'est perdue et l'ordre des écritures est celui des mises à jour.
    current: Mutex<Settings>,
    writer: Arc<Writer>,
}

/// File d'écriture partagée avec le fil `ma-settings`.
struct Writer {
    state: Mutex<WriteState>,
    wake: Condvar,
    /// Puits des échecs ; coupé par un arrêt hors délai : le fil, détaché, ne tient plus le
    /// journal du moteur.
    sink: Mutex<Option<WriteSink>>,
}

#[derive(Default)]
struct WriteState {
    /// Dernière valeur à écrire ; une valeur plus récente remplace celle qui attend (la dernière
    /// gagne).
    next: Option<Settings>,
    /// Une écriture est en cours sur le fil.
    busy: bool,
    /// Arrêt demandé : le fil écrit ce qui attend puis s'arrête.
    stop: bool,
    /// Le fil est arrêté.
    done: bool,
}

impl SettingsStore {
    /// Ne rend jamais d'erreur de réglages : un fichier absent, invalide ou étranger donne les
    /// valeurs par défaut et des messages. Démarre le fil `ma-settings`.
    ///
    /// # Errors
    /// Le fil `ma-settings` n'a pas pu être créé.
    pub fn load(
        dir: &Path,
        sink: WriteSink,
        before_write: Option<SettingsWriteHook>,
    ) -> std::io::Result<(SettingsStore, Vec<LifecycleMessage>)> {
        let (settings, messages, pending, extra) = read(dir);
        let writer = Arc::new(Writer {
            state: Mutex::new(WriteState::default()),
            wake: Condvar::new(),
            sink: Mutex::new(Some(sink)),
        });
        let w = Arc::clone(&writer);
        let dir = dir.to_owned();
        std::thread::Builder::new()
            .name("ma-settings".into())
            .spawn(move || w.run(&dir, pending, &extra, before_write.as_deref()))?;
        let store = SettingsStore {
            current: Mutex::new(settings),
            writer,
        };
        Ok((store, messages))
    }

    #[must_use]
    pub fn get(&self) -> Settings {
        self.current
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Ramène aux bornes, met la valeur en mémoire et confie son écriture atomique au fil
    /// `ma-settings` ; rend la valeur gardée et les messages des valeurs ramenées. Un échec
    /// d'écriture est rendu plus tard au journal (`settings-write-failed`), la valeur restant en
    /// mémoire. Si le fichier d'origine n'a pas pu être mis de côté au chargement, la mise de côté
    /// est retentée avant chaque écriture ; tant qu'elle échoue, rien n'est écrit.
    pub fn set(&self, s: Settings) -> (Settings, Vec<LifecycleMessage>) {
        self.update(|cur| *cur = s)
    }

    /// Comme [`SettingsStore::set`], la nouvelle valeur étant `f` appliquée à la valeur courante,
    /// sous le verrou de la valeur : aucune mise à jour concurrente n'est perdue.
    pub fn update(&self, f: impl FnOnce(&mut Settings)) -> (Settings, Vec<LifecycleMessage>) {
        let mut cur = self.current.lock().unwrap_or_else(PoisonError::into_inner);
        let mut s = cur.clone();
        f(&mut s);
        self.commit(&mut cur, s)
    }

    /// Comme [`SettingsStore::set`], seulement si la valeur courante vaut `expected` (la valeur
    /// lue sur laquelle `s` a été calculée) : comparaison et écriture sous le même verrou, si
    /// bien qu'aucune mise à jour faite entre la lecture et l'écriture (extension mémorisée à
    /// l'ouverture, autre écriture) n'est effacée. `None` : valeur courante différente, rien
    /// n'est changé ni écrit.
    pub fn set_if(
        &self,
        expected: &Settings,
        s: Settings,
    ) -> Option<(Settings, Vec<LifecycleMessage>)> {
        let mut cur = self.current.lock().unwrap_or_else(PoisonError::into_inner);
        if *cur != *expected {
            return None;
        }
        Some(self.commit(&mut cur, s))
    }

    /// Ramène `s` aux bornes, en fait la valeur courante `cur` (verrou tenu par l'appelant) et met
    /// son écriture en file.
    fn commit(
        &self,
        cur: &mut std::sync::MutexGuard<'_, Settings>,
        mut s: Settings,
    ) -> (Settings, Vec<LifecycleMessage>) {
        let messages = clamped_messages(clamp(&mut s));
        cur.clone_from(&s);
        // Mise en file sous le verrou de la valeur : la file suit l'ordre des mises à jour.
        self.writer.lock().next = Some(s.clone());
        self.writer.wake.notify_all();
        (s, messages)
    }

    #[cfg(test)]
    /// Attend que toute écriture demandée soit faite (réussie ou non), au plus `timeout` ; rend
    /// `false` si elle ne l'est pas à temps.
    pub fn flush(&self, timeout: Duration) -> bool {
        let state = self.writer.lock();
        let (_state, waited) = self
            .writer
            .wake
            .wait_timeout_while(state, timeout, |s| !s.done && (s.next.is_some() || s.busy))
            .unwrap_or_else(PoisonError::into_inner);
        !waited.timed_out()
    }

    /// Arrête le fil `ma-settings` après l'écriture de ce qui attend, au plus `timeout` ; un fil
    /// encore bloqué sur le disque reste détaché, son puits coupé (un échec qu'il verrait
    /// ensuite n'est plus rendu, et il ne retient plus le journal du moteur). La coupure attend
    /// un rendu en cours (même verrou) : au retour, plus aucun message n'est rendu.
    pub fn stop(&self, timeout: Duration) {
        self.writer.lock().stop = true;
        self.writer.wake.notify_all();
        let state = self.writer.lock();
        let (_state, waited) = self
            .writer
            .wake
            .wait_timeout_while(state, timeout, |s| !s.done)
            .unwrap_or_else(PoisonError::into_inner);
        if waited.timed_out() {
            self.writer
                .sink
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
        }
    }
}

impl Writer {
    fn lock(&self) -> std::sync::MutexGuard<'_, WriteState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Rend `messages` au puits, s'il n'est pas coupé. Appel **sous** le verrou du puits (qui ne
    /// prend que le journal, puis le canal) : une fois `stop` revenu après avoir coupé le puits,
    /// plus rien n'est rendu.
    fn report(&self, messages: Vec<LifecycleMessage>) {
        let sink = self.sink.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(sink) = sink.as_ref() {
            sink(messages);
        }
    }

    /// Boucle du fil `ma-settings` : écrit la dernière valeur demandée, une à la fois, avec les
    /// clés inconnues `extra` du fichier lu. `pending` : destination d'une mise de côté qui a
    /// échoué au chargement. Un échec est rendu au puits avec son genre, une fois : le même
    /// genre, essai après essai, ne se répète pas ; une réussite ou un autre genre le rend de
    /// nouveau.
    fn run(
        &self,
        dir: &Path,
        mut pending: Option<String>,
        extra: &toml::Table,
        before_write: Option<&(dyn Fn() + Send + Sync)>,
    ) {
        let mut last_failure: Option<IoKind> = None;
        loop {
            let s = {
                let mut state = self.lock();
                loop {
                    if let Some(s) = state.next.take() {
                        state.busy = true;
                        break Some(s);
                    }
                    if state.stop {
                        break None;
                    }
                    state = self
                        .wake
                        .wait(state)
                        .unwrap_or_else(PoisonError::into_inner);
                }
            };
            let Some(s) = s else { break };
            if let Some(hook) = before_write {
                hook();
            }
            let written = match pending.as_deref().map(|to| set_aside(dir, to)) {
                Some(Err(e)) if e.kind() != std::io::ErrorKind::NotFound => {
                    Err(convert::io_kind(e.kind()))
                }
                // Rien à mettre de côté, mis de côté, ou disparu depuis (plus rien à garder) : on
                // écrit.
                _ => {
                    pending = None;
                    write_atomic(dir, &s, extra)
                }
            };
            match written {
                Ok(()) => last_failure = None,
                Err(kind) => {
                    if last_failure != Some(kind) {
                        last_failure = Some(kind);
                        self.report(vec![lifecycle(
                            Severity::Error,
                            messages::SETTINGS_WRITE_FAILED,
                            vec![("file", text(SETTINGS_FILE)), ("kind", text(kind.name()))],
                        )]);
                    }
                }
            }
            self.lock().busy = false;
            self.wake.notify_all();
        }
        self.lock().done = true;
        self.wake.notify_all();
    }
}

/// Âge minimal d'un temporaire de l'ancien format avant son balayage : même règle que
/// `ma-store` (`STALE_LOCK_NEW`, 60 s). Un PID vu mort peut être celui d'un processus vivant
/// dans un autre espace de PID (Flatpak, conteneur) qui partage le dossier ; les anciens
/// écrivains ne verrouillent pas, seule la date les protège.
const LEGACY_TEMP_MIN_AGE: Duration = Duration::from_secs(60);

/// Écrit `s` et les clés inconnues `extra` par [`AtomicFile`] (voir la doc du module) ; rend le
/// genre de l'échec. Le balayage des temporaires de l'ancien format ([`legacy_temp`]) se fait
/// dans le même parcours du dossier que celui des temporaires d'`AtomicFile`.
fn write_atomic(dir: &Path, s: &Settings, extra: &toml::Table) -> Result<(), IoKind> {
    write_via(dir, s, extra, |path| {
        AtomicFile::create_also_sweeping(path, &legacy_temp)
    })
}

/// Âge minimal avant balayage si `file` est un temporaire de l'ancien format
/// (`settings.toml.<pid>.<n>.tmp`, écrit sans verrou par les versions d'avant `AtomicFile`)
/// dont le processus n'existe plus : [`LEGACY_TEMP_MIN_AGE`]. `None` sinon, et pour celui d'un
/// processus vivant (peut-être une ancienne version en train d'écrire), le processus courant
/// compris : comme dans `ma-store`, son PID ne dit rien d'un autre espace de PID.
fn legacy_temp(file: &str) -> Option<Duration> {
    let rest = file
        .strip_prefix(SETTINGS_FILE)?
        .strip_prefix('.')?
        .strip_suffix(".tmp")?;
    let (pid, n) = rest.split_once('.')?;
    let (Ok(pid), Ok(_)) = (pid.parse::<u32>(), n.parse::<u64>()) else {
        return None;
    };
    // Processus absent : pas d'entrée `/proc/<pid>` (sans `/proc` monté, rien n'est dit absent).
    let proc = Path::new("/proc");
    let dead = proc.join("self").exists()
        && matches!(
            fs::symlink_metadata(proc.join(pid.to_string())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound
        );
    dead.then_some(LEGACY_TEMP_MIN_AGE)
}

/// [`write_atomic`], le fichier atomique créé par `create`.
fn write_via(
    dir: &Path,
    s: &Settings,
    extra: &toml::Table,
    create: impl FnOnce(&Path) -> Result<AtomicFile, ApiError>,
) -> Result<(), IoKind> {
    let api_kind = |e: ApiError| match e {
        ApiError::Io { kind, net: None } => kind,
        _ => IoKind::Other,
    };
    let body = file_body(s, extra).map_err(|_| IoKind::Other)?;
    fs::create_dir_all(dir).map_err(|e| convert::io_kind(e.kind()))?;
    let mut f = create(&dir.join(SETTINGS_FILE)).map_err(api_kind)?;
    f.writer()
        .write_all(body.as_bytes())
        .map_err(|e| convert::io_kind(e.kind()))?;
    f.commit().map_err(api_kind)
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
    (Settings::default(), vec![msg], pending, toml::Table::new())
}

fn read(dir: &Path) -> Read {
    let bytes = match fs::read(dir.join(SETTINGS_FILE)) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return (Settings::default(), Vec::new(), None, toml::Table::new());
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
                return (Settings::default(), vec![msg], pending, toml::Table::new());
            }
        }
        Some(_) => return invalid(dir),
    }
    // Un entier hors bornes (ou hors d'un type Rust) est ramené, il n'invalide pas le fichier.
    let mut moved = clamp_table(&mut table);
    let unknown = forget_unknown_codes(&mut table);
    match table.clone().try_into::<Settings>() {
        Ok(mut s) => {
            moved.extend(clamp(&mut s));
            let mut messages = clamped_messages(moved);
            messages.extend(unknown);
            let extra = toml::Table::try_from(&s)
                .map(|known| unknown_keys(&table, &known))
                .unwrap_or_default();
            (s, messages, None, extra)
        }
        Err(_) => invalid(dir),
    }
}

#[cfg(test)]
mod tests {
    use ma_tr101290::TrConfig;
    use proptest::prelude::*;

    use super::*;
    use crate::api::{ExportFormat, FormatChoice, LogSettings, Theme, TrSettings};

    /// Même table que `extensions are normalized by the engine rule` (`extensions.test.ts`).
    const EXTENSION_CASES: &[(&str, &str)] = &[
        (".TS", "ts"),
        ("ts", "ts"),
        (" h265 ", "h265"),
        ("..Mpv", "mpv"),
        (" .M2TS ", "m2ts"),
        (". ts", "ts"),
        ("", ""),
        (" . ", ""),
    ];

    /// Une clé vide une fois rangée (« . », « ␣ ») est écartée, pas gardée sous « ».
    #[test]
    fn clamp_drops_extensions_empty_once_normalized() {
        let mut s = Settings::default();
        for k in [".", " ", " . ", "ts"] {
            s.formats.extensions.insert(k.into(), FormatChoice::Ts);
        }
        clamp(&mut s);
        let keys: Vec<&String> = s.formats.extensions.keys().collect();
        assert_eq!(keys, ["ts"]);
    }

    #[test]
    fn extensions_follow_the_interface_rule() {
        for (input, kept) in EXTENSION_CASES {
            assert_eq!(normalize_extension(input), *kept, "{input:?}");
        }
    }

    fn ids(messages: &[LifecycleMessage]) -> Vec<&str> {
        messages.iter().map(|m| m.message.id.as_str()).collect()
    }

    fn param<'a>(m: &'a LifecycleMessage, name: &str) -> &'a ParamValue {
        &m.message.params.iter().find(|(k, _)| k == name).unwrap().1
    }

    /// Messages rendus par le fil `ma-settings` (échecs d'écriture).
    type Failed = Arc<Mutex<Vec<LifecycleMessage>>>;

    fn load_with(dir: &Path) -> (SettingsStore, Vec<LifecycleMessage>, Failed) {
        let failed: Failed = Arc::default();
        let f = Arc::clone(&failed);
        let (store, messages) =
            SettingsStore::load(dir, Arc::new(move |m| f.lock().unwrap().extend(m)), None).unwrap();
        (store, messages, failed)
    }

    fn load(dir: &Path) -> (SettingsStore, Vec<LifecycleMessage>) {
        let (store, messages, _) = load_with(dir);
        (store, messages)
    }

    /// Écrit tout ce qui attend.
    fn flushed(store: &SettingsStore) {
        assert!(
            store.flush(Duration::from_secs(10)),
            "écriture des réglages"
        );
    }

    fn load_str(content: &str) -> (tempfile::TempDir, Settings, Vec<LifecycleMessage>) {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(SETTINGS_FILE), content).unwrap();
        let (store, messages) = load(dir.path());
        (dir, store.get(), messages)
    }

    /// Tout entier d'une section du fichier écrit a ses bornes dans `bounds()` : un champ ajouté
    /// sans bornes y serait lu sans être ramené (valeur hors d'un type Rust ⇒ fichier invalide).
    #[test]
    fn every_integer_setting_has_bounds() {
        // Sections facultatives présentes : leurs entiers aussi.
        let all = Settings {
            network: Some(crate::api::NetworkSettings::default()),
            workspace: Some(crate::api::WorkspaceSettings::default()),
            ott: Some(crate::api::OttSettings::default()),
            mp4: Some(crate::api::Mp4Settings::default()),
            timing: Some(crate::api::TimingSettings::default()),
            ..Settings::default()
        };
        let body = toml::to_string(&all).unwrap();
        let table: toml::Table = body.parse().unwrap();
        let bounded: Vec<(&str, &str)> = bounds().iter().map(|&(s, k, _, _)| (s, k)).collect();
        let mut integers = Vec::new();
        for (section, value) in &table {
            let toml::Value::Table(sec) = value else {
                continue;
            };
            for (key, v) in sec {
                if v.is_integer() {
                    integers.push((section.as_str(), key.as_str()));
                }
            }
        }
        integers.sort_unstable();
        let mut want = bounded.clone();
        want.sort_unstable();
        assert_eq!(integers, want);
    }

    /// M8c : `mp4.bitrate_tolerance_pct` (section facultative, défaut 10) ; 0 ramené à 1, 200
    /// et 300 (hors d'un `u8`) à 100, chacun avec `settings-clamped` ; une valeur réglée vaut
    /// pour l'ouverture suivante ([`declared_options`], lu par `Engine::registry()`) ; aller-retour
    /// TOML.
    #[ma_trace::covers("MP4.DECL.05")]
    #[test]
    fn mp4_settings_default_and_bounds() {
        let none = Settings::default();
        assert_eq!(none.mp4, None);
        assert_eq!(declared_options(&none).bitrate_tolerance_pct, 10);
        assert!(declared_options(&none).enabled);
        for (raw, kept) in [(0i64, 1u8), (200, 100), (300, 100)] {
            let (_dir, s, messages) = load_str(&format!(
                "version = 1\n[mp4]\nbitrate_tolerance_pct = {raw}\n"
            ));
            assert_eq!(s.mp4.as_ref().unwrap().bitrate_tolerance_pct, kept, "{raw}");
            assert_eq!(ids(&messages), ["settings-clamped"], "{raw}");
            assert_eq!(
                param(&messages[0], "key"),
                &ParamValue::Text("mp4.bitrate_tolerance_pct".into())
            );
            assert_eq!(param(&messages[0], "value"), &ParamValue::Int(raw));
            assert_eq!(declared_options(&s).bitrate_tolerance_pct, kept);
        }
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = load(dir.path());
        let mut s = store.get();
        s.mp4 = Some(crate::api::Mp4Settings {
            bitrate_tolerance_pct: 0,
        });
        let (kept, messages) = store.set(s);
        assert_eq!(ids(&messages), ["settings-clamped"]);
        assert_eq!(declared_options(&kept).bitrate_tolerance_pct, 1);
        let mut s = store.get();
        s.mp4 = Some(crate::api::Mp4Settings {
            bitrate_tolerance_pct: 25,
        });
        let (kept, messages) = store.set(s);
        assert_eq!(ids(&messages), Vec::<&str>::new());
        assert_eq!(declared_options(&store.get()).bitrate_tolerance_pct, 25);
        flushed(&store);
        let (again, messages) = load(dir.path());
        assert_eq!(ids(&messages), Vec::<&str>::new());
        assert_eq!(again.get(), kept);
        let file = fs::read_to_string(dir.path().join(SETTINGS_FILE)).unwrap();
        assert!(
            file.contains("[mp4]") && file.contains("bitrate_tolerance_pct = 25"),
            "{file}"
        );
        let back: Settings = toml::from_str(&toml::to_string(&kept).unwrap()).unwrap();
        assert_eq!(back, kept);
    }

    /// M8e : section facultative ; toutes les règles actives sauf DVB, conformité automatique ; chaque
    /// réglage coupe sa sous-famille et elle seule ; aller-retour TOML.
    #[ma_trace::covers("VCONF.RUN.01", "VCONF.DVB.01")]
    #[test]
    fn conformance_settings_default_and_kept() {
        use ma_open::SubFamily as F;
        let none = Settings::default();
        assert_eq!(none.conformance, None);
        assert!(crate::api::ConformanceSettings::default().auto);
        assert_eq!(conformance(&none), Some(Enabled::default()));
        assert!(!conformance(&none).unwrap().has(F::Dvb));

        let subs = [
            ("order", F::Order),
            ("profile", F::Profile),
            ("level", F::Level),
            ("output", F::Output),
            ("systems", F::Systems),
            ("dvb", F::Dvb),
            ("hdr", F::Hdr),
        ];
        let mut all_off = String::from("version = 1\n[conformance]\n");
        for (key, sub) in subs {
            // Clé absente : le défaut.
            let on = key == "dvb";
            let (_dir, s, messages) =
                load_str(&format!("version = 1\n[conformance]\n{key} = {on}\n"));
            assert_eq!(ids(&messages), Vec::<&str>::new(), "{key}");
            assert_eq!(
                conformance(&s),
                Some(Enabled::default().with(sub, on)),
                "{key}"
            );
            all_off.extend([key, " = false\n"]);
        }
        let (_dir, s, _) = load_str(&all_off);
        assert_eq!(conformance(&s), None);

        let dir = tempfile::tempdir().unwrap();
        let (store, _) = load(dir.path());
        let mut s = store.get();
        s.conformance = Some(crate::api::ConformanceSettings {
            auto: false,
            dvb: true,
            ..Default::default()
        });
        let (kept, messages) = store.set(s);
        assert_eq!(ids(&messages), Vec::<&str>::new());
        flushed(&store);
        assert_eq!(load(dir.path()).0.get(), kept);
    }

    /// M8f : section et clés absentes d'un ancien fichier ⇒ défauts, jamais écrits comme un choix ; seuil
    /// hors bornes ramené à la borne et dit.
    #[ma_trace::covers("TIME.MARGIN.02")]
    #[test]
    fn old_settings_file_gets_defaults() {
        use crate::api::{BuffersLaunch, TimingSettings};
        let all = TimingOptions {
            threshold_ms: 40,
            families: Families::default(),
        };
        let (dir, s, messages) = load_str("version = 1\n[mp4]\nbitrate_tolerance_pct = 20\n");
        assert_eq!(ids(&messages), Vec::<&str>::new());
        assert_eq!((s.timing, timing(&s)), (None, all));
        let (store, _) = load(dir.path());
        store.set(s);
        flushed(&store);
        let file = fs::read_to_string(dir.path().join(SETTINGS_FILE)).unwrap();
        assert!(!file.contains("[timing]"), "{file}");

        let (_dir, s, _) = load_str("version = 1\n[timing]\nbuffer = false\n");
        let want = TimingSettings {
            drift_threshold_ms: 40,
            buffers: BuffersLaunch::OnOpen,
            timing: true,
            buffer: false,
        };
        assert_eq!(s.timing, Some(want));
        for (given, kept) in [(5_000, 1_000), (-1, 0)] {
            let (_dir, s, messages) = load_str(&format!(
                "version = 1\n[timing]\ndrift_threshold_ms = {given}\nbuffers = \"after_index\"\n"
            ));
            assert_eq!(ids(&messages), ["settings-clamped"]);
            let t = s.timing.unwrap();
            assert_eq!(t.drift_threshold_ms, kept);
            assert_eq!(t.buffers, BuffersLaunch::AfterIndex);
        }
    }

    #[ma_trace::covers("SET.PERSIST.01")]
    #[test]
    fn modified_setting_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let (store, messages) = load(dir.path());
        assert_eq!(ids(&messages), Vec::<&str>::new());
        let mut s = store.get();
        s.video.jump_gops = 3;
        s.formats.extensions.insert("xyz".into(), FormatChoice::Ts);
        let (kept, messages) = store.set(s.clone());
        assert_eq!(kept, s);
        assert_eq!(ids(&messages), Vec::<&str>::new());
        flushed(&store);
        let (again, messages) = load(dir.path());
        assert_eq!(ids(&messages), Vec::<&str>::new());
        assert_eq!(again.get(), s);
        assert_eq!(again.get().video.jump_gops, 3);
        let file = fs::read_to_string(dir.path().join(SETTINGS_FILE)).unwrap();
        assert!(file.contains("version = 1"), "{file}");
        assert!(file.contains("xyz = \"ts\""), "{file}");
    }

    /// Section `[logs]` (SET.LOG.01) : absente du fichier ⇒ `None` (et non écrite tant qu'elle
    /// vaut `None`) ; présente ⇒ relue égale, format d'export `csv` par défaut.
    #[test]
    fn logs_section_round_trips_and_is_optional() {
        let (_dir, s, messages) = load_str("version = 1\n[ui]\ntheme = \"light\"\n");
        assert_eq!(ids(&messages), Vec::<&str>::new());
        assert_eq!(s.logs, None);
        assert!(!toml::to_string(&s).unwrap().contains("logs"));

        let (_dir, s, messages) = load_str("version = 1\n[logs]\nwork_dir = \"/w\"\n");
        assert_eq!(ids(&messages), Vec::<&str>::new());
        assert_eq!(
            s.logs,
            Some(LogSettings {
                work_dir: Some("/w".into()),
                export_format: ExportFormat::Csv,
            })
        );

        let dir = tempfile::tempdir().unwrap();
        let (store, _) = load(dir.path());
        let mut s = store.get();
        s.logs = Some(LogSettings {
            work_dir: Some("/tmp/ailleurs".into()),
            export_format: ExportFormat::Text,
        });
        store.set(s.clone());
        flushed(&store);
        let (again, messages) = load(dir.path());
        assert_eq!(ids(&messages), Vec::<&str>::new());
        assert_eq!(again.get(), s);
        let file = fs::read_to_string(dir.path().join(SETTINGS_FILE)).unwrap();
        assert!(file.contains("[logs]"), "{file}");
        assert!(file.contains("export_format = \"text\""), "{file}");

        // Dossier par défaut (`work_dir` absent) : relu `None`, section gardée.
        s.logs = Some(LogSettings::default());
        store.set(s.clone());
        flushed(&store);
        let (again, _) = load(dir.path());
        assert_eq!(again.get().logs, Some(LogSettings::default()));
    }

    /// Clés inconnues (fichier d'une version mineure plus récente, réglage retiré) : ignorées à
    /// la lecture (D7), et réécrites telles quelles à chaque écriture, jamais perdues. Les
    /// entrées de `formats.extensions` sont des valeurs, pas des clés : une extension retirée
    /// par l'interface ne revient pas.
    #[test]
    fn unknown_keys_survive_a_write() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join(SETTINGS_FILE),
            "version = 1\nzoom = 3\n[ui]\ntheme = \"light\"\nfont = \"mono\"\n\
             [panes]\nleft = 200\n[panes.right]\nwidth = 300\n\
             [formats.extensions]\nabc = \"ts\"\n",
        )
        .unwrap();
        let (store, messages) = load(dir.path());
        assert_eq!(ids(&messages), Vec::<&str>::new());
        let mut s = store.get();
        assert_eq!(s.ui.theme, Theme::Light);
        s.video.jump_gops = 2;
        s.formats.extensions.clear();
        store.set(s.clone());
        flushed(&store);
        let file: toml::Table = fs::read_to_string(dir.path().join(SETTINGS_FILE))
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(file["zoom"].as_integer(), Some(3), "{file}");
        assert_eq!(file["ui"]["font"].as_str(), Some("mono"), "{file}");
        assert_eq!(file["ui"]["theme"].as_str(), Some("light"), "{file}");
        assert_eq!(file["panes"]["left"].as_integer(), Some(200), "{file}");
        assert_eq!(file["panes"]["right"]["width"].as_integer(), Some(300));
        assert_eq!(file["video"]["jump_gops"].as_integer(), Some(2));
        assert!(file["formats"]["extensions"].as_table().unwrap().is_empty());
        let (again, messages) = load(dir.path());
        assert_eq!(ids(&messages), Vec::<&str>::new());
        assert_eq!(again.get(), s);
    }

    /// Temporaire d'une écriture interrompue (arrêt brutal : le noyau a rendu son verrou) :
    /// balayé par l'écriture suivante ; celui d'une écriture en cours (verrouillé), jamais.
    #[test]
    fn orphan_temporaries_are_swept_by_the_next_write() {
        let dir = tempfile::tempdir().unwrap();
        let orphan = dir.path().join(".settings.toml.7.0.part");
        fs::write(&orphan, "version = 1\n[ui\n").unwrap();
        let live = dir.path().join(".settings.toml.7.1.part");
        let held = fs::File::create(&live).unwrap();
        held.lock().unwrap();
        let (store, _) = load(dir.path());
        store.set(Settings::default());
        flushed(&store);
        assert!(!orphan.exists(), "orphelin laissé");
        assert!(live.exists(), "temporaire vivant balayé");
        drop(held);
        let mut names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        names.sort();
        assert_eq!(
            names,
            [
                OsString::from(".settings.toml.7.1.part"),
                OsString::from(SETTINGS_FILE)
            ]
        );
    }

    /// Les temporaires de l'ancien format (`settings.toml.<pid>.<n>.tmp`, versions sans
    /// `AtomicFile`, jamais verrouillés) sont balayés par la prochaine écriture quand ce sont
    /// des fichiers ordinaires dont le processus n'existe plus et dont la date de modification a
    /// au moins [`LEGACY_TEMP_MIN_AGE`]. Restent : celui d'un processus vivant (une ancienne
    /// version qui écrit peut-être), le processus courant compris ; un récent d'un processus vu
    /// mort (peut-être vivant dans un autre espace de PID qui partage le dossier) ; un lien
    /// symbolique, un dossier, un nom hors motif.
    #[test]
    fn legacy_temporaries_of_dead_processes_are_swept() {
        let dir = tempfile::tempdir().unwrap();
        let p = |n: &str| dir.path().join(n);
        // Au-delà de tout `pid_max` (2^22) : aucun processus.
        let dead = "settings.toml.999999999.0.tmp";
        let recent = "settings.toml.999999999.4.tmp";
        let own = format!("settings.toml.{}.3.tmp", std::process::id());
        let alive = "settings.toml.1.0.tmp";
        let dead_dir = "settings.toml.999999999.1.tmp";
        let dead_link = "settings.toml.999999999.2.tmp";
        let other = "settings.toml.999999999.x.tmp";
        for n in [dead, recent, own.as_str(), alive, other] {
            fs::write(p(n), "version = 1\n").unwrap();
        }
        fs::create_dir(p(dead_dir)).unwrap();
        let target = p("cible");
        fs::write(&target, "garde").unwrap();
        std::os::unix::fs::symlink(&target, p(dead_link)).unwrap();
        // Vieillis au-delà de `LEGACY_TEMP_MIN_AGE` : tous sauf `recent`.
        let old = std::time::SystemTime::now() - 2 * LEGACY_TEMP_MIN_AGE;
        for n in [dead, own.as_str(), alive, other, dead_dir] {
            fs::File::open(p(n)).unwrap().set_modified(old).unwrap();
        }
        let (store, _) = load(dir.path());
        store.set(Settings::default());
        flushed(&store);
        let mut names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        let mut want = vec![
            "cible",
            recent,
            own.as_str(),
            alive,
            dead_dir,
            dead_link,
            other,
            SETTINGS_FILE,
        ];
        want.sort_unstable();
        assert_eq!(names, want);
        assert_eq!(fs::read_to_string(&target).unwrap(), "garde");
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

        // Fichier illisible : un dossier porte son nom (lecture en échec pour tout processus,
        // privilégié compris, au contraire de droits retirés). Mis de côté comme un fichier
        // invalide.
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(SETTINGS_FILE)).unwrap();
        fs::write(dir.path().join(SETTINGS_FILE).join("x"), "x").unwrap();
        let (store, m) = load(dir.path());
        assert_eq!(store.get(), Settings::default());
        assert_eq!(ids(&m), ["settings-invalid"]);
        assert!(dir.path().join(INVALID_FILE).join("x").exists());
    }

    #[test]
    fn write_is_atomic() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _, failed) = load_with(dir.path());
        let mut s = Settings::default();
        s.ui.hex_uppercase = false;
        store.set(s);
        flushed(&store);
        let names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, [OsString::from(SETTINGS_FILE)]);

        // Écriture impossible pour tout processus, privilégié compris : un dossier non vide a
        // pris le nom du fichier.
        fs::remove_file(dir.path().join(SETTINGS_FILE)).unwrap();
        let blocker = dir.path().join(SETTINGS_FILE);
        fs::create_dir(&blocker).unwrap();
        fs::write(blocker.join("x"), "x").unwrap();
        let mut s = store.get();
        s.video.jump_gops = 4;
        let (_, messages) = store.set(s.clone());
        assert_eq!(store.get(), s, "en mémoire dès le retour");
        flushed(&store);
        assert_eq!(
            ids(&messages),
            Vec::<&str>::new(),
            "pas d'erreur d'E/S rendue"
        );
        assert_eq!(ids(&failed.lock().unwrap()), ["settings-write-failed"]);
        assert_eq!(store.get(), s);
        assert_eq!(fs::read(blocker.join("x")).unwrap(), b"x");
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
        let (store, m, failed) = load_with(dir.path());
        assert_eq!(ids(&m), ["settings-invalid"]);
        assert_eq!(
            param(&m[0], "kept_as"),
            &ParamValue::Text(SETTINGS_FILE.into())
        );

        let mut s = Settings::default();
        s.video.jump_gops = 2;
        store.set(s.clone());
        flushed(&store);
        assert_eq!(ids(&failed.lock().unwrap()), ["settings-write-failed"]);
        assert_eq!(
            fs::read(dir.path().join(SETTINGS_FILE)).unwrap(),
            raw.as_bytes()
        );
        assert_eq!(store.get(), s);

        // Une fois l'obstacle levé, le prochain `set` met l'original de côté puis écrit.
        fs::remove_dir_all(&blocker).unwrap();
        store.set(s.clone());
        flushed(&store);
        assert_eq!(fs::read(&blocker).unwrap(), raw.as_bytes());
        assert_eq!(load(dir.path()).0.get(), s);
    }

    /// Mise de côté en échec au chargement, puis fichier d'origine disparu : plus rien à mettre de
    /// côté, l'écriture suivante se fait (au lieu d'échouer en `not_found` à chaque fois).
    #[test]
    fn a_vanished_original_is_no_longer_set_aside() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(SETTINGS_FILE), "pas du toml [").unwrap();
        let blocker = dir.path().join("settings.invalid.toml");
        fs::create_dir(&blocker).unwrap();
        fs::write(blocker.join("x"), b"x").unwrap();
        let (store, m, failed) = load_with(dir.path());
        assert_eq!(ids(&m), ["settings-invalid"]);
        fs::remove_file(dir.path().join(SETTINGS_FILE)).unwrap();
        let mut s = Settings::default();
        s.video.jump_gops = 3;
        store.set(s.clone());
        flushed(&store);
        assert_eq!(ids(&failed.lock().unwrap()), Vec::<&str>::new());
        assert_eq!(load(dir.path()).0.get(), s);
        // L'obstacle n'a pas été touché.
        assert!(blocker.join("x").exists());
    }

    #[test]
    fn failure_before_rename_keeps_the_previous_file() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = load(dir.path());
        store.set(Settings::default());
        flushed(&store);
        let before = fs::read(dir.path().join(SETTINGS_FILE)).unwrap();
        // Création du temporaire impossible : tous ses noms sont pris par des écritures vivantes
        // (verrouillées). Une écriture sur place réussirait et changerait le fichier ; une
        // écriture atomique échoue, et le laisse intact.
        let counter = std::sync::atomic::AtomicU64::new(0);
        let held: Vec<fs::File> = (0..u64::from(crate::atomic::CREATE_ATTEMPTS))
            .map(|n| {
                let name = format!(".{SETTINGS_FILE}.{}.{n}.part", std::process::id());
                let f = fs::File::create(dir.path().join(name)).unwrap();
                f.lock().unwrap();
                f
            })
            .collect();
        let mut s = Settings::default();
        s.ui.hex_uppercase = false;
        let written = write_via(dir.path(), &s, &toml::Table::new(), |p| {
            AtomicFile::create_numbered(p, &counter)
        });
        assert_eq!(written, Err(IoKind::Other));
        assert_eq!(fs::read(dir.path().join(SETTINGS_FILE)).unwrap(), before);
        drop(held);
    }

    /// Garantie déterministe de `update` : la retouche se fait sous le verrou de la valeur (un
    /// `update` concurrent ne peut ni lire avant elle ni écrire entre sa lecture et son
    /// écriture), et la mise en file de l'écriture aussi.
    #[test]
    fn update_runs_under_the_value_lock() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = load(dir.path());
        let mut seen = false;
        store.update(|s| {
            assert!(
                store.current.try_lock().is_err(),
                "retouche hors du verrou de la valeur"
            );
            s.report.mute_after = 5;
            seen = true;
        });
        assert!(seen);
        assert_eq!(store.get().report.mute_after, 5);
    }

    /// Fumée sur fils réels (complète [`update_runs_under_the_value_lock`], qui est la garantie
    /// déterministe) : jamais en échec à tort ; une mise à jour hors du verrou y est vue presque
    /// toujours (20 sur 20 par mutation), pas à coup sûr.
    #[test]
    fn concurrent_updates_are_never_lost() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = load(dir.path());
        let store = std::sync::Arc::new(store);
        // Chaque fil ajoute son extension pendant que d'autres réécrivent la valeur entière : une
        // lecture suivie d'une écriture hors du verrou en perdrait.
        let workers: Vec<_> = (0..16)
            .map(|i| {
                let store = std::sync::Arc::clone(&store);
                std::thread::spawn(move || {
                    store.update(|s| {
                        s.formats
                            .extensions
                            .insert(format!("e{i}"), FormatChoice::Ts);
                    });
                    let mut s = store.get();
                    s.ui.hex_uppercase = i % 2 == 0;
                    store.update(|cur| cur.ui = s.ui);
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
        flushed(&store);
        let (again, _) = load(dir.path());
        assert_eq!(keys(&again.get()), expected, "fichier");
    }

    /// Écriture conditionnelle : refusée (rien ne change, rien n'est écrit) si la valeur a changé
    /// depuis la lecture `read`, même par une mise à jour qui n'a touché qu'une extension ;
    /// acceptée sur la valeur relue, qui garde la mise à jour.
    #[test]
    fn set_if_refuses_a_stale_read_and_keeps_the_update() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = load(dir.path());
        let read = store.get();
        // Entre la lecture et l'écriture : extension mémorisée à l'ouverture.
        store.update(|s| {
            s.formats.extensions.insert("xyz".into(), FormatChoice::Ts);
        });
        let mut stale = read.clone();
        stale.ui.hex_uppercase = false;
        assert!(store.set_if(&read, stale).is_none(), "lecture périmée");
        let now = store.get();
        assert!(now.ui.hex_uppercase, "rien n'est appliqué");
        assert_eq!(now.formats.extensions.get("xyz"), Some(&FormatChoice::Ts));
        // Relue puis refaite : acceptée, l'extension est gardée ; valeur ramenée aux bornes.
        let mut fresh = now.clone();
        fresh.ui.hex_uppercase = false;
        fresh.video.jump_gops = 9;
        let (kept, messages) = store.set_if(&now, fresh).expect("lecture à jour");
        assert!(!kept.ui.hex_uppercase);
        assert_eq!(kept.video.jump_gops, 4);
        assert_eq!(ids(&messages), ["settings-clamped"]);
        assert_eq!(kept.formats.extensions.get("xyz"), Some(&FormatChoice::Ts));
        flushed(&store);
        let (again, _) = load(dir.path());
        assert_eq!(again.get(), kept, "fichier");
    }

    /// La comparaison et l'écriture de `set_if` se font sous le verrou de la valeur : tenu, une
    /// écriture conditionnelle ne peut pas passer entre une mise à jour et sa lecture.
    #[test]
    fn set_if_compares_under_the_value_lock() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = load(dir.path());
        let store = std::sync::Arc::new(store);
        let read = store.get();
        let (tx, rx) = std::sync::mpsc::channel();
        let held = store.current.lock().unwrap();
        let writer = {
            let store = std::sync::Arc::clone(&store);
            let read = read.clone();
            std::thread::spawn(move || {
                let mut s = read.clone();
                s.report.mute_after = 3;
                tx.send(()).unwrap();
                store.set_if(&read, s).is_some()
            })
        };
        rx.recv().unwrap();
        // Valeur changée sous le verrou pendant que l'écriture attend : elle doit la voir.
        let mut cur = held;
        cur.formats
            .extensions
            .insert("abc".into(), FormatChoice::H264);
        drop(cur);
        assert!(!writer.join().unwrap(), "écriture sur une lecture périmée");
        assert_eq!(store.get().report.mute_after, read.report.mute_after);
    }

    #[test]
    fn update_starts_from_the_latest_value() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = load(dir.path());
        let mut s = store.get();
        s.report.mute_after = 9;
        store.set(s);
        let (kept, _) = store.update(|s| {
            assert_eq!(s.report.mute_after, 9);
            s.video.jump_gops = 9;
        });
        assert_eq!(kept.report.mute_after, 9);
        assert_eq!(kept.video.jump_gops, 4, "ramené aux bornes");
    }

    #[test]
    fn set_returns_before_the_write_and_the_last_value_lands() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _, failed) = load_with(dir.path());
        for gops in 1..=4 {
            let mut s = store.get();
            s.video.jump_gops = gops;
            store.set(s);
        }
        assert_eq!(store.get().video.jump_gops, 4, "en mémoire dès le retour");
        // L'arrêt écrit ce qui attend : la dernière valeur gagne.
        store.stop(Duration::from_secs(10));
        assert_eq!(load(dir.path()).0.get().video.jump_gops, 4);
        assert!(failed.lock().unwrap().is_empty());
    }

    #[test]
    fn unknown_indicator_codes_are_ignored_not_invalid() {
        let (dir, s, m) =
            load_str("[ui]\ntheme = \"light\"\n[tr101290]\nenabled = [\"1.4\", \"9.9\", 3]\n");
        assert_eq!(s.tr101290.enabled, [TrIndicatorCode::Continuity]);
        assert_eq!(s.ui.theme, Theme::Light);
        assert_eq!(ids(&m), ["settings-unknown-codes"]);
        assert_eq!(m[0].severity, Severity::Warning);
        assert_eq!(
            param(&m[0], "key"),
            &ParamValue::Text("tr101290.enabled".into())
        );
        assert_eq!(param(&m[0], "count"), &ParamValue::UInt(2));
        assert_eq!(param(&m[0], "kept"), &ParamValue::UInt(1));
        assert!(!dir.path().join(INVALID_FILE).exists());
        // Rien de connu dans une liste non vide : valeur par défaut, pas « aucun indicateur ».
        let (_d, s, m) = load_str("[tr101290]\nenabled = [\"9.9\"]\n");
        assert_eq!(s.tr101290.enabled, TrSettings::default().enabled);
        assert_eq!(ids(&m), ["settings-unknown-codes"]);
        assert_eq!(param(&m[0], "kept"), &ParamValue::UInt(0));
        // Liste vide (tout désactivé) : gardée, sans message.
        let (_d, s, m) = load_str("[tr101290]\nenabled = []\n");
        assert_eq!(s.tr101290.enabled, []);
        assert_eq!(ids(&m), Vec::<&str>::new());
    }

    /// Un échec d'écriture porte son genre (`kind`) ; le même échec, essai après essai, n'est
    /// rendu qu'une fois ; un autre genre, ou un échec après une réussite, l'est de nouveau.
    /// Obstacle sans effet des droits (un processus privilégié le voit aussi) : un dossier non
    /// vide au nom du fichier (`is_directory`).
    #[test]
    fn write_failures_carry_their_kind_and_are_not_repeated() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _, failed) = load_with(dir.path());
        let blocker = dir.path().join(SETTINGS_FILE);
        let block = || {
            fs::create_dir(&blocker).unwrap();
            fs::write(blocker.join("x"), "x").unwrap();
        };
        let unblock = || fs::remove_dir_all(&blocker).unwrap();
        block();
        let set = |gops| {
            let mut s = store.get();
            s.video.jump_gops = gops;
            store.set(s);
            flushed(&store);
        };
        for gops in [2, 3, 4] {
            set(gops);
        }
        {
            let failed = failed.lock().unwrap();
            assert_eq!(ids(&failed), ["settings-write-failed"]);
            assert_eq!(
                param(&failed[0], "kind"),
                &ParamValue::Text("is_directory".into())
            );
            assert_eq!(
                param(&failed[0], "file"),
                &ParamValue::Text(SETTINGS_FILE.into())
            );
        }
        // Obstacle levé : l'écriture réussit ; un nouvel échec est de nouveau rendu.
        unblock();
        set(1);
        assert_eq!(load(dir.path()).0.get().video.jump_gops, 1);
        fs::remove_file(&blocker).unwrap();
        block();
        set(2);
        unblock();
        assert_eq!(
            ids(&failed.lock().unwrap()),
            ["settings-write-failed", "settings-write-failed"]
        );
    }

    /// Arrêt hors délai (écriture bloquée) : le fil reste détaché, son puits est coupé ; il ne
    /// retient plus ce que le puits tient (le journal du moteur).
    #[test]
    fn stop_past_its_delay_cuts_the_sink() {
        let dir = tempfile::tempdir().unwrap();
        let failed: Failed = Arc::default();
        let f = Arc::clone(&failed);
        let release = Arc::new((Mutex::new(false), Condvar::new()));
        let held = Arc::clone(&release);
        let (store, _) = SettingsStore::load(
            dir.path(),
            Arc::new(move |m| f.lock().unwrap().extend(m)),
            Some(Arc::new(move || {
                let (open, wake) = &*held;
                let mut open = open.lock().unwrap();
                while !*open {
                    open = wake.wait(open).unwrap();
                }
            })),
        )
        .unwrap();
        store.set(Settings::default());
        assert_eq!(Arc::strong_count(&failed), 2, "puits tenu par l'écrivain");
        store.stop(Duration::from_millis(20));
        assert_eq!(Arc::strong_count(&failed), 1, "puits coupé");
        *release.0.lock().unwrap() = true;
        release.1.notify_all();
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

    /// Valeurs entières à éprouver : bornes et leurs voisines (0, 1, 4, 5, 600, 601, maximum),
    /// sinon quelconques.
    fn edge() -> impl Strategy<Value = u32> {
        prop_oneof![
            prop::sample::select(vec![0, 1, 4, 5, 600, 601, u32::MAX]),
            any::<u32>(),
        ]
    }

    /// Entier `section.key` des réglages.
    fn int_of(s: &Settings, section: &str, key: &str) -> i64 {
        let t = toml::Table::try_from(s).unwrap();
        t[section][key].as_integer().unwrap()
    }

    proptest! {
        /// `clamp` ramène chaque entier borné à sa borne la plus proche et le signale, ne touche
        /// pas une valeur dans ses bornes, et la configuration TR qui en sort est valide.
        /// Discriminante sans les garde-fous de `TrSettings::to_config` (qui ramène aussi les
        /// valeurs nulles) : sans `clamp`, une valeur hors bornes resterait dans `s`.
        #[test]
        fn clamped_tr_settings_always_validate(
            ms in proptest::array::uniform7(edge()),
            window in edge(),
            mute in edge(),
            gops in any::<u8>(),
            tei in any::<bool>(),
            net in proptest::array::uniform4(edge()),
            retries in any::<u8>(),
            pct in any::<u8>(),
        ) {
            let before = Settings {
                video: crate::api::VideoSettings { jump_gops: gops, ..Default::default() },
                report: crate::api::ReportSettings { mute_after: mute },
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
                network: Some(crate::api::NetworkSettings {
                    connect_timeout_ms: net[0],
                    read_timeout_ms: net[1],
                    retries,
                    ..Default::default()
                }),
                workspace: Some(crate::api::WorkspaceSettings { max_size_mib: net[2] }),
                ott: Some(crate::api::OttSettings {
                    align_tolerance_ms: net[3],
                    ..Default::default()
                }),
                mp4: Some(crate::api::Mp4Settings { bitrate_tolerance_pct: pct }),
                timing: Some(crate::api::TimingSettings {
                    drift_threshold_ms: window,
                    ..Default::default()
                }),
                ..Settings::default()
            };
            let mut s = before.clone();
            let moved = clamp(&mut s);
            for (section, key, lo, hi) in bounds() {
                let (was, now) = (int_of(&before, section, key), int_of(&s, section, key));
                let name = format!("{section}.{key}");
                let reported = moved.iter().any(|(k, v)| *k == name && *v == was);
                prop_assert_eq!(now, was.clamp(lo, hi), "{}", name);
                prop_assert_eq!(reported, now != was, "{} signalé", name);
            }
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
