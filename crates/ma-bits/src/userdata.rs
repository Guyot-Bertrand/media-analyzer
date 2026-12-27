//! Données utilisateur communes aux trois normes : `user_data_registered_itu_t_t35` des SEI
//! (H.264 §D.1.6, H.265 §D.2.6) et `user_data` MPEG-2 (ISO/CEI 13818-2 §6.2.2.2.2).
//!
//! Charges détaillées, derrière le pays 0xB5 (États-Unis) et le fournisseur en T.35 :
//! - 0x0031 (ATSC), « GA94 » (ATSC A/53 partie 4, ANSI/SCTE 128-1 §8.2) : `user_data_type_code`,
//!   puis `cc_data` (0x03, CTA-708 : nombre et type des paquets, octets non interprétés) ou
//!   `bar_data` (0x06). Des sous-titres sont présents si `process_cc_data_flag` vaut 1 et
//!   `cc_count` n'est pas nul (comme `ff_parse_a53_cc` de `FFmpeg`) ;
//! - 0x0031 (ATSC), « DTG1 » : `afd_data` (ETSI TS 101 154 annexe B) : un bit à 0,
//!   `active_format_flag`, six bits réservés `000001` ; si le drapeau vaut 1, quatre bits réservés
//!   `1111` et `active_format` ;
//! - 0x003C, code orienté fournisseur 1, `application_identifier` 4 : HDR10+ (SMPTE ST 2094-40),
//!   en-tête seulement (`application_version`, `num_windows`).
//!
//! Le reste de la charge est une feuille opaque. Une charge trop courte pour la partie détaillée
//! est rendue opaque sans faute : ce ne sont pas des éléments de la norme vidéo.

use crate::labels::{self, msg, sat8, sat16};
use crate::reader::BitError;
use crate::rules::T35_UNKNOWN_PROVIDER;
use crate::syntax::{Recorder, Syntax};
use ma_core::Interp;
use ma_core::hdr::{BarData, CcCount};

/// Contenu reconnu des données utilisateur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserData {
    /// `afd_data` ; `active_format` absent quand `active_format_flag` vaut 0.
    Afd { active_format: Option<u8> },
    /// « GA94 » 0x06, lu en entier.
    Bars(BarData),
    /// « GA94 » 0x03 avec `cc_data` utile ; une liste de paquets coupée ne compte que les paquets
    /// lus, sauf dans `total`.
    Captions(CcCount),
    /// En-tête HDR10+ (ST 2094-40).
    Hdr10Plus {
        application_version: u8,
        windows: u8,
    },
    /// Non reconnu, ou sans contenu utile. En T.35, code de pays et code de fournisseur lus ;
    /// `None` en MPEG-2, ou pour un pays dont la forme du code de fournisseur n'est pas connue.
    Other {
        country: Option<u8>,
        provider: Option<u16>,
    },
}

const GA94: u64 = u32::from_be_bytes(*b"GA94") as u64;
const DTG1: u64 = u32::from_be_bytes(*b"DTG1") as u64;

const COUNTRY_CHINA: u8 = 0x26;
const COUNTRY_UK: u8 = 0xB4;
const COUNTRY_USA: u8 = 0xB5;
const PROVIDER_ATSC: u16 = 0x0031;
const PROVIDER_HDR10_PLUS: u16 = 0x003C;

/// Nom du fournisseur T.35 (codes employés dans la vidéo).
fn provider_name(country: u8, provider: u16) -> Option<&'static str> {
    Some(match (country, provider) {
        (COUNTRY_USA, PROVIDER_ATSC) => "ATSC",
        (COUNTRY_USA, 0x003B) => "Dolby",
        (COUNTRY_USA, PROVIDER_HDR10_PLUS) => "Samsung (HDR10+)",
        (COUNTRY_UK, 0x0050) => "V-Nova (LCEVC)",
        (COUNTRY_CHINA, 0x0004) => "CUVA (HDR Vivid)",
        _ => return None,
    })
}

/// Octets entiers restants de la charge commencée en `start` (taille `size` octets).
fn left<R: Recorder>(s: &Syntax<'_, '_, R>, start: u64, size: u32) -> u64 {
    bits_left(s, start, size) / 8
}

