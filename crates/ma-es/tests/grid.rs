//! Grilles de tranches et de tiles d'une image ([`au_data`]), sur des en-têtes HEVC fabriqués
//! (D12).

use ma_bits::{BitWriter, escape};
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
    let d = au_data(Codec::Hevc, &au, &params, &[]);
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
    let d = au_data(Codec::Hevc, &au, &[], &[]);
    assert_eq!(d.grids, [] as [SliceGrid; 0]);
    assert_eq!(d.tiles, None);
}

/// Jeux HEVC de [`au_data_gives_slice_and_tile_grids`] : tiles 4 × 2, segments dépendants.
fn tiled_sets() -> (SpsB, PpsB, [Vec<u8>; 3]) {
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
    (sps, pps, sets)
}

fn hevc_params(sets: &[Vec<u8>; 3]) -> [StoredParam<'_>; 3] {
    [
        stored(ParamKind::Vps, 0, &sets[0]),
        stored(ParamKind::Sps, 1, &sets[1]),
        stored(ParamKind::Pps, 2, &sets[2]),
    ]
}

#[test]
fn slice_read_short_of_its_address_is_not_placed() {
    // Le segment d'adresse 15 est coupé dans `slice_segment_address` (Stage::Start, adresse
    // par défaut 0) : il n'est pas placé en 0 ; S0 s'étend jusqu'à T4.
    let (sps, pps, sets) = tiled_sets();
    let seg = |address: u64| SliceB {
        first: address == 0,
        address,
        ..SliceB::idr()
    };
    let mut cut = slice_bytes(&sps, &pps, &seg(15));
    cut.truncate(3);
    let au = annexb(&[
        slice_bytes(&sps, &pps, &seg(0)),
        cut,
        slice_bytes(&sps, &pps, &seg(240)),
        slice_bytes(&sps, &pps, &seg(255)),
    ]);
    let d = au_data(Codec::Hevc, &au, &hevc_params(&sets), &[]);
    assert_eq!(d.pic.slices, 4);
    let g = &d.grids[0];
    assert_eq!(
        g.slices.iter().map(|s| s.first_block).collect::<Vec<_>>(),
        [0, 240, 255]
    );
    assert_eq!(g.slices[0].blocks(), 240);
    assert_eq!(g.slices.iter().map(SliceArea::blocks).sum::<u64>(), 510);
}

#[test]
fn grids_per_entry_are_bounded() {
    // Entrée fautive de 5 images (5 segments `first_slice_segment_in_pic_flag`) : 2 grilles
    // au plus, et le calcul reste borné.
    let (sps, pps, sets) = tiled_sets();
    let one = slice_bytes(&sps, &pps, &SliceB::idr());
    let au = annexb(&vec![one; 5]);
    let d = au_data(Codec::Hevc, &au, &hevc_params(&sets), &[]);
    assert_eq!(d.grids.len(), 2);
    assert!(d.grids.iter().all(|g| g.slices.len() == 1));
    assert_eq!(d.tiles.map(|t| t.count()), Some(8));
}

// ------------------------------------------------------------------ H.264 (§7.4.1.2.4)

/// NAL H.264 : en-tête puis charge non échappée (bit d'arrêt compris).
fn avc_nal(header: u8, w: BitWriter) -> Vec<u8> {
    let mut v = vec![header];
    v.extend(w.finish());
    v
}

/// SPS 0 entrelacé (PAFF, sans MBAFF), Main, 20 × 8 unités de carte : images de 20 × 16
/// macroblocs, champs de 20 × 8 ; POC de type 0 sur 6 bits.
fn avc_sps() -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(8, 77);
    w.u(8, 0);
    w.u(8, 40);
    w.ue(0);
    w.ue(0); // log2_max_frame_num_minus4
    w.ue(0); // pic_order_cnt_type
    w.ue(2); // log2_max_pic_order_cnt_lsb_minus4
    w.ue(1);
    w.u(1, 0);
    w.ue(19);
    w.ue(7);
    w.u(1, 0); // frame_mbs_only_flag
    w.u(1, 0); // mb_adaptive_frame_field_flag
    w.u(1, 1);
    w.u(1, 0);
    w.u(1, 0);
    w.u(1, 1);
    avc_nal(0x67, w)
}

