//! Chiffrement commun (ISO/IEC 23001-7) et PIFF : `saiz`, `saio`, `senc`, `tenc`, `pssh`,
//! `schm`, `frma`. `tenc`, `schm` et `pssh` passent par les lectures de `protection.rs`.

use std::ops::Range;

use super::{Dec, FieldValue, Joined, Out, Reader, fixed_table, scan_table, u};
use crate::header::FourCc;
use crate::path::BoxPath;
use crate::protection::{parse_pssh, parse_schm, parse_tenc};
use crate::tree::{BoxNode, BoxState, BoxTree};

pub(super) fn decoder(kind: FourCc) -> Option<Dec> {
    Some(match &kind {
        b"saiz" => saiz,
        b"saio" => saio,
        b"senc" => senc,
        b"tenc" => tenc,
        b"pssh" => pssh,
        b"schm" => schm,
        b"frma" => frma,
        _ => return None,
    })
}

/// `aux_info_type` et son paramètre (drapeau 1).
fn aux_type(r: &mut Reader<'_>, out: &mut Out) -> Option<()> {
    if out.d.flags.unwrap_or(0) & 1 != 0 {
        out.k("aux_info_type", r.fourcc()?);
        out.u("aux_info_type_parameter", r.u32()?);
    }
    Some(())
}

fn saiz(r: &mut Reader<'_>, out: &mut Out, page: &Range<u64>) -> Option<()> {
    r.full(out)?;
    aux_type(r, out)?;
    let default = r.u8()?;
    out.u("default_sample_info_size", default);
    let count = u64::from(r.u32()?);
    out.u("sample_count", count);
    if default != 0 {
        return Some(());
    }
    fixed_table(r, out, &["sample_info_size"], count, 1, page, |r| {
        Some(vec![u(r.u8()?)])
    })
}

fn saio(r: &mut Reader<'_>, out: &mut Out, page: &Range<u64>) -> Option<()> {
    let version = r.full(out)?;
    aux_type(r, out)?;
    let count = u64::from(r.u32()?);
    out.u("entry_count", count);
    let width: u8 = if version == 0 { 4 } else { 8 };
    fixed_table(r, out, &["offset"], count, u64::from(width), page, |r| {
        Some(vec![u(r.uint(width)?)])
    })
}

/// Entrée de `senc` (IV de `iv` octets, sous-échantillons si `sub`) ; `keep` : ligne gardée.
fn senc_entry(r: &mut Reader<'_>, iv: u8, sub: bool, keep: bool) -> Option<Vec<FieldValue>> {
    if !keep {
        r.skip(u64::from(iv))?;
        if sub {
            let n = r.u16()?;
            r.skip(u64::from(n) * 6)?;
        }
        return Some(Vec::new());
    }
    let iv = r.data(u64::from(iv));
    if !sub {
        return Some(vec![iv]);
    }
    let n = r.u16()?;
    let mut j = Joined::new();
    for _ in 0..n {
        let (c, p) = (r.u16()?, r.u32()?);
        j.push(&[u64::from(c), u64::from(p)]);
    }
    Some(vec![iv, u(n), j.value()])
}

/// Issue du parcours d'un `senc` avec une taille d'IV candidate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Walk {
    /// Les entrées couvrent exactement la charge.
    Exact,
    /// Parcours arrêté par la fin de la source ou la borne : ni confirmée ni exclue.
    Unverifiable,
    /// Les entrées sortent de la charge annoncée ou ne la couvrent pas : exclue.
    Wrong,
}

fn walk(r: &mut Reader<'_>, base: u64, count: u64, iv: u8) -> Walk {
    r.seek(base);
    if count.saturating_mul(u64::from(iv) + 2) > r.left() {
        return Walk::Wrong;
    }
    let before = r.cut;
    r.cut = false;
    let mut verdict = Walk::Exact;
    for _ in 0..count {
        if senc_entry(r, iv, true, false).is_none() {
            verdict = if r.cut {
                Walk::Unverifiable
            } else {
                Walk::Wrong
            };
            break;
        }
    }
    if verdict == Walk::Exact && r.left() != 0 {
        verdict = Walk::Wrong;
    }
    r.cut = before;
    verdict
}

/// Taille d'IV de `senc` quand l'appelant ne la donne pas : la seule taille parmi 8, 16 et 0
/// qui couvre exactement les entrées (ou, sur une source coupée, la seule qui ne soit pas
/// exclue). `None` : indécidable (aucune, ou plusieurs ; tailles mêlées par des `seig`).
fn infer_iv(r: &mut Reader<'_>, count: u64, sub: bool) -> Option<u8> {
    let base = r.pos();
    let left = r.left();
    let sizes = [8u8, 16, 0];
    if !sub {
        // Sans sous-échantillons, la taille annoncée suffit (pas de lecture).
        let fit: Vec<u8> = sizes
            .into_iter()
            .filter(|&iv| count.saturating_mul(u64::from(iv)) == left)
            .collect();
        return (fit.len() == 1).then(|| fit[0]);
    }
    let verdicts: Vec<(u8, Walk)> = sizes
        .into_iter()
        .map(|iv| (iv, walk(r, base, count, iv)))
        .collect();
    r.seek(base);
    let exact: Vec<u8> = verdicts
        .iter()
        .filter(|v| v.1 == Walk::Exact)
        .map(|v| v.0)
        .collect();
    if exact.len() == 1 {
        return Some(exact[0]);
    }
    if !exact.is_empty() {
        return None;
    }
    let open: Vec<u8> = verdicts
        .iter()
        .filter(|v| v.1 == Walk::Unverifiable)
        .map(|v| v.0)
        .collect();
    (open.len() == 1).then(|| open[0])
}

