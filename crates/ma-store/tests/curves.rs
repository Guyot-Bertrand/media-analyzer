//! Courbes et analyses par piste.

#![allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]

use std::sync::Arc;

use ma_core::{
    AxisTime, Clause, Episode, EpisodeRule, Family, Message, MessageSink, MsgDef, Severity,
    TICKS_PER_SECOND, Worst,
};
use ma_store::{
    CurveAssumptions, CurveBatch, CurveBuilder, CurveCheckpoint, CurveId, CurveInfoRow, CurveLimit,
    CurveSegmentRow, CurveSlice, MAX_CHECKPOINT_BYTES, MAX_CURVE_POINTS, MessageFilter, PageAt,
    PageFrom, RuleResultRow, RunKind, RunReporter, RunStatus, Store, StoreOptions, TextRenderer,
    Workspace,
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
        b.push(AxisTime(i64::from(i) * PICTURE), value(i), Some(0), i);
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
    b.push(AxisTime(0), 1, Some(0), 0);
    b.push(AxisTime(10 * TICKS_PER_SECOND), 2, Some(0), 1);
    // Un recul ne déplace pas les points déjà posés.
    b.push(AxisTime(-TICKS_PER_SECOND), 3, Some(0), 2);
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

/// Tranches d'une partie de l'axe : une image non jugée marque la sienne, la marche d'une image y reste.
#[test]
#[covers("TIME.STATS.01")]
fn scan_gives_slices_with_their_step() {
    let (_w, s) = store();
    let run = s
        .begin_track_run(RunKind::Timing, 7, String::new(), 0)
        .unwrap();
    let mut b = CurveBuilder::new(CurveId::Margin);
    for (i, step) in (0..).zip([Some(0), Some(-7), Some(3), None, Some(4)]) {
        b.push(AxisTime(i64::from(i) * PICTURE * 5 / 4), 10, step, i);
    }
    let batch = CurveBatch {
        track: 7,
        blocks: b.finish(),
        ..CurveBatch::default()
    };
    s.put_curves(run, batch).unwrap();
    s.flush().unwrap();
    let scan = |from, to| {
        let mut out = Vec::new();
        let span = (AxisTime(from), AxisTime(to));
        s.curve_scan(run, 7, CurveId::Margin, span, &mut |c| {
            out.push((c.t, c.judged, c.step));
        })
        .unwrap();
        out
    };
    let slice = TICKS_PER_SECOND / 10;
    let all = [(0, true, -7), (slice, false, 3), (2 * slice, true, 4)];
    assert_eq!(scan(i64::MIN, i64::MAX), all);
    assert_eq!(scan(slice, slice + 1), all[1..2]);
    assert_eq!(scan(5, 5), []);
}

/// Analyse en cours : à toute échelle, les blocs finis se lisent jusqu'à la fin annoncée, avant que les niveaux
/// grossiers soient écrits.
#[test]
#[covers("BUF.CURVE.01")]
fn a_running_curve_reads_up_to_its_end() {
    let (_w, s) = store();
    let run = s
        .begin_track_run(RunKind::Timing, 7, String::new(), 0)
        .unwrap();
    let end = || s.curve_end(run, 7, CurveId::Margin).unwrap();
    assert_eq!(end(), None);
    let mut b = CurveBuilder::new(CurveId::Margin);
    for i in 0..25 * 60_u32 {
        b.push(AxisTime(i64::from(i) * PICTURE), i.into(), Some(1), i);
    }
    let batch = CurveBatch {
        track: 7,
        blocks: b.take(),
        ..CurveBatch::default()
    };
    s.put_curves(run, batch).unwrap();
    s.flush().unwrap();
    // Deux blocs de 25,6 s sur une minute.
    let to = end().unwrap();
    assert_eq!(to.0, 512 * TICKS_PER_SECOND / 10);
    let live = s
        .curve_live(run, 7, CurveId::Margin, (AxisTime(0), to), 4)
        .unwrap();
    assert_eq!(live.len(), 4);
    assert!(live.iter().all(|p| !p.is_empty()));
    assert_eq!(live[3].max, 512 * 25 / 10 - 1);
    assert_eq!(read(&s, run, 7, (0, to.0), 4), []);
}

/// Courbes déjà écrites d'une analyse, et leur bilan : taille, hypothèses et défauts relus tels quels.
#[test]
#[covers("BUF.EST.01")]
fn curves_are_listed_with_their_buffer() {
    let (_w, s) = store();
    let run = s
        .begin_track_run(RunKind::Buffers, 7, String::new(), 0)
        .unwrap();
    assert_eq!(s.curve_ids(run, 7).unwrap(), []);
    let cpb = CurveId::Cpb {
        vcl: true,
        index: 3,
    };
    let mut blocks = Vec::new();
    for id in [cpb, CurveId::Eb] {
        let mut b = CurveBuilder::new(id);
        b.push(AxisTime(0), 1, Some(0), 0);
        b.push(AxisTime(TICKS_PER_SECOND * 60), 1, Some(0), 1);
        blocks.extend(b.finish());
    }
    let info = |curve, limit, faults| CurveInfoRow {
        curve,
        stats: Err("encrypted".into()),
        limit,
        faults,
    };
    let limit = CurveLimit {
        least: 10,
        most: 20,
        assumed: Some(CurveAssumptions {
            rate: 30_000_000,
            size: 37_500_000,
            declared: false,
            start_delay: TICKS_PER_SECOND,
            varies: true,
        }),
    };
    let infos = vec![info(CurveId::Eb, None, 0), info(cpb, Some(limit), 5)];
    let batch = CurveBatch {
        track: 7,
        blocks,
        infos: infos.clone(),
        ..CurveBatch::default()
    };
    s.put_curves(run, batch).unwrap();
    s.flush().unwrap();
    assert_eq!(s.curve_ids(run, 7).unwrap(), [CurveId::Eb, cpb]);
    assert_eq!(s.curve_ids(run, 8).unwrap(), []);
    assert_eq!(s.curve_infos(run, 7).unwrap(), infos);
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
    let mut lasts = [0; 3];
    for i in 0..24 * 3600 * 25_u32 {
        for (c, last) in curves.iter_mut().zip(&mut lasts) {
            noise ^= noise << 13;
            noise ^= noise >> 7;
            noise ^= noise << 17;
            let v = (noise % (2 * TICKS_PER_SECOND.unsigned_abs())) as i64 - TICKS_PER_SECOND;
            c.push(AxisTime(i64::from(i) * PICTURE), v, Some(v - *last), i);
            *last = v;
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

/// Le point de reprise rendu est le dernier à l'instant demandé ou avant ; un état trop gros n'est pas
/// écrit, et une nouvelle analyse efface ceux d'avant.
#[test]
#[covers("BUF.CURVE.01")]
fn last_checkpoint_before_an_instant() {
    let (_w, s) = store();
    let begin = || {
        s.begin_track_run(RunKind::Buffers, 7, String::new(), 0)
            .unwrap()
    };
    let run = begin();
    let point = |n: u32, len| CurveCheckpoint {
        t: AxisTime(i64::from(n) * 10 * TICKS_PER_SECOND),
        decode_idx: n * 250,
        packet: u64::from(n) * 1_000,
        state: vec![n as u8; len],
    };
    let checkpoints = vec![point(1, 9), point(2, MAX_CHECKPOINT_BYTES), {
        point(3, MAX_CHECKPOINT_BYTES + 1)
    }];
    let batch = CurveBatch {
        track: 7,
        checkpoints,
        ..CurveBatch::default()
    };
    s.put_curves(run, batch).unwrap();
    s.flush().unwrap();
    let at = |s: &Store, run, t| s.curve_checkpoint(run, 7, AxisTime(t)).unwrap();
    let second = TICKS_PER_SECOND;
    assert_eq!(at(&s, run, 10 * second - 1), None);
    assert_eq!(at(&s, run, 10 * second), Some(point(1, 9)));
    let two = Some(point(2, MAX_CHECKPOINT_BYTES));
    assert_eq!(at(&s, run, 60 * second), two);
    let next = begin();
    s.flush().unwrap();
    assert_eq!(at(&s, run, 60 * second), None);
    assert_eq!(at(&s, next, 60 * second), None);
}

/// Résultats caducs : courbes, points de reprise, bilans et messages de cette analyse disparaissent, elle reste
/// l'analyse courante, et finit. Ceux d'une autre piste restent.
#[test]
#[covers("BUF.PASS.01")]
fn voided_run_has_no_results() {
    let (_w, s) = store();
    let fill = |track| {
        let run = s
            .begin_track_run(RunKind::Buffers, track, String::new(), 0)
            .unwrap();
        write(&s, run, track, 100, i64::from);
        let batch = CurveBatch {
            track,
            checkpoints: vec![CurveCheckpoint {
                t: AxisTime(0),
                decode_idx: 0,
                packet: 0,
                state: vec![1],
            }],
            rules: vec![RuleResultRow {
                rule: "buf-late".into(),
                judged: true,
                episodes: 1,
            }],
            ..CurveBatch::default()
        };
        s.put_curves(run, batch).unwrap();
        let mut sink = s.message_sink_in(run);
        sink.push_episode(
            Message::new(&RULE.def, Severity::Warning, Family::Video, "timing"),
            track,
            0,
            episode(0),
        );
        sink.flush().unwrap();
        run
    };
    let (kept, gone) = (fill(1), fill(2));
    s.void_run(gone).unwrap();
    s.flush().unwrap();
    let end = AxisTime(PICTURE * 100);
    let results = |run, track| {
        let points = s
            .curve(run, track, CurveId::Margin, AxisTime(0), end, 10)
            .unwrap();
        (
            points.is_empty(),
            s.curve_checkpoint(run, track, end).unwrap().is_none(),
            s.rule_results(run, track).unwrap().0.is_empty(),
            s.episodes(run, track).unwrap().is_empty(),
        )
    };
    assert_eq!(results(gone, 2), (true, true, true, true));
    assert_eq!(results(kept, 1), (false, false, false, false));
    let left = s
        .messages(&MessageFilter::default(), PageFrom::Start, 10)
        .unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(s.current_track_run(RunKind::Buffers, 2), Some(gone));
}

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

static NO_PTS: MsgDef = MsgDef {
    id: "ts-au-no-pts",
    params: &[],
};

/// Identifiant, PID, enregistrés, occurrences, premier message.
type Group = (String, Option<u16>, u64, u64, Option<u64>);

/// Texte de recherche : l'identifiant.
struct Ids;

impl TextRenderer for Ids {
    fn render(&self, m: &ma_store::StoredMessage) -> String {
        m.id.replace('-', " ")
    }
}

/// Une analyse retire du rapport les messages d'indexation qu'elle répète, partout ; ils reviennent quand
/// elle est remplacée.
#[test]
fn masked_messages_leave_the_report_and_come_back() {
    const MUTE: u32 = 10_000;
    let w = Arc::new(Workspace::temporary().unwrap());
    let options = StoreOptions {
        mute_after: Some(MUTE),
        renderer: Some(Arc::new(Ids)),
        ..StoreOptions::default()
    };
    let s = w.create_store(options).unwrap();
    let mut sink = s.message_sink_in(0);
    // 12 000 images sans PTS, dont 2 000 en sourdine ; un autre PID, un autre message.
    for i in 0..12_000 {
        let m = Message::new(&NO_PTS, Severity::Warning, Family::Video, "index");
        sink.push(m.pid(256).frame(i));
    }
    let other = Message::new(&NO_PTS, Severity::Warning, Family::Video, "index");
    sink.push(other.pid(257).frame(0));
    let other = Message::new(&RULE.def, Severity::Warning, Family::Video, "index");
    sink.push(other.pid(256).frame(0));
    sink.flush().unwrap();

    let all = MessageFilter::default();
    let text = MessageFilter {
        text: Some("pts".into()),
        ..all.clone()
    };
    let seen = || {
        s.flush().unwrap();
        let count = |f: &MessageFilter| {
            let (page, counts) = s.page_with_counts(f, PageAt::Row(5_000), 1).unwrap();
            (page.first().map(|m| m.seq), counts.warnings, counts.muted)
        };
        let groups = s.message_groups(&all).unwrap();
        let groups: Vec<_> = groups
            .iter()
            .map(|g| (g.id.clone(), g.pid, g.stored, g.total, g.first_seq))
            .collect();
        (count(&all), count(&text), groups)
    };
    let before = seen();
    assert_eq!(before.0, (Some(5_000), 10_002, 2_000));

    let run = s
        .begin_track_run(RunKind::Timing, 256, String::new(), 0)
        .unwrap();
    s.mask_messages(
        run,
        NO_PTS.id,
        256,
        vec![(0, 99), (200, 200), (11_990, 11_999)],
    )
    .unwrap();
    let after = seen();
    assert_eq!(after.0, (Some(5_101), 9_901, 1_990));
    assert_eq!((after.1.0, after.1.1), (Some(5_101), 9_900));
    let of = |g: &[Group]| {
        g.iter()
            .find(|g| g.0 == NO_PTS.id && g.1 == Some(256))
            .cloned()
    };
    assert_eq!(
        of(&after.2),
        Some((NO_PTS.id.into(), Some(256), 9_899, 11_889, Some(100)))
    );
    // Un nouveau rendu les garde en réserve.
    s.rebuild_search(Arc::new(Ids)).unwrap();

    let next = s
        .begin_track_run(RunKind::Timing, 256, String::new(), 0)
        .unwrap();
    assert_eq!(seen(), before);
    // Une analyse remplacée ne masque plus rien ; tout masquer retire aussi le groupe.
    s.mask_messages(run, NO_PTS.id, 256, vec![(0, 99)]).unwrap();
    assert_eq!(seen(), before);
    s.mask_messages(next, NO_PTS.id, 256, vec![(0, 11_999)])
        .unwrap();
    let after = seen();
    assert_eq!(after.0, (None, 2, 0));
    assert_eq!(of(&after.2), None);
}
