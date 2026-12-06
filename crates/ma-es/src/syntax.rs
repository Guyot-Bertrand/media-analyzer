//! Arbres syntaxiques d'une image, reconstruits à la demande (rien n'est gardé par image) :
//! jeux de paramètres en vigueur (arbre de gauche) et unités de l'image (arbre de droite).
//!
//! - [`SyntaxContext`] : un contexte de lecture par norme (`ma-h264`, `ma-h265`, `ma-mpeg2v`)
//!   et le tampon de désemballage, réutilisé d'une unité à l'autre.
//! - [`units`] : unités d'une AU, avec la règle des zéros de fin du découpeur (en MPEG-2, une
//!   unité garde ses zéros de fin sauf les deux du `00 00 01` suivant, F1).
//! - [`au_syntax`] : à partir des octets de l'image et des jeux en vigueur (lignes `param_sets`
//!   de la base, D3), un contexte neuf lit les jeux dans l'ordre de leur réception (`serial`),
//!   puis l'image unité par unité en mode détaillé. Chaque jeu actif est relu seul, dans un
//!   contexte qui ne contient que le jeu dont il dépend (`dep` : SPS d'un PPS) : son arbre est
//!   celui de sa lecture à l'indexation, même si ce jeu a été redéfini depuis.
//! - [`au_data`] : mêmes jeux, image lue en mode rapide ; données de l'image ([`PicInfo`]) et
//!   de sa séquence ([`SeqInfo`]).
//! - [`PocWalker`] : POC des images lues dans l'ordre de décodage depuis un point de reprise ;
//!   même règle d'interprétabilité que [`au_syntax`].
//!
//! Offsets : un arbre compte en bits depuis le début de l'unité désemballée ; `UnitTree`
//! convertit vers les bits de l'unité dans le flux. [`AuUnit::offset`] situe l'unité dans
//! l'AU : en ES brut, octet du fichier = début de l'entrée + `offset` + octet dans l'unité.

use ma_bits::{End, Fast, Faults, Rbsp, Recorder, TreeRecorder, UnitTree, rbsp_into};
use ma_core::{
    Codec, ParamKind, PicInfo, PicStructure, PictureType, Scan, SeqInfo, SliceGrid, TileGrid,
    Timecode,
};

use crate::startcode::unit_type;
use crate::{MAX_HEADER_BYTES, MAX_PARAM_SET_BYTES, startcode};

mod grid;

/// Contexte de lecture d'une norme.
enum Ctx {
    H264(ma_h264::Context),
    Hevc(ma_h265::Context),
    Mpeg2(ma_mpeg2v::Context),
}

/// Lecture d'une unité, propre à la norme.
enum Parsed {
    H264(ma_h264::Parsed),
    Hevc(ma_h265::Parsed),
    Mpeg2(ma_mpeg2v::Parsed),
}

impl Parsed {
    fn unit_type(&self) -> u8 {
        match self {
            Parsed::H264(p) => p.nal_unit_type,
            Parsed::Hevc(p) => p.nal_unit_type,
            Parsed::Mpeg2(p) => p.code,
        }
    }

    fn faults(&self) -> &Faults {
        match self {
            Parsed::H264(p) => &p.faults,
            Parsed::Hevc(p) => &p.faults,
            Parsed::Mpeg2(p) => &p.faults,
        }
    }

    fn end(&self) -> End {
        match self {
            Parsed::H264(p) => p.end,
            Parsed::Hevc(p) => p.end,
            Parsed::Mpeg2(p) => p.end,
        }
    }

    /// Identifiant de PPS d'une tranche H.264 ou HEVC lue au moins jusque-là.
    fn slice_pps(&self) -> Option<u32> {
        match self {
            Parsed::H264(ma_h264::Parsed {
                unit: ma_h264::Unit::Slice(h),
                ..
            }) => Some(h.pps_id),
            Parsed::Hevc(ma_h265::Parsed {
                unit: ma_h265::Unit::Slice(h),
                ..
            }) => Some(h.pps_id),
            _ => None,
        }
    }
}

/// Lecture d'une unité : type de NAL (H.264, HEVC) ou octet de code de début (MPEG-2), fautes,
/// fin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitRead {
    pub unit_type: u8,
    pub faults: Faults,
    pub end: End,
}

/// Contexte de lecture d'un flux : un `Context` de la norme, tampon de désemballage réutilisé.
pub struct SyntaxContext {
    ctx: Ctx,
    rbsp: Rbsp,
}

impl SyntaxContext {
    #[must_use]
    pub fn new(codec: Codec) -> SyntaxContext {
        let ctx = match codec {
            Codec::H264 => Ctx::H264(ma_h264::Context::new()),
            Codec::Hevc => Ctx::Hevc(ma_h265::Context::new()),
            Codec::Mpeg2 => Ctx::Mpeg2(ma_mpeg2v::Context::new()),
        };
        SyntaxContext {
            ctx,
            rbsp: Rbsp::default(),
        }
    }

    #[must_use]
    pub fn codec(&self) -> Codec {
        match self.ctx {
            Ctx::H264(_) => Codec::H264,
            Ctx::Hevc(_) => Codec::Hevc,
            Ctx::Mpeg2(_) => Codec::Mpeg2,
        }
    }

    fn parse<R: Recorder>(&mut self, unit: &[u8], whole: bool, rec: &mut R) -> Parsed {
        match &mut self.ctx {
            Ctx::H264(c) => {
                rbsp_into(unit, &mut self.rbsp);
                Parsed::H264(c.parse(&self.rbsp.data, whole, rec))
            }
            Ctx::Hevc(c) => {
                rbsp_into(unit, &mut self.rbsp);
                Parsed::Hevc(c.parse(&self.rbsp.data, whole, rec))
            }
            Ctx::Mpeg2(c) => Parsed::Mpeg2(c.parse(unit, whole, rec)),
        }
    }

