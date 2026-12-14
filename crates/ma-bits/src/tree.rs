//! Arbre d'une unité lue en mode détaillé, avec la correspondance entre bits de l'unité
//! désemballée et bits du flux.

use crate::rbsp::{self, Rbsp};
use crate::syntax::{Fault, Faults, Rule, SyntaxNode, TreeRecorder};

/// Fin de la lecture d'une unité.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    Complete,
    /// Borne d'octets atteinte (`partial`).
    Cut,
    Truncated,
    Unreadable,
}

/// Arbre d'une unité, prêt pour l'affichage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitTree {
    pub nodes: Vec<SyntaxNode>,
    pub faults: Vec<Fault>,
    pub end: End,
    /// Octets de l'unité dans le flux, octets d'émulation compris.
    pub stream_len: u32,
    /// Arbre borné ([`crate::MAX_UNIT_NODES`]) : des feuilles opaques [`crate::CAPPED_LEAF`]
    /// couvrent la suite de l'unité sans la détailler, une par groupe noté qu'elle traverse
    /// (la dernière de l'arbre en est une).
    pub capped: bool,
    /// Règles posées sur un groupe avant son premier champ (indice du groupe dans `nodes`,
    /// règle), toutes, dans l'ordre : la faute correspondante de `faults` (au bit du groupe) est
    /// celle du groupe, pas de son premier champ.
    pub group_rules: Vec<(u32, &'static Rule)>,
    /// Positions des octets d'émulation dans le flux ; vide pour MPEG-2.
    removed: Vec<u32>,
}

impl UnitTree {
    /// `map` : `None` pour une unité sans octets d'émulation (MPEG-2).
    #[must_use]
    pub fn from_parts(
        rec: TreeRecorder,
        faults: &Faults,
        end: End,
        map: Option<&Rbsp>,
        stream_len: usize,
    ) -> UnitTree {
        UnitTree {
            capped: rec.is_capped(),
            group_rules: rec.group_rules,
            nodes: rec.nodes,
            faults: faults.as_slice().to_vec(),
            end,
            stream_len: u32::try_from(stream_len).unwrap_or(u32::MAX),
            removed: map.map(|m| m.removed().to_vec()).unwrap_or_default(),
        }
    }

    /// Positions des octets d'émulation (`0x03` de `00 00 03`) retirés à la lecture, croissantes :
    /// en octets depuis le 1er octet de l'unité dans le flux (après le code de début, en-tête de
    /// NAL compris), octets d'émulation comptés. Vide pour MPEG-2, qui n'en a pas.
    #[must_use]
    pub fn emulation(&self) -> &[u32] {
        &self.removed
    }

    /// Bit de l'unité désemballée → bit dans le flux.
    #[must_use]
    pub fn stream_bit(&self, unit_bit: u64) -> u64 {
        rbsp::nal_bit(&self.removed, unit_bit)
    }

    /// Bit du flux → bit de l'unité désemballée ; un bit d'un octet d'émulation rend le
    /// 1er bit de l'octet suivant.
    #[must_use]
    pub fn unit_bit(&self, stream_bit: u64) -> u64 {
        rbsp::rbsp_bit(&self.removed, stream_bit)
    }

    /// Première feuille qui commence dans l'octet `stream_byte` du flux (SYN.VIEW.03).
    #[must_use]
    pub fn first_field_in_byte(&self, stream_byte: u64) -> Option<usize> {
        self.nodes
            .iter()
            .position(|n| n.value.is_some() && self.stream_bit(n.bit_offset) / 8 == stream_byte)
    }

    /// Somme des longueurs des feuilles.
    #[must_use]
    pub fn leaf_bits(&self) -> u64 {
        self.nodes
            .iter()
            .filter(|n| n.value.is_some())
            .map(|n| n.bit_len)
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Syntax, rbsp};

    #[test]
    fn unit_tree_maps_bits_across_emulation_bytes() {
        let stream = [0x67, 0, 0, 3, 1, 0xAA];
        let r = rbsp(&stream);
        let mut t = TreeRecorder::default();
        let mut s = Syntax::new(&r.data, &mut t);
        s.group("nal", |s| {
            s.u("h", 8)?;
            s.u("z", 16)?;
            s.u("one", 8)?;
            s.u("aa", 8)
        })
        .unwrap();
        let faults = s.faults.clone();
        let tree = UnitTree::from_parts(t, &faults, End::Complete, Some(&r), stream.len());
        assert_eq!(tree.stream_len, 6);
        assert_eq!(tree.emulation(), [3]);
        assert_eq!(stream[3], 3);
        assert_eq!(tree.end, End::Complete);
        assert_eq!(tree.faults, []);
        assert_eq!(tree.stream_bit(24), 32);
        assert_eq!(tree.stream_bit(8), 8);
        assert_eq!(tree.unit_bit(32), 24);
        assert_eq!(tree.unit_bit(24), 24);
        let i = tree.first_field_in_byte(4).unwrap();
        assert_eq!((tree.nodes[i].name, tree.nodes[i].bit_offset), ("one", 24));
        assert_eq!(
            tree.first_field_in_byte(1).map(|i| tree.nodes[i].name),
            Some("z")
        );
        // Octet d'émulation, et milieu d'un champ : aucune feuille n'y commence.
        assert_eq!(tree.first_field_in_byte(3), None);
        assert_eq!(tree.first_field_in_byte(2), None);
        assert_eq!(
            tree.first_field_in_byte(0).map(|i| tree.nodes[i].name),
            Some("h")
        );
        assert_eq!(tree.leaf_bits(), 40);
    }

    #[test]
    fn unit_tree_without_map_is_identity() {
        let mut t = TreeRecorder::default();
        let mut s = Syntax::new(&[0xB3, 0x00], &mut t);
        s.u("a", 8).unwrap();
        s.fault(&crate::rules::TRAILING, 1);
        let faults = s.faults.clone();
        let tree = UnitTree::from_parts(t, &faults, End::Cut, None, 2);
        assert_eq!((tree.stream_bit(13), tree.unit_bit(13)), (13, 13));
        assert_eq!(tree.emulation(), &[] as &[u32]);
        assert_eq!(tree.faults, faults.as_slice());
        assert_eq!(tree.end, End::Cut);
        assert_eq!(tree.first_field_in_byte(0), Some(0));
        assert_eq!(tree.first_field_in_byte(1), None);
    }
}
