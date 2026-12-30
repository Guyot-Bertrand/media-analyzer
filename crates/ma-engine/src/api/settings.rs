//! Réglages de l'application (SET.PERSIST.01, SET.VIDEO.01) : types du contrat, lus et écrits
//! dans `settings.toml` ([`crate::settings`]) et échangés en JSON avec l'interface.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};

use ma_core::Indicator;
use ma_tr101290::TrConfig;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{ExportFormat, TrIndicatorCode};

/// Version du schéma du fichier de réglages.
pub const SETTINGS_VERSION: u32 = 1;

/// Bornes de `video.jump_gops` (décision D14).
pub(crate) const JUMP_GOPS: std::ops::RangeInclusive<u32> = 1..=4;
/// Bornes de `tr101290.mean_rate_window_s` (`MAX_MEAN_RATE_WINDOW` : 600 s).
pub(crate) const MEAN_RATE_WINDOW_S: std::ops::RangeInclusive<u32> = 1..=600;
/// Bornes de `network.connect_timeout_ms`.
pub(crate) const CONNECT_TIMEOUT_MS: std::ops::RangeInclusive<u32> = 100..=60_000;
/// Bornes de `network.read_timeout_ms`.
pub(crate) const READ_TIMEOUT_MS: std::ops::RangeInclusive<u32> = 500..=120_000;
/// Bornes de `network.retries`.
pub(crate) const RETRIES: std::ops::RangeInclusive<u32> = 0..=5;
/// Bornes de `workspace.max_size_mib` (1 Gio à 1 Tio).
pub(crate) const MAX_SIZE_MIB: std::ops::RangeInclusive<u32> = 1024..=1_048_576;
/// Bornes de `ott.align_tolerance_ms` (0 : automatique).
pub(crate) const ALIGN_TOLERANCE_MS: std::ops::RangeInclusive<u32> = 0..=1000;
/// Bornes de `mp4.bitrate_tolerance_pct` (M8c, MP4.DECL.05).
pub(crate) const BITRATE_TOLERANCE_PCT: std::ops::RangeInclusive<u32> = 1..=100;
/// Défaut de `mp4.bitrate_tolerance_pct`.
pub(crate) const DEFAULT_BITRATE_TOLERANCE_PCT: u8 = 10;
/// Bornes de `timing.drift_threshold_ms` ; 0 : règles de seuil coupées.
pub(crate) const DRIFT_THRESHOLD_MS: std::ops::RangeInclusive<u32> = 0..=1000;
pub(crate) const DEFAULT_DRIFT_THRESHOLD_MS: u32 = 40;
/// Défaut de `network.connect_timeout_ms`.
pub(crate) const DEFAULT_CONNECT_TIMEOUT_MS: u32 = 3000;
/// Défaut de `network.read_timeout_ms`.
pub(crate) const DEFAULT_READ_TIMEOUT_MS: u32 = 10_000;
/// Défaut de `network.retries`.
pub(crate) const DEFAULT_RETRIES: u8 = 2;
/// Défaut de `workspace.max_size_mib` (20 Gio).
pub(crate) const DEFAULT_MAX_SIZE_MIB: u32 = 20_480;

/// Langue de l'interface.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    /// Celle du système : la première non vide de `LC_ALL`, `LC_MESSAGES`, `LANG` ; anglais pour
    /// une langue `en…` et pour la locale `C` / `POSIX` ; français pour toute autre langue et,
    /// défaut voulu du produit, sans aucune de ces variables ou pour une valeur non Unicode.
    #[default]
    System,
    Fr,
    En,
}

impl Language {
    /// Langue des rendus Fluent du moteur : `System` ⇒ la langue des messages du système
    /// (la première non vide de `LC_ALL`, `LC_MESSAGES`, `LANG`, comme POSIX ; préfixe `en`, ou
    /// locale `C` / `POSIX` ⇒ `En`), à défaut `Fr`. Une valeur non Unicode arrête la recherche,
    /// comme POSIX (les variables suivantes ne sont pas lues). Sans variable, ou sur une valeur
    /// non Unicode, `Fr` : défaut du produit, voulu (application d'abord française), et non la
    /// locale POSIX que la norme supposerait.
    pub(crate) fn locale(self) -> super::Locale {
        match self {
            Language::Fr => super::Locale::Fr,
            Language::En => super::Locale::En,
            Language::System => {
                let var = std::env::var_os;
                system_locale(
                    messages_locale(var("LC_ALL"), var("LC_MESSAGES"), var("LANG")).as_deref(),
                )
            }
        }
    }
}

