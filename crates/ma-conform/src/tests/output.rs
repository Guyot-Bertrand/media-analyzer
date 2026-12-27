//! Ordre de sortie : POC, PTS, `temporal_reference`.

use super::build::{Pic, SpsB};
use super::*;

/// Image donnée au contrôle, son PTS en images (3 600 ticks), et une perte avant elle.
struct In {
    units: Au,
    pts: Option<i64>,
    /// En 90 kHz.
    dts: Option<i64>,
    lost: bool,
}

fn at(units: Au, pts: i64) -> In {
    In {
        units,
        pts: Some(pts * 3_600),
        dts: None,
        lost: false,
    }
}

/// `declared` : `max_num_reorder_frames` ou `sps_max_num_reorder_pics`, sinon aucune séquence n'est
/// ouverte.
fn run_at(codec: Codec, entries: &[In], declared: Option<u32>) -> Vec<Finding> {
    let mut c = full_checker(codec);
    let mut out = Vec::new();
    if let Some(n) = declared {
        let mut f = level::plain_facts(codec);
        f.output.max_reorder = Some(n);
        let seq = Sequence {
            index: 0,
            first: 0,
            last: 99,
        };
        c.sequence(&seq, &f, &mut out);
    }
    for (i, e) in entries.iter().enumerate() {
        let au = AuInput {
            decode_idx: u32::try_from(i).unwrap(),
            bytes: &annex_b(&e.units),
            dts: e.dts,
            pts: e.pts,
            rap: RapKind::None,
            random_access: None,
            discontinuity: e.lost,
            new_time_base: false,
        };
        c.access_unit(&au, &mut out);
    }
    c.finish(&mut out);
    check_findings(&out);
    out.retain(|f| f.rule.sub == SubFamily::Output);
    out
}

fn int(f: &Finding, name: &str) -> i64 {
    match f.params.iter().find(|p| p.0 == name) {
        Some((_, Param::Int(n))) => *n,
        other => panic!("paramètre signé {name} attendu : {other:?}"),
    }
}

fn type0() -> SpsB {
    SpsB {
        poc_type: 0,
        ..SpsB::default()
    }
}

const REF: Pic = Pic {
    idr: false,
    reference: true,
    frame_num: 0,
    poc: 0,
    field: None,
    mmco5: false,
};

fn p(poc: i32) -> Pic {
    Pic { poc, ..REF }
}

/// Image sans référence.
fn b(poc: i32) -> Pic {
    Pic {
        poc,
        reference: false,
        ..REF
    }
}

fn i(poc: i32) -> Pic {
    Pic {
        poc,
        idr: true,
        ..REF
    }
}

fn sets(sps: &SpsB) -> Au {
    vec![sps.bytes(), build::pps(false, false)]
}

/// Images H.264, les jeux avant la 1re, chacune avec le PTS de son POC (deux par image).
fn avc(sps: &SpsB, pics: &[Pic]) -> Vec<In> {
    let mut out: Vec<In> = pics
        .iter()
        .map(|x| at(vec![x.bytes(sps)], 100 + i64::from(x.poc) / 2))
        .collect();
    out[0].units.splice(0..0, sets(sps));
    out
}

const GOP: [i32; 6] = [0, 8, 4, 2, 6, 12];

fn gop() -> Vec<Pic> {
    let mut v = vec![i(0)];
    v.extend(
        GOP[1..]
            .iter()
            .map(|&n| if n % 4 == 0 { p(n) } else { b(n) }),
    );
    v
}

/// Images HEVC (type de NAL, POC), jeux avant la 1re, PTS = POC.
fn hevc_in(b: &hevc::SetsB, pics: &[(u8, i32)]) -> Vec<In> {
    let mut out: Vec<In> = pics
        .iter()
        .map(|&(t, poc)| {
            at(
                vec![hevc::pic(t, poc, b.output_flag.then_some(true))],
                100 + i64::from(poc),
            )
        })
        .collect();
    out[0].units.splice(0..0, hevc::sets(b));
    out
}

const IDR: u8 = 19;
const CRA: u8 = 21;
const TRAIL_N: u8 = 0;
const TRAIL_R: u8 = 1;
const RASL_N: u8 = 8;

const HEVC_GOP: [(u8, i32); 5] = [
    (IDR, 0),
    (TRAIL_R, 4),
    (TRAIL_R, 2),
    (TRAIL_N, 1),
    (TRAIL_N, 3),
];

#[covers("VCONF.OUTPUT.01")]
#[test]
fn swapped_pts() {
    let mut e = avc(&type0(), &gop());
    (e[2].pts, e[4].pts) = (e[4].pts, e[2].pts);
    let out = run_at(Codec::H264, &e, None);
    let f = only(&out, "vid-output-pts-order");
    params_error(f);
    assert_eq!((f.decode_idx, uint(f, "other")), (4, 2));
    assert_eq!((int(f, "poc"), int(f, "other_poc")), (6, 4));
    assert_eq!(
        (int(f, "pts"), int(f, "other_pts")),
        (102 * 3_600, 103 * 3_600)
    );
    assert_eq!(text(f, "clause"), "H.264 §C.4.5.3");

    let mut e = hevc_in(&hevc::SetsB::default(), &HEVC_GOP);
    (e[2].pts, e[4].pts) = (e[4].pts, e[2].pts);
    let out = run_at(Codec::Hevc, &e, None);
    let f = only(&out, "vid-output-pts-order");
    assert_eq!((f.decode_idx, uint(f, "other")), (4, 2));
    assert_eq!(text(f, "clause"), "H.265 §C.5.2.4");
}

