//! Fichier BMFF ouvert ([`BmffMedia`]) et sa passe d'indexation (fil `ma-index`).
//!
//! # Passe d'indexation (PERF.MP4.OPEN.01, PERF.INDEX.02)
//!
//! 1. **Premier niveau** : en-têtes seulement (la tête de la ressource, déjà lue à l'ouverture,
//!    sert d'abord), jusqu'au `moov`, lu **entier** en une lecture (au plus
//!    `Limits::max_box_bytes`, sinon constat `mp4-box-read-limit`) ; le `mdat` n'est jamais lu
//!    en entier, même distant et le `moov` en fin de fichier.
//! 2. **Film et tables** (`ma-bmff`, sur ces octets gardés : aucune autre lecture) : pistes,
//!    entrées d'échantillon, puis les tables de chaque piste vidéo ([`ma_bmff::SampleTables`],
//!    parcourues sans former la liste ; budget d'échantillons commun au film) ; les octets du
//!    `moov` sont alors lâchés. Constats de `ma-bmff` (arbre, film, tables) versés au flux de
//!    messages. Une vidéo de codec non pris en charge (`av01`, `vp09`…) est listée sans piste
//!    vidéo, message `mp4-codec-unsupported` (information) ; une piste chiffrée est indexée,
//!    jamais décodée (`mp4-track-encrypted`, garde provisoire jusqu'à la Tâche 14).
//! 3. **Têtes des échantillons vidéo** ([`super::head`]) : séries d'échantillons voisins d'un même
//!    morceau lues en une lecture (en distant, têtes séparées de plus de 64 Kio lues à part,
//!    Ruling 18), converties en Annex B et passées au découpeur de `ma-es` ; chaque frontière
//!    d'AU est rapportée à l'échantillon où elle commence. Aucun octet d'un échantillon audio
//!    n'est lu. Les jeux de l'entrée ne sont donnés au découpeur que quand l'entrée active change
//!    ou que des jeux lus dans le flux les ont remplacés (le type d'image et le point d'accès
//!    n'en dépendent pas) ; la lecture d'une AU les insère devant tout point d'accès.
//! 4. **Fenêtre** : seuls les échantillons de la lecture anticipée ([`AHEAD`]) et les entrées en
//!    attente de publication sont en mémoire (Ruling 19).
//! 5. **Fin de fichier** : un échantillon qui dépasse la fin de la ressource (fichier coupé)
//!    arrête la piste là, constat `mp4-samples-beyond-file` ; les images qui précèdent restent.
//! 6. **Publication progressive** : un 1er lot dès 64 images ([`FIRST_BATCH`]), ensuite toutes
//!    les [`PUBLISH_EVERY`] (cadence de l'index TS) ou dès [`MAX_PENDING`] entrées en attente ;
//!    jeux de paramètres (table `param_sets`, offset du NAL dans le fichier, ou de la boîte
//!    `avcC`/`hvcC` pour un jeu inséré ; au plus [`MAX_PARAM_ROWS`] lignes et
//!    [`MAX_PARAM_BYTES`] octets par piste, `mp4-param-sets-limit`) envoyés avant les images qui
//!    les citent ; contrôle de l'identité de la ressource à la fin.
//!
//! L'avancement compte les échantillons vidéo traités, rapportés à la taille du fichier.
//!
//! # Fermeture
//!
//! Comme les autres lecteurs : `close` annule la passe sans l'attendre et supprime la base ; les
//! sources d'AU gardent la base vivante tant qu'elles vivent.

use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use ma_bmff::{
    CodecConfig, Finding, Limits, ReadError, Sample, SampleBudget, SampleTables, Timeline, Track,
    parse_movie, read_tree, sample_tables, to_90k,
};
use ma_core::{
    Alignment, AuSource, Codec, Family, Message, MessageSink, Param, Progress, Severity,
};
use ma_es::{AuBoundary, AuFramer, EsEvent, FramerOptions, SyntaxLevel};
use ma_io::{BlockCache, CacheConfig, IoError, Locality, ReadAt, Source, SourceHealth};
use ma_store::{MAX_UNIT_TICKS, ReadLane, RunId, RunKind, RunStatus, Store, StoreError, TrackRow};
use ma_ts::{BytePos, IndexError, SyntaxEvents};

use super::bytes::BmffBytes;
use super::head::{EntryConf, MAX_HEAD_UNITS, Span, head_of, run_end, window_end};
use super::index::{BmffIndex, BmffSample, EntryBuilder, MAX_PENDING, TrackConf};
use super::reader::{BmffKind, BmffReader};
use super::source::BmffAuSource;
use super::tracks::{Follower, OtherPlan, classify};
use crate::es_file::{Direct, PANICKED, Sinks, Worker, read_full};
use crate::messages::{
    MP4_CODEC_UNSUPPORTED, MP4_HEAD_UNITS_LIMIT, MP4_NO_VIDEO, MP4_PARAM_SETS_LIMIT,
    MP4_PRESENTATION_ORDER, MP4_SAMPLE_ENTRY_INVALID, MP4_SAMPLES_BEYOND_FILE, MP4_TRACK_ENCRYPTED,
    MP4_TRACK_ID_DUPLICATE, MP4_TRACK_ORDER, RECOVERY_UNRESOLVED,
};
use crate::readers::{IndexOnly, after_wait, background, first_frame, index_error, syntax_level};
use crate::registry::{AlignError, FormatKind, FrameInfo, Input, MediaFile, OpenError, VideoTrack};
use crate::syntax::SyntaxAccess;

/// Images du 1er lot publié.
pub(crate) const FIRST_BATCH: u32 = 64;
/// Intervalle entre deux publications après le 1er lot (celui de l'index TS).
pub(crate) const PUBLISH_EVERY: Duration = Duration::from_millis(100);
/// Échantillons lus d'avance dans les tables (fenêtre des rangs de présentation).
pub(crate) const AHEAD: usize = MAX_PENDING;
/// Octets poussés au plus par appel au découpeur (file d'événements vidée après chaque appel).
const PUSH_BLOCK: usize = 512;
/// Morceaux de tête gardés au plus pour situer les événements du découpeur.
const MAX_SPANS: usize = 4096;
/// Lignes de jeux de paramètres au plus par piste (S2).
pub(crate) const MAX_PARAM_ROWS: u64 = 65_536;
/// Octets de jeux de paramètres au plus par piste (S2).
pub(crate) const MAX_PARAM_BYTES: u64 = 64 << 20;
/// Échantillons traités entre deux vidages des événements et deux contrôles d'annulation.
const CHECK_EVERY: u64 = 64;
/// Unités d'une piste non vidéo envoyées au plus par lot.
const FOLLOW_BATCH: usize = 4096;
/// Avance des pistes non vidéo sur la vidéo indexée (ticks de 90 kHz) : de quoi couvrir la
/// dernière image publiée et la plus longue unité comptée par l'alignement.
const FOLLOW_LEAD: i64 = 2 * MAX_UNIT_TICKS;
/// Sous-famille des messages du lecteur BMFF.
const SUB_FAMILY: &str = "mp4";
/// Identifiant (`IoError::InvalidData`) d'une lecture refusée par la structure du fichier.
const STRUCTURE: &str = "mp4-structure";

