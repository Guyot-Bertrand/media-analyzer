//! Règles d'horodatage : un cas fautif et un cas sain par règle, épisodes, images non jugées, textes.

use std::collections::BTreeMap;
use std::path::Path;

use ma_core::{Codec, Family, Param, Severity, StampFlags};
use ma_timing::messages::{self, RULES, message};
use ma_timing::{
    AuTimes, AxisTime, Episode, EpisodeRule, EpisodeTracker, Episodes, Families, MAX_EPISODES,
    Rational, Reading, TICKS, TimingRules, Unjudged, UnjudgedWhy,
};
use ma_trace::covers;

use Reading::{NotApplicable, Value};

const MS: i64 = TICKS / 1000;
const PAL: Rational = Rational { num: 25, den: 1 };
/// Durée d'une image à 25 images/s, en ticks de 27 MHz puis de 90 kHz.
const PICTURE: i64 = 40 * MS;
const PICTURE90: i64 = 3_600;
const THRESHOLD: u32 = 40;
const PTS_ONLY: StampFlags = StampFlags::OWN_PES.with(StampFlags::PTS);
const BOTH: StampFlags = PTS_ONLY.with(StampFlags::DTS);

/// Image saine de rang `i`, à 25 images/s.
fn au(i: u32) -> AuTimes {
    let dts = i64::from(i) * PICTURE90;
    AuTimes {
        decode_idx: i,
        axis: AxisTime(i64::from(i) * PICTURE),
        pts: Some(dts + 2 * PICTURE90),
        dts: Some(dts),
        stamps: Some(BOTH),
        margin: Value(620 * MS),
        cadence_gap: Value(0),
        cadence_step: if i == 0 { NotApplicable } else { Value(0) },
        av_gap: Value(0),
        ..AuTimes::default()
    }
}

/// `n` images saines, modifiées par `edit`.
fn stream(n: u32, mut edit: impl FnMut(&mut AuTimes)) -> Vec<AuTimes> {
    (0..n)
        .map(|i| {
            let mut a = au(i);
            edit(&mut a);
            a
        })
        .collect()
}

fn judge_at(threshold: u32, aus: &[AuTimes]) -> (Episodes, Vec<Unjudged>) {
    let mut rules = TimingRules::new(threshold, Some(PAL)).tolerance(0);
    let mut out = EpisodeTracker::default();
    for a in aus {
        rules.push(a, &mut out);
    }
    (out.finish(), rules.unjudged().to_vec())
}

fn judge(aus: &[AuTimes]) -> Vec<Episode> {
    judge_at(THRESHOLD, aus).0.list
}

fn unjudged(aus: &[AuTimes]) -> Vec<(&'static str, UnjudgedWhy, bool)> {
    let (_, list) = judge_at(THRESHOLD, aus);
    let mut list: Vec<_> = list
        .iter()
        .map(|u| (u.rule.def.id, u.why, u.partial))
        .collect();
    list.sort_unstable_by_key(|u| u.0);
    list
}

fn ids(list: &[Episode]) -> Vec<&'static str> {
    list.iter().map(|e| e.rule.def.id).collect()
}

/// Un seul épisode, de la règle `rule`.
fn only(aus: &[AuTimes], rule: &EpisodeRule) -> Episode {
    let list = judge(aus);
    assert_eq!(ids(&list), [rule.def.id]);
    list[0]
}

#[test]
#[covers("TIME.STAMP.01", "TIME.MARGIN.02", "TSTD.EB.01")]
fn healthy_stream_is_silent_and_fully_judged() {
    // PTS et DTS, puis PTS seul (DTS égal).
    let both = stream(100, |_| ());
    let single = stream(100, |a| {
        a.pts = a.dts.take();
        a.stamps = Some(PTS_ONLY);
    });
    for aus in [both, single] {
        let (episodes, unjudged) = judge_at(THRESHOLD, &aus);
        assert_eq!((episodes, unjudged), (Episodes::default(), vec![]));
    }
}

#[test]
#[covers("TIME.STAMP.01")]
fn pts_before_dts() {
    let case = |gap: i64| {
        stream(50, |a| {
            if a.decode_idx == 20 {
                a.pts = a.dts.map(|d| d + gap);
            }
        })
    };
    let e = only(&case(-1), &messages::PTS_BEFORE_DTS);
    assert_eq!((e.first_idx, e.count, e.worst), (20, 1, -300));
    assert_eq!(judge(&case(1)), []);
}

#[test]
#[covers("TIME.STAMP.01")]
fn dts_not_increasing() {
    let case = |step: i64| {
        stream(50, |a| {
            if a.decode_idx == 20 {
                a.dts = Some(19 * PICTURE90 + step);
            }
        })
    };
    for step in [0, -1] {
        let e = only(&case(step), &messages::DTS_NOT_INCREASING);
        assert_eq!((e.first_idx, e.count, e.worst), (20, 1, step * 300));
    }
    assert_eq!(judge(&case(1)), []);
}

