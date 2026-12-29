//! Flux élémentaire vidéo brut (H.264, HEVC, MPEG-2 sans conteneur, STRUCT.OPEN.03) ouvert sur
//! sa base de travail : index construit en un passage du découpeur de `ma-es` (fil `ma-index`),
//! table compacte en mémoire, détail en base ([`Store::put_frames`], piste [`ES_TRACK`]).
//!
//! # Ordre de décodage, pas d'horodatage (spec M2b §10.2)
//!
//! Un ES brut ne porte aucun PTS, et l'index n'en calcule pas (ni POC ni PTS synthétique) : les
//! images sont rangées en **ordre de décodage** (`pres_idx = decode_idx`) et la source le dit
//! ([`AuSource::pts_order`] rend [`PtsOrder::Decode`]). [`FrameEntry::pts`] vaut
//! `decode_idx × ES_PTS_STEP` : c'est une **clé d'identification interne** (contrat R20 :
//! unique, strictement croissante), jamais un horodatage à présenter ; le détail
//! ([`EsAuInfo`]) ne porte ni PTS ni DTS.
//!
//! # Règles de l'index (C22)
//!
//! - **RAP** : `ma_es::rap_kind`, correspondance partagée avec l'index TS.
//! - **`Recovery`** : R est la 1re AU, à partir du RAP, telle que [RAP, R) compte
//!   `recovery_frame_cnt` AU de référence (borné à 256) ; `pres_span = R − RAP`, compté en ordre
//!   de décodage. L'entrée attend R pour être publiée ; sans R à la fin du flux, ou au plafond de
//!   l'attente (4 096 entrées, contrôlé à chaque AU), ou si `recovery_frame_cnt` dépasse 256, la
//!   fenêtre est non résolue : `pres_span = u32::MAX` (jamais un départ suffisant, `start_for`
//!   recule). Au plafond de l'attente, le message `es-recovery-unresolved` (image du point de
//!   reprise, `frames` = nombre d'entrées retenues jusqu'à la dernière vue) le signale.
//!
//!   HEVC : R se cherche par POC, et la fenêtre va jusqu'à la dernière image sortie avant R,
//!   même décodée après elle (`ma_es::DecodeOrderSearch`).
//!
//!   **Limite (spec §10.2, H.264, sans POC)** : H.264 définit le point de reprise en ordre de
//!   **sortie** (les images qui suivent R en sortie sont correctes) ; ici, faute d'ordre de
//!   présentation, l'intervalle est compté en ordre de **décodage**. Une image décodée après R
//!   mais sortie avant elle peut donc être tenue pour correcte alors qu'elle ne l'est pas
//!   (cas de `recovery_frame_cnt` > 0 avec réordonnancement ; x264 écrit 0).
//! - **Images de tête** : HEVC, d'après le type de NAL (RASL ⇒ `Skippable`, RADL ⇒
//!   `Decodable`). H.264 et MPEG-2, sans PTS : les images B qui suivent un RAP en ordre de
//!   décodage, avant toute image I ou P, sont tenues pour des images de tête (`Decodable` après
//!   une `Idr` ou une `Intra` de GOP fermé, `Skippable` sinon). C'est la règle exacte de MPEG-2
//!   (une B précède en présentation la dernière ancre décodée) ; en H.264 c'est une prudence :
//!   une B non de tête ainsi marquée fait seulement repartir le décodage du RAP précédent, alors
//!   qu'une image de tête non marquée serait décodée sans ses références.
//! - **Champs** : deux AU consécutives et contiguës `Top`/`Bottom` complémentaires (H.264 : même
//!   `frame_num`) forment une entrée (`fields = 2`), comme dans l'index TS.
//!
//! # Base de travail et abandon
//!
//! Comme `ma_ts::TsFile` : la base fournie à [`EsFile::start`] appartient à l'appelant ; `Drop`
//! annule l'indexation **sans attendre** son fil et ne supprime jamais la base ;
//! [`EsFile::abandon`] la supprime tout de suite (`Store::discard`, qui arrête aussi le fil).
//! Comme une `TsAuSource`, une [`EsAuSource`] garde la base vivante (référence à la base, par son
//! index) : le fichier lâché, ses sources restent lisibles. Seul l'abandon explicite
//! (`abandon`, `MediaFile::close`) la supprime sous elles : la table compacte reste lisible mais
//! le détail validé ne l'est plus (`StoreError::Discarded`).
//!
//! # Source
//!
//! La ressource lue est toute [`Source`] (fichier, ressource HTTP, source segmentée), par un
//! cache de blocs réglé selon sa localité. Son état constaté (modifiée, tronquée,
//! [`SourceHealth`]) est partagé par le fichier, ses sources d'AU et le contrôle de fin de
//! l'indexation.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use ma_core::{
    AuReadError, AuSource, Codec, Family, FrameEntry, Leading, Message, MessageSink, Param,
    PictureType, Progress, PtsOrder, Severity, Signal,
};
use ma_es::{
    AuBoundary, AuEnds, AuFramer, DecodeOrderSearch, EsEvent, Field, FramerOptions, NalLeading,
    ParamSet, Poc, RapClass, SyntaxLevel, rap_kind,
};
use ma_io::{BlockCache, CacheConfig, IoError, ReadAt, Source, SourceHealth};
use ma_store::{
    Detail, FrameIndex, ReadLane, RunId, RunKind, RunReporter, RunStatus, Store, StoreError,
    StoreSink,
};
use ma_ts::{BytePos, IndexError, MAX_AU_BYTES, SyntaxEvents, io_read_error, store_read_error};

use crate::messages::RECOVERY_UNRESOLVED;
use crate::syntax::SyntaxAccess;

/// Identifiant de la piste vidéo d'un ES brut (piste unique ; dans la base, `frames.track`).
pub const ES_TRACK: u32 = 0;

/// Pas de la clé interne [`FrameEntry::pts`] d'un ES brut : `pts = decode_idx × ES_PTS_STEP`
/// (voir la documentation du module : jamais un horodatage).
pub const ES_PTS_STEP: i64 = 3600;

/// Octets d'une ligne de détail en base ([`EsAuInfo`] sérialisé, petit-boutiste).
pub const ES_RECORD_BYTES: usize = 25;

/// Lectures de l'indexeur : blocs de 1 Mio ; publication à chaque bloc.
const READ_BLOCK: usize = 1 << 20;
/// Octets poussés au plus par appel au découpeur, dont la file d'événements (4 096) est vidée
/// après chaque `push` : 128 unités au plus, d'au moins 4 octets, de 16 fautes au plus chacune.
/// Cela ne borne pas les événements qu'une AU H.264 ou HEVC retient jusqu'à sa 1re tranche
/// (jeux distincts avant la 1re image, en nombre quelconque) : la file peut alors déborder,
/// et le nombre d'événements perdus est signalé en fin de flux (`syn-events-lost`, déclaré par
/// `ma_es::MESSAGES`).
const PUSH_BLOCK: usize = 512;
/// Entrées en attente au plus (un `Recovery` non résolu retient les suivantes).
const MAX_PENDING: usize = 4096;
pub(crate) const PANICKED: IoError = IoError::InvalidData(IoError::INDEX_PANIC);
const OUT_OF_INDEX: &str = "au-out-of-index";
pub(crate) const AU_TOO_LARGE: &str = "es-au-too-large";
/// Sous-famille des messages de l'index d'un ES brut.
const SUB_FAMILY: &str = "index";

/// Unités de paramètres dans l'ordre de leurs bits (sérialisation de [`ParamSet`]).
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
const FLAG_CAPTIONS: u8 = 1;
const FLAG_END_OF_SEQ: u8 = 2;
const FLAG_END_OF_STREAM: u8 = 4;

/// Détail d'une entrée d'ES brut (une AU, ou une paire de champs). Ni PTS ni DTS : voir la
/// documentation du module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EsAuInfo {
    /// Premier octet de l'entrée dans le fichier (code de début compris).
    pub start: u64,
    /// Fin exclusive (début de l'AU suivante : octets nuls de fin compris).
    pub end: u64,
    /// `end − start`.
    pub size: u32,
    pub params: ParamSet,
    /// Type de NAL de la 1re tranche (0 pour MPEG-2).
    pub nal_type: u8,
    /// 1, ou 2 pour une paire de champs.
    pub fields: u8,
    /// Sous-titres CEA-608/708 présents (`AuMeta::captions`, d'un des champs).
    pub captions: bool,
    /// Fins de séquence et de flux (`AuMeta::ends`, d'un des champs).
    pub ends: AuEnds,
    /// Durée affichée en trames (`AuMeta::display_fields`, somme de deux champs) ; 0 : inconnue.
    pub display_fields: u8,
}

