//! `profile_tier_level` (§7.3.3) : profil général et profils et niveaux des sous-couches.

use crate::{Ptl, labels, sat8, sat16};
use ma_bits::{BitError, Recorder, Syntax};

/// Noms des éléments d'un profil : général (`general_*`) ou de sous-couche (`sub_layer_*`).
struct Names {
    profile_space: &'static str,
    tier: &'static str,
    profile_idc: &'static str,
    compatibility: &'static str,
    progressive: &'static str,
    interlaced: &'static str,
    non_packed: &'static str,
    frame_only: &'static str,
    /// `max_12bit` … `lower_bit_rate`, dans l'ordre de la syntaxe.
    range: [&'static str; 9],
    max_14bit: &'static str,
    zero_33: &'static str,
    zero_34: &'static str,
    zero_7: &'static str,
    one_picture_only: &'static str,
    zero_35: &'static str,
    zero_43: &'static str,
    inbld: &'static str,
    zero_bit: &'static str,
}

const GENERAL: Names = Names {
    profile_space: "general_profile_space",
    tier: "general_tier_flag",
    profile_idc: "general_profile_idc",
    compatibility: "general_profile_compatibility_flag",
    progressive: "general_progressive_source_flag",
    interlaced: "general_interlaced_source_flag",
    non_packed: "general_non_packed_constraint_flag",
    frame_only: "general_frame_only_constraint_flag",
    range: [
        "general_max_12bit_constraint_flag",
        "general_max_10bit_constraint_flag",
        "general_max_8bit_constraint_flag",
        "general_max_422chroma_constraint_flag",
        "general_max_420chroma_constraint_flag",
        "general_max_monochrome_constraint_flag",
        "general_intra_constraint_flag",
        "general_one_picture_only_constraint_flag",
        "general_lower_bit_rate_constraint_flag",
    ],
    max_14bit: "general_max_14bit_constraint_flag",
    zero_33: "general_reserved_zero_33bits",
    zero_34: "general_reserved_zero_34bits",
    zero_7: "general_reserved_zero_7bits",
    one_picture_only: "general_one_picture_only_constraint_flag",
    zero_35: "general_reserved_zero_35bits",
    zero_43: "general_reserved_zero_43bits",
    inbld: "general_inbld_flag",
    zero_bit: "general_reserved_zero_bit",
};

const SUB_LAYER: Names = Names {
    profile_space: "sub_layer_profile_space",
    tier: "sub_layer_tier_flag",
    profile_idc: "sub_layer_profile_idc",
    compatibility: "sub_layer_profile_compatibility_flag",
    progressive: "sub_layer_progressive_source_flag",
    interlaced: "sub_layer_interlaced_source_flag",
    non_packed: "sub_layer_non_packed_constraint_flag",
    frame_only: "sub_layer_frame_only_constraint_flag",
    range: [
        "sub_layer_max_12bit_constraint_flag",
        "sub_layer_max_10bit_constraint_flag",
        "sub_layer_max_8bit_constraint_flag",
        "sub_layer_max_422chroma_constraint_flag",
        "sub_layer_max_420chroma_constraint_flag",
        "sub_layer_max_monochrome_constraint_flag",
        "sub_layer_intra_constraint_flag",
        "sub_layer_one_picture_only_constraint_flag",
        "sub_layer_lower_bit_rate_constraint_flag",
    ],
    max_14bit: "sub_layer_max_14bit_constraint_flag",
    zero_33: "sub_layer_reserved_zero_33bits",
    zero_34: "sub_layer_reserved_zero_34bits",
    zero_7: "sub_layer_reserved_zero_7bits",
    one_picture_only: "sub_layer_one_picture_only_constraint_flag",
    zero_35: "sub_layer_reserved_zero_35bits",
    zero_43: "sub_layer_reserved_zero_43bits",
    inbld: "sub_layer_inbld_flag",
    zero_bit: "sub_layer_reserved_zero_bit",
};

/// Lit `profile_tier_level( 1, max_sub_minus1 )` dans son groupe ; `max_sub_minus1` ≤ 6
/// (contrôlé par l'appelant).
pub(crate) fn read<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    max_sub_minus1: u8,
    out: &mut Ptl,
) -> Result<(), BitError> {
    s.group("profile_tier_level", |s| body(s, max_sub_minus1, out))
}