#[covers("VCONF.OUTPUT.01")]
#[test]
fn b_frames_and_pts_wrap_clean() {
    const WRAP: i64 = 1 << 33;
    for (codec, mut e) in [
        (Codec::H264, avc(&type0(), &gop())),
        (Codec::Hevc, hevc_in(&hevc::SetsB::default(), &HEVC_GOP)),
    ] {
        assert_eq!(run_at(codec, &e, Some(2)), []);
        // Les PTS passent par 0 au milieu des images B, repliés sur 33 bits, puis déroulés.
        for x in &mut e {
            x.pts = x.pts.map(|t| t - 102 * 3_600 + WRAP);
        }
        assert_eq!(run_at(codec, &e, Some(2)), []);
        for x in &mut e {
            x.pts = x.pts.map(|t| t % WRAP);
        }
        assert!(e.iter().any(|x| x.pts.unwrap() > WRAP / 2));
        assert!(e.iter().any(|x| x.pts.unwrap() < WRAP / 2));
        assert_eq!(run_at(codec, &e, Some(2)), []);
    }
}

/// `pic_order_cnt_lsb` déborde : les POC continuent.
#[covers("VCONF.OUTPUT.01")]
#[test]
fn poc_lsb_wraps_clean() {
    let mut v = vec![i(0)];
    for n in 1..80 {
        v.extend([p(8 * n), b(8 * n - 4)]);
    }
    assert_eq!(run_at(Codec::H264, &avc(&type0(), &v), Some(1)), []);
    let mut v = vec![(IDR, 0)];
    for n in 1..80 {
        v.extend([(TRAIL_R, 8 * n), (TRAIL_N, 8 * n - 4)]);
    }
    let e = hevc_in(&hevc::SetsB::default(), &v);
    assert_eq!(run_at(Codec::Hevc, &e, Some(1)), []);
}

#[covers("VCONF.OUTPUT.01")]
#[test]
fn duplicate_poc() {
    let mut e = avc(&type0(), &gop());
    e[4].units = vec![b(2).bytes(&type0())];
    let out = run_at(Codec::H264, &e, None);
    let f = only(&out, "vid-output-duplicate-poc");
    params_error(f);
    assert_eq!((f.decode_idx, uint(f, "other"), int(f, "poc")), (4, 3, 2));
    assert_eq!(text(f, "clause"), "H.264 §8.2.1");

    let mut v = HEVC_GOP;
    v[4].1 = 1;
    let out = run_at(Codec::Hevc, &hevc_in(&hevc::SetsB::default(), &v), None);
    let f = only(&out, "vid-output-duplicate-poc");
    assert_eq!((f.decode_idx, uint(f, "other"), int(f, "poc")), (4, 3, 1));
    assert_eq!(text(f, "clause"), "H.265 §8.3.1");

    // Une IDR, une BLA ouvrent un ordre neuf : les mêmes POC y sont permis.
    let twice: Vec<_> = gop().into_iter().chain(gop()).collect();
    let mut e = avc(&type0(), &twice);
    for x in &mut e[6..] {
        x.pts = x.pts.map(|t| t + 7 * 3_600);
    }
    assert_eq!(run_at(Codec::H264, &e, None), []);
    let mut v = HEVC_GOP.to_vec();
    v.extend([(16, 4), (TRAIL_R, 8)]);
    assert_eq!(
        run_at(Codec::Hevc, &hevc_in(&hevc::SetsB::default(), &v), None),
        []
    );
}

fn interlaced() -> SpsB {
    SpsB {
        frame_mbs_only: false,
        ..type0()
    }
}

fn field(x: Pic, frame_num: u32, bottom: bool) -> Pic {
    Pic {
        frame_num,
        field: Some(bottom),
        ..x
    }
}