impl EsAuInfo {
    /// Ligne de détail ([`ES_RECORD_BYTES`] octets) ajoutée à `out`.
    fn to_bytes(self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.start.to_le_bytes());
        out.extend_from_slice(&self.end.to_le_bytes());
        out.extend_from_slice(&self.size.to_le_bytes());
        let params = PARAM_BITS
            .iter()
            .enumerate()
            .filter(|(_, p)| self.params.contains(**p))
            .fold(0u8, |acc, (i, _)| acc | (1 << i));
        let flags = [
            (self.captions, FLAG_CAPTIONS),
            (self.ends.end_of_seq, FLAG_END_OF_SEQ),
            (self.ends.end_of_stream, FLAG_END_OF_STREAM),
        ]
        .into_iter()
        .filter(|&(on, _)| on)
        .fold(0, |acc, (_, bit)| acc | bit);
        out.extend_from_slice(&[
            params,
            self.nal_type,
            self.fields,
            flags,
            self.display_fields,
        ]);
    }

    /// Inverse de [`EsAuInfo::to_bytes`] ; `None` si la ligne n'a pas la bonne taille.
    fn from_bytes(row: &[u8]) -> Option<EsAuInfo> {
        let row: &[u8; ES_RECORD_BYTES] = row.try_into().ok()?;
        let (start, rest) = row.split_first_chunk::<8>()?;
        let (end, rest) = rest.split_first_chunk::<8>()?;
        let (size, rest) = rest.split_first_chunk::<4>()?;
        let &[bits, nal_type, fields, flags, display_fields] = rest else {
            return None;
        };
        let mut params = ParamSet::EMPTY;
        for (i, p) in PARAM_BITS.iter().enumerate() {
            if bits & (1 << i) != 0 {
                params.insert(*p);
            }
        }
        Some(EsAuInfo {
            start: u64::from_le_bytes(*start),
            end: u64::from_le_bytes(*end),
            size: u32::from_le_bytes(*size),
            params,
            nal_type,
            fields,
            captions: flags & FLAG_CAPTIONS != 0,
            ends: AuEnds {
                end_of_seq: flags & FLAG_END_OF_SEQ != 0,
                end_of_stream: flags & FLAG_END_OF_STREAM != 0,
            },
            display_fields,
        })
    }
}

// ------------------------------------------------------------------ construction de l'index

/// Point de reprise en attente de son image R.
#[derive(Debug, Clone, Copy)]
struct Recovery {
    /// Recherche de la fin de la fenêtre ; `capped` : fenêtre non résolue (`pres_span = u32::MAX`).
    search: DecodeOrderSearch,
    /// Coupé sans R (fin de flux ou plafond de l'attente) : fenêtre non résolue aussi.
    forced: bool,
    /// Images de la fenêtre (ordre de décodage), une fois sa fin certaine : `R − RAP`, ou plus si
    /// des images sorties avant R la suivent.
    span: Option<u32>,
}

impl Recovery {
    /// Prend en compte l'AU à `offset` AU du RAP.
    fn see(&mut self, offset: u32, reference: bool, poc: Option<Poc>) {
        if self.span.is_none() {
            self.span = self.search.see(offset, reference, poc);
        }
    }
}

/// Entrée vue, pas encore publiée.
#[derive(Debug, Clone, Copy)]
struct Pending {
    info: EsAuInfo,
    picture: PictureType,
    rap: RapClass,
    leading: Leading,
    recovery: Option<Recovery>,
}

/// Entrées à publier : table compacte et lignes de détail.
#[derive(Debug, Default)]
struct Batch {
    entries: Vec<FrameEntry>,
    rows: Vec<u8>,
    /// Octets des entrées du lot.
    es_bytes: u64,
}

/// Construit les entrées en ordre de décodage (voir la documentation du module).
struct EsBuilder {
    codec: Codec,
    held: Option<AuBoundary>,
    pending: Vec<Pending>,
    /// `decode_idx` de `pending[0]`.
    base: u32,
    /// Positions dans `pending` des points de reprise non résolus, croissantes.
    unresolved: Vec<usize>,
    /// H.264, MPEG-2 : depuis le dernier RAP, seules des images B ont suivi ; `Some(vrai)` si
    /// ses images de tête sont décodables.
    leading_run: Option<bool>,
    /// Points de reprise non résolus coupés par le plafond de l'attente, à signaler
    /// (`es-recovery-unresolved`) : `(decode_idx, pres_span retenu)`.
    cut: Vec<(u32, u32)>,
    /// Événements de syntaxe en attente de leur entrée (`ma_ts::SyntaxEvents` : rattachement
    /// à la 1re entrée dont la fin dépasse leur offset, même règle que l'index TS).
    events: SyntaxEvents,
}

/// `b` est le champ complémentaire de `a`, qu'il suit immédiatement.
fn pairs(codec: Codec, a: &AuBoundary, b: &AuBoundary) -> bool {
    let opposite = matches!(
        (a.meta.field, b.meta.field),
        (Field::Top, Field::Bottom) | (Field::Bottom, Field::Top)
    );
    let same_frame = codec != Codec::H264
        || (a.meta.frame_num.is_some() && a.meta.frame_num == b.meta.frame_num);
    opposite && same_frame && a.end == b.start
}

impl EsBuilder {
    fn new(codec: Codec) -> EsBuilder {
        EsBuilder {
            codec,
            held: None,
            pending: Vec::new(),
            base: 0,
            unresolved: Vec::new(),
            leading_run: None,
            cut: Vec::new(),
            events: SyntaxEvents::new(codec, ES_TRACK, None),
        }
    }

    /// Entrées ajoutées jusqu'ici (rang de la prochaine).
    fn added(&self) -> u32 {
        self.base
            .saturating_add(u32::try_from(self.pending.len()).unwrap_or(u32::MAX))
    }

    fn push(&mut self, au: AuBoundary) {
        if let Some(first) = self.held.take() {
            if pairs(self.codec, &first, &au) {
                self.add(&first, Some(&au));
                return;
            }
            self.add(&first, None);
        }
        if au.meta.field == Field::Frame {
            self.add(&au, None);
        } else {
            self.held = Some(au);
        }
    }

    /// Fin du flux : un champ seul devient une entrée.
    fn flush(&mut self) {
        if let Some(first) = self.held.take() {
            self.add(&first, None);
        }
    }

    fn leading(&mut self, first: &AuBoundary) -> Leading {
        let meta = &first.meta;
        if self.codec == Codec::Hevc {
            return match meta.leading {
                Some(NalLeading::Skippable) => Leading::Skippable,
                Some(NalLeading::Decodable) => Leading::Decodable,
                None => Leading::None,
            };
        }
        if meta.rap != RapClass::None {
            // Même règle que l'index TS : décodables après une IDR ou une I de GOP fermé
            // (`broken_link` sans effet alors, ISO/CEI 13818-2 §6.3.8).
            self.leading_run = Some(matches!(
                meta.rap,
                RapClass::Idr
                    | RapClass::Intra {
                        closed_gop: true,
                        ..
                    }
            ));
            return Leading::None;
        }
        if meta.picture != PictureType::B {
            self.leading_run = None;
        }
        match self.leading_run {
            Some(true) => Leading::Decodable,
            Some(false) => Leading::Skippable,
            None => Leading::None,
        }
    }

