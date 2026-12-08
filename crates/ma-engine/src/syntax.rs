//! Syntaxe d'une image, données Séquence et Image, statistiques (sur `SyntaxAccess` de
//! `ma-open`) et alignement des autres pistes (`MediaFile::alignment`).
//!
//! - **Accès** : un `SyntaxAccess` par piste vidéo, gardé dans la session (au plus un par piste,
//!   lâché à la fermeture) : son parcours de POC et sa fréquence d'images servent d'un appel à
//!   l'autre. `MediaFile::syntax` en construit un neuf à chaque appel.
//! - **Entrée non validée** (D10) : `SyntaxError::NotCommitted` devient
//!   `NotReady { NotCommitted }`, jamais un arbre fait de jeux incomplets.
//! - **Requêtes lourdes** (`syntax_frame`, `frame_data`, `alignment`) : `Scheduler::query`, le
//!   jeton d'annulation de la tâche donné à `SyntaxAccess` (consulté avant la lecture, après la
//!   lecture des jeux en base et entre deux entrées du parcours de POC). L'alignement n'a pas de
//!   jeton : une tâche annulée pendant son calcul finit `Cancelled` sans rendre sa valeur.
//! - **Arbres** : un nœud de `ma-bits` devient un [`SyntaxNodeView`] ; sa règle violée devient
//!   un message `{ clause, value }`. La valeur est celle de la faute relevée au début du nœud
//!   pour cette règle, sinon d'une faute de cette règle ailleurs dans l'unité (feuille opaque
//!   d'un arbre borné), sinon la valeur du champ ; un groupe étiqueté sans faute propre (groupe
//!   traversé par un arrêt de lecture, dont la faute est celle de la règle qui a arrêté) porte 0.

use std::sync::Arc;

use ma_bits::{End, Fault, Rule, SyntaxNode, UnitTree, Value};
use ma_es::{ActiveParam, AuUnit};
use ma_open::{MediaFile, SyntaxAccess};

use crate::api::{
    ActiveParamView, AlignmentView, ApiError, AuUnitView, FrameDataView, MsgRef, NodeValue,
    ParamValue, SeqStatsView, SyntaxFrame, SyntaxNodeView, TreeEnd, UnitTreeView,
};
use crate::convert;
use crate::sched::CancelToken;
use crate::session::Session;

/// Octets rendus au plus par `Engine::syntax_bytes` : la taille d'une AU de l'index
/// (`ma_ts::MAX_AU_BYTES`, 32 Mio, borne des indexeurs TS et ES).
pub const MAX_SYNTAX_BYTES: usize = ma_ts::MAX_AU_BYTES;

/// Accès à la syntaxe de la piste `video`, gardé dans la session ; `media.syntax` est appelé
/// hors du verrou de la session.
///
/// # Errors
/// `UnknownVideo` (pas une piste vidéo), `Unsupported` (format sans arbres syntaxiques),
/// `SessionClosed`.
pub(crate) fn access(
    s: &Session,
    media: &dyn MediaFile,
    video: u32,
) -> Result<Arc<SyntaxAccess>, ApiError> {
    if let Some(a) = kept(s, video) {
        return Ok(a);
    }
    let Some(made) = media.syntax(video) else {
        return Err(if media.source(video).is_none() {
            ApiError::UnknownVideo { video }
        } else {
            ApiError::Unsupported
        });
    };
    let mut d = s.lock();
    if d.state == crate::api::SessionState::Closed {
        return Err(ApiError::SessionClosed { session: s.id });
    }
    // Un appel concurrent a pu en garder un : le premier gardé sert à tous.
    if let Some((_, a)) = d.syntax.iter().find(|(v, _)| *v == video) {
        return Ok(Arc::clone(a));
    }
    d.syntax.push((video, Arc::clone(&made)));
    Ok(made)
}

fn kept(s: &Session, video: u32) -> Option<Arc<SyntaxAccess>> {
    s.lock()
        .syntax
        .iter()
        .find(|(v, _)| *v == video)
        .map(|(_, a)| Arc::clone(a))
}

