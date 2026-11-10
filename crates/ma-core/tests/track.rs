//! Types des pistes : règle d'alignement de chaque nature de piste et d'unité.

use ma_core::{AlignRule, AudioCodec, Progress, TrackKind, UnitKind};

#[test]
fn track_kind_rules() {
    use AlignRule::{LastAtOrBefore, Overlap, StartsIn};
    let audio = [
        TrackKind::Audio(None),
        TrackKind::Audio(Some(AudioCodec::AacAdts)),
        TrackKind::Audio(Some(AudioCodec::AacLatm)),
        TrackKind::Audio(Some(AudioCodec::Ac3)),
        TrackKind::Audio(Some(AudioCodec::Eac3)),
        TrackKind::Audio(Some(AudioCodec::MpegAudio)),
    ];
    let all: Vec<TrackKind> = audio
        .into_iter()
        .chain([
            TrackKind::Subtitles,
            TrackKind::Teletext,
            TrackKind::Scte35,
            TrackKind::VideoOther,
            TrackKind::Data,
        ])
        .collect();
    // Une trame audio couvre une durée : toujours `Overlap`.
    for k in &all {
        assert_eq!(k.rule(UnitKind::AudioFrame), Overlap, "{k:?}");
    }
    // PES d'une piste audio (codec non reconnu), de sous-titres ou de télétexte : dernier à
    // l'instant de l'image ou avant.
    for k in audio
        .into_iter()
        .chain([TrackKind::Subtitles, TrackKind::Teletext])
    {
        assert_eq!(k.rule(UnitKind::Pes), LastAtOrBefore, "{k:?}");
        assert_eq!(k.rule(UnitKind::Section), StartsIn, "{k:?}");
    }
    // Événements : ce qui commence pendant l'image.
    for k in [TrackKind::Scte35, TrackKind::VideoOther, TrackKind::Data] {
        assert_eq!(k.rule(UnitKind::Pes), StartsIn, "{k:?}");
        assert_eq!(k.rule(UnitKind::Section), StartsIn, "{k:?}");
    }
}

#[test]
fn progress_is_shared() {
    let p = Progress {
        bytes_done: 1,
        bytes_total: 2,
        complete: false,
    };
    assert_eq!(p, Progress { ..p });
    assert_eq!(Progress::default().bytes_total, 0);
}
