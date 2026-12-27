//! Cadre commun des messages SEI : H.264 §7.3.2.3.1, H.265 §7.3.5.
//!
//! `sei_message` commence par `payloadType` et `payloadSize`, chacun codé par des octets
//! `ff_byte` (0xFF) cumulés puis un dernier octet (`last_payload_type_byte`,
//! `last_payload_size_byte`). La charge est lue bornée à `payloadSize` octets ([`payload`]) :
//! une charge plus courte que sa syntaxe est une unité tronquée, même en lecture partielle, et
//! la lecture du message suivant reste possible.

use crate::labels::{chromaticity, luminance, msg, sat8, sat16, sat32, transfer_characteristics};
use crate::reader::BitError;
use crate::rules::UNSPECIFIED;
use crate::syntax::{Recorder, Rule, Syntax};
use ma_core::Interp;
use ma_core::hdr::{ContentLight, Mastering};

/// Valeur codée par octets 0xFF cumulés (`ff_byte`), puis le dernier octet `last`.
fn ff_coded<R: Recorder>(s: &mut Syntax<'_, '_, R>, last: &'static str) -> Result<u32, BitError> {
    let mut v = 0u32;
    loop {
        // L'octet est lu d'avance pour lui donner son nom.
        let b = s.bits.clone().u(8)?;
        if b == 0xFF {
            v = v.saturating_add(u32::try_from(s.u("ff_byte", 8)?).unwrap_or(0));
        } else {
            return Ok(v.saturating_add(u32::try_from(s.u(last, 8)?).unwrap_or(0)));
        }
    }
}

/// Lit `payload_type` et `payload_size` (octets 0xFF cumulés) ; rend (type, taille en octets).
/// `name` donne le nom normatif du type de charge (`Interp::Name` sur
/// `last_payload_type_byte`), propre à chaque norme.
pub fn sei_message_header<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    name: fn(u32) -> Option<&'static str>,
) -> Result<(u32, u32), BitError> {
    let ty = ff_coded(s, "last_payload_type_byte")?;
    if let Some(n) = name(ty) {
        s.interp(Interp::Name(n));
    }
    let size = ff_coded(s, "last_payload_size_byte")?;
    Ok((ty, size))
}

/// Charge de `size` octets lue par `f`, bornée à la charge (les positions restent celles de
/// l'unité ; la charge commence sur un octet, comme dans toute SEI). Une lecture au-delà de la
/// charge est une troncature fautive, même en lecture partielle : la charge est entière dans
/// les données. Le lecteur est laissé où `f` s'est arrêté.
///
/// Charge qui dépasse les données : avec l'unité entière, faute `size_rule` (`value` =
/// `size`) et arrêt ; en lecture partielle, `BitError::Truncated` sans faute (`End::Cut`).
pub fn payload<R: Recorder, T>(
    s: &mut Syntax<'_, '_, R>,
    size: u32,
    size_rule: &'static Rule,
    f: impl FnOnce(&mut Syntax<'_, '_, R>) -> Result<T, BitError>,
) -> Result<T, BitError> {
    let start = s.bits.bit_pos();
    let bits = 8 * u64::from(size);
    if bits > s.bits.bits_left() {
        if s.is_whole() {
            return s.stop(size_rule, i64::from(size));
        }
        return Err(BitError::Truncated {
            at_bit: start,
            wanted: u32::try_from(bits).unwrap_or(u32::MAX),
        });
    }
    let inner = s.bits.limited(start + bits);
    let outer = std::mem::replace(&mut s.bits, inner);
    let whole = s.set_whole(true);
    let r = f(s);
    s.set_whole(whole);
    let done = s.bits.bit_pos() - start;
    s.bits = outer;
    // `done` ≤ `bits` ≤ bits restants : ne peut pas échouer.
    let _ = s.bits.skip(done);
    r
}

/// `user_data_unregistered` : `uuid_iso_iec_11578` (16 octets indexés), puis
/// `user_data_payload_byte` opaque.
pub fn user_data_unregistered<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    size: u32,
) -> Result<[u8; 16], BitError> {
    let mut uuid = [0u8; 16];
    for (i, b) in (0u32..).zip(uuid.iter_mut()) {
        *b = u8::try_from(s.at(&[i]).u("uuid_iso_iec_11578", 8)?).unwrap_or(0);
    }
    let rest = u64::from(size.saturating_sub(16)) * 8;
    if rest > 0 {
        s.opaque("user_data_payload_byte", rest)?;
    }
    Ok(uuid)
}

