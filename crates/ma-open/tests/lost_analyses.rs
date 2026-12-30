//! Images au début perdu et analyses : exclues de chacune, avec leur raison ; rien n'en est accusé, rien
//! n'en est blanchi. Chaque flux amputé est comparé au même flux intact.

// Positions, tailles et compteurs de tests : bornés par construction.
#![allow(clippy::cast_possible_truncation)]

use std::collections::BTreeSet;
use std::time::Duration;

use ma_core::{AlignStatus, Integrity, LostWhy, Severity, StampFlags, StampSource};
use ma_open::{
    CheckOptions, Enabled, FactsQuality, Families, FrameInfo, Gap, MediaFile, TimingOptions,
};
use ma_store::{MessageFilter, PageFrom, RuleUnjudgedRow, RunStatus};
use ma_testkit::corpus_file;
use ma_testkit::cut::{
    SourcePicture, cut_before, drop_packets, first_pmt_after, picture_map, split_heads,
};
use ma_testkit::tstd_mux::{TestAu, VIDEO_PID};
use ma_trace::covers;

#[path = "common/made.rs"]
mod made;
use made::*;

/// Une vidéo `clean` par codec et par structure de GOP, dont chaque image a son PES.
const VIDEOS: [&str; 7] = [
    "h264_720p_nob",
    "h264_720p_recovery",
    "h264_720p_closed",
    "hevc_720p_main10",
    "hevc_720p_open_gop",
    "mpeg2_576i_closed",
    "ts_no_aud",
];
const LOST: &str = "start-lost";
const EDGE: &str = "capture-start";
const UNREAD: &str = "before-pmt";

/// Flux dont une image a son début perdu.
struct Case {
    what: String,
    ts: Vec<u8>,
    /// Rang de décodage de cette image, et pourquoi.
    at: u32,
    why: LostWhy,
}

impl Case {
    fn is_edge(&self) -> bool {
        self.why == LostWhy::CaptureStart
    }
}

fn load(name: &str) -> (Vec<u8>, Vec<SourcePicture>) {
    let ts = split_heads(&std::fs::read(corpus_file(name)).unwrap(), VIDEO_PID);
    let map = picture_map(&ts, VIDEO_PID);
    (ts, map)
}

/// Une image au milieu : début de tranche perdu, ou plus rien d'elle.
fn middle(name: &str, ts: &[u8], map: &[SourcePicture]) -> Vec<Case> {
    let half = map.len() / 2;
    let mut out = Vec::new();
    for kind in ['I', 'P'] {
        // Le compteur, modulo 16, montre la perte entière.
        let shown = |p: &SourcePicture| (1..15).contains(&(p.packets.len() % 16));
        let of = |p: &SourcePicture| p.kind == kind && p.packets.len() > 3 && shown(p);
        let Some(k) = (half..map.len() - 1).find(|&i| of(&map[i])) else {
            continue;
        };
        let p = &map[k].packets;
        let slice = p.iter().position(|&n| n == map[k].first_slice).unwrap();
        for (gone, why) in [
            (&p[1..=slice.max(1)], LostWhy::SliceStart),
            (&p[..], LostWhy::Nothing),
        ] {
            out.push(Case {
                what: format!("{name}, image {k} ({kind}), {why:?}"),
                ts: drop_packets(ts, gone),
                at: k as u32,
                why,
            });
        }
    }
    assert!(!out.is_empty(), "{name}");
    out
}

/// Le même flux, pris au milieu d'une image.
fn started(name: &str, ts: &[u8], map: &[SourcePicture]) -> Case {
    let k = (map.len() / 8..map.len())
        .find(|&i| map[i].packets.len() > 3)
        .unwrap();
    Case {
        what: format!("{name}, pris dans l'image {k}"),
        ts: cut_before(ts, map[k].packets[2]),
        at: 0,
        why: LostWhy::CaptureStart,
    }
}

