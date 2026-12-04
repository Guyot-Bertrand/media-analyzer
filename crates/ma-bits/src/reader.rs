//! Lecteur de bits MSB d'abord, sans panique quelle que soit l'entrée.

use thiserror::Error;

/// Erreur de lecture de bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum BitError {
    /// Fin des données atteinte : `wanted` bits demandés à partir de `at_bit`.
    #[error("données tronquées au bit {at_bit} ({wanted} bits demandés)")]
    Truncated { at_bit: u64, wanted: u32 },
    /// Code Exp-Golomb de plus de 31 zéros de tête.
    #[error("code Exp-Golomb trop long au bit {at_bit}")]
    ExpGolombTooLong { at_bit: u64 },
    /// Lecture impossible au-delà : une valeur fautive commande la suite.
    #[error("lecture impossible au-delà du bit {at_bit}")]
    Unreadable { at_bit: u64 },
}

/// Lecteur de bits sur une tranche d'octets.
#[derive(Debug, Clone)]
pub struct BitReader<'a> {
    data: &'a [u8],
    pos: u64,
    /// Position du dernier bit à 1 (`rbsp_stop_one_bit`), calculée à la création.
    stop_bit: Option<u64>,
}

impl<'a> BitReader<'a> {
    #[must_use]
    pub fn new(data: &'a [u8]) -> Self {
        let stop_bit = data
            .iter()
            .rposition(|&b| b != 0)
            .map(|last| last as u64 * 8 + 7 - u64::from(data[last].trailing_zeros()));
        Self {
            data,
            pos: 0,
            stop_bit,
        }
    }

    /// Position courante, en bits depuis le début.
    #[must_use]
    pub fn bit_pos(&self) -> u64 {
        self.pos
    }

    /// Nombre de bits restants.
    #[must_use]
    pub fn bits_left(&self) -> u64 {
        (self.data.len() as u64 * 8).saturating_sub(self.pos)
    }

    /// Lit `n` bits (`n` ≤ 64). `u(0)` vaut 0 ; `n > 64` est une erreur
    /// `Truncated` (jamais une panique) et ne consomme rien.
    pub fn u(&mut self, n: u32) -> Result<u64, BitError> {
        if n == 0 {
            return Ok(0);
        }
        if n > 64 || u64::from(n) > self.bits_left() {
            return Err(BitError::Truncated {
                at_bit: self.pos,
                wanted: n,
            });
        }
        let mut value = 0u64;
        let mut left = n;
        while left > 0 {
            // Les octets existent : bits_left a été vérifié.
            let byte = self.data[(self.pos / 8) as usize];
            let used = (self.pos % 8) as u32;
            // Au plus 8 bits par tour (un octet) : le décalage de `value` ne déborde jamais.
            let take = (8 - used).min(left);
            let bits = (u64::from(byte) >> (8 - used - take)) & ((1u64 << take) - 1);
            value = (value << take) | bits;
            self.pos += u64::from(take);
            left -= take;
        }
        Ok(value)
    }

    pub fn flag(&mut self) -> Result<bool, BitError> {
        Ok(self.u(1)? == 1)
    }

    /// Exp-Golomb non signé, au plus 31 zéros de tête. En cas d'erreur la
    /// position n'est pas modifiée.
    pub fn ue(&mut self) -> Result<u32, BitError> {
        let start = self.pos;
        let mut zeros = 0u32;
        loop {
            match self.flag() {
                Ok(true) => break,
                Ok(false) => {
                    zeros += 1;
                    if zeros > 31 {
                        self.pos = start;
                        return Err(BitError::ExpGolombTooLong { at_bit: start });
                    }
                }
                Err(_) => {
                    self.pos = start;
                    return Err(BitError::Truncated {
                        at_bit: start,
                        wanted: zeros + 1,
                    });
                }
            }
        }
        let Ok(suffix) = self.u(zeros) else {
            self.pos = start;
            return Err(BitError::Truncated {
                at_bit: start,
                wanted: 2 * zeros + 1,
            });
        };
        // zeros ≤ 31 : (1 << zeros) - 1 + suffix ≤ 2^32 - 2 tient dans u32.
        Ok(u32::try_from((1u64 << zeros) - 1 + suffix).unwrap_or(u32::MAX))
    }

    /// Exp-Golomb signé : 1 → 1, 2 → −1, 3 → 2…
    pub fn se(&mut self) -> Result<i32, BitError> {
        let k = i64::from(self.ue()?);
        let v = if k % 2 == 1 { (k + 1) / 2 } else { -(k / 2) };
        Ok(i32::try_from(v).unwrap_or(i32::MAX))
    }

