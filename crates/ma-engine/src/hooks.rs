//! Crochets de test du moteur (pré-vol F4) : coutures que la production laisse vides
//! (`TestHooks::default()`).

use std::sync::Arc;

use ma_open::ott::DashClock;
use ma_open::{OpenOptions, Registry};
use ma_store::{CleanupReport, StoreError, StoreOptions};

use crate::api::{ApiError, DecodeModeName};

/// Fabrique du registre d'une ouverture : reçoit les options d'ouverture du moteur
/// (`Launch::OnDemand` partout, lecteur des passes de fond enveloppé par la barrière de
/// navigation) et rend le registre à utiliser.
#[doc(hidden)]
pub type RegistryFactory = Arc<dyn Fn(OpenOptions) -> Registry + Send + Sync>;

/// Retouche des `StoreOptions` d'une session, appliquée après les réglages.
#[doc(hidden)]
pub type StoreOptionsHook = Arc<dyn Fn(&mut StoreOptions) + Send + Sync>;

/// Mode de décodage imposé à la décision de lancement des analyses.
#[doc(hidden)]
pub type DecodeModeHook = Arc<dyn Fn() -> DecodeModeName + Send + Sync>;

/// Appelé sur le fil d'une tâche d'analyse quand son suivi voit les fils de l'analyse arrêtés
/// pour la première fois, avant ses dernières lectures (barrière des tests de fermeture).
#[doc(hidden)]
pub type TrackHook = Arc<dyn Fn() + Send + Sync>;

/// Test « système de fichiers réseau » des dossiers de `logs.work_dir` à la place de `statfs`
/// (`TestHooks::is_remote`) : rend le repli testable sans vrai partage réseau.
pub type RemoteHook = Arc<dyn Fn(&std::path::Path) -> bool + Send + Sync>;

/// Appelé sur un fil `ma-search` juste avant sa reconstruction de l'index de recherche (tenir
/// une reconstruction en cours) : une erreur rendue remplace la reconstruction (échec simulé).
#[doc(hidden)]
pub type RebuildHook = Arc<dyn Fn() -> Option<StoreError> + Send + Sync>;

/// Lecture de la place d'un jeu en vigueur par `syntax_frame` où passe [`OffsetReadHook`].
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OffsetRead {
    /// Lecture de l'AU qui porte le jeu (absente des AU déjà lues).
    Carrier,
    /// Lecture des jeux de paramètres de la base.
    ParamSets,
}

/// Consulté avant chaque [`OffsetRead`] : une erreur rendue remplace la lecture (échec simulé).
#[doc(hidden)]
pub type OffsetReadHook = Arc<dyn Fn(OffsetRead) -> Option<ApiError> + Send + Sync>;

/// Appelé sur le fil `ma-settings` juste avant chaque écriture du fichier de réglages (tenir une
/// écriture en cours).
#[doc(hidden)]
pub type SettingsWriteHook = Arc<dyn Fn() + Send + Sync>;

/// Point du parcours d'un export où passe le crochet [`ExportHook`].
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportPoint {
    /// Contenu d'une vue : consultation de l'annulation pendant la lecture de l'arbre syntaxique
    /// ou des données d'image (parcours de POC compris), avant le jeton.
    Reading,
    /// Total relevé (rapport) ou données de la vue lues (contenu d'une vue), avant la
    /// consultation de l'annulation qui le suit et la création du fichier.
    Counted,
    /// Une page (rapport) ou un bloc de lignes (contenu d'une vue) écrit et sa progression
    /// rendue, avant l'annulation consultée à la page suivante.
    PageWritten,
}

/// Appelé sur le fil d'une tâche d'export à chaque [`ExportPoint`] (tenir un export en cours,
/// annulation déterministe).
#[doc(hidden)]
pub type ExportHook = Arc<dyn Fn(ExportPoint) + Send + Sync>;

