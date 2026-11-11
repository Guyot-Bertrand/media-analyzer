//! Détection d'un flux élémentaire vidéo brut par son contenu ([`detect_es`]) : corpus, flux
//! synthétiques (chaque condition de la règle et sa voisine) et robustesse.

use std::io::Read;

use ma_bits::{BitWriter, escape};
use ma_core::Codec;
use ma_es::detect_es;
use ma_testkit::corpus_file;
use proptest::prelude::*;

/// Tête de `MIB` octets au plus d'un fichier du corpus.
const MIB: u64 = 1 << 20;

fn head_of(name: &str) -> Vec<u8> {
    let mut head = Vec::new();
    std::fs::File::open(corpus_file(name))
        .unwrap()
        .take(MIB)
        .read_to_end(&mut head)
        .unwrap();
    head
}

/// Générateur pseudo-aléatoire déterministe (LCG).
fn random_bytes(seed: u64, n: usize) -> Vec<u8> {
    let mut s = seed;
    (0..n)
        .map(|_| {
            s = s
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (s >> 56) as u8
        })
        .collect()
}

#[ma_trace::covers("STRUCT.OPEN.03")]
#[test]
fn raw_es_codecs_are_detected() {
    for (name, codec) in [
        ("es_h264", Codec::H264),
        ("es_hevc", Codec::Hevc),
        ("es_mpeg2", Codec::Mpeg2),
        ("es_h264_bin", Codec::H264),
    ] {
        assert_eq!(detect_es(&head_of(name)), Some(codec), "{name}");
    }
    // Une tête de TS est écartée avant `detect_es` (règle `ma_ts::detect_format`, appliquée par
    // le lecteur d'ES bruts de `ma-open` ; testé dans `ma-open/tests/registry.rs`).
    let text = "Media Analyzer : ceci est un fichier texte, pas un flux vidéo.\n".repeat(4096);
    assert_eq!(detect_es(text.as_bytes()), None, "texte");
    assert_eq!(
        detect_es(&random_bytes(0x5EED_0010, 1 << 20)),
        None,
        "1 Mio aléatoire"
    );
    assert_eq!(detect_es(&[]), None, "vide");
}

// ---------------------------------------------------------------- flux synthétiques

/// NAL précédés d'un code de début de 4 octets.
fn stream(units: &[Vec<u8>]) -> Vec<u8> {
    let mut v = Vec::new();
    for u in units {
        v.extend_from_slice(&[0, 0, 0, 1]);
        v.extend_from_slice(u);
    }
    v
}

fn nal(header: &[u8], w: BitWriter) -> Vec<u8> {
    let mut v = header.to_vec();
    v.extend(escape(&w.finish()));
    v
}

fn h264_sps(profile: u8, level: u8, id: u32) -> Vec<u8> {
    let mut w = BitWriter::new();
    w.u(8, u64::from(profile));
    w.u(8, 0);
    w.u(8, u64::from(level));
    w.ue(id);
    w.ue(0); // log2_max_frame_num_minus4 (profil Main : pas de chroma_format_idc)
    w.ue(2); // pic_order_cnt_type
    w.u(1, 1); // rbsp_stop_one_bit
    nal(&[0x67], w)
}

fn h264_pps() -> Vec<u8> {
    let mut w = BitWriter::new();
    w.ue(0);
    w.ue(0);
    w.u(1, 1);
    nal(&[0x68], w)
}

fn idr_slice() -> Vec<u8> {
    vec![0x65, 0x88, 0x84, 0x00, 0x33]
}

#[test]
fn h264_needs_a_plausible_sps_then_a_pps() {
    let ok = stream(&[h264_sps(100, 40, 0), h264_pps(), idr_slice()]);
    assert_eq!(detect_es(&ok), Some(Codec::H264));
    for profile in [
        66, 77, 88, 100, 110, 122, 244, 44, 118, 128, 138, 139, 134, 135,
    ] {
        let s = stream(&[h264_sps(profile, 31, 0), h264_pps()]);
        assert_eq!(detect_es(&s), Some(Codec::H264), "profil {profile}");
    }
    for profile in [0, 65, 67, 101, 255] {
        let s = stream(&[h264_sps(profile, 31, 0), h264_pps()]);
        assert_eq!(detect_es(&s), None, "profil {profile}");
    }
    // Bornes et leurs voisines.
    assert_eq!(
        detect_es(&stream(&[h264_sps(77, 62, 31), h264_pps()])),
        Some(Codec::H264)
    );
    assert_eq!(detect_es(&stream(&[h264_sps(77, 63, 0), h264_pps()])), None);
    assert_eq!(
        detect_es(&stream(&[h264_sps(77, 30, 32), h264_pps()])),
        None
    );
    // PPS absent, ou seulement avant le SPS.
    assert_eq!(
        detect_es(&stream(&[h264_sps(77, 30, 0), idr_slice()])),
        None
    );
    assert_eq!(detect_es(&stream(&[h264_pps(), h264_sps(77, 30, 0)])), None);
    // SPS tronqué (illisible).
    assert_eq!(detect_es(&stream(&[vec![0x67, 77, 0], h264_pps()])), None);
    // `forbidden_zero_bit` à 1 : pas un SPS.
    let mut bad = h264_sps(77, 30, 0);
    bad[0] |= 0x80;
    assert_eq!(detect_es(&stream(&[bad, h264_pps()])), None);
}

