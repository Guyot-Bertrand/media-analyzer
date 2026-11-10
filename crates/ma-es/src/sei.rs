//! Messages SEI (H.264 §7.3.2.3.1, HEVC §7.3.5) et sous-titres CEA-708 (ATSC A/72, SCTE 128).

/// `user_data_registered_itu_t_t35` des sous-titres : pays 0xB5 (États-Unis), fournisseur
/// 0x0031 (ATSC), `user_identifier` « GA94 », `user_data_type_code` 0x03 (`cc_data`).
const CEA708_T35: [u8; 8] = [0xB5, 0x00, 0x31, b'G', b'A', b'9', b'4', 0x03];

/// `cc_data()` (A/53 §6.2.3.1) annonçant au moins une paire : `process_cc_data_flag` à 1 et
/// `cc_count` non nul, comme `ff_parse_a53_cc` (`FFmpeg`).
fn has_cc_data(cc: &[u8]) -> bool {
    cc.first().is_some_and(|&b| b & 0x40 != 0 && b & 0x1F != 0)
}

/// Charge `user_data_registered_itu_t_t35` (SEI de type 4) portant des sous-titres CEA-608/708.
pub(crate) fn is_cea708_t35(payload: &[u8]) -> bool {
    payload
        .strip_prefix(&CEA708_T35[..])
        .is_some_and(has_cc_data)
}

/// `user_data` MPEG-2 (après le code `B2`) portant des sous-titres : « GA94 » 0x03, puis
/// `cc_data`.
pub(crate) fn is_ga94_user_data(data: &[u8]) -> bool {
    data.strip_prefix(&CEA708_T35[3..]).is_some_and(has_cc_data)
}

/// Valeur codée par octets `0xFF` cumulés (`payloadType`, `payloadSize`).
fn ff_coded(data: &[u8], i: &mut usize) -> Option<usize> {
    let mut v = 0usize;
    loop {
        let b = *data.get(*i)?;
        *i += 1;
        v = v.checked_add(usize::from(b))?;
        if b != 0xFF {
            return Some(v);
        }
    }
}

/// Messages `(payloadType, charge)` d'un RBSP SEI, dans l'ordre ; le parcours s'arrête au
/// premier message tronqué et avant `rbsp_trailing_bits`.
pub(crate) fn messages(data: &[u8]) -> impl Iterator<Item = (usize, &[u8])> {
    let mut i = 0usize;
    std::iter::from_fn(move || {
        // Fin des messages : il ne reste que `rbsp_trailing_bits` (0x80).
        if data.len() <= i + 1 {
            return None;
        }
        let kind = ff_coded(data, &mut i)?;
        let size = ff_coded(data, &mut i)?;
        let payload = data.get(i..i.checked_add(size)?)?;
        i += size;
        Some((kind, payload))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_stop_at_truncation() {
        let v: Vec<_> = messages(&[4, 2, 1, 2, 5, 9, 1]).collect();
        assert_eq!(v, vec![(4, &[1u8, 2][..])]);
        assert_eq!(messages(&[0xFF]).count(), 0);
        assert_eq!(messages(&[0xFF, 0xFF, 0xFF]).count(), 0);
        assert!(is_ga94_user_data(b"GA94\x03\x41"));
        assert!(!is_ga94_user_data(b"GA94\x03"));
        assert!(!is_cea708_t35(&CEA708_T35[..7]));
    }
}
