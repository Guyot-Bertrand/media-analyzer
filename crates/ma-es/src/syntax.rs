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
//!
//! Offsets : un arbre compte en bits depuis le début de l'unité désemballée ; `UnitTree`
//! convertit vers les bits de l'unité dans le flux. [`AuUnit::offset`] situe l'unité dans
//! l'AU : en ES brut, octet du fichier = début de l'entrée + `offset` + octet dans l'unité.

use ma_bits::{End, Fast, Faults, Rbsp, Recorder, TreeRecorder, UnitTree, rbsp_into};
use ma_core::{Codec, ParamKind};

use crate::{MAX_PARAM_SET_BYTES, startcode};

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
        let mut rec = TreeRecorder::default();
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
                    a.found = c.sps(pps.sps_id).is_some();
                }
            }
            Ctx::Hevc(c) => {
                if let Some(pps) = a.pps.and_then(|id| c.pps(id)) {
                    a.sps = Some(pps.sps_id);
                    if let Some(sps) = c.sps(pps.sps_id) {
                        a.vps = Some(sps.vps_id);
                        a.found = true;
                    }
                }
            }
            Ctx::Mpeg2(_) => {}
        }
        a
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

/// Syntaxe d'une image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuSyntax {
    /// HEVC : VPS, SPS, PPS ; H.264 : SPS, PPS ; MPEG-2 : séquence, GOP. Dans cet ordre ; un
    /// jeu sans ligne est absent.
    pub active: Vec<ActiveParam>,
    /// Unités de l'image, dans l'ordre du flux.
    pub units: Vec<AuUnit>,
    /// Faux si le PPS ou le SPS de la 1re tranche manque (MPEG-2 : la séquence).
    pub interpretable: bool,
}

/// Appelle `f` sur chaque unité d'un jeu stocké, avec `whole`. Un jeu de
/// [`MAX_PARAM_SET_BYTES`] octets a pu être coupé à l'indexation : sa dernière unité est lue
/// comme un début d'unité.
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
        f(u, !(cut && it.peek().is_none()));
    }
}

/// Type d'unité de tranche (H.264 : NAL 1, 5 ; HEVC : NAL 0 à 9, 16 à 21), d'après son 1er
/// octet.
fn is_slice(codec: Codec, first: u8) -> bool {
    match codec {
        Codec::H264 => matches!(first & 0x1F, 1 | 5),
        Codec::Hevc => matches!((first >> 1) & 0x3F, 0..=9 | 16..=21),
        Codec::Mpeg2 => false,
    }
}

/// Syntaxe de l'image `au` (octets de l'entrée d'index) sous les jeux `params` (lignes en
/// vigueur à cette image, avec les jeux qu'elles citent par `dep`).
#[must_use]
pub fn au_syntax(codec: Codec, au: &[u8], params: &[StoredParam<'_>]) -> AuSyntax {
    // 1. Jeux dans l'ordre de leur réception.
    let mut sorted: Vec<&StoredParam<'_>> = params.iter().collect();
    sorted.sort_by_key(|p| p.serial);
    let mut cx = SyntaxContext::new(codec);
    for p in &sorted {
        cx.read_set(p);
    }
    // 2. Jeux qu'active la 1re tranche.
    let first = units(codec, au)
        .find(|(_, u)| is_slice(codec, u[0]))
        .and_then(|(_, u)| {
            let p = cx.parse(u, true, &mut Fast);
            p.slice_pps()
        });
    let activated = first.map(|pps| cx.activated(pps)).unwrap_or_default();
    cx.set_sei_sps(activated.sps.filter(|_| activated.found));
    let interpretable = match &cx.ctx {
        Ctx::Mpeg2(c) => c.sequence().is_some(),
        _ => activated.found,
    };
    // 3. Unités de l'image, en détail.
    let au_units: Vec<AuUnit> = units(codec, au)
        .map(|(at, u)| {
            let (p, tree) = cx.tree_of(u, true);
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
        interpretable,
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
