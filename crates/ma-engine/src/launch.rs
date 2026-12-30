//! Lancement des analyses (option C, décision 3 de la spec) : demandes de l'appelant
//! (`Engine::start_analysis`), décision automatique à la fin de l'indexation, relance sur un
//! changement des réglages `[tr101290]` (D15).
//!
//! - **Média à télécharger** ([`MediaFile::downloaded`]) : aucune passe ne part seule, `Always` compris
//!   ([`AnalysisWait::RemoteMedia`]). MP4 et fMP4 distants (décision du porteur R14 de M8e) : en HTTP,
//!   l'indexation n'en lit que les en-têtes et la passe le télécharge ; les segments d'une variante HLS ou
//!   DASH, lus entiers à l'indexation, ne sont redemandés que si le cache les a lâchés. TS en HTTP simple
//!   (décision du porteur du 2026-12-30) : chaque passe le retélécharge en entier.
//! - **Contrôle vidéo** (syntaxe et conformité) : décidé dès l'index complet, sans attendre le mode de
//!   décodage : lancé, sauf si le réglage est `OnDemand` ou si le média est à télécharger. Avec `conformance.auto` ou toutes les règles coupés, la
//!   syntaxe part seule, selon la table ci-dessous. [`syntax_start`] tient toute la règle ;
//!   sa raison sort dans `AnalysisStatus::wait`. Une demande faite avant n'est pas soumise deux fois.
//! - **Décision du transport**, prise une fois par session, au premier instant où l'indexation est finie (index
//!   complet, non annulée) **et** où le mode de décodage est connu (décision du contrôleur,
//!   `decisions.md`) : `Always` lance sans l'attendre ; une session sans piste vidéo, dont la
//!   vidéo choisie ne se décode pas (chiffrée), ou avec `video.hw_decode = off`, est en `Software`
//!   d'emblée (aucune image à attendre) ; sinon, le mode effectif du `FrameService` de la piste ouverte (repli compris ; à défaut,
//!   `TestHooks::decode_mode`), `Hardware` ou `Software` :
//!
//!   | `analysis.launch` | `Hardware` | `Software` |
//!   |---|---|---|
//!   | `Auto` | lance | disponible |
//!   | `OnDemand` | disponible | disponible |
//!   | `Always` | lance | lance |
//!
//!   « Lance » : une tâche `Transport` (TR 101 290 et débits, une passe), en priorité de fond, devant le
//!   contrôle vidéo si les deux partent ensemble. « Disponible » : aucune tâche. Une fois les deux
//!   décisions prises, `Event::AnalysisAvailable` donne les genres qui attendent une demande ; sans
//!   transport (ES brut, MP4), dès l'index complet. Elle est tentée à la
//!   fin de l'indexation et à chaque changement du mode de décodage (fil `ma-frames`) ; avec
//!   `TestHooks::decode_mode`, un fil `ma-launch` relit le crochet toutes les [`LAUNCH_POLL`]
//!   jusqu'à la décision. Un repli logiciel **après** la décision ne l'annule pas : la barrière
//!   de navigation (D5) prend le relais.
//! - **Timing** (M8f) : ne lit que l'index, donc hors de cette table : voir `timing.rs`. **Buffers** : une passe
//!   de fichier, qui part après les autres et selon son propre réglage : voir `buffers.rs`.
//! - **Demande** : une tâche par passe (voir `transport.rs`) ; demandée avant la fin de
//!   l'indexation, elle reste `Pending` (`JobStep::WaitingForIndex`) et est admise à sa fin ;
//!   l'indexation arrêtée (annulée ou en échec), elle finit `Cancelled`, et toute demande
//!   suivante rend `NotReady { IndexIncomplete }`. Une demande de transport qui remplace une
//!   tâche de transport non finie reprend aussi ses genres (demander les débits pendant une
//!   analyse TR relance les deux en une passe, au lieu d'abandonner TR).
//! - **Réglages** : un changement de `[tr101290]` relance `Tr101290` (et `Bitrate` s'il avait été
//!   lancé par la même tâche) si la session a lancé une analyse TR (finie, annulée ou en cours) ;
//!   l'analyse reçoit `TrSettings::to_config()` des réglages du moment. `Engine::set_settings`
//!   appelle toujours `Core::tr_settings_changed`, qui compare sous le verrou de la session les
//!   réglages du moment à ceux de la dernière analyse TR soumise (`Data::tr_config`) : deux
//!   changements concurrents finissent par l'analyse des derniers réglages, sans relance en double.
//!   Média à télécharger : rien n'est relancé ; `TrDashboard::outdated` dit les résultats d'anciens réglages.
//! - **Verrous** : les réglages (`SettingsStore::get`, verrou feuille : copie, aucun autre verrou
//!   pris) se lisent sous le verrou de la session ; ils viennent après elle dans l'ordre des
//!   verrous.

