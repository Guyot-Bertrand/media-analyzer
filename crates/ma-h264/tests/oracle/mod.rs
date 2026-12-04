//! Machinerie commune des tests d'égalité avec `trace_headers` (`trace_oracle.rs`,
//! `conformance.rs`).
//!
//! `trace_headers` ouvre une unité par message SEI, titrée d'après sa charge (« User Data
//! Unregistered », « Picture Timing »…) ; l'unité NAL porte l'en-tête de NAL et celui du 1er
//! message, chaque sous-unité sa charge puis l'en-tête du message suivant (ou les bits de fin).
//! Nos arbres SEI sont découpés de même aux groupes de charge avant la comparaison.

#![allow(dead_code)]

use std::path::Path;

use ma_bits::{TreeRecorder, UnitTree, rbsp};
use ma_h264::{Context, Unit};
use ma_testkit::{TraceGap, TraceReport, annexb_units, compare_trace, trace_headers};

/// Titres `trace_headers` des unités comparées → groupe racine de nos arbres (ou de nos
/// morceaux d'arbre SEI).
pub const TITLES: &[(&str, &str)] = &[
    ("Sequence Parameter Set", "nal_unit"),
    ("Picture Parameter Set", "nal_unit"),
    ("Access Unit Delimiter", "nal_unit"),
    ("Slice Header", "nal_unit"),
    ("Supplemental Enhancement Information", "nal_unit"),
    ("Buffering Period", "buffering_period"),
    ("Picture Timing", "pic_timing"),
    ("Registered User Data", "user_data_registered_itu_t_t35"),
    ("User Data Unregistered", "user_data_unregistered"),
    ("Recovery Point", "recovery_point"),
];

/// Groupes de charge SEI où commence une sous-unité de `trace_headers`.
pub const PAYLOADS: [&str; 5] = [
    "buffering_period",
    "pic_timing",
    "user_data_registered_itu_t_t35",
    "user_data_unregistered",
    "recovery_point",
];

/// Écarts admis, chacun avec sa raison.
pub const GAPS: &[TraceGap<'static>] = &[
    TraceGap {
        unit: "Sequence Parameter Set",
        name: "gaps_in_frame_num_*",
        reason: "FFmpeg nomme le champ gaps_in_frame_num_allowed_flag ; la norme (§7.3.2.1.1) dit \
                 gaps_in_frame_num_value_allowed_flag, nom gardé chez nous",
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
    pub slices: usize,
    pub seis: usize,
}

/// Lit toutes les unités 1, 5 à 9 de `es` (flux Annex B) avec un même contexte.
pub fn read_stream(name: &str, es: &[u8]) -> Read {
    let mut ctx = Context::new();
    let mut out = Read {
        trees: Vec::new(),
        faults: Vec::new(),
        slices: 0,
        seis: 0,
    };
    for (n, (_, unit)) in annexb_units(es, true).into_iter().enumerate() {
        let ty = unit.first().map_or(0, |b| b & 0x1F);
        if !matches!(ty, 1 | 5..=9) {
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
            // D10 : les SEI qui dépendent du SPS sont lues avec celui de la tranche.
            Unit::Sps { id } => ctx.set_sei_sps(Some(id)),
            Unit::Slice(_) => out.slices += 1,
            Unit::Sei(_) => out.seis += 1,
            _ => {}
        }
        if ty == 6 {
            out.trees.extend(split_sei(&tree));
        } else {
            out.trees.push(tree);
        }
    }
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

/// Compare toutes les unités 1, 5 à 9 de `es` (flux Annex B de `path`) à `trace_headers`, sans
/// faute admise ; rend les indices des écarts admis inutilisés.
pub fn check_stream(name: &str, path: &Path, es: &[u8]) -> Vec<usize> {
    let Read {
        trees,
        faults,
        slices,
        seis,
    } = read_stream(name, es);
    assert!(faults.is_empty(), "{name} : {faults:?}");
    let report = compare(path, &trees, GAPS);
    assert!(
        report.mismatches.is_empty(),
        "{name} ({slices} tranches, {seis} SEI) : {} écarts, dont {:#?}",
        report.mismatches.len(),
        &report.mismatches[..report.mismatches.len().min(20)]
    );
    report.unused_gaps
}