/// Variable qui fixe la langue des messages (POSIX) : la première non vide de `LC_ALL`,
/// `LC_MESSAGES`, `LANG`, telle quelle (Unicode ou non).
fn messages_locale(
    lc_all: Option<OsString>,
    lc_messages: Option<OsString>,
    lang: Option<OsString>,
) -> Option<OsString> {
    [lc_all, lc_messages, lang]
        .into_iter()
        .flatten()
        .find(|v| !v.is_empty())
}

/// Langue du système d'après sa valeur : `en_US.UTF-8`, `C`, `C.UTF-8`, `POSIX` ⇒ `En` ; `Fr`
/// à défaut, et pour une valeur non Unicode.
fn system_locale(lang: Option<&OsStr>) -> super::Locale {
    let Some(l) = lang.and_then(OsStr::to_str) else {
        return super::Locale::Fr;
    };
    let posix = l == "C" || l == "POSIX" || l.starts_with("C.") || l.starts_with("C@");
    if posix || l.get(..2).is_some_and(|p| p.eq_ignore_ascii_case("en")) {
        super::Locale::En
    } else {
        super::Locale::Fr
    }
}

/// Thème de l'interface.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    Dark,
    Light,
}

/// Décodage matériel des images.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum HwDecode {
    /// Matériel si disponible, logiciel sinon.
    #[default]
    Auto,
    /// Toujours logiciel.
    Off,
}

/// Quand lancer les analyses à la fin de l'indexation (décision prise une fois par session, à la
/// fin de l'indexation, voir `Event::AnalysisAvailable`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum LaunchPolicy {
    /// Selon le mode de décodage seul (option C) : lancées en décodage matériel ; laissées à la
    /// demande en décodage logiciel, sans décodeur, sans piste vidéo ou avec `hw_decode = off`
    /// (les analyses ralentiraient la navigation). La décision attend le mode de décodage s'il
    /// n'est pas encore connu. Le contrôle vidéo ne l'attend pas et se lance dans tous les cas. Aucune
    /// ne part seule sur un MP4 ou un fMP4 distant, ni sur un TS en HTTP simple (voir
    /// `AnalysisWait::RemoteMedia`).
    #[default]
    Auto,
    /// Jamais lancées seules : `Event::AnalysisAvailable`, puis `Engine::start_analysis`.
    OnDemand,
    /// Toujours lancées, sans attendre le mode de décodage ; sauf sur un MP4 ou un fMP4 distant et sur
    /// un TS en HTTP simple, où elles attendent une demande.
    Always,
}

/// Format imposé à une extension (distinct de `ma_open::ForcedFormat`, type interne).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum FormatChoice {
    Ts,
    H264,
    Hevc,
    Mpeg2,
}

/// Réglages de l'interface.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct UiSettings {
    pub language: Language,
    pub theme: Theme,
    /// Hexadécimal en majuscules.
    pub hex_uppercase: bool,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            language: Language::System,
            theme: Theme::Dark,
            hex_uppercase: true,
        }
    }
}

/// Réglages de la vidéo (SET.VIDEO.01).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct VideoSettings {
    pub hw_decode: HwDecode,
    /// Nombre de GOP décodés lors d'un saut, de 1 à 4 (décision D14).
    pub jump_gops: u8,
}

impl Default for VideoSettings {
    fn default() -> Self {
        Self {
            hw_decode: HwDecode::Auto,
            jump_gops: 1,
        }
    }
}

/// Réglages du lancement des analyses.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct AnalysisSettings {
    pub launch: LaunchPolicy,
}

/// Réglages du rapport de messages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct ReportSettings {
    /// Nombre de messages par code au-delà duquel les suivants sont mis en sourdine ; 0 : pas de
    /// sourdine. Appliqué aussitôt, y compris à la session ouverte.
    pub mute_after: u32,
}

impl Default for ReportSettings {
    fn default() -> Self {
        Self { mute_after: 1_000 }
    }
}