use std::sync::{Arc, Weak};
use std::thread;
use std::time::Duration;

use ma_open::{Gap, MediaFile, VideoTrack};

use crate::api::{
    AnalysisKind, AnalysisWait, ApiError, DecodeModeName, Event, HwDecode, JobId, JobKind,
    JobState, LaunchPolicy, NotReadyReason, Priority, RequestField, RunState, SessionState,
    Settings, UnsupportedReason, VideoCheck,
};
use crate::convert;
use crate::engine::{Core, decodable};
use crate::sched::JobSpec;
use crate::session::{Data, Session};
use crate::settings;
use crate::sheet::{Pass, State};
use crate::transport::{self, Reflected, Tracker};

/// Période de relecture de `TestHooks::decode_mode` en attendant la décision.
pub const LAUNCH_POLL: Duration = Duration::from_millis(20);

/// Décision de la table pour `policy` dans le mode `mode` : `Some(true)` lance, `Some(false)`
/// signale ; `None` tant que le mode est inconnu (`Always` n'attend pas le mode). Sans décodeur
/// (`Unavailable`), comme en logiciel : rien à protéger, rien à attendre.
pub(crate) fn launches(policy: LaunchPolicy, mode: DecodeModeName) -> Option<bool> {
    match (policy, mode) {
        (LaunchPolicy::Always, _) | (LaunchPolicy::Auto, DecodeModeName::Hardware) => Some(true),
        (_, DecodeModeName::Unknown) => None,
        (LaunchPolicy::Auto | LaunchPolicy::OnDemand, _) => Some(false),
    }
}

/// Le contrôle vidéo part-il seul ? `Err` : pourquoi il attend une demande. `download` : média
/// à télécharger (voir [`AnalysisWait::RemoteMedia`]).
pub(crate) fn syntax_start(policy: LaunchPolicy, download: bool) -> Result<(), AnalysisWait> {
    match policy {
        _ if download => Err(AnalysisWait::RemoteMedia),
        LaunchPolicy::OnDemand => Err(AnalysisWait::OnDemand),
        LaunchPolicy::Auto | LaunchPolicy::Always => Ok(()),
    }
}

/// Pourquoi la conformité ne partira pas seule, hors de [`syntax_start`] : lancement automatique ou toutes
/// les règles coupés.
fn conformance_off(settings: &Settings) -> Option<AnalysisWait> {
    if settings::conformance(settings).is_none() {
        Some(AnalysisWait::NoRule)
    } else if settings.conformance.unwrap_or_default().auto {
        None
    } else {
        Some(AnalysisWait::ConformanceOff)
    }
}

/// Le même, sans la conformité (coupée pour la raison `off`) : la syntaxe seule suit la table du transport.
/// `None` tant que le mode est inconnu.
pub(crate) fn syntax_alone(
    policy: LaunchPolicy,
    mode: DecodeModeName,
    download: bool,
    off: AnalysisWait,
) -> Option<Result<(), AnalysisWait>> {
    if let Err(wait) = syntax_start(policy, download) {
        return Some(Err(wait));
    }
    launches(policy, mode).map(|launch| if launch { Ok(()) } else { Err(off) })
}

/// Plus rien à décider : session fermée, indexation arrêtée, ou décision déjà prise.
fn settled(d: &Data) -> bool {
    d.state == SessionState::Closed || d.index_cancelled || d.index_failed || d.auto.is_some()
}

