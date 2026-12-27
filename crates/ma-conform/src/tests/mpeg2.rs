//! MPEG-2 et MPEG-1.

use ma_bits::BitWriter;

use super::*;

pub fn seq_header() -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(8, 0xB3);
    w.u(12, 720);
    w.u(12, 576);
    w.u(4, 2);
    w.u(4, 3);
    w.u(18, 10_000);
    w.u(1, 1);
    w.u(10, 112);
    w.u(3, 0);
    w.finish()
}

/// `low_delay` = 0. Profil et niveau, `chroma_format`, `frame_rate_extension_n`.
pub fn seq_ext(pl: u8, chroma: u8, fr_n: u8) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(8, 0xB5);
    w.u(4, 1);
    w.u(8, u64::from(pl));
    w.u(1, 0);
    w.u(2, u64::from(chroma));
    w.u(4, 0);
    w.u(12, 0);
    w.u(1, 1);
    w.u(8, 0);
    w.u(1, 0);
    w.u(2, u64::from(fr_n));
    w.u(5, 0);
    w.finish()
}

pub fn gop() -> Vec<u8> {
    vec![0xB8, 0x00, 0x08, 0x00, 0x40]
}

/// `picture_coding_type` : 1 I, 2 P, 3 B.
pub fn pic(tref: u16, kind: u8) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(8, 0);
    w.u(10, u64::from(tref));
    w.u(3, u64::from(kind));
    w.u(16, 0xFFFF);
    w.u(8, 0);
    w.finish()
}

/// `picture_structure` : 1 haut, 2 bas, 3 image ; `intra_dc_precision` ; `repeat_first_field`.
fn pic_ext_of(structure: u8, dc: u8, repeat: bool) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(8, 0xB5);
    w.u(4, 8);
    w.u(16, 0xFFFF);
    w.u(2, u64::from(dc));
    w.u(2, u64::from(structure));
    w.u(1, 0);
    w.u(1, 1);
    w.u(4, 0);
    w.u(1, u64::from(repeat));
    w.u(4, 0);
    w.finish()
}

pub fn pic_ext(structure: u8) -> Vec<u8> {
    pic_ext_of(structure, 0, false)
}

/// Image P entière.
pub fn predicted(repeat: bool) -> Au {
    vec![pic(1, 2), pic_ext_of(3, 0, repeat), slice()]
}

pub fn slice() -> Vec<u8> {
    vec![0x01, 0x13, 0xF8, 0x7D, 0x29]
}

const MP_ML: u8 = 0x48;
const SP_ML: u8 = 0x58;
const END: [u8; 1] = [0xB7];

fn start(pl: u8, chroma: u8) -> Au {
    let mut v = vec![seq_header(), seq_ext(pl, chroma, 0), gop()];
    v.extend([pic(0, 1), pic_ext(3), slice()]);
    v
}

/// Image I de tête, MP@ML.
pub fn intra() -> Au {
    start(MP_ML, 1)
}

fn after(au: Au) -> Vec<Finding> {
    run(Codec::Mpeg2, &[intra(), au])
}

#[covers("VCONF.ORDER.03")]
#[test]
fn mpeg2_missing_picture_extension() {
    let out = after(vec![pic(1, 2), slice()]);
    let f = only(&out, "vid-order-mpeg2-extension");
    params_error(f);
    assert_eq!((f.decode_idx, uint(f, "rank")), (1, 2));
    assert_eq!(text(f, "missing"), "picture_coding_extension");
    assert_eq!(text(f, "unit"), "slice");
    assert_eq!(text(f, "clause"), "H.262 §6.2.2");
    // Présente, mais pas aussitôt après l'en-tête.
    let out = after(vec![pic(1, 2), vec![0xB2, 0x41], pic_ext(3), slice()]);
    assert_eq!(
        text(only(&out, "vid-order-mpeg2-extension"), "unit"),
        "user_data"
    );
    // En-tête de séquence répété sans son extension.
    let out = after(vec![seq_header(), gop(), pic(1, 1), pic_ext(3), slice()]);
    let f = only(&out, "vid-order-mpeg2-extension");
    assert_eq!(
        (text(f, "missing"), text(f, "unit")),
        ("sequence_extension", "group_of_pictures_header")
    );

    assert_eq!(after(vec![pic(1, 2), pic_ext(3), slice()]), []);
    assert_eq!(after(intra()), []);
}

