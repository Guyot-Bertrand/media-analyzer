//! Export du rapport filtré (RPT.EXPORT.01) : tâche de fond `JobKind::Export`. L'export du
//! contenu d'une vue ([`views`]) en reprend l'écriture, les formats et le parcours ; l'export de
//! diagnostic ([`diagnostic`]) a sa propre forme, où aucun nom réel ne peut entrer.
//!
//! - **Lecture** : pages de [`EXPORT_PAGE`] messages par curseur sur `seq` (`After`), sur la voie
//!   des analyses de la base (`ReadLane::Analysis`) : l'export ne tient pas la voie des requêtes
//!   de l'écran. La mémoire ne dépend pas du nombre de messages : une page, un tampon d'écriture.
//!   Chaque page lit la base telle qu'elle est : des messages écrits pendant l'export (analyse en
//!   cours) peuvent y entrer, ceux d'une analyse remplacée pendant l'export en sortent.
//! - **Annulation** : consultée après le compte, avant chaque page, toutes les
//!   [`CANCEL_EVERY_ROWS`] lignes à l'intérieur d'une page et à la fin (avant la publication) ;
//!   une tâche annulée finit `Cancelled`.
//! - **Progression** : lignes écrites / total sous le filtre relevé au début (ramenée à 1).
//! - **Écriture** : [`crate::atomic::AtomicFile`] (temporaire du dossier cible, `fsync`, `rename`) :
//!   annulé ou en échec, l'export ne laisse rien au chemin demandé (ni fichier partiel, ni
//!   fichier tronqué) ; réussi, il le remplace en entier.
//! - **Formats** : CSV machine ([`csv`]) ou texte lisible rendu par Fluent ([`text`]).

mod csv;
pub(crate) mod diagnostic;
mod names;
mod text;
pub(crate) mod timing;
pub(crate) mod views;

use std::io::Write;
use std::sync::Arc;

use ma_open::MediaFile;
use ma_store::{PageFrom, ReadLane, RunScope, StoredMessage};

use crate::api::{
    ApiError, EXPORT_PAGE, ExportFormat, JobResult, JobStep, Locale, ReportExport, ReportRow,
    RootInfo, TimingView, VideoCheck,
};
use crate::convert;
use crate::engine::Core;
use crate::hooks::{ExportHook, ExportPoint};
use crate::report::{self, Locator};
use crate::sched::JobCtx;
use crate::session::Session;

use crate::atomic::{self, AtomicFile};

/// Lignes rendues entre deux consultations de l'annulation à l'intérieur d'une page (comme
/// `views::VIEW_CHUNK` pour le contenu d'une vue).
pub(crate) const CANCEL_EVERY_ROWS: usize = 256;

/// Export à faire : média de la session, fichier analysé (en-tête du texte), demande, langue
/// du texte (résolue à la demande : réglages si absente).
pub(crate) struct ExportJob {
    pub media: Arc<dyn MediaFile>,
    /// Vidéo choisie de la session à la demande.
    pub video: Option<u32>,
    /// Contrôle de conformité de chaque vidéo à la demande.
    pub checks: Vec<VideoCheck>,
    pub file: String,
    pub export: ReportExport,
    pub locale: Locale,
    pub core: Arc<Core>,
    pub session: Arc<Session>,
}

impl ExportJob {
    /// Où en sont les contrôles de timing et de buffers de chaque vidéo ; aucune, si le format n'en a pas.
    fn timings(&self, cancelled: &dyn Fn() -> bool) -> Result<Vec<TimingView>, ApiError> {
        let media = self.media.as_ref();
        if media.timing_analysis().is_none() {
            return Ok(Vec::new());
        }
        let view = |v: &ma_open::VideoTrack| {
            crate::timing::listed(
                &self.core,
                &self.session,
                media,
                (v.id, ReadLane::Analysis, false),
                cancelled,
            )
            .map(|l| l.0)
        };
        media.videos().iter().map(view).collect()
    }
}

/// Avancement : `written` lignes sur `total` (ramené à 1 ; un rapport vide est fini).
pub(crate) fn progress(written: u64, total: u64) -> f32 {
    if total == 0 || written >= total {
        return 1.0;
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "fraction d'avancement : une précision de f64 suffit"
    )]
    let f = written as f64 / total as f64;
    #[expect(
        clippy::cast_possible_truncation,
        reason = "fraction entre 0 et 1, rendue en f32 comme JobInfo::progress"
    )]
    let f = f as f32;
    f
}

/// Lignes d'un format.
enum Format {
    Csv,
    Text(Box<text::TextExport>),
}

impl Format {
    fn row(&self, out: &mut String, r: &ReportRow) {
        match self {
            Format::Csv => csv::row(out, r),
            Format::Text(t) => t.row(out, r),
        }
    }
}

