//! Choix par période ([`PeriodPicker`], conteneurs à horloge commune : MP4, fMP4) branché sur le
//! cœur ([`ma_align::align`]) : recouvrement des trames audio, jamais d'unité d'une autre
//! période, `Partial` jusqu'à l'horizon et tant qu'une unité sans instant peut tomber dans
//! l'image (MP4.ALIGN.01).

use std::sync::Arc;

use ma_align::{FactsCache, FrameSpan, PeriodPicker, align};
use ma_core::{
    AlignRule, AlignStatus, AudioCodec, PtsOrder, TimeKind, TrackHorizon, TrackKind, TrackSegment,
    Unit, UnitKind,
};
use ma_store::{MAX_UNIT_TICKS, Store, StoreOptions, TrackRow, Workspace};

const AUDIO: u32 = 2;
const FRAME: i64 = 1_920;
/// Durée de l'image.
const D: i64 = 3_600;

fn store() -> (Arc<Workspace>, Arc<Store>) {
    let w = Arc::new(Workspace::temporary().unwrap());
    let s = w.create_store(StoreOptions::default()).unwrap();
    (w, s)
}

fn audio_row() -> TrackRow {
    TrackRow {
        pid: AUDIO,
        program: 1,
        stream_type: 0,
        kind: TrackKind::Audio(Some(AudioCodec::AacAdts)),
        unit: UnitKind::AudioFrame,
    }
}

/// Trame audio de rang `seq`, d'instant `time` dans la période `seg`.
fn frame(seq: u64, seg: u32, time: Option<i64>) -> Unit {
    Unit {
        pid: AUDIO,
        seq,
        offset: 1_000 + seq * 500,
        size: 400,
        kind: UnitKind::AudioFrame,
        time_kind: if time.is_some() {
            TimeKind::Pts
        } else {
            TimeKind::None
        },
        pts33: time.map(|t| u64::try_from(t).unwrap()),
        raw_time: None,
        samples: None,
        duration: Some(1_920),
        time,
        seg: time.map(|_| seg),
        seg_hint: seg,
        damaged: false,
    }
}

/// Segment de piste de la période `seg` couvrant les instants `[lo, hi]`.
fn period(seg: u32, lo: i64, hi: i64, first_offset: u64, end_offset: Option<u64>) -> TrackSegment {
    TrackSegment {
        pid: AUDIO,
        seg,
        anchor_raw33: 0,
        anchor: 0,
        lo,
        hi,
        first_offset,
        end_offset,
    }
}

fn image(seg: u32, time: i64) -> FrameSpan {
    FrameSpan {
        video: 1,
        pres_idx: 7,
        order: PtsOrder::Presentation,
        time,
        duration: D,
        seg,
        offset: 0,
        captions: false,
        start_lost: None,
    }
}

/// `n` trames de la période `seg` à partir du rang `seq0`, instants 0, 1 920, …
fn frames(seq0: u64, seg: u32, n: u64) -> Vec<Unit> {
    (0..n)
        .map(|i| frame(seq0 + i, seg, Some(i64::try_from(i).unwrap() * FRAME)))
        .collect()
}

fn put(s: &Store, units: Vec<Unit>, segs: Vec<TrackSegment>, h: TrackHorizon) {
    s.put_units_with_segments(units, segs, vec![(AUDIO, h)])
        .unwrap();
    s.flush().unwrap();
}

fn times(u: &[Unit]) -> Vec<i64> {
    u.iter().map(|u| u.time.unwrap()).collect()
}