    fn add(&mut self, first: &AuBoundary, second: Option<&AuBoundary>) {
        let last = second.unwrap_or(first);
        let meta = first.meta;
        let reference = meta.reference || second.is_some_and(|s| s.meta.reference);
        let index = self.pending.len();
        // Seuls les points de reprise non résolus avancent (au plus un par entrée en attente).
        for &pos in &self.unresolved {
            if let Some(rc) = self.pending.get_mut(pos).and_then(|p| p.recovery.as_mut()) {
                let offset = u32::try_from(index - pos).unwrap_or(u32::MAX);
                rc.see(offset, reference, meta.poc);
            }
        }
        let pending = &self.pending;
        self.unresolved.retain(|&pos| {
            pending
                .get(pos)
                .and_then(|p| p.recovery)
                .is_some_and(|rc| rc.span.is_none())
        });
        let recovery = DecodeOrderSearch::of(&meta).map(|search| {
            let mut rc = Recovery {
                search,
                forced: false,
                span: None,
            };
            rc.see(0, reference, meta.poc);
            rc
        });
        let mut params = meta.params;
        let mut captions = meta.captions;
        let mut ends = meta.ends;
        let mut display_fields = meta.display_fields;
        if let Some(s) = second {
            params.insert(s.meta.params);
            captions |= s.meta.captions;
            ends = ends.or(s.meta.ends);
            display_fields = match (display_fields, s.meta.display_fields) {
                (0, _) | (_, 0) => 0,
                (a, b) => a + b,
            };
        }
        let leading = self.leading(first);
        if recovery.is_some_and(|rc| rc.span.is_none()) {
            self.unresolved.push(index);
        }
        // Un ES brut ne perd pas d'octets : aucune cause.
        let decode_idx = self.added();
        self.events.attach(last.end, decode_idx, None);
        self.pending.push(Pending {
            info: EsAuInfo {
                start: first.start,
                end: last.end,
                size: u32::try_from(last.end.saturating_sub(first.start)).unwrap_or(u32::MAX),
                params,
                nal_type: meta.first_vcl_type,
                fields: 1 + u8::from(second.is_some()),
                captions,
                ends,
                display_fields,
            },
            picture: meta.picture,
            rap: meta.rap,
            leading,
            recovery,
        });
    }

    /// Entrées publiables : jusqu'au 1er `Recovery` non résolu ; tout en fin de flux (`all`) ou
    /// au plafond de l'attente, les `Recovery` non résolus courant alors jusqu'à la dernière
    /// entrée vue. Au plafond seulement (pas en fin de flux, qui coupe naturellement un point de
    /// reprise), chaque point de reprise ainsi coupé est retenu dans `cut` pour être signalé.
    fn publish(&mut self, all: bool) -> Option<Batch> {
        let k = match self.unresolved.first() {
            Some(&k) if !all && !self.is_full() => k,
            _ => {
                let len = self.pending.len();
                for pos in std::mem::take(&mut self.unresolved) {
                    if let Some(rc) = self.pending.get_mut(pos).and_then(|p| p.recovery.as_mut()) {
                        rc.span = rc.search.end().filter(|_| all);
                        if rc.span.is_some() {
                            continue;
                        }
                        let span = u32::try_from(len - pos).unwrap_or(u32::MAX);
                        rc.span = Some(span);
                        rc.forced = true;
                        if !all {
                            let at = u32::try_from(pos).unwrap_or(u32::MAX);
                            self.cut.push((self.base.saturating_add(at), span));
                        }
                    }
                }
                len
            }
        };
        if k == 0 {
            return None;
        }
        let mut batch = Batch {
            entries: Vec::with_capacity(k),
            rows: Vec::with_capacity(k * ES_RECORD_BYTES),
            es_bytes: 0,
        };
        for (d, p) in (self.base..).zip(self.pending.drain(..k)) {
            let span = p.recovery.map_or(0, |rc| {
                if rc.search.capped() || rc.forced {
                    u32::MAX
                } else {
                    rc.span.unwrap_or(0)
                }
            });
            batch.entries.push(FrameEntry {
                decode_idx: d,
                pres_idx: d,
                pts: i64::from(d) * ES_PTS_STEP,
                picture: p.picture,
                rap: rap_kind(p.rap, span),
                leading: p.leading,
                start_lost: false,
            });
            batch.es_bytes += u64::from(p.info.size);
            p.info.to_bytes(&mut batch.rows);
        }
        self.base = self
            .base
            .saturating_add(u32::try_from(k).unwrap_or(u32::MAX));
        // Positions relatives à `pending` : toutes au-delà du lot publié.
        for pos in &mut self.unresolved {
            *pos -= k;
        }
        Some(batch)
    }

    /// L'attente a atteint son plafond : à publier (de force) avant d'ajouter une entrée.
    fn is_full(&self) -> bool {
        self.pending.len() >= MAX_PENDING
    }
}

// ------------------------------------------------------------------ index partagé

#[derive(Debug)]
struct Shared {
    frames: FrameIndex,
    progress: Progress,
    /// Octets des entrées publiées.
    es_bytes: u64,
}

/// Index d'un ES brut, lisible pendant son indexation (verrou lecteurs/écrivain tenu brièvement
/// à chaque publication), et sa base de travail. Un `Arc<EsIndex>` seul ne garde pas la base
/// (voir la documentation du module).
#[derive(Debug)]
pub struct EsIndex {
    codec: Codec,
    store: Arc<Store>,
    inner: RwLock<Shared>,
    /// Passe d'indexation terminée, quelle qu'en soit l'issue ([`EsIndex::pass_ended`]).
    ended: AtomicBool,
    /// Réveil des attentes ([`EsIndex::wait_pass_end`], [`EsFile::wait_first_frame`]),
    /// notifié après chaque publication (verrou de l'index relâché) et à la fin de la passe.
    changed: Signal,
}

impl EsIndex {
    fn new(codec: Codec, bytes_total: u64, store: Arc<Store>) -> EsIndex {
        EsIndex {
            codec,
            store,
            inner: RwLock::new(Shared {
                frames: FrameIndex::new(ES_TRACK, ES_RECORD_BYTES),
                progress: Progress {
                    bytes_done: 0,
                    bytes_total,
                    complete: false,
                },
                es_bytes: 0,
            }),
            ended: AtomicBool::new(false),
            changed: Signal::new(),
        }
    }

    /// Attend la fin de la passe d'indexation (allée au bout, annulée ou en échec) au plus
    /// `timeout`, sans sondage : l'indexeur notifie la fin de passe. Vrai si la passe est finie.
    #[must_use]
    pub fn wait_pass_end(&self, timeout: Duration) -> bool {
        self.changed.wait_while(timeout, || !self.pass_ended())
    }

    /// Marque la passe terminée et réveille les attentes.
    fn end_pass(&self) {
        self.ended.store(true, Ordering::SeqCst);
        self.changed.notify();
    }

    /// Vrai une fois la passe d'indexation terminée, quelle qu'en soit l'issue (allée au bout,
    /// annulée, en échec, fil qui n'a pas pu démarrer). Posé **après** `progress().complete` :
    /// lu vrai, `complete` est définitif, et faux signifie que l'index ne sera jamais complet.
    #[must_use]
    pub fn pass_ended(&self) -> bool {
        self.ended.load(Ordering::SeqCst)
    }