/// Deux trames de même POC forment une image, dans une entrée ou dans deux.
#[covers("VCONF.OUTPUT.01")]
#[test]
fn field_pair_is_not_duplicate() {
    let s = interlaced();
    let pics = [
        [field(i(0), 0, false), field(p(0), 0, true)],
        [field(p(8), 1, false), field(p(8), 1, true)],
        [field(b(4), 2, false), field(b(4), 2, true)],
        [field(b(6), 2, true), field(b(6), 2, false)],
    ];
    let one: Vec<In> = pics
        .iter()
        .enumerate()
        .map(|(n, [x, y])| {
            let mut au = if n == 0 { sets(&s) } else { Vec::new() };
            au.extend([x.bytes(&s), y.bytes(&s)]);
            at(au, 100 + i64::from(x.poc))
        })
        .collect();
    assert_eq!(run_at(Codec::H264, &one, Some(1)), []);
    let split = |pics: &[Pic]| {
        let mut v = avc(&s, pics);
        for (x, pic) in v.iter_mut().zip(pics) {
            // Le PTS ne porte que sur la 1re trame.
            x.pts = (pic.field == Some(false)).then_some(pic.poc.into());
        }
        v
    };
    let mut fields = pics.concat();
    assert_eq!(run_at(Codec::H264, &split(&fields), Some(1)), []);
    // Même parité : deux images.
    fields[5].field = Some(false);
    let out = run_at(Codec::H264, &split(&fields), None);
    assert_eq!(
        (out[0].rule.def.id, out[0].decode_idx),
        ("vid-output-duplicate-poc", 5)
    );
}

#[covers("VCONF.OUTPUT.01")]
#[test]
fn idr_poc_not_zero() {
    let poc = |sps: &SpsB, first: Pic| {
        let out = run_at(Codec::H264, &avc(sps, &[first]), None);
        let f = only(&out, "vid-output-idr-poc");
        params_error(f);
        assert_eq!(f.fact, Some(FactId::OutputOrder));
        int(f, "poc")
    };
    assert_eq!(poc(&type0(), i(6)), 6);
    // Au-delà de la moitié de la plage, le calcul de la norme recule d'un tour.
    assert_eq!(poc(&type0(), i(250)), -6);
    let type1 = SpsB {
        poc_type: 1,
        ..SpsB::default()
    };
    assert_eq!(poc(&type1, i(3)), 3);
    assert_eq!(run_at(Codec::H264, &avc(&type1, &[i(0)]), None), []);
    // Trame IDR à 0 ; la seconde trame, non IDR, sort avant elle.
    let s = interlaced();
    let mut e = avc(&s, &[field(i(0), 0, false)]);
    e[0].units.push(field(p(-1), 0, true).bytes(&s));
    assert_eq!(run_at(Codec::H264, &e, None), []);
}

/// MMCO 5 : l'image finit un ordre et en ouvre un autre, où elle vaut 0.
#[covers("VCONF.OUTPUT.01")]
#[test]
fn mmco5_opens_a_new_order() {
    let mut v = vec![i(0), p(8), b(4)];
    v.push(Pic {
        mmco5: true,
        ..p(16)
    });
    v.extend([p(8), b(4)]);
    let mut e = avc(&type0(), &v);
    for (x, t) in e.iter_mut().zip([0, 4, 2, 8, 12, 10]) {
        x.pts = Some(t * 3_600);
    }
    assert_eq!(run_at(Codec::H264, &e, Some(1)), []);
    // Dans le nouvel ordre, les fautes sont vues.
    (e[4].pts, e[5].pts) = (e[5].pts, e[4].pts);
    let out = run_at(Codec::H264, &e, Some(1));
    assert_eq!(only(&out, "vid-output-pts-order").decode_idx, 5);
}

/// Début au milieu d'un GOP sans IDR : une image B, dont le repère manque, n'est comparée à rien.
#[covers("VCONF.OUTPUT.01")]
#[test]
fn capture_starting_mid_gop() {
    // Vrais POC : 250, 254, puis 260 (codé 4) et 256 (codé 0).
    let pics = [b(250), b(254), p(260), b(258), p(268), b(264)];
    let mut e = avc(&type0(), &pics);
    assert_eq!(run_at(Codec::H264, &e, Some(1)), []);
    // Dès l'image P, les fautes sont vues.
    (e[4].pts, e[5].pts) = (e[5].pts, e[4].pts);
    let out = run_at(Codec::H264, &e, Some(1));
    assert_eq!(only(&out, "vid-output-pts-order").decode_idx, 5);

    let pics = [
        (TRAIL_N, 125),
        (TRAIL_R, 260),
        (TRAIL_N, 258),
        (TRAIL_R, 264),
    ];
    let e = hevc_in(&hevc::SetsB::default(), &pics);
    assert_eq!(run_at(Codec::Hevc, &e, Some(1)), []);

    // Sans jeux de paramètres : rien n'est lu, rien n'est jugé.
    let mut e = avc(&type0(), &gop());
    e[0].units.drain(..2);
    e[4].pts = e[2].pts;
    assert_eq!(run_at(Codec::H264, &e, Some(0)), []);
}

/// `pic_order_cnt_type` 1 : le cycle des écarts part de l'IDR ; en cours de route, pas de repère.
#[test]
fn poc_type1_waits_for_an_idr() {
    let s = SpsB {
        poc_type: 1,
        ..SpsB::default()
    };
    let same = |first: Pic| {
        let v = [
            first,
            Pic {
                frame_num: 1,
                ..p(0)
            },
            Pic {
                frame_num: 1,
                ..p(0)
            },
        ];
        run_at(Codec::H264, &avc(&s, &v), None).len()
    };
    assert_eq!((same(p(0)), same(i(0))), (0, 1));
}

