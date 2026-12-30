//! Session du moteur (spec §3.1) : le fichier courant, son identifiant, son état et ses objets.
//!
//! Une session est créée à chaque `Engine::open` (`Opening`) et suivie par un fil `ma-session`
//! (voir `engine.rs`) qui la fait passer à `NeedsFormat`, `Ready` ou `Failed`. La fermeture la
//! passe à `Closed` et lui retire son média. Chaque transition est émise en `Event::Session` sous
//! le verrou de la session : l'ordre des événements est celui des états, et une session fermée
//! ne change plus. Le suivi de l'indexation (`engine.rs`) émet `Event::IndexProgress` avec les
//! images publiées de chaque piste ([`video_frames`]).
//!
//! Verrous : moteur, puis session, puis ordonnanceur, puis canal (et journal, puis canal).

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use ma_open::ott::OttMedia;
use ma_open::{MediaFile, SyntaxAccess};

use crate::api::{
    AnalysisKind, AnalysisWait, ApiError, Event, FileInfo, FormatChoice, IndexInfo, JobId, MsgRef,
    Session as ApiSession, SessionId, SessionState, VideoFrames, VideoInfo,
};
use crate::convert;

/// Réseau d'une session (NET.TLS.02) : clients dont les connexions non vérifiées sont relevées
/// par `Core::tls_check`, une fois par hôte.
#[derive(Default)]
pub(crate) struct NetCtx {
    pub clients: Vec<Arc<ma_net::HttpClient>>,
    pub tls_seen: std::collections::BTreeSet<String>,
    /// Connexions non vérifiées (hôte, raison) du téléchargement dont la session ouvre le fichier.
    pub inherited: Vec<(String, String)>,
}

impl NetCtx {
    /// Ajoute `client` (une seule fois).
    pub(crate) fn register(&mut self, client: &Arc<ma_net::HttpClient>) {
        if !self.clients.iter().any(|c| Arc::ptr_eq(c, client)) {
            self.clients.push(Arc::clone(client));
        }
    }
}
use crate::atomic::{FileId, Opened, file_id};
use crate::buffers;
use crate::events::EventHub;
use crate::frames::Ends;
use crate::image::Frames;
use crate::search::Search;
use crate::syntax::AuCache;
use crate::timing::Launched;
use crate::transport::{self, Reflected};
use ma_tr101290::TrConfig;

/// Ce qu'une session fermée laisse à fermer.
pub(crate) struct Retired {
    /// Média ouvert (aucun si la session n'était pas `Ready`).
    pub media: Option<Arc<dyn MediaFile>>,
    /// Images de la session (fil `ma-frames`), si une image a été demandée.
    pub frames: Option<Arc<Frames>>,
}

/// Issues d'image gardées au plus.
const DECODE_OUTCOMES: usize = 256;
/// Replis gardés au plus (un par service d'images).
const DECODE_FALLBACKS: usize = 32;

/// Issue d'une image demandée au décodeur.
#[derive(Debug, Clone)]
pub(crate) struct DecodeOutcome {
    pub video: u32,
    pub pres_idx: u32,
    /// `Ok(true)` : rendue, abîmée.
    pub result: Result<bool, ApiError>,
}

/// Repli logiciel du décodeur.
#[derive(Debug, Clone)]
pub(crate) struct Fallback {
    pub video: u32,
    pub pres_idx: Option<u32>,
    pub reason: MsgRef,
}

/// Ce que la session retient du décodage pour l'export de diagnostic, qui n'en lance aucun. À part de
/// [`Frames`], qui peut mourir et être relancé.
#[derive(Default)]
pub(crate) struct DecodeLog(Mutex<DecodeKept>);

#[derive(Debug, Clone, Default)]
pub(crate) struct DecodeKept {
    /// Dernière issue de chaque image, la plus récente en dernier.
    pub outcomes: VecDeque<DecodeOutcome>,
    pub fallbacks: VecDeque<Fallback>,
}

