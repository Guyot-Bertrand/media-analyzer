//! Export du contenu de la vue courante (RPT.EXPORT.01) : structure, arbre syntaxique d'une
//! image, données Séquence et Image, résumé TR 101 290, débits ; tâche de fond
//! `JobKind::Export`, comme l'export du rapport.
//!
//! - **Lecture** : les données de la vue sont lues par les fonctions internes des requêtes de
//!   l'écran (`structure::read_on`, `syntax::FrameJob`, `syntax::data`, `transport::dashboard`,
//!   `transport::bitrate_stats` : une seule source de vérité), la base sur la voie des analyses
//!   (`ReadLane::Analysis`), jamais sur la voie des requêtes de l'écran. Arbre syntaxique et
//!   données d'image : accès **de fond** à la syntaxe (`MediaFile::syntax_background`), AU
//!   relues par le lecteur des passes de fond (barrière de navigation), jamais par le cache de
//!   navigation, parcours de POC propre ; rien n'est gardé dans les AU de la session. L'identité
//!   du fichier est revalidée une fois au début de ces deux exports (un `stat`, sur le fil de la
//!   tâche) ; l'état constaté du fichier (modifié, tronqué) est celui que partagent ses sources.
//! - **Lignes** : tirées une à une de l'objet lu (l'arbre, la structure, le tableau de bord),
//!   jamais rassemblées : la mémoire de l'export est celle de la réponse de la requête, plus un
//!   bloc de [`VIEW_CHUNK`] lignes.
//! - **Annulation** : consultée pendant la lecture (le crochet de test passe par
//!   `ExportPoint::Reading` à chaque consultation de l'arbre syntaxique et des données d'image,
//!   parcours de POC compris), après la lecture, avant chaque bloc de [`VIEW_CHUNK`] lignes et à
//!   la fin ; une tâche annulée finit `Cancelled`.
//! - **Barrière de navigation** (`gate`, D5) : en décodage logiciel comme matériel, pendant une
//!   navigation active, une lecture d'AU de l'arbre syntaxique ou des données d'image (`read_at`
//!   du lecteur de fond partagé du média) attend à la barrière, au plus `gate::MAX_YIELD`, sauf
//!   dans la fenêtre libre qui suit chaque attente (`gate::FREE_BYTES` lus ou `gate::FREE_TIME`
//!   écoulé) : l'export ralentit mais avance, et son annulation, consultée entre deux lectures,
//!   reste prompte.
//! - **Progression** : lignes écrites / lignes de la vue (comptées sur l'objet lu).
//! - **Écriture** : [`crate::atomic::AtomicFile`], comme l'export du rapport : annulé ou en
//!   échec, rien au chemin demandé. Parcours des blocs : `super::blocks`, celui du rapport.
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

use super::{JobSink, Sink, blocks, csv, text};
use crate::api::{
    ApiError, AudioCodecName, BitrateStats, ChromaName, CodecName, ExportFormat, ExportedView,
    FrameData, IndicatorStateName, InterpView, JobResult, JobStep, LeadingName, Locale, MsgRef,
    NodeKind, NodeState, NodeValue, ParamSetName, ParamValue, PicStructureName, PictureKind,
    RapName, RatioView, ScanName, SeqInfoView, StreamKindName, StructureNode, SummaryRow,
    SyntaxFrame, SyntaxNodeView, TrDashboard, UnitTreeView, ViewExport,
};
use crate::atomic::{self, AtomicFile};
use crate::fluent::Renderer;
use crate::hooks::{ExportHook, ExportPoint};
use crate::messages as msg;
use crate::sched::JobCtx;
use crate::syntax::FrameJob;
use crate::transport::Snapshot;
use crate::{convert, structure, syntax, transport};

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
    /// Son contenu ouvert, que l'export ne remplace pas.
    pub session: Arc<crate::session::Session>,
    pub export: ViewExport,
    pub locale: Locale,
    pub source: ViewSource,
}

/// Données lues d'une vue : l'objet que rend sa requête, d'où les lignes sont tirées à la
/// demande ([`ViewData::rows`]).
enum ViewData {
    Structure(StructureNode),
    SyntaxTree(Box<SyntaxFrame>),
    FrameData(Box<FrameData>),
    TrSummary(TrDashboard),
    Bitrates(BitrateStats),
}

