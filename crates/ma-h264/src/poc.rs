//! Compteur d'ordre des images (H.264 §8.2.1), calculé pour la 1re tranche de chaque image.
//!
//! L'état part de celui d'un décodeur qui démarre à la 1re image vue (D8) : `PicOrderCntMsb`
//! et `FrameNumOffset` nuls pour elle, quel que soit son type. Le calcul est en arithmétique
//! enveloppante : un flux hostile ne fait pas paniquer.

use crate::{PocParams, SliceHeader, Sps};

/// Compteur d'une image : un champ présent, ou les deux pour une image entière.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Poc {
    /// `TopFieldOrderCnt`.
    pub top: Option<i32>,
    /// `BottomFieldOrderCnt`.
    pub bottom: Option<i32>,
}

impl Poc {
    /// `PicOrderCnt` : le plus petit des champs présents (0 si aucun).
    #[must_use]
    pub fn value(&self) -> i32 {
        match (self.top, self.bottom) {
            (Some(t), Some(b)) => t.min(b),
            (Some(v), None) | (None, Some(v)) => v,
            (None, None) => 0,
        }
    }
}

/// État du calcul d'une image à la suivante.
#[derive(Debug, Clone, Default)]
pub struct PocState {
    /// Une image a déjà été vue.
    started: bool,
    prev_msb: i32,
    prev_lsb: i32,
    prev_frame_num: u32,
    prev_frame_num_offset: i64,
}

impl PocState {
    /// État en nombres, pour reprendre plus tard ([`PocState::from_raw`]).
    #[must_use]
    pub fn to_raw(&self) -> [i64; 5] {
        [
            self.started.into(),
            self.prev_msb.into(),
            self.prev_lsb.into(),
            self.prev_frame_num.into(),
            self.prev_frame_num_offset,
        ]
    }

    /// `None` : ce ne sont pas des nombres de [`PocState::to_raw`].
    #[must_use]
    pub fn from_raw([started, msb, lsb, frame_num, offset]: [i64; 5]) -> Option<PocState> {
        Some(PocState {
            started: started != 0,
            prev_msb: i32::try_from(msb).ok()?,
            prev_lsb: i32::try_from(lsb).ok()?,
            prev_frame_num: u32::try_from(frame_num).ok()?,
            prev_frame_num_offset: offset,
        })
    }
}

/// Borne à `i32` une valeur calculée en `i64` (flux hostile seulement).
fn clamp32(v: i64) -> i32 {
    i32::try_from(v).unwrap_or(if v < 0 { i32::MIN } else { i32::MAX })
}

/// Champs présents : les deux pour une image entière, sinon celui de la tranche.
fn fields(sh: &SliceHeader, top: i32, bottom: i32) -> Poc {
    match (sh.field_pic, sh.bottom_field) {
        (false, _) => Poc {
            top: Some(top),
            bottom: Some(bottom),
        },
        (true, false) => Poc {
            top: Some(top),
            bottom: None,
        },
        (true, true) => Poc {
            top: None,
            bottom: Some(bottom),
        },
    }
}

/// Type 1 (équations 8-7 à 8-10), `FrameNumOffset` donné.
fn type1(
    offset_for_non_ref_pic: i32,
    offset_for_top_to_bottom_field: i32,
    offset_for_ref_frame: &[i32],
    frame_num_offset: i64,
    reference: bool,
    sh: &SliceHeader,
) -> Poc {
    let n = i64::try_from(offset_for_ref_frame.len()).unwrap_or(i64::MAX);
    let mut abs = if n != 0 {
        frame_num_offset.wrapping_add(i64::from(sh.frame_num))
    } else {
        0
    };
    if !reference && abs > 0 {
        abs -= 1;
    }
    let mut expected = 0i64;
    if abs > 0 {
        let cycle: i64 = offset_for_ref_frame.iter().map(|&o| i64::from(o)).sum();
        let (cnt, in_cycle) = ((abs - 1) / n, (abs - 1) % n);
        expected = cnt.wrapping_mul(cycle);
        let in_cycle = usize::try_from(in_cycle).unwrap_or(usize::MAX);
        for &o in offset_for_ref_frame.iter().take(in_cycle.saturating_add(1)) {
            expected = expected.wrapping_add(i64::from(o));
        }
    }
    if !reference {
        expected = expected.wrapping_add(i64::from(offset_for_non_ref_pic));
    }
    let t2b = i64::from(offset_for_top_to_bottom_field);
    let [d0, d1] = sh.delta_poc.map(i64::from);
    let top = expected.wrapping_add(d0);
    // Champ bas seul : delta_pic_order_cnt[ 0 ] s'applique au champ bas.
    let bottom = if sh.field_pic {
        expected.wrapping_add(t2b).wrapping_add(d0)
    } else {
        top.wrapping_add(t2b).wrapping_add(d1)
    };
    fields(sh, clamp32(top), clamp32(bottom))
}

