//! Journal du cycle de vie (spec §3.1) : messages de démarrage (nettoyage du dossier de travail,
//! repli sur `/var/tmp`…), des réglages et des fermetures. Chaque message est numéroté ici
//! (`LifecycleMessage::seq`, à partir de 1 ; ceux des réglages arrivent avec `seq = 0`), gardé
//! (les [`LIFECYCLE_CAP`] derniers, rendus par `Engine::lifecycle`) et émis en
//! `Event::Lifecycle`.
//!
//! Verrous : le journal n'appelle que le canal d'événements (feuille), sous son propre verrou,
//! pour que l'ordre des numéros soit celui des émissions.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

use ma_store::{CleanupReport, StoreError, Workspace};

use crate::api::{ApiError, Event, LifecycleMessage, MsgRef, ParamValue, Severity};
use crate::convert;
use crate::events::EventHub;
use crate::messages;

/// Messages gardés au plus (les plus anciens sont oubliés ; limite assumée, D6).
pub const LIFECYCLE_CAP: usize = 256;

#[derive(Default)]
struct Kept {
    /// Dernier numéro donné.
    seq: u64,
    messages: VecDeque<LifecycleMessage>,
}

pub(crate) struct Journal {
    hub: Arc<EventHub>,
    kept: Mutex<Kept>,
}

impl Journal {
    pub fn new(hub: Arc<EventHub>) -> Journal {
        Journal {
            hub,
            kept: Mutex::new(Kept::default()),
        }
    }

    /// Numérote, garde et émet chaque message, dans l'ordre.
    pub fn push_all(&self, messages: impl IntoIterator<Item = LifecycleMessage>) {
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        for mut m in messages {
            kept.seq += 1;
            m.seq = kept.seq;
            if kept.messages.len() == LIFECYCLE_CAP {
                kept.messages.pop_front();
            }
            kept.messages.push_back(m.clone());
            self.hub.emit(Event::Lifecycle { message: m });
        }
    }

    pub fn push(&self, m: LifecycleMessage) {
        self.push_all([m]);
    }

    /// Messages gardés, du plus ancien au plus récent.
    pub fn messages(&self) -> Vec<LifecycleMessage> {
        self.kept
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .messages
            .iter()
            .cloned()
            .collect()
    }
}

fn counted(severity: Severity, def: ma_core::MsgDef, count: usize) -> LifecycleMessage {
    LifecycleMessage {
        seq: 0,
        severity,
        message: MsgRef::with(
            def,
            vec![(
                "count",
                ParamValue::UInt(u64::try_from(count).unwrap_or(u64::MAX)),
            )],
        ),
    }
}

/// Messages de l'ouverture d'un espace (démarrage, ou dossier de `logs.work_dir`), pris d'une
/// seule source : le rapport de nettoyage quand il existe (ses `messages` sont ceux de
/// `Workspace::startup_messages`), sinon l'espace. Puis un message par dossier non sûr, un par
/// cause d'échec du nettoyage (accès refusé, illisible, suppression en échec), et les fichiers
/// supprimés.
pub(crate) fn startup(ws: &Workspace, report: Option<&CleanupReport>) -> Vec<LifecycleMessage> {
    let from = report.map_or(ws.startup_messages(), |r| &r.messages[..]);
    let mut out: Vec<LifecycleMessage> = from
        .iter()
        .map(|m| LifecycleMessage {
            seq: 0,
            severity: convert::severity(m.severity),
            message: convert::message(m),
        })
        .collect();
    if let Some(r) = report {
        out.extend(r.unsafe_dirs.iter().map(|d| LifecycleMessage {
            seq: 0,
            severity: Severity::Warning,
            message: MsgRef::with(
                messages::LIFECYCLE_CLEANUP_UNSAFE,
                vec![("dir", ParamValue::Text(d.to_string_lossy().into_owned()))],
            ),
        }));
        for (def, paths) in [
            (messages::LIFECYCLE_CLEANUP_REFUSED, &r.refused),
            (messages::LIFECYCLE_CLEANUP_UNREADABLE, &r.unreadable),
            (messages::LIFECYCLE_CLEANUP_FAILED, &r.failed),
        ] {
            if !paths.is_empty() {
                out.push(counted(Severity::Warning, def, paths.len()));
            }
        }
        if !r.removed.is_empty() {
            out.push(counted(
                Severity::Info,
                messages::LIFECYCLE_CLEANUP_REMOVED,
                r.removed.len(),
            ));
        }
    }
    out
}

/// Fichiers de la base d'un fichier fermé que `Store::discard` n'a pas pu supprimer.
pub(crate) fn remove_failed(count: usize) -> LifecycleMessage {
    counted(Severity::Warning, messages::LIFECYCLE_REMOVE_FAILED, count)
}

/// Place des unités du jeu de paramètres porté par l'image `carrier` de la piste `video`
/// illisible pendant `syntax_frame` (`error` : l'échec, par son message) : unités non situées.
pub(crate) fn param_units_unknown(video: u32, carrier: u32, error: &ApiError) -> LifecycleMessage {
    LifecycleMessage {
        seq: 0,
        severity: Severity::Warning,
        message: MsgRef::with(
            messages::LIFECYCLE_PARAM_UNITS_UNKNOWN,
            vec![
                ("video", ParamValue::UInt(u64::from(video))),
                ("carrier", ParamValue::UInt(u64::from(carrier))),
                ("cause", ParamValue::Text(error.message().id)),
            ],
        ),
    }
}