/// Réglages de l'analyse TR 101 290.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct TrSettings {
    /// Indicateurs actifs. Dans `settings.toml`, un code inconnu (fichier d'une autre version)
    /// est ignoré à la lecture, il n'invalide pas les réglages (`settings-unknown-codes`) ; une
    /// liste non vide sans aucun code connu donne la valeur par défaut.
    pub enabled: Vec<TrIndicatorCode>,
    pub pat_interval_ms: u32,
    pub pmt_interval_ms: u32,
    pub pid_missing_ms: u32,
    pub pid_missing_all_streams: bool,
    pub pcr_interval_ms: u32,
    pub pcr_discontinuity_ms: u32,
    pub pcr_accuracy_ns: u32,
    pub pts_interval_ms: u32,
    pub ignore_tei: bool,
    /// Fenêtre du débit moyen, de 1 à 600 s.
    pub mean_rate_window_s: u32,
}

fn millis(d: std::time::Duration) -> u32 {
    u32::try_from(d.as_millis()).unwrap_or(u32::MAX)
}

impl Default for TrSettings {
    /// Valeurs de `TrConfig::default()`.
    fn default() -> Self {
        let c = TrConfig::default();
        Self {
            enabled: Indicator::ALL
                .iter()
                .filter(|&&i| c.is_enabled(i))
                .map(|&i| TrIndicatorCode::of(i))
                .collect(),
            pat_interval_ms: millis(c.pat_interval),
            pmt_interval_ms: millis(c.pmt_interval),
            pid_missing_ms: millis(c.pid_missing),
            pid_missing_all_streams: c.pid_missing_all_streams,
            pcr_interval_ms: millis(c.pcr_interval),
            pcr_discontinuity_ms: millis(c.pcr_discontinuity),
            pcr_accuracy_ns: c.pcr_accuracy_ns,
            pts_interval_ms: millis(c.pts_interval),
            ignore_tei: c.tei == ma_tr101290::TeiPolicy::Ignore,
            mean_rate_window_s: u32::try_from(c.mean_rate_window.as_secs()).unwrap_or(u32::MAX),
        }
    }
}

impl TrSettings {
    /// Réglages de l'analyseur. Une valeur hors bornes est
    /// ramenée à la borne (un `TrConfig` produit est toujours valide).
    #[must_use]
    pub(crate) fn to_config(&self) -> TrConfig {
        use std::time::Duration;
        let ms = |v: u32| Duration::from_millis(u64::from(v.max(1)));
        let mut c = TrConfig::all_disabled();
        for i in Indicator::ALL {
            c = c.with(i, self.enabled.contains(&TrIndicatorCode::of(i)));
        }
        c.pat_interval = ms(self.pat_interval_ms);
        c.pmt_interval = ms(self.pmt_interval_ms);
        c.pid_missing = ms(self.pid_missing_ms);
        c.pid_missing_all_streams = self.pid_missing_all_streams;
        c.pcr_interval = ms(self.pcr_interval_ms);
        c.pcr_discontinuity = ms(self.pcr_discontinuity_ms);
        c.pcr_accuracy_ns = self.pcr_accuracy_ns.max(1);
        c.pts_interval = ms(self.pts_interval_ms);
        c.tei = if self.ignore_tei {
            ma_tr101290::TeiPolicy::Ignore
        } else {
            ma_tr101290::TeiPolicy::Analyze
        };
        c.mean_rate_window = Duration::from_secs(u64::from(
            self.mean_rate_window_s
                .clamp(*MEAN_RATE_WINDOW_S.start(), *MEAN_RATE_WINDOW_S.end()),
        ));
        c
    }
}

/// Formats imposés par extension.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct FormatSettings {
    /// Extension en minuscules, sans point → format.
    pub extensions: BTreeMap<String, FormatChoice>,
}

/// Réglages des journaux (SET.LOG.01).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct LogSettings {
    /// Dossier de travail (bases des fichiers ouverts) ; `None` (ou vide) : dossier par défaut
    /// (`MA_WORK_DIR`, sinon `$XDG_CACHE_HOME/media-analyzer/work`…). Pris en compte à la
    /// **prochaine** ouverture : la base du fichier ouvert reste où elle est ; l'ancien dossier
    /// ne reçoit plus rien. Dossier inutilisable : cette ouverture échoue
    /// (`ApiError::Workspace`).
    pub work_dir: Option<String>,
    /// Format proposé par défaut à l'export du rapport.
    pub export_format: ExportFormat,
}

