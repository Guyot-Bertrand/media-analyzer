//! Socle du contrat : TypeScript généré à jour, forme JSON des types, messages catalogués.

use std::collections::BTreeSet;
use std::path::PathBuf;

use ma_core::Indicator;
use ma_engine::api::{
    AnalysisKind, Answer, ApiError, AudioCodecName, Event, FrameIndex, IoKind, JobId, JobInfo,
    JobKind, JobState, JobStep, MsgRef, NotDecodableReason, NotReadyReason, ParamValue, Priority,
    Reply, ReportFilter, RequestField, RunRef, SessionId, Severity, StreamKindName,
    TrIndicatorCode, TrackKindName, UnsupportedReason, ts,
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
            frame: FrameIndex::Decode { decode_idx: 7 },
        },
        r#"{"type":"unknown_frame","video":256,"frame":{"order":"decode","decode_idx":7}}"#,
    );
    round_trip(
        &ApiError::UnknownFrame {
            video: 256,
            frame: FrameIndex::Pres { pres_idx: 3 },
        },
        r#"{"type":"unknown_frame","video":256,"frame":{"order":"pres","pres_idx":3}}"#,
    );
    round_trip(
        &ApiError::Unsupported {
            reason: UnsupportedReason::NoTransport,
        },
        r#"{"type":"unsupported","reason":"no_transport"}"#,
    );
    round_trip(
        &ApiError::NotDecodable {
            reason: NotDecodableReason::BeforeFirstRap,
        },
        r#"{"type":"not_decodable","reason":"before_first_rap"}"#,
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
            job: JobId(4),
            session: SessionId(1),
            kind: JobKind::Transport,
            priority: Priority::Background,
            state: JobState::Running,
            progress: Some(0.5),
            step: Some(JobStep::Reading),
            runs: vec![RunRef {
                kind: AnalysisKind::Tr101290,
                run: 2,
            }],
            error: Some(ApiError::Io {
                kind: IoKind::Truncated,
            }),
        },
        concat!(
            r#"{"job":4,"session":1,"kind":"transport","priority":"background","state":"running","#,
            r#""progress":0.5,"step":"reading","runs":[{"kind":"tr101290","run":2}],"#,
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
fn audio_has_one_tagged_form_and_filters_default_their_fields() {
    // Même forme pour l'arbre de structure et l'alignement ; `ac4` dans le seul jeu de codecs.
    round_trip(
        &StreamKindName::Audio {
            codec: Some(AudioCodecName::Ac4),
        },
        r#"{"type":"audio","codec":"ac4"}"#,
    );
    round_trip(
        &TrackKindName::Audio {
            codec: Some(AudioCodecName::AacAdts),
        },
        r#"{"type":"audio","codec":"aac_adts"}"#,
    );
    round_trip(&StreamKindName::Video, r#"{"type":"video"}"#);
    // Filtre du rapport : champ absent ⇒ valeur par défaut.
    let empty: ReportFilter = serde_json::from_str("{}").unwrap();
    assert_eq!(empty, ReportFilter::default());
    let errors: ReportFilter = serde_json::from_str(r#"{"severities":["error"]}"#).unwrap();
    assert_eq!(errors.severities, vec![Severity::Error]);
    assert!(errors.families.is_empty() && errors.text.is_none());
}

#[test]
fn closed_sets_are_string_unions() {
    // Codes d'indicateur : le code normatif, dans les deux sens, et une union en TypeScript.
    for (code, i) in TrIndicatorCode::ALL.into_iter().zip(Indicator::ALL) {
        assert_eq!(TrIndicatorCode::of(i), code);
        assert_eq!(code.indicator(), i);
        let json = serde_json::to_string(&code).unwrap();
        assert_eq!(json, format!("\"{}\"", i.code()));
        assert_eq!(
            serde_json::from_str::<TrIndicatorCode>(&json).unwrap(),
            code
        );
        let priority = if i.priority() == 1 {
            "\"p1\""
        } else {
            "\"p2\""
        };
        assert_eq!(serde_json::to_string(&code.priority()).unwrap(), priority);
    }
    assert!(serde_json::from_str::<TrIndicatorCode>("\"9.9\"").is_err());
    // Paramètre refusé : son nom est celui du JSON.
    for field in [
        RequestField::Count,
        RequestField::Kinds,
        RequestField::Limit,
        RequestField::PresIdx,
        RequestField::Region,
        RequestField::Ticket,
        RequestField::Tr101290,
        RequestField::OutWidth,
        RequestField::OutHeight,
    ] {
        let json = serde_json::to_string(&field).unwrap();
        assert_eq!(json, format!("\"{}\"", field.name()));
    }
    let ts = ts::declarations();
    for union in [
        "type TrIndicatorCode = \"1.1\" | \"1.2\"",
        "type TrPriority = \"p1\" | \"p2\"",
        "type RequestField = \"count\" | \"kinds\"",
        "type AnalysisKind = \"tr101290\" | \"bitrate\" | \"syntax\"",
    ] {
        assert!(ts.contains(union), "{union}");
    }
}

#[test]
fn each_reason_has_its_own_catalogued_message() {
    let ids: BTreeSet<&str> = MESSAGES.iter().map(|m| m.id).collect();
    let errors: Vec<ApiError> = [
        UnsupportedReason::EmptyFile,
        UnsupportedReason::Unrecognized,
        UnsupportedReason::NoVideo,
        UnsupportedReason::NoTransport,
        UnsupportedReason::NotReferenceVideo,
        UnsupportedReason::Codec,
        UnsupportedReason::NoSyntax,
        UnsupportedReason::PathNotUtf8,
    ]
    .map(|reason| ApiError::Unsupported { reason })
    .into_iter()
    .chain(
        [
            NotDecodableReason::BeforeFirstRap,
            NotDecodableReason::LeadingOfFirstRap,
            NotDecodableReason::BrokenLink,
            NotDecodableReason::OutOfRange,
        ]
        .map(|reason| ApiError::NotDecodable { reason }),
    )
    .collect();
    let distinct: BTreeSet<String> = errors.iter().map(|e| e.message().id).collect();
    assert_eq!(distinct.len(), errors.len(), "une raison, un message");
    for id in &distinct {
        assert!(ids.contains(id.as_str()), "{id} non catalogué");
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
        ApiError::UnknownFrame {
            video: 2,
            frame: FrameIndex::Pres { pres_idx: 9 },
        },
        ApiError::UnknownJob { job: JobId(5) },
        ApiError::InvalidRequest {
            field: RequestField::Limit,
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
    let frame = |frame| ApiError::UnknownFrame { video: 2, frame }.message().params;
    let params = |index, order: &str| {
        vec![
            ("video".to_owned(), ParamValue::UInt(2)),
            ("index".to_owned(), ParamValue::UInt(index)),
            ("order".to_owned(), ParamValue::Text(order.to_owned())),
        ]
    };
    assert_eq!(frame(FrameIndex::Pres { pres_idx: 9 }), params(9, "pres"));
    assert_eq!(
        frame(FrameIndex::Decode { decode_idx: 4 }),
        params(4, "decode")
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

/// Tous les genres d'E/S ; la correspondance exhaustive casse la compilation à tout ajout.
fn every_io_kind() -> [IoKind; 6] {
    let all = [
        IoKind::Truncated,
        IoKind::Modified,
        IoKind::Discarded,
        IoKind::NotFound,
        IoKind::AccessDenied,
        IoKind::Other,
    ];
    for kind in all {
        match kind {
            IoKind::Truncated
            | IoKind::Modified
            | IoKind::Discarded
            | IoKind::NotFound
            | IoKind::AccessDenied
            | IoKind::Other => {}
        }
    }
    all
}

/// Tous les paramètres refusables ; même garde.
fn every_request_field() -> [RequestField; 9] {
    let all = [
        RequestField::Count,
        RequestField::Kinds,
        RequestField::Limit,
        RequestField::PresIdx,
        RequestField::Region,
        RequestField::Ticket,
        RequestField::Tr101290,
        RequestField::OutWidth,
        RequestField::OutHeight,
    ];
    for field in all {
        match field {
            RequestField::Count
            | RequestField::Kinds
            | RequestField::Limit
            | RequestField::PresIdx
            | RequestField::Region
            | RequestField::Ticket
            | RequestField::Tr101290
            | RequestField::OutWidth
            | RequestField::OutHeight => {}
        }
    }
    all
}

/// `name()` (paramètre des messages Fluent) est le nom serde de chaque variante.
#[test]
fn names_are_the_serde_names() {
    for kind in every_io_kind() {
        let json = serde_json::to_string(&kind).unwrap();
        assert_eq!(json, format!("\"{}\"", kind.name()), "{kind:?}");
    }
    for field in every_request_field() {
        let json = serde_json::to_string(&field).unwrap();
        assert_eq!(json, format!("\"{}\"", field.name()), "{field:?}");
    }
}
