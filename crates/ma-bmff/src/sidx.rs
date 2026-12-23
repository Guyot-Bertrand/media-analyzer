//! Index de segment (`sidx`, ISO/IEC 14496-12 §8.16.3).

use crate::cursor::Cur;

/// Boîte `sidx` : références de sous-segments (au plus celles présentes dans ses octets lus).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sidx {
    /// Offset de la boîte.
    pub offset: u64,
    /// Fin de la boîte, ancre des références (`first_offset` compte à partir d'elle) ; vaut
    /// `offset` hors du lecteur de fragments (décodage de champs, taille inconnue).
    pub end: u64,
    pub reference_id: u32,
    pub timescale: u32,
    /// `earliest_presentation_time`, en `timescale`.
    pub earliest_pt: u64,
    /// `first_offset` : du 1er octet après la boîte au 1er octet référencé.
    pub first_offset: u64,
    pub refs: Vec<SidxRef>,
}

/// Référence d'un `sidx`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SidxRef {
    /// `reference_type` : vers un autre `sidx` (vrai) ou vers des données (faux).
    pub is_sidx: bool,
    /// `referenced_size` (31 bits).
    pub size: u32,
    /// `subsegment_duration`, en `timescale`.
    pub duration: u32,
    pub starts_with_sap: bool,
    pub sap_type: u8,
    pub sap_delta: u32,
}

/// `sidx` de charge `b` (version, drapeaux compris) à l'offset `offset` ; `None` si ses champs
/// fixes manquent. Les références sont celles présentes, au plus `reference_count`.
pub(crate) fn parse_sidx(b: &[u8], offset: u64) -> Option<Sidx> {
    let mut c = Cur::new(b);
    let (version, _) = c.full()?;
    let reference_id = c.u32()?;
    let timescale = c.u32()?;
    let (earliest_pt, first_offset) = if version == 0 {
        (u64::from(c.u32()?), u64::from(c.u32()?))
    } else {
        (c.u64()?, c.u64()?)
    };
    c.skip(2)?;
    let count = c.u16()?;
    let mut refs = Vec::with_capacity(usize::from(count).min(c.remaining() / 12));
    for _ in 0..count {
        let (Some(a), Some(duration), Some(s)) = (c.u32(), c.u32(), c.u32()) else {
            break;
        };
        refs.push(SidxRef {
            is_sidx: a >> 31 == 1,
            size: a & 0x7FFF_FFFF,
            duration,
            starts_with_sap: s >> 31 == 1,
            sap_type: ((s >> 28) & 0x7) as u8,
            sap_delta: s & 0x0FFF_FFFF,
        });
    }
    Some(Sidx {
        offset,
        end: offset,
        reference_id,
        timescale,
        earliest_pt,
        first_offset,
        refs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v0_fields_and_cut_references() {
        let mut b = vec![
            0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 90, 0, 0, 0, 5, 0, 0, 0, 7, 0, 0, 0, 2,
        ];
        b.extend([0x80, 0, 0, 3, 0, 0, 0, 4, 0xA0, 0, 0, 9]);
        b.extend([0, 0, 0]);
        let s = parse_sidx(&b, 3).unwrap();
        assert_eq!((s.reference_id, s.timescale, s.earliest_pt), (1, 90, 5));
        assert_eq!(s.first_offset, 7);
        assert_eq!(s.refs.len(), 1);
        let r = s.refs[0];
        assert!(r.is_sidx && r.starts_with_sap);
        assert_eq!((r.size, r.duration, r.sap_type, r.sap_delta), (3, 4, 2, 9));
        assert!(parse_sidx(&b[..10], 0).is_none());
    }
}
