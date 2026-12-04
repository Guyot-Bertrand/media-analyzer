//! Données utilisateur communes aux trois normes : `user_data_registered_itu_t_t35` des SEI
//! (H.264 §D.1.6, H.265 §D.2.6) et `user_data` MPEG-2 (ISO/CEI 13818-2 §6.2.2.2.2).
//!
//! Deux charges sont détaillées, derrière le pays 0xB5 (États-Unis) et le fournisseur 0x0031
//! (ATSC) en T.35 :
//! - « GA94 » (ATSC A/53 partie 4) : `user_data_type_code`, et pour 0x03 l'en-tête de
//!   `cc_data` ; des sous-titres sont présents si `process_cc_data_flag` vaut 1 et `cc_count`
//!   n'est pas nul (comme `ff_parse_a53_cc` de `FFmpeg`) ;
//! - « DTG1 » : `afd_data` (ETSI TS 101 154 annexe B) : un bit à 0, `active_format_flag`, six
//!   bits réservés `000001` ; si le drapeau vaut 1, quatre bits réservés `1111` et
//!   `active_format`.
//!
//! Le reste de la charge est une feuille opaque. Une charge trop courte pour la partie détaillée
//! est rendue opaque sans faute : ce ne sont pas des éléments de la norme vidéo.

use crate::reader::BitError;
use crate::syntax::{Recorder, Syntax};

/// Contenu reconnu des données utilisateur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserData {
    /// `afd_data` ; `active_format` absent quand `active_format_flag` vaut 0.
    Afd {
        active_format: Option<u8>,
    },
    /// « GA94 » 0x03 avec `cc_data` utile.
    Captions,
    Other,
}

const GA94: u64 = u32::from_be_bytes(*b"GA94") as u64;
const DTG1: u64 = u32::from_be_bytes(*b"DTG1") as u64;

/// Octets restants de la charge commencée en `start` (taille `size` octets).
fn left<R: Recorder>(s: &Syntax<'_, '_, R>, start: u64, size: u32) -> u64 {
    (u64::from(size) * 8).saturating_sub(s.bits.bit_pos() - start) / 8
}

/// Feuille opaque `name` jusqu'à la fin de la charge, s'il en reste.
fn rest<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    name: &'static str,
    start: u64,
    size: u32,
) -> Result<(), BitError> {
    let n = left(s, start, size);
    if n > 0 {
        s.opaque(name, n * 8)?;
    }
    Ok(())
}

/// `user_data_registered_itu_t_t35` : pays, fournisseur, `user_identifier` ; « DTG1 » et
/// « GA94 » détaillés, le reste opaque (`itu_t_t35_payload_byte`).
pub fn t35<R: Recorder>(s: &mut Syntax<'_, '_, R>, size: u32) -> Result<UserData, BitError> {
    let start = s.bits.bit_pos();
    let mut found = UserData::Other;
    if left(s, start, size) >= 1 {
        let country = s.u("itu_t_t35_country_code", 8)?;
        if country == 0xFF && left(s, start, size) >= 1 {
            s.u("itu_t_t35_country_code_extension_byte", 8)?;
        } else if country == 0xB5 && left(s, start, size) >= 2 {
            let provider = s.u("itu_t_t35_provider_code", 16)?;
            if provider == 0x0031 {
                found = identified(s, start, size)?;
            }
        }
    }
    rest(s, "itu_t_t35_payload_byte", start, size)?;
    Ok(found)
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
    Ok(found)
}

/// `user_identifier` et la structure qu'il annonce.
fn identified<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    start: u64,
    size: u32,
) -> Result<UserData, BitError> {
    if left(s, start, size) < 4 {
        return Ok(UserData::Other);
    }
    match s.u("user_identifier", 32)? {
        GA94 if left(s, start, size) >= 1 => {
            if s.u("user_data_type_code", 8)? != 3 || left(s, start, size) < 1 {
                return Ok(UserData::Other);
            }
            s.flag("process_em_data_flag")?;
            let process = s.flag("process_cc_data_flag")?;
            s.flag("additional_data_flag")?;
            let count = s.u("cc_count", 5)?;
            Ok(if process && count > 0 {
                UserData::Captions
            } else {
                UserData::Other
            })
        }
        DTG1 if left(s, start, size) >= 1 => {
            s.u("zero_bit", 1)?;
            let flag = s.flag("active_format_flag")?;
            s.u("reserved", 6)?;
            if !flag {
                return Ok(UserData::Afd {
                    active_format: None,
                });
            }
            if left(s, start, size) < 1 {
                return Ok(UserData::Other);
            }
            s.u("reserved", 4)?;
            let af = s.u("active_format", 4)?;
            Ok(UserData::Afd {
                active_format: Some(u8::try_from(af).unwrap_or(0)),
            })
        }
        _ => Ok(UserData::Other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Fast, SyntaxNode, TreeRecorder, Value};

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
        assert_eq!(u, UserData::Captions);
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
            ("itu_t_t35_payload_byte", 24, Some(Value::Opaque))
        );
        // Une seule octet de cc_data suffit, comme dans ma-es.
        assert_eq!(
            read(&t35_of(*b"GA94", &[3, 0x41]), false).0,
            UserData::Captions
        );
        for body in [&[3, 0x02][..], &[3, 0x40], &[3], &[6, 0x42], &[]] {
            assert_eq!(
                read(&t35_of(*b"GA94", body), false).0,
                UserData::Other,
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
        assert_eq!(read(&t35_of(*b"DTG1", &[0x41]), false).0, UserData::Other);
        assert_eq!(read(&t35_of(*b"DTG1", &[]), false).0, UserData::Other);
    }

    #[test]
    fn other_t35_payloads_are_opaque() {
        for data in [
            vec![0xB4, 0x00, 0x31, b'G', b'A', b'9', b'4', 3, 0x42],
            vec![0xB5, 0x00, 0x2F, b'G', b'A', b'9', b'4', 3, 0x42],
            vec![0xB5, 0x00, 0x31, b'X', b'Y', b'Z', b'W', 3, 0x42],
            vec![0xB5, 0x00, 0x31, b'G', b'A'],
            vec![0xB5, 0x00],
            vec![0xFF, 0x12, 0x34],
            vec![0xFF],
            vec![],
        ] {
            assert_eq!(read(&data, false).0, UserData::Other, "{data:x?}");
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
            UserData::Captions
        );
        let (u, nodes) = read(b"DTG1\x41\xF8", true);
        assert_eq!(
            u,
            UserData::Afd {
                active_format: Some(8)
            }
        );
        assert_eq!(value(&nodes, "active_format"), Some(Value::U(8)));
        for data in [&b"GA94\x03"[..], b"GA94\x06\x00", b"DTG1", b"GA", b""] {
            assert_eq!(read(data, true).0, UserData::Other, "{data:x?}");
        }
        let (_, nodes) = read(b"ABCDEF", true);
        assert_eq!(nodes.last().unwrap().name, "user_data");
    }
}