#[ma_trace::covers("MP4.ALIGN.01")]
#[test]
fn period_picker_overlap_audio() {
    let (_w, s) = store();
    put(
        &s,
        frames(0, 0, 50),
        vec![period(0, 0, 49 * FRAME, 1_000, None)],
        TrackHorizon {
            seg: 0,
            time: 49 * FRAME,
            offset: u64::MAX,
        },
    );
    let cache = FactsCache::default();
    for t in [0, 5_000, 9_600, 9_601, 30_000] {
        let al = align(
            &s,
            &image(0, t),
            &[audio_row()],
            &PeriodPicker,
            &cache,
            true,
        )
        .unwrap();
        assert_eq!(
            (al.video_pid, al.pres_idx, al.time, al.duration),
            (1, 7, t, D)
        );
        let tr = &al.tracks[0];
        assert_eq!((tr.pid, tr.rule), (AUDIO, AlignRule::Overlap));
        assert_eq!(tr.status, AlignStatus::Complete);
        // Exactement les trames qui recoupent [t, t + D).
        let want: Vec<i64> = (0..50)
            .map(|i| i * FRAME)
            .filter(|&x| x < t + D && x + FRAME > t)
            .collect();
        assert_ne!(want, Vec::<i64>::new());
        assert_eq!(times(&tr.units), want, "image à {t}");
        assert!(tr.units.iter().all(|u| u.seg == Some(0)));
    }
}

#[ma_trace::covers("MP4.ALIGN.01")]
#[test]
fn period_picker_never_crosses_period() {
    let (_w, s) = store();
    // Période 0 : rien pour cette piste ; périodes 1 et 2 : trames aux mêmes instants.
    let mut units = frames(0, 1, 20);
    units.extend(frames(20, 2, 20));
    put(
        &s,
        units,
        vec![
            period(1, 0, 19 * FRAME, 1_000, Some(11_000)),
            period(2, 0, 19 * FRAME, 11_000, None),
        ],
        TrackHorizon {
            seg: 2,
            time: 19 * FRAME,
            offset: u64::MAX,
        },
    );
    let cache = FactsCache::default();
    let rows = [audio_row()];
    // Image de la période 0 aux instants des trames des périodes 1 et 2 : aucune.
    let al = align(&s, &image(0, 5_000), &rows, &PeriodPicker, &cache, true).unwrap();
    assert_eq!(al.tracks[0].units, []);
    assert_eq!(al.tracks[0].status, AlignStatus::Complete);
    // Images des périodes 1 et 2 : seulement les trames de leur période.
    for (seg, seqs) in [(1, 0..20), (2, 20..40)] {
        let al = align(&s, &image(seg, 5_000), &rows, &PeriodPicker, &cache, true).unwrap();
        let tr = &al.tracks[0];
        assert_eq!(times(&tr.units), [3_840, 5_760, 7_680]);
        assert!(tr.units.iter().all(|u| seqs.contains(&u.seq)), "{tr:?}");
        assert!(tr.units.iter().all(|u| u.seg == Some(seg)));
        assert_eq!(tr.status, AlignStatus::Complete);
    }
}

#[ma_trace::covers("MP4.ALIGN.01")]
#[test]
fn period_picker_partial_until_horizon() {
    let t = 10_000;
    let end = t + D + MAX_UNIT_TICKS;
    let status = |h: Option<TrackHorizon>| {
        let (_w, s) = store();
        let units = frames(0, 1, 60);
        let segs = vec![period(1, 0, 59 * FRAME, 1_000, None)];
        let horizons = h.map(|h| (AUDIO, h)).into_iter().collect();
        s.put_units_with_segments(units, segs, horizons).unwrap();
        s.flush().unwrap();
        let al = align(
            &s,
            &image(1, t),
            &[audio_row()],
            &PeriodPicker,
            &FactsCache::default(),
            false,
        )
        .unwrap();
        al.tracks[0].status.clone()
    };
    let h = |seg, time| {
        Some(TrackHorizon {
            seg,
            time,
            offset: 0,
        })
    };
    assert_eq!(status(None), AlignStatus::Partial);
    assert_eq!(status(h(1, end - 1)), AlignStatus::Partial);
    assert_eq!(status(h(0, i64::MAX)), AlignStatus::Partial);
    assert_eq!(status(h(1, end)), AlignStatus::Complete);
    assert_eq!(status(h(2, i64::MIN)), AlignStatus::Complete);
}

