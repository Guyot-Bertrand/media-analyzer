//! Courbes et analyses par piste.

#![allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]

use std::sync::Arc;

use ma_core::{
    AxisTime, Clause, Episode, EpisodeRule, Family, Message, MsgDef, Severity, TICKS_PER_SECOND,
    Worst,
};
use ma_store::{
    CurveBatch, CurveBuilder, CurveId, CurveSegmentRow, CurveSlice, MAX_CURVE_POINTS, PageFrom,
    RuleResultRow, RunKind, RunReporter, RunStatus, Store, StoreOptions, Workspace,
};
use ma_trace::covers;

const PICTURE: i64 = TICKS_PER_SECOND / 25;

fn store() -> (Arc<Workspace>, Arc<Store>) {
    let w = Arc::new(Workspace::temporary().unwrap());
    let s = w.create_store(StoreOptions::default()).unwrap();
    (w, s)
}

/// Écrit la courbe `value(image)` de `pictures` images à 25 images par seconde.
fn write(store: &Store, run: u32, track: u32, pictures: u32, value: impl Fn(u32) -> i64) {
    let mut b = CurveBuilder::new(CurveId::Margin);
    for i in 0..pictures {
        b.push(AxisTime(i64::from(i) * PICTURE), value(i), i);
        if i % 10_000 == 0 {
            let blocks = b.take();
            let batch = CurveBatch {
                track,
                blocks,
                ..CurveBatch::default()
            };
            store.put_curves(run, batch).unwrap();
        }
    }
    let batch = CurveBatch {
        track,
        blocks: b.finish(),
        ..CurveBatch::default()
    };
    store.put_curves(run, batch).unwrap();
}

fn read(s: &Store, run: u32, track: u32, window: (i64, i64), points: u32) -> Vec<CurveSlice> {
    let (from, to) = (AxisTime(window.0), AxisTime(window.1));
    s.curve(run, track, CurveId::Margin, from, to, points)
        .unwrap()
}

/// Une seule image creuse sur une heure : visible à toute échelle, avec son rang.
#[test]
#[covers("BUF.CURVE.01")]
fn narrow_peak_visible_at_any_scale() {
    let (_w, s) = store();
    let run = s
        .begin_track_run(RunKind::Timing, 7, String::new(), 0)
        .unwrap();
    let n = 90_000;
    write(&s, run, 7, n, |i| if i == 54_321 { -5 } else { 1_000 });
    s.flush().unwrap();
    let hour = i64::from(n) * PICTURE;
    for points in [1, 10, 1_000, 2_250, MAX_CURVE_POINTS, u32::MAX] {
        let c = read(&s, run, 7, (0, hour), points);
        assert_eq!(c.len(), points.min(MAX_CURVE_POINTS) as usize, "{points}");
        assert_eq!(c.iter().filter(|p| p.min == -5).count(), 1, "{points}");
        assert!(c.iter().all(|p| p.max == 1_000 && !p.is_empty()));
        assert!(c.is_sorted_by_key(|p| (p.t, p.first_idx)));
    }
    // De près : une tranche par 100 ms, celle du creux commence à sa première image.
    let at = 54_321 * PICTURE;
    let c = read(
        &s,
        run,
        7,
        (at - TICKS_PER_SECOND, at + TICKS_PER_SECOND),
        1_000,
    );
    let low = c.iter().find(|p| p.min == -5).unwrap();
    assert_eq!((c.len(), low.first_idx), (21, 54_320));
}

/// Trou de l'axe : marqué, jamais comblé. Hors de la courbe : rien.
#[test]
#[covers("BUF.CURVE.01")]
fn holes_are_marked() {
    let (_w, s) = store();
    let run = s
        .begin_track_run(RunKind::Timing, 7, String::new(), 0)
        .unwrap();
    let mut b = CurveBuilder::new(CurveId::Margin);
    b.push(AxisTime(0), 1, 0);
    b.push(AxisTime(10 * TICKS_PER_SECOND), 2, 1);
    // Un recul ne déplace pas les points déjà posés.
    b.push(AxisTime(-TICKS_PER_SECOND), 3, 2);
    let blocks = b.finish();
    s.put_curves(
        run,
        CurveBatch {
            track: 7,
            blocks,
            ..CurveBatch::default()
        },
    )
    .unwrap();
    s.flush().unwrap();
    let c = read(&s, run, 7, (0, 11 * TICKS_PER_SECOND), 11);
    let empty: Vec<bool> = c.iter().map(CurveSlice::is_empty).collect();
    assert_eq!(empty, [&[false][..], &[true; 9], &[false]].concat());
    assert_eq!((c[10].min, c[10].max, c[10].first_idx), (2, 3, 1));
    assert_eq!(c[3].t, 3 * TICKS_PER_SECOND);
    let far = 10_000 * TICKS_PER_SECOND;
    assert_eq!(read(&s, run, 7, (far, 2 * far), 10), []);
    assert_eq!(read(&s, run, 7, (5, 5), 10), []);
    assert_eq!(read(&s, run, 7, (i64::MIN, i64::MAX), 10).len(), 10);
}

