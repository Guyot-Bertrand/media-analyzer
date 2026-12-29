//! Moteur applicatif : façade unique au-dessus des crates d'analyse, que l'interface (M6) pilote
//! sans jamais attendre sans borne.
//!
//! - [`Engine`] : session du fichier courant (identifiée, jamais réutilisée), ouverture et
//!   fermeture qui ne bloquent pas, journal du cycle de vie, réglages ;
//! - [`api`] : contrat sérialisé (types `serde` distincts des types internes), dont le TypeScript
//!   `contract/engine-api.ts` est tiré par [`api::ts`] ;
//! - [`events`] : canal d'événements unique et borné, progressions fusionnées (D6) ;
//! - [`settings`] : réglages persistés en TOML (SET.PERSIST.01) ;
//! - `sched`, `query`, `gate` : ordonnanceur à fils dédiés (D4), requêtes bornées à
//!   `QUERY_BUDGET` (D3), barrière de navigation (D5) ;
//! - `session`, `lifecycle`, `convert` : session, journal du cycle de vie, conversions des types
//!   internes vers le contrat ;
//! - `structure` : arbre de structure du fichier et état agrégé de ses nœuds (STRUCT.TREE.07) ;
//! - `image` : image décodée par ticket et vignettes, mode de décodage et replis notifiés,
//!   réglages vidéo appliqués à chaud (SET.VIDEO.01) ;
//! - `frames` : fenêtre d'images des vignettes, cibles des boutons de navigation, modes
//!   toutes / RAP / I, « aller à l'image N » (NAV.BTN.01, NAV.MODE.01) ;
//! - `syntax` : syntaxe d'une image (arbres des jeux en vigueur et des unités), données
//!   Séquence et Image, statistiques, grilles, alignement des autres pistes ;
//! - `launch`, `transport` : lancement des analyses (option C : automatique en décodage
//!   matériel, à la demande en logiciel), tâches qui les suivent, TR 101 290 et débits de
//!   l'analyse reflétée, résultats partiels ;
//! - `report` : pages du rapport (par rang ou par curseur), compteurs et groupes des analyses
//!   courantes, image d'un message, recherche dans la langue des réglages ;
//! - `export` : export du rapport filtré en CSV machine ou en texte lisible (tâche de fond
//!   annulable, mémoire bornée, aucun fichier partiel laissé) ;
//! - `fluent` : rendu Fluent côté moteur (recherche, exports) ;
//! - [`messages`] : identifiants Fluent du moteur (le moteur n'émet aucun texte).

pub mod api;
mod atomic;
mod bmff;
mod buffers;
mod convert;
mod download;
mod engine;
pub mod events;
mod export;
mod fluent;
mod frames;
mod gate;
mod hooks;
mod image;
mod launch;
pub mod lifecycle;
mod manifest_state;
pub mod messages;
mod ott;
mod ott_dash;
mod query;
mod report;
mod sched;
mod search;
mod session;
pub mod settings;
mod sheet;
mod structure;
mod syntax;
mod timing;
mod transport;

pub use api::MAX_COMPUTED_PAGE;
pub use engine::{
    Engine, EngineOptions, FRAMES_STOP, KNOWN_EXTENSIONS, OPEN_SLICE, RETIRE_WAIT, StartError,
    Versions,
};
#[doc(hidden)]
pub use frames::last_nav_scan;
pub use frames::{MAX_NAV_SCAN, MAX_WINDOW};
#[doc(hidden)]
pub use hooks::{
    DecodeModeHook, ExportHook, ExportPoint, OffsetRead, OffsetReadHook, RebuildHook,
    RegistryFactory, SettingsWriteHook, StoreOptionsHook, TestHooks, TrackHook,
};
pub use image::{MAX_THUMBNAILS, OUTCOMES_KEEP, THUMB_KEEP, VIEW_KEEP};
pub use launch::LAUNCH_POLL;
pub use query::QUERY_BUDGET;
pub use syntax::{AU_CACHE_BYTES, AU_CACHE_ENTRIES, MAX_SYNTAX_BYTES};
pub use transport::{CANCEL_SLICE, STOP_BUDGET, TRACK_SLICE};