/// Crochets de test (pré-vol F4) ; `TestHooks::default()` en production.
#[doc(hidden)]
#[derive(Default)]
pub struct TestHooks {
    /// Registre à la place de `Registry::mvp_opts` (lecteur factice sur `FakeSource`). Une
    /// fabrique et non un registre tout fait : les lecteurs qu'elle construit reçoivent quand même
    /// les `OpenOptions` du moteur (`Launch::OnDemand`, `background_reader`), créées au démarrage.
    pub registry: Option<RegistryFactory>,
    /// Retouche des `StoreOptions` de chaque session (`commit_delay`…), appliquée après les
    /// réglages.
    pub store_options: Option<StoreOptionsHook>,
    /// Rapport de nettoyage d'un espace injecté par `EngineOptions::workspace` (sinon perdu).
    pub cleanup: Option<CleanupReport>,
    /// Mode lu par la décision de lancement à la place de celui du `FrameService` (un vrai TS ne
    /// se décode pas par la fabrique factice). Relu toutes les [`crate::LAUNCH_POLL`] après la
    /// fin de l'indexation, tant qu'il rend `Unknown`.
    pub decode_mode: Option<DecodeModeHook>,
    /// Voir [`TrackHook`].
    pub tracking_stopped: Option<TrackHook>,
    /// L'analyse de timing, qui ne lit pas le fichier, attend quand même son tour parmi les passes de
    /// fichier : numéros d'analyse et de message dans le même ordre à chaque fois (enregistreur du mock).
    pub serial_analyses: bool,
    /// Appelé par l'analyse de timing chaque fois qu'elle consulte l'annulation : un crochet qui attend la
    /// tient en cours.
    pub timing_step: Option<TrackHook>,
    /// De même pour la passe des buffers ; son travail avance quand même, seule sa fin attend.
    pub buffers_step: Option<TrackHook>,
    /// Voir [`RebuildHook`].
    pub search_rebuild: Option<RebuildHook>,
    /// Voir [`OffsetReadHook`].
    pub offset_read: Option<OffsetReadHook>,
    /// Voir [`SettingsWriteHook`].
    pub settings_write: Option<SettingsWriteHook>,
    /// Voir [`ExportHook`].
    pub export_point: Option<ExportHook>,
    /// Dossier de repli des espaces ouverts par `logs.work_dir` (`Workspace::open_with_fs`) à la
    /// place de `/var/tmp/media-analyzer-<uid>/work` : les tests ne touchent jamais au vrai.
    pub fallback_dir: Option<std::path::PathBuf>,
    /// Horloge des directs DASH (fenêtre à l'ouverture du MPD, contrôle) à la place de celle de la
    /// machine.
    pub dash_clock: Option<Arc<dyn DashClock>>,
    /// Voir [`RemoteHook`] (avec `fallback_dir` seulement).
    pub is_remote: Option<RemoteHook>,
    /// Banc seulement (feature `bench`) : capacité du cache du navigateur à la place de celle de
    /// D14 (`48 + 8 × (jump_gops − 1)`), pour mesurer un candidat sans changer le défaut
    /// (`session_bench --nav-cache-frames`, Tâche 21).
    #[cfg(feature = "bench")]
    pub nav_cache_frames: Option<usize>,
    /// Banc seulement (feature `bench`) : fenêtre libre d'un lecteur de fond après une attente à
    /// la barrière de navigation (octets, durée) à la place de `FREE_BYTES` et `FREE_TIME`
    /// (`session_bench --gate-free`, réglage du plancher de D5, Tâche 21).
    #[cfg(feature = "bench")]
    pub gate_free: Option<(u64, std::time::Duration)>,
    /// Banc seulement (feature `bench`) : contrôles déclaré/mesuré MP4 coupés
    /// (`DeclaredOptions::enabled = false`) pour mesurer leur surcoût sur l'indexation
    /// (`session_bench --no-declared`, Tâche 10 de M8c).
    #[cfg(feature = "bench")]
    pub no_declared: bool,
}

impl std::fmt::Debug for TestHooks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut d = f.debug_struct("TestHooks");
        d.field("registry", &self.registry.as_ref().map(|_| ".."))
            .field("store_options", &self.store_options.as_ref().map(|_| ".."))
            .field("cleanup", &self.cleanup)
            .field("decode_mode", &self.decode_mode.as_ref().map(|_| ".."))
            .field(
                "tracking_stopped",
                &self.tracking_stopped.as_ref().map(|_| ".."),
            )
            .field("serial_analyses", &self.serial_analyses)
            .field("timing_step", &self.timing_step.as_ref().map(|_| ".."))
            .field("buffers_step", &self.buffers_step.as_ref().map(|_| ".."))
            .field(
                "search_rebuild",
                &self.search_rebuild.as_ref().map(|_| ".."),
            )
            .field("dash_clock", &self.dash_clock.as_ref().map(|_| ".."))
            .field("offset_read", &self.offset_read.as_ref().map(|_| ".."))
            .field(
                "settings_write",
                &self.settings_write.as_ref().map(|_| ".."),
            )
            .field("export_point", &self.export_point.as_ref().map(|_| ".."))
            .field("fallback_dir", &self.fallback_dir)
            .field("is_remote", &self.is_remote.as_ref().map(|_| ".."));
        #[cfg(feature = "bench")]
        d.field("nav_cache_frames", &self.nav_cache_frames)
            .field("gate_free", &self.gate_free)
            .field("no_declared", &self.no_declared);
        d.finish()
    }
}