/// 24 h à 25 images par seconde, trois courbes au bruit d'une seconde : 64 Mio au plus.
#[test]
#[covers("BUF.CURVE.01")]
fn curve_size_bounded() {
    let (w, s) = store();
    let run = s
        .begin_track_run(RunKind::Timing, 7, String::new(), 0)
        .unwrap();
    let mut noise = 1_u64;
    let mut curves = [CurveId::Margin, CurveId::Cadence, CurveId::Av].map(CurveBuilder::new);
    for i in 0..24 * 3600 * 25_u32 {
        for c in &mut curves {
            noise ^= noise << 13;
            noise ^= noise >> 7;
            noise ^= noise << 17;
            let v = (noise % (2 * TICKS_PER_SECOND.unsigned_abs())) as i64 - TICKS_PER_SECOND;
            c.push(AxisTime(i64::from(i) * PICTURE), v, i);
        }
        if i % 20_000 == 0 {
            for c in &mut curves {
                let blocks = c.take();
                s.put_curves(
                    run,
                    CurveBatch {
                        track: 7,
                        blocks,
                        ..CurveBatch::default()
                    },
                )
                .unwrap();
            }
        }
    }
    for c in curves {
        let blocks = c.finish();
        s.put_curves(
            run,
            CurveBatch {
                track: 7,
                blocks,
                ..CurveBatch::default()
            },
        )
        .unwrap();
    }
    s.index_done().unwrap();
    s.flush().unwrap();
    let bytes = w.usage().unwrap().instance_bytes;
    println!("courbes de 24 h : {} Kio", bytes >> 10);
    assert!(bytes <= 64 << 20, "{bytes}");
}

static RULE: EpisodeRule = EpisodeRule {
    def: MsgDef {
        id: "tim-margin-low",
        params: &[],
    },
    hint: "tim-margin-low-hint",
    severity: Severity::Warning,
    sub: "timing",
    clause: Clause::None,
    worst: Worst::Lowest,
};

fn episode(first_idx: u32) -> Episode {
    Episode {
        rule: &RULE,
        segment: 1,
        first_idx,
        last_idx: first_idx + 2,
        start: AxisTime(5),
        end: AxisTime(9),
        worst: -3,
        worst_idx: first_idx + 1,
        count: 3,
    }
}

/// Résultats d'une piste : courbe, tronçon, épisode avec son message, bilan d'une règle.
fn fill(s: &Arc<Store>, run: u32, track: u32) {
    write(s, run, track, 100, i64::from);
    let batch = CurveBatch {
        track,
        segments: vec![CurveSegmentRow {
            segment: 0,
            start: AxisTime(0),
            end: AxisTime(9),
            cause: "start".into(),
            first_idx: 0,
            cadence: Some((25, 1, "declared".into())),
        }],
        rules: vec![RuleResultRow {
            rule: RULE.def.id.into(),
            judged: true,
            episodes: 1,
        }],
        ..CurveBatch::default()
    };
    s.put_curves(run, batch).unwrap();
    let mut sink = s.message_sink_in(run);
    let m = Message::new(&RULE.def, Severity::Warning, Family::Video, "timing").frame(4);
    sink.push_episode(m, track, 0, episode(4));
    sink.flush().unwrap();
}

fn empty(s: &Store, run: u32, track: u32) -> bool {
    read(s, run, track, (0, PICTURE * 100), 10).is_empty()
        && s.curve_segments(run, track).unwrap().is_empty()
        && s.episodes(run, track).unwrap().is_empty()
        && s.rule_results(run, track).unwrap().0.is_empty()
}

/// Une analyse ne remplace que celle du même genre de la même piste.
#[test]
#[covers("BUF.CURVE.01")]
fn runs_are_held_per_track() {
    let (_w, s) = store();
    let begin = |kind, track| s.begin_track_run(kind, track, "c".into(), 9).unwrap();
    let old = begin(RunKind::Timing, 7);
    fill(&s, old, 7);
    let other_video = begin(RunKind::Timing, 8);
    fill(&s, other_video, 8);
    let other_kind = begin(RunKind::Buffers, 7);
    fill(&s, other_kind, 7);
    let mut before = RunReporter::for_track(Arc::clone(&s), RunKind::Timing, 7, old);
    assert!(before.check());

    let new = begin(RunKind::Timing, 7);
    assert!(!before.check());
    // Lot en retard de l'analyse remplacée : jeté.
    write(&s, old, 7, 100, i64::from);
    s.flush().unwrap();
    assert!(empty(&s, old, 7) && empty(&s, new, 7));
    for (run, track) in [(other_video, 8), (other_kind, 7)] {
        assert!(!empty(&s, run, track));
        let segments = s.curve_segments(run, track).unwrap();
        assert_eq!(segments[0].cadence, Some((25, 1, "declared".into())));
        let e = s.episodes(run, track).unwrap();
        let m = s
            .messages(&ma_store::MessageFilter::default(), PageFrom::Start, 10)
            .unwrap();
        assert_eq!(e.len(), 1);
        assert_eq!(
            (e[0].rule.as_str(), e[0].first_idx, e[0].worst),
            (RULE.def.id, 4, -3)
        );
        assert!(m.iter().any(|m| Some(m.seq) == e[0].message));
    }
    assert_eq!(s.current_track_run(RunKind::Timing, 7), Some(new));
    assert_eq!(s.current_run(RunKind::Timing), None);

    let mut now = RunReporter::for_track(Arc::clone(&s), RunKind::Timing, 7, new);
    now.complete(9).unwrap();
    let info = |kind, track| {
        s.track_run_info_on(ma_store::ReadLane::Query, kind, track)
            .unwrap()
            .unwrap()
    };
    assert_eq!(info(RunKind::Timing, 7).status, RunStatus::Complete);
    assert_eq!(info(RunKind::Timing, 8).status, RunStatus::Running);
}
