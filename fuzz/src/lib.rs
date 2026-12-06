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
//! existant ; `stream_bit` des feuilles croissant et borné par l'unité du flux ; chaque nœud
//! contenu (bits) dans les groupes dont le sous-arbre le contient.

use std::fmt::Debug;

use ma_bits::{End, Fast, Fault, Faults, Rbsp, Rule, TreeRecorder, UnitTree, rbsp, rules};
use ma_core::Codec;

/// Lecteur d'une norme : contexte et lecture d'une unité dans les deux modes.
pub trait Reader: PartialEq + Debug + Sized {
    type Parsed: PartialEq + Debug;
    const CODEC: Codec;
    fn new_context() -> Self;
    /// Jeux de paramètres d'un flux du corpus : ES Annex B (codes de début, octets d'émulation
    /// compris), découpé avec la règle du découpeur.
    fn primed_sets() -> &'static [u8];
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
    for (_, set) in ma_es::units(R::CODEC, R::primed_sets()) {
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
        if let Err(e) = check_tree(&t, R::faults(&pt).as_slice(), 8 * data.len() as u64) {
            panic!("{e}");
        }
    }
}

/// Invariants de l'arbre d'une unité de `size_bits` bits (désemballée) ; `Err` décrit l'écart.
fn check_tree(t: &UnitTree, faults: &[Fault], size_bits: u64) -> Result<(), String> {
    let mut next = 0;
    let mut last_stream = 0;
    for n in t.nodes.iter().filter(|n| n.value.is_some()) {
        if n.bit_offset != next {
            return Err(format!(
                "feuille {} non contiguë ({} ≠ {next})",
                n.name, n.bit_offset
            ));
        }
        next = n.bit_offset + n.bit_len;
        let s = t.stream_bit(n.bit_offset);
        if s < last_stream {
            return Err(format!("stream_bit décroissant à {}", n.name));
        }
        last_stream = s;
    }
    if next > size_bits {
        return Err(format!("feuilles : {next} bits > {size_bits}"));
    }
    if t.end == End::Complete && next != size_bits {
        return Err(format!(
            "unité complète non couverte : {next} bits sur {size_bits}"
        ));
    }
    if t.stream_bit(next) > 8 * u64::from(t.stream_len) {
        return Err("feuilles au-delà de l'unité du flux".into());
    }
    contained(t)?;
    for f in faults {
        if !designates(t, f, faults) {
            return Err(format!(
                "faute {} au bit {} : aucun nœud ne la porte",
                f.rule.def.id, f.bit
            ));
        }
    }
    Ok(())
}

/// Sous-arbres : `children` commence après son nœud et reste dans l'arbre ; chaque nœud du
/// sous-arbre d'un groupe tient dans les bits du groupe.
fn contained(t: &UnitTree) -> Result<(), String> {
    for (i, p) in t.nodes.iter().enumerate() {
        let (start, end) = (p.children.start as usize, p.children.end as usize);
        if start != i + 1 || end < start || end > t.nodes.len() {
            return Err(format!("{} : sous-arbre {start}..{end} invalide", p.name));
        }
        let p_end = p.bit_offset + p.bit_len;
        if let Some(c) = t.nodes[start..end]
            .iter()
            .find(|c| c.bit_offset < p.bit_offset || c.bit_offset + c.bit_len > p_end)
        {
            return Err(format!(
                "{} [{}, +{}] hors de {} [{}, +{}]",
                c.name, c.bit_offset, c.bit_len, p.name, p.bit_offset, p.bit_len
            ));
        }
    }
    Ok(())
}

