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
use ma_conform::{AuInput, Checker, Enabled, RULES, SubFamily, TrackContext, Wrapping};
use ma_core::descriptors::{AvcDescriptor, HevcDescriptor, VideoDescriptors};
use ma_core::facts::Sequence;
use ma_core::hdr::DoviConfig;
use ma_core::{Codec, ParamKind, RapKind};
use ma_es::{ContainerHdr, PocWalker, RapClass, StoredParam};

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
    /// Délais d'une unité SEI (H.264, HEVC) : aucune panique.
    fn timing(&self, _unit: &[u8]) {}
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
        fast.timing(&data);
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
    for (i, f) in faults.iter().enumerate() {
        if !designates(t, f, &faults[i..]) {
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
/// fautif, ou le groupe ouvert sans champ) et porte sa règle, ou celle d'une faute **posée
/// après elle** au même bit : un nœud ne garde qu'une règle, la dernière posée (deux règles sur
/// un même champ). `later` : la faute et celles posées après elle, dans l'ordre (une règle plus
/// ancienne au même bit ne la couvre pas : une faute déplacée sur un champ déjà fautif serait
/// passée).
/// Un arbre borné ([`UnitTree::capped`]) ne détaille pas la suite : ses feuilles opaques (la
/// 1re commence à la borne) portent toute faute qui y tombe.
fn designates(t: &UnitTree, f: &Fault, later: &[Fault]) -> bool {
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
                    later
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
    fn timing(&self, unit: &[u8]) {
        let t = self.sei_timing(unit);
        let cpbs = t.buffering.map_or(0, |b| b.nal.len().max(b.vcl.len()));
        assert!(cpbs <= 32, "{cpbs} CPB");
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
    fn timing(&self, unit: &[u8]) {
        let t = self.sei_timing(unit);
        let cpbs = t.buffering.map_or(0, |b| b.nal.len().max(b.vcl.len()));
        assert!(cpbs <= 32, "{cpbs} CPB");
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

// --- Chemins à la demande (cible `es_syntax`) -----------------------------------------------

/// Sélecteur de la cible `es_syntax` (1er octet) : bits 0–1, la norme (0 H.264, 1 HEVC,
/// 2 MPEG-2, 3 H.264) ; bit 2, jeux d'amorce du corpus ; bit 3, jeux tirés de l'entrée elle-même
/// (unités de paramètres, hostiles) ; bits 4–7, nombre de jeux donnés comme `before` (en
/// vigueur avant l'entrée), les suivants étant `own` (portés par ses octets, D10 de M5).
pub const ES_SYNTAX_PRIMED: u8 = 0b0100;
pub const ES_SYNTAX_OWN_SETS: u8 = 0b1000;

/// AU lues au plus par entrée de `es_syntax`.
const ES_SYNTAX_AUS: usize = 8;

fn codec_of(sel: u8) -> Codec {
    match sel & 3 {
        1 => Codec::Hevc,
        2 => Codec::Mpeg2,
        _ => Codec::H264,
    }
}

/// Genre de jeu d'une unité (même table que `ma-es`), `None` pour une autre unité.
fn set_kind(codec: Codec, unit: &[u8]) -> Option<ParamKind> {
    let first = *unit.first()?;
    Some(match (codec, first) {
        (Codec::H264, b) if b & 0x1F == 7 => ParamKind::Sps,
        (Codec::H264, b) if b & 0x1F == 8 => ParamKind::Pps,
        (Codec::Hevc, b) if (b >> 1) & 0x3F == 32 => ParamKind::Vps,
        (Codec::Hevc, b) if (b >> 1) & 0x3F == 33 => ParamKind::Sps,
        (Codec::Hevc, b) if (b >> 1) & 0x3F == 34 => ParamKind::Pps,
        (Codec::Mpeg2, 0xB3) => ParamKind::Mpeg2Sequence,
        (Codec::Mpeg2, 0xB8) => ParamKind::Mpeg2Gop,
        _ => return None,
    })
}

/// Jeux stockés comme les range l'indexation : une unité par jeu (octets d'émulation compris),
/// sauf le bloc de séquence MPEG-2 (`sequence_header`, puis chaque extension ou `user_data` qui
/// le suit avec son code de début). Numéros d'ordre croissants ; `dep`, le dernier jeu du genre
/// dont il dépend (H.264 PPS → SPS ; HEVC SPS → VPS, PPS → SPS).
fn stored_sets(codec: Codec, es: &[u8]) -> Vec<(ParamKind, Vec<u8>)> {
    let mut out: Vec<(ParamKind, Vec<u8>)> = Vec::new();
    let mut in_block = false;
    for (_, u) in ma_es::units(codec, es) {
        let kind = set_kind(codec, u);
        if codec == Codec::Mpeg2 && in_block && matches!(u.first(), Some(0xB5 | 0xB2)) {
            if let Some((_, b)) = out.last_mut() {
                b.extend_from_slice(&[0, 0, 1]);
                b.extend_from_slice(u);
            }
            continue;
        }
        in_block = kind == Some(ParamKind::Mpeg2Sequence);
        if let Some(k) = kind {
            out.push((k, u.to_vec()));
        }
    }
    out
}

/// `StoredParam` de `sets`, numérotés dans l'ordre.
fn as_stored(sets: &[(ParamKind, Vec<u8>)]) -> Vec<StoredParam<'_>> {
    let mut last: Vec<(ParamKind, u32)> = Vec::new();
    let mut out = Vec::with_capacity(sets.len());
    for (serial, (kind, bytes)) in sets.iter().enumerate() {
        let serial = u32::try_from(serial).unwrap_or(u32::MAX);
        let on = match kind {
            ParamKind::Pps => Some(ParamKind::Sps),
            ParamKind::Sps => Some(ParamKind::Vps),
            _ => None,
        };
        let dep = on.and_then(|k| last.iter().rev().find(|(l, _)| *l == k).map(|(_, s)| *s));
        out.push(StoredParam {
            kind: *kind,
            id: 0,
            serial,
            dep,
            decode_idx: 0,
            offset: 0,
            bytes,
        });
        last.push((*kind, serial));
    }
    out
}

/// Jeux d'amorce de `codec` (ES du corpus).
fn priming_es(codec: Codec) -> &'static [u8] {
    match codec {
        Codec::H264 => H264_SETS,
        Codec::Hevc => HEVC_SETS,
        Codec::Mpeg2 => MPEG2_SETS,
    }
}

/// Bornes des arbres d'une image (`au_syntax`) : chaque unité reçoit comme borne le reste du
/// budget `MAX_DETAILED_NODES` (au plus `MAX_UNIT_NODES`) ; un arbre qui l'atteint compte en plus
/// une feuille opaque, et une par groupe noté encore ouvert à la borne, c'est-à-dire par groupe
/// dont le sous-arbre contient la 1re feuille opaque (`TreeRecorder::with_limit`). Bornes
/// exactes, recalculées sur l'arbre : pas de profondeur supposée.
fn check_node_budget(units: &[ma_es::AuUnit]) {
    let mut budget = ma_es::MAX_DETAILED_NODES;
    for u in units {
        let nodes = &u.tree.nodes;
        let limit = ma_bits::MAX_UNIT_NODES.min(budget);
        let extra = match nodes.iter().position(|n| n.name == ma_bits::CAPPED_LEAF) {
            Some(c) => {
                let c = u32::try_from(c).unwrap_or(u32::MAX);
                let open = nodes
                    .iter()
                    .filter(|n| n.value.is_none() && n.children.contains(&c))
                    .count();
                1 + open
            }
            None => 0,
        };
        assert!(
            nodes.len() <= limit + extra,
            "{} nœuds pour une borne de {limit} (+{extra})",
            nodes.len()
        );
        budget = budget.saturating_sub(nodes.len());
    }
}

/// Point d'entrée de la cible `es_syntax` : arbres (`au_syntax`), données et grilles
/// (`au_data`, `SeqInfo`), timing (`au_timings`) et parcours de POC (`PocWalker`) des AU de l'entrée, sous des jeux
/// amorcés ou tirés de l'entrée. Invariant : aucune panique ; unités et nœuds bornés
/// ([`check_node_budget`]).
pub fn run_syntax(data: &[u8]) {
    let Some((&sel, rest)) = data.split_first() else {
        return;
    };
    let codec = codec_of(sel);
    let mut sets = Vec::new();
    if sel & ES_SYNTAX_PRIMED != 0 {
        sets.extend(stored_sets(codec, priming_es(codec)));
    }
    if sel & ES_SYNTAX_OWN_SETS != 0 {
        sets.extend(stored_sets(codec, rest));
    }
    let params = as_stored(&sets);
    // Deux jeux de lignes tirés de l'entrée : les premiers en vigueur avant, les autres portés.
    let (before, own) = params.split_at(usize::from(sel >> 4).min(params.len()));
    // Découpage seul (le découpeur a ses cibles `es_*`) : le niveau de syntaxe de l'indexation.
    let mut framer = ma_es::framer_with(
        codec,
        ma_es::FramerOptions {
            syntax: ma_es::SyntaxLevel::IndexOnly,
        },
    );
    let mut aus = Vec::new();
    framer.push(rest, &mut aus);
    framer.finish(&mut aus);
    let (mut walker, mut refs) = (None, None);
    let mut entries: Vec<&[u8]> = aus
        .iter()
        .take(ES_SYNTAX_AUS)
        .filter_map(|a| {
            let (s, e) = (usize::try_from(a.start).ok()?, usize::try_from(a.end).ok()?);
            rest.get(s..e)
        })
        .collect();
    // Sans AU découpée (pas de tranche), l'entrée entière tient lieu d'AU : ses unités sont lues.
    if entries.is_empty() {
        entries.push(rest);
    }
    for au in entries {
        let syn = ma_es::au_syntax(codec, au, before, own);
        assert!(syn.units.len() <= ma_es::MAX_DETAILED_UNITS);
        check_node_budget(&syn.units);
        let _ = ma_es::au_data(codec, au, before, own);
        if let Some(t) = ma_es::au_timings(codec, before, au) {
            assert!((1..=2).contains(&t.len()));
            let bytes: usize = t.iter().map(|t| t.nal_bytes as usize).sum();
            assert_eq!(bytes, au.len(), "octets des access units");
        }
        // Parcours qui part de la 1re entrée, sous les jeux en vigueur avant sa 1re unité.
        let w = walker.get_or_insert_with(|| PocWalker::new(codec, before));
        let _ = w.next(au);
        // De même pour les références : à une perte, il repart de l'entrée suivante.
        let refs = refs.get_or_insert_with(|| ma_es::RefsWalker::new(codec, before));
        if let Some(w) = refs {
            match w.next(au) {
                Ok(pictures) => assert!(!pictures.is_empty()),
                Err(_) => w.restart(),
            }
        }
    }
}

/// AU jugées au plus par entrée de `conform` : assez pour les fenêtres des règles de sortie.
const CONFORM_AUS: usize = 256;
/// Octets de réglage d'une entrée de `conform`, avant le flux.
pub const CONFORM_HEAD: usize = 4;

/// Point d'entrée de la cible `conform` : les AU de l'entrée passent par `video_facts` et par le
/// `Checker`, comme dans la passe.
///
/// Octets de tête : norme (bits 0 et 1), jeux d'amorce et jeux de l'entrée hors du flux (bits 2 et
/// 3), enveloppe (bits 4 et 5), Dolby Vision du conteneur (bit 6), PMT qui change (bit 7) ; graine des
/// temps, des pertes et des points d'accès ; deux octets des descripteurs. Invariants : aucune
/// panique ; constats d'une règle connue, bornés par séquence ; rien n'est dit non jugé d'une séquence
/// qui n'existe pas.
pub fn run_conform(data: &[u8]) {
    let Some((&[sel, seed, d0, d1], rest)) = data.split_first_chunk::<CONFORM_HEAD>() else {
        return;
    };
    let codec = codec_of(sel);
    let mut sets = Vec::new();
    if sel & ES_SYNTAX_PRIMED != 0 {
        sets.extend(stored_sets(codec, priming_es(codec)));
    }
    if sel & ES_SYNTAX_OWN_SETS != 0 {
        sets.extend(stored_sets(codec, rest));
    }
    let params = as_stored(&sets);
    let wrapping = match sel >> 4 & 3 {
        0 | 3 => Wrapping::Ts,
        1 => Wrapping::Other,
        _ => Wrapping::Raw,
    };
    let dovi = DoviConfig::from_syntax(u16::from_be_bytes([d0, d1]), Some(d1));
    let descriptors = descriptors(d0, d1, dovi);
    let container = ContainerHdr {
        dovi: (sel & 0x40 != 0).then_some(dovi),
        ..ContainerHdr::default()
    };
    let ctx = TrackContext {
        codec,
        wrapping,
        descriptors: (d0 != 0).then_some(&descriptors),
        dovi: container.dovi,
    };
    let mut checker = Checker::new(&ctx, Enabled::default().with(SubFamily::Dvb, true));
    checker.parameters(&params);

    let mut framer = ma_es::framer(codec);
    let mut aus = Vec::new();
    framer.push(rest, &mut aus);
    framer.finish(&mut aus);
    let (mut out, mut sequences) = (Vec::new(), 0u32);
    let mut chaos = u32::from(seed);
    let mut dts = 0i64;
    for (i, a) in aus.iter().take(CONFORM_AUS).enumerate() {
        let span = usize::try_from(a.start)
            .ok()
            .zip(usize::try_from(a.end).ok());
        let Some(bytes) = span.and_then(|(s, e)| rest.get(s..e)) else {
            continue;
        };
        let decode_idx = u32::try_from(i).unwrap_or(u32::MAX);
        // Suite congruente : une graine nulle donne un flux régulier, sans perte.
        chaos = chaos.wrapping_mul(1_664_525);
        let r = chaos >> 8;
        dts = dts.wrapping_add(match r & 0x1F {
            1 => i64::MAX / 3,
            2 => -7_200,
            3 => 0,
            _ => 3_600,
        });
        let rap = match a.meta.rap {
            RapClass::None => RapKind::None,
            RapClass::Cra => RapKind::Cra,
            RapClass::Bla => RapKind::Bla,
            _ => RapKind::Idr,
        };
        if rap != RapKind::None || i == 0 {
            if sel & 0x80 != 0 {
                checker.descriptors((sequences % 2 == 0).then_some(&descriptors));
            }
            if let Some(facts) = ma_es::video_facts(codec, &params, bytes, &container) {
                let seq = Sequence {
                    index: sequences,
                    first: decode_idx,
                    last: decode_idx.saturating_add(u32::from(d1)),
                };
                checker.sequence(&seq, &facts, &mut out);
                sequences += 1;
            }
        }
        let discontinuity = r >> 5 & 0x1F == 1;
        checker.access_unit(
            &AuInput {
                decode_idx,
                bytes,
                dts: (r >> 10 & 0x1F != 1).then_some(dts),
                pts: (r >> 15 & 0x1F != 1).then_some(dts.wrapping_add(i64::from(r >> 20) * 3_600)),
                rap,
                random_access: (wrapping == Wrapping::Ts).then_some(rap != RapKind::None),
                discontinuity,
                new_time_base: r >> 20 & 0x1F == 1,
            },
            &mut out,
        );
        if discontinuity {
            checker.parameters(&params);
        }
    }
    checker.finish(&mut out);

    // Un constat par séquence, règle, et fait ou outil : jamais un par image.
    let bound = 8 * RULES.len() * (sequences.max(1) as usize);
    assert!(
        out.len() <= bound,
        "{} constats pour {sequences}",
        out.len()
    );
    for f in &out {
        assert!(RULES.iter().any(|r| r.def.id == f.rule.def.id));
        // Les paramètres sont ceux du message : son texte n'a pas de trou.
        assert!(
            f.params.iter().map(|(k, _)| k).eq(f.rule.def.params),
            "{f:?}"
        );
    }
    assert_eq!(checker.counts().len(), out.len());
    for u in checker.unjudged() {
        assert!(u.sequence < sequences.max(1), "{u:?}");
    }
}

/// Descripteurs d'une PMT, d'après deux octets de l'entrée.
fn descriptors(d0: u8, d1: u8, dovi: DoviConfig) -> VideoDescriptors {
    let flag = |k: u8| d1 >> k & 1 != 0;
    VideoDescriptors {
        avc: (d0 & 1 != 0).then_some(AvcDescriptor {
            profile_idc: d1,
            constraints: d0,
            level_idc: d1,
            still_present: flag(0),
            picture_24_hour: flag(1),
            frame_packing_sei_not_present: flag(2),
        }),
        hevc: (d0 & 2 != 0).then_some(HevcDescriptor {
            profile_space: 0,
            tier: flag(0),
            profile_idc: d1 >> 3,
            compatibility: u32::from(d0) << 24,
            progressive_source: flag(1),
            interlaced_source: flag(2),
            non_packed: flag(3),
            frame_only: flag(4),
            copied_44_bits: u64::from(d0),
            level_idc: d1,
            still_present: flag(5),
            picture_24_hour: flag(6),
            sub_pic_hrd_params_not_present: flag(7),
            hdr_wcg_idc: d1 & 3,
            temporal_ids: (d0 & 8 != 0).then_some((d1 & 7, d1 >> 3 & 7)),
        }),
        dovi: (d0 & 4 != 0).then_some(dovi),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ma_bits::SyntaxNode;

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
        // Dans l'autre ordre, le nœud devrait porter `SPS_ID`, posée en dernier : un nœud qui
        // garde une règle plus ancienne (faute déplacée sur un champ fautif) est vu.
        let reversed = [two[1], two[0]];
        let e = check_tree(&t, &reversed, size).unwrap_err();
        assert!(e.contains("syn-h264-sps-id"), "{e}");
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
    fn stored_sets_are_those_of_the_indexer() {
        let kinds = |codec, es| -> Vec<ParamKind> {
            stored_sets(codec, es).iter().map(|(k, _)| *k).collect()
        };
        assert_eq!(
            kinds(Codec::H264, H264_SETS),
            [ParamKind::Sps, ParamKind::Pps]
        );
        assert_eq!(
            kinds(Codec::Hevc, HEVC_SETS),
            [ParamKind::Vps, ParamKind::Sps, ParamKind::Pps]
        );
        // Bloc de séquence : l'extension suit le `sequence_header` avec son code de début.
        let m = stored_sets(Codec::Mpeg2, MPEG2_SETS);
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].0, ParamKind::Mpeg2Sequence);
        assert_eq!(m[0].1, MPEG2_SETS[3..]);
        let hevc = stored_sets(Codec::Hevc, HEVC_SETS);
        let deps: Vec<Option<u32>> = as_stored(&hevc).iter().map(|p| p.dep).collect();
        assert_eq!(deps, [None, Some(0), Some(1)]);
    }

    #[test]
    fn node_budget_counts_one_leaf_per_open_group() {
        // SPS borné à 3 nœuds : la 1re feuille opaque tombe dans des groupes notés ; l'arbre
        // passe sa borne d'une feuille par groupe ouvert, plus une.
        let (t, ..) = read_within(h264_sets()[0], true, false, 3);
        let unit = |tree: UnitTree| ma_es::AuUnit {
            offset: 0,
            unit_type: 7,
            tree,
        };
        assert!(t.capped && t.nodes.len() > 3);
        // Arbre de taille ordinaire : sous la borne de l'unité.
        check_node_budget(&[unit(t.clone())]);
        // Budget épuisé par huit unités pleines : la suivante, bornée à 0, n'a droit qu'à sa
        // feuille opaque (aucun groupe noté).
        let mut full = t.clone();
        full.nodes = vec![t.nodes[1].clone(); ma_bits::MAX_UNIT_NODES];
        assert_ne!(t.nodes[1].name, ma_bits::CAPPED_LEAF);
        let leaf = t
            .nodes
            .iter()
            .find(|n| n.name == ma_bits::CAPPED_LEAF)
            .unwrap();
        let mut lone = t.clone();
        lone.nodes = vec![SyntaxNode {
            children: 1..1,
            ..leaf.clone()
        }];
        let mut units = vec![unit(full); 8];
        units.push(unit(lone));
        check_node_budget(&units);
        units.pop();
        units.push(unit(t));
        let r = std::panic::catch_unwind(|| check_node_budget(&units));
        assert!(r.is_err(), "borne nulle dépassée");
    }

    #[test]
    fn on_demand_paths_read_primed_and_hostile_inputs() {
        // Jeux d'amorce suivis d'une tranche : arbres, données, POC ; puis l'entrée seule, des
        // octets quelconques, et les jeux tirés de l'entrée.
        let slice = [0, 0, 0, 1, 0x65, 0x88, 0x84, 0x00, 0x33, 0xFF];
        for sel in 0..16u8 {
            let mut data = vec![sel];
            data.extend_from_slice(priming_es(codec_of(sel)));
            data.extend_from_slice(&slice);
            run_syntax(&data);
            run_syntax(&[sel, 0, 0, 1, 0xFF, 0x00, 0x00, 0x01]);
            run_syntax(&[sel]);
        }
        run_syntax(&[]);
    }

    #[test]
    fn conformity_reads_primed_and_hostile_inputs() {
        let slice = [0, 0, 0, 1, 0x65, 0x88, 0x84, 0x00, 0x33, 0xFF];
        for sel in 0..=u8::MAX {
            for head in [[0, 0, 0], [7, 0xFF, 0x5A]] {
                let mut data = vec![sel];
                data.extend_from_slice(&head);
                for _ in 0..3 {
                    data.extend_from_slice(priming_es(codec_of(sel)));
                    data.extend_from_slice(&slice);
                }
                run_conform(&data);
            }
            run_conform(&[sel, 1, 2, 3, 0, 0, 1, 0xFF, 0x00, 0x00, 0x01]);
            run_conform(&[sel]);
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
