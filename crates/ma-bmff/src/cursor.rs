//! Lecture gros-boutiste bornée d'une charge de boîte déjà lue, et lecture bornée de cette charge.

use ma_core::{Param, Severity};

use crate::finding::{Finding, SubFamily};
use crate::header::FourCc;
use crate::messages::MP4_BOX_READ_LIMIT;
use crate::source::{ByteSource, ReadError};
use crate::tree::{BoxState, BoxTree};

/// Curseur sur des octets : chaque lecture rend `None` au-delà de la fin, sans avancer.
#[derive(Debug, Clone)]
pub(crate) struct Cur<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Cur<'a> {
    pub(crate) fn new(b: &'a [u8]) -> Cur<'a> {
        Cur { b, at: 0 }
    }

    pub(crate) fn remaining(&self) -> usize {
        self.b.len() - self.at
    }

    pub(crate) fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let s = self.b.get(self.at..end)?;
        self.at = end;
        Some(s)
    }

    pub(crate) fn skip(&mut self, n: usize) -> Option<()> {
        self.take(n).map(|_| ())
    }

    pub(crate) fn rest(&mut self) -> &'a [u8] {
        let s = &self.b[self.at..];
        self.at = self.b.len();
        s
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    pub(crate) fn u8(&mut self) -> Option<u8> {
        self.array::<1>().map(|b| b[0])
    }

    pub(crate) fn u16(&mut self) -> Option<u16> {
        self.array().map(u16::from_be_bytes)
    }

    pub(crate) fn u24(&mut self) -> Option<u32> {
        self.array::<3>()
            .map(|b| u32::from_be_bytes([0, b[0], b[1], b[2]]))
    }

    pub(crate) fn u32(&mut self) -> Option<u32> {
        self.array().map(u32::from_be_bytes)
    }

    pub(crate) fn i32(&mut self) -> Option<i32> {
        self.array().map(i32::from_be_bytes)
    }

    pub(crate) fn u64(&mut self) -> Option<u64> {
        self.array().map(u64::from_be_bytes)
    }

    pub(crate) fn i64(&mut self) -> Option<i64> {
        self.array().map(i64::from_be_bytes)
    }

    pub(crate) fn fourcc(&mut self) -> Option<FourCc> {
        self.array()
    }

    /// Version et drapeaux d'une boîte complète.
    pub(crate) fn full(&mut self) -> Option<(u8, u32)> {
        let v = self.u32()?;
        Some(((v >> 24) as u8, v & 0x00FF_FFFF))
    }
}

/// Plage présente de la charge du nœud `node` : bornée par la source et la fin lisible d'une
/// boîte qui déborde ; vide pour une boîte invalide.
fn present(src: &dyn ByteSource, tree: &BoxTree, node: u32) -> std::ops::Range<u64> {
    let n = &tree.nodes[node as usize];
    let range = n.header.payload();
    let mut end = range.end.min(src.len());
    match n.state {
        BoxState::Invalid { .. } => return range.start..range.start,
        BoxState::Overflow { parent_end } => end = end.min(parent_end),
        _ => {}
    }
    range.start..end.max(range.start)
}

/// Lit `start..end` de la source.
fn read_range(src: &dyn ByteSource, start: u64, end: u64) -> Result<Vec<u8>, ReadError> {
    if end <= start {
        return Ok(Vec::new());
    }
    let len = usize::try_from(end - start).map_err(|_| ReadError::Eof)?;
    let mut buf = vec![0u8; len];
    src.read_at(start, &mut buf)?;
    Ok(buf)
}

/// Partie présente de la charge du nœud `node` : bornée par la source, la fin lisible d'une
/// boîte qui déborde et `cap` ; vide pour une boîte invalide. Une coupe par `cap` est un constat
/// `mp4-box-read-limit` (piste `track`) ajouté à `findings`.
pub(crate) fn read_payload(
    src: &dyn ByteSource,
    tree: &BoxTree,
    node: u32,
    cap: u64,
    track: Option<u32>,
    findings: &mut Vec<Finding>,
) -> Result<Vec<u8>, ReadError> {
    let n = &tree.nodes[node as usize];
    let range = present(src, tree, node);
    let mut end = range.end;
    let capped = range.start.saturating_add(cap);
    if end > capped {
        let mut f = Finding::new(
            &MP4_BOX_READ_LIMIT,
            Severity::Warning,
            SubFamily::Structure,
            n.header.offset,
            tree.path_of(node),
        )
        .param("size", Param::UInt(end - range.start))
        .param("limit", Param::UInt(cap));
        f.track = track;
        findings.push(f);
        end = capped;
    }
    read_range(src, range.start, end)
}

/// Début de la charge du nœud `node` (au plus `n` octets présents) : lecture brute, sans
/// constat ni chemin.
pub(crate) fn read_head(
    src: &dyn ByteSource,
    tree: &BoxTree,
    node: u32,
    n: u64,
) -> Result<Vec<u8>, ReadError> {
    let range = present(src, tree, node);
    read_range(
        src,
        range.start,
        range.end.min(range.start.saturating_add(n)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_stop_at_end_without_moving() {
        let mut c = Cur::new(&[0, 1, 2, 3, 4]);
        assert_eq!(c.u16(), Some(1));
        assert_eq!(c.u32(), None);
        assert_eq!(c.u24(), Some(0x0002_0304));
        assert_eq!(c.u8(), None);
        assert_eq!(c.remaining(), 0);
        assert_eq!(Cur::new(&[1, 0, 0, 2]).full(), Some((1, 2)));
    }
}
