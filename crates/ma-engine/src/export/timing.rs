//! Export de l'onglet Timing d'une vidéo (EXP.TIMING.01, `ExportedView::Timing`), et ce qu'un texte dit des
//! contrôles de timing et de buffers qui n'ont pas été faits, ou pas en entier.
//!
//! - **CSV** : une ligne par image de la fenêtre. Les horodatages et la dérive viennent de l'index, reparcouru ;
//!   les buffers sont simulés à nouveau depuis un point de reprise de leur passe, dans un autre fil. Les deux
//!   avancent ensemble, par paquets d'images : la mémoire ne dépend pas de la durée.
//! - **Texte** : les défauts de la vidéo entière, chacun avec son message et sa piste de solution.
//! - Une passe absente, ou qui calcule encore, laisse ses colonnes vides, jamais à 0. Arrêtée, elle les remplit
//!   jusqu'où elle est allée.

use std::fmt::Write as _;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::time::Duration;

use ma_core::{AuReadError, AuSource, AxisTime, TICKS_PER_SECOND};
use ma_open::{CheckError, MediaFile, PictureRow, Removal};
use ma_store::{CurveId, EpisodeRow, ReadLane};

use super::text::{ABSENT, iso_clock, now_utc, off, one_line, video_name};
use super::views::VIEW_CHUNK;
use super::{JobSink, Sink, blocks, progress};
use crate::api::{
    ApiError, CurveInfo, ExportFormat, ExportedView, JobResult, JobStep, Locale, MsgRef,
    NotReadyReason, ParamValue, PassState, PictureKind, RootInfo, TimingReason, TimingView,
};
use crate::atomic::{self, AtomicFile};
use crate::engine::Core;
use crate::fluent::Renderer;
use crate::hooks::{ExportHook, ExportPoint};
use crate::messages as msg;
use crate::sched::JobCtx;
use crate::session::Session;
use crate::{convert, timing};

/// Colonnes de toute vidéo ; les buffers suivent.
const COLUMNS: &str =
    "decode_index,picture_type,arrival_ms,dts_ms,pts_ms,margin_ms,cadence_gap_ms,av_gap_ms";
/// Paquets de retraits en attente du parcours de l'index.
const AHEAD: usize = 4;
/// Entre deux consultations de l'annulation en attendant la simulation.
const POLL: Duration = Duration::from_millis(20);

/// Export à faire.
pub(crate) struct TimingJob {
    pub core: Arc<Core>,
    pub session: Arc<Session>,
    pub media: Arc<dyn MediaFile>,
    pub file: String,
    pub path: String,
    pub format: ExportFormat,
    pub locale: Locale,
    pub what: What,
}

/// Contenu de [`ExportedView::Timing`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct What {
    pub video: u32,
    pub audio: Option<u32>,
    pub from: i64,
    pub to: i64,
}

impl What {
    pub(crate) fn of(view: &ExportedView) -> Option<What> {
        let ExportedView::Timing {
            video,
            audio,
            from,
            to,
        } = *view
        else {
            return None;
        };
        Some(What {
            video,
            audio,
            from: from.unwrap_or(0).max(0),
            to: to.unwrap_or(i64::MAX),
        })
    }
}

/// Travail de la tâche.
///
/// # Errors
/// `Cancelled` ; `NotReady { NotCommitted | IndexIncomplete }` ; `Io` (fichier réécrit depuis son ouverture,
/// lecture, écriture) ; erreurs de la base.
pub(crate) fn run(
    ctx: &JobCtx,
    job: &TimingJob,
    hook: Option<&ExportHook>,
) -> Result<JobResult, ApiError> {
    let sink = JobSink { ctx, hook };
    if sink.cancelled() {
        return Err(ApiError::Cancelled);
    }
    match job.format {
        ExportFormat::Csv => write_csv(&sink, job)?,
        ExportFormat::Text => write_text(&sink, job)?,
    }
    Ok(JobResult::Unit)
}

// ------------------------------------------------------------------ CSV

/// `ticks` (27 MHz) en millisecondes, 6 décimales, arrondi au plus proche.
fn millis(ticks: i64) -> String {
    let nanos = i128::from(ticks).unsigned_abs() * 1_000;
    let nanos = (nanos + 13) / 27;
    let sign = if ticks < 0 && nanos > 0 { "-" } else { "" };
    format!("{sign}{}.{:06}", nanos / 1_000_000, nanos % 1_000_000)
}

