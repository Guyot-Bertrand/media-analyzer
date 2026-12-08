//! Crochets de test du moteur (pré-vol F4) : coutures que la production laisse vides
//! (`TestHooks::default()`).

use std::sync::Arc;

use ma_open::{OpenOptions, Registry};
use ma_store::{CleanupReport, StoreOptions};

/// Fabrique du registre d'une ouverture : reçoit les options d'ouverture du moteur
/// (`Launch::OnDemand` partout, lecteur des passes de fond enveloppé par la barrière de
/// navigation) et rend le registre à utiliser.
pub type RegistryFactory = Arc<dyn Fn(OpenOptions) -> Registry + Send + Sync>;

/// Retouche des `StoreOptions` d'une session, appliquée après les réglages.
pub type StoreOptionsHook = Arc<dyn Fn(&mut StoreOptions) + Send + Sync>;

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
    // La Tâche 16 ajoute `decode_mode`.
}

impl std::fmt::Debug for TestHooks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TestHooks")
            .field("registry", &self.registry.as_ref().map(|_| ".."))
            .field("store_options", &self.store_options.as_ref().map(|_| ".."))
            .field("cleanup", &self.cleanup)
            .finish()
    }
}
