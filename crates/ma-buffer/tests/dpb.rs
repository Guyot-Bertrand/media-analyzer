//! DPB : occupations calculées à la main d'après H.264 §8.2.5 et §C.4, H.265 §C.3 et §C.5, puis flux de
//! conformité et corpus, qui ne doivent rien lever.

use std::collections::BTreeMap;

use ma_buffer::{
    Buf, Cpb, CpbParams, Dpb, DpbClock, DpbPicture, HRD_UNITS, HrdAu, HrdTest, NoModel, Sink,
};
use ma_core::facts::VideoFacts;
use ma_core::{
    Codec, EpisodeRule, KeptRef, Marking, Mmco, ParamKind, PictureRefs, Rational, STAMP_TOLERANCE,
    UnjudgedWhy,
};
use ma_es::{
    ContainerHdr, RefsWalker, StoredParam, au_timings, framer, param_set_ids, units, video_facts,
};
use ma_testkit::{corpus_file, ffmpeg_es, ffprobe_packets, for_each_public_stream, public_file};
use ma_trace::covers;

const OVERFLOW: &str = "buf-dpb-overflow";

#[derive(Debug, Default)]
struct Log {
    /// Images avant, puis avec chaque image.
    levels: Vec<u64>,
    /// (image, images dans le DPB).
    faults: Vec<(u32, i64)>,
    unjudged: Vec<(UnjudgedWhy, u32)>,
}

impl Sink for Log {
    fn level(&mut self, buf: Buf, _: i64, pictures: u64) {
        assert_eq!(buf, Buf::Dpb);
        self.levels.push(pictures);
    }

    fn fault(&mut self, rule: &'static EpisodeRule, decode_idx: u32, _: i64, value: i64) {
        assert_eq!(rule.def.id, OVERFLOW);
        self.faults.push((decode_idx, value));
    }

    fn unjudged(&mut self, why: UnjudgedWhy, decode_idx: u32, _: i64) {
        self.unjudged.push((why, decode_idx));
    }
}

impl Log {
    fn clean(&self) -> bool {
        self.faults.is_empty() && self.unjudged.is_empty()
    }

    fn pairs(&self) -> Vec<(u64, u64)> {
        self.levels.chunks(2).map(|l| (l[0], l[1])).collect()
    }
}

/// Image, avec ses instants de retrait et de sortie, en ticks de 27 MHz.
type Timed = (PictureRefs, i64, i64);

fn run(size: u32, max_refs: u32, clock: DpbClock, pictures: &[Timed]) -> Log {
    let mut out = Log::default();
    let mut dpb = Dpb::new(size, max_refs, clock).unwrap();
    for (decode_idx, (refs, removal, output)) in (0..).zip(pictures) {
        let p = DpbPicture {
            decode_idx,
            refs,
            removal: Some(i128::from(*removal) * HRD_UNITS),
            output: Some(i128::from(*output) * HRD_UNITS),
            access: decode_idx == 0,
        };
        dpb.push(&p, &mut out);
        dpb = Dpb::restore(&dpb.save()).unwrap();
    }
    out
}

/// Images sorties dès leur retrait : le DPB ne garde que les références.
fn at_once(pictures: &[PictureRefs]) -> Vec<Timed> {
    let of = |(n, p): (i64, &PictureRefs)| (p.clone(), n, n);
    (0..).zip(pictures).map(of).collect()
}

fn avc(frame_num: u32, marking: Marking) -> PictureRefs {
    PictureRefs {
        poc: i32::try_from(frame_num * 2).unwrap(),
        reference: marking != Marking::Unchanged,
        frame_num,
        max_frame_num: 16,
        shown: true,
        marking,
        ..PictureRefs::default()
    }
}

fn idr() -> PictureRefs {
    let marking = Marking::Idr {
        no_output_of_prior: false,
        long_term: false,
    };
    avc(0, marking)
}

fn sliding(frame_num: u32) -> PictureRefs {
    avc(frame_num, Marking::Sliding)
}

fn ops(frame_num: u32, ops: &[Mmco]) -> PictureRefs {
    avc(frame_num, Marking::Adaptive(ops.to_vec()))
}

fn plain(frame_num: u32, poc: i32) -> PictureRefs {
    PictureRefs {
        poc,
        ..avc(frame_num, Marking::Unchanged)
    }
}

// ── Marquage H.264 ────────────────────────────────────────────────────────────

/// Références avant et avec chaque image, trois au plus en fenêtre glissante, dans un DPB de 16.
fn kept(pictures: &[PictureRefs]) -> Vec<(u64, u64)> {
    let out = run(16, 3, DpbClock::Hrd, &at_once(pictures));
    assert!(out.clean(), "{:?} {:?}", out.faults, out.unjudged);
    out.pairs()
}