/// En-tête de NAL HEVC de type `t`, couche `layer`, `nuh_temporal_id_plus1` = `tid1`.
fn hevc(t: u8, layer: u8, tid1: u8) -> Vec<u8> {
    vec![
        (t << 1) | (layer >> 5),
        ((layer & 0x1F) << 3) | tid1,
        0x0C,
        0x01,
        0xFF,
    ]
}

#[test]
fn hevc_needs_vps_sps_and_pps_with_valid_headers() {
    let ok = stream(&[hevc(32, 0, 1), hevc(33, 0, 1), hevc(34, 0, 1)]);
    assert_eq!(detect_es(&ok), Some(Codec::Hevc));
    // Ordre indifférent.
    let any = stream(&[hevc(34, 0, 1), hevc(32, 0, 1), hevc(33, 0, 1)]);
    assert_eq!(detect_es(&any), Some(Codec::Hevc));
    for missing in [32, 33, 34] {
        let units: Vec<Vec<u8>> = [32, 33, 34]
            .into_iter()
            .filter(|&t| t != missing)
            .map(|t| hevc(t, 0, 1))
            .collect();
        assert_eq!(detect_es(&stream(&units)), None, "sans NAL {missing}");
    }
    // Couche 1 ou sous-couche temporelle 2 (`nuh_temporal_id_plus1` = 2), ou 0 (interdit).
    for (layer, tid1) in [(1, 1), (0, 2), (0, 0)] {
        let s = stream(&[hevc(32, 0, 1), hevc(33, layer, tid1), hevc(34, 0, 1)]);
        assert_eq!(detect_es(&s), None, "couche {layer}, tid+1 {tid1}");
    }
    let mut forbidden = hevc(33, 0, 1);
    forbidden[0] |= 0x80;
    let s = stream(&[hevc(32, 0, 1), forbidden, hevc(34, 0, 1)]);
    assert_eq!(detect_es(&s), None, "forbidden_zero_bit");
}

/// `sequence_header` MPEG-2 (`00 00 01 B3`).
fn seq_header(w: u64, h: u64, aspect: u64, rate: u64) -> Vec<u8> {
    let mut b = BitWriter::new();
    b.u(12, w);
    b.u(12, h);
    b.u(4, aspect);
    b.u(4, rate);
    b.u(18, 15_000);
    b.u(1, 1);
    b.u(10, 112);
    b.u(3, 0);
    let mut v = vec![0, 0, 1, 0xB3];
    v.extend(b.finish());
    v
}

#[test]
fn mpeg2_needs_a_plausible_sequence_header() {
    assert_eq!(detect_es(&seq_header(720, 576, 2, 3)), Some(Codec::Mpeg2));
    for (aspect, rate) in [(1, 1), (4, 8)] {
        assert_eq!(
            detect_es(&seq_header(720, 576, aspect, rate)),
            Some(Codec::Mpeg2),
            "aspect {aspect}, cadence {rate}"
        );
    }
    for (w, h, aspect, rate) in [
        (0, 576, 2, 3),
        (720, 0, 2, 3),
        (720, 576, 0, 3),
        (720, 576, 5, 3),
        (720, 576, 2, 0),
        (720, 576, 2, 9),
    ] {
        assert_eq!(
            detect_es(&seq_header(w, h, aspect, rate)),
            None,
            "{w}x{h}, aspect {aspect}, cadence {rate}"
        );
    }
    // En-tête coupé avant `frame_rate_code`.
    assert_eq!(detect_es(&[0, 0, 1, 0xB3, 0x2D, 0x02]), None);
}

#[test]
fn program_stream_pack_is_not_raw_es() {
    // Pack PS (`00 00 01 BA`) suivi d'un en-tête de séquence valide : flux de programme.
    let mut ps = vec![0, 0, 1, 0xBA, 0x44, 0, 4, 0, 4, 1, 1, 0x89, 0xC3, 0xF8];
    ps.extend(seq_header(720, 576, 2, 3));
    assert_eq!(detect_es(&ps), None, "pack PS");
    let mut sys = vec![0, 0, 1, 0xBB, 0, 12];
    sys.extend(stream(&[h264_sps(100, 40, 0), h264_pps()]));
    assert_eq!(detect_es(&sys), None, "en-tête système PS");
}

#[test]
fn first_matching_codec_wins() {
    // HEVC avant H.264.
    let mut s = stream(&[h264_sps(77, 30, 0), h264_pps()]);
    assert_eq!(detect_es(&s), Some(Codec::H264));
    s.extend(stream(&[hevc(32, 0, 1), hevc(33, 0, 1), hevc(34, 0, 1)]));
    assert_eq!(detect_es(&s), Some(Codec::Hevc));
    // Un en-tête de séquence MPEG-2 (`B3`, bit de poids fort à 1) écarte les deux : MPEG-2.
    let mut m = seq_header(720, 576, 2, 3);
    m.extend(s);
    assert_eq!(detect_es(&m), Some(Codec::Mpeg2));
}

