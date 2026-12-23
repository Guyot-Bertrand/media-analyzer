//! Index d'un fichier BMFF non fragmenté, construit **à partir des tables** (PERF.MP4.OPEN.01) :
//! une table d'images ([`FrameIndex`], ligne de détail [`BmffSample`]) par piste vidéo, publiée
//! pendant l'indexation, détail en base (`Store::put_frames`, piste = `track_ID`).
//!
//! - **Ordres** : ordre de décodage = ordre des échantillons ; `FrameEntry::pts` est l'instant de
//!   présentation dans l'horloge commune (`Timeline::common`, liste d'édition comprise), connu
//!   de tous les échantillons dès la lecture des tables : le rang de présentation est le rang du
//!   PTS (à égalité, l'ordre de décodage). Aucune entrée n'est sans instant.
//! - **Publication** : un préfixe de l'ordre de décodage fermé en présentation (ses rangs de
//!   présentation sont exactement `[0, n)`, comme l'index TS), jamais au-delà d'un point de
//!   reprise non résolu.
//! - **Type d'image, point d'accès, images de tête** : de l'analyse des têtes par le découpeur
//!   de `ma-es` ([`EntryBuilder::resolve`]), comme pour un TS : RAP par `ma_es::rap_kind` ;
//!   images de tête HEVC d'après le type de NAL, H.264 et MPEG-2 d'après le PTS (non RAP
//!   présentée avant le dernier RAP) ; `Recovery` : `pres_span = pres(R) − pres(RAP)`, R étant
//!   la 1re AU à partir du RAP telle que [RAP, R) compte `recovery_frame_cnt` AU de référence
//!   (borné à 256) ; sans R à la fin, jusqu'à la dernière image ; au plafond de l'attente
//!   ([`MAX_PENDING`] entrées) fenêtre non résolue (`u32::MAX`) et message
//!   `es-recovery-unresolved`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::Duration;

use ma_core::{Codec, FrameEntry, Leading, PictureType, Progress, Signal};
use ma_es::{AuMeta, NalLeading, ParamSet, RapClass, rap_kind};
use ma_store::{Detail, FrameIndex, ReadLane, Store, StoreError};

use super::head::EntryConf;

/// Octets d'une ligne de détail en base ([`BmffSample`] sérialisé, petit-boutiste).
pub const BMFF_RECORD_BYTES: usize = 40;

/// Entrées en attente au plus (un `Recovery` non résolu retient les suivantes).
pub(crate) const MAX_PENDING: usize = 4096;
/// `recovery_frame_cnt` pris en compte au plus.
const MAX_RECOVERY_FRAMES: u32 = 256;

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
/// lecture de l'AU et l'analyse des têtes à l'indexation voient les mêmes octets) ; bit 3, sous-titres CEA-608/708 ; bits 8 à 15, unités de paramètres portées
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
    /// Période (0 pour un fichier non fragmenté).
    pub period: u32,
    /// Morceau (`stco`) ou fragment de l'échantillon, à partir de 1.
    pub chunk_or_fragment: u32,
    pub flags: u32,
}

impl BmffSample {
    pub const SYNC: u32 = 1;
    pub const ENCRYPTED: u32 = 1 << 1;
    pub const INSERTED: u32 = 1 << 2;
    pub const CAPTIONS: u32 = 1 << 3;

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
        let (flags, _) = rest.split_first_chunk::<4>()?;
        Some(BmffSample {
            offset: u64::from_le_bytes(*offset),
            size: u32::from_le_bytes(*size),
            sample: u32::from_le_bytes(*sample),
            dts_raw: i64::from_le_bytes(*dts),
            cts_offset: i32::from_le_bytes(*cts),
            period: u32::from_le_bytes(*period),
            chunk_or_fragment: u32::from_le_bytes(*chunk),
            flags: u32::from_le_bytes(*flags),
        })
    }
}

/// Piste vidéo indexée : codec, timescale, entrées d'échantillon (rang = index − 1).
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
    }
}

/// Table d'une piste vidéo.
#[derive(Debug)]
struct TrackState {
    conf: Arc<TrackConf>,
    frames: FrameIndex,
    /// Octets des échantillons publiés.
    es_bytes: u64,
}

#[derive(Debug)]
struct Shared {
    tracks: Vec<TrackState>,
    progress: Progress,
}

