//! Lecture différentielle des cibles `syn_*` : chaque unité est lue par deux contextes jumeaux,
//! l'un en mode rapide (`Fast`), l'autre en mode détaillé (`TreeRecorder`), et les deux lectures
//! doivent s'accorder.
//!
//! Entrée : le 1er octet choisit `whole` (bit 0) et un contexte amorcé (bit 1 : jeux de
//! paramètres d'un flux du corpus, lus avant l'entrée) ; le reste est découpé en unités avec la
//! règle du découpeur (`ma_es::units`) ; sans code de début, c'est une seule unité.
//!
//! Invariants, vérifiés par `assert!` (un écart est un plantage pour libFuzzer) : mêmes `Parsed`
//! (unité, fautes, `end`) et mêmes contextes après chaque unité ; feuilles de l'arbre contiguës
//! depuis le bit 0, croissantes et sans recouvrement ; `leaf_bits() ≤ 8 × taille` (unité
//! désemballée), avec égalité si `End::Complete` ; chaque faute désigne une feuille ou un groupe
//! existant ; `stream_bit` des feuilles croissant et borné par l'unité du flux.

use std::fmt::Debug;

use ma_bits::{End, Fast, Faults, Rbsp, TreeRecorder, UnitTree, rbsp};
use ma_core::Codec;

/// Lecteur d'une norme : contexte et lecture d'une unité dans les deux modes.
pub trait Reader: PartialEq + Debug + Sized {
    type Parsed: PartialEq + Debug;
    const CODEC: Codec;
    fn new_context() -> Self;
    /// Jeux de paramètres d'un flux du corpus (unités du flux, octets d'émulation compris).
    fn primed_sets() -> &'static [&'static [u8]];
    /// Après l'amorce : SPS des SEI qui en dépendent (D10).
    fn after_priming(&mut self) {}
    fn parse_fast(&mut self, unit: &[u8], whole: bool) -> Self::Parsed;
    fn parse_tree(&mut self, unit: &[u8], whole: bool, rec: &mut TreeRecorder) -> Self::Parsed;
    fn faults(p: &Self::Parsed) -> &Faults;
    fn end(p: &Self::Parsed) -> End;
}

/// Unité prête à lire : octets donnés au lecteur, et correspondance avec le flux (H.264, HEVC).
fn unescaped(codec: Codec, unit: &[u8]) -> (Vec<u8>, Option<Rbsp>) {
    match codec {
        Codec::Mpeg2 => (unit.to_vec(), None),
        _ => {
            let r = rbsp(unit);
            (r.data.clone(), Some(r))
        }
    }
}

/// Contexte amorcé : chaque jeu est lu en mode rapide et doit l'être sans faute.
fn primed<R: Reader>() -> R {
    let mut c = R::new_context();
    for set in R::primed_sets() {
        let (data, _) = unescaped(R::CODEC, set);
        let p = c.parse_fast(&data, true);
        assert!(
            R::faults(&p).is_empty() && R::end(&p) == End::Complete,
            "jeu d'amorce fautif : {p:?}"
        );
    }
    c.after_priming();
    c
}

/// Point d'entrée des cibles `syn_*`.
pub fn run<R: Reader>(data: &[u8]) {
    let Some((&sel, rest)) = data.split_first() else {
        return;
    };
    let whole = sel & 1 != 0;
    let (mut fast, mut tree) = if sel & 2 != 0 {
        (primed::<R>(), primed::<R>())
    } else {
        (R::new_context(), R::new_context())
    };
    let mut units: Vec<&[u8]> = ma_es::units(R::CODEC, rest).map(|(_, u)| u).collect();
    if units.is_empty() {
        units.push(rest);
    }
    for unit in units {
        let (data, map) = unescaped(R::CODEC, unit);
        let pf = fast.parse_fast(&data, whole);
        let mut rec = TreeRecorder::default();
        let pt = tree.parse_tree(&data, whole, &mut rec);
        assert_eq!(pf, pt, "Parsed différents");
        assert_eq!(fast, tree, "contextes différents");
        let t = UnitTree::from_parts(rec, R::faults(&pt), R::end(&pt), map.as_ref(), unit.len());
        check_tree(&t, R::faults(&pt), 8 * data.len() as u64);
    }
}

/// Invariants de l'arbre d'une unité de `size_bits` bits (désemballée).
fn check_tree(t: &UnitTree, faults: &Faults, size_bits: u64) {
    let mut next = 0;
    let mut last_stream = 0;
    for n in t.nodes.iter().filter(|n| n.value.is_some()) {
        assert_eq!(n.bit_offset, next, "feuille {} non contiguë", n.name);
        next = n.bit_offset + n.bit_len;
        let s = t.stream_bit(n.bit_offset);
        assert!(s >= last_stream, "stream_bit décroissant à {}", n.name);
        last_stream = s;
    }
    assert_eq!(next, t.leaf_bits());
    assert!(
        t.leaf_bits() <= size_bits,
        "{} > {size_bits}",
        t.leaf_bits()
    );
    if t.end == End::Complete {
        assert_eq!(t.leaf_bits(), size_bits, "unité complète non couverte");
    }
    assert!(t.stream_bit(next) <= 8 * u64::from(t.stream_len));
    for f in faults.as_slice() {
        assert!(
            t.nodes
                .iter()
                .any(|n| n.error.is_some_and(|e| e == f.rule) || n.bit_offset == f.bit),
            "faute {} au bit {} sans nœud",
            f.rule.def.id,
            f.bit
        );
    }
}

