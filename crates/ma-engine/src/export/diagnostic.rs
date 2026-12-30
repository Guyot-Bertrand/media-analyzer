//! Export de diagnostic (DIAG.EXPORT.01) : de quoi étudier un défaut loin de la machine où il est vu, dans un
//! texte fait pour être envoyé. Rien n'y entre que par [`Line`], qui n'accepte ni nom réel ni texte
//! quelconque (DIAG.PRIV.01, voir [`super::names`]) ; aucun octet de charge d'un paquet n'est écrit.
//!
//! - **Forme** : un en-tête dans la langue demandée, puis des sections titrées ; sous les titres, des
//!   lignes `clé=valeur` identiques en toute langue.
//! - **Session** : ouverte, en cours d'ouverture ou en échec. Sans média, un fichier local est relu pour
//!   ses premiers paquets s'il est un TS ; sinon la section dit pourquoi elle est vide.
//! - **Lecture seule** : aucun décodage n'est lancé (les issues viennent de `Session::decode_log`), aucune
//!   analyse non plus ; la base est lue sur la voie des analyses.
//! - **Bornes** : chaque section a la sienne et dit combien de lignes manquent ; le fichier fait
//!   [`DIAG_MAX_BYTES`] au plus. Une section illisible dit son erreur, et les suivantes sont écrites.
//! - **Annulation** : consultée à chaque ligne d'index et pendant l'ouverture et les lectures du fichier,
//!   faites sur un fil à part : un serveur ou un disque qui ne répond pas ne la retient pas. Rien ne reste
//!   au chemin demandé.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use ma_core::{
    AuSource, Codec, DependsOn, FrameEntry, Integrity, LostCount, Message, MessageSink, RapKind,
    StampSource,
};
use ma_io::{IoError, ReadAt, read_head};
use ma_open::ott::VariantRef;
use ma_open::{FormatKind, Location, MediaFile, Resolver, RootKind};
use ma_store::{PageFrom, ReadLane, RunScope, StoreError};
use ma_ts::{AuInfo, PacketFormat, PacketScanner, ScanEvent, StreamKind, TsIndex};

use super::names::{self, Line, Names, Safe};
use super::{JobSink, Sink};
use crate::api::{
    ApiError, DIAG_AROUND_PACKETS, DIAG_FIRST_PACKETS, DIAG_MAX_BYTES, DiagnosticExport, HwDecode,
    JobResult, JobStep, LifecycleMessage, Locale, MsgRef, ParamValue, StreamKindName,
};
use crate::atomic::{self, AtomicFile};
use crate::convert;
use crate::engine::Versions;
use crate::fluent::Renderer;
use crate::hooks::{ExportHook, ExportPoint};
use crate::messages as text;
use crate::report;
use crate::sched::JobCtx;
use crate::session::{DecodeKept, Session};

/// Lignes au plus d'une liste du conteneur (programmes et flux, pistes, variantes, rendus).
const MAX_TRACKS: usize = 500;
/// Entrées d'index au plus.
const MAX_ENTRIES: usize = 400;
/// Messages décrits un à un, au plus.
const MAX_MESSAGES: u32 = 500;
/// Groupes (message, PID) comptés au plus.
const MAX_GROUPS: u32 = 100_000;
/// Images de part et d'autre de l'image choisie, quand rien ne les rattache à des paquets, et dans la
/// section du décodage.
const NEAR: u32 = 16;
/// Entrées lues au plus, en tout, pour chercher d'où se décodent les images décrites.
const START_BUDGET: u32 = 500_000;
/// Types d'unités écrits au plus par paquet.
const MAX_UNITS: usize = 16;
/// Paquets lus au-delà d'une plage : de quoi se resynchroniser à sa fin.
const MARGIN: u64 = 16;
/// Octets par lecture.
const CHUNK: usize = 64 << 10;
/// Période de consultation de l'annulation pendant une lecture.
const POLL: Duration = Duration::from_millis(50);
/// Place gardée pour la dernière ligne.
const TAIL: u64 = 128;

/// Export à faire.
pub(crate) struct DiagnosticJob {
    pub export: DiagnosticExport,
    pub locale: Locale,
    pub versions: Versions,
    pub hw_decode: HwDecode,
    pub journal: Vec<LifecycleMessage>,
    /// Fichier de la session ; `None` pour une URL.
    pub local: Option<PathBuf>,
    pub resolver: Arc<dyn Resolver>,
    pub session: Arc<Session>,
}

/// Écrivain : ne connaît que des [`Line`], et s'arrête à [`DIAG_MAX_BYTES`].
struct Out<'a> {
    to: &'a mut dyn Write,
    written: u64,
    /// Lignes jetées, la place manquant.
    dropped: u64,
    names: Names,
}

impl Out<'_> {
    fn line(&mut self, l: &Line) -> Result<(), ApiError> {
        let len = l.as_str().len() as u64 + 1;
        if self.dropped > 0 || self.written + len > DIAG_MAX_BYTES - TAIL {
            self.dropped += 1;
            return Ok(());
        }
        self.put(l, len)
    }

    fn put(&mut self, l: &Line, len: u64) -> Result<(), ApiError> {
        self.written += len;
        self.to
            .write_all(l.as_str().as_bytes())
            .and_then(|()| self.to.write_all(b"\n"))
            .map_err(|e| atomic::io(&e))
    }

    /// Dit combien de lignes une borne a retirées.
    fn missing(&mut self, lines: u64) -> Result<(), ApiError> {
        if lines == 0 {
            return Ok(());
        }
        self.line(&Line::default().kv("missing-lines", lines))
    }

    fn end(&mut self) -> Result<(), ApiError> {
        if self.dropped == 0 {
            return Ok(());
        }
        let l = Line::default()
            .kv("file-truncated-at", DIAG_MAX_BYTES)
            .kv("missing-lines", self.dropped);
        self.put(&l, 0)
    }

    /// Message et ses paramètres.
    fn message(&mut self, mut l: Line, m: &MsgRef) -> Line {
        l = l.kv("id", self.names.id(&m.id));
        for (k, v) in &m.params {
            let value = self.names.value(&m.id, k, v);
            l = l.pair(&self.names.param(k), &value);
        }
        l
    }

    /// Erreur : son genre, sa raison et ses codes, jamais son texte.
    fn error(&mut self, l: Line, e: &ApiError) -> Line {
        let of = |l: Line, kind: &'static str| l.kv("error", kind);
        match e {
            ApiError::NoSession => of(l, "no_session"),
            ApiError::SessionClosed { .. } => of(l, "session_closed"),
            ApiError::NotReady { reason } => of(l, "not_ready").kv("reason", Safe::of(*reason)),
            ApiError::UnknownVideo { video } => of(l, "unknown_video").kv("video", *video),
            ApiError::UnknownFrame { video, .. } => of(l, "unknown_frame").kv("video", *video),
            ApiError::UnknownJob { .. } => of(l, "unknown_job"),
            ApiError::InvalidRequest { field } => {
                of(l, "invalid_request").kv("reason", Safe::of(*field))
            }
            ApiError::Cancelled => of(l, "cancelled"),
            ApiError::Io { kind, net } => {
                let l = of(l, "io").kv("reason", Safe::of(*kind));
                let Some(n) = net else { return l };
                l.kv("net", Safe::of(n.kind))
                    .opt("status", n.status)
                    .kv("url", self.names.url(&n.url))
            }
            ApiError::NotDecodable { reason, missing } => of(l, "not_decodable")
                .kv("reason", Safe::of(*reason))
                .opt("missing", *missing),
            ApiError::Unsupported { reason } => {
                of(l, "unsupported").kv("reason", Safe::of(*reason))
            }
            ApiError::SettingsChanged => of(l, "settings_changed"),
            ApiError::Decode { message } => self.message(of(l, "decode"), message),
            ApiError::Workspace { message } => self.message(of(l, "workspace"), message),
            ApiError::Internal { message } => self.message(of(l, "internal"), message),
            ApiError::InitIncompatible { message } => {
                self.message(of(l, "init_incompatible"), message)
            }
            ApiError::Download { message } => self.message(of(l, "download"), message),
            ApiError::Manifest { message } => self.message(of(l, "manifest"), message),
        }
    }
}