// ------------------------------------------------------------------ passe d'indexation

/// Erreur de lecture de `ma-bmff` vue par l'indexation : l'erreur de la source si elle est
/// connue.
fn read_error(bytes: &BmffBytes<'_>, e: &ReadError) -> IndexError {
    match e {
        ReadError::Cancelled => IndexError::Cancelled,
        ReadError::Io { .. } => IndexError::Io(
            bytes
                .take_error()
                .unwrap_or(IoError::InvalidData(STRUCTURE)),
        ),
        ReadError::Eof | ReadError::Invalid => IndexError::Io(IoError::InvalidData(STRUCTURE)),
    }
}

/// Constat de `ma-bmff` en message (famille `File`, sous-famille du constat ; chemin de la
/// boîte en paramètre de contexte `box`).
fn finding_message(f: &Finding) -> Message {
    let mut m = Message::new(f.def, f.severity, Family::File, f.sub.name())
        .param("box", Param::Text(f.path.to_string()))
        .at(f.offset);
    for (name, v) in &f.params {
        m = m.param(name, v.clone());
    }
    m
}

/// Offset et taille du 1er `moov` de premier niveau, d'après les en-têtes seuls (gardés).
fn find_moov(bytes: &mut BmffBytes<'_>, limits: &Limits) -> Result<Option<(u64, u64)>, ReadError> {
    use ma_bmff::ByteSource as _;
    let len = bytes.len();
    let mut at = 0u64;
    let mut seen = 0u32;
    while at.saturating_add(8) <= len && seen < limits.max_boxes {
        bytes.fetch(at, 16)?;
        let Some(h) = ma_bmff::read_header(&*bytes, at, len)? else {
            break;
        };
        if h.size < u64::from(h.header_len) {
            break;
        }
        let size = h.size.min(len - at);
        if &h.kind == b"moov" {
            return Ok(Some((at, size)));
        }
        at = at.saturating_add(size);
        seen += 1;
    }
    Ok(None)
}

/// Piste vidéo prise en charge : codec (celui de la 1re entrée prise en charge) et entrées
/// (une entrée d'un autre codec n'est pas utilisable) ; `Err(format)` pour une vidéo d'un autre
/// codec.
fn video_conf(track: &Track) -> Result<TrackConf, [u8; 4]> {
    let parsed: Vec<(Option<Codec>, EntryConf)> = track
        .entries
        .iter()
        .map(|e| {
            let (c, length_size, params) = match &e.config {
                CodecConfig::Avc(a) => {
                    let mut params = a.sps.clone();
                    params.extend(a.sps_ext.iter().cloned());
                    params.extend(a.pps.iter().cloned());
                    (Some(Codec::H264), a.length_size, params)
                }
                CodecConfig::Hevc(h) => {
                    let mut params = Vec::new();
                    for t in [32u8, 33, 34] {
                        for (_, units) in h.arrays.iter().filter(|(k, _)| *k == t) {
                            params.extend(units.iter().cloned());
                        }
                    }
                    (Some(Codec::Hevc), h.length_size, params)
                }
                CodecConfig::Mpeg2Video => (Some(Codec::Mpeg2), 0, Vec::new()),
                _ => (None, 0, Vec::new()),
            };
            let conf = EntryConf {
                length_size,
                params,
                config_offset: e.config_offset.unwrap_or(e.offset),
                encrypted: e.protection.is_some(),
                usable: false,
            };
            (c, conf)
        })
        .collect();
    let codec = parsed
        .iter()
        .find_map(|(c, _)| *c)
        .ok_or_else(|| track.entries.first().map_or([0; 4], |e| e.original))?;
    let entries = parsed
        .into_iter()
        .map(|(c, mut e)| {
            e.usable = c == Some(codec);
            e
        })
        .collect();
    Ok(TrackConf {
        track_id: track.track_id,
        codec,
        timescale: track.timescale,
        entries,
    })
}

/// Vide la file du découpeur : fautes et jeux situés dans le fichier (`spans`).
fn take_events(
    framer: &mut dyn AuFramer,
    events: &mut SyntaxEvents,
    spans: &VecDeque<Span>,
    buf: &mut Vec<EsEvent>,
) {
    framer.events(buf);
    for ev in buf.drain(..) {
        match ev {
            EsEvent::Fault(f) => {
                let at = BytePos {
                    offset: file_offset(spans, f.es_offset + u64::from(f.stream_byte)),
                    packet: None,
                };
                events.push_fault(f, Some(at));
            }
            EsEvent::ParamSet(e) => {
                let offset = file_offset(spans, e.es_offset);
                events.push_set(e, offset);
            }
        }
    }
}

/// Offset du fichier de l'octet converti `conv` : dans un morceau, son octet (jeu inséré :
/// offset de la boîte de configuration) ; sur un code de début, le morceau qui le suit.
fn file_offset(spans: &VecDeque<Span>, conv: u64) -> u64 {
    let k = spans.partition_point(|s| s.conv + s.len <= conv);
    match spans.get(k) {
        Some(s) if s.inserted => s.file,
        Some(s) => s.file + conv.saturating_sub(s.conv),
        None => spans.back().map_or(0, |s| s.file + s.len),
    }
}

/// Lecture anticipée des échantillons d'une piste : au plus [`AHEAD`] échantillons, avec leur
/// PTS, et le plus petit de ces PTS (file monotone). Sert aussi aux pistes non vidéo
/// ([`super::tracks::Follower`]).
pub(super) struct Ahead<'t> {
    iter: ma_bmff::SampleIter<'t>,
    pub(super) samples: VecDeque<Sample>,
    pub(super) pts: VecDeque<i64>,
    /// `(rang, PTS)` croissants : minimum glissant.
    mins: VecDeque<(u64, i64)>,
    /// Rang (ordre de décodage) du 1er échantillon de `samples`.
    pub(super) first: u64,
    /// Fin de la piste atteinte : échantillon hors du fichier (rang, à partir de 0), ou fin des
    /// tables.
    pub(super) beyond: Option<u64>,
    pub(super) ended: bool,
}