/// Fils de l'ordonnanceur restés en vie à l'arrêt du moteur (`Scheduler::shutdown`).
pub(crate) fn threads_stuck(threads: &[String]) -> LifecycleMessage {
    LifecycleMessage {
        seq: 0,
        severity: Severity::Warning,
        message: MsgRef::with(
            messages::LIFECYCLE_THREADS_STUCK,
            vec![
                (
                    "count",
                    ParamValue::UInt(u64::try_from(threads.len()).unwrap_or(u64::MAX)),
                ),
                ("threads", ParamValue::Text(threads.join(", "))),
            ],
        ),
    }
}

/// Reconstruction de l'index de recherche d'une tâche `SearchRebuild` annulée, finie en échec
/// `e` (la recherche reste dans l'ancienne langue ; le prochain changement de langue relance).
/// Cause : `io` (entrée-sortie), `store` (SQLite, écrivain arrêté sur une erreur, recherche
/// indisponible), `cancelled` (écrivain arrêté sous elle), `internal` (toute autre).
pub(crate) fn search_rebuild_failed(e: &StoreError) -> LifecycleMessage {
    let cause = match e {
        StoreError::Io(_) => "io",
        StoreError::Sqlite(_) | StoreError::WriterFailed(_) | StoreError::SearchUnavailable => {
            "store"
        }
        StoreError::WriterStopped | StoreError::Discarded => "cancelled",
        _ => "internal",
    };
    LifecycleMessage {
        seq: 0,
        severity: Severity::Warning,
        message: MsgRef::with(
            messages::SEARCH_REBUILD_FAILED,
            vec![("cause", ParamValue::Text(cause.to_owned()))],
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(i: u64) -> LifecycleMessage {
        LifecycleMessage {
            seq: 0,
            severity: Severity::Info,
            message: MsgRef::with(
                messages::LIFECYCLE_REMOVE_FAILED,
                vec![("count", ParamValue::UInt(i))],
            ),
        }
    }

    #[test]
    fn journal_numbers_keeps_the_last_ones_and_emits_each() {
        let (hub, rx) = EventHub::new();
        let j = Journal::new(Arc::new(hub));
        j.push_all((0..300).map(msg));
        let kept = j.messages();
        assert_eq!(kept.len(), LIFECYCLE_CAP);
        assert_eq!(kept[0].seq, 300 - LIFECYCLE_CAP as u64 + 1);
        assert_eq!(kept.last().map(|m| m.seq), Some(300));
        let seqs: Vec<u64> = std::iter::from_fn(|| rx.try_recv())
            .map(|e| match e {
                Event::Lifecycle { message } => message.seq,
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(seqs, (1..=300).collect::<Vec<_>>());
    }

    #[test]
    fn startup_messages_come_from_one_source() {
        let ws = Workspace::temporary().unwrap();
        assert_eq!(startup(&ws, None), Vec::new());
        let report = CleanupReport {
            removed: vec!["a".into(), "b".into()],
            failed: vec!["c".into()],
            ..CleanupReport::default()
        };
        let got = startup(&ws, Some(&report));
        let ids: Vec<&str> = got.iter().map(|m| m.message.id.as_str()).collect();
        assert_eq!(
            ids,
            ["lifecycle-cleanup-failed", "lifecycle-cleanup-removed"]
        );
        assert_eq!(
            got[1].message.params,
            vec![("count".to_owned(), ParamValue::UInt(2))]
        );
        assert_eq!(got[0].severity, Severity::Warning);
        assert_eq!(got[1].severity, Severity::Info);
    }

    #[test]
    fn cleanup_messages_name_their_cause() {
        let ws = Workspace::temporary().unwrap();
        let report = CleanupReport {
            refused: vec!["a".into()],
            unreadable: vec!["b".into(), "c".into()],
            failed: vec!["d".into(), "e".into(), "f".into()],
            unsafe_dirs: vec!["/w".into()],
            ..CleanupReport::default()
        };
        let got: Vec<LifecycleMessage> = startup(&ws, Some(&report));
        let unsafe_dir = LifecycleMessage {
            seq: 0,
            severity: Severity::Warning,
            message: MsgRef::with(
                messages::LIFECYCLE_CLEANUP_UNSAFE,
                vec![("dir", ParamValue::Text("/w".to_owned()))],
            ),
        };
        let counted = |id: &'static str, n| LifecycleMessage {
            seq: 0,
            severity: Severity::Warning,
            message: MsgRef::with(
                ma_core::MsgDef {
                    id,
                    params: &["count"],
                },
                vec![("count", ParamValue::UInt(n))],
            ),
        };
        assert_eq!(
            got,
            vec![
                unsafe_dir,
                counted("lifecycle-cleanup-refused", 1),
                counted("lifecycle-cleanup-unreadable", 2),
                counted("lifecycle-cleanup-failed", 3),
            ]
        );
    }

    #[test]
    fn search_rebuild_causes_are_named() {
        use ma_store::StoreError;
        let cause = |e: &StoreError| match search_rebuild_failed(e).message.params.as_slice() {
            [(k, ParamValue::Text(c))] if k == "cause" => c.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(
            cause(&StoreError::Io(std::io::ErrorKind::Other.into())),
            "io"
        );
        assert_eq!(cause(&StoreError::SearchUnavailable), "store");
        assert_eq!(cause(&StoreError::WriterStopped), "cancelled");
        assert_eq!(cause(&StoreError::FrameIndexOverflow), "internal");
    }
}