impl ViewSource {
    /// Lit les données de la vue sur la voie des analyses ; `cancelled` est consulté pendant la
    /// lecture de l'arbre syntaxique et des données d'image.
    fn read(
        &self,
        media: &dyn MediaFile,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<ViewData, ApiError> {
        let lane = ReadLane::Analysis;
        Ok(match self {
            ViewSource::Structure => ViewData::Structure(structure::read_on(media, lane)?.root),
            ViewSource::SyntaxTree(job) => {
                check_file(&job.acc)?;
                ViewData::SyntaxTree(Box::new(job.run(cancelled)?))
            }
            ViewSource::FrameData {
                acc,
                video,
                decode_idx,
            } => ViewData::FrameData(Box::new(syntax::data(
                check_file(acc)?,
                *video,
                *decode_idx,
                lane,
                cancelled,
            )?)),
            ViewSource::TrSummary { snap, pids } => {
                ViewData::TrSummary(transport::dashboard(media, *snap, pids, lane)?)
            }
            ViewSource::Bitrates { snap, window_ms } => ViewData::Bitrates(
                transport::bitrate_stats(media.store(), *snap, *window_ms, lane)?,
            ),
        })
    }
}

/// Identité du fichier revalidée une fois au début d'un export lu dans le fichier (un `stat`,
/// sur le fil de la tâche) : un fichier modifié que rien n'a encore constaté finit
/// `Io { Modified }`, jamais un export fait d'octets d'un autre fichier ; rend `acc`.
fn check_file(acc: &Arc<SyntaxAccess>) -> Result<&Arc<SyntaxAccess>, ApiError> {
    acc.check_file().map_err(|e| convert::au_read_error(&e))?;
    Ok(acc)
}

impl ViewData {
    fn columns(&self) -> &'static [Column] {
        match self {
            ViewData::Structure(_) => STRUCTURE,
            ViewData::SyntaxTree(_) => SYNTAX_TREE,
            ViewData::FrameData(_) => FRAME_DATA,
            ViewData::TrSummary(_) => TR_SUMMARY,
            ViewData::Bitrates(_) => BITRATES,
        }
    }

    /// Lignes de la vue, comptées sans être faites.
    fn total(&self) -> u64 {
        match self {
            ViewData::Structure(root) => structure_len(root),
            ViewData::SyntaxTree(f) => syntax_trees(f).map(|(_, _, t)| t.nodes.len() as u64).sum(),
            ViewData::FrameData(d) => frame_data_rows(d).count() as u64,
            ViewData::TrSummary(d) => tr_rows(d).count() as u64,
            ViewData::Bitrates(b) => 1 + b.pids.len() as u64,
        }
    }

    /// Lignes de la vue, faites une à une à la demande.
    fn rows(&self) -> Box<dyn Iterator<Item = Row> + '_> {
        match self {
            ViewData::Structure(root) => Box::new(StructureRows {
                stack: vec![(root, 0, None)],
            }),
            ViewData::SyntaxTree(f) => Box::new(syntax_rows(f)),
            ViewData::FrameData(d) => Box::new(frame_data_rows(d)),
            ViewData::TrSummary(d) => Box::new(tr_rows(d)),
            ViewData::Bitrates(b) => Box::new(bitrate_rows(b)),
        }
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
        AudioCodecName::Aac => Cell::Name("aac", "AAC"),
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
        NodeState::Partial => Cell::Enum("partial", msg::EXPORT_VIEW_NODE_PARTIAL),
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
        NodeKind::Program {
            program, pmt_pid, ..
        } => [
            Cell::Enum("program", msg::EXPORT_VIEW_KIND_PROGRAM),
            num(pmt_pid),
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
        NodeKind::Manifest { .. } => [
            Cell::Enum("manifest", msg::EXPORT_VIEW_KIND_MANIFEST),
            Cell::Absent,
            Cell::Absent,
            Cell::Absent,
            Cell::Absent,
        ],
        NodeKind::Variant { codecs, .. } => [
            Cell::Enum("variant", msg::EXPORT_VIEW_KIND_VARIANT),
            Cell::Absent,
            Cell::Absent,
            Cell::Absent,
            codecs.clone().map_or(Cell::Absent, Cell::Plain),
        ],
        NodeKind::Period { .. } => name_and_codec(Cell::Name("period", "Period"), None),
        NodeKind::AdaptationSet { codecs, .. } => name_and_codec(
            Cell::Name("adaptation_set", "AdaptationSet"),
            codecs.as_ref(),
        ),
        NodeKind::DashRepresentation { codecs, .. } => name_and_codec(
            Cell::Name("representation", "Representation"),
            codecs.as_ref(),
        ),
        NodeKind::EventStream { .. } => {
            name_and_codec(Cell::Name("event_stream", "EventStream"), None)
        }
        NodeKind::Rendition { .. } => [
            Cell::Enum("rendition", msg::EXPORT_VIEW_KIND_RENDITION),
            Cell::Absent,
            Cell::Absent,
            Cell::Absent,
            Cell::Absent,
        ],
        NodeKind::Bmff { .. }
        | NodeKind::Movie { .. }
        | NodeKind::InitSegment { .. }
        | NodeKind::Track { .. } => mp4_cells(kind),
    }
}