#[test]
#[covers("HRD.DPB.01")]
fn sliding_window_and_mmco() {
    use Mmco::{DropAll, DropLong, DropShort, KeepLong, MaxLong, ToLong};
    let s = sliding;
    // Fenêtre glissante, et `frame_num` qui boucle : la plus ancienne reste la plus ancienne.
    assert_eq!(
        kept(&[idr(), s(1), s(2), s(3), s(4)]),
        [(0, 1), (1, 2), (2, 3), (2, 3), (2, 3)]
    );
    let wrapped = [
        PictureRefs {
            frame_num: 14,
            ..idr()
        },
        s(15),
        s(0),
        s(1),
        // La 14 est partie ; la 15, elle, se retire : −1 vue de la 3, −1 aussi vue de la 2.
        ops(2, &[DropShort(3)]),
        ops(3, &[DropShort(3)]),
    ];
    assert_eq!(
        kept(&wrapped),
        [(0, 1), (1, 2), (2, 3), (2, 3), (3, 4), (3, 4)]
    );
    let wrapped = [&wrapped[..4], &[ops(2, &[DropShort(2)])]].concat();
    assert_eq!(kept(&wrapped)[4], (2, 3));
    // 1 : retire une image à court terme, une seule fois.
    assert_eq!(
        kept(&[
            idr(),
            s(1),
            ops(2, &[DropShort(0)]),
            ops(3, &[DropShort(1)]),
            ops(4, &[DropShort(0), DropShort(3)]),
        ]),
        [(0, 1), (1, 2), (1, 2), (2, 3), (1, 2)]
    );
    // 3 puis 2 : la 0 devient à long terme, la fenêtre ne la retire plus, puis on la retire.
    assert_eq!(
        kept(&[
            idr(),
            ops(1, &[ToLong(0, 5)]),
            s(2),
            s(3),
            ops(4, &[DropLong(4)]),
            ops(5, &[DropLong(5)]),
        ]),
        [(0, 1), (1, 2), (2, 3), (2, 3), (3, 4), (3, 4)]
    );
    // 3 : l'indice pris à une autre la libère.
    assert_eq!(
        kept(&[idr(), ops(1, &[ToLong(0, 0)]), ops(2, &[ToLong(0, 0)])]),
        [(0, 1), (1, 2), (1, 2)]
    );
    // 4 : plus aucun indice au-delà de la borne.
    assert_eq!(
        kept(&[
            idr(),
            ops(1, &[ToLong(0, 0)]),
            ops(2, &[ToLong(0, 1)]),
            ops(3, &[MaxLong(2)]),
            ops(4, &[MaxLong(1)]),
            ops(5, &[MaxLong(0)]),
        ]),
        [(0, 1), (1, 2), (2, 3), (3, 4), (3, 4), (3, 4)]
    );
    // 5 : tout part, et l'image compte ensuite comme `frame_num` 0.
    assert_eq!(
        kept(&[idr(), s(1), ops(2, &[DropAll]), ops(1, &[DropShort(0)])]),
        [(0, 1), (1, 2), (0, 1), (0, 1)]
    );
    // 6 : l'image elle-même à long terme ; le même indice libère la précédente.
    assert_eq!(
        kept(&[
            idr(),
            ops(1, &[KeepLong(0)]),
            s(2),
            s(3),
            s(4),
            ops(5, &[KeepLong(0)]),
        ]),
        [(0, 1), (1, 2), (2, 3), (2, 3), (2, 3), (2, 3)]
    );
    // IDR à long terme : la fenêtre ne la retire pas, l'opération 2 oui (indice 0).
    let marking = Marking::Idr {
        no_output_of_prior: false,
        long_term: true,
    };
    let long = PictureRefs { marking, ..idr() };
    assert_eq!(
        kept(&[long, s(1), s(2), s(3), ops(4, &[DropLong(0)])]),
        [(0, 1), (1, 2), (2, 3), (2, 3), (2, 3)]
    );
    // Une image qui n'est pas une référence ne reste pas, et ne retire rien.
    assert_eq!(
        kept(&[idr(), s(1), plain(2, 3), s(2)]),
        [(0, 1), (1, 2), (2, 2), (2, 3)]
    );
}

fn field(p: PictureRefs, bottom: bool, second: bool) -> PictureRefs {
    PictureRefs {
        bottom: Some(bottom),
        second_field: second,
        ..p
    }
}

#[test]
#[covers("HRD.DPB.01")]
fn field_pair_is_one_frame() {
    // Trois paires, une référence au plus : jamais plus d'une trame.
    let pairs = [
        field(idr(), false, false),
        field(sliding(0), true, true),
        field(sliding(1), false, false),
        field(sliding(1), true, true),
        field(plain(2, 4), true, false),
        field(plain(2, 4), false, true),
        field(sliding(2), false, false),
        field(sliding(2), true, true),
    ];
    let mut timed = at_once(&pairs);
    for (n, t) in (0..).zip(&mut timed) {
        t.2 = n / 2 * 2 + 2;
    }
    let out = run(2, 1, DpbClock::Hrd, &timed);
    assert!(out.clean(), "{:?}", out.faults);
    let expected = [
        (0, 1),
        (1, 1),
        (0, 1),
        (1, 1),
        (1, 2),
        (2, 2),
        (0, 1),
        (1, 1),
    ];
    assert_eq!(out.pairs(), expected);
    // Deux champs seuls font deux trames.
    let alone = [field(idr(), false, false), field(sliding(1), false, false)];
    let out = run(2, 2, DpbClock::Hrd, &at_once(&alone));
    assert_eq!(out.pairs(), [(0, 1), (1, 2)]);

    // Opérations de champ (§8.2.4.1) : une trame reste tant qu'un de ses champs sert.
    // CurrPicNum = 2 × 1 + 1 = 3 ; champ de même parité de la trame 0 : 1 ; de l'autre : 0.
    let ops = |list: &[Mmco]| field(ops(1, list), false, false);
    let of = |list: &[Mmco]| {
        let list = [
            field(idr(), false, false),
            field(sliding(0), true, true),
            ops(list),
        ];
        run(8, 4, DpbClock::Hrd, &at_once(&list)).pairs()[2]
    };
    assert_eq!(of(&[Mmco::DropShort(1)]), (1, 2));
    assert_eq!(of(&[Mmco::DropShort(2)]), (1, 2));
    assert_eq!(of(&[Mmco::DropShort(1), Mmco::DropShort(2)]), (0, 1));
    // Les deux champs au même indice à long terme, puis chacun retiré : LongTermPicNum 1 et 0.
    let both = [Mmco::ToLong(1, 0), Mmco::ToLong(2, 0)];
    assert_eq!(of(&both), (1, 2));
    let one = [&both[..], &[Mmco::DropLong(1)]].concat();
    assert_eq!(of(&one), (1, 2));
    let two = [&both[..], &[Mmco::DropLong(1), Mmco::DropLong(0)]].concat();
    assert_eq!(of(&two), (0, 1));
    // Chaque parité à sa place : le haut (différence 1) à long terme, retiré comme tel ; le bas à court
    // terme.
    let mixed = [Mmco::ToLong(1, 0), Mmco::DropLong(1), Mmco::DropShort(2)];
    assert_eq!(of(&mixed), (0, 1));
    // Un second champ peut retirer le premier (différence 0) : sa trame reste, avec lui.
    let own = [
        field(idr(), false, false),
        field(sliding(1), false, false),
        field(self::ops(1, &[Mmco::DropShort(0)]), true, true),
    ];
    let out = run(8, 4, DpbClock::Hrd, &at_once(&own));
    assert_eq!(out.pairs()[2].1, 2);
}