fn bits_left<R: Recorder>(s: &Syntax<'_, '_, R>, start: u64, size: u32) -> u64 {
    (u64::from(size) * 8).saturating_sub(s.bits.bit_pos() - start)
}

/// Feuille opaque `name` jusqu'à la fin de la charge, s'il en reste.
fn rest<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    name: &'static str,
    start: u64,
    size: u32,
) -> Result<(), BitError> {
    let n = bits_left(s, start, size);
    if n > 0 {
        s.opaque(name, n)?;
    }
    Ok(())
}

/// `user_data_registered_itu_t_t35` : pays, fournisseur, puis la structure reconnue ; le reste
/// opaque (`itu_t_t35_payload_byte`).
pub fn t35<R: Recorder>(s: &mut Syntax<'_, '_, R>, size: u32) -> Result<UserData, BitError> {
    let start = s.bits.bit_pos();
    let mut country = None;
    let mut provider = None;
    let mut found = None;
    if left(s, start, size) >= 1 {
        let c = sat8(s.u("itu_t_t35_country_code", 8)?);
        country = Some(c);
        if c == 0xFF && left(s, start, size) >= 1 {
            s.u("itu_t_t35_country_code_extension_byte", 8)?;
        } else if matches!(c, COUNTRY_USA | COUNTRY_UK | COUNTRY_CHINA) && left(s, start, size) >= 2
        {
            let p = sat16(s.u("itu_t_t35_provider_code", 16)?);
            provider = Some(p);
            s.interp(provider_name(c, p).map_or(msg(T35_UNKNOWN_PROVIDER, [0, 0]), Interp::Name));
            found = match (c, p) {
                (COUNTRY_USA, PROVIDER_ATSC) => identified(s, start, size)?,
                (COUNTRY_USA, PROVIDER_HDR10_PLUS) => hdr10_plus(s, start, size)?,
                _ => None,
            };
        }
    }
    rest(s, "itu_t_t35_payload_byte", start, size)?;
    Ok(found.unwrap_or(UserData::Other { country, provider }))
}

/// Données utilisateur MPEG-2 après `user_data_start_code` : mêmes identifiants, sans l'en-tête
/// T.35 ; le reste opaque (`user_data`).
pub fn mpeg2_user_data<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    size: u32,
) -> Result<UserData, BitError> {
    let start = s.bits.bit_pos();
    let found = identified(s, start, size)?;
    rest(s, "user_data", start, size)?;
    Ok(found.unwrap_or(UserData::Other {
        country: None,
        provider: None,
    }))
}

/// En-tête HDR10+ (ST 2094-40) après le code de fournisseur ; les métadonnées qui suivent ne sont
/// pas lues.
fn hdr10_plus<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    start: u64,
    size: u32,
) -> Result<Option<UserData>, BitError> {
    if left(s, start, size) < 3 {
        return Ok(None);
    }
    let oriented = s.u("itu_t_t35_provider_oriented_code", 16)?;
    let application = s.u("application_identifier", 8)?;
    if (oriented, application) != (1, 4) || left(s, start, size) < 2 {
        return Ok(None);
    }
    Ok(Some(UserData::Hdr10Plus {
        application_version: sat8(s.u("application_version", 8)?),
        windows: sat8(s.u("num_windows", 2)?),
    }))
}

/// `user_identifier` et la structure qu'il annonce.
fn identified<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    start: u64,
    size: u32,
) -> Result<Option<UserData>, BitError> {
    if left(s, start, size) < 4 {
        return Ok(None);
    }
    match s.u("user_identifier", 32)? {
        GA94 if left(s, start, size) >= 1 => {
            s.interp(Interp::Name("GA94"));
            match s.u("user_data_type_code", 8)? {
                3 => {
                    s.interp(Interp::Name("cc_data"));
                    cc_data(s, start, size)
                }
                6 => {
                    s.interp(Interp::Name("bar_data"));
                    bar_data(s, start, size)
                }
                _ => Ok(None),
            }
        }
        DTG1 if left(s, start, size) >= 1 => {
            s.interp(Interp::Name("DTG1"));
            s.u("zero_bit", 1)?;
            let flag = s.flag("active_format_flag")?;
            s.u("reserved", 6)?;
            if !flag {
                return Ok(Some(UserData::Afd {
                    active_format: None,
                }));
            }
            if left(s, start, size) < 1 {
                return Ok(None);
            }
            s.u("reserved", 4)?;
            let af = s.u("active_format", 4)?;
            s.interp(labels::afd(sat8(af)));
            Ok(Some(UserData::Afd {
                active_format: Some(sat8(af)),
            }))
        }
        _ => Ok(None),
    }
}

