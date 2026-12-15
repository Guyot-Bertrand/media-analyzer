//! Résultats TR 101 290 et débits en base (Tâche 3 de M3) : états, résumés, histogrammes,
//! informations PCR, tranches de débits, requêtes ramenées à N points, remplacement d'une analyse
//! et lots périmés jetés.

use std::sync::Arc;

use ma_core::{Indicator, IndicatorState};
use ma_store::{
    BrBatch, BrSlicePos, BrSliceRow, BrTiming, HIST_BUCKETS, HistDelta, MAX_BATCH_ROWS,
    MAX_PCR_POINTS, MAX_SERIES_POINTS, OccurrencePos, PcrInfoRow, ReadLane, RunKind, SLICE_TICKS,
    Store, StoreOptions, TrBatch, TrStateRow, TrSummaryRow, Workspace,
};

fn store() -> (Arc<Workspace>, Arc<Store>) {
    let w = Arc::new(Workspace::temporary().unwrap());
    let s = w.create_store(StoreOptions::default()).unwrap();
    (w, s)
}

/// Bits par seconde d'une tranche de 100 ms portant `packets` paquets de 188 octets.
fn slice_bps(packets: u64) -> f64 {
    #[allow(clippy::cast_precision_loss)]
    let p = packets as f64;
    p * 188.0 * 8.0 * 10.0
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

fn pos(packet: u64) -> OccurrencePos {
    OccurrencePos {
        packet,
        offset: packet * 188,
        arrival: Some(i64::try_from(packet).unwrap() * 1_000),
        decode_idx: if packet.is_multiple_of(2) {
            Some(u32::try_from(packet).unwrap())
        } else {
            None
        },
        program: packet.is_multiple_of(2).then_some(7),
    }
}

fn state(
    indicator: Indicator,
    pid: Option<u16>,
    program: Option<u16>,
    st: IndicatorState,
    checks: u64,
) -> TrStateRow {
    TrStateRow {
        indicator,
        pid,
        program,
        state: st,
        checks,
        mean_bps: None,
    }
}

#[test]
fn tr_rows_roundtrip_and_replace() {
    use IndicatorState::{Correct, Disabled, Error, NotEvaluable, Pending, Warning};
    let (_w, s) = store();
    let run = s.begin_run(RunKind::Tr, String::new(), 0).unwrap();
    // Chaque indicateur et chaque état relus tels qu'écrits.
    let all_states = [Pending, Correct, NotEvaluable, Warning, Error, Disabled];
    let mut states: Vec<TrStateRow> = Indicator::ALL
        .iter()
        .zip(all_states.iter().cycle())
        .map(|(&i, &st)| state(i, None, None, st, 1))
        .collect();
    states.push(TrStateRow {
        mean_bps: Some(15_040_000),
        ..state(Indicator::PcrAccuracy, Some(0x100), Some(1), Warning, 5)
    });
    states.push(state(
        Indicator::PidMissing,
        Some(0x101),
        Some(1),
        Correct,
        10,
    ));
    let summary = vec![
        TrSummaryRow {
            indicator: Indicator::Continuity,
            pid: Some(0x101),
            total: 3,
            first: pos(10),
            last: pos(31),
        },
        TrSummaryRow {
            indicator: Indicator::SyncLoss,
            pid: None,
            total: 1,
            first: pos(7),
            last: pos(7),
        },
    ];
    let hist = vec![HistDelta {
        indicator: Indicator::Continuity,
        pid: Some(0x101),
        bucket: 5,
        count: 2,
    }];
    s.put_tr(
        run,
        TrBatch {
            states: states.clone(),
            summary: summary.clone(),
            hist,
            pcr_info: Vec::new(),
        },
    )
    .unwrap();
    s.flush().unwrap();
    let mut want = states.clone();
    want.sort_by_key(|r| (r.indicator, r.pid, r.program));
    assert_eq!(s.tr_states(run).unwrap(), want);
    assert_eq!(s.tr_summary(run, &[]).unwrap(), [summary[1], summary[0]]);

    // Deuxième lot : l'état et le résumé de la même clé sont remplacés, l'histogramme cumulé.
    let replaced = state(Indicator::PidMissing, Some(0x101), Some(1), Error, 20);
    let new_summary = TrSummaryRow {
        total: 7,
        last: pos(901),
        ..summary[0]
    };
    s.put_tr(
        run,
        TrBatch {
            states: vec![replaced],
            summary: vec![new_summary],
            hist: vec![HistDelta {
                indicator: Indicator::Continuity,
                pid: Some(0x101),
                bucket: 5,
                count: 3,
            }],
            pcr_info: Vec::new(),
        },
    )
    .unwrap();
    s.flush().unwrap();
    let got = s.tr_states(run).unwrap();
    assert_eq!(got.len(), want.len());
    let row = got
        .iter()
        .find(|r| r.indicator == Indicator::PidMissing && r.pid == Some(0x101))
        .unwrap();
    assert_eq!(row, &replaced);
    assert_eq!(s.tr_summary(run, &[0x101]).unwrap(), [new_summary]);
    assert_eq!(s.tr_summary(run, &[0x102]).unwrap(), []);
    let h = s
        .tr_histogram(run, Indicator::Continuity, Some(0x101), HIST_BUCKETS)
        .unwrap();
    assert_eq!(h.len(), 1_024);
    assert_eq!(h[5], 5);
    assert_eq!(h.iter().sum::<u64>(), 5);
}

#[test]
fn histogram_regroups_to_points() {
    let (_w, s) = store();
    let run = s.begin_run(RunKind::Tr, String::new(), 0).unwrap();
    let mut hist = Vec::new();
    for pid in [0x101, 0x102] {
        for bucket in 0..HIST_BUCKETS {
            hist.push(HistDelta {
                indicator: Indicator::Continuity,
                pid: Some(pid),
                bucket,
                count: 1,
            });
        }
    }
    // Un autre indicateur ne se mêle pas au premier.
    hist.push(HistDelta {
        indicator: Indicator::Crc,
        pid: Some(0x101),
        bucket: 0,
        count: 100,
    });
    s.put_tr(
        run,
        TrBatch {
            hist,
            ..TrBatch::default()
        },
    )
    .unwrap();
    s.flush().unwrap();
    let one = s
        .tr_histogram(run, Indicator::Continuity, Some(0x101), 16)
        .unwrap();
    assert_eq!(one, [64; 16]);
    let all = s
        .tr_histogram(run, Indicator::Continuity, None, 16)
        .unwrap();
    assert_eq!(all, [128; 16]);
    // Sans occurrence : `points` zéros ; `points` nul : rien.
    assert_eq!(
        s.tr_histogram(run, Indicator::Pat, None, 4).unwrap(),
        [0; 4]
    );
    assert_eq!(
        s.tr_histogram(run, Indicator::Continuity, None, 0).unwrap(),
        Vec::<u64>::new()
    );
    // Plus de points que de tranches : une valeur par tranche.
    assert_eq!(
        s.tr_histogram(run, Indicator::Continuity, None, 5_000)
            .unwrap()
            .len(),
        1_024
    );
    // Un regroupement inégal garde la somme.
    let three = s
        .tr_histogram(run, Indicator::Continuity, Some(0x102), 3)
        .unwrap();
    assert_eq!(three.len(), 3);
    assert_eq!(three.iter().sum::<u64>(), 1_024);
    // Plusieurs PID réunis en une lecture (revue finale M6a R-m4) ; aucun : tous.
    assert_eq!(
        s.tr_histogram_of(run, Indicator::Continuity, &[0x101, 0x102], 16)
            .unwrap(),
        [128; 16]
    );
    assert_eq!(
        s.tr_histogram_of(run, Indicator::Continuity, &[0x102, 0x999], 16)
            .unwrap(),
        [64; 16]
    );
    assert_eq!(
        s.tr_histogram_of(run, Indicator::Continuity, &[], 16)
            .unwrap(),
        [128; 16]
    );
}

#[test]
fn big_batches_are_split() {
    let (_w, s) = store();
    let run = s.begin_run(RunKind::Tr, String::new(), 0).unwrap();
    let n = 3 * MAX_BATCH_ROWS + 5;
    let hist: Vec<HistDelta> = (0..n)
        .map(|i| HistDelta {
            indicator: Indicator::Continuity,
            pid: Some(0x101),
            bucket: u32::try_from(i).unwrap() % HIST_BUCKETS,
            count: 1,
        })
        .collect();
    let states: Vec<TrStateRow> = (0..u16::try_from(MAX_BATCH_ROWS + 1).unwrap())
        .map(|pid| {
            state(
                Indicator::PidMissing,
                Some(pid),
                Some(1),
                IndicatorState::Correct,
                1,
            )
        })
        .collect();
    s.put_tr(
        run,
        TrBatch {
            states,
            hist,
            ..TrBatch::default()
        },
    )
    .unwrap();
    let slices: Vec<BrSliceRow> = (0..i64::try_from(n).unwrap())
        .map(|slice| BrSliceRow {
            pid: 0x100,
            slice,
            packets: 1,
        })
        .collect();
    let br = s.begin_run(RunKind::Bitrate, String::new(), 0).unwrap();
    s.put_bitrate(
        br,
        BrBatch {
            slices,
            totals: vec![(0x100, n as u64)],
            ..BrBatch::default()
        },
    )
    .unwrap();
    s.flush().unwrap();
    let h = s.tr_histogram(run, Indicator::Continuity, None, 1).unwrap();
    assert_eq!(h, [n as u64]);
    assert_eq!(s.tr_states(run).unwrap().len(), MAX_BATCH_ROWS + 1);
    let st = s.bitrate_stats(br, 10).unwrap();
    assert_eq!(st.total_packets, n as u64);
}

#[test]
fn pcr_info_regroups_slices() {
    let (_w, s) = store();
    let run = s.begin_run(RunKind::Tr, String::new(), 0).unwrap();
    let rows: Vec<PcrInfoRow> = (0..100)
        .map(|slice| PcrInfoRow {
            pid: 0x100,
            slice,
            mean_bps: 1_000 + u64::try_from(slice).unwrap(),
            dev_min_ns: -slice,
            dev_max_ns: slice,
            pcrs: 4,
        })
        .collect();
    let other = PcrInfoRow {
        pid: 0x200,
        slice: 3,
        mean_bps: 7,
        dev_min_ns: 0,
        dev_max_ns: 0,
        pcrs: 1,
    };
    s.put_tr(
        run,
        TrBatch {
            pcr_info: rows.iter().copied().chain([other]).collect(),
            ..TrBatch::default()
        },
    )
    .unwrap();
    // Une tranche renvoyée (même PID, même tranche) se fusionne avec la précédente : écarts
    // extrêmes des deux, PCR additionnés, débit moyen de la seconde (la plus récente).
    let again = PcrInfoRow {
        mean_bps: 2_000,
        dev_min_ns: -200,
        dev_max_ns: 50,
        pcrs: 3,
        ..rows[99]
    };
    s.put_tr(
        run,
        TrBatch {
            pcr_info: vec![again],
            ..TrBatch::default()
        },
    )
    .unwrap();
    s.flush().unwrap();
    let mut want = rows.clone();
    want[99] = PcrInfoRow {
        mean_bps: 2_000,
        dev_min_ns: -200,
        dev_max_ns: 99,
        pcrs: 7,
        ..rows[99]
    };
    assert_eq!(s.pcr_info(run, 0x100, 100).unwrap(), want);
    assert_eq!(s.pcr_info(run, 0x100, 1_000).unwrap(), want);
    assert_eq!(s.pcr_info(run, 0x200, 10).unwrap(), [other]);
    assert_eq!(s.pcr_info(run, 0x300, 10).unwrap(), []);
    assert_eq!(s.pcr_info(run, 0x100, 0).unwrap(), []);
    assert_eq!(s.pcr_info(run, 0x100, u32::MAX).unwrap(), want);
    let ten = s.pcr_info(run, 0x100, 10).unwrap();
    assert_eq!(ten.len(), 10);
    // Groupe 0 : tranches 0 à 9 ; PCR sommés, écarts extrêmes, débit moyen pondéré.
    assert_eq!(
        ten[0],
        PcrInfoRow {
            pid: 0x100,
            slice: 0,
            mean_bps: 1_004,
            dev_min_ns: -9,
            dev_max_ns: 9,
            pcrs: 40,
        }
    );
    assert_eq!(
        (ten[9].slice, ten[9].dev_min_ns, ten[9].dev_max_ns),
        (90, -200, 99)
    );
    // Tranches 90 à 98 à 1 090…1 098 (4 PCR chacune), tranche 99 à 2 000 (7 PCR) : moyenne
    // pondérée par les PCR.
    assert_eq!(ten[9].pcrs, 9 * 4 + 7);
    assert_eq!(ten[9].mean_bps, (9_846 * 4 + 2_000 * 7) / 43);
}

/// Base de débits : `per_slice[pid]` paquets dans chacune des tranches `slices`, positions
/// `offset = tranche × 1 000 × 188`, `packet = tranche × 1 000`.
fn bitrate_run(
    s: &Store,
    per_slice: &[(u16, u32)],
    slices: &[i64],
    timing: Option<BrTiming>,
) -> u32 {
    let run = s.begin_run(RunKind::Bitrate, String::new(), 0).unwrap();
    let mut b = BrBatch {
        timing,
        ..BrBatch::default()
    };
    for &slice in slices {
        for &(pid, packets) in per_slice {
            b.slices.push(BrSliceRow {
                pid,
                slice,
                packets,
            });
        }
        let k = u64::try_from(slice).unwrap();
        b.positions.push(BrSlicePos {
            slice,
            offset: k * 1_000 * 188,
            packet: k * 1_000,
        });
    }
    b.totals = per_slice
        .iter()
        .map(|&(pid, packets)| (pid, u64::from(packets) * slices.len() as u64))
        .collect();
    s.put_bitrate(run, b).unwrap();
    s.flush().unwrap();
    run
}

#[test]
fn cbr_stats_are_exact() {
    let (_w, s) = store();
    let timing = BrTiming {
        first_offset: 0,
        last_offset: 100_000 * 188,
        ticks: 10 * 27_000_000,
        packet_size: 188,
    };
    let slices: Vec<i64> = (0..100).collect();
    let run = bitrate_run(&s, &[(0x100, 900), (0x101, 100)], &slices, Some(timing));
    let st = s.bitrate_stats(run, 10).unwrap();
    assert_eq!(st.total_packets, 100_000);
    let mux = st.mux_bps.unwrap();
    assert!(close(mux, 15_040_000.0), "{mux}");
    assert_eq!(st.pids.len(), 2);
    let (a, b) = (&st.pids[0], &st.pids[1]);
    assert_eq!(
        (a.pid, a.packets, b.pid, b.packets),
        (0x100, 90_000, 0x101, 10_000)
    );
    assert!(close(a.share, 0.9) && close(b.share, 0.1));
    assert!(close(a.share + b.share, 1.0));
    for p in [a, b] {
        let mean = p.mean_bps.unwrap();
        assert_eq!(p.min_bps, p.max_bps, "{p:?}");
        assert!(close(p.min_bps.unwrap(), mean), "{p:?}");
    }
    assert!(close(a.mean_bps.unwrap(), 13_536_000.0));
    // Même fenêtre d'une tranche : chaque tranche est pleine.
    let one = s.bitrate_stats(run, 1).unwrap();
    assert!(close(one.pids[0].max_bps.unwrap(), slice_bps(900)));
    // C27 : en paquets de 204 octets, le débit du multiplex est ramené à 188 octets par paquet.
    let s204 = bitrate_run(
        &s,
        &[(0x100, 1_000)],
        &slices,
        Some(BrTiming {
            first_offset: 0,
            last_offset: 100_000 * 204,
            ticks: 10 * 27_000_000,
            packet_size: 204,
        }),
    );
    let mux = s.bitrate_stats(s204, 10).unwrap().mux_bps.unwrap();
    assert!(close(mux, 15_040_000.0), "{mux}");
}

#[test]
fn min_counts_empty_windows() {
    let (_w, s) = store();
    let timing = BrTiming {
        first_offset: 0,
        last_offset: 1_000 * 188,
        ticks: 4 * 27_000_000,
        packet_size: 188,
    };
    let slices: Vec<i64> = (0..10).chain(30..40).collect();
    let run = bitrate_run(&s, &[(0x101, 50)], &slices, Some(timing));
    let ten = s.bitrate_stats(run, 10).unwrap();
    let p = &ten.pids[0];
    assert_eq!(p.min_bps, Some(0.0));
    assert!(close(p.max_bps.unwrap(), slice_bps(50)));
    let one = s.bitrate_stats(run, 1).unwrap();
    assert_eq!(one.pids[0].min_bps, Some(0.0));
    assert!(close(one.pids[0].max_bps.unwrap(), slice_bps(50)));
    // Fenêtre plus longue que la présence du PID : une seule fenêtre, ramenée à sa durée.
    let long = s.bitrate_stats(run, 100).unwrap();
    let want = slice_bps(50 * 20) / 100.0;
    assert!(close(long.pids[0].min_bps.unwrap(), want));
    assert!(close(long.pids[0].max_bps.unwrap(), want));
}

#[test]
fn window_is_a_query_parameter() {
    let (_w, s) = store();
    let run = s.begin_run(RunKind::Bitrate, String::new(), 0).unwrap();
    // Tranches paires à 10 paquets, impaires à 30.
    let slices: Vec<BrSliceRow> = (0..20)
        .map(|slice| BrSliceRow {
            pid: 0x100,
            slice,
            packets: if slice % 2 == 0 { 10 } else { 30 },
        })
        .collect();
    s.put_bitrate(
        run,
        BrBatch {
            slices,
            totals: vec![(0x100, 400)],
            timing: Some(BrTiming {
                first_offset: 0,
                last_offset: 400 * 188,
                ticks: 2 * 27_000_000,
                packet_size: 188,
            }),
            ..BrBatch::default()
        },
    )
    .unwrap();
    s.flush().unwrap();
    let one = s.bitrate_stats(run, 1).unwrap().pids[0].clone();
    let ten = s.bitrate_stats(run, 10).unwrap().pids[0].clone();
    assert!(close(one.min_bps.unwrap(), slice_bps(10)));
    assert!(close(one.max_bps.unwrap(), slice_bps(30)));
    assert!(close(ten.min_bps.unwrap(), slice_bps(20)));
    assert!(close(ten.max_bps.unwrap(), slice_bps(20)));
    assert_ne!(one.min_bps, ten.min_bps);
    assert_ne!(one.max_bps, ten.max_bps);
    // Rien n'est réécrit : la première fenêtre redonne les mêmes valeurs.
    assert_eq!(s.bitrate_stats(run, 1).unwrap().pids[0], one);
}

#[test]
fn series_has_n_points_and_positions() {
    let (_w, s) = store();
    let slices: Vec<i64> = (0..1_000).collect();
    let run = bitrate_run(&s, &[(0x100, 10), (0x101, 5)], &slices, None);
    let pts = s.bitrate_series(run, &[], 100).unwrap();
    assert_eq!(pts.len(), 100);
    for (i, p) in pts.iter().enumerate() {
        let first = 10 * i64::try_from(i).unwrap();
        assert_eq!((p.slice_from, p.slice_to), (first, first + 10), "{i}");
        let k = u64::try_from(first).unwrap();
        assert_eq!((p.offset, p.packet), (k * 1_000 * 188, k * 1_000));
        assert_eq!(p.bps.len(), 2);
        assert_eq!(p.bps[0].0, 0x100);
        assert!(close(p.bps[0].1, slice_bps(10)));
        assert_eq!(p.bps[1].0, 0x101);
        assert!(close(p.bps[1].1, slice_bps(5)));
        assert!(close(p.total_bps, slice_bps(15)));
    }
    // Une sélection de PID garde le total du multiplex.
    let sel = s.bitrate_series(run, &[0x101], 100).unwrap();
    assert_eq!(sel.len(), 100);
    assert_eq!(sel[3].bps.len(), 1);
    assert_eq!(sel[3].bps[0].0, 0x101);
    assert!(close(sel[3].total_bps, slice_bps(15)));
    // Plus de points que de tranches : une tranche par point ; `points` nul : rien.
    assert_eq!(s.bitrate_series(run, &[], 5_000).unwrap().len(), 1_000);
    assert_eq!(s.bitrate_series(run, &[], 0).unwrap(), []);
    // N points exactement même quand N ne divise pas le nombre de tranches.
    let odd = s.bitrate_series(run, &[], 300).unwrap();
    assert_eq!(odd.len(), 300);
    assert_eq!(odd.first().unwrap().slice_from, 0);
    assert_eq!(odd.last().unwrap().slice_to, 1_000);
    assert!(odd.windows(2).all(|w| w[0].slice_to == w[1].slice_from));
    for p in &odd {
        assert!(close(p.total_bps, slice_bps(15)), "{p:?}");
    }
}

/// `points` est plafonné à `MAX_SERIES_POINTS` : la mémoire et le nombre de requêtes de la
/// série ne dépendent pas de la valeur demandée.
#[test]
fn series_points_are_capped() {
    let (_w, s) = store();
    let run = bitrate_run(&s, &[(0x100, 10)], &[0, 100_000], None);
    let pts = s.bitrate_series(run, &[], u32::MAX).unwrap();
    assert_eq!(pts.len(), MAX_SERIES_POINTS as usize);
    assert_eq!(pts.first().unwrap().slice_from, 0);
    assert_eq!(pts.last().unwrap().slice_to, 100_001);
    let below = s.bitrate_series(run, &[], MAX_SERIES_POINTS - 1).unwrap();
    assert_eq!(below.len(), MAX_SERIES_POINTS as usize - 1);
}

#[test]
fn series_skips_empty_groups_to_the_next_position() {
    let (_w, s) = store();
    let slices: Vec<i64> = (0..10).chain(30..40).collect();
    let run = bitrate_run(&s, &[(0x101, 50)], &slices, None);
    let pts = s.bitrate_series(run, &[], 4).unwrap();
    assert_eq!(pts.len(), 4);
    // Groupe 10 à 19, vide : débit nul, position du premier paquet qui suit (tranche 30).
    assert_eq!((pts[1].slice_from, pts[1].slice_to), (10, 20));
    assert_eq!(pts[1].total_bps, 0.0);
    assert_eq!(pts[1].packet, 30_000);
    assert_eq!(pts[3].packet, 30_000);
    // Sans tranche : aucune série.
    let empty = s.begin_run(RunKind::Bitrate, String::new(), 0).unwrap();
    s.flush().unwrap();
    assert_eq!(s.bitrate_series(empty, &[], 10).unwrap(), []);
}

#[test]
fn stats_without_timing_give_shares_only() {
    let (_w, s) = store();
    let slices: Vec<i64> = (0..10).collect();
    let run = bitrate_run(&s, &[(0x100, 3), (0x1FFF, 1)], &slices, None);
    let st = s.bitrate_stats(run, 10).unwrap();
    assert_eq!(st.total_packets, 40);
    assert_eq!(st.mux_bps, None);
    let shares: Vec<(u16, f64)> = st.pids.iter().map(|p| (p.pid, p.share)).collect();
    assert_eq!(shares, [(0x100, 0.75), (0x1FFF, 0.25)]);
    for p in &st.pids {
        assert_eq!(
            (p.mean_bps, p.min_bps, p.max_bps),
            (None, None, None),
            "{p:?}"
        );
    }
    // Durée nulle : pas de débit non plus.
    let flat = bitrate_run(
        &s,
        &[(0x100, 3)],
        &slices,
        Some(BrTiming {
            first_offset: 0,
            last_offset: 0,
            ticks: 0,
            packet_size: 188,
        }),
    );
    assert_eq!(s.bitrate_stats(flat, 10).unwrap().mux_bps, None);
    // Analyse vide : aucun paquet, aucune part.
    let empty = s.begin_run(RunKind::Bitrate, String::new(), 0).unwrap();
    s.flush().unwrap();
    let st = s.bitrate_stats(empty, 10).unwrap();
    assert_eq!((st.total_packets, st.mux_bps, st.pids.len()), (0, None, 0));
}

fn some_tr() -> TrBatch {
    TrBatch {
        states: vec![state(
            Indicator::Pat,
            None,
            None,
            IndicatorState::Correct,
            3,
        )],
        summary: vec![TrSummaryRow {
            indicator: Indicator::Pat,
            pid: None,
            total: 1,
            first: pos(1),
            last: pos(1),
        }],
        hist: vec![HistDelta {
            indicator: Indicator::Pat,
            pid: None,
            bucket: 0,
            count: 1,
        }],
        pcr_info: vec![PcrInfoRow {
            pid: 0x100,
            slice: 0,
            mean_bps: 1,
            dev_min_ns: 0,
            dev_max_ns: 0,
            pcrs: 1,
        }],
    }
}

fn some_br() -> BrBatch {
    BrBatch {
        slices: vec![BrSliceRow {
            pid: 0x100,
            slice: 0,
            packets: 1,
        }],
        positions: vec![BrSlicePos {
            slice: 0,
            offset: 0,
            packet: 0,
        }],
        totals: vec![(0x100, 1)],
        timing: Some(BrTiming {
            first_offset: 0,
            last_offset: 188,
            ticks: SLICE_TICKS,
            packet_size: 188,
        }),
    }
}

/// Vrai si l'analyse `tr` (contrôles) n'a plus rien en base.
fn tr_is_empty(s: &Store, tr: u32) -> bool {
    s.tr_states(tr).unwrap().is_empty()
        && s.tr_summary(tr, &[]).unwrap().is_empty()
        && s.tr_histogram(tr, Indicator::Pat, None, 1).unwrap() == [0]
        && s.pcr_info(tr, 0x100, 10).unwrap().is_empty()
}

/// Vrai si l'analyse `br` (débits) n'a plus rien en base.
fn br_is_empty(s: &Store, br: u32) -> bool {
    let st = s.bitrate_stats(br, 10).unwrap();
    st.total_packets == 0
        && st.mux_bps.is_none()
        && st.pids.is_empty()
        && s.bitrate_series(br, &[], 10).unwrap().is_empty()
}

#[test]
fn new_run_clears_tr_and_bitrate_tables() {
    let (_w, s) = store();
    let tr1 = s.begin_run(RunKind::Tr, String::new(), 0).unwrap();
    let br1 = s.begin_run(RunKind::Bitrate, String::new(), 0).unwrap();
    s.put_tr(tr1, some_tr()).unwrap();
    s.put_bitrate(br1, some_br()).unwrap();
    s.flush().unwrap();
    assert!(!tr_is_empty(&s, tr1) && !br_is_empty(&s, br1));
    assert_eq!(s.bitrate_series(br1, &[], 10).unwrap().len(), 1);
    // Remplacer les contrôles laisse les débits.
    let tr2 = s.begin_run(RunKind::Tr, String::new(), 0).unwrap();
    s.flush().unwrap();
    assert!(tr_is_empty(&s, tr1) && tr_is_empty(&s, tr2));
    assert!(!br_is_empty(&s, br1));
    let br2 = s.begin_run(RunKind::Bitrate, String::new(), 0).unwrap();
    s.flush().unwrap();
    assert!(br_is_empty(&s, br1) && br_is_empty(&s, br2));
}

#[test]
fn stale_tr_batch_is_dropped() {
    let (_w, s) = store();
    let tr1 = s.begin_run(RunKind::Tr, String::new(), 0).unwrap();
    let br1 = s.begin_run(RunKind::Bitrate, String::new(), 0).unwrap();
    let tr2 = s.begin_run(RunKind::Tr, String::new(), 0).unwrap();
    let br2 = s.begin_run(RunKind::Bitrate, String::new(), 0).unwrap();
    s.put_tr(tr1, some_tr()).unwrap();
    s.put_bitrate(br1, some_br()).unwrap();
    // Une analyse jamais commencée n'écrit rien non plus.
    s.put_tr(99, some_tr()).unwrap();
    s.put_bitrate(98, some_br()).unwrap();
    s.flush().unwrap();
    assert!(tr_is_empty(&s, tr1) && br_is_empty(&s, br1));
    assert!(tr_is_empty(&s, 99) && br_is_empty(&s, 98));
    s.put_tr(tr2, some_tr()).unwrap();
    s.put_bitrate(br2, some_br()).unwrap();
    s.flush().unwrap();
    assert!(!tr_is_empty(&s, tr2) && !br_is_empty(&s, br2));
}

#[test]
fn constants_are_the_plan_values() {
    assert_eq!(HIST_BUCKETS, 1_024);
    assert_eq!(SLICE_TICKS, 2_700_000);
    assert_eq!(SLICE_TICKS * 10, ma_core::TICKS_PER_SECOND);
}

/// Report T3 (m3) : un lot TR ou de débits n'est écrit que sous l'analyse courante de **son**
/// genre ; ni l'indexation (0) ni l'analyse courante de l'autre genre ne le reçoivent.
#[test]
fn batches_need_a_live_run_of_their_kind() {
    let (_w, s) = store();
    let tr = s.begin_run(RunKind::Tr, String::new(), 0).unwrap();
    let br = s.begin_run(RunKind::Bitrate, String::new(), 0).unwrap();
    s.put_tr(0, some_tr()).unwrap();
    s.put_bitrate(0, some_br()).unwrap();
    s.put_tr(br, some_tr()).unwrap();
    s.put_bitrate(tr, some_br()).unwrap();
    s.flush().unwrap();
    assert!(tr_is_empty(&s, 0) && br_is_empty(&s, 0));
    assert!(tr_is_empty(&s, br) && br_is_empty(&s, tr));
    s.put_tr(tr, some_tr()).unwrap();
    s.put_bitrate(br, some_br()).unwrap();
    s.flush().unwrap();
    assert!(!tr_is_empty(&s, tr) && !br_is_empty(&s, br));
}

#[test]
fn pcr_info_is_capped_and_run_info_reads_on_the_given_lane() {
    let (_w, s) = store();
    let run = s.begin_run(RunKind::Tr, String::new(), 0).unwrap();
    let n = i64::from(MAX_PCR_POINTS) + 900;
    let rows: Vec<PcrInfoRow> = (0..n)
        .map(|slice| PcrInfoRow {
            pid: 0x100,
            slice,
            mean_bps: 1_000,
            dev_min_ns: 0,
            dev_max_ns: 0,
            pcrs: 1,
        })
        .collect();
    s.put_tr(
        run,
        TrBatch {
            pcr_info: rows,
            ..TrBatch::default()
        },
    )
    .unwrap();
    s.flush().unwrap();
    let all = s.pcr_info(run, 0x100, u32::MAX).unwrap();
    assert!(all.len() <= MAX_PCR_POINTS as usize, "{}", all.len());
    assert_eq!(
        all.iter().map(|r| u64::from(r.pcrs)).sum::<u64>(),
        u64::try_from(n).unwrap()
    );
    // Voie « analyses » : la voie « requêtes » n'est pas empruntée.
    let (query, analysis) = (
        s.lane_reads(ReadLane::Query),
        s.lane_reads(ReadLane::Analysis),
    );
    assert_eq!(
        s.run_info_on(ReadLane::Analysis, RunKind::Tr).unwrap(),
        s.run_info(RunKind::Tr).unwrap()
    );
    s.message_counts_on(ReadLane::Analysis, &ma_store::MessageFilter::default())
        .unwrap();
    assert_eq!(s.lane_reads(ReadLane::Analysis), analysis + 2);
    assert_eq!(s.lane_reads(ReadLane::Query), query + 1);
}

/// Variantes `_on` (export d'une vue, voie des analyses) : mêmes lignes que les lectures de
/// l'écran, sans toucher à la voie des requêtes.
#[test]
fn view_reads_on_the_given_lane_match_the_screen_reads() {
    let (_w, s) = store();
    let tr = s.begin_run(RunKind::Tr, String::new(), 0).unwrap();
    s.put_tr(tr, some_tr()).unwrap();
    let br = s.begin_run(RunKind::Bitrate, String::new(), 0).unwrap();
    s.put_bitrate(br, some_br()).unwrap();
    s.flush().unwrap();
    let f = ma_store::MessageFilter::default();
    let (query, analysis) = (
        s.lane_reads(ReadLane::Query),
        s.lane_reads(ReadLane::Analysis),
    );
    let states = s.tr_states_on(ReadLane::Analysis, tr).unwrap();
    let summary = s.tr_summary_on(ReadLane::Analysis, tr, &[]).unwrap();
    let rates = s.bitrate_stats_on(ReadLane::Analysis, br, 10).unwrap();
    let nodes = s.message_counts_by_node_on(ReadLane::Analysis, &f).unwrap();
    assert_eq!(s.lane_reads(ReadLane::Query), query);
    assert_eq!(s.lane_reads(ReadLane::Analysis), analysis + 4);
    assert_eq!(states.len(), 1);
    assert_eq!(states, s.tr_states(tr).unwrap());
    assert_eq!(summary.len(), 1);
    assert_eq!(summary, s.tr_summary(tr, &[]).unwrap());
    assert_eq!(rates.total_packets, 1);
    assert_eq!(rates, s.bitrate_stats(br, 10).unwrap());
    assert_eq!(nodes, s.message_counts_by_node(&f).unwrap());
}
