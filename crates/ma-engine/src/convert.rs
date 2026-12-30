//! Conversions des types internes des crates vers le contrat (`api`), et inversement pour les
//! choix de l'appelant. Aucune conversion ne passe par un texte (`Display` des erreurs internes,
//! en français, jamais repris) : chaque variante devient une variante typée ou un identifiant
//! Fluent.

use ma_core::IndicatorState;
use ma_core::{
    AlignRule, AlignStatus, Alignment as CoreAlignment, AuReadError, AudioCodec, BlockRun, Chroma,
    Codec, CountDoubt, FrameEntry, Integrity, Interp, Label, Leading, LostCount, LostWhy, Message,
    Param, ParamKind, PicInfo, PicStructure, PictureType, PtsOrder, RapKind, Ratio, Scan, SeqInfo,
    SliceArea, SliceGrid, SliceShape, TileGrid, TimeKind, Timecode, TrackKind, TrackUnits, Unit,
    UnitKind,
};
use ma_decode::{
    ColorMatrix, DecodeError, DecodeErrorKind, DecodeEvent, DecodeMode, FrameError, NotDecodable,
    PixelLayout,
};
use ma_es::ParamSet;
use ma_io::{IoError, NetErrorKind, NotCopied};
use ma_open::{AlignError, CheckError, ForcedFormat, FormatKind, OpenError, RootKind, SyntaxError};
use ma_store::{
    OccurrencePos, PcrInfoRow, PidRate, RunKind, RunStatus, SeriesPoint, StoreError, TrStateRow,
    TrSummaryRow,
};
use ma_tr101290::{AnalyzeError, TransportFailure};