impl PocState {
    /// POC de l'image dont `sh` est la 1re tranche ; exige `sh.stage ≥ Stage::Picture` (les
    /// champs non lus valent 0). `nal_unit_type` 5 : IDR.
    pub fn next(&mut self, sps: &Sps, nal_unit_type: u8, nal_ref_idc: u8, sh: &SliceHeader) -> Poc {
        let idr = nal_unit_type == 5;
        let reference = nal_ref_idc != 0;
        let first = !self.started;
        self.started = true;
        if idr {
            self.prev_msb = 0;
            self.prev_lsb = 0;
            self.prev_frame_num_offset = 0;
        }
        // FrameNumOffset (types 1 et 2, équations 8-6 et 8-11).
        let max_frame_num = 1i64 << sps.log2_max_frame_num.min(16);
        let frame_num_offset = if idr || first {
            0
        } else if self.prev_frame_num > sh.frame_num {
            self.prev_frame_num_offset.wrapping_add(max_frame_num)
        } else {
            self.prev_frame_num_offset
        };
        let poc = match &sps.poc {
            PocParams::Type0 { log2_max_lsb } => self.type0(*log2_max_lsb, first, reference, sh),
            PocParams::Type1 {
                offset_for_non_ref_pic,
                offset_for_top_to_bottom_field,
                offset_for_ref_frame,
                ..
            } => type1(
                *offset_for_non_ref_pic,
                *offset_for_top_to_bottom_field,
                offset_for_ref_frame,
                frame_num_offset,
                reference,
                sh,
            ),
            PocParams::Type2 => {
                // Équation 8-12.
                let t = if idr {
                    0
                } else {
                    let twice = frame_num_offset
                        .wrapping_add(i64::from(sh.frame_num))
                        .wrapping_mul(2);
                    clamp32(twice.wrapping_sub(i64::from(!reference)))
                };
                fields(sh, t, t)
            }
        };
        self.prev_frame_num = sh.frame_num;
        self.prev_frame_num_offset = frame_num_offset;
        if sh.has_mmco5 {
            // §8.2.1 : l'image est ramenée à tempPicOrderCnt = 0 ; elle compte ensuite comme
            // une image de frame_num 0 et de FrameNumOffset 0. Le POC rendu est celui d'avant
            // la remise à zéro (valeur codée) : c'est lui qui range l'image parmi celles qui la
            // précèdent en présentation ; la valeur remise à zéro ne sert qu'aux suivantes.
            let temp = poc.value();
            self.prev_msb = 0;
            self.prev_lsb = poc.top.map_or(0, |t| t.wrapping_sub(temp));
            self.prev_frame_num = 0;
            self.prev_frame_num_offset = 0;
        }
        poc
    }