/// PPS `id` du SPS 0, CAVLC, un groupe de tranches.
fn avc_pps(id: u32) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.ue(id);
    w.ue(0);
    w.u(1, 0);
    w.u(1, 0);
    w.ue(0);
    w.ue(0);
    w.ue(0);
    w.u(1, 0);
    w.u(2, 0);
    w.se(0);
    w.se(0);
    w.se(0);
    w.u(1, 1);
    w.u(1, 0);
    w.u(1, 0);
    w.u(1, 1);
    avc_nal(0x68, w)
}

/// Tranche IDR de type I : `first_mb`, PPS, champ (`None` : image entière), lsb du POC.
fn avc_slice(first_mb: u32, pps: u32, field: Option<bool>, lsb: u64) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.ue(first_mb);
    w.ue(7);
    w.ue(pps);
    w.u(4, 0); // frame_num
    w.u(1, u64::from(field.is_some()));
    if let Some(bottom) = field {
        w.u(1, u64::from(bottom));
    }
    w.ue(0); // idr_pic_id
    w.u(6, lsb);
    w.u(1, 0); // no_output_of_prior_pics_flag
    w.u(1, 0); // long_term_reference_flag
    w.se(0);
    w.ue(1);
    w.u(16, 0xA5A5);
    avc_nal(0x65, w)
}

#[test]
fn h264_entry_is_split_by_the_new_picture_rule() {
    let sets = [escape(&avc_sps()), escape(&avc_pps(0)), escape(&avc_pps(1))];
    let params = [
        stored(ParamKind::Sps, 0, &sets[0]),
        stored(ParamKind::Pps, 1, &sets[1]),
        StoredParam {
            id: 1,
            ..stored(ParamKind::Pps, 2, &sets[2])
        },
    ];
    // ASO : une image entière dont la tranche d'adresse 160 précède celle d'adresse 0.
    let au = annexb(&[avc_slice(160, 0, None, 0), avc_slice(0, 0, None, 0)]);
    let d = au_data(Codec::H264, &au, &params, &[]);
    assert_eq!(d.grids.len(), 1);
    let g = &d.grids[0];
    assert_eq!((g.width_blocks, g.height_blocks), (20, 16));
    assert_eq!(
        g.slices.iter().map(|s| s.first_block).collect::<Vec<_>>(),
        [0, 160]
    );
    assert_eq!(g.slices.iter().map(SliceArea::blocks).sum::<u64>(), 320);
    // Paire de champs dont le 2d utilise un autre PPS ; dans le 1er, ASO de nouveau.
    let au = annexb(&[
        avc_slice(80, 0, Some(false), 0),
        avc_slice(0, 0, Some(false), 0),
        avc_slice(0, 1, Some(true), 1),
    ]);
    let d = au_data(Codec::H264, &au, &params, &[]);
    let shapes: Vec<_> = d
        .grids
        .iter()
        .map(|g| (g.structure, g.height_blocks, g.slices.len()))
        .collect();
    assert_eq!(
        shapes,
        [
            (ma_core::PicStructure::TopField, 8, 2),
            (ma_core::PicStructure::BottomField, 8, 1)
        ]
    );
    // Deux images entières qui ne diffèrent que par le PPS : deux images (§7.4.1.2.4).
    let au = annexb(&[avc_slice(0, 0, None, 0), avc_slice(160, 1, None, 0)]);
    let d = au_data(Codec::H264, &au, &params, &[]);
    assert_eq!(d.grids.len(), 2);
    assert_eq!(d.grids[1].slices[0].first_block, 160);
}