/// Nom de la colonne d'un buffer, unité comprise ; une estimation le dit. `sizes_estimated` : voir
/// [`ma_open::BuffersAnalysis::sizes_estimated`].
fn buffer_name(id: CurveId, sizes_estimated: bool) -> String {
    match id {
        CurveId::Tb => "tb_bits".to_owned(),
        CurveId::Mb => "mb_bits".to_owned(),
        CurveId::Eb => "eb_bits".to_owned(),
        CurveId::Cpb { vcl, index } => {
            let hrd = if vcl { "vcl" } else { "nal" };
            let estimated = if sizes_estimated && !vcl {
                "_estimated"
            } else {
                ""
            };
            format!("cpb_{hrd}_{index}_bits{estimated}")
        }
        CurveId::Vbv => "vbv_bits".to_owned(),
        CurveId::Dpb => "dpb_pictures".to_owned(),
        CurveId::CpbEstimated => "cpb_bits_estimated".to_owned(),
        CurveId::Margin | CurveId::Cadence | CurveId::Av => String::new(),
    }
}

/// Remplissage dans l'unité de sa colonne : une courbe compte des octets, ou des images.
fn level(id: CurveId, v: u64) -> u64 {
    if id == CurveId::Dpb {
        v
    } else {
        v.saturating_mul(8)
    }
}

fn kind_name(k: ma_core::PictureType) -> &'static str {
    match convert::picture(k) {
        PictureKind::I => "I",
        PictureKind::P => "P",
        PictureKind::B => "B",
        PictureKind::Unknown => "UNKNOWN",
    }
}

fn csv_row(out: &mut String, r: &PictureRow, curves: &[CurveId], levels: Option<&[Option<u64>]>) {
    let _ = write!(out, "{},{}", r.decode_idx, kind_name(r.kind));
    for v in [r.arrival, r.dts, r.pts, r.margin, r.cadence, r.av] {
        out.push(',');
        if let Some(v) = v {
            out.push_str(&millis(v));
        }
    }
    for (i, id) in curves.iter().enumerate() {
        out.push(',');
        let v = levels.and_then(|l| l.get(i).copied().flatten());
        if let Some(v) = v {
            let _ = write!(out, "{}", level(*id, v));
        }
    }
    out.push('\n');
}

/// Retraits reçus de la simulation, relus au rythme des images de l'index.
struct Levels<'a> {
    rx: Option<Receiver<Vec<Removal>>>,
    list: std::iter::Peekable<std::vec::IntoIter<Removal>>,
    cancelled: &'a dyn Fn() -> bool,
}

