//! SEI fabriquées : point de reprise, données utilisateur (sous-titres, AFD), horodatage, règle
//! de taille.

use super::*;
use crate::SeiInfo;
use ma_core::Timecode;

/// Valeur codée par octets 0xFF cumulés.
fn ff(v: usize) -> Vec<u8> {
    let mut out = vec![0xFF; v / 255];
    out.push(u8::try_from(v % 255).unwrap());
    out
}

/// NAL SEI non échappée : messages (type, charge), puis `rbsp_trailing_bits`.
pub(super) fn sei_nal(msgs: &[(usize, Vec<u8>)]) -> Vec<u8> {
    let mut v = vec![0x06];
    for (t, p) in msgs {
        v.extend(ff(*t));
        v.extend(ff(p.len()));
        v.extend(p);
    }
    v.push(0x80);
    v
}

/// `recovery_point` ; `finish` ajoute `bit_equal_to_one` et les `bit_equal_to_zero`.
pub(super) fn recovery(cnt: u32) -> Vec<u8> {
    recovery_link(cnt, false)
}

/// Point de reprise avec `broken_link_flag`.
pub(super) fn recovery_link(cnt: u32, broken_link: bool) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.ue(cnt);
    w.u(1, 1);
    w.u(1, u64::from(broken_link));
    w.u(2, 0);
    w.finish()
}

/// Charge T.35 « GA94 » des tests de `ma-es` (sous-titres CEA-708).
pub(super) fn ga94() -> Vec<u8> {
    let mut v = vec![0xB5, 0x00, 0x31];
    v.extend(b"GA94");
    v.extend([0x03, 0x42, 0xFF, 0xFC, 0x00, 0x00, 0xFC, 0x80, 0x80]);
    v
}

/// SPS avec VUI : temps, HRD NAL (longueurs de 24 bits), `pic_struct_present_flag`.
pub(super) fn hinted_sps() -> SpsB {
    SpsB {
        vui: Some(VuiB {
            timing: Some((1, 50, true)),
            nal_hrd: Some(HrdB::default()),
            pic_struct: true,
            ..VuiB::default()
        }),
        ..high()
    }
}

/// `pic_timing` pour `hinted_sps` : délais, `pic_struct` 0, un horodatage 10:20:30, image 12.
pub(super) fn pic_timing(full: bool) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(24, 100);
    w.u(24, 200);
    w.u(4, 0);
    w.u(1, 1);
    w.u(2, 0);
    w.u(1, 0);
    w.u(5, 0);
    w.u(1, u64::from(full));
    w.u(1, 0);
    w.u(1, 0);
    w.u(8, 12);
    if full {
        w.u(6, 30);
        w.u(6, 20);
        w.u(5, 10);
    } else {
        w.u(1, 1);
        w.u(6, 30);
        w.u(1, 1);
        w.u(6, 20);
        w.u(1, 1);
        w.u(5, 10);
    }
    w.u(24, 0x00FF_FFFB); // time_offset = −5
    w.finish()
}

fn buffering_period() -> Vec<u8> {
    let mut w = BitWriter::new();
    w.ue(0);
    w.u(24, 1000);
    w.u(24, 2000);
    w.finish()
}

fn info(p: &Parsed) -> SeiInfo {
    match &p.unit {
        Unit::Sei(i) => *i,
        u => panic!("pas une SEI : {u:?}"),
    }
}

/// Lit `nal` dans les deux modes ; vérifie que les feuilles couvrent l'unité.
fn read(ctx: &Context, nal: &[u8]) -> (Parsed, Vec<SyntaxNode>) {
    let (p, nodes, _) = both(ctx, nal, true);
    let bits: u64 = nodes
        .iter()
        .filter(|n| n.value.is_some())
        .map(|n| n.bit_len)
        .sum();
    if p.end == End::Complete {
        assert_eq!(bits, 8 * nal.len() as u64);
    }
    (p, nodes)
}

#[test]
fn sei_recovery_point_keeps_broken_link() {
    for flag in [false, true] {
        let nal = sei_nal(&[(6, recovery_link(2, flag))]);
        let (p, _) = read(&Context::new(), &nal);
        assert_eq!(info(&p).recovery_frame_cnt, Some(2));
        assert_eq!(info(&p).recovery_broken_link, flag);
    }
}

