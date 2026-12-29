//! Compteur d'ordre des images (H.265 §8.3.1).
//!
//! `PicOrderCntMsb` vaut 0 pour une IDR, une BLA et pour la 1re image vue par l'état : un
//! décodeur qui démarre à une CRA la traite avec `NoRaslOutputFlag` = 1 (D8). Sinon, il se
//! déduit de `prevTid0Pic`, la dernière image de `TemporalId` 0 qui n'est ni RASL, ni RADL, ni
//! une image de sous-couche non référence.

use crate::{SliceHeader, Sps};

/// État du calcul : POC de `prevTid0Pic`.
#[derive(Debug, Clone, Default)]
pub struct PocState {
    /// `PicOrderCntVal` de `prevTid0Pic` ; `None` avant la 1re image.
    prev_tid0: Option<i32>,
}

/// Borne à `i32` une valeur calculée en `i64` (flux hostile seulement), comme en H.264.
fn clamp32(v: i64) -> i32 {
    i32::try_from(v).unwrap_or(if v < 0 { i32::MIN } else { i32::MAX })
}

impl PocState {
    /// État en un nombre, pour reprendre plus tard ([`PocState::from_raw`]).
    #[must_use]
    pub fn to_raw(&self) -> Option<i32> {
        self.prev_tid0
    }

    #[must_use]
    pub fn from_raw(prev_tid0: Option<i32>) -> PocState {
        PocState { prev_tid0 }
    }

    /// `PicOrderCntVal` de l'image dont `sh` est le 1er segment de tranche ; exige
    /// `sh.stage ≥ Stage::Picture`.
    pub fn next(&mut self, sps: &Sps, nal_unit_type: u8, temporal_id: u8, sh: &SliceHeader) -> i32 {
        let max = 1i64 << sps.log2_max_poc_lsb.min(16);
        let idr = matches!(nal_unit_type, 19 | 20);
        let lsb = if idr {
            0
        } else {
            i64::from(sh.poc_lsb) & (max - 1)
        };
        // Équation 8-1 ; IRAP à NoRaslOutputFlag = 1 : IDR, BLA, 1re image vue.
        let msb = match self.prev_tid0 {
            Some(prev) if !(idr || (16..=18).contains(&nal_unit_type)) => {
                let prev = i64::from(prev);
                let low = prev & (max - 1);
                let high = prev - low;
                if lsb < low && low - lsb >= max / 2 {
                    high + max
                } else if lsb > low && lsb - low > max / 2 {
                    high - max
                } else {
                    high
                }
            }
            _ => 0,
        };
        let poc = clamp32(msb + lsb);
        // prevTid0Pic : TemporalId 0, ni RASL, ni RADL, ni sous-couche non référence.
        let sub_layer_non_ref = nal_unit_type <= 14 && nal_unit_type.is_multiple_of(2);
        if temporal_id == 0 && !sub_layer_non_ref && !(6..=9).contains(&nal_unit_type) {
            self.prev_tid0 = Some(poc);
        } else if self.prev_tid0.is_none() {
            // 1re image vue sans être prevTid0Pic : elle sert de repère (msb 0).
            self.prev_tid0 = Some(poc);
        }
        poc
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Stage;

    const TRAIL_N: u8 = 0;
    const TRAIL_R: u8 = 1;
    const RASL_N: u8 = 8;
    const IDR_W_RADL: u8 = 19;
    const CRA: u8 = 21;

    fn sps() -> Sps {
        Sps {
            log2_max_poc_lsb: 4,
            core_ok: true,
            ..Sps::default()
        }
    }

    fn sh(poc_lsb: u32) -> SliceHeader {
        SliceHeader {
            first_slice_segment_in_pic: true,
            poc_lsb,
            stage: Stage::Picture,
            ..SliceHeader::default()
        }
    }

    #[test]
    fn hevc_poc_wraps_and_ignores_non_tid0() {
        let s = sps();
        let mut st = PocState::default();
        let mut poc = |t, tid, lsb| st.next(&s, t, tid, &sh(lsb));
        assert_eq!(poc(TRAIL_R, 0, 0), 0);
        assert_eq!(poc(TRAIL_R, 0, 8), 8);
        // TemporalId 1, puis sous-couche non référence : ni l'une ni l'autre n'est prevTid0Pic.
        assert_eq!(poc(TRAIL_R, 1, 14), 14);
        assert_eq!(poc(TRAIL_R, 0, 15), 15);
        assert_eq!(poc(TRAIL_N, 0, 2), 18);
        // Depuis 15 (et non 18 ou 14) : 3 < 15 et 15 − 3 ≥ 8 ⇒ msb 16.
        assert_eq!(poc(TRAIL_R, 0, 3), 19);
        // CRA prise comme 1re image : msb 0 ; RASL_N de lsb 12 : 12 − 2 > 8 ⇒ msb −16.
        let mut st = PocState::default();
        assert_eq!(st.next(&s, CRA, 0, &sh(2)), 2);
        assert_eq!(st.next(&s, RASL_N, 0, &sh(12)), -4);
    }

    #[test]
    fn idr_and_bla_reset_msb() {
        let s = sps();
        let mut st = PocState::default();
        for l in [0, 6, 12, 2] {
            st.next(&s, TRAIL_R, 0, &sh(l));
        }
        // IDR : POC 0 (pas de slice_pic_order_cnt_lsb) ; la suivante part de 0.
        assert_eq!(st.next(&s, IDR_W_RADL, 0, &sh(0)), 0);
        assert_eq!(st.next(&s, TRAIL_R, 0, &sh(5)), 5);
        for l in [10, 15] {
            st.next(&s, TRAIL_R, 0, &sh(l));
        }
        // BLA de lsb 3 : msb 0 (sans remise à zéro, 19).
        assert_eq!(st.next(&s, 16, 0, &sh(3)), 3);
        // CRA en cours de flux : msb suivi.
        assert_eq!(st.next(&s, CRA, 0, &sh(9)), 9);
        assert_eq!(st.next(&s, CRA, 0, &sh(1)), 17);
    }

    #[test]
    fn hostile_values_do_not_panic() {
        let s = Sps {
            log2_max_poc_lsb: 200,
            ..sps()
        };
        let mut st = PocState::default();
        for l in [0, u32::MAX, 1 << 31, 3].repeat(100) {
            st.next(&s, TRAIL_R, 0, &sh(l));
        }
    }
}
