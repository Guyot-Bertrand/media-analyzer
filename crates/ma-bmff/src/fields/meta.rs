//! Boîtes de description et de métadonnées : conteneurs, marques, en-têtes du film et des
//! pistes, `hdlr`, `udta` et `meta` (ISO et `QuickTime`), références, `emsg`, `emib`, `prft`.

use std::ops::Range;

use super::{Dec, FieldValue, Out, Reader, fixed_table, i, scan_table, u};
use crate::cursor::Cur;
use crate::emsg::{EMSG_DATA_MAX, EmsgTime, parse_emsg};
use crate::event_sample::{EventSample, one_box};
use crate::header::FourCc;
use crate::movie::{
    Brands, Trex, language, parse_elst, parse_hdlr, parse_mdhd, parse_mehd, parse_mvhd, parse_tkhd,
};

pub(super) fn decoder(kind: FourCc, parent: Option<FourCc>, r: &mut Reader<'_>) -> Option<Dec> {
    Some(match &kind {
        b"ftyp" | b"styp" => brands,
        b"mvhd" => mvhd,
        b"tkhd" => tkhd,
        b"mdhd" => mdhd,
        b"hdlr" => hdlr,
        b"vmhd" => vmhd,
        b"smhd" => smhd,
        b"hmhd" => hmhd,
        b"nmhd" | b"sthd" | b"emeb" => full_only,
        b"elst" => elst,
        b"mehd" => mehd,
        b"trex" => trex,
        b"stsd" | b"dref" => entry_count,
        b"url " => url,
        b"urn " => urn,
        b"alis" | b"rsrc" => full_data,
        b"kind" => kind_box,
        b"elng" => elng,
        b"cprt" => cprt,
        b"name" => match parent.as_ref() {
            Some(b"----") => name_full,
            Some(_) => name_text,
            None => name,
        },
        b"mean" => mean,
        b"meta" => meta,
        b"keys" => keys,
        b"data" => data,
        b"prft" => prft,
        b"emsg" => emsg,
        b"emib" => emib,
        b"silb" => silb,
        // `©xxx` : texte `QuickTime` dans `udta` ; un élément de `ilst` (filles `data`) a son
        // parent, traité par l'appelant. Sans parent : une fille `data` de taille plausible.
        [0xA9, ..] if parent.is_some() => qt_text,
        [0xA9, ..] => {
            let size = r.u32().map(u64::from);
            let inner = r.fourcc();
            let plausible = size.is_some_and(|n| n >= 16 && n <= r.left() + 8);
            if inner == Some(*b"data") && plausible {
                container_box
            } else {
                qt_text
            }
        }
        _ => return None,
    })
}

/// Fille de `dref` : `url `, `urn `, ou référence opaque (`alis`, `rsrc`…).
pub(super) fn dref_entry(kind: FourCc) -> Dec {
    match &kind {
        b"url " => url,
        b"urn " => urn,
        _ => full_data,
    }
}

/// Conteneur sans champ propre.
#[allow(clippy::unnecessary_wraps, reason = "signature commune des décodeurs")]
pub(super) fn container_box(_: &mut Reader<'_>, _: &mut Out, _: &Range<u64>) -> Option<()> {
    Some(())
}

/// Boîte complète sans autre champ.
fn full_only(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    r.full(out).map(|_| ())
}

/// Charge entière (bornée par `max_config_bytes`) pour les lectures typées.
pub(super) fn small(r: &mut Reader<'_>) -> Option<Vec<u8>> {
    let cap = r.limits.max_config_bytes;
    r.rest_upto(cap)
}

/// Version et drapeaux d'une charge déjà lue.
pub(super) fn version_flags(b: &[u8], out: &mut Out) -> Option<u8> {
    let (v, f) = Cur::new(b).full()?;
    out.d.version = Some(v);
    out.d.flags = Some(f);
    Some(v)
}

