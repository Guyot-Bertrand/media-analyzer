//! Détection d'un flux élémentaire vidéo brut par son contenu (STRUCT.OPEN.03), et
//! correspondance partagée entre la classe de point d'accès lue dans l'AU et le [`RapKind`] de
//! l'index.
//!
//! [`detect_es`] est appelée après l'échec de la détection TS, sur la tête du fichier. Elle ne lit
//! que des codes de début et quelques octets d'en-tête : aucune allocation hors de la RBSP d'un SPS
//! H.264 (16 octets au plus), aucune panique sur une entrée quelconque.

use ma_bits::{BitError, BitReader, rbsp};
use ma_core::{Codec, RapKind};

use crate::RapClass;

/// `profile_idc` H.264 reconnus (Rec. H.264, 7.4.2.1.1).
const H264_PROFILES: [u8; 14] = [
    66, 77, 88, 100, 110, 122, 244, 44, 118, 128, 138, 139, 134, 135,
];
/// `level_idc` H.264 le plus haut (6.2).
const H264_MAX_LEVEL: u8 = 62;
/// `seq_parameter_set_id` H.264 le plus haut.
const H264_MAX_SPS_ID: u32 = 31;
/// Octets d'un SPS H.264 lus au plus (`profile_idc` … `seq_parameter_set_id`, échappement compris).
const H264_SPS_PREFIX: usize = 16;

/// Périodes des paquets TS (188, 192, 204, 208 octets).
const TS_PERIODS: [usize; 4] = [188, 192, 204, 208];
/// Octets de synchronisation consécutifs à la période d'un paquet TS (règle de
/// `ma_ts::detect_format`, que `ma-es` ne peut pas appeler : `ma-ts` dépend de `ma-es`).
const TS_SYNC_RUN: usize = 5;
/// Fenêtre de recherche du 1er octet de synchronisation.
const TS_WINDOW: usize = 64 * 1024;

/// Tête d'un transport stream (même règle que `ma_ts::detect_format`) : ses paquets portent des
/// NAL entiers, qui ne font pas pour autant un ES brut.
fn looks_like_ts(head: &[u8]) -> bool {
    let last = head.len().min(TS_WINDOW + 1);
    (0..last).any(|off| {
        head[off] == 0x47
            && TS_PERIODS
                .iter()
                .any(|p| (1..TS_SYNC_RUN).all(|k| head.get(off + k * p) == Some(&0x47)))
    })
}

/// Positions des premiers octets qui suivent chaque `00 00 01` de `data`.
fn units(data: &[u8]) -> impl Iterator<Item = usize> + '_ {
    let mut i = 0;
    std::iter::from_fn(move || {
        while i + 2 < data.len() {
            if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
                i += 3;
                return Some(i);
            }
            i += 1;
        }
        None
    })
}

/// Flux de programme MPEG (pack `BA` ou en-tête système `BB`) : ce n'est pas un ES brut.
fn is_program_stream(data: &[u8]) -> bool {
    units(data).any(|s| matches!(data.get(s), Some(0xBA | 0xBB)))
}

/// Un code de début suivi d'un octet dont le bit de poids fort vaut 1 : `forbidden_zero_bit` à 1
/// en H.264 et en HEVC, alors qu'en MPEG-2 ce sont les codes `B2` à `B8` (en-têtes de séquence,
/// d'extension, de GOP…). Un ES H.264 ou HEVC n'en a jamais (l'échappement interdit `00 00 01`
/// dans un NAL) : un seul suffit à écarter ces deux codecs. Sans cette règle, les codes de
/// tranche MPEG-2 `07`/`27` et `08`/`28` passaient pour un SPS et un PPS H.264 (relecture T10).
fn has_forbidden_nal_header(data: &[u8]) -> bool {
    units(data).any(|s| data.get(s).is_some_and(|&b| b & 0x80 != 0))
}