/// Sans DTS écrit, l'instant de décodage est le PTS : un flux réordonné est en faute.
#[test]
#[covers("TIME.STAMP.01")]
fn reordered_stream_without_dts_is_not_increasing() {
    let aus = stream(9, |a| {
        let shown = [2, 0, 1][a.decode_idx as usize % 3] + a.decode_idx / 3 * 3;
        a.pts = Some(i64::from(shown) * PICTURE90);
        a.dts = a.pts;
        a.stamps = Some(PTS_ONLY);
    });
    let e = only(&aus, &messages::DTS_NOT_INCREASING);
    assert_eq!((e.count, e.worst), (3, -2 * PICTURE));
}

/// Une image sans horodatage à elle ne sert pas de repère ; entre deux tronçons, rien n'est comparé.
#[test]
#[covers("TIME.STAMP.01")]
fn only_stamped_pictures_of_a_segment_are_compared() {
    let inside_pes = stream(20, |a| {
        if a.decode_idx % 4 != 0 {
            a.stamps = Some(StampFlags::NONE);
            (a.pts, a.dts) = (Some(0), Some(0));
        }
    });
    assert_eq!(judge(&inside_pes), []);
    let segments = stream(20, |a| {
        if a.decode_idx >= 10 {
            a.segment = 1;
            a.dts = a.dts.map(|d| d - 10 * PICTURE90);
            a.pts = a.pts.map(|p| p - 10 * PICTURE90);
        }
    });
    assert_eq!(judge(&segments), []);
}

#[test]
#[covers("TIME.STAMP.01")]
fn dts_wrap_silent() {
    const WRAP: i64 = 1 << 33;
    // Compteur de 33 bits : le DTS boucle à l'image 10, le PTS deux images plus tôt.
    let raw = stream(30, |a| {
        a.dts = a.dts.map(|d| (d + WRAP - 10 * PICTURE90) % WRAP);
        a.pts = a.pts.map(|p| (p + WRAP - 10 * PICTURE90) % WRAP);
    });
    let unrolled = stream(30, |a| {
        a.dts = a.dts.map(|d| d + WRAP - 10 * PICTURE90);
        a.pts = a.pts.map(|p| p + WRAP - 10 * PICTURE90);
    });
    for aus in [raw, unrolled] {
        assert_eq!(judge(&aus), []);
    }
}

#[test]
#[covers("TIME.STAMP.01")]
fn dts_without_pts() {
    let forbidden = StampFlags::OWN_PES.with(StampFlags::FORBIDDEN);
    // Sur la 1re image aussi : un seul message, pas un `tim-pts-missing` en plus.
    for idx in [0, 20] {
        let aus = stream(50, |a| {
            if a.decode_idx == idx {
                a.stamps = Some(forbidden);
                (a.pts, a.dts) = (None, None);
            }
        });
        let e = only(&aus, &messages::DTS_WITHOUT_PTS);
        assert_eq!((e.first_idx, e.count), (idx, 1));
    }
}

#[test]
#[covers("TIME.STAMP.01")]
fn redundant_dts_once_with_count() {
    let aus = stream(500, |a| a.pts = a.dts);
    let e = only(&aus, &messages::DTS_REDUNDANT);
    assert_eq!((e.first_idx, e.last_idx, e.count), (0, 499, 500));
    // La valeur de l'index vaut le PTS quand le DTS est absent : ce n'est pas un DTS écrit.
    let absent = stream(500, |a| {
        a.pts = a.dts;
        a.stamps = Some(PTS_ONLY);
    });
    assert_eq!(judge(&absent), []);
}

fn without_pts(a: &mut AuTimes, stamps: StampFlags) {
    a.stamps = Some(stamps);
    (a.pts, a.dts) = (None, None);
    a.margin = NotApplicable;
}

#[test]
#[covers("TIME.STAMP.01")]
fn pts_missing() {
    for (idx, value) in [(0, 0), (20, 1)] {
        let case = |jump: bool| {
            stream(50, |a| {
                if a.decode_idx == idx {
                    a.decode_discontinuity = jump;
                    without_pts(a, StampFlags::OWN_PES);
                }
            })
        };
        let e = only(&case(true), &messages::PTS_MISSING);
        assert_eq!((e.first_idx, e.count, e.worst), (idx, 1, value));
        // Ailleurs, un PTS peut manquer.
        assert_eq!(judge(&case(false)).len(), usize::from(idx == 0));
    }
    // Avec un PTS, la discontinuité est saine.
    let dated = stream(50, |a| a.decode_discontinuity = a.decode_idx == 20);
    assert_eq!(judge(&dated), []);
    // Deux images voisines : deux constats, chacun sur son image.
    let two = stream(50, |a| {
        if [20, 22].contains(&a.decode_idx) {
            a.decode_discontinuity = true;
            without_pts(a, StampFlags::OWN_PES);
        }
    });
    let at: Vec<_> = judge(&two).iter().map(|e| e.first_idx).collect();
    assert_eq!(at, [20, 22]);
}