/// L'horloge repart en arrière : les sorties en attente sont dans l'ancienne base, plus rien n'est sûr
/// jusqu'à un point d'accès. En avant, elles sont toutes passées.
#[test]
#[covers("HRD.DPB.01")]
fn clock_break_is_not_a_fault() {
    const SECOND: i64 = 27_000_000;
    let waits = |n: i64, at: i64| {
        let p = plain(1, i32::try_from(n).unwrap() * 2 + 2);
        (p, at + n, at + n + 3)
    };
    // Trois images en attente au plus, la référence en plus ; puis une autre base, à la quatrième.
    let list = |second: i64, access: Option<PictureRefs>| {
        let mut l = vec![(idr(), 10 * SECOND, 10 * SECOND)];
        l.extend((1..5).map(|n| waits(n, 10 * SECOND)));
        l.extend(access.map(|p| (p, second, second)));
        l.extend((1..9).map(|n| waits(n, second)));
        l
    };
    let broken = (UnjudgedWhy::ClockBreak, 5);
    for clock in [DpbClock::Hrd, DpbClock::Stamps] {
        let out = run(4, 1, clock, &list(0, None));
        assert_eq!((out.faults, out.unjudged), (vec![], vec![broken]));
        // Une IDR la rompt aussi, mais tout repart d'elle.
        let out = run(4, 1, clock, &list(0, Some(idr())));
        assert_eq!((out.faults, out.unjudged), (vec![], vec![broken]));
        assert_eq!(out.levels.len(), 2 * 14);
        let ahead = run(4, 1, clock, &list(3_600 * SECOND, None));
        assert!(ahead.clean(), "{ahead:?}");
    }
    // Un DTS arrondi, un tick de 90 kHz trop tôt, n'est pas une rupture.
    let near = [(idr(), 900, 900), (sliding(1), 600, 600)];
    assert!(run(4, 1, DpbClock::Stamps, &near).clean());
    // Sans instants, l'ordre seul : rien à rompre.
    let near = [(idr(), SECOND, 0), (sliding(1), 0, 0)];
    assert!(run(4, 1, DpbClock::Order, &near).clean());
}

/// Second champ d'une référence : la fenêtre ne glisse pas une seconde fois, et la trame sort avec le
/// dernier de ses champs.
#[test]
#[covers("HRD.DPB.01")]
fn second_field_completes_the_first() {
    let pairs = [
        field(idr(), false, false),
        field(sliding(0), true, true),
        field(sliding(1), false, false),
        field(sliding(1), true, true),
    ];
    let out = run(4, 2, DpbClock::Hrd, &at_once(&pairs));
    assert_eq!(out.pairs()[3], (2, 2));
    let list = [
        (idr(), 0, 0),
        (field(plain(1, 2), false, false), 1, 5),
        (field(plain(1, 3), true, true), 2, 7),
        (plain(1, 4), 6, 6),
        (plain(1, 5), 7, 7),
    ];
    let pairs = run(4, 1, DpbClock::Hrd, &list).pairs();
    assert_eq!(pairs[2..], [(2, 2), (2, 2), (1, 1)]);
    // Ordre seul : la paire compte pour le plus petit de ses deux champs.
    let list = [
        field(plain(1, 6), true, false),
        field(plain(1, 3), false, true),
        plain(1, 5),
        PictureRefs {
            poc: 4,
            ..sliding(1)
        },
    ];
    let mut out = Log::default();
    let mut dpb = Dpb::new(1, 1, DpbClock::Order).unwrap();
    for (decode_idx, refs) in (0..).zip(&list) {
        let p = DpbPicture {
            decode_idx,
            refs,
            removal: None,
            output: None,
            access: decode_idx == 0,
        };
        dpb.push(&p, &mut out);
    }
    assert!(out.clean(), "{:?}", out.faults);
}

