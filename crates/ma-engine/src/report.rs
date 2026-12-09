//! Rapport de la session (RPT.TABLE.01) : pages, compteurs, groupes, messages d'une image et
//! image d'un message, lus sur la voie « requêtes » de la base (`ma_store`), toujours restreints
//! aux analyses courantes (`RunScope::Current`) ; reconstruction de l'index de recherche dans la
//! langue des réglages.
//!
//! - **Pages** : par curseur sur `seq` (`Start`, `End`, `After`, `Before`) ou par rang (`Row`,
//!   résolu par les marques `message_marks` sous un filtre qui ne porte que sur les analyses,
//!   D9) ; [`MAX_PAGE`] lignes au plus. `total` vient des compteurs tenus par l'écrivain (sans
//!   parcours des messages, sauf recherche plein texte).
//! - **Image d'un message** (colonne « Image », RPT.NAV.01) : avec un `decode_idx`, l'image de
//!   la vidéo du PID du message, ou de la vidéo de référence de son programme (son `program`,
//!   à défaut le programme de son PID ; toujours elle pour un message TR 101 290, dont l'image
//!   est celle de la vidéo de référence) ; sans `decode_idx`, l'image de la vidéo de référence
//!   qui contient sa position (`MediaFile::frame_at`) ; ES brut : sa piste unique. `None` pour
//!   un message global (ni image ni position situable).
//! - **Recherche** : la base est créée avec un rendu Fluent ([`Renderer`]) dans la langue des
//!   réglages ; un changement de langue lance une tâche de fond `SearchRebuild`
//!   (`Store::rebuild_search`). Cette reconstruction est faite par l'écrivain, d'un bloc : la
//!   tâche l'attend sur un fil `ma-search` et rend `Cancelled` dès son annulation (le fil finit
//!   avec la reconstruction, un par changement de langue au plus).

use std::collections::HashMap;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use ma_core::{AuSource, CauseKind, Family};
use ma_open::MediaFile;
use ma_store::{
    MessageCounts, MessageFilter, MessageGroup, PageFrom, PidSel, RunKind, RunScope, Store,
    StoredMessage,
};
use ma_ts::TsStructure;

use crate::api::{
    ApiError, CauseRef, FamilyName, FrameRef, JobResult, Locale, MAX_PAGE, MsgRef, PidFilter,
    ReportCountsView, ReportFilter, ReportFrom, ReportGroup, ReportPage, ReportRow,
};
use crate::convert;
use crate::fluent::Renderer;
use crate::sched::JobCtx;

/// Relevé de l'annulation d'une reconstruction de l'index de recherche.
const REBUILD_POLL: Duration = Duration::from_millis(20);

/// `limit` d'une page : au plus [`MAX_PAGE`].
pub(crate) fn check_limit(limit: u32) -> Result<(), ApiError> {
    if limit > MAX_PAGE {
        return Err(ApiError::InvalidRequest {
            field: "limit".to_owned(),
        });
    }
    Ok(())
}

pub(crate) fn family(f: Family) -> FamilyName {
    match f {
        Family::File => FamilyName::File,
        Family::Transport => FamilyName::Transport,
        Family::Video => FamilyName::Video,
        Family::Decode => FamilyName::Decode,
        Family::Tr101290 => FamilyName::Tr101290,
        Family::Syntax => FamilyName::Syntax,
    }
}

fn store_family(f: FamilyName) -> Family {
    match f {
        FamilyName::File => Family::File,
        FamilyName::Transport => Family::Transport,
        FamilyName::Video => Family::Video,
        FamilyName::Decode => Family::Decode,
        FamilyName::Tr101290 => Family::Tr101290,
        FamilyName::Syntax => Family::Syntax,
    }
}

fn store_severity(s: crate::api::Severity) -> ma_core::Severity {
    match s {
        crate::api::Severity::Error => ma_core::Severity::Error,
        crate::api::Severity::Warning => ma_core::Severity::Warning,
        crate::api::Severity::Info => ma_core::Severity::Info,
    }
}

/// Filtre de la base : celui du contrat, sur les analyses courantes.
pub(crate) fn message_filter(f: &ReportFilter) -> MessageFilter {
    MessageFilter {
        severities: f.severities.iter().copied().map(store_severity).collect(),
        families: f.families.iter().copied().map(store_family).collect(),
        sub_families: f.sub_families.clone(),
        pids: f
            .pids
            .iter()
            .map(|p| match *p {
                PidFilter::Pid { pid } => PidSel::Pid(pid),
                PidFilter::None => PidSel::None,
            })
            .collect(),
        ids: f.ids.clone(),
        text: f.text.clone(),
        runs: RunScope::Current,
    }
}

fn store_error(e: &ma_store::StoreError) -> ApiError {
    convert::store_error(e)
}

fn counts_view(c: MessageCounts) -> ReportCountsView {
    ReportCountsView {
        errors: c.errors,
        warnings: c.warnings,
        infos: c.infos,
        muted: c.muted,
    }
}

