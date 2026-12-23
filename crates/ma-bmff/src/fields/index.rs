//! Fragments et index : `mfhd`, `tfhd`, `tfdt`, `trun` (par `fragment.rs`), `sidx` (par
//! `sidx.rs`), `ssix`, `mfra` › `tfra`, `mfro`, `leva`, `trep`, et Smooth Streaming
//! (`tfxd`, `tfrf`).

use std::ops::Range;

use super::{Dec, FieldValue, Joined, Out, Reader, b, fixed_table, i, page_of, scan_table, u};
use crate::cursor::Cur;
use crate::fragment::{TRUN_FIELDS, TrunHead, parse_mfhd, parse_tfdt, parse_tfhd};
use crate::header::FourCc;
use crate::sidx::parse_sidx;

pub(super) fn decoder(kind: FourCc) -> Option<Dec> {
    Some(match &kind {
        b"mfhd" => mfhd,
        b"tfhd" => tfhd,
        b"tfdt" => tfdt,
        b"trun" => trun,
        b"sidx" => sidx,
        b"ssix" => ssix,
        b"tfra" => tfra,
        b"mfro" => mfro,
        b"leva" => leva,
        b"trep" => trep,
        _ => return None,
    })
}

fn mfhd(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    let b = super::meta::small(r)?;
    super::meta::version_flags(&b, out)?;
    out.u("sequence_number", parse_mfhd(&b)?);
    Some(())
}

fn tfhd(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    let b = super::meta::small(r)?;
    super::meta::version_flags(&b, out)?;
    let t = parse_tfhd(&b);
    out.u("track_id", t.track_id);
    let opt = [
        ("sample_description_index", t.entry),
        ("default_sample_duration", t.duration),
        ("default_sample_size", t.size),
        ("default_sample_flags", t.sample_flags),
    ];
    if let Some(base) = t.base {
        out.u("base_data_offset", base);
    }
    for (name, v) in opt {
        if let Some(v) = v {
            out.u(name, v);
        }
    }
    Some(())
}

fn tfdt(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    let b = super::meta::small(r)?;
    super::meta::version_flags(&b, out)?;
    out.u("base_media_decode_time", parse_tfdt(&b)?);
    Some(())
}

/// `trun` : en-tête par [`TrunHead`], une colonne par champ présent dans les drapeaux.
fn trun(r: &mut Reader<'_>, out: &mut Out, page: &Range<u64>) -> Option<()> {
    let n = r.avail().min(16);
    let b = r.bytes(usize::try_from(n).ok()?)?;
    super::meta::version_flags(&b, out)?;
    let mut c = Cur::new(&b);
    let head = match TrunHead::parse(&mut c)? {
        Ok(h) => h,
        Err(count) => {
            out.u("sample_count", count);
            return None;
        }
    };
    out.u("sample_count", head.count);
    if let Some(o) = head.data_offset {
        out.i("data_offset", o);
    }
    if let Some(f) = head.first_flags {
        out.u("first_sample_flags", f);
    }
    r.seek((b.len() - c.remaining()) as u64);
    let per = head.per_sample() as u64;
    if per == 0 {
        return Some(());
    }
    let columns: Vec<&'static str> = TRUN_FIELDS
        .iter()
        .filter(|(bit, _)| head.flags & bit != 0)
        .map(|(_, name)| *name)
        .collect();
    let signed = head.version >= 1;
    let cts = head.flags & 0x800 != 0;
    let fields = columns.len();
    fixed_table(r, out, &columns, u64::from(head.count), per, page, |r| {
        let mut row = Vec::with_capacity(fields);
        for k in 0..fields {
            let v = r.u32()?;
            row.push(if k + 1 == fields && cts && signed {
                i(i32::from_be_bytes(v.to_be_bytes()))
            } else {
                u(v)
            });
        }
        Some(row)
    })
}

/// `sidx` : champs et références de la page par [`parse_sidx`] (en-tête suivi des seules
/// références de la page).
fn sidx(r: &mut Reader<'_>, out: &mut Out, page: &Range<u64>) -> Option<()> {
    let version = r.full(out)?;
    let head_len = if version == 0 { 24 } else { 32 };
    r.seek(0);
    let head = r.bytes(head_len)?;
    let count = u64::from(u16::from_be_bytes(head[head_len - 2..].try_into().ok()?));
    r.fits(count, 12)?;
    let p = page_of(page, count);
    r.seek(head_len as u64 + p.start * 12);
    let want = (p.end - p.start) * 12;
    let avail = r.avail();
    if avail < want {
        r.cut = true;
    }
    let mut bytes = head;
    bytes.extend(r.bytes(usize::try_from(want.min(avail - avail % 12)).ok()?)?);
    let s = parse_sidx(&bytes, 0)?;
    out.u("reference_id", s.reference_id);
    out.u("timescale", s.timescale);
    out.u("earliest_presentation_time", s.earliest_pt);
    out.u("first_offset", s.first_offset);
    out.u("reference_count", count);
    out.table(
        &[
            "reference_type",
            "referenced_size",
            "subsegment_duration",
            "starts_with_sap",
            "sap_type",
            "sap_delta_time",
        ],
        count,
    );
    for x in s.refs {
        out.row(vec![
            b(x.is_sidx),
            u(x.size),
            u(x.duration),
            b(x.starts_with_sap),
            u(x.sap_type),
            u(x.sap_delta),
        ]);
    }
    Some(())
}