/// Session lue au début de l'export.
struct State {
    media: Option<Arc<dyn MediaFile>>,
    kept: DecodeKept,
    /// `decode_idx` de l'image choisie, si elle est indexée.
    chosen: Option<u32>,
}

/// Travail de la tâche : écrit l'export, rend `JobResult::Unit`.
///
/// # Errors
/// `Cancelled`, `Io` (dossier absent, droits, écriture).
pub(crate) fn run(
    ctx: &JobCtx,
    job: &DiagnosticJob,
    hook: Option<&ExportHook>,
) -> Result<JobResult, ApiError> {
    let sink = JobSink { ctx, hook };
    let media = job.session.media();
    let chosen = job.export.picture.and_then(|p| {
        let src = media.as_ref()?.index_source(p.video)?;
        src.decode_idx_of(p.pres_idx)
    });
    let state = State {
        media,
        kept: job.session.decode_log.kept(),
        chosen,
    };
    sink.point(ExportPoint::Counted);
    stop(&sink)?;
    let mut file =
        AtomicFile::export(std::path::Path::new(&job.export.path), job.session.opened())?;
    let renderer = Renderer::new(job.locale);
    let mut out = Out {
        to: file.writer(),
        written: 0,
        dropped: 0,
        names: Names::default(),
    };
    // Ce que les sections pourront dire de cette source.
    let content = match state.media.as_deref().map(MediaFile::format) {
        None => text::EXPORT_DIAG_CONTENT_UNOPENED,
        Some(FormatKind::Ts { .. }) => text::EXPORT_DIAG_CONTENT,
        Some(_) => text::EXPORT_DIAG_CONTENT_INDEX,
    };
    for def in [
        text::EXPORT_DIAG_TITLE,
        content,
        text::EXPORT_DIAG_ABSENT,
        text::EXPORT_DIAG_NAMES,
        text::EXPORT_DIAG_REVIEW,
    ] {
        out.line(&Line::text(&Safe::rendered(&renderer, def)))?;
    }
    // Paquets décrits (numéros), lus par la section de l'index.
    let mut shown = Vec::new();
    let sections = [
        text::EXPORT_DIAG_VERSIONS,
        text::EXPORT_DIAG_SESSION,
        text::EXPORT_DIAG_CONTAINER,
        text::EXPORT_DIAG_PACKETS,
        text::EXPORT_DIAG_ENTRIES,
        text::EXPORT_DIAG_MESSAGES,
        text::EXPORT_DIAG_JOURNAL,
        text::EXPORT_DIAG_DECODING,
    ];
    let count = sections.len() as u64;
    for (i, def) in (0u64..).zip(sections) {
        out.line(&Line::default())?;
        out.line(&Line::title(&Safe::rendered(&renderer, def)))?;
        let done = match i {
            0 => versions(&mut out, job),
            1 => session(&mut out, job, &state),
            2 => container(&mut out, &state),
            3 => packets(&mut out, job, &state, &sink).map(|p| shown = p),
            4 => entries(&mut out, job, &state, &shown, &sink),
            5 => messages(&mut out, &state, &sink),
            6 => journal(&mut out, job),
            _ => decoding(&mut out, job, &state),
        };
        // Annulée ou session fermée : la base et les lectures échouent aussi, sans que ce soit à dire.
        stop(&sink)?;
        if let Err(e) = done {
            let l = out.error(Line::default().flag("section-incomplete", true), &e);
            out.line(&l)?;
        }
        sink.progress(super::progress(i + 1, count), JobStep::Writing);
        sink.point(ExportPoint::PageWritten);
        stop(&sink)?;
    }
    out.end()?;
    sink.progress(1.0, JobStep::Finishing);
    file.commit()?;
    Ok(JobResult::Unit)
}

fn stop(sink: &dyn Sink) -> Result<(), ApiError> {
    if sink.cancelled() {
        return Err(ApiError::Cancelled);
    }
    Ok(())
}

fn db(e: impl std::borrow::Borrow<StoreError>) -> ApiError {
    convert::store_error(e.borrow())
}

// ------------------------------------------------------------------ versions et session

fn versions(out: &mut Out<'_>, job: &DiagnosticJob) -> Result<(), ApiError> {
    out.line(
        &Line::default()
            .kv("app", names::version(&job.versions.app))
            .kv("ffmpeg", names::version(&job.versions.ffmpeg)),
    )?;
    let release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let (name, version) = names::system(&release);
    out.line(
        &Line::default()
            .kv("system", name)
            .kv("version", version)
            .kv("arch", std::env::consts::ARCH),
    )
}

fn session(out: &mut Out<'_>, job: &DiagnosticJob, state: &State) -> Result<(), ApiError> {
    let (status, error, frames, video) = {
        let d = job.session.lock();
        (d.state, d.error.clone(), d.frames.clone(), d.video)
    };
    let path = job.session.path.to_string_lossy();
    let place = if job.local.is_some() {
        Line::default().kv("file", out.names.path(&path))
    } else {
        Line::default().kv("url", out.names.url(&path))
    };
    out.line(&place)?;
    let mut l = Line::default()
        .kv("state", Safe::of(status))
        .opt("video", video);
    if let Some(e) = &error {
        l = out.error(l, e);
    }
    out.line(&l)?;
    let mode = match frames {
        None => Safe::from("never-started"),
        Some(f) => Safe::of(f.mode()),
    };
    out.line(
        &Line::default()
            .kv("hw-decode", Safe::of(job.hw_decode))
            .kv("decode-mode", mode),
    )?;
    for f in &state.kept.fallbacks {
        let l = Line::default()
            .flag("fallback", true)
            .kv("video", f.video)
            .opt("picture", f.pres_idx);
        let l = out.message(l, &f.reason);
        out.line(&l)?;
    }
    Ok(())
}

