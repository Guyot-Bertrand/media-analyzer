//! Source d'AU d'une piste vidéo d'un fichier BMFF ([`BmffAuSource`]) : `read_au` lit
//! l'échantillon entier par le cache de blocs de la navigation et le rend en Annex B selon le codec
//! de **son** entrée d'échantillon (il peut changer à un nouvel init : `codec_at`), jeux de
//! paramètres de cette entrée d'échantillon (`sample_description_index`) insérés devant un
//! échantillon marqué [`BmffSample::INSERTED`] (échantillon synchrone `stss`).
//! MPEG-2 : l'échantillon tel quel. Comme une source TS ou ES brut, elle garde la base vivante et
//! partage l'état constaté du fichier ([`SourceHealth`]).

use std::io;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use ma_core::{AuReadError, AuSource, Codec, FrameEntry, PtsOrder};
use ma_es::ContainerHdr;
use ma_io::{BlockCache, IoError, ReadAt, Source, SourceHealth};
use ma_store::{ReadLane, StoreError};
use ma_ts::{MAX_AU_BYTES, io_read_error, store_read_error};

use super::annexb::{AnnexBError, to_annex_b_with};
use super::index::{BmffIndex, BmffSample, TrackConf};
use crate::es_file::{AU_TOO_LARGE, read_full};

/// Identifiant (`IoError::InvalidData`) d'un échantillon que la conversion refuse.
pub(crate) const SAMPLE_INVALID: &str = "mp4-sample-invalid";
/// Identifiant (`IoError::InvalidData`) d'un échantillon chiffré : jamais lu (MP4.ENC.01 ;
/// défense en profondeur derrière le refus des sources de la piste).
pub(crate) const SAMPLE_ENCRYPTED: &str = "mp4-sample-encrypted";
const OUT_OF_INDEX: &str = "au-out-of-index";

/// Source d'AU d'une piste vidéo BMFF (voir le module).
pub struct BmffAuSource {
    pub(crate) index: Arc<BmffIndex>,
    pub(crate) conf: Arc<TrackConf>,
    pub(crate) io: Arc<BlockCache<Source>>,
    pub(crate) health: Arc<SourceHealth>,
}

impl BmffAuSource {
    /// `track_ID` de la piste.
    #[must_use]
    pub fn track(&self) -> u32 {
        self.conf.track_id
    }

    #[must_use]
    pub fn index(&self) -> &Arc<BmffIndex> {
        &self.index
    }

    /// Détail de l'image `decode_idx` (voie de la navigation) ; `Ok(None)` si elle n'est pas
    /// publiée.
    ///
    /// # Errors
    /// Celles de la lecture en base.
    pub fn sample(&self, decode_idx: u32) -> Result<Option<BmffSample>, StoreError> {
        self.index
            .sample_on(ReadLane::Nav, self.conf.track_id, decode_idx)
    }

    /// Offsets des boîtes de configuration (`avcC`, `hvcC`) des entrées d'échantillon de la piste
    /// (celles des inits successifs d'une variante comprises) : offset des jeux insérés.
    pub fn config_offsets(&self) -> impl Iterator<Item = u64> {
        let conf = self
            .index
            .conf(self.conf.track_id)
            .unwrap_or_else(|| Arc::clone(&self.conf));
        let offsets: Vec<u64> = conf
            .entries
            .iter()
            .filter(|e| e.usable && !e.params.is_empty())
            .map(|e| e.config_offset)
            .collect();
        offsets.into_iter()
    }

    /// Métadonnées HDR et Dolby Vision que déclare l'entrée d'échantillon de `s`.
    pub(crate) fn container_hdr(&self, s: &BmffSample) -> ContainerHdr {
        self.conf_for(s.entry())
            .entry(s.entry())
            .map(|e| e.hdr.clone())
            .unwrap_or_default()
    }

    /// Configuration qui connaît l'entrée `index` : celle de la source, sinon celle de l'index
    /// (entrées ajoutées par un nouvel init d'une variante après la création de la source).
    pub(super) fn conf_for(&self, index: u32) -> Arc<TrackConf> {
        if self.conf.entry(index).is_some() {
            return Arc::clone(&self.conf);
        }
        self.index
            .conf(self.conf.track_id)
            .unwrap_or_else(|| Arc::clone(&self.conf))
    }

    /// Lectures du cache de blocs de la navigation (partagé avec le fichier).
    #[must_use]
    pub fn io_stats(&self) -> ma_io::IoStats {
        self.io.stats()
    }

    /// État constaté du fichier pour l'échantillon `s` (atomiques seulement, sans lecture).
    ///
    /// # Errors
    /// `Modified`, `Truncated`.
    pub fn check_sample(&self, s: &BmffSample) -> Result<(), IoError> {
        self.health.gate(s.end())
    }

    /// Revalide l'identité du fichier (un `stat`, sans lecture).
    ///
    /// # Errors
    /// `Modified`, ou l'erreur du système.
    pub fn check_file(&self) -> Result<(), IoError> {
        self.health.revalidate(self.io.source())
    }

    /// [`Self::check_file`] qu'on peut arrêter : `stop` levé, une source distante n'attend plus la
    /// réponse.
    ///
    /// # Errors
    /// Celles de [`Self::check_file`] ; `Cancelled`.
    pub fn check_file_until(&self, stop: &AtomicBool) -> Result<(), IoError> {
        self.health.revalidate_until(self.io.source(), stop)
    }

    /// [`Self::check_file_until`], une troncature comprise.
    ///
    /// # Errors
    /// Celles de [`Self::check_file_until`] ; `Truncated`.
    pub fn check_intact_until(&self, stop: &AtomicBool) -> Result<(), IoError> {
        self.health.intact_until(self.io.source(), stop)
    }