impl Core {
    /// Tente la décision de lancement de `session` (voir la documentation du module) ; rend
    /// `true` s'il n'y a plus rien à décider.
    pub(crate) fn decide(self: &Arc<Self>, session: &Arc<Session>) -> bool {
        let (frames, video) = {
            let d = session.lock();
            if settled(&d) {
                return true;
            }
            if !d.index_done {
                return false;
            }
            (d.frames.clone(), d.video)
        };
        let Some(media) = session.media() else {
            return true;
        };
        // Hors du verrou de la session : réglages, crochet de test, registre des images.
        let pictures = video.is_some_and(|v| decodable(media.as_ref(), v).is_ok());
        let settings = self.settings.get();
        let policy = settings.analysis.launch;
        let mode = if policy == LaunchPolicy::Always {
            DecodeModeName::Unknown
        } else if !pictures || settings.video.hw_decode == HwDecode::Off {
            // Aucune image à attendre : logiciel d'emblée.
            DecodeModeName::Software
        } else {
            match &self.decode_mode {
                Some(hook) => hook(),
                None => frames.map_or(DecodeModeName::Unknown, |f| f.mode()),
            }
        };
        // Timing et buffers ont leur propre décision (`timing.rs`, `buffers.rs`).
        let mut kinds = transport::available(media.as_ref());
        kinds.retain(|k| !matches!(k, AnalysisKind::Timing | AnalysisKind::Buffers));
        let has_syntax = kinds.contains(&AnalysisKind::Syntax);
        let download = media.downloaded();
        let off = conformance_off(&settings);
        let syntax = match off {
            None => Some(syntax_start(policy, download)),
            Some(off) => syntax_alone(policy, mode, download, off),
        };
        let waits = match policy {
            LaunchPolicy::OnDemand => AnalysisWait::OnDemand,
            LaunchPolicy::Auto | LaunchPolicy::Always => AnalysisWait::SoftwareDecoding,
        };
        // Contrôle vidéo seul disponible : sa décision est la seule.
        let ts = if kinds == [AnalysisKind::Syntax] {
            syntax
        } else if download {
            Some(Err(AnalysisWait::RemoteMedia))
        } else {
            launches(policy, mode).map(|launch| if launch { Ok(()) } else { Err(waits) })
        };
        let mut d = session.lock();
        if settled(&d) {
            return true;
        }
        d.auto = ts;
        // Erreurs ignorées : rien d'indisponible n'est demandé, la session est ouverte et l'index
        // complet (vérifiés sous le même verrou).
        if ts == Some(Ok(())) && kinds.contains(&AnalysisKind::Tr101290) {
            let _ = self.submit_analyses(
                session,
                &mut d,
                &media,
                &[AnalysisKind::Tr101290, AnalysisKind::Bitrate],
                true,
            );
        }
        if d.syntax_auto.is_none()
            && let Some(syntax) = syntax
        {
            d.syntax_auto = Some(syntax);
            // Déjà demandé pendant l'indexation : une 2e tâche remplacerait la 1re.
            let asked = d.reflected(AnalysisKind::Syntax).is_some();
            if has_syntax && syntax.is_ok() && !asked {
                let kinds = [AnalysisKind::Syntax];
                let _ = self.submit_analyses(session, &mut d, &media, &kinds, off.is_none());
            }
        }
        let Some(ts) = ts else {
            return false;
        };
        let waiting: Vec<_> = kinds
            .into_iter()
            .filter(|&k| match k {
                AnalysisKind::Syntax => d.syntax_auto.is_some_and(|s| s.is_err()),
                _ => ts.is_err(),
            })
            .collect();
        if !waiting.is_empty() {
            self.hub.emit(Event::AnalysisAvailable {
                session: session.id,
                kinds: waiting,
            });
        }
        drop(d);
        // Après les passes que cette décision vient de lancer.
        self.auto_buffers(session);
        true
    }