/// Réglages du réseau (NET.HTTP.04, NET.TLS.01, NET.TLS.02) : valent pour l'ouverture suivante
/// (le client HTTP est reconstruit à chaque ouverture).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct NetworkSettings {
    /// Délai de connexion, TLS compris (ms), de 100 à 60 000.
    pub connect_timeout_ms: u32,
    /// Délai de chaque lecture (ms), de 500 à 120 000.
    pub read_timeout_ms: u32,
    /// Reprises après une erreur réseau ou un 5xx, de 0 à 5.
    pub retries: u8,
    /// Fichier PEM d'autorités ou de certificat de serveur, ajoutés à ceux du système.
    #[ts(optional = nullable)]
    pub ca_file: Option<String>,
    /// Ignorer les erreurs de certificat (désactivé par défaut) : chaque hôte ouvert malgré une
    /// erreur laisse `Event::TlsInsecure` et un avertissement `net-tls-insecure` au rapport.
    pub insecure_tls: bool,
}

impl Default for NetworkSettings {
    fn default() -> Self {
        Self {
            connect_timeout_ms: DEFAULT_CONNECT_TIMEOUT_MS,
            read_timeout_ms: DEFAULT_READ_TIMEOUT_MS,
            retries: DEFAULT_RETRIES,
            ca_file: None,
            insecure_tls: false,
        }
    }
}

/// Réglages de l'espace de travail (WORK.MAX.01).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct WorkspaceSettings {
    /// Taille maximale des bases et du cache des segments de l'instance (Mio), de 1 024 à
    /// 1 048 576 ; appliquée aussitôt.
    pub max_size_mib: u32,
}

impl Default for WorkspaceSettings {
    fn default() -> Self {
        Self {
            max_size_mib: DEFAULT_MAX_SIZE_MIB,
        }
    }
}

/// Réglages des sources OTT.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct OttSettings {
    /// Reconstituer les segments non listés d'une playlist en direct (HLS.RECON.04).
    pub reconstruct: bool,
    /// Tolérance de l'alignement des segments entre variantes (ms) ; 0 : automatique
    /// (demi-durée d'image). Ne touche pas l'alignement des pistes d'un programme sur une image.
    pub align_tolerance_ms: u32,
}

impl Default for OttSettings {
    fn default() -> Self {
        Self {
            reconstruct: true,
            align_tolerance_ms: 0,
        }
    }
}

/// Réglages des contrôles MP4 (M8c).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct Mp4Settings {
    /// Tolérance des débits déclarés (`btrt`, `esds`) contre les débits mesurés, en % ; 1 à 100 ;
    /// lue à l'ouverture d'un fichier (un fichier déjà ouvert garde celle de son ouverture).
    pub bitrate_tolerance_pct: u8,
}

impl Default for Mp4Settings {
    fn default() -> Self {
        Self {
            bitrate_tolerance_pct: DEFAULT_BITRATE_TOLERANCE_PCT,
        }
    }
}

/// Contrôles de conformité vidéo (M8e) : quand ils tournent, et lesquels. Un changement vaut pour le
/// contrôle suivant ; la fiche d'une vidéo dit celui qui a tourné.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
#[allow(clippy::struct_excessive_bools)] // réglages indépendants
pub struct ConformanceSettings {
    /// Contrôler dès l'ouverture, sans attendre le mode de décodage (sauf `analysis.launch` =
    /// `on_demand`, ou un média à télécharger). Faux : à la demande ; la syntaxe seule suit alors
    /// `analysis.launch`.
    pub auto: bool,
    /// Ordre et présence des unités.
    pub order: bool,
    /// Outils et drapeaux du profil déclaré.
    pub profile: bool,
    /// Limites du niveau déclaré.
    pub level: bool,
    /// Ordre de sortie des images.
    pub output: bool,
    /// Transport en TS (H.222.0) ; sans effet ailleurs.
    pub systems: bool,
    /// Règles de diffusion DVB (ETSI TS 101 154) ; en TS seulement, désactivées par défaut.
    pub dvb: bool,
    /// Cohérence HDR.
    pub hdr: bool,
}

impl Default for ConformanceSettings {
    fn default() -> Self {
        Self {
            auto: true,
            order: true,
            profile: true,
            level: true,
            output: true,
            systems: true,
            dvb: false,
            hdr: true,
        }
    }
}

/// Quand part la passe des buffers, qui relit le fichier (M8f).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum BuffersLaunch {
    /// À la première ouverture de l'onglet Timing.
    #[default]
    OnOpen,
    /// Avec les analyses automatiques, après l'indexation (`analysis.launch`).
    AfterIndex,
}