fn body<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    max_sub_minus1: u8,
    out: &mut Ptl,
) -> Result<(), BitError> {
    profile(s, &GENERAL, &[], out)?;
    out.level_idc = sat8(s.u("general_level_idc", 8)?);
    s.interp(labels::level(out.level_idc));
    let n = u32::from(max_sub_minus1);
    let mut present = [(false, false); 7];
    for (i, p) in (0..n).zip(present.iter_mut()) {
        p.0 = s.at(&[i]).flag("sub_layer_profile_present_flag")?;
        p.1 = s.at(&[i]).flag("sub_layer_level_present_flag")?;
    }
    if n > 0 {
        for _ in n..8 {
            s.u("reserved_zero_2bits", 2)?;
        }
    }
    for (i, &(prof, level)) in (0..n).zip(present.iter()) {
        if prof {
            profile(s, &SUB_LAYER, &[i], &mut Ptl::default())?;
        }
        if level {
            let l = sat8(s.at(&[i]).u("sub_layer_level_idc", 8)?);
            s.interp(labels::level(l));
        }
    }
    Ok(())
}

/// Profil (général ou d'une sous-couche `idx`) : espace, palier, `profile_idc`, drapeaux de
/// compatibilité et de contrainte.
fn profile<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    n: &Names,
    idx: &[u32],
    out: &mut Ptl,
) -> Result<(), BitError> {
    out.profile_space = sat8(s.at(idx).u(n.profile_space, 2)?);
    out.tier = s.at(idx).flag(n.tier)?;
    s.interp(labels::tier(out.tier));
    let idc = sat8(s.at(idx).u(n.profile_idc, 5)?);
    // Le nom d'un profil d'extension de plage dépend des drapeaux de contrainte, 36 bits plus
    // loin : lus d'avance, sans rien consommer.
    let mut ahead = s.bits.clone();
    let flags = ahead.skip(36).and_then(|()| ahead.u(9)).unwrap_or(0);
    if let Some(i) = labels::profile(idc, sat8(flags >> 1), flags & 1 == 1) {
        s.interp(i);
    }
    out.profile_idc = idc;
    out.constraint_flags = sat16(flags);
    let mut compat = 0u32;
    // Indices [ i ][ j ] sans allocation (idx : 0 ou 1 indice).
    let mut k = [0u32; 2];
    let len = idx.len().min(1);
    k[..len].copy_from_slice(&idx[..len]);
    for j in 0..32 {
        k[len] = j;
        if s.at(&k[..=len]).flag(n.compatibility)? {
            compat |= 1 << (31 - j);
        }
    }
    out.compatibility = compat;
    out.progressive_source = s.at(idx).flag(n.progressive)?;
    out.interlaced_source = s.at(idx).flag(n.interlaced)?;
    s.at(idx).flag(n.non_packed)?;
    out.frame_only = s.at(idx).flag(n.frame_only)?;
    // profile_compatible( x ) : profile_idc = x, ou drapeau de compatibilité x.
    let compatible = |x: &[u8]| x.iter().any(|&x| idc == x || compat & (1 << (31 - x)) != 0);
    if compatible(&[4, 5, 6, 7, 8, 9, 10, 11]) {
        for name in n.range {
            s.at(idx).flag(name)?;
        }
        if compatible(&[5, 9, 10, 11]) {
            s.at(idx).flag(n.max_14bit)?;
            s.at(idx).u(n.zero_33, 33)?;
        } else {
            s.at(idx).u(n.zero_34, 34)?;
        }
    } else if compatible(&[2]) {
        s.at(idx).u(n.zero_7, 7)?;
        s.at(idx).flag(n.one_picture_only)?;
        s.at(idx).u(n.zero_35, 35)?;
    } else {
        s.at(idx).u(n.zero_43, 43)?;
    }
    if compatible(&[1, 2, 3, 4, 5, 9, 11]) {
        s.at(idx).flag(n.inbld)?;
    } else {
        s.at(idx).u(n.zero_bit, 1)?;
    }
    Ok(())
}
