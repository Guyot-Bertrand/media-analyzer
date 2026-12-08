//! Conversions des types internes des crates vers le contrat (`api`), et inversement pour les
//! choix de l'appelant. Aucune conversion ne passe par un texte (`Display` des erreurs internes,
//! en français, jamais repris) : chaque variante devient une variante typée ou un identifiant
//! Fluent.

use ma_core::{AuReadError, Codec, Leading, Message, Param, PictureType, RapKind};
use ma_decode::{
    DecodeError, DecodeErrorKind, DecodeEvent, DecodeMode, FrameError, NotDecodable, PixelLayout,
};
use ma_es::ParamSet;
use ma_io::IoError;
use ma_open::{ForcedFormat, FormatKind, OpenError, RootKind, SyntaxError};
use ma_store::StoreError;

use crate::api::{
    ApiError, CodecName, DecodeModeName, DecodeNotice, FormatChoice, IoKind, LeadingName, MsgRef,
    NotReadyReason, ParamSetName, ParamValue, PictureKind, PixelLayoutName, RapName, RootInfo,
    Severity,
};
use crate::messages;

/// Format imposé par l'appelant, vu de `ma-open`.
pub(crate) fn forced(choice: FormatChoice) -> ForcedFormat {
    match choice {
        FormatChoice::Ts => ForcedFormat::Ts,
        FormatChoice::H264 => ForcedFormat::RawEs(Codec::H264),
        FormatChoice::Hevc => ForcedFormat::RawEs(Codec::Hevc),
        FormatChoice::Mpeg2 => ForcedFormat::RawEs(Codec::Mpeg2),
    }
}

/// Format à proposer pour un format détecté ; `None` pour un format qui ne s'impose pas.
pub(crate) fn suggested(kind: FormatKind) -> Option<FormatChoice> {
    match kind {
        FormatKind::Ts { .. } => Some(FormatChoice::Ts),
        FormatKind::RawEs(codec) => Some(match codec {
            Codec::H264 => FormatChoice::H264,
            Codec::Hevc => FormatChoice::Hevc,
            Codec::Mpeg2 => FormatChoice::Mpeg2,
        }),
        _ => None,
    }
}

pub(crate) fn codec(c: Codec) -> CodecName {
    match c {
        Codec::H264 => CodecName::H264,
        Codec::Hevc => CodecName::Hevc,
        Codec::Mpeg2 => CodecName::Mpeg2,
    }
}

/// Racine de l'arbre du fichier.
pub(crate) fn root(kind: FormatKind) -> RootInfo {
    match kind.root() {
        RootKind::TransportStream { format } => RootInfo::TransportStream {
            packet_size: u16::try_from(format.size()).unwrap_or(u16::MAX),
        },
        RootKind::RawEs { codec: c } => RootInfo::RawEs { codec: codec(c) },
        RootKind::Other(name) => RootInfo::Other {
            name: name.to_owned(),
        },
        // `RootKind` est `#[non_exhaustive]` (M8).
        _ => RootInfo::Other {
            name: String::new(),
        },
    }
}

pub(crate) fn severity(s: ma_core::Severity) -> Severity {
    match s {
        ma_core::Severity::Error => Severity::Error,
        ma_core::Severity::Warning => Severity::Warning,
        ma_core::Severity::Info => Severity::Info,
    }
}

fn param(p: &Param) -> ParamValue {
    match p {
        Param::Int(v) => ParamValue::Int(*v),
        Param::UInt(v) => ParamValue::UInt(*v),
        Param::Pid(v) => ParamValue::Pid(*v),
        Param::Text(v) => ParamValue::Text(v.clone()),
    }
}

/// Message d'une crate du dessous : son identifiant Fluent et ses paramètres.
pub(crate) fn message(m: &Message) -> MsgRef {
    MsgRef {
        id: m.id.to_owned(),
        params: m
            .params
            .iter()
            .map(|(k, v)| ((*k).to_owned(), param(v)))
            .collect(),
    }
}

