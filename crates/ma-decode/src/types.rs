//! Types de base : géométrie, viewport et plans d'image (codec et entrées d'index : `ma-core`).

use crate::blocks::BlockTree;

/// Rectangle en pixels de l'image d'affichage : origine (`x`, `y`) en haut à gauche, largeur `w`
/// et hauteur `h`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// Dimensions en pixels (largeur `w`, hauteur `h`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Size {
    pub w: u32,
    pub h: u32,
}

/// Viewport invalide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ViewportError {
    /// Région sans intersection avec l'image, ou sortie de largeur ou de hauteur nulle.
    #[error("viewport vide")]
    Empty,
}

/// Région de l'image source et taille de sortie. Sert de clé de cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Viewport {
    /// Partie de l'image source à rendre, en pixels de l'image d'affichage.
    pub region: Rect,
    /// Taille de l'image rendue : la région est mise à cette échelle (réduite si plus petite).
    pub out: Size,
}

/// Arrondit au pair inférieur, avec un minimum de 2.
fn even_floor(v: u64) -> u32 {
    u32::try_from(v & !1).unwrap_or(!1).max(2)
}

impl Viewport {
    /// Image entière, réduite pour tenir dans `area` (ratio conservé, dimensions paires), sans
    /// agrandissement.
    #[must_use]
    pub fn fit(frame: Size, area: Size) -> Viewport {
        let region = Rect {
            x: 0,
            y: 0,
            w: frame.w,
            h: frame.h,
        };
        let (fw, fh) = (u64::from(frame.w), u64::from(frame.h));
        let (aw, ah) = (u64::from(area.w), u64::from(area.h));
        let out = if fw <= aw && fh <= ah {
            frame
        } else if fw * ah >= fh * aw {
            // Limité par la largeur.
            Size {
                w: even_floor(aw),
                h: even_floor(fh * aw / fw),
            }
        } else {
            Size {
                w: even_floor(fw * ah / fh),
                h: even_floor(ah),
            }
        };
        Viewport { region, out }
    }

    /// Région affichée à l'échelle 1:1 (zoom ≥ 100 %) : la sortie a la taille de la région.
    ///
    /// `_frame` n'est pas lu : la région n'est pas bornée ici mais par [`Viewport::normalized`],
    /// que le décodeur applique avec la taille réelle de l'image. Le paramètre garde la signature
    /// du contrat de M1 (symétrique de [`Viewport::fit`]).
    #[must_use]
    pub fn region_1to1(_frame: Size, region: Rect) -> Viewport {
        Viewport {
            region,
            out: Size {
                w: region.w,
                h: region.h,
            },
        }
    }

    /// Borne la région à l'image, l'aligne sur des coordonnées paires (origine arrondie vers le
    /// bas, fin vers le haut, dans la limite de l'image) et borne la sortie à la région.
    pub fn normalized(self, frame: Size) -> Result<Viewport, ViewportError> {
        let r = self.region;
        let x0 = r.x.min(frame.w);
        let y0 = r.y.min(frame.h);
        let x1 = r.x.saturating_add(r.w).min(frame.w);
        let y1 = r.y.saturating_add(r.h).min(frame.h);
        if x1 <= x0 || y1 <= y0 || self.out.w == 0 || self.out.h == 0 {
            return Err(ViewportError::Empty);
        }
        let x0 = x0 & !1;
        let y0 = y0 & !1;
        let x1 = x1.saturating_add(x1 & 1).min(frame.w);
        let y1 = y1.saturating_add(y1 & 1).min(frame.h);
        let region = Rect {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        };
        let out = Size {
            w: self.out.w.min(region.w),
            h: self.out.h.min(region.h),
        };
        Ok(Viewport { region, out })
    }