fn cases(name: &str) -> Vec<Case> {
    let (ts, map) = load(name);
    let mut out = middle(name, &ts, &map);
    out.push(started(name, &ts, &map));
    out
}

/// Ce que disent les trois analyses.
struct Said {
    /// Messages `vid-*`, `tim-*` et `buf-*` d'une gravité au moins « avertissement ».
    faults: BTreeSet<String>,
    timing: Vec<RuleUnjudgedRow>,
    buffers: Vec<RuleUnjudgedRow>,
    gaps: Vec<Gap>,
}

fn status_wait(media: &dyn MediaFile) -> u32 {
    let sa = media.syntax_analysis().unwrap();
    let options = CheckOptions {
        conformance: Some(Enabled::default()),
        first: None,
    };
    let run = sa.check_with(options).unwrap();
    let end = sa.wait(Duration::from_secs(120));
    assert_eq!(end, Some(RunStatus::Complete), "{:?}", sa.failure());
    run
}

fn analysed(media: &dyn MediaFile) -> Said {
    let go = &|| false;
    let options = TimingOptions {
        threshold_ms: 40,
        families: Families::default(),
    };
    let timing = media.timing_analysis().unwrap();
    let timing = timing.run(VIDEO, None, options, go).unwrap();
    let buffers = media.buffers_analysis().unwrap();
    let buffers = buffers
        .run(VIDEO, Families::default(), go, &|_| {})
        .unwrap();
    let check = status_wait(media);
    let store = media.store();
    let all = store
        .messages(&MessageFilter::default(), PageFrom::Start, 100_000)
        .unwrap();
    let ours = |id: &str| ["vid-", "tim-", "buf-"].iter().any(|p| id.starts_with(p));
    Said {
        faults: all
            .into_iter()
            .filter(|m| m.severity != Severity::Info && ours(m.id.as_ref()))
            .map(|m| m.id.clone())
            .collect(),
        timing: store.rule_results(timing, VIDEO).unwrap().1,
        buffers: store.rule_results(buffers, VIDEO).unwrap().1,
        gaps: media.syntax_analysis().unwrap().gaps(check, VIDEO).unwrap(),
    }
}

/// Entrées au début perdu, en ordre de décodage.
fn lost(media: &dyn MediaFile) -> Vec<FrameInfo> {
    let source = media.source(VIDEO).unwrap();
    (0..source.len())
        .filter(|&i| source.entry(i).unwrap().start_lost)
        .map(|i| media.frame_info(VIDEO, i).unwrap().unwrap())
        .collect()
}

fn assert_case(media: &dyn MediaFile, case: &Case) {
    let lost = lost(media);
    let [one] = &lost[..] else {
        panic!("{} : {lost:#?}", case.what);
    };
    let Integrity::StartLost(l) = one.integrity else {
        panic!("{} : {one:#?}", case.what);
    };
    let source = media.source(VIDEO).unwrap();
    let entry = source.entry(case.at).unwrap();
    assert!(entry.start_lost, "{}", case.what);
    assert_eq!(l.why, case.why, "{}", case.what);
}

fn of<'a>(rows: &'a [RuleUnjudgedRow], why: &str) -> Vec<&'a RuleUnjudgedRow> {
    rows.iter().filter(|u| u.why == why).collect()
}

/// Causes qui empêchent « conforme ».
fn barriers(rows: &[RuleUnjudgedRow]) -> BTreeSet<(&str, &str)> {
    let real = rows.iter().filter(|u| !u.edge);
    real.map(|u| (u.rule.as_str(), u.why.as_str())).collect()
}

