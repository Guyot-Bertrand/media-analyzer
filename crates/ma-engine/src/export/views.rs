//! Export du contenu de la vue courante (RPT.EXPORT.01) : structure, arbre syntaxique d'une
//! image, données Séquence et Image, résumé TR 101 290, débits ; tâche de fond
//! `JobKind::Export`, comme l'export du rapport.
//!
//! - **Lecture** : les données de la vue sont lues par les fonctions internes des requêtes de
//!   l'écran (`structure::read_on`, `syntax::FrameJob`, `syntax::data`, `transport::dashboard`,
//!   `transport::bitrate_stats` : une seule source de vérité), la base sur la voie des analyses
//!   (`ReadLane::Analysis`), jamais sur la voie des requêtes de l'écran. Les octets d'une AU se
//!   lisent par la source de la piste, comme pour `syntax_frame`. La vue tient en mémoire (un
//!   arbre, une image, un tableau de bord), comme la réponse de sa requête.
//! - **Annulation** : consultée après la lecture des données (et pendant le parcours de POC des
//!   données d'image), avant chaque bloc de [`VIEW_CHUNK`] lignes et à la fin ; une tâche
//!   annulée finit `Cancelled`.
//! - **Progression** : lignes écrites / lignes de la vue.
//! - **Écriture** : [`super::atomic::AtomicFile`], comme l'export du rapport : annulé ou en
//!   échec, rien au chemin demandé.
//! - **Formats** : voir `ExportedView` (contrat). CSV : mêmes règles que le rapport
//!   (`csv::field`, `csv::params`) ; texte : titres et valeurs d'énumération rendus par Fluent,
//!   noms d'éléments de norme non traduits, nombres décimaux avec le séparateur de la langue
//!   (`export-view-decimal-separator`).

use std::fmt::Write as _;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;

use ma_core::MsgDef;
use ma_open::{MediaFile, SyntaxAccess};
use ma_store::ReadLane;

use super::atomic::{self, AtomicFile};
use super::{JobSink, Sink, csv, progress, text};
use crate::api::{
    ApiError, AudioCodecName, BitrateStats, ChromaName, CodecName, ExportFormat, ExportedView,
    FrameData, IndicatorStateName, InterpView, JobResult, JobStep, LeadingName, Locale, MsgRef,
    NodeKind, NodeState, NodeValue, ParamSetName, ParamValue, PicStructureName, PictureKind,
    RapName, RatioView, ScanName, SeqInfoView, StreamKindName, StructureNode, SyntaxFrame,
    TrDashboard, UnitTreeView, ViewExport,
};
use crate::fluent::Renderer;
use crate::hooks::{ExportHook, ExportPoint};
use crate::messages as msg;
use crate::sched::{CancelToken, JobCtx};
use crate::syntax::FrameJob;
use crate::transport::Snapshot;
use crate::{structure, syntax, transport};

/// Lignes écrites entre deux consultations de l'annulation (et deux progressions).
pub(crate) const VIEW_CHUNK: usize = 256;

/// Places décimales de `share`.
const SHARE_PLACES: usize = 6;
/// Places décimales d'un débit.
const BPS_PLACES: usize = 3;

/// Données à lire pour la vue (sources prises à la demande, sur le fil appelant).
pub(crate) enum ViewSource {
    Structure,
    SyntaxTree(FrameJob),
    FrameData {
        acc: Arc<SyntaxAccess>,
        video: u32,
        decode_idx: u32,
    },
    TrSummary {
        snap: Option<Snapshot>,
        pids: Vec<u16>,
    },
    Bitrates {
        snap: Option<Snapshot>,
        window_ms: u32,
    },
}

/// Export à faire : média de la session, fichier analysé (en-tête du texte), demande, langue
/// du texte, source des données.
pub(crate) struct ViewJob {
    pub media: Arc<dyn MediaFile>,
    pub file: String,
    pub export: ViewExport,
    pub locale: Locale,
    pub source: ViewSource,
}

impl ViewSource {
    /// Lit les données de la vue sur la voie des analyses et en tire les lignes.
    fn table(&self, media: &dyn MediaFile, cancel: &CancelToken) -> Result<Table, ApiError> {
        let lane = ReadLane::Analysis;
        Ok(match self {
            ViewSource::Structure => {
                let s = structure::read_on(media, lane)?;
                let mut rows = Vec::new();
                structure_rows(&s.root, 0, None, &mut rows);
                Table {
                    columns: STRUCTURE,
                    rows,
                }
            }
            ViewSource::SyntaxTree(job) => Table {
                columns: SYNTAX_TREE,
                rows: syntax_rows(&job.run(cancel)?),
            },
            ViewSource::FrameData {
                acc,
                video,
                decode_idx,
            } => {
                let d = syntax::data(acc, *video, *decode_idx, lane, cancel)?;
                let mut rows = picture_rows(&d);
                if let Some(s) = &d.sequence {
                    rows.extend(sequence_rows(s));
                }
                Table {
                    columns: FRAME_DATA,
                    rows,
                }
            }
            ViewSource::TrSummary { snap, pids } => Table {
                columns: TR_SUMMARY,
                rows: tr_rows(&transport::dashboard(media, *snap, pids, lane)?),
            },
            ViewSource::Bitrates { snap, window_ms } => Table {
                columns: BITRATES,
                rows: bitrate_rows(&transport::bitrate_stats(
                    media.store(),
                    *snap,
                    *window_ms,
                    lane,
                )?),
            },
        })
    }
}

// ------------------------------------------------------------------------------ cellules

/// Valeur d'une cellule : son écriture CSV (stable en toute langue) et son texte.
#[derive(Debug, Clone, PartialEq)]
enum Cell {
    /// CSV vide, texte « — ».
    Absent,
    /// Écrite telle quelle dans les deux formats (nombre entier, nom normatif, identifiant).
    Plain(String),
    /// Nombre décimal : point en CSV, séparateur de la langue dans le texte ; vide ou « — » s'il
    /// n'est pas fini.
    Decimal(f64, usize),
    /// Octet : décimal en CSV, `0x1B` dans le texte.
    Byte(u8),
    /// Valeur d'énumération : nom du contrat en CSV, rendu Fluent dans le texte.
    Enum(&'static str, MsgDef),
    /// Nom de norme : nom du contrat en CSV, nom normatif non traduit dans le texte.
    Name(&'static str, &'static str),
    /// Liste de noms de norme : `;` en CSV, `export-view-list-separator` dans le texte.
    Names(Vec<(&'static str, &'static str)>),
    /// Message : identifiant en CSV (suivi de `;nom=valeur` si `params`), rendu dans le texte.
    Msg { m: MsgRef, params: bool },
    /// Nœud d'un arbre : son nom en CSV, indenté de deux espaces par niveau dans le texte.
    Tree(usize, String),
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "entiers et références passés tels quels, rendus par `to_string`"
)]
fn num(v: impl ToString) -> Cell {
    Cell::Plain(v.to_string())
}