#[covers("VCONF.OUTPUT.01")]
#[test]
fn loss_resets_stream_rules() {
    // La perte emporte une IDR : les POC repartent sans qu'on l'ait vue.
    let v = [i(0), p(8), b(4), b(6), p(8), b(4), p(16), b(12)];
    let mut e = avc(&type0(), &v);
    for (n, x) in e.iter_mut().enumerate().skip(4) {
        x.pts = x.pts.map(|t| t + 20 * 3_600);
        x.lost = n == 4;
    }
    assert_eq!(run_at(Codec::H264, &e, Some(1)), []);
    // Les jeux ne sont pas revenus : même une faute reste muette.
    (e[6].pts, e[7].pts) = (e[7].pts, e[6].pts);
    assert_eq!(run_at(Codec::H264, &e, Some(1)), []);
    e[6].units.splice(0..0, sets(&type0()));
    let out = run_at(Codec::H264, &e, Some(1));
    assert_eq!(only(&out, "vid-output-pts-order").decode_idx, 7);
}

/// La base de temps change sans perte ni IDR (flux mis bout à bout) : rien n'est comparé.
#[test]
fn time_base_change_is_not_a_disorder() {
    let v = [i(0), p(8), b(4), p(16), b(12)];
    for shift in [-3_600_000i64, 3_600_000] {
        let mut e = avc(&type0(), &v);
        for x in &mut e[..3] {
            x.pts = x.pts.map(|t| t + 7_200_000);
        }
        for x in &mut e[3..] {
            x.pts = x.pts.map(|t| t + 7_200_000 + shift);
        }
        assert_eq!(run_at(Codec::H264, &e, None), []);
    }
}

/// Les DTS avancent, les PTS reculent d'une image B à l'autre : rien. Le DTS recule, de moins de 10 s
/// et sans IDR : la base de temps a changé, rien n'est comparé par-dessus.
#[covers("VCONF.OUTPUT.01")]
#[test]
fn dts_step_back_is_not_a_disorder() {
    let v = [i(0), p(8), b(4), p(16), b(12)];
    let mut e = avc(&type0(), &v);
    for (n, x) in e.iter_mut().enumerate() {
        x.dts = Some((90 + i64::try_from(n).unwrap()) * 3_600);
    }
    assert_eq!(run_at(Codec::H264, &e, Some(1)), []);
    let back = |e: &mut [In]| {
        for x in &mut e[3..] {
            x.pts = x.pts.map(|t| t - 5 * 90_000 / 2);
        }
    };
    back(&mut e);
    // Seuls les PTS reculent : une faute.
    assert_eq!(
        ids(&run_at(Codec::H264, &e, Some(1))),
        [("vid-output-pts-order", 3)]
    );
    for x in &mut e[3..] {
        x.dts = x.dts.map(|t| t - 5 * 90_000 / 2);
    }
    assert_eq!(run_at(Codec::H264, &e, Some(1)), []);
}

/// Un seul PTS faux, trop tardif : une image en faute, pas toutes celles qu'il dépasse.
#[covers("VCONF.OUTPUT.01")]
#[test]
fn one_wrong_pts_counts_once() {
    let mut plain = vec![i(0)];
    plain.extend((1..20).map(|n| p(4 * n)));
    let mut gop = vec![i(0)];
    gop.extend((1..10).flat_map(|n| [p(8 * n), b(8 * n - 4)]));
    for (pictures, wrong) in [(&plain, 300), (&plain, 0), (&gop, 0)] {
        let mut e = avc(&type0(), pictures);
        e[5].pts = Some(wrong * 3_600);
        let mut c = full_checker(Codec::H264);
        let mut out = Vec::new();
        for (n, x) in e.iter().enumerate() {
            let au = AuInput {
                decode_idx: u32::try_from(n).unwrap(),
                bytes: &annex_b(&x.units),
                dts: None,
                pts: x.pts,
                rap: RapKind::None,
                random_access: None,
                discontinuity: false,
                new_time_base: false,
            };
            c.access_unit(&au, &mut out);
        }
        let f = out
            .iter()
            .find(|f| f.rule.def.id == "vid-output-pts-order")
            .unwrap();
        assert!([u64::from(f.decode_idx), uint(f, "other")].contains(&5));
        let n = c.counts().iter().find(|(k, _)| k.rule == f.rule).unwrap().1;
        assert_eq!(n, 1, "PTS {wrong}");
    }
}

