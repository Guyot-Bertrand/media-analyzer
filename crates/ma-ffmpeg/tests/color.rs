//! Couleurs du flux (M7, Tâche 8) : matrice et plage lues sur l'image décodée, avant toute mise à
//! l'échelle ; la réduction (zoom Ajusté) ne convertit ni la matrice ni la plage (même image qu'à
//! 100 %, à 2 près par composante), en logiciel (libswscale) comme en VA-API (VPP).

mod common;

use common::{quiet_ffmpeg, require_vpp};
use ma_decode::{
    AuSource, ColorMatrix, ColorSpec, ConvertPath, DecodeMode, Decoder, ModePref, PixelLayout,
    Planes, Received, Rect, Size, Viewport,
};
use ma_ffmpeg::{FfmpegDecoder, FfmpegFactory};
use ma_testkit::{corpus_file, manifest, require_vaapi};
use ma_ts::TsAuSource;

fn open(src: &TsAuSource, pref: ModePref) -> FfmpegDecoder {
    quiet_ffmpeg();
    FfmpegFactory { render_node: None }
        .open_decoder(src.codec(), pref)
        .unwrap()
}

/// Les `n` premières images sorties, converties pour `vp` : (plans, taille, couleurs).
fn decode(
    d: &mut FfmpegDecoder,
    src: &TsAuSource,
    n: usize,
    vp: Viewport,
) -> Vec<(Planes, Size, ColorSpec)> {
    let mut out = Vec::new();
    let mut buf = Vec::new();
    let mut next = 0;
    let mut eof = false;
    while out.len() < n {
        match d.receive(&|_| Some(vp)).unwrap() {
            Received::Frame {
                image, full, color, ..
            } => out.push((image, full, color)),
            Received::NeedInput if next < src.len() => {
                src.read_au(next, &mut buf).unwrap();
                d.send(src.entry(next).unwrap().pts, &buf).unwrap();
                next += 1;
            }
            Received::NeedInput if !eof => {
                d.send_eof().unwrap();
                eof = true;
            }
            r => panic!("sortie inattendue : {r:?}"),
        }
    }
    out
}

fn whole(full: Size) -> Viewport {
    Viewport::region_1to1(
        full,
        Rect {
            x: 0,
            y: 0,
            w: full.w,
            h: full.h,
        },
    )
}

/// Préférences de décodage à essayer : logiciel, puis VA-API si un périphérique est présent.
fn prefs() -> Vec<ModePref> {
    let mut prefs = vec![ModePref::SoftwareOnly];
    if require_vaapi() {
        prefs.push(ModePref::Auto);
    }
    prefs
}

const fn spec(matrix: ColorMatrix, full_range: bool) -> ColorSpec {
    ColorSpec { matrix, full_range }
}

#[test]
fn decoded_frames_carry_the_stream_colors() {
    for (name, want) in [
        ("h264_576p_bt601", spec(ColorMatrix::Bt601, false)),
        // Matrice déclarée : l'emporte sur le repli (BT.709 à 720 lignes).
        ("h264_720p_full_range", spec(ColorMatrix::Bt601, true)),
        ("h264_720p_unspecified", spec(ColorMatrix::Bt709, false)),
        // Repli à 576 lignes, MPEG-2 sans matrice déclarée.
        ("mpeg2_576i_open", spec(ColorMatrix::Bt601, false)),
        // HEVC Main 10 : x265 ne déclare pas de matrice.
        ("hevc_720p_main10", spec(ColorMatrix::Bt709, false)),
    ] {
        let src = TsAuSource::open(&corpus_file(name)).unwrap();
        for pref in prefs() {
            let mut d = open(&src, pref);
            let full = manifest(name).dims();
            for (_, got_full, color) in decode(&mut d, &src, 3, whole(full)) {
                assert_eq!(got_full, full, "{name} {pref:?}");
                assert_eq!(color, want, "{name} {pref:?} ({:?})", d.mode());
            }
        }
    }
}

/// Échantillon 8 bits de la composante `comp` (0 : Y, 1 : Cb, 2 : Cr) au point (`x`, `y`) de son
/// plan.
fn sample(img: &Planes, comp: usize, x: usize, y: usize) -> i32 {
    let at = |plane: usize, offset: usize| {
        i32::from(img.planes[plane][y * img.strides[plane] as usize + offset])
    };
    match (img.layout, comp) {
        (PixelLayout::Planar8 | PixelLayout::SemiPlanar8, 0) => at(0, x),
        (PixelLayout::Planar8, _) => at(comp, x),
        (PixelLayout::SemiPlanar8, _) => at(1, 2 * x + comp - 1),
        (layout, _) => panic!("disposition 8 bits attendue : {layout:?}"),
    }
}