    /// Lit une unité du flux (octets après le code de début, octets d'émulation compris) dans
    /// le mode de `rec` et met le contexte à jour. `whole = false` : `unit` n'est que le début
    /// de l'unité.
    pub fn read<R: Recorder>(&mut self, unit: &[u8], whole: bool, rec: &mut R) -> UnitRead {
        let p = self.parse(unit, whole, rec);
        UnitRead {
            unit_type: p.unit_type(),
            faults: p.faults().clone(),
            end: p.end(),
        }
    }

    /// Arbre détaillé de l'unité, avec sa correspondance bits/octets.
    pub fn tree(&mut self, unit: &[u8]) -> UnitTree {
        self.tree_of(unit, true).1
    }

    fn tree_of(&mut self, unit: &[u8], whole: bool) -> (Parsed, UnitTree) {
        self.tree_within(unit, whole, ma_bits::MAX_UNIT_NODES)
    }

    /// [`Self::tree_of`] d'au plus `limit` nœuds, plus les feuilles opaques de la borne (une, et
    /// une par groupe noté ouvert à la borne : [`TreeRecorder::with_limit`]).
    fn tree_within(&mut self, unit: &[u8], whole: bool, limit: usize) -> (Parsed, UnitTree) {
        let mut rec = TreeRecorder::with_limit(limit);
        let p = self.parse(unit, whole, &mut rec);
        let map = match self.ctx {
            Ctx::Mpeg2(_) => None,
            _ => Some(&self.rbsp),
        };
        let tree = UnitTree::from_parts(rec, p.faults(), p.end(), map, unit.len());
        (p, tree)
    }

    /// Lit chaque unité d'un jeu stocké en mode rapide.
    fn read_set(&mut self, p: &StoredParam<'_>) {
        for_each_set_unit(self.codec(), p, |u, whole| {
            self.read(u, whole, &mut Fast);
        });
    }

    /// Identifiants (VPS, SPS, PPS) des jeux qu'active une tranche citant le PPS `pps_id`, et
    /// présence du SPS et du PPS dans le contexte.
    fn activated(&self, pps_id: u32) -> Activated {
        let mut a = Activated {
            pps: u8::try_from(pps_id).ok(),
            ..Activated::default()
        };
        match &self.ctx {
            Ctx::H264(c) => {
                if let Some(pps) = a.pps.and_then(|id| c.pps(id)) {
                    a.sps = Some(pps.sps_id);
                    if let Some(sps) = c.sps(pps.sps_id) {
                        a.found = true;
                        a.usable = sps.core_ok && pps.core_ok;
                    }
                }
            }
            Ctx::Hevc(c) => {
                if let Some(pps) = a.pps.and_then(|id| c.pps(id)) {
                    a.sps = Some(pps.sps_id);
                    if let Some(sps) = c.sps(pps.sps_id) {
                        a.vps = Some(sps.vps_id);
                        a.found = true;
                        let sized = sps.pic_size_in_ctbs().is_some_and(|(w, h)| w > 0 && h > 0);
                        a.usable = sps.core_ok && sized && pps.core_ok;
                    }
                }
            }
            Ctx::Mpeg2(_) => {}
        }
        a
    }

    /// Règle d'interprétabilité d'une image ([`AuSyntax::interpretable`]) : H.264 et HEVC, jeux
    /// qu'active sa 1re tranche reçus et `core_ok` ; MPEG-2, séquence reçue.
    fn interpretable(&self, activated: &Activated) -> bool {
        match &self.ctx {
            Ctx::Mpeg2(c) => c.sequence().is_some(),
            _ => activated.usable,
        }
    }

    /// SPS avec lequel lire les SEI qui en dépendent (D10) ; sans effet en MPEG-2.
    fn set_sei_sps(&mut self, id: Option<u8>) {
        match &mut self.ctx {
            Ctx::H264(c) => c.set_sei_sps(id),
            Ctx::Hevc(c) => c.set_sei_sps(id),
            Ctx::Mpeg2(_) => {}
        }
    }
}

/// Jeux qu'active la 1re tranche d'une image.
#[derive(Default)]
struct Activated {
    vps: Option<u8>,
    sps: Option<u8>,
    pps: Option<u8>,
    /// Le PPS et son SPS sont reçus.
    found: bool,
    /// Reçus et `core_ok` (HEVC : taille d'image en CTB connue) : l'en-tête de tranche se lit
    /// en entier.
    usable: bool,
}

/// Unités de `data` : (offset du 1er octet après le code de début, octets sans les zéros de fin).
/// En MPEG-2, une unité garde ses zéros de fin, sauf les deux du `00 00 01` suivant (F1) ; une
/// unité faite seulement de zéros est ignorée. Règle du découpeur.
pub fn units(codec: Codec, data: &[u8]) -> impl Iterator<Item = (usize, &[u8])> + '_ {
    startcode::units(codec, data)
}

/// Ligne `param_sets` de la base : jeu de paramètres reçu, octets du flux (en-tête compris,
/// octets d'émulation compris ; MPEG-2 : codes de début internes compris).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoredParam<'a> {
    pub kind: ParamKind,
    pub id: u8,
    pub serial: u32,
    pub dep: Option<u32>,
    pub decode_idx: u32,
    pub offset: u64,
    pub bytes: &'a [u8],
}

/// Jeu de paramètres en vigueur pour une image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveParam {
    pub kind: ParamKind,
    pub id: u8,
    pub serial: u32,
    /// Image qui porte le jeu.
    pub decode_idx: u32,
    /// Octet du fichier (TS : octet 0x47 du paquet).
    pub offset: u64,
    /// Un arbre par unité : une, sauf `Mpeg2Sequence` (en-tête et extensions qui le suivent).
    pub trees: Vec<UnitTree>,
}

/// Unité d'une image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuUnit {
    /// 1er octet de l'unité dans l'AU (après le code de début).
    pub offset: u32,
    /// Type de NAL (H.264, HEVC) ou octet de code de début (MPEG-2).
    pub unit_type: u8,
    pub tree: UnitTree,
}