    fn read(&self) -> RwLockReadGuard<'_, Shared> {
        self.inner.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self) -> RwLockWriteGuard<'_, Shared> {
        self.inner.write().unwrap_or_else(PoisonError::into_inner)
    }

    #[must_use]
    pub fn codec(&self) -> Codec {
        self.codec
    }

    /// Base de travail (détail des entrées).
    #[must_use]
    pub fn store(&self) -> &Arc<Store> {
        &self.store
    }

    #[must_use]
    pub fn progress(&self) -> Progress {
        self.read().progress
    }

    /// Nombre d'entrées publiées : `[0, published())` est définitif.
    #[must_use]
    pub fn published(&self) -> u32 {
        self.read().frames.published()
    }

    #[must_use]
    pub fn entry(&self, decode_idx: u32) -> Option<FrameEntry> {
        self.read().frames.entry(decode_idx)
    }

    /// Octets d'ES des entrées publiées (somme de [`EsAuInfo::size`] sur `[0, published())`),
    /// tenus à chaque publication.
    #[must_use]
    pub fn es_bytes(&self) -> u64 {
        self.read().es_bytes
    }

    /// [`EsIndex::published`] et [`EsIndex::es_bytes`] lus sous le même verrou.
    pub(crate) fn published_bytes(&self) -> (u32, u64) {
        let sh = self.read();
        (sh.frames.published(), sh.es_bytes)
    }

    #[must_use]
    pub fn decode_idx_of(&self, pres_idx: u32) -> Option<u32> {
        self.read().frames.decode_idx_of(pres_idx)
    }

    /// Mémoire de la table compacte (au plus 16 octets par image).
    #[must_use]
    pub fn heap_bytes(&self) -> usize {
        self.read().frames.heap_bytes()
    }

    /// Mémoire du détail publié mais pas encore su validé en base ; nulle après la fin.
    #[must_use]
    pub fn pending_bytes(&self) -> usize {
        self.read().frames.pending_bytes()
    }

    /// Détail de l'entrée `decode_idx` : de la traîne en mémoire tant que la base ne l'a pas
    /// validé, sinon de la base, lue hors du verrou (la navigation n'attend jamais l'écrivain).
    /// `None` si l'entrée n'est pas publiée.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite` (lecture en base) ; `MissingFrameRow` (invariant rompu) ;
    /// `BadRowLength` pour une ligne illisible.
    pub fn au(&self, decode_idx: u32) -> Result<Option<EsAuInfo>, StoreError> {
        self.au_on(ReadLane::Nav, decode_idx)
    }

    /// Comme [`EsIndex::au`] (voie de la navigation), la base étant lue sur la voie `lane` : le
    /// contrôle de syntaxe lit par [`ReadLane::Analysis`].
    ///
    /// # Errors
    /// Celles de [`EsIndex::au`].
    pub fn au_on(&self, lane: ReadLane, decode_idx: u32) -> Result<Option<EsAuInfo>, StoreError> {
        let detail = self.read().frames.detail(decode_idx);
        let row = match detail {
            Detail::Absent => return Ok(None),
            Detail::Tail(row) => row,
            Detail::Stored => self.store.frame_row_on(lane, ES_TRACK, decode_idx)?.ok_or(
                StoreError::MissingFrameRow {
                    track: ES_TRACK,
                    idx: decode_idx,
                },
            )?,
        };
        EsAuInfo::from_bytes(&row)
            .map(Some)
            .ok_or(StoreError::BadRowLength {
                len: row.len(),
                row_len: ES_RECORD_BYTES,
            })
    }

    /// Publie un lot (d'abord en mémoire, sous le verrou ; puis envoi du détail à l'écrivain,
    /// hors du verrou) et l'avancement ; libère la traîne validée depuis la dernière fois.
    fn publish(&self, batch: Option<Batch>, done: u64) -> Result<(), StoreError> {
        let committed = self.store.committed_frames(ES_TRACK);
        let outgoing = {
            let mut sh = self.write();
            let first = sh.frames.published();
            let out = if let Some(b) = batch {
                sh.frames
                    .push(&b.entries, &b.entries_by_pres(), &b.rows, committed)?;
                sh.es_bytes += b.es_bytes;
                Some((first, b.rows))
            } else {
                sh.frames.release_committed(committed);
                None
            };
            sh.progress.bytes_done = done;
            out
        };
        // Après le verrou de l'index : une attente réveillée le relit sans s'y bloquer.
        self.changed.notify();
        match outgoing {
            Some((first, rows)) => self
                .store
                .put_frames(ES_TRACK, first, ES_RECORD_BYTES, rows),
            None => Ok(()),
        }
    }

    /// Fin d'une indexation allée au bout : tout est validé en base, la traîne libérée, puis
    /// `complete` publié.
    fn complete(&self) -> Result<(), StoreError> {
        self.store.flush()?;
        // Journal tronqué par l'écrivain, sans attendre (WORK.MAX.01).
        self.store.index_done()?;
        let committed = self.store.committed_frames(ES_TRACK);
        let mut sh = self.write();
        sh.frames.release_committed(committed);
        sh.progress.complete = true;
        Ok(())
    }
}

impl Batch {
    /// Rangs de présentation : l'ordre de décodage lui-même.
    fn entries_by_pres(&self) -> Vec<u32> {
        self.entries.iter().map(|e| e.decode_idx).collect()
    }
}

/// Lit `buf.len()` octets à `offset` ; une lecture courte avant la fin est une troncature.
pub(crate) fn read_full(src: &dyn ReadAt, offset: u64, buf: &mut [u8]) -> Result<(), IoError> {
    let mut done = 0;
    while done < buf.len() {
        let at = offset + done as u64;
        match src.read_at(at, &mut buf[done..])? {
            0 => {
                return Err(IoError::Truncated {
                    expected_len: src.len(),
                    actual_len: at,
                });
            }
            n => done += n,
        }
    }
    Ok(())
}

/// Puits de l'indexation : messages de l'index dans l'analyse 0 ; ceux de la syntaxe dans
/// l'analyse `Syntax` ouverte au lancement (F8), sinon avec les autres.
pub(crate) struct Sinks {
    pub(crate) main: StoreSink,
    pub(crate) syntax: Option<(StoreSink, RunReporter)>,
}

impl Sinks {
    pub(crate) fn new(store: &Arc<Store>, run: Option<RunId>) -> Sinks {
        Sinks {
            main: store.message_sink(),
            syntax: run.map(|r| {
                (
                    store.message_sink_in(r),
                    RunReporter::new(Arc::clone(store), RunKind::Syntax, r),
                )
            }),
        }
    }

    /// Avancement de l'analyse `Syntax` (comme `syntax_progress` de l'index TS) ; une erreur de
    /// la base revient au prochain envoi de l'indexation.
    pub(crate) fn progress(&mut self, done: u64) {
        if let Some((_, run)) = &self.syntax {
            let _ = run.progress(done);
        }
    }

    pub(crate) fn flush(&mut self) -> Result<(), StoreError> {
        self.main.flush()?;
        match &mut self.syntax {
            Some((s, _)) => s.flush(),
            None => Ok(()),
        }
    }

    /// Fin de l'analyse `Syntax` : `Complete` (avancement `end`, validation attendue) ou
    /// interruption (erreurs ignorées).
    pub(crate) fn end(&mut self, status: RunStatus, end: u64) -> Result<(), StoreError> {
        match &mut self.syntax {
            Some((_, run)) if status == RunStatus::Complete => run.complete(end),
            Some((_, run)) => {
                run.abort(status);
                Ok(())
            }
            None => Ok(()),
        }
    }
}

/// Verse les messages de syntaxe prêts et envoie les lignes `param_sets` prêtes (avant tout lot
/// d'images qui les cite).
fn drain_syntax(
    store: &Store,
    builder: &mut EsBuilder,
    sinks: &mut Sinks,
) -> Result<(), StoreError> {
    if !builder.events.has_output() {
        return Ok(());
    }
    for m in builder.events.take_messages() {
        match &mut sinks.syntax {
            Some((s, _)) => s.push(m),
            None => sinks.main.push(m),
        }
    }
    let rows = builder.events.take_rows();
    if rows.is_empty() {
        Ok(())
    } else {
        store.put_param_sets(rows)
    }
}

/// Publie ce que le constructeur rend (`all` : fin du flux), après avoir signalé les points de
/// reprise que le plafond de l'attente vient de couper (`es-recovery-unresolved`, m2 de la
/// Tâche 10) et envoyé les jeux de paramètres prêts.
fn step(
    index: &EsIndex,
    builder: &mut EsBuilder,
    sinks: &mut Sinks,
    all: bool,
    done: u64,
) -> Result<(), StoreError> {
    let batch = builder.publish(all);
    for (decode_idx, span) in builder.cut.drain(..) {
        sinks.main.push(
            Message::new(
                &RECOVERY_UNRESOLVED,
                Severity::Warning,
                Family::Video,
                SUB_FAMILY,
            )
            .param("frames", Param::UInt(u64::from(span)))
            .frame(decode_idx),
        );
    }
    drain_syntax(&index.store, builder, sinks)?;
    index.publish(batch, done)
}

/// Vide la file d'événements du découpeur dans celle de l'index (après chaque `push` et après
/// `finish`) ; en ES brut, la position d'un octet est son offset d'ES.
fn take_events(framer: &mut dyn AuFramer, builder: &mut EsBuilder, events: &mut Vec<EsEvent>) {
    framer.events(events);
    for ev in events.drain(..) {
        match ev {
            EsEvent::Fault(f) => {
                let at = BytePos {
                    offset: f.es_offset + u64::from(f.stream_byte),
                    packet: None,
                };
                builder.events.push_fault(f, Some(at));
            }
            EsEvent::ParamSet(e) => {
                let offset = e.es_offset;
                builder.events.push_set(e, offset);
            }
        }
    }
}

/// Ajoute les AU rendues, en publiant d'abord au plafond de l'attente (vérifié à chaque AU :
/// un bloc peut en porter des dizaines de milliers).
fn add_aus(
    index: &EsIndex,
    builder: &mut EsBuilder,
    sinks: &mut Sinks,
    aus: &mut Vec<AuBoundary>,
    done: u64,
) -> Result<(), StoreError> {
    for au in aus.drain(..) {
        if builder.is_full() {
            step(index, builder, sinks, false, done)?;
        }
        builder.push(au);
    }
    Ok(())
}

