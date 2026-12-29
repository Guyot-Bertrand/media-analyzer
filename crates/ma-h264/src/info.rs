//! Faits et données de séquence tirés d'un SPS et de son PPS (SHEET.FACT.01, DATA.SEQ.01), et nom
//! d'un type de NAL.

use ma_bits::rules::RESERVED;
use ma_core::facts::{
    DeclaredRate, Entropy, FactId, FactUnit, HrdRate, LevelFact, PictureCoding, ProfileFact,
    VideoFacts,
};
use ma_core::{Chroma, Codec, Interp, Label, Ratio, Scan, SeqInfo};

use crate::sps::CHROMA_PROFILES;
use crate::{Hrd, PocParams, Pps, Sps, Vui, labels};

/// Nom normatif du type de NAL (table 7-1) ; `None` pour un type réservé ou non spécifié.
#[must_use]
pub fn nal_unit_name(nal_unit_type: u8) -> Option<&'static str> {
    match labels::nal_unit_type(nal_unit_type) {
        Interp::Name(n) => Some(n),
        Interp::Msg(_) => None,
    }
}

/// Données de séquence du SPS (§7.4.2.1.1, §E.2.1) : taille rognée (équations 7-19 à 7-22 pour
/// les unités de rognage), fréquence d'images `time_scale / (2 × num_units_in_tick)`, SAR du
/// VUI, DAR déduit. Projection de [`facts`].
#[must_use]
pub fn seq_info(sps: &Sps) -> SeqInfo {
    facts(sps, None).seq
}

/// Débits d'un HRD lu en entier (une entrée par `SchedSelIdx`) ; vides sinon.
fn rates(h: Option<&Hrd>) -> Vec<HrdRate> {
    h.filter(|h| h.rates.len() == usize::from(h.cpb_cnt))
        .map(|h| h.rates.clone())
        .unwrap_or_default()
}

/// Faits déclarés par le SPS et le PPS actifs, avec leur origine ; ceux des SEI et de l'image
/// restent absents (`ma_es::video_facts` les ajoute).
#[must_use]
pub fn facts(sps: &Sps, pps: Option<&Pps>) -> VideoFacts {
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
            args: [0, 0, 0, 0],
        }));
    let mut f = VideoFacts::new(SeqInfo {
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
        dar: sar.and_then(|s| Ratio::display(s, width, height)),
        chroma: Chroma::from_format_idc(sps.chroma_format_idc),
        bit_depth_luma: sps.bit_depth_luma,
        bit_depth_chroma: sps.bit_depth_chroma,
        ctb_size: None,
    });
    f.crop = [
        left.saturating_mul(sub_w),
        right.saturating_mul(sub_w),
        top.saturating_mul(sub_h * frame_mbs),
        bottom.saturating_mul(sub_h * frame_mbs),
    ];
    f.coding = match (sps.frame_mbs_only, sps.mbaff) {
        (true, _) => PictureCoding::Frames,
        (false, false) => PictureCoding::FramesOrFields,
        (false, true) => PictureCoding::Mbaff,
    };
    f.profile = Some(ProfileFact {
        idc: sps.profile_idc,
        compat: u32::from(sps.constraint_flags),
        constraints: 0,
        space: None,
    });
    f.level = Some(LevelFact {
        idc: sps.level_idc,
        high_tier: None,
    });
    f.output.poc_type = Some(match sps.poc {
        PocParams::Type0 { .. } => 0,
        PocParams::Type1 { .. } => 1,
        PocParams::Type2 => 2,
    });
    f.direct_8x8_inference = sps.direct_8x8_inference;
    f.references.max_ref_frames = Some(sps.max_num_ref_frames);
    if let Some(p) = pps {
        f.entropy = Some(if p.cabac {
            Entropy::Cabac
        } else {
            Entropy::Cavlc
        });
        f.transform_8x8 = p.transform_8x8_mode;
    }
    if let Some(v) = vui {
        vui_facts(&mut f, v);
    }
    sources(&mut f, sps, pps);
    f
}

/// Faits de la VUI.
fn vui_facts(f: &mut VideoFacts, v: &Vui) {
    f.fixed_rate = v.timing.map(|t| t.fixed_frame_rate);
    f.low_delay_hrd = v.low_delay_hrd;
    f.video_format = v.video_format;
    f.primaries = v.colour_primaries;
    f.transfer = v.transfer_characteristics;
    f.matrix = v.matrix_coefficients;
    f.full_range = v.full_range;
    f.chroma_loc = v.chroma_loc;
    if let Some(r) = v.restriction {
        f.output.max_reorder = Some(r.max_num_reorder_frames);
        f.references.dpb = Some(r.max_dec_frame_buffering);
        f.log2_max_mv_vertical = Some(r.log2_max_mv_length_vertical);
    }
    let (nal, vcl) = (rates(v.nal_hrd.as_ref()), rates(v.vcl_hrd.as_ref()));
    if !(nal.is_empty() && vcl.is_empty()) {
        f.bit_rate = Some(DeclaredRate::Hrd { nal, vcl });
    }
}

