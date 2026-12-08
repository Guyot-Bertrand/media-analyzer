//! Socle du contrat : TypeScript généré à jour, forme JSON des types, messages catalogués.

use std::collections::BTreeSet;
use std::path::PathBuf;

use ma_engine::api::{
    AnalysisKind, Answer, ApiError, Event, IoKind, JobId, JobInfo, JobKind, JobState, JobStep,
    MsgRef, NotReadyReason, ParamValue, Priority, Reply, RunRef, SessionId, Severity, ts,
};
use ma_engine::messages::MESSAGES;
use serde::Serialize;
use serde::de::DeserializeOwned;

fn contract_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../contract/engine-api.ts")
}

#[test]
fn contract_ts_is_fresh() {
    let generated = ts::declarations();
    let path = contract_path();
    if std::env::var_os("MA_BLESS").is_some_and(|v| v == "1") {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &generated).unwrap();
    }
    let on_disk = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        on_disk == generated,
        "contrat périmé : MA_BLESS=1 cargo nextest run -p ma-engine contract_ts_is_fresh"
    );
}

#[test]
fn every_dependency_is_listed() {
    let listed: BTreeSet<String> = ts::TYPES.iter().map(|t| (t.name)()).collect();
    assert_eq!(listed.len(), ts::TYPES.len(), "type listé deux fois");
    for entry in ts::TYPES {
        for dep in (entry.dependencies)() {
            assert!(
                listed.contains(&dep),
                "{} dépend de {dep}, absent de ts::TYPES",
                (entry.name)()
            );
        }
    }
}

#[test]
fn no_bigint_in_the_contract() {
    assert!(!ts::declarations().contains("bigint"));
}

/// Sérialise, compare au JSON attendu, relit et compare à la valeur de départ.
fn round_trip<T>(value: &T, expected: &str)
where
    T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug,
{
    let json = serde_json::to_string(value).unwrap();
    assert_eq!(json, expected);
    let back: T = serde_json::from_str(&json).unwrap();
    assert_eq!(&back, value);
}

