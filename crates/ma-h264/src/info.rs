//! Données de séquence tirées d'un SPS (DATA.SEQ.01) et nom d'un type de NAL.

use ma_bits::rules::RESERVED;
use ma_core::{Chroma, Codec, Interp, Label, Ratio, Scan, SeqInfo};

use crate::{Sps, labels};

/// Nom normatif du type de NAL (table 7-1) ; `None` pour un type réservé ou non spécifié.
#[must_use]
pub fn nal_unit_name(nal_unit_type: u8) -> Option<&'static str> {
    match labels::nal_unit_type(nal_unit_type) {
        Interp::Name(n) => Some(n),
        Interp::Msg(_) => None,
    }
}

/// Format de chrominance de `chroma_format_idc` (table 6-1) ; 4:2:0 au-delà de 3 (valeur
/// fautive, signalée à la lecture du SPS).
pub(crate) fn chroma(idc: u8) -> Chroma {
    match idc {
        0 => Chroma::Monochrome,
        2 => Chroma::C422,
        3 => Chroma::C444,
        _ => Chroma::C420,
    }
}

/// Rapport d'affichage : SAR × largeur / hauteur, réduit.
pub(crate) fn dar(sar: Option<Ratio>, width: u32, height: u32) -> Option<Ratio> {
    let sar = sar?;
    Ratio::reduced(
        u64::from(sar.num) * u64::from(width),
        u64::from(sar.den) * u64::from(height),
    )
}

/// Données de séquence du SPS (§7.4.2.1.1, §E.2.1) : taille rognée (équations 7-19 à 7-22 pour
/// les unités de rognage), fréquence d'images `time_scale / (2 × num_units_in_tick)`, SAR du
/// VUI, DAR déduit.
#[must_use]
pub fn seq_info(sps: &Sps) -> SeqInfo {
    let frame_mbs = 2 - u32::from(sps.frame_mbs_only);
    let coded_width = sps.width_mbs.saturating_mul(16);
    let coded_height = sps
        .height_map_units
        .saturating_mul(16)
        .saturating_mul(frame_mbs);
    // ChromaArrayType 0 (monochrome, plans séparés) : unités de 1 échantillon.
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
    let [left, right, top, bottom] = sps.crop;
    let crop_w = left.saturating_add(right).saturating_mul(sub_w);
    let crop_h = top.saturating_add(bottom).saturating_mul(sub_h * frame_mbs);
    let width = coded_width.saturating_sub(crop_w);
    let height = coded_height.saturating_sub(crop_h);
    let vui = sps.vui.as_ref();
    let frame_rate = vui
        .and_then(|v| v.timing)
        .and_then(|t| Ratio::reduced(u64::from(t.time_scale), 2 * u64::from(t.num_units_in_tick)));
    let sar = vui
        .and_then(|v| v.sar)
        .and_then(|(n, d)| Ratio::reduced(u64::from(n), u64::from(d)));
    let profile =
        labels::profile(sps.profile_idc, sps.constraint_flags).unwrap_or(Interp::Msg(Label {
            id: RESERVED.id,
            args: [0, 0],
        }));
    SeqInfo {
        codec: Codec::H264,
        profile,
        level: Some(labels::level(
            sps.level_idc,
            sps.profile_idc,
            sps.constraint_flags,
        )),
        tier: None,
        width,
        height,
        coded_width,
        coded_height,
        frame_rate,
        scan: if sps.frame_mbs_only {
            Scan::Progressive
        } else {
            Scan::Interlaced
        },
        sar,
        dar: dar(sar, width, height),
        chroma: chroma(sps.chroma_format_idc),
        bit_depth_luma: sps.bit_depth_luma,
        bit_depth_chroma: sps.bit_depth_chroma,
        ctb_size: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Timing, Vui};

    fn r(num: u32, den: u32) -> Option<Ratio> {
        Ratio::reduced(num.into(), den.into())
    }

    #[test]
    fn cropped_1080_interlaced_with_vui() {
        // 1920 × 1088 entrelacé (34 unités de carte de 32 lignes), 8 lignes rognées en bas :
        // 2 unités de rognage de 4 lignes (SubHeightC × 2) en 4:2:0.
        let sps = Sps {
            profile_idc: 100,
            level_idc: 40,
            width_mbs: 120,
            height_map_units: 34,
            frame_mbs_only: false,
            mbaff: true,
            crop: [0, 0, 0, 2],
            vui: Some(Vui {
                sar: Some((1, 1)),
                timing: Some(Timing {
                    num_units_in_tick: 1,
                    time_scale: 50,
                    fixed_frame_rate: true,
                }),
                ..Vui::default()
            }),
            core_ok: true,
            ..Sps::default()
        };
        let s = seq_info(&sps);
        assert_eq!(s.codec, Codec::H264);
        assert_eq!(s.profile, Interp::Name("High"));
        assert_eq!(
            s.level,
            Some(Interp::Msg(Label {
                id: "syn-level",
                args: [4, 0]
            }))
        );
        assert_eq!(s.tier, None);
        assert_eq!((s.coded_width, s.coded_height), (1920, 1088));
        assert_eq!((s.width, s.height), (1920, 1080));
        assert_eq!(s.frame_rate, r(25, 1));
        assert_eq!(s.scan, Scan::Interlaced);
        assert_eq!((s.sar, s.dar), (r(1, 1), r(16, 9)));
        assert_eq!(s.chroma, Chroma::C420);
        assert_eq!((s.bit_depth_luma, s.bit_depth_chroma), (8, 8));
        assert_eq!(s.ctb_size, None);
    }

    #[test]
    fn crop_units_follow_chroma_and_missing_vui() {
        let base = Sps {
            profile_idc: 244,
            width_mbs: 2,
            height_map_units: 2,
            crop: [1, 1, 1, 1],
            ..Sps::default()
        };
        let size = |chroma_format_idc, separate_colour_plane| {
            let s = seq_info(&Sps {
                chroma_format_idc,
                separate_colour_plane,
                ..base.clone()
            });
            (s.width, s.height, s.chroma)
        };
        assert_eq!(size(1, false), (28, 28, Chroma::C420));
        assert_eq!(size(2, false), (28, 30, Chroma::C422));
        assert_eq!(size(3, false), (30, 30, Chroma::C444));
        assert_eq!(size(3, true), (30, 30, Chroma::C444));
        assert_eq!(size(0, false), (30, 30, Chroma::Monochrome));
        let s = seq_info(&base);
        assert_eq!((s.frame_rate, s.sar, s.dar), (None, None, None));
        assert_eq!(s.scan, Scan::Progressive);
        assert_eq!(s.profile, Interp::Name("High 4:4:4 Predictive"));
        // Profil hors annexe A : réservé ; rognage plus grand que l'image : 0.
        let odd = seq_info(&Sps {
            profile_idc: 83,
            crop: [100, 0, 100, 0],
            ..base
        });
        assert!(matches!(odd.profile, Interp::Msg(l) if l.id == "syn-reserved"));
        assert_eq!((odd.width, odd.height), (0, 0));
    }

    #[test]
    fn nal_names() {
        assert_eq!(nal_unit_name(5), Some("IDR slice"));
        assert_eq!(nal_unit_name(1), Some("non-IDR slice"));
        assert_eq!(nal_unit_name(17), None);
        assert_eq!(nal_unit_name(0), None);
    }
}
