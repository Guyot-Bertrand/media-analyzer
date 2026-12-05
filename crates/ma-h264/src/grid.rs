//! Grille des tranches d'une image H.264 (IMG.GRID.01), en macroblocs.

use ma_core::{
    BlockRun, MAX_GRID_BLOCKS, PicStructure, PictureType, SliceArea, SliceGrid, SliceShape,
};

use crate::{Pps, SliceHeader, Sps, picture_type};

/// Grille des tranches `slices` d'une image codée (image ou champ) sous `sps` et `pps`.
///
/// Les tranches sont triées par adresse (l'ordre du flux peut différer : ASO) ; une tranche va
/// de son adresse à celle de la suivante, la dernière jusqu'à la fin de l'image. Adresse :
/// `first_mb_in_slice` × (1 + `MbaffFrameFlag`) (§7.4.3). Image MBAFF : les adresses vont par
/// paires de macroblocs superposés, en balayage ligne par ligne des paires (§6.4.1) ; une
/// suite de paires donne deux suites, une par ligne de macroblocs. Champ (`field_pic_flag` de
/// la 1re tranche) : grille de `FrameHeightInMbs / 2` lignes (§7.4.3).
///
/// Écartées : les tranches redondantes (`redundant_pic_cnt` > 0) et, avec des plans de couleur
/// séparés, celles des plans 1 et 2, qui couvrent de nouveau l'image. FMO
/// (`num_slice_groups_minus1` > 0) : adresses seules, forme `Fmo`, groupe non calculé (D11,
/// F11). Une image de plus de [`MAX_GRID_BLOCKS`] macroblocs (taille fautive) a ses tranches
/// sans suites.
#[must_use]
pub fn slice_grid(sps: &Sps, pps: &Pps, slices: &[SliceHeader]) -> SliceGrid {
    let mut kept: Vec<&SliceHeader> = slices
        .iter()
        .filter(|h| h.redundant_pic_cnt == 0 && h.colour_plane_id == 0)
        .collect();
    let field = kept.first().is_some_and(|h| h.field_pic);
    let bottom = kept.first().is_some_and(|h| h.bottom_field);
    let mbaff = sps.mbaff && !field;
    let width = sps.width_mbs;
    let frame_height = sps
        .height_map_units
        .saturating_mul(2 - u32::from(sps.frame_mbs_only));
    let height = if field {
        frame_height / 2
    } else {
        frame_height
    };
    let structure = match (field, bottom) {
        (true, false) => PicStructure::TopField,
        (true, true) => PicStructure::BottomField,
        (false, _) if mbaff => PicStructure::Mbaff,
        (false, _) => PicStructure::Frame,
    };
    let fmo = pps.slice_groups > 1;
    let size = u64::from(width) * u64::from(height);
    let detailed = !fmo && size <= MAX_GRID_BLOCKS;
    let address = |h: &SliceHeader| h.first_mb.saturating_mul(1 + u32::from(mbaff));
    kept.sort_by_key(|h| address(h));
    let end_of_picture = u32::try_from(size).unwrap_or(u32::MAX);
    let areas = kept
        .iter()
        .enumerate()
        .map(|(i, h)| {
            let start = address(h);
            let end = kept.get(i + 1).map_or(end_of_picture, |n| address(n));
            let runs = if !detailed {
                Vec::new()
            } else if mbaff {
                pair_runs(start / 2, end.min(end_of_picture) / 2, width)
            } else {
                BlockRun::raster(start, end.min(end_of_picture), width)
            };
            SliceArea {
                index: u32::try_from(i).unwrap_or(u32::MAX),
                first_block: start,
                picture: picture_type(h.slice_type).unwrap_or(PictureType::P),
                dependent_segments: 0,
                slice_group: None,
                runs,
            }
        })
        .collect();
    SliceGrid {
        block: 16,
        width_blocks: width,
        height_blocks: height,
        structure,
        shape: if fmo {
            SliceShape::Fmo
        } else {
            SliceShape::Runs
        },
        slices: areas,
    }
}