#[covers("VCONF.ORDER.03")]
#[test]
fn mpeg1_not_judged() {
    let mpeg1 = vec![seq_header(), gop(), pic(0, 1), slice()];
    let next = vec![pic(1, 2), slice()];
    assert_eq!(
        run(Codec::Mpeg2, &[mpeg1.clone(), next.clone(), mpeg1.clone()]),
        []
    );
    // Ses faits : non jugé, et dit.
    let mut cx = ma_mpeg2v::Context::new();
    cx.parse(&seq_header(), true, &mut ma_bits::Fast);
    let facts = ma_mpeg2v::facts(cx.sequence().unwrap());
    let seq = Sequence {
        index: 0,
        first: 0,
        last: 1,
    };
    let mut out = Vec::new();
    checker(Codec::Mpeg2).sequence(&seq, &facts, &mut out);
    let f = only(&out, "vid-profile-unjudged");
    assert_eq!((text(f, "reason"), f.severity), ("mpeg1", Severity::Info));
}

#[covers("VCONF.ORDER.03")]
#[test]
fn mpeg2_sequence_header_misplaced() {
    let pic_i = || vec![pic(1, 1), pic_ext(3), slice()];
    let head = || vec![seq_header(), seq_ext(MP_ML, 1, 0)];
    let reason = |out: &[Finding]| text(only(out, "vid-order-mpeg2-sequence"), "reason").to_owned();
    let out = after([vec![gop()], head(), pic_i()].concat());
    assert_eq!(reason(&out), "gop_first");
    let mut end = intra();
    end.push(END.to_vec());
    let out = run(Codec::Mpeg2, &[end.clone(), pic_i(), pic_i()]);
    assert_eq!((reason(&out), out[0].decode_idx), ("after_end".into(), 1));
    assert_eq!(run(Codec::Mpeg2, &[end, intra()]), []);

    // Paire de trames : l'en-tête ne se répète pas avant la 2de.
    let field = |tref, s| vec![pic(tref, 2), pic_ext(s), slice()];
    let out = after([field(1, 1), head(), field(1, 2)].concat());
    assert_eq!(reason(&out), "second_field");
    assert_eq!(
        after([field(1, 1), field(1, 2), head(), field(2, 1), field(2, 2)].concat()),
        []
    );
}

/// Trames intra, un GOP par image (`temporal_reference` toujours 0) : une trame orpheline, au
/// début de la capture ou après une perte, ne décale pas l'appariement.
#[test]
fn orphan_field_does_not_shift_pairs() {
    let field = |s| vec![pic(0, 1), pic_ext(s), slice()];
    let head = || vec![seq_header(), seq_ext(MP_ML, 1, 0)];
    for gops in [false, true] {
        let f = || {
            let g = if gops { vec![gop()] } else { vec![] };
            [head(), g, field(1), field(2)].concat()
        };
        assert_eq!(run(Codec::Mpeg2, &[field(2), f(), f(), f()]), []);
        // La capture garde l'en-tête, pas la 1re trame.
        let orphan = [head(), field(2)].concat();
        assert_eq!(run(Codec::Mpeg2, &[orphan.clone(), f(), f(), f()]), []);
        let mut c = checker(Codec::Mpeg2);
        let mut out = Vec::new();
        for (i, (e, lost)) in (0..).zip([(f(), false), (orphan, true), (f(), false), (f(), false)])
        {
            feed(&mut c, i, &annex_b(&e), lost, &mut out);
        }
        assert_eq!(out, []);
        // Le cadrage retrouvé, la faute se voit.
        let split = [head(), field(1), head(), field(2)].concat();
        assert_eq!(
            text(
                only(
                    &run(Codec::Mpeg2, &[field(2), f(), split]),
                    "vid-order-mpeg2-sequence"
                ),
                "reason"
            ),
            "second_field"
        );
    }
}