/// Références d'une fille de `tref` : `track_IDs`.
pub(super) fn track_refs(r: &mut Reader<'_>, out: &mut Out, page: &Range<u64>) -> Option<()> {
    let count = r.left() / 4;
    fixed_table(r, out, &["track_id"], count, 4, page, |r| {
        Some(vec![u(r.u32()?)])
    })
}

/// `ftyp`, `styp` : marques par [`Brands::parse`] sur l'en-tête et la page des marques.
fn brands(r: &mut Reader<'_>, out: &mut Out, page: &Range<u64>) -> Option<()> {
    let count = r.left().saturating_sub(8) / 4;
    let head = r.bytes(8)?;
    let p = super::page_of(page, count);
    let mut b = head;
    b.extend(r.page_bytes(8 + p.start * 4, p.end - p.start, 4)?);
    let brands = Brands::parse(&b)?;
    out.k("major_brand", brands.major);
    out.u("minor_version", brands.minor);
    out.table(&["brand"], count);
    for k in brands.compatible {
        out.row(vec![FieldValue::FourCc(k)]);
    }
    Some(())
}

fn mvhd(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    let m = parse_mvhd(&small(r)?)?;
    (out.d.version, out.d.flags) = (Some(m.version), Some(m.flags));
    let t = m.times?;
    out.u("creation_time", t.creation);
    out.u("modification_time", t.modification);
    out.u("timescale", t.timescale);
    out.u("duration", t.duration);
    let (rate, volume) = m.rate?;
    out.i("rate", rate);
    out.i("volume", volume);
    matrix(out, &m.matrix?);
    out.u("next_track_id", m.next_track_id?);
    Some(())
}

fn matrix(out: &mut Out, m: &[i32; 9]) {
    const NAMES: [&str; 9] = [
        "matrix_a", "matrix_b", "matrix_u", "matrix_c", "matrix_d", "matrix_v", "matrix_x",
        "matrix_y", "matrix_w",
    ];
    for (n, v) in NAMES.iter().zip(m) {
        out.i(n, *v);
    }
}

fn tkhd(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    let t = parse_tkhd(&small(r)?)?;
    (out.d.version, out.d.flags) = (Some(t.version), Some(t.flags));
    let (creation, modification, id) = t.ids?;
    out.u("creation_time", creation);
    out.u("modification_time", modification);
    out.u("track_id", id);
    out.u("duration", t.duration?);
    let (layer, group, volume, m) = t.layout?;
    out.i("layer", layer);
    out.i("alternate_group", group);
    out.i("volume", volume);
    matrix(out, &m);
    let (w, h) = t.size?;
    // Partie entière des valeurs 16.16 (comme `Track::width`), partie fractionnaire à part.
    out.u("width", w >> 16);
    out.u("height", h >> 16);
    out.u("width_fraction", w & 0xFFFF);
    out.u("height_fraction", h & 0xFFFF);
    Some(())
}

fn mdhd(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    let m = parse_mdhd(&small(r)?)?;
    (out.d.version, out.d.flags) = (Some(m.version), Some(m.flags));
    let t = m.times?;
    out.u("creation_time", t.creation);
    out.u("modification_time", t.modification);
    out.u("timescale", t.timescale);
    out.u("duration", t.duration);
    let code = m.language?;
    if let Some(l) = language(code) {
        out.t("language", l);
    }
    out.u("language_code", code);
    Some(())
}

/// `hdlr` : nom en chaîne C (ISO) ou comptée (`QuickTime` : 1er octet = longueur du reste).
fn hdlr(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    let b = small(r)?;
    version_flags(&b, out)?;
    let (pre, handler) = parse_hdlr(&b)?;
    out.k("pre_defined", pre);
    out.k("handler_type", handler);
    let name = b.get(24..)?;
    // `QuickTime` (`pre_defined` = type de composant, `mhlr`, `dhlr`) : chaîne comptée ; ISO
    // (`pre_defined` nul) : chaîne terminée par un octet nul.
    let pascal = (pre != [0; 4])
        .then(|| {
            let (&n, rest) = name.split_first()?;
            rest.get(..usize::from(n))
        })
        .flatten();
    let text = pascal.unwrap_or_else(|| name.split(|&c| c == 0).next().unwrap_or(&[]));
    out.t(
        "name",
        super::text_of(&text[..text.len().min(super::TEXT_MAX)]),
    );
    Some(())
}

