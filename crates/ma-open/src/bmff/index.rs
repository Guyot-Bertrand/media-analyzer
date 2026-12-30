//! Index d'un fichier BMFF, construit **à partir des tables** (PERF.MP4.OPEN.01) ou des fragments :
//! une table d'images ([`FrameIndex`], ligne de détail [`BmffSample`]) par piste vidéo, publiée
//! pendant l'indexation, détail en base (`Store::put_frames`, piste = `track_ID`).
//!
//! - **Ordres** : ordre de décodage = ordre des échantillons ; `FrameEntry::pts` est l'instant de
//!   présentation dans l'horloge commune (`Timeline::common`, liste d'édition comprise), connu
//!   de chaque échantillon dès la lecture des tables : le rang de présentation est le rang du
//!   PTS (à égalité, l'ordre de décodage), établi par segments sur une fenêtre de lecture
//!   anticipée ([`EntryBuilder`]). Aucune entrée n'est sans instant. PTS répétés (fichier
//!   remultiplexé d'une concaténation, par exemple) : `FrameEntry::pts` est départagé, comme
//!   l'index TS (R20 : clé unique et croissante avec le rang de présentation) ; une image dont le
//!   PTS égale celui de la précédente en présentation, ou tombe entre ce PTS et la clé de la
//!   précédente, prend cette clé + 1 (un tick de 90 kHz). Le PTS affiché reste celui des tables.
//! - **Publication** : un préfixe de l'ordre de décodage fermé en présentation (ses rangs de
//!   présentation sont exactement `[0, n)`, comme l'index TS), jamais au-delà d'un point de
//!   reprise non résolu.
//! - **Codec** : celui de la piste (1er init), sauf changement à un nouvel init : la 1re image de
//!   chaque partie et son codec sont gardés en mémoire ([`BmffIndex::codec_at`]), jamais dans les
//!   lignes ; aucune image d'une partie n'est présentée avant la fin de la précédente.
//! - **Type d'image, point d'accès, images de tête** : de l'analyse des têtes par le découpeur
//!   de `ma-es` ([`EntryBuilder::resolve`]), comme pour un TS : RAP par `ma_es::rap_kind` ;
//!   images de tête HEVC d'après le type de NAL, H.264 et MPEG-2 d'après le PTS (non RAP
//!   présentée avant le dernier RAP) ; `Recovery` : `pres_span = pres(R) − pres(RAP)`, R étant
//!   la 1re AU à partir du RAP telle que [RAP, R) compte `recovery_frame_cnt` AU de référence
//!   (borné à 256) ; sans R à la fin, jusqu'à la dernière image ; au plafond de l'attente
//!   ([`MAX_PENDING`] entrées) fenêtre non résolue (`u32::MAX`) et message
//!   `es-recovery-unresolved`.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::Duration;

use ma_core::{Codec, FrameEntry, Leading, PictureType, Progress, Signal};
use ma_es::{
    AuMeta, Field, MAX_RECOVERY_FRAMES, NalLeading, ParamSet, RapClass, RecoverySearch, rap_kind,
};
use ma_store::{Detail, FrameIndex, ReadLane, Store, StoreError};

use super::fragment_only::FragmentOnly;
use super::head::EntryConf;
use super::reader::BmffKind;

/// Octets d'une ligne de détail en base ([`BmffSample`] sérialisé, petit-boutiste).
pub const BMFF_RECORD_BYTES: usize = 41;

/// Entrées en attente au plus (un `Recovery` non résolu retient les suivantes).
pub(crate) const MAX_PENDING: usize = 4096;

/// Unités de paramètres dans l'ordre de leurs bits (octet 1 de [`BmffSample::flags`]).
const PARAM_BITS: [ParamSet; 8] = [
    ParamSet::VPS,
    ParamSet::SPS,
    ParamSet::PPS,
    ParamSet::SEI,
    ParamSet::AUD,
    ParamSet::SEQ_HEADER,
    ParamSet::SEQ_EXT,
    ParamSet::GOP_HEADER,
];

/// Détail d'une image d'un fichier BMFF (un échantillon vidéo).
///
/// `flags` : bit 0, synchrone d'après les tables (`stss`) ; bit 1, chiffré (`sinf`) ; bit 2,
/// jeux de l'entrée insérés devant l'AU (échantillon synchrone dont l'entrée a des jeux : la
/// lecture de l'AU et l'analyse des têtes à l'indexation voient les mêmes octets) ; bit 3, sous-titres CEA-608/708 ; bit 4, des échantillons manquent
/// juste avant lui ([`BmffSample::AFTER_GAP`]) ; bit 5, image HEVC affichée trame par trame
/// ([`BmffSample::AS_FIELDS`]) ; bits 8 à 15, unités de paramètres portées
/// ([`BmffSample::params`]) ; bits 16 à 31, `sample_description_index` ([`BmffSample::entry`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BmffSample {
    /// Offset de ses octets dans le fichier.
    pub offset: u64,
    pub size: u32,
    /// Numéro de l'échantillon, à partir de 1.
    pub sample: u32,
    /// Temps de décodage, en timescale de la piste.
    pub dts_raw: i64,
    pub cts_offset: i32,
    /// Période (0 pour un fichier ; discontinuités d'une source segmentée).
    pub period: u32,
    /// Morceau (`stco`) ou fragment (rang dans le fichier) de l'échantillon, à partir de 1.
    pub chunk_or_fragment: u32,
    pub flags: u32,
    /// Durée affichée en trames ([`AuMeta::display_fields`]) ; 0 : inconnue (piste chiffrée, ou
    /// champ seul en tête de l'échantillon, dont la suite n'est pas lue).
    pub display_fields: u8,
}

impl BmffSample {
    pub const SYNC: u32 = 1;
    pub const ENCRYPTED: u32 = 1 << 1;
    pub const INSERTED: u32 = 1 << 2;
    pub const CAPTIONS: u32 = 1 << 3;
    /// fMP4 : trou dans les temps de décodage devant l'échantillon (échantillons écartés, coupés
    /// par une borne, ou fragment absent).
    pub const AFTER_GAP: u32 = 1 << 4;
    /// Comme [`ma_core::StampFlags::AS_FIELDS`].
    pub const AS_FIELDS: u32 = 1 << 5;

    /// Synchrone d'après les tables (`stss`).
    #[must_use]
    pub fn sync(&self) -> bool {
        self.flags & Self::SYNC != 0
    }

    #[must_use]
    pub fn encrypted(&self) -> bool {
        self.flags & Self::ENCRYPTED != 0
    }

    /// Jeux de l'entrée insérés devant l'AU.
    #[must_use]
    pub fn inserted(&self) -> bool {
        self.flags & Self::INSERTED != 0
    }

    #[must_use]
    pub fn captions(&self) -> bool {
        self.flags & Self::CAPTIONS != 0
    }

    /// Des échantillons de la piste manquent juste avant lui ([`Self::AFTER_GAP`]).
    #[must_use]
    pub fn after_gap(&self) -> bool {
        self.flags & Self::AFTER_GAP != 0
    }

    /// Unités de paramètres portées par l'AU convertie (jeux insérés compris).
    #[must_use]
    pub fn params(&self) -> ParamSet {
        let bits = (self.flags >> 8) & 0xFF;
        let mut p = ParamSet::EMPTY;
        for (i, k) in PARAM_BITS.iter().enumerate() {
            if bits & (1 << i) != 0 {
                p.insert(*k);
            }
        }
        p
    }

    /// `sample_description_index` (à partir de 1).
    #[must_use]
    pub fn entry(&self) -> u32 {
        self.flags >> 16
    }

    /// Fin de ses octets dans le fichier.
    #[must_use]
    pub fn end(&self) -> u64 {
        self.offset.saturating_add(u64::from(self.size))
    }

    fn set_params(&mut self, params: ParamSet) {
        let bits = PARAM_BITS
            .iter()
            .enumerate()
            .filter(|(_, p)| params.contains(**p))
            .fold(0u32, |acc, (i, _)| acc | (1 << i));
        self.flags = (self.flags & !0xFF00) | (bits << 8);
    }

