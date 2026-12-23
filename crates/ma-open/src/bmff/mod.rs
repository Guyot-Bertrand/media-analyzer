//! Fichiers ISO BMFF (MP4, MOV ; spec M8 §3.4, MP4.OPEN.01, MP4.DEMUX.01) : lecteur du registre
//! ([`BmffReader`], détection [`detect_bmff`]), index tiré des tables ([`BmffIndex`],
//! PERF.MP4.OPEN.01), source d'AU en Annex B ([`BmffAuSource`], [`to_annex_b`]), média ouvert
//! ([`BmffMedia`]).
//!
//! Fichier non fragmenté (Tâches 8 et 9 de M8b) : les fragments (`moof`) et un fragment seul
//! viennent ensuite ; une piste vidéo de codec non pris en charge est signalée
//! (`mp4-codec-unsupported`) et listée comme piste `VideoOther`. Les pistes audio, de
//! sous-titres et de données ont leurs unités, tirées des tables ([`tracks`]), alignées par
//! période ([`align`]) ; un fichier sans vidéo lue (`.m4a`) s'ouvre (`mp4-no-video`).
//!
//! Aucune entrée de l'index ni aucune unité n'est sans instant : les tables donnent le PTS exact
//! de chaque échantillon (l'alignement par période de `ma-align`, `PeriodPicker`, sans borne en
//! position, n'a donc jamais d'unité sans temps à compter).

mod align;
mod annexb;
mod bytes;
mod head;
mod index;
mod media;
mod reader;
mod source;
mod tracks;

pub use annexb::{AnnexBError, to_annex_b};
pub use head::HEAD_BYTES;
pub use index::{BMFF_RECORD_BYTES, BmffIndex, BmffSample};
pub use media::BmffMedia;
pub use reader::{BmffKind, BmffReader, detect_bmff};
pub use source::BmffAuSource;
