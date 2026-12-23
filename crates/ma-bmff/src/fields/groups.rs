//! Tables d'échantillons (`stts`, `ctts`, `stsc`, `stsz`, `stz2`, `stco`, `co64`, `stss`,
//! `stps`, `cslg`, `sdtp`, `subs`) et groupes d'échantillons (`sgpd`, `sbgp`).
//!
//! Les tables typées par `tables.rs` sont rendues par ses fonctions (`runs`, `stsc`,
//! `chunk_offsets`, `parse_stsz`, `parse_stz2`) appliquées à l'en-tête de la table suivi des
//! seuls octets de la page.

use std::ops::Range;

use super::{Dec, FieldValue, Joined, Out, Reader, b, fixed_table, i, page_of, scan_table, u};
use crate::header::FourCc;
use crate::tables::{Sizes, chunk_offsets, parse_stsz, parse_stz2, runs, stsc};

pub(super) fn decoder(kind: FourCc) -> Option<Dec> {
    Some(match &kind {
        b"stts" => stts,
        b"ctts" => ctts,
        b"stsc" => stsc_box,
        b"stsz" => stsz,
        b"stz2" => stz2,
        b"stco" => stco,
        b"co64" => co64,
        b"stss" | b"stps" => stss,
        b"cslg" => cslg,
        b"sdtp" => sdtp,
        b"subs" => subs,
        b"sgpd" => sgpd,
        b"sbgp" => sbgp,
        _ => return None,
    })
}

/// En-tête `(version, drapeaux, compte)` d'une table et octets de sa page (entrées de `size`
/// octets) : l'en-tête suivi de la page, prêt pour les fonctions de `tables.rs`. Les octets de
/// `extra` (champs entre les drapeaux et le compte) sont compris dans l'en-tête.
fn header_and_page(
    r: &mut Reader<'_>,
    out: &mut Out,
    extra: usize,
    size: u64,
    page: &Range<u64>,
) -> Option<(Vec<u8>, u64)> {
    let head = r.bytes(8 + extra)?;
    super::meta::version_flags(&head, out)?;
    let at = 4 + extra;
    let count = u64::from(u32::from_be_bytes(head[at..at + 4].try_into().ok()?));
    r.fits(count, size)?;
    let p = page_of(page, count);
    r.seek(head.len() as u64 + p.start * size);
    let mut b = head;
    let want = (p.end - p.start) * size;
    // Une page coupée par la source (ou la borne) garde ses entrées entières présentes.
    let avail = r.avail();
    if avail < want {
        r.cut = true;
    }
    let n = want.min(avail - avail % size);
    b.extend(r.bytes(usize::try_from(n).ok()?)?);
    Some((b, count))
}

fn stts(r: &mut Reader<'_>, out: &mut Out, page: &Range<u64>) -> Option<()> {
    let (b, count) = header_and_page(r, out, 0, 8, page)?;
    out.u("entry_count", count);
    out.table(&["sample_count", "sample_delta"], count);
    for (n, d) in runs(&b) {
        out.row(vec![u(n), u(d)]);
    }
    Some(())
}

fn ctts(r: &mut Reader<'_>, out: &mut Out, page: &Range<u64>) -> Option<()> {
    let (b, count) = header_and_page(r, out, 0, 8, page)?;
    let signed = out.d.version == Some(1);
    out.u("entry_count", count);
    out.table(&["sample_count", "sample_offset"], count);
    for (n, d) in runs(&b) {
        // Version 1 : signé ; version 0 : non signé.
        let off = if signed {
            i(i32::from_be_bytes(d.to_be_bytes()))
        } else {
            u(d)
        };
        out.row(vec![u(n), off]);
    }
    Some(())
}

fn stsc_box(r: &mut Reader<'_>, out: &mut Out, page: &Range<u64>) -> Option<()> {
    let (b, count) = header_and_page(r, out, 0, 12, page)?;
    out.u("entry_count", count);
    out.table(
        &[
            "first_chunk",
            "samples_per_chunk",
            "sample_description_index",
        ],
        count,
    );
    for (f, n, e) in stsc(&b) {
        out.row(vec![u(f), u(n), u(e)]);
    }
    Some(())
}

fn stsz(r: &mut Reader<'_>, out: &mut Out, page: &Range<u64>) -> Option<()> {
    let head = r.bytes(12)?;
    super::meta::version_flags(&head, out)?;
    let size = u32::from_be_bytes(head[4..8].try_into().ok()?);
    let count = u32::from_be_bytes(head[8..12].try_into().ok()?);
    out.u("sample_size", size);
    out.u("sample_count", count);
    if size != 0 {
        return Some(());
    }
    r.seek(0);
    let (b, count) = header_and_page(r, out, 4, 4, page)?;
    out.table(&["entry_size"], count);
    if let Sizes::Each { sizes, .. } = parse_stsz(&b, u64::from(MAX_ROWS)) {
        for s in sizes {
            out.row(vec![u(s)]);
        }
    }
    Some(())
}

const MAX_ROWS: u32 = super::MAX_TABLE_PAGE;

