//! Fichier BMFF ouvert ([`BmffMedia`]) et sa passe d'indexation (fil `ma-index`).
//!
//! # Passe d'indexation (PERF.MP4.OPEN.01)
//!
//! 1. **Premier niveau** : en-têtes seulement (la tête de la ressource, déjà lue à l'ouverture,
//!    sert d'abord), jusqu'au `moov`, lu **entier** en une lecture (au plus
//!    `Limits::max_box_bytes`) ; le `mdat` n'est jamais lu en entier, même distant et le `moov`
//!    en fin de fichier.
//! 2. **Film et tables** (`ma-bmff`, sur ces octets gardés : aucune autre lecture) : pistes,
//!    entrées d'échantillon, puis `samples()` de chaque piste vidéo ; budget d'échantillons commun
//!    au film. Une vidéo de codec non pris en charge (`av01`, `vp09`…) est listée sans piste
//!    vidéo, message `mp4-codec-unsupported` (information).
//! 3. **Têtes des échantillons vidéo** ([`super::head`]) : séries d'échantillons voisins d'un même
//!    morceau lues en une lecture (en distant, un morceau par requête), converties en Annex B et
//!    passées au découpeur de `ma-es` ; chaque frontière d'AU est rapportée à l'échantillon où
//!    elle commence. Aucun octet d'un échantillon audio n'est lu.
//! 4. **Publication progressive** : un 1er lot dès 64 images ([`FIRST_BATCH`]), ensuite toutes
//!    les [`PUBLISH_EVERY`] (cadence de l'index TS) ; jeux de paramètres (table `param_sets`, offset
//!    du NAL dans le fichier, ou de la boîte `avcC`/`hvcC` pour un jeu inséré) envoyés avant les
//!    images qui les citent ; contrôle de l'identité de la ressource à la fin.
//!
//! L'avancement compte les échantillons vidéo traités, rapportés à la taille du fichier.
//!
//! # Fermeture
//!
//! Comme les autres lecteurs : `close` annule la passe sans l'attendre et supprime la base ; les
//! sources d'AU gardent la base vivante tant qu'elles vivent.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use ma_bmff::{
    CodecConfig, Limits, Movie, ReadError, Sample, SampleBudget, Timeline, Track, parse_movie,
    read_tree, samples, to_90k,
};
use ma_core::{
    Alignment, AuSource, Codec, Family, Message, MessageSink, Param, Progress, PtsOrder, Severity,
};
use ma_es::{AuBoundary, AuFramer, EsEvent, FramerOptions, SyntaxLevel};
use ma_io::{BlockCache, CacheConfig, IoError, Locality, ReadAt, Source, SourceHealth};
use ma_store::{ReadLane, RunId, RunKind, RunStatus, Store, StoreError};
use ma_ts::{BytePos, IndexError, SyntaxEvents};

use super::bytes::BmffBytes;
use super::head::{EntryConf, Span, head_of, run_end, window_end};
use super::index::{BmffIndex, BmffSample, EntryBuilder, TrackConf};
use super::reader::{BmffKind, BmffReader};
use super::source::BmffAuSource;
use crate::es_file::{Direct, PANICKED, Sinks, Worker, read_full};
use crate::messages::{MP4_CODEC_UNSUPPORTED, RECOVERY_UNRESOLVED};
use crate::readers::{after_wait, background, first_frame, index_error, syntax_level};
use crate::registry::{AlignError, FormatKind, FrameInfo, Input, MediaFile, OpenError, VideoTrack};
use crate::syntax::SyntaxAccess;

/// Images du 1er lot publié.
pub(crate) const FIRST_BATCH: u32 = 64;
/// Intervalle entre deux publications après le 1er lot (celui de l'index TS).
pub(crate) const PUBLISH_EVERY: Duration = Duration::from_millis(100);
/// Octets poussés au plus par appel au découpeur (file d'événements vidée après chaque appel).
const PUSH_BLOCK: usize = 512;
/// Morceaux de tête gardés au plus pour situer les événements du découpeur.
const MAX_SPANS: usize = 4096;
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