/// Suites des paires de macroblocs `start..end` d'une image MBAFF large de `width` paires :
/// chaque suite de paires couvre ses colonnes sur deux lignes de macroblocs.
fn pair_runs(start: u32, end: u32, width: u32) -> Vec<BlockRun> {
    BlockRun::raster(start, end, width)
        .into_iter()
        .flat_map(|r| {
            let y = 2 * r.y;
            [BlockRun { y, ..r }, BlockRun { y: y + 1, ..r }]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use ma_core::{BlockRun, PicStructure, PictureType, PixelRect};

    use super::*;
    use crate::Stage;

    /// 1280×720 progressif : 80 × 45 macroblocs.
    fn sps_720p() -> Sps {
        Sps {
            width_mbs: 80,
            height_map_units: 45,
            core_ok: true,
            ..Sps::default()
        }
    }

    fn pps() -> Pps {
        Pps {
            slice_groups: 1,
            core_ok: true,
            ..Pps::default()
        }
    }

    fn slice(first_mb: u32, slice_type: u8) -> SliceHeader {
        SliceHeader {
            first_mb,
            slice_type,
            stage: Stage::Full,
            ..SliceHeader::default()
        }
    }

    fn run(y: u32, x0: u32, x1: u32) -> BlockRun {
        BlockRun { y, x0, x1 }
    }

    /// Lignes entières `y0..y1` d'une grille large de `w`.
    fn rows(y0: u32, y1: u32, w: u32) -> Vec<BlockRun> {
        (y0..y1).map(|y| run(y, 0, w)).collect()
    }

    #[test]
    fn h264_raster_slices() {
        let g = slice_grid(
            &sps_720p(),
            &pps(),
            &[slice(0, 7), slice(1200, 5), slice(2440, 6)],
        );
        assert_eq!((g.block, g.width_blocks, g.height_blocks), (16, 80, 45));
        assert_eq!(
            (g.structure, g.shape),
            (PicStructure::Frame, SliceShape::Runs)
        );
        assert_eq!(g.slices.len(), 3);
        let s = &g.slices;
        assert_eq!(
            s.iter()
                .map(|s| (s.index, s.first_block))
                .collect::<Vec<_>>(),
            [(0, 0), (1, 1200), (2, 2440)]
        );
        assert_eq!(
            s.iter().map(|s| s.picture).collect::<Vec<_>>(),
            [PictureType::I, PictureType::P, PictureType::B]
        );
        assert_eq!(s[0].runs, rows(0, 15, 80));
        let mut s1 = rows(15, 30, 80);
        s1.push(run(30, 0, 40));
        assert_eq!(s[1].runs, s1);
        let mut s2 = vec![run(30, 40, 80)];
        s2.extend(rows(31, 45, 80));
        assert_eq!(s[2].runs, s2);
        assert!(
            s.iter()
                .all(|s| s.dependent_segments == 0 && s.slice_group.is_none())
        );
        assert_eq!(s.iter().map(SliceArea::blocks).sum::<u64>(), 80 * 45);
        assert_eq!(
            g.pixels(run(30, 40, 80), 1280, 720),
            PixelRect {
                x: 640,
                y: 480,
                w: 640,
                h: 16
            }
        );
    }

    #[test]
    fn h264_aso_slices_are_sorted_by_address() {
        let g = slice_grid(&sps_720p(), &pps(), &[slice(1200, 0), slice(0, 2)]);
        assert_eq!(g.slices[0].first_block, 0);
        assert_eq!(g.slices[0].picture, PictureType::I);
        assert_eq!(g.slices[0].runs, rows(0, 15, 80));
        assert_eq!(g.slices[1].first_block, 1200);
        assert_eq!(g.slices[1].picture, PictureType::P);
        assert_eq!(g.slices[1].runs, rows(15, 45, 80));
        assert_eq!(g.slices.iter().map(|s| s.index).collect::<Vec<_>>(), [0, 1]);
    }

    #[test]
    fn h264_mbaff_doubles_the_address() {
        // 1920×1088 entrelacé MBAFF : 120 × 68 macroblocs, 60 paires par demi-ligne.
        let sps = Sps {
            width_mbs: 120,
            height_map_units: 34,
            frame_mbs_only: false,
            mbaff: true,
            core_ok: true,
            ..Sps::default()
        };
        let g = slice_grid(&sps, &pps(), &[slice(0, 2), slice(60, 2), slice(180, 2)]);
        assert_eq!((g.width_blocks, g.height_blocks), (120, 68));
        assert_eq!(g.structure, PicStructure::Mbaff);
        assert_eq!(
            g.slices.iter().map(|s| s.first_block).collect::<Vec<_>>(),
            [0, 120, 360]
        );
        // Une paire de macroblocs couvre deux lignes : S0 = paires 0 à 59 de la 1re ligne de
        // paires, soit les colonnes 0 à 59 des lignes 0 et 1.
        assert_eq!(g.slices[0].runs, [run(0, 0, 60), run(1, 0, 60)]);
        assert_eq!(
            g.slices[1].runs,
            [
                run(0, 60, 120),
                run(1, 60, 120),
                run(2, 0, 60),
                run(3, 0, 60)
            ]
        );
        assert_eq!(g.slices[2].runs[0], run(2, 60, 120));
        assert_eq!(
            g.slices.iter().map(SliceArea::blocks).sum::<u64>(),
            120 * 68
        );
        // Un champ d'une image MBAFF n'a pas de paires.
        let field = |first_mb| SliceHeader {
            field_pic: true,
            ..slice(first_mb, 2)
        };
        let g = slice_grid(&sps, &pps(), &[field(0), field(60)]);
        assert_eq!((g.height_blocks, g.structure), (34, PicStructure::TopField));
        assert_eq!(g.slices[1].first_block, 60);
        assert_eq!(g.slices[0].runs, [run(0, 0, 60)]);
    }

    #[test]
    fn h264_fmo_gives_addresses_without_runs() {
        let pps = Pps {
            slice_groups: 2,
            ..pps()
        };
        let g = slice_grid(&sps_720p(), &pps, &[slice(40, 0), slice(0, 0)]);
        assert_eq!(g.shape, SliceShape::Fmo);
        assert_eq!(
            g.slices.iter().map(|s| s.first_block).collect::<Vec<_>>(),
            [0, 40]
        );
        assert!(
            g.slices
                .iter()
                .all(|s| s.runs.is_empty() && s.slice_group.is_none())
        );
    }

    #[test]
    fn fields_have_half_height_and_double_pixel_rows() {
        // 720×576 PAFF : 45 × 36 macroblocs, champs de 45 × 18.
        let sps = Sps {
            width_mbs: 45,
            height_map_units: 18,
            frame_mbs_only: false,
            core_ok: true,
            ..Sps::default()
        };
        let bottom = SliceHeader {
            field_pic: true,
            bottom_field: true,
            ..slice(0, 2)
        };
        let g = slice_grid(&sps, &pps(), &[bottom]);
        assert_eq!((g.width_blocks, g.height_blocks), (45, 18));
        assert_eq!(g.structure, PicStructure::BottomField);
        assert_eq!(g.slices[0].runs, rows(0, 18, 45));
        assert_eq!(g.pixels(run(17, 0, 45), 720, 576).h, 32);
        assert_eq!(g.pixels(run(17, 0, 45), 720, 576).y, 544);
    }

    #[test]
    fn redundant_and_secondary_colour_plane_slices_are_left_out() {
        let sps = Sps {
            separate_colour_plane: true,
            ..sps_720p()
        };
        let plane1 = SliceHeader {
            colour_plane_id: 1,
            ..slice(0, 2)
        };
        let redundant = SliceHeader {
            redundant_pic_cnt: 1,
            ..slice(600, 2)
        };
        let g = slice_grid(&sps, &pps(), &[slice(0, 2), plane1, redundant]);
        assert_eq!(g.slices.len(), 1);
        assert_eq!(g.slices[0].blocks(), 80 * 45);
    }

    #[test]
    fn oversized_picture_keeps_addresses_only() {
        let sps = Sps {
            width_mbs: 1 << 20,
            height_map_units: 1 << 20,
            ..sps_720p()
        };
        let g = slice_grid(
            &sps,
            &pps(),
            &[slice(0, 2), slice(1 << 30, 2), slice(u32::MAX, 2)],
        );
        assert_eq!(g.slices.len(), 3);
        assert!(g.slices.iter().all(|s| s.runs.is_empty()));
        assert_eq!(g.slices[2].first_block, u32::MAX);
    }
}