/// Index d'un fichier BMFF, lisible pendant son indexation (voir le module) ; un
/// `Arc<BmffIndex>` garde la base.
#[derive(Debug)]
pub struct BmffIndex {
    store: Arc<Store>,
    inner: RwLock<Shared>,
    ended: AtomicBool,
    /// Réveil des attentes, notifié après chaque publication et à la fin de la passe.
    pub(crate) changed: Signal,
}

impl BmffIndex {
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
            }),
            ended: AtomicBool::new(false),
            changed: Signal::new(),
        }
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

    /// Pistes vidéo connues : `track_ID` et codec, dans l'ordre du `moov`.
    #[must_use]
    pub fn videos(&self) -> Vec<(u32, Codec)> {
        self.read()
            .tracks
            .iter()
            .map(|t| (t.conf.track_id, t.conf.codec))
            .collect()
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

    /// Ajoute une piste vidéo (table vide).
    pub(crate) fn add_track(&self, conf: Arc<TrackConf>) {
        let track = conf.track_id;
        self.write().tracks.push(TrackState {
            conf,
            frames: FrameIndex::new(track, BMFF_RECORD_BYTES),
            es_bytes: 0,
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
    frame_cnt: u32,
    capped: bool,
    refs: u32,
    /// `decode_idx` de R une fois vue.
    r: Option<u32>,
}

/// Entrée résolue (type d'image lu), en attente de publication.
#[derive(Debug, Clone, Copy)]
struct Ready {
    sample: BmffSample,
    pts: i64,
    pres: u32,
    picture: PictureType,
    rap: RapClass,
    leading: Leading,
    recovery: Option<Recovery>,
    /// `pres_span` forcé (fenêtre non résolue au plafond).
    forced: Option<u32>,
}

/// Construction des entrées d'une piste vidéo (voir le module). Les échantillons sont donnés
/// d'avance avec leur PTS ; les métadonnées d'AU arrivent dans l'ordre de décodage.
pub(crate) struct EntryBuilder {
    codec: Codec,
    /// PTS (horloge commune) et rang de présentation de chaque échantillon.
    pts: Vec<i64>,
    pres: Vec<u32>,
    /// `decode_idx` de chaque rang de présentation.
    dec_of_pres: Vec<u32>,
    /// Entrées résolues non publiées, à partir de `base`.
    ready: Vec<Ready>,
    base: u32,
    /// Rangs de présentation déjà publiés.
    pres_published: u32,
    /// Plus grand rang de présentation des entrées résolues.
    max_pres: Option<u32>,
    /// Fins de préfixes fermés en présentation (`n` : `{0..n}` en décodage = `{0..n}` en
    /// présentation), croissantes, au-delà de `base`.
    closed: Vec<u32>,
    /// Dernier RAP (PTS, images de tête décodables).
    last_rap: Option<(i64, bool)>,
    /// Points de reprise coupés par le plafond, à signaler : `(decode_idx, frames)`.
    pub(crate) cut: Vec<(u32, u32)>,
}

impl EntryBuilder {
    pub(crate) fn new(codec: Codec, pts: Vec<i64>) -> EntryBuilder {
        let n = pts.len();
        let mut order: Vec<u32> = (0..u32::try_from(n).unwrap_or(u32::MAX)).collect();
        order.sort_by_key(|&d| (pts[d as usize], d));
        let mut pres = vec![0u32; n];
        for (p, &d) in (0u32..).zip(&order) {
            pres[d as usize] = p;
        }
        EntryBuilder {
            codec,
            pts,
            pres,
            dec_of_pres: order,
            ready: Vec::new(),
            base: 0,
            pres_published: 0,
            max_pres: None,
            closed: Vec::new(),
            last_rap: None,
            cut: Vec::new(),
        }
    }

    /// Échantillons de la piste.
    pub(crate) fn len(&self) -> usize {
        self.pts.len()
    }

    /// Entrées résolues jusqu'ici (rang de la prochaine).
    pub(crate) fn resolved(&self) -> u32 {
        self.base
            .saturating_add(u32::try_from(self.ready.len()).unwrap_or(u32::MAX))
    }

    /// Résout l'échantillon suivant (`decode_idx = resolved()`), de détail `sample` (drapeaux de
    /// l'index posés ici) et de métadonnées d'AU `meta` (`None` : aucune AU ne commence dans
    /// sa tête, image P non RAP). `params_available` : l'entrée a des jeux, insérés devant un
    /// échantillon synchrone.
    pub(crate) fn resolve(
        &mut self,
        mut sample: BmffSample,
        meta: Option<&AuMeta>,
        params_available: bool,
    ) {
        let d = self.resolved();
        let i = d as usize;
        let meta = meta.copied().unwrap_or_default();
        let pts = self.pts[i];
        let pres = self.pres[i];
        let reference = meta.reference;
        // Points de reprise en attente : celui-ci compte s'il n'a pas encore son R.
        for r in &mut self.ready {
            if let Some(rc) = r.recovery.as_mut()
                && rc.r.is_none()
            {
                if rc.refs >= rc.frame_cnt {
                    rc.r = Some(d);
                } else {
                    rc.refs += u32::from(reference);
                }
            }
        }
        let recovery = match meta.rap {
            RapClass::Recovery { frame_cnt, .. } => {
                let mut rc = Recovery {
                    frame_cnt: frame_cnt.min(MAX_RECOVERY_FRAMES),
                    capped: frame_cnt > MAX_RECOVERY_FRAMES,
                    refs: 0,
                    r: None,
                };
                if rc.frame_cnt == 0 {
                    rc.r = Some(d);
                } else {
                    rc.refs = u32::from(reference);
                }
                Some(rc)
            }
            _ => None,
        };
        let leading = self.leading(&meta, pts);
        if sample.sync() && params_available {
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
        if meta.captions {
            sample.flags |= BmffSample::CAPTIONS;
        }
        self.ready.push(Ready {
            sample,
            pts,
            pres,
            picture: meta.picture,
            rap: meta.rap,
            leading,
            recovery,
            forced: None,
        });
        let max = self.max_pres.map_or(pres, |m| m.max(pres));
        self.max_pres = Some(max);
        if max == d {
            self.closed.push(d + 1);
        }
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

    /// Nombre d'entrées publiables : préfixe fermé en présentation, avant le 1er point de
    /// reprise non résolu ; tout en fin de piste (`all`). Au plafond de l'attente, les points de
    /// reprise non résolus sont forcés (`cut`).
    fn publishable(&mut self, all: bool) -> usize {
        if all {
            let total = self.pres.len();
            for r in &mut self.ready {
                if let Some(rc) = r.recovery
                    && rc.r.is_none()
                {
                    // Sans R : jusqu'à la dernière image présentée.
                    let last = u32::try_from(total.saturating_sub(1)).unwrap_or(u32::MAX);
                    r.forced = Some(if rc.capped {
                        u32::MAX
                    } else {
                        last.saturating_sub(r.pres)
                    });
                }
            }
            return self.ready.len();
        }
        if self.ready.len() >= MAX_PENDING {
            for k in 0..self.ready.len() {
                let r = &mut self.ready[k];
                if let Some(rc) = r.recovery
                    && rc.r.is_none()
                    && r.forced.is_none()
                {
                    r.forced = Some(u32::MAX);
                    let frames = u32::try_from(self.ready.len() - k).unwrap_or(u32::MAX);
                    self.cut
                        .push((self.base + u32::try_from(k).unwrap_or(u32::MAX), frames));
                }
            }
        }
        let blocked = self
            .ready
            .iter()
            .position(|r| r.recovery.is_some_and(|rc| rc.r.is_none()) && r.forced.is_none())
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

    /// Lot publiable (voir [`Self::publishable`]) ; `None` s'il est vide.
    pub(crate) fn take(&mut self, all: bool) -> Option<Batch> {
        let k = self.publishable(all);
        if k == 0 {
            return None;
        }
        let mut batch = Batch {
            entries: Vec::with_capacity(k),
            by_pres: Vec::new(),
            rows: Vec::with_capacity(k * BMFF_RECORD_BYTES),
            es_bytes: 0,
        };
        let base = self.base;
        let drained: Vec<Ready> = self.ready.drain(..k).collect();
        for (d, r) in (base..).zip(&drained) {
            let span = match (r.forced, r.recovery) {
                (Some(f), _) => f,
                (None, Some(rc)) if rc.capped => u32::MAX,
                (None, Some(rc)) => {
                    rc.r.map_or(0, |rr| self.pres[rr as usize].saturating_sub(r.pres))
                }
                (None, None) => 0,
            };
            batch.entries.push(FrameEntry {
                decode_idx: d,
                pres_idx: r.pres,
                pts: r.pts,
                picture: r.picture,
                rap: rap_kind(r.rap, span),
                leading: r.leading,
            });
            batch.es_bytes += u64::from(r.sample.size);
            r.sample.to_bytes(&mut batch.rows);
        }
        self.base = base + u32::try_from(k).unwrap_or(u32::MAX);
        // Le lot finit sur un préfixe fermé (ou à la fin) : les rangs de présentation
        // `[pres_published, base)` sont complets.
        let upto = self.base;
        let from = self.pres_published;
        batch
            .by_pres
            .extend_from_slice(&self.dec_of_pres[from as usize..upto as usize]);
        self.pres_published = upto;
        self.closed.retain(|&c| c > self.base);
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
        }
    }

    #[test]
    fn rows_roundtrip_with_flags() {
        let mut s = sample(3, true);
        s.dts_raw = -5;
        s.cts_offset = -7;
        s.set_params(ParamSet::SPS);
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

    #[test]
    fn publication_waits_for_a_prefix_closed_in_presentation() {
        // I P B B (présentation : I B B P).
        let pts = vec![0, 3, 1, 2];
        let mut b = EntryBuilder::new(Codec::H264, pts);
        b.resolve(
            sample(0, true),
            Some(&meta(PictureType::I, RapClass::Idr)),
            true,
        );
        assert_eq!(b.take(false).unwrap().entries.len(), 1);
        b.resolve(
            sample(1, false),
            Some(&meta(PictureType::P, RapClass::None)),
            true,
        );
        assert!(b.take(false).is_none());
        b.resolve(
            sample(2, false),
            Some(&meta(PictureType::B, RapClass::None)),
            true,
        );
        assert!(b.take(false).is_none());
        b.resolve(
            sample(3, false),
            Some(&meta(PictureType::B, RapClass::None)),
            true,
        );
        let batch = b.take(false).unwrap();
        assert_eq!(batch.entries.len(), 3);
        assert_eq!(batch.by_pres, [2, 3, 1]);
        let pres: Vec<u32> = batch.entries.iter().map(|e| e.pres_idx).collect();
        assert_eq!(pres, [3, 1, 2]);
    }

    #[test]
    fn leading_pictures_follow_the_presentation_time() {
        // IDR, P, B présentée avant l'IDR suivante… : I(0) P(3) B(1) B(2) I(6) B(4) B(5).
        let pts = vec![0, 3, 1, 2, 6, 4, 5];
        let mut b = EntryBuilder::new(Codec::H264, pts);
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
        for (i, (p, r)) in (0u32..).zip(kinds) {
            b.resolve(sample(i, i == 0), Some(&meta(p, r)), true);
        }
        let e = b.take(true).unwrap().entries;
        let leading: Vec<Leading> = e.iter().map(|e| e.leading).collect();
        let (n, s) = (Leading::None, Leading::Skippable);
        assert_eq!(leading, [n, n, n, n, n, s, s]);
        assert_eq!(
            e[4].rap,
            RapKind::Recovery {
                pres_span: 0,
                broken_link: false
            }
        );
    }

    #[test]
    fn inserted_flag_on_sync_samples_with_params_only() {
        let mut b = EntryBuilder::new(Codec::H264, vec![0, 1, 2]);
        b.resolve(
            sample(0, true),
            Some(&meta(PictureType::I, RapClass::Idr)),
            true,
        );
        b.resolve(
            sample(1, false),
            Some(&meta(PictureType::P, RapClass::None)),
            true,
        );
        b.resolve(
            sample(2, false),
            Some(&meta(PictureType::I, RapClass::Idr)),
            false,
        );
        let batch = b.take(true).unwrap();
        let rows: Vec<BmffSample> = batch
            .rows
            .chunks(BMFF_RECORD_BYTES)
            .map(|r| BmffSample::from_bytes(r).unwrap())
            .collect();
        assert!(rows[0].inserted() && rows[0].params().contains(ParamSet::SPS));
        assert!(!rows[1].inserted());
        assert!(!rows[2].inserted());
    }
}
