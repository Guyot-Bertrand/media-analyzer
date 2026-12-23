//! Entrées d'échantillon et leurs boîtes : entrées visuelles, audio et de base, configurations
//! (`avcC`, `hvcC`, `esds` par `config.rs` ; `av1C`, `vpcC`, `dvcC`/`dvvC`, `dac3`, `dOps`),
//! couleur et géométrie (`colr`, `pasp`, `clap`, `fiel`, `mdcv`, `clli`), débit (`btrt`).

use std::ops::Range;

use super::{Dec, FieldValue, Out, Reader, page_of, u};
use crate::config::{parse_avcc, parse_esds, parse_hvcc};
use crate::header::FourCc;
use crate::sample_entry::audio_fields;

pub(super) fn decoder(kind: FourCc) -> Option<Dec> {
    Some(match &kind {
        b"avcC" => avcc,
        b"hvcC" => hvcc,
        b"esds" => esds,
        b"colr" => colr,
        b"pasp" => pasp,
        b"clap" => clap,
        b"btrt" => btrt,
        b"fiel" => fiel,
        b"mdcv" => mdcv,
        b"clli" => clli,
        b"dvcC" | b"dvvC" => dvcc,
        b"av1C" => av1c,
        b"vpcC" => vpcc,
        b"dac3" => dac3,
        b"dOps" => dops,
        _ => return None,
    })
}

/// Entrée de base (`SampleEntry`) : `data_reference_index`.
pub(super) fn base_entry(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    r.skip(6)?;
    out.u("data_reference_index", r.u16()?);
    Some(())
}

/// Entrée de piste de code temporel `QuickTime` (`tmcd`) : drapeaux, échelle, durée d'une
/// image, images par seconde.
pub(super) fn tmcd_entry(r: &mut Reader<'_>, out: &mut Out, p: &Range<u64>) -> Option<()> {
    base_entry(r, out, p)?;
    r.skip(4)?;
    out.u("timecode_flags", r.u32()?);
    out.u("timescale", r.u32()?);
    out.u("frame_duration", r.u32()?);
    out.u("number_of_frames", r.u8()?);
    Some(())
}

/// Entrée visuelle (`VisualSampleEntry`, 78 octets avant les boîtes filles).
pub(super) fn visual_entry(r: &mut Reader<'_>, out: &mut Out, p: &Range<u64>) -> Option<()> {
    base_entry(r, out, p)?;
    r.skip(16)?;
    out.u("width", r.u16()?);
    out.u("height", r.u16()?);
    out.u("horiz_resolution", r.u32()?);
    out.u("vert_resolution", r.u32()?);
    r.skip(4)?;
    out.u("frame_count", r.u16()?);
    let name = r.bytes(32)?;
    let n = usize::from(name[0]).min(31);
    out.t("compressor_name", super::text_of(&name[1..=n]));
    out.u("depth", r.u16()?);
    Some(())
}

/// Entrée audio (`AudioSampleEntry`, descriptions de son `QuickTime` v1 et v2) par la lecture de
/// `sample_entry.rs`.
pub(super) fn audio_entry(r: &mut Reader<'_>, out: &mut Out, p: &Range<u64>) -> Option<()> {
    base_entry(r, out, p)?;
    r.seek(0);
    let n = r.avail().min(64);
    let b = r.bytes(usize::try_from(n).ok()?)?;
    if b.len() < 28 {
        return None;
    }
    let a = audio_fields(&b);
    out.u("entry_version", a.version);
    out.u("channel_count", a.channels);
    if a.version < 2 {
        out.u("sample_size", a.sample_size);
    }
    out.u("sample_rate", a.rate);
    if a.version == 1 {
        out.u("bytes_per_frame", a.bytes_per_frame);
    }
    Some(())
}