type Ids = Vec<(&'static str, u32)>;
type NotJudged = Vec<(&'static str, Why)>;

/// Juge `e`, jeux `sets` donnés avant, et de nouveau avant l'entrée `again`.
fn run_given(codec: Codec, e: &[In], sets: &Au, again: Option<usize>) -> (Ids, NotJudged) {
    let stored: Vec<_> = (0u32..)
        .zip(sets)
        .map(|(serial, bytes)| StoredParam {
            kind: ParamKind::Sps,
            id: 0,
            serial,
            dep: None,
            decode_idx: 0,
            offset: 0,
            bytes,
        })
        .collect();
    let mut c = full_checker(codec);
    let mut out = Vec::new();
    c.parameters(&stored);
    for (n, x) in e.iter().enumerate() {
        if again == Some(n) {
            c.parameters(&stored);
        }
        let au = AuInput {
            decode_idx: u32::try_from(n).unwrap(),
            bytes: &annex_b(&x.units),
            dts: None,
            pts: x.pts,
            rap: RapKind::None,
            random_access: None,
            discontinuity: x.lost,
            new_time_base: false,
        };
        c.access_unit(&au, &mut out);
    }
    c.finish(&mut out);
    let of = c
        .unjudged()
        .iter()
        .filter(|u| u.rule.sub == SubFamily::Output);
    (
        ids(&out),
        of.map(|u| (u.rule.def.id, u.why)).collect::<Vec<_>>(),
    )
}

/// Jeux hors bande (`avcC`, `hvcC`) : une coupure ne les perd pas, l'appelant les redonne, avant ou
/// après l'entrée abîmée.
#[covers("VCONF.OUTPUT.01")]
#[test]
fn parameters_given_again_after_a_loss() {
    for codec in [Codec::H264, Codec::Hevc] {
        let (mut e, sets) = if codec == Codec::H264 {
            let v = [i(0), p(8), b(4), p(16), b(12), p(24), b(20)];
            let mut e = avc(&type0(), &v);
            let sets: Au = e[0].units.drain(..2).collect();
            (e, sets)
        } else {
            let mut v = HEVC_GOP.to_vec();
            v.truncate(3);
            v.extend([(TRAIL_R, 8), (TRAIL_R, 6), (TRAIL_R, 12), (TRAIL_R, 10)]);
            let mut e = hevc_in(&hevc::SetsB::default(), &v);
            let sets: Au = e[0].units.drain(..3).collect();
            (e, sets)
        };
        e[3].lost = true;
        (e[5].pts, e[6].pts) = (e[6].pts, e[5].pts);
        let run = |again| run_given(codec, &e, &sets, again);
        for n in [3, 4] {
            assert_eq!(run(Some(n)), (vec![("vid-output-pts-order", 6)], vec![]));
        }
        // Non redonnés : rien n'est jugé, et c'est dit.
        let (found, unjudged) = run(None);
        assert_eq!(found, []);
        let mut want = vec![
            ("vid-output-duplicate-poc", Why::SetsLost),
            ("vid-output-reorder", Why::SetsLost),
            ("vid-output-pts-order", Why::SetsLost),
        ];
        if codec == Codec::H264 {
            want.insert(0, ("vid-output-idr-poc", Why::SetsLost));
        }
        assert_eq!(unjudged, want);

        // Aucune image n'attendait les jeux : rien à dire.
        (e[3].lost, e[6].lost) = (false, true);
        assert_eq!(run_given(codec, &e, &sets, None), (vec![], vec![]));
        (e[3].lost, e[6].lost) = (true, false);

        // Le flux en porte aussi : l'entrée abîmée a pu en emporter d'autres.
        e[1].units.splice(0..0, sets.clone());
        assert_eq!(run_given(codec, &e, &sets, Some(3)), (vec![], want));
        let after = run_given(codec, &e, &sets, Some(4));
        assert_eq!(after, (vec![("vid-output-pts-order", 6)], vec![]));
    }
}

/// RASL d'une CRA de tête, ou qui suit une fin de séquence : ni décodée, ni affichée.
#[covers("VCONF.OUTPUT.01")]
#[test]
fn rasl_after_cra_ignored() {
    let v = [(CRA, 8), (RASL_N, 6), (TRAIL_R, 12), (TRAIL_N, 10)];
    let b = hevc::SetsB::default();
    let mut e = hevc_in(&b, &v);
    // Son PTS n'a pas de sens.
    e[1].pts = e[2].pts;
    assert_eq!(run_at(Codec::Hevc, &e, Some(1)), []);
    // CRA en cours de séquence : ses RASL s'affichent.
    let mut v = vec![(IDR, 0), (TRAIL_R, 4)];
    v.extend([(CRA, 8), (RASL_N, 6)]);
    let mut e = hevc_in(&b, &v);
    assert_eq!(run_at(Codec::Hevc, &e, Some(1)), []);
    e[3].pts = Some(110 * 3_600);
    let out = run_at(Codec::Hevc, &e, Some(1));
    assert_eq!(only(&out, "vid-output-pts-order").decode_idx, 3);
    e[1].units.push(vec![36 << 1, 1]);
    assert_eq!(run_at(Codec::Hevc, &e, Some(1)), []);
}

/// `pic_output_flag` = 0 : hors du contrôle des PTS et du réordonnancement.
#[covers("VCONF.OUTPUT.01")]
#[test]
fn pictures_not_output_are_ignored() {
    let b = hevc::SetsB {
        output_flag: true,
        ..hevc::SetsB::default()
    };
    let mut e = hevc_in(&b, &HEVC_GOP);
    e[1].pts = Some(0);
    let hidden = |out| vec![hevc::pic(TRAIL_R, 4, Some(out))];
    e[1].units = hidden(false);
    assert_eq!(run_at(Codec::Hevc, &e, Some(1)), []);
    e[1].units = hidden(true);
    assert_eq!(run_at(Codec::Hevc, &e, Some(1)).len(), 2);
}

#[covers("VCONF.OUTPUT.01")]
#[test]
fn reorder_over_declared() {
    let out = run_at(Codec::H264, &avc(&type0(), &gop()), Some(1));
    let f = only(&out, "vid-output-reorder");
    params_error(f);
    // L'image de POC 2 suit celles de POC 8 et 4.
    assert_eq!(
        (f.decode_idx, uint(f, "value"), uint(f, "limit")),
        (3, 2, 1)
    );
    assert_eq!(f.field.unwrap().field, "max_num_reorder_frames");
    let e = hevc_in(&hevc::SetsB::default(), &HEVC_GOP);
    let out = run_at(Codec::Hevc, &e, Some(1));
    let f = only(&out, "vid-output-reorder");
    assert_eq!(text(f, "field"), "sps_max_num_reorder_pics");
    assert_eq!(run_at(Codec::Hevc, &e, Some(2)), []);
}

#[covers("VCONF.OUTPUT.01")]
#[test]
fn no_pts_skips_pts_order() {
    let mut e = avc(&type0(), &gop());
    (e[2].pts, e[4].pts) = (e[4].pts, None);
    assert_eq!(run_at(Codec::H264, &e, Some(2)), []);
    for x in &mut e {
        x.pts = None;
    }
    // Les POC, eux, sont jugés.
    e[4].units = vec![b(2).bytes(&type0())];
    let out = run_at(Codec::H264, &e, Some(2));
    only(&out, "vid-output-duplicate-poc");
}

/// Une access unit sans début d'image (sa 1re slice manque) a pu être une IDR.
#[test]
fn incomplete_picture_forgets_the_order() {
    let s = type0();
    let mut e = avc(&s, &[i(0), p(8), p(8)]);
    e.insert(2, at(vec![build::slice(5, 3, 7)], 200));
    assert_eq!(run_at(Codec::H264, &e, None), []);
}

/// Fin de séquence suivie, à tort, d'une image qui n'est pas une IDR : la faute est ailleurs, et les
/// POC d'avant ne valent plus.
#[test]
fn end_of_sequence_closes_the_order() {
    let mut e = avc(&type0(), &[i(0), p(8), p(8)]);
    e[1].units.push(build::END_OF_SEQ.to_vec());
    assert_eq!(run_at(Codec::H264, &e, None), []);
}

/// SVC et MVC : non jugés.
#[test]
fn layered_stream_is_not_judged() {
    let s = type0();
    let mut e = avc(&s, &[i(0), p(8), p(8)]);
    assert_eq!(run_at(Codec::H264, &e, None).len(), 1);
    e[0].units.insert(2, vec![0x6E, 0x40, 0, 7, 0x80]);
    assert_eq!(run_at(Codec::H264, &e, None), []);
}

/// La raison dite est la vraie, pour toutes les règles que ces couches font taire ; une unité lue dans une
/// entrée abîmée ne fait pas taire la suite du flux.
#[covers("SHEET.VERDICT.01")]
#[test]
fn layered_stream_says_why() {
    let of = |hurt| {
        let ctx = TrackContext {
            codec: Codec::H264,
            wrapping: Wrapping::Ts,
            descriptors: None,
            dovi: None,
        };
        let mut c = Checker::new(&ctx, Enabled::default().with(SubFamily::Dvb, true));
        let mut out = Vec::new();
        let seq = Sequence {
            index: 0,
            first: 0,
            last: 99,
        };
        c.sequence(&seq, &level::plain_facts(Codec::H264), &mut out);
        let mut e = avc(&type0(), &[i(0), p(8), p(4), i(0), p(8), p(4)]);
        e[0].units.insert(2, vec![0x6E, 0x40, 0, 7, 0x80]);
        for (n, e) in (0..).zip(&e) {
            feed(&mut c, n, &annex_b(&e.units), hurt && n == 0, &mut out);
        }
        c.finish(&mut out);
        let layers = c.unjudged().iter().filter(|u| u.why == Why::Boundaries);
        layers.map(|u| u.rule.def.id).collect::<Vec<_>>()
    };
    let mut got = of(false);
    got.sort_unstable();
    assert_eq!(
        got,
        [
            "vid-dvb-rap-indicator",
            "vid-dvb-rap-interval",
            "vid-dvb-rap-mean",
            "vid-dvb-rap-params",
            "vid-order-aud",
            "vid-output-duplicate-poc",
            "vid-output-idr-poc",
            "vid-output-pts-order",
            "vid-output-reorder",
            "vid-sys-aud",
        ]
    );
    assert_eq!(of(true), Vec::<&str>::new());
}

/// Famille coupée : ni constat, ni lecture.
#[test]
fn disabled_output_is_silent() {
    let ctx = TrackContext {
        codec: Codec::H264,
        wrapping: Wrapping::Other,
        descriptors: None,
        dovi: None,
    };
    let mut c = Checker::new(&ctx, Enabled::default().with(SubFamily::Output, false));
    let mut out = Vec::new();
    for (n, e) in avc(&type0(), &[i(4), p(8), p(8)]).iter().enumerate() {
        let idx = u32::try_from(n).unwrap();
        feed(&mut c, idx, &annex_b(&e.units), false, &mut out);
    }
    assert_eq!(out, []);
}

// --- MPEG-2 ------------------------------------------------------------------------------------

/// Règles de l'ordre de sortie sans objet, séquence 0 ouverte.
fn idle(codec: Codec, entries: &[In], max_reorder: Option<u32>) -> Vec<&'static str> {
    let all = left(codec, entries, max_reorder);
    assert!(all.iter().all(|u| u.1 == Why::NotCompared), "{all:?}");
    all.into_iter().map(|u| u.0).collect()
}

/// Règles de l'ordre de sortie qui avaient des images à comparer, et n'ont pas pu.
fn stuck(codec: Codec, entries: &[In], max_reorder: Option<u32>) -> Vec<&'static str> {
    let all = left(codec, entries, max_reorder);
    assert!(all.iter().all(|u| u.1 == Why::Uncomparable), "{all:?}");
    all.into_iter().map(|u| u.0).collect()
}