impl Levels<'_> {
    /// Retrait qui suit, s'il en reste.
    fn next(&mut self) -> Result<Option<&Removal>, ApiError> {
        while self.list.peek().is_none() {
            let Some(rx) = &self.rx else {
                return Ok(None);
            };
            match rx.recv_timeout(POLL) {
                Ok(list) => self.list = list.into_iter().peekable(),
                Err(RecvTimeoutError::Disconnected) => self.rx = None,
                Err(RecvTimeoutError::Timeout) if (self.cancelled)() => {
                    return Err(ApiError::Cancelled);
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
        Ok(self.list.peek())
    }

    /// Remplissages au retrait de l'image `idx` ; `None` : la simulation ne la connaît pas.
    fn of(&mut self, idx: u32) -> Result<Option<Vec<Option<u64>>>, ApiError> {
        while let Some(r) = self.next()? {
            if r.mark.decode_idx > idx {
                break;
            }
            let found = r.mark.decode_idx == idx;
            let r = self.list.next();
            if found {
                return Ok(r.map(|r| r.levels));
            }
        }
        Ok(None)
    }
}

/// Lève l'arrêt en sortant de portée, même par une panique.
struct Raise<'a>(&'a AtomicBool);

impl Drop for Raise<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

fn write_csv(sink: &dyn Sink, job: &TimingJob) -> Result<(), ApiError> {
    let (what, media) = (job.what, job.media.as_ref());
    let cancelled = || {
        sink.point(ExportPoint::Reading);
        sink.cancelled()
    };
    let of = (what.video, what.audio);
    let source = timing::to_redo(&job.core, &job.session, media, of, &cancelled)?;
    let again = &source.buffers;
    let to = if again.done {
        what.to
    } else {
        // Rien au-delà de la partie faite.
        what.to.min(again.end)
    };
    let passes = media
        .buffers_analysis()
        .zip(again.run)
        .filter(|_| what.from < to);
    sink.point(ExportPoint::Counted);
    sink.progress(0.0, JobStep::Writing);
    let mut file = AtomicFile::export(Path::new(&job.path), job.session.opened())?;
    let estimated = media
        .buffers_analysis()
        .is_some_and(|b| b.sizes_estimated());
    let names = again.curves.iter().map(|&id| buffer_name(id, estimated));
    let header = [COLUMNS.to_owned()].into_iter().chain(names);
    let header = header.collect::<Vec<_>>().join(",");
    file.writer()
        .write_all(format!("{header}\n").as_bytes())
        .map_err(|e| atomic::io(&e))?;
    let stop = AtomicBool::new(false);
    std::thread::scope(|s| {
        // Libère la simulation même sur une erreur ou une panique : son destinataire part avec `levels`.
        let raise = Raise(&stop);
        let (tx, rx) = sync_channel(AHEAD);
        let simulation = passes.map(|(ba, run)| {
            let (stop, curves) = (&stop, &again.curves);
            // Une seconde de plus de chaque côté : les deux parcours se rejoignent par le rang des images.
            let window = (
                AxisTime(what.from.saturating_sub(TICKS_PER_SECOND)),
                AxisTime(to),
            );
            s.spawn(move || {
                let stopped = || stop.load(Ordering::SeqCst);
                ba.removals(run, what.video, curves, window, &stopped, tx)
            })
        });
        let mut levels = Levels {
            rx: simulation.is_some().then_some(rx),
            list: Vec::new().into_iter().peekable(),
            cancelled: &cancelled,
        };
        rows(sink, job, &source, &mut levels, file.writer(), &cancelled)?;
        drop(levels);
        drop(raise);
        match simulation.map(std::thread::ScopedJoinHandle::join) {
            // Une passe en échec ou arrêtée a des trous : ils restent vides. Finie, elle doit se refaire.
            None | Some(Ok(Ok(()) | Err(AuReadError::Cancelled))) => Ok(()),
            Some(Ok(Err(e))) if again.done => Err(convert::au_read_error(&e)),
            Some(Ok(Err(e @ (AuReadError::Modified | AuReadError::Truncated { .. })))) => {
                Err(convert::au_read_error(&e))
            }
            Some(Ok(Err(_))) => Ok(()),
            Some(Err(_)) => Err(convert::internal()),
        }
    })?;
    if sink.cancelled() {
        return Err(ApiError::Cancelled);
    }
    sink.progress(1.0, JobStep::Finishing);
    file.commit()
}

/// Écriture par blocs : l'annulation et l'avancement à chacun.
struct Blocks<'a> {
    sink: &'a dyn Sink,
    out: &'a mut dyn Write,
    text: String,
    /// Images de la vidéo.
    count: u32,
}

impl Blocks<'_> {
    fn check(&self) -> Result<(), ApiError> {
        if self.sink.cancelled() {
            Err(ApiError::Cancelled)
        } else {
            Ok(())
        }
    }

    /// Écrit le bloc ; `at` : images parcourues.
    fn write(&mut self, at: u32) -> Result<(), ApiError> {
        self.out
            .write_all(self.text.as_bytes())
            .map_err(|e| atomic::io(&e))?;
        self.text.clear();
        let done = progress(at.into(), self.count.into()).min(0.99);
        self.sink.progress(done, JobStep::Writing);
        self.sink.point(ExportPoint::PageWritten);
        self.check()
    }
}