#[test]
#[covers("TIME.STAMP.01")]
fn pts_missing_exemptions() {
    let case = |idx: u32, edit: fn(&mut AuTimes)| {
        stream(50, |a| {
            if a.decode_idx == idx {
                a.decode_discontinuity = idx > 0;
                without_pts(a, StampFlags::OWN_PES);
                edit(a);
            }
        })
    };
    for idx in [0, 20] {
        // L'exemption n'est qu'annoncée possible : rien n'est reproché, et la raison est dite.
        let aus = case(idx, |a| a.avc_24h = true);
        assert_eq!(judge(&aus), []);
        let why = UnjudgedWhy::Picture24h;
        assert!(unjudged(&aus).contains(&("tim-pts-missing", why, idx > 0)));
        assert!(!why.is_edge());
        // MP4 et ES : aucun PES.
        assert_eq!(judge(&case(idx, |a| a.stamps = None)), []);
    }
    // Le mode « trick » n'exempte que d'après une discontinuité ; le faible délai, jamais.
    assert_eq!(judge(&case(20, |a| a.trick_mode = true)), []);
    only(&case(0, |a| a.trick_mode = true), &messages::PTS_MISSING);
    for idx in [0, 20] {
        only(&case(idx, |a| a.low_delay = true), &messages::PTS_MISSING);
    }
}

/// Une image de 24 h annoncée possible, mais qui porte son PTS, est jugée comme les autres.
#[test]
#[covers("TIME.STAMP.01")]
fn dated_picture_needs_no_24h_exemption() {
    assert_eq!(unjudged(&stream(50, |a| a.avc_24h = true)), []);
}

/// Mode « trick » d'une image qui suit une autre dans son PES, après une perte : ce drapeau n'est pas
/// un horodatage à elle.
#[test]
#[covers("TIME.STAMP.01")]
fn trick_flag_is_not_a_stamp() {
    let aus = stream(50, |a| {
        if a.decode_idx == 0 {
            without_pts(a, StampFlags::TRICK);
        }
    });
    assert_eq!(judge(&aus), []);
    assert!(unjudged(&aus).contains(&("tim-pts-missing", UnjudgedWhy::Loss, false)));
}

/// Image sans horodatage à elle : dans son PES après une autre, ou séparée du début par une perte.
#[test]
#[covers("TIME.STAMP.01")]
fn pts_missing_after_a_loss_is_not_accused() {
    let case = |before: Option<UnjudgedWhy>| {
        stream(50, |a| match a.decode_idx {
            19 => a.unjudged = before,
            20 => {
                a.decode_discontinuity = true;
                without_pts(a, StampFlags::NONE);
            }
            _ => (),
        })
    };
    only(&case(None), &messages::PTS_MISSING);
    for why in [UnjudgedWhy::Damaged, UnjudgedWhy::Loss] {
        let aus = case(Some(why));
        assert_eq!(judge(&aus), []);
        for rule in ["tim-pts-missing", "tim-dts-redundant"] {
            assert!(unjudged(&aus).contains(&(rule, UnjudgedWhy::Loss, true)));
        }
    }
    // Première image connue : rien ne dit ce qui la précède dans son PES.
    let first = stream(50, |a| {
        if a.decode_idx == 0 {
            without_pts(a, StampFlags::NONE);
        }
    });
    assert_eq!(judge(&first), []);
    assert!(unjudged(&first).contains(&("tim-pts-missing", UnjudgedWhy::Loss, false)));
}

/// Début de PES perdu : aucune de ses images n'est accusée, jusqu'au PES suivant.
#[test]
#[covers("TIME.STAMP.01")]
fn loss_covers_the_whole_pes() {
    let aus = stream(50, |a| match a.decode_idx {
        19 => a.unjudged = Some(UnjudgedWhy::Damaged),
        20..=22 => without_pts(a, StampFlags::NONE),
        23 => {
            a.decode_discontinuity = true;
            without_pts(a, StampFlags::NONE);
        }
        _ => (),
    });
    assert_eq!(judge(&aus), []);
    assert!(unjudged(&aus).contains(&("tim-pts-missing", UnjudgedWhy::Loss, true)));
    // Au PES suivant, la règle juge de nouveau.
    let next = stream(50, |a| match a.decode_idx {
        19 => a.unjudged = Some(UnjudgedWhy::Damaged),
        20 => without_pts(a, StampFlags::NONE),
        22 => {
            a.decode_discontinuity = true;
            without_pts(a, StampFlags::NONE);
        }
        _ => (),
    });
    assert_eq!(only(&next, &messages::PTS_MISSING).first_idx, 22);
}

