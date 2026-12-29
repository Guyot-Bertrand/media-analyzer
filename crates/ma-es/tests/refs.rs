//! Références des images ([`RefsWalker`]), sur des octets construits.

use ma_bits::{BitWriter, escape};
use ma_core::{Codec, KeptRef, Marking, Mmco, PictureRefs, UnjudgedWhy};
use ma_es::RefsWalker;
use ma_trace::covers;

fn nal(header: &[u8], mut w: BitWriter) -> Vec<u8> {
    w.u(1, 1);
    let mut v = vec![0, 0, 0, 1];
    v.extend(header);
    v.extend(escape(&w.finish()));
    v
}

// ── H.264 ────────────────────────────────────────────────────────────────────

/// SPS Main de `width` macroblocs, `MaxFrameNum` 16, POC de type 2.
fn avc_sps(header: u8, id: u32, width: u32, frames_only: bool, gaps: bool) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(24, 0x4D_0028);
    w.ue(id);
    w.ue(0);
    w.ue(2);
    w.ue(4);
    w.u(1, u64::from(gaps));
    w.ue(width - 1);
    w.ue(8);
    w.u(1, u64::from(frames_only));
    if !frames_only {
        w.u(1, 0);
    }
    w.u(3, 0b100);
    nal(&[header], w)
}

fn avc_pps(id: u32, sps: u32) -> Vec<u8> {
    pps_with(id, sps, false)
}

fn pps_with(id: u32, sps: u32, redundant: bool) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.ue(id);
    w.ue(sps);
    w.u(2, 0);
    w.ue(0);
    w.ue(0);
    w.ue(0);
    w.u(3, 0);
    w.se(0);
    w.se(0);
    w.se(0);
    w.u(3, u64::from(redundant));
    nal(&[0x68], w)
}

#[allow(clippy::option_option)]
#[derive(Clone, Copy, Default)]
struct Avc {
    idr: bool,
    reference: bool,
    frame_num: u64,
    /// SPS entrelacé : trame, ou champ (vrai : bas).
    field: Option<Option<bool>>,
    /// Opérations codées, chacune suivie de ses arguments, sans la fin.
    ops: &'static [u32],
    first_mb: u32,
    /// `redundant_pic_cnt`, si le PPS l'annonce.
    redundant: Option<u32>,
}

fn avc(s: Avc) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.ue(s.first_mb);
    w.ue(7);
    w.ue(0);
    w.u(4, s.frame_num);
    if let Some(field) = s.field {
        w.u(1, u64::from(field.is_some()));
        if let Some(bottom) = field {
            w.u(1, u64::from(bottom));
        }
    }
    if s.idr {
        w.ue(0);
    }
    if let Some(n) = s.redundant {
        w.ue(n);
    }
    if s.idr {
        w.u(2, 0);
    } else if s.reference {
        w.u(1, u64::from(!s.ops.is_empty()));
        if !s.ops.is_empty() {
            for &v in s.ops {
                w.ue(v);
            }
            w.ue(0);
        }
    }
    w.se(0);
    w.u(24, 0x5A_5A5A);
    let ty = if s.idr { 5 } else { 1 };
    nal(&[u8::from(s.reference) << 5 | ty], w)
}

fn frame(frame_num: u64) -> Avc {
    Avc {
        reference: true,
        frame_num,
        ..Avc::default()
    }
}

fn idr() -> Vec<u8> {
    avc(Avc {
        idr: true,
        ..frame(0)
    })
}

fn sets(frames_only: bool, gaps: bool) -> Vec<u8> {
    [avc_sps(0x67, 0, 11, frames_only, gaps), avc_pps(0, 0)].concat()
}

fn walk(codec: Codec, entries: &[Vec<u8>]) -> Vec<Result<Vec<PictureRefs>, UnjudgedWhy>> {
    let mut w = RefsWalker::new(codec, &[]).unwrap();
    entries.iter().map(|e| w.next(e)).collect()
}

fn one(r: &Result<Vec<PictureRefs>, UnjudgedWhy>) -> &PictureRefs {
    match r.as_deref() {
        Ok([p]) => p,
        r => panic!("{r:?}"),
    }
}