#[ma_trace::covers("MP4.ALIGN.01")]
#[test]
fn untimed_units_make_partial() {
    let (_w, s) = store();
    // Trames de 0 à 19 ; la 6e est sans instant (entre 5 × 1 920 et 7 × 1 920).
    let mut units = frames(0, 0, 20);
    units[6] = frame(6, 0, None);
    put(
        &s,
        units,
        vec![period(0, 0, 19 * FRAME, 1_000, None)],
        TrackHorizon {
            seg: 0,
            time: 19 * FRAME,
            offset: u64::MAX,
        },
    );
    let cache = FactsCache::default();
    let rows = [audio_row()];
    // Image [9 700, 13 300) : la trame sans instant peut y tomber.
    let al = align(&s, &image(0, 9_700), &rows, &PeriodPicker, &cache, true).unwrap();
    let tr = &al.tracks[0];
    assert_eq!(tr.status, AlignStatus::Partial);
    assert_eq!(tr.unplaced, 1);
    // Seule la trame à 9 600 recoupe l'image (celle à 11 520 est sans instant).
    assert_eq!(times(&tr.units), [9_600]);
    // Loin d'elle : `Complete`.
    let al = align(&s, &image(0, 25_000), &rows, &PeriodPicker, &cache, true).unwrap();
    assert_eq!(al.tracks[0].status, AlignStatus::Complete);
    assert_eq!(al.tracks[0].unplaced, 0);
}

fn data_row(pid: u32) -> TrackRow {
    TrackRow {
        pid,
        program: 0,
        stream_type: 0,
        kind: TrackKind::Data,
        unit: UnitKind::Pes,
    }
}

/// `n` unités de données de la piste `pid`, toutes dans `[0, D)`.
fn dense(pid: u32, n: u64) -> Vec<Unit> {
    (0..n)
        .map(|i| Unit {
            pid,
            kind: UnitKind::Pes,
            duration: None,
            time: Some(i64::try_from(i).unwrap() % D),
            ..frame(i, 0, Some(0))
        })
        .collect()
}

/// Sécurité : unités rendues plafonnées par piste et par réponse ; une coupe rend la piste
/// `Partial`, jamais `Complete`.
#[ma_trace::covers("MP4.ALIGN.01")]
#[test]
fn units_capped_per_track_and_per_answer() {
    let (_w, s) = store();
    let pids: Vec<u32> = (10..30).collect();
    for &pid in &pids {
        let n = if pid == 10 { 5_000 } else { 4_000 };
        s.put_units_with_segments(
            dense(pid, n),
            vec![TrackSegment {
                pid,
                ..period(0, 0, D - 1, 1_000, None)
            }],
            vec![(
                pid,
                TrackHorizon {
                    seg: 0,
                    time: i64::MAX,
                    offset: u64::MAX,
                },
            )],
        )
        .unwrap();
    }
    s.flush().unwrap();
    let rows: Vec<TrackRow> = pids.iter().map(|&p| data_row(p)).collect();
    let al = align(
        &s,
        &image(0, 0),
        &rows,
        &PeriodPicker,
        &FactsCache::default(),
        true,
    )
    .unwrap();
    let first = &al.tracks[0];
    assert_eq!(first.units.len(), ma_align::MAX_TRACK_UNITS);
    assert_eq!(first.status, AlignStatus::Partial);
    let total: usize = al.tracks.iter().map(|t| t.units.len()).sum();
    assert_eq!(total, ma_align::MAX_ALIGN_UNITS);
    // Pistes entières avant le plafond total : `Complete` ; celle qui l'atteint et les
    // suivantes : `Partial`.
    assert_eq!(al.tracks[1].status, AlignStatus::Complete);
    assert_eq!(al.tracks[1].units.len(), 4_000);
    assert_eq!(al.tracks.last().unwrap().status, AlignStatus::Partial);
}