fn value(v: Value) -> NodeValue {
    match v {
        Value::U(value) => NodeValue::U { value },
        Value::S(value) => NodeValue::S { value },
        Value::Flag(value) => NodeValue::Flag { value },
        Value::Opaque => NodeValue::Opaque,
    }
}

/// Message de la règle `rule` violée par `node` (voir la documentation du module).
fn fault(rule: &'static Rule, node: &SyntaxNode, faults: &[Fault]) -> MsgRef {
    let same = |f: &&Fault| f.rule.def.id == rule.def.id;
    let v = faults
        .iter()
        .filter(same)
        .find(|f| f.bit == node.bit_offset)
        .or_else(|| faults.iter().find(same))
        .map(|f| f.value)
        .or_else(|| match node.value {
            Some(Value::U(v)) => i64::try_from(v).ok(),
            Some(Value::S(v)) => Some(v),
            Some(Value::Flag(b)) => Some(i64::from(b)),
            Some(Value::Opaque) | None => None,
        })
        .unwrap_or(0);
    MsgRef {
        id: rule.def.id.to_owned(),
        params: vec![
            (
                "clause".to_owned(),
                ParamValue::Text(rule.clause.to_owned()),
            ),
            ("value".to_owned(), ParamValue::Int(v)),
        ],
    }
}

fn node(n: &SyntaxNode, faults: &[Fault]) -> SyntaxNodeView {
    SyntaxNodeView {
        name: n.name.to_owned(),
        idx: n.idx.as_slice().to_vec(),
        bit_offset: n.bit_offset,
        bit_len: n.bit_len,
        value: n.value.map(value),
        interp: n.interp.map(convert::interp),
        fault: n.error.map(|r| fault(r, n, faults)),
        children: (n.children.start, n.children.end),
    }
}

fn tree_end(e: End) -> TreeEnd {
    match e {
        End::Complete => TreeEnd::Complete,
        End::Cut => TreeEnd::Cut,
        End::Truncated => TreeEnd::Truncated,
        End::Unreadable => TreeEnd::Unreadable,
    }
}

pub(crate) fn unit_tree(t: &UnitTree) -> UnitTreeView {
    UnitTreeView {
        nodes: t.nodes.iter().map(|n| node(n, &t.faults)).collect(),
        end: tree_end(t.end),
        stream_len: t.stream_len,
        capped: t.capped,
    }
}

fn active(a: &ActiveParam) -> ActiveParamView {
    ActiveParamView {
        kind: convert::param_kind(a.kind),
        id: a.id,
        decode_idx: a.decode_idx,
        offset: a.offset,
        trees: a.trees.iter().map(unit_tree).collect(),
    }
}

fn au_unit(u: &AuUnit) -> AuUnitView {
    AuUnitView {
        offset: u.offset,
        unit_type: u.unit_type,
        tree: unit_tree(&u.tree),
    }
}

/// Syntaxe de l'image `decode_idx` de la piste `video` ; les octets lus ne sont pas gardés.
pub(crate) fn frame(
    acc: &SyntaxAccess,
    video: u32,
    decode_idx: u32,
    cancel: &CancelToken,
) -> Result<SyntaxFrame, ApiError> {
    let f = acc
        .frame(decode_idx, &|| cancel.is_cancelled())
        .map_err(|e| convert::syntax_error(&e, video, decode_idx))?;
    Ok(SyntaxFrame {
        video,
        decode_idx,
        pres_idx: f.entry.pres_idx,
        damaged: f.damaged,
        interpretable: f.syntax.interpretable,
        active: f.syntax.active.iter().map(active).collect(),
        units: f.syntax.units.iter().map(au_unit).collect(),
        omitted: f.syntax.omitted,
        au_len: u32::try_from(f.au.len()).unwrap_or(u32::MAX),
    })
}