use crate::api::{
    AlignRuleName, AlignStatusName, Alignment, AnalysisKind, ApiError, ArrivalSource,
    AudioCodecName, BlockRunView, ChromaName, CodecName, ColorMatrixName, CountDoubtName,
    DecodeModeName, DecodeNotice, FormatChoice, FrameEntryView, FrameIndex, FrameRef, IndicatorRow,
    IndicatorStateName, InterpView, IoKind, LeadingName, LostCountView, LostPicture, LostWhyName,
    MsgRef, NetErrorName, NetFailure, NotDecodableReason, NotReadyReason, OccurrenceRef,
    ParamSetName, ParamValue, PcrInfoRowView, PicInfoView, PicStructureName, PictureKind,
    PidBpsView, PidRateView, PixelLayoutName, PtsOrderName, RapName, RatioView, RequestField,
    RootInfo, RunState, ScanName, SeqInfoView, SeqStats, SeriesPointView, Severity, SliceAreaView,
    SliceGridView, SliceShapeName, SummaryRow, TileGridView, TimeKindName, TimecodeView,
    TrIndicatorCode, TrackKindName, TrackUnitsView, UnitKindName, UnitView, UnsupportedReason,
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
        // L'heure d'arrivée n'est lue dans aucun format (pas même l'horodatage d'un TS de 192
        // octets) : elle est estimée d'après les PCR (RPT.ARRIVAL.01).
        RootKind::TransportStream { format } => RootInfo::TransportStream {
            packet_size: u16::try_from(format.size()).unwrap_or(u16::MAX),
            arrival: ArrivalSource::Estimated,
        },
        RootKind::RawEs { codec: c } => RootInfo::RawEs { codec: codec(c) },
        RootKind::Other(name) => RootInfo::Other {
            name: name.to_owned(),
        },
        RootKind::Bmff { kind } => RootInfo::Bmff {
            kind: crate::bmff::kind_name(kind),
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

pub(crate) fn arrival_source(a: ma_core::ArrivalSource) -> ArrivalSource {
    match a {
        ma_core::ArrivalSource::Estimated => ArrivalSource::Estimated,
    }
}

pub(crate) fn param(p: &Param) -> ParamValue {
    match p {
        Param::Int(v) => ParamValue::Int(*v),
        Param::UInt(v) => ParamValue::UInt(*v),
        Param::Pid(v) => ParamValue::Pid(*v),
        // Vers l'UI tel quel, identifiants d'URL compris (décision du porteur du 2026-12-22).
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
        PictureType::Unknown => PictureKind::Unknown,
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

pub(crate) fn io_kind(kind: std::io::ErrorKind) -> IoKind {
    match kind {
        std::io::ErrorKind::NotFound => IoKind::NotFound,
        std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem => {
            IoKind::AccessDenied
        }
        std::io::ErrorKind::IsADirectory => IoKind::IsDirectory,
        _ => IoKind::Other,
    }
}

/// Erreur d'entrée/sortie du contrat ; la panique d'un indexeur ou d'une ouverture
/// ([`IoError::is_panic`]) est `Internal`.
pub(crate) fn io_error(e: &IoError) -> ApiError {
    if e.is_panic() {
        return internal();
    }
    let kind = match e {
        IoError::Truncated { .. } => IoKind::Truncated,
        IoError::Modified => IoKind::Modified,
        IoError::Net { kind, url } => {
            return ApiError::Io {
                kind: IoKind::Other,
                net: Some(net_failure(kind, url)),
            };
        }
        IoError::InvalidData(_) => IoKind::Other,
        IoError::Os(e) => io_kind(e.kind()),
    };
    ApiError::Io { kind, net: None }
}

/// Genre d'échec réseau du contrat.
pub(crate) fn net_name(kind: &NetErrorKind) -> (NetErrorName, Option<u16>) {
    match kind {
        NetErrorKind::Unreachable => (NetErrorName::Unreachable, None),
        NetErrorKind::Timeout => (NetErrorName::Timeout, None),
        NetErrorKind::Status(n) => (NetErrorName::Status, Some(*n)),
        NetErrorKind::Certificate => (NetErrorName::Certificate, None),
        NetErrorKind::Protocol => (NetErrorName::Protocol, None),
        NetErrorKind::TooLarge => (NetErrorName::TooLarge, None),
        NetErrorKind::Cancelled => (NetErrorName::Cancelled, None),
        NetErrorKind::Refused => (NetErrorName::Refused, None),
        NetErrorKind::NotCopied(why) => (
            match why {
                NotCopied::Unlisted => NetErrorName::NotCopied,
                NotCopied::Pending => NetErrorName::NotCopiedPending,
                NotCopied::NotMedia => NetErrorName::NotCopiedNotMedia,
                NotCopied::Unreadable => NetErrorName::NotCopiedUnreadable,
                NotCopied::Place => NetErrorName::NotCopiedPlace,
                NotCopied::Uncopiable => NetErrorName::NotCopiedUncopiable,
            },
            None,
        ),
        NetErrorKind::CopyAltered => (NetErrorName::CopyAltered, None),
    }
}

/// Échec réseau du contrat (`ApiError::Io.net`).
pub(crate) fn net_failure(kind: &NetErrorKind, url: &str) -> NetFailure {
    let (kind, status) = net_name(kind);
    NetFailure {
        kind,
        status,
        url: url.to_owned(),
    }
}

/// Échec réseau en texte court (`SegmentView.error`) : statut HTTP (« 404 ») ou genre.
pub(crate) fn net_short(kind: &NetErrorKind) -> String {
    match kind {
        NetErrorKind::Status(n) => n.to_string(),
        NetErrorKind::Unreachable => "unreachable".into(),
        NetErrorKind::Timeout => "timeout".into(),
        NetErrorKind::Certificate => "certificate".into(),
        NetErrorKind::Protocol => "protocol".into(),
        NetErrorKind::TooLarge => "too_large".into(),
        NetErrorKind::Cancelled => "cancelled".into(),
        NetErrorKind::Refused => "refused".into(),
        NetErrorKind::NotCopied(why) => match why {
            NotCopied::Unlisted => "not_copied",
            NotCopied::Pending => "not_copied_pending",
            NotCopied::NotMedia => "not_copied_not_media",
            NotCopied::Unreadable => "not_copied_unreadable",
            NotCopied::Place => "not_copied_place",
            NotCopied::Uncopiable => "not_copied_uncopiable",
        }
        .into(),
        NetErrorKind::CopyAltered => "copy_altered".into(),
    }
}

/// Échec de la lecture d'une AU (`AuSource::read_au`), par variante (son texte, en français,
/// n'est jamais repris).
pub(crate) fn au_read_error(e: &AuReadError) -> ApiError {
    let kind = match e {
        // Lecture annulée par la fermeture ou le changement de variante : comme une ouverture
        // abandonnée (`OpenError::Abandoned`).
        AuReadError::Cancelled => return ApiError::Cancelled,
        AuReadError::Truncated { .. } => IoKind::Truncated,
        AuReadError::Modified => IoKind::Modified,
        AuReadError::Discarded => IoKind::Discarded,
        AuReadError::Other { kind, .. } => io_kind(*kind),
    };
    ApiError::Io { kind, net: None }
}

/// Échec d'une requête de syntaxe sur l'image `decode_idx` de la piste `video`.
pub(crate) fn syntax_error(e: &SyntaxError, video: u32, decode_idx: u32) -> ApiError {
    match e {
        SyntaxError::UnknownFrame => ApiError::UnknownFrame {
            video,
            frame: FrameIndex::Decode { decode_idx },
        },
        SyntaxError::NotCommitted => ApiError::NotReady {
            reason: NotReadyReason::NotCommitted,
        },
        SyntaxError::StartLost => ApiError::NotDecodable {
            reason: NotDecodableReason::StartLost,
            missing: None,
        },
        SyntaxError::Cancelled => ApiError::Cancelled,
        SyntaxError::Read(e) => au_read_error(e),
        SyntaxError::Store(e) => store_error(e),
    }
}

/// Échec de `MediaFile::alignment` sur l'image `pres_idx` de la piste `video` : piste inconnue,
/// image pas encore publiée (`NotReady { NotPublished }`), vidéo déclarée par aucun programme
/// (`Unsupported { NotReferenceVideo }` : l'alignement ne s'y applique pas), base ; une variante
/// à venir, `Internal`. Toute vidéo d'un programme est alignée dans son propre repère (M8-0) :
/// `NoReferenceFrame` n'est plus rendue par le moteur (variante gardée, le contrat ne fait que
/// grandir).
pub(crate) fn align_error(e: &AlignError, video: u32) -> ApiError {
    match e {
        AlignError::UnknownVideo => ApiError::UnknownVideo { video },
        AlignError::NotPublished => ApiError::NotReady {
            reason: NotReadyReason::NotPublished,
        },
        AlignError::NotReferenceVideo => ApiError::Unsupported {
            reason: UnsupportedReason::NotReferenceVideo,
        },
        AlignError::NoReferenceFrame => ApiError::Unsupported {
            reason: UnsupportedReason::NoReferenceFrame,
        },
        AlignError::Store(e) => store_error(e),
        // `AlignError` est `#[non_exhaustive]`.
        _ => internal(),
    }
}

/// Jeu de paramètres d'une ligne `param_sets` : MPEG-2, bloc de séquence (`SeqHeader`) et en-tête
/// de GOP (`GopHeader`).
pub(crate) fn param_kind(k: ParamKind) -> ParamSetName {
    match k {
        ParamKind::Vps => ParamSetName::Vps,
        ParamKind::Sps => ParamSetName::Sps,
        ParamKind::Pps => ParamSetName::Pps,
        ParamKind::Mpeg2Sequence => ParamSetName::SeqHeader,
        ParamKind::Mpeg2Gop => ParamSetName::GopHeader,
    }
}

/// Interprétation par message : identifiant et paramètres nommés d'après le catalogue des
/// interprétations communes (`ma_bits::rules::LABELS`). Ce sont les seules à porter des
/// paramètres : niveau (`LEVEL`), rapport (`RATIO`) et fréquence (`RATE`), que `ma-h264`,
/// `ma-h265` et `ma-mpeg2v` emploient tous ; une interprétation propre à une norme (MPEG-2 :
/// `TOP_FIELD`, `BOTTOM_FIELD`, `FRAME_PICTURE`) est déclarée sans paramètre et toujours
/// construite avec `[0, 0]` (relevé de M5, T15) : ses arguments ne portent rien.
fn label(l: Label) -> MsgRef {
    let params = ma_bits::rules::LABELS
        .iter()
        .find(|d| d.id == l.id)
        .map(|d| {
            d.params
                .iter()
                .zip(l.args)
                .map(|(k, v)| ((*k).to_owned(), ParamValue::Int(v)))
                .collect()
        })
        .unwrap_or_default();
    MsgRef {
        id: l.id.to_owned(),
        params,
    }
}

pub(crate) fn interp(i: Interp) -> InterpView {
    match i {
        Interp::Name(name) => InterpView::Name {
            name: name.to_owned(),
        },
        Interp::Msg(l) => InterpView::Msg { message: label(l) },
    }
}

/// `undated` : `e.pts` n'est qu'une clé interne, qui ne sort pas.
pub(crate) fn frame_entry(e: FrameEntry, undated: bool) -> FrameEntryView {
    FrameEntryView {
        decode_idx: e.decode_idx,
        pres_idx: e.pres_idx,
        time: if undated { 0 } else { e.pts },
        pts_unknown: undated,
        picture: picture(e.picture),
        rap: rap(e.rap),
        leading: leading(e.leading),
    }
}

pub(crate) fn ratio(r: Ratio) -> RatioView {
    RatioView {
        num: r.num,
        den: r.den,
    }
}

fn scan(s: Scan) -> ScanName {
    match s {
        Scan::Progressive => ScanName::Progressive,
        Scan::Interlaced => ScanName::Interlaced,
        Scan::Unknown => ScanName::Unknown,
    }
}

fn chroma(c: Chroma) -> ChromaName {
    match c {
        Chroma::Monochrome => ChromaName::Monochrome,
        Chroma::C420 => ChromaName::C420,
        Chroma::C422 => ChromaName::C422,
        Chroma::C444 => ChromaName::C444,
    }
}

fn pic_structure(s: PicStructure) -> PicStructureName {
    match s {
        PicStructure::Frame => PicStructureName::Frame,
        PicStructure::TopField => PicStructureName::TopField,
        PicStructure::BottomField => PicStructureName::BottomField,
        PicStructure::FieldPair => PicStructureName::FieldPair,
        PicStructure::Mbaff => PicStructureName::Mbaff,
    }
}

fn timecode(t: Timecode) -> TimecodeView {
    TimecodeView {
        hours: t.hours,
        minutes: t.minutes,
        seconds: t.seconds,
        frames: t.frames,
        drop_frame: t.drop_frame,
    }
}

pub(crate) fn seq_info(s: &SeqInfo) -> SeqInfoView {
    SeqInfoView {
        codec: codec(s.codec),
        profile: interp(s.profile),
        level: s.level.map(interp),
        tier: s.tier.map(interp),
        width: s.width,
        height: s.height,
        coded_width: s.coded_width,
        coded_height: s.coded_height,
        frame_rate: s.frame_rate.map(ratio),
        scan: scan(s.scan),
        sar: s.sar.map(ratio),
        dar: s.dar.map(ratio),
        chroma: chroma(s.chroma),
        bit_depth_luma: s.bit_depth_luma,
        bit_depth_chroma: s.bit_depth_chroma,
        ctb_size: s.ctb_size,
    }
}

pub(crate) fn pic_info(p: &PicInfo) -> PicInfoView {
    PicInfoView {
        picture: picture(p.picture),
        nal_unit_type: p.nal_unit_type,
        nal_unit_name: p.nal_unit_name.map(str::to_owned),
        temporal_reference: p.temporal_reference,
        structure: pic_structure(p.structure),
        scan: scan(p.scan),
        slices: p.slices,
        tiles: p.tiles,
        // Jeux de l'entrée, puis SEI (ordre des vignettes : « VPS · SPS · PPS · SEI »).
        param_sets: p
            .params
            .iter()
            .copied()
            .map(param_kind)
            .chain(p.sei.then_some(ParamSetName::Sei))
            .collect(),
        timecode: p.timecode.map(timecode),
        afd: p.afd,
    }
}

fn block_run(r: &BlockRun) -> BlockRunView {
    BlockRunView {
        y: r.y,
        x0: r.x0,
        x1: r.x1,
    }
}

fn slice_shape(s: SliceShape) -> SliceShapeName {
    match s {
        SliceShape::Runs => SliceShapeName::Runs,
        SliceShape::Fmo => SliceShapeName::Fmo,
        SliceShape::Rows => SliceShapeName::Rows,
    }
}

fn slice_area(a: &SliceArea) -> SliceAreaView {
    SliceAreaView {
        index: a.index,
        first_block: a.first_block,
        picture: picture(a.picture),
        dependent_segments: a.dependent_segments,
        slice_group: a.slice_group,
        runs: a.runs.iter().map(block_run).collect(),
    }
}

pub(crate) fn slice_grid(g: &SliceGrid) -> SliceGridView {
    SliceGridView {
        block: g.block,
        width_blocks: g.width_blocks,
        height_blocks: g.height_blocks,
        structure: pic_structure(g.structure),
        shape: slice_shape(g.shape),
        slices: g.slices.iter().map(slice_area).collect(),
    }
}

pub(crate) fn tile_grid(t: &TileGrid) -> TileGridView {
    TileGridView {
        ctb_size: t.ctb,
        col_bd: t.col_bd.clone(),
        row_bd: t.row_bd.clone(),
        width: t.width,
        height: t.height,
    }
}

pub(crate) fn seq_stats(video: u32, s: ma_open::SeqStats) -> SeqStats {
    SeqStats {
        video,
        published: s.frames,
        duration: s.duration,
        mean_bps: s.mean_bps,
        start_lost: s.start_lost,
    }
}

fn pts_order(o: PtsOrder) -> PtsOrderName {
    match o {
        PtsOrder::Presentation => PtsOrderName::Presentation,
        PtsOrder::Decode => PtsOrderName::Decode,
    }
}

/// Refus d'un segment d'initialisation désigné : `mp4-init-incompatible`, raison, piste, taille
/// et limite (0 si la raison n'en cite pas).
pub(crate) fn init_incompatible(m: &ma_open::InitMismatch) -> ApiError {
    ApiError::InitIncompatible {
        message: MsgRef::with(
            ma_open::MP4_INIT_INCOMPATIBLE,
            vec![
                ("reason", ParamValue::Text(m.reason().to_owned())),
                ("track", ParamValue::UInt(u64::from(m.track().unwrap_or(0)))),
                ("size", ParamValue::UInt(m.size_limit().map_or(0, |s| s.0))),
                ("limit", ParamValue::UInt(m.size_limit().map_or(0, |s| s.1))),
            ],
        ),
    }
}

pub(crate) fn audio_codec(c: AudioCodec) -> AudioCodecName {
    match c {
        AudioCodec::AacAdts => AudioCodecName::AacAdts,
        AudioCodec::Aac => AudioCodecName::Aac,
        AudioCodec::AacLatm => AudioCodecName::AacLatm,
        AudioCodec::Ac3 => AudioCodecName::Ac3,
        AudioCodec::Eac3 => AudioCodecName::Eac3,
        AudioCodec::MpegAudio => AudioCodecName::MpegAudio,
    }
}

fn track_kind(k: TrackKind) -> TrackKindName {
    match k {
        TrackKind::Audio(c) => TrackKindName::Audio {
            codec: c.map(audio_codec),
        },
        TrackKind::Subtitles => TrackKindName::Subtitles,
        TrackKind::Teletext => TrackKindName::Teletext,
        TrackKind::Scte35 => TrackKindName::Scte35,
        TrackKind::VideoOther => TrackKindName::VideoOther,
        TrackKind::Data => TrackKindName::Data,
    }
}

fn unit_kind(k: UnitKind) -> UnitKindName {
    match k {
        UnitKind::AudioFrame => UnitKindName::AudioFrame,
        UnitKind::Pes => UnitKindName::Pes,
        UnitKind::Section => UnitKindName::Section,
    }
}

fn time_kind(k: TimeKind) -> TimeKindName {
    match k {
        TimeKind::Pts => TimeKindName::Pts,
        TimeKind::Derived => TimeKindName::Derived,
        TimeKind::Arrival => TimeKindName::Arrival,
        TimeKind::None => TimeKindName::None,
    }
}

fn align_rule(r: AlignRule) -> AlignRuleName {
    match r {
        AlignRule::Overlap => AlignRuleName::Overlap,
        AlignRule::LastAtOrBefore => AlignRuleName::LastAtOrBefore,
        AlignRule::StartsIn => AlignRuleName::StartsIn,
    }
}

fn align_status(s: &AlignStatus) -> AlignStatusName {
    match s {
        AlignStatus::Complete => AlignStatusName::Complete,
        AlignStatus::Partial => AlignStatusName::Partial,
        AlignStatus::NearDiscontinuity { unaligned } => AlignStatusName::NearDiscontinuity {
            unaligned: *unaligned,
        },
    }
}

fn unit(u: &Unit) -> UnitView {
    UnitView {
        pid: u.pid,
        unit_idx: u.seq,
        offset: u.offset,
        size: u.size,
        kind: unit_kind(u.kind),
        time_kind: time_kind(u.time_kind),
        pts33: u.pts33,
        raw_time: u.raw_time,
        duration: u.duration,
        time: u.time,
        seg: u.seg,
        seg_hint: u.seg_hint,
        damaged: u.damaged,
    }
}

fn track_units(t: &TrackUnits) -> TrackUnitsView {
    TrackUnitsView {
        pid: t.pid,
        kind: track_kind(t.kind),
        unit: unit_kind(t.unit),
        rule: align_rule(t.rule),
        status: align_status(&t.status),
        units: t.units.iter().map(unit).collect(),
        unplaced: t.unplaced,
    }
}

pub(crate) fn lost_why(why: LostWhy) -> LostWhyName {
    match why {
        LostWhy::SliceStart => LostWhyName::SliceStart,
        LostWhy::PesStart => LostWhyName::PesStart,
        LostWhy::Nothing => LostWhyName::Nothing,
        LostWhy::CaptureStart => LostWhyName::CaptureStart,
        LostWhy::BeforePmt | LostWhy::NearPmt => LostWhyName::BeforePmt,
    }
}

/// Ce qu'on sait d'une image dont le début est perdu ; `None` : il ne l'est pas.
pub(crate) fn lost_picture(i: Integrity) -> Option<LostPicture> {
    let Integrity::StartLost(lost) = i else {
        return None;
    };
    Some(LostPicture {
        why: lost_why(lost.why),
        count: match lost.count {
            LostCount::One => LostCountView::One,
            LostCount::About(pictures) => LostCountView::About { pictures },
            LostCount::Unknown(doubt) => LostCountView::Unknown {
                why: match doubt {
                    CountDoubt::ClockBreak => CountDoubtName::ClockBreak,
                    CountDoubt::VariableRate => CountDoubtName::VariableRate,
                    CountDoubt::UnequalDurations => CountDoubtName::UnequalDurations,
                    CountDoubt::SeveralLosses => CountDoubtName::SeveralLosses,
                },
            },
        },
        packets_min: lost.packets,
    })
}

/// Alignement de l'image `pres_idx` de la piste `video` (le PID de la vidéo n'est pas repris :
/// la piste du moteur le désigne). `undated` : `a.time` n'est qu'une clé interne, qui ne sort pas.
pub(crate) fn alignment(a: &CoreAlignment, video: u32, undated: bool) -> Alignment {
    Alignment {
        video,
        pres_idx: a.pres_idx,
        order: pts_order(a.order),
        time: if undated { 0 } else { a.time },
        duration: if undated { 0 } else { a.duration },
        pts_unknown: undated,
        captions: a.captions,
        start_lost: a.start_lost.map(lost_why),
        tracks: a.tracks.iter().map(track_units).collect(),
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

pub(crate) fn color_matrix(m: ColorMatrix) -> ColorMatrixName {
    match m {
        ColorMatrix::Bt601 => ColorMatrixName::Bt601,
        ColorMatrix::Bt709 => ColorMatrixName::Bt709,
        ColorMatrix::Bt2020Ncl => ColorMatrixName::Bt2020Ncl,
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

pub(crate) fn not_decodable(r: NotDecodable) -> NotDecodableReason {
    match r {
        NotDecodable::BeforeFirstRap => NotDecodableReason::BeforeFirstRap,
        NotDecodable::LeadingOfFirstRap => NotDecodableReason::LeadingOfFirstRap,
        NotDecodable::BrokenLink => NotDecodableReason::BrokenLink,
        NotDecodable::OutOfRange => NotDecodableReason::OutOfRange,
        NotDecodable::StartLost => NotDecodableReason::StartLost,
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
            frame: FrameIndex::Pres {
                pres_idx: *pres_idx,
            },
        },
        FrameError::Preempted => ApiError::Cancelled,
        FrameError::Viewport(_) => ApiError::InvalidRequest {
            field: RequestField::Region,
        },
        FrameError::NotDecodable { reason, .. } => ApiError::NotDecodable {
            reason: not_decodable(*reason),
            missing: None,
        },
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
        DecodeErrorKind::Unsupported => ApiError::Unsupported {
            reason: UnsupportedReason::Codec,
        },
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
                    pres_idx: at_pres,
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

pub(crate) fn internal() -> ApiError {
    ApiError::Internal {
        message: MsgRef::plain(messages::API_INTERNAL),
    }
}

/// Erreur de la base de travail d'une session.
pub(crate) fn store_error(e: &StoreError) -> ApiError {
    match e {
        StoreError::Discarded => ApiError::Io {
            kind: IoKind::Discarded,
            net: None,
        },
        StoreError::Io(e) => ApiError::Io {
            kind: io_kind(e.kind()),
            net: None,
        },
        StoreError::UnsafeWorkDir(m) => ApiError::Workspace {
            message: message(m),
        },
        _ => internal(),
    }
}

/// Échec du lancement d'une analyse de transport : réglages refusés (`InvalidRequest
/// { field: "tr101290" }`) ou base (conversion habituelle).
pub(crate) fn analyze_error(e: &AnalyzeError) -> ApiError {
    match e {
        AnalyzeError::Config(_) => ApiError::InvalidRequest {
            field: RequestField::Tr101290,
        },
        AnalyzeError::Store(e) => store_error(e),
    }
}

/// Cause de l'échec d'un contrôle de syntaxe. Un contrôle arrêté parce que l'index n'a pas été
/// achevé (`Unindexed` : indexation annulée sous lui) finit `Cancelled`, jamais en échec ; une
/// entrée introuvable (invariant rompu) ou une cause à venir, `Internal`.
pub(crate) fn check_error(e: &CheckError) -> ApiError {
    match e {
        CheckError::Unindexed => ApiError::Cancelled,
        CheckError::Io(e) => io_error(e),
        CheckError::Store(e) => store_error(e),
        _ => internal(),
    }
}

/// Échec d'une analyse de transport (`TransportAnalysis::failure`) : lecture du fichier (`Io`),
/// base (conversion habituelle : un écrivain arrêté sur une erreur est `Internal`, jamais `Io`),
/// indexation finie sans index complet (`Cancelled`, comme `check_error`).
pub(crate) fn transport_error(e: &TransportFailure) -> ApiError {
    match e {
        TransportFailure::Unindexed => ApiError::Cancelled,
        TransportFailure::Io(e) => io_error(e),
        TransportFailure::Store(e) => store_error(e),
    }
}

/// Genre d'analyse du contrat.
pub(crate) fn analysis_kind(k: RunKind) -> AnalysisKind {
    match k {
        RunKind::Tr => AnalysisKind::Tr101290,
        RunKind::Bitrate => AnalysisKind::Bitrate,
        RunKind::Syntax => AnalysisKind::Syntax,
        RunKind::Manifest => AnalysisKind::Manifest,
        RunKind::Timing => AnalysisKind::Timing,
        RunKind::Buffers => AnalysisKind::Buffers,
    }
}

/// Genre d'analyse de la base.
pub(crate) fn run_kind(k: AnalysisKind) -> RunKind {
    match k {
        AnalysisKind::Tr101290 => RunKind::Tr,
        AnalysisKind::Bitrate => RunKind::Bitrate,
        AnalysisKind::Syntax => RunKind::Syntax,
        AnalysisKind::Manifest => RunKind::Manifest,
        AnalysisKind::Timing => RunKind::Timing,
        AnalysisKind::Buffers => RunKind::Buffers,
    }
}

pub(crate) fn run_state(s: RunStatus) -> RunState {
    match s {
        RunStatus::Running => RunState::Running,
        RunStatus::Complete => RunState::Complete,
        RunStatus::Cancelled => RunState::Cancelled,
        RunStatus::Failed => RunState::Failed,
    }
}

pub(crate) fn indicator_state(s: IndicatorState) -> IndicatorStateName {
    match s {
        IndicatorState::Pending => IndicatorStateName::Pending,
        IndicatorState::Correct => IndicatorStateName::Correct,
        IndicatorState::NotEvaluable => IndicatorStateName::NotEvaluable,
        IndicatorState::Warning => IndicatorStateName::Warning,
        IndicatorState::Error => IndicatorStateName::Error,
        IndicatorState::Disabled => IndicatorStateName::Disabled,
    }
}

pub(crate) fn indicator_row(r: &TrStateRow) -> IndicatorRow {
    IndicatorRow {
        indicator: TrIndicatorCode::of(r.indicator),
        pid: r.pid,
        program: r.program,
        state: indicator_state(r.state),
        checks: r.checks,
        mean_bps: r.mean_bps,
    }
}

fn occurrence(o: OccurrencePos, frame: Option<FrameRef>) -> OccurrenceRef {
    OccurrenceRef {
        packet: o.packet,
        offset: o.offset,
        arrival: o.arrival,
        frame,
    }
}

/// Résumé d'un (indicateur, PID) ; `frame` situe l'image d'une occurrence
/// (`report::Locator::occurrence`).
pub(crate) fn summary_row(
    r: &TrSummaryRow,
    frame: &mut dyn FnMut(&OccurrencePos) -> Result<Option<FrameRef>, ApiError>,
) -> Result<SummaryRow, ApiError> {
    Ok(SummaryRow {
        indicator: TrIndicatorCode::of(r.indicator),
        pid: r.pid,
        total: r.total,
        first: occurrence(r.first, frame(&r.first)?),
        last: occurrence(r.last, frame(&r.last)?),
    })
}

pub(crate) fn pcr_row(r: &PcrInfoRow) -> PcrInfoRowView {
    PcrInfoRowView {
        pid: r.pid,
        slice: r.slice,
        mean_bps: r.mean_bps,
        dev_min_ns: r.dev_min_ns,
        dev_max_ns: r.dev_max_ns,
        pcrs: r.pcrs,
    }
}

pub(crate) fn pid_rate(p: &PidRate) -> PidRateView {
    PidRateView {
        pid: p.pid,
        packets: p.packets,
        share: p.share,
        mean_bps: p.mean_bps,
        min_bps: p.min_bps,
        max_bps: p.max_bps,
    }
}

/// Point de la série ; `frame` : l'image qui contient son premier paquet, située par l'appelant
/// (`frame_pending` : pas encore décidable).
pub(crate) fn series_point(
    p: &SeriesPoint,
    frame: Option<FrameRef>,
    frame_pending: bool,
) -> SeriesPointView {
    SeriesPointView {
        slice_from: p.slice_from,
        slice_to: p.slice_to,
        offset: p.offset,
        packet: p.packet,
        bps: p
            .bps
            .iter()
            .map(|&(pid, bps)| PidBpsView { pid, bps })
            .collect(),
        total_bps: p.total_bps,
        frame,
        frame_pending,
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
            net: None,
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

pub(crate) fn unsupported(reason: UnsupportedReason) -> ApiError {
    ApiError::Unsupported { reason }
}

/// MPD refusé : le message de sa cause, et la ligne de l'erreur si elle est connue (paramètre de
/// contexte `line`, comme un message situé).
fn mpd_error(e: &ma_open::ott::DashError) -> ApiError {
    use ma_open::ott::DashError;
    let line = |n: u32| vec![("line", ParamValue::UInt(u64::from(n)))];
    let params = match e {
        DashError::Encoding => Vec::new(),
        DashError::Xml { line: n } | DashError::Doctype { line: n } => line(*n),
        DashError::NotMpd { root } => vec![("root", ParamValue::Text(root.clone()))],
        DashError::TooLarge { limit } => vec![("limit", ParamValue::Text((*limit).to_owned()))],
    };
    ApiError::Manifest {
        message: MsgRef::with(*e.def(), params),
    }
}

/// Copie locale refusée par sa table : son défaut, et la ligne (0 : aucune).
fn copy_table_error(f: ma_open::ott::copy::table::TableFault) -> ApiError {
    use ma_open::ott::copy::table::TableFault;
    let (fault, line) = match f {
        TableFault::Version => ("version", 0),
        TableFault::TooLarge => ("too_large", 0),
        TableFault::Line { line } => ("line", line),
        TableFault::Name { line } => ("name", line),
        TableFault::Duplicate { line } => ("duplicate", line),
        TableFault::Fingerprint => ("fingerprint", 0),
        TableFault::Link => ("link", 0),
        TableFault::Io(std::io::ErrorKind::PermissionDenied) => ("denied", 0),
        TableFault::Io(_) => ("disk", 0),
    };
    let params = vec![
        ("fault", ParamValue::Text(fault.to_owned())),
        ("line", ParamValue::UInt(u64::from(line))),
    ];
    ApiError::Manifest {
        message: MsgRef::with(ma_open::ott::OPEN_COPY_TABLE, params),
    }
}

/// Échec d'une ouverture.
pub(crate) fn open_error(e: &OpenError) -> ApiError {
    match e {
        OpenError::NotFound => ApiError::Io {
            kind: IoKind::NotFound,
            net: None,
        },
        OpenError::AccessDenied => ApiError::Io {
            kind: IoKind::AccessDenied,
            net: None,
        },
        OpenError::NotCopied => unsupported(UnsupportedReason::NotCopied),
        OpenError::Empty => unsupported(UnsupportedReason::EmptyFile),
        OpenError::Unrecognized => unsupported(UnsupportedReason::Unrecognized),
        OpenError::Dash(e) => mpd_error(e),
        OpenError::CopyTable(f) => copy_table_error(*f),
        // Segment d'initialisation désigné refusé (`Engine::set_init_segment`, M8b).
        OpenError::InitIncompatible(m) => init_incompatible(m),
        OpenError::NoVideo => unsupported(UnsupportedReason::NoVideo),
        OpenError::Io(e) => io_error(e),
        OpenError::Workspace(e) => workspace_error(e),
        // Indexation arrêtée par la borne de l'espace de travail (WORK.MAX.01) : un arrêt comme
        // une annulation, le message `store-workspace-full` est au rapport.
        OpenError::Abandoned | OpenError::WorkspaceFull => ApiError::Cancelled,
        OpenError::AnalysisSettings(_) => ApiError::InvalidRequest {
            field: RequestField::Tr101290,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lost_picture_keeps_its_reason_and_count() {
        use ma_core::LostStart;
        let unknown = |why| LostCountView::Unknown { why };
        for (count, expected) in [
            (LostCount::One, LostCountView::One),
            (
                LostCount::About(275),
                LostCountView::About { pictures: 275 },
            ),
            (
                LostCount::Unknown(CountDoubt::ClockBreak),
                unknown(CountDoubtName::ClockBreak),
            ),
            (
                LostCount::Unknown(CountDoubt::VariableRate),
                unknown(CountDoubtName::VariableRate),
            ),
            (
                LostCount::Unknown(CountDoubt::UnequalDurations),
                unknown(CountDoubtName::UnequalDurations),
            ),
            (
                LostCount::Unknown(CountDoubt::SeveralLosses),
                unknown(CountDoubtName::SeveralLosses),
            ),
        ] {
            let lost = LostStart {
                why: LostWhy::PesStart,
                packets: Some(3),
                count,
            };
            assert_eq!(
                lost_picture(Integrity::StartLost(lost)),
                Some(LostPicture {
                    why: LostWhyName::PesStart,
                    count: expected,
                    packets_min: Some(3),
                })
            );
        }
        assert_eq!(lost_picture(Integrity::Whole), None);
        assert_eq!(lost_picture(Integrity::Damaged), None);
    }

    /// Table refusée : le défaut et sa ligne, pour un texte écrit par l'interface.
    #[test]
    #[ma_trace::covers("COPY.TABLE.01")]
    fn a_refused_copy_table_says_its_fault() {
        use ma_open::ott::copy::table::TableFault;
        for (fault, name, line) in [
            (TableFault::Version, "version", 0),
            (TableFault::TooLarge, "too_large", 0),
            (TableFault::Line { line: 7 }, "line", 7),
            (TableFault::Name { line: 8 }, "name", 8),
            (TableFault::Duplicate { line: 9 }, "duplicate", 9),
            (TableFault::Fingerprint, "fingerprint", 0),
            (TableFault::Link, "link", 0),
            (
                TableFault::Io(std::io::ErrorKind::PermissionDenied),
                "denied",
                0,
            ),
            (TableFault::Io(std::io::ErrorKind::Other), "disk", 0),
        ] {
            let ApiError::Manifest { message } = open_error(&OpenError::CopyTable(fault)) else {
                panic!("{name}");
            };
            let params = vec![
                ("fault", ParamValue::Text(name.to_owned())),
                ("line", ParamValue::UInt(line)),
            ];
            let expected = MsgRef::with(ma_open::ott::OPEN_COPY_TABLE, params);
            assert_eq!(message, expected, "{name}");
        }
    }

    /// Chaque défaut d'une table a son propre texte, dans les deux langues ; la ligne y est si elle sert.
    #[ma_trace::covers("COPY.TABLE.01")]
    #[test]
    fn every_table_fault_has_its_text() {
        use crate::api::Locale;
        use crate::fluent::Renderer;
        use ma_open::ott::copy::table::TableFault;
        let line = 4217;
        let mut all = std::collections::HashSet::new();
        for lang in [Locale::Fr, Locale::En] {
            for fault in [
                TableFault::Version,
                TableFault::TooLarge,
                TableFault::Line { line },
                TableFault::Name { line },
                TableFault::Duplicate { line },
                TableFault::Fingerprint,
                TableFault::Link,
                TableFault::Io(std::io::ErrorKind::PermissionDenied),
                TableFault::Io(std::io::ErrorKind::Other),
            ] {
                let e = open_error(&OpenError::CopyTable(fault));
                let text = Renderer::new(lang).render(&e.message());
                let numbered = matches!(
                    fault,
                    TableFault::Line { .. }
                        | TableFault::Name { .. }
                        | TableFault::Duplicate { .. }
                );
                let digits: String = text.chars().filter(char::is_ascii_digit).collect();
                assert_eq!(digits == "4217", numbered, "{text}");
                assert!(all.insert(text.clone()), "{text}");
            }
        }
    }

    #[test]
    fn open_errors_are_typed() {
        let os = |k| OpenError::Io(IoError::Os(std::io::Error::from(k)));
        let cases = [
            (
                OpenError::NotFound,
                ApiError::Io {
                    kind: IoKind::NotFound,
                    net: None,
                },
            ),
            (
                OpenError::AccessDenied,
                ApiError::Io {
                    kind: IoKind::AccessDenied,
                    net: None,
                },
            ),
            (
                OpenError::NotCopied,
                unsupported(UnsupportedReason::NotCopied),
            ),
            (OpenError::Empty, unsupported(UnsupportedReason::EmptyFile)),
            (
                OpenError::Unrecognized,
                unsupported(UnsupportedReason::Unrecognized),
            ),
            (OpenError::NoVideo, unsupported(UnsupportedReason::NoVideo)),
            (OpenError::Abandoned, ApiError::Cancelled),
            (OpenError::WorkspaceFull, ApiError::Cancelled),
            (
                OpenError::Io(IoError::Modified),
                ApiError::Io {
                    kind: IoKind::Modified,
                    net: None,
                },
            ),
            (
                OpenError::Io(IoError::Truncated {
                    expected_len: 2,
                    actual_len: 1,
                }),
                ApiError::Io {
                    kind: IoKind::Truncated,
                    net: None,
                },
            ),
            (
                os(std::io::ErrorKind::PermissionDenied),
                ApiError::Io {
                    kind: IoKind::AccessDenied,
                    net: None,
                },
            ),
            (
                os(std::io::ErrorKind::Interrupted),
                ApiError::Io {
                    kind: IoKind::Other,
                    net: None,
                },
            ),
            (
                OpenError::Workspace(StoreError::Discarded),
                ApiError::Io {
                    kind: IoKind::Discarded,
                    net: None,
                },
            ),
        ];
        for (e, expected) in cases {
            assert_eq!(open_error(&e), expected, "{e:?}");
        }
        let e = OpenError::Workspace(StoreError::WriterStopped);
        assert_eq!(open_error(&e).message().id, e.message_id());
    }

    /// La panique d'un indexeur ou d'une ouverture (rendue par `ma-ts` et `ma-open` comme
    /// `InvalidData` d'un identifiant réservé) est une erreur interne, pas une E/S ; tout autre
    /// `InvalidData` reste `Io { Other }`.
    #[test]
    fn indexer_panic_is_internal_not_io() {
        for id in [IoError::INDEX_PANIC, IoError::OPEN_PANIC] {
            assert_eq!(io_error(&IoError::InvalidData(id)), internal(), "{id}");
            assert_eq!(
                open_error(&OpenError::Io(IoError::InvalidData(id))),
                internal(),
                "{id}"
            );
        }
        assert_eq!(
            io_error(&IoError::InvalidData("block-short")),
            ApiError::Io {
                kind: IoKind::Other,
                net: None
            }
        );
    }

    #[test]
    fn au_read_errors_are_typed_by_variant() {
        let io = |kind| ApiError::Io { kind, net: None };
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
            (AuReadError::Cancelled, ApiError::Cancelled),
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
        let cases = [
            (
                FrameError::Io(AuReadError::Modified),
                ApiError::Io {
                    kind: IoKind::Modified,
                    net: None,
                },
            ),
            (
                FrameError::OutOfRange {
                    pres_idx: 9,
                    len: 3,
                },
                ApiError::UnknownFrame {
                    video: 0x100,
                    frame: FrameIndex::Pres { pres_idx: 9 },
                },
            ),
            (FrameError::Preempted, ApiError::Cancelled),
            (
                FrameError::Viewport(ma_decode::ViewportError::Empty),
                ApiError::InvalidRequest {
                    field: RequestField::Region,
                },
            ),
            (
                FrameError::NotDecodable {
                    pres_idx: 0,
                    reason: NotDecodable::LeadingOfFirstRap,
                },
                ApiError::NotDecodable {
                    reason: NotDecodableReason::LeadingOfFirstRap,
                    missing: None,
                },
            ),
            (
                FrameError::NotDecodable {
                    pres_idx: 0,
                    reason: NotDecodable::BrokenLink,
                },
                ApiError::NotDecodable {
                    reason: NotDecodableReason::BrokenLink,
                    missing: None,
                },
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
                    pres_idx: Some(4),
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
            unsupported(UnsupportedReason::Codec)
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
                    frame: FrameIndex::Decode { decode_idx: 7 },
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
                    net: None,
                },
            ),
            (
                SyntaxError::Store(StoreError::Discarded),
                ApiError::Io {
                    kind: IoKind::Discarded,
                    net: None,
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

    #[test]
    fn align_errors_are_typed() {
        assert_eq!(
            align_error(&AlignError::UnknownVideo, 3),
            ApiError::UnknownVideo { video: 3 }
        );
        assert_eq!(
            align_error(&AlignError::NotPublished, 3),
            ApiError::NotReady {
                reason: NotReadyReason::NotPublished
            }
        );
        assert_eq!(
            align_error(&AlignError::NotReferenceVideo, 3),
            unsupported(UnsupportedReason::NotReferenceVideo)
        );
        assert_eq!(
            align_error(&AlignError::NoReferenceFrame, 3),
            unsupported(UnsupportedReason::NoReferenceFrame)
        );
        assert_eq!(
            align_error(&AlignError::Store(StoreError::Discarded), 3),
            ApiError::Io {
                kind: IoKind::Discarded,
                net: None
            }
        );
    }

    #[test]
    fn labels_name_their_params_from_the_common_catalog() {
        let level = interp(Interp::Msg(Label {
            id: "syn-level",
            args: [4, 1, 0, 0],
        }));
        let InterpView::Msg { message } = level else {
            panic!("message attendu");
        };
        assert_eq!(message.id, "syn-level");
        assert_eq!(
            message.params,
            [
                ("major".to_owned(), ParamValue::Int(4)),
                ("minor".to_owned(), ParamValue::Int(1))
            ]
        );
        // Interprétation propre à une norme, sans paramètre.
        let own = interp(Interp::Msg(Label {
            id: "syn-mpeg2-top-field",
            args: [0, 0, 0, 0],
        }));
        assert!(matches!(own, InterpView::Msg { message } if message.params.is_empty()));
        assert_eq!(
            interp(Interp::Name("High")),
            InterpView::Name {
                name: "High".to_owned()
            }
        );
    }

    #[test]
    fn every_track_kind_status_and_time_is_mirrored() {
        let unit = |kind, time_kind| Unit {
            pid: 0x101,
            seq: 4,
            offset: 188,
            size: 10,
            kind,
            time_kind,
            pts33: Some(9),
            raw_time: None,
            samples: None,
            duration: None,
            time: None,
            seg: None,
            seg_hint: 1,
            damaged: true,
        };
        let track = |kind, status| TrackUnits {
            pid: 0x101,
            kind,
            unit: UnitKind::Section,
            rule: AlignRule::StartsIn,
            status,
            units: vec![unit(UnitKind::Section, TimeKind::Arrival)],
            unplaced: 2,
        };
        let a = CoreAlignment {
            video_pid: 0x100,
            pres_idx: 7,
            order: PtsOrder::Presentation,
            time: 3_600,
            duration: 3_600,
            captions: true,
            start_lost: Some(LostWhy::PesStart),
            tracks: vec![
                track(
                    TrackKind::Audio(Some(AudioCodec::Eac3)),
                    AlignStatus::Complete,
                ),
                track(TrackKind::Audio(None), AlignStatus::Partial),
                track(
                    TrackKind::Subtitles,
                    AlignStatus::NearDiscontinuity { unaligned: 3 },
                ),
                track(TrackKind::Teletext, AlignStatus::Complete),
                track(TrackKind::Scte35, AlignStatus::Complete),
                track(TrackKind::VideoOther, AlignStatus::Complete),
                track(TrackKind::Data, AlignStatus::Complete),
            ],
        };
        let v = alignment(&a, 0x100, false);
        assert_eq!(
            (v.video, v.pres_idx, v.order),
            (0x100, 7, PtsOrderName::Presentation)
        );
        let kinds: Vec<_> = v.tracks.iter().map(|t| t.kind).collect();
        assert_eq!(
            kinds,
            [
                TrackKindName::Audio {
                    codec: Some(AudioCodecName::Eac3)
                },
                TrackKindName::Audio { codec: None },
                TrackKindName::Subtitles,
                TrackKindName::Teletext,
                TrackKindName::Scte35,
                TrackKindName::VideoOther,
                TrackKindName::Data,
            ]
        );
        assert_eq!(
            v.tracks[2].status,
            AlignStatusName::NearDiscontinuity { unaligned: 3 }
        );
        assert_eq!(v.start_lost, Some(LostWhyName::PesStart));
        assert_eq!(v.tracks[1].status, AlignStatusName::Partial);
        assert!(v.tracks.iter().all(|t| t.unit == UnitKindName::Section));
        let u = v.tracks[0].units[0];
        assert_eq!(
            (u.kind, u.time_kind, u.pts33, u.seg_hint, u.damaged),
            (
                UnitKindName::Section,
                TimeKindName::Arrival,
                Some(9),
                1,
                true
            )
        );
    }

    #[test]
    fn small_enums_are_mirrored() {
        let names = [
            audio_codec(AudioCodec::AacAdts),
            audio_codec(AudioCodec::AacLatm),
            audio_codec(AudioCodec::Ac3),
            audio_codec(AudioCodec::MpegAudio),
            audio_codec(AudioCodec::Aac),
        ];
        assert_eq!(
            names,
            [
                AudioCodecName::AacAdts,
                AudioCodecName::AacLatm,
                AudioCodecName::Ac3,
                AudioCodecName::MpegAudio,
                AudioCodecName::Aac
            ]
        );
        assert_eq!(unit_kind(UnitKind::AudioFrame), UnitKindName::AudioFrame);
        assert_eq!(unit_kind(UnitKind::Pes), UnitKindName::Pes);
        assert_eq!(time_kind(TimeKind::Pts), TimeKindName::Pts);
        assert_eq!(time_kind(TimeKind::Derived), TimeKindName::Derived);
        assert_eq!(time_kind(TimeKind::None), TimeKindName::None);
        assert_eq!(align_rule(AlignRule::Overlap), AlignRuleName::Overlap);
        assert_eq!(
            align_rule(AlignRule::LastAtOrBefore),
            AlignRuleName::LastAtOrBefore
        );
        assert_eq!(pts_order(PtsOrder::Decode), PtsOrderName::Decode);
        let chromas = [Chroma::Monochrome, Chroma::C420, Chroma::C444].map(chroma);
        assert_eq!(
            chromas,
            [ChromaName::Monochrome, ChromaName::C420, ChromaName::C444]
        );
        assert_eq!(slice_shape(SliceShape::Rows), SliceShapeName::Rows);
        assert_eq!(slice_shape(SliceShape::Runs), SliceShapeName::Runs);
        assert_eq!(
            pic_structure(PicStructure::TopField),
            PicStructureName::TopField
        );
        assert_eq!(param_kind(ParamKind::Sps), ParamSetName::Sps);
        assert_eq!(param_kind(ParamKind::Pps), ParamSetName::Pps);
        let tiles = tile_grid(&TileGrid {
            ctb: 64,
            col_bd: vec![0, 10, 20],
            row_bd: vec![0, 12],
            width: 1280,
            height: 768,
        });
        assert_eq!((tiles.col_bd.len(), tiles.width), (3, 1280));
    }

    #[test]
    fn sequence_picture_and_grids_are_mirrored() {
        let seq = SeqInfo {
            codec: Codec::Hevc,
            profile: Interp::Name("Main 10"),
            level: None,
            tier: Some(Interp::Name("Main")),
            width: 1280,
            height: 720,
            coded_width: 1280,
            coded_height: 768,
            frame_rate: Some(Ratio { num: 50, den: 1 }),
            scan: Scan::Unknown,
            sar: Some(Ratio { num: 1, den: 1 }),
            dar: None,
            chroma: Chroma::C422,
            bit_depth_luma: 10,
            bit_depth_chroma: 10,
            ctb_size: Some(64),
        };
        let v = seq_info(&seq);
        assert_eq!(v.codec, CodecName::Hevc);
        assert_eq!(v.frame_rate, Some(RatioView { num: 50, den: 1 }));
        assert_eq!(
            (v.scan, v.chroma, v.ctb_size),
            (ScanName::Unknown, ChromaName::C422, Some(64))
        );
        let pic = PicInfo {
            picture: PictureType::B,
            nal_unit_type: Some(1),
            nal_unit_name: Some("TRAIL_R"),
            temporal_reference: Some(3),
            structure: PicStructure::BottomField,
            scan: Scan::Progressive,
            slices: 2,
            tiles: Some(4),
            params: vec![
                ParamKind::Vps,
                ParamKind::Mpeg2Sequence,
                ParamKind::Mpeg2Gop,
            ],
            sei: true,
            timecode: Some(Timecode {
                hours: 1,
                minutes: 2,
                seconds: 3,
                frames: 4,
                drop_frame: true,
            }),
            afd: Some(8),
        };
        let p = pic_info(&pic);
        assert_eq!(p.picture, PictureKind::B);
        assert_eq!(p.nal_unit_name.as_deref(), Some("TRAIL_R"));
        assert_eq!(p.structure, PicStructureName::BottomField);
        assert_eq!(
            p.param_sets,
            [
                ParamSetName::Vps,
                ParamSetName::SeqHeader,
                ParamSetName::GopHeader,
                ParamSetName::Sei
            ]
        );
        assert_eq!(
            p.timecode.map(|t| (t.frames, t.drop_frame)),
            Some((4, true))
        );
        let grid = SliceGrid {
            block: 64,
            width_blocks: 20,
            height_blocks: 12,
            structure: PicStructure::Frame,
            shape: SliceShape::Fmo,
            slices: vec![SliceArea {
                index: 0,
                first_block: 0,
                picture: PictureType::I,
                dependent_segments: 1,
                slice_group: Some(2),
                runs: vec![BlockRun {
                    y: 0,
                    x0: 0,
                    x1: 20,
                }],
            }],
        };
        let g = slice_grid(&grid);
        assert_eq!(
            (g.shape, g.structure),
            (SliceShapeName::Fmo, PicStructureName::Frame)
        );
        assert_eq!(
            g.slices[0].runs,
            [BlockRunView {
                y: 0,
                x0: 0,
                x1: 20
            }]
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
        assert_eq!(
            root(kind),
            RootInfo::TransportStream {
                packet_size: 188,
                arrival: ArrivalSource::Estimated,
            }
        );
        kind
    }

    /// RPT.ARRIVAL.01 : l'horodatage d'un TS de 192 octets n'est pas lu, l'arrivée y est
    /// estimée comme pour 188.
    #[ma_trace::covers("RPT.ARRIVAL.01")]
    #[test]
    fn ts_192_root_says_its_arrival_is_estimated() {
        use ma_open::FormatReader as _;
        let mut head = vec![0xFF_u8; 192 * 8];
        for p in head.chunks_mut(192) {
            p[4..8].copy_from_slice(&[0x47, 0x1F, 0xFF, 0x10]);
        }
        let kind = ma_open::TsReader::default()
            .detect(&head)
            .expect("tête TS 192");
        assert_eq!(
            root(kind),
            RootInfo::TransportStream {
                packet_size: 192,
                arrival: ArrivalSource::Estimated,
            }
        );
    }
}
