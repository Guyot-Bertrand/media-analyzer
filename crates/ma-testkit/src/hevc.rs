//! Flux HEVC fabriqué, codé en images entières toutes IDR : cadence déclarée fixe, `pic_struct` au choix.

use ma_bits::{BitWriter, escape};

fn nal(kind: u8, w: BitWriter) -> Vec<u8> {
    let mut v = vec![0, 0, 0, 1, kind << 1, 1];
    v.extend(escape(&w.finish()));
    v
}

/// Ce que le VUI du SPS dit du temps, à raison d'un tic de 1/50 s.
#[derive(Debug, Clone, Copy)]
pub struct HevcClock {
    /// HRD à durée fixe d'un tic (`fixed_pic_rate_general_flag`).
    pub fixed: bool,
    /// `frame_field_info_present_flag`.
    pub pic_struct: bool,
}

/// SPS 0 de source progressive, 640 × 360 ; `None` : sans VUI.
#[must_use]
pub fn sps(clock: Option<HevcClock>) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(8, 1); // VPS 0, une sous-couche, sps_temporal_id_nesting_flag
    w.u(8, 1); // profil Main
    w.u(32, 0x6000_0000);
    w.u(32, 0x9000_0000); // source progressive, general_frame_only_constraint_flag
    w.u(16, 0);
    w.u(8, 93);
    w.ue(0);
    w.ue(1);
    w.ue(640);
    w.ue(360);
    w.u(1, 0);
    for v in [0, 0, 4] {
        w.ue(v);
    }
    w.u(1, 1);
    for v in [4, 0, 0, 0, 3, 0, 3, 0, 0] {
        w.ue(v);
    }
    w.u(4, 0); // listes, AMP, SAO, PCM
    w.ue(0);
    w.u(3, 0);
    w.u(1, u64::from(clock.is_some()));
    if let Some(c) = clock {
        w.u(6, 0); // aspect, overscan, signal, chroma, neutral_chroma, field_seq_flag
        w.u(1, u64::from(c.pic_struct));
        w.u(1, 0); // fenêtre par défaut
        w.u(1, 1); // vui_timing_info_present_flag
        w.u(32, 1);
        w.u(32, 50);
        w.u(1, 0);
        w.u(1, u64::from(c.fixed));
        if c.fixed {
            w.u(2, 0); // ni HRD NAL, ni HRD VCL
            w.u(1, 1); // fixed_pic_rate_general_flag
            w.ue(0); // elemental_duration_in_tc_minus1
            w.u(1, 0); // low_delay_hrd_flag
            w.ue(0);
        }
        w.u(1, 0); // bitstream_restriction_flag
    }
    w.u(1, 0);
    nal(33, w)
}

/// Access unit IDR et ses jeux ; `pic_struct` : celui de sa SEI `pic_timing`, s'il en a une.
#[must_use]
pub fn picture(clock: Option<HevcClock>, pic_struct: Option<u8>) -> Vec<u8> {
    let mut pps = BitWriter::new();
    pps.ue(0);
    pps.ue(0);
    pps.u(7, 0); // tranches dépendantes, sortie, bits de plus, signe, cabac_init
    pps.ue(0);
    pps.ue(0);
    pps.se(0);
    pps.u(3, 0); // intra contraint, transform_skip, cu_qp_delta
    pps.se(0);
    pps.se(0);
    pps.u(10, 0); // décalages de QP, pondérations, contournement, tuiles, WPP, filtres, listes
    pps.ue(0);
    pps.u(2, 0);
    let mut au = vec![0, 0, 0, 1, 35 << 1, 1, 0x50];
    au.extend(sps(clock));
    au.extend(nal(34, pps));
    if let Some(p) = pic_struct {
        let mut sei = BitWriter::new();
        sei.u(16, 0x01_01);
        sei.u(4, p.into());
        sei.u(4, 0b0100); // source progressive, pas de copie
        au.extend(nal(39, sei));
    }
    let mut slice = BitWriter::new();
    slice.u(2, 0b10);
    slice.ue(0);
    slice.ue(2);
    slice.u(16, 0xA5A5);
    au.extend(nal(19, slice));
    au
}