/// Compare l'image réduite de moitié `small` à l'image entière `big`, composante par composante,
/// là où l'image entière est plate (voisinage de 10 × 10 échantillons à 1 près : le filtre de la
/// VPP déborde du bloc réduit) : la réduction
/// n'y change pas la valeur, à `tolerance` près. Rend le nombre de points comparés et les extrêmes
/// de luma rencontrés.
fn compare_flat(small: &Planes, big: &Planes, tolerance: i32, what: &str) -> (usize, i32, i32) {
    let (mut n, mut lo, mut hi) = (0, i32::MAX, i32::MIN);
    for c in 0..3 {
        let (sw, sh) = if c == 0 {
            (small.size.w as usize, small.size.h as usize)
        } else {
            (small.size.w as usize / 2, small.size.h as usize / 2)
        };
        for oy in (2..sh.saturating_sub(3)).step_by(2) {
            for ox in (2..sw.saturating_sub(3)).step_by(2) {
                // Bloc de 2 × 2 couvert dans l'image entière, et son voisinage.
                let (bx, by) = (2 * ox, 2 * oy);
                let mut vals = Vec::with_capacity(100);
                for y in by - 4..by + 6 {
                    for x in bx - 4..bx + 6 {
                        vals.push(sample(big, c, x, y));
                    }
                }
                let (min, max) = (*vals.iter().min().unwrap(), *vals.iter().max().unwrap());
                if max - min > 1 {
                    continue;
                }
                let want = sample(big, c, bx, by);
                let got = sample(small, c, ox, oy);
                assert!(
                    (got - want).abs() <= tolerance,
                    "{what} : composante {c} en ({ox}, {oy}) : {got} réduite, {want} à 100 %"
                );
                n += 1;
                if c == 0 {
                    lo = lo.min(want);
                    hi = hi.max(want);
                }
            }
        }
    }
    (n, lo, hi)
}

/// Même image au zoom Ajusté et à 100 % (écart ≤ 2 par composante) sur les zones plates, plage
/// pleine comprise : la réduction ne ramène pas la plage pleine en plage limitée.
fn fit_matches_one_to_one(pref: ModePref, path: Option<ConvertPath>) {
    for name in [
        "h264_720p_full_range",
        "h264_576p_bt601",
        "h264_720p_unspecified",
    ] {
        let src = TsAuSource::open(&corpus_file(name)).unwrap();
        let full = manifest(name).dims();
        let half = Size {
            w: full.w / 2,
            h: full.h / 2,
        };
        let fit = Viewport::fit(full, half);
        assert!(fit.is_reduced());
        let mut dec = open(&src, pref);
        if let Some(forced) = path {
            dec.force_vaapi_path(forced);
        }
        let small = decode(&mut dec, &src, 3, fit);
        if pref == ModePref::Auto {
            assert_eq!(dec.mode(), DecodeMode::Hardware, "{name}");
            assert_eq!(
                dec.stats().path,
                path.unwrap_or(ConvertPath::VaapiVpp),
                "{name}"
            );
        }
        let mut reference = open(&src, ModePref::SoftwareOnly);
        let big = decode(&mut reference, &src, 3, whole(full));
        let (mut lo, mut hi) = (i32::MAX, i32::MIN);
        for ((reduced, _, reduced_color), (one, _, one_color)) in small.iter().zip(&big) {
            assert_eq!(reduced_color, one_color, "{name} {pref:?}");
            let (count, low, high) = compare_flat(reduced, one, 2, &format!("{name} {pref:?}"));
            assert!(count > 500, "{name} : {count} points comparés");
            (lo, hi) = (lo.min(low), hi.max(high));
        }
        // La bande du numéro incrusté (luma 0, et 255 dès l'image 1) est comparée : une
        // conversion de plage (0 → 16, 255 → 235) y serait vue.
        assert!(
            lo <= 5 && hi >= 250,
            "{name} {pref:?} : luma de {lo} à {hi}"
        );
    }
}

#[test]
fn software_fit_keeps_matrix_and_range() {
    fit_matches_one_to_one(ModePref::SoftwareOnly, None);
}

#[test]
fn vaapi_fit_keeps_matrix_and_range() {
    if !require_vpp() {
        return;
    }
    fit_matches_one_to_one(ModePref::Auto, None);
    // Sans VPP (projection puis libswscale) : idem.
    fit_matches_one_to_one(ModePref::Auto, Some(ConvertPath::VaapiMapped));
}