/// Règles de l'ordre de sortie non jugées, et pourquoi, séquence 0 ouverte.
fn left(codec: Codec, entries: &[In], max_reorder: Option<u32>) -> Vec<(&'static str, Why)> {
    let mut c = full_checker(codec);
    let mut f = level::plain_facts(codec);
    f.output.max_reorder = max_reorder;
    let seq = Sequence {
        index: 0,
        first: 0,
        last: 99,
    };
    let mut out = Vec::new();
    c.sequence(&seq, &f, &mut out);
    for (n, e) in entries.iter().enumerate() {
        let au = AuInput {
            decode_idx: u32::try_from(n).unwrap(),
            bytes: &annex_b(&e.units),
            dts: e.dts,
            pts: e.pts,
            rap: RapKind::None,
            random_access: None,
            discontinuity: false,
            new_time_base: false,
        };
        c.access_unit(&au, &mut out);
    }
    c.finish(&mut out);
    let all = c.unjudged().iter();
    all.filter(|u| matches!(u.why, Why::NotCompared | Why::Uncomparable) && u.sequence == 0)
        .filter(|u| u.rule.sub == SubFamily::Output)
        .map(|u| (u.rule.def.id, u.why))
        .collect()
}

/// Une règle qui compare deux images n'est pas tenue par un flux qui n'en a jamais deux à comparer.
#[covers("SHEET.VERDICT.01")]
#[test]
fn nothing_compared_is_said() {
    let pairs = [
        "vid-output-duplicate-poc",
        "vid-output-reorder",
        "vid-output-pts-order",
    ];
    // Tout IDR : chaque image ouvre un ordre.
    let idrs = |n: i64| -> Vec<In> {
        let mut e: Vec<In> = (0..n).map(|t| at(vec![i(0).bytes(&type0())], t)).collect();
        e[0].units.splice(0..0, sets(&type0()));
        e
    };
    assert_eq!(idle(Codec::H264, &idrs(5), Some(2)), pairs);
    assert_eq!(idle(Codec::H264, &idrs(1), Some(2)), pairs);
    // Rien n'est déclaré : `reorder` est sans objet, pas en attente d'images.
    assert_eq!(idle(Codec::H264, &idrs(5), None), [pairs[0], pairs[2]]);
    // Un GOP ordinaire compare tout.
    let mut e = avc(&type0(), &gop());
    assert_eq!(idle(Codec::H264, &e, Some(2)), [""; 0]);
    // PTS tous égaux : il y avait des images à comparer, leur ordre ne dit rien.
    for x in &mut e {
        x.pts = Some(0);
    }
    assert_eq!(stuck(Codec::H264, &e, Some(2)), [pairs[2]]);
    // Une rupture de la base de temps à chaque image : aucune ne se compare à la précédente.
    let mut e = avc(&type0(), &gop());
    for (n, x) in e.iter_mut().enumerate() {
        x.pts = Some(i64::try_from(n).unwrap() * 2_000_000);
    }
    assert_eq!(stuck(Codec::H264, &e, Some(2)), pairs);
    // MPEG-2 : une image seule.
    let tref = "vid-output-mpeg2-temporal-reference";
    assert_eq!(idle(Codec::Mpeg2, &mpeg2_gops()[..1], None), [tref]);
    assert_eq!(idle(Codec::Mpeg2, &mpeg2_gops(), None), [""; 0]);
    // Deux images, dont la dernière n'est jamais sûre.
    let two = [mpeg2_gops().swap_remove(0), frame(P, 3, false)];
    assert_eq!(stuck(Codec::Mpeg2, &two, None), [tref]);
    // `low_delay` : la règle ne vaut pas, `scope::judges` le dit.
    let mut low = mpeg2_gops();
    low[0].units[1][5] |= 0x80;
    assert_eq!(idle(Codec::Mpeg2, &low, None), [""; 0]);
}

