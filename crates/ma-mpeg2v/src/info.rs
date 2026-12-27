//! Données de séquence tirées du bloc de séquence (DATA.SEQ.01).

use ma_bits::rules::RESERVED;
use ma_core::{Chroma, Codec, Interp, Label, Ratio, Scan, SeqInfo};

use crate::{Sequence, labels};

/// Données de séquence (ISO/IEC 13818-2 §6.3.3, §6.3.5) : profil et niveau de
/// `profile_and_level_indication` (« MPEG-1 » sans `sequence_extension`, niveau absent) ; taille
/// `horizontal_size` × `vertical_size`, taille codée arrondie aux macroblocs (paires de
/// macroblocs en hauteur pour une séquence entrelacée) ; DAR d'`aspect_ratio_information`
/// (code 1 : SAR 1:1, DAR tiré de la taille d'affichage, F18) ; balayage de
/// `progressive_sequence`.
#[must_use]
pub fn seq_info(seq: &Sequence) -> SeqInfo {
    let reserved = Interp::Msg(Label {
        id: RESERVED.id,
        args: [0, 0, 0, 0],
    });
    let (profile, level) = if seq.mpeg1 {
        (Interp::Name("MPEG-1"), None)
    } else {
        match seq
            .profile_and_level
            .and_then(labels::profile_and_level)
            .and_then(|pl| pl.split_once('@'))
        {
            Some((p, l)) => (Interp::Name(p), Some(Interp::Name(l))),
            None => (reserved, Some(reserved)),
        }
    };
    let progressive = seq.progressive_sequence.unwrap_or(true);
    let rows = if progressive { 16 } else { 32 };
    let ratio = |r: Option<(u32, u32)>| r.map(|(num, den)| Ratio { num, den });
    SeqInfo {
        codec: Codec::Mpeg2,
        profile,
        level,
        tier: None,
        width: seq.horizontal_size,
        height: seq.vertical_size,
        coded_width: seq.horizontal_size.div_ceil(16).saturating_mul(16),
        coded_height: seq.vertical_size.div_ceil(rows).saturating_mul(rows),
        frame_rate: ratio(seq.frame_rate()),
        scan: if progressive {
            Scan::Progressive
        } else {
            Scan::Interlaced
        },
        sar: ratio(seq.sar()),
        dar: ratio(seq.dar()),
        chroma: match seq.chroma_format {
            Some(2) => Chroma::C422,
            Some(3) => Chroma::C444,
            _ => Chroma::C420,
        },
        bit_depth_luma: 8,
        bit_depth_chroma: 8,
        ctb_size: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(num: u32, den: u32) -> Option<Ratio> {
        Ratio::reduced(num.into(), den.into())
    }

    fn sd() -> Sequence {
        Sequence {
            horizontal_size: 720,
            vertical_size: 576,
            aspect_ratio_information: 1,
            frame_rate_code: 3,
            profile_and_level: Some(0x48),
            progressive_sequence: Some(false),
            chroma_format: Some(1),
            ..Sequence::default()
        }
    }

    #[test]
    fn main_at_main_interlaced_square_pixels() {
        let s = seq_info(&sd());
        assert_eq!(s.codec, Codec::Mpeg2);
        assert_eq!(s.profile, Interp::Name("Main"));
        assert_eq!(s.level, Some(Interp::Name("Main")));
        assert_eq!(s.tier, None);
        assert_eq!((s.width, s.height), (720, 576));
        assert_eq!((s.coded_width, s.coded_height), (720, 576));
        assert_eq!(s.frame_rate, r(25, 1));
        assert_eq!(s.scan, Scan::Interlaced);
        // F18 : code 1 ⇒ SAR 1:1, DAR de la taille.
        assert_eq!((s.sar, s.dar), (r(1, 1), r(5, 4)));
        assert_eq!(s.chroma, Chroma::C420);
        assert_eq!((s.bit_depth_luma, s.ctb_size), (8, None));
    }

    #[test]
    fn dar_code_gives_sar_and_other_profiles() {
        let s = seq_info(&Sequence {
            aspect_ratio_information: 3,
            horizontal_size: 1440,
            vertical_size: 1080,
            profile_and_level: Some(0x82),
            progressive_sequence: Some(true),
            chroma_format: Some(2),
            ..sd()
        });
        assert_eq!((s.sar, s.dar), (r(4, 3), r(16, 9)));
        assert_eq!(
            (s.profile, s.level),
            (Interp::Name("4:2:2"), Some(Interp::Name("High")))
        );
        assert_eq!(s.coded_height, 1088);
        assert_eq!((s.scan, s.chroma), (Scan::Progressive, Chroma::C422));
        let reserved = seq_info(&Sequence {
            profile_and_level: Some(0x4F),
            ..sd()
        });
        assert!(matches!(reserved.profile, Interp::Msg(l) if l.id == "syn-reserved"));
        let mpeg1 = seq_info(&Sequence {
            mpeg1: true,
            vertical_size: 288,
            horizontal_size: 352,
            profile_and_level: None,
            progressive_sequence: None,
            chroma_format: None,
            ..sd()
        });
        assert_eq!((mpeg1.profile, mpeg1.level), (Interp::Name("MPEG-1"), None));
        assert_eq!(
            (mpeg1.scan, mpeg1.chroma),
            (Scan::Progressive, Chroma::C420)
        );
        assert_eq!(mpeg1.coded_height, 288);
    }
}
