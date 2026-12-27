//! Extraction de la RBSP : retrait des octets d'échappement `0x03`.

/// Charge utile d'une NAL sans octets d'échappement, avec de quoi retrouver
/// les offsets d'origine.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Rbsp {
    pub data: Vec<u8>,
    /// Positions (en octets, dans la NAL) des `0x03` retirés, croissantes.
    removed: Vec<u32>,
}

/// Retire les octets d'emulation prevention (`00 00 03` → `00 00`).
#[must_use]
pub fn rbsp(nal: &[u8]) -> Rbsp {
    let mut out = Rbsp {
        data: Vec::with_capacity(nal.len()),
        removed: Vec::new(),
    };
    rbsp_into(nal, &mut out);
    out
}

/// Comme [`rbsp`], dans `out` dont les tampons sont réutilisés.
pub fn rbsp_into(nal: &[u8], out: &mut Rbsp) {
    out.data.clear();
    out.removed.clear();
    out.data.reserve(nal.len());
    let mut from = 0;
    // Recherche sans recouvrement : après un retrait, le compte des zéros repart, comme ici.
    for i in memchr::memmem::find_iter(nal, &[0, 0, 3]) {
        out.data.extend_from_slice(&nal[from..i + 2]);
        out.removed.push(u32::try_from(i + 2).unwrap_or(u32::MAX));
        from = i + 3;
    }
    out.data.extend_from_slice(&nal[from..]);
}

/// Bit de la NAL qui porte le bit `rbsp_bit` de la RBSP, d'après les positions retirées.
///
/// `removed[k] − k` est l'indice RBSP du premier octet après le k-ième retrait ; strictement
/// croissant, il se cherche par dichotomie : `n` retraits tels que `removed[k] − k ≤ octet`.
pub(crate) fn nal_bit(removed: &[u32], rbsp_bit: u64) -> u64 {
    let byte = rbsp_bit / 8;
    let (mut lo, mut hi) = (0usize, removed.len());
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        if u64::from(removed[mid]).saturating_sub(mid as u64) <= byte {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    rbsp_bit + lo as u64 * 8
}

/// Inverse de [`nal_bit`] ; un bit d'un octet retiré rend le 1er bit de l'octet RBSP suivant.
pub(crate) fn rbsp_bit(removed: &[u32], nal_bit: u64) -> u64 {
    let byte = nal_bit / 8;
    let before = removed.partition_point(|&p| u64::from(p) < byte);
    let shift = before as u64 * 8;
    if removed.get(before).is_some_and(|&p| u64::from(p) == byte) {
        byte * 8 - shift
    } else {
        nal_bit - shift
    }
}

impl Rbsp {
    /// Offset en bits dans la NAL correspondant à `rbsp_bit` dans la RBSP
    /// (pour la vue hexadécimale) ; par dichotomie.
    #[must_use]
    pub fn nal_bit(&self, rbsp_bit: u64) -> u64 {
        nal_bit(&self.removed, rbsp_bit)
    }

    /// Inverse ; un bit d'un octet d'émulation rend le 1er bit de l'octet RBSP suivant.
    #[must_use]
    pub fn rbsp_bit(&self, nal_bit: u64) -> u64 {
        rbsp_bit(&self.removed, nal_bit)
    }

    /// Positions des octets retirés.
    pub(crate) fn removed(&self) -> &[u32] {
        &self.removed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// Version linéaire d'origine (M2a), gardée comme référence.
    fn nal_bit_linear(removed: &[u32], rbsp_bit: u64) -> u64 {
        let byte = rbsp_bit / 8;
        let mut before = 0u64;
        for (k, &p) in removed.iter().enumerate() {
            if u64::from(p) - k as u64 <= byte {
                before += 1;
            } else {
                break;
            }
        }
        rbsp_bit + before * 8
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]
        #[test]
        fn nal_bit_matches_linear_scan(
            nal in proptest::collection::vec(
                prop_oneof![4 => Just(0u8), 2 => Just(3u8), 1 => Just(1u8), 1 => any::<u8>()],
                0..=4096,
            ),
        ) {
            let r = rbsp(&nal);
            for byte in 0..=r.data.len() as u64 {
                let expected = nal_bit_linear(&r.removed, byte * 8);
                for b in byte * 8..byte * 8 + 8 {
                    let n = r.nal_bit(b);
                    prop_assert_eq!(n, expected + b % 8);
                    prop_assert_eq!(r.rbsp_bit(n), b);
                }
            }
        }
    }

    /// Version octet par octet d'origine, gardée comme référence.
    fn rbsp_bytewise(nal: &[u8]) -> Rbsp {
        let (mut out, mut zeros) = (Rbsp::default(), 0u32);
        for (i, &b) in nal.iter().enumerate() {
            if zeros >= 2 && b == 3 {
                out.removed.push(u32::try_from(i).unwrap());
                zeros = 0;
                continue;
            }
            zeros = if b == 0 { zeros + 1 } else { 0 };
            out.data.push(b);
        }
        out
    }

    proptest! {
        #[test]
        fn rbsp_matches_the_bytewise_scan(
            nal in proptest::collection::vec(
                prop_oneof![5 => Just(0u8), 3 => Just(3u8), 1 => any::<u8>()],
                0..=200,
            ),
        ) {
            prop_assert_eq!(rbsp(&nal), rbsp_bytewise(&nal));
        }
    }

    #[test]
    fn rbsp_into_equals_rbsp_and_reuses_buffers() {
        let long = [0, 0, 3, 1, 0, 0, 3, 0, 0, 3, 2, 7, 8, 9];
        let short = [0, 0, 3, 5];
        let mut out = rbsp(&[9, 9]);
        rbsp_into(&long, &mut out);
        assert_eq!(out, rbsp(&long));
        let cap = out.data.capacity();
        rbsp_into(&short, &mut out);
        assert_eq!(out, rbsp(&short));
        assert!(out.data.capacity() >= cap);
    }

    #[test]
    fn rbsp_bit_of_an_emulation_byte_is_the_next_rbsp_byte() {
        // Octet d'émulation à l'indice 2 de la NAL.
        let r = rbsp(&[0, 0, 3, 1, 0xAA]);
        assert_eq!(r.rbsp_bit(15), 15);
        assert_eq!(r.rbsp_bit(16), 16);
        assert_eq!(r.rbsp_bit(16 + 5), 16);
        assert_eq!(r.rbsp_bit(24 + 3), 16 + 3);
        assert_eq!(r.rbsp_bit(32), 24);
    }

    #[test]
    fn rbsp_removes_emulation_prevention_and_maps_offsets() {
        let r = rbsp(&[0, 0, 3, 1, 0xAA]);
        assert_eq!(r.data, [0, 0, 1, 0xAA]);
        assert_eq!(r.nal_bit(24), 32);
        assert_eq!(r.nal_bit(0), 0);
        assert_eq!(r.nal_bit(15), 15);
        assert_eq!(r.nal_bit(16), 24);
    }

    #[test]
    fn consecutive_escapes_and_trailing() {
        let r = rbsp(&[0, 0, 3, 0, 0, 3, 3, 0, 0, 3]);
        assert_eq!(r.data, [0, 0, 0, 0, 3, 0, 0]);
        assert_eq!(r.nal_bit(8 * 2), 8 * 3);
        assert_eq!(r.nal_bit(8 * 4), 8 * 6);
        assert_eq!(r.nal_bit(8 * 7), 8 * 10); // fin de données
        assert_eq!(rbsp(&[]).data.len(), 0);
    }
}