// --------------------------------------------------------------------------- conteneur

fn codec(c: Codec) -> Safe {
    Safe::of(convert::codec(c))
}

fn stream_kind(l: Line, kind: StreamKindName) -> Line {
    let (kind, codec) = match kind {
        StreamKindName::Video => ("video", None),
        StreamKindName::Audio { codec } => ("audio", codec),
        StreamKindName::Subtitles => ("subtitles", None),
        StreamKindName::Teletext => ("teletext", None),
        StreamKindName::Scte35 => ("scte35", None),
        StreamKindName::Data => ("data", None),
    };
    l.kv("kind", kind).opt("codec", codec.map(Safe::of))
}

fn container(out: &mut Out<'_>, state: &State) -> Result<(), ApiError> {
    let Some(media) = state.media.as_deref() else {
        return out.line(
            &Line::default()
                .kv("container", "unavailable")
                .kv("reason", "not-open"),
        );
    };
    let format = media.format();
    let mut l = Line::default();
    l = match format.root() {
        RootKind::TransportStream { format } => {
            l.kv("format", "ts").kv("packet-size", format.size())
        }
        RootKind::RawEs { codec: c } => l.kv("format", "es").kv("codec", codec(c)),
        RootKind::Bmff { kind } => l.kv("format", Safe::of(crate::bmff::kind_name(kind))),
        RootKind::Other(name) => l.kv("format", name),
        _ => l.kv("format", "unknown"),
    };
    if let FormatKind::Ts { start, .. } = format {
        l = l.kv("start", start);
    }
    let p = media.progress();
    out.line(
        &l.kv("index-complete", p.complete)
            .kv("bytes-done", p.bytes_done)
            .kv("bytes-total", p.bytes_total),
    )?;
    for v in media.videos() {
        out.line(
            &Line::default()
                .kv("video", v.id)
                .kv("codec", codec(v.codec))
                .opt("program", v.program)
                .opt("pictures", media.index_source(v.id).map(|s| s.len())),
        )?;
    }
    let mut left = List::new(MAX_TRACKS);
    programs(out, media, &mut left)?;
    tracks(out, media, &mut left)?;
    manifest(out, media, &mut left)?;
    out.missing(left.missing)
}

/// Lignes d'une liste : celles qui dépassent sa borne sont comptées.
struct List {
    left: usize,
    missing: u64,
}

impl List {
    fn new(max: usize) -> List {
        List {
            left: max,
            missing: 0,
        }
    }

    fn take(&mut self) -> bool {
        if self.left == 0 {
            self.missing += 1;
            return false;
        }
        self.left -= 1;
        true
    }
}

fn programs(out: &mut Out<'_>, media: &dyn MediaFile, left: &mut List) -> Result<(), ApiError> {
    let Some((ts, _)) = media.ts_structure() else {
        return Ok(());
    };
    for p in &ts.programs {
        if left.take() {
            let mut l = Line::default()
                .kv("program", p.number)
                .kv("pmt-pid", pid(p.pmt_pid))
                .opt("pcr-pid", p.pcr_pid.map(pid));
            if let Some(s) = &p.service {
                l = l
                    .kv("service-id", s.service_id)
                    .kv("service", out.names.text(&s.name))
                    .kv("provider", out.names.text(&s.provider));
            }
            out.line(&l)?;
        }
        for s in &p.streams {
            if !left.take() {
                continue;
            }
            let l = Line::default()
                .kv("stream", pid(s.pid))
                .kv("program", p.number)
                .kv("stream-type", Safe::hex(s.stream_type.into(), 2));
            let l = match s.kind {
                StreamKind::Video(c) => l.kv("kind", "video").opt("codec", c.map(codec)),
                other => stream_kind(l, crate::structure::stream_kind(other)),
            };
            out.line(
                &l.flag("pcr", s.carries_pcr)
                    .flag("analysed", s.analysed)
                    .flag("id3", s.id3),
            )?;
        }
    }
    Ok(())
}

fn tracks(out: &mut Out<'_>, media: &dyn MediaFile, left: &mut List) -> Result<(), ApiError> {
    let Some(b) = media.bmff() else {
        return Ok(());
    };
    let (s, _) = b.structure();
    for t in s.movies.iter().flat_map(|m| &m.tracks) {
        if !left.take() {
            continue;
        }
        let l = stream_kind(
            Line::default().kv("track", t.track_id),
            crate::bmff::stream_kind(t),
        );
        let format = t.codec.map(ma_bmff::fourcc_text);
        let format = format.map(|f| out.names.fourcc(&f));
        out.line(
            &l.opt("sample-format", format)
                .opt("samples", s.stats_of(t.track_id).map(|x| x.samples))
                .kv("timescale", t.timescale)
                .kv("edits", t.edits)
                .flag("encrypted", t.encrypted),
        )?;
    }
    Ok(())
}

fn manifest(out: &mut Out<'_>, media: &dyn MediaFile, left: &mut List) -> Result<(), ApiError> {
    let Some(ott) = media.ott() else {
        return Ok(());
    };
    let m = &ott.manifest;
    let l = Line::default()
        .kv("manifest", Safe::of(m.format))
        .kv("live", m.live)
        .kv("encrypted", m.encrypted)
        .kv("variants", m.variants.len())
        .kv("renditions", m.renditions.len());
    let l = match ott.variant {
        Some(VariantRef::Variant(v)) => l.kv("open-variant", v),
        Some(VariantRef::Rendition(r)) => l.kv("open-rendition", r),
        None => l,
    };
    out.line(&l)?;
    for v in &m.variants {
        if !left.take() {
            continue;
        }
        let codecs = v.codecs.as_deref().map(|c| out.names.codecs(c));
        let mut l = Line::default()
            .kv("variant", v.id)
            .opt("bandwidth", v.bandwidth)
            .opt("codecs", codecs)
            .opt("width", v.resolution.map(|r| r.0))
            .opt("height", v.resolution.map(|r| r.1))
            .kv("segments", v.segments);
        if let Some(e) = &v.error {
            let (kind, status) = convert::net_name(e);
            l = l.kv("net", Safe::of(kind)).opt("status", status);
        }
        out.line(&l.flag("encrypted", v.encryption.is_some()))?;
    }
    for r in &m.renditions {
        if !left.take() {
            continue;
        }
        let language = r.language.as_deref().map(|t| out.names.text(t));
        let mut l = Line::default()
            .kv("rendition", r.id)
            .kv("kind", Safe::of(r.kind))
            .kv("name", out.names.text(&r.name))
            .kv("group", out.names.text(&r.group_id))
            .opt("language", language);
        if let Some(e) = &r.error {
            let (kind, status) = convert::net_name(e);
            l = l.kv("net", Safe::of(kind)).opt("status", status);
        }
        out.line(&l)?;
    }
    Ok(())
}