fn opt<T: ToString>(v: Option<T>) -> Cell {
    v.map_or(Cell::Absent, |v| num(v))
}

fn decimal(v: Option<f64>, places: usize) -> Cell {
    v.filter(|v| v.is_finite())
        .map_or(Cell::Absent, |v| Cell::Decimal(v, places))
}

/// `v` avec `places` décimales et un point.
fn fixed(v: f64, places: usize) -> String {
    format!("{v:.places$}")
}

impl Cell {
    fn csv(&self) -> String {
        match self {
            Cell::Absent => String::new(),
            Cell::Plain(s) | Cell::Tree(_, s) => s.clone(),
            Cell::Decimal(v, p) => fixed(*v, *p),
            Cell::Byte(b) => b.to_string(),
            Cell::Enum(name, _) | Cell::Name(name, _) => (*name).to_owned(),
            Cell::Names(names) => names.iter().map(|n| n.0).collect::<Vec<_>>().join(";"),
            Cell::Msg { m, params } => {
                let p = csv::params(m);
                if *params && !p.is_empty() {
                    format!("{};{p}", m.id)
                } else {
                    m.id.clone()
                }
            }
        }
    }

    fn text(&self, t: &Text) -> String {
        match self {
            Cell::Absent => text::ABSENT.to_owned(),
            Cell::Plain(s) => s.clone(),
            Cell::Decimal(v, p) => fixed(*v, *p).replace('.', &t.decimal),
            Cell::Byte(b) => format!("0x{b:02X}"),
            Cell::Enum(_, def) => t.plain(*def),
            Cell::Name(_, name) => (*name).to_owned(),
            Cell::Names(names) => names.iter().map(|n| n.1).collect::<Vec<_>>().join(&t.list),
            Cell::Msg { m, .. } => t.renderer.render(m),
            Cell::Tree(depth, s) => format!("{}{s}", "  ".repeat(*depth)),
        }
    }
}

type Row = Vec<Cell>;