/// Ce que voit le parcours des pages de sa tâche : annulation et avancement. `JobCtx` en
/// production ; un relevé dans les tests (avancement rendu par le parcours lui-même, avant que
/// l'ordonnanceur ne porte la tâche finie à 1).
pub(crate) trait Sink {
    fn cancelled(&self) -> bool;
    fn progress(&self, fraction: f32, step: JobStep);
    /// Crochet de test (`TestHooks::export_point`) ; rien en production.
    fn point(&self, _at: ExportPoint) {}
}

/// Tâche d'export vue par son parcours : contexte de l'ordonnanceur et crochet de test.
struct JobSink<'a> {
    ctx: &'a JobCtx,
    hook: Option<&'a ExportHook>,
}

impl Sink for JobSink<'_> {
    fn cancelled(&self) -> bool {
        self.ctx.cancel.is_cancelled()
    }

    fn progress(&self, fraction: f32, step: JobStep) {
        self.ctx.progress(fraction, Some(step));
    }

    fn point(&self, at: ExportPoint) {
        if let Some(hook) = self.hook {
            hook(at);
        }
    }
}

/// Parcours commun des exports (rapport, contenu d'une vue) : avant chaque bloc, l'annulation ;
/// `block` remplit le tampon d'un bloc et rend ses lignes et s'il peut en suivre un autre (0
/// ligne : fin, rien d'écrit) ; le bloc écrit dans `out`, l'avancement `Writing` (lignes écrites
/// sur `total`) puis le crochet `PageWritten`. À la fin : l'annulation, puis `Finishing` à 1.
/// Rend le nombre de lignes écrites.
pub(crate) fn blocks(
    sink: &dyn Sink,
    total: u64,
    mut block: impl FnMut(&mut String) -> Result<(u64, bool), ApiError>,
    out: &mut dyn Write,
) -> Result<u64, ApiError> {
    let mut written = 0u64;
    let mut text = String::new();
    loop {
        if sink.cancelled() {
            return Err(ApiError::Cancelled);
        }
        text.clear();
        let (rows, more) = block(&mut text)?;
        if rows == 0 {
            break;
        }
        written += rows;
        out.write_all(text.as_bytes()).map_err(|e| atomic::io(&e))?;
        sink.progress(progress(written, total), JobStep::Writing);
        sink.point(ExportPoint::PageWritten);
        if !more {
            break;
        }
    }
    if sink.cancelled() {
        return Err(ApiError::Cancelled);
    }
    sink.progress(1.0, JobStep::Finishing);
    Ok(written)
}

/// Parcourt les pages lues par `read` (curseur sur `seq`, [`EXPORT_PAGE`] au plus), écrit leurs
/// lignes (`line`) dans `out` et rend le nombre de lignes écrites ([`blocks`] : une page par
/// bloc). L'annulation est aussi consultée toutes les [`CANCEL_EVERY_ROWS`] lignes de la page.
fn pages(
    sink: &dyn Sink,
    total: u64,
    mut read: impl FnMut(PageFrom) -> Result<Vec<StoredMessage>, ApiError>,
    mut line: impl FnMut(&mut String, StoredMessage) -> Result<(), ApiError>,
    out: &mut dyn Write,
) -> Result<u64, ApiError> {
    let mut from = PageFrom::Start;
    blocks(
        sink,
        total,
        |text| {
            let page = read(from)?;
            let Some(last) = page.last().map(|m| m.seq) else {
                return Ok((0, false));
            };
            let full = page.len() >= EXPORT_PAGE as usize;
            let rows = page.len() as u64;
            for (i, m) in page.into_iter().enumerate() {
                if i > 0 && i % CANCEL_EVERY_ROWS == 0 && sink.cancelled() {
                    return Err(ApiError::Cancelled);
                }
                line(text, m)?;
            }
            from = PageFrom::After(last);
            Ok((rows, full))
        },
        out,
    )
}