/// Indexation (fil `ma-index`) : un passage du découpeur, publication à chaque bloc ; contrôle
/// de l'identité du fichier à la fin, avant de publier l'index complet. Les messages vont dans
/// `Store::message_sink()` (ceux de la syntaxe dans l'analyse `syntax_run`, close ici), validés
/// avant que l'index soit publié complet (C9).
fn run(
    io: &BlockCache<Source>,
    health: &SourceHealth,
    index: &EsIndex,
    cancel: &AtomicBool,
    syntax: SyntaxLevel,
    syntax_run: Result<Option<RunId>, StoreError>,
) -> Result<(), IndexError> {
    let mut sinks = Sinks::new(&index.store, syntax_run?);
    let r = pass(io, health, index, cancel, syntax, &mut sinks);
    if let Err(e) = &r {
        let status = if matches!(e, IndexError::Cancelled) {
            RunStatus::Cancelled
        } else {
            RunStatus::Failed
        };
        // Sans effet si l'analyse est déjà close.
        let _ = sinks.end(status, 0);
    }
    r
}

fn pass(
    io: &BlockCache<Source>,
    health: &SourceHealth,
    index: &EsIndex,
    cancel: &AtomicBool,
    syntax: SyntaxLevel,
    sinks: &mut Sinks,
) -> Result<(), IndexError> {
    let src = io.source();
    let len = src.len();
    let mut framer = ma_es::framer_with(index.codec, FramerOptions { syntax });
    let mut builder = EsBuilder::new(index.codec);
    let mut buf = vec![0u8; READ_BLOCK];
    let mut aus = Vec::new();
    let mut events = Vec::new();
    let mut offset = 0u64;
    while offset < len {
        if index.store.is_discarded() {
            return Err(IndexError::Store(StoreError::Discarded));
        }
        if cancel.load(Ordering::Relaxed) {
            let _ = step(index, &mut builder, sinks, false, offset);
            let _ = sinks.flush();
            return Err(IndexError::Cancelled);
        }
        let want = usize::try_from(len - offset).map_or(READ_BLOCK, |r| r.min(READ_BLOCK));
        if let Err(e) = read_full(src, offset, &mut buf[..want]) {
            let _ = step(index, &mut builder, sinks, false, offset);
            let _ = sinks.flush();
            return Err(IndexError::Io(e));
        }
        for part in buf[..want].chunks(PUSH_BLOCK) {
            framer.push(part, &mut aus);
            // Événements avant les frontières : ceux d'une AU rendue par ce `push` lui sont
            // rattachés à son ajout ; la borne de la file ne s'applique qu'ensuite.
            take_events(framer.as_mut(), &mut builder, &mut events);
            add_aus(index, &mut builder, sinks, &mut aus, offset)?;
            let added = builder.added();
            builder.events.bound(added);
            drain_syntax(&index.store, &mut builder, sinks)?;
        }
        offset += want as u64;
        step(index, &mut builder, sinks, false, offset)?;
        sinks.progress(offset);
    }
    framer.finish(&mut aus);
    take_events(framer.as_mut(), &mut builder, &mut events);
    add_aus(index, &mut builder, sinks, &mut aus, len)?;
    builder.flush();
    let added = builder.added();
    builder.events.finish(added);
    // File du découpeur débordée (événements retenus avant une 1re tranche) : signalé.
    builder.events.report_lost(framer.dropped_events());
    step(index, &mut builder, sinks, true, len)?;
    // Contrôle de fin retenu dans l'état partagé : les sources d'AU voient `Modified` aussitôt.
    health.revalidate(src)?;
    health.gate(len)?;
    sinks.flush()?;
    sinks.end(RunStatus::Complete, len)?;
    index.complete()?;
    Ok(())
}

/// Marque la passe d'indexation terminée à sa sortie ([`EsIndex::pass_ended`]).
struct PassEnd<'a>(&'a EsIndex);

impl Drop for PassEnd<'_> {
    fn drop(&mut self) {
        self.0.end_pass();
    }
}

/// Fil d'indexation et son issue.
pub(crate) struct Worker {
    pub(crate) thread: Option<JoinHandle<Result<(), IndexError>>>,
    /// Issue relevée (une copie y reste après `wait`).
    pub(crate) outcome: Option<Result<(), IndexError>>,
}

impl Worker {
    pub(crate) fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    fn reap(&mut self) -> Result<(), IndexError> {
        match self.thread.take() {
            Some(t) => t.join().unwrap_or(Err(IndexError::Io(PANICKED))),
            None => Ok(()),
        }
    }

    /// Issue d'un fil fini (sans bloquer) : copie de son erreur.
    pub(crate) fn settle(&mut self) -> Option<IndexError> {
        if self.outcome.is_none() && self.is_finished() {
            self.outcome = Some(self.reap());
        }
        match &self.outcome {
            Some(Err(e)) => Some(e.reissue()),
            _ => None,
        }
    }

    /// Issue du fil, attendue s'il le faut ; une copie reste pour les appels suivants.
    pub(crate) fn wait(&mut self) -> Result<(), IndexError> {
        let r = match self.outcome.take() {
            Some(r) => r,
            None => self.reap(),
        };
        self.outcome = Some(match &r {
            Ok(()) => Ok(()),
            Err(e) => Err(e.reissue()),
        });
        r
    }
}

/// ES brut en cours d'indexation sur sa base de travail (voir la documentation du module).
pub struct EsFile {
    index: Arc<EsIndex>,
    io: Arc<BlockCache<Source>>,
    /// État constaté de la source, partagé par ses sources d'AU ([`EsFile::source`]) et le
    /// contrôle de fin de l'indexation.
    health: Arc<SourceHealth>,
    cancel: Arc<AtomicBool>,
    worker: Mutex<Worker>,
}

impl EsFile {
    /// Lance l'indexation en fond de `file`, ES brut de codec `codec` (donné par
    /// `ma_es::detect_es`), dans `store` (piste [`ES_TRACK`]). L'identité du fichier est
    /// contrôlée à la fin (`Io(Modified)` au `join`, index jamais `complete`).
    ///
    /// `store` appartient à l'appelant : jamais supprimée par le fichier, sauf par
    /// [`EsFile::abandon`].
    ///
    /// Syntaxe vidéo au niveau par défaut, `SyntaxLevel::IndexOnly` (aucune analyse `Syntax`),
    /// comme le registre ([`crate::DEFAULT_SYNTAX_LAUNCH`] : contrôle à la demande). Le niveau se
    /// choisit par [`EsFile::start_with_syntax`].
    #[must_use]
    pub fn start(file: Source, codec: Codec, store: Arc<Store>) -> EsFile {
        Self::start_with_syntax(file, codec, store, SyntaxLevel::default())
    }

    /// Comme [`EsFile::start`], au niveau de syntaxe `syntax`. En `SyntaxLevel::Full`, une
    /// analyse `RunKind::Syntax` est ouverte ici et reçoit les messages de syntaxe (F8), close à
    /// la fin de l'indexation ; en `IndexOnly`, aucune. Les jeux de paramètres vont dans la
    /// table `param_sets` (piste [`ES_TRACK`]) dans les deux cas.
    #[must_use]
    pub fn start_with_syntax(
        file: Source,
        codec: Codec,
        store: Arc<Store>,
        syntax: SyntaxLevel,
    ) -> EsFile {
        let cfg = CacheConfig::for_locality(file.locality());
        let len = file.len();
        // Analyse `Syntax` refusée par la base : pas de repli sur l'analyse 0 (F8) ;
        // l'indexation échoue d'emblée sur cette erreur (rendue par `join`).
        let syntax_run = match syntax {
            SyntaxLevel::Full => store
                .begin_run(RunKind::Syntax, String::new(), len)
                .map(Some),
            SyntaxLevel::IndexOnly => Ok(None),
        };
        let io = Arc::new(BlockCache::new(file, cfg));
        let index = Arc::new(EsIndex::new(codec, len, store));
        let cancel = Arc::new(AtomicBool::new(false));
        let health = Arc::new(SourceHealth::new());
        let (i, c, flag) = (Arc::clone(&io), Arc::clone(&index), Arc::clone(&cancel));
        let h = Arc::clone(&health);
        let spawned = std::thread::Builder::new()
            .name("ma-index".into())
            .spawn(move || {
                // Posé même si le fil panique.
                let _ended = PassEnd(&c);
                run(&i, &h, &c, &flag, syntax, syntax_run)
            });
        let worker = match spawned {
            Ok(t) => Worker {
                thread: Some(t),
                outcome: None,
            },
            Err(e) => {
                index.end_pass();
                Worker {
                    thread: None,
                    outcome: Some(Err(IndexError::Io(IoError::Os(e)))),
                }
            }
        };
        EsFile {
            index,
            io,
            health,
            cancel,
            worker: Mutex::new(worker),
        }
    }

    #[must_use]
    pub fn codec(&self) -> Codec {
        self.index.codec
    }