/// Réglages de l'analyse de timing (M8f). Un changement du seuil ou d'une sous-famille refait aussitôt
/// l'analyse de timing, sans relire le fichier. La passe des buffers, qui le relirait, ne se refait que sur
/// demande : `TimingView::buffers_rules` dit d'ici là selon quelles règles elle a jugé.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct TimingSettings {
    /// Seuil de la marge avant décodage et des écarts, en ms, de 0 à 1 000 ; 0 : leurs règles sont coupées.
    pub drift_threshold_ms: u32,
    pub buffers: BuffersLaunch,
    /// Règles « timing » : horodatages, marge, écarts. Coupées, ni message ni voyant ; les courbes restent.
    pub timing: bool,
    /// Règles « buffer ».
    pub buffer: bool,
}

impl Default for TimingSettings {
    fn default() -> Self {
        Self {
            drift_threshold_ms: DEFAULT_DRIFT_THRESHOLD_MS,
            buffers: BuffersLaunch::default(),
            timing: true,
            buffer: true,
        }
    }
}

/// Tous les réglages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct Settings {
    pub version: u32,
    pub ui: UiSettings,
    pub video: VideoSettings,
    pub analysis: AnalysisSettings,
    pub report: ReportSettings,
    pub tr101290: TrSettings,
    pub formats: FormatSettings,
    /// Réglages des journaux ; `None` : valeurs par défaut (section `[logs]` absente du fichier).
    #[serde(default)]
    #[ts(optional = nullable)]
    pub logs: Option<LogSettings>,
    /// Ajout v1 (M8a) : réseau ; `None` : valeurs par défaut.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub network: Option<NetworkSettings>,
    /// Ajout v1 (M8a) : espace de travail ; `None` : valeurs par défaut.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub workspace: Option<WorkspaceSettings>,
    /// Ajout v1 (M8a) : sources OTT ; `None` : valeurs par défaut.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub ott: Option<OttSettings>,
    /// Ajout v1 (M8c) : contrôles MP4 ; `None` : valeurs par défaut.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub mp4: Option<Mp4Settings>,
    /// Ajout v1 (M8e) : contrôles de conformité vidéo ; `None` : valeurs par défaut.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub conformance: Option<ConformanceSettings>,
    /// Ajout v1 (M8f) : analyse de timing ; `None` : valeurs par défaut.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub timing: Option<TimingSettings>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: SETTINGS_VERSION,
            ui: UiSettings::default(),
            video: VideoSettings::default(),
            analysis: AnalysisSettings::default(),
            report: ReportSettings::default(),
            tr101290: TrSettings::default(),
            formats: FormatSettings::default(),
            logs: None,
            network: None,
            workspace: None,
            ott: None,
            mp4: None,
            conformance: None,
            timing: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::ffi::OsStringExt as _;

    use super::*;
    use crate::api::Locale;

    #[test]
    fn system_language_follows_lang() {
        let os = |v: &str| Some(OsString::from(v));
        let of = |v: &str| system_locale(os(v).as_deref());
        assert_eq!(of("en_US.UTF-8"), Locale::En);
        assert_eq!(of("EN"), Locale::En);
        assert_eq!(of("fr_FR.UTF-8"), Locale::Fr);
        assert_eq!(of("e"), Locale::Fr);
        assert_eq!(system_locale(None), Locale::Fr);
        // Langue C ou POSIX (messages non traduits, en anglais) : anglais.
        for c in ["C", "POSIX", "C.UTF-8", "C.utf8"] {
            assert_eq!(of(c), Locale::En, "{c}");
        }
        assert_eq!(of("Ca_ES"), Locale::Fr);
        // Valeur non Unicode : la recherche s'arrête à elle (POSIX), valeur par défaut, même si
        // une variable suivante dit « en ».
        let bad = Some(OsString::from_vec(b"en_\xFF".to_vec()));
        let first = messages_locale(bad, None, os("en_US"));
        assert_eq!(system_locale(first.as_deref()), Locale::Fr);
        let s = |v: &str| Some(OsString::from(v));
        let pick = |a, m, l| messages_locale(a, m, l);
        assert_eq!(
            pick(s("en_GB"), s("fr_FR"), s("fr_FR")),
            s("en_GB"),
            "LC_ALL d'abord"
        );
        assert_eq!(
            pick(s(""), s("en_US"), s("fr_FR")),
            s("en_US"),
            "puis LC_MESSAGES"
        );
        assert_eq!(pick(None, s(""), s("en_US")), s("en_US"), "puis LANG");
        assert_eq!(pick(None, None, None), None);
        assert_eq!(Language::En.locale(), Locale::En);
        assert_eq!(Language::Fr.locale(), Locale::Fr);
    }
}
