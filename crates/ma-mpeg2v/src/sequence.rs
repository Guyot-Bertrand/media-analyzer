//! En-tête de séquence (§6.2.2.1), extensions (§6.2.2.2.1 : séquence, affichage,
//! échelonnabilité ; §6.2.3.2 : matrices de quantification ; l'extension de codage d'image est
//! dans `picture`), extensions listées sans détail, fin de séquence.

use crate::{Baseline, Context, Place, Sequence, Unit, labels, picture, rules, sat8, sat16, tail};
use ma_bits::labels::{
    bit_rate, bit_size, colour_primaries, cropped_size, matrix_coefficients,
    transfer_characteristics,
};
use ma_bits::{BitError, Recorder, Rule, Syntax};
use ma_core::Interp;

/// `marker_bit` : faute `rule` (variante de clause de l'emplacement) s'il vaut 0.
pub(crate) fn marker<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    rule: &'static Rule,
) -> Result<(), BitError> {
    if !s.flag("marker_bit")? {
        s.fault(rule, 0);
    }
    Ok(())
}

/// Matrice de quantification de 64 octets (`name[i]`), précédée de son drapeau `load`.
fn matrix<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    load: &'static str,
    name: &'static str,
) -> Result<(), BitError> {
    if s.flag(load)? {
        for i in 0..64 {
            s.at(&[i]).u(name, 8)?;
        }
    }
    Ok(())
}

/// Champ comparé d'un en-tête à l'autre : lu, gardé avec sa position.
fn kept<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    base: &mut Baseline,
    k: usize,
    name: &'static str,
    n: u32,
) -> Result<u32, BitError> {
    let at = s.bits.bit_pos();
    let v = u32::try_from(s.u(name, n)?).unwrap_or(u32::MAX);
    base[k] = (at, v);
    Ok(v)
}

/// `sequence_header` : remplace la séquence en vigueur, même lu en partie.
pub(crate) fn sequence_header<R: Recorder>(
    ctx: &mut Context,
    s: &mut Syntax<'_, '_, R>,
    out: &mut Unit,
) -> Result<(), BitError> {
    *out = Unit::SequenceHeader;
    // MPEG-1 en vigueur : `aspect_ratio_information` est le `pel_aspect_ratio` de 11172-2.
    // Les codes 5 à 14 ne sont jugés que si une séquence MPEG-2 est en vigueur : sans séquence,
    // la norme du flux n'est pas encore connue (un flux MPEG-2 fautif l'est au 2e en-tête).
    let mpeg1 = ctx.seq.is_some_and(|q| q.mpeg1);
    let mpeg2 = ctx.seq.is_some_and(|q| !q.mpeg1);
    let mut seq = Sequence {
        mpeg1: true,
        ..Sequence::default()
    };
    ctx.data_partitioning = false;
    ctx.place = Place::AfterSeqHeader;
    let r = s.group("sequence_header", |s| {
        s.u("sequence_header_code", 8)?;
        let mut base: Baseline = [(0, 0); 7];
        for (k, name) in [(0, "horizontal_size_value"), (1, "vertical_size_value")] {
            let v = kept(s, &mut base, k, name, 12)?;
            if v == 0 {
                s.fault(&rules::SEQ_SIZE, 0);
            }
            if k == 0 {
                seq.horizontal_size = v;
            } else {
                seq.vertical_size = v;
            }
        }
        let ar = sat8(kept(s, &mut base, 2, "aspect_ratio_information", 4)?);
        seq.aspect_ratio_information = ar;
        if !mpeg1 || ar == 1 {
            s.interp(labels::aspect_ratio_interp(ar));
        }
        if ar == 0 || ar == 15 || (mpeg2 && ar >= 5) {
            s.fault(&rules::ASPECT_RATIO, i64::from(ar));
        }
        let fr = sat8(kept(s, &mut base, 3, "frame_rate_code", 4)?);
        seq.frame_rate_code = fr;
        s.interp(labels::frame_rate_interp(fr));
        if fr == 0 || fr >= 9 {
            s.fault(&rules::FRAME_RATE, i64::from(fr));
        }
        seq.bit_rate = kept(s, &mut base, 4, "bit_rate_value", 18)?;
        marker(s, &rules::MARKER_BIT)?;
        // 10 bits, puis 8 bits de poids fort dans l'extension, en unités de 2^14 bits.
        seq.vbv_buffer_size = kept(s, &mut base, 5, "vbv_buffer_size_value", 10)? << 14;
        kept(s, &mut base, 6, "constrained_parameters_flag", 1)?;
        changed(ctx, s, base);
        matrix(s, "load_intra_quantiser_matrix", "intra_quantiser_matrix")?;
        matrix(
            s,
            "load_non_intra_quantiser_matrix",
            "non_intra_quantiser_matrix",
        )?;
        tail(s)
    });
    ctx.seq = Some(seq);
    r
}