impl DecodeLog {
    fn lock(&self) -> MutexGuard<'_, DecodeKept> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Retient l'issue d'une image ; une demande abandonnée n'en est pas une.
    pub fn outcome(&self, video: u32, pres_idx: u32, result: Result<bool, ApiError>) {
        if matches!(result, Err(ApiError::Cancelled)) {
            return;
        }
        let mut kept = self.lock();
        kept.outcomes
            .retain(|o| (o.video, o.pres_idx) != (video, pres_idx));
        if kept.outcomes.len() == DECODE_OUTCOMES {
            kept.outcomes.pop_front();
        }
        kept.outcomes.push_back(DecodeOutcome {
            video,
            pres_idx,
            result,
        });
    }

    pub fn fallback(&self, f: Fallback) {
        let mut kept = self.lock();
        if kept.fallbacks.len() == DECODE_FALLBACKS {
            kept.fallbacks.pop_front();
        }
        kept.fallbacks.push_back(f);
    }

    pub fn kept(&self) -> DecodeKept {
        self.lock().clone()
    }
}

/// Ce qui change dans une session.
pub(crate) struct Data {
    pub state: SessionState,
    pub error: Option<ApiError>,
    pub suggested: Option<FormatChoice>,
    /// Média ouvert, de `Ready` à la fermeture.
    pub media: Option<Arc<dyn MediaFile>>,
    /// Piste montrée.
    pub video: Option<u32>,
    pub index_job: Option<JobId>,
    /// Indexation arrêtée par l'annulation de sa tâche.
    pub index_cancelled: bool,
    /// Indexation arrêtée sur une erreur (sans index complet).
    pub index_failed: bool,
    /// Index complet : les analyses demandées avant ont été admises (`launch.rs`).
    pub index_done: bool,
    /// Décision de lancement des analyses de transport (option C, `launch.rs`) : `Ok` lancées, `Err`
    /// laissées à la demande, et pourquoi ; `None` tant qu'elle n'est pas prise.
    pub auto: Option<Result<(), AnalysisWait>>,
    /// Celle du contrôle vidéo, prise à la fin de l'indexation.
    pub syntax_auto: Option<Result<(), AnalysisWait>>,
    /// Dernière analyse lancée de chaque genre (`Tr101290`, `Bitrate`, `Syntax`), que les réponses
    /// reflètent (`transport.rs`).
    pub analyses: [Option<Reflected>; 4],
    /// Dernière analyse de timing demandée pour chaque vidéo (`timing.rs`).
    pub timings: BTreeMap<u32, Launched>,
    /// Décision de lancement du timing, prise à la fin de l'indexation.
    pub timing_auto: Option<Result<(), AnalysisWait>>,
    /// Dernière passe des buffers demandée pour chaque vidéo (`buffers.rs`).
    pub buffers: BTreeMap<u32, buffers::Launched>,
    /// Vidéo dont l'onglet Timing s'est ouvert pendant l'indexation.
    pub buffers_opened: Option<u32>,
    /// Index de recherche du rapport : langue voulue, langue en base, reconstruction en cours
    /// (`search.rs`).
    pub search: Search,
    /// Réglages de la dernière analyse TR soumise (`launch.rs`).
    pub tr_config: Option<TrConfig>,
    /// Bouts décodables de chaque piste naviguée (`frames.rs`), un par piste : passer d'une
    /// piste à l'autre ne refait pas les marches de la précédente.
    nav_ends: Vec<Ends>,
    /// Images décodées et vignettes (`image.rs`), créées à la première demande.
    pub frames: Option<Arc<Frames>>,
    /// Accès à la syntaxe de chaque piste déjà demandée (`syntax.rs`), un par piste.
    pub syntax: Vec<(u32, Arc<SyntaxAccess>)>,
    /// Manifeste OTT de la session (M8a, `ott.rs`), dès qu'il est lu.
    pub ott: Option<crate::ott::OttCtx>,
    /// Clients réseau de la session (le sien, celui du contrôle de fond du manifeste) et hôtes
    /// déjà signalés non vérifiés, indépendants du manifeste (une URL simple en a aussi).
    pub net: NetCtx,
}