impl<'t> Ahead<'t> {
    pub(super) fn new(tables: &'t SampleTables) -> Ahead<'t> {
        Ahead {
            iter: tables.iter(),
            samples: VecDeque::new(),
            pts: VecDeque::new(),
            mins: VecDeque::new(),
            first: 0,
            beyond: None,
            ended: false,
        }
    }

    /// Complète la fenêtre ; un échantillon qui dépasse `len` arrête la piste.
    pub(super) fn fill(&mut self, timeline: &Timeline, len: u64) {
        while !self.ended && self.samples.len() < AHEAD {
            let Some(s) = self.iter.next() else {
                self.ended = true;
                break;
            };
            let rank = self.first + self.samples.len() as u64;
            if s.offset.saturating_add(u64::from(s.size)) > len {
                self.beyond = Some(rank);
                self.ended = true;
                break;
            }
            let pts = timeline.common(s.dts, s.cts_offset);
            while self.mins.back().is_some_and(|&(_, p)| p >= pts) {
                self.mins.pop_back();
            }
            self.mins.push_back((rank, pts));
            self.samples.push_back(s);
            self.pts.push_back(pts);
        }
    }

    /// Retire le 1er échantillon : lui, son PTS.
    pub(super) fn pop(&mut self) -> Option<(Sample, i64)> {
        let s = self.samples.pop_front()?;
        let p = self.pts.pop_front()?;
        if self.mins.front().is_some_and(|&(r, _)| r == self.first) {
            self.mins.pop_front();
        }
        self.first += 1;
        Some((s, p))
    }

    /// Plus petit PTS des échantillons de la fenêtre.
    pub(super) fn min(&self) -> Option<i64> {
        self.mins.front().map(|&(_, p)| p)
    }
}

/// Échantillon poussé au découpeur, en attente de son AU.
struct Pushed {
    /// Début de sa tête dans le flux converti.
    conv: u64,
    sample: BmffSample,
    pts: i64,
    /// Plus petit PTS des échantillons qui le suivent dans la fenêtre.
    ahead_min: Option<i64>,
    params: bool,
}

/// État de la piste vidéo en cours d'indexation.
struct TrackPass<'a> {
    conf: &'a TrackConf,
    builder: EntryBuilder,
    events: SyntaxEvents,
    /// Échantillons poussés non encore résolus, dans l'ordre.
    starts: VecDeque<Pushed>,
    spans: VecDeque<Span>,
    /// Octets convertis poussés.
    conv: u64,
    first_done: bool,
    last_publish: Instant,
    /// Entrée dont les jeux ont été donnés au découpeur en dernier ; jeux lus dans le flux
    /// depuis.
    given: Option<u32>,
    inband: bool,
    /// Lignes et octets de jeux envoyés ; plafond atteint.
    param_rows: u64,
    param_bytes: u64,
    params_capped: bool,
    /// Constats déjà émis (une fois par piste).
    reported: Reported,
    /// Plus grand PTS des échantillons lus ; publication suivie par les pistes non vidéo.
    max_pts: i64,
    followed_at: Instant,
}

/// Constats d'une piste déjà émis.
#[derive(Default)]
struct Reported {
    entry: bool,
    units: bool,
    reorder: bool,
}

impl TrackPass<'_> {
    /// Détail de l'échantillon `s`, de rang `k` (drapeaux des tables).
    fn sample(&self, k: u64, s: &Sample) -> BmffSample {
        let encrypted = self.conf.entry(s.entry).is_some_and(|e| e.encrypted);
        // Entrée inutilisable ou au-delà de 16 bits : 0 (aucune entrée, AU refusée).
        let entry = if self.conf.entry(s.entry).is_some() && s.entry <= 0xFFFF {
            s.entry
        } else {
            0
        };
        BmffSample {
            offset: s.offset,
            size: s.size,
            sample: u32::try_from(k + 1).unwrap_or(u32::MAX),
            dts_raw: i64::try_from(s.dts).unwrap_or(i64::MAX),
            cts_offset: s.cts_offset,
            period: 0,
            chunk_or_fragment: s.chunk,
            flags: u32::from(s.sync)
                | if encrypted { BmffSample::ENCRYPTED } else { 0 }
                | (entry << 16),
        }
    }

    /// Rang (ordre de décodage) du prochain échantillon de la piste.
    fn next_rank(&self) -> u64 {
        u64::from(self.builder.resolved()) + self.starts.len() as u64
    }

    /// Résout le 1er échantillon poussé, de métadonnées `au`.
    fn resolve_next(&mut self, au: Option<&AuBoundary>) {
        let Some(p) = self.starts.pop_front() else {
            return;
        };
        let d = self.builder.resolved();
        self.builder
            .resolve(p.sample, p.pts, au.map(|a| &a.meta), p.params, p.ahead_min);
        if let Some(a) = au {
            self.events.attach(a.end, d, None);
        }
    }

    /// AU rendues par le découpeur, rapportées à l'échantillon où elles commencent.
    fn add_aus(&mut self, aus: &mut Vec<AuBoundary>) {
        for au in aus.drain(..) {
            // Échantillon de début : le dernier dont la tête commence au plus 3 octets après
            // l'AU (code de début de 4 octets, dont un octet nul compté avec le précédent).
            let at = au.start.saturating_add(3);
            let Some(k) = self.starts.iter().rposition(|p| p.conv <= at) else {
                // AU commencée dans un échantillon déjà résolu (2e AU d'un échantillon).
                continue;
            };
            for _ in 0..k {
                self.resolve_next(None);
            }
            self.resolve_next(Some(&au));
        }
    }

    /// Garde au plus [`MAX_SPANS`] morceaux, et ceux des échantillons non résolus.
    fn trim_spans(&mut self) {
        let keep_from = self
            .starts
            .front()
            .map_or(self.conv, |p| p.conv)
            .saturating_sub(1 << 20);
        while self.spans.len() > MAX_SPANS
            || self
                .spans
                .front()
                .is_some_and(|s| s.conv + s.len < keep_from)
        {
            self.spans.pop_front();
        }
    }
}

/// Contexte de la passe.
struct Pass<'a> {
    src: &'a Source,
    index: &'a BmffIndex,
    cancel: &'a AtomicBool,
    syntax: SyntaxLevel,
    sinks: Sinks,
    limits: Limits,
    /// Échantillons vidéo à traiter (borne des tables), et traités (avancement).
    total: u64,
    done: u64,
}