/// Image MPEG-2 : type, `temporal_reference` ; `gop` : en-tête de GOP avant elle.
fn frame(kind: u8, tref: u16, gop: bool) -> In {
    let mut v = if gop { vec![mpeg2::gop()] } else { vec![] };
    v.extend([mpeg2::pic(tref, kind), mpeg2::pic_ext(3), mpeg2::slice()]);
    In {
        units: v,
        pts: None,
        dts: None,
        lost: false,
    }
}

const I: u8 = 1;
const P: u8 = 2;
const B: u8 = 3;

/// Deux GOP ouverts, dans l'ordre de décodage.
fn mpeg2_gops() -> Vec<In> {
    let mut v = vec![frame(I, 2, true)];
    v[0].units
        .splice(0..0, [mpeg2::seq_header(), mpeg2::seq_ext(0x48, 1, 0)]);
    for (k, t) in [(B, 0), (B, 1), (P, 5), (B, 3), (B, 4)] {
        v.push(frame(k, t, false));
    }
    v.push(frame(I, 2, true));
    for (k, t) in [(B, 0), (B, 1), (P, 5), (B, 3), (B, 4), (P, 6)] {
        v.push(frame(k, t, false));
    }
    v
}

#[covers("VCONF.OUTPUT.01")]
#[test]
fn mpeg2_temporal_reference() {
    let run = |e: &[In]| run_at(Codec::Mpeg2, e, None);
    assert_eq!(run(&mpeg2_gops()), []);
    let mut e = mpeg2_gops();
    e[10] = frame(B, 7, false);
    let out = run(&e);
    let f = only(&out, "vid-output-mpeg2-temporal-reference");
    params_error(f);
    assert_eq!(
        (f.decode_idx, uint(f, "value"), uint(f, "expected")),
        (10, 7, 3)
    );
    assert_eq!((text(f, "after"), uint(f, "other")), ("picture", 6));
    // Le GOP ne repart pas de 0 ; l'image affichée juste avant est la P du GOP précédent.
    let mut e = mpeg2_gops();
    e[7] = frame(B, 9, false);
    let out = run(&e);
    let f = only(&out, "vid-output-mpeg2-temporal-reference");
    assert_eq!((text(f, "after"), uint(f, "other")), ("gop", 3));
    assert_eq!((f.decode_idx, uint(f, "expected")), (7, 0));
}