#[test]
#[covers("HRD.DPB.01")]
fn markings_and_numbers_are_read() {
    let got = walk(
        Codec::H264,
        &[
            [sets(true, false), idr()].concat(),
            avc(frame(1)),
            avc(Avc {
                ops: &[1, 0, 6, 2],
                ..frame(2)
            }),
            avc(Avc {
                reference: false,
                ..frame(3)
            }),
            // Opération 5 : son POC vaut 0, et la suivante repart de `frame_num` 1.
            avc(Avc {
                ops: &[5],
                ..frame(3)
            }),
            avc(frame(1)),
        ],
    );
    let p: Vec<_> = got.iter().map(one).collect();
    let markings: Vec<_> = p.iter().map(|p| p.marking.clone()).collect();
    assert_eq!(
        markings,
        [
            Marking::Idr {
                no_output_of_prior: false,
                long_term: false
            },
            Marking::Sliding,
            Marking::Adaptive(vec![Mmco::DropShort(0), Mmco::KeepLong(2)]),
            Marking::Unchanged,
            Marking::Adaptive(vec![Mmco::DropAll]),
            Marking::Sliding,
        ]
    );
    let pocs: Vec<_> = p.iter().map(|p| p.poc).collect();
    assert_eq!(pocs, [0, 2, 4, 5, 0, 2]);
    let numbers: Vec<_> = p.iter().map(|p| (p.frame_num, p.reference)).collect();
    let expected = [
        (0, true),
        (1, true),
        (2, true),
        (3, false),
        (3, true),
        (1, true),
    ];
    assert_eq!(numbers, expected);
    assert!(p.iter().all(|p| p.missing == 0 && p.max_frame_num == 16));
}

#[test]
#[covers("HRD.DPB.01")]
fn field_pairs_follow_the_definition() {
    let field = |bottom, reference, frame_num| {
        avc(Avc {
            field: Some(Some(bottom)),
            reference,
            ..frame(frame_num)
        })
    };
    let first = avc(Avc {
        idr: true,
        field: Some(Some(false)),
        ..frame(0)
    });
    let got = walk(
        Codec::H264,
        &[
            // Une IDR et un champ P : une paire, en une entrée.
            [sets(false, false), first, field(true, true, 0)].concat(),
            // Paire en deux entrées ; puis deux champs de même parité ; puis un `frame_num` différent.
            field(true, true, 1),
            field(false, true, 1),
            field(false, false, 2),
            field(false, false, 2),
            field(true, true, 2),
            field(true, true, 3),
            field(false, true, 4),
            avc(Avc {
                field: Some(None),
                ..frame(5)
            }),
        ],
    );
    let pairs: Vec<Vec<_>> = got
        .iter()
        .map(|r| {
            let of = |p: &PictureRefs| (p.bottom, p.second_field);
            r.as_ref().unwrap().iter().map(of).collect()
        })
        .collect();
    let (top, bottom) = (Some(false), Some(true));
    assert_eq!(
        pairs,
        [
            vec![(top, false), (bottom, true)],
            vec![(bottom, false)],
            vec![(top, true)],
            vec![(top, false)],
            vec![(top, false)],
            vec![(bottom, true)],
            vec![(bottom, false)],
            vec![(top, false)],
            vec![(None, false)],
        ]
    );
}

/// Opération 5 dans un champ : il n'est pas un second champ (§3.37), mais le suivant peut le compléter,
/// et porte alors `frame_num` 0 (§7.4.3).
#[test]
#[covers("HRD.DPB.01")]
fn field_reset_opens_a_new_frame() {
    let field = |bottom, frame_num, ops| {
        avc(Avc {
            field: Some(Some(bottom)),
            ops,
            ..frame(frame_num)
        })
    };
    let first = avc(Avc {
        idr: true,
        field: Some(Some(false)),
        ..frame(0)
    });
    let got = walk(
        Codec::H264,
        &[
            [sets(false, false), first].concat(),
            field(true, 0, &[5]),
            field(false, 0, &[]),
        ],
    );
    let second: Vec<_> = got.iter().map(|r| one(r).second_field).collect();
    assert_eq!(second, [false, false, true]);
}

/// Un saut de `frame_num` : des images « non existantes » si le flux l'admet, sinon une perte, dite
/// jusqu'à une remise à zéro ou un nouveau départ.
#[test]
#[covers("HRD.DPB.01")]
fn frame_num_gaps() {
    let after = |gaps| {
        vec![
            [sets(true, gaps), idr()].concat(),
            avc(frame(4)),
            avc(Avc {
                reference: false,
                ..frame(7)
            }),
            avc(frame(7)),
            // Le compteur boucle à 16.
            avc(frame(1)),
            idr(),
            avc(frame(1)),
        ]
    };
    let missing: Vec<_> = walk(Codec::H264, &after(true))
        .iter()
        .map(|r| one(r).missing)
        .collect();
    assert_eq!(missing, [0, 3, 2, 0, 9, 0, 0]);
    let got = walk(Codec::H264, &after(false));
    assert!(got[1..5].iter().all(|r| *r == Err(UnjudgedWhy::Loss)));
    assert!(got[0].is_ok() && got[5].is_ok() && got[6].is_ok());

    let mut w = RefsWalker::new(Codec::H264, &[]).unwrap();
    for e in &after(false)[..2] {
        let _ = w.next(e);
    }
    w.restart();
    assert_eq!(one(&w.next(&avc(frame(9)))).missing, 0);
    assert_eq!(w.next(&avc(frame(11))), Err(UnjudgedWhy::Loss));
    assert_eq!(w.next(&avc(frame(12))), Err(UnjudgedWhy::Loss));
}

