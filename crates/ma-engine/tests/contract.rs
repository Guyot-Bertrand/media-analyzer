//! Socle du contrat : TypeScript généré à jour, forme JSON des types, messages catalogués.

mod common;

use std::collections::BTreeSet;
use std::path::PathBuf;

use ma_core::Indicator;
use ma_engine::api::{
    AnalysisKind, Answer, ApiError, ArrivalSource, AudioCodecName, Event, FamilyName, FrameIndex,
    IoKind, JobId, JobInfo, JobKind, JobState, JobStep, MsgRef, NotDecodableReason, NotReadyReason,
    ParamValue, Priority, Reply, ReportFilter, ReportRow, RequestField, RootInfo, RunRef,
    SessionId, Severity, StreamKindName, TrIndicatorCode, TrackKindName, UnsupportedReason, ts,
};
use ma_engine::messages::MESSAGES;
use serde::Serialize;
use serde::de::DeserializeOwned;
use ts_rs::{Config, TS};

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
            missing: None,
        },
        r#"{"type":"not_decodable","reason":"before_first_rap"}"#,
    );
    round_trip(
        &ApiError::NotDecodable {
            reason: NotDecodableReason::MissingReference,
            missing: Some(25),
        },
        r#"{"type":"not_decodable","reason":"missing_reference","missing":25}"#,
    );
    round_trip(
        &ApiError::NotDecodable {
            reason: NotDecodableReason::AbsentSegment,
            missing: None,
        },
        r#"{"type":"not_decodable","reason":"absent_segment"}"#,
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
                net: None,
            }),
        },
        concat!(
            r#"{"job":4,"session":1,"kind":"transport","priority":"background","state":"running","#,
            r#""progress":0.5,"step":"reading","runs":[{"kind":"tr101290","run":2}],"#,
            r#""error":{"type":"io","kind":"truncated"}}"#
        ),
    );
}