    /// AU de l'échantillon `s` (détail déjà lu), comme `read_au` ; rend la plage de `buf`
    /// occupée par les jeux insérés.
    ///
    /// # Errors
    /// Celles de `read_au`, hors lecture du détail.
    pub fn read_sample_at(
        &self,
        s: &BmffSample,
        buf: &mut Vec<u8>,
    ) -> Result<Option<Range<usize>>, AuReadError> {
        buf.clear();
        let mut raw = Vec::new();
        self.read_raw(s, &mut raw).map_err(io_read_error)?;
        self.convert(s, &raw, buf).map_err(io_read_error)
    }

    /// Échantillon lisible : ni marqué chiffré, ni d'une entrée chiffrée.
    pub(super) fn readable(&self, s: &BmffSample) -> Result<(), IoError> {
        let conf = self.conf_for(s.entry());
        let entry_encrypted = conf.entry(s.entry()).is_some_and(|e| e.encrypted);
        if s.encrypted() || entry_encrypted {
            return Err(IoError::InvalidData(SAMPLE_ENCRYPTED));
        }
        Ok(())
    }

    /// Octets bruts de l'échantillon par le cache de navigation, état du fichier contrôlé.
    fn read_raw(&self, s: &BmffSample, raw: &mut Vec<u8>) -> Result<(), IoError> {
        raw.clear();
        self.readable(s)?;
        if self.health.tick() {
            self.check_file()?;
        }
        self.check_sample(s)?;
        let size = sample_bytes(s)?;
        raw.clear();
        raw.resize(size, 0);
        self.io.read_exact_at(s.offset, raw).or_else(|e| {
            raw.clear();
            self.check_file()?;
            self.check_sample(s)?;
            Err(e)
        })
    }

    /// Octets bruts de l'échantillon par `reader` (lecteur des passes de fond), même contrôle de
    /// l'état du fichier (`stop` l'arrête) ; puis conversion.
    pub(crate) fn read_background(
        &self,
        (reader, stop): (&dyn ReadAt, &AtomicBool),
        s: &BmffSample,
        buf: &mut Vec<u8>,
    ) -> Result<Option<Range<usize>>, IoError> {
        buf.clear();
        self.readable(s)?;
        self.check_sample(s)?;
        let mut raw = vec![0u8; sample_bytes(s)?];
        read_full(reader, s.offset, &mut raw).or_else(|e| {
            self.check_file_until(stop)?;
            self.check_sample(s)?;
            Err(e)
        })?;
        self.convert(s, &raw, buf)
    }

    /// Échantillon `raw` en AU (voir le module). Entrée d'échantillon absente ou d'un autre
    /// codec : refus ([`SAMPLE_INVALID`]), jamais l'échantillon brut au décodeur ; AU convertie
    /// au-delà de `MAX_AU_BYTES` : refus avant allocation ([`AU_TOO_LARGE`]).
    pub(crate) fn convert(
        &self,
        s: &BmffSample,
        raw: &[u8],
        buf: &mut Vec<u8>,
    ) -> Result<Option<Range<usize>>, IoError> {
        buf.clear();
        let conf = self.conf_for(s.entry());
        let entry = conf
            .entry(s.entry())
            .ok_or(IoError::InvalidData(SAMPLE_INVALID))?;
        let params = s.inserted().then_some(entry.params.as_slice());
        to_annex_b_with(
            entry.codec,
            raw,
            entry.length_size,
            params,
            buf,
            MAX_AU_BYTES,
        )
        .map_err(|e| {
            buf.clear();
            convert_error(&e)
        })
    }

    fn read(&self, decode_idx: u32, buf: &mut Vec<u8>) -> Result<(), AuReadError> {
        let s = self
            .sample(decode_idx)
            .map_err(|e| store_read_error(&e))?
            .ok_or_else(|| AuReadError::Other {
                kind: io::ErrorKind::InvalidInput,
                detail: OUT_OF_INDEX.into(),
            })?;
        self.read_sample_at(&s, buf).map(|_| ())
    }
}

/// Échantillon que la conversion refuse.
pub(super) fn convert_error(e: &AnnexBError) -> IoError {
    IoError::InvalidData(match e {
        AnnexBError::TooLarge { .. } => AU_TOO_LARGE,
        AnnexBError::BadLength { .. } | AnnexBError::BadLengthSize(_) => SAMPLE_INVALID,
    })
}

/// Taille de l'échantillon en mémoire, bornée à `MAX_AU_BYTES`.
pub(super) fn sample_bytes(s: &BmffSample) -> Result<usize, IoError> {
    usize::try_from(s.size)
        .ok()
        .filter(|&n| n <= MAX_AU_BYTES)
        .ok_or(IoError::InvalidData(AU_TOO_LARGE))
}

impl AuSource for BmffAuSource {
    fn codec(&self) -> Codec {
        self.conf.codec
    }

    fn codec_at(&self, decode_idx: u32) -> Codec {
        self.index
            .codec_at(self.conf.track_id, decode_idx)
            .unwrap_or(self.conf.codec)
    }

    fn len(&self) -> u32 {
        self.index.published(self.conf.track_id)
    }

    fn entry(&self, decode_idx: u32) -> Option<FrameEntry> {
        self.index.entry(self.conf.track_id, decode_idx)
    }

    fn decode_idx_of(&self, pres_idx: u32) -> Option<u32> {
        self.index.decode_idx_of(self.conf.track_id, pres_idx)
    }

    fn read_au(&self, decode_idx: u32, buf: &mut Vec<u8>) -> Result<(), AuReadError> {
        self.read(decode_idx, buf)
    }

    /// Instants de présentation de l'horloge commune (tables et liste d'édition).
    fn pts_order(&self) -> PtsOrder {
        PtsOrder::Presentation
    }
}
