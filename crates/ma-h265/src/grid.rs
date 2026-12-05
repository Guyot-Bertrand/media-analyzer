//! Grilles d'une image HEVC (IMG.GRID.01) : tiles (§6.5.1) et tranches, en CTB.

use ma_core::{
    BlockRun, MAX_GRID_BLOCKS, PicStructure, PictureType, SliceArea, SliceGrid, SliceShape,
    TileGrid,
};

use crate::{Pps, SliceHeader, Sps, picture_type};

/// Bornes de `n` intervalles sur `size` : uniformes, `(i × size) / n` (équations 6-3, 6-4) ;
/// explicites, cumul de `minus1[i] + 1`, le dernier prenant le reste (6-5, 6-6). Des tailles
/// explicites fautives (somme au-delà de `size`) sont bornées à `size`, les bornes restant
/// croissantes.
fn bounds(size: u32, n: u16, uniform: bool, minus1: &[u16]) -> Vec<u32> {
    let n = u32::from(n.max(1));
    let mut bd: Vec<u32> = Vec::with_capacity(n as usize + 1);
    bd.push(0);
    for i in 1..n {
        let b = if uniform {
            u32::try_from(u64::from(i) * u64::from(size) / u64::from(n)).unwrap_or(size)
        } else {
            let w = minus1.get(i as usize - 1).map_or(1, |&m| u32::from(m) + 1);
            bd[i as usize - 1].saturating_add(w).min(size)
        };
        bd.push(b);
    }
    bd.push(size);
    bd
}

/// Découpage en tiles de l'image sous `sps` et `pps` (§6.5.1) : sans tiles, une seule. Taille
/// de CTB hors plage, ou plus de colonnes (lignes) de tiles que de colonnes (lignes) de CTB
/// (§7.4.3.3 : `num_tile_columns_minus1` < `PicWidthInCtbsY`, `num_tile_rows_minus1` <
/// `PicHeightInCtbsY` ; non vérifié à la lecture d'un PPS reçu avant son SPS, ou dont le SPS a
/// été redéfini plus petit) : aucune tile (`col_bd` et `row_bd` vides).
#[must_use]
pub fn tile_grid(sps: &Sps, pps: &Pps) -> TileGrid {
    let none = || TileGrid {
        ctb: 0,
        col_bd: Vec::new(),
        row_bd: Vec::new(),
        width: sps.width,
        height: sps.height,
    };
    let Some((w, h)) = sps.pic_size_in_ctbs() else {
        return none();
    };
    let (col_bd, row_bd) = match &pps.tiles {
        Some(t) if u32::from(t.columns) > w || u32::from(t.rows) > h => return none(),
        Some(t) => (
            bounds(w, t.columns, t.uniform, &t.column_width_minus1),
            bounds(h, t.rows, t.uniform, &t.row_height_minus1),
        ),
        None => (vec![0, w], vec![0, h]),
    };
    TileGrid {
        ctb: 1 << sps.log2_ctb,
        col_bd,
        row_bd,
        width: sps.width,
        height: sps.height,
    }
}

/// `CtbAddrTsToRs` (§6.5.1) : adresse raster de chaque CTB, dans l'ordre de balayage des
/// tiles.
fn ts_to_rs(tiles: &TileGrid) -> Vec<u32> {
    let width = tiles.col_bd.last().copied().unwrap_or(0);
    let mut out = Vec::new();
    // Les fenêtres vides (tiles de largeur ou de hauteur nulle, tailles explicites fautives)
    // sont sautées.
    for r in tiles.row_bd.windows(2).filter(|r| r[0] < r[1]) {
        for c in tiles.col_bd.windows(2).filter(|c| c[0] < c[1]) {
            for y in r[0]..r[1] {
                out.extend((c[0]..c[1]).map(|x| y * width + x));
            }
        }
    }
    out
}