    /// Ligne de détail ([`BMFF_RECORD_BYTES`] octets) ajoutée à `out`.
    pub(crate) fn to_bytes(self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.offset.to_le_bytes());
        out.extend_from_slice(&self.size.to_le_bytes());
        out.extend_from_slice(&self.sample.to_le_bytes());
        out.extend_from_slice(&self.dts_raw.to_le_bytes());
        out.extend_from_slice(&self.cts_offset.to_le_bytes());
        out.extend_from_slice(&self.period.to_le_bytes());
        out.extend_from_slice(&self.chunk_or_fragment.to_le_bytes());
        out.extend_from_slice(&self.flags.to_le_bytes());
        out.push(self.display_fields);
    }

    /// Inverse de `to_bytes` ; `None` si la ligne n'a pas la bonne taille.
    pub(crate) fn from_bytes(row: &[u8]) -> Option<BmffSample> {
        let row: &[u8; BMFF_RECORD_BYTES] = row.try_into().ok()?;
        let (offset, rest) = row.split_first_chunk::<8>()?;
        let (size, rest) = rest.split_first_chunk::<4>()?;
        let (sample, rest) = rest.split_first_chunk::<4>()?;
        let (dts, rest) = rest.split_first_chunk::<8>()?;
        let (cts, rest) = rest.split_first_chunk::<4>()?;
        let (period, rest) = rest.split_first_chunk::<4>()?;
        let (chunk, rest) = rest.split_first_chunk::<4>()?;
        let (flags, rest) = rest.split_first_chunk::<4>()?;
        let &[display_fields] = rest else {
            return None;
        };
        Some(BmffSample {
            offset: u64::from_le_bytes(*offset),
            size: u32::from_le_bytes(*size),
            sample: u32::from_le_bytes(*sample),
            dts_raw: i64::from_le_bytes(*dts),
            cts_offset: i32::from_le_bytes(*cts),
            period: u32::from_le_bytes(*period),
            chunk_or_fragment: u32::from_le_bytes(*chunk),
            flags: u32::from_le_bytes(*flags),
            display_fields,
        })
    }
}

/// Piste vidéo indexée : codec (celui du 1er init ; un nouvel init peut en changer, voir
/// `EntryConf::codec` et [`BmffIndex::codec_at`]), timescale, entrées d'échantillon
/// (rang = index − 1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TrackConf {
    pub(crate) track_id: u32,
    pub(crate) codec: Codec,
    pub(crate) timescale: u32,
    pub(crate) entries: Vec<EntryConf>,
}

impl TrackConf {
    /// Entrée `index` (`sample_description_index`, à partir de 1).
    pub(crate) fn entry(&self, index: u32) -> Option<&EntryConf> {
        self.entries
            .get(usize::try_from(index.checked_sub(1)?).ok()?)
            .filter(|e| e.usable)
    }

    /// Piste chiffrée : une de ses entrées l'est (`sinf`).
    pub(crate) fn encrypted(&self) -> bool {
        self.entries.iter().any(|e| e.encrypted)
    }

    /// Timescale de l'échantillon `s` : celui de l'init de son entrée.
    pub(crate) fn timescale_of(&self, s: &BmffSample) -> u32 {
        self.entry(s.entry())
            .map_or(self.timescale, |e| e.timescale)
    }
}

/// Table d'une piste vidéo.
#[derive(Debug)]
struct TrackState {
    conf: Arc<TrackConf>,
    frames: FrameIndex,
    /// Octets des échantillons publiés.
    es_bytes: u64,
    /// Changements de codec : 1re image (rang de décodage, croissant) de chaque nouvelle partie,
    /// son codec. Vide pour une piste d'un seul codec.
    codecs: Vec<(u32, Codec)>,
}

impl TrackState {
    /// Partie de l'image `decode_idx` : sa 1re image et son codec.
    fn part_of(&self, decode_idx: u32) -> (u32, Codec) {
        let n = self.codecs.partition_point(|&(d, _)| d <= decode_idx);
        n.checked_sub(1)
            .map_or((0, self.conf.codec), |k| self.codecs[k])
    }
}

#[derive(Debug)]
struct Shared {
    tracks: Vec<TrackState>,
    progress: Progress,
    /// Pistes non vidéo coupées (fin du fichier, limite d'échantillons) : `(track_ID, fin de
    /// la dernière unité)`.
    cuts: Vec<(u32, i64)>,
    /// Pistes non vidéo listées.
    others: usize,
}

/// Index d'un fichier BMFF, lisible pendant son indexation (voir le module) ; un
/// `Arc<BmffIndex>` garde la base.
#[derive(Debug)]
pub struct BmffIndex {
    store: Arc<Store>,
    inner: RwLock<Shared>,
    /// Une piste au moins change de codec : sinon le codec d'une image se lit sans verrou.
    several_codecs: AtomicBool,
    ended: AtomicBool,
    /// Réveil des attentes, notifié après chaque publication et à la fin de la passe.
    pub(crate) changed: Signal,
    /// Forme décidée à la lecture du `moov` (`mvex`), si elle diffère de celle de la tête.
    kind: RwLock<Option<BmffKind>>,
    /// Vidéo par défaut, choisie après la lecture du `moov` ([`Self::set_default_video`]).
    default_video: RwLock<Option<u32>>,
    /// Fragment ouvert seul, posé à la fin de la lecture de ses fragments (Tâche 16).
    fragment_only: OnceLock<FragmentOnly>,
    /// Structure relevée par la passe (Tâche 17, `super::inspect`).
    pub(crate) structure: super::inspect::StructureCell,
    /// Plus grand nombre de plages de drapeaux gardées par piste par le contrôleur déclaré/mesuré
    /// (mesure de sa borne, tests).
    #[cfg(test)]
    declared_peaks: std::sync::Mutex<std::collections::HashMap<u32, usize>>,
}

impl BmffIndex {
    /// Pose les mesures du contrôleur déclaré/mesuré (tests).
    #[cfg(test)]
    pub(crate) fn set_declared_peaks(&self, peaks: std::collections::HashMap<u32, usize>) {
        *self
            .declared_peaks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = peaks;
    }