/// VPS, SPS et PPS HEVC présents, d'en-tête valide (`forbidden_zero_bit` 0, `nuh_layer_id` 0,
/// `nuh_temporal_id_plus1` 1).
fn is_hevc(data: &[u8]) -> bool {
    let mut seen = [false; 3];
    for s in units(data) {
        let Some(&[b0, b1]) = data.get(s..s + 2) else {
            continue;
        };
        // b0 : forbidden_zero_bit (1), nal_unit_type (6), bit de poids fort de nuh_layer_id (1) ;
        // b1 : 5 bits de nuh_layer_id, nuh_temporal_id_plus1 (3).
        if b0 & 0x81 != 0 || b1 != 0x01 {
            continue;
        }
        if let Some(slot) = (b0 >> 1)
            .checked_sub(32)
            .and_then(|k| seen.get_mut(usize::from(k)))
        {
            *slot = true;
        }
        if seen == [true; 3] {
            return true;
        }
    }
    false
}

/// `(profile_idc, level_idc, seq_parameter_set_id)` d'un SPS H.264.
fn sps_prefix(r: &mut BitReader<'_>) -> Result<(u64, u64, u32), BitError> {
    let profile = r.u(8)?;
    r.skip(8)?; // constraint_set*_flag, reserved_zero_2bits
    let level = r.u(8)?;
    Ok((profile, level, r.ue()?))
}

/// SPS H.264 plausible : profil connu, niveau et identifiant dans leurs bornes.
fn plausible_h264_sps(payload: &[u8]) -> bool {
    let head = rbsp(&payload[..payload.len().min(H264_SPS_PREFIX)]).data;
    sps_prefix(&mut BitReader::new(&head)).is_ok_and(|(profile, level, id)| {
        H264_PROFILES.iter().any(|&p| u64::from(p) == profile)
            && level <= u64::from(H264_MAX_LEVEL)
            && id <= H264_MAX_SPS_ID
    })
}

/// Un SPS H.264 plausible, puis un PPS, tous deux de `nal_ref_idc` non nul (7.4.1 : un jeu de
/// paramètres est toujours une référence).
fn is_h264(data: &[u8]) -> bool {
    let mut sps = false;
    for s in units(data) {
        let Some(&b) = data.get(s) else { continue };
        if b & 0x80 != 0 || b & 0x60 == 0 {
            continue;
        }
        match b & 0x1F {
            7 if !sps => sps = plausible_h264_sps(data.get(s + 1..).unwrap_or_default()),
            8 if sps => return true,
            _ => {}
        }
    }
    false
}

/// `sequence_header` MPEG-2 plausible : largeur et hauteur non nulles, `aspect_ratio_information`
/// 1 à 4, `frame_rate_code` 1 à 8.
fn is_mpeg2(data: &[u8]) -> bool {
    units(data).any(|s| {
        let Some(h) = data.get(s..s + 5) else {
            return false;
        };
        if h[0] != 0xB3 {
            return false;
        }
        let width = (u16::from(h[1]) << 4) | u16::from(h[2] >> 4);
        let height = (u16::from(h[2] & 0x0F) << 8) | u16::from(h[3]);
        let aspect = h[4] >> 4;
        let rate = h[4] & 0x0F;
        width != 0 && height != 0 && (1..=4).contains(&aspect) && (1..=8).contains(&rate)
    })
}

/// Codec d'un flux élémentaire vidéo brut d'après sa tête (STRUCT.OPEN.03), à appeler après
/// l'échec de la détection TS : une tête de transport stream (octets 0x47 à la période d'un
/// paquet, règle de `ma_ts::detect_format`) ou un flux de programme (`00 00 01 BA` ou `BB`) ⇒
/// `None`. Un code de début suivi d'un octet ≥ 0x80 écarte H.264 et HEVC (`forbidden_zero_bit`) :
/// seul MPEG-2 reste possible. Sinon HEVC (VPS, SPS et PPS d'en-tête valide), puis H.264 (SPS
/// plausible puis PPS, `nal_ref_idc` non nul), puis MPEG-2 (`sequence_header` plausible) : le
/// premier qui convient est rendu.
#[must_use]
pub fn detect_es(head: &[u8]) -> Option<Codec> {
    if looks_like_ts(head) || is_program_stream(head) {
        None
    } else if has_forbidden_nal_header(head) {
        is_mpeg2(head).then_some(Codec::Mpeg2)
    } else if is_hevc(head) {
        Some(Codec::Hevc)
    } else if is_h264(head) {
        Some(Codec::H264)
    } else if is_mpeg2(head) {
        Some(Codec::Mpeg2)
    } else {
        None
    }
}