/// Grille des segments de tranche `slices` d'une image sous `sps` et `pps`, en CTB.
///
/// `slice_segment_address` est une adresse raster (§7.4.7.1, F2) : les segments sont triés par
/// `CtbAddrRsToTs[ adresse ]`, et chaque tranche s'étend, en balayage des tiles, jusqu'au début
/// de la tranche suivante (la dernière jusqu'à la fin de l'image) ; ses suites viennent de
/// `CtbAddrTsToRs`. Un segment dépendant s'ajoute à la tranche qui le précède (un segment
/// dépendant sans tranche avant lui, flux fautif, en ouvre une). Taille de CTB hors plage ou
/// image de plus de [`MAX_GRID_BLOCKS`] CTB, ou tiles invalides ([`tile_grid`] vide) :
/// tranches sans suites.
#[must_use]
pub fn slice_grid(sps: &Sps, pps: &Pps, slices: &[SliceHeader]) -> SliceGrid {
    let (w, h) = sps.pic_size_in_ctbs().unwrap_or((0, 0));
    let size = u64::from(w) * u64::from(h);
    // Sans tiles valides (`tile_grid` vide), aucune suite.
    let ts_rs = if size > 0 && size <= MAX_GRID_BLOCKS {
        ts_to_rs(&tile_grid(sps, pps))
    } else {
        Vec::new()
    };
    let detailed = !ts_rs.is_empty();
    let mut rs_ts = vec![0u32; ts_rs.len()];
    for (ts, &rs) in ts_rs.iter().enumerate() {
        // Bornés par `size` ≤ `MAX_GRID_BLOCKS`.
        rs_ts[rs as usize] = u32::try_from(ts).unwrap_or(u32::MAX);
    }
    let end_of_picture = u32::try_from(ts_rs.len()).unwrap_or(u32::MAX);
    // Adresse en balayage des tiles ; au-delà de l'image, la fin de l'image.
    let ts_of = |h: &SliceHeader| {
        rs_ts
            .get(h.segment_address as usize)
            .copied()
            .unwrap_or(end_of_picture)
    };
    let mut sorted: Vec<&SliceHeader> = slices.iter().collect();
    if detailed {
        sorted.sort_by_key(|h| ts_of(h));
    } else {
        sorted.sort_by_key(|h| h.segment_address);
    }
    // (tranche, début en balayage des tiles).
    let mut areas: Vec<(SliceArea, u32)> = Vec::new();
    for h in sorted {
        if h.dependent
            && let Some((last, _)) = areas.last_mut()
        {
            last.dependent_segments += 1;
            continue;
        }
        let area = SliceArea {
            index: u32::try_from(areas.len()).unwrap_or(u32::MAX),
            first_block: h.segment_address,
            picture: h
                .slice_type
                .and_then(picture_type)
                .unwrap_or(PictureType::P),
            dependent_segments: 0,
            slice_group: None,
            runs: Vec::new(),
        };
        areas.push((area, ts_of(h)));
    }
    if detailed {
        let starts: Vec<u32> = areas.iter().map(|(_, s)| *s).collect();
        for (i, (area, start)) in areas.iter_mut().enumerate() {
            let end = starts.get(i + 1).copied().unwrap_or(end_of_picture);
            area.runs = runs(&ts_rs, *start, end, w);
        }
    }
    SliceGrid {
        block: sps.pic_size_in_ctbs().map_or(0, |_| 1 << sps.log2_ctb),
        width_blocks: w,
        height_blocks: h,
        structure: PicStructure::Frame,
        shape: SliceShape::Runs,
        slices: areas.into_iter().map(|(a, _)| a).collect(),
    }
}