/// §6.1.1.6 : un en-tête répété garde ses valeurs (matrices mises à part) jusqu'à
/// `sequence_end_code` ; faute sur le premier champ qui diffère. Le nouvel en-tête devient la
/// référence.
fn changed<R: Recorder>(ctx: &mut Context, s: &mut Syntax<'_, '_, R>, base: Baseline) {
    if let Some(old) = ctx.baseline
        && let Some(&(at, v)) = base
            .iter()
            .zip(old)
            .find(|(n, o)| n.1 != o.1)
            .map(|(n, _)| n)
    {
        s.fault_at(&rules::SEQ_CHANGED, i64::from(v), at);
    }
    ctx.baseline = Some(base);
}

/// Nom du groupe racine d'une extension (table 6-2).
fn extension_name(id: Option<u8>) -> &'static str {
    match id {
        Some(1) => "sequence_extension",
        Some(2) => "sequence_display_extension",
        Some(3) => "quant_matrix_extension",
        Some(4) => "copyright_extension",
        Some(5) => "sequence_scalable_extension",
        Some(7) => "picture_display_extension",
        Some(8) => "picture_coding_extension",
        Some(9) => "picture_spatial_scalable_extension",
        Some(10) => "picture_temporal_scalable_extension",
        Some(11) => "camera_parameters_extension",
        Some(12) => "itu_t_extension",
        _ => "extension_data",
    }
}

/// Place admise d'une extension (§6.2.2.2, §6.2.3) ; `None` pour un identifiant réservé.
fn admitted(id: u8, place: Place) -> Option<bool> {
    Some(match id {
        1 => place == Place::AfterSeqHeader,
        2 | 5 => place == Place::SeqExt,
        8 => place == Place::AfterPicHeader,
        3 | 4 | 7 | 9..=12 => place == Place::PicExt,
        _ => return None,
    })
}

/// Extension (code B5) : `id` est l'identifiant lu d'avance (absent si l'unité n'a qu'un
/// octet), qui donne le nom du groupe racine.
pub(crate) fn extension<R: Recorder>(
    ctx: &mut Context,
    s: &mut Syntax<'_, '_, R>,
    id: Option<u8>,
    out: &mut Unit,
) -> Result<(), BitError> {
    *out = Unit::OtherExtension {
        id: id.unwrap_or(0),
    };
    s.group(extension_name(id), |s| {
        s.u("extension_start_code", 8)?;
        let id = sat8(s.u("extension_start_code_identifier", 4)?);
        match admitted(id, ctx.place) {
            None => s.fault(&rules::EXTENSION_ID, i64::from(id)),
            Some(false) if ctx.place != Place::Unknown => {
                s.fault(&rules::EXTENSION_PLACE, i64::from(id));
            }
            Some(_) => {}
        }
        match id {
            1 => {
                *out = Unit::SequenceExtension;
                ctx.place = Place::SeqExt;
                sequence_extension(ctx, s)
            }
            2 => {
                *out = Unit::SequenceDisplayExtension;
                display_extension(ctx, s)
            }
            3 => {
                *out = Unit::QuantMatrixExtension;
                matrix(s, "load_intra_quantiser_matrix", "intra_quantiser_matrix")?;
                matrix(
                    s,
                    "load_non_intra_quantiser_matrix",
                    "non_intra_quantiser_matrix",
                )?;
                matrix(
                    s,
                    "load_chroma_intra_quantiser_matrix",
                    "chroma_intra_quantiser_matrix",
                )?;
                matrix(
                    s,
                    "load_chroma_non_intra_quantiser_matrix",
                    "chroma_non_intra_quantiser_matrix",
                )?;
                tail(s)
            }
            8 => {
                ctx.place = Place::PicExt;
                picture::coding_extension(ctx, s, out)
            }
            5 => {
                // §6.2.2.5 : seul le mode est lu ; la partition des données (mode 0) ajoute
                // `priority_breakpoint` aux tranches.
                let mode = s.u("scalable_mode", 2)?;
                ctx.data_partitioning = mode == 0;
                s.u("layer_id", 4)?;
                opaque_rest(s)
            }
            _ => opaque_rest(s),
        }
    })
}

/// Charge non détaillée : feuille opaque `extension_data` jusqu'à la fin de l'unité.
fn opaque_rest<R: Recorder>(s: &mut Syntax<'_, '_, R>) -> Result<(), BitError> {
    let n = s.bits.bits_left();
    if n > 0 {
        s.opaque("extension_data", n)?;
    }
    Ok(())
}

/// Met à jour la séquence en vigueur, s'il y en a une.
fn update(ctx: &mut Context, f: impl FnOnce(&mut Sequence)) {
    if let Some(q) = ctx.seq.as_mut() {
        f(q);
    }
}

