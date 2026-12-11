//! Export du rapport filtré (RPT.EXPORT.01) : tâche de fond `JobKind::Export`.
//!
//! - **Lecture** : pages de [`EXPORT_PAGE`] messages par curseur sur `seq` (`After`), sur la voie
//!   des analyses de la base (`ReadLane::Analysis`) : l'export ne tient pas la voie des requêtes
//!   de l'écran. La mémoire ne dépend pas du nombre de messages : une page, un tampon d'écriture.
//!   Chaque page lit la base telle qu'elle est : des messages écrits pendant l'export (analyse en
//!   cours) peuvent y entrer, ceux d'une analyse remplacée pendant l'export en sortent.
//! - **Annulation** : consultée avant chaque page ; une tâche annulée finit `Cancelled`.
//! - **Progression** : lignes écrites / total sous le filtre relevé au début (ramenée à 1).
//! - **Écriture** : [`atomic::AtomicFile`] (temporaire du dossier cible, `fsync`, `rename`) :
//!   annulé ou en échec, l'export ne laisse rien au chemin demandé (ni fichier partiel, ni
//!   fichier tronqué) ; réussi, il le remplace en entier.
//! - **Formats** : CSV machine ([`csv`]) ou texte lisible rendu par Fluent ([`text`]).

mod atomic;
mod csv;
mod text;

use std::io::Write as _;
use std::sync::Arc;

use ma_open::MediaFile;
use ma_store::{PageFrom, ReadLane};

use crate::api::{
    ApiError, EXPORT_PAGE, ExportFormat, JobResult, JobStep, Locale, ReportExport, ReportRow,
};
use crate::convert;
use crate::fluent::Renderer;
use crate::report::{self, Locator};
use crate::sched::JobCtx;

use atomic::AtomicFile;

/// Export à faire : média de la session, fichier analysé (en-tête du texte), demande, langue
/// du texte (résolue à la demande : réglages si absente).
pub(crate) struct ExportJob {
    pub media: Arc<dyn MediaFile>,
    pub file: String,
    pub export: ReportExport,
    pub locale: Locale,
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
    Text(text::TextExport),
}

impl Format {
    fn row(&self, out: &mut String, r: &ReportRow) {
        match self {
            Format::Csv => csv::row(out, r),
            Format::Text(t) => t.row(out, r),
        }
    }
}

/// Travail de la tâche : écrit l'export, rend `JobResult::Unit`.
///
/// # Errors
/// `Cancelled` (annulée entre deux pages), `Io` (dossier absent, droits, écriture), erreurs de
/// la base (`Io { Discarded }` si la session est fermée pendant l'export).
pub(crate) fn run(ctx: &JobCtx, job: &ExportJob) -> Result<JobResult, ApiError> {
    let store = job.media.store();
    let filter = report::message_filter(&job.export.filter);
    let runs = report::current_runs(store);
    let counts = store
        .message_counts_on(ReadLane::Analysis, &filter)
        .map_err(|e| convert::store_error(&e))?;
    let total = counts.errors + counts.warnings + counts.infos;
    let counts = report::counts_view(counts, runs);
    ctx.progress(0.0, Some(JobStep::Writing));
    let mut file = AtomicFile::create(std::path::Path::new(&job.export.path))?;
    let format = match job.export.format {
        ExportFormat::Csv => {
            file.writer()
                .write_all(format!("{}\n", csv::HEADER).as_bytes())
                .map_err(|e| atomic::io(&e))?;
            Format::Csv
        }
        ExportFormat::Text => {
            let t = text::TextExport::new(Renderer::new(job.locale));
            let header = t.header(&job.file, &text::now_utc(), &job.export.filter, &counts);
            file.writer()
                .write_all(header.as_bytes())
                .map_err(|e| atomic::io(&e))?;
            Format::Text(t)
        }
    };
    let mut locator = Locator::new(job.media.as_ref());
    let mut from = PageFrom::Start;
    let mut written = 0u64;
    let mut out = String::new();
    loop {
        if ctx.cancel.is_cancelled() {
            return Err(ApiError::Cancelled);
        }
        let page = store
            .messages_on(ReadLane::Analysis, &filter, from, EXPORT_PAGE)
            .map_err(|e| convert::store_error(&e))?;
        let Some(last) = page.last().map(|m| m.seq) else {
            break;
        };
        let full = page.len() == EXPORT_PAGE as usize;
        out.clear();
        for m in page {
            format.row(&mut out, &locator.row(m)?);
            written += 1;
        }
        file.writer()
            .write_all(out.as_bytes())
            .map_err(|e| atomic::io(&e))?;
        ctx.progress(progress(written, total), Some(JobStep::Writing));
        if !full {
            break;
        }
        from = PageFrom::After(last);
    }
    if ctx.cancel.is_cancelled() {
        return Err(ApiError::Cancelled);
    }
    ctx.progress(1.0, Some(JobStep::Finishing));
    file.commit()?;
    Ok(JobResult::Unit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_is_bounded() {
        assert!((progress(0, 0) - 1.0).abs() < f32::EPSILON);
        assert!(progress(0, 10).abs() < f32::EPSILON);
        assert!((progress(5, 10) - 0.5).abs() < f32::EPSILON);
        assert!((progress(12, 10) - 1.0).abs() < f32::EPSILON);
    }
}