/// `cc_type` (CTA-708).
const CC_TYPES: [&str; 4] = [
    "NTSC_CC_FIELD_1",
    "NTSC_CC_FIELD_2",
    "DTVCC_PACKET_DATA",
    "DTVCC_PACKET_START",
];

/// `cc_data` (CTA-708) : au plus 31 paquets de trois octets, chacun lu s'il est entier.
fn cc_data<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    start: u64,
    size: u32,
) -> Result<Option<UserData>, BitError> {
    if left(s, start, size) < 1 {
        return Ok(None);
    }
    s.flag("process_em_data_flag")?;
    let process = s.flag("process_cc_data_flag")?;
    s.flag("additional_data_flag")?;
    let total = sat8(s.u("cc_count", 5)?);
    let mut count = CcCount {
        total,
        ..CcCount::default()
    };
    if left(s, start, size) >= 1 {
        s.u("em_data", 8)?;
    }
    let mut whole = true;
    for i in 0..u32::from(total) {
        if left(s, start, size) < 3 {
            whole = false;
            break;
        }
        s.at(&[i]).u("marker_bits", 5)?;
        let valid = s.at(&[i]).flag("cc_valid")?;
        let ty = s.at(&[i]).u("cc_type", 2)?;
        s.interp(Interp::Name(CC_TYPES[(ty & 3) as usize]));
        s.at(&[i]).u("cc_data_1", 8)?;
        s.at(&[i]).u("cc_data_2", 8)?;
        match (valid, ty) {
            (false, _) => {}
            (true, 0 | 1) => count.cea608 += 1,
            (true, _) => count.dtvcc += 1,
        }
    }
    if whole && left(s, start, size) >= 1 {
        s.u("marker_bits", 8)?;
    }
    Ok((process && total > 0).then_some(UserData::Captions(count)))
}