/// Aucun message de plus que sur le fichier intact ; chaque analyse dit pourquoi l'image n'est pas jugée,
/// et combien ; une perte empêche « conforme », le début de la capture non.
#[covers("LOST.ANA.01")]
#[test]
fn a_lost_picture_is_neither_accused_nor_cleared() {
    for name in VIDEOS {
        let (ts, _) = load(name);
        let intact = open("intact.ts", &ts);
        let before = analysed(intact.media.as_ref());
        for case in cases(name) {
            let media = open("t.ts", &case.ts);
            let media = media.media.as_ref();
            assert_case(media, &case);
            let what = &case.what;
            let said = analysed(media);
            let more: Vec<_> = said.faults.difference(&before.faults).collect();
            assert!(more.is_empty(), "{what} : {more:?}");

            let (why, code) = if case.is_edge() {
                (EDGE, "capture_start")
            } else {
                (LOST, "start_lost")
            };
            for (analysis, rows) in [("timing", &said.timing), ("buffers", &said.buffers)] {
                let rows = of(rows, why);
                assert!(!rows.is_empty(), "{what}, {analysis}");
                assert!(rows.iter().all(|u| u.count > 0), "{what}, {analysis}");
                let edge = rows.iter().all(|u| u.edge == case.is_edge());
                assert!(edge, "{what}, {analysis} : {rows:#?}");
            }
            let margin = said
                .timing
                .iter()
                .find(|u| u.rule == "buf-late" && u.why == why);
            assert_eq!(margin.map(|u| u.count), Some(1), "{what}");
            assert!(
                said.gaps.iter().any(|g| g.why == code),
                "{what} : {:?}",
                said.gaps
            );
            if case.is_edge() {
                // Seul : rien d'autre que ce que disait déjà le fichier intact.
                let new = |a: &[RuleUnjudgedRow], b: &[RuleUnjudgedRow]| {
                    let (a, b) = (barriers(a), barriers(b));
                    a.difference(&b)
                        .map(|x| format!("{x:?}"))
                        .collect::<Vec<_>>()
                };
                let none: Vec<String> = Vec::new();
                assert_eq!(new(&said.timing, &before.timing), none, "{what}");
                assert_eq!(new(&said.buffers, &before.buffers), none, "{what}");
                // Le débit se mesure sur une durée que le flux coupé n'a plus toujours, et les paramètres des
                // images d'avant le premier point d'accès peuvent être restés avant la coupe.
                let kept = |g: &&Gap| ![code, "too_short", "before_access"].contains(&g.why);
                let gaps: Vec<_> = said.gaps.iter().filter(kept).collect();
                assert_eq!(gaps, before.gaps.iter().collect::<Vec<_>>(), "{what}");
            }
        }
    }
}

/// Début arrivé avant la PMT, ou perte devant le premier PES : ce n'est pas le début de la capture.
#[covers("LOST.ANA.01")]
#[test]
fn a_head_that_is_not_the_capture_start_prevents_green() {
    let (ts, map) = load("h264_720p_closed");
    // La première PMT arrive au milieu d'une image : la dernière d'avant y est déplacée.
    let at = map[map.len() / 4..]
        .iter()
        .find(|p| p.packets.len() > 6)
        .unwrap()
        .packets[2];
    let late = first_pmt_after(&ts, at);
    let media = open("late.ts", &late);
    let media = media.media.as_ref();
    let found = lost(media);
    let whys: Vec<_> = found.iter().map(|f| f.integrity).collect();
    assert!(
        matches!(whys[..], [Integrity::StartLost(l)] if l.why == LostWhy::BeforePmt),
        "{whys:?}"
    );
    let said = analysed(media);
    assert_eq!(said.faults, BTreeSet::new());
    for rows in [&said.timing, &said.buffers] {
        // Son début est arrivé : il n'est pas dit perdu.
        assert!(of(rows, LOST).is_empty(), "{rows:#?}");
        let rows = of(rows, UNREAD);
        assert!(
            !rows.is_empty() && rows.iter().all(|u| !u.edge),
            "{rows:#?}"
        );
    }
    let has = |why: &str| said.gaps.iter().any(|g| g.why == why);
    assert!(has("before_pmt") && !has("start_lost"), "{:?}", said.gaps);
}