fn pid(p: u16) -> Safe {
    Safe::hex(p.into(), 4)
}

// ----------------------------------------------------------------------------- paquets

type Read = dyn Fn(u64, &mut [u8]) -> Result<(), IoError> + Send + Sync;

/// Octets d'un TS, quelle que soit leur origine.
struct Bytes {
    read: Arc<Read>,
    len: u64,
    format: PacketFormat,
    /// 0x47 du premier paquet.
    start: u64,
}

impl Bytes {
    fn of_media(media: &Arc<dyn MediaFile>) -> Option<Bytes> {
        let FormatKind::Ts { format, start } = media.format() else {
            return None;
        };
        let from = Arc::clone(media);
        Some(Bytes {
            read: Arc::new(move |offset, buf| {
                from.read_bytes(offset, buf)
                    .unwrap_or(Err(IoError::InvalidData("no-bytes")))
            }),
            len: media.progress().bytes_total,
            format,
            start,
        })
    }

    /// Fichier d'une session sans média ; `Ok(None)` : pas un TS. Ouvert et reconnu sur un fil à part, que
    /// l'annulation n'attend pas : un `open(2)` peut ne jamais revenir (partage réseau muet, tube nommé).
    fn of_file(
        path: PathBuf,
        resolver: Arc<dyn Resolver>,
        sink: &dyn Sink,
    ) -> Result<Option<Bytes>, ApiError> {
        let rx = aside(move |tx| {
            let _ = tx.send(Bytes::probe(path, resolver.as_ref()));
        })?;
        next(&rx, sink)?
    }

    fn probe(path: PathBuf, resolver: &dyn Resolver) -> Result<Option<Bytes>, ApiError> {
        let source = resolver
            .open(&Location::File(path))
            .map_err(|e| convert::io_error(&e))?;
        let head =
            read_head(&source, ma_io::PROBE_BYTES).map_err(|e| convert::open_error(&e.into()))?;
        Ok(ma_ts::detect_format(&head).map(|(format, start)| Bytes {
            len: source.len(),
            read: Arc::new(move |offset, buf| read_all(&source, offset, buf)),
            format,
            start: start as u64,
        }))
    }

    /// Lit `from..to` sur un fil à part, que l'annulation n'attend pas ; avec l'erreur qui a arrêté la
    /// lecture, ce qui la précède est rendu.
    fn get(
        &self,
        from: u64,
        to: u64,
        sink: &dyn Sink,
    ) -> Result<(Vec<u8>, Option<ApiError>), ApiError> {
        let len = usize::try_from(to.saturating_sub(from)).unwrap_or(0);
        let read = Arc::clone(&self.read);
        let rx = aside(move |tx| {
            let mut at = from;
            let mut left = len;
            while left > 0 {
                let mut chunk = vec![0; left.min(CHUNK)];
                let r = read(at, &mut chunk).map(|()| chunk);
                let failed = r.is_err();
                at += CHUNK as u64;
                left = left.saturating_sub(CHUNK);
                if tx.send(r).is_err() || failed {
                    return;
                }
            }
        })?;
        let mut out = Vec::with_capacity(len);
        while out.len() < len {
            match next(&rx, sink)? {
                Ok(chunk) => out.extend(chunk),
                Err(e) => return Ok((out, Some(convert::io_error(&e)))),
            }
        }
        Ok((out, None))
    }
}

/// Fait `work` sur un fil à part, jamais joint : bloqué dans un appel du système, il finit avec lui, sans
/// retenir la tâche ni un fil de l'ordonnanceur.
fn aside<T: Send + 'static>(
    work: impl FnOnce(&mpsc::Sender<T>) + Send + 'static,
) -> Result<mpsc::Receiver<T>, ApiError> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("ma-diag-read".into())
        .spawn(move || work(&tx))
        .map_err(|_| convert::internal())?;
    Ok(rx)
}

/// Prochain envoi d'un fil d'[`aside`], l'annulation consultée toutes les [`POLL`].
///
/// # Errors
/// `Cancelled` ; `Internal` si le fil s'est arrêté sans tout rendre (il a paniqué).
fn next<T>(rx: &mpsc::Receiver<T>, sink: &dyn Sink) -> Result<T, ApiError> {
    loop {
        stop(sink)?;
        match rx.recv_timeout(POLL) {
            Ok(v) => return Ok(v),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err(convert::internal()),
        }
    }
}

fn read_all(src: &dyn ReadAt, offset: u64, buf: &mut [u8]) -> Result<(), IoError> {
    let mut done = 0;
    while done < buf.len() {
        let got = src.read_at(offset + done as u64, &mut buf[done..])?;
        if got == 0 {
            return Err(IoError::Truncated {
                expected_len: offset + buf.len() as u64,
                actual_len: offset + done as u64,
            });
        }
        done += got;
    }
    Ok(())
}

/// Octets déjà lus, à leur place dans le fichier.
struct Window {
    from: u64,
    bytes: Vec<u8>,
}