/// `mastering_display_colour_volume` (type 137, même syntaxe en H.264 et HEVC).
pub fn mastering_display<R: Recorder>(s: &mut Syntax<'_, '_, R>) -> Result<Mastering, BitError> {
    let mut primaries = [(0, 0); 3];
    for (c, p) in (0u32..).zip(primaries.iter_mut()) {
        p.0 = coordinate(s.at(&[c]), "display_primaries_x")?;
        p.1 = coordinate(s.at(&[c]), "display_primaries_y")?;
    }
    Ok(Mastering {
        primaries,
        white: (
            coordinate(s, "white_point_x")?,
            coordinate(s, "white_point_y")?,
        ),
        max_luminance: mastering_luminance(s, "max_display_mastering_luminance")?,
        min_luminance: mastering_luminance(s, "min_display_mastering_luminance")?,
    })
}

/// Coordonnée chromatique, par pas de 0,00002.
fn coordinate<R: Recorder>(s: &mut Syntax<'_, '_, R>, name: &'static str) -> Result<u16, BitError> {
    let v = sat16(s.u(name, 16)?);
    s.interp(chromaticity(v));
    Ok(v)
}

/// Luminance du mastering display, par pas de 0,0001 cd/m².
fn mastering_luminance<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    name: &'static str,
) -> Result<u32, BitError> {
    let v = sat32(s.u(name, 32)?);
    s.interp(luminance(v));
    Ok(v)
}

/// Niveau de lumière en cd/m² ; 0 : non indiqué.
fn light_level<R: Recorder>(
    s: &mut Syntax<'_, '_, R>,
    name: &'static str,
) -> Result<u16, BitError> {
    let v = sat16(s.u(name, 16)?);
    s.interp(if v == 0 {
        msg(UNSPECIFIED, [])
    } else {
        luminance(u32::from(v) * 10_000)
    });
    Ok(v)
}

/// `content_light_level_info` (type 144, même syntaxe en H.264 et HEVC).
pub fn content_light<R: Recorder>(s: &mut Syntax<'_, '_, R>) -> Result<ContentLight, BitError> {
    Ok(ContentLight {
        max_cll: light_level(s, "max_content_light_level")?,
        max_fall: light_level(s, "max_pic_average_light_level")?,
    })
}