/// La même, quand la PMT arrive moins de 0,5 s après le début de la capture : bord normal, dit, et les images
/// d'avant le premier point d'accès ne sont pas accusées.
#[covers("LOST.ANA.01")]
#[test]
fn a_pmt_received_at_once_does_not_prevent_green() {
    for name in ["h264_720p_closed", "hevc_hdr10"] {
        let (ts, map) = load(name);
        let intact = open("intact.ts", &ts);
        let before = analysed(intact.media.as_ref());
        let at = map[4..].iter().find(|p| p.packets.len() > 6).unwrap();
        assert!(at.decode < 9, "{name}");
        let media = open("near.ts", &first_pmt_after(&ts, at.packets[2]));
        let media = media.media.as_ref();
        let whys: Vec<_> = lost(media).iter().map(|f| f.integrity).collect();
        assert!(
            matches!(whys[..], [Integrity::StartLost(l)] if l.why == LostWhy::NearPmt),
            "{name} : {whys:?}"
        );
        let said = analysed(media);
        assert_eq!(said.faults, before.faults, "{name}");
        for (rows, intact) in [
            (&said.timing, &before.timing),
            (&said.buffers, &before.buffers),
        ] {
            let near = of(rows, "near-pmt");
            assert!(
                !near.is_empty() && near.iter().all(|u| u.edge),
                "{name} : {rows:#?}"
            );
            let more: Vec<_> = barriers(rows)
                .difference(&barriers(intact))
                .copied()
                .collect();
            assert!(more.is_empty(), "{name} : {more:?}");
        }
        let edges = ["near_pmt", "before_access"];
        assert!(
            edges.iter().all(|e| said.gaps.iter().any(|g| g.why == *e)),
            "{:?}",
            said.gaps
        );
        let kept = |g: &&Gap| !edges.contains(&g.why) && g.why != "too_short";
        let gaps: Vec<_> = said.gaps.iter().filter(kept).collect();
        assert_eq!(gaps, before.gaps.iter().collect::<Vec<_>>(), "{name}");
    }
}

/// Rien ne manque après l'image coupée par le début de la capture : les suivantes se jugent toutes.
#[covers("LOST.ANA.01")]
#[test]
fn a_step_just_after_the_capture_start_is_said() {
    const GOP: u64 = 100;
    const STEP: u32 = 6;
    let head = GOP as usize - 1;
    let fixed = Some((25, 1));
    let mut aus = plain(4 * GOP, fixed, |i| {
        90_000 + (i + i64::from(i >= GOP.cast_signed() - 1 + i64::from(STEP))) * 3_600
    });
    // Bourrage : l'image occupe plusieurs paquets.
    aus[head].bytes.extend([0, 0, 0, 1, 12]);
    aus[head].bytes.extend([0xFF; 1_000]);
    aus[head].bytes.push(0x80);
    let ts = mux(aus).build().0;
    let map = picture_map(&ts, VIDEO_PID);
    let media = open("t.ts", &cut_before(&ts, map[head].packets[2]));
    let media = media.media.as_ref();
    let found = lost(media);
    assert!(
        matches!(found[..], [ref f] if matches!(f.integrity, Integrity::StartLost(l) if l.why == LostWhy::CaptureStart)),
        "{found:#?}"
    );
    let options = TimingOptions {
        threshold_ms: 40,
        families: Families::default(),
    };
    let timing = media.timing_analysis().unwrap();
    let run = timing.run(VIDEO, None, options, &|| false).unwrap();
    let store = media.store();
    let steps: Vec<_> = (store.episodes(run, VIDEO).unwrap().into_iter())
        .filter(|e| e.rule == "tim-cadence-step")
        .map(|e| e.first_idx)
        .collect();
    let rows = store.rule_results(run, VIDEO).unwrap().1;
    assert_eq!(steps, [STEP], "{rows:#?}");
    let left: Vec<_> = (rows.iter().filter(|u| u.rule == "tim-cadence-step"))
        .map(|u| (u.why.as_str(), u.count))
        .collect();
    assert_eq!(left, [(EDGE, 1)]);
}