    /// Plus grand nombre de plages de drapeaux gardées pour la piste `track` (tests).
    #[cfg(test)]
    pub(crate) fn declared_peak(&self, track: u32) -> usize {
        self.declared_peaks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&track)
            .copied()
            .unwrap_or(0)
    }

    pub(crate) fn new(bytes_total: u64, store: Arc<Store>) -> BmffIndex {
        BmffIndex {
            store,
            inner: RwLock::new(Shared {
                tracks: Vec::new(),
                progress: Progress {
                    bytes_done: 0,
                    bytes_total,
                    complete: false,
                },
                cuts: Vec::new(),
                others: 0,
            }),
            several_codecs: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            changed: Signal::new(),
            kind: RwLock::new(None),
            default_video: RwLock::new(None),
            fragment_only: OnceLock::new(),
            structure: super::inspect::StructureCell::default(),
            #[cfg(test)]
            declared_peaks: std::sync::Mutex::default(),
        }
    }

    /// Fragment ouvert seul : posé une fois par l'indexeur, après la lecture de ses fragments.
    pub(crate) fn set_fragment_only(&self, f: FragmentOnly) {
        let _ = self.fragment_only.set(f);
    }

    /// Fragment ouvert seul ([`super::BmffKind::Fragment`]) : `None` pour un autre fichier, et
    /// avant la fin de la lecture de ses fragments.
    #[must_use]
    pub fn fragment_only(&self) -> Option<&FragmentOnly> {
        self.fragment_only.get()
    }

    fn read(&self) -> RwLockReadGuard<'_, Shared> {
        self.inner.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self) -> RwLockWriteGuard<'_, Shared> {
        self.inner.write().unwrap_or_else(PoisonError::into_inner)
    }

    /// Base de travail.
    #[must_use]
    pub fn store(&self) -> &Arc<Store> {
        &self.store
    }

    #[must_use]
    pub fn progress(&self) -> Progress {
        self.read().progress
    }

    /// Passe d'indexation terminée, quelle qu'en soit l'issue (posé après `complete`).
    #[must_use]
    pub fn pass_ended(&self) -> bool {
        self.ended.load(Ordering::SeqCst)
    }

    /// Attend la fin de la passe au plus `timeout` ; vrai si elle est finie.
    #[must_use]
    pub fn wait_pass_end(&self, timeout: Duration) -> bool {
        self.changed.wait_while(timeout, || !self.pass_ended())
    }

    pub(crate) fn end_pass(&self) {
        self.ended.store(true, Ordering::SeqCst);
        self.changed.notify();
    }

    /// Forme décidée par la lecture du `moov`.
    pub(crate) fn set_kind(&self, kind: BmffKind) {
        *self.kind.write().unwrap_or_else(PoisonError::into_inner) = Some(kind);
    }

    /// Forme décidée par la lecture du `moov` ; `None` avant elle.
    #[must_use]
    pub fn decided_kind(&self) -> Option<BmffKind> {
        *self.kind.read().unwrap_or_else(PoisonError::into_inner)
    }

    /// Vidéo par défaut (Ruling 31 de M8b) : choisie une fois, après la lecture du `moov` et
    /// avant toute publication, par l'indexeur.
    pub(crate) fn set_default_video(&self, track: Option<u32>) {
        *self
            .default_video
            .write()
            .unwrap_or_else(PoisonError::into_inner) = track;
        self.changed.notify();
    }

    /// Vidéo par défaut ; `None` avant la lecture du `moov` ou sans vidéo indexée.
    #[must_use]
    pub fn default_video(&self) -> Option<u32> {
        *self
            .default_video
            .read()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Pistes non vidéo listées par la passe.
    pub(crate) fn set_others(&self, n: usize) {
        self.write().others = n;
    }

    /// Pistes non vidéo listées.
    #[must_use]
    pub fn others(&self) -> usize {
        self.read().others
    }

    /// Note la coupe de la piste non vidéo `track` après l'instant `end` (avant la publication
    /// de son horizon final).
    pub(crate) fn note_cut(&self, track: u32, end: i64) {
        self.write().cuts.push((track, end));
    }

    /// Fin de la dernière unité d'une piste non vidéo coupée ; `None` si elle ne l'est pas.
    #[must_use]
    pub fn cut_of(&self, track: u32) -> Option<i64> {
        self.read().cuts.iter().find(|c| c.0 == track).map(|c| c.1)
    }

    /// Pistes vidéo connues : `track_ID` et codec, dans l'ordre du `moov`.
    #[must_use]
    pub fn videos(&self) -> Vec<(u32, Codec)> {
        self.read()
            .tracks
            .iter()
            .map(|t| (t.conf.track_id, t.conf.codec))
            .collect()
    }

    /// Nouvelle configuration de la piste `conf.track_id` (entrées ajoutées par un nouvel init) :
    /// les sources d'AU la lisent pour une entrée qu'elles ne connaissent pas.
    pub(crate) fn set_conf(&self, conf: Arc<TrackConf>) {
        let mut w = self.write();
        if let Some(t) = w
            .tracks
            .iter_mut()
            .find(|t| t.conf.track_id == conf.track_id)
        {
            t.conf = conf;
        }
    }

    /// Les images de `track` à partir de `first` sont de codec `codec` : à appeler avant leur
    /// publication. Une partie restée sans image est oubliée.
    pub(crate) fn note_codec(&self, track: u32, first: u32, codec: Codec) {
        {
            let mut w = self.write();
            let Some(t) = w.tracks.iter_mut().find(|t| t.conf.track_id == track) else {
                return;
            };
            while t.codecs.last().is_some_and(|&(d, _)| d >= first) {
                t.codecs.pop();
            }
            if t.codecs.last().map_or(t.conf.codec, |&(_, c)| c) != codec {
                t.codecs.push((first, codec));
            }
        }
        self.several_codecs.store(true, Ordering::Release);
    }

    /// Codec de l'image `decode_idx` de `track`, s'il peut différer de celui de la piste ; `None`
    /// si aucune piste ne change de codec (aucun verrou pris) ou si la piste est inconnue.
    pub(crate) fn codec_at(&self, track: u32, decode_idx: u32) -> Option<Codec> {
        if !self.several_codecs.load(Ordering::Acquire) {
            return None;
        }
        self.with(track, |t| t.part_of(decode_idx).1)
    }

    /// 1re image de la suite d'images de même codec qui contient `decode_idx` (0 pour une piste
    /// d'un seul codec).
    pub(crate) fn codec_start(&self, track: u32, decode_idx: u32) -> u32 {
        if !self.several_codecs.load(Ordering::Acquire) {
            return 0;
        }
        self.with(track, |t| t.part_of(decode_idx).0).unwrap_or(0)
    }

    pub(crate) fn conf(&self, track: u32) -> Option<Arc<TrackConf>> {
        self.with(track, |t| Arc::clone(&t.conf))
    }

    fn with<T>(&self, track: u32, f: impl FnOnce(&TrackState) -> T) -> Option<T> {
        self.read()
            .tracks
            .iter()
            .find(|t| t.conf.track_id == track)
            .map(f)
    }

    /// Images publiées de la piste.
    #[must_use]
    pub fn published(&self, track: u32) -> u32 {
        self.with(track, |t| t.frames.published()).unwrap_or(0)
    }

    /// Images publiées de toutes les pistes vidéo.
    #[must_use]
    pub fn published_total(&self) -> u64 {
        self.read()
            .tracks
            .iter()
            .map(|t| u64::from(t.frames.published()))
            .sum()
    }

    /// Images publiées et octets de leurs échantillons, sous le même verrou.
    pub(crate) fn published_bytes(&self, track: u32) -> (u32, u64) {
        self.with(track, |t| (t.frames.published(), t.es_bytes))
            .unwrap_or((0, 0))
    }

    #[must_use]
    pub fn entry(&self, track: u32, decode_idx: u32) -> Option<FrameEntry> {
        self.with(track, |t| t.frames.entry(decode_idx)).flatten()
    }

    #[must_use]
    pub fn decode_idx_of(&self, track: u32, pres_idx: u32) -> Option<u32> {
        self.with(track, |t| t.frames.decode_idx_of(pres_idx))
            .flatten()
    }

    /// Détail de l'image `decode_idx` de `track` (traîne en mémoire, sinon base sur la voie
    /// `lane`) ; `None` si elle n'est pas publiée.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`, `MissingFrameRow`, `BadRowLength`.
    pub fn sample_on(
        &self,
        lane: ReadLane,
        track: u32,
        decode_idx: u32,
    ) -> Result<Option<BmffSample>, StoreError> {
        let Some(detail) = self.with(track, |t| t.frames.detail(decode_idx)) else {
            return Ok(None);
        };
        let row = match detail {
            Detail::Absent => return Ok(None),
            Detail::Tail(row) => row,
            Detail::Stored => self.store.frame_row_on(lane, track, decode_idx)?.ok_or(
                StoreError::MissingFrameRow {
                    track,
                    idx: decode_idx,
                },
            )?,
        };
        BmffSample::from_bytes(&row)
            .map(Some)
            .ok_or(StoreError::BadRowLength {
                len: row.len(),
                row_len: BMFF_RECORD_BYTES,
            })
    }

    /// Détail des images publiées `range` de `track`, dans l'ordre, lu d'un bloc sur la voie `lane`.
    ///
    /// # Errors
    /// Celles de [`BmffIndex::sample_on`].
    pub(crate) fn samples_on(
        &self,
        lane: ReadLane,
        track: u32,
        range: std::ops::Range<u32>,
    ) -> Result<Vec<BmffSample>, StoreError> {
        let range = range.start..range.end.min(self.published(track));
        let rows = self.store.frame_rows_on(lane, track, range.clone())?;
        let mut out = Vec::with_capacity(range.len());
        for row in &rows {
            let sample = BmffSample::from_bytes(row);
            out.push(sample.ok_or(StoreError::BadRowLength {
                len: row.len(),
                row_len: BMFF_RECORD_BYTES,
            })?);
        }
        // Fin pas encore validée en base : dans la traîne.
        for i in range.skip(rows.len()) {
            out.extend(self.sample_on(lane, track, i)?);
        }
        Ok(out)
    }

    /// Ajoute une piste vidéo (table vide).
    pub(crate) fn add_track(&self, conf: Arc<TrackConf>) {
        let track = conf.track_id;
        self.write().tracks.push(TrackState {
            conf,
            frames: FrameIndex::new(track, BMFF_RECORD_BYTES),
            es_bytes: 0,
            codecs: Vec::new(),
        });
        self.changed.notify();
    }

    /// Publie un lot de `track` (en mémoire sous le verrou, puis détail envoyé à l'écrivain) et
    /// l'avancement.
    pub(crate) fn publish(
        &self,
        track: u32,
        batch: Option<Batch>,
        done: u64,
    ) -> Result<(), StoreError> {
        let committed = self.store.committed_frames(track);
        let outgoing = {
            let mut sh = self.write();
            sh.progress.bytes_done = sh.progress.bytes_done.max(done);
            match sh.tracks.iter_mut().find(|t| t.conf.track_id == track) {
                Some(t) => {
                    let first = t.frames.published();
                    if let Some(b) = batch {
                        t.frames.push(&b.entries, &b.by_pres, &b.rows, committed)?;
                        t.es_bytes += b.es_bytes;
                        Some((first, b.rows))
                    } else {
                        t.frames.release_committed(committed);
                        None
                    }
                }
                None => None,
            }
        };
        self.changed.notify();
        match outgoing {
            Some((first, rows)) => self.store.put_frames(track, first, BMFF_RECORD_BYTES, rows),
            None => Ok(()),
        }
    }

    /// Avancement seul.
    pub(crate) fn advance(&self, done: u64) {
        {
            let mut sh = self.write();
            sh.progress.bytes_done = sh.progress.bytes_done.max(done);
        }
        self.changed.notify();
    }

    /// Fin d'une indexation allée au bout : tout validé, traînes libérées, `complete` publié.
    pub(crate) fn complete(&self) -> Result<(), StoreError> {
        self.store.flush()?;
        self.store.index_done()?;
        let mut sh = self.write();
        for t in &mut sh.tracks {
            let committed = self.store.committed_frames(t.conf.track_id);
            t.frames.release_committed(committed);
        }
        sh.progress.bytes_done = sh.progress.bytes_total;
        sh.progress.complete = true;
        Ok(())
    }
}

