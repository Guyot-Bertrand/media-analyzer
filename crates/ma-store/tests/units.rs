//! PCR, pistes et unités : écriture par l'écrivain, requêtes sur la connexion « requêtes ».
#![allow(clippy::assert_is_empty)]

use std::sync::Arc;

use ma_core::{AudioCodec, TimeKind, TrackHorizon, TrackKind, TrackSegment, Unit, UnitKind};
use ma_store::{MAX_UNIT_TICKS, PcrRow, Store, StoreOptions, TrackRow, Workspace};

fn store() -> (Arc<Workspace>, Arc<Store>) {
    let w = Arc::new(Workspace::temporary().unwrap());
    let s = w.create_store(StoreOptions::default()).unwrap();
    (w, s)
}

fn frame(pid: u32, seq: u64, time: Option<i64>, seg: Option<u32>, seg_hint: u32) -> Unit {
    Unit {
        pid,
        seq,
        offset: seq * 188,
        size: 768,
        kind: UnitKind::AudioFrame,
        time_kind: TimeKind::Pts,
        pts33: Some(126_000 + seq * 2160),
        raw_time: None,
        samples: None,
        duration: Some(2160),
        time,
        seg,
        seg_hint,
        damaged: false,
    }
}

fn h(seg: u32, time: i64) -> TrackHorizon {
    TrackHorizon {
        seg,
        time,
        offset: 0,
    }
}

fn times(v: &[Unit]) -> Vec<i64> {
    v.iter().map(|u| u.time.unwrap()).collect()
}

#[test]
fn unit_queries_follow_the_rules() {
    const PID: u32 = 0x101;
    let (_w, s) = store();
    // Trames toutes les 2160 de 0 à 21 600, durée 2160, segment 0.
    let mut rows: Vec<Unit> = (0..=10u64)
        .map(|i| frame(PID, i, Some(i64::try_from(i).unwrap() * 2160), Some(0), 0))
        .collect();
    // Trois unités non alignées (segment ambigu) d'indice 2.
    rows.extend((11..14).map(|i| frame(PID, i, None, None, 2)));
    // Une unité sans instant (pas de PTS) d'indice 2 : ni alignée, ni « non alignée ».
    let mut none = frame(PID, 14, None, None, 2);
    none.pts33 = None;
    none.time_kind = TimeKind::None;
    rows.push(none);
    // Autre PID : jamais rendu.
    rows.push(frame(0x102, 0, Some(4320), Some(0), 0));
    s.put_units(rows.clone(), vec![(PID, h(0, 21_600))])
        .unwrap();
    s.flush().unwrap();

    assert_eq!(
        times(&s.units_overlapping(PID, 3000, 6600).unwrap()),
        [2160, 4320, 6480]
    );
    assert_eq!(
        s.last_unit_at_or_before(PID, 0, 5000, u64::MAX)
            .unwrap()
            .unwrap()
            .time,
        Some(4320)
    );
    assert_eq!(
        s.last_unit_at_or_before(PID, 0, 4320, u64::MAX)
            .unwrap()
            .unwrap()
            .time,
        Some(4320)
    );
    assert_eq!(
        s.last_unit_at_or_before(PID, 0, -1, u64::MAX).unwrap(),
        None
    );
    assert_eq!(
        s.last_unit_at_or_before(PID, 1, 5000, u64::MAX).unwrap(),
        None
    );
    // Offset borné (M8-0, Tâche 8) : l'unité d'instant 4320 (offset 376) est écartée, la
    // précédente rendue.
    assert_eq!(
        s.last_unit_at_or_before(PID, 0, 5000, 375)
            .unwrap()
            .unwrap()
            .time,
        Some(2160)
    );
    assert_eq!(
        times(&s.units_starting_in(PID, 4320, 6480).unwrap()),
        [4320]
    );
    // L'aller-retour garde tous les champs.
    assert_eq!(
        s.units_starting_in(PID, 0, 1).unwrap(),
        vec![rows[0].clone()]
    );
    // Horizon validé par piste ; il ne recule jamais.
    assert_eq!(s.unit_horizon(PID), Some(h(0, 21_600)));
    assert_eq!(s.unit_horizon(0x102), None);
    s.put_units(Vec::new(), vec![(PID, h(0, 100))]).unwrap();
    s.put_units(Vec::new(), vec![(0x102, h(0, 7))]).unwrap();
    s.flush().unwrap();
    assert_eq!(s.unit_horizon(PID), Some(h(0, 21_600)));
    assert_eq!(s.unit_horizon(0x102), Some(h(0, 7)));
}