impl ReadAt for Window {
    fn len(&self) -> u64 {
        self.from + self.bytes.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, IoError> {
        let have = offset
            .checked_sub(self.from)
            .and_then(|at| self.bytes.get(usize::try_from(at).ok()?..))
            .unwrap_or_default();
        let n = have.len().min(buf.len());
        buf[..n].copy_from_slice(&have[..n]);
        Ok(n)
    }
}

/// Messages de la relecture : le rapport les a déjà.
struct Discard;

impl MessageSink for Discard {
    fn push(&mut self, _: Message) {}
}

/// Paquets `from..to`, situés par un paquet connu : (numéro, position).
struct Range {
    from: u64,
    to: u64,
    anchor: (u64, u64),
}

/// Premier et dernier paquet d'une image : (numéro, position).
fn span(au: &AuInfo) -> [(u64, u64); 2] {
    let first = (au.packet_index, au.start.packet_offset);
    let last = first.0 + u64::from(au.packet_span);
    [first, (last, au.end.packet_offset.max(first.1))]
}

/// Plages décrites : le début du fichier, et autour de l'image de paquets `picture` ; fondues quand elles se
/// touchent.
fn ranges(start: u64, picture: Option<[(u64, u64); 2]>) -> Vec<Range> {
    let mut out = vec![Range {
        from: 0,
        to: DIAG_FIRST_PACKETS.into(),
        anchor: (0, start),
    }];
    let Some([first, last]) = picture else {
        return out;
    };
    let around = u64::from(DIAG_AROUND_PACKETS);
    let mut add = |from: u64, to: u64, anchor| match out.last_mut() {
        Some(r) if from <= r.to => r.to = r.to.max(to),
        _ => out.push(Range { from, to, anchor }),
    };
    if last.0 - first.0 < 2 * around {
        add(first.0.saturating_sub(around), last.0 + around + 1, first);
    } else {
        add(first.0.saturating_sub(around), first.0 + around, first);
        add(last.0 + 1 - around, last.0 + around + 1, last);
    }
    out
}

/// Types des unités d'un PID vidéo, cherchés par leur code de début, à cheval sur les paquets.
struct Units {
    pid: u16,
    codec: Codec,
    zeros: u8,
    /// L'octet suivant est un type.
    next: bool,
}

impl Units {
    fn scan(&mut self, payload: &[u8]) -> (Vec<u8>, bool) {
        let mut types = Vec::new();
        for &b in payload {
            if self.next {
                self.next = false;
                types.push(match self.codec {
                    Codec::H264 => b & 0x1F,
                    Codec::Hevc => b >> 1 & 0x3F,
                    Codec::Mpeg2 => b,
                });
            }
            self.next = b == 1 && self.zeros >= 2;
            self.zeros = if b == 0 { (self.zeros + 1).min(2) } else { 0 };
        }
        let more = types.len() > MAX_UNITS;
        types.truncate(MAX_UNITS);
        (types, more)
    }
}

/// En-têtes du paquet `raw` : jamais un octet de sa charge.
fn packet(l: Line, raw: &[u8; 188], units: &mut [Units]) -> Line {
    let h = ma_ts::parse_header(raw);
    let mut l = l
        .kv("pid", pid(h.pid))
        .kv("cc", h.cc)
        .flag("pusi", h.pusi)
        .flag("transport-error", h.tei);
    if h.scrambling != 0 {
        l = l.kv("scrambling", h.scrambling);
    }
    if h.afc & 2 != 0 {
        l = l.kv("adaptation", raw[4]);
        if raw[4] > 0 {
            l = l.kv("flags", Safe::hex(raw[5].into(), 2));
        }
    }
    let Ok(p) = ma_ts::parse_packet_unsynced(raw) else {
        return l.flag("bad-adaptation", true);
    };
    if let Some(pcr) = p.adaptation.and_then(|a| a.pcr) {
        l = l.kv("pcr", pcr.base * 300 + u64::from(pcr.ext));
    }
    if h.scrambling != 0 || h.tei {
        return l;
    }
    let mut es = p.payload;
    let units = units.iter_mut().find(|u| u.pid == h.pid);
    if h.pusi {
        match ma_ts::parse_pes_header(p.payload) {
            Ok(pes) => {
                l = l
                    .kv("stream-id", Safe::hex(pes.stream_id.into(), 2))
                    .kv("pes-length", pes.packet_length)
                    .opt("pts", pes.pts)
                    .opt("dts", pes.dts);
                es = p.payload.get(pes.header_len..).unwrap_or_default();
            }
            // Une table n'a pas d'en-tête PES.
            Err(ma_ts::PesError::NoStartCode) if units.is_none() => {}
            Err(_) => {
                l = l.flag("bad-pes-header", true);
                es = &[];
            }
        }
    }
    let Some(units) = units else {
        return l;
    };
    if h.pusi {
        (units.zeros, units.next) = (0, false);
    }
    let (types, more) = units.scan(es);
    let list = types
        .into_iter()
        .map(Safe::from)
        .reduce(|a, b| Safe::join(&a, ",", &b));
    l.opt("units", list).flag("more-units", more)
}

/// Écrit les paquets de `r` ; rend le numéro qui suit le dernier.
fn describe(
    out: &mut Out<'_>,
    bytes: &Bytes,
    r: &Range,
    videos: &[(u16, Codec)],
    sink: &dyn Sink,
) -> Result<u64, ApiError> {
    let size = bytes.format.size() as u64;
    let sync = bytes.format.sync_offset() as u64;
    let from = r
        .anchor
        .1
        .saturating_sub((r.anchor.0.saturating_sub(r.from)) * size)
        .max(bytes.start);
    let to = from
        .saturating_sub(sync)
        .saturating_add((r.to - r.from + MARGIN) * size)
        .min(bytes.len);
    let (read, failed) = bytes.get(from, to.max(from), sink)?;
    let window = Window { from, bytes: read };
    let mut rows: Vec<(u64, u64, bool)> = Vec::new();
    let mut resyncs = Vec::new();
    let mut scanner = PacketScanner::new(&window, bytes.format, from, None);
    let io = |e: IoError| convert::io_error(&e);
    while let Some(e) = scanner.next_event(&mut Discard).map_err(io)? {
        match e {
            ScanEvent::Packet(p) => rows.push((p.index, p.offset, true)),
            ScanEvent::BadSync { offset, index, .. } => rows.push((index, offset, false)),
            ScanEvent::BadAdaptation { offset, index, .. } => rows.push((index, offset, true)),
            ScanEvent::Resync {
                lost,
                resumed,
                index,
            } => resyncs.push((index, resumed, lost)),
        }
    }
    // Des octets parasites avant le paquet connu décalent les numéros de ceux qui le précèdent ; s'il n'est
    // pas sur la grille, seuls ceux qui le suivent en ont un sûr, et la plage part de lui.
    let known = rows.iter().find(|x| x.1 == r.anchor.1).map(|x| x.0);
    let Some(known) = known else {
        if r.anchor.1 > from {
            out.line(
                &Line::default()
                    .kv("packets-before", r.anchor.0)
                    .kv("reason", "out-of-grid"),
            )?;
            let after = Range {
                from: r.anchor.0,
                to: r.to,
                anchor: r.anchor,
            };
            return describe(out, bytes, &after, videos, sink);
        }
        if let Some(e) = &failed {
            let l = out.error(Line::default().kv("unread-from", window.len()), e);
            out.line(&l)?;
        }
        return Ok(r.from);
    };
    let number = |index: u64| (r.anchor.0 + index).checked_sub(known);
    let mut units: Vec<Units> = videos
        .iter()
        .map(|&(pid, codec)| Units {
            pid,
            codec,
            zeros: 0,
            next: false,
        })
        .collect();
    let mut resyncs = resyncs.into_iter().peekable();
    let mut end = r.from;
    for (index, offset, synced) in rows {
        while let Some((_, resumed, lost)) = resyncs.next_if(|x| x.0 <= index) {
            out.line(
                &Line::default()
                    .kv("resync-at", resumed)
                    .kv("bytes-lost", lost),
            )?;
        }
        let Some(n) = number(index).filter(|n| (r.from..r.to).contains(n)) else {
            continue;
        };
        let at = usize::try_from(offset - window.from).unwrap_or(usize::MAX);
        let Some(raw) = window.bytes.get(at..).and_then(<[u8]>::first_chunk) else {
            continue;
        };
        let l = Line::default().kv("packet", n).kv("offset", offset);
        let l = if synced {
            packet(l, raw, &mut units)
        } else {
            l.flag("bad-sync", true)
        };
        out.line(&l)?;
        end = n + 1;
    }
    if let Some(e) = &failed {
        let l = out.error(Line::default().kv("unread-from", window.len()), e);
        out.line(&l)?;
    } else if to < bytes.len && end < r.to {
        // Des octets parasites ont pris la place des derniers.
        out.missing(r.to - end)?;
    }
    Ok(end)
}

/// Paquets, et leurs numéros pour la section de l'index : `[début, fin)`.
fn packets(
    out: &mut Out<'_>,
    job: &DiagnosticJob,
    state: &State,
    sink: &dyn Sink,
) -> Result<Vec<(u64, u64)>, ApiError> {
    let none = Line::default()
        .kv("packets", "none")
        .kv("reason", "not-a-transport-stream");
    let bytes = match (&state.media, &job.local) {
        (Some(m), _) => Bytes::of_media(m),
        (None, Some(path)) => match Bytes::of_file(path.clone(), Arc::clone(&job.resolver), sink) {
            Ok(b) => b,
            Err(ApiError::Cancelled) => return Err(ApiError::Cancelled),
            Err(e) => {
                let l = Line::default().kv("packets", "unavailable");
                let l = match e {
                    ApiError::Io { kind, .. } => l.kv("reason", Safe::of(kind)),
                    ApiError::Unsupported { reason } => l.kv("reason", Safe::of(reason)),
                    _ => l.kv("reason", "unreadable"),
                };
                out.line(&l)?;
                return Ok(Vec::new());
            }
        },
        (None, None) => {
            out.line(
                &Line::default()
                    .kv("packets", "unavailable")
                    .kv("reason", "not-a-local-file"),
            )?;
            return Ok(Vec::new());
        }
    };
    let Some(bytes) = bytes else {
        out.line(&none)?;
        return Ok(Vec::new());
    };
    let index = state.media.as_ref().and_then(|m| m.ts_index());
    let au = match (index, job.export.picture, state.chosen) {
        (Some(index), Some(p), Some(d)) => match u16::try_from(p.video) {
            Ok(video) => index.au_on(ReadLane::Analysis, video, d).map_err(db)?,
            Err(_) => None,
        },
        _ => None,
    };
    if job.export.picture.is_some() && au.is_none() {
        out.line(&Line::default().kv("chosen-picture", "not-indexed"))?;
    }
    if state.media.is_none() {
        // Sans média, quel flux est une vidéo n'est pas connu : aucun type d'unité n'est cherché.
        out.line(
            &Line::default()
                .kv("units", "unavailable")
                .kv("reason", "not-open"),
        )?;
    }
    let videos = index.map(|i| i.videos()).unwrap_or_default();
    let mut shown = Vec::new();
    for r in ranges(bytes.start, au.as_ref().map(span)) {
        let end = describe(out, &bytes, &r, &videos, sink)?;
        shown.push((r.from, end));
    }
    Ok(shown)
}

// -------------------------------------------------------------------------------- index

/// Ce que l'index dit d'une image.
struct Entry {
    frame: FrameEntry,
    offset: u64,
    packet: Option<(u64, u32)>,
    size: u32,
    pts: Option<i64>,
    pts_source: StampSource,
    dts: Option<i64>,
    dts_estimated: Option<i64>,
    integrity: Integrity,
    depends_on: Option<DependsOn>,
}

/// Première entrée de `video` qui n'est pas `before` ; celles qui le sont précèdent toutes les autres.
fn first_not(
    index: &TsIndex,
    video: u16,
    before: impl Fn(&AuInfo) -> bool,
) -> Result<u32, ApiError> {
    let published = index.with_video(video, ma_ts::VideoIndex::published);
    let (mut low, mut high) = (0, published.unwrap_or(0));
    while low < high {
        let mid = low + (high - low) / 2;
        let au = index.au_on(ReadLane::Analysis, video, mid).map_err(db)?;
        if au.is_some_and(|a| before(&a)) {
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    Ok(low)
}

fn entry(media: &dyn MediaFile, video: u32, d: u32) -> Result<Option<Entry>, ApiError> {
    if let Some(index) = media.ts_index()
        && let Ok(pid) = u16::try_from(video)
    {
        let entry = index.with_video(pid, |v| v.entry(d)).flatten();
        let au = index.au_on(ReadLane::Analysis, pid, d).map_err(db)?;
        return Ok(entry.zip(au).map(|(entry, a)| Entry {
            frame: entry,
            offset: a.start.packet_offset,
            packet: Some((a.packet_index, a.packet_span)),
            size: a.size,
            pts: (a.pts_source != StampSource::Unknown).then_some(a.pts_raw),
            pts_source: a.pts_source,
            dts: a.dts,
            dts_estimated: a.dts_estimated,
            integrity: a.integrity,
            depends_on: a.depends_on,
        }));
    }
    let info = media.frame_info(video, d).map_err(db)?;
    Ok(info.map(|i| Entry {
        frame: i.entry,
        offset: i.offset,
        packet: None,
        size: i.size,
        pts: i.pts,
        pts_source: i.pts_source,
        dts: i.dts,
        dts_estimated: i.dts_estimated,
        integrity: i.integrity,
        depends_on: i.depends_on,
    }))
}

fn rap(l: Line, r: RapKind) -> Line {
    match r {
        RapKind::None => l,
        RapKind::Idr => l.kv("access", "idr"),
        RapKind::Cra => l.kv("access", "cra"),
        RapKind::Bla => l.kv("access", "bla"),
        RapKind::Recovery {
            pres_span,
            broken_link,
            exact,
        } => l
            .kv("access", "recovery")
            .kv("recovery-span", pres_span)
            .flag("broken-link", broken_link)
            .flag("approximate", !exact),
        RapKind::Intra { closed_gop } => l.kv("access", "intra").kv("closed-gop", closed_gop),
    }
}

fn integrity(l: Line, i: Integrity) -> Line {
    let lost = match i {
        Integrity::Whole => return l.kv("integrity", "whole"),
        Integrity::Damaged => return l.kv("integrity", "damaged"),
        Integrity::StartLost(lost) => lost,
    };
    let l = l
        .kv("integrity", "start_lost")
        .kv("cause", Safe::of(lost.why))
        .opt("packets-lost-at-least", lost.packets);
    match lost.count {
        LostCount::One => l.kv("pictures", 1_u32),
        LostCount::About(n) => l.kv("pictures-about", n),
        LostCount::Unknown(doubt) => l.kv("pictures", "unknown").kv("doubt", Safe::of(doubt)),
    }
}

/// D'où se décode l'image, ou pourquoi elle ne se décode pas ; aucune image n'est lue.
fn start_for(l: Line, src: &dyn AuSource, d: u32, budget: &mut u32) -> Line {
    match ma_decode::start_for_within(src, d, budget) {
        Some(Ok(from)) => l.kv("start-for", from),
        Some(Err(why)) => l.kv("start-for", Safe::of(convert::not_decodable(why))),
        None => l.kv("start-for", "not-searched"),
    }
}

/// Entrées de l'index que touchent les paquets `shown`, celles de l'image choisie d'abord quand toutes ne
/// tiennent pas ; sans paquets, les premières et celles autour de l'image choisie.
fn entries(
    out: &mut Out<'_>,
    job: &DiagnosticJob,
    state: &State,
    shown: &[(u64, u64)],
    sink: &dyn Sink,
) -> Result<(), ApiError> {
    let Some(media) = state.media.as_deref() else {
        return out.line(
            &Line::default()
                .kv("index", "unavailable")
                .kv("reason", "not-open"),
        );
    };
    let mut wanted = BTreeSet::new();
    let mut missing = 0u64;
    let mut want = |video: u32, d: std::ops::Range<u32>| {
        let fits = u32::try_from(MAX_ENTRIES - wanted.len()).unwrap_or(0);
        let end = d.end.min(d.start.saturating_add(fits));
        missing += u64::from(d.end.saturating_sub(end));
        wanted.extend((d.start..end).map(|d| (video, d)));
    };
    let videos = media.videos();
    let chosen = job.export.picture.zip(state.chosen);
    if let Some((p, d)) = chosen {
        want(p.video, d..d + 1);
    }
    if let Some(index) = media.ts_index() {
        for &(from, to) in shown.iter().rev() {
            for v in &videos {
                stop(sink)?;
                let Ok(pid) = u16::try_from(v.id) else {
                    continue;
                };
                let first = first_not(index, pid, |a| {
                    a.packet_index + u64::from(a.packet_span) < from
                })?;
                let end = first_not(index, pid, |a| a.packet_index < to)?;
                want(v.id, first..end.max(first));
            }
        }
    } else {
        let len = |video| media.index_source(video).map_or(0, |s| s.len());
        if let Some((p, d)) = chosen {
            want(
                p.video,
                d.saturating_sub(NEAR)..len(p.video).min(d + NEAR + 1),
            );
        }
        for v in &videos {
            want(v.id, 0..len(v.id).min(2 * NEAR));
        }
    }
    let mut budget = START_BUDGET;
    for (video, d) in wanted {
        stop(sink)?;
        let Some(e) = entry(media, video, d)? else {
            continue;
        };
        let mut l = Line::default()
            .kv("entry", d)
            .kv("video", video)
            .kv("picture", e.frame.pres_idx)
            .kv("type", Safe::of(e.frame.picture))
            .kv("offset", e.offset);
        if let Some((packet, span)) = e.packet {
            l = l
                .kv("packet", packet)
                .kv("last-packet", packet + u64::from(span));
        }
        l = l
            .kv("size", e.size)
            .opt("pts", e.pts)
            .kv("pts-source", Safe::of(e.pts_source))
            .opt("dts", e.dts)
            .opt("dts-estimated", e.dts_estimated);
        l = integrity(rap(l, e.frame.rap), e.integrity)
            .kv("leading", Safe::of(e.frame.leading))
            .opt(
                "depends-on",
                match e.depends_on {
                    Some(DependsOn::Picture(idx)) => Some(idx),
                    _ => None,
                },
            );
        if e.depends_on == Some(DependsOn::AbsentSegment) {
            l = l.kv("depends-on", "absent-segment");
        }
        if let Some(src) = media.index_source(video) {
            l = start_for(l, src.as_ref(), d, &mut budget);
        }
        out.line(&l)?;
    }
    out.missing(missing)
}

// ------------------------------------------------------------------- messages et journal

fn messages(out: &mut Out<'_>, state: &State, sink: &dyn Sink) -> Result<(), ApiError> {
    let Some(media) = state.media.as_deref() else {
        return out.line(
            &Line::default()
                .kv("report", "unavailable")
                .kv("reason", "not-open"),
        );
    };
    let store = media.store();
    let filter = ma_store::MessageFilter {
        runs: RunScope::Only(report::current_runs(store)),
        ..ma_store::MessageFilter::default()
    };
    let lane = ReadLane::Analysis;
    let groups = store
        .message_groups_first_on(lane, &filter, MAX_GROUPS)
        .map_err(db)?;
    let full = groups.len() >= MAX_GROUPS as usize;
    // Un compte par message : les groupes en ont un par PID.
    let mut counts: Vec<(String, ma_core::Severity, u64, u64)> = Vec::new();
    for g in groups {
        match counts.iter_mut().find(|c| c.0 == g.id && c.1 == g.severity) {
            Some(c) => (c.2, c.3) = (c.2 + g.total, c.3 + g.stored),
            None => counts.push((g.id, g.severity, g.total, g.stored)),
        }
    }
    let mut stored = 0;
    for (id, severity, total, kept) in &counts {
        stored += kept;
        let id = out.names.id(id);
        out.line(
            &Line::default()
                .kv("count", *total)
                .kv("id", id)
                .kv("severity", Safe::of(*severity))
                .kv("stored", *kept),
        )?;
    }
    if full {
        out.line(&Line::default().kv("counts", "partial"))?;
        let c = store.message_counts_on(lane, &filter).map_err(db)?;
        stored = c.errors + c.warnings + c.infos;
    }
    stop(sink)?;
    let first = store
        .messages_on(lane, &filter, PageFrom::Start, MAX_MESSAGES)
        .map_err(db)?;
    let missing = stored.saturating_sub(first.len() as u64);
    for m in first {
        let l = Line::default()
            .kv("message", m.seq)
            .kv("severity", Safe::of(m.severity))
            .kv("family", Safe::of(m.family))
            .opt("offset", m.offset)
            .opt("packet", m.packet)
            .opt("pid", m.pid.map(pid))
            .opt("program", m.program)
            .opt("track", m.track)
            .opt("entry", m.decode_idx)
            .opt("arrival", m.arrival);
        let r = MsgRef {
            id: m.id,
            params: m
                .params
                .iter()
                .map(|(k, v)| (k.clone(), convert::param(v)))
                .collect::<Vec<(String, ParamValue)>>(),
        };
        let l = out.message(l, &r);
        out.line(&l)?;
    }
    out.missing(missing)
}

/// Journal du moteur depuis son lancement, sessions précédentes comprises.
fn journal(out: &mut Out<'_>, job: &DiagnosticJob) -> Result<(), ApiError> {
    for m in &job.journal {
        let l = Line::default()
            .kv("event", m.seq)
            .kv("severity", Safe::of(m.severity));
        let l = out.message(l, &m.message);
        out.line(&l)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------- décodage

/// Issues déjà connues autour de l'image choisie, puis les autres ; une image jamais demandée est dite
/// telle.
fn decoding(out: &mut Out<'_>, job: &DiagnosticJob, state: &State) -> Result<(), ApiError> {
    let mut near = 0..0;
    if let Some(p) = job.export.picture {
        let len = (state.media.as_ref())
            .and_then(|m| m.index_source(p.video))
            .map_or(0, |s| s.len());
        out.line(
            &Line::default()
                .kv("chosen-picture", p.pres_idx)
                .kv("video", p.video)
                .kv("indexed", state.chosen.is_some()),
        )?;
        near = p.pres_idx.saturating_sub(NEAR)..p.pres_idx.saturating_add(NEAR + 1).min(len);
        for pres in near.clone() {
            let known =
                (state.kept.outcomes.iter()).find(|o| (o.video, o.pres_idx) == (p.video, pres));
            let l = outcome(out, (p.video, pres), known.map(|o| &o.result));
            out.line(&l)?;
        }
    }
    let video = job.export.picture.map(|p| p.video);
    for o in &state.kept.outcomes {
        if Some(o.video) == video && near.contains(&o.pres_idx) {
            continue;
        }
        let l = outcome(out, (o.video, o.pres_idx), Some(&o.result));
        out.line(&l)?;
    }
    Ok(())
}

fn outcome(
    out: &mut Out<'_>,
    (video, pres): (u32, u32),
    result: Option<&Result<bool, ApiError>>,
) -> Line {
    let l = Line::default().kv("picture", pres).kv("video", video);
    match result {
        None => l.kv("result", "never-requested"),
        Some(Ok(false)) => l.kv("result", "rendered"),
        Some(Ok(true)) => l.kv("result", "corrupt"),
        Some(Err(e)) => out.error(l.kv("result", "refused"), e),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Instant;

    use ma_trace::covers;

    use super::*;

    fn bounds(picture: Option<[(u64, u64); 2]>) -> Vec<(u64, u64)> {
        ranges(0, picture).iter().map(|r| (r.from, r.to)).collect()
    }

    #[covers("DIAG.EXPORT.01")]
    #[test]
    fn a_large_picture_keeps_its_two_ends() {
        let at = |n: u64| (n, n * 188);
        assert_eq!(bounds(None), [(0, 500)]);
        assert_eq!(bounds(Some([at(10), at(20)])), [(0, 500)]);
        assert_eq!(bounds(Some([at(700), at(800)])), [(0, 1_001)]);
        assert_eq!(bounds(Some([at(701), at(800)])), [(0, 500), (501, 1_001)]);
        // 400 paquets : entière ; 401 : deux bouts.
        assert_eq!(
            bounds(Some([at(1_000), at(1_399)])),
            [(0, 500), (800, 1_600)]
        );
        assert_eq!(
            bounds(Some([at(1_000), at(1_400)])),
            [(0, 500), (800, 1_200), (1_201, 1_601)]
        );
    }

    /// Le fichier s'arrête avant sa borne, et sa dernière ligne dit combien il en manque.
    #[covers("DIAG.EXPORT.01")]
    #[test]
    fn the_file_never_exceeds_its_bound() {
        let mut to = Vec::new();
        let mut out = Out {
            to: &mut to,
            written: 0,
            dropped: 0,
            names: Names::default(),
        };
        let mut line = Line::default();
        for _ in 0..100 {
            line = line.kv("packet", u64::MAX);
        }
        for _ in 0..5_000 {
            out.line(&line).unwrap();
        }
        out.end().unwrap();
        assert!(to.len() as u64 <= DIAG_MAX_BYTES);
        let text = String::from_utf8(to).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        let (last, kept) = lines.split_last().unwrap();
        assert!(kept.iter().all(|l| *l == line.as_str()));
        let missing = 5_000 - kept.len();
        assert_eq!(
            *last,
            format!("file-truncated-at=4194304 missing-lines={missing}")
        );
    }

    /// Annulé à la 3e consultation.
    struct Later(AtomicU32);

    impl Sink for Later {
        fn cancelled(&self) -> bool {
            self.0.fetch_add(1, Ordering::Relaxed) >= 2
        }
        fn progress(&self, _: f32, _: JobStep) {}
        fn point(&self, _: ExportPoint) {}
    }

    fn bytes(read: Arc<Read>) -> Bytes {
        Bytes {
            read,
            len: 188_000,
            format: PacketFormat::Ts188,
            start: 0,
        }
    }

    /// Une lecture bloquée (serveur muet, disque en panne) ne retient pas l'annulation.
    #[covers("DIAG.EXPORT.01")]
    #[test]
    fn a_blocked_read_does_not_hold_the_cancel() {
        let (release, blocked) = mpsc::channel::<()>();
        let blocked = std::sync::Mutex::new(blocked);
        let b = bytes(Arc::new(move |_, _| {
            let _ = blocked
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(20));
            Ok(())
        }));
        let started = Instant::now();
        let r = b.get(0, 188_000, &Later(AtomicU32::new(0)));
        assert_eq!(r, Err(ApiError::Cancelled));
        assert!(started.elapsed() < Duration::from_millis(500));
        drop(release);
    }

    /// Une lecture qui échoue en route laisse décrire ce qui la précède, et l'erreur est dite.
    #[covers("DIAG.EXPORT.01")]
    #[test]
    fn a_failed_read_keeps_what_precedes_it() {
        struct Never;
        impl Sink for Never {
            fn cancelled(&self) -> bool {
                false
            }
            fn progress(&self, _: f32, _: JobStep) {}
            fn point(&self, _: ExportPoint) {}
        }
        let b = bytes(Arc::new(|at, buf: &mut [u8]| {
            if at > 0 {
                return Err(IoError::InvalidData("temoin"));
            }
            for p in buf.chunks_mut(188) {
                let n = p.len().min(4);
                p[..n].copy_from_slice(&[0x47, 0x1F, 0xFF, 0x10][..n]);
            }
            Ok(())
        }));
        let mut to = Vec::new();
        let mut out = Out {
            to: &mut to,
            written: 0,
            dropped: 0,
            names: Names::default(),
        };
        let r = &ranges(0, None)[0];
        let end = describe(&mut out, &b, r, &[], &Never).unwrap();
        // 64 Kio lus : 348 paquets entiers.
        assert_eq!(end, 348);
        let text = String::from_utf8(to).unwrap();
        assert!(
            text.contains("packet=347 offset=65236 pid=0x1FFF"),
            "{text}"
        );
        assert!(
            text.contains("unread-from=65536 error=io reason="),
            "{text}"
        );
        assert!(!text.contains("temoin"));
    }
}