    /// Type 0 (équations 8-3 à 8-5) ; met à jour prevPicOrderCntMsb et Lsb pour une image de
    /// référence.
    fn type0(&mut self, log2_max_lsb: u8, first: bool, reference: bool, sh: &SliceHeader) -> Poc {
        let max = 1i64 << log2_max_lsb.min(16);
        let lsb = i64::from(sh.poc_lsb);
        let prev_lsb = i64::from(self.prev_lsb);
        let msb = if first {
            0
        } else if lsb < prev_lsb && prev_lsb - lsb >= max / 2 {
            i64::from(self.prev_msb).wrapping_add(max)
        } else if lsb > prev_lsb && lsb - prev_lsb > max / 2 {
            i64::from(self.prev_msb).wrapping_sub(max)
        } else {
            i64::from(self.prev_msb)
        };
        if reference {
            self.prev_msb = clamp32(msb);
            self.prev_lsb = clamp32(lsb);
        }
        let v = msb.wrapping_add(lsb);
        fields(
            sh,
            clamp32(v),
            clamp32(v.wrapping_add(i64::from(sh.delta_poc_bottom))),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Stage;

    fn sps(poc: PocParams, log2_max_frame_num: u8) -> Sps {
        Sps {
            poc,
            log2_max_frame_num,
            core_ok: true,
            ..Sps::default()
        }
    }

    fn type0() -> Sps {
        sps(PocParams::Type0 { log2_max_lsb: 4 }, 4)
    }

    /// Image entière.
    fn frame(frame_num: u32, poc_lsb: u32) -> SliceHeader {
        SliceHeader {
            frame_num,
            poc_lsb,
            stage: Stage::Picture,
            ..SliceHeader::default()
        }
    }

    fn field(poc_lsb: u32, bottom: bool) -> SliceHeader {
        SliceHeader {
            field_pic: true,
            bottom_field: bottom,
            ..frame(0, poc_lsb)
        }
    }

    /// Images de référence non IDR (`nal_ref_idc` 1) ou non référence (0), valeurs.
    fn values(st: &mut PocState, s: &Sps, pics: &[(u8, SliceHeader)]) -> Vec<i32> {
        pics.iter()
            .map(|(r, sh)| st.next(s, 1, *r, sh).value())
            .collect()
    }

    #[test]
    fn poc_type0_follows_lsb_and_wraps() {
        let s = type0();
        let mut st = PocState::default();
        let refs = [0, 8, 14, 2].map(|l| (1, frame(0, l)));
        assert_eq!(values(&mut st, &s, &refs), [0, 8, 14, 18]);
        // Non référence de lsb 12 : msb recule (12 − 2 > 8) ; l'état n'en tient pas compte.
        assert_eq!(values(&mut st, &s, &[(0, frame(0, 12))]), [12]);
        assert_eq!(values(&mut st, &s, &[(1, frame(0, 6))]), [22]);
    }

    #[test]
    fn poc_type0_field_pair_and_bottom_delta() {
        let s = type0();
        let mut st = PocState::default();
        let sh = SliceHeader {
            delta_poc_bottom: 1,
            ..frame(0, 4)
        };
        let p = st.next(&s, 5, 1, &sh);
        assert_eq!((p.top, p.bottom, p.value()), (Some(4), Some(5), 4));
        let top = st.next(&s, 1, 1, &field(6, false));
        assert_eq!((top.top, top.bottom), (Some(6), None));
        let bottom = st.next(&s, 1, 1, &field(7, true));
        assert_eq!((bottom.top, bottom.bottom), (None, Some(7)));
        assert_eq!(bottom.value(), 7);
    }

    fn type1() -> Sps {
        sps(
            PocParams::Type1 {
                delta_always_zero: false,
                offset_for_non_ref_pic: -1,
                offset_for_top_to_bottom_field: 0,
                offset_for_ref_frame: vec![2, 4],
            },
            4,
        )
    }

    #[test]
    fn poc_type1_cycle() {
        let s = type1();
        let mut st = PocState::default();
        assert_eq!(st.next(&s, 5, 1, &frame(0, 0)).value(), 0);
        let refs = [1, 2].map(|n| (1, frame(n, 0)));
        assert_eq!(values(&mut st, &s, &refs), [2, 6]);
        // Non référence (frame_num 3) : absFrameNum = 3 − 1 = 2 ; cycle 0 entier (0 × 6), puis
        // offset_for_ref_frame[0 ..= 1] = 2 + 4, et offset_for_non_ref_pic = −1 : 5.
        assert_eq!(values(&mut st, &s, &[(0, frame(3, 0))]), [5]);
        assert_eq!(values(&mut st, &s, &[(1, frame(3, 0))]), [8]);
        // Champ bas : offset_for_top_to_bottom_field (0) + delta_pic_order_cnt[ 0 ].
        let sh = SliceHeader {
            delta_poc: [3, 0],
            ..field(0, true)
        };
        let bottom = st.next(&s, 1, 1, &SliceHeader { frame_num: 4, ..sh });
        // absFrameNum 4 : 1 × 6 + (2 + 4) = 12.
        assert_eq!((bottom.top, bottom.bottom), (None, Some(12 + 3)));
    }

    fn type2() -> Sps {
        sps(PocParams::Type2, 4)
    }

    #[test]
    fn poc_type2_is_twice_frame_num() {
        let s = type2();
        let mut st = PocState::default();
        assert_eq!(st.next(&s, 5, 1, &frame(0, 0)).value(), 0);
        assert_eq!(values(&mut st, &s, &[(1, frame(3, 0))]), [6]);
        assert_eq!(values(&mut st, &s, &[(0, frame(4, 0))]), [7]);
        // Bouclage de frame_num (MaxFrameNum 16) : FrameNumOffset += 16.
        let wrap = [(1, frame(15, 0)), (1, frame(0, 0))];
        assert_eq!(values(&mut st, &s, &wrap), [30, 32]);
    }

    #[test]
    fn poc_resets_after_mmco5() {
        // Type 0 : l'image à MMCO 5 (lsb 14) remet prevMsb et prevLsb à 0 (TopFieldOrderCnt
        // après remise à zéro) ; sans elle, lsb 2 donnerait 18.
        let s = type0();
        let mut st = PocState::default();
        assert_eq!(
            values(&mut st, &s, &[(1, frame(0, 0)), (1, frame(1, 8))]),
            [0, 8]
        );
        let mmco5 = SliceHeader {
            has_mmco5: true,
            ..frame(2, 14)
        };
        assert_eq!(st.next(&s, 1, 1, &mmco5).value(), 14);
        assert_eq!(values(&mut st, &s, &[(1, frame(1, 2))]), [2]);
        // Champ bas à MMCO 5 : prevLsb = 0, et lsb 12 recule d'un cycle ; sans elle, 12.
        let bottom = SliceHeader {
            has_mmco5: true,
            ..field(10, true)
        };
        assert_eq!(st.next(&s, 1, 1, &bottom).value(), 10);
        assert_eq!(values(&mut st, &s, &[(1, frame(1, 12))]), [-4]);
        // Type 2 : prevFrameNumOffset et prevFrameNum remis à 0 ; sans eux, 2 × (16 + 1).
        let s = type2();
        let mut st = PocState::default();
        values(&mut st, &s, &[(1, frame(0, 0)), (1, frame(4, 0))]);
        let mmco5 = SliceHeader {
            has_mmco5: true,
            ..frame(5, 0)
        };
        assert_eq!(st.next(&s, 1, 1, &mmco5).value(), 10);
        assert_eq!(values(&mut st, &s, &[(1, frame(1, 0))]), [2]);
    }

    #[test]
    fn poc_resets_at_idr() {
        let s = type0();
        let mut st = PocState::default();
        let refs = [(1, frame(0, 0)), (1, frame(1, 6)), (1, frame(2, 12))];
        assert_eq!(values(&mut st, &s, &refs), [0, 6, 12]);
        // IDR de lsb 4 : prevMsb = prevLsb = 0 ; sans remise à zéro, 20.
        assert_eq!(st.next(&s, 5, 1, &frame(0, 4)).value(), 4);
        let s = type2();
        let mut st = PocState::default();
        assert_eq!(
            values(&mut st, &s, &[(1, frame(0, 0)), (1, frame(7, 0))]),
            [0, 14]
        );
        assert_eq!(st.next(&s, 5, 1, &frame(0, 0)).value(), 0);
        assert_eq!(values(&mut st, &s, &[(1, frame(1, 0))]), [2]);
    }

    #[test]
    fn first_picture_starts_at_msb_zero() {
        // D8 : un point de reprise non IDR de lsb 12 vaut 12 (et non 12 − 16).
        let s = type0();
        let mut st = PocState::default();
        assert_eq!(
            values(&mut st, &s, &[(1, frame(3, 12)), (0, frame(4, 10))]),
            [12, 10]
        );
        // Types 1 et 2 : FrameNumOffset nul pour la 1re image, même de frame_num 9.
        let s = type2();
        let mut st = PocState::default();
        assert_eq!(
            values(&mut st, &s, &[(1, frame(9, 0)), (1, frame(2, 0))]),
            [18, 36]
        );
    }

    #[test]
    fn hostile_values_do_not_panic() {
        let s = sps(
            PocParams::Type1 {
                delta_always_zero: false,
                offset_for_non_ref_pic: i32::MIN,
                offset_for_top_to_bottom_field: i32::MAX,
                offset_for_ref_frame: vec![i32::MAX; 255],
            },
            16,
        );
        let mut st = PocState::default();
        for n in [65_535, 0, 65_535, 0] {
            let sh = SliceHeader {
                delta_poc: [i32::MAX, i32::MAX],
                ..frame(n, 0)
            };
            st.next(&s, 1, 0, &sh);
            st.next(&s, 1, 1, &sh);
        }
        let s = sps(PocParams::Type0 { log2_max_lsb: 16 }, 16);
        for l in [0, 40_000, 10_000, 50_000, 20_000].repeat(1000) {
            let sh = SliceHeader {
                delta_poc_bottom: i32::MIN,
                ..frame(0, l)
            };
            st.next(&s, 1, 1, &sh);
        }
    }
}