/// RPT.ARRIVAL.01 : ligne marquée (`"arrival_source":"estimated"`) ou sans le champ ; racine d'un
/// TS (188 ou 192 octets) qui dit l'origine de l'heure d'arrivée.
#[ma_trace::covers("RPT.ARRIVAL.01")]
#[test]
fn arrival_source_is_said_for_rows_and_ts_roots() {
    let row = |arrival_source| ReportRow {
        hint: None,
        seq: 3,
        run: 1,
        severity: Severity::Error,
        family: FamilyName::Tr101290,
        sub_family: "p1".to_owned(),
        indicator: Some(TrIndicatorCode::of(Indicator::Pat)),
        tr_priority: Some(TrIndicatorCode::of(Indicator::Pat).priority()),
        frame: None,
        offset: Some(188),
        description: msg("tr-pat-interval"),
        pid: Some(0),
        packet: Some(1),
        program: None,
        arrival: Some(27_000_000),
        cause: None,
        arrival_source,
        segment: None,
        manifest: None,
        box_pos: None,
    };
    let head = concat!(
        r#"{"seq":3,"run":1,"severity":"error","family":"tr101290","sub_family":"p1","#,
        r#""indicator":"1.3","tr_priority":"p1","frame":null,"offset":188,"#,
        r#""description":{"id":"tr-pat-interval","params":[]},"pid":0,"packet":1,"#,
        r#""program":null,"arrival":27000000,"cause":null"#
    );
    round_trip(
        &row(Some(ArrivalSource::Estimated)),
        &format!(r#"{head},"arrival_source":"estimated"}}"#),
    );
    round_trip(&row(None), &format!("{head}}}"));
    for packet_size in [188, 192] {
        round_trip(
            &RootInfo::TransportStream {
                packet_size,
                arrival: ArrivalSource::Estimated,
            },
            &format!(
                r#"{{"type":"transport_stream","packet_size":{packet_size},"arrival":"estimated"}}"#
            ),
        );
    }
    let decls = ts::declarations();
    assert!(
        decls.contains(r#"export type ArrivalSource = "estimated";"#),
        "{decls}"
    );
    assert!(decls.contains("arrival_source?: ArrivalSource"), "{decls}");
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
        UnsupportedReason::NoReferenceFrame,
        UnsupportedReason::Codec,
        UnsupportedReason::NoSyntax,
        UnsupportedReason::PathNotUtf8,
        UnsupportedReason::NotMp4,
        UnsupportedReason::NotFragment,
        UnsupportedReason::NotCopied,
    ]
    .map(|reason| ApiError::Unsupported { reason })
    .into_iter()
    .chain(
        [
            NotDecodableReason::BeforeFirstRap,
            NotDecodableReason::LeadingOfFirstRap,
            NotDecodableReason::BrokenLink,
            NotDecodableReason::OutOfRange,
            NotDecodableReason::StartLost,
            NotDecodableReason::MissingReference,
            NotDecodableReason::AbsentSegment,
        ]
        .map(|reason| ApiError::NotDecodable {
            reason,
            missing: None,
        }),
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
            net: None,
        },
        ApiError::Io {
            kind: IoKind::Modified,
            net: None,
        },
        ApiError::Io {
            kind: IoKind::Discarded,
            net: None,
        },
        ApiError::Io {
            kind: IoKind::NotFound,
            net: None,
        },
        ApiError::Io {
            kind: IoKind::AccessDenied,
            net: None,
        },
        ApiError::Io {
            kind: IoKind::Other,
            net: None,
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
        ApiError::InitIncompatible {
            message: carried.clone(),
        },
    ] {
        assert_eq!(error.message(), carried);
    }
}

/// Tous les genres d'E/S ; la correspondance exhaustive casse la compilation à tout ajout.
fn every_io_kind() -> [IoKind; 8] {
    let all = [
        IoKind::Truncated,
        IoKind::Modified,
        IoKind::Discarded,
        IoKind::NotFound,
        IoKind::AccessDenied,
        IoKind::Other,
        IoKind::IsDirectory,
        IoKind::OpenedMedia,
    ];
    for kind in all {
        match kind {
            IoKind::Truncated
            | IoKind::Modified
            | IoKind::Discarded
            | IoKind::NotFound
            | IoKind::AccessDenied
            | IoKind::Other
            | IoKind::IsDirectory
            | IoKind::OpenedMedia => {}
        }
    }
    all
}

/// Tous les paramètres refusables ; même garde.
fn every_request_field() -> [RequestField; 26] {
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
        RequestField::Path,
        RequestField::Url,
        RequestField::Variant,
        RequestField::Rendition,
        RequestField::Segment,
        RequestField::Buckets,
        RequestField::Playlist,
        RequestField::Len,
        RequestField::Download,
        RequestField::Dash,
        RequestField::Sequence,
        RequestField::Audio,
        RequestField::Curves,
        RequestField::Points,
        RequestField::To,
        RequestField::Date,
        RequestField::Folder,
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
            | RequestField::OutHeight
            | RequestField::Path
            | RequestField::Url
            | RequestField::Variant
            | RequestField::Rendition
            | RequestField::Segment
            | RequestField::Buckets
            | RequestField::Playlist
            | RequestField::Len
            | RequestField::Download
            | RequestField::Dash
            | RequestField::Sequence
            | RequestField::Audio
            | RequestField::Curves
            | RequestField::Points
            | RequestField::To
            | RequestField::Date
            | RequestField::Folder => {}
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

/// Instantané des noms du contrat à sa version courante.
fn names_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../contract/v{}-names.txt",
        ma_engine::api::API_VERSION
    ))
}