/// Images « non existantes » : elles prennent une place, et la fenêtre glissante les retire.
#[test]
#[covers("HRD.DPB.01")]
fn inferred_frames_take_room() {
    let gap = |frame_num, missing| PictureRefs {
        missing,
        ..sliding(frame_num)
    };
    assert_eq!(
        kept(&[idr(), gap(2, 1), sliding(3)]),
        [(0, 1), (2, 3), (2, 3)]
    );
    // Un saut démesuré ne laisse que les dernières.
    assert_eq!(kept(&[idr(), gap(15, 65_000)])[1], (2, 3));
}

// ── Taille ────────────────────────────────────────────────────────────────────

/// Une référence à la fois, et deux images B : la première sort `late` ticks après le retrait de la
/// seconde.
fn reordered(late: i64) -> Vec<Timed> {
    vec![
        (idr(), 0, 1_000),
        (sliding(1), 1_000, 6_000),
        (plain(2, 1), 2_000, 3_000 + late),
        (plain(2, 2), 3_000, 5_000),
    ]
}

#[test]
#[covers("HRD.DPB.01")]
fn dpb_exactly_full_ok() {
    // La P et une B ; la première B sort au retrait de la seconde.
    let out = run(2, 1, DpbClock::Hrd, &reordered(0));
    assert!(out.clean(), "{:?}", out.faults);
    assert_eq!(out.pairs(), [(0, 1), (0, 1), (1, 2), (1, 2)]);
}

#[test]
#[covers("HRD.DPB.01")]
fn dpb_one_over_faults() {
    // Un tick plus tard, il en faut une de plus.
    let out = run(2, 1, DpbClock::Hrd, &reordered(1));
    assert_eq!(out.faults, [(3, 3)]);
    assert!(run(3, 1, DpbClock::Hrd, &reordered(1)).clean());
    // Horodatages : un écart d'arrondi ne compte pas.
    let slack = i64::from(STAMP_TOLERANCE);
    assert!(run(2, 1, DpbClock::Stamps, &reordered(slack)).clean());
    let out = run(2, 1, DpbClock::Stamps, &reordered(1 + slack));
    assert_eq!(out.faults, [(3, 3)]);
}

/// Sans instants, l'ordre de sortie suffit : le DPB sort la plus petite quand il est plein (§C.4.5.3).
#[test]
#[covers("HRD.DPB.01")]
fn order_alone_shows_what_is_missing() {
    let list = |pocs: &[i32]| -> Vec<Timed> {
        let p = PictureRefs {
            poc: 8,
            ..sliding(1)
        };
        let rest = pocs.iter().map(|&poc| plain(2, poc));
        at_once(&[idr(), p].into_iter().chain(rest).collect::<Vec<_>>())
    };
    assert!(run(2, 2, DpbClock::Order, &list(&[2, 4, 6])).clean());
    assert!(run(3, 2, DpbClock::Order, &list(&[4, 2, 6])).clean());
    // La 4 est partie faute de place, et la 2 devait sortir avant.
    let out = run(2, 2, DpbClock::Order, &list(&[4, 2, 6]));
    assert_eq!(out.faults, [(3, 3)]);
    // De même quand la 4 a d'abord attendu.
    let out = run(2, 1, DpbClock::Order, &list(&[4, 6, 2]));
    assert_eq!(out.faults, [(4, 3)]);
    // Trop tard, et sans place : une seule faute par image.
    let both = [
        idr(),
        PictureRefs {
            poc: 8,
            ..sliding(1)
        },
        plain(2, 4),
        PictureRefs {
            poc: 2,
            ..sliding(2)
        },
    ];
    assert_eq!(run(2, 3, DpbClock::Order, &at_once(&both)).faults, [(3, 3)]);
    // Trois références dans deux places.
    let refs = at_once(&[idr(), sliding(1), sliding(2)]);
    assert_eq!(run(2, 3, DpbClock::Order, &refs).faults, [(2, 3)]);
    assert!(run(3, 3, DpbClock::Order, &refs).clean());
}

#[test]
#[covers("HRD.DPB.01")]
fn all_idr_can_be_green() {
    let list = at_once(&vec![idr(); 20]);
    for clock in [DpbClock::Hrd, DpbClock::Stamps, DpbClock::Order] {
        // Une taille déclarée nulle vaut une image (§E.2.1).
        let out = run(0, 0, clock, &list);
        assert!(out.clean() && out.pairs()[1..] == [(0, 1); 19], "{clock:?}");
    }
}

/// `no_output_of_prior_pics_flag` : le DPB se vide ; sinon, les images attendent leur sortie.
#[test]
#[covers("HRD.DPB.01")]
fn idr_drops_or_keeps_waiting_pictures() {
    let last = |no_output_of_prior| {
        let marking = Marking::Idr {
            no_output_of_prior,
            long_term: false,
        };
        let list = [
            (idr(), 0, 9),
            (sliding(1), 1, 10),
            (PictureRefs { marking, ..idr() }, 2, 11),
        ];
        run(2, 2, DpbClock::Hrd, &list)
    };
    assert!(last(true).clean());
    assert_eq!(last(false).faults, [(2, 3)]);
}

// ── HEVC ──────────────────────────────────────────────────────────────────────

fn hevc(poc: i32, keep: &[i32]) -> PictureRefs {
    let of = |&poc: &i32| KeptRef {
        poc,
        lsb_bits: None,
    };
    PictureRefs {
        poc,
        reference: true,
        shown: true,
        marking: Marking::Keep(keep.iter().map(of).collect()),
        ..PictureRefs::default()
    }
}