impl Pass<'_> {
    fn check(&self) -> Result<(), IndexError> {
        if self.index.store().is_discarded() {
            return Err(IndexError::Store(StoreError::Discarded));
        }
        if self.cancel.load(Ordering::Relaxed) {
            return Err(IndexError::Cancelled);
        }
        Ok(())
    }

    /// Avancement en octets : échantillons traités rapportés à la taille du fichier.
    fn bytes_done(&self) -> u64 {
        if self.total == 0 {
            return 0;
        }
        let len = u128::from(self.src.len());
        let done = u128::from(self.done.min(self.total));
        u64::try_from(len * done / u128::from(self.total)).unwrap_or(u64::MAX)
    }

    fn warn(&mut self, m: Message) {
        self.sinks.main.push(m);
    }

    /// Verse les messages de syntaxe et envoie les jeux prêts (au plus le plafond de la piste).
    fn drain(&mut self, tp: &mut TrackPass<'_>) -> Result<(), StoreError> {
        if !tp.events.has_output() {
            return Ok(());
        }
        for m in tp.events.take_messages() {
            match &mut self.sinks.syntax {
                Some((s, _)) => s.push(m),
                None => self.sinks.main.push(m),
            }
        }
        let mut rows = tp.events.take_rows();
        if tp.params_capped {
            return Ok(());
        }
        let mut keep = 0;
        for r in &rows {
            if tp.param_rows >= MAX_PARAM_ROWS
                || tp.param_bytes + r.bytes.len() as u64 > MAX_PARAM_BYTES
            {
                tp.params_capped = true;
                break;
            }
            tp.param_rows += 1;
            tp.param_bytes += r.bytes.len() as u64;
            keep += 1;
        }
        rows.truncate(keep);
        if tp.params_capped {
            let m = Message::new(
                &MP4_PARAM_SETS_LIMIT,
                Severity::Warning,
                Family::File,
                SUB_FAMILY,
            )
            .param("track", Param::UInt(u64::from(tp.conf.track_id)))
            .param("limit", Param::UInt(tp.param_rows));
            self.warn(m);
        }
        if rows.is_empty() {
            Ok(())
        } else {
            self.index.store().put_param_sets(rows)
        }
    }

    /// Publie ce qui est publiable (`all` : fin de la piste) si le 1er lot est atteint, la
    /// cadence échue ou l'attente pleine ; points de reprise coupés et ordre de présentation
    /// rompu signalés.
    fn step(&mut self, tp: &mut TrackPass<'_>, all: bool) -> Result<(), StoreError> {
        let pending = tp.builder.resolved();
        let due = if tp.first_done {
            tp.last_publish.elapsed() >= PUBLISH_EVERY
        } else {
            pending >= FIRST_BATCH
        };
        if !(all || due || tp.builder.pending() >= MAX_PENDING) {
            self.index.advance(self.bytes_done());
            return Ok(());
        }
        let batch = tp.builder.take(all);
        for (decode_idx, frames) in tp.builder.cut.drain(..) {
            self.sinks.main.push(
                Message::new(
                    &RECOVERY_UNRESOLVED,
                    Severity::Warning,
                    Family::Video,
                    SUB_FAMILY,
                )
                .param("frames", Param::UInt(u64::from(frames)))
                .frame(decode_idx),
            );
        }
        if let Some(d) = tp.builder.reorder
            && !tp.reported.reorder
        {
            tp.reported.reorder = true;
            let m = Message::new(
                &MP4_PRESENTATION_ORDER,
                Severity::Warning,
                Family::File,
                SUB_FAMILY,
            )
            .param("track", Param::UInt(u64::from(tp.conf.track_id)))
            .param("window", Param::UInt(AHEAD as u64))
            .frame(d);
            self.warn(m);
        }
        self.drain(tp)?;
        if batch.is_some() {
            tp.first_done = true;
            tp.last_publish = Instant::now();
        }
        let done = self.bytes_done();
        self.sinks.progress(done);
        self.index.publish(tp.conf.track_id, batch, done)
    }

    /// Message une fois par piste pour une entrée d'échantillon inutilisable.
    fn bad_entry(&mut self, tp: &mut TrackPass<'_>, k: u64, entry: u32) {
        if tp.reported.entry {
            return;
        }
        tp.reported.entry = true;
        let m = Message::new(
            &MP4_SAMPLE_ENTRY_INVALID,
            Severity::Warning,
            Family::File,
            SUB_FAMILY,
        )
        .param("track", Param::UInt(u64::from(tp.conf.track_id)))
        .param("sample", Param::UInt(k + 1))
        .param("entry", Param::UInt(u64::from(entry)));
        self.warn(m);
    }

    /// Indexe la piste vidéo `conf` de tables `tables` (voir le module) ; les pistes non vidéo
    /// `followers` suivent ses publications.
    fn track(
        &mut self,
        conf: &TrackConf,
        tables: &SampleTables,
        timeline: &Timeline,
        head: &BmffBytes<'_>,
        followers: &mut [Follower<'_>],
    ) -> Result<(), IndexError> {
        let now = Instant::now();
        let mut tp = TrackPass {
            conf,
            builder: EntryBuilder::new(conf.codec),
            events: SyntaxEvents::new(conf.codec, conf.track_id, None),
            starts: VecDeque::new(),
            spans: VecDeque::new(),
            conv: 0,
            first_done: false,
            last_publish: now,
            given: None,
            inband: false,
            param_rows: 0,
            param_bytes: 0,
            params_capped: false,
            reported: Reported::default(),
            max_pts: i64::MIN,
            followed_at: now,
        };
        let mut framer = ma_es::framer_with(
            conf.codec,
            FramerOptions {
                syntax: self.syntax,
            },
        );
        let remote = self.src.locality() == Locality::Remote;
        let len = self.src.len();
        let mut ahead = Ahead::new(tables);
        let mut aus = Vec::new();
        let mut evs = Vec::new();
        let mut window = Vec::new();
        loop {
            self.check()?;
            ahead.fill(timeline, len);
            if ahead.samples.is_empty() {
                break;
            }
            let end = run_end(ahead.samples.make_contiguous(), 0, remote);
            let run: Vec<(Sample, i64)> = (0..end).filter_map(|_| ahead.pop()).collect();
            tp.max_pts = run.iter().fold(tp.max_pts, |m, r| m.max(r.1));
            ahead.fill(timeline, len);
            let base = run[0].0.offset;
            let last = &run[run.len() - 1].0;
            let n = usize::try_from(window_end(last).saturating_sub(base)).unwrap_or(0);
            window.clear();
            window.resize(n, 0);
            ma_bmff::ByteSource::read_at(head, base, &mut window)
                .map_err(|e| read_error(head, &e))?;
            // Plus petit PTS après chaque échantillon de la série : suite de la série, puis
            // fenêtre restante.
            let mut after = vec![ahead.min(); run.len()];
            for j in (0..run.len().saturating_sub(1)).rev() {
                let next = run[j + 1].1;
                after[j] = Some(after[j + 1].map_or(next, |m| m.min(next)));
            }
            for ((s, pts), ahead_min) in run.iter().zip(after) {
                self.sample_head(&mut tp, framer.as_mut(), s, *pts, ahead_min, base, &window)?;
                if self.done.is_multiple_of(CHECK_EVERY) {
                    self.check()?;
                    self.drain(&mut tp)?;
                }
            }
            self.drain(&mut tp)?;
            self.step(&mut tp, false)?;
            if tp.last_publish != tp.followed_at {
                tp.followed_at = tp.last_publish;
                self.follow(followers, Some(tp.max_pts.saturating_add(FOLLOW_LEAD)))?;
            }
        }
        if let Some(rank) = ahead.beyond {
            let m = Message::new(
                &MP4_SAMPLES_BEYOND_FILE,
                Severity::Warning,
                Family::File,
                SUB_FAMILY,
            )
            .param("track", Param::UInt(u64::from(conf.track_id)))
            .param("sample", Param::UInt(rank + 1))
            .param("announced", Param::UInt(tables.announced));
            self.warn(m);
        }
        framer.finish(&mut aus);
        take_events(framer.as_mut(), &mut tp.events, &tp.spans, &mut evs);
        tp.add_aus(&mut aus);
        let mut resolved = 0usize;
        while !tp.starts.is_empty() {
            tp.resolve_next(None);
            resolved += 1;
            if resolved.is_multiple_of(MAX_PENDING) {
                self.step(&mut tp, false)?;
            }
        }
        let added = tp.builder.resolved();
        tp.events.finish(added);
        tp.events.report_lost(framer.dropped_events());
        self.step(&mut tp, true)?;
        Ok(())
    }

    /// Unités des pistes non vidéo jusqu'à l'instant `limit` (`None` : toutes), par lots, avec
    /// leur segment et leur horizon ; coupe d'une piste à la fin du fichier signalée une fois.
    fn follow(
        &mut self,
        followers: &mut [Follower<'_>],
        limit: Option<i64>,
    ) -> Result<(), IndexError> {
        for f in followers.iter_mut() {
            if f.reported {
                continue;
            }
            loop {
                self.check()?;
                let units = f.take(limit, FOLLOW_BATCH);
                let n = units.len();
                let (seg, horizon) = f.marks();
                if n == 0 && seg.is_none() && horizon.is_none() {
                    break;
                }
                if let Some((k, false)) = f.went_back {
                    f.went_back = Some((k, true));
                    let m = Message::new(
                        &MP4_TRACK_ORDER,
                        Severity::Warning,
                        Family::File,
                        SUB_FAMILY,
                    )
                    .param("track", Param::UInt(u64::from(f.row.pid)))
                    .param("sample", Param::UInt(k + 1))
                    .param("window", Param::UInt(AHEAD as u64));
                    self.warn(m);
                }
                // Coupe notée avant l'horizon final : aucune image d'après n'est jamais
                // `Complete` (`super::align`).
                if let Some(end) = f.cut_end()
                    && self.index.cut_of(f.row.pid).is_none()
                {
                    self.index.note_cut(f.row.pid, end);
                }
                self.done += n as u64;
                self.index.store().put_units_with_segments(
                    units,
                    seg.into_iter().collect(),
                    horizon.map(|h| (f.row.pid, h)).into_iter().collect(),
                )?;
                self.index.advance(self.bytes_done());
                if n < FOLLOW_BATCH {
                    break;
                }
            }
            if f.finished() {
                f.reported = true;
                if let Some(rank) = f.ahead.beyond {
                    let m = Message::new(
                        &MP4_SAMPLES_BEYOND_FILE,
                        Severity::Warning,
                        Family::File,
                        SUB_FAMILY,
                    )
                    .param("track", Param::UInt(u64::from(f.row.pid)))
                    .param("sample", Param::UInt(rank + 1))
                    .param("announced", Param::UInt(f.announced));
                    self.warn(m);
                }
            }
        }
        Ok(())
    }

    /// Tête de l'échantillon `s` (PTS `pts`) lue dans `window` (octets à partir de `base`),
    /// poussée au découpeur ; AU rendues résolues.
    #[allow(clippy::too_many_arguments)]
    fn sample_head(
        &mut self,
        tp: &mut TrackPass<'_>,
        framer: &mut dyn AuFramer,
        s: &Sample,
        pts: i64,
        ahead_min: Option<i64>,
        base: u64,
        window: &[u8],
    ) -> Result<(), IndexError> {
        let k = tp.next_rank();
        let sample = tp.sample(k, s);
        let entry = tp.conf.entry(s.entry).filter(|_| s.entry <= 0xFFFF);
        let params = entry.is_some_and(|e| !e.params.is_empty());
        // Attente bornée (S4) : au plafond, les plus anciens sont résolus sans AU.
        if tp.starts.len() >= MAX_PENDING {
            while tp.starts.len() >= MAX_PENDING / 2 {
                tp.resolve_next(None);
            }
            self.step(tp, false)?;
        }
        tp.starts.push_back(Pushed {
            conv: tp.conv,
            sample,
            pts,
            ahead_min,
            params,
        });
        debug_assert!(
            tp.starts.len() <= MAX_PENDING,
            "{} en attente",
            tp.starts.len()
        );
        self.done += 1;
        let Some(entry) = entry else {
            // Entrée absente : rien n'est analysé, l'AU sera refusée à la lecture ; résolu tout de
            // suite s'il est seul en attente (aucune AU du découpeur à attendre).
            if tp.starts.len() == 1 {
                tp.resolve_next(None);
            }
            self.bad_entry(tp, k, s.entry);
            return Ok(());
        };
        let wlen = window.len();
        let lo = usize::try_from(s.offset - base).unwrap_or(wlen).min(wlen);
        let hi = usize::try_from(s.offset + u64::from(s.size) - base)
            .unwrap_or(wlen)
            .min(wlen);
        // Jeux donnés au découpeur : à l'entrée qui change, ou après des jeux du flux (S2).
        let insert = (s.sync || tp.given.is_none()) && (tp.given != Some(s.entry) || tp.inband);
        let src = self.src;
        let mut fetch = |at: u64, len: usize| {
            let mut v = vec![0u8; len];
            read_full(src, at, &mut v).map(|()| v)
        };
        let unit_head = head_of(tp.conf.codec, s, entry, &window[lo..hi], insert, &mut fetch)?;
        if unit_head.inserted {
            tp.given = Some(s.entry);
            tp.inband = false;
        }
        tp.inband |= unit_head.inband;
        if unit_head.units_cut && !tp.reported.units {
            tp.reported.units = true;
            let m = Message::new(
                &MP4_HEAD_UNITS_LIMIT,
                Severity::Warning,
                Family::File,
                SUB_FAMILY,
            )
            .param("track", Param::UInt(u64::from(tp.conf.track_id)))
            .param("sample", Param::UInt(k + 1))
            .param("limit", Param::UInt(MAX_HEAD_UNITS as u64));
            self.warn(m);
        }
        for sp in &unit_head.spans {
            tp.spans.push_back(Span {
                conv: tp.conv + sp.conv,
                ..*sp
            });
        }
        let mut aus = Vec::new();
        let mut evs = Vec::new();
        for part in unit_head.bytes.chunks(PUSH_BLOCK) {
            framer.push(part, &mut aus);
            take_events(framer, &mut tp.events, &tp.spans, &mut evs);
            tp.add_aus(&mut aus);
            let added = tp.builder.resolved();
            tp.events.bound(added);
        }
        tp.conv += unit_head.bytes.len() as u64;
        tp.trim_spans();
        Ok(())
    }
}

/// Passe d'indexation (voir le module) ; les messages vont dans `Store::message_sink()` (ceux
/// de la syntaxe dans l'analyse `syntax_run`, close ici).
#[allow(clippy::too_many_arguments)]
fn run(
    io: &BlockCache<Source>,
    head: Vec<u8>,
    health: &SourceHealth,
    index: &BmffIndex,
    cancel: &AtomicBool,
    syntax: SyntaxLevel,
    syntax_run: Result<Option<RunId>, StoreError>,
    limits: Limits,
) -> Result<(), IndexError> {
    let mut pass = Pass {
        src: io.source(),
        index,
        cancel,
        syntax,
        sinks: Sinks::new(index.store(), syntax_run?),
        limits,
        total: 0,
        done: 0,
    };
    let r = index_all(&mut pass, head, health);
    if let Err(e) = &r {
        let status = if matches!(e, IndexError::Cancelled) {
            RunStatus::Cancelled
        } else {
            RunStatus::Failed
        };
        let _ = pass.sinks.flush();
        let _ = pass.sinks.end(status, 0);
    }
    r
}

/// Lit le 1er `moov` de premier niveau en entier (gardé dans `bytes`), sauf au-delà de
/// `Limits::max_box_bytes` (`mp4-box-read-limit`).
fn fetch_moov(
    pass: &mut Pass<'_>,
    bytes: &mut BmffBytes<'_>,
    limits: &Limits,
) -> Result<(), IndexError> {
    let moov = find_moov(bytes, limits).map_err(|e| read_error(bytes, &e))?;
    if let Some((at, size)) = moov {
        if size <= limits.max_box_bytes {
            bytes.fetch(at, size).map_err(|e| read_error(bytes, &e))?;
        } else {
            let m = Message::new(
                &ma_bmff::messages::MP4_BOX_READ_LIMIT,
                Severity::Warning,
                Family::File,
                "Structure",
            )
            .param("box", Param::Text("moov".to_owned()))
            .param("size", Param::UInt(size))
            .param("limit", Param::UInt(limits.max_box_bytes))
            .at(at);
            pass.warn(m);
        }
    }
    Ok(())
}

/// Avertissement d'une piste vidéo chiffrée (schéma de sa 1re entrée protégée).
fn encrypted_message(track: &Track) -> Message {
    let scheme = track
        .entries
        .iter()
        .find_map(|e| e.protection.as_ref())
        .map_or_else(String::new, |p| ma_bmff::fourcc_text(p.scheme));
    Message::new(
        &MP4_TRACK_ENCRYPTED,
        Severity::Warning,
        Family::File,
        SUB_FAMILY,
    )
    .param("track", Param::UInt(u64::from(track.track_id)))
    .param("scheme", Param::Text(scheme))
}

/// Piste vidéo à indexer : piste, configuration, tables.
type VideoPlan = (Track, Arc<TrackConf>, SampleTables);

/// Film et pistes lus (étapes 1 et 2 du module) : timescale du film, vidéos, autres pistes.
type MoviePlan = (u32, Vec<VideoPlan>, Vec<OtherPlan>);

/// Film, tables des pistes vidéo et des autres pistes (étapes 1 et 2 du module) ; les octets du
/// `moov` sont lâchés au retour. Un `track_ID` déjà pris écarte la piste (S5), quelle qu'elle
/// soit ; un film sans vidéo lue s'ouvre quand même (`mp4-no-video`, information).
fn read_movie(pass: &mut Pass<'_>, head: &[u8]) -> Result<MoviePlan, IndexError> {
    let src = pass.src;
    let len = src.len();
    let limits = pass.limits.clone();
    let mut bytes = BmffBytes::new(src, pass.cancel);
    bytes.keep(0, head.to_vec());
    fetch_moov(pass, &mut bytes, &limits)?;
    let tree =
        read_tree(&bytes, 0..len, &limits, pass.cancel).map_err(|e| read_error(&bytes, &e))?;
    for f in &tree.findings {
        pass.warn(finding_message(f));
    }
    let movie =
        parse_movie(&bytes, &tree, &limits, pass.cancel).map_err(|e| read_error(&bytes, &e))?;
    for f in &movie.findings {
        pass.warn(finding_message(f));
    }
    let mut budget = SampleBudget::new(&limits);
    let mut plans: Vec<VideoPlan> = Vec::new();
    let mut others: Vec<OtherPlan> = Vec::new();
    let mut seen = HashSet::new();
    // Pistes gardées, dans l'ordre du `moov` ; configuration des vidéos lues.
    let mut chosen: Vec<(&Track, Option<TrackConf>)> = Vec::new();
    for track in &movie.tracks {
        // Identifiant déjà pris (S5) : la piste en double est écartée (l'index, les sources, la
        // garde des pistes chiffrées, la table des pistes et les unités sont par identifiant).
        if !seen.insert(track.track_id) {
            pass.warn(
                Message::new(
                    &MP4_TRACK_ID_DUPLICATE,
                    Severity::Warning,
                    Family::File,
                    SUB_FAMILY,
                )
                .param("track", Param::UInt(u64::from(track.track_id))),
            );
            continue;
        }
        let conf = if &track.handler == b"vide" {
            video_conf(track)
                .map_err(|format| {
                    pass.warn(
                        Message::new(
                            &MP4_CODEC_UNSUPPORTED,
                            Severity::Info,
                            Family::File,
                            SUB_FAMILY,
                        )
                        .param("track", Param::UInt(u64::from(track.track_id)))
                        .param("format", Param::Text(ma_bmff::fourcc_text(format))),
                    );
                })
                .ok()
        } else {
            None
        };
        chosen.push((track, conf));
    }
    // Tables des vidéos d'abord (budget d'échantillons commun : une longue piste audio placée
    // avant ne coupe pas la vidéo), puis celles des autres pistes, dans l'ordre du `moov`.
    let mut tables_of = |pass: &mut Pass<'_>, track: &Track| -> Result<SampleTables, IndexError> {
        let tables = sample_tables(&bytes, &tree, track, &limits, &budget, pass.cancel)
            .map_err(|e| read_error(&bytes, &e))?;
        budget.consume(tables.bound());
        for f in &tables.findings {
            pass.warn(finding_message(f));
        }
        Ok(tables)
    };
    for (track, conf) in &mut chosen {
        let Some(conf) = conf.take() else {
            continue;
        };
        let tables = tables_of(pass, track)?;
        if conf.encrypted() {
            pass.warn(encrypted_message(track));
        }
        plans.push(((*track).clone(), Arc::new(conf), tables));
    }
    for (track, _) in chosen
        .iter()
        .filter(|(t, _)| !plans.iter().any(|p| p.0.track_id == t.track_id))
    {
        let tables = tables_of(pass, track)?;
        let (kind, unit) = classify(track);
        others.push(OtherPlan {
            track: (*track).clone(),
            row: TrackRow {
                pid: track.track_id,
                program: 0,
                stream_type: 0,
                kind,
                unit,
            },
            tables,
        });
    }
    // Sans vidéo lue : ouvert s'il reste une autre piste (un film sans piste, ou un `moov`
    // absent, reste un échec `NoVideo`).
    if plans.is_empty() && !others.is_empty() {
        pass.warn(
            Message::new(&MP4_NO_VIDEO, Severity::Info, Family::File, SUB_FAMILY)
                .param("tracks", Param::UInt(others.len() as u64)),
        );
    }
    Ok((movie.timescale, plans, others))
}

