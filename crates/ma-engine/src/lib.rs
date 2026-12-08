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
//!   `QUERY_BUDGET` (D3), barrière de navigation en décodage logiciel (D5) ;
//! - `session`, `lifecycle`, `convert` : session, journal du cycle de vie, conversions des types
//!   internes vers le contrat ;
//! - `structure` : arbre de structure du fichier et état agrégé de ses nœuds (STRUCT.TREE.07) ;
//! - [`messages`] : identifiants Fluent du moteur (le moteur n'émet aucun texte).

pub mod api;
mod convert;
mod engine;
pub mod events;
mod gate;
mod hooks;
pub mod lifecycle;
pub mod messages;
mod query;
mod sched;
mod session;
pub mod settings;
mod structure;

pub use engine::{Engine, EngineOptions, KNOWN_EXTENSIONS, OPEN_SLICE, RETIRE_WAIT, StartError};
pub use hooks::{RegistryFactory, StoreOptionsHook, TestHooks};