pub(crate) struct Session {
    pub id: SessionId,
    pub path: PathBuf,
    /// Fichier que `path` désignait à l'ouverture.
    id_on_disk: OnceLock<FileId>,
    /// Jeton d'annulation de la session (M8a) : levé à sa fermeture ; arrête ses lectures
    /// réseau (manifeste, segments, reconstitution) en moins de 500 ms (NET.CANCEL.01).
    pub cancel: Arc<AtomicBool>,
    /// Fermée par un changement de variante (M8a) : le contrôle de fond du manifeste continue.
    keep_control: AtomicBool,
    /// AU gardées pour `Engine::syntax_bytes` (`syntax.rs`), vidées à la fermeture ; à part du
    /// verrou de la session (remplies par les tâches de `syntax_frame`).
    pub aus: Arc<AuCache>,
    /// Dernières issues du décodeur, remplies par `ma-frames`.
    pub decode_log: Arc<DecodeLog>,
    /// Relevé des compteurs du rapport (`Tracker::report_counts`) : lecture en base puis
    /// émission sous le verrou de la session, en une section. Vient avant le verrou de la
    /// session dans l'ordre des verrous.
    report_read: Mutex<()>,
    data: Mutex<Data>,
}

impl Session {
    pub fn new(id: SessionId, path: &Path) -> Session {
        Session {
            id,
            path: path.to_owned(),
            id_on_disk: OnceLock::new(),
            cancel: Arc::new(AtomicBool::new(false)),
            keep_control: AtomicBool::new(false),
            aus: Arc::new(AuCache::default()),
            decode_log: Arc::default(),
            report_read: Mutex::new(()),
            data: Mutex::new(Data {
                state: SessionState::Opening,
                error: None,
                suggested: None,
                media: None,
                video: None,
                index_job: None,
                index_cancelled: false,
                index_failed: false,
                index_done: false,
                auto: None,
                syntax_auto: None,
                analyses: [None; 4],
                timings: BTreeMap::new(),
                timing_auto: None,
                buffers: BTreeMap::new(),
                buffers_opened: None,
                search: Search::default(),
                tr_config: None,
                nav_ends: Vec::new(),
                frames: None,
                syntax: Vec::new(),
                ott: None,
                net: NetCtx::default(),
            }),
        }
    }

    /// Relève le fichier que désigne le chemin de la session.
    pub fn identify(&self) {
        if let Some(id) = file_id(&self.path) {
            let _ = self.id_on_disk.set(id);
        }
    }

    /// La session rouvre le contenu de `other` : c'est le fichier relevé alors, même renommé depuis.
    pub fn same_file_as(&self, other: &Session) {
        if let Some(id) = other.id_on_disk.get() {
            let _ = self.id_on_disk.set(*id);
        }
    }

    /// Contenu ouvert, tel qu'un export doit le laisser. Prend le verrou de la session.
    pub fn opened(&self) -> Opened {
        let d = self.lock();
        let of_media = d.media.as_ref().and_then(|m| m.ott().cloned());
        let ott = of_media.or_else(|| {
            let state = &d.ott.as_ref()?.state;
            Some(OttMedia {
                manifest: Arc::clone(&state.manifest),
                variant: None,
                table: None,
            })
        });
        // Celle d'un manifeste est dans `ott`.
        let of_bmff = d
            .media
            .as_ref()
            .and_then(|m| m.bmff()?.segment_table().cloned());
        Opened {
            path: self.path.clone(),
            id: self.id_on_disk.get().copied(),
            table: of_bmff.filter(|_| ott.is_none()),
            ott,
        }
    }

    /// La fermeture qui vient est un changement de variante : le contrôle continue.
    pub fn keep_control(&self) {
        self.keep_control.store(true, Ordering::SeqCst);
    }

    /// Fermée (ou à fermer) par un changement de variante.
    pub fn keeps_control(&self) -> bool {
        self.keep_control.load(Ordering::SeqCst)
    }

    /// Section du relevé des compteurs du rapport (voir `report_read`).
    pub fn report_read(&self) -> MutexGuard<'_, ()> {
        self.report_read
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// La copie locale n'a qu'une partie de ce que la session analyse. Prend le verrou de la session.
    pub fn lacks(&self) -> bool {
        let ott = self.lock().ott.clone();
        ott.is_some_and(|c| c.lacks())
    }

