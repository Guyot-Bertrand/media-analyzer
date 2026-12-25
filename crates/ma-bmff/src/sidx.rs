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

/// Boîte `sidx` entière en tête de `b`, placée à l'offset `offset` du fichier : en-tête lu
/// (taille compacte ou `largesize`), puis `parse_sidx` sur sa charge ; `end` est la fin de la
/// boîte, ancre des références. `None` si `b` ne commence pas par une boîte `sidx`, si la taille
/// annoncée est nulle (« jusqu'à la fin »), plus petite que l'en-tête ou plus grande que `b`, si
/// la fin dépasse les offsets 64 bits, si ses champs fixes manquent ou si ses
/// `reference_count` références ne tiennent pas dans la boîte (aucune n'est alors rendue,
/// contrairement à `parse_sidx` qui garde celles présentes). Aucune taille annoncée
/// n'est allouée : la charge est une tranche de `b`.
#[must_use]
pub fn read_sidx(b: &[u8], offset: u64) -> Option<Sidx> {
    let head = b.get(..8)?;
    if head[4..8] != *b"sidx" {
        return None;
    }
    let size32 = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
    let (size, header_len) = match size32 {
        0 => return None,
        1 => {
            let l = b.get(8..16)?;
            let size = u64::from_be_bytes([l[0], l[1], l[2], l[3], l[4], l[5], l[6], l[7]]);
            (size, 16u64)
        }
        n => (u64::from(n), 8u64),
    };
    if size < header_len || size > u64::try_from(b.len()).ok()? {
        return None;
    }
    let end = offset.checked_add(size)?;
    let payload = b.get(usize::try_from(header_len).ok()?..usize::try_from(size).ok()?)?;
    let s = parse_sidx(payload, offset)?;
    // Champs fixes lus : version en tête, `reference_count` juste avant les références.
    let fixed = if payload[0] == 0 { 24 } else { 32 };
    let count = usize::from(u16::from_be_bytes([payload[fixed - 2], payload[fixed - 1]]));
    if payload.len() < fixed + 12 * count {
        return None;
    }
    Some(Sidx { end, ..s })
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

    /// Boîte entière : en-tête lu, fin de boîte ancre des références ; tout autre type, une
    /// taille hors des octets donnés ou des champs manquants rendent `None`.
    #[test]
    #[allow(clippy::cast_possible_truncation)] // tailles de test bornées
    fn read_sidx_reads_header_then_payload() {
        let mut payload = vec![
            0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 90, 0, 0, 0, 5, 0, 0, 0, 7, 0, 0, 0, 1,
        ];
        payload.extend([0, 0, 0, 40, 0, 0, 0, 4, 0x90, 0, 0, 0]);
        let mut b = (8 + payload.len() as u32).to_be_bytes().to_vec();
        b.extend(b"sidx");
        b.extend(&payload);
        let s = read_sidx(&b, 100).unwrap();
        assert_eq!((s.offset, s.end), (100, 100 + b.len() as u64));
        assert_eq!(s.refs.len(), 1);
        assert_eq!((s.refs[0].size, s.refs[0].duration), (40, 4));
        // `largesize`.
        let mut l = 1u32.to_be_bytes().to_vec();
        l.extend(b"sidx");
        l.extend((16 + payload.len() as u64).to_be_bytes());
        l.extend(&payload);
        assert_eq!(read_sidx(&l, 0).unwrap().end, l.len() as u64);
        // Autre type, boîte plus longue que les octets, taille plus petite que l'en-tête,
        // en-tête incomplet.
        let mut other = b.clone();
        other[4..8].copy_from_slice(b"moov");
        assert!(read_sidx(&other, 0).is_none());
        assert!(read_sidx(&b[..b.len() - 1], 0).is_none());
        let mut small = b.clone();
        small[..4].copy_from_slice(&4u32.to_be_bytes());
        assert!(read_sidx(&small, 0).is_none());
        assert!(read_sidx(&b[..6], 0).is_none());
        // `reference_count` qui ne tient pas dans la boîte.
        let mut over = b.clone();
        over[8 + 22..8 + 24].copy_from_slice(&2u16.to_be_bytes());
        assert!(read_sidx(&over, 0).is_none());
        // Fin de boîte hors des offsets 64 bits.
        assert!(read_sidx(&b, u64::MAX - 4).is_none());
    }
}