/// Analyses courantes : l'indexation (0) et l'analyse courante de chaque genre.
fn current_runs(store: &Store) -> Vec<u32> {
    let mut runs: Vec<u32> = std::iter::once(0)
        .chain(
            [RunKind::Tr, RunKind::Bitrate, RunKind::Syntax]
                .into_iter()
                .filter_map(|k| store.current_run(k)),
        )
        .collect();
    runs.sort_unstable();
    runs.dedup();
    runs
}

/// Page du rapport sous `filter` à partir de `from`.
pub(crate) fn page(
    media: &dyn MediaFile,
    filter: &ReportFilter,
    from: ReportFrom,
    limit: u32,
) -> Result<ReportPage, ApiError> {
    let store = media.store();
    let f = message_filter(filter);
    let runs = current_runs(store);
    let (messages, first_row) = match from {
        ReportFrom::Row { row } => (store.messages_at(&f, row, limit), Some(row)),
        ReportFrom::Start => (store.messages(&f, PageFrom::Start, limit), Some(0)),
        ReportFrom::End => (store.messages(&f, PageFrom::End, limit), None),
        ReportFrom::After { seq } => (store.messages(&f, PageFrom::After(seq), limit), None),
        ReportFrom::Before { seq } => (store.messages(&f, PageFrom::Before(seq), limit), None),
    };
    let messages = messages.map_err(|e| store_error(&e))?;
    let c = store.message_counts(&f).map_err(|e| store_error(&e))?;
    let mut locator = Locator::new(media);
    let rows = messages
        .into_iter()
        .map(|m| locator.row(m))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ReportPage {
        rows,
        total: c.errors + c.warnings + c.infos,
        first_row,
        runs,
    })
}

/// Compteurs du rapport sous `filter`.
pub(crate) fn counts(store: &Store, filter: &ReportFilter) -> Result<ReportCountsView, ApiError> {
    store
        .message_counts(&message_filter(filter))
        .map(counts_view)
        .map_err(|e| store_error(&e))
}

fn group(g: MessageGroup) -> ReportGroup {
    ReportGroup {
        id: g.id,
        pid: g.pid,
        severity: convert::severity(g.severity),
        family: family(g.family),
        stored: g.stored,
        total: g.total,
        first_seq: g.first_seq,
    }
}

/// Groupes `(id, pid)` sous `filter`, par première occurrence.
pub(crate) fn groups(store: &Store, filter: &ReportFilter) -> Result<Vec<ReportGroup>, ApiError> {
    store
        .message_groups(&message_filter(filter))
        .map(|g| g.into_iter().map(group).collect())
        .map_err(|e| store_error(&e))
}

/// Messages rattachés à l'image `decode_idx` de la piste `video` (ceux du PID de la vidéo, ou
/// sans PID pour un ES brut), `limit` au plus.
pub(crate) fn of_frame(
    media: &dyn MediaFile,
    video: u32,
    decode_idx: u32,
    limit: u32,
) -> Result<Vec<ReportRow>, ApiError> {
    if !media.videos().iter().any(|t| t.id == video) {
        return Err(ApiError::UnknownVideo { video });
    }
    let pid = if media.ts_structure().is_some() {
        Some(u16::try_from(video).map_err(|_| ApiError::UnknownVideo { video })?)
    } else {
        None
    };
    let f = message_filter(&ReportFilter::default());
    let messages = media
        .store()
        .messages_of_frame(&f, pid, decode_idx, limit)
        .map_err(|e| store_error(&e))?;
    let mut locator = Locator::new(media);
    messages.into_iter().map(|m| locator.row(m)).collect()
}

/// Image du message `seq` ; `None` pour un message global ou inconnu (analyse remplacée).
pub(crate) fn target(media: &dyn MediaFile, seq: u64) -> Result<Option<FrameRef>, ApiError> {
    let Some(m) = media.store().message(seq).map_err(|e| store_error(&e))? else {
        return Ok(None);
    };
    Locator::new(media).frame(&m)
}

/// Images des messages d'une réponse (voir la documentation du module) : structure, pistes et
/// sources relues une fois par réponse.
struct Locator<'a> {
    media: &'a dyn MediaFile,
    ts: Option<TsStructure>,
    videos: Vec<u32>,
    sources: HashMap<u32, Option<Arc<dyn AuSource>>>,
}

impl<'a> Locator<'a> {
    fn new(media: &'a dyn MediaFile) -> Self {
        Locator {
            media,
            ts: media.ts_structure().map(|(s, _)| s),
            videos: media.videos().into_iter().map(|t| t.id).collect(),
            sources: HashMap::new(),
        }
    }

    /// Programme du PID `pid` (flux, PMT ou PCR), le premier s'il y en a plusieurs.
    fn program_of(&self, pid: u16) -> Option<u16> {
        self.ts
            .as_ref()?
            .programs
            .iter()
            .find(|p| {
                p.pmt_pid == pid || p.pcr_pid == Some(pid) || p.streams.iter().any(|s| s.pid == pid)
            })
            .map(|p| p.number)
    }