/// Capture prise en cours de diffusion : ses bords sont comptés, et distincts d'une perte.
#[test]
#[covers("TIME.BASE.02")]
fn unjudged_pictures_are_counted() {
    let aus = stream(50, |a| match a.decode_idx {
        0..=6 => a.unjudged = Some(UnjudgedWhy::BeforeAccess),
        7..=8 => a.margin = Reading::Unjudged(UnjudgedWhy::BeforePcr),
        20 => a.unjudged = Some(UnjudgedWhy::Loss),
        47..=49 => a.margin = Reading::Unjudged(UnjudgedWhy::AfterLastPcr),
        _ => (),
    });
    let (episodes, list) = judge_at(THRESHOLD, &aus);
    assert_eq!(episodes, Episodes::default());
    let late: Vec<_> = list
        .iter()
        .filter(|u| u.rule.def.id == "buf-late")
        .map(|u| (u.why, u.count, u.why.is_edge()))
        .collect();
    assert_eq!(
        late,
        [
            (UnjudgedWhy::BeforeAccess, 7, true),
            (UnjudgedWhy::BeforePcr, 2, true),
            (UnjudgedWhy::Loss, 1, false),
            (UnjudgedWhy::AfterLastPcr, 3, true),
        ]
    );
    for why in [
        UnjudgedWhy::Damaged,
        UnjudgedWhy::TooManySegments,
        UnjudgedWhy::NoStamp,
        UnjudgedWhy::UnknownDuration,
        UnjudgedWhy::PcrAbsent,
        UnjudgedWhy::ClockBreak,
        UnjudgedWhy::UnknownByte,
        UnjudgedWhy::SecondField,
        UnjudgedWhy::Picture24h,
    ] {
        assert!(!why.is_edge(), "{why:?}");
    }
}

/// Marge en ms de chaque image.
fn margins(ms: impl IntoIterator<Item = i64>) -> Vec<AuTimes> {
    (0..)
        .zip(ms)
        .map(|(i, m)| AuTimes {
            margin: Value(m * MS),
            ..au(i)
        })
        .collect()
}

#[test]
#[covers("TIME.MARGIN.02", "TSTD.EB.01")]
fn margin_620_to_minus_38() {
    let list = judge(&margins((-38..=620).rev()));
    assert_eq!(ids(&list), ["tim-margin-low", "buf-late"]);
    let (low, late) = (list[0], list[1]);
    // 39 à 0 ms, puis −1 à −38 ms.
    assert_eq!((low.first_idx, low.last_idx, low.worst), (581, 620, 0));
    assert_eq!(
        (late.first_idx, late.last_idx, late.worst),
        (621, 658, -38 * MS)
    );
    assert_eq!(low.rule.severity, Severity::Warning);
    assert_eq!(late.rule.severity, Severity::Error);
}

/// Une marge qui passe et repasse zéro : l'erreur couvre l'avertissement.
#[test]
#[covers("TIME.MARGIN.02")]
fn margin_around_zero_does_not_overlap() {
    let around = (0..200).map(|i| if i % 3 == 2 { -4 } else { 6 });
    let mut aus = margins([20, 15, 10].into_iter().chain(around).chain([9; 60]));
    let list = judge(&aus);
    assert_eq!(ids(&list), ["tim-margin-low", "buf-late", "tim-margin-low"]);
    assert!(list[0].end < list[1].start && list[1].end < list[2].start);
    // L'avertissement reprend plus d'une seconde après le dernier retard.
    assert_eq!(list[2].start.0 - list[1].end.0, 26 * PICTURE);
    // Au tronçon suivant, il reprend aussitôt.
    aus.truncate(203);
    let mut next = au(203);
    (next.segment, next.margin) = (1, Value(6 * MS));
    aus.push(next);
    assert_eq!(judge(&aus).last().unwrap().first_idx, 203);
}

#[test]
#[covers("TIME.MARGIN.02")]
fn margin_780_910_silent() {
    let swing = |i: i64| 780 + (i % 261 - 130).abs();
    assert_eq!(judge(&margins((0..1_000).map(swing))), []);
}

#[test]
#[covers("TIME.MARGIN.02")]
fn margin_low_is_below_the_threshold() {
    for (ticks, episodes) in [(40 * MS, 0), (40 * MS - 1, 1), (0, 1)] {
        let aus = stream(5, |a| a.margin = Value(ticks));
        assert_eq!(judge(&aus).len(), episodes, "{ticks}");
    }
}

#[test]
#[covers("TIME.MARGIN.02")]
fn threshold_zero_no_warning() {
    let aus = stream(100, |a| {
        a.margin = Value(0);
        a.cadence_gap = Value(500 * MS);
        a.av_gap = Value(-500 * MS);
    });
    let (episodes, unjudged) = judge_at(0, &aus);
    assert_eq!((episodes, unjudged), (Episodes::default(), vec![]));
    // Une image en retard reste une erreur.
    let late = stream(5, |a| a.margin = Value(-1));
    assert_eq!(ids(&judge_at(0, &late).0.list), ["buf-late"]);
}