fn vmhd(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    r.full(out)?;
    out.u("graphics_mode", r.u16()?);
    out.u("opcolor_red", r.u16()?);
    out.u("opcolor_green", r.u16()?);
    out.u("opcolor_blue", r.u16()?);
    Some(())
}

fn smhd(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    r.full(out)?;
    out.i("balance", r.i16()?);
    Some(())
}

fn hmhd(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    r.full(out)?;
    out.u("max_pdu_size", r.u16()?);
    out.u("avg_pdu_size", r.u16()?);
    out.u("max_bitrate", r.u32()?);
    out.u("avg_bitrate", r.u32()?);
    Some(())
}

/// `elst` : entrées de la page par [`parse_elst`] (en-tête et octets de la page seulement).
fn elst(r: &mut Reader<'_>, out: &mut Out, page: &Range<u64>) -> Option<()> {
    let head = r.bytes(8)?;
    let version = version_flags(&head, out)?;
    let count = u64::from(u32::from_be_bytes(head[4..8].try_into().ok()?));
    let size = if version == 1 { 20 } else { 12 };
    r.fits(count, size)?;
    out.u("entry_count", count);
    out.table(&["segment_duration", "media_time", "media_rate"], count);
    let p = super::page_of(page, count);
    let mut b = head;
    b.extend(r.page_bytes(8 + p.start * size, p.end - p.start, size)?);
    for e in parse_elst(&b) {
        out.row(vec![u(e.duration), i(e.media_time), i(e.rate)]);
    }
    Some(())
}

fn mehd(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    let b = small(r)?;
    version_flags(&b, out)?;
    out.u("fragment_duration", parse_mehd(&b)?);
    Some(())
}

fn trex(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    let b = small(r)?;
    version_flags(&b, out)?;
    let t = Trex::parse(&b)?;
    out.u("track_id", t.track_id);
    out.u("default_sample_description_index", t.entry);
    out.u("default_sample_duration", t.duration);
    out.u("default_sample_size", t.size);
    out.u("default_sample_flags", t.flags);
    Some(())
}

/// `stsd`, `dref` : nombre d'entrées (les entrées sont des boîtes filles).
fn entry_count(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    r.full(out)?;
    out.u("entry_count", r.u32()?);
    Some(())
}

/// `url ` : drapeau 1 = données dans le même fichier, sinon adresse.
fn url(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    r.full(out)?;
    if let Some(l) = r.cstr() {
        out.t("location", l);
    }
    Some(())
}

fn urn(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    r.full(out)?;
    out.t("name", r.cstr()?);
    out.t("location", r.cstr()?);
    Some(())
}

/// Référence de données `QuickTime` (`alis`, `rsrc`) : enregistrement opaque.
fn full_data(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    r.full(out)?;
    out.push("data", r.data_rest());
    Some(())
}

fn kind_box(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    r.full(out)?;
    out.t("scheme_uri", r.cstr()?);
    out.t("value", r.cstr()?);
    Some(())
}

fn elng(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    r.full(out)?;
    out.t("extended_language", r.cstr()?);
    Some(())
}

/// Langue tassée (ISO 639-2/T) d'une boîte de texte.
fn packed_language(out: &mut Out, code: u16) {
    if let Some(l) = language(code & 0x7FFF) {
        out.t("language", l);
    }
    out.u("language_code", code);
}

fn cprt(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    r.full(out)?;
    packed_language(out, r.u16()?);
    out.t("notice", r.cstr()?);
    Some(())
}

