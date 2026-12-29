//! SEI fabriquées : point de reprise, données utilisateur (sous-titres, AFD), horodatage, règle
//! de taille.

use super::*;
use crate::SeiInfo;
use ma_core::hdr::{ContentLight, Mastering};
use ma_core::{BufferingPeriod, InitialDelay, SeiTiming, Timecode};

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
    pic_timing_dropped(full, false)
}

/// [`pic_timing`] avec `cnt_dropped_flag` = `dropped`.
fn pic_timing_dropped(full: bool, dropped: bool) -> Vec<u8> {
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
    w.u(1, u64::from(dropped));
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
            ..SeiInfo::default()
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

/// `mastering_display_colour_volume` : P3-D65, 1000 et 0,0050 cd/m².
fn mastering() -> Vec<u8> {
    let mut v = Vec::new();
    for x in [13250u16, 34500, 7500, 3000, 34000, 16000, 15635, 16450] {
        v.extend(x.to_be_bytes());
    }
    v.extend(10_000_000u32.to_be_bytes());
    v.extend(50u32.to_be_bytes());
    v
}

const P3_D65: Mastering = Mastering {
    primaries: [(13250, 34500), (7500, 3000), (34000, 16000)],
    white: (15635, 16450),
    max_luminance: 10_000_000,
    min_luminance: 50,
};

/// Charge T.35 HDR10+ (ST 2094-40), version 1, une fenêtre.
fn hdr10_plus() -> Vec<u8> {
    vec![0xB5, 0x00, 0x3C, 0x00, 0x01, 4, 1, 0x40, 0x12, 0x34]
}

#[ma_trace::covers("SYN.SEI.01", "SYN.SEI.02")]
#[test]
fn hdr_sei_are_detailed() {
    let nal = sei_nal(&[
        (137, mastering()),
        (144, vec![0x03, 0xE8, 0x01, 0x90]),
        (147, vec![18]),
        (4, hdr10_plus()),
        // Seul le 1er message de chaque type compte.
        (144, vec![0, 1, 0, 2]),
        (147, vec![16]),
    ]);
    let (p, nodes) = read(&Context::new(), &nal);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(
        info(&p),
        SeiInfo {
            messages: 6,
            mastering: Some(P3_D65),
            content_light: Some(ContentLight {
                max_cll: 1000,
                max_fall: 400,
            }),
            alternative_transfer: Some(18),
            hdr10plus: true,
            ..SeiInfo::default()
        }
    );
    let x = nodes
        .iter()
        .find(|n| n.name == "display_primaries_x" && n.idx.as_slice() == [2])
        .unwrap();
    assert_eq!((x.bit_len, x.value), (16, Some(Value::U(34000))));
    assert_eq!(
        leaf(&nodes, "min_display_mastering_luminance").value,
        Some(Value::U(50))
    );
    assert_eq!(leaf(&nodes, "num_windows").value, Some(Value::U(1)));
}

#[ma_trace::covers("SYN.SEI.01", "VCONF.ROBUST.01")]
#[test]
fn truncated_sei_faults() {
    // Chaque charge coupée d'un octet : une faute, aucune valeur, message suivant lu.
    for (ty, payload) in [
        (137, mastering()),
        (144, vec![0x03, 0xE8, 0x01, 0x90]),
        (147, vec![18]),
    ] {
        let cut = payload[..payload.len() - 1].to_vec();
        let mut ctx = Context::new();
        let nal = sei_nal(&[(ty, cut), (6, recovery(1))]);
        let (p, _) = read(&ctx, &nal);
        let f = p.faults.as_slice();
        assert_eq!(
            (f.len(), f[0].rule),
            (1, &ma_bits::rules::TRUNCATED),
            "{ty}"
        );
        assert_eq!(p.end, End::Complete);
        assert_eq!(
            info(&p),
            SeiInfo {
                messages: 2,
                recovery_frame_cnt: Some(1),
                ..SeiInfo::default()
            },
            "{ty}"
        );
        // L'unité suivante est lue sans faute, dans le même contexte.
        ctx.parse(&nal, true, &mut ma_bits::Fast);
        let next = ctx.parse(&sei_nal(&[(ty, payload)]), true, &mut ma_bits::Fast);
        assert!(next.faults.is_empty(), "{ty}");
        assert_ne!(
            info(&next),
            SeiInfo {
                messages: 1,
                ..SeiInfo::default()
            },
            "{ty}"
        );
    }
}

#[ma_trace::covers("SYN.SEI.03")]
#[test]
fn avc_timestamp() {
    let mut ctx = with(&[sps_bytes(&hinted_sps())]);
    ctx.set_sei_sps(Some(0));
    for (full, drop_frame) in [(true, true), (true, false), (false, true)] {
        let nal = sei_nal(&[(1, pic_timing_dropped(full, drop_frame))]);
        let (p, nodes) = read(&ctx, &nal);
        assert!(p.faults.is_empty(), "{:?}", p.faults);
        assert_eq!(
            info(&p),
            SeiInfo {
                messages: 1,
                pic_struct: Some(0),
                timecode: Some(Timecode {
                    hours: 10,
                    minutes: 20,
                    seconds: 30,
                    frames: 12,
                    drop_frame,
                }),
                ..SeiInfo::default()
            }
        );
        for (name, v) in [
            ("hours_value", 10),
            ("minutes_value", 20),
            ("seconds_value", 30),
            ("n_frames", 12),
        ] {
            assert_eq!(leaf(&nodes, name).value, Some(Value::U(v)), "{name}");
        }
        assert_eq!(
            leaf(&nodes, "cnt_dropped_flag").value,
            Some(Value::Flag(drop_frame))
        );
    }
}

/// Interprétation en ms : partie entière, millièmes.
fn ms(n: &SyntaxNode) -> Option<(i64, i64)> {
    match n.interp? {
        Interp::Msg(l) if l.id == "syn-ms" => Some((l.args[0], 0)),
        Interp::Msg(l) if l.id == "syn-ms-frac" => Some((l.args[0], l.args[1])),
        i => panic!("pas une durée : {i:?}"),
    }
}

/// `buffering_period` du SPS `id`, un CPB par paire (délai, décalage) de 24 bits.
fn buffering_of(id: u32, cpbs: &[(u64, u64)]) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.ue(id);
    for &(delay, offset) in cpbs {
        w.u(24, delay);
        w.u(24, offset);
    }
    w.finish()
}