    pub fn lock(&self) -> MutexGuard<'_, Data> {
        // Aucune section ne laisse d'invariant rompu : un verrou empoisonné se relit.
        self.data.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn is_closed(&self) -> bool {
        self.lock().state == SessionState::Closed
    }

    pub fn media(&self) -> Option<Arc<dyn MediaFile>> {
        self.lock().media.clone()
    }

    /// Passe à `state` (avec `error`) et l'émet, sauf si la session est déjà fermée ; rend
    /// `false` dans ce cas.
    pub fn set_state(
        &self,
        d: &mut Data,
        hub: &EventHub,
        state: SessionState,
        error: Option<ApiError>,
    ) -> bool {
        if d.state == SessionState::Closed {
            return false;
        }
        d.state = state;
        d.error.clone_from(&error);
        hub.emit(Event::Session {
            session: Some(self.id),
            state,
            error,
        });
        true
    }

    /// Fermeture : `Closed` émis ; rend ce qu'il reste à fermer. `None` si la session était déjà
    /// fermée.
    pub fn close(&self, hub: &EventHub) -> Option<Retired> {
        // Avant tout verrou : une ouverture réseau en cours rend la main au plus tôt.
        self.cancel.store(true, Ordering::SeqCst);
        let mut d = self.lock();
        // Avant `Closed` : `ma-frames` n'émet plus rien pour la session.
        if let Some(f) = &d.frames {
            f.close_events();
        }
        if !self.set_state(&mut d, hub, SessionState::Closed, None) {
            return None;
        }
        d.suggested = None;
        // Ses lectures passent par le média, fermé ensuite : rien à attendre en le lâchant.
        d.syntax.clear();
        self.aus.close();
        Some(Retired {
            media: d.media.take(),
            frames: d.frames.take(),
        })
    }

    /// Description de la session. Les champs sont copiés sous le verrou de la session ; le média
    /// (`ma-open`) est interrogé après, hors du verrou.
    pub fn info(&self) -> ApiSession {
        let (state, error, suggested, media, kept) = {
            let d = self.lock();
            (
                d.state,
                d.error.clone(),
                d.suggested,
                d.media.clone(),
                Kept {
                    index_cancelled: d.index_cancelled,
                    video: d.video,
                },
            )
        };
        let file = media.map(|m| self.file_info(kept, m.as_ref()));
        ApiSession {
            session: Some(self.id),
            state,
            file,
            error,
            suggested,
        }
    }

    fn file_info(&self, kept: Kept, media: &dyn MediaFile) -> FileInfo {
        let p = media.progress();
        let videos = media
            .videos()
            .into_iter()
            .map(|t| VideoInfo {
                video: t.id,
                codec: convert::codec(t.codec),
                program: t.program,
                published: published(media, t.id),
            })
            .collect();
        FileInfo {
            // UTF-8 : `Engine::open` refuse les autres chemins.
            path: self.path.to_str().unwrap_or_default().to_owned(),
            name: self
                .path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_owned(),
            size: p.bytes_total,
            root: convert::root(media.format()),
            index: IndexInfo {
                bytes_done: p.bytes_done,
                bytes_total: p.bytes_total,
                complete: p.complete,
                cancelled: kept.index_cancelled,
            },
            videos,
            video: kept.video,
        }
    }
}

/// Champs de la session copiés sous son verrou pour [`Session::info`].
#[derive(Clone, Copy)]
struct Kept {
    index_cancelled: bool,
    video: Option<u32>,
}

/// Images publiées de la piste `video` de `media` (0 si ce n'est pas, ou pas encore, une piste
/// vidéo).
/// Variante chiffrée en SAMPLE-AES (M8a) : index du TS (`MediaFile::index_source`), navigation
/// et vues d'index permises, décodage et syntaxe refusés.
fn published(media: &dyn MediaFile, video: u32) -> u32 {
    media.index_source(video).map_or(0, |s| s.len())
}