    /// Vrai si la sortie est plus petite que la région (image approchée, en 8 bits).
    #[must_use]
    pub fn is_reduced(&self) -> bool {
        self.out.w < self.region.w || self.out.h < self.region.h
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PixelLayout {
    Planar8,
    /// `u16` petit-boutiste, bits de poids faible.
    Planar10,
    /// NV12.
    SemiPlanar8,
    /// P010, bits de poids fort.
    SemiPlanar10,
}

/// Image en plans compactés. `strides` est en **octets** pour tous les layouts, 16 bits compris
/// (au moins `2 × largeur` pour `Planar10` et `SemiPlanar10`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planes {
    pub layout: PixelLayout,
    pub size: Size,
    pub planes: Vec<Vec<u8>>,
    pub strides: Vec<u32>,
}

impl Planes {
    /// Taille totale en octets de tous les plans.
    #[must_use]
    pub fn byte_len(&self) -> usize {
        self.planes.iter().map(Vec::len).sum()
    }
}

/// Matrice de passage `Y'CbCr` → `R'G'B'` du flux (coefficients Kr, Kb).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColorMatrix {
    /// UIT-R BT.601 (Kr 0,299, Kb 0,114).
    Bt601,
    /// UIT-R BT.709 (Kr 0,2126, Kb 0,0722).
    Bt709,
    /// UIT-R BT.2020, luminance non constante (Kr 0,2627, Kb 0,0593).
    Bt2020Ncl,
}

impl ColorMatrix {
    /// Matrice d'un code `matrix_coefficients` (UIT-T H.273, table E-5 de H.264 et H.265, et
    /// MPEG-2 §6.3.6) : 1 ⇒ BT.709, 5 et 6 ⇒ BT.601, 9 ⇒ BT.2020 à luminance non constante ;
    /// `None` pour tout autre code (non précisée ou matrice non prise en charge : même repli).
    #[must_use]
    pub fn from_code(code: u8) -> Option<ColorMatrix> {
        match code {
            1 => Some(ColorMatrix::Bt709),
            5 | 6 => Some(ColorMatrix::Bt601),
            9 => Some(ColorMatrix::Bt2020Ncl),
            _ => None,
        }
    }
}

/// Matrice et plage de couleur d'une image décodée, telles que le rendu doit les appliquer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ColorSpec {
    pub matrix: ColorMatrix,
    /// Plage pleine (0 à 2^n − 1) ; sinon limitée (16 à 235, 16 à 240 en chroma, sur 8 bits).
    pub full_range: bool,
}

/// Hauteur (lignes) jusqu'à laquelle une matrice non précisée est BT.601 ; BT.709 au-delà.
pub const SD_MAX_LINES: u32 = 576;

impl ColorSpec {
    /// Valeurs à appliquer à une image de `height` lignes : la matrice déclarée par le flux si
    /// elle est l'une des trois connues (`None` : non précisée ou autre), sinon BT.601 jusqu'à
    /// [`SD_MAX_LINES`] lignes et BT.709 au-delà ; plage non précisée : limitée.
    #[must_use]
    pub fn resolve(
        declared: Option<ColorMatrix>,
        full_range: Option<bool>,
        height: u32,
    ) -> ColorSpec {
        let fallback = if height <= SD_MAX_LINES {
            ColorMatrix::Bt601
        } else {
            ColorMatrix::Bt709
        };
        ColorSpec {
            matrix: declared.unwrap_or(fallback),
            full_range: full_range.unwrap_or(false),
        }
    }
}

/// Image décodée pour un viewport donné.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedFrame {
    pub pres_idx: u32,
    pub viewport: Viewport,
    pub image: Planes,
    pub corrupt: bool,
    /// Taille d'affichage réelle de l'image décodée.
    pub full: Size,
    /// Matrice et plage de couleur de l'image : celles que déclare la séquence active de son AU
    /// (jeux de paramètres lus par le navigateur), sinon le repli de [`ColorSpec::resolve`] ;
    /// elles suivent un changement de séquence.
    pub color: ColorSpec,
    pub blocks: Option<BlockTree>,
}