/// `name` de `udta` : texte simple.
fn name_text(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    out.t("name", r.text(r.left())?);
    Some(())
}

/// `name` d'un élément `----` de `ilst` : boîte complète.
fn name_full(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    r.full(out)?;
    out.t("name", r.text(r.left())?);
    Some(())
}

/// `name` sans parent connu : texte simple ou boîte complète, selon ses 4 premiers octets
/// (nuls : version et drapeaux).
fn name(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    if r.u32() == Some(0) {
        out.d.version = Some(0);
        out.d.flags = Some(0);
    } else {
        r.seek(0);
    }
    out.t("name", r.text(r.left())?);
    Some(())
}

fn mean(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    r.full(out)?;
    out.t("mean", r.text(r.left())?);
    Some(())
}

/// `meta` : boîte complète (ISO) ou simple (`QuickTime`), selon ses 4 premiers octets.
#[allow(clippy::unnecessary_wraps, reason = "signature commune des décodeurs")]
fn meta(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    if r.u32() == Some(0) {
        out.d.version = Some(0);
        out.d.flags = Some(0);
    }
    Some(())
}

/// `keys` (`QuickTime`) : espace de noms et clé de chaque élément.
fn keys(r: &mut Reader<'_>, out: &mut Out, page: &Range<u64>) -> Option<()> {
    r.full(out)?;
    let count = u64::from(r.u32()?);
    out.u("entry_count", count);
    scan_table(
        r,
        out,
        &["namespace", "value"],
        count,
        8,
        page,
        |r, keep| {
            let size = u64::from(r.u32()?);
            let ns = r.fourcc()?;
            let len = size.checked_sub(8)?;
            if !keep {
                return r.skip(len).map(|()| Vec::new());
            }
            Some(vec![FieldValue::FourCc(ns), FieldValue::Text(r.text(len)?)])
        },
    )
}

/// `data` d'un élément de `ilst` : type, paramètres régionaux, valeur (texte UTF-8, entier signé
/// ou non signé gros-boutiste, octets).
fn data(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    let ty = r.u32()?;
    out.u("data_type", ty & 0x00FF_FFFF);
    out.u("locale", r.u32()?);
    let n = r.left();
    let value = match ty & 0x00FF_FFFF {
        1 => FieldValue::Text(r.text(n)?),
        21 if (1..=8).contains(&n) => {
            let width = u8::try_from(n).ok()?;
            let shift = 64 - 8 * n;
            // Extension du signe : la valeur remonte en poids fort puis redescend.
            let high = i64::from_be_bytes((r.uint(width)? << shift).to_be_bytes());
            FieldValue::I64(high >> shift)
        }
        22 if (1..=8).contains(&n) => FieldValue::U64(r.uint(u8::try_from(n).ok()?)?),
        _ => r.data_rest(),
    };
    out.push("value", value);
    Some(())
}

/// Élément `©xxx` de `udta` (`QuickTime`) : textes (taille, langue, texte).
fn qt_text(r: &mut Reader<'_>, out: &mut Out, page: &Range<u64>) -> Option<()> {
    // Nombre d'entrées inconnu d'avance : au plus une par 4 octets ; la table s'arrête à la fin.
    let max = r.left() / 4;
    out.table(&["language_code", "text"], 0);
    let p = super::page_of(page, max);
    let mut k = 0u64;
    while r.left() >= 4 && k < p.end {
        let len = u64::from(r.u16()?);
        let lang = r.u16()?;
        let t = r.text(len.min(r.left()))?;
        if k >= p.start {
            out.row(vec![u(lang), FieldValue::Text(t)]);
        }
        k += 1;
    }
    while r.left() >= 4 {
        let len = u64::from(r.u16()?);
        r.skip(2 + len.min(r.left().saturating_sub(2)))?;
        k += 1;
    }
    if let Some(t) = &mut out.d.table {
        t.total = k;
    }
    Some(())
}

