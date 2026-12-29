//! Identifiant de piste sur 32 bits (`track_ID` d'un MP4, jusqu'à 2^32 − 1) : unités, segments
//! de piste, lignes d'image, jeux de paramètres et événements d'une piste au-delà de `u16` se
//! relisent à l'identique, sans se confondre avec la piste de même valeur modulo 2^16.

use std::sync::Arc;

use ma_core::{
    FrameEntry, Leading, ParamKind, PictureType, RapKind, TimeKind, TrackHorizon, TrackKind,
    TrackSegment, Unit, UnitKind,
};
use ma_store::{
    EventKind, EventRow, EventSource, FrameIndex, ParamSetRow, ReadLane, Store, StoreOptions,
    TrackRow, Untimed, Workspace,
};

/// Piste au-delà de `u16`.
const BIG: u32 = 70_000;
/// Même valeur modulo 2^16.
const LOW: u32 = BIG - 65_536;

fn store() -> (Arc<Workspace>, Arc<Store>) {
    let w = Arc::new(Workspace::temporary().unwrap());
    let s = w.create_store(StoreOptions::default()).unwrap();
    (w, s)
}

fn unit(pid: u32, seq: u64, time: i64) -> Unit {
    Unit {
        pid,
        seq,
        offset: 1000 + seq * 188,
        size: 768,
        kind: UnitKind::AudioFrame,
        time_kind: TimeKind::Pts,
        pts33: Some(126_000 + seq * 2160),
        raw_time: None,
        samples: None,
        duration: Some(2160),
        time: Some(time),
        seg: Some(0),
        seg_hint: 0,
        damaged: false,
    }
}

fn segment(pid: u32, anchor: i64) -> TrackSegment {
    TrackSegment {
        pid,
        seg: 0,
        anchor_raw33: 126_000,
        anchor,
        lo: anchor,
        hi: anchor + 2160,
        first_offset: 1000,
        end_offset: None,
    }
}

fn param(track: u32, byte: u8) -> ParamSetRow {
    ParamSetRow {
        track,
        serial: 0,
        kind: ParamKind::Sps,
        id: 0,
        dep: None,
        decode_idx: 0,
        offset: 5000,
        bytes: vec![0x67, byte],
    }
}

fn event(track: u32) -> EventRow {
    EventRow {
        seq: 0,
        kind: EventKind::Scte35Section,
        source: EventSource::Bytes {
            offset: 1000,
            track,
            seg: 0,
        },
        segment: None,
        pts: Some(0),
        time_s: None,
        duration_s: None,
        scheme: None,
        value: None,
        id: None,
        payload: vec![0xFC, u8::try_from(track % 251).unwrap()],
        payload_len: 2,
        placed: true,
        timescale: None,
        unit: None,
    }
}

fn horizon() -> TrackHorizon {
    TrackHorizon {
        seg: 0,
        time: 2160,
        offset: 2000,
    }
}