/// Dans un flux, une marge que l'arrondi du DTS et l'erreur permise aux PCR expliquent n'est pas un retard :
/// l'avertissement dit une marge nulle.
#[test]
#[covers("TSTD.EB.01", "TIME.MARGIN.02")]
fn late_only_beyond_the_dating_error() {
    let case = |ticks: i64, threshold| {
        let mut rules = TimingRules::new(threshold, Some(PAL));
        let mut out = EpisodeTracker::default();
        for a in stream(5, |a| a.margin = Value(ticks)) {
            rules.push(&a, &mut out);
        }
        let list = out.finish().list;
        let seen: Vec<_> = list.iter().map(|e| (e.rule.def.id, e.worst)).collect();
        seen
    };
    for ticks in [0, -1, -299, -313] {
        assert_eq!(case(ticks, THRESHOLD), [("tim-margin-low", 0)], "{ticks}");
        assert_eq!(case(ticks, 0), [], "{ticks}");
    }
    for threshold in [0, THRESHOLD] {
        assert_eq!(case(-314, threshold), [("buf-late", -314)]);
    }
}

#[test]
#[covers("TSTD.EB.01")]
fn one_tick_late_is_an_error() {
    let case = |ticks: i64| {
        stream(50, |a| {
            if a.decode_idx == 20 {
                a.margin = Value(ticks);
            }
        })
    };
    let e = only(&case(-1), &messages::LATE);
    assert_eq!((e.first_idx, e.count, e.worst), (20, 1, -1));
    // À l'heure exacte, aucune erreur ; il ne reste que l'avertissement.
    only(&case(0), &messages::MARGIN_LOW);
}

#[test]
#[covers("TSTD.EB.01")]
fn low_delay_silences_late() {
    let allowed: [(fn(&mut AuTimes), _); 2] = [
        (|a| a.low_delay = true, UnjudgedWhy::LowDelay),
        (|a| a.trick_mode = true, UnjudgedWhy::TrickMode),
    ];
    for (allow, why) in allowed {
        for margin in [-5 * MS, 5 * MS] {
            let aus = stream(50, |a| {
                a.margin = Value(margin);
                allow(a);
                if a.decode_idx == 49 {
                    a.margin = Reading::Unjudged(UnjudgedWhy::AfterLastPcr);
                }
            });
            let (episodes, unjudged) = judge_at(THRESHOLD, &aus);
            assert_eq!(episodes, Episodes::default());
            // Sans objet, et dit : ni « pas jugée » ni « conforme ».
            let said: Vec<_> = unjudged
                .iter()
                .map(|u| (u.rule.def.id, u.why, u.partial, u.count))
                .collect();
            assert_eq!(
                said,
                [
                    ("buf-late", why, false, 50),
                    ("tim-margin-low", why, false, 50)
                ]
            );
            assert!(why.is_exempt() && !why.is_edge());
        }
    }
}

/// Une sous-famille coupée ne dit rien, et ne retire rien à l'autre.
#[test]
#[covers("UI.TIMING.08")]
fn cut_family_is_silent() {
    let aus = stream(50, |a| {
        a.margin = Value(-5 * MS);
        a.pts = a.dts;
    });
    let seen = |timing, buffer| {
        let families = Families { timing, buffer };
        let mut rules = TimingRules::new(THRESHOLD, Some(PAL)).only(families);
        let mut out = EpisodeTracker::default();
        for a in &aus {
            rules.push(a, &mut out);
        }
        let judged: Vec<_> = rules.judged().map(|r| r.sub).collect();
        assert_eq!(judged.contains(&"timing"), timing);
        assert_eq!(judged.contains(&"buffer"), buffer);
        ids(&out.finish().list)
    };
    assert_eq!(seen(true, true), ["tim-dts-redundant", "buf-late"]);
    assert_eq!(seen(false, true), ["buf-late"]);
    assert_eq!(seen(true, false), ["tim-dts-redundant", "tim-margin-low"]);
    assert_eq!(seen(false, false), Vec::<&str>::new());
}

/// Images dont une règle dit que le PTS manque.
#[test]
#[covers("TIME.STAMP.01")]
fn missing_pts_is_said_once() {
    let said = |families, edit: fn(&mut AuTimes)| {
        let mut rules = TimingRules::new(THRESHOLD, Some(PAL)).only(families);
        let mut out = EpisodeTracker::default();
        for a in stream(5_000, edit) {
            rules.push(&a, &mut out);
        }
        rules.pts_said().to_vec()
    };
    let all = Families::default();
    let first: fn(&mut AuTimes) = |a| {
        // Ailleurs qu'au début, aucune règle ne le dit.
        if [0, 30].contains(&a.decode_idx) {
            without_pts(a, StampFlags::OWN_PES);
        }
    };
    assert_eq!(said(all, first), [(0, 0)]);
    let cut = Families {
        timing: false,
        ..all
    };
    assert_eq!(said(cut, first), []);
    let forbidden: fn(&mut AuTimes) = |a| {
        if (10..20).contains(&a.decode_idx) || a.decode_idx == 25 {
            without_pts(a, StampFlags::OWN_PES.with(StampFlags::FORBIDDEN));
        }
    };
    assert_eq!(said(all, forbidden), [(10, 19), (25, 25)]);
    // Au-delà des épisodes gardés, rien ne le dit plus.
    let many: fn(&mut AuTimes) = |a| {
        if a.decode_idx.is_multiple_of(2) {
            a.decode_discontinuity = true;
            without_pts(a, StampFlags::OWN_PES);
        }
    };
    let last = 2 * (u32::try_from(MAX_EPISODES).unwrap() - 1);
    assert_eq!(said(all, many).last(), Some(&(last, last)));
}