pub(crate) fn picture(p: PictureType) -> PictureKind {
    match p {
        PictureType::I => PictureKind::I,
        PictureType::P => PictureKind::P,
        PictureType::B => PictureKind::B,
    }
}

pub(crate) fn rap(r: RapKind) -> RapName {
    match r {
        RapKind::None => RapName::None,
        RapKind::Idr => RapName::Idr,
        RapKind::Cra => RapName::Cra,
        RapKind::Bla => RapName::Bla,
        RapKind::Recovery { .. } => RapName::Recovery,
        RapKind::Intra { closed_gop } => RapName::Intra { closed_gop },
    }
}

pub(crate) fn leading(l: Leading) -> LeadingName {
    match l {
        Leading::None => LeadingName::None,
        Leading::Skippable => LeadingName::Skippable,
        Leading::Decodable => LeadingName::Decodable,
    }
}

/// Unités présentes dans `p`, dans l'ordre de [`ParamSetName`].
pub(crate) fn param_sets(p: ParamSet) -> Vec<ParamSetName> {
    [
        (ParamSet::VPS, ParamSetName::Vps),
        (ParamSet::SPS, ParamSetName::Sps),
        (ParamSet::PPS, ParamSetName::Pps),
        (ParamSet::SEI, ParamSetName::Sei),
        (ParamSet::AUD, ParamSetName::Aud),
        (ParamSet::SEQ_HEADER, ParamSetName::SeqHeader),
        (ParamSet::SEQ_EXT, ParamSetName::SeqExt),
        (ParamSet::GOP_HEADER, ParamSetName::GopHeader),
    ]
    .into_iter()
    .filter(|(set, _)| p.contains(*set))
    .map(|(_, name)| name)
    .collect()
}

fn io_kind(kind: std::io::ErrorKind) -> IoKind {
    match kind {
        std::io::ErrorKind::NotFound => IoKind::NotFound,
        std::io::ErrorKind::PermissionDenied => IoKind::AccessDenied,
        _ => IoKind::Other,
    }
}

pub(crate) fn io_error(e: &IoError) -> ApiError {
    let kind = match e {
        IoError::Truncated { .. } => IoKind::Truncated,
        IoError::Modified => IoKind::Modified,
        IoError::InvalidData(_) => IoKind::Other,
        IoError::Os(e) => io_kind(e.kind()),
    };
    ApiError::Io { kind }
}

/// Échec de la lecture d'une AU (`AuSource::read_au`), par variante (son texte, en français,
/// n'est jamais repris).
pub(crate) fn au_read_error(e: &AuReadError) -> ApiError {
    let kind = match e {
        AuReadError::Truncated { .. } => IoKind::Truncated,
        AuReadError::Modified => IoKind::Modified,
        AuReadError::Discarded => IoKind::Discarded,
        AuReadError::Other { kind, .. } => io_kind(*kind),
    };
    ApiError::Io { kind }
}

/// Échec d'une requête de syntaxe sur l'image `index` (ordre de décodage) de la piste `video`.
#[cfg_attr(not(test), expect(dead_code, reason = "branché par T14/T15"))]
pub(crate) fn syntax_error(e: &SyntaxError, video: u32, index: u32) -> ApiError {
    match e {
        SyntaxError::UnknownFrame => ApiError::UnknownFrame { video, index },
        SyntaxError::NotCommitted => ApiError::NotReady {
            reason: NotReadyReason::NotCommitted,
        },
        SyntaxError::Cancelled => ApiError::Cancelled,
        SyntaxError::Read(e) => au_read_error(e),
        SyntaxError::Store(e) => store_error(e),
    }
}

/// Mode de décodage effectif.
pub(crate) fn decode_mode(m: DecodeMode) -> DecodeModeName {
    match m {
        DecodeMode::Unknown => DecodeModeName::Unknown,
        DecodeMode::Hardware => DecodeModeName::Hardware,
        DecodeMode::Software => DecodeModeName::Software,
    }
}