    #[must_use]
    pub fn index(&self) -> &Arc<EsIndex> {
        &self.index
    }

    /// Base de travail du fichier (celle de l'appelant).
    #[must_use]
    pub fn store(&self) -> &Arc<Store> {
        &self.index.store
    }

    /// Cache de blocs de la navigation.
    #[must_use]
    pub fn io(&self) -> &Arc<BlockCache<Source>> {
        &self.io
    }

    /// Lecture directe du fichier, hors du cache de navigation (lecteur du contrôle de syntaxe).
    #[must_use]
    pub fn reader(&self) -> Arc<dyn ReadAt> {
        Arc::new(Direct(Arc::clone(&self.io)))
    }

    /// Source d'AU de la piste [`ES_TRACK`] ; `len()` croît au fil des publications. L'état
    /// constaté du fichier (modifié, tronqué) est partagé par toutes les sources du fichier.
    #[must_use]
    pub fn source(&self) -> EsAuSource {
        EsAuSource {
            index: Arc::clone(&self.index),
            io: Arc::clone(&self.io),
            health: Arc::clone(&self.health),
        }
    }

    /// Arbres syntaxiques des images de la piste [`ES_TRACK`] (octet du fichier = début de
    /// l'entrée + `AuUnit::offset` + octet dans l'unité).
    #[must_use]
    pub fn syntax(&self) -> SyntaxAccess {
        SyntaxAccess::es(self.source(), ES_TRACK, Arc::clone(&self.index.store))
    }

    #[must_use]
    pub fn progress(&self) -> Progress {
        self.index.progress()
    }

    fn worker(&self) -> std::sync::MutexGuard<'_, Worker> {
        self.worker.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Attend, au plus `timeout`, la 1re image publiée ou la fin de l'indexation ; rend la piste
    /// unique ([`ES_TRACK`]) dès qu'elle a une image. L'attente est réveillée par chaque
    /// publication de l'index et par la fin de la passe (aucun sondage).
    ///
    /// `Ok(None)` : aucune image, délai écoulé ou indexation finie complète sans image
    /// ([`EsFile::index_end`] les distingue : lu avant l'appel, une fin vue signifie qu'aucune
    /// image ne viendra).
    ///
    /// # Errors
    /// Celle de l'indexation si elle a échoué (`Io`, `Cancelled`, `Store`), même après avoir
    /// publié des images (copie : `join` la rend aussi).
    pub fn wait_first_frame(&self, timeout: Duration) -> Result<Option<u32>, IndexError> {
        let index = &self.index;
        index
            .changed
            .wait_while(timeout, || !index.pass_ended() && index.published() == 0);
        // Lu dans cet ordre : une passe finie a déjà publié son état final.
        let ended = index.pass_ended();
        let complete = index.progress().complete;
        if ended && !complete {
            // La passe est finie : son fil rend aussitôt son issue (attente bornée à sa sortie).
            return Err(match self.worker().wait() {
                Err(e) => e,
                Ok(()) => IndexError::Io(PANICKED),
            });
        }
        Ok((index.published() > 0).then_some(ES_TRACK))
    }

    /// Fin de l'indexation, sans attendre : `None` tant que son fil tourne ; ensuite `Ok(())`
    /// ou son erreur (copie : `join` la rend aussi ; `Cancelled` après [`EsFile::cancel`]).
    #[must_use]
    pub fn index_end(&self) -> Option<Result<(), IndexError>> {
        let mut worker = self.worker();
        if !worker.is_finished() {
            return None;
        }
        Some(worker.settle().map_or(Ok(()), Err))
    }

    /// Demande l'arrêt de l'indexation (au bloc suivant) ; l'index partiel reste valable.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// Vrai si le fil d'indexation est terminé : `join` ne bloque plus.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.worker().is_finished()
    }

    /// Attend la fin de l'indexation (seule attente explicite du fil).
    ///
    /// # Errors
    /// Celle de l'indexation (`Io`, `Cancelled`, `Store`).
    pub fn join(&mut self) -> Result<(), IndexError> {
        self.worker
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .wait()
    }

    /// Abandon explicite : annule l'indexation sans l'attendre et supprime la base tout de suite
    /// (même fournie par l'appelant), ce qui arrête aussi un indexeur bloqué sur la file.
    pub fn abandon(self) {
        self.cancel();
        self.index.store.discard();
    }
}

impl Drop for EsFile {
    fn drop(&mut self) {
        // Annule et lâche le fil (jamais attendu : `JoinHandle` lâché sans `join`).
        self.cancel();
    }
}

/// Lecture directe de la source d'un cache de blocs ([`EsFile::reader`]).
pub(crate) struct Direct(pub(crate) Arc<BlockCache<Source>>);

impl ReadAt for Direct {
    fn len(&self) -> u64 {
        self.0.source().len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        self.0.source().read_at(offset, buf)
    }

    fn read_until(
        &self,
        offset: u64,
        buf: &mut [u8],
        stop: &Arc<AtomicBool>,
    ) -> Result<usize, IoError> {
        self.0.source().read_until(offset, buf, stop)
    }

    fn resume_point(&self, failed_offset: u64) -> Option<u64> {
        self.0.source().resume_point(failed_offset)
    }

    fn failure_start(&self, offset: u64) -> Option<u64> {
        self.0.source().failure_start(offset)
    }
}

// ------------------------------------------------------------------ source d'AU

/// Source d'AU d'un ES brut (`impl AuSource`, [`PtsOrder::Decode`]) : `read_au` lit
/// `[start, end)` par le cache de blocs. L'identité de la source est contrôlée toutes les
/// `REVALIDATE_EVERY` lectures et après une lecture en échec, comme pour un TS : `Modified` est
/// définitif, une troncature borne les AU servies ; ce constat ([`SourceHealth`]) est partagé
/// par le fichier et ses sources. Elle garde la base vivante (voir la documentation du module).
#[derive(Clone)]
pub struct EsAuSource {
    /// Index, et par lui la base (`EsIndex::store`) : gardée tant que la source vit.
    index: Arc<EsIndex>,
    io: Arc<BlockCache<Source>>,
    /// État de la source, partagé avec le fichier et les autres sources du même fichier.
    health: Arc<SourceHealth>,
}

impl EsAuSource {
    #[must_use]
    pub fn index(&self) -> &Arc<EsIndex> {
        &self.index
    }

    /// Détail de l'entrée `decode_idx` ([`EsIndex::au`]) ; `Ok(None)` si elle n'est pas publiée.
    ///
    /// # Errors
    /// Celles de la lecture en base.
    pub fn au_info(&self, decode_idx: u32) -> Result<Option<EsAuInfo>, StoreError> {
        self.index.au(decode_idx)
    }

    /// Lectures du cache de blocs de la navigation (partagé avec le fichier).
    #[must_use]
    pub fn io_stats(&self) -> ma_io::IoStats {
        self.io.stats()
    }

    /// État constaté du fichier pour l'entrée `au`, partagé par les sources du fichier :
    /// `Modified` s'il a été vu modifié, `Truncated` si `au` dépasse la troncature connue.
    /// Atomiques seulement (ni lecture, ni cache, ni E/S) : contrôle d'une lecture faite hors de
    /// la source (lecture de fond).
    ///
    /// # Errors
    /// `Modified`, `Truncated`.
    pub fn check_au(&self, au: &EsAuInfo) -> Result<(), IoError> {
        self.gate(au)
    }