    /// Soumet les tâches qui lancent `kinds` (verrou de la session tenu : l'admission des tâches
    /// retenues par l'index ne peut pas passer entre la lecture de `index_done` et la soumission ;
    /// les réglages, verrou feuille, sont lus dessous). `conformance` : le contrôle vidéo juge aussi la
    /// conformité, selon les réglages du moment ; faux : la syntaxe seule.
    ///
    /// # Errors
    /// `SessionClosed`, `NotReady { IndexIncomplete }` (indexation arrêtée), `Unsupported` (genre
    /// indisponible pour ce format : `NoTransport` ou `NoSyntax`),
    /// `InvalidRequest { field: "tr101290" }` (réglages refusés).
    pub(crate) fn submit_analyses(
        &self,
        session: &Arc<Session>,
        d: &mut Data,
        media: &Arc<dyn MediaFile>,
        kinds: &[AnalysisKind],
        conformance: bool,
    ) -> Result<Vec<JobId>, ApiError> {
        if d.state == SessionState::Closed {
            return Err(ApiError::SessionClosed {
                session: session.id,
            });
        }
        if d.index_cancelled || d.index_failed {
            return Err(ApiError::NotReady {
                reason: NotReadyReason::IndexIncomplete,
            });
        }
        let available = transport::available(media.as_ref());
        if let Some(k) = kinds.iter().find(|k| !available.contains(k)) {
            return Err(convert::unsupported(match k {
                // Le contrôle du manifeste n'est pas lancé par `start_analysis` : il tourne avec
                // l'état de manifeste du moteur (Tâche 14), jamais « disponible » ici.
                AnalysisKind::Tr101290 | AnalysisKind::Bitrate | AnalysisKind::Manifest => {
                    UnsupportedReason::NoTransport
                }
                AnalysisKind::Syntax => UnsupportedReason::NoSyntax,
                AnalysisKind::Timing | AnalysisKind::Buffers => UnsupportedReason::NoVideo,
            }));
        }
        let held = !d.index_done;
        let bytes_total = media.progress().bytes_total;
        let tracker = || Tracker {
            hub: Arc::clone(&self.hub),
            session: Arc::clone(session),
            store: Arc::clone(media.store()),
            stopped_hook: self.tracking_stopped.clone(),
        };
        let spec = |kind, key: &str| JobSpec {
            session: session.id,
            kind,
            priority: Priority::Background,
            file_pass: true,
            replaces: Some(key.to_owned()),
            waits_for_index: held,
        };
        let mut jobs = Vec::new();
        let transport_kinds = [AnalysisKind::Tr101290, AnalysisKind::Bitrate];
        if kinds.iter().any(|k| transport_kinds.contains(k)) {
            let ta = media
                .transport()
                .ok_or_else(|| convert::unsupported(UnsupportedReason::NoTransport))?;
            let cfg = self.settings.get().tr101290.to_config();
            cfg.validate().map_err(|_| ApiError::InvalidRequest {
                field: RequestField::Tr101290,
            })?;
            // Genres de la tâche de transport non finie que celle-ci remplace.
            let unfinished = |k: AnalysisKind| {
                d.reflected(k).is_some_and(|r| {
                    matches!(
                        self.sched.job_state(r.job),
                        Some(JobState::Pending | JobState::Running)
                    )
                })
            };
            let wanted: Vec<AnalysisKind> = transport_kinds
                .into_iter()
                .filter(|k| kinds.contains(k) || unfinished(*k))
                .collect();
            if wanted.contains(&AnalysisKind::Tr101290) {
                d.tr_config = Some(cfg.clone());
            }
            let work = transport::transport_work(tracker(), ta, wanted.clone(), cfg);
            let id = self
                .sched
                .submit(spec(JobKind::Transport, "transport"), work);
            for k in wanted {
                d.reflect(k, Reflected::requested(id, bytes_total));
            }
            jobs.push(id);
        }
        if kinds.contains(&AnalysisKind::Syntax) {
            let sa = media
                .syntax_analysis()
                .ok_or_else(|| convert::unsupported(UnsupportedReason::NoSyntax))?;
            let enabled = conformance
                .then(|| settings::conformance(&self.settings.get()))
                .flatten();
            let work = transport::syntax_work(tracker(), sa, enabled);
            let id = self
                .sched
                .submit(spec(JobKind::SyntaxCheck, "syntax"), work);
            d.reflect(AnalysisKind::Syntax, Reflected::requested(id, bytes_total));
            jobs.push(id);
        }
        if kinds.contains(&AnalysisKind::Timing) {
            let video = d
                .video
                .ok_or_else(|| convert::unsupported(UnsupportedReason::NoVideo))?;
            let audio = d.timings.get(&video).and_then(|l| l.audio);
            jobs.push(self.submit_timing(session, d, media, (video, audio))?);
        }
        if kinds.contains(&AnalysisKind::Buffers) {
            let video = d
                .video
                .ok_or_else(|| convert::unsupported(UnsupportedReason::NoVideo))?;
            jobs.push(self.submit_buffers(session, d, media, video)?);
        }
        Ok(jobs)
    }