/// Images B et aucun point d'accès : la vraie place de l'image coupée peut être après des images qui la suivent.
/// Sa case, mise en tête faute de PTS, n'accuse pas la cadence.
#[covers("LOST.ANA.01")]
#[test]
fn a_cut_reference_before_b_pictures_accuses_nobody() {
    // I0 P3 B1 B2 P6 B4 B5… : la capture commence dans P6, aucune I ensuite.
    let order = (0..100_u64).flat_map(|g| match g {
        0 => vec![0],
        g => vec![3 * g, 3 * g - 2, 3 * g - 1],
    });
    let mut aus: Vec<TestAu> = (0..)
        .zip(order)
        .map(|(decode, shown)| TestAu {
            bytes: picture(Some((25, 1)), decode, shown),
            pts: 90_000 + (shown.cast_signed() + 2) * 3_600,
            dts: Some(90_000 + decode.cast_signed() * 3_600),
            stamps: OWN.with(StampFlags::DTS),
        })
        .collect();
    let head = 4;
    // Des jeux de paramètres devant l'image suivante, qui n'est pas un point d'accès pour autant.
    let aud = 6;
    aus[head + 1].bytes.splice(aud..aud, sets(Some((25, 1))));
    aus[head].bytes.extend([0, 0, 0, 1, 12]);
    aus[head].bytes.extend([0xFF; 1_000]);
    aus[head].bytes.push(0x80);
    let ts = mux(aus).build().0;
    let map = picture_map(&ts, VIDEO_PID);
    let media = open("t.ts", &cut_before(&ts, map[head].packets[2]));
    let media = media.media.as_ref();
    let found = lost(media);
    assert!(
        matches!(found[..], [ref f] if matches!(f.integrity, Integrity::StartLost(l) if l.why == LostWhy::CaptureStart)),
        "{found:#?}"
    );
    let source = media.source(VIDEO).unwrap();
    assert!((0..source.len()).all(|i| !source.entry(i).unwrap().is_start()));
    let options = TimingOptions {
        threshold_ms: 40,
        families: Families::default(),
    };
    let timing = media.timing_analysis().unwrap();
    let run = timing.run(VIDEO, None, options, &|| false).unwrap();
    let episodes = media.store().episodes(run, VIDEO).unwrap();
    let said: Vec<_> = episodes.iter().map(|e| (&e.rule, e.first_idx)).collect();
    assert_eq!(said, []);
    // Loin d'elle, la cadence se juge.
    let rules = media.store().rule_results(run, VIDEO).unwrap().0;
    let step = rules.iter().find(|r| r.rule == "tim-cadence-step");
    assert!(step.is_some_and(|r| r.judged), "{rules:#?}");
}

/// Une image abîmée aux côtés d'une image au début perdu : ce qui manque peut venir de l'une ou de l'autre, et
/// la fiche ne l'attribue pas à la seule image au début perdu.
#[covers("LOST.ANA.01")]
#[test]
fn a_damaged_access_point_is_a_cause_too() {
    let (ts, map) = load("h264_720p_closed");
    let lost = &map[map.len() / 2].packets;
    let first = &map[0];
    let slice = (first.packets.iter()).position(|&n| n == first.first_slice);
    let damaged = first.packets[slice.unwrap() + 2];
    for (gone, want) in [(vec![], false), (vec![damaged], true)] {
        let gone = [gone, lost[..].to_vec()].concat();
        let media = open("t.ts", &drop_packets(&ts, &gone));
        let access = media.media.syntax(VIDEO).unwrap();
        let read = access.rated_facts(0, &|| false).unwrap().unwrap();
        assert!(read.start_lost.is_some() && read.quality != FactsQuality::Sure);
        assert_eq!(read.damaged, want);
    }
}