/// SPS et PPS de `es_h264` (1280 × 720 High).
const H264_SETS: &[&[u8]] = &[
    &[
        0x67, 0x64, 0x00, 0x1F, 0xAC, 0xD9, 0x40, 0x50, 0x05, 0xBB, 0x01, 0x10, 0x00, 0x00, 0x03,
        0x00, 0x10, 0x00, 0x00, 0x03, 0x03, 0x20, 0xF1, 0x83, 0x19, 0x60,
    ],
    &[0x68, 0xEF, 0xBC, 0xB0],
];

/// VPS, SPS et PPS de `es_hevc` (1280 × 720 Main 10).
const HEVC_SETS: &[&[u8]] = &[
    &[
        0x40, 0x01, 0x0C, 0x01, 0xFF, 0xFF, 0x02, 0x20, 0x00, 0x00, 0x03, 0x00, 0x90, 0x00, 0x00,
        0x03, 0x00, 0x00, 0x03, 0x00, 0x78, 0x95, 0x94, 0x09,
    ],
    &[
        0x42, 0x01, 0x01, 0x02, 0x20, 0x00, 0x00, 0x03, 0x00, 0x90, 0x00, 0x00, 0x03, 0x00, 0x00,
        0x03, 0x00, 0x78, 0xA0, 0x02, 0x80, 0x80, 0x2D, 0x13, 0x65, 0x95, 0x95, 0x29, 0x30, 0xBC,
        0x05, 0xA0, 0x20, 0x00, 0x00, 0x03, 0x00, 0x20, 0x00, 0x00, 0x06, 0x41,
    ],
    &[0x44, 0x01, 0xC0, 0x73, 0xC1, 0x89],
];

/// `sequence_header` et `sequence_extension` de `es_mpeg2` (720 × 576 Main).
const MPEG2_SETS: &[&[u8]] = &[
    &[0xB3, 0x2D, 0x02, 0x40, 0x13, 0x15, 0xF9, 0x23, 0x80],
    &[0xB5, 0x14, 0x82, 0x00, 0x01, 0x00, 0x00],
];

impl Reader for ma_h264::Context {
    type Parsed = ma_h264::Parsed;
    const CODEC: Codec = Codec::H264;
    fn new_context() -> Self {
        Self::new()
    }
    fn primed_sets() -> &'static [&'static [u8]] {
        H264_SETS
    }
    fn after_priming(&mut self) {
        self.set_sei_sps(Some(0));
    }
    fn parse_fast(&mut self, unit: &[u8], whole: bool) -> Self::Parsed {
        self.parse(unit, whole, &mut Fast)
    }
    fn parse_tree(&mut self, unit: &[u8], whole: bool, rec: &mut TreeRecorder) -> Self::Parsed {
        self.parse(unit, whole, rec)
    }
    fn faults(p: &Self::Parsed) -> &Faults {
        &p.faults
    }
    fn end(p: &Self::Parsed) -> End {
        p.end
    }
}

impl Reader for ma_h265::Context {
    type Parsed = ma_h265::Parsed;
    const CODEC: Codec = Codec::Hevc;
    fn new_context() -> Self {
        Self::new()
    }
    fn primed_sets() -> &'static [&'static [u8]] {
        HEVC_SETS
    }
    fn after_priming(&mut self) {
        self.set_sei_sps(Some(0));
    }
    fn parse_fast(&mut self, unit: &[u8], whole: bool) -> Self::Parsed {
        self.parse(unit, whole, &mut Fast)
    }
    fn parse_tree(&mut self, unit: &[u8], whole: bool, rec: &mut TreeRecorder) -> Self::Parsed {
        self.parse(unit, whole, rec)
    }
    fn faults(p: &Self::Parsed) -> &Faults {
        &p.faults
    }
    fn end(p: &Self::Parsed) -> End {
        p.end
    }
}

impl Reader for ma_mpeg2v::Context {
    type Parsed = ma_mpeg2v::Parsed;
    const CODEC: Codec = Codec::Mpeg2;
    fn new_context() -> Self {
        Self::new()
    }
    fn primed_sets() -> &'static [&'static [u8]] {
        MPEG2_SETS
    }
    fn parse_fast(&mut self, unit: &[u8], whole: bool) -> Self::Parsed {
        self.parse(unit, whole, &mut Fast)
    }
    fn parse_tree(&mut self, unit: &[u8], whole: bool, rec: &mut TreeRecorder) -> Self::Parsed {
        self.parse(unit, whole, rec)
    }
    fn faults(p: &Self::Parsed) -> &Faults {
        &p.faults
    }
    fn end(p: &Self::Parsed) -> End {
        p.end
    }
}