fn irap() -> PictureRefs {
    PictureRefs {
        marking: Marking::Irap {
            no_output_of_prior: true,
        },
        ..hevc(0, &[])
    }
}

#[test]
#[covers("HRD.DPB.01")]
fn hevc_rps_frees_pictures() {
    let list = [
        irap(),
        hevc(8, &[0]),
        hevc(4, &[0, 8]),
        hevc(6, &[8, 4]),
        hevc(16, &[8]),
        hevc(9, &[16, 0]),
        irap(),
    ];
    let out = run(3, 0, DpbClock::Hrd, &at_once(&list));
    assert!(out.clean(), "{:?}", out.faults);
    assert_eq!(
        out.pairs(),
        [(0, 1), (1, 2), (2, 3), (2, 3), (1, 2), (1, 2), (0, 1)]
    );
    // Une place de moins, et l'image courante ne tient plus.
    let out = run(2, 0, DpbClock::Hrd, &at_once(&list));
    assert_eq!(out.faults, [(2, 3), (3, 3)]);
    // À long terme, par les derniers bits du POC.
    let mut newest = hevc(33, &[]);
    newest.marking = Marking::Keep(vec![KeptRef {
        poc: 1,
        lsb_bits: Some(4),
    }]);
    let list = [irap(), hevc(17, &[0]), hevc(18, &[0, 17]), newest];
    assert_eq!(kept_hevc(&list), (1, 2));
    // Une image jamais montrée part dès qu'elle ne sert plus, quelle que soit sa sortie.
    let hidden = PictureRefs {
        shown: false,
        ..hevc(1, &[0])
    };
    let list = [(irap(), 0, 0), (hidden, 1, 99), (hevc(2, &[]), 2, 2)];
    assert_eq!(run(4, 0, DpbClock::Hrd, &list).pairs()[2], (0, 1));
}

fn kept_hevc(list: &[PictureRefs]) -> (u64, u64) {
    let out = run(8, 0, DpbClock::Hrd, &at_once(list));
    *out.pairs().last().unwrap()
}

#[test]
#[covers("HRD.DPB.01")]
fn hevc_dpb_above_16_not_simulated() {
    for clock in [DpbClock::Hrd, DpbClock::Order] {
        assert_eq!(Dpb::new(17, 1, clock).err(), Some(NoModel::DpbTooLarge));
        assert!(Dpb::new(16, 1, clock).is_ok());
    }
}

// ── Ce qui n'est pas jugé ─────────────────────────────────────────────────────

struct Feed {
    dpb: Dpb,
    out: Log,
    n: u32,
}

impl Feed {
    fn new(size: u32, max_refs: u32) -> Feed {
        Feed {
            dpb: Dpb::new(size, max_refs, DpbClock::Hrd).unwrap(),
            out: Log::default(),
            n: 0,
        }
    }

    fn push(&mut self, refs: &PictureRefs, access: bool, output: Option<i64>) {
        let p = DpbPicture {
            decode_idx: self.n,
            refs,
            removal: Some(i128::from(self.n) * HRD_UNITS),
            output: output.map(|t| i128::from(t) * HRD_UNITS),
            access,
        };
        self.dpb.push(&p, &mut self.out);
        self.n += 1;
    }

    fn skip(&mut self, why: UnjudgedWhy) {
        self.dpb.skip(why, self.n, &mut self.out);
        self.n += 1;
    }
}

#[test]
#[covers("HRD.DPB.01")]
fn loss_not_judged_until_rap() {
    let mut f = Feed::new(1, 4);
    f.push(&idr(), false, Some(0));
    f.skip(UnjudgedWhy::Loss);
    f.skip(UnjudgedWhy::Loss);
    // Trop de références, mais rien n'est sûr.
    for n in 1..5 {
        f.push(&sliding(n), false, Some(0));
    }
    assert_eq!(f.out.levels.len(), 2);
    // Point d'accès : le jugement reprend, d'un DPB vide.
    f.push(&sliding(5), true, Some(0));
    f.push(&sliding(6), false, Some(0));
    assert_eq!(f.out.faults, [(8, 2)]);
    assert_eq!(f.out.unjudged, [(UnjudgedWhy::Loss, 1)]);

    // Début sans point d'accès : dit une fois.
    let mut f = Feed::new(1, 4);
    f.push(&sliding(1), false, Some(0));
    f.push(&sliding(2), false, Some(0));
    f.push(&idr(), false, Some(0));
    assert_eq!(f.out.unjudged, [(UnjudgedWhy::BeforeAccess, 0)]);
    assert_eq!(f.out.levels, [0, 1]);
    // Un instant manque.
    f.push(&sliding(1), false, None);
    f.push(&idr(), false, Some(0));
    assert_eq!(f.out.unjudged[1..], [(UnjudgedWhy::NoSchedule, 3)]);
    assert_eq!(f.out.faults, []);
}