/// Écrit les images de la fenêtre.
fn rows(
    sink: &dyn Sink,
    job: &TimingJob,
    source: &timing::Redo,
    levels: &mut Levels<'_>,
    out: &mut dyn Write,
    cancelled: &dyn Fn() -> bool,
) -> Result<(), ApiError> {
    let (what, media) = (job.what, job.media.as_ref());
    let curves = &source.buffers.curves;
    let index = media.index_source(what.video);
    let mut out = Blocks {
        sink,
        out,
        text: String::new(),
        count: index.as_ref().map_or(0, |s| s.len()),
    };
    out.check()?;
    if matches!(convert::root(media.format()), RootInfo::RawEs { .. }) {
        return match index {
            Some(index) => raw_rows(&mut out, what, index.as_ref(), curves, levels),
            None => Ok(()),
        };
    }
    let mut each = |list: &[PictureRow]| -> Result<bool, ApiError> {
        for part in list.chunks(VIEW_CHUNK) {
            let mut more = true;
            for r in part {
                more = r.t < what.to;
                if !more {
                    break;
                }
                if r.t >= what.from {
                    let levels = levels.of(r.decode_idx)?;
                    csv_row(&mut out.text, r, curves, levels.as_deref());
                }
            }
            out.write(part.last().map_or(0, |r| r.decode_idx + 1))?;
            if !more {
                return Ok(false);
            }
        }
        Ok(true)
    };
    let mut failed = None;
    let done = timing::timing_of(media)?.rows(
        what.video,
        source.audio,
        source.threshold_ms,
        cancelled,
        &mut |list| {
            each(&list).unwrap_or_else(|e| {
                failed = Some(e);
                false
            })
        },
    );
    if let Some(e) = failed {
        return Err(e);
    }
    done.map_err(|e| match e {
        _ if sink.cancelled() => ApiError::Cancelled,
        CheckError::Unindexed => {
            let d = job.session.lock();
            ApiError::NotReady {
                reason: if d.index_cancelled || d.index_failed {
                    NotReadyReason::IndexIncomplete
                } else {
                    NotReadyReason::NotCommitted
                },
            }
        }
        e => convert::check_error(&e),
    })
}

/// Images d'un flux élémentaire, sans horodatage : seule la passe des buffers leur donne un instant. Celles
/// qu'elle n'a pas atteintes ne sont écrites que si toute la vidéo est demandée, ou si elle n'a pas eu lieu.
fn raw_rows(
    out: &mut Blocks<'_>,
    what: What,
    index: &dyn AuSource,
    curves: &[CurveId],
    levels: &mut Levels<'_>,
) -> Result<(), ApiError> {
    let row = |idx: u32| {
        index.entry(idx).map(|e| PictureRow {
            decode_idx: idx,
            kind: e.picture,
            t: 0,
            arrival: None,
            dts: None,
            pts: None,
            margin: None,
            cadence: None,
            av: None,
        })
    };
    let (simulated, mut next) = (levels.rx.is_some(), 0);
    while levels.next()?.is_some() {
        let Some(r) = levels.list.next() else { break };
        next = r.mark.decode_idx + 1;
        if let Some(row) =
            row(r.mark.decode_idx).filter(|_| (what.from..what.to).contains(&r.mark.t))
        {
            csv_row(&mut out.text, &row, curves, Some(&r.levels));
        }
        if (next as usize).is_multiple_of(VIEW_CHUNK) {
            out.write(next)?;
        }
    }
    if !simulated || what.to == i64::MAX {
        for idx in next..out.count {
            if let Some(row) = row(idx) {
                csv_row(&mut out.text, &row, curves, None);
            }
            if (idx as usize + 1).is_multiple_of(VIEW_CHUNK) {
                out.write(idx + 1)?;
            }
        }
    }
    out.write(out.count)
}

// ------------------------------------------------------------------ texte