/// Lot d'entrées à publier.
#[derive(Debug, Default)]
pub(crate) struct Batch {
    entries: Vec<FrameEntry>,
    by_pres: Vec<u32>,
    rows: Vec<u8>,
    es_bytes: u64,
}

/// Point de reprise en attente de son image R.
#[derive(Debug, Clone, Copy)]
struct Recovery {
    /// `recovery_frame_cnt` au-delà de [`MAX_RECOVERY_FRAMES`] : fenêtre non résolue.
    capped: bool,
    /// `decode_idx` de R une fois vue.
    r: Option<u32>,
    /// `pres_span` forcé (fenêtre non résolue au plafond, ou fin de piste sans R).
    forced: Option<u32>,
}

/// Entrée résolue (type d'image lu), en attente de publication.
#[derive(Debug, Clone, Copy)]
struct Pending {
    sample: BmffSample,
    pts: i64,
    /// Rang de présentation, posé à la fermeture de son segment.
    pres: Option<u32>,
    picture: PictureType,
    rap: RapClass,
    leading: Leading,
    recovery: Option<Recovery>,
}

/// Construction des entrées d'une piste vidéo, en flux (Ruling 19 de M8b : état par
/// échantillon seulement dans la fenêtre en attente, au plus [`MAX_PENDING`] entrées).
///
/// - **Rangs de présentation** par segments : un segment de l'ordre de décodage se ferme après
///   l'image `d` quand le plus grand PTS vu jusque-là est inférieur au plus petit PTS des
///   échantillons qui suivent dans la fenêtre de lecture anticipée (`ahead_min`, fourni par
///   l'appelant ; `None` en fin de piste) ; ses images prennent les rangs `[début, d + 1)`
///   dans l'ordre de leur PTS (à égalité, de décodage). Un segment qui atteint
///   [`MAX_PENDING`] images est fermé d'office ; une image dont le PTS précède celui d'un
///   segment déjà fermé (réordonnancement au-delà de la fenêtre, fichier anormal) garde son
///   rang dans son segment : l'ordre de présentation n'est alors plus celui des PTS
///   ([`Self::reorder`], constat). Une nouvelle période (discontinuité d'une source
///   segmentée) ferme le segment ouvert et repart de zéro pour les PTS (une horloge remise à
///   zéro n'est pas un réordonnancement) : les rangs suivent l'ordre des périodes.
/// - **Points de reprise** : H.264, R suivi par compte de références cumulé (tas des cibles,
///   jamais de parcours des entrées en attente) ; HEVC, R cherchée par POC
///   ([`RecoverySearch`]).
pub(crate) struct EntryBuilder {
    codec: Codec,
    /// Entrées résolues non publiées, `decode_idx` à partir de `base`.
    pending: VecDeque<Pending>,
    base: u32,
    /// Début du segment ouvert.
    seg_start: u32,
    /// Plus grand PTS des entrées résolues ; plus grand PTS des segments fermés.
    max_pts: Option<i64>,
    closed_max: Option<i64>,
    /// Fins de segments fermés au-delà de `base`, croissantes.
    closed: VecDeque<u32>,
    /// `decode_idx` des rangs de présentation `[base, dernière fin fermée)`, dans l'ordre.
    pres_order: VecDeque<u32>,
    /// Images de référence résolues (compte cumulé).
    refs: u64,
    /// Points de reprise sans R : `(cible du compte de références, decode_idx)`.
    waiting: BinaryHeap<Reverse<(u64, u32)>>,
    /// Points de reprise HEVC sans R, cherchée par POC : `(decode_idx, recherche)`.
    searches: Vec<(u32, RecoverySearch)>,
    /// Dernier RAP (PTS, images de tête décodables).
    last_rap: Option<(i64, bool)>,
    /// Points de reprise coupés par le plafond, à signaler : `(decode_idx, frames)`.
    pub(crate) cut: Vec<(u32, u32)>,
    /// 1re image présentée hors de l'ordre des PTS (constat, une fois).
    pub(crate) reorder: Option<u32>,
    /// Période de la dernière entrée résolue.
    period: Option<u32>,
    /// Dernière image rangée en présentation (segments fermés) : `(PTS des tables, clé)` ; la
    /// clé (`FrameEntry::pts`) départage les PTS répétés (R20).
    last_key: Option<(i64, i64)>,
}

impl EntryBuilder {
    pub(crate) fn new(codec: Codec) -> EntryBuilder {
        EntryBuilder {
            codec,
            pending: VecDeque::new(),
            base: 0,
            seg_start: 0,
            max_pts: None,
            closed_max: None,
            closed: VecDeque::new(),
            pres_order: VecDeque::new(),
            refs: 0,
            waiting: BinaryHeap::new(),
            searches: Vec::new(),
            last_rap: None,
            cut: Vec::new(),
            reorder: None,
            period: None,
            last_key: None,
        }
    }

    /// Repart dans le codec `codec` (nouvel init), tout ce qui précède étant publié
    /// ([`Self::take`] de fin de piste) : point d'accès, point de reprise et plus grand PTS
    /// oubliés ; rangs continus. L'ordre des PTS reste jugé (`closed_max`, clés) tant que la
    /// période ne change pas.
    pub(crate) fn restart(&mut self, codec: Codec) {
        debug_assert!(
            self.pending.is_empty(),
            "entrées de l'ancien codec en attente"
        );
        self.codec = codec;
        self.max_pts = None;
        self.last_rap = None;
        self.waiting.clear();
        self.searches.clear();
    }

