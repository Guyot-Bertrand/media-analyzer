//! Moteur applicatif : façade unique au-dessus des crates d'analyse, que l'interface (M6) pilote
//! sans jamais attendre sans borne.
//!
//! - [`api`] : contrat sérialisé (types `serde` distincts des types internes), dont le TypeScript
//!   `contract/engine-api.ts` est tiré par [`api::ts`] ;
//! - [`events`] : canal d'événements unique et borné, progressions fusionnées (D6) ;
//! - [`settings`] : réglages persistés en TOML (SET.PERSIST.01) ;
//! - [`messages`] : identifiants Fluent du moteur (le moteur n'émet aucun texte).

pub mod api;
pub mod events;
pub mod messages;
pub mod settings;
