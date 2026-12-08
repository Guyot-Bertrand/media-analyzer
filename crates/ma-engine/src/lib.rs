//! Moteur applicatif : façade unique au-dessus des crates d'analyse, que l'interface (M6) pilote
//! sans jamais attendre sans borne.
//!
//! - [`api`] : contrat sérialisé (types `serde` distincts des types internes), dont le TypeScript
//!   `contract/engine-api.ts` est tiré par [`api::ts`] ;
//! - [`events`] : canal d'événements unique et borné, progressions fusionnées (D6) ;
//! - [`settings`] : réglages persistés en TOML (SET.PERSIST.01) ;
//! - `sched`, `query`, `gate` : ordonnanceur à fils dédiés (D4), requêtes bornées à
//!   `QUERY_BUDGET` (D3), barrière de navigation en décodage logiciel (D5) ;
//! - [`messages`] : identifiants Fluent du moteur (le moteur n'émet aucun texte).

pub mod api;
pub mod events;
mod gate;
pub mod messages;
mod query;
mod sched;
pub mod settings;