#[test]
#[ma_trace::covers("MP4.TRACKID.01")]
fn track_id_above_u16_roundtrip() {
    let (_w, s) = store();

    // Pistes.
    let track = |pid| TrackRow {
        pid,
        program: 1,
        stream_type: 0x0F,
        kind: TrackKind::Audio(Some(ma_core::AudioCodec::AacAdts)),
        unit: UnitKind::AudioFrame,
    };
    s.put_tracks(vec![track(BIG), track(LOW)]).unwrap();

    // Unités et segments : la piste LOW a d'autres instants, pour les distinguer.
    let (big_u, low_u) = (unit(BIG, 0, 0), unit(LOW, 0, 90_000));
    let (big_s, low_s) = (segment(BIG, 0), segment(LOW, 90_000));
    s.put_units_with_segments(
        vec![big_u.clone(), low_u.clone()],
        vec![big_s, low_s],
        vec![(BIG, horizon())],
    )
    .unwrap();

    // Lignes d'image : 3 pour BIG, 1 pour LOW.
    let mut fi = FrameIndex::new(BIG, 4);
    assert_eq!(fi.track(), BIG);
    let entries: Vec<FrameEntry> = (0..3u32)
        .map(|i| FrameEntry {
            decode_idx: i,
            pres_idx: i,
            pts: i64::from(i) * 3600,
            picture: PictureType::I,
            rap: RapKind::Idr,
            leading: Leading::None,
            start_lost: false,
        })
        .collect();
    let rows: Vec<u8> = (0..12u8).collect();
    fi.push(&entries, &[0, 1, 2], &rows, 0).unwrap();
    s.put_frames(BIG, 0, 4, rows.clone()).unwrap();
    s.put_frames(LOW, 0, 4, vec![9; 4]).unwrap();

    // Jeux de paramètres et événements.
    s.put_param_sets(vec![param(BIG, 1), param(LOW, 2)])
        .unwrap();
    s.put_events(vec![event(BIG), event(LOW)]).unwrap();
    s.flush().unwrap();

    let tracks = s.tracks().unwrap();
    assert_eq!(tracks.iter().map(|t| t.pid).collect::<Vec<_>>(), [LOW, BIG]);

    assert_eq!(s.units(BIG, 0..10).unwrap(), std::slice::from_ref(&big_u));
    assert_eq!(s.units(LOW, 0..10).unwrap(), std::slice::from_ref(&low_u));
    assert_eq!(
        s.units_starting_in(BIG, 0, 100_000).unwrap(),
        std::slice::from_ref(&big_u)
    );
    assert_eq!(
        s.units_overlapping(BIG, 0, 100_000).unwrap(),
        std::slice::from_ref(&big_u)
    );
    assert_eq!(
        s.units_overlapping_in_seg(BIG, 0, (0, 100_000), usize::MAX)
            .unwrap(),
        std::slice::from_ref(&big_u)
    );
    assert_eq!(
        s.units_starting_in_seg(LOW, 0, (0, 100_000), usize::MAX)
            .unwrap(),
        std::slice::from_ref(&low_u)
    );
    assert_eq!(
        s.last_unit_at_or_before(BIG, 0, 100_000, u64::MAX).unwrap(),
        Some(big_u)
    );
    assert_eq!(s.untimed_total(BIG).unwrap(), Untimed::default());
    assert_eq!(s.track_segments(BIG).unwrap(), [big_s]);
    assert_eq!(s.track_segments(LOW).unwrap(), [low_s]);

    assert_eq!(s.committed_frames(BIG), 3);
    assert_eq!(s.committed_frames(LOW), 1);
    assert_eq!(s.frame_gaps(BIG), 0);
    assert_eq!(s.frame_row(BIG, 2).unwrap(), Some(vec![8, 9, 10, 11]));
    assert_eq!(s.frame_row(LOW, 0).unwrap(), Some(vec![9; 4]));
    assert_eq!(s.frame_row(LOW, 2).unwrap(), None);

    assert_eq!(s.unit_horizon(BIG), Some(horizon()));
    assert_eq!(s.unit_horizon(LOW), None);

    assert_eq!(s.param_sets_at(BIG, 0).unwrap(), [param(BIG, 1)]);
    assert_eq!(s.param_sets_at(LOW, 0).unwrap(), [param(LOW, 2)]);
    assert_eq!(
        s.param_sets_for(ReadLane::Query, BIG, 0).unwrap().own,
        [param(BIG, 1)]
    );

    let at = s.events_at(ReadLane::Query, &[(BIG, 1000)]).unwrap();
    assert_eq!(at.len(), 1);
    assert_eq!(at[0].source, event(BIG).source);
    assert_eq!(at[0].payload, event(BIG).payload);
    assert_eq!(s.event_offsets(ReadLane::Query, LOW).unwrap(), [1000]);
}