proptest! {
    #[ma_trace::covers("SYN.ROBUST.01")]
    #[test]
    fn detect_es_never_panics(data in proptest::collection::vec(any::<u8>(), 0..4096)) {
        let _ = detect_es(&data);
    }

    #[test]
    fn detect_es_never_panics_on_start_codes(
        parts in proptest::collection::vec((any::<u8>(), proptest::collection::vec(any::<u8>(), 0..12)), 0..64)
    ) {
        let mut data = Vec::new();
        for (code, body) in parts {
            data.extend_from_slice(&[0, 0, 1, code]);
            data.extend(body);
        }
        let _ = detect_es(&data);
    }
}

/// ES MPEG-2 encodé par `ffmpeg` (outil de génération) : `testsrc2` 50 images, `rate` = `-q:v` ou
/// `-b:v`.
fn ffmpeg_mpeg2(size: &str, rate: (&str, &str)) -> Vec<u8> {
    let out = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-f", "lavfi", "-i"])
        .arg(format!("testsrc2=size={size}:rate=25"))
        .args(["-frames:v", "50", "-c:v", "mpeg2video", rate.0, rate.1])
        .args(["-f", "mpeg2video", "-"])
        .output()
        .expect("ffmpeg absent");
    assert!(out.status.success(), "ffmpeg : {size} {rate:?}");
    out.stdout
}

#[ma_trace::covers("STRUCT.OPEN.03")]
#[test]
fn mpeg2_slices_are_not_taken_for_h264_parameter_sets() {
    // Codes de tranche `07`/`27` (lus comme un SPS H.264) et `08`/`28` (un PPS) : relevés par la
    // relecture de T10 sur q8 (576, 720, 1080), 2 Mbit/s (576, 720) et 8 Mbit/s (1080).
    let mut cases: Vec<(&str, (&str, &str))> = Vec::new();
    for size in ["720x576", "1280x720", "1920x1080"] {
        for rate in [("-q:v", "8"), ("-b:v", "2M"), ("-b:v", "8M")] {
            cases.push((size, rate));
        }
    }
    for q in ["2", "4", "16", "31"] {
        cases.push(("720x576", ("-q:v", q)));
    }
    for (size, rate) in cases {
        let es = ffmpeg_mpeg2(size, rate);
        let head = &es[..es.len().min(1 << 20)];
        assert_eq!(detect_es(head), Some(Codec::Mpeg2), "{size} {rate:?}");
    }
    // Non-régression : les ES H.264 et HEVC du corpus.
    for (name, codec) in [
        ("es_h264", Codec::H264),
        ("es_h264_bin", Codec::H264),
        ("es_hevc", Codec::Hevc),
    ] {
        assert_eq!(detect_es(&head_of(name)), Some(codec), "{name}");
    }
}

#[test]
fn h264_parameter_sets_need_nal_ref_idc() {
    // SPS ou PPS de `nal_ref_idc` 0 (interdit, 7.4.1) : pas un ES H.264.
    let mut sps = h264_sps(77, 30, 0);
    sps[0] = 0x07;
    assert_eq!(detect_es(&stream(&[sps, h264_pps()])), None);
    let mut pps = h264_pps();
    pps[0] = 0x08;
    assert_eq!(detect_es(&stream(&[h264_sps(77, 30, 0), pps])), None);
    // `nal_ref_idc` 1 suffit.
    let mut sps = h264_sps(77, 30, 0);
    sps[0] = 0x27;
    let mut pps = h264_pps();
    pps[0] = 0x28;
    assert_eq!(detect_es(&stream(&[sps, pps])), Some(Codec::H264));
}

#[test]
fn a_start_code_with_forbidden_bit_rules_out_h264_and_hevc() {
    // Un seul code de début suivi d'un octet ≥ 0x80 (en MPEG-2 : `B3`, `B5`, `B8`, `B2`…) :
    // ce n'est ni du H.264 ni du HEVC, même avec des en-têtes valides par ailleurs.
    let marker = vec![0xB5, 0x14];
    let h264 = stream(&[h264_sps(77, 30, 0), h264_pps(), marker.clone()]);
    assert_eq!(detect_es(&h264), None);
    let hevc = stream(&[hevc(32, 0, 1), marker, hevc(33, 0, 1), hevc(34, 0, 1)]);
    assert_eq!(detect_es(&hevc), None);
}

#[test]
fn stream_starting_mid_access_unit_is_detected() {
    // Fichier coupé au milieu d'une AU : les octets de tête (fin de tranche, sans code de début)
    // ne gênent pas la détection.
    for (name, codec, cut) in [
        ("es_h264", Codec::H264, 12_345),
        ("es_hevc", Codec::Hevc, 7_777),
        ("es_mpeg2", Codec::Mpeg2, 20_001),
    ] {
        let head = head_of(name);
        assert_eq!(detect_es(&head[cut..]), Some(codec), "{name}");
    }
}