/// Origine de chaque fait déclaré.
fn sources(f: &mut VideoFacts, sps: &Sps, pps: Option<&Pps>) {
    // Hors des profils qui les portent, la chrominance et les profondeurs découlent du profil.
    let coded = CHROMA_PROFILES.contains(&sps.profile_idc);
    let or_profile = |name| if coded { name } else { "profile_idc" };
    let cropped = f.crop.iter().any(|&c| c != 0);
    let restricted = f.output.max_reorder.is_some();
    let (has_sar, has_rate) = (f.seq.sar.is_some(), f.seq.frame_rate.is_some());
    let (colour, range) = (f.transfer.is_some(), f.full_range.is_some());
    let (loc, hrd) = (f.chroma_loc.is_some(), f.bit_rate.is_some());
    for (declared, fact, field) in [
        (true, FactId::Size, "pic_width_in_mbs_minus1"),
        (true, FactId::Scan, "frame_mbs_only_flag"),
        (has_sar, FactId::Aspect, "aspect_ratio_idc"),
        (
            true,
            FactId::Crop,
            if cropped {
                "frame_crop_left_offset"
            } else {
                "frame_cropping_flag"
            },
        ),
        (has_rate, FactId::FrameRate, "time_scale"),
        (
            true,
            FactId::OutputOrder,
            if restricted {
                "max_num_reorder_frames"
            } else {
                "pic_order_cnt_type"
            },
        ),
        (true, FactId::Profile, "profile_idc"),
        (true, FactId::Level, "level_idc"),
        (true, FactId::Chroma, or_profile("chroma_format_idc")),
        (true, FactId::BitDepth, or_profile("bit_depth_luma_minus8")),
        (true, FactId::References, "max_num_ref_frames"),
        (f.primaries.is_some(), FactId::Primaries, "colour_primaries"),
        (colour, FactId::Transfer, "transfer_characteristics"),
        (f.matrix.is_some(), FactId::Matrix, "matrix_coefficients"),
        (range, FactId::Range, "video_full_range_flag"),
        (loc, FactId::ChromaLoc, "chroma_sample_loc_type_top_field"),
        (hrd, FactId::Bitrate, "bit_rate_value_minus1"),
    ] {
        f.sources.set_if(declared, fact, FactUnit::Sps, field);
    }
    f.sources.set_if(
        pps.is_some(),
        FactId::Entropy,
        FactUnit::Pps,
        "entropy_coding_mode_flag",
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Restriction, Timing, Vui};
    use ma_core::facts::{OutputOrderFact, ReferencesFact};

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
                args: [4, 0, 0, 0]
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

    /// Débit d'une entrée de HRD, reconnaissable à `n`.
    fn hrd_rate(n: u64) -> HrdRate {
        HrdRate {
            bit_rate: n * 1_000,
            cpb_size: n * 7,
            cbr: n % 2 == 1,
        }
    }

    /// Chaque champ va dans son fait : valeurs toutes différentes, égalité entière.
    #[ma_trace::covers("SHEET.FACT.01")]
    #[test]
    fn each_field_reaches_its_fact() {
        let hrd = |a, b| {
            Some(Hrd {
                cpb_cnt: 2,
                rates: vec![hrd_rate(a), hrd_rate(b)],
                ..Hrd::default()
            })
        };
        let sps = Sps {
            profile_idc: 110,
            constraint_flags: 0x10,
            level_idc: 41,
            poc: PocParams::Type2,
            max_num_ref_frames: 5,
            width_mbs: 40,
            height_map_units: 30,
            chroma_format_idc: 1,
            frame_mbs_only: false,
            mbaff: false,
            crop: [1, 2, 3, 4],
            vui: Some(Vui {
                video_format: Some(3),
                colour_primaries: Some(9),
                transfer_characteristics: Some(16),
                matrix_coefficients: Some(10),
                full_range: Some(false),
                chroma_loc: Some((1, 2)),
                timing: Some(Timing {
                    num_units_in_tick: 1,
                    time_scale: 60,
                    fixed_frame_rate: true,
                }),
                nal_hrd: hrd(11, 12),
                vcl_hrd: hrd(13, 14),
                low_delay_hrd: Some(true),
                restriction: Some(Restriction {
                    log2_max_mv_length_vertical: 8,
                    max_num_reorder_frames: 6,
                    max_dec_frame_buffering: 7,
                }),
                ..Vui::default()
            }),
            ..Sps::default()
        };
        let pps = Pps {
            cabac: false,
            transform_8x8_mode: Some(true),
            ..Pps::default()
        };
        let f = facts(&sps, Some(&pps));
        let want = VideoFacts {
            crop: [2, 4, 12, 16],
            picture_rate: r(30, 1),
            fixed_rate: Some(true),
            coding: PictureCoding::FramesOrFields,
            output: OutputOrderFact {
                poc_type: Some(2),
                max_reorder: Some(6),
                ..OutputOrderFact::default()
            },
            profile: Some(ProfileFact {
                idc: 110,
                compat: 0x10,
                constraints: 0,
                space: None,
            }),
            level: Some(LevelFact {
                idc: 41,
                high_tier: None,
            }),
            entropy: Some(Entropy::Cavlc),
            transform_8x8: Some(true),
            references: ReferencesFact {
                max_ref_frames: Some(5),
                dpb: Some(7),
            },
            log2_max_mv_vertical: Some(8),
            video_format: Some(3),
            primaries: Some(9),
            transfer: Some(16),
            matrix: Some(10),
            full_range: Some(false),
            chroma_loc: Some((1, 2)),
            bit_rate: Some(DeclaredRate::Hrd {
                nal: vec![hrd_rate(11), hrd_rate(12)],
                vcl: vec![hrd_rate(13), hrd_rate(14)],
            }),
            low_delay_hrd: Some(true),
            sources: f.sources,
            ..VideoFacts::new(seq_info(&sps))
        };
        assert_eq!(f, want);
        assert_eq!(f.seq.frame_rate, r(30, 1));
    }

    #[test]
    fn nal_names() {
        assert_eq!(nal_unit_name(5), Some("IDR slice"));
        assert_eq!(nal_unit_name(1), Some("non-IDR slice"));
        assert_eq!(nal_unit_name(17), None);
        assert_eq!(nal_unit_name(0), None);
    }
}
