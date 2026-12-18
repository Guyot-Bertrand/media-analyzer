//! Matrice et plage de couleur d'une image décodée (M7, Tâche 8), lues sur l'image **décodée**,
//! avant toute mise à l'échelle : `colorspace` et `color_range` de l'`AVFrame`, ou le format
//! `yuvj420p` (plage pleine) d'une image logicielle dont la plage n'est pas renseignée.

use ma_decode::{ColorMatrix, ColorSpec};
use rsmpeg::avutil::AVFrame;
use rsmpeg::ffi;

/// Matrice déclarée par `colorspace` : BT.601 (`bt470bg`, `smpte170m`), BT.709, BT.2020 à
/// luminance non constante ; `None` pour toute autre valeur (non précisée, ou matrice non prise en
/// charge : même repli).
pub(crate) fn declared_matrix(colorspace: ffi::AVColorSpace) -> Option<ColorMatrix> {
    match colorspace {
        ffi::AVCOL_SPC_BT470BG | ffi::AVCOL_SPC_SMPTE170M => Some(ColorMatrix::Bt601),
        ffi::AVCOL_SPC_BT709 => Some(ColorMatrix::Bt709),
        ffi::AVCOL_SPC_BT2020_NCL => Some(ColorMatrix::Bt2020Ncl),
        _ => None,
    }
}

/// Plage déclarée : `color_range`, sinon le format `yuvj420p` (plage pleine) ; `None` si rien ne
/// la précise.
pub(crate) fn declared_range(range: ffi::AVColorRange, format: i32) -> Option<bool> {
    match range {
        ffi::AVCOL_RANGE_JPEG => Some(true),
        ffi::AVCOL_RANGE_MPEG => Some(false),
        _ => (format == ffi::AV_PIX_FMT_YUVJ420P).then_some(true),
    }
}

/// Matrice et plage de l'image décodée `frame`, de `height` lignes affichées.
pub(crate) fn of_frame(frame: &AVFrame, height: u32) -> ColorSpec {
    ColorSpec::resolve(
        declared_matrix(frame.colorspace),
        declared_range(frame.color_range, frame.format),
        height,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_matrices_are_declared_others_fall_back() {
        assert_eq!(
            declared_matrix(ffi::AVCOL_SPC_BT470BG),
            Some(ColorMatrix::Bt601)
        );
        assert_eq!(
            declared_matrix(ffi::AVCOL_SPC_SMPTE170M),
            Some(ColorMatrix::Bt601)
        );
        assert_eq!(
            declared_matrix(ffi::AVCOL_SPC_BT709),
            Some(ColorMatrix::Bt709)
        );
        assert_eq!(
            declared_matrix(ffi::AVCOL_SPC_BT2020_NCL),
            Some(ColorMatrix::Bt2020Ncl)
        );
        for other in [
            ffi::AVCOL_SPC_UNSPECIFIED,
            ffi::AVCOL_SPC_RGB,
            ffi::AVCOL_SPC_FCC,
            ffi::AVCOL_SPC_SMPTE240M,
            ffi::AVCOL_SPC_YCGCO,
            ffi::AVCOL_SPC_BT2020_CL,
            ffi::AVCOL_SPC_ICTCP,
        ] {
            assert_eq!(declared_matrix(other), None, "{other}");
        }
    }

    #[test]
    fn range_comes_from_the_frame_or_the_jpeg_format() {
        let p = ffi::AV_PIX_FMT_YUV420P;
        let j = ffi::AV_PIX_FMT_YUVJ420P;
        assert_eq!(declared_range(ffi::AVCOL_RANGE_JPEG, p), Some(true));
        assert_eq!(declared_range(ffi::AVCOL_RANGE_MPEG, p), Some(false));
        assert_eq!(declared_range(ffi::AVCOL_RANGE_UNSPECIFIED, p), None);
        assert_eq!(declared_range(ffi::AVCOL_RANGE_UNSPECIFIED, j), Some(true));
        // Une plage renseignée l'emporte sur le format.
        assert_eq!(declared_range(ffi::AVCOL_RANGE_MPEG, j), Some(false));
    }
}
