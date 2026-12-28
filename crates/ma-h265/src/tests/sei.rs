//! SEI fabriquées : `time_code`, point de reprise, données utilisateur (AFD, sous-titres),
//! messages listés, `buffering_period` et `pic_timing` avec le SPS désigné (D10), règle de
//! taille.

use super::*;
use crate::SeiInfo;
use ma_core::hdr::{ContentLight, Mastering};
use ma_core::{BufferingPeriod, InitialDelay, SeiTiming, Timecode};

fn info(p: &Parsed) -> SeiInfo {
    match &p.unit {
        Unit::Sei(i) => *i,
        u => panic!("pas une SEI : {u:?}"),
    }
}

/// SEI préfixe faite des messages (type, charge).
fn prefix(msgs: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut m = Vec::new();
    for (t, p) in msgs {
        sei_message(&mut m, *t, p);
    }
    sei_unit(39, &m)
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

/// Une horloge de `time_code` (§D.2.27) ; `full` : `full_timestamp_flag`.
fn clock(w: &mut ma_bits::BitWriter, full: bool, offset: Option<(u32, u64)>) {
    w.u(1, 1); // clock_timestamp_flag
    w.u(1, 0); // units_field_based_flag
    w.u(5, 4); // counting_type
    w.u(1, u64::from(full));
    w.u(1, 0); // discontinuity_flag
    w.u(1, 1); // cnt_dropped_flag
    w.u(9, 4); // n_frames
    if full {
        w.u(6, 3);
        w.u(6, 2);
        w.u(5, 1);
    } else {
        w.u(1, 1);
        w.u(6, 3);
        w.u(1, 1);
        w.u(6, 2);
        w.u(1, 1);
        w.u(5, 1);
    }
    let (len, v) = offset.unwrap_or((0, 0));
    w.u(5, u64::from(len));
    if len > 0 {
        w.u(len, v);
    }
}

/// `time_code` à une horloge 01:02:03:04, « drop frame » ; `finish` ajoute
/// `payload_bit_equal_to_one` et les `payload_bit_equal_to_zero`.
fn time_code(full: bool) -> Vec<u8> {
    let mut w = ma_bits::BitWriter::new();
    w.u(2, 1); // num_clock_ts
    clock(&mut w, full, None);
    w.finish()
}

fn recovery(cnt: i32) -> Vec<u8> {
    let mut w = ma_bits::BitWriter::new();
    w.se(cnt);
    w.u(1, 1);
    w.u(1, 0);
    w.finish()
}

#[test]
fn recovery_point_keeps_its_flags() {
    for (exact, broken) in [(false, true), (true, false)] {
        let mut w = ma_bits::BitWriter::new();
        w.se(4);
        w.u(1, u64::from(exact));
        w.u(1, u64::from(broken));
        // Le 1er message décide, même si le suivant diffère.
        let nal = prefix(&[(6, w.finish()), (6, recovery(5))]);
        let (p, _) = read(&Context::new(), &nal);
        let i = info(&p);
        assert_eq!(
            (
                i.recovery_poc_cnt,
                i.recovery_exact_match,
                i.recovery_broken_link
            ),
            (Some(4), exact, broken)
        );
    }
}

/// Charge T.35 « GA94 » des tests de `ma-es` (sous-titres CEA-708).
fn ga94() -> Vec<u8> {
    let mut v = vec![0xB5, 0x00, 0x31];
    v.extend(b"GA94");
    v.extend([0x03, 0x42, 0xFF, 0xFC, 0x00, 0x00, 0xFC, 0x80, 0x80]);
    v
}

#[test]
fn sei_time_code_136() {
    for full in [true, false] {
        let (p, nodes) = read(&Context::new(), &prefix(&[(136, time_code(full))]));
        assert!(p.faults.is_empty(), "{:?}", p.faults);
        assert_eq!(
            p.unit,
            Unit::Sei(SeiInfo {
                messages: 1,
                timecode: Some(Timecode {
                    hours: 1,
                    minutes: 2,
                    seconds: 3,
                    frames: 4,
                    drop_frame: true,
                }),
                ..SeiInfo::default()
            })
        );
        assert!(groups(&nodes).contains(&"time_code"));
        assert_eq!(
            leaf(&nodes, "last_payload_type_byte").interp,
            Some(Interp::Name("time_code"))
        );
        let n = leaf(&nodes, "n_frames");
        assert_eq!(
            (n.idx.as_slice(), n.bit_len, n.value),
            (&[0][..], 9, Some(Value::U(4)))
        );
        assert_eq!(names(&nodes, "payload_bit_equal_to_one"), 1);
    }
    // Deux horloges, la première absente ; décalage signé sur 8 bits.
    let mut w = ma_bits::BitWriter::new();
    w.u(2, 2);
    w.u(1, 0);
    clock(&mut w, true, Some((8, 0xFB)));
    let (p, nodes) = read(&Context::new(), &prefix(&[(136, w.finish())]));
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(info(&p).timecode.map(|t| t.seconds), Some(3));
    let off = leaf(&nodes, "time_offset_value");
    assert_eq!(
        (off.idx.as_slice(), off.value),
        (&[1][..], Some(Value::S(-5)))
    );
    // Aucune horloge : pas d'horodatage.
    let mut w = ma_bits::BitWriter::new();
    w.u(2, 0);
    let (p, _) = read(&Context::new(), &prefix(&[(136, w.finish())]));
    assert_eq!(info(&p).timecode, None);
}

#[test]
fn sei_recovery_point() {
    let nal = prefix(&[(6, recovery(-3)), (6, recovery(5)), (4, ga94())]);
    let (p, nodes) = read(&Context::new(), &nal);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(
        info(&p),
        SeiInfo {
            messages: 3,
            recovery_poc_cnt: Some(-3),
            recovery_exact_match: true,
            captions: true,
            ..SeiInfo::default()
        }
    );
    assert_eq!(leaf(&nodes, "recovery_poc_cnt").value, Some(Value::S(-3)));
    assert_eq!(names(&nodes, "sei_message"), 3);
    assert_eq!(names(&nodes, "exact_match_flag"), 2);
    // Premier point de reprise illisible : il décide quand même (aucune valeur).
    let nal = prefix(&[(6, vec![0x00]), (6, recovery(5))]);
    let (p, _) = read(&Context::new(), &nal);
    assert_eq!(info(&p).recovery_poc_cnt, None);
    assert_eq!(info(&p).messages, 2);
    assert_eq!(p.faults.as_slice().len(), 1);
    assert_eq!(p.faults.as_slice()[0].rule, &ma_bits::rules::TRUNCATED);
}

#[test]
fn sei_afd_dtg1() {
    let mut afd = vec![0xB5, 0x00, 0x31];
    afd.extend(b"DTG1");
    afd.extend([0x41, 0xF8]);
    let (p, nodes) = read(&Context::new(), &prefix(&[(4, afd.clone())]));
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(info(&p).afd, Some(8));
    assert!(!info(&p).captions);
    assert_eq!(leaf(&nodes, "active_format").value, Some(Value::U(8)));
    // Aussi en SEI suffixe.
    let mut m = Vec::new();
    sei_message(&mut m, 4, &afd);
    let (p, _) = read(&Context::new(), &sei_unit(40, &m));
    assert_eq!(info(&p).afd, Some(8));
}

#[test]
fn sei_listed_without_detail() {
    let payload: Vec<u8> = (1..=24).collect();
    let (p, nodes) = read(&Context::new(), &prefix(&[(149, payload)]));
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(p.end, End::Complete);
    assert_eq!(
        info(&p),
        SeiInfo {
            messages: 1,
            ..SeiInfo::default()
        }
    );
    let ty = leaf(&nodes, "last_payload_type_byte");
    assert_eq!(ty.value, Some(Value::U(149)));
    assert_eq!(ty.interp, Some(Interp::Name("content_colour_volume")));
    assert_eq!(
        leaf(&nodes, "last_payload_size_byte").value,
        Some(Value::U(24))
    );
    let body = leaf(&nodes, "sei_payload");
    assert_eq!((body.bit_len, body.value), (24 * 8, Some(Value::Opaque)));
    // Type 132 sans SPS désigné, type non nommé et charge de plus de 255 octets.
    let mut m = Vec::new();
    sei_message(&mut m, 132, &[0; 17]);
    sei_message(&mut m, 300, &[7; 300]);
    let (p, nodes) = read(&Context::new(), &sei_unit(40, &m));
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(info(&p).messages, 2);
    assert_eq!(names(&nodes, "ff_byte"), 2);
    // Types propres aux SEI préfixe dans une suffixe : listés seulement.
    let mut m = Vec::new();
    sei_message(&mut m, 6, &recovery(2));
    sei_message(&mut m, 144, &[0, 1, 0, 2]);
    let (p, nodes) = read(&Context::new(), &sei_unit(40, &m));
    assert_eq!(info(&p).content_light, None);
    assert_eq!(info(&p).recovery_poc_cnt, None);
    assert_eq!(names(&nodes, "recovery_poc_cnt"), 0);
}

#[test]
fn sei_unregistered_uuid() {
    let mut udu: Vec<u8> = (0..16).collect();
    udu.extend(b"x265");
    let (p, nodes) = read(&Context::new(), &prefix(&[(5, udu)]));
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert!(groups(&nodes).contains(&"user_data_unregistered"));
    assert_eq!(names(&nodes, "uuid_iso_iec_11578"), 16);
    assert_eq!(leaf(&nodes, "user_data_payload_byte").bit_len, 32);
}

/// SPS avec VUI : `frame_field_info_present_flag`, HRD NAL et VCL (24, 16 et 10 bits), deux
/// CPB ; `sub_pic` : paramètres de sous-image.
fn hinted_sps(sub_pic: Option<(u8, u8, bool, u8)>) -> SpsB {
    SpsB {
        vui: Some(VuiB {
            frame_field: true,
            timing: Some(TimingB {
                ticks: 1,
                scale: 50,
                poc: None,
                hrd: Some(HrdB {
                    nal: true,
                    vcl: true,
                    sub_pic,
                    lengths_minus1: [23, 15, 9],
                    layers: vec![LayerB {
                        cpb_cnt_minus1: 1,
                        ..LayerB::default()
                    }],
                    ..HrdB::default()
                }),
            }),
            ..VuiB::default()
        }),
        ..hd()
    }
}

fn hinted_ctx(sub_pic: Option<(u8, u8, bool, u8)>) -> Context {
    let mut ctx = with(&[vps_bytes(&VpsB::basic()), sps_bytes(&hinted_sps(sub_pic))]);
    ctx.set_sei_sps(Some(0));
    ctx
}

fn buffering_period() -> Vec<u8> {
    let mut w = ma_bits::BitWriter::new();
    w.ue(0); // bp_seq_parameter_set_id
    w.u(1, 1); // irap_cpb_params_present_flag
    w.u(16, 3); // cpb_delay_offset
    w.u(10, 4); // dpb_delay_offset
    w.u(1, 0); // concatenation_flag
    w.u(16, 5); // au_cpb_removal_delay_delta_minus1
    for _ in 0..2 {
        // NAL puis VCL : deux CPB, délais initiaux et alternatifs.
        for k in 0..2 {
            for v in [1000, 2000, 3000, 4000] {
                w.u(24, v + k);
            }
        }
    }
    w.finish()
}

fn pic_timing() -> Vec<u8> {
    let mut w = ma_bits::BitWriter::new();
    w.u(4, 1); // pic_struct
    w.u(2, 1); // source_scan_type
    w.u(1, 0); // duplicate_flag
    w.u(16, 7); // au_cpb_removal_delay_minus1
    w.u(10, 8); // pic_dpb_output_delay
    w.finish()
}

#[test]
fn sei_buffering_period_and_pic_timing_need_the_sps_hint() {
    let nal = prefix(&[(0, buffering_period()), (1, pic_timing())]);
    // Sans SPS désigné (indexation, D10) : listées seulement.
    let (p, nodes) = read(&with(&[sps_bytes(&hinted_sps(None))]), &nal);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(info(&p).messages, 2);
    assert_eq!(names(&nodes, "sei_payload"), 2);
    assert!(!groups(&nodes).contains(&"buffering_period"));
    // Avec le SPS de la tranche : détaillées.
    let (p, nodes) = read(&hinted_ctx(None), &nal);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(p.end, End::Complete);
    assert!(groups(&nodes).contains(&"buffering_period"));
    assert!(groups(&nodes).contains(&"pic_timing"));
    assert_eq!(names(&nodes, "sei_payload"), 0);
    let d = leaf(&nodes, "cpb_delay_offset");
    assert_eq!((d.bit_len, d.value), (16, Some(Value::U(3))));
    assert_eq!(names(&nodes, "nal_initial_alt_cpb_removal_offset"), 2);
    let v = nodes
        .iter()
        .find(|n| n.name == "vcl_initial_cpb_removal_offset" && n.idx.as_slice() == [1])
        .unwrap();
    assert_eq!((v.bit_len, v.value), (24, Some(Value::U(2001))));
    assert_eq!(leaf(&nodes, "pic_dpb_output_delay").bit_len, 10);
    assert_eq!(leaf(&nodes, "source_scan_type").value, Some(Value::U(1)));
    assert_eq!(info(&p).pic_struct, Some(1));
    // SPS désigné absent, ou sans VUI : listées.
    let mut ctx = with(&[vps_bytes(&VpsB::basic()), sps_bytes(&hd())]);
    ctx.set_sei_sps(Some(0));
    let (_, nodes) = read(&ctx, &nal);
    assert_eq!(names(&nodes, "sei_payload"), 2);
    ctx.set_sei_sps(Some(9));
    let (_, nodes) = read(&ctx, &nal);
    assert_eq!(names(&nodes, "sei_payload"), 2);
}

#[test]
fn sei_pic_timing_with_decoding_units() {
    // Sous-images : délai de sortie DU (5 bits), unités de décodage dans pic_timing,
    // incréments de 4 bits.
    let ctx = hinted_ctx(Some((10, 3, true, 4)));
    let mut w = ma_bits::BitWriter::new();
    w.u(4, 0);
    w.u(2, 0);
    w.u(1, 0);
    w.u(16, 7);
    w.u(10, 8);
    w.u(5, 9); // pic_dpb_output_du_delay
    w.ue(2); // num_decoding_units_minus1
    w.u(1, 0); // du_common_cpb_removal_delay_flag
    for i in 0..3 {
        w.ue(i); // num_nalus_in_du_minus1
        if i < 2 {
            w.u(4, u64::from(i) + 1); // du_cpb_removal_delay_increment_minus1
        }
    }
    let (p, nodes) = read(&ctx, &prefix(&[(1, w.finish())]));
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(leaf(&nodes, "pic_dpb_output_du_delay").bit_len, 5);
    assert_eq!(names(&nodes, "num_nalus_in_du_minus1"), 3);
    assert_eq!(names(&nodes, "du_cpb_removal_delay_increment_minus1"), 2);
    // Délai commun ; buffering_period sans irap_cpb_params_present_flag (sous-images).
    let mut w = ma_bits::BitWriter::new();
    w.u(4, 0);
    w.u(2, 0);
    w.u(1, 0);
    w.u(16, 7);
    w.u(10, 8);
    w.u(5, 9);
    w.ue(1);
    w.u(1, 1);
    w.u(4, 3); // du_common_cpb_removal_delay_increment_minus1
    w.ue(0);
    w.ue(0);
    let mut b = ma_bits::BitWriter::new();
    b.ue(0);
    b.u(1, 0);
    b.u(16, 5);
    for _ in 0..2 {
        for k in 0..2 {
            for v in [1, 2, 3, 4] {
                b.u(24, v + k);
            }
        }
    }
    let nal = prefix(&[(0, b.finish()), (1, w.finish())]);
    let (p, nodes) = read(&ctx, &nal);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(names(&nodes, "irap_cpb_params_present_flag"), 0);
    assert_eq!(names(&nodes, "nal_initial_alt_cpb_removal_delay"), 2);
    assert_eq!(
        leaf(&nodes, "du_common_cpb_removal_delay_increment_minus1").value,
        Some(Value::U(3))
    );
}

#[test]
fn sei_truncated_payload_marks_its_group_and_reading_goes_on() {
    // time_code coupé dans sa charge (2 octets) : faute de troncature, message suivant lu.
    let tc = time_code(true);
    let nal = prefix(&[(136, tc[..2].to_vec()), (6, recovery(1))]);
    let (p, nodes) = read(&Context::new(), &nal);
    assert_eq!(p.faults.as_slice().len(), 1);
    assert_eq!(p.faults.as_slice()[0].rule, &ma_bits::rules::TRUNCATED);
    assert_eq!(info(&p).timecode, None);
    assert_eq!(info(&p).recovery_poc_cnt, Some(1));
    let g = nodes.iter().find(|n| n.name == "time_code").unwrap();
    assert_eq!(g.error, Some(&ma_bits::rules::TRUNCATED));
    // Données d'extension de charge (au-delà d'un octet) : opaques.
    let mut long = recovery(1);
    long.extend([0x12, 0x80]);
    let (p, nodes) = read(&Context::new(), &prefix(&[(6, long)]));
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(names(&nodes, "payload_bit_equal_to_one"), 0);
    assert_eq!(leaf(&nodes, "sei_payload").bit_len, 3 + 16);
}

#[test]
fn rule_sei_size() {
    let nal = vec![0x4E, 0x01, 6, 9, 0x40];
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

/// `decoded_picture_hash` (§D.2.20) : `hash_type` puis, par composante, 16 octets MD5, un CRC
/// de 16 bits ou une somme de 32 bits.
fn picture_hash(hash_type: u8, comps: usize) -> Vec<u8> {
    let mut w = ma_bits::BitWriter::new();
    w.u(8, u64::from(hash_type));
    for c in 0..comps {
        match hash_type {
            0 => (0..16).for_each(|i| w.u(8, (16 * c + i) as u64)),
            1 => w.u(16, 0xA000 + c as u64),
            _ => w.u(32, 0xB000_0000 + c as u64),
        }
    }
    // Charge alignée : pas de bits de fin de charge (l'octet 0x80 de `finish`).
    let mut v = w.finish();
    v.pop();
    v
}

#[test]
fn sei_decoded_picture_hash_needs_the_sps_hint() {
    let mut m = Vec::new();
    sei_message(&mut m, 132, &picture_hash(0, 3));
    let nal = sei_unit(40, &m);
    // Sans SPS désigné (D10) : listée seulement.
    let (p, nodes) = read(&Context::new(), &nal);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(names(&nodes, "sei_payload"), 1);
    assert!(!groups(&nodes).contains(&"decoded_picture_hash"));
    // Avec le SPS (4:2:0) : trois composantes de 16 octets, puis les bits de fin de l'unité.
    let mut ctx = with(&[vps_bytes(&VpsB::basic()), sps_bytes(&hd())]);
    ctx.set_sei_sps(Some(0));
    let (p, nodes) = read(&ctx, &nal);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(p.end, End::Complete);
    assert!(groups(&nodes).contains(&"decoded_picture_hash"));
    assert_eq!(names(&nodes, "sei_payload"), 0);
    assert_eq!(leaf(&nodes, "hash_type").value, Some(Value::U(0)));
    assert_eq!(names(&nodes, "picture_md5"), 48);
    let md5 = nodes
        .iter()
        .find(|n| n.name == "picture_md5" && n.idx.as_slice() == [2, 15])
        .unwrap();
    assert_eq!((md5.bit_len, md5.value), (8, Some(Value::U(47))));
    // CRC et somme de contrôle ; monochrome : une seule composante.
    for (ty, name, bits) in [(1, "picture_crc", 16), (2, "picture_checksum", 32)] {
        let mut m = Vec::new();
        sei_message(&mut m, 132, &picture_hash(ty, 3));
        let (p, nodes) = read(&ctx, &sei_unit(40, &m));
        assert!(p.faults.is_empty(), "{:?}", p.faults);
        assert_eq!(names(&nodes, name), 3);
        let last = nodes
            .iter()
            .find(|n| n.name == name && n.idx.as_slice() == [2])
            .unwrap();
        assert_eq!(last.bit_len, bits);
    }
    let mut mono = with(&[
        vps_bytes(&VpsB::basic()),
        sps_bytes(&SpsB { chroma: 0, ..hd() }),
    ]);
    mono.set_sei_sps(Some(0));
    let mut m = Vec::new();
    sei_message(&mut m, 132, &picture_hash(1, 1));
    let (p, nodes) = read(&mono, &sei_unit(40, &m));
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(names(&nodes, "picture_crc"), 1);
    // Type de hachage réservé : rien n'est lu après `hash_type`, le reste est opaque.
    let mut m = Vec::new();
    sei_message(&mut m, 132, &[3, 1, 2]);
    let (p, nodes) = read(&ctx, &sei_unit(40, &m));
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(leaf(&nodes, "sei_payload").bit_len, 16);
    // Dans une SEI préfixe : listée seulement (§D.1, charge de suffixe).
    let (p, nodes) = read(&ctx, &prefix(&[(132, picture_hash(0, 3))]));
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(names(&nodes, "picture_md5"), 0);
}

/// `active_parameter_sets` (§D.2.21) à deux SPS et `layer_sps_idx` pour `layers` couches.
fn active_parameter_sets(layers: u32) -> Vec<u8> {
    let mut w = ma_bits::BitWriter::new();
    w.u(4, 0); // active_video_parameter_set_id
    w.u(1, 1); // self_contained_cvs_flag
    w.u(1, 0); // no_parameter_set_update_flag
    w.ue(1); // num_sps_ids_minus1
    w.ue(0);
    w.ue(3);
    for i in 0..layers {
        w.ue(i);
    }
    w.finish()
}

#[test]
fn sei_active_parameter_sets() {
    let ctx = with(&[vps_bytes(&VpsB::basic())]);
    let (p, nodes) = read(&ctx, &prefix(&[(129, active_parameter_sets(0))]));
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(p.end, End::Complete);
    assert!(groups(&nodes).contains(&"active_parameter_sets"));
    assert_eq!(
        leaf(&nodes, "self_contained_cvs_flag").value,
        Some(Value::Flag(true))
    );
    let ids: Vec<_> = nodes
        .iter()
        .filter(|n| n.name == "active_seq_parameter_set_id")
        .map(|n| (n.idx.as_slice().to_vec(), n.value))
        .collect();
    assert_eq!(
        ids,
        [(vec![0], Some(Value::U(0))), (vec![1], Some(Value::U(3)))]
    );
    assert_eq!(names(&nodes, "payload_bit_equal_to_one"), 1);
    assert_eq!(names(&nodes, "sei_payload"), 0);
    // VPS à trois couches, couche de base interne : `layer_sps_idx[1]` et `[2]`.
    let three = with(&[vps_bytes(&VpsB {
        max_layers_minus1: 2,
        ..VpsB::basic()
    })]);
    let (p, nodes) = read(&three, &prefix(&[(129, active_parameter_sets(2))]));
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    let idx: Vec<_> = nodes
        .iter()
        .filter(|n| n.name == "layer_sps_idx")
        .map(|n| n.idx.as_slice().to_vec())
        .collect();
    assert_eq!(idx, [vec![1], vec![2]]);
    // VPS inconnu : la suite de la charge est opaque.
    let (p, nodes) = read(&Context::new(), &prefix(&[(129, active_parameter_sets(0))]));
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(names(&nodes, "active_seq_parameter_set_id"), 2);
    assert_eq!(names(&nodes, "payload_bit_equal_to_one"), 0);
    assert!(leaf(&nodes, "sei_payload").bit_len > 0);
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
    let nal = prefix(&[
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
        let nal = prefix(&[(ty, cut), (6, recovery(1))]);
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
                recovery_poc_cnt: Some(1),
                recovery_exact_match: true,
                ..SeiInfo::default()
            },
            "{ty}"
        );
        // L'unité suivante est lue sans faute, dans le même contexte.
        ctx.parse(&nal, true, &mut ma_bits::Fast);
        let next = ctx.parse(&prefix(&[(ty, payload)]), true, &mut ma_bits::Fast);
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

/// Interprétation en ms : partie entière, millièmes.
fn ms(n: &SyntaxNode) -> Option<(i64, i64)> {
    match n.interp? {
        Interp::Msg(l) if l.id == "syn-ms" => Some((l.args[0], 0)),
        Interp::Msg(l) if l.id == "syn-ms-frac" => Some((l.args[0], l.args[1])),
        i => panic!("pas une durée : {i:?}"),
    }
}

/// Délais en 90 kHz et en ticks (20 ms) du SPS de [`hinted_sps`], décalages et écart compris.
#[ma_trace::covers("SYN.SEI.04")]
#[test]
fn hevc_delays_in_ms() {
    let ctx = hinted_ctx(None);
    let nal = prefix(&[(0, buffering_period()), (1, pic_timing())]);
    let (p, nodes) = read(&ctx, &nal);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    for (name, want) in [
        ("cpb_delay_offset", (60, 0)),
        ("dpb_delay_offset", (80, 0)),
        // Valeurs « moins 1 » : 5 + 1 et 7 + 1 ticks.
        ("au_cpb_removal_delay_delta_minus1", (120, 0)),
        ("au_cpb_removal_delay_minus1", (160, 0)),
        ("pic_dpb_output_delay", (160, 0)),
    ] {
        assert_eq!(ms(leaf(&nodes, name)), Some(want), "{name}");
    }
    let nal_delay = nodes
        .iter()
        .find(|n| n.name == "nal_initial_cpb_removal_delay")
        .unwrap();
    assert_eq!(ms(nal_delay), Some((11, 111)));
}

/// Sous-images : le sous-tick est le tick divisé par `tick_divisor_minus2` + 2 (C-2).
#[ma_trace::covers("SYN.SEI.04")]
#[test]
fn hevc_sub_ticks_in_ms() {
    let ctx = hinted_ctx(Some((10, 3, true, 4)));
    let mut w = ma_bits::BitWriter::new();
    w.u(7, 0);
    w.u(16, 7);
    w.u(10, 8);
    w.u(5, 9); // pic_dpb_output_du_delay
    w.ue(1);
    w.u(1, 0);
    w.ue(0);
    w.u(4, 5); // du_cpb_removal_delay_increment_minus1
    w.ue(0);
    let (p, nodes) = read(&ctx, &prefix(&[(1, w.finish())]));
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    // 20 ms / 12 = 1,667 ms.
    assert_eq!(ms(leaf(&nodes, "pic_dpb_output_du_delay")), Some((15, 0)));
    let du = leaf(&nodes, "du_cpb_removal_delay_increment_minus1");
    assert_eq!(ms(du), Some((10, 0)));
}

/// Sans horloge dans le SPS actif, aucune valeur en ms ; le HRD vient alors du VPS.
#[ma_trace::covers("SYN.SEI.04")]
#[test]
fn no_tick_no_ms() {
    let hrd = hinted_sps(None).vui.unwrap().timing.unwrap().hrd.unwrap();
    let vps = VpsB {
        timing: Some(VpsTimingB {
            ticks: 1,
            scale: 50,
            poc: None,
            hrds: vec![(0, true, hrd)],
        }),
        ..VpsB::basic()
    };
    let sps = SpsB {
        vui: Some(VuiB {
            frame_field: true,
            ..VuiB::default()
        }),
        ..hd()
    };
    let mut ctx = with(&[vps_bytes(&vps), sps_bytes(&sps)]);
    ctx.set_sei_sps(Some(0));
    let nal = prefix(&[(0, buffering_period()), (1, pic_timing())]);
    let (p, nodes) = read(&ctx, &nal);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    for name in [
        "cpb_delay_offset",
        "au_cpb_removal_delay_minus1",
        "pic_dpb_output_delay",
    ] {
        assert_eq!(leaf(&nodes, name).interp, None, "{name}");
    }
    // Les délais à 90 kHz n'ont pas besoin du tick, et les valeurs par image sont là.
    assert!(
        nodes
            .iter()
            .any(|n| n.name == "nal_initial_cpb_removal_delay" && n.interp.is_some())
    );
    assert_eq!(ctx.sei_timing(&nal), values());
}

fn initial(delay: u32) -> [InitialDelay; 2] {
    [0, 1].map(|k| InitialDelay {
        delay: delay + k,
        offset: delay + 1_000 + k,
    })
}

/// Valeurs de [`buffering_period`] et de [`pic_timing`].
fn values() -> SeiTiming {
    SeiTiming {
        buffering: Some(BufferingPeriod {
            nal: initial(1_000).to_vec(),
            vcl: initial(1_000).to_vec(),
            nal_alt: initial(3_000).to_vec(),
            vcl_alt: initial(3_000).to_vec(),
            concatenation: false,
            cpb_removal_delay_delta: Some(6),
            cpb_delay_offset: 3,
            dpb_delay_offset: 4,
        }),
        cpb_removal_delay: Some(8),
        dpb_output_delay: Some(8),
        unreadable: false,
    }
}

#[test]
fn sei_timing_values() {
    let nal = prefix(&[(0, buffering_period()), (1, pic_timing())]);
    let ctx = hinted_ctx(None);
    assert_eq!(ctx.sei_timing(&nal), values());
    // SEI suffixe, couche supérieure, autre unité, rien : aucune valeur.
    let mut suffix = nal.clone();
    suffix[0] = 40 << 1;
    let mut layer = nal.clone();
    layer[1] |= 1 << 3;
    for other in [suffix, layer, vec![0x46, 0x01, 0x50], vec![0x4E], vec![]] {
        assert_eq!(ctx.sei_timing(&other), SeiTiming::default(), "{other:x?}");
    }
}

#[test]
fn truncated_sei_is_none() {
    let ctx = hinted_ctx(None);
    let none = SeiTiming {
        unreadable: true,
        ..SeiTiming::default()
    };
    for (ty, payload) in [(0, buffering_period()), (1, pic_timing())] {
        for n in 0..payload.len() {
            let nal = prefix(&[(ty, payload[..n].to_vec())]);
            assert_eq!(ctx.sei_timing(&nal), none, "{ty}, {n}");
        }
    }
    let whole = prefix(&[(0, buffering_period()), (1, pic_timing())]);
    for n in 3..whole.len() - 1 {
        assert!(ctx.sei_timing(&whole[..n]).unreadable, "{n}");
    }
    // Ni HRD dans le SPS, ni VPS reçu : le HRD peut être dans le VPS.
    let mut lost = with(&[sps_bytes(&hd())]);
    lost.set_sei_sps(Some(0));
    assert_eq!(lost.sei_timing(&whole), none);
    // HRD coupé dans le SPS : ses longueurs ne sont pas sûres.
    let mut sps = sps_bytes(&hinted_sps(None));
    sps.truncate(sps.len() - 4);
    let mut cut = with(&[vps_bytes(&VpsB::basic())]);
    cut.parse(&sps, true, &mut Fast);
    cut.set_sei_sps(Some(0));
    let hrd = cut.sps(0).unwrap().vui.as_ref().unwrap().hrd.as_ref();
    assert!(hrd.is_some_and(|h| !h.complete));
    assert_eq!(cut.sei_timing(&whole), none);
}

/// `low_delay_hrd_flag` du HRD retenu, dans les faits.
#[test]
fn low_delay_hrd_reaches_the_facts() {
    let of = |low_delay| {
        let mut b = hinted_sps(None);
        let hrd = b.vui.as_mut().unwrap().timing.as_mut().unwrap();
        hrd.hrd.as_mut().unwrap().layers = vec![LayerB {
            low_delay,
            ..LayerB::default()
        }];
        let ctx = with(&[vps_bytes(&VpsB::basic()), sps_bytes(&b)]);
        facts(ctx.sps(0).unwrap(), ctx.vps(0), None).low_delay_hrd
    };
    assert_eq!((of(true), of(false)), (Some(true), Some(false)));
    let ctx = with(&[vps_bytes(&VpsB::basic()), sps_bytes(&hd())]);
    assert_eq!(
        facts(ctx.sps(0).unwrap(), ctx.vps(0), None).low_delay_hrd,
        None
    );
}

/// HRD NAL et VCL à deux CPB, aux longueurs `minus1` + 1 ; [`buffering_period`] et [`pic_timing`]
/// sont écrits pour [23, 15, 9].
fn hrd_of_lengths(lengths_minus1: [u8; 3]) -> HrdB {
    HrdB {
        lengths_minus1,
        ..hinted_sps(None).vui.unwrap().timing.unwrap().hrd.unwrap()
    }
}

/// VPS d'un seul calque dont l'ensemble de couches 0 a le HRD `hrd`.
fn hrd_vps(hrd: HrdB) -> VpsB {
    VpsB {
        timing: Some(VpsTimingB {
            ticks: 1,
            scale: 50,
            poc: None,
            hrds: vec![(0, true, hrd)],
        }),
        ..VpsB::basic()
    }
}

/// SPS dont le VUI ne porte que `frame_field_info_present_flag` = 1.
fn frame_info_sps() -> SpsB {
    SpsB {
        vui: Some(VuiB {
            frame_field: true,
            ..VuiB::default()
        }),
        ..hd()
    }
}

fn hinted(units: &[Vec<u8>]) -> Context {
    let mut ctx = with(units);
    ctx.set_sei_sps(Some(0));
    ctx
}

fn unreadable() -> SeiTiming {
    SeiTiming {
        unreadable: true,
        ..SeiTiming::default()
    }
}

/// Sans VUI, `frame_field_info_present_flag` vaut 1 si la source est dite à la fois progressive et
/// entrelacée, sinon 0 (§E.3.1) ; HRD du VPS.
#[ma_trace::covers("SYN.SEI.04")]
#[test]
fn frame_field_info_is_inferred_without_vui() {
    let vps = vps_bytes(&hrd_vps(hrd_of_lengths([23, 23, 23])));
    for (progressive, interlaced) in [(true, true), (true, false), (false, true), (false, false)] {
        let mut sps = hd();
        sps.ptl.flags[0] = progressive;
        sps.ptl.flags[1] = interlaced;
        let ctx = hinted(&[vps.clone(), sps_bytes(&sps)]);
        let inferred = progressive && interlaced;
        let mut w = ma_bits::BitWriter::new();
        if inferred {
            w.u(4, 0); // pic_struct
            w.u(2, 1); // source_scan_type
            w.u(1, 0); // duplicate_flag
        }
        w.u(24, 0); // au_cpb_removal_delay_minus1
        w.u(24, 5); // pic_dpb_output_delay
        let nal = prefix(&[(1, w.finish())]);
        let (p, _) = read(&ctx, &nal);
        assert!(p.faults.is_empty(), "{:?}", p.faults);
        assert_eq!(info(&p).pic_struct, inferred.then_some(0));
        let want = SeiTiming {
            cpb_removal_delay: Some(1),
            dpb_output_delay: Some(5),
            ..SeiTiming::default()
        };
        assert_eq!(ctx.sei_timing(&nal), want, "{progressive}, {interlaced}");
    }
}

/// Plusieurs calques : les SEI non imbriquées suivent le HRD du point de fonctionnement entier
/// (§D.3.1), pas celui de l'ensemble 0. Rien n'est lu avec de mauvaises longueurs.
#[ma_trace::covers("SYN.SEI.04")]
#[test]
fn vps_hrd_needs_a_single_layer() {
    let nal = prefix(&[(0, buffering_period()), (1, pic_timing())]);
    // Ensemble 0 : autres longueurs, plus grandes ou plus petites ; ensemble 1 : les bonnes.
    for lengths in [[31, 31, 31], [9, 9, 9]] {
        let mut vps = hrd_vps(hrd_of_lengths(lengths));
        vps.max_layers_minus1 = 1;
        vps.max_layer_id = 1;
        vps.layer_sets = vec![vec![true, true]];
        let hrds = &mut vps.timing.as_mut().unwrap().hrds;
        hrds.push((1, true, hrd_of_lengths([23, 15, 9])));
        // Sans VUI : tout est opaque.
        let ctx = hinted(&[vps_bytes(&vps), sps_bytes(&hd())]);
        assert!(ctx.vps(0).unwrap().hrd.is_some());
        let (p, nodes) = read(&ctx, &nal);
        assert!(p.faults.is_empty(), "{:?}", p.faults);
        assert_eq!(names(&nodes, "sei_payload"), 2);
        assert!(!groups(&nodes).contains(&"buffering_period"));
        assert!(!groups(&nodes).contains(&"pic_timing"));
        assert_eq!(ctx.sei_timing(&nal), unreadable());
        // Avec les infos de trame : `pic_struct` se lit, la suite est opaque.
        let ctx = hinted(&[vps_bytes(&vps), sps_bytes(&frame_info_sps())]);
        let (p, nodes) = read(&ctx, &nal);
        assert!(p.faults.is_empty(), "{:?}", p.faults);
        assert_eq!(info(&p).pic_struct, Some(1));
        assert_eq!(names(&nodes, "sei_payload"), 2);
        assert_eq!(names(&nodes, "payload_bit_equal_to_one"), 0);
        assert_eq!(ctx.sei_timing(&nal), unreadable());
    }
}

/// Le HRD du SPS passe avant celui du VPS ; sans partie NAL ni VCL, il lui laisse la place.
#[ma_trace::covers("SYN.SEI.04")]
#[test]
fn sps_hrd_comes_before_the_vps_one() {
    let nal = prefix(&[(0, buffering_period()), (1, pic_timing())]);
    let other = vps_bytes(&hrd_vps(hrd_of_lengths([9, 9, 7])));
    let ctx = hinted(&[other, sps_bytes(&hinted_sps(None))]);
    assert_eq!(ctx.sei_timing(&nal), values());

    let mut empty = hinted_sps(None);
    let timing = empty.vui.as_mut().unwrap().timing.as_mut().unwrap();
    let hrd = timing.hrd.as_mut().unwrap();
    (hrd.nal, hrd.vcl) = (false, false);
    let good = vps_bytes(&hrd_vps(hrd_of_lengths([23, 15, 9])));
    let ctx = hinted(&[good, sps_bytes(&empty)]);
    assert_eq!(ctx.sei_timing(&nal), values());
    // VPS perdu : il portait peut-être les longueurs.
    let ctx = hinted(&[sps_bytes(&empty)]);
    assert_eq!(ctx.sei_timing(&nal), unreadable());
    // VPS sans HRD : le flux n'a pas de délais, et une `pic_timing` sans eux est lisible.
    let ctx = hinted(&[vps_bytes(&VpsB::basic()), sps_bytes(&empty)]);
    let frame_info = prefix(&[(1, vec![0x15])]);
    assert_eq!(ctx.sei_timing(&frame_info), SeiTiming::default());
}

/// Le HRD du VPS est celui de sa dernière sous-couche : inutilisable si le SPS en déclare moins.
#[test]
fn vps_hrd_needs_the_same_sub_layers() {
    let nal = prefix(&[(0, buffering_period()), (1, pic_timing())]);
    let mut hrd = hrd_of_lengths([23, 15, 9]);
    let top = LayerB {
        cpb_cnt_minus1: 3,
        ..LayerB::default()
    };
    hrd.layers.push(top);
    let mut vps = hrd_vps(hrd);
    vps.max_sub_minus1 = 1;
    vps.ptl.sub = vec![SubB::default()];
    vps.ordering = vec![[4, 2, 5]; 2];
    let ctx = hinted(&[vps_bytes(&vps), sps_bytes(&frame_info_sps())]);
    assert_eq!(ctx.vps(0).unwrap().hrd.as_ref().unwrap().cpb_cnt, 4);
    let (p, _) = read(&ctx, &nal);
    assert!(p.faults.is_empty(), "{:?}", p.faults);
    assert_eq!(ctx.sei_timing(&nal), unreadable());
}

/// Deux messages de la même sorte : le 1er gagne.
#[test]
fn first_timing_message_wins() {
    let mut w = ma_bits::BitWriter::new();
    w.u(7, 0);
    w.u(16, 99);
    w.u(10, 98);
    let later = w.finish();
    let mut other = buffering_period();
    other[8] ^= 0x10;
    let nal = prefix(&[
        (0, buffering_period()),
        (1, pic_timing()),
        (0, other.clone()),
        (1, later.clone()),
    ]);
    let ctx = hinted_ctx(None);
    assert_eq!(ctx.sei_timing(&nal), values());
    let alone = ctx.sei_timing(&prefix(&[(0, other), (1, later)]));
    assert_ne!(alone.buffering, values().buffering);
    assert_eq!(alone.cpb_removal_delay, Some(100));
}