/// Après un départ sans IDR, des images à long terme inconnues ont pu exister : une opération qui les
/// vise rend le compte faux, jusqu'à une remise à zéro.
#[test]
#[covers("HRD.DPB.01")]
fn unknown_long_references_are_not_judged() {
    let mut f = Feed::new(4, 4);
    f.push(&sliding(1), true, Some(0));
    f.push(&ops(2, &[Mmco::DropShort(0)]), false, Some(0));
    assert!(f.out.clean());
    f.push(&ops(3, &[Mmco::DropLong(0)]), false, Some(0));
    f.push(&sliding(4), true, Some(0));
    assert_eq!(f.out.unjudged, [(UnjudgedWhy::UnknownRefs, 2)]);
    assert_eq!(f.out.levels.len(), 4);
    // Opération 5, puis des images à long terme connues.
    f.push(&ops(5, &[Mmco::DropAll]), false, Some(0));
    f.push(&ops(1, &[Mmco::ToLong(0, 0)]), false, Some(0));
    f.push(&ops(2, &[Mmco::DropLong(0)]), false, Some(0));
    assert_eq!(f.out.unjudged.len(), 1);
    assert_eq!(f.out.levels[4..], [0, 1, 1, 2, 1, 2]);
}

/// Des images qui ne sortent jamais : l'attente est bornée, et c'est dit.
#[test]
fn endless_waiting_is_bounded() {
    let mut f = Feed::new(16, 1);
    f.push(&idr(), true, Some(0));
    for n in 0..1_000 {
        f.push(&plain(1, n), false, Some(i64::MAX));
    }
    assert!(f.out.faults.len() < 100);
    assert_eq!(f.out.unjudged[0].0, UnjudgedWhy::Backlog);
    assert!(f.dpb.save().len() < 8_000);
}

#[test]
#[allow(clippy::many_single_char_names)]
fn hostile_dpb_never_panics() {
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut below = |n: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state % n
    };
    for round in 0..600 {
        let clocks = [DpbClock::Hrd, DpbClock::Stamps, DpbClock::Order];
        let clock = clocks[round % 3];
        let small = |v: u64| u32::try_from(v).unwrap();
        let mut dpb = Dpb::new(small(below(17)), small(below(300)), clock).unwrap();
        let mut out = Log::default();
        for decode_idx in 0..80 {
            let edge = [0, 1, 2, 15, 16, 65_535, 1 << 31, u32::MAX];
            let mut value = || edge[usize::try_from(below(8)).unwrap()];
            let (a, b, c, d) = (value(), value(), value(), value());
            let poc = i32::from_ne_bytes(c.to_ne_bytes());
            let kept = KeptRef {
                poc,
                lsb_bits: (a % 2 == 0).then_some(b.to_ne_bytes()[0]),
            };
            let list = vec![
                Mmco::DropShort(a),
                Mmco::ToLong(b, c),
                Mmco::DropLong(d),
                Mmco::MaxLong(b),
                Mmco::KeepLong(a),
            ];
            let marking = match below(8) {
                0 => Marking::Idr {
                    no_output_of_prior: a > 2,
                    long_term: b > 2,
                },
                1 => Marking::Irap {
                    no_output_of_prior: a > 2,
                },
                2 => Marking::Keep(vec![kept; 3]),
                3 => Marking::Unchanged,
                4 | 5 => Marking::Adaptive(list),
                _ => Marking::Sliding,
            };
            let refs = PictureRefs {
                poc,
                reference: below(4) > 0,
                bottom: [None, Some(false), Some(true)][usize::try_from(below(3)).unwrap()],
                second_field: below(3) == 0,
                frame_num: a,
                max_frame_num: b,
                missing: if below(9) == 0 { d } else { 0 },
                shown: below(5) > 0,
                marking,
            };
            let time = [i128::MIN / 8, 0, 1 << 60, i128::MAX / 8];
            let mut time = || Some(time[usize::try_from(below(4)).unwrap()]);
            let p = DpbPicture {
                decode_idx,
                refs: &refs,
                removal: time(),
                output: time(),
                access: true,
            };
            dpb.push(&p, &mut out);
        }
        assert!(Dpb::restore(&dpb.save()).is_some());
    }
}

#[test]
fn damaged_dpb_state_is_refused() {
    let mut f = Feed::new(4, 2);
    for n in 0..4 {
        f.push(&sliding(n), n == 0, Some(9));
    }
    let good = f.dpb.save();
    for n in 0..good.len() {
        assert!(Dpb::restore(&good[..n]).is_none());
        let mut bad = good.clone();
        bad[n] ^= 0x10;
        assert!(Dpb::restore(&bad).is_none());
    }
}

// ── Flux ──────────────────────────────────────────────────────────────────────

/// Instants de retrait et de sortie de chaque image codée, par entrée d'index.
type Times = Vec<Vec<(Option<i128>, Option<i128>)>>;

struct Report {
    out: Log,
    /// Entrées que le parcours n'a pas pu lire.
    unread: Vec<(usize, UnjudgedWhy)>,
    pictures: usize,
}

fn cut(codec: Codec, es: &[u8]) -> Vec<&[u8]> {
    let mut f = framer(codec);
    let mut out = Vec::new();
    f.push(es, &mut out);
    f.finish(&mut out);
    let at = |v: u64| usize::try_from(v).unwrap();
    out.iter().map(|b| &es[at(b.start)..at(b.end)]).collect()
}

/// Taille du DPB que la séquence déclare, ou que donne son niveau.
fn declared(f: &VideoFacts) -> u32 {
    ma_conform::dpb_pictures(f).unwrap()
}