/// `stz2` : champs de 4, 8 ou 16 bits ; la page commence à l'octet de sa 1re entrée (un champ de
/// 4 bits impair est sauté après lecture).
fn stz2(r: &mut Reader<'_>, out: &mut Out, page: &Range<u64>) -> Option<()> {
    let head = r.bytes(12)?;
    super::meta::version_flags(&head, out)?;
    let field = head[7];
    let count = u64::from(u32::from_be_bytes(head[8..12].try_into().ok()?));
    out.u("field_size", field);
    out.u("sample_count", count);
    let bits = u64::from(field);
    if !matches!(field, 4 | 8 | 16) {
        return Some(());
    }
    r.fits(count.saturating_mul(bits).div_ceil(8), 1)?;
    out.table(&["entry_size"], count);
    let p = page_of(page, count);
    let first = p.start * bits / 8;
    let last = (p.end * bits).div_ceil(8);
    r.seek(12 + first);
    let mut b = head;
    // Compte réécrit : les entrées de la page, plus la moitié d'octet sautée.
    let skip = usize::from(bits == 4 && p.start % 2 == 1);
    let n = u32::try_from(p.end - p.start + u64::from(skip == 1)).ok()?;
    b[8..12].copy_from_slice(&n.to_be_bytes());
    let avail = (last - first).min(r.avail());
    if avail < last - first {
        r.cut = true;
    }
    b.extend(r.bytes(usize::try_from(avail).ok()?)?);
    if let Sizes::Each { sizes, .. } = parse_stz2(&b, u64::from(n)) {
        for s in sizes.into_iter().skip(skip) {
            out.row(vec![u(s)]);
        }
    }
    Some(())
}

fn offsets(r: &mut Reader<'_>, out: &mut Out, page: &Range<u64>, wide: bool) -> Option<()> {
    let (b, count) = header_and_page(r, out, 0, if wide { 8 } else { 4 }, page)?;
    out.u("entry_count", count);
    out.table(&["chunk_offset"], count);
    for o in chunk_offsets(&b, wide) {
        out.row(vec![u(o)]);
    }
    Some(())
}

fn stco(r: &mut Reader<'_>, out: &mut Out, page: &Range<u64>) -> Option<()> {
    offsets(r, out, page, false)
}

fn co64(r: &mut Reader<'_>, out: &mut Out, page: &Range<u64>) -> Option<()> {
    offsets(r, out, page, true)
}

/// `stss`, `stps` : numéros d'échantillons dans l'ordre du fichier (`samples` les trie).
fn stss(r: &mut Reader<'_>, out: &mut Out, page: &Range<u64>) -> Option<()> {
    r.full(out)?;
    let count = u64::from(r.u32()?);
    out.u("entry_count", count);
    fixed_table(r, out, &["sample_number"], count, 4, page, |r| {
        Some(vec![u(r.u32()?)])
    })
}

fn cslg(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    let version = r.full(out)?;
    for name in [
        "composition_to_dts_shift",
        "least_decode_to_display_delta",
        "greatest_decode_to_display_delta",
        "composition_start_time",
        "composition_end_time",
    ] {
        let v = if version == 0 {
            i64::from(r.i32()?)
        } else {
            r.i64()?
        };
        out.i(name, v);
    }
    Some(())
}

/// `sdtp` : un octet par échantillon, sans compte (la taille de la boîte le donne).
fn sdtp(r: &mut Reader<'_>, out: &mut Out, page: &Range<u64>) -> Option<()> {
    r.full(out)?;
    let count = r.left();
    fixed_table(
        r,
        out,
        &[
            "is_leading",
            "sample_depends_on",
            "sample_is_depended_on",
            "sample_has_redundancy",
        ],
        count,
        1,
        page,
        |r| {
            let v = r.u8()?;
            Some(vec![u(v >> 6), u((v >> 4) & 3), u((v >> 2) & 3), u(v & 3)])
        },
    )
}

/// `subs` : sous-échantillons de chaque échantillon, en texte
/// `taille:priorité:jetable:paramètres` séparés par des espaces.
fn subs(r: &mut Reader<'_>, out: &mut Out, page: &Range<u64>) -> Option<()> {
    let version = r.full(out)?;
    let count = u64::from(r.u32()?);
    out.u("entry_count", count);
    let width: u8 = if version == 1 { 4 } else { 2 };
    let size = u64::from(width);
    scan_table(
        r,
        out,
        &["sample_delta", "subsample_count", "subsamples"],
        count,
        6,
        page,
        |r, keep| {
            let delta = r.u32()?;
            let n = r.u16()?;
            if !keep {
                return r.skip(u64::from(n) * (size + 6)).map(|()| Vec::new());
            }
            let mut j = Joined::new();
            for _ in 0..n {
                let s = r.uint(width)?;
                let (p, d, c) = (r.u8()?, r.u8()?, r.u32()?);
                j.push(&[s, u64::from(p), u64::from(d), u64::from(c)]);
            }
            Some(vec![u(delta), u(n), j.value()])
        },
    )
}

