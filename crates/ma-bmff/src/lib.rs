//! Lecture ISO BMFF (MP4, MOV, fMP4, CMAF) : arbre des boîtes avec leurs positions, lecture
//! bornée d'un fichier hostile, constats typés (clés de messages, jamais de phrase).
//!
//! - **Source** : [`ByteSource`], accès direct par offset (fichier, mémoire, plages HTTP).
//! - **Arbre** : [`read_tree`] lit les en-têtes de toutes les boîtes d'une plage et descend les
//!   conteneurs connus ([`container`]) ; la charge d'une feuille (un `mdat`) n'est jamais lue.
//!   [`children`] lit les filles d'une boîte à la demande (interface). Les fautes de structure
//!   (boîte tronquée, débordant de son parent, taille invalide, limite atteinte) sont des
//!   [`Finding`] (voir [`messages`]), et la lecture continue avec ce qui est lisible.
//! - **Film** : [`parse_movie`] lit marques, `mvhd` et pistes ([`Track`] : `tkhd`, liste
//!   d'édition, `mdhd`, `hdlr`, entrées d'échantillon et leur [`CodecConfig`]) ; MOV compris.
//! - **Échantillons** : [`samples`] tire des tables d'une piste non fragmentée ses [`Sample`]
//!   (offset, taille, décodage, composition, synchronisme) ; [`Timeline`] en donne l'instant de
//!   présentation (liste d'édition) et l'horloge commune de 90 kHz ([`to_90k`]).
//! - **Bornes** : [`Limits`] (profondeur, nombre de boîtes, taille d'une feuille lue) ; aucune
//!   taille annoncée n'est allouée ; arithmétique saturée sur les tailles 64 bits.
//!
//! Sans `unsafe`, sans dépendance externe (`ma-core` seulement).

mod config;
mod cursor;
mod finding;
mod header;
pub mod messages;
mod movie;
mod path;
mod sample_entry;
mod source;
mod tables;
mod timeline;
mod tree;

pub use config::{AvcConfig, CodecConfig, HevcConfig, parse_avcc, parse_hvcc};
pub use finding::{Finding, SubFamily};
pub use header::{BoxHeader, FourCc, read_header};
pub use messages::MESSAGES;
pub use movie::{Brands, Edit, Movie, MovieExtends, Pssh, Track, Trex, parse_movie};
pub use path::{BoxPath, fourcc_text, write_fourcc};
pub use sample_entry::{Protection, SampleEntry};
pub use source::{ByteSource, ReadError};
pub use tables::{Sample, SampleBudget, SampleList, Truncation, samples};
pub use timeline::{Timeline, to_90k};
pub use tree::{
    BoxNode, BoxState, BoxTree, Container, Limits, NO_KIND, children, container, read_tree,
};