/// Nom au contrat d'un code sans valeur (`snake_case`) : la clé de son texte.
pub(crate) fn code(v: &impl std::fmt::Debug) -> String {
    let mut out = String::new();
    for c in format!("{v:?}").chars() {
        if c.is_ascii_uppercase() && !out.is_empty() {
            out.push('_');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

/// Ce qu'un texte dit des contrôles d'une vidéo.
pub(crate) struct Said<'a> {
    renderer: &'a Renderer,
    /// « (PID 0x0100) » ou « (piste 2) », avec l'espace d'avant ; vide : une seule vidéo.
    video: String,
}

impl<'a> Said<'a> {
    /// `several` : la vidéo se nomme ; `ts` : par son PID, sinon par sa piste.
    pub(crate) fn new(renderer: &'a Renderer, video: u32, several: bool, ts: bool) -> Said<'a> {
        let video = if several {
            video_name(renderer, video, ts)
        } else {
            String::new()
        };
        Said { renderer, video }
    }

    fn with(&self, def: ma_core::MsgDef, params: Vec<(&str, ParamValue)>) -> String {
        self.renderer.render(&MsgRef::with(def, params))
    }

    fn line(&self, def: ma_core::MsgDef, mut params: Vec<(&str, ParamValue)>) -> String {
        params.push(("video", ParamValue::Text(self.video.clone())));
        one_line(&self.with(def, params))
    }

    fn why(&self, why: TimingReason) -> String {
        let reason = ParamValue::Text(code(&why));
        self.with(msg::EXPORT_TIMING_WHY, vec![("reason", reason)])
    }

    /// Nom d'une règle, sans son verdict.
    fn rule(&self, id: &str) -> String {
        let rule = ParamValue::Text(id.to_owned());
        self.with(msg::EXPORT_TIMING_RULE, vec![("rule", rule)])
    }

    /// Une ligne par contrôle qui n'est pas fini, par règle coupée, par mesure absente et par raison de ne pas
    /// juger. `all` : aussi les images au bord d'une capture et les règles sans objet, qui ne changent rien au
    /// verdict, et les mesures absentes.
    pub(crate) fn lines(&self, view: &TimingView, all: bool) -> Vec<String> {
        let text = |s: &str| ParamValue::Text(s.to_owned());
        let mut out = Vec::new();
        if view.stale {
            out.push(self.line(msg::EXPORT_TIMING_STALE, Vec::new()));
        }
        for (pass, state, wait) in [
            ("timing", view.timing, view.timing_wait),
            ("buffers", view.buffers, view.buffers_wait),
        ] {
            let (state, percent) = match state {
                PassState::Done => continue,
                PassState::Off => (off(wait), 0),
                PassState::Waiting => ("waiting", 0),
                PassState::Running { percent } => ("running", percent),
                PassState::Cancelled { percent } => ("cancelled", percent),
                PassState::Failed { percent } => ("failed", percent),
            };
            let params = vec![
                ("pass", text(pass)),
                ("state", text(state)),
                ("percent", ParamValue::UInt(percent.into())),
            ];
            out.push(self.line(msg::EXPORT_TIMING_PASS, params));
        }
        let rules = [
            ("timing", !view.rules.timing),
            ("buffer", !view.rules.buffer),
            (
                "threshold",
                view.rules.timing && view.rules.threshold_ms == 0,
            ),
            ("changed", view.buffers_rules.is_some()),
        ];
        for (part, _) in rules.into_iter().filter(|r| r.1) {
            out.push(self.line(msg::EXPORT_TIMING_RULES, vec![("part", text(part))]));
        }
        if all {
            out.extend(self.missing(&view.curves));
        }
        out.extend(self.unjudged(view, all));
        out
    }

    /// Mesures absentes, réunies par raison.
    fn missing(&self, curves: &[CurveInfo]) -> Vec<String> {
        let mut by: Vec<(TimingReason, Vec<String>)> = Vec::new();
        for c in curves.iter().filter(|c| !c.available) {
            let Some(why) = c.reason else { continue };
            let name = self.with(
                msg::EXPORT_TIMING_CURVE,
                vec![("curve", ParamValue::Text(code(&c.id)))],
            );
            match by.iter_mut().find(|b| b.0 == why) {
                Some(b) => b.1.push(name),
                None => by.push((why, vec![name])),
            }
        }
        let line = |(why, names): (TimingReason, Vec<String>)| {
            let curves = ParamValue::Text(names.join(", "));
            let why = ParamValue::Text(self.why(why));
            self.line(
                msg::EXPORT_TIMING_MISSING,
                vec![("curves", curves), ("why", why)],
            )
        };
        by.into_iter().map(line).collect()
    }

    /// Règles restées sans jugement, ou jugées en partie, réunies par raison.
    fn unjudged(&self, view: &TimingView, all: bool) -> Vec<String> {
        struct Group<'v> {
            partial: bool,
            why: TimingReason,
            rules: Vec<&'v str>,
            count: u64,
        }
        let mut by: Vec<Group<'_>> = Vec::new();
        let gaps = view.unjudged.iter();
        for u in gaps.filter(|u| all || !timing::harmless(u)) {
            match by
                .iter_mut()
                .find(|g| (g.partial, g.why) == (u.partial, u.why))
            {
                Some(g) => {
                    if !g.rules.contains(&&*u.rule) {
                        g.rules.push(&u.rule);
                    }
                    // Plusieurs règles laissent les mêmes images : le plus grand nombre, pas la somme.
                    g.count = g.count.max(u.count);
                }
                None => by.push(Group {
                    partial: u.partial,
                    why: u.why,
                    rules: vec![&u.rule],
                    count: u.count,
                }),
            }
        }
        by.sort_by_key(|g| g.partial);
        let line = |g: Group<'_>| {
            let part = if g.partial { "some" } else { "none" };
            let names: Vec<_> = g.rules.iter().map(|r| self.rule(r)).collect();
            self.line(
                msg::EXPORT_TIMING_UNJUDGED,
                vec![
                    ("part", ParamValue::Text(part.to_owned())),
                    ("rules", ParamValue::Text(names.join(", "))),
                    ("count", ParamValue::UInt(g.count)),
                    ("why", ParamValue::Text(self.why(g.why))),
                ],
            )
        };
        by.into_iter().map(line).collect()
    }
}

fn write_text(sink: &dyn Sink, job: &TimingJob) -> Result<(), ApiError> {
    let (media, video) = (job.media.as_ref(), job.what.video);
    let cancelled = || {
        sink.point(ExportPoint::Reading);
        sink.cancelled()
    };
    let (view, episodes) = timing::listed(
        &job.core,
        &job.session,
        media,
        (video, ReadLane::Analysis, true),
        &cancelled,
    )?;
    sink.point(ExportPoint::Counted);
    if sink.cancelled() {
        return Err(ApiError::Cancelled);
    }
    sink.progress(0.0, JobStep::Writing);
    let renderer = Renderer::new(job.locale);
    let ts = media.ts_structure().is_some();
    let said = Said::new(&renderer, video, media.videos().len() > 1, ts);
    let text = |s: String| ParamValue::Text(s);
    let mut head = vec![
        said.line(
            msg::EXPORT_VIEW_TITLE_TIMING,
            vec![("file", text(job.file.clone()))],
        ),
        one_line(&said.with(msg::EXPORT_REPORT_DATE, vec![("date", text(now_utc()))])),
    ];
    // Un nombre de défauts n'a de sens que si l'analyse a cherché.
    if view.timing == PassState::Done {
        let count = ("count", ParamValue::UInt(view.episodes_total));
        head.push(said.with(msg::EXPORT_TIMING_COUNT, vec![count]));
    }
    head.extend(said.lines(&view, true));
    let titles = [
        msg::EXPORT_COL_START,
        msg::EXPORT_COL_DURATION,
        msg::EXPORT_COL_TYPE,
        msg::EXPORT_COL_DECODE_INDEX,
        msg::EXPORT_COL_PICTURES,
        msg::EXPORT_COL_DESCRIPTION,
        msg::EXPORT_COL_HINT,
    ];
    let titles = titles.map(|d| renderer.render(&MsgRef::plain(d)));
    let mut file = AtomicFile::export(Path::new(&job.path), job.session.opened())?;
    let header = format!("{}\n\n{}\n", head.join("\n"), titles.join("\t"));
    file.writer()
        .write_all(header.as_bytes())
        .map_err(|e| atomic::io(&e))?;
    let mut left = episodes.chunks(VIEW_CHUNK);
    blocks(
        sink,
        episodes.len() as u64,
        |out| {
            let Some(part) = left.next() else {
                return Ok((0, false));
            };
            for e in part {
                defect(out, media, &said, e)?;
            }
            Ok((part.len() as u64, true))
        },
        file.writer(),
    )?;
    file.commit()
}

/// Ligne d'un défaut.
fn defect(
    out: &mut String,
    media: &dyn MediaFile,
    said: &Said<'_>,
    e: &EpisodeRow,
) -> Result<(), ApiError> {
    let found = match e.message {
        Some(seq) => media
            .store()
            .message_on(ReadLane::Analysis, seq)
            .map_err(timing::db)?,
        None => None,
    };
    let description = match found {
        Some(m) => ma_store::TextRenderer::render(said.renderer, &m),
        // Compté, mais au-delà des messages que le rapport garde.
        None => said.with(
            msg::EXPORT_TIMING_MUTED,
            vec![("rule", ParamValue::Text(said.rule(&e.rule)))],
        ),
    };
    let hint = said.renderer.render(&MsgRef {
        id: format!("{}-hint", e.rule),
        params: Vec::new(),
    });
    let severity = super::text::severity_def(convert::severity(e.severity));
    let length = e.end.0.saturating_sub(e.start.0);
    let point = said.with(msg::EXPORT_VIEW_DECIMAL_SEPARATOR, Vec::new());
    let _ = writeln!(
        out,
        "{}\t{}\t{}\t{}\t{}\t{}\t{}",
        iso_clock(e.start.0),
        if length > 0 {
            thousandths(length).replace('.', &point)
        } else {
            ABSENT.to_owned()
        },
        said.with(severity, Vec::new()),
        e.first_idx,
        e.count,
        one_line(&description),
        one_line(&hint),
    );
    Ok(())
}

/// Durée en secondes, 3 décimales, tronquée.
fn thousandths(ticks: i64) -> String {
    let ms = ticks.max(0) / (TICKS_PER_SECOND / 1_000);
    format!("{}.{:03}", ms / 1_000, ms % 1_000)
}

#[cfg(test)]
mod tests {
    use ma_trace::covers;

    use super::*;
    use crate::api::CurveName;

    /// Au plus près, et jamais « -0 ».
    #[test]
    fn milliseconds_have_six_places() {
        assert_eq!(millis(0), "0.000000");
        assert_eq!(millis(27_000), "1.000000");
        assert_eq!(millis(1), "0.000037");
        assert_eq!(millis(-1), "-0.000037");
        assert_eq!(millis(-313), "-0.011593");
        assert_eq!(millis(300), "0.011111");
        assert_eq!(millis(i64::MIN).len(), "-341606371735362.066".len() + 3);
    }

    /// Chaque code du contrat a un texte à lui, dans les deux langues.
    #[test]
    fn every_reason_is_said() {
        for lang in [Locale::Fr, Locale::En] {
            let renderer = Renderer::new(lang);
            let said = Said::new(&renderer, 1, false, false);
            let other = said.why(TimingReason::Other);
            for why in timing::REASONS {
                assert_eq!(code(&why), serde_json::to_value(why).unwrap());
                assert_ne!(said.why(why), other, "{why:?}");
            }
            for c in [
                CurveName::Margin,
                CurveName::Cadence,
                CurveName::Av,
                CurveName::Tb,
                CurveName::Mb,
                CurveName::Eb,
                CurveName::Cpb,
                CurveName::Dpb,
                CurveName::Vbv,
            ] {
                let curve = |c: String| {
                    said.with(
                        msg::EXPORT_TIMING_CURVE,
                        vec![("curve", ParamValue::Text(c))],
                    )
                };
                assert_ne!(curve(code(&c)), curve("other".to_owned()), "{c:?}");
            }
        }
    }

    /// Une règle a un nom lisible dans les deux langues, jamais son identifiant.
    #[test]
    #[covers("EXP.TIMING.01")]
    fn every_rule_has_a_readable_name() {
        // Avis sur le contrôle lui-même : ils ne jugent rien, donc ne laissent rien sans jugement.
        let notes = ["buf-unjudged", "buf-no-hrd", "buf-hrd-no-sei"];
        let all = ma_timing::messages::RULES.iter().copied();
        let all = all.chain(ma_buffer::messages::all_rules());
        let lists: Vec<_> = all.filter(|r| !notes.contains(&r.def.id)).collect();
        assert!(lists.len() > 25, "{}", lists.len());
        for locale in [Locale::Fr, Locale::En] {
            let renderer = Renderer::new(locale);
            let said = Said::new(&renderer, 256, false, true);
            let mut seen = std::collections::BTreeSet::new();
            for r in &lists {
                let name = said.rule(r.def.id);
                assert!(!name.contains(r.def.id), "{name}");
                assert!(seen.insert(name.clone()), "{name}");
            }
            assert!(said.rule("buf-new").contains("buf-new"));
        }
    }

    /// Avec plusieurs vidéos, chaque ligne nomme la sienne.
    #[test]
    #[covers("EXP.TIMING.01")]
    fn every_line_names_its_video() {
        let renderer = Renderer::new(Locale::Fr);
        let said = Said::new(&renderer, 256, true, true);
        for part in ["timing", "buffer", "threshold", "changed"] {
            let part = ParamValue::Text(part.to_owned());
            let line = said.line(msg::EXPORT_TIMING_RULES, vec![("part", part)]);
            assert!(line.contains("PID"), "{line}");
        }
    }
}
