//! Démultiplexeur MPEG-2 TS maison (le moteur n'utilise jamais `FFmpeg` pour démultiplexer) :
//! paquets de 188, 192 (TTS), 204 et 208 octets, détection du format, lecture séquentielle par
//! blocs avec resynchronisation, messages identifiés par une clé Fluent ; indexeur progressif
//! et source d'AU ([`TsAuSource`], `impl AuSource`) pour le décodage ; fichier ouvert sur sa base
//! de travail ([`TsFile`] : table compacte en mémoire, détail, PCR et messages en base) ;
//! unités horodatées des autres pistes (trames audio, PES, sections) dans le repère de leur
//! piste ; alignement de ces unités sur une image de chaque vidéo, dans son propre repère
//! ([`TsIndex::aligned`]) ; observateurs par paquet
//! ([`PacketObserver`]) branchés dans la passe d'indexation ou dans une passe d'observation
//! seule ([`observe`]), image courante d'une position ([`TsIndex::frame_at`]).

mod align;
mod bad_sync;
mod clock;
mod epochs;
mod es_read;
mod events;
mod file;
mod index;
mod loss;
mod lost;
mod messages;
mod observe;
mod packet;
mod pes;
mod psi;
mod scan;
mod segmap;
mod source;
mod structure;
mod syntax;
mod tables;
mod taint;
#[cfg(feature = "test-hooks")]
pub mod test_hooks;
#[cfg(any(test, feature = "testutil"))]
pub mod testutil;
mod tracks;

pub use align::{AlignError, MUX_SKEW_LIMIT_S};
pub use clock::ArrivalClock;
pub use epochs::{Epoch, Epochs};
pub use es_read::{EsMap, read_es};
pub use events::{ID3_SCHEME, LONG_SECTION, MAX_TS_EVENTS, SCTE35_SCHEME, id3_frames};
pub use file::{TsFile, TsSources};
pub use index::{
    AuInfo, IndexError, IndexGenerations, IndexHandle, IndexMarks, IndexOptions, MAX_PCR_PIDS,
    RECORD_BYTES, Segment, TsIndex, VideoIndex, index, spawn_index, spawn_index_observed,
};
pub use loss::Loss;
pub use lost::MAX_LOST_PICTURES;
/// Ce dont une image peut dépendre ([`AuInfo::depends_on`]).
pub use ma_core::DependsOn;
/// Avancement de l'indexation (déplacé dans `ma-core`, réexporté ici).
pub use ma_core::Progress;
/// Niveau de lecture de la syntaxe vidéo ([`IndexOptions::syntax`]).
pub use ma_es::SyntaxLevel;
pub use ma_io::REVALIDATE_EVERY;
pub use messages::{MESSAGES, SCRAMBLED};
pub use observe::{FrameLookup, PUBLISH_CHECK_PACKETS, PacketObserver, observe};
pub use packet::{
    AdaptationField, Packet, PacketError, PacketFormat, PacketHeader, TS_PACKET_SIZE,
    detect_format, parse_header, parse_packet, parse_packet_unsynced,
};
pub use pes::{
    EsChunk, EsPos, MAX_AU_BYTES, PesAssembler, PesError, PesHeader, PesStart, parse_pes_header,
};
pub use psi::{Section, SectionAssembler, crc32_mpeg2};
pub use scan::{OpenError, PacketScanner, ScanEvent, ScannedPacket, probe, probe_source};
pub use source::{TsAuSource, io_read_error, store_read_error};
pub use structure::{EsInfo, Program, StructureBuilder, TsStructure};
pub use syntax::{BytePos, MAX_PENDING_EVENTS, SyntaxEvents};
pub use tables::{
    AudioKind, Descriptor, Pat, Pmt, PmtStream, Sdt, SdtService, StreamKind, avc_descriptor,
    dovi_descriptor, dvb_string, hevc_descriptor, is_id3, parse_pat, parse_pmt, parse_sdt,
    stream_kind, timing_descriptors, video_descriptors,
};
pub use tracks::{MARGIN_TICKS, MAX_SEGMENTS_PER_TRACK, stream_unit};
