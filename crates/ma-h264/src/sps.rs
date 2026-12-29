//! SPS (§7.3.2.1.1) et listes de mise à l'échelle (§7.3.2.1.1.1).

use crate::{Context, PocParams, Sps, Unit, labels, nal, rules, sat8, vui};
use ma_bits::labels::cropped_size;
use ma_bits::{BitError, Recorder, Syntax};

/// Profils dont le SPS porte `chroma_format_idc` et la suite (§7.3.2.1.1).
pub(crate) const CHROMA_PROFILES: [u8; 13] =
    [100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135];

const CONSTRAINT_FLAGS: [&str; 6] = [
    "constraint_set0_flag",
    "constraint_set1_flag",
    "constraint_set2_flag",
    "constraint_set3_flag",
    "constraint_set4_flag",
    "constraint_set5_flag",
];

/// Lit le SPS et le range, même en erreur, dès que son identifiant est lu.
pub(crate) fn read<R: Recorder>(
    ctx: &mut Context,
    s: &mut Syntax<'_, '_, R>,
    unit: &mut Unit,
) -> Result<(), BitError> {
    let mut sps = Sps::default();
    let mut id = None;
    let r = s
        .group("seq_parameter_set_data", |s| data(s, &mut sps, &mut id))
        .and_then(|()| nal::trailing(s));
    sps.complete = r.is_ok();
    if let Some(id) = id {
        sps.id = id;
        ctx.sps[usize::from(id)] = Some(Box::new(sps));
        *unit = Unit::Sps { id };
    }
    r
}

fn data<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    sps: &mut Sps,
    id: &mut Option<u8>,
) -> Result<(), BitError> {
    let profile = sat8(s.u("profile_idc", 8)?);
    // Le nom du profil dépend des drapeaux qui suivent : lus d'avance, sans rien consommer.
    let ahead = sat8(s.bits.clone().u(8).unwrap_or(0));
    if let Some(i) = labels::profile(profile, ahead) {
        s.interp(i);
    }
    sps.profile_idc = profile;
    let mut flags = 0u8;
    for (k, name) in CONSTRAINT_FLAGS.iter().enumerate() {
        if s.flag(name)? {
            flags |= 0x80 >> k;
        }
    }
    let reserved = s.u("reserved_zero_2bits", 2)?;
    if reserved != 0 {
        s.fault(
            &rules::SPS_RESERVED_ZERO,
            i64::try_from(reserved).unwrap_or(0),
        );
    }
    sps.constraint_flags = flags | sat8(reserved);
    let level = sat8(s.u("level_idc", 8)?);
    s.interp(labels::level(level, profile, flags));
    sps.level_idc = level;
    let raw_id = s.ue("seq_parameter_set_id")?;
    if raw_id > 31 {
        return s.stop(&rules::SPS_ID, i64::from(raw_id));
    }
    *id = Some(sat8(raw_id));
    if CHROMA_PROFILES.contains(&profile) {
        chroma_fields(s, sps)?;
    } else {
        // Implicites (§7.4.2.1.1) : 4:2:0, 8 bits.
        sps.chroma_ok = true;
    }
    let fn_bits = s.ue("log2_max_frame_num_minus4")?;
    if fn_bits > 12 {
        return s.stop(&rules::SPS_FRAME_NUM_BITS, i64::from(fn_bits));
    }
    sps.log2_max_frame_num = sat8(fn_bits + 4);
    let poc_type = s.ue("pic_order_cnt_type")?;
    sps.poc = match poc_type {
        0 => {
            let lsb = s.ue("log2_max_pic_order_cnt_lsb_minus4")?;
            if lsb > 12 {
                return s.stop(&rules::SPS_POC_LSB_BITS, i64::from(lsb));
            }
            PocParams::Type0 {
                log2_max_lsb: sat8(lsb + 4),
            }
        }
        1 => poc_type1(s)?,
        2 => PocParams::Type2,
        _ => return s.stop(&rules::SPS_POC_TYPE, i64::from(poc_type)),
    };
    let refs = s.ue("max_num_ref_frames")?;
    if refs > 16 {
        s.fault(&rules::SPS_REF_FRAMES, i64::from(refs));
    }
    sps.max_num_ref_frames = sat8(refs);
    sps.gaps_in_frame_num_allowed = s.flag("gaps_in_frame_num_value_allowed_flag")?;
    sps.width_mbs = s.ue("pic_width_in_mbs_minus1")?.saturating_add(1);
    sps.height_map_units = s.ue("pic_height_in_map_units_minus1")?.saturating_add(1);
    sps.frame_mbs_only = s.flag("frame_mbs_only_flag")?;
    if !sps.frame_mbs_only {
        sps.mbaff = s.flag("mb_adaptive_frame_field_flag")?;
    }
    sps.direct_8x8_inference = Some(s.flag("direct_8x8_inference_flag")?);
    if s.flag("frame_cropping_flag")? {
        for (k, name) in [
            "frame_crop_left_offset",
            "frame_crop_right_offset",
            "frame_crop_top_offset",
            "frame_crop_bottom_offset",
        ]
        .into_iter()
        .enumerate()
        {
            sps.crop[k] = s.ue(name)?;
        }
        check_crop(s, sps);
    }
    if let Some((width, height)) = display_size(sps) {
        s.interp(cropped_size(width, height));
    }
    sps.core_ok = true;
    let vui = s.flag("vui_parameters_present_flag")?;
    sps.vui_known = true;
    if vui {
        vui::read(s, &mut sps.vui)?;
    }
    Ok(())
}