/// Travail de la tâche : écrit l'export, rend `JobResult::Unit`.
///
/// Les analyses lues sont figées au début (`RunScope::Only` des analyses courantes) : compteurs
/// de l'en-tête, total et pages portent sur les mêmes analyses, même si une analyse est relancée
/// pendant l'export (ses nouveaux messages n'y entrent pas ; ceux de l'analyse remplacée en
/// sortent quand l'écrivain les supprime).
///
/// # Errors
/// `Cancelled` (annulée après le comptage, entre deux pages ou dans une page), `Io` (dossier absent, droits,
/// destination qui est un dossier, écriture), erreurs de la base (`Io { Discarded }` si la
/// session est fermée pendant l'export).
pub(crate) fn run(
    ctx: &JobCtx,
    job: &ExportJob,
    hook: Option<&ExportHook>,
) -> Result<JobResult, ApiError> {
    let sink = JobSink { ctx, hook };
    let store = job.media.store();
    let runs = report::current_runs(store);
    let mut filter = report::message_filter(&job.export.filter);
    filter.runs = RunScope::Only(runs.clone());
    let counts = store
        .message_counts_on(ReadLane::Analysis, &filter)
        .map_err(|e| convert::store_error(&e))?;
    let total = counts.errors + counts.warnings + counts.infos;
    let counts = report::counts_view(counts, runs);
    sink.point(ExportPoint::Counted);
    if sink.cancelled() {
        return Err(ApiError::Cancelled);
    }
    sink.progress(0.0, JobStep::Writing);
    let mut file =
        AtomicFile::export(std::path::Path::new(&job.export.path), job.session.opened())?;
    let format = match job.export.format {
        ExportFormat::Csv => {
            file.writer()
                .write_all(format!("{}\n", csv::HEADER).as_bytes())
                .map_err(|e| atomic::io(&e))?;
            Format::Csv
        }
        ExportFormat::Text => {
            let ts = job.media.ts_structure().is_some();
            // En TS, le PID est dans le rapport.
            let several = !ts && job.media.videos().len() > 1;
            let t = text::TextExport::new(job.locale)
                .with_tracks(several)
                .with_checks(&job.checks, ts)
                .with_timings(&job.timings(&|| sink.cancelled())?, ts);
            // Origine de l'heure d'arrivée, dite par la racine du fichier (TS seulement).
            let arrival = match convert::root(job.media.format()) {
                RootInfo::TransportStream { arrival, .. } => Some(arrival),
                _ => None,
            };
            let header = t.header(
                &job.file,
                &text::now_utc(),
                &job.export.filter,
                &counts,
                arrival,
                job.media.ott().map(|o| o.manifest.as_ref()),
            );
            file.writer()
                .write_all(header.as_bytes())
                .map_err(|e| atomic::io(&e))?;
            Format::Text(Box::new(t))
        }
    };
    let mut locator = Locator::on(job.media.as_ref(), ReadLane::Analysis, job.video);
    pages(
        &sink,
        total,
        |from| {
            store
                .messages_on(ReadLane::Analysis, &filter, from, EXPORT_PAGE)
                .map_err(|e| convert::store_error(&e))
        },
        |out, m| {
            format.row(out, &locator.row(m)?);
            Ok(())
        },
        file.writer(),
    )?;
    file.commit()?;
    Ok(JobResult::Unit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    use ma_core::{Family, Severity};

    /// Relevé de l'avancement rendu par le parcours ; annulé après `cancel_after` pages.
    #[derive(Default)]
    struct Recorded {
        steps: RefCell<Vec<(f32, JobStep)>>,
        pages: Cell<usize>,
        cancel_after: Option<usize>,
    }

    impl Sink for Recorded {
        fn cancelled(&self) -> bool {
            self.cancel_after.is_some_and(|n| self.pages.get() >= n)
        }

        fn progress(&self, fraction: f32, step: JobStep) {
            self.steps.borrow_mut().push((fraction, step));
        }

        fn point(&self, at: ExportPoint) {
            if at == ExportPoint::PageWritten {
                self.pages.set(self.pages.get() + 1);
            }
        }
    }

    fn message(seq: u64) -> StoredMessage {
        StoredMessage {
            seq,
            run: 0,
            id: "test".to_owned(),
            severity: Severity::Info,
            family: Family::File,
            sub_family: String::new(),
            offset: None,
            pid: None,
            decode_idx: None,
            params: Vec::new(),
            packet: None,
            program: None,
            arrival: None,
            cause: None,
            arrival_source: None,
            track: None,
        }
    }

    /// Base simulée : `n` messages de `seq` pairs, pages par curseur comme `messages_on`.
    fn reader(n: u64) -> impl FnMut(PageFrom) -> Result<Vec<StoredMessage>, ApiError> {
        move |from| {
            let first = match from {
                PageFrom::Start => 0,
                PageFrom::After(seq) => seq / 2 + 1,
                other => panic!("curseur inattendu : {other:?}"),
            };
            Ok((first..n.min(first + u64::from(EXPORT_PAGE)))
                .map(|i| message(i * 2))
                .collect())
        }
    }

    /// Lignes écrites (fins de ligne).
    fn lines(out: &[u8]) -> u64 {
        out.split(|b| *b == b'\n').count() as u64 - 1
    }

    fn walk(sink: &Recorded, n: u64, total: u64) -> (Result<u64, ApiError>, Vec<u8>) {
        let mut out = Vec::new();
        let r = pages(
            sink,
            total,
            reader(n),
            |text, m| {
                text.push_str(&m.seq.to_string());
                text.push('\n');
                Ok(())
            },
            &mut out,
        );
        (r, out)
    }

    /// L'avancement que rend le parcours lui-même (avant que l'ordonnanceur ne porte la tâche
    /// finie à 1) : croissant, la dernière page à `progress(written, total) == 1`, puis
    /// `Finishing` à 1.
    #[test]
    fn pages_report_monotonic_progress_ending_at_one_before_finishing() {
        let n = u64::from(EXPORT_PAGE) * 2 + 10;
        let sink = Recorded::default();
        let (r, out) = walk(&sink, n, n);
        assert_eq!(r, Ok(n));
        assert_eq!(lines(&out), n);
        let steps = sink.steps.into_inner();
        assert_eq!(steps.len(), 4, "{steps:?}");
        let (last, finishing) = (steps[steps.len() - 2], steps[steps.len() - 1]);
        assert_eq!(last.1, JobStep::Writing);
        assert!((last.0 - progress(n, n)).abs() < f32::EPSILON, "{steps:?}");
        assert!((last.0 - 1.0).abs() < f32::EPSILON, "{steps:?}");
        assert_eq!(finishing, (1.0, JobStep::Finishing));
        assert!(steps.is_sorted_by(|a, b| a.0 <= b.0), "{steps:?}");
        assert!(steps[0].0 > 0.0 && steps[0].0 < 1.0, "{steps:?}");
    }

    /// Une page pleine exacte suivie d'une page vide ; un rapport vide.
    #[test]
    fn pages_end_on_an_empty_page() {
        let n = u64::from(EXPORT_PAGE);
        let sink = Recorded::default();
        assert_eq!(walk(&sink, n, n).0, Ok(n));
        let steps = sink.steps.into_inner();
        assert_eq!(steps, [(1.0, JobStep::Writing), (1.0, JobStep::Finishing)]);
        let sink = Recorded::default();
        assert_eq!(walk(&sink, 0, 0).0, Ok(0));
        assert_eq!(sink.steps.into_inner(), [(1.0, JobStep::Finishing)]);
    }

    /// Annulation consultée avant chaque page et à la fin.
    #[test]
    fn pages_stop_when_cancelled() {
        let n = u64::from(EXPORT_PAGE) * 3;
        let sink = Recorded {
            cancel_after: Some(1),
            ..Recorded::default()
        };
        let (r, out) = walk(&sink, n, n);
        assert_eq!(r, Err(ApiError::Cancelled));
        assert_eq!(lines(&out), u64::from(EXPORT_PAGE));
        let sink = Recorded {
            cancel_after: Some(1),
            ..Recorded::default()
        };
        assert_eq!(walk(&sink, 10, 10).0, Err(ApiError::Cancelled));
        assert!(
            sink.steps
                .into_inner()
                .iter()
                .all(|s| s.1 != JobStep::Finishing)
        );
    }

    /// Revue finale de M5 (B6) : l'annulation est aussi consultée toutes les
    /// [`CANCEL_EVERY_ROWS`] lignes à l'intérieur d'une page : une page de 4 096 lignes lentes à
    /// rendre ne retient pas l'annulation.
    #[test]
    fn cancellation_is_checked_inside_a_page() {
        // Annulée pendant la 10ᵉ ligne de la 1re page.
        struct CancelAt<'a>(&'a Cell<u64>);
        impl Sink for CancelAt<'_> {
            fn cancelled(&self) -> bool {
                self.0.get() >= 10
            }
            fn progress(&self, _: f32, _: JobStep) {}
        }
        let n = u64::from(EXPORT_PAGE);
        let rows = Cell::new(0u64);
        let mut out = Vec::new();
        let r = pages(
            &CancelAt(&rows),
            n,
            reader(n),
            |text, m| {
                rows.set(rows.get() + 1);
                text.push_str(&m.seq.to_string());
                text.push('\n');
                Ok(())
            },
            &mut out,
        );
        assert_eq!(r, Err(ApiError::Cancelled));
        assert_eq!(
            rows.get(),
            CANCEL_EVERY_ROWS as u64,
            "lignes rendues avant l'arrêt"
        );
        assert!(out.is_empty(), "page annulée écrite");
    }

    #[test]
    fn progress_is_bounded() {
        assert!((progress(0, 0) - 1.0).abs() < f32::EPSILON);
        assert!(progress(0, 10).abs() < f32::EPSILON);
        assert!((progress(5, 10) - 0.5).abs() < f32::EPSILON);
        assert!((progress(12, 10) - 1.0).abs() < f32::EPSILON);
    }
}