#[ma_trace::covers("SYN.SEI.04")]
#[test]
fn initial_delay_81000_is_900ms() {
    let mut ctx = with(&[sps_bytes(&hinted_sps())]);
    ctx.set_sei_sps(Some(0));
    let (p, nodes) = read(&ctx, &sei_nal(&[(0, buffering_of(0, &[(81_000, 9_001)]))]));
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(
        ms(leaf(&nodes, "initial_cpb_removal_delay")),
        Some((900, 0))
    );
    assert_eq!(
        ms(leaf(&nodes, "initial_cpb_removal_delay_offset")),
        Some((100, 11))
    );
}

/// Deux SPS de ticks différents : celui de l'image donne la durée du tick.
#[ma_trace::covers("SYN.SEI.04")]
#[test]
fn removal_delay_uses_active_sps_tick() {
    let mut other = hinted_sps();
    other.id = 1;
    other.vui.as_mut().unwrap().timing = Some((1_001, 60_000, true));
    let mut ctx = with(&[sps_bytes(&hinted_sps()), sps_bytes(&other)]);
    let nal = sei_nal(&[(1, pic_timing(true))]);
    for (sps, removal, output) in [(0, (2_000, 0), (4_000, 0)), (1, (1_668, 333), (3_336, 667))] {
        ctx.set_sei_sps(Some(sps));
        let (p, nodes) = read(&ctx, &nal);
        assert!(p.faults.is_empty(), "{:?}", p.faults);
        assert_eq!(ms(leaf(&nodes, "cpb_removal_delay")), Some(removal));
        assert_eq!(ms(leaf(&nodes, "dpb_output_delay")), Some(output));
    }
}

#[ma_trace::covers("SYN.SEI.04")]
#[test]
fn no_tick_no_ms() {
    for timing in [None, Some((0, 50, true)), Some((1, 0, true))] {
        let mut sps = hinted_sps();
        sps.vui.as_mut().unwrap().timing = timing;
        let mut ctx = with(&[sps_bytes(&sps)]);
        ctx.set_sei_sps(Some(0));
        let (_, nodes) = read(&ctx, &sei_nal(&[(1, pic_timing(true))]));
        for (name, v) in [("cpb_removal_delay", 100), ("dpb_output_delay", 200)] {
            let n = leaf(&nodes, name);
            assert_eq!((n.value, n.interp), (Some(Value::U(v)), None), "{name}");
        }
    }
}

/// Valeurs d'une unité SEI, sous le SPS `sps` désigné.
fn timing(sps: &SpsB, nal: &[u8]) -> SeiTiming {
    let mut ctx = with(&[sps_bytes(sps)]);
    ctx.set_sei_sps(Some(0));
    ctx.sei_timing(nal)
}

fn initial(delay: u32, offset: u32) -> InitialDelay {
    InitialDelay { delay, offset }
}