#[ma_trace::covers("SYN.TREE.02")]
#[test]
fn sei_recovery_point_and_captions() {
    let nal = sei_nal(&[(6, recovery(3)), (4, ga94())]);
    let (p, nodes) = read(&Context::new(), &nal);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(p.end, End::Complete);
    assert_eq!(
        info(&p),
        SeiInfo {
            messages: 2,
            recovery_frame_cnt: Some(3),
            recovery_broken_link: false,
            captions: true,
            afd: None,
            timecode: None,
        }
    );
    assert_eq!(names(&nodes, "sei_message"), 2);
    assert_eq!(leaf(&nodes, "recovery_frame_cnt").value, Some(Value::U(3)));
    assert_eq!(
        leaf(&nodes, "exact_match_flag").value,
        Some(Value::Flag(true))
    );
    assert_eq!(names(&nodes, "broken_link_flag"), 1);
    assert_eq!(names(&nodes, "changing_slice_group_idc"), 1);
    assert_eq!(names(&nodes, "bit_equal_to_one"), 1);
    assert_eq!(
        leaf(&nodes, "last_payload_type_byte").interp,
        Some(Interp::Name("recovery_point"))
    );
    let types: Vec<_> = nodes
        .iter()
        .filter(|n| n.name == "last_payload_type_byte")
        .map(|n| n.interp)
        .collect();
    assert_eq!(
        types[1],
        Some(Interp::Name("user_data_registered_itu_t_t35"))
    );
    assert_eq!(names(&nodes, "user_data_registered_itu_t_t35"), 1);
    assert_eq!(leaf(&nodes, "cc_count").value, Some(Value::U(2)));
    assert_eq!(nodes.last().unwrap().name, "rbsp_alignment_zero_bit");
    // Autres T.35 : pas de sous-titres.
    let mut other = ga94();
    other[7] = 6;
    let (p, _) = read(&Context::new(), &sei_nal(&[(4, other)]));
    assert!(!info(&p).captions);
}

#[test]
fn sei_first_recovery_point_decides_even_unreadable() {
    // 1er point de reprise illisible (ue coupé par la taille de la charge), 2e lisible.
    let nal = sei_nal(&[(6, vec![0x00]), (6, recovery(1))]);
    let (p, nodes) = read(&Context::new(), &nal);
    let i = info(&p);
    assert_eq!((i.messages, i.recovery_frame_cnt), (2, None));
    let f = p.faults.as_slice();
    assert_eq!((f.len(), f[0].rule), (1, &ma_bits::rules::TRUNCATED));
    // La lecture continue après la charge fautive, et l'unité finit bien.
    assert_eq!(p.end, End::Complete);
    let rp: Vec<_> = nodes
        .iter()
        .filter(|n| n.name == "recovery_point")
        .collect();
    assert_eq!(rp[0].error, Some(&ma_bits::rules::TRUNCATED));
    assert_eq!(rp[1].error, None);
    let bits: u64 = nodes
        .iter()
        .filter(|n| n.value.is_some())
        .map(|n| n.bit_len)
        .sum();
    assert_eq!(bits, 8 * nal.len() as u64);
    // Type et taille codés sur plusieurs octets (cas de ma-es).
    let mut long = vec![0x06, 0xFF, 0x01, 0xFF, 0x00];
    long.extend(std::iter::repeat_n(0x11, 255));
    long.extend([6, 1, 0b0101_1000, 0x80]);
    let (p, nodes) = read(&Context::new(), &long);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(info(&p).recovery_frame_cnt, Some(1));
    assert_eq!(info(&p).messages, 2);
    let opaque = leaf(&nodes, "sei_payload");
    assert_eq!(
        (opaque.bit_len, opaque.value),
        (255 * 8, Some(Value::Opaque))
    );
    // Charge plus longue que l'unité, SEI coupée dans l'en-tête : rien.
    for nal in [vec![0x06, 6, 9, 0x40], vec![0x06, 0xFF]] {
        let (p, _) = read(&Context::new(), &nal);
        assert_eq!(info(&p).recovery_frame_cnt, None, "{nal:x?}");
        assert!(!p.faults.is_empty());
    }
}

#[test]
fn sei_afd_dtg1() {
    let mut afd = vec![0xB5, 0x00, 0x31];
    afd.extend(b"DTG1");
    afd.extend([0x41, 0xF8]);
    let (p, nodes) = read(&Context::new(), &sei_nal(&[(4, afd)]));
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(info(&p).afd, Some(8));
    assert!(!info(&p).captions);
    assert_eq!(leaf(&nodes, "active_format").value, Some(Value::U(8)));
}