fn index_all(pass: &mut Pass<'_>, head: Vec<u8>, health: &SourceHealth) -> Result<(), IndexError> {
    let src = pass.src;
    let len = src.len();
    let (timescale, plans, others) = read_movie(pass, &head)?;
    pass.total = plans.iter().map(|p| p.2.bound()).sum::<u64>()
        + others.iter().map(|o| o.tables.bound()).sum::<u64>();
    if !others.is_empty() {
        pass.index
            .store()
            .put_tracks(others.iter().map(|o| o.row.clone()).collect())?;
    }
    pass.index.set_others(others.len());
    for p in &plans {
        pass.index.add_track(Arc::clone(&p.1));
    }
    let mut followers: Vec<Follower<'_>> = others
        .iter()
        .map(|o| Follower::new(o, timescale, len))
        .collect();
    // Têtes : la tête de la ressource seule reste gardée.
    let mut heads = BmffBytes::new(src, pass.cancel);
    heads.keep(0, head);
    for (track, conf, tables) in &plans {
        let timeline = Timeline::of(track, timescale);
        pass.track(conf, tables, &timeline, &heads, &mut followers)?;
    }
    pass.follow(&mut followers, None)?;
    pass.sinks.flush()?;
    health.revalidate(src)?;
    health.gate(len)?;
    pass.sinks.end(RunStatus::Complete, len)?;
    pass.index.complete()?;
    Ok(())
}