/// `bar_data` (ANSI/SCTE 128-1, table 16) ; `None` si une valeur annoncée manque.
fn bar_data<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    start: u64,
    size: u32,
) -> Result<Option<UserData>, BitError> {
    if left(s, start, size) < 1 {
        return Ok(None);
    }
    let mut present = [false; 4];
    for (p, name) in present.iter_mut().zip([
        "top_bar_flag",
        "bottom_bar_flag",
        "left_bar_flag",
        "right_bar_flag",
    ]) {
        *p = s.flag(name)?;
    }
    s.u("reserved", 4)?;
    let mut values = [None; 4];
    for ((v, present), name) in values.iter_mut().zip(present).zip([
        "line_number_end_of_top_bar",
        "line_number_start_of_bottom_bar",
        "pixel_number_end_of_left_bar",
        "pixel_number_start_of_right_bar",
    ]) {
        if !present {
            continue;
        }
        if left(s, start, size) < 2 {
            return Ok(None);
        }
        s.u("marker_bits", 2)?;
        *v = Some(sat16(s.u(name, 14)?));
    }
    if left(s, start, size) >= 1 {
        s.u("marker_bits", 8)?;
    }
    let [top, bottom, left, right] = values;
    Ok(Some(UserData::Bars(BarData {
        top,
        bottom,
        left,
        right,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Fast, SyntaxNode, TreeRecorder, Value};
    use ma_trace::covers;

    /// Charge T.35 du pays 0xB5 et du fournisseur ATSC sans contenu reconnu.
    const ATSC_OTHER: UserData = UserData::Other {
        country: Some(0xB5),
        provider: Some(0x31),
    };
    const NONE: UserData = UserData::Other {
        country: None,
        provider: None,
    };

    fn captions(total: u8, cea608: u8, dtvcc: u8) -> UserData {
        UserData::Captions(CcCount {
            total,
            cea608,
            dtvcc,
        })
    }

    fn read(data: &[u8], mpeg2: bool) -> (UserData, Vec<SyntaxNode>) {
        let size = u32::try_from(data.len()).unwrap();
        let mut f = Fast;
        let mut s = Syntax::new(data, &mut f);
        let fast = if mpeg2 {
            mpeg2_user_data(&mut s, size)
        } else {
            t35(&mut s, size)
        }
        .unwrap();
        assert!(s.faults.is_empty());
        let mut t = TreeRecorder::default();
        let mut s = Syntax::new(data, &mut t);
        let tree = if mpeg2 {
            mpeg2_user_data(&mut s, size)
        } else {
            t35(&mut s, size)
        }
        .unwrap();
        assert_eq!(fast, tree);
        assert_eq!(s.bits.bit_pos(), 8 * data.len() as u64, "{data:x?}");
        let bits: u64 = t.nodes.iter().map(|n| n.bit_len).sum();
        assert_eq!(bits, 8 * data.len() as u64, "{data:x?}");
        (tree, t.nodes)
    }

    fn value(nodes: &[SyntaxNode], name: &str) -> Option<Value> {
        nodes.iter().find(|n| n.name == name).and_then(|n| n.value)
    }

    fn t35_of(id: [u8; 4], body: &[u8]) -> Vec<u8> {
        let mut v = vec![0xB5, 0x00, 0x31];
        v.extend(id);
        v.extend(body);
        v
    }

    #[test]
    fn ga94_cc_data_gives_captions() {
        let (u, nodes) = read(&t35_of(*b"GA94", &[3, 0x42, 0xFF, 0xFC, 0x80]), false);
        // Deux paquets annoncés, aucun entier.
        assert_eq!(u, captions(2, 0, 0));
        assert_eq!(
            value(&nodes, "itu_t_t35_country_code"),
            Some(Value::U(0xB5))
        );
        assert_eq!(
            value(&nodes, "itu_t_t35_provider_code"),
            Some(Value::U(0x31))
        );
        assert_eq!(value(&nodes, "user_identifier"), Some(Value::U(GA94)));
        assert_eq!(value(&nodes, "user_data_type_code"), Some(Value::U(3)));
        assert_eq!(
            value(&nodes, "process_cc_data_flag"),
            Some(Value::Flag(true))
        );
        assert_eq!(value(&nodes, "cc_count"), Some(Value::U(2)));
        let last = nodes.last().unwrap();
        assert_eq!(
            (last.name, last.bit_len, last.value),
            ("itu_t_t35_payload_byte", 16, Some(Value::Opaque))
        );
        // Une seule octet de cc_data suffit, comme dans ma-es.
        assert_eq!(
            read(&t35_of(*b"GA94", &[3, 0x41]), false).0,
            captions(1, 0, 0)
        );
        for body in [&[3, 0x02][..], &[3, 0x40], &[3], &[6], &[4, 0x42], &[]] {
            assert_eq!(
                read(&t35_of(*b"GA94", body), false).0,
                ATSC_OTHER,
                "{body:x?}"
            );
        }
    }

    #[test]
    fn dtg1_afd_is_detailed() {
        let (u, nodes) = read(&t35_of(*b"DTG1", &[0x41, 0xF8]), false);
        assert_eq!(
            u,
            UserData::Afd {
                active_format: Some(8)
            }
        );
        let af = nodes.iter().find(|n| n.name == "active_format").unwrap();
        assert_eq!(
            (af.value, af.bit_len, af.bit_offset),
            (Some(Value::U(8)), 4, 68)
        );
        assert_eq!(
            read(&t35_of(*b"DTG1", &[0x01]), false).0,
            UserData::Afd {
                active_format: None
            }
        );
        // Drapeau à 1 sans l'octet suivant ; charge vide.
        assert_eq!(read(&t35_of(*b"DTG1", &[0x41]), false).0, ATSC_OTHER);
        assert_eq!(read(&t35_of(*b"DTG1", &[]), false).0, ATSC_OTHER);
    }

    #[test]
    fn other_t35_payloads_are_opaque() {
        for (data, country, provider) in [
            (
                vec![0xB4, 0x00, 0x31, b'G', b'A', b'9', b'4', 3, 0x42],
                Some(0xB4),
                Some(0x31),
            ),
            (
                vec![0xB5, 0x00, 0x2F, b'G', b'A', b'9', b'4', 3, 0x42],
                Some(0xB5),
                Some(0x2F),
            ),
            (
                vec![0xB5, 0x00, 0x31, b'X', b'Y', b'Z', b'W', 3, 0x42],
                Some(0xB5),
                Some(0x31),
            ),
            (vec![0xB5, 0x00, 0x31, b'G', b'A'], Some(0xB5), Some(0x31)),
            (vec![0xB5, 0x00], Some(0xB5), None),
            (vec![0x3D, 0x00, 0x31], Some(0x3D), None),
            (vec![0xFF, 0x12, 0x34], Some(0xFF), None),
            (vec![0xFF], Some(0xFF), None),
            (vec![], None, None),
        ] {
            assert_eq!(
                read(&data, false).0,
                UserData::Other { country, provider },
                "{data:x?}"
            );
        }
        let (_, nodes) = read(&[0xFF, 0x12, 0x34], false);
        assert_eq!(
            value(&nodes, "itu_t_t35_country_code_extension_byte"),
            Some(Value::U(0x12))
        );
    }

    #[test]
    fn mpeg2_user_data_uses_the_same_identifiers() {
        assert_eq!(
            read(b"GA94\x03\x42\xFF\xFC\x80\x80", true).0,
            captions(2, 1, 0)
        );
        let (u, nodes) = read(b"DTG1\x41\xF8", true);
        assert_eq!(
            u,
            UserData::Afd {
                active_format: Some(8)
            }
        );
        assert_eq!(value(&nodes, "active_format"), Some(Value::U(8)));
        for data in [&b"GA94\x03"[..], b"GA94\x04\x00", b"DTG1", b"GA", b""] {
            assert_eq!(read(data, true).0, NONE, "{data:x?}");
        }
        let (_, nodes) = read(b"ABCDEF", true);
        assert_eq!(nodes.last().unwrap().name, "user_data");
    }

    #[covers("SYN.SEI.02")]
    #[test]
    fn cc_data_20() {
        // 20 paquets : deux CEA-608 (un par champ), un début et douze suites DTVCC, cinq de
        // bourrage (`cc_valid` à 0).
        let mut body = vec![3, 0xD4, 0xFF];
        body.extend([0xFC, 0x94, 0x2C, 0xFD, 0x80, 0x80, 0xFF, 0x02, 0x21]);
        for _ in 0..12 {
            body.extend([0xFE, 0x41, 0x42]);
        }
        for _ in 0..5 {
            body.extend([0xFA, 0, 0]);
        }
        body.push(0xFF);
        let (u, nodes) = read(&t35_of(*b"GA94", &body), false);
        assert_eq!(u, captions(20, 2, 13));
        assert_eq!(value(&nodes, "cc_count"), Some(Value::U(20)));
        let types: Vec<_> = nodes
            .iter()
            .filter(|n| n.name == "cc_type")
            .map(|n| (n.idx.as_slice()[0], n.interp))
            .collect();
        assert_eq!(types.len(), 20);
        for (i, name) in [
            (0, "NTSC_CC_FIELD_1"),
            (1, "NTSC_CC_FIELD_2"),
            (2, "DTVCC_PACKET_START"),
            (19, "DTVCC_PACKET_DATA"),
        ] {
            assert_eq!(
                types[i],
                (u32::try_from(i).unwrap(), Some(Interp::Name(name)))
            );
        }
        // Tout est lu : rien d'opaque.
        assert!(nodes.iter().all(|n| n.value != Some(Value::Opaque)));
        // Mêmes octets en MPEG-2.
        let mpeg2 = [&b"GA94"[..], &body].concat();
        assert_eq!(read(&mpeg2, true).0, captions(20, 2, 13));
        // `process_cc_data_flag` nul : paquets lus, pas de sous-titres.
        body[1] = 0x94;
        let (u, nodes) = read(&t35_of(*b"GA94", &body), false);
        assert_eq!(u, ATSC_OTHER);
        assert_eq!(nodes.iter().filter(|n| n.name == "cc_type").count(), 20);
        // Liste coupée au milieu du 3e paquet : le reste est opaque.
        body[1] = 0xD4;
        let (u, nodes) = read(&t35_of(*b"GA94", &body[..3 + 8]), false);
        assert_eq!(u, captions(20, 2, 0));
        assert_eq!(nodes.last().unwrap().bit_len, 16);
    }

    #[covers("SYN.SEI.02")]
    #[test]
    fn bar_data_gives_lines_or_columns() {
        // Bandes horizontales, lignes 131 et 949, puis `marker_bits` de l'enveloppe.
        let (u, nodes) = read(
            &t35_of(*b"GA94", &[6, 0xCF, 0xC0, 131, 0xC3, 0xB5, 0xFF]),
            false,
        );
        let bars = BarData {
            top: Some(131),
            bottom: Some(949),
            ..BarData::default()
        };
        assert_eq!(u, UserData::Bars(bars));
        assert_eq!(
            value(&nodes, "line_number_start_of_bottom_bar"),
            Some(Value::U(949))
        );
        assert!(nodes.iter().all(|n| n.value != Some(Value::Opaque)));
        // Bandes verticales, en MPEG-2, sans `marker_bits` finaux.
        assert_eq!(
            read(b"GA94\x06\x3F\xC0\xEF\xC6\x90", true).0,
            UserData::Bars(BarData {
                left: Some(239),
                right: Some(1680),
                ..BarData::default()
            })
        );
        // Aucune barre ; valeur annoncée absente.
        assert_eq!(
            read(&t35_of(*b"GA94", &[6, 0x0F]), false).0,
            UserData::Bars(BarData::default())
        );
        assert_eq!(
            read(&t35_of(*b"GA94", &[6, 0xCF, 0xC0, 131, 0xC3]), false).0,
            ATSC_OTHER
        );
    }

    #[covers("SYN.SEI.02")]
    #[test]
    fn t35_unknown_provider() {
        let (u, nodes) = read(&[0xB5, 0x12, 0x34, 0xAA, 0xBB], false);
        assert_eq!(
            u,
            UserData::Other {
                country: Some(0xB5),
                provider: Some(0x1234)
            }
        );
        let code = |nodes: &[SyntaxNode]| {
            let n = nodes.iter().find(|n| n.name == "itu_t_t35_provider_code");
            n.map(|n| (n.value, n.interp)).unwrap()
        };
        assert_eq!(
            code(&nodes),
            (
                Some(Value::U(0x1234)),
                Some(msg(T35_UNKNOWN_PROVIDER, [0, 0]))
            )
        );
        assert_eq!(nodes.last().unwrap().bit_len, 16);
        // Un code de fournisseur n'a de sens que dans son pays.
        for (data, want) in [
            ([0xB5, 0x00, 0x31], Interp::Name("ATSC")),
            ([0xB4, 0x00, 0x50], Interp::Name("V-Nova (LCEVC)")),
            ([0xB4, 0x00, 0x31], msg(T35_UNKNOWN_PROVIDER, [0, 0])),
        ] {
            assert_eq!(code(&read(&data, false).1).1, Some(want), "{data:x?}");
        }
    }

    #[covers("SYN.SEI.02")]
    #[test]
    fn hdr10plus_header() {
        // Version 1, une fenêtre, puis des métadonnées non lues.
        let data = [0xB5, 0x00, 0x3C, 0x00, 0x01, 4, 1, 0x40, 0x12, 0x34];
        let (u, nodes) = read(&data, false);
        assert_eq!(
            u,
            UserData::Hdr10Plus {
                application_version: 1,
                windows: 1
            }
        );
        for (name, v) in [
            ("itu_t_t35_provider_oriented_code", 1),
            ("application_identifier", 4),
            ("application_version", 1),
            ("num_windows", 1),
        ] {
            assert_eq!(value(&nodes, name), Some(Value::U(v)), "{name}");
        }
        let last = nodes.last().unwrap();
        assert_eq!((last.bit_offset, last.bit_len), (58, 22));
        // Autre application, autre code, en-tête coupé : pas de HDR10+.
        let other = UserData::Other {
            country: Some(0xB5),
            provider: Some(0x3C),
        };
        for data in [
            &[0xB5, 0x00, 0x3C, 0x00, 0x01, 5, 1, 0x40][..],
            &[0xB5, 0x00, 0x3C, 0x00, 0x02, 4, 1, 0x40],
            &data[..7],
            &data[..4],
            &data[..3],
        ] {
            assert_eq!(read(data, false).0, other, "{data:x?}");
        }
        // Sans objet en MPEG-2, qui n'a pas d'en-tête T.35.
        assert_eq!(read(&data, true).0, NONE);
    }
}