#[test]
fn unreadable_pictures_stop_the_walk() {
    let none = Err(UnjudgedWhy::Unreadable);
    let got = walk(Codec::H264, &[idr(), [sets(true, false), idr()].concat()]);
    assert!(got[0] == none && got[1].is_ok());
    let cut = avc(frame(1))[..6].to_vec();
    let got = walk(
        Codec::H264,
        &[
            [sets(true, false), idr()].concat(),
            cut,
            avc(frame(2)),
            vec![],
            idr(),
        ],
    );
    assert!(got[1..4].iter().all(|r| *r == none) && got[4].is_ok());
    assert!(RefsWalker::new(Codec::Mpeg2, &[]).is_none());
}

/// Une image codée redondante (`redundant_pic_cnt` > 0) ne se décode pas : elle n'est pas une image de
/// plus (H.264 §C.2.2), dans l'entrée de la primaire ou dans la sienne.
#[test]
#[covers("HRD.DPB.01")]
fn redundant_pictures_are_not_pictures() {
    let coded = |frame_num, first_mb, redundant| {
        avc(Avc {
            ops: &[1, 0],
            first_mb,
            redundant: Some(redundant),
            ..frame(frame_num)
        })
    };
    let first = avc(Avc {
        idr: true,
        redundant: Some(0),
        ..frame(0)
    });
    let sets = [avc_sps(0x67, 0, 11, true, false), pps_with(0, 0, true)].concat();
    let start = [sets, first].concat();
    let got = walk(
        Codec::H264,
        &[
            start.clone(),
            [coded(1, 0, 0), coded(1, 0, 1), coded(1, 9, 1)].concat(),
            coded(2, 0, 0),
            [coded(2, 0, 1), coded(2, 9, 1)].concat(),
            coded(2, 0, 2),
            coded(3, 0, 0),
        ],
    );
    let counts: Vec<_> = got.iter().map(|r| r.as_ref().unwrap().len()).collect();
    assert_eq!(counts, [1, 1, 1, 0, 0, 1]);
    // Le début de la primaire manque : sa copie ne la remplace pas.
    let cut = [coded(1, 9, 0), coded(1, 0, 1)].concat();
    let got = walk(Codec::H264, &[start.clone(), cut]);
    assert_eq!(got[1], Err(UnjudgedWhy::Unreadable));
    // Fin d'une image d'avant, puis une image entière : elle compte, même si cette fin est illisible
    // (macrobloc 9, `slice_type` 20).
    let unreadable = vec![0, 0, 0, 1, 0x21, 0x14, 0x15, 0xFF, 0xFF];
    for tail in [coded(1, 9, 0), unreadable] {
        let entry = [tail, coded(1, 0, 0)].concat();
        assert!(walk(Codec::H264, &[start.clone(), entry])[1].is_ok());
    }
}

/// Départ sur une image qui n'est pas une référence : la suivante porte le même `frame_num`, sans saut.
#[test]
#[covers("HRD.DPB.01")]
fn start_on_a_picture_that_is_no_reference() {
    let b = |frame_num| {
        avc(Avc {
            reference: false,
            ..frame(frame_num)
        })
    };
    for gaps in [false, true] {
        let first = [sets(true, gaps), b(5)].concat();
        let got = walk(Codec::H264, &[first, b(5), avc(frame(5)), avc(frame(6))]);
        assert!(got.iter().all(|r| one(r).missing == 0));
        let first = [sets(true, gaps), b(0)].concat();
        let got = walk(Codec::H264, &[first, avc(frame(0)), avc(frame(1))]);
        assert!(got.iter().all(|r| one(r).missing == 0));
    }
    // Une référence manque vraiment.
    let first = [sets(true, false), b(5)].concat();
    let got = walk(Codec::H264, &[first, avc(frame(6))]);
    assert_eq!(got[1], Err(UnjudgedWhy::Loss));
}