/// Images publiées de chaque piste vidéo de `media` (`Event::IndexProgress`, relevé par le
/// suivi de l'indexation ; à lire hors du verrou de la session).
pub(crate) fn video_frames(media: &dyn MediaFile) -> Vec<VideoFrames> {
    media
        .videos()
        .into_iter()
        .map(|t| VideoFrames {
            video: t.id,
            published: published(media, t.id),
        })
        .collect()
}

impl Data {
    /// Dernière analyse lancée du genre `kind` ; celles d'une vidéo : de la vidéo choisie.
    pub fn reflected(&self, kind: AnalysisKind) -> Option<Reflected> {
        match transport::slot(kind) {
            Some(slot) => self.analyses[slot],
            None if kind == AnalysisKind::Timing => self.timings.get(&self.video?).map(|l| l.r),
            None => self.buffers.get(&self.video?).map(|l| l.r),
        }
    }

    /// Dernière analyse `Timing` ou `Buffers` de `video`, si c'est encore celle de la tâche `job`, et si son
    /// fichier a été réécrit.
    pub fn launched_mut(
        &mut self,
        kind: AnalysisKind,
        video: u32,
        job: JobId,
    ) -> Option<(&mut Reflected, &mut bool)> {
        let (r, stale) = if kind == AnalysisKind::Timing {
            let l = self.timings.get_mut(&video)?;
            (&mut l.r, &mut l.stale)
        } else {
            let l = self.buffers.get_mut(&video)?;
            (&mut l.r, &mut l.stale)
        };
        (r.job == job).then_some((r, stale))
    }

    /// Celle de la tâche `job`, si elle est encore la dernière lancée du genre `kind`, commun aux vidéos.
    pub fn reflected_mut(&mut self, kind: AnalysisKind, job: JobId) -> Option<&mut Reflected> {
        let r = self.analyses[transport::slot(kind)?].as_mut();
        r.filter(|r| r.job == job)
    }

    /// Garde `r`, dernière analyse lancée du genre `kind`, commun aux vidéos.
    pub fn reflect(&mut self, kind: AnalysisKind, r: Reflected) {
        if let Some(slot) = transport::slot(kind) {
            self.analyses[slot] = Some(r);
        }
    }

    /// Bouts gardés de la piste `video`.
    pub fn nav_ends(&self, video: u32) -> Option<Ends> {
        self.nav_ends.iter().find(|e| e.video == video).copied()
    }

    /// Garde `ends` pour sa piste, à la place des précédents de la même piste.
    pub fn keep_nav_ends(&mut self, ends: Ends) {
        self.nav_ends.retain(|e| e.video != ends.video);
        self.nav_ends.push(ends);
    }
}

/// Session d'un moteur sans fichier ouvert.
pub(crate) fn idle() -> ApiSession {
    ApiSession {
        session: None,
        state: SessionState::Idle,
        file: None,
        error: None,
        suggested: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::NavTarget;

    fn ends(video: u32, published: u32) -> Ends {
        Ends {
            video,
            published,
            complete: false,
            first_rap: Some(0),
            first: NavTarget::Frame { pres_idx: 0 },
            last: NavTarget::Unknown,
        }
    }

    /// Une piste naviguée garde ses bouts quand on navigue une autre piste (programmes
    /// multiples) ; une piste ne garde que ses derniers.
    #[test]
    fn nav_ends_are_kept_per_track() {
        let s = Session::new(SessionId(1), Path::new("/x.ts"));
        let mut d = s.lock();
        d.keep_nav_ends(ends(0x100, 10));
        d.keep_nav_ends(ends(0x200, 20));
        assert_eq!(d.nav_ends(0x100), Some(ends(0x100, 10)));
        assert_eq!(d.nav_ends(0x200), Some(ends(0x200, 20)));
        d.keep_nav_ends(ends(0x100, 30));
        assert_eq!(d.nav_ends(0x100), Some(ends(0x100, 30)));
        assert_eq!(d.nav_ends.len(), 2);
        assert_eq!(d.nav_ends(0x300), None);
    }
}