pub(crate) fn pixel_layout(l: PixelLayout) -> PixelLayoutName {
    match l {
        PixelLayout::Planar8 => PixelLayoutName::Planar8,
        PixelLayout::Planar10 => PixelLayoutName::Planar10,
        PixelLayout::SemiPlanar8 => PixelLayoutName::SemiPlanar8,
        PixelLayout::SemiPlanar10 => PixelLayoutName::SemiPlanar10,
    }
}

fn not_decodable(r: NotDecodable) -> &'static str {
    match r {
        NotDecodable::BeforeFirstRap => "before_first_rap",
        NotDecodable::LeadingOfFirstRap => "leading_of_first_rap",
        NotDecodable::BrokenLink => "broken_link",
        NotDecodable::OutOfRange => "out_of_range",
    }
}

/// Échec d'une demande d'image de la piste `video`, par variante (le texte du décodeur n'est
/// jamais repris).
pub(crate) fn frame_error(e: &FrameError, video: u32) -> ApiError {
    let decode = |message| ApiError::Decode { message };
    match e {
        FrameError::Io(e) => au_read_error(e),
        FrameError::OutOfRange { pres_idx, .. } => ApiError::UnknownFrame {
            video,
            index: *pres_idx,
        },
        FrameError::Preempted => ApiError::Cancelled,
        FrameError::Viewport(_) => ApiError::InvalidRequest {
            field: "region".to_owned(),
        },
        FrameError::NotDecodable { reason, .. } => decode(MsgRef::with(
            messages::DECODE_NOT_DECODABLE,
            vec![(
                "reason",
                ParamValue::Text(not_decodable(*reason).to_owned()),
            )],
        )),
        FrameError::Decoder(_) => decode(MsgRef::plain(messages::DECODE_FAILED)),
        FrameError::DuplicatePts { .. } | FrameError::DuplicateKey { .. } => {
            decode(MsgRef::plain(messages::DECODE_AMBIGUOUS))
        }
    }
}

/// Échec de l'ouverture du décodeur (`Navigator::new`) : codec ou profil non pris en charge,
/// sinon `decode-failed` (le texte du décodeur n'est jamais repris).
pub(crate) fn decoder_open_error(e: &DecodeError) -> ApiError {
    match e.kind {
        DecodeErrorKind::Unsupported => ApiError::Unsupported,
        DecodeErrorKind::InvalidData
        | DecodeErrorKind::Gpu
        | DecodeErrorKind::Device
        | DecodeErrorKind::Internal => ApiError::Decode {
            message: MsgRef::plain(messages::DECODE_FAILED),
        },
    }
}

/// Événements d'un relevé de `FrameService::take_events` : le repli logiciel tel quel (le texte
/// du décodeur n'est qu'un paramètre de `decode-fallback`), les `CorruptAu` regroupés en un seul
/// `CorruptFrames` (`Dropped` ajouté au compte ; `first_decode_idx` absent si aucun `CorruptAu`
/// n'est resté, le compte étant alors fait des seuls jetés).
pub(crate) fn decode_notices(events: Vec<DecodeEvent>) -> Vec<DecodeNotice> {
    let mut out = Vec::new();
    let mut count = 0_u32;
    let mut first = None;
    for e in events {
        match e {
            DecodeEvent::FellBackToSoftware { reason, at_pres } => {
                out.push(DecodeNotice::FellBackToSoftware {
                    at_pres,
                    reason: MsgRef::with(
                        messages::DECODE_FALLBACK,
                        vec![("detail", ParamValue::Text(reason))],
                    ),
                });
            }
            DecodeEvent::CorruptAu { decode_idx, .. } => {
                count = count.saturating_add(1);
                first.get_or_insert(decode_idx);
            }
            DecodeEvent::Dropped { count: n } => count = count.saturating_add(n),
        }
    }
    if count > 0 {
        out.push(DecodeNotice::CorruptFrames {
            count,
            first_decode_idx: first,
        });
    }
    out
}

fn internal() -> ApiError {
    ApiError::Internal {
        message: MsgRef::plain(messages::API_INTERNAL),
    }
}