#[test]
fn sei_pic_timing_timecode_needs_the_sps_hint() {
    let mut ctx = with(&[sps_bytes(&hinted_sps())]);
    let nal = sei_nal(&[(1, pic_timing(true))]);
    // Sans SPS désigné : charge opaque.
    let (p, nodes) = read(&ctx, &nal);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(info(&p).timecode, None);
    assert_eq!(names(&nodes, "pic_timing"), 0);
    assert_eq!(leaf(&nodes, "sei_payload").value, Some(Value::Opaque));
    // Avec : horodatage lu.
    ctx.set_sei_sps(Some(0));
    let want = Some(Timecode {
        hours: 10,
        minutes: 20,
        seconds: 30,
        frames: 12,
        drop_frame: false,
    });
    for full in [true, false] {
        let nal = sei_nal(&[(1, pic_timing(full))]);
        let (p, nodes) = read(&ctx, &nal);
        assert!(p.faults.is_empty(), "{:?}", p.faults);
        assert_eq!(p.end, End::Complete);
        assert_eq!(info(&p).timecode, want, "full = {full}");
        assert_eq!(leaf(&nodes, "cpb_removal_delay").value, Some(Value::U(100)));
        assert_eq!(leaf(&nodes, "dpb_output_delay").value, Some(Value::U(200)));
        assert_eq!(leaf(&nodes, "n_frames").value, Some(Value::U(12)));
        assert_eq!(leaf(&nodes, "time_offset").value, Some(Value::S(-5)));
        assert_eq!(leaf(&nodes, "time_offset").bit_len, 24);
        let flag = leaf(&nodes, "clock_timestamp_flag");
        assert_eq!(
            (flag.idx.as_slice(), flag.value),
            (&[0][..], Some(Value::Flag(true)))
        );
        assert_eq!(names(&nodes, "seconds_flag"), usize::from(!full));
    }
    // buffering_period : délais initiaux du HRD NAL.
    let (p, nodes) = read(&ctx, &sei_nal(&[(0, buffering_period())]));
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(names(&nodes, "buffering_period"), 1);
    let d = nodes
        .iter()
        .find(|n| n.name == "initial_cpb_removal_delay")
        .unwrap();
    assert_eq!(
        (d.idx.as_slice(), d.value),
        (&[0][..], Some(Value::U(1000)))
    );
    assert_eq!(
        leaf(&nodes, "initial_cpb_removal_delay_offset").value,
        Some(Value::U(2000))
    );
    // SPS désigné sans VUI, ou absent : charge opaque.
    for (sps, hint) in [(high(), Some(0)), (hinted_sps(), Some(7))] {
        let mut ctx = with(&[sps_bytes(&sps)]);
        ctx.set_sei_sps(hint);
        let (p, nodes) = read(&ctx, &nal);
        assert_eq!(info(&p).timecode, None);
        assert_eq!(names(&nodes, "pic_timing"), 0);
    }
}

#[test]
fn sei_pic_timing_without_hrd_and_with_several_clocks() {
    // VUI sans HRD : pas de délais, time_offset_length déduit à 24 (§E.2.2) ; pic_struct 5
    // (haut, bas, haut) : trois horodatages, le 2e (« images sautées ») et le 3e présents.
    let sps = SpsB {
        vui: Some(VuiB {
            pic_struct: true,
            ..VuiB::default()
        }),
        ..high()
    };
    let mut w = BitWriter::new();
    w.u(4, 5);
    w.u(1, 0);
    w.u(1, 1);
    w.u(2, 0);
    w.u(1, 0);
    w.u(5, 4);
    w.u(1, 0);
    w.u(1, 0);
    w.u(1, 1);
    w.u(8, 29);
    w.u(1, 1);
    w.u(6, 59);
    w.u(1, 0);
    w.u(24, 0x12_3456);
    w.u(1, 1);
    w.u(2, 0);
    w.u(1, 0);
    w.u(5, 0);
    w.u(1, 1);
    w.u(1, 0);
    w.u(1, 0);
    w.u(8, 1);
    w.u(6, 2);
    w.u(6, 3);
    w.u(5, 4);
    w.u(24, 0xFF_FFFF);
    let mut ctx = with(&[sps_bytes(&sps)]);
    ctx.set_sei_sps(Some(0));
    let (p, nodes) = read(&ctx, &sei_nal(&[(1, w.finish())]));
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(
        info(&p).timecode,
        Some(Timecode {
            hours: 0,
            minutes: 0,
            seconds: 59,
            frames: 29,
            drop_frame: true,
        })
    );
    assert_eq!(names(&nodes, "cpb_removal_delay"), 0);
    assert_eq!(names(&nodes, "clock_timestamp_flag"), 3);
    let offsets: Vec<_> = nodes
        .iter()
        .filter(|n| n.name == "time_offset")
        .map(|n| (n.bit_len, n.value))
        .collect();
    assert_eq!(
        offsets,
        [(24, Some(Value::S(0x12_3456))), (24, Some(Value::S(-1)))]
    );
}

#[test]
fn sei_unregistered_uuid() {
    let nal = sei_nal(&[(5, (0..20).collect())]);
    let (p, nodes) = read(&Context::new(), &nal);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(info(&p).messages, 1);
    let uuid: Vec<_> = nodes
        .iter()
        .filter(|n| n.name == "uuid_iso_iec_11578")
        .map(|n| (n.idx.as_slice()[0], n.value))
        .collect();
    assert_eq!(uuid.len(), 16);
    assert_eq!(uuid[15], (15, Some(Value::U(15))));
    let rest = leaf(&nodes, "user_data_payload_byte");
    assert_eq!((rest.bit_len, rest.value), (32, Some(Value::Opaque)));
    assert_eq!(
        leaf(&nodes, "last_payload_type_byte").interp,
        Some(Interp::Name("user_data_unregistered"))
    );
}

#[test]
fn rule_sei_size() {
    let nal = vec![0x06, 6, 9, 0x40];
    let (p, ..) = check_rule(
        &Context::new(),
        &nal,
        &rules::SEI_SIZE,
        9,
        "last_payload_size_byte",
        false,
    );
    assert_eq!(info(&p).messages, 1);
    // F12 : en lecture partielle, pas de faute, lecture coupée.
    let (p, ..) = both(&Context::new(), &nal, false);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(p.end, End::Cut);
}