/// Colonnes et lecture d'une entrée de `sgpd` selon le type de groupement ; `None` : type non
/// décodé (octets de l'entrée).
fn group_entry(kind: FourCc) -> Option<(&'static [&'static str], u64)> {
    Some(match &kind {
        b"roll" | b"prol" => (&["roll_distance"], 2),
        b"rap " => (&["num_leading_samples_known", "num_leading_samples"], 1),
        b"sync" => (&["nal_unit_type"], 1),
        b"tele" => (&["level_independently_decodable"], 1),
        b"sap " => (&["dependent_flag", "sap_type"], 1),
        b"tscl" => (
            &[
                "temporal_layer_id",
                "tl_profile_space",
                "tl_tier_flag",
                "tl_profile_idc",
            ],
            20,
        ),
        b"seig" => (
            &[
                "crypt_byte_block",
                "skip_byte_block",
                "is_protected",
                "per_sample_iv_size",
                "kid",
                "constant_iv",
            ],
            20,
        ),
        _ => return None,
    })
}

/// Entrée de `sgpd` de type `kind`, de `len` octets (`None` : taille inconnue, version 0).
fn read_group(r: &mut Reader<'_>, kind: FourCc, len: Option<u64>) -> Option<Vec<FieldValue>> {
    let start = r.pos();
    let row = match &kind {
        b"roll" | b"prol" => vec![i(r.i16()?)],
        b"rap " => {
            let v = r.u8()?;
            vec![b(v & 0x80 != 0), u(v & 0x7F)]
        }
        b"sync" => vec![u(r.u8()? & 0x3F)],
        b"tele" => vec![b(r.u8()? & 0x80 != 0)],
        b"sap " => {
            let v = r.u8()?;
            vec![b(v & 0x80 != 0), u(v & 0x0F)]
        }
        b"tscl" => {
            let id = r.u8()?;
            let p = r.u8()?;
            let row = vec![u(id), u(p >> 6), b(p & 0x20 != 0), u(p & 0x1F)];
            r.skip(18)?;
            row
        }
        b"seig" => {
            r.skip(1)?;
            let pattern = r.u8()?;
            let protected = r.u8()?;
            let iv = r.u8()?;
            let key_id = r.uuid()?;
            let constant = if protected == 1 && iv == 0 {
                let n = r.u8()?;
                r.data(u64::from(n))
            } else {
                FieldValue::Bytes {
                    len: 0,
                    head: Vec::new(),
                }
            };
            vec![
                u(pattern >> 4),
                u(pattern & 0x0F),
                b(protected != 0),
                u(iv),
                FieldValue::Uuid(key_id),
                constant,
            ]
        }
        _ => vec![r.data(len?)],
    };
    if let Some(n) = len {
        r.seek(start.saturating_add(n));
    }
    Some(row)
}

/// `sgpd` : description des groupes ; entrées décodées pour `roll`, `prol`, `rap `, `sync`,
/// `tele`, `sap `, `tscl`, `seig`, octets pour les autres.
fn sgpd(r: &mut Reader<'_>, out: &mut Out, page: &Range<u64>) -> Option<()> {
    let version = r.full(out)?;
    let kind = r.fourcc()?;
    out.k("grouping_type", kind);
    let default_length = if version >= 1 {
        let n = r.u32()?;
        out.u("default_length", n);
        Some(n)
    } else {
        None
    };
    if version >= 2 {
        out.u("default_group_description_index", r.u32()?);
    }
    let count = u64::from(r.u32()?);
    out.u("entry_count", count);
    let decoded = group_entry(kind);
    let columns: &[&str] = decoded.map_or(&["description_length", "entry"], |c| c.0);
    let per_entry = matches!(default_length, Some(0));
    let len = match default_length {
        Some(0) => None,
        Some(n) => Some(u64::from(n)),
        None => decoded.map(|c| c.1).filter(|_| !matches!(&kind, b"seig")),
    };
    let row = |r: &mut Reader<'_>| -> Option<Vec<FieldValue>> {
        let n = if per_entry {
            Some(u64::from(r.u32()?))
        } else {
            len
        };
        let mut row = read_group(r, kind, n)?;
        if decoded.is_none() {
            row.insert(0, u(n.unwrap_or(0)));
        }
        Some(row)
    };
    match len {
        Some(n) if !per_entry && n > 0 => fixed_table(r, out, columns, count, n, page, row),
        _ => scan_table(
            r,
            out,
            columns,
            count,
            if per_entry { 4 } else { 1 },
            page,
            |r, _| row(r),
        ),
    }
}

/// `sbgp` : suites d'échantillons et leur groupe.
fn sbgp(r: &mut Reader<'_>, out: &mut Out, page: &Range<u64>) -> Option<()> {
    let version = r.full(out)?;
    out.k("grouping_type", r.fourcc()?);
    if version == 1 {
        out.u("grouping_type_parameter", r.u32()?);
    }
    let count = u64::from(r.u32()?);
    out.u("entry_count", count);
    fixed_table(
        r,
        out,
        &["sample_count", "group_description_index"],
        count,
        8,
        page,
        |r| Some(vec![u(r.u32()?), u(r.u32()?)]),
    )
}