/// La faute est portée par le nœud qu'elle désigne : erreur de lecture (`TRUNCATED`,
/// `EXP_GOLOMB`), un groupe étiqueté de cette règle qui contient le bit de l'erreur ; toute
/// autre faute (`fault`, `fault_at`, `stop`), un nœud qui commence au bit de la faute (le champ
/// fautif, ou le groupe ouvert sans champ) et porte sa règle, ou celle d'une autre faute au même
/// bit : un nœud ne garde qu'une règle, la dernière posée (deux règles sur un même champ).
/// Un arbre borné ([`UnitTree::capped`]) ne détaille pas la suite : ses feuilles opaques (la
/// 1re commence à la borne) portent toute faute qui y tombe.
fn designates(t: &UnitTree, f: &Fault, faults: &[Fault]) -> bool {
    let read_error = |r: &Rule| r == &rules::TRUNCATED || r == &rules::EXP_GOLOMB;
    let in_capped_leaf = t.capped
        && t.nodes
            .iter()
            .find(|n| n.name == ma_bits::CAPPED_LEAF && n.value == Some(ma_bits::Value::Opaque))
            .is_some_and(|n| n.bit_offset <= f.bit);
    if in_capped_leaf {
        true
    } else if read_error(f.rule) {
        t.nodes.iter().any(|n| {
            n.value.is_none()
                && n.error.is_some_and(|e| e == f.rule)
                && n.bit_offset <= f.bit
                && f.bit <= n.bit_offset + n.bit_len
        })
    } else {
        t.nodes.iter().any(|n| {
            n.bit_offset == f.bit
                && n.error.is_some_and(|e| {
                    faults
                        .iter()
                        .any(|g| g.bit == f.bit && !read_error(g.rule) && g.rule == e)
                })
        })
    }
}

/// Jeux d'amorce : extraits octet pour octet des ES du corpus (codes de début compris),
/// vérifiés par `xtask` (`fuzz::tests::priming_sets_are_those_of_the_corpus`).
/// SPS et PPS de `es_h264` (1280 × 720 High).
const H264_SETS: &[u8] = include_bytes!("../priming/h264.es");
/// VPS, SPS et PPS de `es_hevc` (1280 × 720 Main 10).
const HEVC_SETS: &[u8] = include_bytes!("../priming/hevc.es");
/// `sequence_header` et `sequence_extension` de `es_mpeg2` (720 × 576 Main).
const MPEG2_SETS: &[u8] = include_bytes!("../priming/mpeg2.es");

impl Reader for ma_h264::Context {
    type Parsed = ma_h264::Parsed;
    const CODEC: Codec = Codec::H264;
    fn new_context() -> Self {
        Self::new()
    }
    fn primed_sets() -> &'static [u8] {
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
    fn primed_sets() -> &'static [u8] {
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
    fn primed_sets() -> &'static [u8] {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Arbre et fautes de `unit` (H.264, contexte amorcé si `primed`).
    fn read(unit: &[u8], whole: bool, primed: bool) -> (UnitTree, Vec<Fault>, u64) {
        read_within(unit, whole, primed, ma_bits::MAX_UNIT_NODES)
    }

    /// [`read`] dans un arbre d'au plus `limit` nœuds.
    fn read_within(
        unit: &[u8],
        whole: bool,
        primed: bool,
        limit: usize,
    ) -> (UnitTree, Vec<Fault>, u64) {
        let mut c = if primed {
            super::primed::<ma_h264::Context>()
        } else {
            ma_h264::Context::new()
        };
        let r = rbsp(unit);
        let mut rec = TreeRecorder::with_limit(limit);
        let p = c.parse_tree(&r.data, whole, &mut rec);
        let t = UnitTree::from_parts(rec, &p.faults, p.end, Some(&r), unit.len());
        (t, p.faults.as_slice().to_vec(), 8 * r.data.len() as u64)
    }