/// `ssix` : plages de chaque sous-segment, en texte `niveau:taille` séparés par des espaces.
fn ssix(r: &mut Reader<'_>, out: &mut Out, page: &Range<u64>) -> Option<()> {
    r.full(out)?;
    let count = u64::from(r.u32()?);
    out.u("subsegment_count", count);
    scan_table(
        r,
        out,
        &["range_count", "ranges"],
        count,
        4,
        page,
        |r, keep| {
            let n = r.u32()?;
            if !keep {
                return r.skip(u64::from(n) * 4).map(|()| Vec::new());
            }
            let mut j = Joined::new();
            for _ in 0..n {
                let v = r.u32()?;
                j.push(&[u64::from(v >> 24), u64::from(v & 0x00FF_FFFF)]);
            }
            Some(vec![u(n), j.value()])
        },
    )
}

fn tfra(r: &mut Reader<'_>, out: &mut Out, page: &Range<u64>) -> Option<()> {
    let version = r.full(out)?;
    out.u("track_id", r.u32()?);
    let l = r.u32()?;
    let (traf, trun, sample) = (
        ((l >> 4) & 3) as u8 + 1,
        ((l >> 2) & 3) as u8 + 1,
        (l & 3) as u8 + 1,
    );
    out.u("length_size_of_traf_num", traf - 1);
    out.u("length_size_of_trun_num", trun - 1);
    out.u("length_size_of_sample_num", sample - 1);
    let count = u64::from(r.u32()?);
    out.u("number_of_entry", count);
    let wide = version == 1;
    let size = if wide { 16 } else { 8 } + u64::from(traf + trun + sample);
    fixed_table(
        r,
        out,
        &[
            "time",
            "moof_offset",
            "traf_number",
            "trun_number",
            "sample_number",
        ],
        count,
        size,
        page,
        |r| {
            let (t, m) = if wide {
                (r.u64()?, r.u64()?)
            } else {
                (u64::from(r.u32()?), u64::from(r.u32()?))
            };
            Some(vec![
                u(t),
                u(m),
                u(r.uint(traf)?),
                u(r.uint(trun)?),
                u(r.uint(sample)?),
            ])
        },
    )
}

fn mfro(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    r.full(out)?;
    out.u("size", r.u32()?);
    Some(())
}

/// `leva` : niveaux et leur affectation (type 0 et 1 : type de groupement ; 4 : sous-piste).
/// Une valeur sans objet pour le type d'affectation vaut 0.
fn leva(r: &mut Reader<'_>, out: &mut Out, page: &Range<u64>) -> Option<()> {
    r.full(out)?;
    let count = u64::from(r.u8()?);
    out.u("level_count", count);
    scan_table(
        r,
        out,
        &[
            "track_id",
            "padding_flag",
            "assignment_type",
            "grouping_type",
            "grouping_type_parameter",
            "sub_track_id",
        ],
        count,
        5,
        page,
        |r, _| {
            let track = r.u32()?;
            let a = r.u8()?;
            let kind = a & 0x7F;
            let (mut g, mut p, mut s) = ([0u8; 4], 0u32, 0u32);
            match kind {
                0 => g = r.fourcc()?,
                1 => (g, p) = (r.fourcc()?, r.u32()?),
                4 => s = r.u32()?,
                _ => {}
            }
            Some(vec![
                u(track),
                b(a & 0x80 != 0),
                u(kind),
                FieldValue::FourCc(g),
                u(p),
                u(s),
            ])
        },
    )
}

fn trep(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    r.full(out)?;
    out.u("track_id", r.u32()?);
    Some(())
}

/// Smooth Streaming `tfxd` : instant et durée du fragment.
pub(super) fn tfxd(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    let version = r.full(out)?;
    let (t, d) = if version == 1 {
        (r.u64()?, r.u64()?)
    } else {
        (u64::from(r.u32()?), u64::from(r.u32()?))
    };
    out.u("fragment_absolute_time", t);
    out.u("fragment_duration", d);
    Some(())
}

/// Smooth Streaming `tfrf` : instants et durées des fragments suivants.
pub(super) fn tfrf(r: &mut Reader<'_>, out: &mut Out, page: &Range<u64>) -> Option<()> {
    let version = r.full(out)?;
    let count = u64::from(r.u8()?);
    out.u("fragment_count", count);
    let wide = version == 1;
    fixed_table(
        r,
        out,
        &["fragment_absolute_time", "fragment_duration"],
        count,
        if wide { 16 } else { 8 },
        page,
        |r| {
            Some(if wide {
                vec![u(r.u64()?), u(r.u64()?)]
            } else {
                vec![u(r.u32()?), u(r.u32()?)]
            })
        },
    )
}