/// Cellules d'un élément d'un MPD : son nom normatif et son codec.
fn name_and_codec(name: Cell, codec: Option<&String>) -> [Cell; 5] {
    let codec = codec.cloned().map_or(Cell::Absent, Cell::Plain);
    [name, Cell::Absent, Cell::Absent, Cell::Absent, codec]
}

/// Cellules d'un nœud MP4 (M8b) : noms normatifs ; la colonne du PID porte le `track_ID` d'une
/// piste, celle du codec la marque majeure de la racine ou le format de l'entrée d'une piste.
fn mp4_cells(kind: &NodeKind) -> [Cell; 5] {
    let absent = || {
        [
            Cell::Absent,
            Cell::Absent,
            Cell::Absent,
            Cell::Absent,
            Cell::Absent,
        ]
    };
    match kind {
        NodeKind::Bmff { major_brand, .. } => [
            Cell::Name("bmff", "ISO BMFF"),
            Cell::Absent,
            Cell::Absent,
            Cell::Absent,
            major_brand.clone().map_or(Cell::Absent, Cell::Plain),
        ],
        NodeKind::Movie { .. } => [
            Cell::Name("movie", "moov"),
            Cell::Absent,
            Cell::Absent,
            Cell::Absent,
            Cell::Absent,
        ],
        NodeKind::InitSegment { .. } => [
            Cell::Name("init_segment", "init"),
            Cell::Absent,
            Cell::Absent,
            Cell::Absent,
            Cell::Absent,
        ],
        NodeKind::Track {
            track_id,
            kind,
            codec,
            ..
        } => [
            stream_kind(*kind),
            num(track_id),
            Cell::Absent,
            Cell::Absent,
            codec.clone().map_or(Cell::Absent, Cell::Plain),
        ],
        _ => absent(),
    }
}

/// Nœuds de l'arbre de `root`.
fn structure_len(root: &StructureNode) -> u64 {
    1 + root.children.iter().map(structure_len).sum::<u64>()
}

/// Lignes de la structure en préordre : pile des nœuds à écrire (nœud, profondeur, programme
/// hérité), bornée par la profondeur de l'arbre fois sa largeur.
struct StructureRows<'a> {
    stack: Vec<(&'a StructureNode, usize, Option<u16>)>,
}

impl Iterator for StructureRows<'_> {
    type Item = Row;

    fn next(&mut self) -> Option<Row> {
        let (n, depth, program) = self.stack.pop()?;
        let [kind, pid, prog, stream_type, codec] = node_cells(&n.kind, program);
        let program = match n.kind {
            NodeKind::Program { program, .. } => Some(program),
            _ => program,
        };
        self.stack
            .extend(n.children.iter().rev().map(|c| (c, depth + 1, program)));
        Some(vec![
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
        ])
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
/// sous-arbres (`children`, contigus, parent avant enfants) : pile des fins des sous-arbres
/// ouverts, bornée par la profondeur.
struct TreeRows<'a> {
    tree: Cell,
    unit: usize,
    nodes: std::iter::Enumerate<std::slice::Iter<'a, SyntaxNodeView>>,
    open: Vec<u32>,
}

impl<'a> TreeRows<'a> {
    fn new(tree: Cell, unit: usize, t: &'a UnitTreeView) -> TreeRows<'a> {
        TreeRows {
            tree,
            unit,
            nodes: t.nodes.iter().enumerate(),
            open: Vec::new(),
        }
    }
}

impl Iterator for TreeRows<'_> {
    type Item = Row;