/// Lignes de la page `page` parmi `rows`.
fn paged(out: &mut Out, columns: &[&'static str], rows: Vec<Vec<FieldValue>>, page: &Range<u64>) {
    out.table(columns, rows.len() as u64);
    let p = page_of(page, rows.len() as u64);
    for row in rows
        .into_iter()
        .skip(super::idx(p.start))
        .take(super::idx(p.end - p.start))
    {
        out.row(row);
    }
}

fn nal(n: &[u8]) -> FieldValue {
    FieldValue::Bytes {
        len: n.len() as u64,
        head: n[..n.len().min(super::BYTES_HEAD)].to_vec(),
    }
}

fn avcc(r: &mut Reader<'_>, out: &mut Out, page: &Range<u64>) -> Option<()> {
    let b = super::meta::small(r)?;
    let (cfg, capped) = parse_avcc(&b, r.limits.max_parameter_sets)?;
    r.cut |= capped;
    out.u("configuration_version", b[0]);
    out.u("avc_profile_indication", cfg.profile);
    out.u("profile_compatibility", cfg.compat);
    out.u("avc_level_indication", cfg.level);
    out.u("length_size", cfg.length_size);
    let mut rows = Vec::new();
    for (set, list) in [
        ("sps", &cfg.sps),
        ("pps", &cfg.pps),
        ("sps_ext", &cfg.sps_ext),
    ] {
        for n in list {
            rows.push(vec![
                FieldValue::Text(set.into()),
                u(n.len() as u64),
                nal(n),
            ]);
        }
    }
    paged(out, &["set", "length", "nal_unit"], rows, page);
    Some(())
}

fn hvcc(r: &mut Reader<'_>, out: &mut Out, page: &Range<u64>) -> Option<()> {
    let b = super::meta::small(r)?;
    let (cfg, capped) = parse_hvcc(&b, r.limits.max_parameter_sets)?;
    r.cut |= capped;
    out.u("configuration_version", b[0]);
    out.u("general_profile_space", cfg.profile_space);
    out.b("general_tier_flag", cfg.tier);
    out.u("general_profile_idc", cfg.profile);
    out.u("general_level_idc", cfg.level);
    out.u("length_size", cfg.length_size);
    let mut rows = Vec::new();
    for (kind, list) in &cfg.arrays {
        for n in list {
            rows.push(vec![u(*kind), u(n.len() as u64), nal(n)]);
        }
    }
    paged(out, &["nal_unit_type", "length", "nal_unit"], rows, page);
    Some(())
}

fn esds(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    let b = super::meta::small(r)?;
    super::meta::version_flags(&b, out)?;
    let info = parse_esds(&b)?;
    out.u("object_type_indication", info.oti);
    if let Some((aot, rate, ch)) = info.asc {
        out.u("audio_object_type", aot);
        out.u("sampling_frequency", rate);
        out.u("channel_configuration", ch);
    }
    Some(())
}

fn colr(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    let kind = r.fourcc()?;
    out.k("colour_type", kind);
    match &kind {
        b"nclx" | b"nclc" => {
            out.u("colour_primaries", r.u16()?);
            out.u("transfer_characteristics", r.u16()?);
            out.u("matrix_coefficients", r.u16()?);
            if &kind == b"nclx" {
                out.b("full_range_flag", r.u8()? & 0x80 != 0);
            }
        }
        b"rICC" | b"prof" => out.push("icc_profile", r.data_rest()),
        _ => out.push("data", r.data_rest()),
    }
    Some(())
}

fn pasp(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    out.u("h_spacing", r.u32()?);
    out.u("v_spacing", r.u32()?);
    Some(())
}

fn clap(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    out.u("clean_aperture_width_n", r.u32()?);
    out.u("clean_aperture_width_d", r.u32()?);
    out.u("clean_aperture_height_n", r.u32()?);
    out.u("clean_aperture_height_d", r.u32()?);
    out.i("horiz_off_n", r.i32()?);
    out.u("horiz_off_d", r.u32()?);
    out.i("vert_off_n", r.i32()?);
    out.u("vert_off_d", r.u32()?);
    Some(())
}

fn btrt(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    out.u("buffer_size_db", r.u32()?);
    out.u("max_bitrate", r.u32()?);
    out.u("avg_bitrate", r.u32()?);
    Some(())
}

/// `fiel` (`QuickTime`, MJ2) : nombre de trames et ordre.
fn fiel(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    out.u("fields", r.u8()?);
    out.u("detail", r.u8()?);
    Some(())
}

fn mdcv(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    for name in [
        "display_primaries_x_0",
        "display_primaries_y_0",
        "display_primaries_x_1",
        "display_primaries_y_1",
        "display_primaries_x_2",
        "display_primaries_y_2",
        "white_point_x",
        "white_point_y",
    ] {
        out.u(name, r.u16()?);
    }
    out.u("max_display_mastering_luminance", r.u32()?);
    out.u("min_display_mastering_luminance", r.u32()?);
    Some(())
}

fn clli(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    out.u("max_content_light_level", r.u16()?);
    out.u("max_pic_average_light_level", r.u16()?);
    Some(())
}

/// `dvcC`, `dvvC` : `DOVIDecoderConfigurationRecord`.
fn dvcc(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    out.u("dv_version_major", r.u8()?);
    out.u("dv_version_minor", r.u8()?);
    let v = r.u16()?;
    out.u("dv_profile", v >> 9);
    out.u("dv_level", (v >> 3) & 0x3F);
    out.b("rpu_present_flag", v & 4 != 0);
    out.b("el_present_flag", v & 2 != 0);
    out.b("bl_present_flag", v & 1 != 0);
    let c = r.u8()?;
    out.u("dv_bl_signal_compatibility_id", c >> 4);
    out.u("dv_md_compression", (c >> 2) & 3);
    Some(())
}

/// `av1C` : `AV1CodecConfigurationRecord`.
fn av1c(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    let a = r.u8()?;
    out.b("marker", a & 0x80 != 0);
    out.u("version", a & 0x7F);
    let p = r.u8()?;
    out.u("seq_profile", p >> 5);
    out.u("seq_level_idx_0", p & 0x1F);
    let f = r.u8()?;
    out.b("seq_tier_0", f & 0x80 != 0);
    out.b("high_bitdepth", f & 0x40 != 0);
    out.b("twelve_bit", f & 0x20 != 0);
    out.b("monochrome", f & 0x10 != 0);
    out.b("chroma_subsampling_x", f & 0x08 != 0);
    out.b("chroma_subsampling_y", f & 0x04 != 0);
    out.u("chroma_sample_position", f & 3);
    let d = r.u8()?;
    out.b("initial_presentation_delay_present", d & 0x10 != 0);
    out.u("initial_presentation_delay_minus_one", d & 0x0F);
    out.push("config_obus", r.data_rest());
    Some(())
}

/// `vpcC` : `VPCodecConfigurationRecord` (version 1).
fn vpcc(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    r.full(out)?;
    out.u("profile", r.u8()?);
    out.u("level", r.u8()?);
    let b = r.u8()?;
    out.u("bit_depth", b >> 4);
    out.u("chroma_subsampling", (b >> 1) & 7);
    out.b("video_full_range_flag", b & 1 != 0);
    out.u("colour_primaries", r.u8()?);
    out.u("transfer_characteristics", r.u8()?);
    out.u("matrix_coefficients", r.u8()?);
    let n = r.u16()?;
    out.u("codec_initialization_data_size", n);
    out.push("codec_initialization_data", r.data(u64::from(n)));
    Some(())
}

/// `dac3` : `AC3SpecificBox` (ETSI TS 102 366 annexe F).
fn dac3(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    let v = r.u24()?;
    out.u("fscod", v >> 22);
    out.u("bsid", (v >> 17) & 0x1F);
    out.u("bsmod", (v >> 14) & 7);
    out.u("acmod", (v >> 11) & 7);
    out.b("lfeon", v & 0x400 != 0);
    out.u("bit_rate_code", (v >> 5) & 0x1F);
    Some(())
}

/// `dOps` : `OpusSpecificBox`.
fn dops(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    out.u("version", r.u8()?);
    out.u("output_channel_count", r.u8()?);
    out.u("pre_skip", r.u16()?);
    out.u("input_sample_rate", r.u32()?);
    out.i("output_gain", r.i16()?);
    out.u("channel_mapping_family", r.u8()?);
    Some(())
}