/// `sequence_extension` (§6.2.2.3) après l'identifiant.
fn sequence_extension<R: Recorder>(
    ctx: &mut Context,
    s: &mut Syntax<'_, '_, R>,
) -> Result<(), BitError> {
    update(ctx, |q| q.mpeg1 = false);
    let pl = sat8(s.u("profile_and_level_indication", 8)?);
    s.interp(labels::profile_and_level_interp(pl));
    if labels::profile_and_level(pl).is_none() {
        s.fault(&rules::PROFILE_LEVEL, i64::from(pl));
    }
    update(ctx, |q| q.profile_and_level = Some(pl));
    let progressive = s.flag("progressive_sequence")?;
    update(ctx, |q| q.progressive_sequence = Some(progressive));
    let chroma = sat8(s.u("chroma_format", 2)?);
    s.interp(labels::chroma_format(chroma));
    if chroma == 0 {
        s.fault(&rules::CHROMA_FORMAT, 0);
    }
    update(ctx, |q| q.chroma_format = Some(chroma));
    let h_ext = u32::try_from(s.u("horizontal_size_extension", 2)?).unwrap_or(0);
    let v_ext = u32::try_from(s.u("vertical_size_extension", 2)?).unwrap_or(0);
    update(ctx, |q| {
        q.horizontal_size = (h_ext << 12) | (q.horizontal_size & 0xFFF);
        q.vertical_size = (v_ext << 12) | (q.vertical_size & 0xFFF);
    });
    let br = u32::try_from(s.u("bit_rate_extension", 12)?).unwrap_or(0);
    update(ctx, |q| q.bit_rate = (br << 18) | (q.bit_rate & 0x3_FFFF));
    // Débit complet, en unités de 400 bits/s.
    if let Some(q) = ctx.seq.as_ref() {
        s.interp(bit_rate(u64::from(q.bit_rate) * 400));
    }
    marker(s, &rules::MARKER_BIT_SEQ_EXT)?;
    let vbv = u32::try_from(s.u("vbv_buffer_size_extension", 8)?).unwrap_or(0);
    update(ctx, |q| {
        q.vbv_buffer_size = (vbv << 24) | (q.vbv_buffer_size & 0xFF_FFFF);
    });
    // Taille complète du tampon, déjà en bits.
    if let Some(q) = ctx.seq.as_ref() {
        s.interp(bit_size(u64::from(q.vbv_buffer_size)));
    }
    let low_delay = s.flag("low_delay")?;
    update(ctx, |q| q.low_delay = Some(low_delay));
    let rate_n = sat8(s.u("frame_rate_extension_n", 2)?);
    let rate_d = sat8(s.u("frame_rate_extension_d", 5)?);
    update(ctx, |q| q.frame_rate_ext = (rate_n, rate_d));
    tail(s)
}

/// `sequence_display_extension` (§6.2.2.4) après l'identifiant.
fn display_extension<R: Recorder>(
    ctx: &mut Context,
    s: &mut Syntax<'_, '_, R>,
) -> Result<(), BitError> {
    let f = sat8(s.u("video_format", 3)?);
    s.interp(labels::video_format(f));
    let mut colours = [None; 3];
    if s.flag("colour_description")? {
        type Table = fn(u8) -> Interp;
        let fields: [(&'static str, Table); 3] = [
            ("colour_primaries", colour_primaries),
            ("transfer_characteristics", transfer_characteristics),
            ("matrix_coefficients", matrix_coefficients),
        ];
        for (out, (name, table)) in colours.iter_mut().zip(fields) {
            let code = sat8(s.u(name, 8)?);
            s.interp(table(code));
            *out = Some(code);
        }
    }
    update(ctx, |q| {
        q.video_format = Some(f);
        [
            q.colour_primaries,
            q.transfer_characteristics,
            q.matrix_coefficients,
        ] = colours;
    });
    let w = sat16(s.u("display_horizontal_size", 14)?);
    marker(s, &rules::MARKER_BIT_DISPLAY)?;
    let h = sat16(s.u("display_vertical_size", 14)?);
    s.interp(cropped_size(u64::from(w), u64::from(h)));
    update(ctx, |q| q.display_size = Some((w, h)));
    tail(s)
}

/// `sequence_end_code` : la séquence suivante peut différer ; aucune place d'extension.
pub(crate) fn sequence_end<R: Recorder>(
    ctx: &mut Context,
    s: &mut Syntax<'_, '_, R>,
    out: &mut Unit,
) -> Result<(), BitError> {
    *out = Unit::SequenceEnd;
    ctx.baseline = None;
    ctx.place = Place::Unknown;
    s.group("sequence_end", |s| {
        s.u("sequence_end_code", 8)?;
        tail(s)
    })
}