/// Les faits d'une séquence qui a perdu un début d'image ne sont plus sûrs, et en disent la raison ; le début de la capture n'y change rien.
#[covers("LOST.ANA.01")]
#[test]
fn sheet_not_sure() {
    for name in [
        "h264_720p_closed",
        "hevc_720p_open_gop",
        "mpeg2_576i_closed",
    ] {
        for case in cases(name) {
            let media = open("t.ts", &case.ts);
            let access = media.media.syntax(VIDEO).unwrap();
            let read = access.rated_facts(0, &|| false).unwrap().unwrap();
            let want = if case.is_edge() {
                (FactsQuality::Sure, None)
            } else {
                (FactsQuality::Partial, Some(case.why))
            };
            assert_eq!((read.quality, read.start_lost), want, "{}", case.what);
        }
    }
}

/// Comptée à part ; ses octets reçus comptent dans le débit.
#[covers("LOST.ANA.01")]
#[test]
fn sizes_ignore_it() {
    let (ts, map) = load("h264_720p_nob");
    let stats = |ts: &[u8]| {
        let media = open("t.ts", ts);
        media.media.syntax(VIDEO).unwrap().stats().unwrap()
    };
    let intact = stats(&ts);
    assert_eq!(intact.start_lost, None);
    for case in cases("h264_720p_nob") {
        let got = stats(&case.ts);
        assert_eq!(got.start_lost, Some(1), "{}", case.what);
        if case.is_edge() {
            // Sa clé interne n'est pas un instant : la durée part de l'image suivante.
            let kept = i64::from(got.frames - 1);
            assert_eq!(got.duration, Some(kept * 3_600), "{}", case.what);
        } else {
            assert_eq!((got.frames, got.duration), (intact.frames, intact.duration));
            let (a, b) = (got.mean_bps.unwrap(), intact.mean_bps.unwrap());
            assert!(a < b && a > b / 2, "{} : {a} {b}", case.what);
        }
    }
    assert!(map.len() > 16);
}

/// La durée d'une image saute une voisine au PTS inconnu, et compte celle au PTS estimé.
#[covers("LOST.ANA.01")]
#[test]
fn previous_duration_ignores_unknown_pts() {
    let (ts, map) = load("h264_720p_nob");
    let case = started("h264_720p_nob", &ts, &map);
    let media = open("t.ts", &case.ts);
    let media = media.media.as_ref();
    let head = media.frame_info(VIDEO, 0).unwrap().unwrap();
    assert_eq!(head.pts_source, StampSource::Unknown);
    let n = media.source(VIDEO).unwrap().len();
    for pres in 1..n {
        assert_eq!(media.alignment(VIDEO, pres).unwrap().duration, 3_600);
    }
    // Ne reste que la tête et une image : aucune voisine datée, donc la durée par défaut.
    let k = (map.len() / 8..map.len())
        .find(|&i| map[i].packets.len() > 3)
        .unwrap();
    let to = map[k + 2].packets[0] as usize * 188;
    let two = cut_before(&ts[..to], map[k].packets[2]);
    let media = open("two.ts", &two);
    let media = media.media.as_ref();
    assert_eq!(media.source(VIDEO).unwrap().len(), 2);
    assert_eq!(media.alignment(VIDEO, 1).unwrap().duration, 3_600);

    let nothing = middle("h264_720p_nob", &ts, &map).pop().unwrap();
    assert_eq!(nothing.why, LostWhy::Nothing);
    let media = open("t.ts", &nothing.ts);
    let media = media.media.as_ref();
    let info = media.frame_info(VIDEO, nothing.at).unwrap().unwrap();
    assert_eq!(info.pts_source, StampSource::Estimated);
    for pres in nothing.at - 1..=nothing.at + 1 {
        assert_eq!(media.alignment(VIDEO, pres).unwrap().duration, 3_600);
    }
}