    /// Entrées résolues jusqu'ici (rang de la prochaine).
    pub(crate) fn resolved(&self) -> u32 {
        self.base
            .saturating_add(u32::try_from(self.pending.len()).unwrap_or(u32::MAX))
    }

    /// Entrées en attente de publication.
    pub(crate) fn pending(&self) -> usize {
        self.pending.len()
    }

    /// Octets tenus par l'état en attente (borne de la mémoire de l'index).
    #[cfg(test)]
    fn state_bytes(&self) -> usize {
        self.pending.capacity() * std::mem::size_of::<Pending>()
            + self.closed.capacity() * 4
            + self.pres_order.capacity() * 4
            + self.waiting.capacity() * 16
            + self.searches.capacity() * std::mem::size_of::<(u32, RecoverySearch)>()
    }

    /// Résout l'échantillon suivant (`decode_idx = resolved()`), de détail `sample` (drapeaux de
    /// l'index posés ici), de PTS `pts` et de métadonnées d'AU `meta` (`None` : aucune AU ne
    /// commence dans sa tête, image P non RAP). `params_available` : l'entrée a des jeux,
    /// insérés devant tout point d'accès (synchrone `stss` ou point d'accès du flux).
    /// `ahead_min` : plus petit PTS des échantillons suivants de la fenêtre (`None` : aucun).
    pub(crate) fn resolve(
        &mut self,
        mut sample: BmffSample,
        pts: i64,
        meta: Option<&AuMeta>,
        params_available: bool,
        ahead_min: Option<i64>,
    ) {
        let d = self.resolved();
        // Nouvelle période : segment ouvert fermé, PTS de la période précédente oubliés.
        if self.period.is_some_and(|p| p != sample.period) {
            self.close_segment(d);
            self.max_pts = None;
            self.closed_max = None;
            self.last_rap = None;
            self.last_key = None;
        }
        self.period = Some(sample.period);
        let meta = meta.copied().unwrap_or_default();
        // Points de reprise dont le compte de références est atteint avant cette image : R = d.
        while let Some(&Reverse((target, rap))) = self.waiting.peek() {
            if target > self.refs {
                break;
            }
            self.waiting.pop();
            if let Some(p) = rap
                .checked_sub(self.base)
                .and_then(|k| self.pending.get_mut(k as usize))
                && let Some(rc) = p.recovery.as_mut()
                && rc.r.is_none()
            {
                rc.r = Some(d);
            }
        }
        self.search_by_poc(d, &meta);
        let recovery = match meta.rap {
            RapClass::PocRecovery { .. } => RecoverySearch::of(&meta).map(|mut search| {
                let r = search.see(d, meta.reference, meta.poc);
                if r.is_none() {
                    self.searches.push((d, search));
                }
                Recovery {
                    capped: search.capped(),
                    r,
                    forced: None,
                }
            }),
            RapClass::Recovery { frame_cnt, .. } => {
                let cnt = frame_cnt.min(MAX_RECOVERY_FRAMES);
                let r = (cnt == 0).then_some(d);
                if r.is_none() {
                    self.waiting.push(Reverse((self.refs + u64::from(cnt), d)));
                }
                Some(Recovery {
                    capped: frame_cnt > MAX_RECOVERY_FRAMES,
                    r,
                    forced: None,
                })
            }
            _ => None,
        };
        self.refs += u64::from(meta.reference);
        let leading = self.leading(&meta, pts);
        // Jamais devant un point approché, lu au milieu d'un décodage commencé plus tôt : les jeux de
        // l'entrée, peut-être périmés, y remplaceraient ceux du flux.
        if (sample.sync() || meta.rap.is_start()) && params_available {
            sample.flags |= BmffSample::INSERTED;
        }
        let mut params = meta.params;
        if sample.inserted() {
            for p in [ParamSet::VPS, ParamSet::SPS, ParamSet::PPS] {
                if self.codec == Codec::Hevc || p != ParamSet::VPS {
                    params.insert(p);
                }
            }
        }
        sample.set_params(params);
        if meta.field == Field::Frame {
            sample.display_fields = meta.display_fields;
        }
        if matches!(meta.pic_struct, Some(3..=6)) {
            sample.flags |= BmffSample::AS_FIELDS;
        }
        if meta.captions {
            sample.flags |= BmffSample::CAPTIONS;
        }
        self.pending.push_back(Pending {
            sample,
            pts,
            pres: None,
            picture: meta.picture,
            rap: meta.rap,
            leading,
            recovery,
        });
        if self.reorder.is_none() && self.closed_max.is_some_and(|m| pts < m) {
            self.reorder = Some(d);
        }
        let max = self.max_pts.map_or(pts, |m| m.max(pts));
        self.max_pts = Some(max);
        // À égalité, l'ordre de décodage : les suivantes de même PTS viennent après.
        let natural = ahead_min.is_none_or(|m| max <= m);
        let full = (d + 1 - self.seg_start) as usize >= MAX_PENDING;
        if natural || full {
            if !natural && self.reorder.is_none() {
                self.reorder = Some(d);
            }
            self.close_segment(d + 1);
        }
    }

    /// Points de reprise HEVC en attente : R cherchée dans l'image `d`. Ceux déjà publiés (coupés
    /// au plafond) sont oubliés : au plus un par entrée en attente.
    fn search_by_poc(&mut self, d: u32, meta: &AuMeta) {
        let (base, pending) = (self.base, &mut self.pending);
        self.searches.retain_mut(|(rap, search)| {
            let Some(rc) = rap
                .checked_sub(base)
                .and_then(|k| pending.get_mut(k as usize))
                .and_then(|p| p.recovery.as_mut())
            else {
                return false;
            };
            rc.r = search.see(d, meta.reference, meta.poc);
            rc.r.is_none()
        });
    }

    /// Ferme le segment ouvert à `end` (exclu) : rangs de présentation de ses images.
    fn close_segment(&mut self, end: u32) {
        if end <= self.seg_start {
            return;
        }
        let from = (self.seg_start - self.base) as usize;
        let to = (end - self.base) as usize;
        let mut order: Vec<u32> = (self.seg_start..end).collect();
        order.sort_by_key(|&d| (self.pending[(d - self.base) as usize].pts, d));
        let seg_max = self.pending.range(from..to).map(|p| p.pts).max();
        for (rank, &d) in (self.seg_start..).zip(&order) {
            let p = &mut self.pending[(d - self.base) as usize];
            p.pres = Some(rank);
            // R20 : PTS répété (ou rattrapé par une clé déjà départagée) → clé précédente + 1.
            // Un PTS en recul (ordre anormal, constat `reorder`) reste tel quel.
            let raw = p.pts;
            if let Some((last_raw, key)) = self.last_key
                && raw >= last_raw
                && raw <= key
            {
                p.pts = key.saturating_add(1);
            }
            self.last_key = Some((raw, p.pts));
        }
        self.closed_max = self.closed_max.max(seg_max);
        self.pres_order.extend(order);
        self.closed.push_back(end);
        self.seg_start = end;
    }

    fn leading(&mut self, meta: &AuMeta, pts: i64) -> Leading {
        let decodable = match meta.rap {
            RapClass::Idr => true,
            RapClass::Intra { closed_gop, .. } => closed_gop,
            _ => false,
        };
        let rap = meta.rap != RapClass::None;
        let leading = if self.codec == Codec::Hevc {
            match meta.leading {
                Some(NalLeading::Skippable) => Leading::Skippable,
                Some(NalLeading::Decodable) => Leading::Decodable,
                None => Leading::None,
            }
        } else {
            match self.last_rap {
                Some((rap_pts, true)) if !rap && pts < rap_pts => Leading::Decodable,
                Some((rap_pts, false)) if !rap && pts < rap_pts => Leading::Skippable,
                _ => Leading::None,
            }
        };
        if rap {
            self.last_rap = Some((pts, decodable));
        }
        leading
    }