/// Unités d'une image détaillées au plus ([`au_syntax`]) : une AU de 32 Mio faite d'unités de
/// 4 octets en compte 8 millions. Bien au-delà des cas réels : une tranche par macrobloc d'une
/// image 1080 en compte 8 160. Ne borne que le nombre d'arbres : leurs nœuds sont bornés par
/// unité ([`ma_bits::MAX_UNIT_NODES`]) et par appel ([`MAX_DETAILED_NODES`]) ; c'est
/// l'ensemble qui garde la mémoire d'un appel bornée quelle que soit l'AU.
pub const MAX_DETAILED_UNITS: usize = 8192;

/// Nœuds des arbres des unités d'une image au plus ([`au_syntax`]), en plus de la borne par
/// unité ([`ma_bits::MAX_UNIT_NODES`]) : environ 63 Mo. Chaque unité reçoit le reste du budget
/// comme borne ; une unité bornée compte en plus ses feuilles opaques [`ma_bits::CAPPED_LEAF`]
/// (une, et une par groupe noté ouvert à la borne : [`ma_bits::TreeRecorder::with_limit`]). Une
/// fois le budget épuisé (borne nulle, aucun groupe noté), chaque unité restante n'a qu'une
/// feuille opaque.
pub const MAX_DETAILED_NODES: usize = 1 << 19;

/// Syntaxe d'une image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuSyntax {
    /// HEVC : VPS, SPS, PPS ; H.264 : SPS, PPS ; MPEG-2 : séquence, GOP. Dans cet ordre ; un
    /// jeu sans ligne est absent.
    pub active: Vec<ActiveParam>,
    /// Unités de l'image, dans l'ordre du flux ; les [`MAX_DETAILED_UNITS`] premières.
    pub units: Vec<AuUnit>,
    /// Unités qui suivent, ni lues ni listées.
    pub omitted: u32,
    /// Faux si le PPS ou le SPS de la 1re tranche manque, ou n'a pas été lu jusqu'à ce dont
    /// dépend l'en-tête de tranche (`core_ok`) ; MPEG-2 : faux sans séquence.
    pub interpretable: bool,
}

/// Appelle `f` sur chaque unité d'un jeu stocké, avec `whole`. Le découpeur garde au plus
/// [`MAX_PARAM_SET_BYTES`] octets d'un jeu, et un bloc de séquence MPEG-2 s'arrête à sa 1re
/// unité tronquée (au plus [`MAX_HEADER_BYTES`] octets gardés) : un jeu qui atteint la 1re
/// borne, ou un bloc dont la dernière unité atteint la 2de, a pu être coupé ; sa dernière
/// unité est lue comme un début d'unité (`End::Cut`, sans faute « tronquée »).
fn for_each_set_unit(codec: Codec, p: &StoredParam<'_>, mut f: impl FnMut(&[u8], bool)) {
    let cut = p.bytes.len() >= MAX_PARAM_SET_BYTES;
    if p.kind != ParamKind::Mpeg2Sequence {
        if !p.bytes.is_empty() {
            f(p.bytes, !cut);
        }
        return;
    }
    // Bloc de séquence : 1re unité sans code de début, les suivantes avec.
    let mut block = Vec::with_capacity(p.bytes.len() + 3);
    block.extend_from_slice(&[0, 0, 1]);
    block.extend_from_slice(p.bytes);
    let mut it = units(codec, &block).peekable();
    while let Some((_, u)) = it.next() {
        let last = it.peek().is_none();
        f(u, !(last && (cut || u.len() >= MAX_HEADER_BYTES)));
    }
}