/// Erreur de la base de travail d'une session.
pub(crate) fn store_error(e: &StoreError) -> ApiError {
    match e {
        StoreError::Discarded => ApiError::Io {
            kind: IoKind::Discarded,
        },
        StoreError::Io(e) => ApiError::Io {
            kind: io_kind(e.kind()),
        },
        StoreError::UnsafeWorkDir(m) => ApiError::Workspace {
            message: message(m),
        },
        _ => internal(),
    }
}

/// Erreur du dossier ou de la création de la base de travail : `Workspace` avec le message du
/// dossier refusé s'il y en a un, sinon le message de `ma-open` (`open-workspace`).
pub(crate) fn workspace_error(e: &StoreError) -> ApiError {
    match e {
        StoreError::UnsafeWorkDir(m) => ApiError::Workspace {
            message: message(m),
        },
        StoreError::Discarded => ApiError::Io {
            kind: IoKind::Discarded,
        },
        _ => ApiError::Workspace {
            message: MsgRef {
                id: OPEN_WORKSPACE.to_owned(),
                params: Vec::new(),
            },
        },
    }
}

/// Identifiant de `OpenError::Workspace` (catalogue de `ma-open`).
const OPEN_WORKSPACE: &str = "open-workspace";

/// Échec d'une ouverture.
pub(crate) fn open_error(e: &OpenError) -> ApiError {
    match e {
        OpenError::NotFound => ApiError::Io {
            kind: IoKind::NotFound,
        },
        OpenError::AccessDenied => ApiError::Io {
            kind: IoKind::AccessDenied,
        },
        OpenError::Empty | OpenError::Unrecognized | OpenError::NoVideo => ApiError::Unsupported,
        OpenError::Io(e) => io_error(e),
        OpenError::Workspace(e) => workspace_error(e),
        OpenError::Abandoned => ApiError::Cancelled,
        OpenError::AnalysisSettings(_) => ApiError::InvalidRequest {
            field: "tr101290".to_owned(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_errors_are_typed() {
        let os = |k| OpenError::Io(IoError::Os(std::io::Error::from(k)));
        let cases = [
            (
                OpenError::NotFound,
                ApiError::Io {
                    kind: IoKind::NotFound,
                },
            ),
            (
                OpenError::AccessDenied,
                ApiError::Io {
                    kind: IoKind::AccessDenied,
                },
            ),
            (OpenError::Empty, ApiError::Unsupported),
            (OpenError::NoVideo, ApiError::Unsupported),
            (OpenError::Abandoned, ApiError::Cancelled),
            (
                OpenError::Io(IoError::Modified),
                ApiError::Io {
                    kind: IoKind::Modified,
                },
            ),
            (
                OpenError::Io(IoError::Truncated {
                    expected_len: 2,
                    actual_len: 1,
                }),
                ApiError::Io {
                    kind: IoKind::Truncated,
                },
            ),
            (
                os(std::io::ErrorKind::PermissionDenied),
                ApiError::Io {
                    kind: IoKind::AccessDenied,
                },
            ),
            (
                os(std::io::ErrorKind::Interrupted),
                ApiError::Io {
                    kind: IoKind::Other,
                },
            ),
            (
                OpenError::Workspace(StoreError::Discarded),
                ApiError::Io {
                    kind: IoKind::Discarded,
                },
            ),
        ];
        for (e, expected) in cases {
            assert_eq!(open_error(&e), expected, "{e:?}");
        }
        let e = OpenError::Workspace(StoreError::WriterStopped);
        assert_eq!(open_error(&e).message().id, e.message_id());
    }

    #[test]
    fn au_read_errors_are_typed_by_variant() {
        let io = |kind| ApiError::Io { kind };
        let other = |k| AuReadError::Other {
            kind: k,
            detail: "détail jamais repris".into(),
        };
        let cases = [
            (
                AuReadError::Truncated {
                    expected_len: 2,
                    actual_len: 1,
                },
                io(IoKind::Truncated),
            ),
            (AuReadError::Modified, io(IoKind::Modified)),
            (AuReadError::Discarded, io(IoKind::Discarded)),
            (other(std::io::ErrorKind::NotFound), io(IoKind::NotFound)),
            (
                other(std::io::ErrorKind::PermissionDenied),
                io(IoKind::AccessDenied),
            ),
            (other(std::io::ErrorKind::InvalidInput), io(IoKind::Other)),
        ];
        for (e, expected) in cases {
            assert_eq!(au_read_error(&e), expected, "{e:?}");
        }
    }

    #[test]
    fn frame_errors_are_typed_without_the_decoder_text() {
        let decode = |def: ma_core::MsgDef, params: Vec<(&str, ParamValue)>| ApiError::Decode {
            message: MsgRef::with(def, params),
        };
        let reason = |r: &str| vec![("reason", ParamValue::Text(r.to_owned()))];
        let cases = [
            (
                FrameError::Io(AuReadError::Modified),
                ApiError::Io {
                    kind: IoKind::Modified,
                },
            ),
            (
                FrameError::OutOfRange {
                    pres_idx: 9,
                    len: 3,
                },
                ApiError::UnknownFrame {
                    video: 0x100,
                    index: 9,
                },
            ),
            (FrameError::Preempted, ApiError::Cancelled),
            (
                FrameError::Viewport(ma_decode::ViewportError::Empty),
                ApiError::InvalidRequest {
                    field: "region".to_owned(),
                },
            ),
            (
                FrameError::NotDecodable {
                    pres_idx: 0,
                    reason: NotDecodable::LeadingOfFirstRap,
                },
                decode(
                    messages::DECODE_NOT_DECODABLE,
                    reason("leading_of_first_rap"),
                ),
            ),
            (
                FrameError::NotDecodable {
                    pres_idx: 0,
                    reason: NotDecodable::BrokenLink,
                },
                decode(messages::DECODE_NOT_DECODABLE, reason("broken_link")),
            ),
            (
                FrameError::Decoder(ma_decode::DecodeError {
                    kind: ma_decode::DecodeErrorKind::InvalidData,
                    detail: "texte jamais repris".into(),
                }),
                decode(messages::DECODE_FAILED, Vec::new()),
            ),
            (
                FrameError::DuplicatePts {
                    pres_idx: 1,
                    pts: 2,
                },
                decode(messages::DECODE_AMBIGUOUS, Vec::new()),
            ),
            (
                FrameError::DuplicateKey { pres_idx: 1 },
                decode(messages::DECODE_AMBIGUOUS, Vec::new()),
            ),
        ];
        for (e, expected) in cases {
            assert_eq!(frame_error(&e, 0x100), expected, "{e:?}");
        }
    }

    #[test]
    fn corrupt_frames_are_grouped_and_the_fallback_carries_its_detail() {
        let notices = decode_notices(vec![
            DecodeEvent::Dropped { count: 3 },
            DecodeEvent::CorruptAu {
                decode_idx: 12,
                detail: "x".into(),
            },
            DecodeEvent::FellBackToSoftware {
                reason: "vaapi: EIO".into(),
                at_pres: Some(4),
            },
            DecodeEvent::CorruptAu {
                decode_idx: 7,
                detail: "y".into(),
            },
        ]);
        assert_eq!(
            notices,
            vec![
                DecodeNotice::FellBackToSoftware {
                    at_pres: Some(4),
                    reason: MsgRef::with(
                        messages::DECODE_FALLBACK,
                        vec![("detail", ParamValue::Text("vaapi: EIO".into()))],
                    ),
                },
                DecodeNotice::CorruptFrames {
                    count: 5,
                    first_decode_idx: Some(12),
                },
            ]
        );
        // Seuls des jetés : comptés, sans première image connue.
        assert_eq!(
            decode_notices(vec![DecodeEvent::Dropped { count: 2 }]),
            vec![DecodeNotice::CorruptFrames {
                count: 2,
                first_decode_idx: None,
            }]
        );
        assert_eq!(decode_notices(Vec::new()), Vec::new());
    }

    #[test]
    fn decoder_open_errors_keep_unsupported() {
        let e = |kind| DecodeError {
            kind,
            detail: "texte jamais repris".into(),
        };
        assert_eq!(
            decoder_open_error(&e(DecodeErrorKind::Unsupported)),
            ApiError::Unsupported
        );
        for kind in [
            DecodeErrorKind::InvalidData,
            DecodeErrorKind::Gpu,
            DecodeErrorKind::Device,
            DecodeErrorKind::Internal,
        ] {
            assert_eq!(
                decoder_open_error(&e(kind)),
                ApiError::Decode {
                    message: MsgRef::plain(messages::DECODE_FAILED)
                }
            );
        }
    }

    #[test]
    fn syntax_errors_are_typed() {
        let cases = [
            (
                SyntaxError::UnknownFrame,
                ApiError::UnknownFrame {
                    video: 0x100,
                    index: 7,
                },
            ),
            (
                SyntaxError::NotCommitted,
                ApiError::NotReady {
                    reason: NotReadyReason::NotCommitted,
                },
            ),
            (SyntaxError::Cancelled, ApiError::Cancelled),
            (
                SyntaxError::Read(AuReadError::Modified),
                ApiError::Io {
                    kind: IoKind::Modified,
                },
            ),
            (
                SyntaxError::Store(StoreError::Discarded),
                ApiError::Io {
                    kind: IoKind::Discarded,
                },
            ),
        ];
        for (e, expected) in cases {
            assert_eq!(syntax_error(&e, 0x100, 7), expected, "{e:?}");
        }
        assert!(matches!(
            syntax_error(&SyntaxError::Store(StoreError::WriterStopped), 0, 0),
            ApiError::Internal { .. }
        ));
    }

    #[test]
    fn store_messages_keep_their_id_and_params() {
        const DEF: ma_core::MsgDef = ma_core::MsgDef {
            id: "store-workdir-remote",
            params: &["dir", "fallback"],
        };
        let m = Message::new(
            &DEF,
            ma_core::Severity::Warning,
            ma_core::Family::File,
            "store",
        )
        .param("dir", Param::Text("/a".into()))
        .param("fallback", Param::Text("/b".into()));
        let r = message(&m);
        assert_eq!(r.id, "store-workdir-remote");
        assert_eq!(
            r.params,
            vec![
                ("dir".to_owned(), ParamValue::Text("/a".into())),
                ("fallback".to_owned(), ParamValue::Text("/b".into())),
            ]
        );
        assert_eq!(
            store_error(&StoreError::UnsafeWorkDir(Box::new(m)))
                .message()
                .id,
            "store-workdir-remote"
        );
    }

    #[test]
    fn formats_round_trip_through_their_choice() {
        for choice in [
            FormatChoice::Ts,
            FormatChoice::H264,
            FormatChoice::Hevc,
            FormatChoice::Mpeg2,
        ] {
            let kind = match forced(choice) {
                ForcedFormat::Ts => ts_kind(),
                ForcedFormat::RawEs(c) => FormatKind::RawEs(c),
            };
            assert_eq!(suggested(kind), Some(choice));
        }
        assert_eq!(suggested(FormatKind::Other("x")), None);
        assert_eq!(
            root(FormatKind::Other("fake")),
            RootInfo::Other {
                name: "fake".into()
            }
        );
        assert_eq!(
            root(FormatKind::RawEs(Codec::Mpeg2)),
            RootInfo::RawEs {
                codec: CodecName::Mpeg2
            }
        );
    }

    /// Format détecté d'une tête de paquets de 188 octets.
    fn ts_kind() -> FormatKind {
        use ma_open::FormatReader as _;
        let mut head = vec![0xFF_u8; 188 * 8];
        for p in head.chunks_mut(188) {
            p[..4].copy_from_slice(&[0x47, 0x1F, 0xFF, 0x10]);
        }
        let kind = ma_open::TsReader::default().detect(&head).expect("tête TS");
        assert_eq!(root(kind), RootInfo::TransportStream { packet_size: 188 });
        kind
    }
}