/// Un SPS d'une autre couche (NAL 15), et un PPS de même identifiant que celui de la base qui le cite.
#[test]
#[covers("HRD.DPB.01")]
fn layer_pps_does_not_replace_base() {
    let layer = [avc_sps(0x6F, 1, 11, true, false), avc_pps(0, 1)].concat();
    let start = [sets(true, false), layer, idr()].concat();
    assert!(
        walk(Codec::H264, &[start, avc(frame(1))])
            .iter()
            .all(Result::is_ok)
    );
    // Sans SPS de couche, c'est un SPS perdu : rien n'est sûr.
    let lost = [sets(true, false), avc_pps(0, 1), idr()].concat();
    let got = walk(Codec::H264, &[lost, avc(frame(1))]);
    assert!(got.iter().all(|r| *r == Err(UnjudgedWhy::Unreadable)));
}

/// Une IDR d'un autre format vide le DPB, quel que soit son drapeau (§C.4.4).
#[test]
#[covers("HRD.DPB.01")]
fn new_format_drops_prior_pictures() {
    let wide = [avc_sps(0x67, 0, 12, true, false), avc_pps(0, 0)].concat();
    let got = walk(
        Codec::H264,
        &[
            [sets(true, false), idr()].concat(),
            [sets(true, false), idr()].concat(),
            [wide, idr()].concat(),
        ],
    );
    let dropped: Vec<_> = got
        .iter()
        .map(|r| match one(r).marking {
            Marking::Idr {
                no_output_of_prior, ..
            } => no_output_of_prior,
            ref m => panic!("{m:?}"),
        })
        .collect();
    assert_eq!(dropped, [false, false, true]);
}

// ── HEVC ─────────────────────────────────────────────────────────────────────

/// SPS Main 64 × 64, POC sur 4 bits, DPB de 5 images, images à long terme ; PPS 0.
fn hevc_sets() -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(4, 0);
    w.u(3, 0);
    w.u(1, 1);
    w.u(8, 1);
    w.u(32, 0x6000_0000);
    w.u(48, 0x9000_0000_0000);
    w.u(8, 93);
    w.ue(0);
    w.ue(1);
    w.ue(64);
    w.ue(64);
    w.u(1, 0);
    w.ue(0);
    w.ue(0);
    w.ue(0); // log2_max_pic_order_cnt_lsb_minus4
    w.u(1, 1);
    w.ue(4); // sps_max_dec_pic_buffering_minus1
    w.ue(2);
    w.ue(0);
    w.ue(0);
    w.ue(1);
    w.ue(0);
    w.ue(1);
    w.ue(0);
    w.ue(0);
    w.u(4, 0);
    w.ue(0); // num_short_term_ref_pic_sets
    w.u(1, 1); // long_term_ref_pics_present_flag
    w.ue(0);
    w.u(4, 0);
    let mut p = BitWriter::new();
    p.ue(0);
    p.ue(0);
    p.u(7, 0);
    p.ue(0);
    p.ue(0);
    p.se(0);
    p.u(3, 0);
    p.se(0);
    p.se(0);
    p.u(6, 0);
    p.u(4, 0);
    p.ue(0);
    p.u(2, 0);
    [nal(&[0x42, 1], w), nal(&[0x44, 1], p)].concat()
}

/// Segment I de type `ty` ; références : écarts négatifs, puis (LSB, `delta_poc_msb_cycle_lt`).
fn hevc(ty: u8, no_output: bool, lsb: u64, short: &[u32], long: &[(u64, Option<u32>)]) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(1, 1);
    if ty >= 16 {
        w.u(1, u64::from(no_output));
    }
    w.ue(0);
    w.ue(2);
    if !matches!(ty, 19 | 20) {
        w.u(4, lsb);
        w.u(1, 0);
        w.ue(u32::try_from(short.len()).unwrap());
        w.ue(0);
        for d in short {
            w.ue(d - 1);
            w.u(1, 1);
        }
        w.ue(u32::try_from(long.len()).unwrap());
        for (lsb, cycle) in long {
            w.u(4, *lsb);
            w.u(1, 1);
            w.u(1, u64::from(cycle.is_some()));
            if let Some(c) = cycle {
                w.ue(*c);
            }
        }
    }
    w.se(0);
    w.u(1, 0);
    nal(&[ty << 1, 1], w)
}

