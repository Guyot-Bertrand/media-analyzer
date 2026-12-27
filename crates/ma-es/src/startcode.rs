//! Codes de début (`00 00 01`) : suivi des zéros en flux et recherche dans une AU complète.

use ma_core::Codec;

/// Nombre de zéros consécutifs en fin de flux après avoir vu `bytes`, sachant qu'il y en avait
/// `zeros` avant.
pub(crate) fn zeros_after(zeros: u64, bytes: &[u8]) -> u64 {
    match bytes.iter().rposition(|&b| b != 0) {
        None => zeros.saturating_add(bytes.len() as u64),
        Some(last) => (bytes.len() - 1 - last) as u64,
    }
}

/// Zéros de fin retirés d'une unité suivie de `zeros` octets nuls (ceux du code de début suivant
/// compris) : en H.264 et HEVC (`four_byte_codes`), tous ; en MPEG-2, les deux du `00 00 01`
/// suivant (`at_code`), aucun en fin de flux (F1, comme `cbs_mpeg2` de `FFmpeg`).
pub(crate) fn trailing_dropped(four_byte_codes: bool, zeros: u64, at_code: bool) -> u64 {
    if four_byte_codes {
        zeros
    } else if at_code {
        zeros.min(2)
    } else {
        0
    }
}

/// Unités d'un bloc complet : (offset du 1er octet après `00 00 01`, octets de l'unité), avec la
/// règle des zéros de fin du découpeur ([`trailing_dropped`]) ; une unité faite seulement de
/// zéros est ignorée, comme dans le découpeur.
pub(crate) fn units(codec: Codec, data: &[u8]) -> impl Iterator<Item = (usize, &[u8])> + '_ {
    let four = codec != Codec::Mpeg2;
    let mut starts = nal_starts(data).peekable();
    std::iter::from_fn(move || {
        loop {
            let s = starts.next()?;
            // Jusqu'au `01` du code suivant : ses deux zéros comptent dans la fin de l'unité.
            let (raw, at_code) = match starts.peek() {
                Some(&next) => (&data[s..next - 1], true),
                None => (&data[s..], false),
            };
            let zeros = zeros_after(0, raw);
            if raw.len() as u64 <= zeros {
                continue;
            }
            let drop = trailing_dropped(four, zeros, at_code);
            let len = raw.len() - usize::try_from(drop).unwrap_or(raw.len());
            return Some((s, &raw[..len]));
        }
    })
}

/// Position du début de chaque NAL d'une AU complète (premier octet après `00 00 01`).
fn nal_starts(data: &[u8]) -> impl Iterator<Item = usize> + '_ {
    memchr::memmem::find_iter(data, &[0, 0, 1])
        .map(|i| i + 3)
        .filter(|&s| s < data.len())
}

/// Type d'une unité d'après son 1er octet : type de NAL (H.264, HEVC), octet de code de début
/// (MPEG-2).
pub(crate) fn unit_type(codec: Codec, first: u8) -> u8 {
    match codec {
        Codec::H264 => first & 0x1F,
        Codec::Hevc => (first >> 1) & 0x3F,
        Codec::Mpeg2 => first,
    }
}

/// Voir [`crate::is_slice`].
pub(crate) fn is_slice(codec: Codec, unit_type: u8) -> bool {
    match codec {
        Codec::H264 => matches!(unit_type, 1 | 5),
        // Segments de tranche ; les types VCL réservés (10 à 15, 22 à 31) sont ignorés par le
        // décodeur (§7.4.2.2).
        Codec::Hevc => matches!(unit_type, 0..=9 | 16..=21),
        Codec::Mpeg2 => (0x01..=0xAF).contains(&unit_type),
    }
}

/// Voir [`crate::first_slice_payload_offset`].
pub(crate) fn first_slice_payload_offset(codec: Codec, au: &[u8]) -> Option<usize> {
    let header = if codec == Codec::Hevc { 2 } else { 1 };
    nal_starts(au)
        .find(|&s| is_slice(codec, unit_type(codec, au[s])))
        .map(|s| s + header)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// La recherche vectorisée rend ce que rend la définition, octet par octet : codes collés, à la
    /// fin du bloc, zéros en tête, à cheval sur les blocs de la recherche.
    #[test]
    fn starts_follow_the_definition() {
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        for n in 0..4_000usize {
            let data: Vec<u8> = (0..n % 150)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    [0, 0, 0, 1, 0, 1, 2, 0xFF][usize::try_from(seed % 8).unwrap()]
                })
                .collect();
            let want: Vec<usize> = (3..data.len())
                .filter(|&s| data[s - 3..s] == [0, 0, 1])
                .collect();
            assert_eq!(nal_starts(&data).collect::<Vec<_>>(), want, "{data:?}");
        }
    }

    #[test]
    fn zero_run_tracking() {
        assert_eq!(zeros_after(0, &[]), 0);
        assert_eq!(zeros_after(2, &[0, 0]), 4);
        assert_eq!(zeros_after(5, &[1, 0]), 1);
        assert_eq!(zeros_after(5, &[0, 7]), 0);
        assert_eq!(zeros_after(u64::MAX, &[0]), u64::MAX);
    }
}
