//! Données de séquence tirées d'un SPS et de son VPS (DATA.SEQ.01) et nom d'un type de NAL.

use ma_bits::rules::RESERVED;
use ma_core::{Chroma, Codec, Interp, Label, Ratio, Scan, SeqInfo};

use crate::{Sps, Vps, labels, sat16};

/// Nom normatif du type de NAL (table 7-1) ; `None` pour un type réservé ou non spécifié.
#[must_use]
pub fn nal_unit_name(nal_unit_type: u8) -> Option<&'static str> {
    match labels::nal_unit_type(nal_unit_type) {
        Interp::Name(n) => Some(n),
        Interp::Msg(_) => None,
    }
}

/// Données de séquence du SPS (§7.4.3.2.1, §E.3.1) : taille rognée par la fenêtre de
/// conformité, fréquence d'images `time_scale / num_units_in_tick` du VUI, sinon du VPS ;
/// balayage d'après `general_progressive_source_flag` et `general_interlaced_source_flag`
/// (`Unknown` si les deux ou aucun) ; SAR du VUI, DAR déduit.
#[must_use]
pub fn seq_info(sps: &Sps, vps: Option<&Vps>) -> SeqInfo {
    let chroma_array_type = if sps.separate_colour_plane {
        0
    } else {
        sps.chroma_format_idc
    };
    let (sub_w, sub_h) = match chroma_array_type {
        1 => (2, 2),
        2 => (2, 1),
        _ => (1, 1),
    };
    let [left, right, top, bottom] = sps.conf_win;
    let width = sps
        .width
        .saturating_sub(left.saturating_add(right).saturating_mul(sub_w));
    let height = sps
        .height
        .saturating_sub(top.saturating_add(bottom).saturating_mul(sub_h));
    let vui = sps.vui.as_ref();
    let frame_rate = vui
        .and_then(|v| v.timing)
        .or_else(|| vps.and_then(|v| v.timing))
        .and_then(|t| Ratio::reduced(u64::from(t.time_scale), u64::from(t.num_units_in_tick)));
    let sar = vui
        .and_then(|v| v.sar)
        .and_then(|(n, d)| Ratio::reduced(u64::from(n), u64::from(d)));
    let ptl = &sps.ptl;
    let flags = ptl.constraint_flags;
    let profile = labels::profile(
        ptl.profile_idc,
        u8::try_from(flags >> 1).unwrap_or(0),
        flags & 1 == 1,
    )
    .unwrap_or(Interp::Msg(Label {
        id: RESERVED.id,
        args: [0, 0],
    }));
    let scan = match (ptl.progressive_source, ptl.interlaced_source) {
        (true, false) => Scan::Progressive,
        (false, true) => Scan::Interlaced,
        _ => Scan::Unknown,
    };
    let ctb = (4..=6)
        .contains(&sps.log2_ctb)
        .then(|| sat16(1u32 << sps.log2_ctb));
    SeqInfo {
        codec: Codec::Hevc,
        profile,
        level: Some(labels::level(ptl.level_idc)),
        tier: Some(labels::tier(ptl.tier)),
        width,
        height,
        coded_width: sps.width,
        coded_height: sps.height,
        frame_rate,
        scan,
        sar,
        dar: sar.and_then(|s| {
            Ratio::reduced(
                u64::from(s.num) * u64::from(width),
                u64::from(s.den) * u64::from(height),
            )
        }),
        chroma: match sps.chroma_format_idc {
            0 => Chroma::Monochrome,
            2 => Chroma::C422,
            3 => Chroma::C444,
            _ => Chroma::C420,
        },
        bit_depth_luma: sps.bit_depth_luma,
        bit_depth_chroma: sps.bit_depth_chroma,
        ctb_size: ctb,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Ptl, Timing, Vui};

    fn r(num: u32, den: u32) -> Option<Ratio> {
        Ratio::reduced(num.into(), den.into())
    }

    fn uhd() -> Sps {
        Sps {
            ptl: Ptl {
                profile_idc: 2,
                level_idc: 153,
                progressive_source: true,
                ..Ptl::default()
            },
            width: 3840,
            height: 2160,
            bit_depth_luma: 10,
            bit_depth_chroma: 10,
            log2_ctb: 6,
            vui: Some(Vui {
                sar: Some((1, 1)),
                ..Vui::default()
            }),
            core_ok: true,
            ..Sps::default()
        }
    }

    #[test]
    fn main10_uhd_with_vps_timing() {
        let vps = Vps {
            timing: Some(Timing {
                num_units_in_tick: 1,
                time_scale: 50,
            }),
            ..Vps::default()
        };
        let s = seq_info(&uhd(), Some(&vps));
        assert_eq!(s.codec, Codec::Hevc);
        assert_eq!(s.profile, Interp::Name("Main 10"));
        assert_eq!(
            s.level,
            Some(Interp::Msg(Label {
                id: "syn-level",
                args: [5, 1]
            }))
        );
        assert_eq!(s.tier, Some(Interp::Name("Main")));
        assert_eq!((s.width, s.height), (3840, 2160));
        assert_eq!(s.frame_rate, r(50, 1));
        assert_eq!(s.scan, Scan::Progressive);
        assert_eq!((s.sar, s.dar), (r(1, 1), r(16, 9)));
        assert_eq!(s.chroma, Chroma::C420);
        assert_eq!((s.bit_depth_luma, s.bit_depth_chroma), (10, 10));
        assert_eq!(s.ctb_size, Some(64));
        // Sans VPS ni temps dans le VUI : fréquence inconnue.
        assert_eq!(seq_info(&uhd(), None).frame_rate, None);
    }

    #[test]
    fn vui_timing_wins_and_window_crops() {
        let sps = Sps {
            width: 1920,
            height: 1088,
            conf_win: [0, 0, 0, 4],
            ptl: Ptl {
                profile_idc: 4,
                // Main 4:2:2 10, lower_bit_rate.
                constraint_flags: (0b1101_0000 << 1) | 1,
                interlaced_source: true,
                tier: true,
                ..Ptl::default()
            },
            chroma_format_idc: 2,
            log2_ctb: 9,
            vui: Some(Vui {
                timing: Some(Timing {
                    num_units_in_tick: 1001,
                    time_scale: 60_000,
                }),
                ..Vui::default()
            }),
            ..uhd()
        };
        let vps = Vps {
            timing: Some(Timing {
                num_units_in_tick: 1,
                time_scale: 25,
            }),
            ..Vps::default()
        };
        let s = seq_info(&sps, Some(&vps));
        assert_eq!(s.profile, Interp::Name("Main 4:2:2 10"));
        assert_eq!(s.tier, Some(Interp::Name("High")));
        // 4:2:2 : SubHeightC 1.
        assert_eq!((s.width, s.height), (1920, 1084));
        assert_eq!((s.coded_width, s.coded_height), (1920, 1088));
        assert_eq!(s.frame_rate, r(60_000, 1001));
        assert_eq!(s.scan, Scan::Interlaced);
        assert_eq!((s.sar, s.dar), (None, None));
        assert_eq!(s.chroma, Chroma::C422);
        assert_eq!(s.ctb_size, None);
        let both = Sps {
            ptl: Ptl {
                progressive_source: true,
                interlaced_source: true,
                profile_idc: 0,
                ..Ptl::default()
            },
            ..sps
        };
        let s = seq_info(&both, None);
        assert_eq!(s.scan, Scan::Unknown);
        assert!(matches!(s.profile, Interp::Msg(l) if l.id == "syn-reserved"));
    }

    #[test]
    fn nal_names() {
        assert_eq!(nal_unit_name(21), Some("CRA_NUT"));
        assert_eq!(nal_unit_name(8), Some("RASL_N"));
        assert_eq!(nal_unit_name(22), None);
        assert_eq!(nal_unit_name(50), None);
    }
}