/// Piste vidéo prise en charge : codec et entrées ; `Err(format)` pour une vidéo d'un autre
/// codec.
fn video_conf(track: &Track) -> Result<TrackConf, [u8; 4]> {
    let mut codec = None;
    let mut entries = Vec::with_capacity(track.entries.len());
    for e in &track.entries {
        let (c, conf) = match &e.config {
            CodecConfig::Avc(a) => {
                let mut params = a.sps.clone();
                params.extend(a.sps_ext.iter().cloned());
                params.extend(a.pps.iter().cloned());
                (Some(Codec::H264), (a.length_size, params))
            }
            CodecConfig::Hevc(h) => {
                let mut params = Vec::new();
                for t in [32u8, 33, 34] {
                    for (_, units) in h.arrays.iter().filter(|(k, _)| *k == t) {
                        params.extend(units.iter().cloned());
                    }
                }
                (Some(Codec::Hevc), (h.length_size, params))
            }
            CodecConfig::Mpeg2Video => (Some(Codec::Mpeg2), (0, Vec::new())),
            _ => (None, (0, Vec::new())),
        };
        codec = codec.or(c);
        entries.push(EntryConf {
            length_size: conf.0,
            params: conf.1,
            config_offset: e.config_offset.unwrap_or(e.offset),
            encrypted: e.protection.is_some(),
        });
    }
    let codec = codec.ok_or_else(|| track.entries.first().map_or([0; 4], |e| e.original))?;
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

/// État de la piste vidéo en cours d'indexation.
struct TrackPass<'a> {
    conf: &'a TrackConf,
    list: &'a [Sample],
    builder: EntryBuilder,
    events: SyntaxEvents,
    /// Débuts convertis des échantillons poussés non encore résolus : `(début, rang)`.
    starts: VecDeque<(u64, usize)>,
    spans: VecDeque<Span>,
    /// Octets convertis poussés.
    conv: u64,
    first_done: bool,
    last_publish: Instant,
}