/// Sans en-tête de GOP, `temporal_reference` boucle à 1 024.
#[covers("VCONF.OUTPUT.01")]
#[test]
fn mpeg2_temporal_reference_wraps() {
    let mut e = mpeg2_gops();
    e.truncate(1);
    e[0] = frame(I, 1_022, false);
    e[0].units
        .splice(0..0, [mpeg2::seq_header(), mpeg2::seq_ext(0x48, 1, 0)]);
    e.extend([
        frame(P, 1, false),
        frame(B, 1_023, false),
        frame(B, 0, false),
    ]);
    e.extend([frame(P, 2, false), frame(P, 3, false)]);
    assert_eq!(run_at(Codec::Mpeg2, &e, None), []);
}

/// Images B du début dont l'image suivante à l'affichage a pu manquer, et perte.
#[covers("VCONF.OUTPUT.01")]
#[test]
fn mpeg2_start_and_loss_are_silent() {
    let head = [mpeg2::seq_header(), mpeg2::seq_ext(0x48, 1, 0)];
    let mut e = vec![frame(B, 3, false), frame(B, 4, false)];
    e[0].units.splice(0..0, head);
    e.extend([frame(P, 8, false), frame(B, 6, false), frame(B, 7, false)]);
    assert_eq!(run_at(Codec::Mpeg2, &e, None), []);
    let mut e = mpeg2_gops();
    e.remove(9);
    assert_eq!(run_at(Codec::Mpeg2, &e, None).len(), 1);
    e[9].lost = true;
    assert_eq!(run_at(Codec::Mpeg2, &e, None), []);
}

/// Les deux trames d'une image portent la même valeur.
#[covers("VCONF.OUTPUT.01")]
#[test]
fn mpeg2_field_pairs() {
    let mut e = mpeg2_gops();
    for (x, (kind, tref)) in e.iter_mut().zip([(I, 2), (B, 0), (B, 1), (P, 5)]) {
        let last = x.units.len() - 2;
        x.units[last] = mpeg2::pic_ext(1);
        let kind = if kind == I { P } else { kind };
        x.units
            .extend([mpeg2::pic(tref, kind), mpeg2::pic_ext(2), mpeg2::slice()]);
    }
    assert_eq!(run_at(Codec::Mpeg2, &e, None), []);
}