    /// Saute `n` bits.
    pub fn skip(&mut self, n: u64) -> Result<(), BitError> {
        if n > self.bits_left() {
            return Err(BitError::Truncated {
                at_bit: self.pos,
                wanted: u32::try_from(n).unwrap_or(u32::MAX),
            });
        }
        self.pos += n;
        Ok(())
    }

    /// Même lecteur, à la même position, borné à `end_bit` (arrondi à l'octet supérieur, et
    /// aux données) : charge d'un message SEI. Les positions restent celles de l'unité ; la fin
    /// de RBSP (`more_rbsp_data`) est recalculée sur la partie gardée.
    #[must_use]
    pub fn limited(&self, end_bit: u64) -> BitReader<'a> {
        let end = usize::try_from(end_bit.div_ceil(8))
            .unwrap_or(usize::MAX)
            .min(self.data.len());
        let mut r = BitReader::new(&self.data[..end]);
        r.pos = self.pos.min(end as u64 * 8);
        r
    }

    /// Avance jusqu'à la prochaine frontière d'octet (sans dépasser la fin).
    pub fn byte_align(&mut self) {
        self.pos = self.pos.next_multiple_of(8).min(self.data.len() as u64 * 8);
    }

    #[must_use]
    pub fn is_byte_aligned(&self) -> bool {
        self.pos.is_multiple_of(8)
    }

    /// Vrai s'il reste des bits de données avant le dernier bit à 1
    /// (`rbsp_stop_one_bit`) de la charge utile.
    #[must_use]
    pub fn more_rbsp_data(&self) -> bool {
        self.stop_bit.is_some_and(|stop| self.pos < stop)
    }

    /// Nombre de bits de données restant avant le dernier bit à 1 (`rbsp_stop_one_bit`) : la
    /// longueur d'un `while( more_rbsp_data( ) )` (`sps_extension_data_flag`…).
    #[must_use]
    pub fn rbsp_data_left(&self) -> u64 {
        self.stop_bit
            .map_or(0, |stop| stop.saturating_sub(self.pos))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limited_reader_keeps_positions_and_stops_at_its_end() {
        let mut r = BitReader::new(&[0xAB, 0xCD, 0xEF, 0x80]);
        r.skip(8).unwrap();
        // Arrondi à l'octet supérieur.
        assert_eq!(r.limited(20).bits_left(), 16);
        let mut l = r.limited(16);
        assert_eq!(l.bit_pos(), 8);
        assert_eq!(l.bits_left(), 8);
        assert_eq!(l.u(8), Ok(0xCD));
        assert!(l.u(1).is_err());
        assert!(!l.more_rbsp_data());
        // Au-delà des données : borné aux données.
        assert_eq!(r.limited(1000).bits_left(), 24);
        assert_eq!(r.limited(0).bits_left(), 0);
    }

    #[test]
    fn u_reads_across_bytes() {
        let mut r = BitReader::new(&[0xAC, 0x50]);
        assert_eq!(r.u(3), Ok(5));
        assert_eq!(r.u(7), Ok(49));
        assert_eq!(r.u(6), Ok(16));
        assert_eq!(r.bits_left(), 0);
    }

    #[test]
    fn u_zero_and_oversize() {
        let mut r = BitReader::new(&[0xFF; 16]);
        assert_eq!(r.u(0), Ok(0));
        assert_eq!(
            r.u(65),
            Err(BitError::Truncated {
                at_bit: 0,
                wanted: 65
            })
        );
        assert_eq!(r.u(64), Ok(u64::MAX));
        assert_eq!(r.u(63), Ok((1 << 63) - 1));
    }

    #[test]
    fn ue_se_values() {
        let mut r = BitReader::new(&[0xA6, 0x40]);
        assert_eq!(r.ue(), Ok(0));
        assert_eq!(r.ue(), Ok(1));
        assert_eq!(r.ue(), Ok(2));
        assert_eq!(r.ue(), Ok(3));
        // 010, 011, 00100 = 0100 1100 100 -> 0x4C 0x80
        let mut r = BitReader::new(&[0x4C, 0x80]);
        assert_eq!(r.se(), Ok(1));
        assert_eq!(r.se(), Ok(-1));
        assert_eq!(r.se(), Ok(2));
    }

    #[test]
    fn truncated_read_is_an_error_not_a_panic() {
        let mut r = BitReader::new(&[0xFF]);
        assert_eq!(
            r.u(9),
            Err(BitError::Truncated {
                at_bit: 0,
                wanted: 9
            })
        );
        assert_eq!(r.bit_pos(), 0);
        assert!(r.skip(9).is_err());
        assert!(r.skip(8).is_ok());
        assert!(r.flag().is_err());
    }

    #[test]
    fn exp_golomb_longer_than_31_is_rejected() {
        let mut r = BitReader::new(&[0, 0, 0, 0, 0]);
        assert_eq!(r.ue(), Err(BitError::ExpGolombTooLong { at_bit: 0 }));
        assert_eq!(r.bit_pos(), 0);
        assert_eq!(r.se(), Err(BitError::ExpGolombTooLong { at_bit: 0 }));
    }

    #[test]
    fn exp_golomb_truncated() {
        // 7 zéros, le 1, puis 7 bits de suffixe manquants
        let mut r = BitReader::new(&[0x01]);
        assert!(matches!(r.ue(), Err(BitError::Truncated { at_bit: 0, .. })));
        let mut r = BitReader::new(&[0x00]);
        assert!(matches!(r.ue(), Err(BitError::Truncated { .. })));
        assert_eq!(r.bit_pos(), 0);
    }

    #[test]
    fn max_ue() {
        // 31 zéros, 1, puis 31 bits à 1 => 2^32 - 2
        let w = [0u8, 0, 0, 1, 0xFF, 0xFF, 0xFF, 0xFE];
        let mut r = BitReader::new(&w);
        assert_eq!(r.ue(), Ok(u32::MAX - 1));
    }

    #[test]
    fn align_and_more_rbsp_data() {
        let mut r = BitReader::new(&[0xA0]);
        assert!(r.more_rbsp_data());
        r.u(1).unwrap();
        assert!(r.more_rbsp_data());
        r.u(1).unwrap();
        assert!(!r.more_rbsp_data());
        assert!(!BitReader::new(&[0, 0]).more_rbsp_data());
        let mut r = BitReader::new(&[0xFF, 0xFF]);
        r.u(3).unwrap();
        assert!(!r.is_byte_aligned());
        r.byte_align();
        assert!(r.is_byte_aligned());
        assert_eq!(r.bit_pos(), 8);
        r.byte_align();
        assert_eq!(r.bit_pos(), 8);
    }

    #[test]
    fn more_rbsp_data_with_trailing_zero_bytes() {
        let r = BitReader::new(&[0x80, 0, 0]);
        assert!(!r.more_rbsp_data());
        let mut r = BitReader::new(&[0xA0, 0, 0]);
        r.u(1).unwrap();
        assert!(r.more_rbsp_data());
        r.u(1).unwrap();
        assert!(!r.more_rbsp_data());
    }

    #[test]
    fn rbsp_data_left_counts_bits_before_the_stop_bit() {
        // 1010 0000 0000 0000 : bit d'arrêt au bit 2.
        let mut r = BitReader::new(&[0xA0, 0]);
        assert_eq!(r.rbsp_data_left(), 2);
        r.u(1).unwrap();
        assert_eq!(r.rbsp_data_left(), 1);
        r.u(2).unwrap();
        assert_eq!(r.rbsp_data_left(), 0);
        assert_eq!(BitReader::new(&[0, 0]).rbsp_data_left(), 0);
        assert_eq!(BitReader::new(&[0x01]).rbsp_data_left(), 7);
    }

    #[test]
    fn more_rbsp_data_detects_trailing_bits() {
        let mut r = BitReader::new(&[0xA0]);
        r.u(1).unwrap();
        assert!(r.more_rbsp_data());
        r.u(1).unwrap();
        assert!(!r.more_rbsp_data());
    }
}