/// Suites des CTB `start..end` (balayage des tiles) d'une image large de `width` CTB.
fn runs(ts_rs: &[u32], start: u32, end: u32, width: u32) -> Vec<BlockRun> {
    let mut out: Vec<BlockRun> = Vec::new();
    let range = ts_rs
        .get(start as usize..end.max(start) as usize)
        .unwrap_or(&[]);
    for &rs in range {
        let (x, y) = (rs % width, rs / width);
        match out.last_mut() {
            Some(r) if r.y == y && r.x1 == x => r.x1 += 1,
            _ => out.push(BlockRun {
                y,
                x0: x,
                x1: x + 1,
            }),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use ma_core::{PictureType, PixelRect};

    use super::*;
    use crate::{Stage, Tiles};

    /// 1920×1080, CTB 64 : 30 × 17 CTB.
    fn sps_1080() -> Sps {
        Sps {
            width: 1920,
            height: 1080,
            log2_ctb: 6,
            core_ok: true,
            ..Sps::default()
        }
    }

    fn uniform(columns: u16, rows: u16) -> Pps {
        Pps {
            tiles: Some(Tiles {
                uniform: true,
                columns,
                rows,
                column_width_minus1: vec![],
                row_height_minus1: vec![],
            }),
            core_ok: true,
            ..Pps::default()
        }
    }

    fn segment(address: u32, slice_type: Option<u8>) -> SliceHeader {
        SliceHeader {
            first_slice_segment_in_pic: address == 0,
            segment_address: address,
            dependent: slice_type.is_none(),
            slice_type,
            stage: Stage::Full,
            ..SliceHeader::default()
        }
    }

    fn rect(x: u32, y: u32, w: u32, h: u32) -> PixelRect {
        PixelRect { x, y, w, h }
    }

    /// CTB (x, y) couverts par une tranche.
    fn ctbs(runs: &[ma_core::BlockRun]) -> BTreeSet<(u32, u32)> {
        runs.iter()
            .flat_map(|r| (r.x0..r.x1).map(move |x| (x, r.y)))
            .collect()
    }

    fn area(x: std::ops::Range<u32>, y: std::ops::Range<u32>) -> BTreeSet<(u32, u32)> {
        y.flat_map(|y| x.clone().map(move |x| (x, y))).collect()
    }

    #[ma_trace::covers("IMG.GRID.01")]
    #[test]
    fn hevc_four_slices_eight_tiles() {
        // D12, F2 : quatre tranches aux débuts de T0, T2, T4 et T6 (adresses en balayage
        // raster des CTB, §7.4.7.1).
        let (sps, pps) = (sps_1080(), uniform(4, 2));
        let tiles = tile_grid(&sps, &pps);
        assert_eq!(tiles.count(), 8);
        assert_eq!(tiles.col_bd, [0, 7, 15, 22, 30]);
        assert_eq!(tiles.row_bd, [0, 8, 17]);
        assert_eq!(
            tiles.tile(5),
            Some((rect(7, 8, 8, 9), rect(448, 512, 512, 568)))
        );
        let slices = [
            segment(0, Some(2)),
            segment(15, Some(1)),
            segment(240, Some(0)),
            segment(255, Some(0)),
        ];
        let g = slice_grid(&sps, &pps, &slices);
        assert_eq!((g.block, g.width_blocks, g.height_blocks), (64, 30, 17));
        assert_eq!(g.shape, SliceShape::Runs);
        assert_eq!(g.slices.len(), 4);
        assert_eq!(
            g.slices
                .iter()
                .map(|s| (s.index, s.first_block))
                .collect::<Vec<_>>(),
            [(0, 0), (1, 15), (2, 240), (3, 255)]
        );
        assert_eq!(
            g.slices.iter().map(|s| s.picture).collect::<Vec<_>>(),
            [
                PictureType::I,
                PictureType::P,
                PictureType::B,
                PictureType::B
            ]
        );
        assert_eq!(ctbs(&g.slices[1].runs), area(15..30, 0..8));
        assert_eq!(ctbs(&g.slices[0].runs), area(0..15, 0..8));
        assert_eq!(ctbs(&g.slices[3].runs), area(15..30, 8..17));
        assert_eq!(g.slices.iter().map(SliceArea::blocks).sum::<u64>(), 510);
    }

    #[test]
    fn hevc_explicit_tiles() {
        let pps = Pps {
            tiles: Some(Tiles {
                uniform: false,
                columns: 3,
                rows: 2,
                column_width_minus1: vec![9, 4],
                row_height_minus1: vec![5],
            }),
            ..uniform(1, 1)
        };
        let t = tile_grid(&sps_1080(), &pps);
        assert_eq!(t.col_bd, [0, 10, 15, 30]);
        assert_eq!(t.row_bd, [0, 6, 17]);
        assert_eq!((t.ctb, t.width, t.height), (64, 1920, 1080));
        // Largeurs fautives (somme au-delà de l'image) : bornes gardées croissantes.
        let wide = Pps {
            tiles: Some(Tiles {
                uniform: false,
                columns: 3,
                rows: 1,
                column_width_minus1: vec![40, 4],
                row_height_minus1: vec![],
            }),
            ..uniform(1, 1)
        };
        assert_eq!(tile_grid(&sps_1080(), &wide).col_bd, [0, 30, 30, 30]);
    }

    #[test]
    fn picture_without_tiles_is_one_tile() {
        let pps = Pps {
            tiles: None,
            ..uniform(1, 1)
        };
        let t = tile_grid(&sps_1080(), &pps);
        assert_eq!(
            (t.col_bd.as_slice(), t.row_bd.as_slice()),
            (&[0, 30][..], &[0, 17][..])
        );
        assert_eq!(t.count(), 1);
        let g = slice_grid(
            &sps_1080(),
            &pps,
            &[segment(0, Some(2)), segment(45, Some(1))],
        );
        assert_eq!(
            g.slices[0].runs,
            [
                ma_core::BlockRun {
                    y: 0,
                    x0: 0,
                    x1: 30
                },
                ma_core::BlockRun {
                    y: 1,
                    x0: 0,
                    x1: 15
                }
            ]
        );
        assert_eq!(g.slices[1].blocks(), 510 - 45);
    }

    #[test]
    fn more_tiles_than_ctbs_gives_no_tile_detail() {
        // §7.4.3.3 violé (PPS lu avant son SPS, ou SPS redéfini plus petit) : ni bornes ni
        // suites, et le calcul reste immédiat.
        let sps = Sps {
            width: 128,
            height: 64,
            ..sps_1080()
        };
        let start = std::time::Instant::now();
        let t = tile_grid(&sps, &uniform(u16::MAX, u16::MAX));
        assert_eq!((t.count(), t.col_bd.len(), t.row_bd.len()), (0, 0, 0));
        assert_eq!(t.tile(0), None);
        let g = slice_grid(&sps, &uniform(u16::MAX, u16::MAX), &[segment(0, Some(2))]);
        assert_eq!(g.slices.len(), 1);
        assert_eq!(g.slices[0].runs, [] as [BlockRun; 0]);
        // Colonnes en trop seulement : de même.
        assert_eq!(tile_grid(&sps, &uniform(3, 1)).count(), 0);
        assert_eq!(tile_grid(&sps, &uniform(2, 1)).count(), 2);
        assert!(start.elapsed() < std::time::Duration::from_secs(1));
        // Tiles explicites de largeur nulle (bornes fautives) : fenêtres vides sautées.
        let pps = Pps {
            tiles: Some(Tiles {
                uniform: false,
                columns: 3,
                rows: 1,
                column_width_minus1: vec![40, 4],
                row_height_minus1: vec![],
            }),
            ..uniform(1, 1)
        };
        let g = slice_grid(&sps_1080(), &pps, &[segment(0, Some(2))]);
        assert_eq!(g.slices[0].blocks(), 510);
    }

    #[test]
    fn hevc_dependent_segments_join_their_slice() {
        let pps = Pps {
            tiles: None,
            dependent_slice_segments_enabled: true,
            ..uniform(1, 1)
        };
        let slices = [
            segment(0, Some(2)),
            segment(30, None),
            segment(60, None),
            segment(90, None),
            segment(300, Some(1)),
        ];
        let g = slice_grid(&sps_1080(), &pps, &slices);
        assert_eq!(g.slices.len(), 2);
        assert_eq!(g.slices[0].dependent_segments, 3);
        assert_eq!(g.slices[0].blocks(), 300);
        assert_eq!(g.slices[0].picture, PictureType::I);
        assert_eq!(
            (g.slices[1].first_block, g.slices[1].dependent_segments),
            (300, 0)
        );
        // Segment dépendant sans tranche avant lui (flux fautif) : il ouvre une tranche.
        let g = slice_grid(&sps_1080(), &pps, &[segment(30, None)]);
        assert_eq!(g.slices.len(), 1);
        assert_eq!(g.slices[0].picture, PictureType::P);
    }

    #[test]
    fn bottom_row_is_clipped_to_the_picture() {
        let g = slice_grid(&sps_1080(), &uniform(4, 2), &[segment(0, Some(2))]);
        let last = *g.slices[0].runs.iter().find(|r| r.y == 16).unwrap();
        let px = g.pixels(last, 1920, 1080);
        assert_eq!((px.y, px.h), (1024, 56));
    }

    #[test]
    fn bad_ctb_size_or_oversized_picture_keeps_addresses_only() {
        let sps = Sps {
            log2_ctb: 7,
            ..sps_1080()
        };
        let g = slice_grid(&sps, &uniform(1, 1), &[segment(0, Some(2))]);
        assert_eq!(g.slices.len(), 1);
        assert_eq!(g.slices[0].runs, [] as [BlockRun; 0]);
        assert_eq!(tile_grid(&sps, &uniform(1, 1)).count(), 0);
        let sps = Sps {
            width: u32::MAX,
            height: u32::MAX,
            log2_ctb: 4,
            ..sps_1080()
        };
        let g = slice_grid(
            &sps,
            &uniform(4, 2),
            &[segment(0, Some(2)), segment(9, Some(2))],
        );
        assert_eq!(g.slices.len(), 2);
        assert!(g.slices.iter().all(|s| s.runs.is_empty()));
        // Adresse au-delà de l'image : tranche vide.
        let g = slice_grid(
            &sps_1080(),
            &uniform(1, 1),
            &[segment(0, Some(2)), segment(600, Some(2))],
        );
        assert_eq!(g.slices[0].blocks(), 510);
        assert_eq!(g.slices[1].runs, [] as [BlockRun; 0]);
    }
}