#[test]
#[covers("TIME.CADENCE.01", "TIME.AV.01")]
fn drifts_beyond_the_threshold() {
    type Edit = fn(&mut AuTimes, i64);
    let cadence: Edit = |a, v| a.cadence_gap = Value(v);
    let av: Edit = |a, v| a.av_gap = Value(v);
    for (rule, set) in [
        (&messages::CADENCE_DRIFT, cadence),
        (&messages::AV_DRIFT, av),
    ] {
        for sign in [1, -1] {
            let to =
                |peak: i64| stream(50, |a| set(a, sign * (peak - i64::from(49 - a.decode_idx))));
            let e = only(&to(40 * MS + 1), rule);
            assert_eq!((e.first_idx, e.worst), (49, sign * (40 * MS + 1)));
            assert_eq!(e.rule.severity, Severity::Info);
            assert_eq!(judge(&to(40 * MS)), []);
        }
    }
}

#[test]
#[covers("TIME.CADENCE.01")]
fn cadence_step_from_half_a_picture() {
    let case = |step: i64| {
        stream(50, |a| {
            if a.decode_idx == 20 {
                a.cadence_step = Value(step);
            }
        })
    };
    // Image répétée (une image de retard), image perdue, une trame.
    for step in [PICTURE, -PICTURE, PICTURE / 2] {
        let e = only(&case(step), &messages::CADENCE_STEP);
        assert_eq!((e.first_idx, e.worst), (20, step));
    }
    assert_eq!(judge(&case(PICTURE / 2 - 1)), []);
    // Le seuil réglable ne coupe pas cette règle.
    assert_eq!(judge_at(0, &case(PICTURE)).0.list.len(), 1);
}

/// Toutes les fautes d'une image, sauf celles que le non-jugement doit taire.
fn all_wrong(a: &mut AuTimes) {
    a.dts = Some(0);
    a.pts = Some(-1);
    a.margin = Value(-MS);
    a.cadence_gap = Value(-50 * MS);
    a.cadence_step = Value(PICTURE);
    a.av_gap = Value(50 * MS);
}

#[test]
#[covers("TIME.STAMP.01", "TSTD.EB.01")]
fn damaged_au_not_judged() {
    let case = |why| {
        stream(50, |a| {
            if a.decode_idx == 20 {
                all_wrong(a);
                a.unjudged = why;
            }
        })
    };
    assert!(judge(&case(None)).len() >= 6);
    assert_eq!(judge(&case(Some(UnjudgedWhy::Damaged))), []);
}

#[test]
#[covers("TIME.BASE.02")]
fn unjudged_reported_after_loss() {
    let aus = stream(50, |a| match a.decode_idx {
        20 => {
            all_wrong(a);
            a.unjudged = Some(UnjudgedWhy::Loss);
        }
        // Sa suite : jugée de nouveau.
        49 => a.margin = Reading::Unjudged(UnjudgedWhy::AfterLastPcr),
        _ => (),
    });
    assert_eq!(judge(&aus), []);
    let list = unjudged(&aus);
    let of = |why| -> Vec<_> { list.iter().filter(|u| u.1 == why).map(|u| u.0).collect() };
    assert_eq!(
        of(UnjudgedWhy::Loss),
        [
            "buf-late",
            "tim-av-drift",
            "tim-cadence-drift",
            "tim-cadence-step",
            "tim-dts-not-increasing",
            "tim-dts-redundant",
            "tim-dts-without-pts",
            "tim-margin-low",
            "tim-pts-before-dts",
        ]
    );
    assert_eq!(
        of(UnjudgedWhy::AfterLastPcr),
        ["buf-late", "tim-margin-low"]
    );
    assert!(list.iter().all(|u| u.2), "{list:?}");
}

/// Une règle qui n'a rien jugé n'est pas « partielle », même si la cause vient en premier.
#[test]
fn partial_means_other_pictures_were_judged() {
    let never = stream(5, |a| {
        a.margin = Reading::Unjudged(UnjudgedWhy::BeforePcr);
    });
    assert_eq!(
        unjudged(&never),
        [
            ("buf-late", UnjudgedWhy::BeforePcr, false),
            ("tim-margin-low", UnjudgedWhy::BeforePcr, false)
        ]
    );
    let then = stream(5, |a| {
        if a.decode_idx == 0 {
            a.margin = Reading::Unjudged(UnjudgedWhy::BeforePcr);
        }
    });
    assert!(unjudged(&then).iter().all(|u| u.2));
}