#[cfg(test)]
mod tests {
    use super::*;

    const UHD: Size = Size { w: 3840, h: 2160 };

    #[test]
    fn viewport_fit_keeps_aspect_ratio() {
        let v = Viewport::fit(UHD, Size { w: 1920, h: 1080 });
        assert_eq!(
            v.region,
            Rect {
                x: 0,
                y: 0,
                w: 3840,
                h: 2160
            }
        );
        assert_eq!(v.out, Size { w: 1920, h: 1080 });
        let v = Viewport::fit(UHD, Size { w: 1000, h: 1000 });
        assert_eq!(v.out, Size { w: 1000, h: 562 });
        let v = Viewport::fit(Size { w: 1080, h: 1920 }, Size { w: 1000, h: 1000 });
        assert_eq!(v.out, Size { w: 562, h: 1000 });
    }

    #[test]
    fn viewport_fit_never_enlarges() {
        let small = Size { w: 640, h: 360 };
        let v = Viewport::fit(small, Size { w: 1920, h: 1080 });
        assert_eq!(v.out, small);
        assert!(!v.is_reduced());
    }

    #[test]
    fn viewport_normalization() {
        let frame = Size { w: 1280, h: 720 };
        let vp = |x, y, w, h, ow, oh| Viewport {
            region: Rect { x, y, w, h },
            out: Size { w: ow, h: oh },
        };
        // Alignement sur le pair.
        let n = vp(1, 1, 9, 9, 9, 9).normalized(frame).unwrap();
        assert_eq!(
            n.region,
            Rect {
                x: 0,
                y: 0,
                w: 10,
                h: 10
            }
        );
        assert_eq!(n.out, Size { w: 9, h: 9 });
        // Région débordante bornée.
        let n = vp(1200, 700, 500, 500, 80, 20).normalized(frame).unwrap();
        assert_eq!(
            n.region,
            Rect {
                x: 1200,
                y: 700,
                w: 80,
                h: 20
            }
        );
        // Taille d'image inconnue (bornes à u32::MAX) : pas de dépassement.
        let unknown = Size {
            w: u32::MAX,
            h: u32::MAX,
        };
        let n = vp(u32::MAX - 4, u32::MAX - 4, u32::MAX, u32::MAX, 8, 8)
            .normalized(unknown)
            .unwrap();
        assert_eq!(n.region.x, u32::MAX - 5);
        assert_eq!(n.region.x + n.region.w, u32::MAX);
        assert_eq!(n.region.y + n.region.h, u32::MAX);
        // Région vide, ou entièrement hors image, ou sortie vide.
        assert_eq!(
            vp(0, 0, 0, 10, 1, 1).normalized(frame),
            Err(ViewportError::Empty)
        );
        assert_eq!(
            vp(1280, 0, 10, 10, 10, 10).normalized(frame),
            Err(ViewportError::Empty)
        );
        assert_eq!(
            vp(0, 0, 10, 10, 0, 10).normalized(frame),
            Err(ViewportError::Empty)
        );
        // Sortie supérieure à la région bornée.
        let n = vp(0, 0, 100, 100, 500, 50).normalized(frame).unwrap();
        assert_eq!(n.out, Size { w: 100, h: 50 });
        // Image de taille impaire : la fin reste dans l'image.
        let n = vp(0, 0, 100, 100, 100, 100)
            .normalized(Size { w: 99, h: 99 })
            .unwrap();
        assert_eq!(
            n.region,
            Rect {
                x: 0,
                y: 0,
                w: 99,
                h: 99
            }
        );
        // Idempotence.
        assert_eq!(n.normalized(Size { w: 99, h: 99 }), Ok(n));
    }