/// Lignes du contrat gelé (instantané de la version courante).
fn frozen() -> Vec<String> {
    let path = names_path();
    let text = std::fs::read_to_string(&path).unwrap_or_else(|_| {
        panic!(
            "{} absent : MA_BLESS=1 cargo nextest run -p ma-engine contract_only_grows",
            path.display()
        )
    });
    text.lines()
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Garde « ajouts seulement » : chaque ligne typée de l'instantané de la version (créé au gel,
/// ou à la version suivante par `MA_BLESS=1` s'il n'existe pas) existe encore telle quelle dans
/// le contrat courant, et tout champ ajouté à une requête gelée est facultatif.
#[test]
fn contract_only_grows() {
    let path = names_path();
    let current = ts::names();
    if !path.exists() && std::env::var_os("MA_BLESS").is_some_and(|v| v == "1") {
        let mut text = current.join("\n");
        text.push('\n');
        std::fs::write(&path, text).unwrap();
    }
    let broken = ts::breaks(&frozen(), &current);
    assert!(
        broken.is_empty(),
        "rupture du contrat v{} (voir contract/README.md : ajouts seulement, sinon version \
         suivante) :\n{}",
        ma_engine::api::API_VERSION,
        broken.join("\n")
    );
}

/// Contrat courant modifié par `edit` (remplacement d'une ligne, ajout ou retrait).
fn edited(edit: impl FnOnce(&mut Vec<String>)) -> Vec<String> {
    let mut lines = ts::names();
    edit(&mut lines);
    lines
}

fn replace(lines: &mut [String], old: &str, new: &str) {
    let line = lines
        .iter_mut()
        .find(|l| *l == old)
        .unwrap_or_else(|| panic!("{old} absent du contrat"));
    new.clone_into(line);
}

/// La garde refuse un type changé, une borne changée, un nom retiré et un champ obligatoire
/// ajouté à une requête gelée ; elle accepte un champ facultatif, un type et une méthode
/// nouveaux (contrats simulés, le vrai n'est pas touché).
#[test]
fn guard_refuses_changes_and_new_required_request_fields() {
    let base = ts::names();
    assert_eq!(ts::breaks(&base, &base), Vec::<String>::new());
    let page = base
        .iter()
        .find(|l| l.starts_with("const MAX_PAGE = "))
        .expect("borne MAX_PAGE")
        .clone();
    let refused: [(&str, Vec<String>); 9] = [
        (
            "type d'un champ",
            edited(|l| {
                replace(
                    l,
                    "FramesWindowRequest.count: number",
                    "FramesWindowRequest.count: string",
                );
            }),
        ),
        (
            "champ rendu facultatif dans une réponse",
            edited(|l| {
                replace(
                    l,
                    "Session.state: SessionState",
                    "Session.state?: SessionState",
                );
            }),
        ),
        (
            "valeur d'une borne",
            edited(|l| replace(l, &page, "const MAX_PAGE = 1")),
        ),
        (
            "nom retiré",
            edited(|l| l.retain(|x| x != "Severity::error")),
        ),
        (
            "champ obligatoire ajouté à une requête gelée",
            edited(|l| l.push("OpenRequest.extra: number".into())),
        ),
        (
            "champ obligatoire ajouté à un type d'un champ de requête",
            edited(|l| l.push("ViewRect.extra: number".into())),
        ),
        (
            "champ obligatoire ajouté à une variante d'un type de requête",
            edited(|l| l.push("ReportFrom::after.extra: number".into())),
        ),
        (
            "champ obligatoire ajouté à un type atteint de proche en proche (réglages)",
            edited(|l| l.push("VideoSettings.extra: number".into())),
        ),
        (
            "paramètre générique",
            edited(|l| replace(l, "Reply<T>", "Reply<T, U>")),
        ),
    ];
    for (what, current) in refused {
        let broken = ts::breaks(&base, &current);
        assert_eq!(broken.len(), 1, "{what} : {broken:?}");
    }
    let accepted = edited(|l| {
        l.push("OpenRequest.extra?: number | null".into());
        l.push("Session.extra: number".into());
        l.push("NewRequest".into());
        l.push("NewRequest.session: SessionId".into());
        l.push("EngineMethods.new(NewRequest): Answer<null>".into());
        l.push("const NEW_BOUND = 3".into());
        // Variante nouvelle d'un type envoyé, avec un champ obligatoire : un ajout.
        l.push("ReportFrom::around".into());
        l.push("ReportFrom::around.frame: number".into());
    });
    assert_eq!(ts::breaks(&base, &accepted), Vec::<String>::new());
}

/// Les types envoyés se suivent aussi par le corps d'un alias (`Target = Leaf | null`) : un
/// champ obligatoire ajouté à `Leaf` est refusé (contrat simulé, aucun alias de ce genre dans le
/// contrat courant).
#[test]
fn guard_follows_alias_bodies() {
    let frozen: Vec<String> = [
        "EngineMethods.m(MRequest): Answer<null>",
        "MRequest",
        "MRequest.target: Target",
        "Target = Leaf | null",
        "Leaf",
        "Leaf.a: number",
    ]
    .map(str::to_owned)
    .into();
    let mut current = frozen.clone();
    current.push("Leaf.b: number".into());
    assert_eq!(ts::breaks(&frozen, &current).len(), 1);
    current.pop();
    current.push("Leaf.b?: number".into());
    assert_eq!(ts::breaks(&frozen, &current), Vec::<String>::new());
}

#[test]
fn names_cover_types_fields_variants_methods_and_bounds() {
    let names = ts::names();
    for expected in [
        "Session",
        "Session.file: FileInfo | null",
        "SessionId = number",
        "Reply<T>",
        "Answer<T>",
        "Severity::error",
        "Event::session",
        "Event::session.state: SessionState",
        "FrameIndex::pres.pres_idx: number",
        "FramesWindowRequest.pres_idx: number",
        "OpenRequest.format?: FormatChoice | null",
        "TrDashboardRequest.pids?: Array<number>",
        "EngineMethods.frames_window(FramesWindowRequest): Reply<FramesWindow>",
        "EngineByteMethods.frame_pixels(FramePixelsRequest)",
        "const QUERY_BUDGET_MS = 80",
    ] {
        assert!(names.iter().any(|n| n == expected), "{expected} absent");
    }
    // Aucun nom de champ ne vient d'un commentaire ni d'un objet imbriqué.
    assert!(!names.iter().any(|n| n.contains("/*") || n.contains("//")));
}

/// Valeur d'exemple d'un champ obligatoire de la requête `request`, par son nom.
fn example(request: &str, field: &str) -> serde_json::Value {
    use ma_engine::api::{FrameRequest, NavMode, ReportFrom, Settings};
    fn v<T: Serialize>(x: &T) -> serde_json::Value {
        serde_json::to_value(x).unwrap()
    }
    match field {
        "session" | "job" | "ticket" | "seq" | "download" => serde_json::json!(1),
        "video" | "pres_idx" | "decode_idx" | "pid" | "variant" | "rendition" | "segment"
        | "buckets" | "sequence" => serde_json::json!(0),
        "count" | "limit" | "points" | "window_ms" | "out_width" | "out_height" => {
            serde_json::json!(16)
        }
        // Requêtes MP4 (M8b) : chemin d'indices, portée, longueur, segment d'initialisation.
        "path" if request.starts_with("Box") => serde_json::json!([0]),
        "scope" => serde_json::json!({"type": "file"}),
        "len" => serde_json::json!(16),
        "init" => serde_json::json!("/home/demo/init.mp4"),
        // Onglet Boîtes (M8b, Tâche 17b).
        "target" => serde_json::json!({"type": "offset", "offset": 0}),
        "with_message" => serde_json::json!(false),
        "from" if request.starts_with("Box") => serde_json::json!(0),
        "path" => serde_json::json!("ts_ref.ts"),
        "url" => serde_json::json!("http://127.0.0.1:1/master.m3u8"),
        "playlist" => serde_json::json!({"type": "master"}),
        "kinds" => serde_json::json!([]),
        "mode" => v(&NavMode::All),
        "from" if request == "EventsRequest" => serde_json::json!(1),
        "from"
            if request == "SegmentsRequest"
                || request == "SegmentAlignmentRequest"
                || request == "ComputedSegmentsRequest" =>
        {
            serde_json::json!(0)
        }
        "from" => v(&ReportFrom::Start),
        "indicator" => v(&TrIndicatorCode::Continuity),
        "settings" => v(&Settings::default()),
        // Champs obligatoires de `ViewExport` seuls (`lang` facultatif ; `pids` de `tr_summary`
        // facultatif).
        "export" if request == "ExportViewRequest" => serde_json::json!({
            "path": "/tmp/vue.csv",
            "format": "csv",
            "view": {"type": "tr_summary"},
        }),
        // Champ obligatoire de `DiagnosticExport` seul.
        "export" if request == "ExportDiagnosticRequest" => serde_json::json!({
            "path": "/tmp/diagnostic.txt",
        }),
        // Champs obligatoires de `ReportExport` seuls (`filter`, `lang` facultatifs).
        "export" => serde_json::json!({"path": "/tmp/rapport.csv", "format": "csv"}),
        // Téléchargement (M8c).
        "request" if request == "DownloadStartRequest" => serde_json::json!({
            "url": "http://127.0.0.1:1/a.ts",
            "dest": "workspace",
        }),
        // Copie HLS (M8c, Tâche 9c) : `DownloadRequest.hls` reste facultatif (exemple ci-dessus).
        // `audio` facultative.
        "query" => serde_json::json!({
            "video": 256, "curves": ["margin"], "from": 0, "to": 1, "points": 1,
        }),
        "choice" if request == "DownloadDashPlanRequest" => {
            serde_json::json!({"reps": null, "audio": true, "text": false, "images": false})
        }
        "choice" => serde_json::json!({"variants": null, "audio": false, "iframe": false}),
        "dest" => serde_json::json!("workspace"),
        "request" => v(&FrameRequest {
            video: 0,
            pres_idx: 0,
            region: None,
            out_width: 16,
            out_height: 16,
        }),
        other => panic!("valeur d'exemple à ajouter pour le champ « {other} »"),
    }
}

/// Lecteur d'une requête depuis son JSON.
type Parser = fn(serde_json::Value) -> Result<(), String>;

fn parses<T: DeserializeOwned>(v: serde_json::Value) -> Result<(), String> {
    serde_json::from_value::<T>(v)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

macro_rules! request_parsers {
    ($($t:ty),* $(,)?) => {
        vec![$((<$t as TS>::ident(&Config::default()), parses::<$t> as Parser)),*]
    };
}

/// Lecture de chaque requête du contrat.
fn every_request_parser() -> Vec<(String, Parser)> {
    use ma_engine::api::*;
    request_parsers!(
        OpenRequest,
        CloseRequest,
        SessionRequest,
        LifecycleRequest,
        JobsRequest,
        CancelJobRequest,
        JobResultRequest,
        SettingsRequest,
        SetSettingsRequest,
        StructureRequest,
        SelectVideoRequest,
        FramesWindowRequest,
        NavTargetsRequest,
        GotoFrameRequest,
        RequestFrameRequest,
        RequestThumbnailsRequest,
        WaitFrameRequest,
        DecodeModeRequest,
        SyntaxFrameRequest,
        FrameDataRequest,
        SeqStatsRequest,
        VideoSequencesRequest,
        VideoSheetRequest,
        TimingViewRequest,
        TimingSeriesRequest,
        TimingPictureRequest,
        AlignmentRequest,
        StartAnalysisRequest,
        AnalysesRequest,
        ReportPageRequest,
        ReportCountsRequest,
        ReportGroupsRequest,
        ReportOfFrameRequest,
        ReportTargetRequest,
        TrDashboardRequest,
        TrHistogramRequest,
        PcrInfoRequest,
        BitrateStatsRequest,
        BitrateSeriesRequest,
        ExportReportRequest,
        ExportViewRequest,
        ExportDiagnosticRequest,
        OpenUrlRequest,
        AnalyzeVariantRequest,
        AnalyzeRenditionRequest,
        SegmentsRequest,
        SegmentDetailRequest,
        EventsRequest,
        OttMarksRequest,
        ReconstructRequest,
        ManifestTextRequest,
        ManifestCountsRequest,
        VariantsRequest,
        SegmentAlignmentRequest,
        ComputedSegmentsRequest,
        WorkspaceUsageRequest,
        EmptyWorkspaceRequest,
        BoxesRequest,
        BoxDetailRequest,
        BoxBytesRequest,
        Mp4SummaryRequest,
        SetInitSegmentRequest,
        BoxMapRequest,
        InterleaveRequest,
        FragmentTimelineRequest,
        BoxGroupsRequest,
        BoxGotoRequest,
        BoxSearchRequest,
        DownloadStartRequest,
        DownloadCancelRequest,
        DownloadInfoRequest,
        DownloadPlanRequest,
        DownloadDashPlanRequest,
        FramePixelsRequest,
        SyntaxBytesRequest,
    )
}

/// Chaque requête se lit d'un JSON qui ne porte que ses champs obligatoires du TypeScript
/// (`champ:` sans `?`) : un champ facultatif du TypeScript l'est aussi pour serde.
#[test]
fn every_request_parses_from_its_required_fields_only() {
    let parsers = every_request_parser();
    assert_eq!(parsers.len(), ts::methods().count());
    let names = ts::names();
    let mut optional = 0;
    for (name, parse) in parsers {
        let mut json = serde_json::Map::new();
        let prefix = format!("{name}.");
        for line in names.iter().filter_map(|l| l.strip_prefix(&prefix)) {
            let (field, _) = line.split_once(": ").expect("champ typé");
            if field.ends_with('?') {
                optional += 1;
            } else {
                json.insert(field.to_owned(), example(&name, field));
            }
        }
        let json = serde_json::Value::Object(json);
        parse(json.clone()).unwrap_or_else(|e| panic!("{name} depuis {json} : {e}"));
    }
    // Dix depuis `TrHistogramRequest.pids` (Tâche 18, ronde 1), onze depuis
    // `BitrateSeriesRequest.video` (Tâche 19), douze depuis `OpenRequest.remember` (Tâche 21),
    // treize depuis `SetSettingsRequest.expected` (Tâche 22), quatorze depuis
    // `EventsRequest.segment` (M8a, Tâche 14), dix-huit depuis `FragmentTimelineRequest.from_s`
    // et `to_s`, `BoxGroupsRequest.group`, `BoxSearchRequest.kind` (M8b, Tâche 17b),
    // dix-neuf depuis `BoxesRequest.from` (Tâche 17b, tour 1), vingt et un depuis
    // `EventsRequest.order` et `at_seq` (Tâche 19, tour 1), vingt-deux depuis
    // `ManifestTextRequest.original` (M8c, Tâche 9d), vingt-trois depuis
    // `ComputedSegmentsRequest.rendition` (M8d, Tâche 16, tour 1), vingt-cinq depuis
    // `TimingViewRequest.opened` et `TimingPictureRequest.eb_delay` (M8f, Tâche 14), vingt-sept
    // depuis `DownloadPlanRequest.date` et `DownloadDashPlanRequest.date` (M8g, Tâche 9).
    assert_eq!(optional, 27, "champs facultatifs des requêtes");
    // Le filtre du rapport : tous ses champs sont facultatifs, `{}` est le filtre vide.
    assert!(
        names
            .iter()
            .filter(|l| l.starts_with("ReportFilter."))
            .all(|l| l.contains("?: "))
    );
    assert_eq!(
        serde_json::from_str::<ReportFilter>("{}").unwrap(),
        ReportFilter::default()
    );
}

/// Requêtes du contrat et leur réponse, vues du côté Rust : nom de la méthode, type TypeScript de
/// la requête et de la réponse (`None` : octets).
macro_rules! requests {
    (json: $($j:ty),*; bytes: $($b:ty),* $(,)?) => {
        vec![
            $((
                <$j as EngineRequest>::METHOD,
                <$j as TS>::ident(&Config::default()),
                Some(<<$j as EngineRequest>::Response as TS>::name(&Config::default())),
            ),)*
            $((
                <$b as EngineRequest>::METHOD,
                <$b as TS>::ident(&Config::default()),
                None,
            ),)*
        ]
    };
}

/// La table des méthodes est exacte : chaque entrée est une méthode publique d'`Engine` (et
/// chacune de ces méthodes a son entrée), avec la requête et la réponse que la requête appelle.
#[test]
fn method_table_is_exact() {
    use ma_engine::api::*;
    let rust: Vec<(&str, String, Option<String>)> = requests!(
        json: OpenRequest, CloseRequest, SessionRequest, LifecycleRequest, JobsRequest,
        CancelJobRequest, JobResultRequest, SettingsRequest, SetSettingsRequest, StructureRequest,
        SelectVideoRequest, FramesWindowRequest, NavTargetsRequest, GotoFrameRequest,
        RequestFrameRequest, RequestThumbnailsRequest, WaitFrameRequest, DecodeModeRequest,
        SyntaxFrameRequest, FrameDataRequest, SeqStatsRequest, VideoSequencesRequest, VideoSheetRequest,
        TimingViewRequest, TimingSeriesRequest, TimingPictureRequest, AlignmentRequest,
        StartAnalysisRequest, AnalysesRequest, ReportPageRequest, ReportCountsRequest,
        ReportGroupsRequest, ReportOfFrameRequest, ReportTargetRequest, TrDashboardRequest,
        TrHistogramRequest, PcrInfoRequest, BitrateStatsRequest, BitrateSeriesRequest,
        ExportReportRequest, ExportViewRequest, ExportDiagnosticRequest, OpenUrlRequest, AnalyzeVariantRequest,
        AnalyzeRenditionRequest, SegmentsRequest, SegmentDetailRequest, EventsRequest,
        OttMarksRequest, ReconstructRequest, ManifestTextRequest, ManifestCountsRequest,
        VariantsRequest,
        SegmentAlignmentRequest, ComputedSegmentsRequest,
        WorkspaceUsageRequest, EmptyWorkspaceRequest, BoxesRequest,
        BoxDetailRequest, BoxBytesRequest, Mp4SummaryRequest, SetInitSegmentRequest,
        BoxMapRequest, InterleaveRequest, FragmentTimelineRequest, BoxGroupsRequest,
        BoxGotoRequest, BoxSearchRequest, DownloadStartRequest, DownloadCancelRequest,
        DownloadInfoRequest, DownloadPlanRequest, DownloadDashPlanRequest;
        bytes: FramePixelsRequest, SyntaxBytesRequest,
    );
    let table: Vec<(&str, String, Option<String>)> = ts::methods()
        .map(|m| (m.method, (m.request)(), m.response.map(|r| r())))
        .collect();
    assert_eq!(table, rust);
    // Méthodes publiques d'`Engine` (hors démarrage, crochets de test et accès réservés au
    // binaire : `custom_workspace`, attendu à l'arrêt, et `sweep_unfinished_downloads`, appelé au
    // lancement, ne sont pas des méthodes du contrat).
    let source = include_str!("../src/engine.rs");
    let engine: BTreeSet<&str> = source
        .lines()
        .filter_map(|l| l.strip_prefix("    pub fn "))
        .filter_map(|l| l.split(['(', '<']).next())
        .filter(|n| !["start", "custom_workspace", "sweep_unfinished_downloads"].contains(n))
        .filter(|n| !n.starts_with("test_"))
        .collect();
    let listed: BTreeSet<&str> = table.iter().map(|(m, _, _)| *m).collect();
    assert_eq!(listed.len(), table.len(), "méthode listée deux fois");
    assert_eq!(listed, engine);
    // Chaque requête est déclarée dans le TypeScript.
    let decls = ts::declarations();
    for (_, request, _) in &table {
        assert!(
            decls.contains(&format!("export type {request} = ")),
            "{request}"
        );
    }
}

/// Bornes exportées : présentes dans le TypeScript avec la valeur des constantes du moteur.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "table des bornes, une ligne par borne"
)]
fn bounds_are_exported_with_their_values() {
    use ma_engine::api as box_api;
    let expected: [(&str, u64); 48] = [
        (
            "SETTINGS_VERSION",
            u64::from(ma_engine::api::SETTINGS_VERSION),
        ),
        ("MAX_PAGE", u64::from(ma_engine::api::MAX_PAGE)),
        (
            "MAX_COMPUTED_PAGE",
            u64::from(ma_engine::api::MAX_COMPUTED_PAGE),
        ),
        ("MAX_GROUPS", u64::from(ma_engine::api::MAX_GROUPS)),
        ("EXPORT_PAGE", u64::from(ma_engine::api::EXPORT_PAGE)),
        ("DIAG_FIRST_PACKETS", 500),
        ("DIAG_AROUND_PACKETS", 200),
        ("DIAG_MAX_BYTES", 4 << 20),
        ("MAX_WINDOW", u64::from(ma_engine::MAX_WINDOW)),
        ("MAX_THUMBNAILS", ma_engine::MAX_THUMBNAILS as u64),
        ("MAX_DETAILED_UNITS", ma_es::MAX_DETAILED_UNITS as u64),
        ("HIST_BUCKETS", u64::from(ma_store::HIST_BUCKETS)),
        ("MAX_PCR_POINTS", u64::from(ma_store::MAX_PCR_POINTS)),
        ("MAX_SERIES_POINTS", u64::from(ma_store::MAX_SERIES_POINTS)),
        ("LIFECYCLE_CAP", ma_engine::lifecycle::LIFECYCLE_CAP as u64),
        (
            "QUERY_BUDGET_MS",
            u64::try_from(ma_engine::QUERY_BUDGET.as_millis()).unwrap(),
        ),
        ("JUMP_GOPS_MIN", 1),
        ("JUMP_GOPS_MAX", 4),
        ("MEAN_RATE_WINDOW_S_MIN", 1),
        ("MEAN_RATE_WINDOW_S_MAX", 600),
        ("CONNECT_TIMEOUT_MS_MIN", 100),
        ("CONNECT_TIMEOUT_MS_MAX", 60_000),
        ("CONNECT_TIMEOUT_MS_DEFAULT", 3000),
        ("READ_TIMEOUT_MS_MIN", 500),
        ("READ_TIMEOUT_MS_MAX", 120_000),
        ("READ_TIMEOUT_MS_DEFAULT", 10_000),
        ("RETRIES_MAX", 5),
        ("RETRIES_DEFAULT", 2),
        ("MAX_SIZE_MIB_MIN", 1024),
        ("MAX_SIZE_MIB_MAX", 1_048_576),
        ("MAX_SIZE_MIB_DEFAULT", 20_480),
        ("ALIGN_TOLERANCE_MS_MAX", 1000),
        ("BITRATE_TOLERANCE_PCT_MIN", 1),
        ("BITRATE_TOLERANCE_PCT_MAX", 100),
        ("BITRATE_TOLERANCE_PCT_DEFAULT", 10),
        ("DRIFT_THRESHOLD_MS_MAX", 1000),
        ("DRIFT_THRESHOLD_MS_DEFAULT", 40),
        ("MAX_CURVE_POINTS", 4096),
        ("MAX_LISTED_EPISODES", 2000),
        ("MAX_BOX_PAGE", u64::from(ma_engine::api::MAX_BOX_PAGE)),
        (
            "MAX_BOX_ENTRIES",
            u64::from(ma_engine::api::MAX_BOX_ENTRIES),
        ),
        (
            "MAX_BOX_BYTES_PAGE",
            u64::from(ma_engine::api::MAX_BOX_BYTES_PAGE),
        ),
        ("INTERLEAVE_SLICE_S", 30),
        (
            "MAX_INTERLEAVE_SLICES",
            u64::from(box_api::MAX_INTERLEAVE_SLICES),
        ),
        (
            "MAX_TIMELINE_BLOCKS",
            u64::from(box_api::MAX_TIMELINE_BLOCKS),
        ),
        ("BOX_GROUP_COUNT", u64::from(box_api::BOX_GROUP_COUNT)),
        ("MAX_SEARCH_HITS", u64::from(box_api::MAX_SEARCH_HITS)),
        ("SEARCH_PAGE", u64::from(box_api::SEARCH_PAGE)),
    ];
    let names: Vec<&str> = ts::BOUNDS.iter().map(|b| b.name).collect();
    assert_eq!(names, expected.map(|(n, _)| n));
    let decls = ts::declarations();
    for (name, value) in expected {
        assert!(
            decls.contains(&format!("export const {name} = {value};")),
            "{name} = {value} absent du TypeScript"
        );
    }
    // Les bornes des réglages sont celles que le moteur applique (`settings-clamped`).
    let mut s = ma_engine::api::Settings::default();
    s.video.jump_gops = 9;
    s.tr101290.mean_rate_window_s = 0;
    let t = common::engine_with_ffmpeg();
    let kept = t.set_settings(s).unwrap();
    assert_eq!(u64::from(kept.video.jump_gops), 4);
    assert_eq!(u64::from(kept.tr101290.mean_rate_window_s), 1);
    // Défauts exportés : ceux des sections absentes du moteur.
    let n = ma_engine::api::NetworkSettings::default();
    assert_eq!(
        (n.connect_timeout_ms, n.read_timeout_ms, n.retries),
        (3000, 10_000, 2)
    );
    assert_eq!(
        ma_engine::api::WorkspaceSettings::default().max_size_mib,
        20_480
    );
    // Bornes du réseau, de l'espace de travail et de l'OTT appliquées par le moteur.
    let s = ma_engine::api::Settings {
        network: Some(ma_engine::api::NetworkSettings {
            connect_timeout_ms: 1,
            read_timeout_ms: 1_000_000,
            retries: 9,
            ..n
        }),
        workspace: Some(ma_engine::api::WorkspaceSettings { max_size_mib: 1 }),
        ott: Some(ma_engine::api::OttSettings {
            reconstruct: true,
            align_tolerance_ms: 5000,
        }),
        ..Default::default()
    };
    let kept = t.set_settings(s).unwrap();
    let kn = kept.network.unwrap();
    assert_eq!(
        (kn.connect_timeout_ms, kn.read_timeout_ms, kn.retries),
        (100, 120_000, 5)
    );
    assert_eq!(kept.workspace.unwrap().max_size_mib, 1024);
    assert_eq!(kept.ott.unwrap().align_tolerance_ms, 1000);
}
