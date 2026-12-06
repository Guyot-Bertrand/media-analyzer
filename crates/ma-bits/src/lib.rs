//! Lecteur de bits instrumenté.
//!
//! Deux modes de lecture partagent le même code de syntaxe : `Fast` (aucune
//! trace, coût quasi nul, utilisé par l'indexation) et `TreeRecorder` (arbre
//! syntaxique aplati avec offsets et longueurs en bits). Les règles violées sont relevées par
//! champ (`Faults`) dans les deux modes ; `UnitTree` relie l'arbre aux octets du flux.

pub mod labels;
mod rbsp;
mod reader;
pub mod rules;
pub mod sei;
mod syntax;
mod tree;
pub mod userdata;
#[cfg(feature = "writer")]
mod writer;

pub use labels::{sat8, sat16, sat32};
pub use rbsp::{Rbsp, rbsp, rbsp_into};
pub use reader::{BitError, BitReader};
pub use syntax::{
    CAPPED_LEAF, Fast, Fault, Faults, Idx, MAX_FAULTS, MAX_UNIT_NODES, Recorder, Rule, Syntax,
    SyntaxNode, TreeRecorder, Value,
};
pub use tree::{End, UnitTree};
pub use userdata::UserData;
#[cfg(feature = "writer")]
pub use writer::{BitWriter, escape};
