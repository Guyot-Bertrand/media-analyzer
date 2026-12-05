//! Grille des tranches d'une image MPEG-2 (IMG.GRID.01), en macroblocs.

use ma_core::{
    BlockRun, MAX_GRID_BLOCKS, PicStructure, PictureType, SliceArea, SliceGrid, SliceShape,
};

use crate::Sequence;

/// Grille des tranches d'une image codée (image ou champ, `picture_structure` : 1 haut, 2 bas,
/// 3 image ; MPEG-1 : 3) dont les tranches sont aux lignes `rows` (`slice_vertical_position`,
/// extension comprise, à partir de 1), en macroblocs.
///
/// Hauteur (§6.3.3) : `ceil(vertical_size / 16)` pour une séquence progressive ou MPEG-1,
/// sinon `2 × ceil(vertical_size / 32)` ; un champ en a la moitié. Une tranche MPEG-2 commence
/// sur sa ligne à une abscisse lue dans les données de macroblocs (D11) : forme `Rows`, chaque
/// tranche couvre sa ligne entière, et plusieurs tranches d'une même ligne ont la même suite.
/// Les tranches sont triées par ligne ; une ligne hors de l'image (0, ou au-delà de la
/// hauteur) donne une tranche sans suite. Le type d'image n'est pas dans la tranche :
/// `picture` vaut `P`, à remplacer par l'appelant d'après `picture_coding_type`.
#[must_use]
pub fn slice_grid(seq: &Sequence, picture_structure: u8, rows: &[u16]) -> SliceGrid {
    let width = seq.horizontal_size.div_ceil(16);
    let frame_height = if seq.mpeg1 || seq.progressive_sequence == Some(true) {
        seq.vertical_size.div_ceil(16)
    } else {
        2 * seq.vertical_size.div_ceil(32)
    };
    let structure = match picture_structure {
        1 => PicStructure::TopField,
        2 => PicStructure::BottomField,
        _ => PicStructure::Frame,
    };
    let height = if structure == PicStructure::Frame {
        frame_height
    } else {
        frame_height / 2
    };
    let detailed = u64::from(width) * u64::from(height) <= MAX_GRID_BLOCKS;
    let mut sorted = rows.to_vec();
    sorted.sort_unstable();
    let slices = sorted
        .iter()
        .enumerate()
        .map(|(i, &row)| {
            let y = u32::from(row).saturating_sub(1);
            let inside = row >= 1 && y < height && detailed;
            SliceArea {
                index: u32::try_from(i).unwrap_or(u32::MAX),
                first_block: y.saturating_mul(width),
                picture: PictureType::P,
                dependent_segments: 0,
                slice_group: None,
                runs: if inside {
                    vec![BlockRun {
                        y,
                        x0: 0,
                        x1: width,
                    }]
                } else {
                    Vec::new()
                },
            }
        })
        .collect();
    SliceGrid {
        block: 16,
        width_blocks: width,
        height_blocks: height,
        structure,
        shape: SliceShape::Rows,
        slices,
    }
}

#[cfg(test)]
mod tests {
    use ma_core::BlockRun;

    use super::*;

    fn sd(progressive: Option<bool>) -> Sequence {
        Sequence {
            horizontal_size: 720,
            vertical_size: 576,
            progressive_sequence: progressive,
            ..Sequence::default()
        }
    }

    #[test]
    fn mpeg2_rows() {
        let rows: Vec<u16> = (1..=36).collect();
        let g = slice_grid(&sd(Some(false)), 3, &rows);
        assert_eq!((g.block, g.width_blocks, g.height_blocks), (16, 45, 36));
        assert_eq!(
            (g.shape, g.structure),
            (SliceShape::Rows, PicStructure::Frame)
        );
        assert_eq!(g.slices.len(), 36);
        for (i, s) in g.slices.iter().enumerate() {
            let y = u32::try_from(i).unwrap();
            assert_eq!(s.index, y);
            assert_eq!(s.first_block, 45 * y);
            assert_eq!(s.runs, [BlockRun { y, x0: 0, x1: 45 }]);
        }
    }

    #[test]
    fn rows_are_sorted_and_bounded() {
        // Deux tranches sur la ligne 3, une ligne 0 et une ligne 40 fautives (§6.3.16).
        let g = slice_grid(&sd(Some(false)), 3, &[3, 1, 3, 0, 40]);
        assert_eq!(
            g.slices.iter().map(|s| s.first_block).collect::<Vec<_>>(),
            [0, 0, 90, 90, 45 * 39]
        );
        assert_eq!(g.slices[0].runs, [] as [BlockRun; 0]);
        assert_eq!(
            g.slices[1].runs,
            [BlockRun {
                y: 0,
                x0: 0,
                x1: 45
            }]
        );
        assert_eq!(g.slices[2].runs, g.slices[3].runs);
        assert_eq!(g.slices[4].runs, [] as [BlockRun; 0]);
    }

    #[test]
    fn field_picture_has_half_the_rows() {
        let g = slice_grid(&sd(Some(false)), 2, &[1, 18]);
        assert_eq!((g.width_blocks, g.height_blocks), (45, 18));
        assert_eq!(g.structure, PicStructure::BottomField);
        let px = g.pixels(g.slices[1].runs[0], 720, 576);
        assert_eq!((px.y, px.h), (544, 32));
        assert_eq!(
            slice_grid(&sd(Some(false)), 1, &[]).structure,
            PicStructure::TopField
        );
        // 1080 lignes entrelacées : 2 × ceil(1080 / 32) = 68 lignes de macroblocs (§6.3.3).
        let hd = Sequence {
            horizontal_size: 1920,
            vertical_size: 1080,
            ..sd(Some(false))
        };
        assert_eq!(slice_grid(&hd, 3, &[]).height_blocks, 68);
        assert_eq!(slice_grid(&hd, 1, &[]).height_blocks, 34);
        // Progressif, et MPEG-1 : ceil(1080 / 16).
        let progressive = Sequence {
            progressive_sequence: Some(true),
            ..hd
        };
        assert_eq!(slice_grid(&progressive, 3, &[]).height_blocks, 68);
        let mpeg1 = Sequence {
            vertical_size: 1070,
            mpeg1: true,
            progressive_sequence: None,
            ..hd
        };
        assert_eq!(slice_grid(&mpeg1, 3, &[]).height_blocks, 67);
        let interlaced = Sequence {
            vertical_size: 1070,
            ..hd
        };
        assert_eq!(slice_grid(&interlaced, 3, &[]).height_blocks, 68);
    }
}