    /// Revalide l'identité du fichier (un `stat`, sans lecture) et retient le constat dans l'état
    /// partagé (`Modified` définitif, taille tronquée en borne) : au début d'un accès de fond et
    /// après l'échec d'une lecture faite hors de la source.
    ///
    /// # Errors
    /// `Modified`, ou l'erreur du système.
    pub fn check_file(&self) -> Result<(), IoError> {
        self.revalidate()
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

    fn revalidate(&self) -> Result<(), IoError> {
        self.health.revalidate(self.io.source())
    }

    fn gate(&self, au: &EsAuInfo) -> Result<(), IoError> {
        self.health.gate(au.end)
    }

    /// Octets de l'entrée dont `au` est le détail (lu par l'appelant, [`EsAuSource::au_info`]),
    /// lus comme par `read_au` (même contrôle du fichier) : une requête qui a déjà le détail ne
    /// le relit pas en base.
    ///
    /// # Errors
    /// Celles de `read_au`, hors lecture du détail.
    pub fn read_au_at(&self, au: &EsAuInfo, buf: &mut Vec<u8>) -> Result<(), AuReadError> {
        self.read_at(au, buf).map_err(io_read_error)
    }

    fn read(&self, decode_idx: u32, buf: &mut Vec<u8>) -> Result<(), AuReadError> {
        let au = self
            .au_info(decode_idx)
            .map_err(|e| store_read_error(&e))?
            .ok_or_else(|| AuReadError::Other {
                kind: io::ErrorKind::InvalidInput,
                detail: OUT_OF_INDEX.into(),
            })?;
        self.read_at(&au, buf).map_err(io_read_error)
    }

    fn read_at(&self, au: &EsAuInfo, buf: &mut Vec<u8>) -> Result<(), IoError> {
        if self.health.tick() {
            self.revalidate()?;
        }
        self.gate(au)?;
        let size = usize::try_from(au.end - au.start).unwrap_or(usize::MAX);
        if size > MAX_AU_BYTES {
            return Err(IoError::InvalidData(AU_TOO_LARGE));
        }
        buf.resize(size, 0);
        self.io.read_exact_at(au.start, buf).or_else(|e| {
            buf.clear();
            self.revalidate()?;
            self.gate(au)?;
            Err(e)
        })
    }
}

impl AuSource for EsAuSource {
    fn codec(&self) -> Codec {
        self.index.codec
    }

    fn len(&self) -> u32 {
        self.index.published()
    }

    fn entry(&self, decode_idx: u32) -> Option<FrameEntry> {
        self.index.entry(decode_idx)
    }

    fn decode_idx_of(&self, pres_idx: u32) -> Option<u32> {
        self.index.decode_idx_of(pres_idx)
    }

    fn read_au(&self, decode_idx: u32, buf: &mut Vec<u8>) -> Result<(), AuReadError> {
        self.read(decode_idx, buf)
    }

    /// Ordre de décodage, pas d'horodatage (spec M2b §10.2).
    fn pts_order(&self) -> PtsOrder {
        PtsOrder::Decode
    }
}

#[cfg(test)]
mod tests {
    use ma_core::RapKind;
    use ma_es::AuMeta;

    use super::*;

    /// L'analyse `Syntax` d'un ES brut avance pendant l'indexation (comme en TS).
    #[test]
    fn syntax_run_progress_is_published() {
        let store = Arc::new(ma_store::Workspace::temporary().unwrap())
            .create_store(ma_store::StoreOptions::default())
            .unwrap();
        let run = store
            .begin_run(RunKind::Syntax, String::new(), 1000)
            .unwrap();
        let mut sinks = Sinks::new(&store, Some(run));
        sinks.progress(123);
        store.flush().unwrap();
        let info = store.run_info(RunKind::Syntax).unwrap().unwrap();
        assert_eq!((info.run, info.bytes_done), (run, 123));
        // Sans analyse : sans effet.
        Sinks::new(&store, None).progress(456);
    }

    fn au(start: u64, end: u64, picture: PictureType, rap: RapClass) -> AuBoundary {
        AuBoundary {
            start,
            end,
            meta: AuMeta {
                picture,
                rap,
                reference: picture != PictureType::B,
                ..AuMeta::default()
            },
            start_read: true,
            read_at: start,
        }
    }

    /// AU de 10 octets consécutives, d'après leur type.
    fn stream(kinds: &[(PictureType, RapClass)]) -> Vec<AuBoundary> {
        (0u64..)
            .zip(kinds)
            .map(|(i, &(p, r))| au(10 * i, 10 * i + 10, p, r))
            .collect()
    }

    fn build(codec: Codec, aus: Vec<AuBoundary>) -> Vec<FrameEntry> {
        let mut b = EsBuilder::new(codec);
        let mut out = Vec::new();
        for a in aus {
            b.push(a);
            if let Some(batch) = b.publish(false) {
                out.extend(batch.entries);
            }
        }
        b.flush();
        if let Some(batch) = b.publish(true) {
            out.extend(batch.entries);
        }
        out
    }

    const I: PictureType = PictureType::I;
    const P: PictureType = PictureType::P;
    const B: PictureType = PictureType::B;
    const NONE: RapClass = RapClass::None;

    #[test]
    fn entries_are_in_decode_order_with_internal_keys() {
        let e = build(
            Codec::H264,
            stream(&[(I, RapClass::Idr), (P, NONE), (B, NONE)]),
        );
        for (d, e) in (0u32..).zip(&e) {
            assert_eq!((e.decode_idx, e.pres_idx), (d, d));
            assert_eq!(e.pts, i64::from(d) * ES_PTS_STEP);
        }
        assert_eq!(e[0].rap, RapKind::Idr);
        assert_eq!(e[1].rap, RapKind::None);
    }

    #[test]
    fn b_pictures_right_after_a_rap_are_leading() {
        use Leading::{Decodable as D, None as N, Skippable as S};
        let open = RapClass::Intra {
            closed_gop: false,
            broken_link: false,
        };
        let closed = RapClass::Intra {
            closed_gop: true,
            broken_link: false,
        };
        let broken = RapClass::Intra {
            closed_gop: false,
            broken_link: true,
        };
        let closed_broken = RapClass::Intra {
            closed_gop: true,
            broken_link: true,
        };
        let kinds = [
            (B, NONE), // avant le 1er RAP
            (I, open),
            (B, NONE),
            (B, NONE),
            (P, NONE),
            (B, NONE),
            (I, closed),
            (B, NONE),
            (I, broken),
            (B, NONE),
            (P, NONE),
            (I, closed_broken),
            (B, NONE),
        ];
        let e = build(Codec::Mpeg2, stream(&kinds));
        let leading: Vec<Leading> = e.iter().map(|e| e.leading).collect();
        assert_eq!(leading, [N, N, S, S, N, N, N, D, N, S, N, N, D]);
        assert_eq!(e[11].rap, RapKind::Intra { closed_gop: true });
        assert_eq!(e[1].rap, RapKind::Intra { closed_gop: false });
        assert_eq!(e[6].rap, RapKind::Intra { closed_gop: true });
        assert_eq!(e[8].rap, RapKind::Bla);
        // H.264 : IDR ⇒ décodables, point de reprise ⇒ à sauter.
        let e = build(
            Codec::H264,
            stream(&[
                (I, RapClass::Idr),
                (B, NONE),
                (P, NONE),
                (
                    I,
                    RapClass::Recovery {
                        frame_cnt: 0,
                        broken_link: false,
                    },
                ),
                (B, NONE),
            ]),
        );
        let leading: Vec<Leading> = e.iter().map(|e| e.leading).collect();
        assert_eq!(leading, [N, D, N, N, S]);
    }

    #[test]
    fn hevc_leading_comes_from_the_nal_type() {
        let mut aus = stream(&[(I, RapClass::Cra), (B, NONE), (B, NONE), (B, NONE)]);
        aus[1].meta.leading = Some(NalLeading::Skippable);
        aus[2].meta.leading = Some(NalLeading::Decodable);
        let e = build(Codec::Hevc, aus);
        let leading: Vec<Leading> = e.iter().map(|e| e.leading).collect();
        assert_eq!(
            leading,
            [
                Leading::None,
                Leading::Skippable,
                Leading::Decodable,
                Leading::None
            ]
        );
        assert_eq!(e[0].rap, RapKind::Cra);
    }

    #[test]
    fn recovery_span_is_counted_in_decode_order() {
        // `recovery_frame_cnt` = 2 : R est la 1re AU après 2 AU de référence à partir du RAP
        // (le RAP compris) ; les B ne comptent pas.
        let kinds = [
            (I, RapClass::Idr),
            (
                I,
                RapClass::Recovery {
                    frame_cnt: 2,
                    broken_link: false,
                },
            ),
            (B, NONE),
            (P, NONE),
            (B, NONE),
            (P, NONE),
        ];
        let mut b = EsBuilder::new(Codec::H264);
        let aus = stream(&kinds);
        // Rien n'est publié derrière le point de reprise tant que R n'est pas vue.
        b.push(aus[0]);
        b.push(aus[1]);
        assert_eq!(b.publish(false).unwrap().entries.len(), 1);
        b.push(aus[2]);
        b.push(aus[3]);
        assert!(b.publish(false).is_none());
        b.push(aus[4]);
        let e = b.publish(false).unwrap().entries;
        assert_eq!(
            e[0].rap,
            RapKind::Recovery {
                pres_span: 3,
                broken_link: false,
                exact: true
            }
        );
        assert_eq!(e.len(), 4);
        // `recovery_frame_cnt` = 0 : R est le RAP lui-même.
        let e = build(
            Codec::H264,
            stream(&[(
                I,
                RapClass::Recovery {
                    frame_cnt: 0,
                    broken_link: false,
                },
            )]),
        );
        assert_eq!(
            e[0].rap,
            RapKind::Recovery {
                pres_span: 0,
                broken_link: false,
                exact: true
            }
        );
        // Sans R à la fin du flux : fenêtre non résolue.
        let e = build(
            Codec::H264,
            stream(&[
                (
                    I,
                    RapClass::Recovery {
                        frame_cnt: 9,
                        broken_link: false,
                    },
                ),
                (P, NONE),
                (B, NONE),
            ]),
        );
        assert_eq!(
            e[0].rap,
            RapKind::Recovery {
                pres_span: u32::MAX,
                broken_link: false,
                exact: true
            }
        );
    }