/// Syntaxe de l'image `au` (octets de l'entrée d'index) sous les jeux `params` (lignes en
/// vigueur à cette image, avec les jeux qu'elles citent par `dep`).
#[must_use]
pub fn au_syntax(codec: Codec, au: &[u8], params: &[StoredParam<'_>]) -> AuSyntax {
    let Prepared {
        mut cx,
        activated,
        interpretable,
    } = prepare(codec, au, params);
    // 3. Unités de l'image, en détail (bornées).
    let all = units(codec, au).count();
    let omitted = u32::try_from(all.saturating_sub(MAX_DETAILED_UNITS)).unwrap_or(u32::MAX);
    let mut budget = MAX_DETAILED_NODES;
    let au_units: Vec<AuUnit> = units(codec, au)
        .take(MAX_DETAILED_UNITS)
        .map(|(at, u)| {
            let (p, tree) = cx.tree_within(u, true, ma_bits::MAX_UNIT_NODES.min(budget));
            budget = budget.saturating_sub(tree.nodes.len());
            AuUnit {
                offset: u32::try_from(at).unwrap_or(u32::MAX),
                unit_type: p.unit_type(),
                tree,
            }
        })
        .collect();
    // 4. Jeux actifs : la dernière ligne de chaque identifiant, relue sous son `dep`.
    let wanted: Vec<(ParamKind, Option<u8>)> = match codec {
        Codec::H264 => vec![
            (ParamKind::Sps, activated.sps),
            (ParamKind::Pps, activated.pps),
        ],
        Codec::Hevc => vec![
            (ParamKind::Vps, activated.vps),
            (ParamKind::Sps, activated.sps),
            (ParamKind::Pps, activated.pps),
        ],
        Codec::Mpeg2 => vec![
            (ParamKind::Mpeg2Sequence, Some(0)),
            (ParamKind::Mpeg2Gop, Some(0)),
        ],
    };
    let active = wanted
        .into_iter()
        .filter_map(|(kind, id)| {
            let id = id?;
            params
                .iter()
                .filter(|p| p.kind == kind && p.id == id)
                .max_by_key(|p| p.serial)
        })
        .map(|p| active_param(codec, p, params))
        .collect();
    AuSyntax {
        active,
        units: au_units,
        omitted,
        interpretable,
    }
}

/// Contexte qui a lu les jeux `params` dans l'ordre de leur réception (`serial`).
fn context(codec: Codec, params: &[StoredParam<'_>]) -> SyntaxContext {
    let mut sorted: Vec<&StoredParam<'_>> = params.iter().collect();
    sorted.sort_by_key(|p| p.serial);
    let mut cx = SyntaxContext::new(codec);
    for p in &sorted {
        cx.read_set(p);
    }
    cx
}

/// Contexte prêt à lire l'image : jeux lus, jeux qu'active sa 1re tranche, SPS des SEI.
struct Prepared {
    cx: SyntaxContext,
    activated: Activated,
    interpretable: bool,
}

/// Étapes communes à [`au_syntax`] et [`au_data`].
fn prepare(codec: Codec, au: &[u8], params: &[StoredParam<'_>]) -> Prepared {
    // 1. Jeux dans l'ordre de leur réception.
    let mut cx = context(codec, params);
    // 2. Jeux qu'active la 1re tranche (H.264, HEVC). Une tranche MPEG-2 n'est pas lue ici :
    // elle changerait la place des extensions que suit le contexte.
    let first = units(codec, au)
        .filter(|_| codec != Codec::Mpeg2)
        .find(|(_, u)| startcode::is_slice(codec, unit_type(codec, u[0])))
        .and_then(|(_, u)| {
            let p = cx.parse(u, true, &mut Fast);
            p.slice_pps()
        });
    let activated = first.map(|pps| cx.activated(pps)).unwrap_or_default();
    cx.set_sei_sps(activated.sps.filter(|_| activated.found));
    let interpretable = cx.interpretable(&activated);
    Prepared {
        cx,
        activated,
        interpretable,
    }
}

/// Données d'une image (DATA.PIC.01) et de sa séquence (DATA.SEQ.01).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuData {
    /// Jeux actifs de l'image (H.264 : SPS ; HEVC : SPS et son VPS ; MPEG-2 : bloc de séquence) ;
    /// `None` si l'image n'est pas interprétable ([`AuSyntax::interpretable`]).
    pub seq: Option<SeqInfo>,
    pub pic: PicInfo,
    /// Grilles des tranches, une par image codée de l'entrée (1, ou 2 pour une paire de
    /// champs ; au plus `MAX_GRIDS`), dans l'ordre du flux ; une image non interprétable n'en a
    /// pas. Seules les tranches lues jusqu'aux champs d'image y sont placées.
    pub grids: Vec<SliceGrid>,
    /// HEVC : tiles de la 1re image (une seule sans tiles) ; `None` ailleurs, ou si l'image
    /// n'est pas interprétable.
    pub tiles: Option<TileGrid>,
}

/// Genre de jeu d'une unité de paramètres.
fn param_kind(codec: Codec, unit_type: u8) -> Option<ParamKind> {
    Some(match (codec, unit_type) {
        (Codec::Hevc, 32) => ParamKind::Vps,
        (Codec::H264, 7) | (Codec::Hevc, 33) => ParamKind::Sps,
        (Codec::H264, 8) | (Codec::Hevc, 34) => ParamKind::Pps,
        (Codec::Mpeg2, 0xB3) => ParamKind::Mpeg2Sequence,
        (Codec::Mpeg2, 0xB8) => ParamKind::Mpeg2Gop,
        _ => return None,
    })
}

/// 1re tranche d'une image (une AU de l'entrée), règle du découpeur : H.264
/// `first_mb_in_slice` = 0 du plan de couleur 0 ; HEVC `first_slice_segment_in_pic_flag`.
fn picture_start(p: &Parsed) -> bool {
    match p {
        Parsed::H264(ma_h264::Parsed {
            unit: ma_h264::Unit::Slice(h),
            ..
        }) => h.first_mb == 0 && h.colour_plane_id == 0,
        Parsed::Hevc(ma_h265::Parsed {
            unit: ma_h265::Unit::Slice(h),
            ..
        }) => h.first_slice_segment_in_pic,
        Parsed::Mpeg2(p) => matches!(p.unit, ma_mpeg2v::Unit::Picture { .. }),
        _ => false,
    }
}

/// Ce que [`au_data`] relève en lisant les unités de l'entrée.
struct Collected {
    /// Images (AU) de l'entrée.
    pictures: u32,
    slices: u32,
    params: Vec<ParamKind>,
    timecode: Option<Timecode>,
    afd: Option<u8>,
    /// 1re tranche (H.264, HEVC) ou en-tête d'image (MPEG-2) de la 1re image.
    first: Option<Parsed>,
    /// MPEG-2 : extension de codage de la 1re image.
    coding_ext: Option<ma_mpeg2v::Unit>,
}

impl Collected {
    fn unit(&mut self, codec: Codec, p: Parsed) {
        let t = p.unit_type();
        if let Some(k) = param_kind(codec, t)
            && !self.params.contains(&k)
        {
            self.params.push(k);
        }
        if startcode::is_slice(codec, t) {
            self.slices += 1;
        }
        match &p {
            Parsed::H264(ma_h264::Parsed {
                unit: ma_h264::Unit::Sei(i),
                ..
            }) => self.extras(i.timecode, i.afd),
            Parsed::Hevc(ma_h265::Parsed {
                unit: ma_h265::Unit::Sei(i),
                ..
            }) => self.extras(i.timecode, i.afd),
            Parsed::Mpeg2(m) => match m.unit {
                ma_mpeg2v::Unit::Gop { timecode, .. } => self.extras(Some(timecode), None),
                ma_mpeg2v::Unit::UserData { afd, .. } => self.extras(None, afd),
                u @ ma_mpeg2v::Unit::PictureCodingExtension { .. }
                    if self.pictures == 1 && self.coding_ext.is_none() =>
                {
                    self.coding_ext = Some(u);
                }
                _ => {}
            },
            _ => {}
        }
        if picture_start(&p) {
            self.pictures += 1;
            if self.first.is_none() {
                self.first = Some(p);
            }
        } else if self.first.is_none() && startcode::is_slice(codec, t) && codec != Codec::Mpeg2 {
            // Tranche qui n'ouvre pas d'image (en-tête illisible, ou entrée commencée en cours
            // d'image) : elle donne le type d'image, comme au découpeur.
            self.first = Some(p);
        }
    }

    fn extras(&mut self, timecode: Option<Timecode>, afd: Option<u8>) {
        self.timecode = self.timecode.or(timecode);
        self.afd = self.afd.or(afd);
    }
}

/// Données de l'image `au` (octets de l'entrée d'index) sous les jeux `params`, lue en mode
/// rapide. Type d'image et type de NAL : ceux de la 1re tranche, comme l'index. Structure :
/// paire de champs pour une entrée de deux images (deux AU), sinon d'après la 1re tranche
/// (H.264 : MBAFF si le SPS l'autorise dans une image entière) ou `picture_structure`.
/// Timecode et AFD : premiers rencontrés dans l'entrée (SEI ; MPEG-2 : GOP et données
/// utilisateur).
#[must_use]
pub fn au_data(codec: Codec, au: &[u8], params: &[StoredParam<'_>]) -> AuData {
    let Prepared {
        mut cx,
        activated,
        interpretable,
    } = prepare(codec, au, params);
    let mut c = Collected {
        pictures: 0,
        slices: 0,
        params: Vec::new(),
        timecode: None,
        afd: None,
        first: None,
        coding_ext: None,
    };
    let mut grids = grid::Grids::default();
    for (_, u) in units(codec, au) {
        let p = cx.parse(u, true, &mut Fast);
        grids.unit(&p);
        c.unit(codec, p);
    }
    let (grids, tiles) = grids.finish(&cx);
    c.params.sort_by_key(|k| k.code());
    let pair = c.pictures >= 2;
    let mut pic = PicInfo {
        picture: PictureType::P,
        nal_unit_type: None,
        nal_unit_name: None,
        temporal_reference: None,
        structure: if pair {
            PicStructure::FieldPair
        } else {
            PicStructure::Frame
        },
        scan: Scan::Unknown,
        slices: c.slices,
        tiles: None,
        params: std::mem::take(&mut c.params),
        timecode: c.timecode,
        afd: c.afd,
    };
    let seq = match &cx.ctx {
        Ctx::H264(ctx) => h264_data(ctx, &activated, interpretable, &c, &mut pic),
        Ctx::Hevc(ctx) => hevc_data(ctx, &activated, interpretable, &c, &mut pic),
        Ctx::Mpeg2(ctx) => mpeg2_data(ctx, &c, &mut pic),
    };
    AuData {
        seq,
        pic,
        grids,
        tiles,
    }
}

/// Données H.264 de l'image ([`au_data`]) ; rend la séquence.
fn h264_data(
    ctx: &ma_h264::Context,
    activated: &Activated,
    interpretable: bool,
    c: &Collected,
    pic: &mut PicInfo,
) -> Option<SeqInfo> {
    let pair = c.pictures >= 2;
    let sps = activated.sps.and_then(|id| ctx.sps(id));
    if let Some(Parsed::H264(p)) = &c.first {
        pic.nal_unit_type = Some(p.nal_unit_type);
        pic.nal_unit_name = ma_h264::nal_unit_name(p.nal_unit_type);
        if let ma_h264::Unit::Slice(h) = &p.unit {
            if let Some(t) = ma_h264::picture_type(h.slice_type) {
                pic.picture = t;
            }
            if let Some(sps) = sps.filter(|_| interpretable && !pair)
                && h.stage >= ma_h264::Stage::Picture
            {
                pic.structure = match (h.field_pic, h.bottom_field) {
                    (false, _) if sps.mbaff => PicStructure::Mbaff,
                    (false, _) => PicStructure::Frame,
                    (true, false) => PicStructure::TopField,
                    (true, true) => PicStructure::BottomField,
                };
            }
        }
    }
    if let Some(sps) = sps {
        pic.scan = if sps.frame_mbs_only {
            Scan::Progressive
        } else {
            Scan::Interlaced
        };
    }
    sps.filter(|_| interpretable).map(ma_h264::seq_info)
}

/// Données HEVC de l'image ([`au_data`]) ; rend la séquence. Structure : `Frame`, ou
/// `FieldPair` pour une entrée de deux images ; un champ HEVC (`field_seq_flag`) n'est dit que
/// par le `pic_struct` d'une SEI `pic_timing`, que l'index ne lit pas (D10) : il n'est pas
/// distingué d'une image.
fn hevc_data(
    ctx: &ma_h265::Context,
    activated: &Activated,
    interpretable: bool,
    c: &Collected,
    pic: &mut PicInfo,
) -> Option<SeqInfo> {
    let sps = activated.sps.and_then(|id| ctx.sps(id));
    if let Some(Parsed::Hevc(p)) = &c.first {
        let t = p.nal_unit_type;
        pic.nal_unit_type = Some(t);
        pic.nal_unit_name = ma_h265::nal_unit_name(t);
        let read = match &p.unit {
            ma_h265::Unit::Slice(h) if h.first_slice_segment_in_pic => {
                h.slice_type.and_then(ma_h265::picture_type)
            }
            _ => None,
        };
        pic.picture = read.unwrap_or(if ma_h265::is_irap(t) {
            PictureType::I
        } else {
            PictureType::P
        });
    }
    if let Some(sps) = sps {
        pic.scan = ma_h265::seq_info(sps, None).scan;
    }
    // Compte des tiles validé contre la taille de l'image (`tile_grid` : aucune si le PPS en
    // annonce plus que de CTB, §7.4.3.3) ; inconnu sans SPS.
    pic.tiles = activated
        .pps
        .and_then(|id| ctx.pps(id))
        .zip(sps)
        .map(|(pps, sps)| ma_h265::tile_grid(sps, pps).count())
        .filter(|&n| n > 0);
    sps.filter(|_| interpretable)
        .map(|s| ma_h265::seq_info(s, ctx.vps(s.vps_id)))
}

/// Type d'une image MPEG-2 d'après `picture_coding_type` ; D (4, MPEG-1, intra seulement en
/// DC) comptée I, comme au découpeur.
fn mpeg2_picture_type(picture_coding_type: u8) -> PictureType {
    match picture_coding_type {
        1 | 4 => PictureType::I,
        3 => PictureType::B,
        _ => PictureType::P,
    }
}

/// Données MPEG-2 de l'image ([`au_data`]) ; rend la séquence.
fn mpeg2_data(ctx: &ma_mpeg2v::Context, c: &Collected, pic: &mut PicInfo) -> Option<SeqInfo> {
    let pair = c.pictures >= 2;
    if let Some(Parsed::Mpeg2(ma_mpeg2v::Parsed {
        unit:
            ma_mpeg2v::Unit::Picture {
                temporal_reference,
                picture_coding_type,
            },
        ..
    })) = &c.first
    {
        pic.temporal_reference = Some(*temporal_reference);
        pic.picture = mpeg2_picture_type(*picture_coding_type);
    }
    let sequence = ctx.sequence();
    match c.coding_ext {
        Some(ma_mpeg2v::Unit::PictureCodingExtension {
            picture_structure,
            progressive_frame,
            ..
        }) => {
            if !pair {
                pic.structure = match picture_structure {
                    1 => PicStructure::TopField,
                    2 => PicStructure::BottomField,
                    _ => PicStructure::Frame,
                };
            }
            pic.scan = if progressive_frame {
                Scan::Progressive
            } else {
                Scan::Interlaced
            };
        }
        // MPEG-1 : images progressives.
        _ if sequence.is_some_and(|s| s.mpeg1) => pic.scan = Scan::Progressive,
        _ => {}
    }
    sequence.map(ma_mpeg2v::seq_info)
}

/// État du calcul de POC d'une norme.
enum PocKind {
    H264(ma_h264::PocState),
    Hevc(ma_h265::PocState),
    None,
}

/// POC des images lues dans l'ordre de décodage depuis un point de reprise (D8) : un contexte
/// de lecture (jeux reçus) et l'état du calcul. Une image n'est lue que pour ses jeux de
/// paramètres et la 1re tranche de chacun de ses champs, en mode rapide.
///
/// Une image dont le POC ne peut être calculé, une fois le calcul commencé, rend l'état
/// douteux : elle aurait dû le faire avancer (H.264 : `prevFrameNum`, `prevPicOrderCntMsb` ;
/// HEVC : `prevTid0Pic`). En H.264, une image de référence dont la 1re tranche n'est pas lue
/// en entier (`Stage::Full`) peut cacher un MMCO 5 (`dec_ref_pic_marking` suit les champs de
/// POC) : son POC n'est pas rendu, et l'état est douteux de même. Le parcours est alors
/// **perdu** : plus aucun POC jusqu'à une image qui remet l'état à zéro (H.264 IDR ; HEVC IDR
/// ou BLA), ou jusqu'au parcours suivant (point de reprise suivant). Les images avant la 1re
/// calculée ne comptent pas : l'état n'a pas encore commencé (D8).
pub struct PocWalker {
    cx: SyntaxContext,
    state: PocKind,
    /// Une image a été calculée.
    started: bool,
    /// État douteux (voir le type).
    lost: bool,
}

impl PocWalker {
    /// Parcours qui part des jeux `params` (lignes en vigueur au point de reprise).
    #[must_use]
    pub fn new(codec: Codec, params: &[StoredParam<'_>]) -> PocWalker {
        let state = match codec {
            Codec::H264 => PocKind::H264(ma_h264::PocState::default()),
            Codec::Hevc => PocKind::Hevc(ma_h265::PocState::default()),
            Codec::Mpeg2 => PocKind::None,
        };
        let cx = if codec == Codec::Mpeg2 {
            SyntaxContext::new(codec)
        } else {
            context(codec, params)
        };
        PocWalker {
            cx,
            state,
            started: false,
            lost: false,
        }
    }

    /// POC de l'entrée suivante `au` (le plus petit des deux champs d'une paire) ; `None` si
    /// une de ses images n'est pas interprétable (même règle que [`AuSyntax::interpretable`]),
    /// n'est pas lue jusqu'au POC (H.264, image de référence : jusqu'au bout de l'en-tête), si
    /// le parcours est perdu (voir le type), et toujours en MPEG-2.
    pub fn next(&mut self, au: &[u8]) -> Option<i32> {
        if matches!(self.state, PocKind::None) {
            return None;
        }
        let codec = self.cx.codec();
        let (mut pictures, mut ok, mut poc) = (0u32, true, None::<i32>);
        for (_, u) in units(codec, au) {
            let t = unit_type(codec, u[0]);
            if !(startcode::is_slice(codec, t) || param_kind(codec, t).is_some()) {
                continue;
            }
            let p = self.cx.parse(u, true, &mut Fast);
            if !picture_start(&p) {
                continue;
            }
            pictures += 1;
            match self.picture(&p) {
                Some(v) => poc = Some(poc.map_or(v, |m| m.min(v))),
                None => ok = false,
            }
        }
        poc.filter(|_| ok && pictures > 0)
    }

    /// POC d'une image dont `p` est la 1re tranche ; tient `started` et `lost` à jour.
    fn picture(&mut self, p: &Parsed) -> Option<i32> {
        let activated = p
            .slice_pps()
            .map(|id| self.cx.activated(id))
            .unwrap_or_default();
        let usable = self.cx.interpretable(&activated);
        let (v, resets, counts) = match (&self.cx.ctx, &mut self.state, p) {
            (Ctx::H264(ctx), PocKind::H264(st), Parsed::H264(p)) => {
                let ma_h264::Unit::Slice(h) = &p.unit else {
                    return None;
                };
                let resets = p.nal_unit_type == 5;
                // Image de référence : MMCO 5 possible, lu seulement à l'étape Full.
                let stage = if p.nal_ref_idc != 0 && !resets {
                    ma_h264::Stage::Full
                } else {
                    ma_h264::Stage::Picture
                };
                let read = usable && h.stage >= stage && (!self.lost || resets);
                let v = activated
                    .sps
                    .and_then(|id| ctx.sps(id))
                    .filter(|_| read)
                    .map(|s| st.next(s, p.nal_unit_type, p.nal_ref_idc, h).value());
                (v, resets, true)
            }
            (Ctx::Hevc(ctx), PocKind::Hevc(st), Parsed::Hevc(p)) => {
                let ma_h265::Unit::Slice(h) = &p.unit else {
                    return None;
                };
                let t = p.nal_unit_type;
                let resets = (16..=20).contains(&t);
                // Images qui ne peuvent être prevTid0Pic : sans effet sur l'état.
                let counts =
                    p.temporal_id == 0 && !(6..=9).contains(&t) && !(t <= 14 && t % 2 == 0);
                let read = usable && h.stage >= ma_h265::Stage::Picture && (!self.lost || resets);
                let v = activated
                    .sps
                    .and_then(|id| ctx.sps(id))
                    .filter(|_| read)
                    .map(|s| st.next(s, t, p.temporal_id, h));
                (v, resets, counts)
            }
            _ => return None,
        };
        match v {
            Some(_) => {
                self.started = true;
                if resets {
                    self.lost = false;
                }
            }
            None => self.lost |= self.started && counts,
        }
        v
    }
}

/// Arbres du jeu `p`, lu dans un contexte qui ne contient que le jeu dont il dépend.
fn active_param(codec: Codec, p: &StoredParam<'_>, params: &[StoredParam<'_>]) -> ActiveParam {
    let mut cx = SyntaxContext::new(codec);
    if let Some(dep) = p.dep.and_then(|d| params.iter().find(|q| q.serial == d)) {
        cx.read_set(dep);
    }
    let mut trees = Vec::new();
    for_each_set_unit(codec, p, |u, whole| trees.push(cx.tree_of(u, whole).1));
    ActiveParam {
        kind: p.kind,
        id: p.id,
        serial: p.serial,
        decode_idx: p.decode_idx,
        offset: p.offset,
        trees,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_follow_the_framer_rule_for_trailing_zeros() {
        let annexb = [
            0, 0, 0, 1, 0x67, 1, 0, 0, 0, 0, 1, 0x68, 2, 0, 0, 1, 0, 0, 0, 1, 0x65, 3, 0,
        ];
        let got: Vec<_> = units(Codec::H264, &annexb).collect();
        assert_eq!(
            got,
            [
                (4, &[0x67, 1][..]),
                (11, &[0x68, 2][..]),
                (20, &[0x65, 3][..])
            ]
        );
        // MPEG-2 : zéros de fin gardés, sauf les deux du code suivant ; tous en fin de bloc.
        let m2v = [0, 0, 1, 0xB3, 7, 0, 0, 0, 1, 0xB5, 0x10, 0, 0];
        let got: Vec<_> = units(Codec::Mpeg2, &m2v).collect();
        assert_eq!(got, [(3, &[0xB3, 7, 0][..]), (9, &[0xB5, 0x10, 0, 0][..])]);
        assert_eq!(units(Codec::Hevc, &[1, 2, 3]).count(), 0);
    }

    #[test]
    fn context_reads_in_both_modes() {
        // SPS H.264 Main, 80 × 45 macroblocs (octets d'émulation : aucun).
        let sps = [0x67, 77, 0, 40, 0xED, 0x00, 0xA0, 0x0B, 0x72];
        let mut cx = SyntaxContext::new(Codec::H264);
        assert_eq!(cx.codec(), Codec::H264);
        let r = cx.read(&sps, true, &mut Fast);
        let t = cx.tree(&sps);
        assert_eq!((r.unit_type, r.end), (7, t.end));
        assert_eq!(r.faults.as_slice(), t.faults.as_slice());
        assert_eq!(t.nodes[0].name, "nal_unit");
        for codec in [Codec::Hevc, Codec::Mpeg2] {
            assert_eq!(SyntaxContext::new(codec).codec(), codec);
        }
    }

    /// `whole` de chaque unité d'un bloc de séquence dont la dernière unité a `last` octets.
    fn wholes(last: usize) -> Vec<(usize, bool)> {
        let mut block = vec![0xB3, 0x2D, 0x02, 0x40, 0x13, 0xFF, 0xFF, 0xE0, 0x18];
        block.extend_from_slice(&[0, 0, 1, 0xB2]);
        block.extend(std::iter::repeat_n(0x11, last - 1));
        let p = StoredParam {
            kind: ParamKind::Mpeg2Sequence,
            id: 0,
            serial: 0,
            dep: None,
            decode_idx: 0,
            offset: 0,
            bytes: &block,
        };
        let mut out = Vec::new();
        for_each_set_unit(Codec::Mpeg2, &p, |u, whole| out.push((u.len(), whole)));
        out
    }

    #[test]
    fn sequence_block_cut_at_a_truncated_unit_ends_with_a_cut_unit() {
        // `user_data` gardé sur `MAX_HEADER_BYTES` octets : le découpeur l'a peut-être coupé.
        assert_eq!(
            wholes(MAX_HEADER_BYTES),
            [(9, true), (MAX_HEADER_BYTES, false)]
        );
        assert_eq!(
            wholes(MAX_HEADER_BYTES - 1),
            [(9, true), (MAX_HEADER_BYTES - 1, true)]
        );
    }

    #[test]
    fn detailed_units_are_bounded() {
        // AU faite de remplissage H.264 (NAL 12) : au-delà de la borne, comptée seulement.
        let mut au = Vec::new();
        for _ in 0..MAX_DETAILED_UNITS + 10 {
            au.extend_from_slice(&[0, 0, 0, 1, 0x0C, 0xFF, 0x80]);
        }
        let s = au_syntax(Codec::H264, &au, &[]);
        assert_eq!((s.units.len(), s.omitted), (MAX_DETAILED_UNITS, 10));
        assert!(!s.interpretable);
        let small = au_syntax(Codec::H264, &au[..7], &[]);
        assert_eq!((small.units.len(), small.omitted), (1, 0));
        assert_eq!(small.units[0].unit_type, 12);
    }

    /// VPS HEVC hostile de `len` octets environ : `vps_max_layer_id` = 63 et
    /// `vps_num_layer_sets_minus1` = 10⁶ (non borné par la norme lue) donnent un
    /// `layer_id_included_flag` par bit jusqu'à la fin des données (revue finale de M4).
    fn hostile_vps(len: usize) -> Vec<u8> {
        let mut w = ma_bits::BitWriter::new();
        w.u(4, 0); // vps_video_parameter_set_id
        w.u(2, 3); // base_layer_internal, available
        w.u(6, 0); // vps_max_layers_minus1
        w.u(3, 0); // vps_max_sub_layers_minus1
        w.u(1, 1); // temporal_id_nesting
        w.u(16, 0xFFFF);
        w.u(8, 0x01); // profile_space, tier, profile_idc = 1
        w.u(32, 0x6000_0000);
        w.u(48, 0);
        w.u(8, 93); // general_level_idc
        w.u(1, 1); // sub_layer_ordering_info_present_flag
        w.ue(4);
        w.ue(2);
        w.ue(0);
        w.u(6, 63); // vps_max_layer_id
        w.ue(1_000_000); // vps_num_layer_sets_minus1
        let mut bits = w.finish();
        bits.resize(len, 0xFF);
        let mut nal = vec![0x40, 0x01];
        nal.extend(ma_bits::escape(&bits));
        nal
    }

    fn annexb(units: &[Vec<u8>]) -> Vec<u8> {
        let mut au = Vec::new();
        for u in units {
            au.extend_from_slice(&[0, 0, 0, 1]);
            au.extend_from_slice(u);
        }
        au
    }

    #[test]
    fn hostile_unit_tree_is_bounded_and_covers_the_unit() {
        // Revue finale de M4, Important 1 : 1 Mio donnait 8,4 millions de nœuds (~1 Go).
        let vps = hostile_vps(1 << 20);
        let s = au_syntax(Codec::Hevc, &annexb(std::slice::from_ref(&vps)), &[]);
        let t = &s.units[0].tree;
        assert!(
            t.nodes.len() <= ma_bits::MAX_UNIT_NODES + 1,
            "{} nœuds",
            t.nodes.len()
        );
        assert!(t.capped);
        let leaf = t.nodes.last().unwrap();
        assert_eq!(
            (leaf.name, leaf.value),
            (ma_bits::CAPPED_LEAF, Some(ma_bits::Value::Opaque))
        );
        // Les feuilles couvrent toute l'unité (ni octet d'émulation, ni bit de fin lu).
        assert_eq!(t.leaf_bits(), 8 * ma_bits::rbsp(&vps).data.len() as u64);
        // Mêmes fautes et même fin qu'en lecture rapide : la borne n'en invente pas.
        let mut cx = SyntaxContext::new(Codec::Hevc);
        let fast = cx.read(&vps, true, &mut Fast);
        assert_eq!(t.faults, fast.faults.as_slice());
        assert_eq!(t.end, fast.end);
        // Unité ordinaire : arbre entier, non borné.
        let small = au_syntax(Codec::Hevc, &annexb(&[hostile_vps(64)]), &[]);
        assert!(!small.units[0].tree.capped);
    }

    #[test]
    fn detailed_nodes_of_one_call_are_bounded() {
        // Seize unités hostiles de 256 Kio : la borne par appel coupe les dernières.
        let units: Vec<Vec<u8>> = (0..16).map(|_| hostile_vps(1 << 18)).collect();
        let s = au_syntax(Codec::Hevc, &annexb(&units), &[]);
        let total: usize = s.units.iter().map(|u| u.tree.nodes.len()).sum();
        assert!(total <= MAX_DETAILED_NODES + s.units.len(), "{total} nœuds");
        assert_eq!(s.units.len(), 16);
        assert!(s.units.iter().all(|u| u.tree.capped));
        let last = &s.units[15].tree;
        assert_eq!(
            last.nodes.len(),
            1,
            "budget épuisé : la feuille opaque seule"
        );
        assert_eq!(
            last.leaf_bits(),
            8 * ma_bits::rbsp(&units[15]).data.len() as u64
        );
    }

    #[test]
    fn mpeg2_sequence_block_gives_one_tree_per_unit() {
        // Bloc stocké : `sequence_header` puis une `sequence_extension`, code de début interne.
        let mut block = vec![0xB3, 0x2D, 0x02, 0x40, 0x13, 0xFF, 0xFF, 0xE0, 0x18];
        block.extend_from_slice(&[0, 0, 1, 0xB5, 0x14, 0x8A, 0x00, 0x01, 0x00, 0x00]);
        let p = StoredParam {
            kind: ParamKind::Mpeg2Sequence,
            id: 0,
            serial: 0,
            dep: None,
            decode_idx: 0,
            offset: 0,
            bytes: &block,
        };
        let a = active_param(Codec::Mpeg2, &p, &[p]);
        let roots: Vec<_> = a.trees.iter().map(|t| t.nodes[0].name).collect();
        assert_eq!(roots, ["sequence_header", "sequence_extension"]);
        assert_eq!(a.trees[1].stream_len, 7);
    }
}
