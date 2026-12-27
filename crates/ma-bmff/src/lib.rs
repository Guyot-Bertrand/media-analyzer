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
//! - **Fragments** : [`FragmentReader`] lit un à un les [`Fragment`] d'un fMP4 ou d'un fragment
//!   seul (`styp`, [`Sidx`], [`Emsg`], `moof` et ses [`Traf`], `mdat`), valeurs par défaut
//!   `trun` > `tfhd` > `trex`. [`parse_event_sample`] lit les échantillons d'une piste `evte`.
//! - **Chiffrement** : [`Protection`] (`sinf` d'une entrée), [`Pssh`] du film, [`drm_system`].
//! - **Registre et champs** : [`box_info`] (MP4RA figée, UUID connus) nomme toute boîte ;
//!   [`decode_fields`] en décode les champs (tables par page), [`hex_page`] en montre les octets.
//! - **Contrôles** : [`check_movie`] vérifie la structure du film, les tables d'échantillons et
//!   la liste d'édition (MP4.CHECK.02 à 04), en constats de la famille `MP4` ;
//!   [`FragmentChecker`] les fragments, les contraintes CMAF et les `emsg` (MP4.CHECK.05 à 07),
//!   fragment par fragment.
//! - **Champs déclarés** (M8c) : dimensions, `pasp`, `colr` ([`VisualInfo`]), [`Btrt`], débits
//!   de l'`esds` des [`SampleEntry`] et leurs offsets ([`DeclOffsets`]) ; drapeaux de
//!   compatibilité et de contrainte du `hvcC` ([`HevcConfig`]) ; boîte qui déclare les drapeaux
//!   d'un échantillon fragmenté ([`Traf::flag_source`]) ; débits mesurés ([`rates`]).
//! - **Bornes** : [`Limits`] (profondeur, nombre de boîtes, taille d'une feuille lue) ; aucune
//!   taille annoncée n'est allouée ; arithmétique saturée sur les tailles 64 bits.
//!
//! Sans `unsafe`, sans dépendance externe (`ma-core` seulement).

mod check;
mod config;
mod cursor;
mod emsg;
mod event_sample;
mod fields;
mod finding;
mod fragment;
mod header;
pub mod messages;
mod movie;
mod path;
mod protection;
pub mod rates;
mod registry;
mod sample_entry;
mod sidx;
mod source;
mod tables;
mod timeline;
mod tree;

pub use check::{
    Boundary, FragmentChecker, MAX_ACTIVE_SIDX, MAX_CHUNKS, MAX_EMSG_EVENTS, MAX_PENDING_REFS,
    TFDT_TOLERANCE_TICKS, check_movie,
};
pub use config::{
    AvcConfig, CodecConfig, HevcConfig, parse_avcc, parse_clli, parse_dovi_config, parse_hvcc,
    parse_mdcv,
};
pub use emsg::{EMSG_DATA_MAX, Emsg, EmsgTime};
pub use event_sample::{Emib, EventBoxes, EventSample, parse_event_sample};
pub use fields::{
    BYTES_HEAD, DecodeContext, Decoded, FIELD_KEYS, FIELD_LABEL_PREFIX, Field, FieldValue,
    HEX_PAGE, MAX_TABLE_PAGE, TEXT_MAX, Table, decode_fields, field_label_key, hex_page,
    is_decoded,
};
pub use finding::{Finding, SubFamily};
pub use fragment::{FlagDecl, FlagSource, Fragment, FragmentReader, MDAT_SEARCH, Traf, Trailing};
pub use header::{BoxHeader, FourCc, read_header};
pub use messages::MESSAGES;
pub use movie::{Brands, Edit, Movie, MovieExtends, Track, Trex, parse_movie};
pub use path::{BoxPath, fourcc_text, write_fourcc};
pub use protection::{DrmSystem, Protection, Pssh, drm_system};
pub use registry::{BoxInfo, Family, box_info, registry_len};
pub use sample_entry::{Btrt, Colr, DeclOffsets, SampleEntry, VisualInfo};
pub use sidx::{Sidx, SidxRef, read_sidx};
pub use source::{ByteSource, ReadError};
pub use tables::{
    Sample, SampleBudget, SampleIter, SampleList, SampleTables, Truncation, sample_tables, samples,
};
pub use timeline::{Timeline, to_90k};
pub use tree::{
    BoxNode, BoxState, BoxTree, Container, Limits, NO_KIND, children, children_from, container,
    read_tree, top_level,
};