/// `senc` (et `senc` PIFF, même charge) : IV et sous-échantillons de chaque échantillon, en
/// texte `clairs:chiffrés` séparés par des espaces. Taille d'IV : celle de la boîte (PIFF),
/// sinon celle de l'appelant ([`super::DecodeContext::iv_size`]), sinon déduite
/// (`iv_size_inferred`) ; indécidable : champs d'en-tête seulement (`iv_size_undecidable`).
pub(super) fn senc(r: &mut Reader<'_>, out: &mut Out, page: &Range<u64>) -> Option<()> {
    r.full(out)?;
    let flags = out.d.flags.unwrap_or(0);
    let mut iv = None;
    if flags & 1 != 0 {
        // PIFF : `AlgorithmID`, taille d'IV et KID propres à la boîte.
        out.u("algorithm_id", r.u24()?);
        let n = r.u8()?;
        out.u("iv_size_override", n);
        out.id("kid", r.uuid()?);
        iv = Some(n);
    }
    let count = u64::from(r.u32()?);
    out.u("sample_count", count);
    let sub = flags & 2 != 0;
    let given = iv.or(r.ctx.iv_size);
    let Some(iv) = given.or_else(|| infer_iv(r, count, sub)) else {
        out.b("iv_size_undecidable", true);
        return Some(());
    };
    out.u("iv_size", iv);
    out.b("iv_size_inferred", given.is_none());
    if sub {
        scan_table(
            r,
            out,
            &["iv", "subsample_count", "subsamples"],
            count,
            u64::from(iv) + 2,
            page,
            |r, keep| senc_entry(r, iv, true, keep),
        )
    } else if iv == 0 {
        // Ni IV ni sous-échantillons : aucune donnée par échantillon.
        Some(())
    } else {
        fixed_table(r, out, &["iv"], count, u64::from(iv), page, |r| {
            senc_entry(r, iv, false, true)
        })
    }
}

fn tenc(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    let b = super::meta::small(r)?;
    super::meta::version_flags(&b, out)?;
    let t = parse_tenc(&b)?;
    if t.version >= 1 {
        out.u("default_crypt_byte_block", t.pattern >> 4);
        out.u("default_skip_byte_block", t.pattern & 0x0F);
    }
    out.u("default_is_protected", t.protected);
    out.u("default_per_sample_iv_size", t.iv_size);
    out.id("default_kid", t.kid);
    if t.protected == 1 && t.iv_size == 0 {
        r.seek(24);
        let n = r.u8()?;
        out.u("default_constant_iv_size", n);
        out.push("default_constant_iv", r.data(u64::from(n)));
    }
    Some(())
}

pub(super) fn piff_tenc(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    r.full(out)?;
    out.u("default_algorithm_id", r.u24()?);
    out.u("default_iv_size", r.u8()?);
    out.id("default_kid", r.uuid()?);
    Some(())
}

/// `pssh` par [`parse_pssh`] (arbre d'un seul nœud : la boîte), KID par page, données.
fn pssh(r: &mut Reader<'_>, out: &mut Out, page: &Range<u64>) -> Option<()> {
    let version = r.full(out)?;
    let tree = BoxTree {
        nodes: vec![BoxNode {
            header: r.header.clone(),
            parent: None,
            rank: 0,
            children: Vec::new(),
            state: BoxState::Ok,
        }],
        roots: vec![0],
        findings: Vec::new(),
    };
    let mut findings = Vec::new();
    let cap = r.limits.max_config_bytes;
    let p = match parse_pssh(r.src, &tree, 0, BoxPath::default(), cap, &mut findings) {
        Ok(p) => p,
        Err(e) => {
            r.err = Some(e);
            return None;
        }
    };
    if !findings.is_empty() {
        r.cut = true;
    }
    out.id("system_id", p.system);
    let mut at = 20;
    if version > 0 {
        r.seek(20);
        let count = u64::from(r.u32()?);
        r.fits(count, 16)?;
        out.u("kid_count", count);
        out.table(&["kid"], count);
        let pg = super::page_of(page, count);
        for k in p
            .kids
            .iter()
            .skip(super::idx(pg.start))
            .take(super::idx(pg.end - pg.start))
        {
            out.row(vec![FieldValue::Uuid(*k)]);
        }
        at = 24 + count * 16;
    }
    r.seek(at);
    let n = r.u32()?;
    out.u("data_size", p.data_len);
    out.push("data", r.data(u64::from(n)));
    Some(())
}

pub(super) fn piff_pssh(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    r.full(out)?;
    out.id("system_id", r.uuid()?);
    let n = r.u32()?;
    out.u("data_size", n);
    out.push("data", r.data(u64::from(n)));
    Some(())
}

fn schm(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    let b = super::meta::small(r)?;
    super::meta::version_flags(&b, out)?;
    let (scheme, version) = parse_schm(&b)?;
    out.k("scheme_type", scheme);
    out.u("scheme_version", version?);
    if out.d.flags.unwrap_or(0) & 1 != 0 {
        r.seek(12);
        out.t("scheme_uri", r.cstr()?);
    }
    Some(())
}

fn frma(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    out.k("data_format", r.fourcc()?);
    Some(())
}