#[cfg(test)]
mod robustness {
    use super::*;
    use proptest::prelude::*;

    #[derive(Debug, Clone)]
    enum Op {
        U(u32),
        Flag,
        Ue,
        Se,
        Skip(u64),
        Align,
        More,
    }

    proptest! {
        #[ma_trace::covers("SYN.ROBUST.01")]
        #[test]
        fn reader_never_panics(
            data in proptest::collection::vec(any::<u8>(), 0..32),
            ops in proptest::collection::vec(prop_oneof![
                (0u32..=70).prop_map(Op::U),
                any::<u32>().prop_map(Op::U),
                Just(Op::Flag), Just(Op::Ue), Just(Op::Se),
                any::<u64>().prop_map(Op::Skip),
                (0u64..80).prop_map(Op::Skip),
                Just(Op::Align), Just(Op::More),
            ], 0..60),
        ) {
            let mut r = BitReader::new(&data);
            for op in ops {
                let _ = match op {
                    Op::U(n) => r.u(n).map(|_| ()),
                    Op::Flag => r.flag().map(|_| ()),
                    Op::Ue => r.ue().map(|_| ()),
                    Op::Se => r.se().map(|_| ()),
                    Op::Skip(n) => r.skip(n),
                    Op::Align => { r.byte_align(); Ok(()) }
                    Op::More => { let _ = r.more_rbsp_data(); Ok(()) }
                };
                prop_assert!(r.bit_pos() <= data.len() as u64 * 8);
            }
        }
    }
}