/// Valeurs par image : HRD NAL et VCL, dans l'ordre des CPB.
#[test]
fn sei_timing_values() {
    let mut sps = hinted_sps();
    let two = HrdB {
        cpb_cnt_minus1: 1,
        ..HrdB::default()
    };
    sps.vui.as_mut().unwrap().nal_hrd = Some(two);
    sps.vui.as_mut().unwrap().vcl_hrd = Some(HrdB::default());
    let bp = buffering_of(0, &[(1, 2), (3, 4), (5, 6)]);
    let nal = sei_nal(&[(6, recovery(0)), (0, bp), (1, pic_timing(true))]);
    let want = SeiTiming {
        buffering: Some(BufferingPeriod {
            nal: vec![initial(1, 2), initial(3, 4)],
            vcl: vec![initial(5, 6)],
            ..BufferingPeriod::default()
        }),
        cpb_removal_delay: Some(100),
        dpb_output_delay: Some(200),
        unreadable: false,
    };
    assert_eq!(timing(&sps, &nal), want);
    // Sans HRD, ou sans SPS désigné : rien à lire, et rien d'illisible.
    let mut bare = hinted_sps();
    bare.vui.as_mut().unwrap().nal_hrd = None;
    let clock = sei_nal(&[(1, vec![0x00])]);
    assert_eq!(timing(&bare, &clock), SeiTiming::default());
    let ctx = with(&[sps_bytes(&sps)]);
    assert_eq!(ctx.sei_timing(&nal), SeiTiming::default());
    // Une autre unité n'a pas de valeur.
    assert_eq!(timing(&sps, &[0x09, 0xF0]), SeiTiming::default());
    assert_eq!(timing(&sps, &[]), SeiTiming::default());
}

/// Message coupé : aucune valeur, et c'est dit. Coupé à chaque octet, rien ne panique.
#[test]
fn truncated_sei_is_none() {
    let sps = hinted_sps();
    let bp = buffering_of(0, &[(1_000, 2_000)]);
    let pt = pic_timing(true);
    let none = SeiTiming {
        unreadable: true,
        ..SeiTiming::default()
    };
    for n in 0..bp.len() {
        let t = timing(&sps, &sei_nal(&[(0, bp[..n].to_vec())]));
        assert_eq!(t, none, "{n}");
    }
    for n in 0..pt.len() {
        let t = timing(&sps, &sei_nal(&[(1, pt[..n].to_vec())]));
        assert_eq!(t, none, "{n}");
    }
    // Le message lisible garde ses valeurs, l'autre est signalé.
    let t = timing(&sps, &sei_nal(&[(0, bp[..3].to_vec()), (1, pt.clone())]));
    assert_eq!(
        (t.buffering, t.cpb_removal_delay, t.unreadable),
        (None, Some(100), true)
    );
    // Unité coupée : la suite pouvait porter un message de timing.
    let whole = sei_nal(&[(0, bp.clone()), (1, pt)]);
    for n in 2..whole.len() - 1 {
        assert!(timing(&sps, &whole[..n]).unreadable, "{n}");
    }
    // Mise en buffer d'un autre SPS : ses longueurs ne sont pas celles du SPS actif.
    let t = timing(&sps, &sei_nal(&[(0, buffering_of(1, &[(1, 2)]))]));
    assert_eq!(t, none);
}

/// HRD coupé dans le SPS : ses longueurs ne sont pas sûres, aucune valeur.
#[test]
fn cut_sps_hrd_is_unreadable() {
    let bytes = sps_bytes(&hinted_sps());
    let nal = sei_nal(&[
        (0, buffering_of(0, &[(1_000, 2_000)])),
        (1, pic_timing(true)),
    ]);
    let mut cuts = 0;
    for n in 1..bytes.len() {
        let mut ctx = Context::new();
        ctx.parse(&bytes[..n], true, &mut ma_bits::Fast);
        ctx.set_sei_sps(Some(0));
        let Some(vui) = ctx.sps(0).and_then(|s| s.vui.as_ref()) else {
            continue;
        };
        if vui.low_delay_hrd.is_some() {
            continue;
        }
        cuts += 1;
        let none = SeiTiming {
            unreadable: true,
            ..SeiTiming::default()
        };
        assert_eq!(ctx.sei_timing(&nal), none, "{n}");
    }
    assert!(cuts > 0);
}

/// Deux messages de la même sorte : le 1er gagne.
#[test]
fn first_timing_message_wins() {
    let mut w = BitWriter::new();
    w.u(24, 7);
    w.u(24, 8);
    w.u(8, 0);
    let nal = sei_nal(&[
        (0, buffering_of(0, &[(1, 2)])),
        (1, pic_timing(true)),
        (0, buffering_of(0, &[(3, 4)])),
        (1, w.finish()),
    ]);
    let t = timing(&hinted_sps(), &nal);
    assert_eq!(t.buffering.unwrap().nal, [initial(1, 2)]);
    assert_eq!(
        (t.cpb_removal_delay, t.dpb_output_delay),
        (Some(100), Some(200))
    );
}