/// PTS lu : ses unités. PTS estimé ou inconnu : aucune, et pourquoi. Les autres images gardent les leurs.
#[covers("LOST.ANA.01")]
#[test]
fn alignment_says_why() {
    let name = "ts_tracks";
    let (ts, _) = load(name);
    let units = |media: &dyn MediaFile, pres: u32| {
        let a = media.alignment(VIDEO, pres).unwrap();
        let n: usize = a.tracks.iter().map(|t| t.units.len()).sum();
        (a, n)
    };
    let intact = open("intact.ts", &ts);
    let mut seen = BTreeSet::new();
    for case in cases(name) {
        let media = open("t.ts", &case.ts);
        let media = media.media.as_ref();
        assert_case(media, &case);
        let pres = media
            .source(VIDEO)
            .unwrap()
            .entry(case.at)
            .unwrap()
            .pres_idx;
        let (al, n) = units(media, pres);
        let read = lost(media)[0].pts_source == StampSource::Read;
        seen.insert(read);
        if read {
            assert_eq!(al.start_lost, None, "{}", case.what);
            assert_eq!(n, units(intact.media.as_ref(), pres).1, "{}", case.what);
        } else {
            assert_eq!((al.start_lost, n), (Some(case.why), 0), "{}", case.what);
            assert_ne!(al.tracks, []);
            assert!(al.tracks.iter().all(|t| t.status == AlignStatus::Partial));
        }
        let (after, n) = units(media, pres + 1);
        assert!(after.start_lost.is_none() && n > 0, "{}", case.what);
    }
    assert_eq!(seen.len(), 2);
}

/// Images entières au PTS estimé (PES groupés) : unités gardées, et rien n'accuse ni n'excuse une perte.
#[covers("LOST.ANA.01")]
#[test]
fn estimated_pts_accuses_nobody() {
    let media = open(
        "t.ts",
        &std::fs::read(corpus_file("h264_720p_pes_grouped")).unwrap(),
    );
    let media = media.media.as_ref();
    let n = media.source(VIDEO).unwrap().len();
    let mut estimated = 0;
    for i in 0..n {
        let info = media.frame_info(VIDEO, i).unwrap().unwrap();
        let pres = media.source(VIDEO).unwrap().entry(i).unwrap().pres_idx;
        estimated += u32::from(info.pts_source == StampSource::Estimated);
        assert_eq!(media.alignment(VIDEO, pres).unwrap().start_lost, None);
    }
    assert!(estimated > 0);
    let said = analysed(media);
    assert_eq!(said.faults, BTreeSet::new());
    for rows in [&said.timing, &said.buffers] {
        assert!(of(rows, LOST).is_empty() && of(rows, EDGE).is_empty());
    }
    let codes = ["start_lost", "capture_start"];
    assert!(said.gaps.iter().all(|g| !codes.contains(&g.why)));
}

/// L'image au début perdu, demandée seule : la raison, et ni marge ni instant qui ne soit lu.
#[covers("LOST.ANA.01")]
#[test]
fn one_lost_picture_says_why() {
    for case in cases("h264_720p_closed") {
        let media = open("t.ts", &case.ts);
        let timing = media.media.timing_analysis().unwrap();
        let p = timing.picture_times(VIDEO, case.at, &|| false);
        let p = p.unwrap().unwrap();
        let why = if case.is_edge() { EDGE } else { LOST };
        assert_eq!(p.why.map(ma_timing::UnjudgedWhy::code), Some(why));
        assert_eq!(p.margin, None, "{}", case.what);
        let read = lost(media.media.as_ref())[0].pts_source == StampSource::Read;
        assert_eq!(p.pts.is_some(), read, "{}", case.what);
        assert!(read || p.arrival_last.is_none(), "{} : {p:?}", case.what);
    }
}