/// Colonne : nom CSV, titre du texte (`None` : colonne du CSV seul, `depth`).
struct Column(&'static str, Option<MsgDef>);

/// Lignes d'une vue et leurs colonnes.
struct Table {
    columns: &'static [Column],
    rows: Vec<Row>,
}

/// Rendu du texte dans une langue.
struct Text {
    renderer: Renderer,
    decimal: String,
    list: String,
}

impl Text {
    fn new(locale: Locale) -> Text {
        let renderer = Renderer::new(locale);
        let decimal = renderer.render(&MsgRef::plain(msg::EXPORT_VIEW_DECIMAL_SEPARATOR));
        let list = renderer.render(&MsgRef::plain(msg::EXPORT_VIEW_LIST_SEPARATOR));
        Text {
            renderer,
            decimal,
            list,
        }
    }

    fn plain(&self, def: MsgDef) -> String {
        self.renderer.render(&MsgRef::plain(def))
    }

    fn with(&self, def: MsgDef, params: Vec<(&str, ParamValue)>) -> String {
        self.renderer.render(&MsgRef::with(def, params))
    }
}

// ------------------------------------------------------------------------------ structure

const STRUCTURE: &[Column] = &[
    Column("depth", None),
    Column("id", Some(msg::EXPORT_VIEW_COL_ID)),
    Column("kind", Some(msg::EXPORT_VIEW_COL_KIND)),
    Column("pid", Some(msg::EXPORT_VIEW_COL_PID)),
    Column("program", Some(msg::EXPORT_VIEW_COL_PROGRAM)),
    Column("stream_type", Some(msg::EXPORT_VIEW_COL_STREAM_TYPE)),
    Column("codec", Some(msg::EXPORT_VIEW_COL_CODEC)),
    Column("state", Some(msg::EXPORT_VIEW_COL_STATE)),
    Column("errors", Some(msg::EXPORT_VIEW_COL_ERRORS)),
    Column("warnings", Some(msg::EXPORT_VIEW_COL_WARNINGS)),
];

fn codec(c: CodecName) -> Cell {
    match c {
        CodecName::H264 => Cell::Name("h264", "H.264"),
        CodecName::Hevc => Cell::Name("hevc", "HEVC"),
        CodecName::Mpeg2 => Cell::Name("mpeg2", "MPEG-2"),
    }
}

fn audio_codec(c: AudioCodecName) -> Cell {
    match c {
        AudioCodecName::AacAdts => Cell::Name("aac_adts", "AAC (ADTS)"),
        AudioCodecName::AacLatm => Cell::Name("aac_latm", "AAC (LATM)"),
        AudioCodecName::Ac3 => Cell::Name("ac3", "AC-3"),
        AudioCodecName::Eac3 => Cell::Name("eac3", "E-AC-3"),
        AudioCodecName::Ac4 => Cell::Name("ac4", "AC-4"),
        AudioCodecName::MpegAudio => Cell::Name("mpeg_audio", "MPEG Audio"),
    }
}

fn stream_kind(k: StreamKindName) -> Cell {
    match k {
        StreamKindName::Video => Cell::Enum("video", msg::EXPORT_VIEW_KIND_VIDEO),
        StreamKindName::Audio { .. } => Cell::Enum("audio", msg::EXPORT_VIEW_KIND_AUDIO),
        StreamKindName::Subtitles => Cell::Enum("subtitles", msg::EXPORT_VIEW_KIND_SUBTITLES),
        StreamKindName::Teletext => Cell::Enum("teletext", msg::EXPORT_VIEW_KIND_TELETEXT),
        StreamKindName::Scte35 => Cell::Name("scte35", "SCTE-35"),
        StreamKindName::Data => Cell::Enum("data", msg::EXPORT_VIEW_KIND_DATA),
    }
}

fn node_state(s: NodeState) -> Cell {
    match s {
        NodeState::Error => Cell::Enum("error", msg::EXPORT_VIEW_NODE_ERROR),
        NodeState::Warning => Cell::Enum("warning", msg::EXPORT_VIEW_NODE_WARNING),
        NodeState::Ok => Cell::Enum("ok", msg::EXPORT_VIEW_NODE_OK),
        NodeState::Pending => Cell::Enum("pending", msg::EXPORT_VIEW_NODE_PENDING),
    }
}

/// Nature, PID, programme (celui du nœud, ou `program` hérité), `stream_type` et codec d'un
/// nœud.
fn node_cells(kind: &NodeKind, program: Option<u16>) -> [Cell; 5] {
    match kind {
        NodeKind::TransportStream { .. } => [
            Cell::Enum("transport_stream", msg::EXPORT_VIEW_KIND_TRANSPORT_STREAM),
            Cell::Absent,
            Cell::Absent,
            Cell::Absent,
            Cell::Absent,
        ],
        NodeKind::Pat | NodeKind::Cat | NodeKind::Sdt => {
            let name = match kind {
                NodeKind::Pat => Cell::Name("pat", "PAT"),
                NodeKind::Cat => Cell::Name("cat", "CAT"),
                _ => Cell::Name("sdt", "SDT"),
            };
            [name, Cell::Absent, Cell::Absent, Cell::Absent, Cell::Absent]
        }
        NodeKind::Program { program, .. } => [
            Cell::Enum("program", msg::EXPORT_VIEW_KIND_PROGRAM),
            Cell::Absent,
            num(program),
            Cell::Absent,
            Cell::Absent,
        ],
        NodeKind::Stream {
            pid,
            stream_type,
            kind,
            codec: video,
            ..
        } => {
            let codec = match (video, kind) {
                (Some(c), _) => codec(*c),
                (None, StreamKindName::Audio { codec: Some(a) }) => audio_codec(*a),
                (None, _) => Cell::Absent,
            };
            [
                stream_kind(*kind),
                num(pid),
                opt(program),
                Cell::Byte(*stream_type),
                codec,
            ]
        }
        NodeKind::RawEs { codec: c, .. } => [
            Cell::Enum("raw_es", msg::EXPORT_VIEW_KIND_RAW_ES),
            Cell::Absent,
            Cell::Absent,
            Cell::Absent,
            codec(*c),
        ],
        NodeKind::Other { .. } => [
            Cell::Enum("other", msg::EXPORT_VIEW_KIND_OTHER),
            Cell::Absent,
            Cell::Absent,
            Cell::Absent,
            Cell::Absent,
        ],
    }
}

fn structure_rows(n: &StructureNode, depth: usize, program: Option<u16>, rows: &mut Vec<Row>) {
    let [kind, pid, prog, stream_type, codec] = node_cells(&n.kind, program);
    let program = match n.kind {
        NodeKind::Program { program, .. } => Some(program),
        _ => program,
    };
    rows.push(vec![
        num(depth),
        Cell::Tree(depth, n.id.clone()),
        kind,
        pid,
        prog,
        stream_type,
        codec,
        node_state(n.state),
        num(n.errors),
        num(n.warnings),
    ]);
    for c in &n.children {
        structure_rows(c, depth + 1, program, rows);
    }
}

// ------------------------------------------------------------------------------ syntaxe

const SYNTAX_TREE: &[Column] = &[
    Column("tree", Some(msg::EXPORT_VIEW_COL_TREE)),
    Column("unit", Some(msg::EXPORT_VIEW_COL_UNIT)),
    Column("depth", None),
    Column("name", Some(msg::EXPORT_VIEW_COL_NAME)),
    Column("idx", Some(msg::EXPORT_VIEW_COL_IDX)),
    Column("bit_offset", Some(msg::EXPORT_VIEW_COL_BIT_OFFSET)),
    Column("bit_len", Some(msg::EXPORT_VIEW_COL_BIT_LEN)),
    Column("value", Some(msg::EXPORT_VIEW_COL_VALUE)),
    Column("interp", Some(msg::EXPORT_VIEW_COL_INTERP)),
    Column("fault_id", Some(msg::EXPORT_VIEW_COL_FAULT_ID)),
    Column("fault_clause", Some(msg::EXPORT_VIEW_COL_FAULT_CLAUSE)),
];

fn interp(i: Option<&InterpView>) -> Cell {
    match i {
        None => Cell::Absent,
        Some(InterpView::Name { name }) => Cell::Plain(name.clone()),
        Some(InterpView::Msg { message }) => Cell::Msg {
            m: message.clone(),
            params: true,
        },
    }
}

fn node_value(v: Option<NodeValue>) -> Cell {
    match v {
        None => Cell::Absent,
        Some(NodeValue::U { value }) => num(value),
        Some(NodeValue::S { value }) => num(value),
        Some(NodeValue::Flag { value }) => num(u8::from(value)),
        Some(NodeValue::Opaque) => Cell::Enum("opaque", msg::EXPORT_VIEW_OPAQUE),
    }
}

/// Lignes des nœuds de l'arbre `t`, `unit`-ième de l'arbre `tree` ; profondeur tirée des
/// sous-arbres (`children`, contigus, parent avant enfants).
fn tree_rows(tree: &Cell, unit: usize, t: &UnitTreeView, rows: &mut Vec<Row>) {
    let mut open: Vec<u32> = Vec::new();
    for (i, n) in t.nodes.iter().enumerate() {
        let i = u32::try_from(i).unwrap_or(u32::MAX);
        while open.last().is_some_and(|&end| end <= i) {
            open.pop();
        }
        let depth = open.len();
        if n.children.0 < n.children.1 {
            open.push(n.children.1);
        }
        let idx = if n.idx.is_empty() {
            Cell::Absent
        } else {
            let mut s = String::new();
            for k in &n.idx {
                let _ = write!(s, "[{k}]");
            }
            Cell::Plain(s)
        };
        let (fault, clause) = match &n.fault {
            None => (Cell::Absent, Cell::Absent),
            Some(m) => {
                let clause = m.params.iter().find_map(|(k, v)| match v {
                    ParamValue::Text(c) if k == "clause" => Some(Cell::Plain(c.clone())),
                    _ => None,
                });
                (
                    Cell::Msg {
                        m: m.clone(),
                        params: false,
                    },
                    clause.unwrap_or(Cell::Absent),
                )
            }
        };
        rows.push(vec![
            tree.clone(),
            num(unit),
            num(depth),
            Cell::Tree(depth, n.name.clone()),
            idx,
            num(n.bit_offset),
            num(n.bit_len),
            node_value(n.value),
            interp(n.interp.as_ref()),
            fault,
            clause,
        ]);
    }
}

fn syntax_rows(f: &SyntaxFrame) -> Vec<Row> {
    let mut rows = Vec::new();
    let active = f
        .active
        .iter()
        .flat_map(|a| a.trees.iter().map(|u| &u.tree));
    for (k, t) in active.enumerate() {
        let tree = Cell::Enum("active", msg::EXPORT_VIEW_TREE_ACTIVE);
        tree_rows(&tree, k, t, &mut rows);
    }
    for (k, u) in f.units.iter().enumerate() {
        let tree = Cell::Enum("picture", msg::EXPORT_VIEW_TREE_PICTURE);
        tree_rows(&tree, k, &u.tree, &mut rows);
    }
    rows
}

// ------------------------------------------------------------------------------ Séquence, Image

const FRAME_DATA: &[Column] = &[
    Column("scope", Some(msg::EXPORT_VIEW_COL_SCOPE)),
    Column("key", Some(msg::EXPORT_VIEW_COL_KEY)),
    Column("value", Some(msg::EXPORT_VIEW_COL_VALUE)),
];

fn picture_kind(p: PictureKind) -> Cell {
    match p {
        PictureKind::I => Cell::Name("I", "I"),
        PictureKind::P => Cell::Name("P", "P"),
        PictureKind::B => Cell::Name("B", "B"),
    }
}

fn rap(r: RapName) -> Cell {
    match r {
        RapName::None => Cell::Enum("none", msg::EXPORT_VIEW_RAP_NONE),
        RapName::Idr => Cell::Name("idr", "IDR"),
        RapName::Cra => Cell::Name("cra", "CRA"),
        RapName::Bla => Cell::Name("bla", "BLA"),
        RapName::Recovery => Cell::Enum("recovery", msg::EXPORT_VIEW_RAP_RECOVERY),
        RapName::Intra { closed_gop: false } => {
            Cell::Enum("intra_open_gop", msg::EXPORT_VIEW_RAP_INTRA_OPEN_GOP)
        }
        RapName::Intra { closed_gop: true } => {
            Cell::Enum("intra_closed_gop", msg::EXPORT_VIEW_RAP_INTRA_CLOSED_GOP)
        }
    }
}

fn leading(l: LeadingName) -> Cell {
    match l {
        LeadingName::None => Cell::Enum("none", msg::EXPORT_VIEW_LEADING_NONE),
        LeadingName::Skippable => Cell::Enum("skippable", msg::EXPORT_VIEW_LEADING_SKIPPABLE),
        LeadingName::Decodable => Cell::Enum("decodable", msg::EXPORT_VIEW_LEADING_DECODABLE),
    }
}

fn pic_structure(s: PicStructureName) -> Cell {
    match s {
        PicStructureName::Frame => Cell::Enum("frame", msg::EXPORT_VIEW_STRUCTURE_FRAME),
        PicStructureName::TopField => Cell::Enum("top_field", msg::EXPORT_VIEW_STRUCTURE_TOP_FIELD),
        PicStructureName::BottomField => {
            Cell::Enum("bottom_field", msg::EXPORT_VIEW_STRUCTURE_BOTTOM_FIELD)
        }
        PicStructureName::FieldPair => {
            Cell::Enum("field_pair", msg::EXPORT_VIEW_STRUCTURE_FIELD_PAIR)
        }
        PicStructureName::Mbaff => Cell::Name("mbaff", "MBAFF"),
    }
}

fn scan(s: ScanName) -> Cell {
    match s {
        ScanName::Progressive => Cell::Enum("progressive", msg::EXPORT_VIEW_SCAN_PROGRESSIVE),
        ScanName::Interlaced => Cell::Enum("interlaced", msg::EXPORT_VIEW_SCAN_INTERLACED),
        ScanName::Unknown => Cell::Enum("unknown", msg::EXPORT_VIEW_SCAN_UNKNOWN),
    }
}

fn chroma(c: ChromaName) -> Cell {
    match c {
        ChromaName::Monochrome => Cell::Enum("monochrome", msg::EXPORT_VIEW_CHROMA_MONOCHROME),
        ChromaName::C420 => Cell::Name("c420", "4:2:0"),
        ChromaName::C422 => Cell::Name("c422", "4:2:2"),
        ChromaName::C444 => Cell::Name("c444", "4:4:4"),
    }
}

fn param_set(p: ParamSetName) -> (&'static str, &'static str) {
    match p {
        ParamSetName::Vps => ("vps", "VPS"),
        ParamSetName::Sps => ("sps", "SPS"),
        ParamSetName::Pps => ("pps", "PPS"),
        ParamSetName::Sei => ("sei", "SEI"),
        ParamSetName::Aud => ("aud", "AUD"),
        ParamSetName::SeqHeader => ("seq_header", "sequence_header"),
        ParamSetName::SeqExt => ("seq_ext", "sequence_extension"),
        ParamSetName::GopHeader => ("gop_header", "group_of_pictures_header"),
    }
}

fn ratio(r: Option<RatioView>) -> Cell {
    r.map_or(Cell::Absent, |r| {
        Cell::Plain(format!("{}:{}", r.num, r.den))
    })
}

/// Clé : traduite (`Enum`) ou nom de norme (`Name`).
fn key(csv: &'static str, def: MsgDef) -> Cell {
    Cell::Enum(csv, def)
}

/// Lignes `picture` : entrée d'index, taille, POC, données de l'image.
fn picture_rows(d: &FrameData) -> Vec<Row> {
    let picture = || Cell::Enum("picture", msg::EXPORT_VIEW_SCOPE_PICTURE);
    let e = &d.entry;
    let p = &d.pic;
    let timecode = p.timecode.map_or(Cell::Absent, |t| {
        let sep = if t.drop_frame { ';' } else { ':' };
        Cell::Plain(format!(
            "{:02}:{:02}:{:02}{sep}{:02}",
            t.hours, t.minutes, t.seconds, t.frames
        ))
    });
    let param_sets = if p.param_sets.is_empty() {
        Cell::Absent
    } else {
        Cell::Names(p.param_sets.iter().map(|s| param_set(*s)).collect())
    };
    [
        (key("video", msg::EXPORT_VIEW_KEY_VIDEO), num(d.video)),
        (
            key("entry.decode_idx", msg::EXPORT_VIEW_KEY_DECODE_IDX),
            num(e.decode_idx),
        ),
        (
            key("entry.pres_idx", msg::EXPORT_VIEW_KEY_PRES_IDX),
            num(e.pres_idx),
        ),
        (key("entry.time", msg::EXPORT_VIEW_KEY_TIME), num(e.time)),
        (
            key("entry.picture", msg::EXPORT_VIEW_KEY_ENTRY_PICTURE),
            picture_kind(e.picture),
        ),
        (key("entry.rap", msg::EXPORT_VIEW_KEY_RAP), rap(e.rap)),
        (
            key("entry.leading", msg::EXPORT_VIEW_KEY_LEADING),
            leading(e.leading),
        ),
        (key("size", msg::EXPORT_VIEW_KEY_SIZE), num(d.size)),
        (Cell::Name("poc", "PicOrderCntVal"), opt(d.poc)),
        (
            key("pic.picture", msg::EXPORT_VIEW_KEY_PIC_PICTURE),
            picture_kind(p.picture),
        ),
        (
            Cell::Name("pic.nal_unit_type", "nal_unit_type"),
            opt(p.nal_unit_type),
        ),
        (
            key("pic.nal_unit_name", msg::EXPORT_VIEW_KEY_NAL_UNIT_NAME),
            p.nal_unit_name.clone().map_or(Cell::Absent, Cell::Plain),
        ),
        (
            Cell::Name("pic.temporal_reference", "temporal_reference"),
            opt(p.temporal_reference),
        ),
        (
            key("pic.structure", msg::EXPORT_VIEW_KEY_STRUCTURE),
            pic_structure(p.structure),
        ),
        (key("pic.scan", msg::EXPORT_VIEW_KEY_SCAN), scan(p.scan)),
        (
            key("pic.slices", msg::EXPORT_VIEW_KEY_SLICES),
            num(p.slices),
        ),
        (key("pic.tiles", msg::EXPORT_VIEW_KEY_TILES), opt(p.tiles)),
        (
            key("pic.param_sets", msg::EXPORT_VIEW_KEY_PARAM_SETS),
            param_sets,
        ),
        (key("pic.timecode", msg::EXPORT_VIEW_KEY_TIMECODE), timecode),
        (Cell::Name("pic.afd", "active_format"), opt(p.afd)),
    ]
    .into_iter()
    .map(|(k, v)| vec![picture(), k, v])
    .collect()
}

/// Lignes `sequence` : séquence active de l'image.
fn sequence_rows(s: &SeqInfoView) -> impl Iterator<Item = Row> {
    let sequence = || Cell::Enum("sequence", msg::EXPORT_VIEW_SCOPE_SEQUENCE);
    [
        (key("codec", msg::EXPORT_VIEW_COL_CODEC), codec(s.codec)),
        (
            key("profile", msg::EXPORT_VIEW_KEY_PROFILE),
            interp(Some(&s.profile)),
        ),
        (
            key("level", msg::EXPORT_VIEW_KEY_LEVEL),
            interp(s.level.as_ref()),
        ),
        (
            key("tier", msg::EXPORT_VIEW_KEY_TIER),
            interp(s.tier.as_ref()),
        ),
        (key("width", msg::EXPORT_VIEW_KEY_WIDTH), num(s.width)),
        (key("height", msg::EXPORT_VIEW_KEY_HEIGHT), num(s.height)),
        (
            key("coded_width", msg::EXPORT_VIEW_KEY_CODED_WIDTH),
            num(s.coded_width),
        ),
        (
            key("coded_height", msg::EXPORT_VIEW_KEY_CODED_HEIGHT),
            num(s.coded_height),
        ),
        (
            key("frame_rate", msg::EXPORT_VIEW_KEY_FRAME_RATE),
            ratio(s.frame_rate),
        ),
        (key("scan", msg::EXPORT_VIEW_KEY_SCAN), scan(s.scan)),
        (key("sar", msg::EXPORT_VIEW_KEY_SAR), ratio(s.sar)),
        (key("dar", msg::EXPORT_VIEW_KEY_DAR), ratio(s.dar)),
        (key("chroma", msg::EXPORT_VIEW_KEY_CHROMA), chroma(s.chroma)),
        (
            key("bit_depth_luma", msg::EXPORT_VIEW_KEY_BIT_DEPTH_LUMA),
            num(s.bit_depth_luma),
        ),
        (
            key("bit_depth_chroma", msg::EXPORT_VIEW_KEY_BIT_DEPTH_CHROMA),
            num(s.bit_depth_chroma),
        ),
        (
            key("ctb_size", msg::EXPORT_VIEW_KEY_CTB_SIZE),
            opt(s.ctb_size),
        ),
    ]
    .into_iter()
    .map(move |(k, v)| vec![sequence(), k, v])
}

// ------------------------------------------------------------------------------ TR 101 290

const TR_SUMMARY: &[Column] = &[
    Column("indicator", Some(msg::EXPORT_VIEW_COL_INDICATOR)),
    Column("pid", Some(msg::EXPORT_VIEW_COL_PID)),
    Column("program", Some(msg::EXPORT_VIEW_COL_PROGRAM)),
    Column("state", Some(msg::EXPORT_VIEW_COL_STATE)),
    Column("checks", Some(msg::EXPORT_VIEW_COL_CHECKS)),
    Column("total", Some(msg::EXPORT_VIEW_COL_TOTAL)),
    Column("first_packet", Some(msg::EXPORT_VIEW_COL_FIRST_PACKET)),
    Column("first_offset", Some(msg::EXPORT_VIEW_COL_FIRST_OFFSET)),
    Column("last_packet", Some(msg::EXPORT_VIEW_COL_LAST_PACKET)),
    Column("last_offset", Some(msg::EXPORT_VIEW_COL_LAST_OFFSET)),
];

fn indicator_state(s: IndicatorStateName) -> Cell {
    match s {
        IndicatorStateName::Pending => Cell::Enum("pending", msg::EXPORT_VIEW_INDICATOR_PENDING),
        IndicatorStateName::Correct => Cell::Enum("correct", msg::EXPORT_VIEW_INDICATOR_CORRECT),
        IndicatorStateName::NotEvaluable => {
            Cell::Enum("not_evaluable", msg::EXPORT_VIEW_INDICATOR_NOT_EVALUABLE)
        }
        IndicatorStateName::Warning => Cell::Enum("warning", msg::EXPORT_VIEW_INDICATOR_WARNING),
        IndicatorStateName::Error => Cell::Enum("error", msg::EXPORT_VIEW_INDICATOR_ERROR),
        IndicatorStateName::Disabled => Cell::Enum("disabled", msg::EXPORT_VIEW_INDICATOR_DISABLED),
    }
}

fn tr_rows(d: &TrDashboard) -> Vec<Row> {
    let summary_cells = |i: Option<usize>| -> [Cell; 5] {
        match i.map(|i| &d.summary[i]) {
            None => [
                Cell::Absent,
                Cell::Absent,
                Cell::Absent,
                Cell::Absent,
                Cell::Absent,
            ],
            Some(s) => [
                num(s.total),
                num(s.first.packet),
                num(s.first.offset),
                num(s.last.packet),
                num(s.last.offset),
            ],
        }
    };
    let mut used = vec![false; d.summary.len()];
    let mut rows = Vec::with_capacity(d.states.len() + d.summary.len());
    for r in &d.states {
        let i = d
            .summary
            .iter()
            .position(|s| s.indicator == r.indicator && s.pid == r.pid);
        if let Some(i) = i {
            used[i] = true;
        }
        let mut row = vec![
            Cell::Name(r.indicator.code(), r.indicator.code()),
            opt(r.pid),
            opt(r.program),
            indicator_state(r.state),
            num(r.checks),
        ];
        row.extend(summary_cells(i));
        rows.push(row);
    }
    for (i, s) in d.summary.iter().enumerate().filter(|(i, _)| !used[*i]) {
        let mut row = vec![
            Cell::Name(s.indicator.code(), s.indicator.code()),
            opt(s.pid),
            Cell::Absent,
            Cell::Absent,
            Cell::Absent,
        ];
        row.extend(summary_cells(Some(i)));
        rows.push(row);
    }
    rows
}

// ------------------------------------------------------------------------------ débits

const BITRATES: &[Column] = &[
    Column("pid", Some(msg::EXPORT_VIEW_COL_PID)),
    Column("packets", Some(msg::EXPORT_VIEW_COL_PACKETS)),
    Column("share", Some(msg::EXPORT_VIEW_COL_SHARE)),
    Column("mean_bps", Some(msg::EXPORT_VIEW_COL_MEAN_BPS)),
    Column("min_bps", Some(msg::EXPORT_VIEW_COL_MIN_BPS)),
    Column("max_bps", Some(msg::EXPORT_VIEW_COL_MAX_BPS)),
];

fn bitrate_rows(b: &BitrateStats) -> Vec<Row> {
    let mut rows = vec![vec![
        Cell::Enum("", msg::EXPORT_VIEW_MULTIPLEX),
        num(b.total_packets),
        decimal((b.total_packets > 0).then_some(1.0), SHARE_PLACES),
        decimal(b.mux_bps, BPS_PLACES),
        Cell::Absent,
        Cell::Absent,
    ]];
    rows.extend(b.pids.iter().map(|p| {
        vec![
            num(p.pid),
            num(p.packets),
            decimal(Some(p.share), SHARE_PLACES),
            decimal(p.mean_bps, BPS_PLACES),
            decimal(p.min_bps, BPS_PLACES),
            decimal(p.max_bps, BPS_PLACES),
        ]
    }));
    rows
}

// ------------------------------------------------------------------------------ écriture

/// Ligne de titre du texte : vue et fichier.
fn title(t: &Text, view: &ExportedView, file: &str) -> String {
    let file = ("file", ParamValue::Text(file.to_owned()));
    match view {
        ExportedView::Structure => t.with(msg::EXPORT_VIEW_TITLE_STRUCTURE, vec![file]),
        ExportedView::SyntaxTree { video, decode_idx } => t.with(
            msg::EXPORT_VIEW_TITLE_SYNTAX_TREE,
            vec![
                file,
                ("video", ParamValue::UInt(u64::from(*video))),
                ("decode_idx", ParamValue::UInt(u64::from(*decode_idx))),
            ],
        ),
        ExportedView::FrameData { video, decode_idx } => t.with(
            msg::EXPORT_VIEW_TITLE_FRAME_DATA,
            vec![
                file,
                ("video", ParamValue::UInt(u64::from(*video))),
                ("decode_idx", ParamValue::UInt(u64::from(*decode_idx))),
            ],
        ),
        ExportedView::TrSummary { pids } if pids.is_empty() => {
            t.with(msg::EXPORT_VIEW_TITLE_TR_SUMMARY, vec![file])
        }
        ExportedView::TrSummary { pids } => {
            let pids: Vec<String> = pids.iter().map(ToString::to_string).collect();
            t.with(
                msg::EXPORT_VIEW_TITLE_TR_SUMMARY_PIDS,
                vec![file, ("pids", ParamValue::Text(pids.join(&t.list)))],
            )
        }
        ExportedView::Bitrates { window_ms } => t.with(
            msg::EXPORT_VIEW_TITLE_BITRATES,
            vec![file, ("window_ms", ParamValue::UInt(u64::from(*window_ms)))],
        ),
    }
}

/// Format des lignes : CSV, ou texte dans une langue.
enum Format {
    Csv,
    Text(Box<Text>),
}

impl Format {
    /// Ligne d'en-tête (CSV) ou en-tête du texte (titre, date, ligne vide, titres des colonnes).
    fn header(&self, table: &Table, view: &ExportedView, file: &str, date: &str) -> String {
        match self {
            Format::Csv => {
                let names: Vec<&str> = table.columns.iter().map(|c| c.0).collect();
                format!("{}\n", names.join(","))
            }
            Format::Text(t) => {
                let titles: Vec<String> = table
                    .columns
                    .iter()
                    .filter_map(|c| c.1.map(|d| t.plain(d)))
                    .collect();
                let date = t.with(
                    msg::EXPORT_REPORT_DATE,
                    vec![("date", ParamValue::Text(date.to_owned()))],
                );
                format!(
                    "{}\n{}\n\n{}\n",
                    text::one_line(&title(t, view, file)),
                    text::one_line(&date),
                    titles.join("\t")
                )
            }
        }
    }

    /// Ajoute la ligne `row` (colonnes de `columns`) à `out`, fin de ligne comprise.
    fn row(&self, out: &mut String, columns: &[Column], row: &Row) {
        match self {
            Format::Csv => {
                for (i, cell) in row.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    csv::field(out, &cell.csv());
                }
            }
            Format::Text(t) => {
                let cells = columns
                    .iter()
                    .zip(row)
                    .filter(|(c, _)| c.1.is_some())
                    .map(|(_, cell)| text::one_line(&cell.text(t)));
                for (i, cell) in cells.enumerate() {
                    if i > 0 {
                        out.push('\t');
                    }
                    out.push_str(&cell);
                }
            }
        }
        out.push('\n');
    }
}