#[test]
fn json_round_trip_of_each_base_type() {
    round_trip(
        &ApiError::UnknownFrame {
            video: 256,
            index: 7,
        },
        r#"{"type":"unknown_frame","video":256,"index":7}"#,
    );
    round_trip(
        &Reply::<u32>::Deferred {
            session: SessionId(1),
            job: JobId(3),
        },
        r#"{"type":"deferred","session":1,"job":3}"#,
    );
    round_trip(
        &Reply::<u32>::Ready {
            session: SessionId(1),
            value: 5,
        },
        r#"{"type":"ready","session":1,"value":5}"#,
    );
    round_trip(
        &Answer {
            session: SessionId(2),
            value: 7u32,
        },
        r#"{"session":2,"value":7}"#,
    );
    round_trip(&Event::Resync, r#"{"type":"resync"}"#);
    round_trip(&Severity::Warning, r#""warning""#);
    round_trip(
        &JobInfo {
            id: JobId(4),
            session: SessionId(1),
            kind: JobKind::Transport,
            priority: Priority::Background,
            state: JobState::Running,
            progress: Some(0.5),
            step: Some(JobStep::Reading),
            runs: vec![RunRef {
                kind: AnalysisKind::Tr,
                run: 2,
            }],
            error: Some(ApiError::Io {
                kind: IoKind::Truncated,
            }),
        },
        concat!(
            r#"{"id":4,"session":1,"kind":"transport","priority":"background","state":"running","#,
            r#""progress":0.5,"step":"reading","runs":[{"kind":"tr","run":2}],"#,
            r#""error":{"type":"io","kind":"truncated"}}"#
        ),
    );
}

#[test]
fn msg_ref_params_round_trip() {
    let msg = MsgRef {
        id: "api-unknown-frame".to_owned(),
        params: vec![
            ("a".to_owned(), ParamValue::Int(-3)),
            ("b".to_owned(), ParamValue::UInt(5)),
            ("c".to_owned(), ParamValue::Pid(256)),
            ("d".to_owned(), ParamValue::Text("a b".to_owned())),
        ],
    };
    round_trip(
        &msg,
        concat!(
            r#"{"id":"api-unknown-frame","params":[["a",{"type":"int","value":-3}],"#,
            r#"["b",{"type":"uint","value":5}],["c",{"type":"pid","value":256}],"#,
            r#"["d",{"type":"text","value":"a b"}]]}"#
        ),
    );
}

#[test]
fn unit_enums_are_strings() {
    let decls = ts::declarations();
    assert!(
        decls.contains(r#"export type Severity = "error" | "warning" | "info";"#),
        "{decls}"
    );
    // Une union dont chaque membre n'est qu'une étiquette (`{ "type": "x" }`) est une énumération
    // toute unitaire écrite en objets : elle doit être une union de chaînes.
    for entry in ts::TYPES {
        // Étiquetée dès sa création : chaque requête différable lui ajoute une variante qui porte
        // `value` (Tâches 12 à 17).
        if (entry.name)() == "JobResult" {
            continue;
        }
        let decl = (entry.decl)();
        let Some((_, body)) = decl.split_once(" = ") else {
            continue;
        };
        let only_tags = body.trim_end_matches(';').split(" | ").all(|member| {
            member
                .strip_prefix(r#"{ "type": ""#)
                .and_then(|rest| rest.strip_suffix(r#"" }"#))
                .is_some_and(|tag| !tag.contains('"'))
        });
        assert!(
            !only_tags,
            "{} : énumération unitaire écrite en objets : {decl}",
            (entry.name)()
        );
    }
}

fn msg(id: &str) -> MsgRef {
    MsgRef {
        id: id.to_owned(),
        params: Vec::new(),
    }
}

#[test]
fn errors_have_a_catalogued_message() {
    let ids: BTreeSet<&str> = MESSAGES.iter().map(|m| m.id).collect();
    let own = [
        ApiError::NoSession,
        ApiError::SessionClosed {
            session: SessionId(1),
        },
        ApiError::NotReady {
            reason: NotReadyReason::JobRunning,
        },
        ApiError::UnknownVideo { video: 2 },
        ApiError::UnknownFrame { video: 2, index: 9 },
        ApiError::UnknownJob { job: JobId(5) },
        ApiError::InvalidRequest {
            field: "limit".to_owned(),
        },
        ApiError::Cancelled,
        ApiError::Io {
            kind: IoKind::Truncated,
        },
        ApiError::Io {
            kind: IoKind::Modified,
        },
        ApiError::Io {
            kind: IoKind::Discarded,
        },
        ApiError::Io {
            kind: IoKind::NotFound,
        },
        ApiError::Io {
            kind: IoKind::AccessDenied,
        },
        ApiError::Io {
            kind: IoKind::Other,
        },
        ApiError::Unsupported,
        ApiError::Internal {
            message: msg("api-internal"),
        },
    ];
    for error in &own {
        let m = error.message();
        assert!(
            ids.contains(m.id.as_str()),
            "{error:?} : {} non catalogué",
            m.id
        );
    }
    // Paramètres nommés comme dans le catalogue.
    let frame = ApiError::UnknownFrame { video: 2, index: 9 }.message();
    assert_eq!(
        frame.params,
        vec![
            ("video".to_owned(), ParamValue::UInt(2)),
            ("index".to_owned(), ParamValue::UInt(9)),
        ]
    );
    // Les variantes qui portent le message d'une crate du dessous le rendent tel quel.
    let carried = MsgRef {
        id: "open-workspace".to_owned(),
        params: vec![("x".to_owned(), ParamValue::UInt(1))],
    };
    for error in [
        ApiError::Decode {
            message: carried.clone(),
        },
        ApiError::Workspace {
            message: carried.clone(),
        },
    ] {
        assert_eq!(error.message(), carried);
    }
}