    /// `pres_span` connu de l'entrée `k` de l'attente (`None` : R pas vue, ou son rang pas
    /// encore posé).
    fn span(&self, k: usize) -> Option<u32> {
        let p = &self.pending[k];
        let Some(rc) = p.recovery else {
            return Some(0);
        };
        if let Some(f) = rc.forced {
            return Some(f);
        }
        if rc.capped {
            return rc.r.map(|_| u32::MAX);
        }
        let r = rc.r?;
        let r_pres = self.pending.get((r - self.base) as usize)?.pres?;
        Some(r_pres.saturating_sub(p.pres?))
    }

    /// Nombre d'entrées publiables : préfixe fermé en présentation, avant le 1er point de
    /// reprise dont la fenêtre n'est pas connue ; tout en fin de piste (`all`). Au plafond de
    /// l'attente, les points de reprise non résolus sont forcés (`cut`).
    fn publishable(&mut self, all: bool) -> usize {
        if all {
            self.close_segment(self.resolved());
            let last = self.resolved().saturating_sub(1);
            for k in 0..self.pending.len() {
                if self.span(k).is_none() {
                    let p = &mut self.pending[k];
                    let capped = p.recovery.is_some_and(|rc| rc.capped);
                    let own = p.pres.unwrap_or(last);
                    if let Some(rc) = p.recovery.as_mut() {
                        // Sans R : jusqu'à la dernière image présentée.
                        rc.forced = Some(if capped {
                            u32::MAX
                        } else {
                            last.saturating_sub(own)
                        });
                    }
                }
            }
            return self.pending.len();
        }
        if self.pending.len() >= MAX_PENDING {
            // Seuls les points de reprise sans R sont coupés : R vue, le rang de R viendra avec la
            // fermeture de son segment (au plus MAX_PENDING images plus loin).
            for k in 0..self.pending.len() {
                if self.pending[k]
                    .recovery
                    .is_some_and(|rc| rc.r.is_none() && rc.forced.is_none())
                {
                    let frames = u32::try_from(self.pending.len() - k).unwrap_or(u32::MAX);
                    let d = self.base + u32::try_from(k).unwrap_or(u32::MAX);
                    if let Some(rc) = self.pending[k].recovery.as_mut() {
                        rc.forced = Some(u32::MAX);
                    }
                    self.cut.push((d, frames));
                }
            }
        }
        let blocked = (0..self.pending.len())
            .find(|&k| self.span(k).is_none())
            .map_or(self.resolved(), |k| {
                self.base + u32::try_from(k).unwrap_or(u32::MAX)
            });
        let n = self
            .closed
            .iter()
            .rev()
            .find(|&&c| c <= blocked)
            .copied()
            .unwrap_or(self.base);
        (n - self.base) as usize
    }

    /// Images publiées (prises par [`Self::take`]).
    pub(crate) fn published(&self) -> u32 {
        self.base
    }