    fn next(&mut self) -> Option<Row> {
        let (i, n) = self.nodes.next()?;
        let i = u32::try_from(i).unwrap_or(u32::MAX);
        while self.open.last().is_some_and(|&end| end <= i) {
            self.open.pop();
        }
        let depth = self.open.len();
        if n.children.0 < n.children.1 {
            self.open.push(n.children.1);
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
        Some(vec![
            self.tree.clone(),
            num(self.unit),
            num(depth),
            Cell::Tree(depth, n.name.clone()),
            idx,
            num(n.bit_offset),
            num(n.bit_len),
            node_value(n.value),
            interp(n.interp.as_ref()),
            fault,
            clause,
        ])
    }
}

/// Arbres de l'image dans l'ordre de l'export : jeux actifs (arbre de gauche), puis unités de
/// l'image (arbre de droite) ; chacun avec son rang dans son arbre.
fn syntax_trees(f: &SyntaxFrame) -> impl Iterator<Item = (Cell, usize, &UnitTreeView)> {
    let active = f
        .active
        .iter()
        .flat_map(|a| a.trees.iter().map(|u| &u.tree))
        .enumerate()
        .map(|(k, t)| (Cell::Enum("active", msg::EXPORT_VIEW_TREE_ACTIVE), k, t));
    let picture = f.units.iter().enumerate().map(|(k, u)| {
        (
            Cell::Enum("picture", msg::EXPORT_VIEW_TREE_PICTURE),
            k,
            &u.tree,
        )
    });
    active.chain(picture)
}

fn syntax_rows(f: &SyntaxFrame) -> impl Iterator<Item = Row> + '_ {
    syntax_trees(f).flat_map(|(tree, unit, t)| TreeRows::new(tree, unit, t))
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
        PictureKind::Unknown => Cell::Name("UNKNOWN", "?"),
    }
}

fn rap(r: RapName) -> Cell {
    match r {
        RapName::None => Cell::Enum("none", msg::EXPORT_VIEW_RAP_NONE),
        RapName::Idr => Cell::Name("idr", "IDR"),
        RapName::Cra => Cell::Name("cra", "CRA"),
        RapName::Bla => Cell::Name("bla", "BLA"),
        RapName::Recovery => Cell::Enum("recovery", msg::EXPORT_VIEW_RAP_RECOVERY),
        RapName::Intra { .. } => Cell::Enum("intra", msg::EXPORT_VIEW_RAP_INTRA),
    }
}