/// Un horodatage déduit ne sert pas de preuve : la marge est montrée, pas jugée.
#[test]
#[covers("TIME.MARGIN.01")]
fn margin_of_a_derived_stamp_is_not_judged() {
    let aus = stream(20, |a| {
        if a.decode_idx % 2 == 1 {
            a.stamps = Some(StampFlags::NONE);
            a.margin = Value(-MS);
        }
    });
    assert_eq!(judge(&aus), []);
    // Les écarts de ces images ne sont pas jugés non plus.
    let of_margin: Vec<_> = unjudged(&aus)
        .into_iter()
        .filter(|u| !u.0.contains("-cadence-") && !u.0.contains("-av-"))
        .collect();
    assert_eq!(
        of_margin,
        [
            ("buf-late", UnjudgedWhy::NoStamp, true),
            ("tim-margin-low", UnjudgedWhy::NoStamp, true)
        ]
    );
}

/// PTS estimé par l'index (image sans PTS à elle) : il peut se tromper de plusieurs images.
#[test]
#[covers("TIME.CADENCE.01", "TIME.AV.01", "TIME.MARGIN.01")]
fn gaps_of_an_estimated_pts_are_not_judged() {
    type Edit = fn(&mut AuTimes);
    let cases: [(&EpisodeRule, Edit); 3] = [
        (&messages::CADENCE_DRIFT, |a| a.cadence_gap = Value(80 * MS)),
        (&messages::CADENCE_STEP, |a| a.cadence_step = Value(80 * MS)),
        (&messages::AV_DRIFT, |a| a.av_gap = Value(-80 * MS)),
    ];
    for (rule, wrong) in cases {
        let case = |stamps| {
            stream(20, |a| {
                if a.decode_idx % 5 == 3 {
                    a.stamps = stamps;
                    wrong(a);
                }
            })
        };
        let inside_pes = case(Some(StampFlags::NONE));
        assert_eq!(judge(&inside_pes), []);
        assert!(unjudged(&inside_pes).contains(&(rule.def.id, UnjudgedWhy::NoStamp, true)));
        // Avec son PTS, ou hors d'un TS, l'image est jugée.
        only(&case(Some(BOTH)), rule);
        assert!(ids(&judge(&case(None))).contains(&rule.def.id));
    }
}

/// Points déduits des seuls PTS : ni dérive, ni marche, ni écart audio/vidéo.
#[test]
#[covers("TIME.CADENCE.01", "TIME.AV.01")]
fn deduced_gaps_are_not_judged() {
    let why = Reading::Unjudged(UnjudgedWhy::UnknownDuration);
    let aus = stream(20, |a| {
        if a.decode_idx > 5 {
            (a.cadence_gap, a.cadence_step, a.av_gap) = (why, why, why);
        }
    });
    assert_eq!(judge(&aus), []);
    let ids: Vec<_> = unjudged(&aus).iter().map(|u| u.0).collect();
    assert_eq!(
        ids,
        ["tim-av-drift", "tim-cadence-drift", "tim-cadence-step"]
    );
}

/// Rien à comparer n'est pas une comparaison impossible.
#[test]
#[covers("TIME.STAMP.01")]
fn single_picture_not_blocked() {
    let ts = au(0);
    let mp4 = AuTimes {
        stamps: None,
        margin: NotApplicable,
        cadence_gap: NotApplicable,
        av_gap: NotApplicable,
        ..ts
    };
    for a in [ts, mp4] {
        let (episodes, unjudged) = judge_at(THRESHOLD, &[a]);
        assert_eq!((episodes, unjudged), (Episodes::default(), vec![]));
    }
}

#[test]
#[covers("BUF.ROBUST.01")]
fn repeated_fault_gives_bounded_episodes() {
    let mut rules = TimingRules::new(THRESHOLD, Some(PAL)).tolerance(0);
    let mut out = EpisodeTracker::default();
    for i in 0..1_001_u32 {
        let mut a = au(i * 100);
        a.margin = Value(-1);
        rules.push(&a, &mut out);
    }
    let e = out.finish();
    assert_eq!(e.list.len(), MAX_EPISODES);
    assert_eq!(e.totals, vec![(&messages::LATE, 1_001)]);
}