    /// Contrôle de conformité de la vidéo `video`, vu de la session (mémoire seulement).
    pub(crate) fn pass(&self, session: &Session, media: &dyn MediaFile, video: u32) -> Pass {
        let settings = self.settings.get();
        let next = settings::conformance(&settings);
        let (snap, auto, stopped) = {
            let d = session.lock();
            (
                transport::snapshot(&self.sched, &d, AnalysisKind::Syntax).map(|s| s.memory()),
                d.syntax_auto,
                d.index_cancelled || d.index_failed,
            )
        };
        let none = |state, wait| Pass {
            run: None,
            state,
            enabled: next,
            settled_to: 0,
            wait,
            gaps: None,
        };
        let off = |wait| none(State::Off, Some(wait));
        let Some(snap) = snap else {
            // Rien de demandé.
            return match auto {
                _ if stopped => off(AnalysisWait::IndexIncomplete),
                _ if next.is_none() => off(AnalysisWait::NoRule),
                // Règles réactivées depuis la décision : le contrôle n'est pas parti, une demande le lance.
                Some(Err(AnalysisWait::NoRule)) => off(AnalysisWait::ConformanceOff),
                Some(Err(wait)) => off(wait),
                Some(Ok(())) => none(State::Waiting, None),
                // Pas encore décidé : ce qui ne partira pas est déjà connu.
                None => {
                    let download = media.downloaded();
                    let start = syntax_start(settings.analysis.launch, download);
                    match start.err().or_else(|| conformance_off(&settings)) {
                        Some(wait) => off(wait),
                        None => none(State::Waiting, None),
                    }
                }
            };
        };
        let sa = media.syntax_analysis();
        let status = sa.as_ref().and_then(|sa| sa.status(video));
        let failed =
            snap.state == RunState::Failed || sa.as_ref().is_some_and(|sa| sa.failure().is_some());
        // Celui d'une analyse précédente ne dit rien de la demande en cours.
        let Some(status) = status.filter(|s| s.run == snap.run) else {
            return match snap.state {
                // Demandé pendant l'indexation, qui s'est arrêtée : il ne partira plus, une autre demande non
                // plus.
                _ if stopped => off(AnalysisWait::IndexIncomplete),
                RunState::Failed => none(State::Failed { done_to: 0 }, None),
                RunState::Cancelled => none(State::Cancelled { done_to: 0 }, None),
                RunState::Running | RunState::Complete => none(State::Waiting, None),
            };
        };
        if status.conformance.is_none() {
            // Syntaxe seule.
            return off(if next.is_none() {
                AnalysisWait::NoRule
            } else {
                AnalysisWait::ConformanceOff
            });
        }
        let mut gaps = sa.and_then(|sa| sa.gaps(status.run, video));
        if let Some(gaps) = gaps.as_mut().filter(|_| session.lacks()) {
            gaps.push(Gap {
                rule: None,
                why: "segment_unreachable",
            });
        }
        Pass {
            run: Some(status.run),
            state: State::of(status.state, failed),
            enabled: status.conformance,
            settled_to: status.settled_to,
            wait: None,
            gaps,
        }
    }

    /// Contrôle de conformité de chaque vidéo de `media` ; `None` : aucune, ou aucun contrôle possible.
    pub(crate) fn video_checks(
        &self,
        session: &Session,
        media: &dyn MediaFile,
    ) -> Option<Vec<VideoCheck>> {
        media.syntax_analysis()?;
        let of = |v: &VideoTrack| {
            let pass = self.pass(session, media, v.id);
            pass.check(v.id, media.store().committed_frames(v.id))
        };
        let all: Vec<_> = media.videos().iter().map(of).collect();
        (!all.is_empty()).then_some(all)
    }

    /// Index de `session` complet : analyses retenues admises, puis décision de lancement.
    pub(crate) fn index_complete(self: &Arc<Self>, session: &Arc<Session>) {
        {
            let mut d = session.lock();
            if d.state == SessionState::Closed {
                return;
            }
            d.index_done = true;
            self.sched.release_held(session.id);
            if let Some(media) = d.media.clone() {
                self.auto_timing(session, &mut d, &media);
            }
        }
        let decided = self.decide(session);
        // Pas décidée : les buffers partent quand même s'ils n'ont pas à l'attendre.
        self.auto_buffers(session);
        if decided || self.decode_mode.is_none() {
            return;
        }
        // Crochet de test : relu jusqu'à ce qu'il rende un mode connu.
        let core = Arc::downgrade(self);
        let session = Arc::clone(session);
        let _ = thread::Builder::new()
            .name("ma-launch".into())
            .spawn(move || watch(&core, &session));
    }

    /// Indexation de `session` arrêtée sans index complet (`cancelled` : par l'annulation de sa
    /// tâche) : les analyses qui l'attendaient finissent `Cancelled`.
    pub(crate) fn index_stopped(&self, session: &Session, cancelled: bool) {
        let mut d = session.lock();
        if cancelled {
            d.index_cancelled = true;
        } else {
            d.index_failed = true;
        }
        self.sched.cancel_held(session.id);
    }

    /// La dernière analyse TR soumise l'a été avec les réglages du moment.
    fn tr_is_current(&self, d: &Data) -> bool {
        d.tr_config.as_ref() == Some(&self.settings.get().tr101290.to_config())
    }

