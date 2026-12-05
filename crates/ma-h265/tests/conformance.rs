//! Flux de conformité ITU-T (`corpus/public.toml`, `cargo xtask corpus fetch`) : toutes les
//! unités lues (VPS, SPS, PPS, AUD, en-têtes de segment de tranche, SEI) égalent
//! `trace_headers`, et aucun flux ne produit de faute hors celles que le manifeste attend,
//! justifiées par la norme.
//!
//! Parcours et jugement communs : `ma_testkit::{for_each_public_stream, judge}`.
//!
//! Flux à tiles : les grilles de chaque image sont cohérentes (H.265 §6.3.1, §6.5.1).

mod oracle;

use std::collections::BTreeMap;

use ma_bits::rbsp;
use ma_core::{Codec, SliceGrid, TileGrid};
use ma_h265::{Context, Pps, SliceHeader, Sps, Unit, slice_grid, tile_grid};
use ma_testkit::{
    annexb_units, compare_trace_file, for_each_public_stream, judge, public_file, stream_gaps,
};
use ma_trace::covers;
use oracle::{GAPS, TITLES, read_stream};

#[covers("SYN.TREE.03")]
#[test]
fn conformance_streams_match_trace_headers() {
    let failures = for_each_public_stream(Codec::Hevc, true, |s| {
        let path = public_file(&s.name);
        let read = read_stream(&s.name, &std::fs::read(&path).unwrap());
        let report = compare_trace_file(&path, &read.trees, TITLES, &stream_gaps(GAPS, s));
        judge(GAPS, s, Some(report), &[]).failures(
            &s.name,
            &format!("{} tranches, {} unités SEI", read.slices, read.sei_units),
        )
    });
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn conformance_streams_have_no_fault() {
    let failures = for_each_public_stream(Codec::Hevc, false, |s| {
        let read = read_stream(&s.name, &std::fs::read(public_file(&s.name)).unwrap());
        judge(GAPS, s, None, &read.faults).failures(&s.name, "")
    });
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Image en cours de lecture : jeux qu'active sa 1re tranche (copiés à sa lecture, un PPS
/// pouvant être redéfini avant l'image suivante) et ses segments.
struct Picture {
    sets: Option<(Sps, Pps)>,
    segments: Vec<SliceHeader>,
}

/// Écarts des grilles d'une image : somme des aires des tiles égale à `PicSizeInCtbsY`, CTB
/// tous couverts par les tranches, et pour chaque tranche et chaque tile qu'elle touche, la
/// tranche contient la tile entière ou la tile contient la tranche entière (H.265 §6.3.1).
fn grid_faults(tiles: &TileGrid, grid: &SliceGrid) -> Vec<String> {
    let mut out = Vec::new();
    let size = u64::from(grid.width_blocks) * u64::from(grid.height_blocks);
    let areas: u64 = (0..tiles.count())
        .map(|i| {
            let (c, _) = tiles.tile(i).unwrap();
            u64::from(c.w) * u64::from(c.h)
        })
        .sum();
    if areas != size {
        out.push(format!("aires des tiles {areas} ≠ {size} CTB"));
    }
    let covered: u64 = grid.slices.iter().map(ma_core::SliceArea::blocks).sum();
    if covered != size {
        out.push(format!("tranches : {covered} CTB couverts sur {size}"));
    }
    let tile_of = |x: u32, y: u32| {
        let c = tiles.col_bd.partition_point(|&b| b <= x) - 1;
        let r = tiles.row_bd.partition_point(|&b| b <= y) - 1;
        r * (tiles.col_bd.len() - 1) + c
    };
    for s in &grid.slices {
        // CTB de la tranche par tile touchée.
        let mut per_tile: BTreeMap<usize, u64> = BTreeMap::new();
        for r in &s.runs {
            for x in r.x0..r.x1 {
                *per_tile.entry(tile_of(x, r.y)).or_default() += 1;
            }
        }
        if per_tile.len() <= 1 {
            continue;
        }
        for (&t, &n) in &per_tile {
            let (c, _) = tiles.tile(u32::try_from(t).unwrap()).unwrap();
            if n != u64::from(c.w) * u64::from(c.h) {
                out.push(format!(
                    "S{} (adresse {}) : {n} CTB de T{t}, qu'elle ne contient pas entière",
                    s.index, s.first_block
                ));
            }
        }
    }
    out
}

#[test]
fn tiles_conformance_streams_have_consistent_grids() {
    let checked = std::sync::atomic::AtomicUsize::new(0);
    let failures = for_each_public_stream(Codec::Hevc, false, |s| {
        if !s
            .covers
            .iter()
            .any(|c| c == "tiles_uniform" || c == "tiles_explicit")
        {
            return Vec::new();
        }
        checked.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let es = std::fs::read(public_file(&s.name)).unwrap();
        let mut ctx = Context::new();
        let mut pictures: Vec<Picture> = Vec::new();
        for (_, unit) in annexb_units(&es, true) {
            let r = rbsp(unit);
            let p = ctx.parse(&r.data, true, &mut ma_bits::Fast);
            let Unit::Slice(h) = p.unit else { continue };
            if h.first_slice_segment_in_pic || pictures.is_empty() {
                let sets = u8::try_from(h.pps_id)
                    .ok()
                    .and_then(|id| ctx.pps(id))
                    .and_then(|pps| Some((ctx.sps(pps.sps_id)?.clone(), pps.clone())));
                pictures.push(Picture {
                    sets,
                    segments: Vec::new(),
                });
            }
            pictures.last_mut().unwrap().segments.push(h);
        }
        let mut out = Vec::new();
        let mut with_tiles = 0;
        for (n, pic) in pictures.iter().enumerate() {
            let Some((sps, pps)) = &pic.sets else {
                out.push(format!("{} : image {n} sans SPS ni PPS", s.name));
                continue;
            };
            let tiles = tile_grid(sps, pps);
            with_tiles += usize::from(tiles.count() > 1);
            let grid = slice_grid(sps, pps, &pic.segments);
            out.extend(
                grid_faults(&tiles, &grid)
                    .into_iter()
                    .map(|f| format!("{} : image {n} : {f}", s.name)),
            );
        }
        if with_tiles == 0 {
            out.push(format!("{} : aucune image à plusieurs tiles", s.name));
        }
        out.truncate(20);
        out
    });
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(checked.into_inner() >= 4);
}