/// DPB de tout un flux, à la taille que `size` donne à chaque séquence.
fn simulate(
    codec: Codec,
    es: &[u8],
    clock: DpbClock,
    times: Option<&Times>,
    size: &dyn Fn(&VideoFacts) -> u32,
) -> Report {
    let mut walker = RefsWalker::new(codec, &[]).unwrap();
    let mut sets: BTreeMap<(u8, u8), StoredParam<'_>> = BTreeMap::new();
    let mut serial = 0;
    let mut model: Option<((u32, u32), Dpb)> = None;
    let mut report = Report {
        out: Log::default(),
        unread: Vec::new(),
        pictures: 0,
    };
    let mut decode_idx = 0;
    for (n, au) in cut(codec, es).into_iter().enumerate() {
        let all: Vec<&[u8]> = units(codec, au).map(|(_, u)| u).collect();
        for (id, bytes) in param_set_ids(codec, &all).into_iter().zip(&all) {
            let Some((kind, id)) = id else { continue };
            serial += 1;
            let rank = match kind {
                ParamKind::Vps => 0,
                ParamKind::Sps => 1,
                _ => 2,
            };
            let set = StoredParam {
                kind,
                id,
                serial,
                dep: None,
                decode_idx: 0,
                offset: 0,
                bytes,
            };
            sets.insert((rank, id), set);
        }
        let pictures = match walker.next(au) {
            Ok(p) => p,
            Err(why) => {
                report.unread.push((n, why));
                if let Some((_, dpb)) = &mut model {
                    dpb.skip(why, decode_idx, &mut report.out);
                }
                decode_idx += 1;
                continue;
            }
        };
        for (k, refs) in pictures.iter().enumerate() {
            let starts = matches!(refs.marking, Marking::Idr { .. } | Marking::Irap { .. });
            if starts || model.is_none() {
                let before: Vec<_> = sets.values().copied().collect();
                let f = facts(codec, au, &before);
                let size = size(&f);
                let key = (size, f.references.max_ref_frames.map_or(0, u32::from));
                if model.as_ref().is_none_or(|(k, _)| *k != key) {
                    model = Some((key, Dpb::new(key.0, key.1, clock).unwrap()));
                }
            }
            let (removal, output) = times.map_or((None, None), |t| {
                t[n].get(k).copied().unwrap_or((None, None))
            });
            let p = DpbPicture {
                decode_idx,
                refs,
                removal,
                output,
                access: report.pictures == 0,
            };
            model.as_mut().unwrap().1.push(&p, &mut report.out);
            decode_idx += 1;
            report.pictures += 1;
        }
    }
    report
}

/// Flux de conformité UIT-T : aucun ne demande plus que le DPB qu'il déclare, ou que celui du niveau.
#[test]
#[covers("HRD.DPB.01")]
fn dpb_clean_conformance_streams() {
    for codec in [Codec::H264, Codec::Hevc] {
        let failures = for_each_public_stream(codec, false, |s| {
            let es = std::fs::read(public_file(&s.name)).unwrap();
            let r = simulate(codec, &es, DpbClock::Order, None, &declared);
            let mut out = Vec::new();
            if !r.out.faults.is_empty() {
                let some = &r.out.faults[..r.out.faults.len().min(4)];
                out.push(format!("{} : {some:?} sur {}", s.name, r.pictures));
            }
            // Tranches dans le désordre (ASO) : le découpeur ouvre une image à la tranche du macrobloc 0,
            // et la première après le changement ne l'a plus. Non jugé, et dit.
            let aso = s.name == "FM1_FT_E" && r.unread[0] == (201, UnjudgedWhy::Unreadable);
            if aso {
                return out;
            }
            if !r.unread.is_empty() || !r.out.unjudged.is_empty() {
                let some = &r.unread[..r.unread.len().min(4)];
                out.push(format!("{} : {some:?} {:?}", s.name, r.out.unjudged));
            }
            out
        });
        assert!(failures.is_empty(), "{failures:#?}");
    }
}

const SOUND: [&str; 22] = [
    "h264_1080i_mbaff",
    "h264_1080p_crop_top",
    "h264_360p_intra_refresh",
    "h264_576p_bt601",
    "h264_720p_closed",
    "h264_720p_high10",
    "h264_720p_nob",
    "h264_720p_recovery",
    "h264_hrd_cbr",
    "h264_hrd_vbr",
    "hevc_720p_main10",
    "hevc_720p_open_gop",
    "hevc_720p_open_gop_from_cra",
    "hevc_hdr10",
    "hevc_hlg14_sei",
    "hevc_hlg18",
    "hevc_hrd_vbr",
    "hevc_interlaced_fields",
    "hevc_interlaced_frames",
    "hevc_recovery",
    "ts204_h264",
    "h264_720p_unspecified",
];

fn codec_of(name: &str) -> Codec {
    if name.contains("hevc") {
        Codec::Hevc
    } else {
        Codec::H264
    }
}

/// DTS et PTS d'un TS, un paquet par entrée ; sans DTS, le PTS.
fn stamps(name: &str) -> Times {
    ffprobe_packets(&corpus_file(name))
        .iter()
        .map(|p| {
            let ticks = |t: i64| i128::from(t) * 300 * HRD_UNITS;
            vec![(p.dts.or(p.pts).map(ticks), p.pts.map(ticks))]
        })
        .collect()
}