    fn frame(&mut self, m: &StoredMessage) -> Result<Option<FrameRef>, ApiError> {
        let located = if self.ts.is_none() {
            // ES brut : sa piste unique.
            match self.videos.as_slice() {
                [only] => m.decode_idx.map(|d| (*only, d)),
                _ => None,
            }
        } else {
            let program = m.program.or_else(|| m.pid.and_then(|p| self.program_of(p)));
            let reference = program.and_then(|p| self.media.reference_video(p));
            match (m.decode_idx, m.offset, program, reference) {
                (Some(d), ..) => {
                    let own = m
                        .pid
                        .map(u32::from)
                        .filter(|v| m.family != Family::Tr101290 && self.videos.contains(v));
                    own.or(reference).map(|v| (v, d))
                }
                (None, Some(offset), Some(p), Some(v)) => self
                    .media
                    .frame_at(p, offset)
                    .map_err(|e| store_error(&e))?
                    .map(|d| (v, d)),
                _ => None,
            }
        };
        Ok(located.map(|(video, decode_idx)| FrameRef {
            video,
            decode_idx,
            pres_idx: self.pres_idx(video, decode_idx),
        }))
    }

    fn pres_idx(&mut self, video: u32, decode_idx: u32) -> Option<u32> {
        let media = self.media;
        self.sources
            .entry(video)
            .or_insert_with(|| media.source(video))
            .as_ref()?
            .entry(decode_idx)
            .map(|e| e.pres_idx)
    }

    fn row(&mut self, m: StoredMessage) -> Result<ReportRow, ApiError> {
        let frame = self.frame(&m)?;
        Ok(ReportRow {
            seq: m.seq,
            run: m.run,
            severity: convert::severity(m.severity),
            family: family(m.family),
            frame,
            position: m.offset,
            description: MsgRef {
                id: m.id,
                params: m
                    .params
                    .iter()
                    .map(|(k, v)| (k.clone(), convert::param(v)))
                    .collect(),
            },
            sub_family: m.sub_family,
            pid: m.pid,
            packet: m.packet,
            program: m.program,
            arrival: m.arrival,
            cause: m.cause.map(|c| match c.kind {
                CauseKind::Indicator(i) => CauseRef::Indicator {
                    indicator: i.code().to_owned(),
                    packet: c.packet,
                },
                CauseKind::TransportLoss => CauseRef::TransportLoss { packet: c.packet },
            }),
        })
    }
}

/// Travail de la tâche `SearchRebuild` : index de recherche de `store` reconstruit dans la langue
/// `locale` (voir la documentation du module).
pub(crate) fn rebuild_search(
    store: Arc<Store>,
    locale: Locale,
) -> impl FnOnce(&JobCtx) -> Result<JobResult, ApiError> + Send + 'static {
    move |ctx| {
        let (tx, rx) = mpsc::channel();
        thread::Builder::new()
            .name("ma-search".into())
            .spawn(move || {
                let _ = tx.send(store.rebuild_search(Arc::new(Renderer::new(locale))));
            })
            .map_err(|_| convert::internal())?;
        loop {
            match rx.recv_timeout(REBUILD_POLL) {
                Ok(r) => return r.map(|()| JobResult::Unit).map_err(|e| store_error(&e)),
                Err(mpsc::RecvTimeoutError::Timeout) if ctx.cancel.is_cancelled() => {
                    return Err(ApiError::Cancelled);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(convert::internal()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Severity;

    #[test]
    fn families_round_trip() {
        for f in [
            Family::File,
            Family::Transport,
            Family::Video,
            Family::Decode,
            Family::Tr101290,
            Family::Syntax,
        ] {
            assert_eq!(store_family(family(f)), f);
        }
    }

    #[test]
    fn filter_keeps_every_criterion_on_current_runs() {
        let f = message_filter(&ReportFilter {
            severities: vec![Severity::Error, Severity::Warning, Severity::Info],
            families: vec![FamilyName::Tr101290],
            sub_families: vec!["1.4".to_owned()],
            pids: vec![PidFilter::Pid { pid: 0x101 }, PidFilter::None],
            ids: vec!["ts-cc-gap".to_owned()],
            text: Some("continuité".to_owned()),
        });
        assert_eq!(
            f.severities,
            vec![
                ma_core::Severity::Error,
                ma_core::Severity::Warning,
                ma_core::Severity::Info
            ]
        );
        assert_eq!(f.families, vec![Family::Tr101290]);
        assert_eq!(f.pids, vec![PidSel::Pid(0x101), PidSel::None]);
        assert_eq!(f.runs, RunScope::Current);
        assert!(message_filter(&ReportFilter::default()).is_plain());
    }

    #[test]
    fn limit_is_bounded() {
        assert!(check_limit(MAX_PAGE).is_ok());
        assert_eq!(
            check_limit(MAX_PAGE + 1),
            Err(ApiError::InvalidRequest {
                field: "limit".to_owned()
            })
        );
    }
}
