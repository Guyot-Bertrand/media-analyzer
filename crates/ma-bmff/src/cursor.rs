//! Lecture gros-boutiste bornée d'une charge de boîte déjà lue, et lecture bornée de cette charge.

use crate::header::FourCc;
use crate::source::{ByteSource, ReadError};
use crate::tree::{BoxNode, BoxState, Limits};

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

/// Partie présente de la charge de `node` : bornée par la source, la fin lisible d'une boîte qui
/// déborde et `limits.max_box_bytes` ; vide pour une boîte invalide.
pub(crate) fn payload(
    src: &dyn ByteSource,
    node: &BoxNode,
    limits: &Limits,
) -> Result<Vec<u8>, ReadError> {
    let range = node.header.payload();
    let mut end = range.end.min(src.len());
    match node.state {
        BoxState::Invalid { .. } => return Ok(Vec::new()),
        BoxState::Overflow { parent_end } => end = end.min(parent_end),
        _ => {}
    }
    end = end.min(range.start.saturating_add(limits.max_box_bytes));
    if end <= range.start {
        return Ok(Vec::new());
    }
    let len = usize::try_from(end - range.start).map_err(|_| ReadError::Eof)?;
    let mut buf = vec![0u8; len];
    src.read_at(range.start, &mut buf)?;
    Ok(buf)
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