#[test]
fn unit_fields_roundtrip() {
    let (_w, s) = store();
    let kinds = [UnitKind::AudioFrame, UnitKind::Pes, UnitKind::Section];
    let tks = [
        TimeKind::Pts,
        TimeKind::Derived,
        TimeKind::Arrival,
        TimeKind::None,
    ];
    let rows: Vec<Unit> = (0..12u64)
        .map(|i| Unit {
            pid: 0x200,
            seq: i,
            offset: u64::from(u32::MAX) + i,
            size: u32::MAX - u32::try_from(i).unwrap(),
            kind: kinds[usize::try_from(i).unwrap() % 3],
            time_kind: tks[usize::try_from(i).unwrap() % 4],
            pts33: (i % 2 == 0).then_some((1 << 33) - 1 - i),
            raw_time: None,
            samples: None,
            duration: (i % 3 != 0).then_some(1920),
            time: Some(-1_000 + i64::try_from(i).unwrap() * 10),
            seg: Some(u32::try_from(i).unwrap()),
            seg_hint: u32::try_from(i).unwrap(),
            damaged: i % 5 == 0,
        })
        .collect();
    s.put_units(rows.clone(), Vec::new()).unwrap();
    s.flush().unwrap();
    assert_eq!(
        s.units_starting_in(0x200, i64::MIN, i64::MAX).unwrap(),
        rows
    );
}