/// Écrit les lignes de `table` dans `out` par blocs de [`VIEW_CHUNK`] ; annulation consultée
/// avant chaque bloc et à la fin ; avancement `Writing` après chaque bloc, puis `Finishing` à 1.
fn write_rows(
    sink: &dyn Sink,
    format: &Format,
    table: &Table,
    out: &mut dyn Write,
) -> Result<u64, ApiError> {
    let total = table.rows.len() as u64;
    let mut written = 0u64;
    let mut text = String::new();
    for chunk in table.rows.chunks(VIEW_CHUNK) {
        if sink.cancelled() {
            return Err(ApiError::Cancelled);
        }
        text.clear();
        for row in chunk {
            format.row(&mut text, table.columns, row);
        }
        out.write_all(text.as_bytes()).map_err(|e| atomic::io(&e))?;
        written += chunk.len() as u64;
        sink.progress(progress(written, total), JobStep::Writing);
        sink.point(ExportPoint::PageWritten);
    }
    if sink.cancelled() {
        return Err(ApiError::Cancelled);
    }
    sink.progress(1.0, JobStep::Finishing);
    Ok(written)
}

/// Travail de la tâche : lit les données de la vue, écrit l'export, rend `JobResult::Unit`.
///
/// # Errors
/// Celles de la requête de la vue (`NotReady { NotCommitted }`, `UnknownFrame`, `Io`, erreurs
/// de la base…), `Cancelled`, `Io` de l'écriture (dossier absent, droits, destination qui est
/// un dossier).
pub(crate) fn run(
    ctx: &JobCtx,
    job: &ViewJob,
    hook: Option<&ExportHook>,
) -> Result<JobResult, ApiError> {
    let sink = JobSink { ctx, hook };
    if sink.cancelled() {
        return Err(ApiError::Cancelled);
    }
    let table = job.source.table(job.media.as_ref(), &ctx.cancel)?;
    sink.point(ExportPoint::Counted);
    if sink.cancelled() {
        return Err(ApiError::Cancelled);
    }
    sink.progress(0.0, JobStep::Writing);
    let format = match job.export.format {
        ExportFormat::Csv => Format::Csv,
        ExportFormat::Text => Format::Text(Box::new(Text::new(job.locale))),
    };
    let mut file = AtomicFile::create(Path::new(&job.export.path))?;
    let header = format.header(&table, &job.export.view, &job.file, &text::now_utc());
    file.writer()
        .write_all(header.as_bytes())
        .map_err(|e| atomic::io(&e))?;
    write_rows(&sink, &format, &table, file.writer())?;
    file.commit()?;
    Ok(JobResult::Unit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell as StdCell, RefCell};

    use serde::Serialize;

    use crate::api::{
        IndicatorRow, OccurrenceRef, PidRateView, SummaryRow, SyntaxNodeView, TrIndicatorCode,
        TreeEnd,
    };

    /// Nom serde d'une valeur : la chaîne d'une énumération unitaire, l'étiquette `type` d'une
    /// énumération étiquetée.
    fn serde_name<T: Serialize>(v: &T) -> String {
        let v = serde_json::to_value(v).unwrap();
        v.as_str()
            .map(str::to_owned)
            .or_else(|| v["type"].as_str().map(str::to_owned))
            .unwrap()
    }

    fn same<T: Serialize + std::fmt::Debug>(values: &[T], cell: impl Fn(&T) -> Cell) {
        for v in values {
            assert_eq!(cell(v).csv(), serde_name(v), "{v:?}");
        }
    }

    /// Les valeurs d'énumération écrites dans le CSV sont les noms du contrat.
    #[test]
    fn csv_names_are_the_contract_names() {
        same(
            &[
                NodeState::Error,
                NodeState::Warning,
                NodeState::Ok,
                NodeState::Pending,
            ],
            |v| node_state(*v),
        );
        same(
            &[
                IndicatorStateName::Pending,
                IndicatorStateName::Correct,
                IndicatorStateName::NotEvaluable,
                IndicatorStateName::Warning,
                IndicatorStateName::Error,
                IndicatorStateName::Disabled,
            ],
            |v| indicator_state(*v),
        );
        same(&[CodecName::H264, CodecName::Hevc, CodecName::Mpeg2], |v| {
            codec(*v)
        });
        same(
            &[
                AudioCodecName::AacAdts,
                AudioCodecName::AacLatm,
                AudioCodecName::Ac3,
                AudioCodecName::Eac3,
                AudioCodecName::Ac4,
                AudioCodecName::MpegAudio,
            ],
            |v| audio_codec(*v),
        );
        same(
            &[
                StreamKindName::Video,
                StreamKindName::Audio { codec: None },
                StreamKindName::Subtitles,
                StreamKindName::Teletext,
                StreamKindName::Scte35,
                StreamKindName::Data,
            ],
            |v| stream_kind(*v),
        );
        let kinds = [
            NodeKind::TransportStream {
                ts_id: None,
                packet_size: 188,
            },
            NodeKind::Pat,
            NodeKind::Cat,
            NodeKind::Sdt,
            NodeKind::Program {
                program: 1,
                pmt_pid: 0x1000,
                pcr_pid: None,
                service_name: None,
                provider: None,
            },
            NodeKind::RawEs {
                codec: CodecName::H264,
                video: 0,
            },
            NodeKind::Other { name: "x".into() },
        ];
        same(&kinds, |k| node_cells(k, None)[0].clone());
        let views = [
            ExportedView::Structure,
            ExportedView::SyntaxTree {
                video: 0,
                decode_idx: 0,
            },
            ExportedView::FrameData {
                video: 0,
                decode_idx: 0,
            },
            ExportedView::TrSummary { pids: Vec::new() },
            ExportedView::Bitrates { window_ms: 0 },
        ];
        let names: Vec<String> = views.iter().map(serde_name).collect();
        assert_eq!(
            names,
            [
                "structure",
                "syntax_tree",
                "frame_data",
                "tr_summary",
                "bitrates"
            ]
        );
    }

    /// Valeurs des données Séquence et Image : noms du contrat aussi.
    #[test]
    fn frame_data_names_are_the_contract_names() {
        same(&[PictureKind::I, PictureKind::P, PictureKind::B], |v| {
            picture_kind(*v)
        });
        same(
            &[
                RapName::None,
                RapName::Idr,
                RapName::Cra,
                RapName::Bla,
                RapName::Recovery,
            ],
            |v| rap(*v),
        );
        for closed_gop in [false, true] {
            let v = RapName::Intra { closed_gop };
            assert!(rap(v).csv().starts_with(&serde_name(&v)), "{v:?}");
        }
        same(
            &[
                LeadingName::None,
                LeadingName::Skippable,
                LeadingName::Decodable,
            ],
            |v| leading(*v),
        );
        same(
            &[
                PicStructureName::Frame,
                PicStructureName::TopField,
                PicStructureName::BottomField,
                PicStructureName::FieldPair,
                PicStructureName::Mbaff,
            ],
            |v| pic_structure(*v),
        );
        same(
            &[
                ScanName::Progressive,
                ScanName::Interlaced,
                ScanName::Unknown,
            ],
            |v| scan(*v),
        );
        same(
            &[
                ChromaName::Monochrome,
                ChromaName::C420,
                ChromaName::C422,
                ChromaName::C444,
            ],
            |v| chroma(*v),
        );
        same(
            &[
                ParamSetName::Vps,
                ParamSetName::Sps,
                ParamSetName::Pps,
                ParamSetName::Sei,
                ParamSetName::Aud,
                ParamSetName::SeqHeader,
                ParamSetName::SeqExt,
                ParamSetName::GopHeader,
            ],
            |v| Cell::Name(param_set(*v).0, ""),
        );
    }

    /// Chaque valeur traduite de l'export rend un texte du catalogue (jamais l'identifiant de
    /// repli), différent en français et en anglais pour les titres des colonnes.
    #[test]
    fn every_title_and_value_is_rendered() {
        let (fr, en) = (Text::new(Locale::Fr), Text::new(Locale::En));
        for columns in [STRUCTURE, SYNTAX_TREE, FRAME_DATA, TR_SUMMARY, BITRATES] {
            for c in columns.iter().filter_map(|c| c.1) {
                assert_ne!(fr.plain(c), c.id, "{}", c.id);
                assert_ne!(en.plain(c), c.id, "{}", c.id);
            }
        }
        for def in crate::messages::MESSAGES
            .iter()
            .filter(|d| d.id.starts_with("export-view-") && d.params.is_empty())
        {
            assert_ne!(fr.plain(*def), def.id);
            assert_ne!(en.plain(*def), def.id);
        }
        assert_eq!((fr.decimal.as_str(), en.decimal.as_str()), (",", "."));
        assert_eq!(en.list, ", ");
    }

    fn leaf(name: &str, children: (u32, u32)) -> SyntaxNodeView {
        SyntaxNodeView {
            name: name.to_owned(),
            idx: Vec::new(),
            bit_offset: 0,
            bit_len: 1,
            value: Some(NodeValue::Flag { value: true }),
            interp: None,
            fault: None,
            children,
        }
    }

    /// Profondeur tirée des sous-arbres contigus ; indices, drapeaux, valeurs opaques, faute.
    #[test]
    fn tree_rows_follow_the_subtrees() {
        let mut nodes = vec![
            leaf("root", (1, 5)),
            leaf("a", (2, 4)),
            leaf("a1", (3, 4)),
            leaf("a11", (4, 4)),
            leaf("b", (5, 5)),
        ];
        nodes[2].idx = vec![2, 0];
        nodes[3].value = Some(NodeValue::Opaque);
        nodes[4].fault = Some(MsgRef {
            id: "syn-x".into(),
            params: vec![
                ("clause".into(), ParamValue::Text("H.264 §1, a".into())),
                ("value".into(), ParamValue::Int(3)),
            ],
        });
        nodes[4].interp = Some(InterpView::Msg {
            message: MsgRef {
                id: "syn-level".into(),
                params: vec![("major".into(), ParamValue::UInt(3))],
            },
        });
        let t = UnitTreeView {
            nodes,
            end: TreeEnd::Complete,
            stream_len: 1,
            capped: false,
            emulation: Vec::new(),
        };
        let mut rows = Vec::new();
        tree_rows(
            &Cell::Enum("picture", msg::EXPORT_VIEW_TREE_PICTURE),
            2,
            &t,
            &mut rows,
        );
        let csv: Vec<String> = rows
            .iter()
            .map(|r| {
                let mut out = String::new();
                Format::Csv.row(&mut out, SYNTAX_TREE, r);
                out
            })
            .collect();
        assert_eq!(
            csv,
            [
                "picture,2,0,root,,0,1,1,,,\n",
                "picture,2,1,a,,0,1,1,,,\n",
                "picture,2,2,a1,[2][0],0,1,1,,,\n",
                "picture,2,3,a11,,0,1,opaque,,,\n",
                "picture,2,1,b,,0,1,1,syn-level;major=3,syn-x,\"H.264 §1, a\"\n",
            ]
        );
        let fr = Format::Text(Box::new(Text::new(Locale::Fr)));
        let mut out = String::new();
        fr.row(&mut out, SYNTAX_TREE, &rows[3]);
        assert_eq!(out, "Image\t2\t      a11\t—\t0\t1\tNon détaillé\t—\t—\t—\n");
    }

    fn occurrence(packet: u64) -> OccurrenceRef {
        OccurrenceRef {
            packet,
            offset: packet * 188,
            arrival: None,
            frame: None,
        }
    }

    /// Un état prend le résumé de son (indicateur, PID) ; un résumé sans état suit les états.
    #[test]
    fn tr_rows_join_states_and_summaries() {
        let state = |pid, program| IndicatorRow {
            indicator: TrIndicatorCode::Continuity,
            pid,
            program,
            state: IndicatorStateName::Error,
            checks: 9,
            mean_bps: None,
        };
        let summary = |indicator, pid, total| SummaryRow {
            indicator,
            pid,
            total,
            first: occurrence(1),
            last: occurrence(total),
        };
        let d = TrDashboard {
            analysis: None,
            states: vec![state(Some(256), Some(1)), state(Some(257), Some(1))],
            summary: vec![
                summary(TrIndicatorCode::Continuity, Some(256), 4),
                summary(TrIndicatorCode::Pat, None, 2),
            ],
        };
        let csv: Vec<String> = tr_rows(&d)
            .iter()
            .map(|r| r.iter().map(Cell::csv).collect::<Vec<_>>().join(","))
            .collect();
        assert_eq!(
            csv,
            [
                "1.4,256,1,error,9,4,1,188,4,752",
                "1.4,257,1,error,9,,,,,",
                "1.3,,,,,2,1,188,2,376",
            ]
        );
    }

    /// Multiplex en tête ; décimales fixes, point en CSV, séparateur de la langue en texte ;
    /// valeur non finie absente.
    #[test]
    fn bitrate_rows_have_fixed_decimals() {
        let b = BitrateStats {
            analysis: None,
            total_packets: 4,
            mux_bps: Some(1_000.0),
            pids: vec![PidRateView {
                pid: 0x100,
                packets: 1,
                share: 0.25,
                mean_bps: Some(250.0),
                min_bps: Some(f64::NAN),
                max_bps: None,
            }],
        };
        let rows = bitrate_rows(&b);
        let csv = |r: &Row| r.iter().map(Cell::csv).collect::<Vec<_>>().join(",");
        assert_eq!(csv(&rows[0]), ",4,1.000000,1000.000,,");
        assert_eq!(csv(&rows[1]), "256,1,0.250000,250.000,,");
        let fr = Text::new(Locale::Fr);
        let text: Vec<String> = rows[1].iter().map(|c| c.text(&fr)).collect();
        assert_eq!(text, ["256", "1", "0,250000", "250,000", "—", "—"]);
        assert_eq!(rows[0][0].text(&fr), "Multiplex");
        let empty = BitrateStats {
            analysis: None,
            total_packets: 0,
            mux_bps: None,
            pids: Vec::new(),
        };
        assert_eq!(csv(&bitrate_rows(&empty)[0]), ",0,,,,");
    }

    /// Relevé d'un parcours : avancement, blocs écrits ; annulé après `cancel_after` blocs.
    #[derive(Default)]
    struct Recorded {
        steps: RefCell<Vec<(f32, JobStep)>>,
        chunks: StdCell<usize>,
        cancel_after: Option<usize>,
    }

    impl Sink for Recorded {
        fn cancelled(&self) -> bool {
            self.cancel_after.is_some_and(|n| self.chunks.get() >= n)
        }

        fn progress(&self, fraction: f32, step: JobStep) {
            self.steps.borrow_mut().push((fraction, step));
        }

        fn point(&self, at: ExportPoint) {
            if at == ExportPoint::PageWritten {
                self.chunks.set(self.chunks.get() + 1);
            }
        }
    }

    fn table(n: usize) -> Table {
        Table {
            columns: BITRATES,
            rows: (0..n)
                .map(|i| {
                    vec![
                        num(i),
                        num(1),
                        Cell::Absent,
                        Cell::Absent,
                        Cell::Absent,
                        Cell::Absent,
                    ]
                })
                .collect(),
        }
    }

    /// Blocs de `VIEW_CHUNK` lignes, avancement croissant jusqu'à 1 puis `Finishing` ;
    /// annulation consultée avant chaque bloc.
    #[test]
    fn rows_are_written_by_chunks_and_cancellable() {
        let n = VIEW_CHUNK * 2 + 3;
        let sink = Recorded::default();
        let mut out = Vec::new();
        assert_eq!(
            write_rows(&sink, &Format::Csv, &table(n), &mut out),
            Ok(n as u64)
        );
        assert_eq!(out.split(|b| *b == b'\n').count() - 1, n);
        let steps = sink.steps.into_inner();
        assert_eq!(steps.len(), 4, "{steps:?}");
        assert!(steps.is_sorted_by(|a, b| a.0 <= b.0), "{steps:?}");
        assert_eq!(steps[2], (1.0, JobStep::Writing));
        assert_eq!(steps[3], (1.0, JobStep::Finishing));
        let sink = Recorded {
            cancel_after: Some(1),
            ..Recorded::default()
        };
        let mut out = Vec::new();
        assert_eq!(
            write_rows(&sink, &Format::Csv, &table(n), &mut out),
            Err(ApiError::Cancelled)
        );
        assert_eq!(out.split(|b| *b == b'\n').count() - 1, VIEW_CHUNK);
        // Vue vide : rien d'écrit, fin consultée.
        let sink = Recorded::default();
        assert_eq!(
            write_rows(&sink, &Format::Csv, &table(0), &mut Vec::new()),
            Ok(0)
        );
        assert_eq!(sink.steps.into_inner(), [(1.0, JobStep::Finishing)]);
    }
}
