//! Faits et données de séquence tirés du bloc de séquence (SHEET.FACT.01, DATA.SEQ.01).

use ma_bits::rules::RESERVED;
use ma_core::facts::{
    DeclaredRate, Entropy, FactId, FactUnit, LevelFact, PictureCoding, ProfileFact, VideoFacts,
};
use ma_core::{Chroma, Codec, Interp, Label, Ratio, Scan, SeqInfo};

use crate::{Sequence, labels};

/// Données de séquence (ISO/IEC 13818-2 §6.3.3, §6.3.5) : profil et niveau de
/// `profile_and_level_indication` (« MPEG-1 » sans `sequence_extension`, niveau absent) ; taille
/// `horizontal_size` × `vertical_size`, taille codée arrondie aux macroblocs (paires de
/// macroblocs en hauteur pour une séquence entrelacée) ; DAR d'`aspect_ratio_information`
/// (code 1 : SAR 1:1, DAR tiré de la taille d'affichage, F18) ; balayage de
/// `progressive_sequence`. Projection de [`facts`].
#[must_use]
pub fn seq_info(seq: &Sequence) -> SeqInfo {
    facts(seq).seq
}

/// `bit_rate_value` d'un flux MPEG-1 à débit variable (ISO/IEC 11172-2 §2.4.3.2) : aucun débit
/// déclaré.
const MPEG1_VARIABLE_RATE: u32 = 0x3_FFFF;

/// Faits déclarés par le bloc de séquence, avec leur origine ; ceux de l'image restent absents
/// (`ma_es::video_facts` les ajoute).
#[must_use]
pub fn facts(seq: &Sequence) -> VideoFacts {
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
    let mut f = VideoFacts::new(SeqInfo {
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
    });
    f.display_size = seq.display_size;
    f.coding = if progressive {
        PictureCoding::Frames
    } else {
        PictureCoding::FramesOrFields
    };
    f.output.low_delay = seq.low_delay;
    // Un seul octet pour le profil et le niveau.
    f.profile = seq.profile_and_level.map(|idc| ProfileFact {
        idc,
        ..ProfileFact::default()
    });
    f.level = seq.profile_and_level.map(|idc| LevelFact {
        idc,
        high_tier: None,
    });
    f.entropy = Some(Entropy::Vlc);
    f.video_format = seq.video_format;
    f.primaries = seq.colour_primaries;
    f.transfer = seq.transfer_characteristics;
    f.matrix = seq.matrix_coefficients;
    if seq.bit_rate != 0 && !(seq.mpeg1 && seq.bit_rate == MPEG1_VARIABLE_RATE) {
        f.bit_rate = Some(DeclaredRate::Vbv {
            bit_rate: u64::from(seq.bit_rate) * 400,
            buffer: u64::from(seq.vbv_buffer_size),
        });
    }
    sources(&mut f, seq);
    f
}

/// Origine de chaque fait déclaré. Sans `sequence_extension` (MPEG-1), le balayage et la
/// chrominance sont ceux de la norme : aucun champ.
fn sources(f: &mut VideoFacts, seq: &Sequence) {
    use FactUnit::{SequenceDisplayExtension, SequenceExtension, SequenceHeader};
    let extended = !seq.mpeg1;
    for (declared, fact, unit, field) in [
        (true, FactId::Size, SequenceHeader, "horizontal_size_value"),
        (
            seq.progressive_sequence.is_some(),
            FactId::Scan,
            SequenceExtension,
            "progressive_sequence",
        ),
        (
            f.seq.dar.is_some(),
            FactId::Aspect,
            SequenceHeader,
            "aspect_ratio_information",
        ),
        (
            seq.display_size.is_some(),
            FactId::Crop,
            SequenceDisplayExtension,
            "display_horizontal_size",
        ),
        (
            f.seq.frame_rate.is_some(),
            FactId::FrameRate,
            SequenceHeader,
            "frame_rate_code",
        ),
        (
            seq.low_delay.is_some(),
            FactId::OutputOrder,
            SequenceExtension,
            "low_delay",
        ),
        (
            f.profile.is_some(),
            FactId::Profile,
            SequenceExtension,
            "profile_and_level_indication",
        ),
        (
            f.level.is_some(),
            FactId::Level,
            SequenceExtension,
            "profile_and_level_indication",
        ),
        (
            extended && seq.chroma_format.is_some(),
            FactId::Chroma,
            SequenceExtension,
            "chroma_format",
        ),
        (
            f.primaries.is_some(),
            FactId::Primaries,
            SequenceDisplayExtension,
            "colour_primaries",
        ),
        (
            f.transfer.is_some(),
            FactId::Transfer,
            SequenceDisplayExtension,
            "transfer_characteristics",
        ),
        (
            f.matrix.is_some(),
            FactId::Matrix,
            SequenceDisplayExtension,
            "matrix_coefficients",
        ),
        (
            f.bit_rate.is_some(),
            FactId::Bitrate,
            SequenceHeader,
            "bit_rate_value",
        ),
    ] {
        f.sources.set_if(declared, fact, unit, field);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ma_core::facts::OutputOrderFact;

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

    /// Chaque champ va dans son fait : valeurs toutes différentes, égalité entière.
    #[ma_trace::covers("SHEET.FACT.01")]
    #[test]
    fn each_field_reaches_its_fact() {
        let seq = Sequence {
            bit_rate: 15_000,
            vbv_buffer_size: 1_835_008,
            low_delay: Some(true),
            display_size: Some((704, 560)),
            video_format: Some(1),
            colour_primaries: Some(5),
            transfer_characteristics: Some(4),
            matrix_coefficients: Some(6),
            ..sd()
        };
        let f = facts(&seq);
        let want = VideoFacts {
            display_size: Some((704, 560)),
            picture_rate: r(25, 1),
            coding: PictureCoding::FramesOrFields,
            output: OutputOrderFact {
                low_delay: Some(true),
                ..OutputOrderFact::default()
            },
            profile: Some(ProfileFact {
                idc: 0x48,
                ..ProfileFact::default()
            }),
            level: Some(LevelFact {
                idc: 0x48,
                high_tier: None,
            }),
            entropy: Some(Entropy::Vlc),
            video_format: Some(1),
            primaries: Some(5),
            transfer: Some(4),
            matrix: Some(6),
            bit_rate: Some(DeclaredRate::Vbv {
                bit_rate: 6_000_000,
                buffer: 1_835_008,
            }),
            sources: f.sources,
            ..VideoFacts::new(seq_info(&seq))
        };
        assert_eq!(f, want);
        // Débit variable d'un flux MPEG-1 : non déclaré.
        let variable = Sequence {
            mpeg1: true,
            bit_rate: MPEG1_VARIABLE_RATE,
            ..seq
        };
        assert_eq!(facts(&variable).bit_rate, None);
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