fn prft(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    let version = r.full(out)?;
    out.u("reference_track_id", r.u32()?);
    out.u("ntp_timestamp", r.u64()?);
    let t = if version == 0 {
        u64::from(r.u32()?)
    } else {
        r.u64()?
    };
    out.u("media_time", t);
    Some(())
}

/// `emsg` par [`parse_emsg`] (lu au plus sur `max_config_bytes` + `EMSG_DATA_MAX`, comme
/// `FragmentReader`).
fn emsg(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    let declared = r.left();
    let cap = r
        .limits
        .max_config_bytes
        .saturating_add(EMSG_DATA_MAX as u64);
    let b = r.rest_upto(cap)?;
    let version = version_flags(&b, out)?;
    let (e, _) = parse_emsg(&b, declared, 0);
    if version > 1 {
        return Some(());
    }
    out.t(
        "scheme_id_uri",
        e.scheme[..floor_char(&e.scheme, super::TEXT_MAX)].to_owned(),
    );
    out.t(
        "value",
        e.value[..floor_char(&e.value, super::TEXT_MAX)].to_owned(),
    );
    out.u("timescale", e.timescale);
    match e.time {
        EmsgTime::Delta(d) => out.u("presentation_time_delta", d),
        EmsgTime::Absolute(t) => out.u("presentation_time", t),
    }
    out.u("event_duration", e.duration);
    out.u("id", e.id);
    let head = e.data[..e.data.len().min(super::BYTES_HEAD)].to_vec();
    out.push(
        "message_data",
        FieldValue::Bytes {
            len: u64::from(e.data_len),
            head,
        },
    );
    Some(())
}

/// `emib` par la lecture des échantillons d'événement (`one_box`), sur la boîte entière bornée.
fn emib(r: &mut Reader<'_>, out: &mut Out, _: &Range<u64>) -> Option<()> {
    let b = small(r)?;
    version_flags(&b, out)?;
    // `one_box` lit une boîte depuis son en-tête : en-tête compact reconstitué.
    let size = u32::try_from(b.len() + 8).ok()?;
    let mut whole = size.to_be_bytes().to_vec();
    whole.extend(b"emib");
    whole.extend(&b);
    let Ok((EventSample::Emib(e), _)) = one_box(&whole) else {
        return None;
    };
    out.i("presentation_time_delta", e.presentation_time_delta);
    out.u("event_duration", e.duration);
    out.u("id", e.id);
    out.t(
        "scheme_id_uri",
        e.scheme[..floor_char(&e.scheme, super::TEXT_MAX)].to_owned(),
    );
    out.t(
        "value",
        e.value[..floor_char(&e.value, super::TEXT_MAX)].to_owned(),
    );
    let head = e.data[..e.data.len().min(super::BYTES_HEAD)].to_vec();
    out.push(
        "message_data",
        FieldValue::Bytes {
            len: e.data.len() as u64,
            head,
        },
    );
    Some(())
}

/// Plus grand indice ≤ `max` sur une frontière de caractère.
fn floor_char(s: &str, max: usize) -> usize {
    let mut n = max.min(s.len());
    while !s.is_char_boundary(n) {
        n -= 1;
    }
    n
}

/// `silb` : schémas d'événements de la piste.
fn silb(r: &mut Reader<'_>, out: &mut Out, page: &Range<u64>) -> Option<()> {
    r.full(out)?;
    let count = u64::from(r.u32()?);
    out.u("number_of_schemes", count);
    scan_table(
        r,
        out,
        &["scheme_id_uri", "value", "atleast_one_flag"],
        count,
        3,
        page,
        |r, keep| {
            let (s, v, f) = (r.cstr()?, r.cstr()?, r.u8()?);
            Some(if keep {
                vec![
                    FieldValue::Text(s),
                    FieldValue::Text(v),
                    super::b(f & 1 != 0),
                ]
            } else {
                Vec::new()
            })
        },
    )?;
    out.b("other_schemes_flag", r.u8()? & 1 != 0);
    Some(())
}