#[test]
#[covers("BUF.ROBUST.01")]
fn hostile_values_do_not_panic() {
    let extremes = [i64::MIN, -1, 0, 1, i64::MAX];
    for rate in [None, Some(PAL), Some(Rational { num: 0, den: 0 })] {
        let mut rules = TimingRules::new(u32::MAX, rate);
        let mut out = EpisodeTracker::default();
        for (i, v) in (0..).zip(extremes.repeat(4)) {
            let w = extremes[(i as usize * 3 + 1) % 5];
            rules.push(
                &AuTimes {
                    decode_idx: i,
                    axis: AxisTime(w),
                    pts: Some(v),
                    dts: Some(w),
                    stamps: Some(BOTH),
                    margin: Value(v),
                    cadence_gap: Value(w),
                    cadence_step: Value(v),
                    av_gap: Value(w),
                    ..AuTimes::default()
                },
                &mut out,
            );
        }
        for e in out.finish().list {
            let _ = message(&e, u32::MAX, Codec::H264);
        }
    }
}

/// Paramètres du message d'un épisode.
fn params(e: &Episode) -> BTreeMap<&'static str, Param> {
    message(e, THRESHOLD, Codec::Hevc)
        .params
        .into_iter()
        .collect()
}

#[test]
#[covers("TIME.STAMP.01", "TIME.MARGIN.02")]
fn message_carries_picture_and_values() {
    let aus = stream(50, |a| {
        if (20..=22).contains(&a.decode_idx) {
            a.margin = Value(-i64::from(a.decode_idx - 19) * 27 - 1);
        }
    });
    let e = only(&aus, &messages::LATE);
    let m = message(&e, THRESHOLD, Codec::Hevc);
    assert_eq!((m.id, m.severity), ("buf-late", Severity::Error));
    assert_eq!((m.family, m.sub_family), (Family::Video, "buffer"));
    assert_eq!(m.decode_idx, Some(20));
    let p = params(&e);
    // 82 ticks : 3,04 µs, arrondi en s'éloignant de zéro. Un retard ne s'affiche jamais « 0 ».
    assert_eq!(
        (&p["worst"], &p["frac"]),
        (&Param::UInt(0), &Param::Text("004".into()))
    );
    assert_eq!(p["picture"], Param::UInt(22));
    assert_eq!(
        (&p["count"], &p["duration"]),
        (&Param::UInt(3), &Param::UInt(80))
    );
    // Une seule clause : celle du codec.
    for (codec, clause) in [
        (Codec::Mpeg2, "H.222.0 §2.4.2.7"),
        (Codec::H264, "H.222.0 §2.14.3.1"),
        (Codec::Hevc, "H.222.0 §2.17.2"),
    ] {
        assert!(
            message(&e, THRESHOLD, codec)
                .params
                .contains(&("clause", Param::Text(clause.into())))
        );
    }
    // Marge basse : arrondie vers zéro, elle ne s'affiche jamais égale au seuil.
    let e = only(
        &stream(1, |a| a.margin = Value(40 * MS - 1)),
        &messages::MARGIN_LOW,
    );
    let p = params(&e);
    assert_eq!(
        (&p["worst"], &p["frac"]),
        (&Param::UInt(39), &Param::Text("999".into()))
    );
    assert_eq!(p["threshold"], Param::UInt(40));
}

/// Chaque règle, dans chacun de ses cas : tous ses paramètres sont donnés.
#[test]
fn every_message_gives_its_declared_params() {
    for rule in RULES {
        for worst in [-1, 0, 1] {
            let e = Episode {
                rule,
                segment: 0,
                first_idx: 1,
                last_idx: 2,
                start: AxisTime(0),
                end: AxisTime(1),
                worst,
                worst_idx: 2,
                count: 2,
            };
            let given: Vec<_> = message(&e, 40, Codec::H264)
                .params
                .iter()
                .map(|p| p.0)
                .collect();
            assert_eq!(given, rule.def.params, "{}", rule.def.id);
            // L'image est nommée, sauf pour la règle qui n'en vise qu'une.
            let named = given.contains(&"picture");
            assert_eq!(named, rule.def.id != "tim-pts-missing", "{}", rule.def.id);
        }
    }
}

#[test]
#[covers("RPT.HINT.01", "I18N.KEYS.01")]
fn every_defined_rule_has_hint_in_both_languages() {
    let locales = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
    let defs: Vec<_> = RULES.iter().map(|r| r.def).collect();
    assert_eq!(
        ma_testkit::check_catalog(&defs, &locales),
        Vec::<String>::new()
    );
    for lang in ["fr", "en"] {
        let path = locales.join(lang).join("engine.ftl");
        let entries: BTreeMap<_, _> = ma_testkit::read_entries(&path)
            .unwrap()
            .into_iter()
            .map(|e| (e.id.clone(), e))
            .collect();
        for rule in RULES {
            assert_eq!(rule.hint, format!("{}-hint", rule.def.id));
            let hint = entries.get(rule.hint);
            let hint = hint.unwrap_or_else(|| panic!("{} absente en {lang}", rule.hint));
            assert!(!hint.text.is_empty() && hint.vars.is_empty(), "{}", hint.id);
            // La piste n'est jamais dans le message.
            assert!(!entries[rule.def.id].text.contains(&hint.text));
        }
    }
}