#[test]
#[covers("HRD.DPB.01")]
fn dpb_clean_corpus() {
    for name in SOUND {
        let codec = codec_of(name);
        let es = ffmpeg_es(&corpus_file(name));
        for (clock, times) in [
            (DpbClock::Order, None),
            (DpbClock::Stamps, Some(stamps(name))),
        ] {
            let r = simulate(codec, &es, clock, times.as_ref(), &declared);
            assert!(r.unread.is_empty(), "{name} : {:?}", r.unread);
            assert!(r.out.clean(), "{name} {clock:?} : {:?}", r.out);
            assert!(r.pictures > 20 && r.out.levels.len() == 2 * r.pictures);
        }
    }
}

/// Le CPB n'a rien à dire ici : ses fautes ont leurs tests.
struct Quiet;
impl Sink for Quiet {
    fn level(&mut self, _: Buf, _: i64, _: u64) {}
    fn fault(&mut self, _: &'static EpisodeRule, _: u32, _: i64, _: i64) {}
    fn unjudged(&mut self, why: UnjudgedWhy, _: u32, _: i64) {
        panic!("{why:?}");
    }
}

/// Instants du HRD NAL d'un flux H.264 qui en déclare un.
fn hrd_times(name: &str, es: &[u8]) -> Times {
    let codec = Codec::H264;
    let all: Vec<&[u8]> = units(codec, es).map(|(_, u)| u).take(4).collect();
    let params: Vec<_> = param_set_ids(codec, &all)
        .into_iter()
        .zip(&all)
        .zip(0..)
        .filter_map(|((id, bytes), serial)| {
            let (kind, id) = id?;
            Some(StoredParam {
                kind,
                id,
                serial,
                dep: None,
                decode_idx: 0,
                offset: 0,
                bytes,
            })
        })
        .collect();
    let mut cx = ma_h264::Context::new();
    let sps = params.iter().find(|p| p.kind == ParamKind::Sps).unwrap();
    cx.parse(&ma_bits::rbsp(sps.bytes).data, true, &mut ma_bits::Fast);
    let vui = cx.sps(0).unwrap().vui.clone().unwrap();
    let (hrd, t) = (vui.nal_hrd.unwrap(), vui.timing.unwrap());
    let mut cpb = Cpb::new(CpbParams {
        test: HrdTest {
            nal: true,
            index: 0,
        },
        rate: hrd.rates[0],
        tick: Rational::reduced(t.num_units_in_tick.into(), t.time_scale.into()),
        delay_bits: hrd.cpb_removal_delay_length,
        low_delay: false,
    })
    .unwrap();
    let mut n = 0;
    let times: Times = cut(codec, es)
        .iter()
        .map(|au| {
            let aus = au_timings(codec, &params, au).unwrap();
            let of = |t: &ma_es::AuTiming| {
                n += 1;
                let au = HrdAu {
                    decode_idx: n,
                    nal_bits: u64::from(t.nal_bytes) * 8,
                    vcl_bits: u64::from(t.vcl_bytes) * 8,
                    buffering: t.buffering.as_ref(),
                    removal_delay: t.cpb_removal_delay,
                    output_delay: t.dpb_output_delay,
                    ..HrdAu::default()
                };
                let h = cpb.push(&au, &mut Quiet).unwrap();
                (Some(h.removal), h.output)
            };
            aus.iter().map(of).collect()
        })
        .collect();
    assert!(times.len() > 50, "{name}");
    times
}

/// Mêmes flux, aux instants du HRD ; une place de moins que ce qu'ils occupent, et l'erreur vient.
#[test]
#[covers("HRD.DPB.01")]
fn hrd_streams_fit_and_one_less_faults() {
    for name in ["h264_hrd_cbr", "h264_hrd_vbr"] {
        let es = ffmpeg_es(&corpus_file(name));
        let times = hrd_times(name, &es);
        let run = |size: &dyn Fn(&VideoFacts) -> u32| {
            simulate(Codec::H264, &es, DpbClock::Hrd, Some(&times), size).out
        };
        let out = run(&declared);
        assert!(out.clean(), "{name} : {:?}", out.faults);
        let peak = *out.levels.iter().max().unwrap();
        let out = run(&|_| u32::try_from(peak).unwrap() - 1);
        assert!(!out.faults.is_empty(), "{name}");
        let needed = i64::try_from(peak).unwrap();
        assert!(out.faults.iter().all(|f| f.1 == needed), "{name}");
    }
}

/// Images sorties dès leur retrait : il ne reste que les références, et la norme les borne à
/// `max_num_ref_frames` (H.264 §8.2.5.1). Une opération mal lue ou mal appliquée en laisserait trop.
#[test]
#[covers("HRD.DPB.01")]
fn references_stay_within_their_maximum() {
    let failures = for_each_public_stream(Codec::H264, false, |s| {
        let es = std::fs::read(public_file(&s.name)).unwrap();
        let entries = i128::try_from(cut(Codec::H264, &es).len()).unwrap();
        let times: Times = (0..entries)
            .map(|n| {
                [n, n]
                    .map(|t| (Some(t * HRD_UNITS), Some(t * HRD_UNITS)))
                    .to_vec()
            })
            .collect();
        let refs = |f: &VideoFacts| f.references.max_ref_frames.unwrap().into();
        let r = simulate(Codec::H264, &es, DpbClock::Hrd, Some(&times), &refs);
        let faults = r.out.faults.iter().take(4);
        faults.map(|f| format!("{} : {f:?}", s.name)).collect()
    });
    assert!(failures.is_empty(), "{failures:#?}");
}

fn facts(codec: Codec, au: &[u8], before: &[StoredParam<'_>]) -> VideoFacts {
    video_facts(codec, before, au, &ContainerHdr::default()).unwrap()
}