    /// Lot publiable (voir [`Self::publishable`]) ; `None` s'il est vide.
    pub(crate) fn take(&mut self, all: bool) -> Option<Batch> {
        let k = self.publishable(all);
        if k == 0 {
            return None;
        }
        let spans: Vec<u32> = (0..k).map(|i| self.span(i).unwrap_or(0)).collect();
        let mut batch = Batch {
            entries: Vec::with_capacity(k),
            by_pres: self.pres_order.drain(..k).collect(),
            rows: Vec::with_capacity(k * BMFF_RECORD_BYTES),
            es_bytes: 0,
        };
        let base = self.base;
        for ((d, p), span) in (base..).zip(self.pending.drain(..k)).zip(spans) {
            batch.entries.push(FrameEntry {
                decode_idx: d,
                pres_idx: p.pres.unwrap_or(d),
                pts: p.pts,
                picture: p.picture,
                rap: rap_kind(p.rap, span),
                leading: p.leading,
                start_lost: false,
            });
            batch.es_bytes += u64::from(p.sample.size);
            p.sample.to_bytes(&mut batch.rows);
        }
        self.base = base + u32::try_from(k).unwrap_or(u32::MAX);
        // Cibles des points de reprise publiés : plus rien à résoudre (tas borné par l'attente).
        let first = self.base;
        self.waiting.retain(|&Reverse((_, d))| d >= first);
        while self.closed.front().is_some_and(|&c| c <= self.base) {
            self.closed.pop_front();
        }
        Some(batch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ma_core::RapKind;

    fn meta(picture: PictureType, rap: RapClass) -> AuMeta {
        AuMeta {
            picture,
            rap,
            reference: picture != PictureType::B,
            ..AuMeta::default()
        }
    }

    fn sample(i: u32, sync: bool) -> BmffSample {
        BmffSample {
            offset: u64::from(i) * 100,
            size: 100,
            sample: i + 1,
            dts_raw: i64::from(i),
            cts_offset: 0,
            period: 0,
            chunk_or_fragment: 1,
            flags: u32::from(sync) | (1 << 16),
            display_fields: 0,
        }
    }

    #[test]
    fn rows_roundtrip_with_flags() {
        let mut s = sample(3, true);
        s.dts_raw = -5;
        s.cts_offset = -7;
        s.set_params(ParamSet::SPS);
        s.display_fields = 3;
        let mut row = Vec::new();
        s.to_bytes(&mut row);
        assert_eq!(row.len(), BMFF_RECORD_BYTES);
        let back = BmffSample::from_bytes(&row).unwrap();
        assert_eq!(back, s);
        assert!(back.sync() && !back.inserted());
        assert_eq!(back.entry(), 1);
        assert!(back.params().contains(ParamSet::SPS));
        assert_eq!(BmffSample::from_bytes(&row[1..]), None);
    }

    /// Plus petit PTS de `pts[from..]` dans une fenêtre de `window` échantillons.
    fn ahead(pts: &[i64], from: usize, window: usize) -> Option<i64> {
        pts.get(from..pts.len().min(from + window))?
            .iter()
            .copied()
            .min()
    }

    /// Résout `pts.len()` échantillons de types `kinds`, fenêtre anticipée de `window`.
    fn feed(b: &mut EntryBuilder, pts: &[i64], kinds: &[(PictureType, RapClass)], window: usize) {
        for (i, (&p, &(pic, rap))) in pts.iter().zip(kinds).enumerate() {
            let i32_ = u32::try_from(i).unwrap();
            b.resolve(
                sample(i32_, i == 0),
                p,
                Some(&meta(pic, rap)),
                true,
                ahead(pts, i + 1, window),
            );
        }
    }

    #[test]
    fn publication_waits_for_a_prefix_closed_in_presentation() {
        // I P B B (présentation : I B B P).
        let pts = [0, 3, 1, 2];
        let kinds = [
            (PictureType::I, RapClass::Idr),
            (PictureType::P, RapClass::None),
            (PictureType::B, RapClass::None),
            (PictureType::B, RapClass::None),
        ];
        let mut b = EntryBuilder::new(Codec::H264);
        for i in 0..4 {
            let (pic, rap) = kinds[i];
            b.resolve(
                sample(u32::try_from(i).unwrap(), i == 0),
                pts[i],
                Some(&meta(pic, rap)),
                true,
                ahead(&pts, i + 1, 16),
            );
            let got = b.take(false).map(|x| x.entries.len());
            assert_eq!(got, [Some(1), None, None, Some(3)][i], "après {i}");
        }
        let mut b = EntryBuilder::new(Codec::H264);
        feed(&mut b, &pts, &kinds, 16);
        let batch = b.take(false).unwrap();
        assert_eq!(batch.by_pres, [0, 2, 3, 1]);
        let pres: Vec<u32> = batch.entries.iter().map(|e| e.pres_idx).collect();
        assert_eq!(pres, [0, 3, 1, 2]);
    }

    /// Durée affichée reprise du flux ; inconnue pour un champ seul en tête (l'autre champ de
    /// l'échantillon n'est pas lu) et sans AU lue.
    #[test]
    fn display_fields_are_unknown_without_a_whole_picture() {
        let shown = |field, display_fields| {
            let m = AuMeta {
                field,
                display_fields,
                ..meta(PictureType::I, RapClass::Idr)
            };
            Some(m)
        };
        let metas = [shown(Field::Frame, 3), shown(Field::Top, 1), None];
        let mut b = EntryBuilder::new(Codec::H264);
        for (i, m) in (0u32..).zip(&metas) {
            b.resolve(sample(i, i == 0), i64::from(i), m.as_ref(), false, None);
        }
        let got: Vec<u8> = b
            .take(true)
            .unwrap()
            .rows
            .chunks(BMFF_RECORD_BYTES)
            .map(|r| BmffSample::from_bytes(r).unwrap().display_fields)
            .collect();
        assert_eq!(got, [3, 0, 0]);
    }

    /// Nouveau codec dans la même période : rangs continus, dernier point d'accès oublié (une image
    /// H.264 n'est pas « de tête » d'après l'IDR de l'autre partie), ordre des PTS encore jugé.
    #[test]
    fn a_codec_restart_keeps_ranks_and_forgets_the_last_rap() {
        let idr = meta(PictureType::I, RapClass::Idr);
        let p = meta(PictureType::P, RapClass::None);
        let mut b = EntryBuilder::new(Codec::Hevc);
        b.resolve(sample(0, true), 10, Some(&idr), false, Some(11));
        b.resolve(sample(1, false), 11, Some(&p), false, Some(5));
        // Le PTS 5 de la suite retient l'image 1 ; la fin de la partie la rend quand même.
        let first = b.take(true).unwrap();
        assert_eq!(first.entries.len(), 2);
        assert_eq!(b.reorder, None);
        b.restart(Codec::H264);
        b.resolve(sample(2, false), 5, Some(&p), false, Some(20));
        b.resolve(sample(3, true), 20, Some(&idr), false, None);
        let e = b.take(true).unwrap().entries;
        assert_eq!(
            e.iter()
                .map(|e| (e.decode_idx, e.pres_idx, e.leading))
                .collect::<Vec<_>>(),
            [(2, 2, Leading::None), (3, 3, Leading::None)]
        );
        assert_eq!(b.reorder, Some(2));
    }

    #[test]
    fn codec_parts_are_continuous_runs() {
        let store = Arc::new(ma_store::Workspace::temporary().unwrap())
            .create_store(ma_store::StoreOptions::default())
            .unwrap();
        let index = BmffIndex::new(0, store);
        index.add_track(Arc::new(TrackConf {
            track_id: 7,
            codec: Codec::H264,
            timescale: 1,
            entries: Vec::new(),
        }));
        // Un seul codec : réponse sans verrou.
        assert_eq!((index.codec_at(7, 3), index.codec_start(7, 3)), (None, 0));
        index.note_codec(7, 10, Codec::Hevc);
        // Partie HEVC sans image : la suite H.264 reste d'un seul tenant.
        index.note_codec(7, 10, Codec::H264);
        assert_eq!(index.codec_start(7, 12), 0);
        index.note_codec(7, 20, Codec::Mpeg2);
        index.note_codec(7, 30, Codec::H264);
        let at = |d| (index.codec_at(7, d).unwrap(), index.codec_start(7, d));
        assert_eq!(at(19), (Codec::H264, 0));
        assert_eq!(at(20), (Codec::Mpeg2, 20));
        assert_eq!(at(29), (Codec::Mpeg2, 20));
        assert_eq!(at(30), (Codec::H264, 30));
        assert_eq!(index.codec_at(8, 0), None);
    }

    /// Discontinuité : l'horloge repart de zéro dans la période 1. Ses images viennent après
    /// celles de la période 0 dans l'ordre de présentation (la fenêtre anticipée, qui voit déjà
    /// des PTS plus petits, n'y change rien), sans constat de réordonnancement ni image de tête.
    #[test]
    fn a_new_period_closes_the_segment_and_restarts_pts() {
        // Période 0 : I(10) P(13) B(11) B(12) ; période 1 : I(0) P(3) B(1) B(2).
        let pts = [10, 13, 11, 12, 0, 3, 1, 2];
        let kinds = [
            (PictureType::I, RapClass::Idr),
            (PictureType::P, RapClass::None),
            (PictureType::B, RapClass::None),
            (PictureType::B, RapClass::None),
            (PictureType::I, RapClass::Idr),
            (PictureType::P, RapClass::None),
            (PictureType::B, RapClass::None),
            (PictureType::B, RapClass::None),
        ];
        let mut b = EntryBuilder::new(Codec::H264);
        for (i, (&p, &(pic, rap))) in pts.iter().zip(&kinds).enumerate() {
            let k = u32::try_from(i).unwrap();
            let mut s = sample(k, rap != RapClass::None);
            s.period = u32::from(i >= 4);
            b.resolve(s, p, Some(&meta(pic, rap)), true, ahead(&pts, i + 1, 16));
        }
        let e = b.take(true).unwrap().entries;
        let pres: Vec<u32> = e.iter().map(|e| e.pres_idx).collect();
        assert_eq!(pres, [0, 3, 1, 2, 4, 7, 5, 6]);
        assert_eq!(b.reorder, None);
        assert!(e.iter().all(|e| e.leading == Leading::None));
    }

    #[test]
    fn leading_pictures_follow_the_presentation_time() {
        // IDR, P, B présentée avant l'IDR suivante… : I(0) P(3) B(1) B(2) I(6) B(4) B(5).
        let pts = [0, 3, 1, 2, 6, 4, 5];
        let open = RapClass::Recovery {
            frame_cnt: 0,
            broken_link: false,
        };
        let kinds = [
            (PictureType::I, RapClass::Idr),
            (PictureType::P, RapClass::None),
            (PictureType::B, RapClass::None),
            (PictureType::B, RapClass::None),
            (PictureType::I, open),
            (PictureType::B, RapClass::None),
            (PictureType::B, RapClass::None),
        ];
        let mut b = EntryBuilder::new(Codec::H264);
        feed(&mut b, &pts, &kinds, 16);
        let e = b.take(true).unwrap().entries;
        let leading: Vec<Leading> = e.iter().map(|e| e.leading).collect();
        let (n, s) = (Leading::None, Leading::Skippable);
        assert_eq!(leading, [n, n, n, n, n, s, s]);
        assert_eq!(
            e[4].rap,
            RapKind::Recovery {
                pres_span: 0,
                broken_link: false,
                exact: true
            }
        );
    }

    #[test]
    fn recovery_span_counts_reference_frames() {
        // I(recovery 2) P P P : R = 3e image (deux images de référence avant elle).
        let pts = [0, 1, 2, 3];
        let rec = RapClass::Recovery {
            frame_cnt: 2,
            broken_link: false,
        };
        let kinds = [
            (PictureType::I, rec),
            (PictureType::P, RapClass::None),
            (PictureType::P, RapClass::None),
            (PictureType::P, RapClass::None),
        ];
        let mut b = EntryBuilder::new(Codec::H264);
        feed(&mut b, &pts, &kinds, 16);
        let e = b.take(false).unwrap().entries;
        assert_eq!(
            e[0].rap,
            RapKind::Recovery {
                pres_span: 2,
                broken_link: false,
                exact: true
            }
        );
    }

    #[test]
    fn inserted_flag_on_every_rap_with_params() {
        let mut b = EntryBuilder::new(Codec::H264);
        let i = |b: &mut EntryBuilder, n: u32, sync, rap, params| {
            b.resolve(
                sample(n, sync),
                i64::from(n),
                Some(&meta(PictureType::I, rap)),
                params,
                Some(i64::from(n) + 1),
            );
        };
        i(&mut b, 0, true, RapClass::Idr, true);
        b.resolve(
            sample(1, false),
            1,
            Some(&meta(PictureType::P, RapClass::None)),
            true,
            Some(2),
        );
        // Point d'accès du flux absent de `stss` : jeux insérés aussi.
        i(&mut b, 2, false, RapClass::Idr, true);
        i(&mut b, 3, true, RapClass::Idr, false);
        let batch = b.take(true).unwrap();
        let rows: Vec<BmffSample> = batch
            .rows
            .chunks(BMFF_RECORD_BYTES)
            .map(|r| BmffSample::from_bytes(r).unwrap())
            .collect();
        assert!(rows[0].inserted() && rows[0].params().contains(ParamSet::SPS));
        assert!(!rows[1].inserted());
        assert!(rows[2].inserted());
        assert!(!rows[3].inserted());
    }

    /// Ruling 19 : l'état en attente reste borné, quel que soit le nombre d'échantillons (flux à
    /// images B, et fichier anormal dont la 1re image a le plus grand PTS).
    #[test]
    fn pending_state_is_bounded() {
        let n = 200_000usize;
        let gop = [0i64, 3, 1, 2];
        let kinds_of = |i: usize| match i % 4 {
            0 => (
                PictureType::I,
                if i.is_multiple_of(64) {
                    RapClass::Idr
                } else {
                    RapClass::None
                },
            ),
            1 => (PictureType::P, RapClass::None),
            _ => (PictureType::B, RapClass::None),
        };
        let pts: Vec<i64> = (0..n)
            .map(|i| i64::try_from(i / 4 * 4).unwrap() + gop[i % 4])
            .collect();
        let mut b = EntryBuilder::new(Codec::H264);
        let mut peak = 0;
        let mut published = 0;
        for i in 0..n {
            let (pic, rap) = kinds_of(i);
            b.resolve(
                sample(u32::try_from(i).unwrap(), false),
                pts[i],
                Some(&meta(pic, rap)),
                true,
                ahead(&pts, i + 1, 64),
            );
            if i.is_multiple_of(1000)
                && let Some(x) = b.take(false)
            {
                published += x.entries.len();
            }
            peak = peak.max(b.state_bytes());
        }
        published += b.take(true).map_or(0, |x| x.entries.len());
        assert_eq!(published, n);
        assert!(peak < 1 << 20, "{peak} octets en attente");
        assert!(b.reorder.is_none());
        // 1re image au PTS le plus grand : segment fermé d'office à MAX_PENDING, constat.
        let mut pts = pts;
        pts[0] = i64::MAX;
        let mut b = EntryBuilder::new(Codec::H264);
        let mut peak = 0;
        for i in 0..20_000 {
            let (pic, rap) = kinds_of(i);
            b.resolve(
                sample(u32::try_from(i).unwrap(), false),
                pts[i],
                Some(&meta(pic, rap)),
                true,
                ahead(&pts, i + 1, 64),
            );
            if i.is_multiple_of(1000) {
                let _ = b.take(false);
            }
            peak = peak.max(b.pending());
        }
        assert!(peak <= MAX_PENDING + 1000, "{peak} entrées en attente");
        assert_eq!(b.reorder, Some(u32::try_from(MAX_PENDING - 1).unwrap()));
    }

    /// I-new-1 : un point de reprise sur chaque image non de référence (R jamais atteinte) ne
    /// fait pas croître le tas des cibles au-delà de l'attente.
    #[test]
    fn recovery_heap_is_pruned() {
        let rec = RapClass::Recovery {
            frame_cnt: 1,
            broken_link: false,
        };
        let mut b = EntryBuilder::new(Codec::H264);
        let mut peak = 0;
        let n = 200_000u32;
        for i in 0..n {
            b.resolve(
                sample(i, false),
                i64::from(i),
                Some(&meta(PictureType::B, rec)),
                true,
                Some(i64::from(i) + 1),
            );
            if i.is_multiple_of(1000) {
                let _ = b.take(false);
            }
            peak = peak.max(b.state_bytes());
        }
        assert!(peak < 1 << 20, "{peak} octets en attente");
    }

    /// M-new-1 : PTS tous égaux : segments fermés au fil de l'eau, sans constat d'ordre.
    #[test]
    fn equal_pts_close_segments() {
        let mut b = EntryBuilder::new(Codec::H264);
        for i in 0..10u32 {
            b.resolve(
                sample(i, i == 0),
                0,
                Some(&meta(PictureType::P, RapClass::None)),
                true,
                Some(0),
            );
        }
        let batch = b.take(false).expect("lot avant la fin");
        assert_eq!(batch.entries.len(), 10);
        let pres: Vec<u32> = batch.entries.iter().map(|e| e.pres_idx).collect();
        assert_eq!(pres, (0..10).collect::<Vec<u32>>());
        assert!(b.reorder.is_none());
    }

    /// PTS répétés en présentation (raccord d'une concaténation : dernière image d'un tour et 1re
    /// du suivant au même instant ; `mp4_long`) : clés uniques et croissantes (R20), ordre de
    /// décodage à égalité ; un PTS en recul n'est pas touché.
    #[test]
    fn repeated_pts_get_unique_increasing_keys() {
        // I(0) P(3) B(1) B(2) | I(3) P(6) B(4) B(5) : 3 répété au raccord.
        let pts = [0, 3, 1, 2, 3, 6, 4, 5];
        let kinds = [
            (PictureType::I, RapClass::Idr),
            (PictureType::P, RapClass::None),
            (PictureType::B, RapClass::None),
            (PictureType::B, RapClass::None),
            (PictureType::I, RapClass::Idr),
            (PictureType::P, RapClass::None),
            (PictureType::B, RapClass::None),
            (PictureType::B, RapClass::None),
        ];
        for window in [2, 16] {
            let mut b = EntryBuilder::new(Codec::H264);
            feed(&mut b, &pts, &kinds, window);
            let e = b.take(true).unwrap().entries;
            let mut by_pres: Vec<(u32, i64)> = e.iter().map(|e| (e.pres_idx, e.pts)).collect();
            by_pres.sort_unstable();
            let keys: Vec<i64> = by_pres.iter().map(|&(_, k)| k).collect();
            assert_eq!(keys, [0, 1, 2, 3, 4, 5, 6, 7], "fenêtre {window}");
            // Décodage 1 (P, PTS 3) avant décodage 4 (I, PTS 3).
            assert_eq!((e[1].pres_idx, e[4].pres_idx), (3, 4));
            assert_eq!(b.reorder, None);
        }
        // Trois PTS égaux de suite, puis un PTS que la dernière clé a rattrapé.
        let mut b = EntryBuilder::new(Codec::H264);
        for (i, p) in [0i64, 0, 0, 2, 10].into_iter().enumerate() {
            let next = [0i64, 0, 0, 2, 10].get(i + 1).copied();
            b.resolve(
                sample(u32::try_from(i).unwrap(), i == 0),
                p,
                Some(&meta(PictureType::P, RapClass::None)),
                true,
                next,
            );
        }
        let keys: Vec<i64> = b
            .take(true)
            .unwrap()
            .entries
            .iter()
            .map(|e| e.pts)
            .collect();
        assert_eq!(keys, [0, 1, 2, 3, 10]);
    }

    /// M-new-3 : au plafond, un point de reprise dont R est vue (segment de R pas encore fermé)
    /// n'est pas compté comme coupé.
    #[test]
    fn known_recovery_not_cut_at_cap() {
        let rec = RapClass::Recovery {
            frame_cnt: 1,
            broken_link: false,
        };
        let mut b = EntryBuilder::new(Codec::H264);
        let cap = u32::try_from(MAX_PENDING).unwrap();
        // d0 : point de reprise (PTS 0, référence : R = d1), d1 : P de PTS énorme (son segment
        // reste ouvert jusqu'au plafond).
        for i in 0..cap {
            let (pic, rap, pts) = match i {
                0 => (PictureType::I, rec, 0),
                1 => (PictureType::P, RapClass::None, 1_000_000_000),
                _ => (PictureType::P, RapClass::None, i64::from(i)),
            };
            b.resolve(
                sample(i, false),
                pts,
                Some(&meta(pic, rap)),
                true,
                Some(i64::from(i) + 1),
            );
        }
        assert_eq!(b.pending(), MAX_PENDING);
        let _ = b.take(false);
        assert!(b.cut.is_empty(), "{:?}", b.cut);
        let e = b.take(true).unwrap().entries;
        assert!(matches!(e[0].rap, RapKind::Recovery { pres_span, .. } if pres_span == cap - 1));
    }
}
