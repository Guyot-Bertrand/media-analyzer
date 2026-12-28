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
//!   la vidéo du PID du message, ou de la vidéo par défaut de son programme (son `program`,
//!   à défaut le programme de son PID ; toujours elle pour un message TR 101 290, dont l'image
//!   est celle de la vidéo par défaut) ; sans `decode_idx`, l'image qui contient sa position : dans
//!   la vidéo du PID du message s'il en a une (hors TR 101 290), sinon dans la vidéo par défaut
//!   (`MediaFile::frame_at`) ; ES brut : sa piste unique. `None` pour un message global (ni image
//!   ni position situable). La vidéo choisie (`Engine::select_video`, RPT.VIDEO.01) remplace la
//!   vidéo par défaut dans les programmes qui la déclarent, sauf pour un message propre à une
//!   vidéo, qui ne va qu'à elle : l'image est alors celle qui contient la position du message (à
//!   défaut de position, celle de la vidéo par défaut).
//! - **Recherche** : la base est créée avec un rendu Fluent dans la langue des réglages ; un
//!   changement de langue la reconstruit (`search.rs`).
//! - **Groupes** : au plus [`MAX_GROUPS`], les premiers par première occurrence.

use std::collections::HashMap;
use std::sync::Arc;

use ma_core::{AuSource, CauseKind, Family};
use ma_open::{FrameAt, MediaFile};
use ma_store::{
    FrameScope, ManifestSel, MessageCounts, MessageFilter, MessageGroup, OccurrencePos, PageAt,
    PageFrom, PidSel, ReadLane, RunKind, RunScope, Store, StoredMessage,
};
use ma_tr101290::indicator_of;
use ma_ts::TsStructure;

use crate::api::{
    ApiError, CauseRef, FamilyName, FrameRef, MAX_GROUPS, MAX_PAGE, MsgRef, PidFilter,
    ReportCounts, ReportFilter, ReportFrom, ReportGroup, ReportGroups, ReportOfFrame, ReportPage,
    ReportRow, RequestField, TrIndicatorCode,
};
use crate::convert;