/// Marque la passe terminée à sa sortie, même en panique.
struct PassEnd<'a>(&'a BmffIndex);

impl Drop for PassEnd<'_> {
    fn drop(&mut self) {
        self.0.end_pass();
    }
}

// ------------------------------------------------------------------ média

/// Fichier BMFF ouvert : pistes vidéo de l'index, sources d'AU, syntaxe (voir le module).
pub struct BmffMedia {
    kind: BmffKind,
    index: Arc<BmffIndex>,
    io: Arc<BlockCache<Source>>,
    health: Arc<SourceHealth>,
    cancel: Arc<AtomicBool>,
    worker: Mutex<Worker>,
    closed: AtomicBool,
    /// Lecteur des passes de fond (accès de fond à la syntaxe).
    background: Arc<dyn ReadAt>,
    /// Segments et décomptes des pistes lus par l'alignement.
    facts: ma_align::FactsCache,
}

impl BmffMedia {
    /// Lance l'indexation de `input` (forme `kind`) sur `store`, réglages de `reader`.
    pub(crate) fn start(
        input: Input,
        kind: BmffKind,
        store: Arc<Store>,
        reader: &BmffReader,
    ) -> BmffMedia {
        let file = input.source;
        let cfg = CacheConfig::for_locality(file.locality());
        let len = file.len();
        let syntax = syntax_level(reader.syntax);
        let syntax_run = match syntax {
            SyntaxLevel::Full => store
                .begin_run(RunKind::Syntax, String::new(), len)
                .map(Some),
            SyntaxLevel::IndexOnly => Ok(None),
        };
        let io = Arc::new(BlockCache::new(file, cfg));
        let index = Arc::new(BmffIndex::new(len, store));
        let cancel = Arc::new(AtomicBool::new(false));
        let health = Arc::new(SourceHealth::new());
        let (i, c, flag, h) = (
            Arc::clone(&io),
            Arc::clone(&index),
            Arc::clone(&cancel),
            Arc::clone(&health),
        );
        let limits = reader.limits.clone();
        let head = input.head;
        let spawned = std::thread::Builder::new()
            .name("ma-index".into())
            .spawn(move || {
                let _ended = PassEnd(&c);
                run(&i, head, &h, &c, &flag, syntax, syntax_run, limits)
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
        let direct: Arc<dyn ReadAt> = Arc::new(Direct(Arc::clone(&io)));
        BmffMedia {
            kind,
            index,
            io,
            health,
            cancel,
            worker: Mutex::new(worker),
            closed: AtomicBool::new(false),
            background: background(reader.background_reader.as_ref(), direct),
            facts: ma_align::FactsCache::default(),
        }
    }

    /// Index du fichier.
    #[must_use]
    pub fn index(&self) -> &Arc<BmffIndex> {
        &self.index
    }

    fn worker(&self) -> MutexGuard<'_, Worker> {
        self.worker.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Source d'AU de la piste vidéo `track` ; `None` si ce n'en est pas (encore) une.
    #[must_use]
    pub fn bmff_source(&self, track: u32) -> Option<BmffAuSource> {
        let conf = self.index.conf(track)?;
        Some(BmffAuSource {
            index: Arc::clone(&self.index),
            conf,
            io: Arc::clone(&self.io),
            health: Arc::clone(&self.health),
        })
    }

    /// Source d'AU d'une piste vidéo non chiffrée.
    fn clear_source(&self, track: u32) -> Option<BmffAuSource> {
        self.bmff_source(track).filter(|s| !s.conf.encrypted())
    }

    /// Attend, au plus `timeout`, une 1re image publiée ou la fin de la passe ; rend la 1re
    /// piste vidéo qui a une image.
    fn wait_frame(&self, timeout: Duration) -> Result<Option<u32>, IndexError> {
        let index = &self.index;
        index.changed.wait_while(timeout, || {
            !index.pass_ended() && index.published_total() == 0
        });
        let ended = index.pass_ended();
        let complete = index.progress().complete;
        // Passe en échec : une erreur seulement si aucune image n'a été publiée (les images
        // d'avant l'erreur restent lisibles ; `index_end` rapporte l'erreur).
        if ended && !complete && index.published_total() == 0 {
            return Err(match self.worker().wait() {
                Err(e) => e,
                Ok(()) => IndexError::Io(PANICKED),
            });
        }
        Ok(index
            .videos()
            .into_iter()
            .map(|(t, _)| t)
            .find(|&t| index.published(t) > 0))
    }
}

impl Drop for BmffMedia {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl MediaFile for BmffMedia {
    fn format(&self) -> FormatKind {
        FormatKind::Bmff(self.kind)
    }

    fn videos(&self) -> Vec<VideoTrack> {
        self.index
            .videos()
            .into_iter()
            .map(|(id, codec)| VideoTrack {
                id,
                codec,
                program: None,
            })
            .collect()
    }

    /// `None` pour une piste chiffrée (garde provisoire jusqu'à la Tâche 14 : jamais d'octets
    /// chiffrés au décodeur).
    fn source(&self, video: u32) -> Option<Arc<dyn AuSource>> {
        self.clear_source(video)
            .map(|s| Arc::new(s) as Arc<dyn AuSource>)
    }

    /// Piste chiffrée : l'index seul, AU refusées.
    fn index_source(&self, video: u32) -> Option<Arc<dyn AuSource>> {
        let s = Arc::new(self.bmff_source(video)?) as Arc<dyn AuSource>;
        Some(if self.index.conf(video)?.encrypted() {
            Arc::new(IndexOnly(s)) as Arc<dyn AuSource>
        } else {
            s
        })
    }

    fn progress(&self) -> Progress {
        self.index.progress()
    }

    fn read_bytes(&self, offset: u64, buf: &mut [u8]) -> Option<Result<(), IoError>> {
        Some(self.io.read_exact_at(offset, buf))
    }

    fn wait_first_frame(&self) -> Result<u32, OpenError> {
        let r = first_frame(
            &self.closed,
            || self.index.pass_ended(),
            |t| self.wait_frame(t),
        );
        after_wait(&self.closed, r)
    }

    /// Pistes audio et autres alignées par période (`super::align`) ; `time` est le PTS de
    /// l'image dans l'horloge commune, `duration` l'écart à l'image suivante.
    fn alignment(&self, video: u32, pres_idx: u32) -> Result<Alignment, AlignError> {
        super::align::aligned(&self.index, &self.facts, video, pres_idx)
    }

    /// Fichier sans vidéo lue mais avec au moins une autre piste (`.m4a`, `mp4-no-video`) : il
    /// s'ouvre, ses pistes et ses unités listées. Sans aucune piste (`moov` absent) : `NoVideo`.
    fn opens_without_video(&self) -> bool {
        self.index.pass_ended() && self.index.videos().is_empty() && self.index.others() > 0
    }

    fn store(&self) -> &Arc<Store> {
        self.index.store()
    }

    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.cancel.store(true, Ordering::Relaxed);
        self.index.store().discard();
    }

    /// `offset` : 1er octet de l'échantillon ; `pts`/`dts` : instants du flux (tables, sans liste
    /// d'édition) en 90 kHz ; `size` : octets de l'échantillon.
    fn frame_info(&self, video: u32, decode_idx: u32) -> Result<Option<FrameInfo>, StoreError> {
        let Some(conf) = self.index.conf(video) else {
            return Ok(None);
        };
        let Some(entry) = self.index.entry(video, decode_idx) else {
            return Ok(None);
        };
        let Some(s) = self.index.sample_on(ReadLane::Nav, video, decode_idx)? else {
            return Ok(None);
        };
        let ts = u64::from(conf.timescale);
        let dts = i128::from(s.dts_raw);
        Ok(Some(FrameInfo {
            entry,
            offset: s.offset,
            packet: None,
            pts: Some(to_90k(dts + i128::from(s.cts_offset), ts)),
            dts: Some(to_90k(dts, ts)),
            pts_estimated: false,
            size: s.size,
            damaged: false,
            params: s.params(),
            fields: 1,
            captions: s.captions(),
        }))
    }

    fn cancel_index(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    fn index_end(&self) -> Option<Result<(), OpenError>> {
        let mut worker = self.worker();
        if !worker.is_finished() {
            return None;
        }
        Some(worker.settle().map_or(Ok(()), |e| Err(index_error(e))))
    }

    fn syntax(&self, video: u32) -> Option<Arc<SyntaxAccess>> {
        let source = self.clear_source(video)?;
        Some(Arc::new(SyntaxAccess::bmff(
            source,
            Arc::clone(self.index.store()),
        )))
    }

    fn syntax_background(&self, video: u32) -> Option<Arc<SyntaxAccess>> {
        let source = self.clear_source(video)?;
        let acc = SyntaxAccess::bmff(source, Arc::clone(self.index.store()));
        Some(Arc::new(acc.background(Arc::clone(&self.background))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(conv: u64, len: u64, file: u64, inserted: bool) -> Span {
        Span {
            conv,
            len,
            file,
            inserted,
        }
    }

    #[test]
    fn converted_offsets_map_back_to_the_file() {
        let spans: VecDeque<Span> = [
            span(4, 10, 500, true),
            span(18, 20, 10_000, false),
            span(42, 5, 10_024, false),
        ]
        .into();
        // Code de début avant le 1er morceau, jeu inséré, unité du flux.
        assert_eq!(file_offset(&spans, 0), 500);
        assert_eq!(file_offset(&spans, 7), 500);
        assert_eq!(file_offset(&spans, 20), 10_002);
        assert_eq!(file_offset(&spans, 38), 10_024);
        assert_eq!(file_offset(&spans, 43), 10_025);
        assert_eq!(file_offset(&spans, 99), 10_029);
    }
}