/// `alternative_transfer_characteristics` (type 147, même syntaxe en H.264 et HEVC) :
/// `preferred_transfer_characteristics`.
pub fn alternative_transfer<R: Recorder>(s: &mut Syntax<'_, '_, R>) -> Result<u8, BitError> {
    let v = sat8(s.u("preferred_transfer_characteristics", 8)?);
    s.interp(transfer_characteristics(v));
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::TRUNCATED;
    use crate::{Fast, TreeRecorder, Value};
    use ma_core::{MsgDef, Severity};

    static SIZE: Rule = Rule {
        def: MsgDef {
            id: "syn-test-sei-size",
            params: &["clause", "value"],
        },
        clause: "§0",
        severity: Severity::Error,
    };

    fn names(t: u32) -> Option<&'static str> {
        (t == 256).then_some("deux_cent_cinquante_six")
    }

    fn message<R: Recorder>(
        s: &mut Syntax<'_, '_, R>,
        want: u64,
    ) -> Result<(u32, u32, Option<u64>), BitError> {
        s.group("sei_message", |s| {
            let (ty, size) = sei_message_header(s, names)?;
            let v = payload(s, size, &SIZE, |s| {
                s.group("charge", |s| s.u("x", u32::try_from(want).unwrap()))
                    .ok()
                    .map_or(Ok(None), |v| {
                        let rest = s.bits.bits_left();
                        s.opaque("reste", rest)?;
                        Ok(Some(v))
                    })
            })?;
            Ok((ty, size, v))
        })
    }

    #[test]
    fn header_sums_ff_bytes_and_names_the_type() {
        let data = [0xFF, 0x01, 0xFF, 0xFF, 0x02, 0xAB];
        let mut t = TreeRecorder::default();
        let mut s = Syntax::new(&data, &mut t);
        let r = s.group("m", |s| sei_message_header(s, names));
        assert_eq!(r, Ok((256, 512)));
        assert_eq!(s.bits.bit_pos(), 40);
        let leaves: Vec<_> = t
            .nodes
            .iter()
            .filter(|n| n.value.is_some())
            .map(|n| (n.name, n.bit_offset, n.value))
            .collect();
        assert_eq!(
            leaves,
            [
                ("ff_byte", 0, Some(Value::U(255))),
                ("last_payload_type_byte", 8, Some(Value::U(1))),
                ("ff_byte", 16, Some(Value::U(255))),
                ("ff_byte", 24, Some(Value::U(255))),
                ("last_payload_size_byte", 32, Some(Value::U(2))),
            ]
        );
        assert_eq!(
            t.nodes[2].interp,
            Some(Interp::Name("deux_cent_cinquante_six"))
        );
        assert!(
            t.nodes
                .iter()
                .filter(|n| n.name != "last_payload_type_byte")
                .all(|n| n.interp.is_none())
        );
        // Sans nom : pas d'interprétation ; en-tête tronqué : erreur.
        let mut t = TreeRecorder::default();
        let mut s = Syntax::new(&[5, 0xFF], &mut t);
        assert!(s.group("m", |s| sei_message_header(s, names)).is_err());
        assert_eq!(s.faults.as_slice()[0].rule, &TRUNCATED);
        assert!(t.nodes.iter().all(|n| n.interp.is_none()));
    }

    #[test]
    fn payload_is_bounded_and_reading_goes_on() {
        // Type 4, taille 1 : la charge demande 12 bits, il n'y en a que 8.
        let data = [4, 1, 0xAA, 5, 1, 0xBB];
        for whole in [true, false] {
            let mut t = TreeRecorder::default();
            let mut s = if whole {
                Syntax::new(&data, &mut t)
            } else {
                Syntax::partial(&data, &mut t)
            };
            assert_eq!(message(&mut s, 12), Ok((4, 1, None)));
            // Faute de troncature dans les deux modes : la charge est entière dans les données.
            assert_eq!(s.faults.as_slice().len(), 1);
            assert_eq!(s.faults.as_slice()[0].rule, &TRUNCATED);
            assert_eq!(s.faults.as_slice()[0].bit, 16);
            // Le reste de la charge n'a pas été lu : le lecteur est en 16 ; on le place à la fin.
            assert_eq!(s.bits.bit_pos(), 16);
            s.bits.skip(8).unwrap();
            assert_eq!(message(&mut s, 4), Ok((5, 1, Some(0xB))));
            assert_eq!(s.bits.bit_pos(), 48);
            let reste = t.nodes.iter().find(|n| n.name == "reste").unwrap();
            assert_eq!((reste.bit_offset, reste.bit_len), (44, 4));
        }
    }

    #[test]
    fn payload_beyond_the_data_stops_or_is_cut() {
        let data = [6, 9, 0x40];
        let mut t = TreeRecorder::default();
        let mut s = Syntax::new(&data, &mut t);
        assert!(matches!(
            message(&mut s, 4),
            Err(BitError::Unreadable { .. })
        ));
        let f = s.faults.as_slice();
        assert_eq!((f.len(), f[0].rule, f[0].bit, f[0].value), (1, &SIZE, 8, 9));
        let size = t
            .nodes
            .iter()
            .find(|n| n.name == "last_payload_size_byte")
            .unwrap();
        assert_eq!(size.error, Some(&SIZE));
        // F12 : en lecture partielle, une taille qui dépasse les données n'est pas une faute.
        let mut f = Fast;
        let mut s = Syntax::partial(&data, &mut f);
        let r = message(&mut s, 4);
        assert_eq!(
            r,
            Err(BitError::Truncated {
                at_bit: 16,
                wanted: 72
            })
        );
        assert!(s.faults.is_empty());
    }

    #[test]
    fn unregistered_user_data_has_sixteen_uuid_leaves() {
        let mut data: Vec<u8> = (1..=16).collect();
        data.extend([0xAA, 0xBB]);
        let mut t = TreeRecorder::default();
        let mut s = Syntax::new(&data, &mut t);
        let uuid = s
            .group("user_data_unregistered", |s| user_data_unregistered(s, 18))
            .unwrap();
        assert_eq!(uuid[0], 1);
        assert_eq!(uuid[15], 16);
        let ids: Vec<_> = t
            .nodes
            .iter()
            .filter(|n| n.name == "uuid_iso_iec_11578")
            .map(|n| (n.idx.as_slice().to_vec(), n.bit_len))
            .collect();
        assert_eq!(ids.len(), 16);
        assert_eq!(ids[3], (vec![3], 8));
        let last = t.nodes.last().unwrap();
        assert_eq!(
            (last.name, last.bit_offset, last.bit_len, last.value),
            ("user_data_payload_byte", 128, 16, Some(Value::Opaque))
        );
        // Exactement 16 octets : pas de feuille opaque.
        let mut t = TreeRecorder::default();
        let mut s = Syntax::new(&data[..16], &mut t);
        user_data_unregistered(&mut s, 16).unwrap();
        assert_eq!(t.nodes.len(), 16);
    }
}