#[test]
fn overlap_counts_at_most_max_unit_ticks() {
    let (_w, s) = store();
    let mut long = frame(0x101, 0, Some(0), Some(0), 0);
    long.duration = Some(10 * 90_000);
    let mut point = frame(0x101, 1, Some(100_000), Some(0), 0);
    point.duration = None;
    s.put_units(vec![long, point], Vec::new()).unwrap();
    s.flush().unwrap();
    // Durée au-delà de MAX_UNIT_TICKS : seuls MAX_UNIT_TICKS sont pris en compte.
    assert_eq!(
        times(
            &s.units_overlapping(0x101, MAX_UNIT_TICKS - 1, 50_000)
                .unwrap()
        ),
        [0]
    );
    assert!(
        s.units_overlapping(0x101, MAX_UNIT_TICKS, 50_000)
            .unwrap()
            .is_empty()
    );
    // Unité sans durée : un tick, elle tombe dans l'image qui commence à son instant.
    assert_eq!(
        times(&s.units_overlapping(0x101, 100_000, 100_001).unwrap()),
        [100_000]
    );
    assert!(
        s.units_overlapping(0x101, 100_001, 100_002)
            .unwrap()
            .is_empty()
    );
    assert!(
        s.units_overlapping(0x101, 99_000, 100_000)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn pcrs_between_offsets() {
    let (_w, s) = store();
    let rows: Vec<PcrRow> = (0..10u64)
        .map(|i| PcrRow {
            pid: 0x100,
            packet_index: i * 10,
            offset: i * 1880,
            pcr: -5 + i64::try_from(i).unwrap() * 27_000_000,
            discontinuity: i == 4,
        })
        .chain([PcrRow {
            pid: 0x200,
            packet_index: 3,
            offset: 564,
            pcr: 1,
            discontinuity: false,
        }])
        .collect();
    s.put_pcrs(rows.clone()).unwrap();
    s.flush().unwrap();
    // Bornes incluses, ordre des offsets.
    assert_eq!(s.pcrs(0x100, 1880, 5640).unwrap(), rows[1..=3].to_vec());
    assert_eq!(s.pcrs(0x100, 1881, 5639).unwrap(), rows[2..3].to_vec());
    assert_eq!(s.pcrs(0x100, 0, u64::MAX).unwrap(), rows[..10].to_vec());
    assert_eq!(s.pcrs(0x200, 0, u64::MAX).unwrap(), rows[10..].to_vec());
    assert!(s.pcrs(0x300, 0, u64::MAX).unwrap().is_empty());
    assert_eq!(s.writer_stats().rows, 11);
}

#[test]
fn tracks_roundtrip() {
    let (_w, s) = store();
    let kinds = [
        TrackKind::Audio(None),
        TrackKind::Audio(Some(AudioCodec::AacAdts)),
        TrackKind::Audio(Some(AudioCodec::AacLatm)),
        TrackKind::Audio(Some(AudioCodec::Ac3)),
        TrackKind::Audio(Some(AudioCodec::Eac3)),
        TrackKind::Audio(Some(AudioCodec::MpegAudio)),
        TrackKind::Subtitles,
        TrackKind::Teletext,
        TrackKind::Scte35,
        TrackKind::VideoOther,
        TrackKind::Data,
    ];
    let units = [UnitKind::AudioFrame, UnitKind::Pes, UnitKind::Section];
    let mut rows: Vec<TrackRow> = kinds
        .iter()
        .enumerate()
        .map(|(i, &kind)| TrackRow {
            pid: 0x1FFF - u32::try_from(i).unwrap(),
            program: u16::try_from(i).unwrap() * 1000,
            stream_type: u8::try_from(i).unwrap() * 20,
            kind,
            unit: units[i % 3],
        })
        .collect();
    s.put_tracks(rows.clone()).unwrap();
    s.flush().unwrap();
    rows.sort_by_key(|r| r.pid);
    assert_eq!(s.tracks().unwrap(), rows);
    // Une piste réécrite (unité connue au 1er PUSI) remplace l'ancienne ligne.
    let mut again = rows[0].clone();
    again.unit = UnitKind::Section;
    s.put_tracks(vec![again.clone()]).unwrap();
    s.flush().unwrap();
    let back = s.tracks().unwrap();
    assert_eq!(back.len(), rows.len());
    assert_eq!(back[0], again);
}

#[test]
fn large_unit_and_pcr_batches_are_split() {
    let (_w, s) = store();
    let n = ma_store::MAX_BATCH_ROWS as u64 * 2 + 3;
    let units: Vec<Unit> = (0..n)
        .map(|i| frame(0x101, i, Some(i64::try_from(i).unwrap()), Some(0), 0))
        .collect();
    s.put_units(units, vec![(0x101, h(1, 99))]).unwrap();
    let pcrs: Vec<PcrRow> = (0..n)
        .map(|i| PcrRow {
            pid: 0x100,
            packet_index: i,
            offset: i * 188,
            pcr: i64::try_from(i).unwrap(),
            discontinuity: false,
        })
        .collect();
    s.put_pcrs(pcrs).unwrap();
    s.flush().unwrap();
    assert_eq!(s.unit_horizon(0x101), Some(h(1, 99)));
    assert_eq!(
        s.units_starting_in(0x101, 0, i64::MAX).unwrap().len() as u64,
        n
    );
    assert_eq!(s.pcrs(0x100, 0, u64::MAX).unwrap().len() as u64, n);
    let st = s.writer_stats();
    assert_eq!(st.rows, 2 * n);
    assert!(st.max_queue >= 1);
}

#[test]
fn units_by_seq_include_unplaced_ones() {
    const PID: u32 = 0x101;
    let (_w, s) = store();
    // Alignées, non alignées et sans instant, envoyées dans le désordre des rangs.
    let mut rows: Vec<Unit> = (0..6u64)
        .map(|i| {
            frame(
                PID,
                i,
                (i % 2 == 0).then_some(i64::try_from(i).unwrap()),
                None,
                0,
            )
        })
        .collect();
    rows[5].pts33 = None;
    rows.swap(1, 4);
    rows.push(frame(0x102, 3, Some(0), Some(0), 0));
    s.put_units(rows.clone(), Vec::new()).unwrap();
    s.flush().unwrap();
    let all = s.units(PID, 0..u64::MAX).unwrap();
    assert_eq!(
        all.iter().map(|u| u.seq).collect::<Vec<_>>(),
        [0, 1, 2, 3, 4, 5]
    );
    assert_eq!(all[5].pts33, None);
    assert_eq!(all[1], rows[4]);
    assert_eq!(
        s.units(PID, 2..4)
            .unwrap()
            .iter()
            .map(|u| u.seq)
            .collect::<Vec<_>>(),
        [2, 3]
    );
    assert_eq!(s.units(PID, 6..9).unwrap(), []);
    assert_eq!(s.units(0x103, 0..u64::MAX).unwrap(), []);
}

/// C20 : unités sans instant (`pts33` absent) et non alignées (`pts33` présent, `time` absent)
/// entre la dernière unité d'instant `< from` et la première d'instant `≥ to` (par rang) ;
/// chaque borne avec son voisin.
#[test]
fn untimed_units_between_two_instants() {
    const PID: u32 = 0x101;
    let (_w, s) = store();
    // Rangs 0 à 10 : instants 0 à 21 600 ; 11 et 12 sans instant ; 13 à 30 000 ; 14 non
    // alignée ; 15 à 40 000.
    let mut rows: Vec<Unit> = (0..=10u64)
        .map(|i| frame(PID, i, Some(i64::try_from(i).unwrap() * 2160), Some(0), 0))
        .collect();
    for i in [11, 12] {
        let mut u = frame(PID, i, None, None, 0);
        u.pts33 = None;
        u.time_kind = TimeKind::None;
        rows.push(u);
    }
    rows.push(frame(PID, 13, Some(30_000), Some(0), 0));
    rows.push(frame(PID, 14, None, None, 0));
    rows.push(frame(PID, 15, Some(40_000), Some(0), 0));
    let mut other = frame(0x102, 0, None, None, 0);
    other.pts33 = None;
    rows.push(other);
    s.put_units(rows, Vec::new()).unwrap();
    s.flush().unwrap();
    let u = |from, to| {
        let c = s.untimed_between(PID, from, to, 0..=u64::MAX).unwrap();
        (c.unplaced, c.unaligned)
    };
    assert_eq!(u(25_000, 26_000), (2, 0));
    assert_eq!(u(30_001, 35_000), (0, 1));
    assert_eq!(u(30_000, 35_000), (2, 1));
    assert_eq!(u(0, 21_600), (0, 0));
    assert_eq!(u(0, 21_601), (2, 0));
    assert_eq!(u(40_000, 50_000), (0, 1));
    assert_eq!(u(40_001, 50_000), (0, 0));
    assert_eq!(u(i64::MIN, i64::MAX), (2, 1));
    // Bornées en position (paquet de début, rang × 188), bornes comprises : 11 → 2068,
    // 12 → 2256, 14 → 2632.
    let near = |from, to, offsets| {
        let c = s.untimed_between(PID, from, to, offsets).unwrap();
        (c.unplaced, c.unaligned)
    };
    assert_eq!(near(i64::MIN, i64::MAX, 2068..=2256), (2, 0));
    assert_eq!(near(i64::MIN, i64::MAX, 2069..=2632), (1, 1));
    assert_eq!(near(i64::MIN, i64::MAX, 2257..=2631), (0, 0));
    assert_eq!(near(30_000, 35_000, 0..=2067), (0, 0));
    assert_eq!(near(30_000, 35_000, 2256..=2632), (1, 1));
    assert_eq!(s.untimed_total(PID).unwrap().unplaced, 2);
    assert_eq!(s.untimed_total(PID).unwrap().unaligned, 1);
    assert_eq!(
        s.untimed_between(0x102, 0, 1, 0..=u64::MAX).unwrap(),
        ma_store::Untimed {
            unplaced: 1,
            unaligned: 0
        }
    );
}

/// Segments de piste : écrits avec le dernier lot d'unités (validés avec lui), remplacés par
/// (PID, segment), relus par numéro ; requêtes d'unités par segment de piste.
#[test]
fn track_segments_roundtrip_and_replace() {
    let (_w, s) = store();
    let seg = |n: u32, hi: i64, end: Option<u64>| TrackSegment {
        pid: 0x101,
        seg: n,
        anchor_raw33: 126_000,
        anchor: 126_000 + i64::from(n) * 1_000_000,
        lo: 126_000 + i64::from(n) * 1_000_000,
        hi,
        first_offset: u64::from(n) * 1_000_000,
        end_offset: end,
    };
    let rows: Vec<Unit> = (0..10)
        .map(|i| {
            frame(
                0x101,
                i,
                Some(126_000 + i64::try_from(i).unwrap() * 2160),
                Some(0),
                0,
            )
        })
        .collect();
    s.put_units_with_segments(
        rows,
        vec![seg(0, 145_440, None)],
        vec![(0x101, h(0, 145_440))],
    )
    .unwrap();
    s.flush().unwrap();
    assert_eq!(s.track_segments(0x101).unwrap(), [seg(0, 145_440, None)]);
    assert_eq!(s.track_segments(0x102).unwrap(), []);
    // Segment 0 fermé, segment 1 ouvert, sans unité : remplacés, relus par numéro.
    s.put_units_with_segments(
        Vec::new(),
        vec![seg(1, 1_200_000, None), seg(0, 147_600, Some(1_000_000))],
        Vec::new(),
    )
    .unwrap();
    s.flush().unwrap();
    assert_eq!(
        s.track_segments(0x101).unwrap(),
        [seg(0, 147_600, Some(1_000_000)), seg(1, 1_200_000, None)]
    );
    let in0 = s
        .units_overlapping_in_seg(0x101, 0, (126_000 + 2160, 126_000 + 4320), usize::MAX)
        .unwrap();
    assert_eq!(times(&in0), [128_160]);
    assert_eq!(
        s.units_overlapping_in_seg(0x101, 1, (126_000, 200_000), usize::MAX)
            .unwrap(),
        []
    );
    assert_eq!(
        times(
            &s.units_starting_in_seg(0x101, 0, (126_000, 130_320), usize::MAX)
                .unwrap()
        ),
        [126_000, 128_160]
    );
}