/// `limit` d'une page : au plus [`MAX_PAGE`].
pub(crate) fn check_limit(limit: u32) -> Result<(), ApiError> {
    if limit > MAX_PAGE {
        return Err(ApiError::InvalidRequest {
            field: RequestField::Limit,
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
        Family::Hls => FamilyName::Hls,
        Family::Mp4 => FamilyName::Mp4,
        Family::Dash => FamilyName::Dash,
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
        FamilyName::Hls => Family::Hls,
        FamilyName::Mp4 => Family::Mp4,
        FamilyName::Dash => Family::Dash,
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
        manifest: f.manifest.as_ref().map(|m| ManifestSel {
            playlist: crate::ott::playlist_key(m.playlist),
            line: m.line,
        }),
        runs: RunScope::Current,
    }
}

/// Compteurs `c` des analyses `runs`.
pub(crate) fn counts_view(c: MessageCounts, runs: Vec<u32>) -> ReportCounts {
    ReportCounts {
        errors: c.errors,
        warnings: c.warnings,
        infos: c.infos,
        muted: c.muted,
        runs,
    }
}

/// Analyses courantes : l'indexation (0), l'analyse courante de chaque genre, et celles des pistes.
pub(crate) fn current_runs(store: &Store) -> Vec<u32> {
    let mut runs: Vec<u32> = std::iter::once(0)
        .chain(
            [
                RunKind::Tr,
                RunKind::Bitrate,
                RunKind::Syntax,
                RunKind::Manifest,
            ]
            .into_iter()
            .filter_map(|k| store.current_run(k)),
        )
        .chain(store.current_track_runs())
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
    chosen: Option<u32>,
) -> Result<ReportPage, ApiError> {
    let store = media.store();
    let f = message_filter(filter);
    let runs = current_runs(store);
    let (at, first_row) = match from {
        ReportFrom::Row { row } => (PageAt::Row(row), Some(row)),
        ReportFrom::Start => (PageAt::Cursor(PageFrom::Start), Some(0)),
        ReportFrom::End => (PageAt::Cursor(PageFrom::End), None),
        ReportFrom::After { seq } => (PageAt::Cursor(PageFrom::After(seq)), None),
        ReportFrom::Before { seq } => (PageAt::Cursor(PageFrom::Before(seq)), None),
    };
    // Lignes et total d'une même lecture : ils s'accordent.
    let (messages, c) = store
        .page_with_counts(&f, at, limit)
        .map_err(|e| convert::store_error(&e))?;
    let mut locator = Locator::new(media, chosen);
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
pub(crate) fn counts(store: &Store, filter: &ReportFilter) -> Result<ReportCounts, ApiError> {
    let runs = current_runs(store);
    store
        .message_counts(&message_filter(filter))
        .map(|c| counts_view(c, runs))
        .map_err(|e| convert::store_error(&e))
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

/// Groupes `(id, pid)` sous `filter`, par première occurrence, les [`MAX_GROUPS`] premiers
/// (plafond appliqué par la requête, qui en lit un de plus pour savoir s'il y en a d'autres).
pub(crate) fn groups(store: &Store, filter: &ReportFilter) -> Result<ReportGroups, ApiError> {
    let runs = current_runs(store);
    let mut groups = store
        .message_groups_first(&message_filter(filter), MAX_GROUPS + 1)
        .map_err(|e| convert::store_error(&e))?;
    let truncated = groups.len() > MAX_GROUPS as usize;
    groups.truncate(MAX_GROUPS as usize);
    Ok(ReportGroups {
        groups: groups.into_iter().map(group).collect(),
        truncated,
        runs,
    })
}

/// Messages dont l'image (colonne « Image », [`Locator::frame`], celle de `report_target`) est
/// l'image `decode_idx` de la piste `video`, `limit` au plus (un de plus est lu pour savoir s'il
/// y en a d'autres) : ceux rattachés à l'image sur le PID de la vidéo (sans PID pour un ES
/// brut) ; dans un TS, aussi ceux rattachés à l'image dans un programme dont `video` est la
/// vidéo par défaut (TR 101 290, PID d'une piste non vidéo, sans PID), et ceux qui n'ont que
/// leur position, quand elle tombe dans l'image (`MediaFile::frame_span_on`, même règle que
/// `MediaFile::locate_frame_on`). `video` est tenue pour la vidéo choisie, qu'elle le soit ou non
/// dans la session.
pub(crate) fn of_frame(
    media: &dyn MediaFile,
    video: u32,
    decode_idx: u32,
    limit: u32,
) -> Result<ReportOfFrame, ApiError> {
    let videos = media.videos();
    if !videos.iter().any(|t| t.id == video) {
        return Err(ApiError::UnknownVideo { video });
    }
    let mut scope = FrameScope {
        decode_idx,
        ..FrameScope::default()
    };
    if let Some((ts, _)) = media.ts_structure() {
        scope.pid = Some(u16::try_from(video).map_err(|_| ApiError::UnknownVideo { video })?);
        scope.span = media
            .frame_span_on(ReadLane::Query, video, decode_idx)
            .map_err(|e| convert::store_error(&e))?;
        let locator = Locator::new(media, Some(video));
        for p in &ts.programs {
            if media.reference_video(p.number) == Some(video) {
                scope.programs.push(p.number);
            } else if locator.chosen_in(p.number).is_some() {
                scope.placed.push(p.number);
            }
        }
        let mut pids: Vec<u16> = ts
            .programs
            .iter()
            .flat_map(|p| {
                [p.pmt_pid]
                    .into_iter()
                    .chain(p.pcr_pid)
                    .chain(p.streams.iter().map(|s| s.pid))
            })
            .collect();
        pids.sort_unstable();
        pids.dedup();
        for pid in pids {
            match locator.program_of(pid) {
                Some(p) if scope.programs.contains(&p) => scope.program_pids.push(pid),
                Some(p) if scope.placed.contains(&p) => scope.placed_pids.push(pid),
                _ => {}
            }
        }
        scope.video_pids = videos
            .iter()
            .filter_map(|t| u16::try_from(t.id).ok())
            .collect();
    }
    let f = message_filter(&ReportFilter::default());
    let mut messages = media
        .store()
        .messages_in_frame(&f, &scope, limit.saturating_add(1))
        .map_err(|e| convert::store_error(&e))?;
    let more = messages.len() > limit as usize;
    messages.truncate(limit as usize);
    let mut locator = Locator::new(media, Some(video));
    let rows = messages
        .into_iter()
        .map(|m| locator.row(m))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ReportOfFrame {
        video,
        decode_idx,
        rows,
        more,
    })
}

/// Image du message `seq` ; `None` pour un message global ou inconnu (analyse remplacée).
pub(crate) fn target(
    media: &dyn MediaFile,
    seq: u64,
    chosen: Option<u32>,
) -> Result<Option<FrameRef>, ApiError> {
    let Some(m) = media
        .store()
        .message(seq)
        .map_err(|e| convert::store_error(&e))?
    else {
        return Ok(None);
    };
    Locator::new(media, chosen).frame(&m)
}

/// Images des messages d'une réponse (voir la documentation du module) : structure, pistes et
/// sources relues une fois par réponse. Sert aussi aux occurrences TR 101 290 du tableau de bord
/// ([`Locator::occurrence`]).
pub(crate) struct Locator<'a> {
    media: &'a dyn MediaFile,
    /// Voie de la base des images situées par leur position (`MediaFile::frame_at_on`).
    lane: ReadLane,
    ts: Option<TsStructure>,
    videos: Vec<u32>,
    /// Vidéo choisie de la session.
    chosen: Option<u32>,
    sources: HashMap<u32, Option<Arc<dyn AuSource>>>,
    /// DASH : suite ouverte, qui place les messages dans la table des segments.
    dash: crate::ott_dash::LazyReps,
}

impl<'a> Locator<'a> {
    /// Locateur des réponses aux requêtes de l'écran (voie [`ReadLane::Query`]).
    pub(crate) fn new(media: &'a dyn MediaFile, chosen: Option<u32>) -> Self {
        Self::on(media, ReadLane::Query, chosen)
    }

    /// Locateur qui lit la base sur la voie `lane` (export du rapport :
    /// [`ReadLane::Analysis`]).
    pub(crate) fn on(media: &'a dyn MediaFile, lane: ReadLane, chosen: Option<u32>) -> Self {
        Locator {
            media,
            lane,
            ts: media.ts_structure().map(|(s, _)| s),
            videos: media.videos().into_iter().map(|t| t.id).collect(),
            chosen,
            sources: HashMap::new(),
            dash: crate::ott_dash::LazyReps::default(),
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

    /// Vidéo choisie, si le programme `program` la déclare et qu'elle n'y est pas celle par défaut.
    fn chosen_in(&self, program: u16) -> Option<u32> {
        let v = self.chosen.filter(|v| self.videos.contains(v))?;
        let p = self
            .ts
            .as_ref()?
            .programs
            .iter()
            .find(|p| p.number == program)?;
        let here = p
            .streams
            .iter()
            .any(|s| s.analysed && u32::from(s.pid) == v);
        (here && self.media.reference_video(program) != Some(v)).then_some(v)
    }

    /// Image de la vidéo `video` d'un TS qui contient la position `offset`.
    fn placed(&self, video: u32, offset: u64) -> Result<Option<(u32, u32)>, ApiError> {
        let at = self
            .media
            .locate_in_video_on(self.lane, video, offset)
            .map_err(|e| convert::store_error(&e))?;
        Ok(match at {
            FrameAt::Frame(d) => Some((video, d)),
            FrameAt::None | FrameAt::Pending => None,
        })
    }

    fn frame(&mut self, m: &StoredMessage) -> Result<Option<FrameRef>, ApiError> {
        let located = if self.ts.is_none() {
            // MP4 : la piste du message (sinon, son paramètre `track`) si c'est une vidéo ; ES brut
            // et MP4 à une vidéo : sa piste unique.
            let named = || {
                m.params.iter().find_map(|(k, v)| match v {
                    ma_core::Param::UInt(n) if k == "track" => u32::try_from(*n).ok(),
                    _ => None,
                })
            };
            let track = m
                .track
                .or_else(|| (m.family == Family::Mp4).then(named).flatten())
                .filter(|t| self.videos.contains(t));
            match (track, self.videos.as_slice()) {
                (Some(t), _) => m.decode_idx.map(|d| (t, d)),
                (None, [only]) => m.decode_idx.map(|d| (*only, d)),
                _ => None,
            }
        } else {
            let program = m.program.or_else(|| m.pid.and_then(|p| self.program_of(p)));
            let reference = program.and_then(|p| self.media.reference_video(p));
            let own = m
                .pid
                .map(u32::from)
                .filter(|v| m.family != Family::Tr101290 && self.videos.contains(v));
            // Un message propre à une vidéo ne va qu'à elle, choisie ou non.
            let chosen = program
                .and_then(|p| self.chosen_in(p))
                .filter(|_| own.is_none());
            match (m.decode_idx, m.offset, program, reference) {
                (Some(d), ..) if own.is_some() => own.map(|v| (v, d)),
                (None, Some(offset), ..) if let Some(v) = own => self.placed(v, offset)?,
                (_, Some(offset), ..) if let Some(v) = chosen => self.placed(v, offset)?,
                (Some(d), ..) => reference.map(|v| (v, d)),
                (None, Some(offset), Some(p), Some(v)) => self
                    .media
                    .frame_at_on(self.lane, p, offset)
                    .map_err(|e| convert::store_error(&e))?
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

    /// Image d'une occurrence TR 101 290, cherchée par l'analyse dans le programme
    /// `OccurrencePos::program` : celle de la vidéo par défaut de ce programme, ou de la vidéo choisie
    /// s'il la déclare. Le programme n'est pas redéduit ici : celui du PID dans la structure finale,
    /// ou le premier de sa PAT, peut ne pas être celui de l'analyse à l'instant de l'occurrence (PAT
    /// ou PMT changée en cours de fichier).
    pub(crate) fn occurrence(&mut self, o: &OccurrencePos) -> Result<Option<FrameRef>, ApiError> {
        let (Some(program), Some(decode_idx)) = (o.program, o.decode_idx) else {
            return Ok(None);
        };
        let located = match self.chosen_in(program) {
            Some(v) => self.placed(v, o.offset)?,
            None => self.media.reference_video(program).map(|v| (v, decode_idx)),
        };
        Ok(located.map(|(video, decode_idx)| FrameRef {
            video,
            decode_idx,
            pres_idx: self.pres_idx(video, decode_idx),
        }))
    }

    /// Image de la piste `video` qui contient la position `offset` (point de la série des
    /// débits) : par le programme dont `video` est la vidéo par défaut
    /// (`MediaFile::locate_frame_on` ; index complet, la dernière image contient tout ce qui la
    /// suit, règle que suivent aussi les messages situés par leur position). `(None, false)` si
    /// la piste n'est la vidéo par défaut d'aucun programme, si la position précède sa
    /// première image ou si l'indexation s'est arrêtée avant de l'atteindre ; `(None, true)`
    /// tant que ce n'est pas décidable (indexation en cours).
    pub(crate) fn at(
        &mut self,
        video: u32,
        offset: u64,
    ) -> Result<(Option<FrameRef>, bool), ApiError> {
        let media = self.media;
        let Some(program) = self.ts.as_ref().and_then(|ts| {
            ts.programs
                .iter()
                .map(|p| p.number)
                .find(|&p| media.reference_video(p) == Some(video))
        }) else {
            return Ok((None, false));
        };
        match media
            .locate_frame_on(self.lane, program, offset)
            .map_err(|e| convert::store_error(&e))?
        {
            FrameAt::Frame(decode_idx) => Ok((
                Some(FrameRef {
                    video,
                    decode_idx,
                    pres_idx: self.pres_idx(video, decode_idx),
                }),
                false,
            )),
            FrameAt::None => Ok((None, false)),
            FrameAt::Pending => Ok((None, true)),
        }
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

    pub(crate) fn row(&mut self, m: StoredMessage) -> Result<ReportRow, ApiError> {
        let frame = self.frame(&m)?;
        let segment = crate::ott::message_segment(self.media, &self.dash, &m.params, m.offset);
        let indicator = (m.family == Family::Tr101290)
            .then(|| indicator_of(&m.id))
            .flatten()
            .map(TrIndicatorCode::of);
        let hint = (ma_timing::messages::RULES.iter().copied())
            .chain(ma_buffer::messages::all_rules())
            .find(|r| r.def.id == m.id)
            .map(|r| r.hint.to_owned());
        Ok(ReportRow {
            hint,
            seq: m.seq,
            run: m.run,
            severity: convert::severity(m.severity),
            family: family(m.family),
            frame,
            offset: m.offset,
            description: MsgRef {
                id: m.id,
                params: m
                    .params
                    .iter()
                    .map(|(k, v)| (k.clone(), convert::param(v)))
                    .collect(),
            },
            indicator,
            tr_priority: indicator.map(TrIndicatorCode::priority),
            sub_family: m.sub_family,
            pid: m.pid,
            packet: m.packet,
            program: m.program,
            arrival: m.arrival,
            cause: m.cause.map(|c| match c.kind {
                CauseKind::Indicator(i) => CauseRef::Indicator {
                    indicator: TrIndicatorCode::of(i),
                    packet: c.packet,
                },
                CauseKind::TransportLoss => CauseRef::TransportLoss { packet: c.packet },
            }),
            arrival_source: m.arrival_source.map(convert::arrival_source),
            segment,
            manifest: crate::ott::message_manifest_pos(&m.params),
            box_pos: crate::ott::message_box_pos(self.media, &m.params, m.offset, segment),
        })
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
            Family::Hls,
            Family::Mp4,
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
            manifest: Some(crate::api::ManifestPos {
                playlist: crate::api::ManifestRef::Rendition { rendition: 3 },
                line: 12,
                path: None,
            }),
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
        assert_eq!(
            f.manifest,
            Some(ManifestSel {
                playlist: "rendition:3".to_owned(),
                line: 12
            })
        );
        assert!(message_filter(&ReportFilter::default()).is_plain());
    }

    #[test]
    fn limit_is_bounded() {
        assert!(check_limit(MAX_PAGE).is_ok());
        assert_eq!(
            check_limit(MAX_PAGE + 1),
            Err(ApiError::InvalidRequest {
                field: RequestField::Limit
            })
        );
    }
}