    /// Unités d'amorce H.264 : SPS, PPS.
    fn h264_sets() -> Vec<&'static [u8]> {
        ma_es::units(Codec::H264, H264_SETS)
            .map(|(_, u)| u)
            .collect()
    }

    /// SPS de `es_h264` dont `reserved_zero_2bits` vaut 3 (faute au bit 22).
    fn reserved_sps() -> Vec<u8> {
        let mut sps = h264_sets()[0].to_vec();
        sps[2] |= 3;
        sps
    }

    #[test]
    fn primed_sets_read_without_fault() {
        let lens =
            |codec, es| -> Vec<usize> { ma_es::units(codec, es).map(|(_, u)| u.len()).collect() };
        assert_eq!(lens(Codec::H264, H264_SETS), [26, 4]);
        assert_eq!(lens(Codec::Hevc, HEVC_SETS).len(), 3);
        assert_eq!(lens(Codec::Mpeg2, MPEG2_SETS), [9, 7]);
        let _ = super::primed::<ma_h264::Context>();
        let _ = super::primed::<ma_h265::Context>();
        let _ = super::primed::<ma_mpeg2v::Context>();
    }

    #[test]
    fn a_fault_on_its_field_passes() {
        let (t, faults, size) = read(&reserved_sps(), true, false);
        assert_eq!(faults.len(), 1);
        assert_eq!(
            (faults[0].rule.def.id, faults[0].bit),
            ("syn-h264-sps-reserved-zero", 22)
        );
        assert_eq!(check_tree(&t, &faults, size), Ok(()));
        // Deux règles sur le même champ : le nœud garde la dernière, les deux fautes passent.
        let two = [
            Fault {
                rule: &ma_h264::rules::SPS_ID,
                ..faults[0]
            },
            faults[0],
        ];
        assert_eq!(check_tree(&t, &two, size), Ok(()));
    }

    #[test]
    fn a_fault_on_another_field_is_caught() {
        let (t, faults, size) = read(&reserved_sps(), true, false);
        // Même règle, rattachée au champ voisin (`level_idc`, bit 24) ou au début de l'unité.
        for bit in [24, 16, 0] {
            let moved = [Fault { bit, ..faults[0] }];
            assert!(check_tree(&t, &moved, size).is_err(), "bit {bit}");
        }
        // Même bit, autre règle.
        let other = [Fault {
            rule: &ma_h264::rules::SPS_BIT_DEPTH,
            ..faults[0]
        }];
        assert!(check_tree(&t, &other, size).is_err());
    }

    #[test]
    fn a_read_error_lies_in_its_labelled_group() {
        // SPS coupé dans `level_idc` : troncature au bit 24, groupes étiquetés.
        let (t, faults, size) = read(&h264_sets()[0][..4], true, false);
        assert_eq!(faults.len(), 1);
        assert_eq!(faults[0].rule, &rules::TRUNCATED);
        assert_eq!(check_tree(&t, &faults, size), Ok(()));
        let outside = [Fault {
            bit: size + 64,
            ..faults[0]
        }];
        assert!(check_tree(&t, &outside, size).is_err());
    }

    #[test]
    fn a_fault_in_the_capped_leaf_passes() {
        // Arbre borné à 3 nœuds : la faute du bit 22 tombe dans la feuille opaque.
        let (t, faults, size) = read_within(&reserved_sps(), true, false, 3);
        assert!(t.capped);
        assert_eq!(faults.len(), 1);
        assert_eq!(check_tree(&t, &faults, size), Ok(()));
        let before = [Fault {
            bit: 0,
            ..faults[0]
        }];
        assert!(check_tree(&t, &before, size).is_err(), "avant la borne");
    }

    #[test]
    fn a_node_outside_its_group_is_caught() {
        let (mut t, faults, size) = read(h264_sets()[1], true, true);
        assert_eq!(check_tree(&t, &faults, size), Ok(()));
        // Le groupe de l'unité raccourci d'un bit : sa dernière feuille en déborde.
        assert!(t.nodes[0].value.is_none() && !t.nodes[0].children.is_empty());
        t.nodes[0].bit_len -= 1;
        let e = check_tree(&t, &faults, size).unwrap_err();
        assert!(e.contains("hors de"), "{e}");
        // Sous-arbre au-delà de l'arbre.
        let (mut t, ..) = read(h264_sets()[1], true, true);
        t.nodes[0].children.end += 1;
        assert!(check_tree(&t, &faults, size).is_err());
    }

    #[test]
    fn capped_leaves_stay_in_their_groups() {
        // Borne atteinte dans un groupe intérieur du SPS, lu ensuite dans les groupes
        // extérieurs : chaque feuille opaque reste dans son groupe.
        for limit in 1..40 {
            let (t, faults, size) = read_within(h264_sets()[0], true, false, limit);
            assert!(t.capped);
            assert_eq!(check_tree(&t, &faults, size), Ok(()), "borne {limit}");
        }
    }

    #[test]
    fn uncovered_complete_unit_is_caught() {
        let (mut t, faults, size) = read(h264_sets()[1], true, true);
        assert_eq!(t.end, End::Complete);
        assert_eq!(check_tree(&t, &faults, size), Ok(()));
        t.nodes.retain(|n| n.name != "rbsp_stop_one_bit");
        assert!(check_tree(&t, &faults, size).is_err());
    }
}
