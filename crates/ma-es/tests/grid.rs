//! Grilles de tranches et de tiles d'une image ([`au_data`]), sur des en-têtes HEVC fabriqués
//! (D12).

use ma_bits::escape;
use ma_core::{Codec, ParamKind, PictureType, SliceArea, SliceGrid, SliceShape};
use ma_es::{StoredParam, au_data};

#[allow(clippy::pedantic)]
#[path = "../../ma-h265/src/tests/build.rs"]
mod hevc_build;
use hevc_build::{
    PpsB, PtlB, SliceB, SpsB, TilesB, VpsB, pps_bytes, slice_bytes, sps_bytes, vps_bytes,
};

/// 1920×1080 Main, CTB 64 : 30 × 17 CTB.
fn hd() -> SpsB {
    SpsB {
        width: 1920,
        height: 1080,
        depth_minus8: [0, 0],
        ptl: PtlB {
            idc: 1,
            compat: 1 << 30,
            ..PtlB::main10(120)
        },
        ..SpsB::uhd()
    }
}

fn annexb(units: &[Vec<u8>]) -> Vec<u8> {
    let mut v = Vec::new();
    for u in units {
        v.extend_from_slice(&[0, 0, 0, 1]);
        v.extend(escape(u));
    }
    v
}

fn stored(kind: ParamKind, serial: u32, bytes: &[u8]) -> StoredParam<'_> {
    StoredParam {
        kind,
        id: 0,
        serial,
        dep: None,
        decode_idx: 0,
        offset: 0,
        bytes,
    }
}

#[test]
fn au_data_gives_slice_and_tile_grids() {
    // Tiles uniformes 4 × 2, quatre tranches aux débuts de T0, T2, T4 et T6 (F2), la 1re
    // suivie d'un segment dépendant.
    let sps = hd();
    let pps = PpsB {
        dep: true,
        tiles: Some(TilesB {
            cols_minus1: 3,
            rows_minus1: 1,
            explicit: None,
            lf_across: true,
        }),
        ..PpsB::basic()
    };
    let sets = [
        escape(&vps_bytes(&VpsB::basic())),
        escape(&sps_bytes(&sps)),
        escape(&pps_bytes(&pps)),
    ];
    let params = [
        stored(ParamKind::Vps, 0, &sets[0]),
        stored(ParamKind::Sps, 1, &sets[1]),
        stored(ParamKind::Pps, 2, &sets[2]),
    ];
    let seg = |address: u64, dependent: bool| SliceB {
        first: address == 0,
        address,
        dependent,
        ..SliceB::idr()
    };
    let slices = [
        seg(0, false),
        seg(7, true),
        seg(15, false),
        seg(240, false),
        seg(255, false),
    ];
    let au = annexb(
        &slices
            .iter()
            .map(|s| slice_bytes(&sps, &pps, s))
            .collect::<Vec<_>>(),
    );
    let d = au_data(Codec::Hevc, &au, &params);
    assert!(d.seq.is_some());
    let tiles = d.tiles.expect("tiles");
    assert_eq!(tiles.count(), 8);
    assert_eq!(tiles.col_bd, [0, 7, 15, 22, 30]);
    assert_eq!(tiles.row_bd, [0, 8, 17]);
    assert_eq!(d.grids.len(), 1);
    let g = &d.grids[0];
    assert_eq!((g.block, g.width_blocks, g.height_blocks), (64, 30, 17));
    assert_eq!(g.shape, SliceShape::Runs);
    assert_eq!(
        g.slices
            .iter()
            .map(|s| (s.first_block, s.dependent_segments, s.picture))
            .collect::<Vec<_>>(),
        [
            (0, 1, PictureType::I),
            (15, 0, PictureType::I),
            (240, 0, PictureType::I),
            (255, 0, PictureType::I)
        ]
    );
    assert_eq!(g.slices.iter().map(SliceArea::blocks).sum::<u64>(), 510);

    // Sans jeux : image non interprétable, ni grille ni tiles.
    let d = au_data(Codec::Hevc, &au, &[]);
    assert_eq!(d.grids, [] as [SliceGrid; 0]);
    assert_eq!(d.tiles, None);
}