/// L'image qui suit un en-tête de séquence est I ou P (§6.1.1.6).
#[covers("VCONF.ORDER.03")]
#[test]
fn b_picture_after_sequence_header() {
    let head = vec![seq_header(), seq_ext(MP_ML, 1, 0)];
    let of = |kind| after([head.clone(), vec![pic(1, kind), pic_ext(3), slice()]].concat());
    let out = of(3);
    let f = only(&out, "vid-order-mpeg2-sequence");
    assert_eq!(
        (text(f, "reason"), text(f, "clause")),
        ("b_picture", "H.262 §6.1.1.6")
    );
    assert_eq!(of(2), []);
}

/// Une perte a emporté l'en-tête de l'image I, pas celui de la séquence : l'image B qui suit (GOP ouvert)
/// n'est pas celle qui devait suivre cet en-tête, et celle d'après n'est pas « après une fin de séquence ».
#[covers("VCONF.ORDER.03")]
#[test]
fn lost_picture_header_is_not_a_fault() {
    let b = vec![pic(1, 3), pic_ext(3), slice()];
    for lost in [
        vec![seq_header(), seq_ext(MP_ML, 1, 0), slice()],
        vec![slice(), vec![0xB7]],
    ] {
        let mut c = checker(Codec::Mpeg2);
        let mut out = Vec::new();
        for (i, (e, hurt)) in (0..).zip([
            (intra(), false),
            (b.clone(), false),
            (lost, true),
            (b.clone(), false),
        ]) {
            feed(&mut c, i, &annex_b(&e), hurt, &mut out);
        }
        assert_eq!(out, []);
    }
}

#[covers("VCONF.PROFILE.01")]
#[test]
fn mpeg2_tools() {
    let b = || vec![pic(1, 3), pic_ext(3), slice()];
    let of = |entries: &[Au]| {
        run(Codec::Mpeg2, entries)
            .iter()
            .map(|f| {
                assert_eq!(f.rule.def.id, "vid-profile-tool");
                format!("{} {}", text(f, "tool"), text(f, "profile"))
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(of(&[start(SP_ML, 1), b()]), ["b_pictures Simple"]);
    assert_eq!(of(&[intra(), b()]), Vec::<String>::new());
    assert_eq!(of(&[start(MP_ML, 2)]), ["chroma Main"]);
    assert_eq!(of(&[start(0x85, 2)]), Vec::<String>::new());
    let dc = |pl| {
        [
            start(pl, 1),
            vec![pic(1, 2), pic_ext_of(3, 3, false), slice()],
        ]
    };
    assert_eq!(of(&dc(MP_ML)), ["intra_dc_precision Main"]);
    assert_eq!(of(&dc(0x85)), Vec::<String>::new());
    let ext = vec![
        seq_header(),
        seq_ext(MP_ML, 1, 1),
        pic(0, 1),
        pic_ext(3),
        slice(),
    ];
    assert_eq!(of(&[ext]), ["frame_rate_extension Main"]);
    // repeat_first_field : admis à 25 Hz entrelacé, pas à 24 Hz (table 8-7).
    let repeat = |code: u8| {
        let mut au = intra();
        au[0][4] = 0x20 | code;
        au[4] = pic_ext_of(3, 0, true);
        of(&[au])
    };
    assert_eq!(repeat(3), Vec::<String>::new());
    assert_eq!(repeat(2), ["repeat_first_field Main"]);
    let out = run(Codec::Mpeg2, &[start(0x38, 1)]);
    let f = only(&out, "vid-profile-unjudged");
    assert_eq!(
        (text(f, "reason"), text(f, "profile")),
        ("scope", "SNR Scalable")
    );
}