    /// HEVC : une image sortie avant R mais décodée après elle n'est pas garantie (H.265 §D.3.8) ;
    /// la fenêtre, comptée ici en ordre de décodage, va jusqu'à la dernière d'entre elles.
    #[ma_trace::covers("SYN.HEVC.RECOVERY.01")]
    #[test]
    fn hevc_recovery_window_covers_pictures_output_before_the_target() {
        let aus = |poc_cnt, pocs: &[i32]| {
            let rap = RapClass::PocRecovery {
                poc_cnt,
                broken_link: false,
                exact: true,
            };
            let mut kinds = vec![(P, NONE); pocs.len()];
            kinds[0].1 = rap;
            let mut aus = stream(&kinds);
            for (a, &value) in aus.iter_mut().zip(pocs) {
                a.meta.poc = Some(Poc { cvs: 1, value });
            }
            aus
        };
        let span = |poc_cnt, pocs: &[i32]| {
            let e = build(Codec::Hevc, aus(poc_cnt, pocs));
            let RapKind::Recovery { pres_span, .. } = e[0].rap else {
                panic!("{:?}", e[0].rap);
            };
            pres_span
        };
        assert_eq!(span(4, &[10, 14, 12, 11, 13, 18]), 5);
        // R absente : même règle, une fois la séquence finie.
        let mut next = aus(4, &[10, 15, 12, 11, 13, 19, 0]);
        next[6].meta.poc = Some(Poc { cvs: 2, value: 0 });
        let e = build(Codec::Hevc, next);
        assert!(matches!(e[0].rap, RapKind::Recovery { pres_span: 5, .. }));
        // Sans image réordonnée, jusqu'à R ; ses images de tête, à sauter, ne comptent pas.
        assert_eq!(span(2, &[10, 11, 12, 13]), 2);
        assert_eq!(span(0, &[10, 8, 9, 11]), 0);
        assert_eq!(span(-1, &[10, 8, 9, 11]), 2);

        // Publiée dès qu'aucune image attendue ne peut plus sortir avant R : 16 images après.
        let pocs: Vec<i32> = [10, 14, 12].into_iter().chain(15..40).collect();
        let mut b = EsBuilder::new(Codec::Hevc);
        let mut at = None;
        for (i, a) in aus(4, &pocs).into_iter().enumerate() {
            b.push(a);
            if at.is_none() && b.publish(false).is_some() {
                at = Some(i);
            }
        }
        assert_eq!(at, Some(17));
        assert_eq!(b.cut, []);
    }

    #[test]
    fn recovery_beyond_cap_is_unresolved() {
        let mut aus = vec![(
            I,
            RapClass::Recovery {
                frame_cnt: 300,
                broken_link: true,
            },
        )];
        aus.extend((0..300).map(|_| (P, NONE)));
        let e = build(Codec::H264, stream(&aus));
        assert_eq!(
            e[0].rap,
            RapKind::Recovery {
                pres_span: u32::MAX,
                broken_link: true,
                exact: true
            }
        );
    }

    #[test]
    fn pending_entries_are_bounded() {
        let mut b = EsBuilder::new(Codec::H264);
        b.push(au(
            0,
            10,
            I,
            RapClass::Recovery {
                frame_cnt: 200,
                broken_link: false,
            },
        ));
        let mut published = 0;
        for i in 1..10_000u64 {
            b.push(au(10 * i, 10 * i + 10, B, NONE));
            if let Some(batch) = b.publish(false) {
                if published == 0 {
                    assert_eq!(
                        batch.entries[0].rap,
                        RapKind::Recovery {
                            pres_span: u32::MAX,
                            broken_link: false,
                            exact: true
                        }
                    );
                }
                published += batch.entries.len();
            }
            assert!(b.pending.len() <= MAX_PENDING);
        }
        assert!(published >= MAX_PENDING);
        // Le point de reprise coupé par le plafond est retenu pour être signalé, une fois.
        assert_eq!(b.cut, [(0, u32::try_from(MAX_PENDING).unwrap())]);
    }

    #[test]
    fn recovery_cut_by_the_end_of_stream_is_not_reported() {
        let mut b = EsBuilder::new(Codec::H264);
        b.push(au(
            0,
            10,
            I,
            RapClass::Recovery {
                frame_cnt: 200,
                broken_link: false,
            },
        ));
        b.push(au(10, 20, B, NONE));
        assert!(b.publish(false).is_none());
        let batch = b.publish(true).unwrap();
        assert_eq!(
            batch.entries[0].rap,
            RapKind::Recovery {
                pres_span: u32::MAX,
                broken_link: false,
                exact: true
            }
        );
        assert_eq!(b.cut, []);
    }

    #[test]
    fn complementary_fields_form_one_entry() {
        let field = |start, end, f: Field, frame_num| {
            let mut a = au(start, end, I, NONE);
            a.meta.field = f;
            a.meta.frame_num = frame_num;
            a.meta.display_fields = 1;
            a
        };
        let mut first = field(0, 10, Field::Top, Some(1));
        first.meta.rap = RapClass::Idr;
        first.meta.captions = true;
        let mut second = field(10, 25, Field::Bottom, Some(1));
        second.meta.params = ParamSet::SEI;
        let mut b = EsBuilder::new(Codec::H264);
        b.push(first);
        b.push(second);
        // Autre `frame_num` (H.264) : pas une paire ; champ seul en fin de flux.
        b.push(field(25, 30, Field::Top, Some(2)));
        b.push(field(30, 40, Field::Bottom, Some(3)));
        b.flush();
        let batch = b.publish(true).unwrap();
        assert_eq!(batch.entries.len(), 3);
        let rows: Vec<EsAuInfo> = batch
            .rows
            .chunks(ES_RECORD_BYTES)
            .map(|r| EsAuInfo::from_bytes(r).unwrap())
            .collect();
        assert_eq!((rows[0].start, rows[0].end, rows[0].size), (0, 25, 25));
        assert_eq!(rows[0].fields, 2);
        let shown: Vec<u8> = rows.iter().map(|r| r.display_fields).collect();
        assert_eq!(shown, [2, 1, 1]);
        assert!(rows[0].captions && rows[0].params.contains(ParamSet::SEI));
        assert_eq!((rows[1].start, rows[1].end, rows[1].fields), (25, 30, 1));
        assert_eq!((rows[2].start, rows[2].end, rows[2].fields), (30, 40, 1));
        // MPEG-2 : pas de `frame_num`, contiguïté seule.
        let mut b = EsBuilder::new(Codec::Mpeg2);
        b.push(field(0, 10, Field::Bottom, None));
        b.push(field(11, 20, Field::Top, None));
        b.flush();
        assert_eq!(b.publish(true).unwrap().entries.len(), 2);
        let mut b = EsBuilder::new(Codec::Mpeg2);
        b.push(field(0, 10, Field::Bottom, None));
        b.push(field(10, 20, Field::Top, None));
        assert_eq!(b.publish(true).unwrap().entries.len(), 1);
    }

    #[test]
    fn detail_rows_roundtrip_and_reject_garbage() {
        let mut params = ParamSet::EMPTY;
        for p in PARAM_BITS {
            params.insert(p);
            let end_of_seq = p == ParamSet::SPS;
            let info = EsAuInfo {
                start: 1 << 40,
                end: (1 << 40) + 77,
                size: 77,
                params,
                nal_type: 5,
                fields: 2,
                captions: true,
                ends: AuEnds {
                    end_of_seq,
                    end_of_stream: !end_of_seq,
                },
                display_fields: 3,
            };
            let mut row = Vec::new();
            info.to_bytes(&mut row);
            assert_eq!(row.len(), ES_RECORD_BYTES);
            assert_eq!(EsAuInfo::from_bytes(&row), Some(info));
            assert_eq!(EsAuInfo::from_bytes(&row[1..]), None);
        }
    }
}