/// Champs des profils de `CHROMA_PROFILES` : format de chrominance, profondeurs de bits,
/// listes de mise à l'échelle.
fn chroma_fields<R: Recorder>(s: &mut Syntax<'_, '_, R>, sps: &mut Sps) -> Result<(), BitError> {
    let chroma = s.ue("chroma_format_idc")?;
    if let Some(i) = labels::chroma_format(chroma) {
        s.interp(i);
    }
    if chroma > 3 {
        return s.stop(&rules::SPS_CHROMA_FORMAT, i64::from(chroma));
    }
    sps.chroma_format_idc = sat8(chroma);
    if chroma == 3 {
        sps.separate_colour_plane = s.flag("separate_colour_plane_flag")?;
    }
    for (name, out) in [
        ("bit_depth_luma_minus8", &mut sps.bit_depth_luma),
        ("bit_depth_chroma_minus8", &mut sps.bit_depth_chroma),
    ] {
        let d = s.ue(name)?;
        if d > 6 {
            s.fault(&rules::SPS_BIT_DEPTH, i64::from(d));
        }
        *out = sat8(d.saturating_add(8));
    }
    sps.chroma_ok = true;
    s.flag("qpprime_y_zero_transform_bypass_flag")?;
    if s.flag("seq_scaling_matrix_present_flag")? {
        let count = if chroma == 3 { 12 } else { 8 };
        scaling_lists(s, "seq_scaling_list_present_flag", count)?;
    }
    Ok(())
}

fn poc_type1<R: Recorder>(s: &mut Syntax<'_, '_, R>) -> Result<PocParams, BitError> {
    let delta_always_zero = s.flag("delta_pic_order_always_zero_flag")?;
    let offset_for_non_ref_pic = s.se("offset_for_non_ref_pic")?;
    let offset_for_top_to_bottom_field = s.se("offset_for_top_to_bottom_field")?;
    let n = s.ue("num_ref_frames_in_pic_order_cnt_cycle")?;
    if n > 255 {
        return s.stop(&rules::SPS_POC_CYCLE, i64::from(n));
    }
    let mut offset_for_ref_frame = Vec::with_capacity(n as usize);
    for i in 0..n {
        offset_for_ref_frame.push(s.at(&[i]).se("offset_for_ref_frame")?);
    }
    Ok(PocParams::Type1 {
        delta_always_zero,
        offset_for_non_ref_pic,
        offset_for_top_to_bottom_field,
        offset_for_ref_frame,
    })
}

/// `CropUnitX` et `CropUnitY` (§7.4.2.1.1, table 6-1 ; 4:0:0 et plans séparés : 1 et 1), puis la
/// taille codée.
fn crop_units(sps: &Sps) -> ([u64; 2], [u64; 2]) {
    let chroma_array_type = if sps.separate_colour_plane {
        0
    } else {
        sps.chroma_format_idc
    };
    let (unit_x, sub_h) = match chroma_array_type {
        1 => (2, 2),
        2 => (2, 1),
        _ => (1, 1),
    };
    let fields = 2 - u64::from(sps.frame_mbs_only);
    (
        [unit_x, sub_h * fields],
        [
            16 * u64::from(sps.width_mbs),
            16 * u64::from(sps.height_map_units) * fields,
        ],
    )
}

/// Taille après rognage (équations 7-19 à 7-22) ; `None` sans rognage, ou si le rognage ne
/// laisse rien de l'image.
fn display_size(sps: &Sps) -> Option<(u64, u64)> {
    if sps.crop == [0; 4] {
        return None;
    }
    let ([unit_x, unit_y], [width, height]) = crop_units(sps);
    let [left, right, top, bottom] = sps.crop.map(u64::from);
    let width = width.checked_sub(unit_x * (left + right))?;
    let height = height.checked_sub(unit_y * (top + bottom))?;
    (width > 0 && height > 0).then_some((width, height))
}

/// Rognage plus grand que l'image (§7.4.2.1.1, équations 7-19 à 7-22) : une faute au plus,
/// sur `frame_crop_bottom_offset`.
fn check_crop<R: Recorder>(s: &mut Syntax<'_, '_, R>, sps: &Sps) {
    let ([unit_x, unit_y], [width, height]) = crop_units(sps);
    let [left, right, top, bottom] = sps.crop.map(u64::from);
    let sum = if unit_x * (left + right) >= width {
        left + right
    } else if unit_y * (top + bottom) >= height {
        top + bottom
    } else {
        return;
    };
    s.fault(&rules::SPS_CROP, i64::try_from(sum).unwrap_or(i64::MAX));
}

/// `count` drapeaux `flag[i]`, chacun suivi de sa liste `scaling_list[i]` s'il vaut 1.
pub(crate) fn scaling_lists<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    flag: &'static str,
    count: u32,
) -> Result<(), BitError> {
    for i in 0..count {
        if s.at(&[i]).flag(flag)? {
            let size = if i < 6 { 16 } else { 64 };
            s.at(&[i])
                .group("scaling_list", |s| scaling_list(s, size))?;
        }
    }
    Ok(())
}

/// `scaling_list` : la lecture s'arrête quand `nextScale` vaut 0.
fn scaling_list<R: Recorder>(s: &mut Syntax<'_, '_, R>, size: u32) -> Result<(), BitError> {
    let mut last = 8i64;
    for j in 0..size {
        let d = s.at(&[j]).se("delta_scale")?;
        let next = (last + i64::from(d) + 256).rem_euclid(256);
        if next == 0 {
            break;
        }
        last = next;
    }
    Ok(())
}
