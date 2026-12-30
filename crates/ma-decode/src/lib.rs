//! Contrat de décodage de Media Analyzer : types d'images, viewport, source d'unités d'accès
//! et traits `Decoder` / `DecoderFactory`. Aucune dépendance `FFmpeg`, aucun `unsafe`.

mod blocks;
mod decoder;
#[cfg(any(test, feature = "fake"))]
pub mod fake;
mod navigator;
mod plan;
mod service;
mod types;

pub use blocks::{BlockAttr, BlockKind, BlockNode, BlockTree};
pub use decoder::{
    ConvertPath, DecodeError, DecodeErrorKind, DecodeEvent, DecodeMode, Decoder, DecoderFactory,
    DecoderStats, MAX_PENDING_EVENTS, ModePref, Received,
};
pub use ma_core::{
    AuReadError, AuSource, Codec, FrameEntry, Leading, PictureType, PtsOrder, RapKind,
};
pub use navigator::{Direction, FrameError, NavConfig, NavStats, Navigator};
pub use plan::{
    Exhausted, NotDecodable, first_decodable, first_decodable_within, first_rap_within,
    last_decodable, last_decodable_within, start_for, start_for_within,
};
pub use service::{FrameResult, FrameService, PrefetchConfig, Readiness};
pub use types::{
    ColorMatrix, ColorSpec, DecodedFrame, PixelLayout, Planes, Rect, SD_MAX_LINES, Size, Viewport,
    ViewportError,
};

#[cfg(test)]
mod tests {
    #[test]
    fn core_types_are_reexported() {
        let e: ma_core::FrameEntry = crate::FrameEntry {
            decode_idx: 0,
            pres_idx: 0,
            pts: 0,
            picture: crate::PictureType::I,
            rap: crate::RapKind::Idr,
            leading: crate::Leading::None,
            start_lost: false,
        };
        assert_eq!(e.picture, ma_core::PictureType::I);
        let _: ma_core::Codec = crate::Codec::H264;
    }
}