    /// L'analyse TR reflétée a été lancée avec d'autres réglages que ceux du moment, et ne repart pas
    /// seule : `media` est à télécharger.
    pub(crate) fn tr_outdated(&self, session: &Session, media: &dyn MediaFile) -> bool {
        let d = session.lock();
        media.downloaded()
            && d.reflected(AnalysisKind::Tr101290).is_some()
            && !self.tr_is_current(&d)
    }

    /// Réglages peut-être changés : relance de l'analyse TR de la session, s'il y en a une et si
    /// les réglages `[tr101290]` du moment diffèrent de ceux de la dernière soumise (comparés
    /// sous le verrou de la session : voir la documentation du module). Jamais sur un média à télécharger
    /// ([`Self::tr_outdated`]).
    pub(crate) fn tr_settings_changed(&self, session: &Arc<Session>) {
        let Some(media) = session.media() else {
            return;
        };
        let mut d = session.lock();
        let Some(tr) = d.reflected(AnalysisKind::Tr101290) else {
            return;
        };
        if self.tr_is_current(&d) || media.downloaded() {
            return;
        }
        let with_bitrate = d
            .reflected(AnalysisKind::Bitrate)
            .is_some_and(|b| b.job == tr.job);
        let kinds: &[AnalysisKind] = if with_bitrate {
            &[AnalysisKind::Tr101290, AnalysisKind::Bitrate]
        } else {
            &[AnalysisKind::Tr101290]
        };
        // Session fermée ou index arrêté entre-temps : rien à relancer.
        let _ = self.submit_analyses(session, &mut d, &media, kinds, true);
    }
}

/// Fil `ma-launch` : tente la décision toutes les [`LAUNCH_POLL`] jusqu'à ce qu'il n'y ait plus
/// rien à décider (ou que le moteur soit arrêté).
fn watch(core: &Weak<Core>, session: &Arc<Session>) {
    loop {
        thread::sleep(LAUNCH_POLL);
        match core.upgrade() {
            Some(core) if !core.decide(session) => {}
            _ => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn syntax_waits_only_for_a_reason() {
        use LaunchPolicy::{Always, Auto, OnDemand};
        for (policy, local) in [
            (Auto, Ok(())),
            (Always, Ok(())),
            (OnDemand, Err(AnalysisWait::OnDemand)),
        ] {
            assert_eq!(syntax_start(policy, false), local, "{policy:?}");
            let remote = Err(AnalysisWait::RemoteMedia);
            assert_eq!(syntax_start(policy, true), remote, "{policy:?}");
        }
    }

    /// Conformité coupée : la syntaxe seule suit le mode de décodage, comme avant elle.
    #[test]
    fn syntax_alone_follows_the_table() {
        use DecodeModeName::{Hardware, Software, Unknown};
        use LaunchPolicy::{Always, Auto, OnDemand};
        let why = AnalysisWait::ConformanceOff;
        let off = Some(Err(AnalysisWait::ConformanceOff));
        for (policy, mode, want) in [
            (Auto, Hardware, Some(Ok(()))),
            (Auto, Software, off),
            (Auto, Unknown, None),
            (Always, Unknown, Some(Ok(()))),
            (OnDemand, Hardware, Some(Err(AnalysisWait::OnDemand))),
        ] {
            assert_eq!(
                syntax_alone(policy, mode, false, why),
                want,
                "{policy:?} {mode:?}"
            );
            let remote = Some(Err(AnalysisWait::RemoteMedia));
            assert_eq!(syntax_alone(policy, mode, true, why), remote);
        }
    }

    #[test]
    fn launch_table() {
        use DecodeModeName::{Hardware, Software, Unavailable, Unknown};
        use LaunchPolicy::{Always, Auto, OnDemand};
        let cases = [
            (Auto, Hardware, Some(true)),
            (Auto, Software, Some(false)),
            (OnDemand, Hardware, Some(false)),
            (OnDemand, Software, Some(false)),
            (Always, Hardware, Some(true)),
            (Always, Software, Some(true)),
            (Auto, Unknown, None),
            (OnDemand, Unknown, None),
            (Always, Unknown, Some(true)),
            (Auto, Unavailable, Some(false)),
            (OnDemand, Unavailable, Some(false)),
            (Always, Unavailable, Some(true)),
        ];
        for (policy, mode, expected) in cases {
            assert_eq!(launches(policy, mode), expected, "{policy:?} {mode:?}");
        }
    }
}