impl TrackPass<'_> {
    /// Détail de l'échantillon `k` (drapeaux des tables).
    fn sample(&self, k: usize) -> BmffSample {
        let s = &self.list[k];
        let encrypted = self.conf.entry(s.entry).is_some_and(|e| e.encrypted);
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
                | (s.entry.min(0xFFFF) << 16),
        }
    }

    fn has_params(&self, k: usize) -> bool {
        self.conf
            .entry(self.list[k].entry)
            .is_some_and(|e| !e.params.is_empty())
    }

    /// Résout l'échantillon suivant, de métadonnées `meta`.
    fn resolve_next(&mut self, au: Option<&AuBoundary>) {
        let d = self.builder.resolved();
        let k = d as usize;
        let sample = self.sample(k);
        let params = self.has_params(k);
        self.builder.resolve(sample, au.map(|a| &a.meta), params);
        if let Some(a) = au {
            self.events.attach(a.end, d, None);
        }
        while self.starts.front().is_some_and(|&(_, r)| r <= k) {
            self.starts.pop_front();
        }
    }

    /// AU rendues par le découpeur, rapportées à l'échantillon où elles commencent.
    fn add_aus(&mut self, aus: &mut Vec<AuBoundary>) {
        for au in aus.drain(..) {
            // Échantillon de début : le dernier dont la tête commence au plus 3 octets après
            // l'AU (code de début de 4 octets, dont un octet nul compté avec le précédent).
            let at = au.start.saturating_add(3);
            let Some(&(_, k)) = self.starts.iter().rev().find(|&&(c, _)| c <= at) else {
                // AU commencée dans un échantillon déjà résolu (2e AU d'un échantillon).
                continue;
            };
            while (self.builder.resolved() as usize) < k {
                self.resolve_next(None);
            }
            if self.builder.resolved() as usize == k {
                self.resolve_next(Some(&au));
            }
        }
    }

    /// Garde au plus [`MAX_SPANS`] morceaux, et ceux des échantillons non résolus.
    fn trim_spans(&mut self) {
        let keep_from = self
            .starts
            .front()
            .map_or(self.conv, |&(c, _)| c)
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
    /// Échantillons vidéo à traiter, et traités (avancement).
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
        u64::try_from(len * u128::from(self.done) / u128::from(self.total)).unwrap_or(u64::MAX)
    }

    /// Verse les messages de syntaxe et envoie les jeux prêts.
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
        let rows = tp.events.take_rows();
        if rows.is_empty() {
            Ok(())
        } else {
            self.index.store().put_param_sets(rows)
        }
    }

    /// Publie ce qui est publiable (`all` : fin de la piste) si le 1er lot est atteint ou la
    /// cadence échue ; points de reprise coupés par le plafond signalés.
    fn step(&mut self, tp: &mut TrackPass<'_>, all: bool) -> Result<(), StoreError> {
        let pending = tp.builder.resolved();
        let due = if tp.first_done {
            tp.last_publish.elapsed() >= PUBLISH_EVERY
        } else {
            pending >= FIRST_BATCH
        };
        if !(all || due) {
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
        self.drain(tp)?;
        if batch.is_some() {
            tp.first_done = true;
            tp.last_publish = Instant::now();
        }
        let done = self.bytes_done();
        self.sinks.progress(done);
        self.index.publish(tp.conf.track_id, batch, done)
    }

    /// Indexe la piste vidéo `conf` d'échantillons `list` (voir le module).
    fn track(
        &mut self,
        conf: &TrackConf,
        list: &[Sample],
        timeline: &Timeline,
        head: &BmffBytes<'_>,
    ) -> Result<(), IndexError> {
        let pts = list
            .iter()
            .map(|s| timeline.common(s.dts, s.cts_offset))
            .collect();
        let mut tp = TrackPass {
            conf,
            list,
            builder: EntryBuilder::new(conf.codec, pts),
            events: SyntaxEvents::new(conf.codec, conf.track_id, None),
            starts: VecDeque::new(),
            spans: VecDeque::new(),
            conv: 0,
            first_done: false,
            last_publish: Instant::now(),
        };
        let mut framer = ma_es::framer_with(
            conf.codec,
            FramerOptions {
                syntax: self.syntax,
            },
        );
        let remote = self.src.locality() == Locality::Remote;
        let mut aus = Vec::new();
        let mut evs = Vec::new();
        let mut window = Vec::new();
        let mut from = 0;
        while from < list.len() {
            self.check()?;
            let end = run_end(list, from, remote);
            let base = list[from].offset;
            let stop = window_end(&list[end - 1]);
            let n = usize::try_from(stop.saturating_sub(base)).unwrap_or(0);
            window.clear();
            window.resize(n, 0);
            ma_bmff::ByteSource::read_at(head, base, &mut window)
                .map_err(|e| read_error(head, &e))?;
            let no_entry = EntryConf::default();
            for (k, s) in list.iter().enumerate().take(end).skip(from) {
                let lo = usize::try_from(s.offset - base).unwrap_or(n).min(n);
                let hi = usize::try_from(window_end(s) - base).unwrap_or(n).min(n);
                let entry = conf.entry(s.entry).unwrap_or(&no_entry);
                let mut fetch = |at: u64, len: usize| {
                    let mut v = vec![0u8; len];
                    read_full(self.src, at, &mut v).map(|()| v)
                };
                let h = head_of(conf.codec, s, entry, &window[lo..hi], s.sync, &mut fetch)?;
                tp.starts.push_back((tp.conv, k));
                for sp in &h.spans {
                    tp.spans.push_back(Span {
                        conv: tp.conv + sp.conv,
                        ..*sp
                    });
                }
                for part in h.bytes.chunks(PUSH_BLOCK) {
                    framer.push(part, &mut aus);
                    take_events(framer.as_mut(), &mut tp.events, &tp.spans, &mut evs);
                    tp.add_aus(&mut aus);
                    let added = tp.builder.resolved();
                    tp.events.bound(added);
                }
                tp.conv += h.bytes.len() as u64;
                tp.trim_spans();
                self.done += 1;
            }
            self.drain(&mut tp)?;
            self.step(&mut tp, false)?;
            from = end;
        }
        framer.finish(&mut aus);
        take_events(framer.as_mut(), &mut tp.events, &tp.spans, &mut evs);
        tp.add_aus(&mut aus);
        while (tp.builder.resolved() as usize) < tp.builder.len() {
            tp.resolve_next(None);
        }
        let added = tp.builder.resolved();
        tp.events.finish(added);
        tp.events.report_lost(framer.dropped_events());
        self.step(&mut tp, true)?;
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

fn index_all(pass: &mut Pass<'_>, head: Vec<u8>, health: &SourceHealth) -> Result<(), IndexError> {
    let src = pass.src;
    let len = src.len();
    let limits = pass.limits.clone();
    let (movie, tracks) = {
        let mut bytes = BmffBytes::new(src, pass.cancel);
        bytes.keep(0, head.clone());
        let moov = find_moov(&mut bytes, &limits).map_err(|e| read_error(&bytes, &e))?;
        if let Some((at, size)) = moov
            && size <= limits.max_box_bytes
        {
            bytes.fetch(at, size).map_err(|e| read_error(&bytes, &e))?;
        }
        let tree =
            read_tree(&bytes, 0..len, &limits, pass.cancel).map_err(|e| read_error(&bytes, &e))?;
        let movie =
            parse_movie(&bytes, &tree, &limits, pass.cancel).map_err(|e| read_error(&bytes, &e))?;
        let mut budget = SampleBudget::new(&limits);
        let mut tracks = Vec::new();
        for track in movie.tracks.iter().filter(|t| &t.handler == b"vide") {
            match video_conf(track) {
                Ok(conf) => {
                    let list = samples(&bytes, &tree, track, &limits, &mut budget, pass.cancel)
                        .map_err(|e| read_error(&bytes, &e))?;
                    tracks.push((track.clone(), conf, list.samples));
                }
                Err(format) => pass.sinks.main.push(
                    Message::new(
                        &MP4_CODEC_UNSUPPORTED,
                        Severity::Info,
                        Family::File,
                        SUB_FAMILY,
                    )
                    .param("track", Param::UInt(u64::from(track.track_id)))
                    .param("format", Param::Text(ma_bmff::fourcc_text(format))),
                ),
            }
        }
        (movie, tracks)
    };
    pass.total = tracks.iter().map(|t| t.2.len() as u64).sum();
    let confs: Vec<Arc<TrackConf>> = tracks.iter().map(|t| Arc::new(t.1.clone())).collect();
    for c in &confs {
        pass.index.add_track(Arc::clone(c));
    }
    // Têtes : la tête de la ressource seule reste gardée.
    let mut heads = BmffBytes::new(src, pass.cancel);
    heads.keep(0, head);
    for ((track, conf, list), _) in tracks.iter().zip(&confs) {
        let timeline = Timeline::of(track, movie_timescale(&movie));
        pass.track(conf, list, &timeline, &heads)?;
    }
    pass.sinks.flush()?;
    health.revalidate(src)?;
    health.gate(len)?;
    pass.sinks.end(RunStatus::Complete, len)?;
    pass.index.complete()?;
    Ok(())
}

fn movie_timescale(m: &Movie) -> u32 {
    m.timescale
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

    /// Attend, au plus `timeout`, une 1re image publiée ou la fin de la passe ; rend la 1re
    /// piste vidéo qui a une image.
    fn wait_frame(&self, timeout: Duration) -> Result<Option<u32>, IndexError> {
        let index = &self.index;
        index.changed.wait_while(timeout, || {
            !index.pass_ended() && index.published_total() == 0
        });
        let ended = index.pass_ended();
        let complete = index.progress().complete;
        if ended && !complete {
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

    /// Durée de l'image `pres_idx` (90 kHz) : écart au PTS de l'image suivante en
    /// présentation, sinon à celui de la précédente.
    fn frame_duration(&self, track: u32, pres_idx: u32) -> i64 {
        let pts = |p: u32| {
            self.index
                .decode_idx_of(track, p)
                .and_then(|d| self.index.entry(track, d))
                .map(|e| e.pts)
        };
        match (pts(pres_idx), pts(pres_idx + 1)) {
            (Some(a), Some(b)) => b - a,
            (Some(a), None) => pres_idx.checked_sub(1).and_then(pts).map_or(0, |p| a - p),
            _ => 0,
        }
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

    fn source(&self, video: u32) -> Option<Arc<dyn AuSource>> {
        self.bmff_source(video)
            .map(|s| Arc::new(s) as Arc<dyn AuSource>)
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

    /// Aucune autre piste alignée ici (pistes audio et autres : Tâche 9) ; `time` est le PTS de
    /// l'image dans l'horloge commune, `duration` l'écart à l'image suivante.
    fn alignment(&self, video: u32, pres_idx: u32) -> Result<Alignment, AlignError> {
        if self.index.conf(video).is_none() {
            return Err(AlignError::UnknownVideo);
        }
        let d = self
            .index
            .decode_idx_of(video, pres_idx)
            .ok_or(AlignError::NotPublished)?;
        let entry = self.index.entry(video, d).ok_or(AlignError::NotPublished)?;
        let s = self
            .index
            .sample_on(ReadLane::Query, video, d)?
            .ok_or(AlignError::NotPublished)?;
        Ok(Alignment {
            video_pid: video,
            pres_idx,
            order: PtsOrder::Presentation,
            time: entry.pts,
            duration: self.frame_duration(video, pres_idx),
            captions: s.captions(),
            tracks: Vec::new(),
        })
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
        let source = self.bmff_source(video)?;
        Some(Arc::new(SyntaxAccess::bmff(
            source,
            Arc::clone(self.index.store()),
        )))
    }

    fn syntax_background(&self, video: u32) -> Option<Arc<SyntaxAccess>> {
        let source = self.bmff_source(video)?;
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
