//! Mire de barres (M7, Tâche 12 ; IMG.VIEW.01, niveau `unit`) : l'image 0 de `bars_8bit` et de
//! `bars_10bit` (même mire, HEVC sans perte), décodée à 100 % par le navigateur, est égale aux
//! zones de référence du manifeste, pixel par pixel et composante par composante, en logiciel et
//! en VA-API si un périphérique est présent ; ses couleurs sont celles que déclare le flux
//! (BT.709, plage limitée).

mod common;

use common::{navigator, never, source, whole};
use ma_decode::{ColorMatrix, ColorSpec, ModePref, PixelLayout, Planes};
use ma_testkit::{manifest, require_vaapi};

/// Échantillon de la composante `comp` (0 : Y, 1 : Cb, 2 : Cr) au pixel luma (`x`, `y`), à la
/// profondeur du flux (chroma 4:2:0 : échantillon du bloc 2 × 2 qui contient le pixel).
fn sample(img: &Planes, comp: usize, x: u32, y: u32) -> u32 {
    let (px, py) = if comp == 0 { (x, y) } else { (x / 2, y / 2) };
    let (px, py) = (px as usize, py as usize);
    let at8 = |plane: usize, offset: usize| {
        u32::from(img.planes[plane][py * img.strides[plane] as usize + offset])
    };
    let at16 = |plane: usize, offset: usize| {
        let i = py * img.strides[plane] as usize + 2 * offset;
        u32::from(u16::from_le_bytes([
            img.planes[plane][i],
            img.planes[plane][i + 1],
        ]))
    };
    match (img.layout, comp) {
        (PixelLayout::Planar8 | PixelLayout::SemiPlanar8, 0) => at8(0, px),
        (PixelLayout::Planar8, _) => at8(comp, px),
        (PixelLayout::SemiPlanar8, _) => at8(1, 2 * px + comp - 1),
        (PixelLayout::Planar10, 0) => at16(0, px),
        (PixelLayout::Planar10, _) => at16(comp, px),
        // P010 : bits de poids fort.
        (PixelLayout::SemiPlanar10, 0) => at16(0, px) >> 6,
        (PixelLayout::SemiPlanar10, _) => at16(1, 2 * px + comp - 1) >> 6,
    }
}

/// Préférences de décodage à essayer : logiciel, puis VA-API si un périphérique est présent.
fn prefs() -> Vec<ModePref> {
    let mut prefs = vec![ModePref::SoftwareOnly];
    if require_vaapi() {
        prefs.push(ModePref::Auto);
    }
    prefs
}

#[ma_trace::covers("IMG.VIEW.01")]
#[test]
fn decoded_bars_equal_the_manifest_zones() {
    for (name, depth) in [("bars_8bit", 8), ("bars_10bit", 10)] {
        let m = manifest(name);
        let zones = m.zones();
        assert_eq!(zones.len(), 10, "{name} : code, huit barres, damier");
        let full = m.dims();
        for pref in prefs() {
            let mut nav = navigator(source(name), pref);
            let f = nav.frame(0, whole(full), None, &never).unwrap();
            assert_eq!(f.full, full, "{name} {pref:?}");
            assert_eq!(
                f.color,
                ColorSpec {
                    matrix: ColorMatrix::Bt709,
                    full_range: false
                },
                "{name} {pref:?}"
            );
            let wide = matches!(
                f.image.layout,
                PixelLayout::Planar10 | PixelLayout::SemiPlanar10
            );
            assert_eq!(wide, depth == 10, "{name} {pref:?} : {:?}", f.image.layout);
            let mut checked = 0usize;
            for z in zones {
                let [zx, zy, zw, zh] = z.rect;
                for y in zy..zy + zh {
                    for x in zx..zx + zw {
                        let want = z.yuv_at(x, y);
                        let got = [0, 1, 2].map(|c| sample(&f.image, c, x, y));
                        assert_eq!(
                            got, want,
                            "{name} {pref:?} : zone {} au pixel ({x}, {y})",
                            z.name
                        );
                        checked += 1;
                    }
                }
            }
            assert_eq!(checked, 79_872, "{name} : pixels comparés");
        }
    }
}