/// Ligne `entry.rap.closed_gop` (0 ou 1) : seulement pour `intra`, seul point de reprise qui a
/// ce champ (`RapName::Intra`).
fn closed_gop_row(r: RapName) -> Option<(Cell, Cell)> {
    match r {
        RapName::Intra { closed_gop } => Some((
            Cell::Name("entry.rap.closed_gop", "closed_gop"),
            num(u8::from(closed_gop)),
        )),
        _ => None,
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

/// Clé traduite : en CSV, chemin du champ dans `FrameData` (`entry.rap`, `sequence.width`…) ;
/// dans le texte, son libellé Fluent `def`. Les clés qui sont des noms d'éléments de norme
/// (`nal_unit_type`…) s'écrivent `Cell::Name`, non traduites.
fn key(csv: &'static str, def: MsgDef) -> Cell {
    Cell::Enum(csv, def)
}

/// Lignes `picture` : entrée d'index, taille, POC, données de l'image ; `entry.rap.closed_gop`
/// (0 ou 1) suit `entry.rap` pour un point de reprise `intra` (MPEG-2), comme son champ serde.
fn picture_rows(d: &FrameData) -> impl Iterator<Item = Row> {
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
    let head = [
        (key("video", msg::EXPORT_VIEW_KEY_VIDEO), num(d.video)),
        (
            key("entry.decode_idx", msg::EXPORT_VIEW_KEY_DECODE_IDX),
            num(e.decode_idx),
        ),
        (
            key("entry.pres_idx", msg::EXPORT_VIEW_KEY_PRES_IDX),
            num(e.pres_idx),
        ),
        (
            key("entry.time", msg::EXPORT_VIEW_KEY_TIME),
            opt((!e.pts_unknown).then_some(e.time)),
        ),
        (
            key("entry.picture", msg::EXPORT_VIEW_KEY_ENTRY_PICTURE),
            picture_kind(e.picture),
        ),
        (key("entry.rap", msg::EXPORT_VIEW_KEY_RAP), rap(e.rap)),
    ];
    let tail = [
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
    ];
    head.into_iter()
        .chain(closed_gop_row(e.rap))
        .chain(tail)
        .map(move |(k, v)| vec![picture(), k, v])
}

/// Lignes des données Séquence et Image : `picture`, puis `sequence` s'il y en a une.
fn frame_data_rows(d: &FrameData) -> impl Iterator<Item = Row> + '_ {
    picture_rows(d).chain(d.sequence.iter().flat_map(sequence_rows))
}

/// Lignes `sequence` : séquence active de l'image.
fn sequence_rows(s: &SeqInfoView) -> impl Iterator<Item = Row> {
    let sequence = || Cell::Enum("sequence", msg::EXPORT_VIEW_SCOPE_SEQUENCE);
    [
        (
            key("sequence.codec", msg::EXPORT_VIEW_COL_CODEC),
            codec(s.codec),
        ),
        (
            key("sequence.profile", msg::EXPORT_VIEW_KEY_PROFILE),
            interp(Some(&s.profile)),
        ),
        (
            key("sequence.level", msg::EXPORT_VIEW_KEY_LEVEL),
            interp(s.level.as_ref()),
        ),
        (
            key("sequence.tier", msg::EXPORT_VIEW_KEY_TIER),
            interp(s.tier.as_ref()),
        ),
        (
            key("sequence.width", msg::EXPORT_VIEW_KEY_WIDTH),
            num(s.width),
        ),
        (
            key("sequence.height", msg::EXPORT_VIEW_KEY_HEIGHT),
            num(s.height),
        ),
        (
            key("sequence.coded_width", msg::EXPORT_VIEW_KEY_CODED_WIDTH),
            num(s.coded_width),
        ),
        (
            key("sequence.coded_height", msg::EXPORT_VIEW_KEY_CODED_HEIGHT),
            num(s.coded_height),
        ),
        (
            key("sequence.frame_rate", msg::EXPORT_VIEW_KEY_FRAME_RATE),
            ratio(s.frame_rate),
        ),
        (
            key("sequence.scan", msg::EXPORT_VIEW_KEY_SCAN),
            scan(s.scan),
        ),
        (key("sequence.sar", msg::EXPORT_VIEW_KEY_SAR), ratio(s.sar)),
        (key("sequence.dar", msg::EXPORT_VIEW_KEY_DAR), ratio(s.dar)),
        (
            key("sequence.chroma", msg::EXPORT_VIEW_KEY_CHROMA),
            chroma(s.chroma),
        ),
        (
            key(
                "sequence.bit_depth_luma",
                msg::EXPORT_VIEW_KEY_BIT_DEPTH_LUMA,
            ),
            num(s.bit_depth_luma),
        ),
        (
            key(
                "sequence.bit_depth_chroma",
                msg::EXPORT_VIEW_KEY_BIT_DEPTH_CHROMA,
            ),
            num(s.bit_depth_chroma),
        ),
        (
            key("sequence.ctb_size", msg::EXPORT_VIEW_KEY_CTB_SIZE),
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

/// Lignes du résumé : chaque état prend le résumé de son (indicateur, PID) ; un résumé sans état
/// suit les états, son programme pris d'un état du même PID s'il y en a un.
///
/// Un résumé est unique par (indicateur, PID) : clé primaire `(run, indicator, pid)` de la table
/// `tr_summary` (ma-store), lue pour une seule analyse ; un état ne prend donc qu'un résumé et
/// un résumé sans état n'est écrit qu'une fois.
fn tr_rows(d: &TrDashboard) -> impl Iterator<Item = Row> + '_ {
    debug_assert!(
        {
            let mut seen = std::collections::HashSet::new();
            d.summary
                .iter()
                .all(|s| seen.insert((s.indicator.code(), s.pid)))
        },
        "résumés TR 101 290 en double pour un (indicateur, PID)"
    );
    let summary_cells = |s: Option<&SummaryRow>| -> [Cell; 5] {
        match s {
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
    let states = d.states.iter().map(move |r| {
        let s = d
            .summary
            .iter()
            .find(|s| s.indicator == r.indicator && s.pid == r.pid);
        let mut row = vec![
            Cell::Name(r.indicator.code(), r.indicator.code()),
            opt(r.pid),
            opt(r.program),
            indicator_state(r.state),
            num(r.checks),
        ];
        row.extend(summary_cells(s));
        row
    });
    let alone = d
        .summary
        .iter()
        .filter(|s| {
            !d.states
                .iter()
                .any(|r| r.indicator == s.indicator && r.pid == s.pid)
        })
        .map(move |s| {
            let program = s.pid.and_then(|pid| {
                d.states
                    .iter()
                    .find_map(|r| (r.pid == Some(pid)).then_some(r.program).flatten())
            });
            let mut row = vec![
                Cell::Name(s.indicator.code(), s.indicator.code()),
                opt(s.pid),
                opt(program),
                Cell::Absent,
                Cell::Absent,
            ];
            row.extend(summary_cells(Some(s)));
            row
        });
    states.chain(alone)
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

/// Lignes des débits : multiplex en tête (PID vide), puis un PID par ligne.
fn bitrate_rows(b: &BitrateStats) -> impl Iterator<Item = Row> + '_ {
    let mux = vec![
        Cell::Enum("", msg::EXPORT_VIEW_MULTIPLEX),
        num(b.total_packets),
        decimal((b.total_packets > 0).then_some(1.0), SHARE_PLACES),
        decimal(b.mux_bps, BPS_PLACES),
        Cell::Absent,
        Cell::Absent,
    ];
    std::iter::once(mux).chain(b.pids.iter().map(|p| {
        vec![
            num(p.pid),
            num(p.packets),
            decimal(Some(p.share), SHARE_PLACES),
            decimal(p.mean_bps, BPS_PLACES),
            decimal(p.min_bps, BPS_PLACES),
            decimal(p.max_bps, BPS_PLACES),
        ]
    }))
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
        // Son texte a son propre en-tête (`super::timing`).
        ExportedView::Timing { .. } => String::new(),
    }
}

/// Format des lignes : CSV, ou texte dans une langue.
enum Format {
    Csv,
    Text(Box<Text>),
}

impl Format {
    /// Ligne d'en-tête (CSV) ou en-tête du texte (titre, date, ligne vide, titres des colonnes).
    fn header(&self, columns: &[Column], view: &ExportedView, file: &str, date: &str) -> String {
        match self {
            Format::Csv => {
                let names: Vec<&str> = columns.iter().map(|c| c.0).collect();
                format!("{}\n", names.join(","))
            }
            Format::Text(t) => {
                let titles: Vec<String> = columns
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

/// Écrit les lignes `rows` (`total` lignes, colonnes `columns`) dans `out` par blocs de
/// [`VIEW_CHUNK`], faites bloc par bloc ([`super::blocks`] : annulation et crochet par bloc,
/// avancement `Writing` après chaque bloc, puis `Finishing` à 1).
fn write_rows(
    sink: &dyn Sink,
    format: &Format,
    columns: &[Column],
    total: u64,
    rows: &mut dyn Iterator<Item = Row>,
    out: &mut dyn Write,
) -> Result<u64, ApiError> {
    blocks(
        sink,
        total,
        |text| {
            let mut n = 0u64;
            for row in (&mut *rows).take(VIEW_CHUNK) {
                format.row(text, columns, &row);
                n += 1;
            }
            Ok((n, n == VIEW_CHUNK as u64))
        },
        out,
    )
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
    let data = job.source.read(job.media.as_ref(), &|| {
        sink.point(ExportPoint::Reading);
        sink.cancelled()
    })?;
    let total = data.total();
    sink.point(ExportPoint::Counted);
    if sink.cancelled() {
        return Err(ApiError::Cancelled);
    }
    sink.progress(0.0, JobStep::Writing);
    let format = match job.export.format {
        ExportFormat::Csv => Format::Csv,
        ExportFormat::Text => Format::Text(Box::new(Text::new(job.locale))),
    };
    let mut file = AtomicFile::export(Path::new(&job.export.path), job.session.opened())?;
    let header = format.header(
        data.columns(),
        &job.export.view,
        &job.file,
        &text::now_utc(),
    );
    file.writer()
        .write_all(header.as_bytes())
        .map_err(|e| atomic::io(&e))?;
    write_rows(
        &sink,
        &format,
        data.columns(),
        total,
        &mut data.rows(),
        file.writer(),
    )?;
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
                AudioCodecName::Aac,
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
        same(
            &[
                PictureKind::I,
                PictureKind::P,
                PictureKind::B,
                PictureKind::Unknown,
            ],
            |v| picture_kind(*v),
        );
        same(
            &[
                RapName::None,
                RapName::Idr,
                RapName::Cra,
                RapName::Bla,
                RapName::Recovery,
                RapName::Intra { closed_gop: false },
                RapName::Intra { closed_gop: true },
            ],
            |v| rap(*v),
        );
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
            more_faults: Vec::new(),
            severity: None,
            children,
            inserted: None,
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
        let rows: Vec<Row> =
            TreeRows::new(Cell::Enum("picture", msg::EXPORT_VIEW_TREE_PICTURE), 2, &t).collect();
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
                summary(TrIndicatorCode::PidMissing, Some(257), 3),
                summary(TrIndicatorCode::PidMissing, Some(300), 1),
            ],
            indicators: Vec::new(),
            outdated: false,
        };
        let csv: Vec<String> = tr_rows(&d)
            .map(|r| r.iter().map(Cell::csv).collect::<Vec<_>>().join(","))
            .collect();
        assert_eq!(
            csv,
            [
                "1.4,256,1,error,9,4,1,188,4,752",
                "1.4,257,1,error,9,,,,,",
                "1.3,,,,,2,1,188,2,376",
                "1.6,257,1,,,3,1,188,3,564",
                "1.6,300,,,,1,1,188,1,188",
            ]
        );
        let total = ViewData::TrSummary(d).total();
        assert_eq!(total, 5);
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
        let rows: Vec<Row> = bitrate_rows(&b).collect();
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
        assert_eq!(csv(&bitrate_rows(&empty).next().unwrap()), ",0,,,,");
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

    /// `n` lignes de débits faites à la demande ; `made` compte les lignes faites.
    fn rows(n: usize, made: &StdCell<usize>) -> impl Iterator<Item = Row> + '_ {
        (0..n).map(move |i| {
            made.set(made.get() + 1);
            vec![
                num(i),
                num(1),
                Cell::Absent,
                Cell::Absent,
                Cell::Absent,
                Cell::Absent,
            ]
        })
    }

    fn write(
        sink: &Recorded,
        n: usize,
        made: &StdCell<usize>,
        out: &mut Vec<u8>,
    ) -> Result<u64, ApiError> {
        write_rows(
            sink,
            &Format::Csv,
            BITRATES,
            n as u64,
            &mut rows(n, made),
            out,
        )
    }

    /// Blocs de `VIEW_CHUNK` lignes, avancement croissant jusqu'à 1 puis `Finishing` ;
    /// annulation consultée avant chaque bloc.
    #[test]
    fn rows_are_written_by_chunks_and_cancellable() {
        let n = VIEW_CHUNK * 2 + 3;
        let made = StdCell::new(0);
        let sink = Recorded::default();
        let mut out = Vec::new();
        assert_eq!(write(&sink, n, &made, &mut out), Ok(n as u64));
        assert_eq!(out.split(|b| *b == b'\n').count() - 1, n);
        let steps = sink.steps.into_inner();
        assert_eq!(steps.len(), 4, "{steps:?}");
        assert!(steps.is_sorted_by(|a, b| a.0 <= b.0), "{steps:?}");
        assert_eq!(steps[2], (1.0, JobStep::Writing));
        assert_eq!(steps[3], (1.0, JobStep::Finishing));
        // Annulée après le 1er bloc d'une grande vue : les lignes suivantes ne sont jamais
        // faites (lignes tirées bloc par bloc, pas rassemblées d'avance).
        let sink = Recorded {
            cancel_after: Some(1),
            ..Recorded::default()
        };
        let made = StdCell::new(0);
        let mut out = Vec::new();
        assert_eq!(
            write(&sink, 1 << 20, &made, &mut out),
            Err(ApiError::Cancelled)
        );
        assert_eq!(out.split(|b| *b == b'\n').count() - 1, VIEW_CHUNK);
        assert_eq!(
            made.get(),
            VIEW_CHUNK,
            "lignes faites au-delà du bloc écrit"
        );
        // Vue vide : rien d'écrit, fin consultée.
        let sink = Recorded::default();
        assert_eq!(write(&sink, 0, &StdCell::new(0), &mut Vec::new()), Ok(0));
        assert_eq!(sink.steps.into_inner(), [(1.0, JobStep::Finishing)]);
    }

    /// Ligne `entry.rap.closed_gop` : le champ serde de `RapName::Intra`, 0 ou 1 ; pas de ligne
    /// pour un autre point de reprise.
    #[test]
    fn closed_gop_is_the_serde_field() {
        for v in [
            RapName::None,
            RapName::Idr,
            RapName::Intra { closed_gop: false },
            RapName::Intra { closed_gop: true },
        ] {
            let json = serde_json::to_value(v).unwrap();
            let expected = json.get("closed_gop").map(|b| {
                (
                    "entry.rap.closed_gop".to_owned(),
                    u8::from(b.as_bool().unwrap()).to_string(),
                )
            });
            let got = closed_gop_row(v).map(|(k, v)| (k.csv(), v.csv()));
            assert_eq!(got, expected, "{v:?}");
        }
    }

    /// La colonne `kind` de la structure mêle `NodeKind` (nœuds) et `StreamKindName` (flux) :
    /// leurs noms ne se recouvrent pas.
    #[test]
    fn node_and_stream_kind_names_are_disjoint() {
        let nodes = [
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
        let streams = [
            StreamKindName::Video,
            StreamKindName::Audio { codec: None },
            StreamKindName::Subtitles,
            StreamKindName::Teletext,
            StreamKindName::Scte35,
            StreamKindName::Data,
        ];
        let nodes: Vec<String> = nodes.iter().map(serde_name).collect();
        for k in streams.iter().map(serde_name) {
            assert!(!nodes.contains(&k), "{k} : nom de nœud et de flux");
        }
        assert_eq!(nodes.len(), 7);
    }

    /// Image synthétique : une unité de `n` nœuds (une racine, `n − 1` feuilles).
    fn big_frame(n: u32) -> SyntaxFrame {
        let nodes = (0..n)
            .map(|i| SyntaxNodeView {
                name: "coeff_abs_level_minus1".into(),
                idx: vec![i],
                bit_offset: u64::from(i),
                bit_len: 1,
                value: Some(NodeValue::U {
                    value: u64::from(i),
                }),
                interp: None,
                fault: None,
                more_faults: Vec::new(),
                severity: None,
                children: if i == 0 { (1, n) } else { (i + 1, i + 1) },
                inserted: None,
            })
            .collect();
        SyntaxFrame {
            video: 0,
            decode_idx: 0,
            pres_idx: 0,
            damaged: false,
            interpretable: true,
            active: Vec::new(),
            units: vec![crate::api::AuUnitView {
                offset: 0,
                unit_type: 1,
                tree: UnitTreeView {
                    nodes,
                    end: TreeEnd::Complete,
                    stream_len: n,
                    capped: false,
                    emulation: Vec::new(),
                },
            }],
            omitted: 0,
            size: 0,
        }
    }

    /// Arbre de 2^19 nœuds exporté en CSV et en texte : les lignes sont faites bloc par bloc,
    /// le pic de mémoire ne croît pas avec l'arbre (rassemblées, elles prenaient ~0,5 Gio).
    #[test]
    fn big_syntax_tree_export_memory_stays_bounded() {
        let data = ViewData::SyntaxTree(Box::new(big_frame(1 << 19)));
        assert_eq!(data.total(), 1 << 19);
        for format in [Format::Csv, Format::Text(Box::new(Text::new(Locale::Fr)))] {
            ma_testkit::reset_vm_hwm();
            let before = ma_testkit::vm_hwm();
            let sink = Recorded::default();
            let mut out = std::io::sink();
            let written = write_rows(
                &sink,
                &format,
                data.columns(),
                data.total(),
                &mut data.rows(),
                &mut out,
            );
            assert_eq!(written, Ok(1 << 19));
            let grown = ma_testkit::vm_hwm().saturating_sub(before);
            assert!(grown < 16 << 20, "VmHWM +{} Mio", grown >> 20);
        }
    }

    /// Grande vue annulée au 1er bloc (crochet `PageWritten` : annulation déterministe) : les
    /// lignes suivantes ne sont jamais faites.
    #[test]
    fn big_view_is_cancelled_during_row_generation() {
        let data = ViewData::SyntaxTree(Box::new(big_frame(1 << 16)));
        let sink = Recorded {
            cancel_after: Some(1),
            ..Recorded::default()
        };
        let made = StdCell::new(0usize);
        let mut rows = data.rows().inspect(|_| made.set(made.get() + 1));
        let mut out = Vec::new();
        assert_eq!(
            write_rows(
                &sink,
                &Format::Csv,
                data.columns(),
                data.total(),
                &mut rows,
                &mut out
            ),
            Err(ApiError::Cancelled)
        );
        assert_eq!(made.get(), VIEW_CHUNK);
        assert_eq!(sink.chunks.get(), 1);
    }
}