/// Point d'accès de l'index ([`RapKind`]) d'une classe lue dans l'AU (correspondance partagée
/// par les index TS et ES brut) : `Intra { closed_gop: false, broken_link: true }` donne `Bla`.
/// Avec `closed_gop` à 1, `broken_link` est sans effet (ISO/CEI 13818-2 §6.3.8 : les B qui
/// suivent l'I ne sont prédites que depuis elle, la référence manquante n'est jamais lue) :
/// `Intra { closed_gop: true }`. Le reste : `pres_span` est
/// celui d'un `Recovery` (calculé par l'index, en présentation pour un TS, en décodage pour un
/// ES brut), ignoré pour les autres classes.
#[must_use]
pub fn rap_kind(rap: RapClass, pres_span: u32) -> RapKind {
    match rap {
        RapClass::None => RapKind::None,
        RapClass::Idr => RapKind::Idr,
        RapClass::Cra => RapKind::Cra,
        RapClass::Bla
        | RapClass::Intra {
            closed_gop: false,
            broken_link: true,
        } => RapKind::Bla,
        RapClass::Recovery { .. } => RapKind::Recovery { pres_span },
        RapClass::Intra { closed_gop, .. } => RapKind::Intra { closed_gop },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rap_classes_map_to_index_kinds() {
        assert_eq!(rap_kind(RapClass::None, 7), RapKind::None);
        assert_eq!(rap_kind(RapClass::Idr, 7), RapKind::Idr);
        assert_eq!(rap_kind(RapClass::Cra, 7), RapKind::Cra);
        assert_eq!(rap_kind(RapClass::Bla, 7), RapKind::Bla);
        assert_eq!(
            rap_kind(RapClass::Recovery { frame_cnt: 3 }, 7),
            RapKind::Recovery { pres_span: 7 }
        );
        for closed_gop in [false, true] {
            assert_eq!(
                rap_kind(
                    RapClass::Intra {
                        closed_gop,
                        broken_link: false
                    },
                    0
                ),
                RapKind::Intra { closed_gop }
            );
        }
        // ISO/CEI 13818-2 §6.3.8 : `broken_link` n'a d'effet que sur un GOP ouvert.
        assert_eq!(
            rap_kind(
                RapClass::Intra {
                    closed_gop: false,
                    broken_link: true
                },
                0
            ),
            RapKind::Bla
        );
        assert_eq!(
            rap_kind(
                RapClass::Intra {
                    closed_gop: true,
                    broken_link: true
                },
                0
            ),
            RapKind::Intra { closed_gop: true }
        );
    }

    #[test]
    fn start_codes_at_the_very_end_are_seen() {
        assert_eq!(units(&[0, 0, 1]).collect::<Vec<_>>(), [3]);
        assert_eq!(units(&[0, 0, 1, 0xBA]).collect::<Vec<_>>(), [3]);
        assert!(is_program_stream(&[0, 0, 1, 0xBB]));
        assert!(!is_program_stream(&[0, 0, 1]));
        // Code de début sans octet d'en-tête après lui.
        assert_eq!(detect_es(&[0, 0, 1]), None);
        assert!(!is_hevc(&[0, 0, 1, 0x40]));
    }

    #[test]
    fn transport_stream_heads_are_not_raw_es() {
        for period in TS_PERIODS {
            let mut ts = vec![0u8; 6 * period + 7];
            for k in 0..TS_SYNC_RUN {
                ts[3 + k * period] = 0x47;
            }
            assert!(looks_like_ts(&ts), "{period}");
            // Quatre octets de synchronisation seulement : pas un TS.
            ts[3 + (TS_SYNC_RUN - 1) * period] = 0;
            assert!(!looks_like_ts(&ts), "{period}");
        }
    }
}
