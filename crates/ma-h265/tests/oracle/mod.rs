//! Machinerie commune des tests d'égalité avec `trace_headers` (`trace_oracle.rs`,
//! `conformance.rs`).
//!
//! `trace_headers` ouvre une unité par message SEI, titrée d'après sa charge (« User Data
//! Unregistered », « Time Code »…) ; l'unité NAL porte l'en-tête de NAL et celui du 1er message,
//! chaque sous-unité sa charge puis l'en-tête du message suivant (ou les bits de fin). Nos
//! arbres SEI sont découpés de même aux groupes de charge avant la comparaison.

#![allow(dead_code)]

use std::path::Path;

use ma_bits::{TreeRecorder, UnitTree, rbsp};
use ma_h265::{Context, Unit};
use ma_testkit::{TraceGap, TraceReport, annexb_units, compare_trace, trace_headers};

/// Titres `trace_headers` des unités comparées → groupe racine de nos arbres (ou de nos
/// morceaux d'arbre SEI).
pub const TITLES: &[(&str, &str)] = &[
    ("Video Parameter Set", "nal_unit"),
    ("Sequence Parameter Set", "nal_unit"),
    ("Picture Parameter Set", "nal_unit"),
    ("Access Unit Delimiter", "nal_unit"),
    ("Slice Segment Header", "nal_unit"),
    ("Prefix Supplemental Enhancement Information", "nal_unit"),
    ("Suffix Supplemental Enhancement Information", "nal_unit"),
    ("Buffering Period", "buffering_period"),
    ("Picture Timing", "pic_timing"),
    ("Registered User Data", "user_data_registered_itu_t_t35"),
    ("User Data Unregistered", "user_data_unregistered"),
    ("Recovery Point", "recovery_point"),
    ("Time Code", "time_code"),
    ("Active Parameter Sets", "active_parameter_sets"),
    ("Decoded Picture Hash", "decoded_picture_hash"),
];

/// Groupes de charge SEI où commence une sous-unité de `trace_headers`.
pub const PAYLOADS: [&str; 8] = [
    "buffering_period",
    "pic_timing",
    "user_data_registered_itu_t_t35",
    "user_data_unregistered",
    "recovery_point",
    "time_code",
    "active_parameter_sets",
    "decoded_picture_hash",
];

/// Écarts admis sur le corpus, chacun avec sa raison.
pub const GAPS: &[TraceGap<'static>] = &[
    TraceGap {
        unit: "*",
        name: "general_reserved_zero_*",
        reason: "FFmpeg lit les champs réservés de plus de 32 bits (general_reserved_zero_35bits, \
                 _34bits ou _43bits selon le profil) en deux morceaux du même nom ; la norme \
                 (§7.3.3) en fait un seul élément u(35), u(34) ou u(43), gardé tel quel chez nous",
    },
    TraceGap {
        unit: "User Data Unregistered",
        name: "user_data_payload_byte*",
        reason: "FFmpeg détaille chaque octet de user_data_payload_byte ; chez nous, une feuille \
                 opaque (charge libre de l'encodeur)",
    },
];

/// Découpe l'arbre d'une SEI aux groupes de charge (voir l'en-tête du fichier).
pub fn split_sei(tree: &UnitTree) -> Vec<UnitTree> {
    let cuts: Vec<usize> = tree
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.value.is_none() && PAYLOADS.contains(&n.name))
        .map(|(i, _)| i)
        .collect();
    let mut bounds = vec![0];
    bounds.extend(&cuts);
    bounds.push(tree.nodes.len());
    bounds
        .windows(2)
        .map(|w| {
            let mut part = tree.clone();
            part.nodes = tree.nodes[w[0]..w[1]].to_vec();
            part
        })
        .collect()
}

/// Faute d'une unité : rang de l'unité dans le flux, type de NAL, règle, bit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitFault {
    pub unit: usize,
    pub nal_unit_type: u8,
    pub id: &'static str,
    pub bit: u64,
}

/// Lecture d'un flux : arbres (SEI découpées), fautes, comptes.
pub struct Read {
    pub trees: Vec<UnitTree>,
    pub faults: Vec<UnitFault>,
    pub sets: usize,
    pub slices: usize,
    pub sei_units: usize,
}

/// Lit toutes les unités de `es` (flux Annex B) que `trace_headers` détaille : jeux de
/// paramètres, AUD, segments de tranche, SEI ; un même contexte pour tout le flux.
pub fn read_stream(name: &str, es: &[u8]) -> Read {
    let mut ctx = Context::new();
    let mut out = Read {
        trees: Vec::new(),
        faults: Vec::new(),
        sets: 0,
        slices: 0,
        sei_units: 0,
    };
    for (n, (_, unit)) in annexb_units(es, true).into_iter().enumerate() {
        let ty = unit.first().map_or(0, |b| (b >> 1) & 0x3F);
        if !matches!(ty, 0..=9 | 16..=21 | 32..=35 | 39 | 40) {
            continue;
        }
        let r = rbsp(unit);
        let mut t = TreeRecorder::default();
        let p = ctx.parse(&r.data, true, &mut t);
        out.faults
            .extend(p.faults.as_slice().iter().map(|f| UnitFault {
                unit: n,
                nal_unit_type: ty,
                id: f.rule.def.id,
                bit: f.bit,
            }));
        let tree = UnitTree::from_parts(t, &p.faults, p.end, Some(&r), unit.len());
        assert_eq!(tree.leaf_bits(), 8 * r.data.len() as u64, "{name}");
        match p.unit {
            // D10 : les SEI qui dépendent du SPS sont lues avec celui des tranches.
            Unit::Sps { id } => {
                ctx.set_sei_sps(Some(id));
                out.sets += 1;
            }
            Unit::Slice(h) => {
                assert_eq!(h.stage, ma_h265::Stage::Full, "{name}");
                out.slices += 1;
            }
            Unit::Sei(_) => out.sei_units += 1,
            Unit::Other | Unit::Unreadable => panic!("{name} : {:?}", p.unit),
            _ => {}
        }
        if matches!(ty, 39 | 40) {
            out.trees.extend(split_sei(&tree));
        } else {
            out.trees.push(tree);
        }
    }
    assert!(out.sets > 0, "{name} : aucun SPS lu");
    assert!(out.slices > 0, "{name} : aucune tranche lue");
    out
}

/// Compare `trees` aux unités de `trace_headers` sur `path`.
pub fn compare(path: &Path, trees: &[UnitTree], gaps: &[TraceGap<'_>]) -> TraceReport {
    let theirs: Vec<_> = trace_headers(path)
        .into_iter()
        .filter(|u| !u.extradata && TITLES.iter().any(|(t, _)| *t == u.title))
        .collect();
    compare_trace(trees, &theirs, TITLES, gaps)
}

/// Compare toutes les unités lues de `es` (flux Annex B de `path`) à `trace_headers`, sans
/// faute admise ; rend les indices des écarts admis inutilisés.
pub fn check_stream(name: &str, path: &Path, es: &[u8], gaps: &[TraceGap<'_>]) -> Vec<usize> {
    let Read {
        trees,
        faults,
        slices,
        sei_units,
        ..
    } = read_stream(name, es);
    assert!(faults.is_empty(), "{name} : {faults:?}");
    let report = compare(path, &trees, gaps);
    assert!(
        report.mismatches.is_empty(),
        "{name} ({slices} tranches, {sei_units} SEI) : {} écarts, dont {:#?}",
        report.mismatches.len(),
        &report.mismatches[..report.mismatches.len().min(20)]
    );
    report.unused_gaps
}
