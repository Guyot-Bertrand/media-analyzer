//! Outils de test et de banc de Media Analyzer.
//!
//! - [`read_frame_code`] : lecture du numéro d'image incrusté dans le corpus.
//! - [`corpus_file`], [`manifest`], [`all`], [`require_vaapi`] : accès au corpus (attendus TR 101 290
//!   des fichiers injectés : [`Expected`], écarts consignés : [`Gap`]) et garde des tests GPU.
//! - [`public_streams`], [`public_file`] : corpus de conformité public ([`PublicStream`],
//!   `corpus/public.toml`, téléchargé par `cargo xtask corpus fetch`) ; tests de conformité
//!   communs ([`for_each_public_stream`], [`stream_gaps`], [`judge`], [`compare_trace_file`]).
//! - [`check_catalog`], [`check_syntax`], [`read_entries`] : cohérence des catalogues Fluent avec les messages déclarés,
//!   et catalogues sans entrée illisible.
//! - [`CorruptingSource`] : source qui corrompt des AU choisies.
//! - [`cut`] : amputations d'un TS (paquets perdus, coupe, embrouillage) et carte naïve de ses images.
//! - [`bmff`] : écrivain et réécrivain ISO BMFF (MP4, MOV, fMP4) des corpus construits et des
//!   fichiers fautifs.
//! - [`bmff_edit`] : réécrivain de boîtes désignées par leur chemin (champs nommés, tables,
//!   retraits, insertions, fautes de structure), offsets suivis ; sources propres et injecteur
//!   de M8c.
//! - `dash::DashFixture` (feature `http`) : copie d'une entrée DASH du corpus, MPD retouché et
//!   segments retirés, décalés, gonflés ou complétés d'`emsg`.
//! - [`ffmpeg_trace`], [`traced`] : fichiers ouverts et adresses contactées par `FFmpeg`, ou par un autre
//!   programme, relevés par `strace`.
//! - [`hevc`] : flux HEVC fabriqué, à cadence fixe et `pic_struct` au choix.
//! - `http::TestServer` (feature `http`) : serveur HTTP(S) local des tests réseau, avec fautes
//!   injectables ; binaire `test-http-server` pour les tests e2e.
//! - [`shift_timestamps`] : décalage des PCR, PTS et DTS d'un TS (variantes HLS décalées).
//! - [`tstd_mux`] : multiplexeur TS dont chaque paquet arrive à un instant exact.
//! - [`vm_hwm`], [`reset_vm_hwm`] : pic de mémoire résidente (tests de mémoire bornée).
//! - Oracles `ffprobe`, `ffmpeg` et `TSDuck` ([`ffprobe_packets`], [`ffmpeg_es`], [`tsduck_continuity`],
//!   [`tsduck_pcrverify`], [`tsduck_pcrextract`], [`tsduck_pid_stats`]…).
//!
//! - [`trace_headers`], [`parse_trace`], [`annexb_units`], [`compare_trace`] : oracle `trace_headers`
//!   de `FFmpeg` et comparaison avec les arbres de `ma-bits`.
//!
//! La source d'AU sur TS est celle du moteur, dans `ma-ts` ; la source de test « 1 PES = 1 AU »
//! de M1 est retirée.

pub mod bmff;
pub mod bmff_edit;
mod catalog;
mod conformance;
mod corpus;
mod corrupt;
pub mod cut;
#[cfg(feature = "http")]
pub mod dash;
mod ffmpeg_trace;
mod frame_code;
pub mod hevc;
#[cfg(feature = "http")]
pub mod hls;
#[cfg(feature = "http")]
pub mod http;
mod memory;
mod oracle;
mod trace;
mod ts_time;
pub mod tstd_mux;

pub use catalog::{CatalogEntry, check_catalog, check_syntax, read_entries};
pub use conformance::{
    UnitFault, Verdict, compare_trace_file, for_each_public_stream, judge, stream_gaps,
};
pub use corpus::{
    CencInfo, CorpusEntry, DashExpect, DashLayout, DashRepresentation, EmsgExpected, Expected,
    FragmentFiles, Gap, HlsFault, HlsLayout, HlsVariant, Mp4EditSpec, Mp4Expect, PublicStream,
    SyntaxExpected, TrackExpected, Zone, all, corpus_annex, corpus_dir, corpus_file,
    corpus_file_if_present, manifest, parse_manifest, public_file, public_streams, require_vaapi,
};
pub use corrupt::CorruptingSource;
pub use ffmpeg_trace::{Trace, Traced, ffmpeg_trace, ffmpeg_trace_with, traced};
pub use frame_code::{read_frame_code, read_frame_code_bits};
pub use memory::{reset_vm_hwm, vm_hwm};
pub use oracle::{
    ProbeFrame, ProbePacket, ProbeStreamPacket, ProbeVideoStream, TOOL_TIMEOUT, TsduckEvent,
    TsduckPcr, ffmpeg_es, ffmpeg_framemd5, ffmpeg_outputs, ffprobe_audio_rate, ffprobe_frames,
    ffprobe_packets, ffprobe_stream_packets, ffprobe_video_stream, private_corpus, tool_available,
    tsduck_analyze, tsduck_continuity, tsduck_pcrextract, tsduck_pcrverify, tsduck_pid_mean_rates,
    tsduck_pid_stats,
};
pub use trace::{
    TraceField, TraceGap, TraceReport, TraceUnit, annexb_units, compare_trace, parse_trace,
    trace_headers,
};
pub use ts_time::shift_timestamps;