#[test]
#[covers("HRD.DPB.01")]
fn hevc_reference_sets_are_read() {
    const CRA: u8 = 21;
    let end = vec![0, 0, 0, 1, 36 << 1, 1];
    let got = walk(
        Codec::Hevc,
        &[
            [hevc_sets(), hevc(CRA, false, 3, &[], &[])].concat(),
            hevc(9, false, 2, &[2], &[]),
            hevc(1, false, 4, &[1], &[]),
            hevc(1, false, 11, &[7, 1], &[]),
            // POC 18 : à long terme, 4 bits seuls, puis POC entier 18 − 1 × 16 − 2 + 3.
            hevc(1, false, 2, &[7], &[(4, None), (3, Some(1))]),
            hevc(CRA, true, 5, &[], &[]),
            [hevc(8, false, 4, &[], &[]), end.clone()].concat(),
            hevc(CRA, false, 6, &[], &[]),
            hevc(8, false, 5, &[], &[]),
            hevc(19, true, 0, &[], &[]),
            hevc(19, false, 0, &[], &[]),
        ],
    );
    let p: Vec<_> = got.iter().map(one).collect();
    let irap = |no_output_of_prior| Marking::Irap { no_output_of_prior };
    let poc = |poc| KeptRef {
        poc,
        lsb_bits: None,
    };
    let markings: Vec<_> = p.iter().map(|p| p.marking.clone()).collect();
    assert_eq!(
        markings,
        [
            irap(true),
            Marking::Keep(vec![poc(0)]),
            Marking::Keep(vec![poc(3)]),
            Marking::Keep(vec![poc(4), poc(3)]),
            Marking::Keep(vec![
                poc(11),
                KeptRef {
                    poc: 4,
                    lsb_bits: Some(4)
                },
                poc(3)
            ]),
            // CRA en cours de séquence : une image comme les autres.
            Marking::Keep(vec![]),
            Marking::Keep(vec![]),
            // Après une fin de séquence : elle recommence, et le POC avec elle.
            irap(true),
            Marking::Keep(vec![]),
            irap(true),
            irap(false),
        ]
    );
    let pocs: Vec<_> = p.iter().map(|p| p.poc).collect();
    assert_eq!(pocs, [3, 2, 4, 11, 18, 21, 20, 6, 5, 0, 0]);
    // RASL d'une CRA qui ouvre la séquence : jamais montrées.
    let shown: Vec<_> = p.iter().map(|p| p.shown).collect();
    let expected = [
        true, false, true, true, true, true, true, true, false, true, true,
    ];
    assert_eq!(shown, expected);
    assert!(p.iter().all(|p| p.reference));
}

/// Unités d'une autre couche (MV-HEVC, SHVC), jeux de paramètres et fins de séquence compris : la couche
/// de base seule compte.
#[test]
#[covers("HRD.DPB.01")]
fn hevc_layers_are_ignored() {
    const CRA: u8 = 21;
    // Second octet : `nuh_layer_id` = 1.
    let layer = |mut unit: Vec<u8>| {
        unit[5] |= 8;
        unit
    };
    let junk = |ty: u8| layer(vec![0, 0, 0, 1, ty << 1, 1, 0xFF, 0x5A, 0x80]);
    let end = |ty: u8| layer(vec![0, 0, 0, 1, ty << 1, 1]);
    let cra = |lsb| hevc(CRA, false, lsb, &[], &[]);
    let got = walk(
        Codec::Hevc,
        &[
            [hevc_sets(), junk(33), junk(34), cra(3), layer(cra(3))].concat(),
            [hevc(1, false, 4, &[1], &[]), junk(1), end(36), end(37)].concat(),
            [cra(5), layer(cra(5))].concat(),
            layer(cra(6)),
            hevc(1, false, 7, &[2], &[]),
            vec![0, 0, 0, 1, 36 << 1, 1],
        ],
    );
    let counts: Vec<_> = got[..5].iter().map(|r| r.as_ref().map(Vec::len)).collect();
    assert_eq!(counts, [Ok(1), Ok(1), Ok(1), Ok(0), Ok(1)]);
    // Ni POC ni séquence repartis à cause de l'autre couche.
    assert_eq!(one(&got[2]).marking, Marking::Keep(vec![]));
    assert_eq!([2, 4].map(|n| one(&got[n]).poc), [5, 7]);
    assert_eq!(got[5], Err(UnjudgedWhy::Unreadable));
}

/// Une fin de séquence avant la première image ne vaut que pour elle.
#[test]
#[covers("HRD.DPB.01")]
fn hevc_end_before_the_first_picture() {
    let end = vec![0, 0, 0, 1, 36 << 1, 1];
    let cra = |lsb| hevc(21, false, lsb, &[], &[]);
    let got = walk(Codec::Hevc, &[[end, hevc_sets(), cra(3)].concat(), cra(5)]);
    let irap = Marking::Irap {
        no_output_of_prior: true,
    };
    let markings = got.iter().map(|r| one(r).marking.clone());
    assert_eq!(markings.collect::<Vec<_>>(), [irap, Marking::Keep(vec![])]);
}