    #[test]
    fn is_reduced() {
        let frame = Size { w: 1920, h: 1080 };
        assert!(Viewport::fit(frame, Size { w: 960, h: 540 }).is_reduced());
        let region = Rect {
            x: 10,
            y: 10,
            w: 200,
            h: 100,
        };
        let v = Viewport::region_1to1(frame, region);
        assert_eq!(v.out, Size { w: 200, h: 100 });
        assert!(!v.is_reduced());
        // Une réduction sur un seul axe suffit.
        let narrower = Viewport {
            region,
            out: Size { w: 199, h: 100 },
        };
        let shorter = Viewport {
            region,
            out: Size { w: 200, h: 99 },
        };
        assert!(narrower.is_reduced());
        assert!(shorter.is_reduced());
    }

    #[test]
    fn planes_byte_len() {
        let planes = Planes {
            layout: PixelLayout::SemiPlanar8,
            size: Size { w: 1920, h: 1080 },
            planes: vec![vec![0; 1920 * 1080], vec![0; 1920 * 540]],
            strides: vec![1920, 1920],
        };
        assert_eq!(planes.byte_len(), 3_110_400);
        assert!(planes.byte_len() < 4 * 1024 * 1024);
    }

    #[test]
    fn decoded_frame_without_blocks() {
        let frame = Size { w: 2, h: 2 };
        let d = DecodedFrame {
            pres_idx: 0,
            viewport: Viewport::fit(frame, frame),
            image: Planes {
                layout: PixelLayout::Planar8,
                size: frame,
                planes: vec![vec![0; 4]],
                strides: vec![2],
            },
            corrupt: false,
            full: frame,
            color: ColorSpec::resolve(None, None, frame.h),
            blocks: None,
        };
        assert_eq!(d.clone(), d);
    }

    #[test]
    fn color_spec_keeps_a_declared_matrix() {
        for m in [
            ColorMatrix::Bt601,
            ColorMatrix::Bt709,
            ColorMatrix::Bt2020Ncl,
        ] {
            for h in [480, 576, 720, 2160] {
                assert_eq!(ColorSpec::resolve(Some(m), Some(false), h).matrix, m);
            }
        }
    }

    #[test]
    fn matrix_codes_follow_h273() {
        assert_eq!(ColorMatrix::from_code(1), Some(ColorMatrix::Bt709));
        assert_eq!(ColorMatrix::from_code(5), Some(ColorMatrix::Bt601));
        assert_eq!(ColorMatrix::from_code(6), Some(ColorMatrix::Bt601));
        assert_eq!(ColorMatrix::from_code(9), Some(ColorMatrix::Bt2020Ncl));
        // 0 RVB, 2 non précisée, 4 FCC, 7 SMPTE 240M, 8 YCgCo, 10 BT.2020 CL, 14 ICtCp.
        for other in [0, 2, 3, 4, 7, 8, 10, 11, 12, 13, 14, 255] {
            assert_eq!(ColorMatrix::from_code(other), None, "{other}");
        }
    }

    #[test]
    fn color_spec_falls_back_on_the_height() {
        assert_eq!(
            ColorSpec::resolve(None, None, 576).matrix,
            ColorMatrix::Bt601
        );
        assert_eq!(
            ColorSpec::resolve(None, None, 480).matrix,
            ColorMatrix::Bt601
        );
        assert_eq!(
            ColorSpec::resolve(None, None, 577).matrix,
            ColorMatrix::Bt709
        );
        assert_eq!(
            ColorSpec::resolve(None, None, 2160).matrix,
            ColorMatrix::Bt709
        );
    }

    #[test]
    fn color_spec_range_defaults_to_limited() {
        assert!(!ColorSpec::resolve(None, None, 720).full_range);
        assert!(!ColorSpec::resolve(Some(ColorMatrix::Bt709), Some(false), 720).full_range);
        assert!(ColorSpec::resolve(Some(ColorMatrix::Bt709), Some(true), 720).full_range);
        assert!(ColorSpec::resolve(None, Some(true), 576).full_range);
    }
}