/// Données de l'image `decode_idx` de la piste `video` et de sa séquence.
pub(crate) fn data(
    acc: &SyntaxAccess,
    video: u32,
    decode_idx: u32,
    cancel: &CancelToken,
) -> Result<FrameDataView, ApiError> {
    let d = acc
        .data(decode_idx, &|| cancel.is_cancelled())
        .map_err(|e| convert::syntax_error(&e, video, decode_idx))?;
    Ok(FrameDataView {
        entry: convert::frame_entry(d.entry),
        size: d.size,
        poc: d.poc,
        pic: convert::pic_info(&d.pic),
        seq: d.seq.as_ref().map(convert::seq_info),
        grids: d.grids.iter().map(convert::slice_grid).collect(),
        tiles: d.tiles.as_ref().map(convert::tile_grid),
    })
}

/// Statistiques de la piste `video`, en temps constant (sauf la recherche de la fréquence
/// d'images, au plus 16 entrées validées, jusqu'à ce qu'elle soit fixée).
pub(crate) fn stats(acc: &SyntaxAccess, video: u32) -> Result<SeqStatsView, ApiError> {
    acc.stats()
        .map(convert::seq_stats)
        .map_err(|e| convert::syntax_error(&e, video, 0))
}

/// Unités des autres pistes rattachées à l'image `pres_idx` de la piste `video`.
pub(crate) fn alignment(
    media: &dyn MediaFile,
    video: u32,
    pres_idx: u32,
    cancel: &CancelToken,
) -> Result<AlignmentView, ApiError> {
    let a = media
        .alignment(video, pres_idx)
        .map_err(|e| convert::align_error(&e, video))?;
    if cancel.is_cancelled() {
        return Err(ApiError::Cancelled);
    }
    Ok(convert::alignment(&a, video))
}

#[cfg(test)]
mod tests {
    use super::*;

    static RULE: Rule = Rule {
        def: ma_core::MsgDef {
            id: "syn-test-rule",
            params: &["clause", "value"],
        },
        clause: "H.264 §0",
        severity: ma_core::Severity::Error,
    };

    fn leaf(bit: u64, v: Option<Value>) -> SyntaxNode {
        SyntaxNode {
            name: "f",
            idx: ma_bits::Idx::new(&[2]),
            bit_offset: bit,
            bit_len: 2,
            value: v,
            interp: None,
            error: Some(&RULE),
            children: 1..1,
        }
    }

    fn param(m: &MsgRef, k: &str) -> ParamValue {
        m.params.iter().find(|(n, _)| n == k).unwrap().1.clone()
    }

    #[test]
    fn fault_value_comes_from_the_fault_at_the_node_then_the_rule_then_the_field() {
        let at = |bit, value| Fault {
            rule: &RULE,
            bit,
            value,
        };
        let n = leaf(8, Some(Value::U(3)));
        let m = fault(&RULE, &n, &[at(0, 1), at(8, 5)]);
        assert_eq!(m.id, "syn-test-rule");
        assert_eq!(param(&m, "clause"), ParamValue::Text("H.264 §0".into()));
        assert_eq!(param(&m, "value"), ParamValue::Int(5));
        assert_eq!(
            param(&fault(&RULE, &n, &[at(0, 1)]), "value"),
            ParamValue::Int(1)
        );
        assert_eq!(param(&fault(&RULE, &n, &[]), "value"), ParamValue::Int(3));
        let flag = leaf(8, Some(Value::Flag(true)));
        assert_eq!(
            param(&fault(&RULE, &flag, &[]), "value"),
            ParamValue::Int(1)
        );
        let group = leaf(8, None);
        assert_eq!(
            param(&fault(&RULE, &group, &[]), "value"),
            ParamValue::Int(0)
        );
    }

    #[test]
    fn node_keeps_indices_children_and_values() {
        let v = node(&leaf(4, Some(Value::S(-2))), &[]);
        assert_eq!(v.idx, [2]);
        assert_eq!(v.children, (1, 1));
        assert_eq!(v.value, Some(NodeValue::S { value: -2 }));
        assert!(v.fault.is_some());
        assert_eq!(value(Value::Opaque), NodeValue::Opaque);
        assert_eq!(tree_end(End::Cut), TreeEnd::Cut);
        assert_eq!(tree_end(End::Unreadable), TreeEnd::Unreadable);
    }
}
