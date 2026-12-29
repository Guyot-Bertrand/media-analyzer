//! Ce que déclare un jeu de paramètres ([`ma_es::stream_decl`]) et ce qui diffère entre deux
//! jeux ([`ma_es::param_diff`]), sur les configurations `avcC`/`hvcC` du corpus et un flux
//! MPEG-2 brut.

use ma_core::{Codec, Ratio};
use ma_es::{ColourDesc, param_diff, stream_decl, timing_decl, units};
use ma_testkit::bmff::find_boxes;
use ma_testkit::hevc::{self, HevcClock};
use ma_testkit::{corpus_file, manifest};

const STSD: [[u8; 4]; 6] = [*b"moov", *b"trak", *b"mdia", *b"minf", *b"stbl", *b"stsd"];

fn read(name: &str) -> Vec<u8> {
    std::fs::read(corpus_file(name)).expect("lecture du corpus")
}

/// Corps de la boîte de configuration `entry/config` (`avc1/avcC`, `hvc1/hvcC`).
fn config(bytes: &[u8], entry: [u8; 4], config: [u8; 4]) -> &[u8] {
    let mut path = STSD.to_vec();
    path.extend([entry, config]);
    let (o, size) = find_boxes(bytes, &path)[0];
    &bytes[o + 8..o + size]
}

fn u16_at(b: &[u8], at: usize) -> usize {
    usize::from(u16::from_be_bytes([b[at], b[at + 1]]))
}

/// Jeux de paramètres d'un `avcC` (SPS puis PPS).
fn avcc_units(c: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut at = 6;
    let mut take = |at: &mut usize, n: usize| {
        for _ in 0..n {
            let len = u16_at(c, *at);
            out.push(&c[*at + 2..*at + 2 + len]);
            *at += 2 + len;
        }
    };
    let sps = usize::from(c[5] & 0x1F);
    take(&mut at, sps);
    let pps = usize::from(c[at]);
    at += 1;
    take(&mut at, pps);
    out
}

/// Jeux de paramètres d'un `hvcC`, dans l'ordre de ses tableaux.
fn hvcc_units(c: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let arrays = c[22];
    let mut at = 23;
    for _ in 0..arrays {
        let n = u16_at(c, at + 1);
        at += 3;
        for _ in 0..n {
            let len = u16_at(c, at);
            out.push(&c[at + 2..at + 2 + len]);
            at += 2 + len;
        }
    }
    out
}

fn mp4_decl_sps() -> Vec<u8> {
    let bytes = read("mp4_decl");
    let c = config(&bytes, *b"avc1", *b"avcC");
    let sps = avcc_units(c)[0];
    assert_eq!(sps[0] & 0x1F, 7, "1er jeu de l'avcC : un SPS");
    sps.to_vec()
}

fn size_of(name: &str) -> (u32, u32) {
    let size = manifest(name).size;
    let (w, h) = size.split_once('x').expect("taille WxH");
    (w.parse().unwrap(), h.parse().unwrap())
}

fn rate(num: u32, den: u32) -> Option<Ratio> {
    Ratio::reduced(num.into(), den.into())
}

#[test]
fn h264_decl_from_mp4_decl_sps() {
    let bytes = read("mp4_decl");
    let c = config(&bytes, *b"avc1", *b"avcC");
    let d = stream_decl(Codec::H264, &avcc_units(c), None).expect("déclarations du SPS");
    assert_eq!(d.codec, Codec::H264);
    assert_eq!((d.seq.width, d.seq.height), (640, 360));
    assert_eq!(d.seq.sar, rate(1, 1));
    assert_eq!(d.seq.frame_rate, rate(25, 1));
    assert_eq!(
        d.colour,
        Some(ColourDesc {
            primaries: 1,
            transfer: 1,
            matrix: 1
        })
    );
    assert_eq!(d.full_range, Some(false));
    assert!(d.frame_timing, "fixed_frame_rate_flag et frame_mbs_only");
    assert_eq!(d.profile, 100);
    // Octets de l'avcC : AVCProfileIndication, profile_compatibility, AVCLevelIndication.
    assert_eq!(
        (d.profile, d.compat, d.level),
        (c[1], u32::from(c[2]), c[3])
    );
    assert_eq!((d.profile_space, d.tier), (None, None));
}

#[test]
fn hevc_decl_with_vps() {
    let bytes = read("mp4_hevc");
    let c = config(&bytes, *b"hvc1", *b"hvcC");
    let sets = hvcc_units(c);
    assert!(
        sets.iter().any(|u| (u[0] >> 1) & 0x3F == 32),
        "VPS dans l'hvcC"
    );
    let d = stream_decl(Codec::Hevc, &sets, None).expect("déclarations du SPS");
    assert_eq!(d.codec, Codec::Hevc);
    assert_eq!(d.profile_space, Some(c[1] >> 6));
    assert_eq!(d.tier, Some(c[1] & 0x20 != 0));
    assert_eq!(d.profile, c[1] & 0x1F);
    assert_eq!(d.compat, u32::from_be_bytes([c[2], c[3], c[4], c[5]]));
    assert_eq!(d.level, c[12]);
    assert_eq!((d.seq.width, d.seq.height), size_of("mp4_hevc"));
    assert_eq!(d.seq.frame_rate, rate(manifest("mp4_hevc").fps, 1));
}

#[test]
fn mpeg2_decl_from_sequence_header() {
    let bytes = read("es_mpeg2");
    let us: Vec<&[u8]> = units(Codec::Mpeg2, &bytes)
        .map(|(_, u)| u)
        .take(64)
        .collect();
    let d = stream_decl(Codec::Mpeg2, &us, None).expect("déclarations de la séquence");
    assert_eq!(d.codec, Codec::Mpeg2);
    assert_eq!((d.seq.width, d.seq.height), size_of("es_mpeg2"));
    assert_eq!(d.seq.frame_rate, rate(manifest("es_mpeg2").fps, 1));
    assert_eq!((d.profile, d.compat, d.level), (0, 0, 0));
    // Séquence entrelacée : la fréquence ne se compare pas à une durée d'échantillon.
    assert!(!d.frame_timing);
}

#[test]
fn param_diff_names_level() {
    let sps = mp4_decl_sps();
    let mut other = sps.clone();
    other[3] = other[3].wrapping_add(1);
    assert_eq!(param_diff(Codec::H264, &sps, &other), ["level_idc"]);
}

#[test]
fn param_diff_identical_empty() {
    let sps = mp4_decl_sps();
    assert_eq!(
        param_diff(Codec::H264, &sps, &sps.clone()),
        Vec::<&str>::new()
    );
}

#[test]
fn param_diff_bytes_only() {
    let sps = mp4_decl_sps();
    // Un octet nul de plus après `rbsp_trailing_bits` : mêmes champs, autres octets.
    let mut other = sps.clone();
    other.push(0);
    assert_eq!(param_diff(Codec::H264, &sps, &other), ["bytes"]);
}

#[test]
fn param_set_ids_of_configs() {
    use ma_core::ParamKind;
    use ma_es::param_set_ids;
    let bytes = read("mp4_decl");
    let sets = avcc_units(config(&bytes, *b"avc1", *b"avcC"));
    assert_eq!(
        param_set_ids(Codec::H264, &sets),
        [Some((ParamKind::Sps, 0)), Some((ParamKind::Pps, 0))]
    );
    let bytes = read("mp4_hevc");
    let sets = hvcc_units(config(&bytes, *b"hvc1", *b"hvcC"));
    let ids = param_set_ids(Codec::Hevc, &sets);
    assert!(ids.contains(&Some((ParamKind::Vps, 0))), "{ids:?}");
    assert!(ids.contains(&Some((ParamKind::Sps, 0))), "{ids:?}");
    assert!(ids.contains(&Some((ParamKind::Pps, 0))), "{ids:?}");
    // Une unité qui n'est pas un jeu (SEI, tranche) : `None`.
    assert_eq!(param_set_ids(Codec::H264, &[&[0x06, 0x05][..]]), [None]);
    let es = read("es_mpeg2");
    let us: Vec<&[u8]> = units(Codec::Mpeg2, &es).map(|(_, u)| u).take(1).collect();
    assert_eq!(
        param_set_ids(Codec::Mpeg2, &us),
        [Some((ParamKind::Mpeg2Sequence, 0))]
    );
}

/// Cadence retenue seulement si le flux la dit fixe.
#[test]
fn timing_decl_keeps_fixed_rates_only() {
    let h264 = timing_decl(Codec::H264, None, &mp4_decl_sps(), None).unwrap();
    assert_eq!((h264.frame_rate, h264.low_delay), (rate(25, 1), false));

    // x265 sans HRD : une horloge, mais aucune durée fixe d'image.
    let bytes = read("mp4_hevc");
    let sets = hvcc_units(config(&bytes, *b"hvc1", *b"hvcC"));
    let of = |kind| sets.iter().find(|u| (u[0] >> 1) & 0x3F == kind).copied();
    let hevc = timing_decl(Codec::Hevc, of(32), of(33).unwrap(), None).unwrap();
    assert_eq!((hevc.frame_rate, hevc.low_delay), (None, false));

    let bytes = read("es_mpeg2");
    let next = |from: usize, code: u8| {
        let at = bytes[from..].windows(4).position(|w| w == [0, 0, 1, code]);
        from + at.unwrap()
    };
    let start = next(0, 0xB3);
    let sequence = &bytes[start + 3..next(start, 0xB8)];
    let mpeg2 = timing_decl(Codec::Mpeg2, None, sequence, None).unwrap();
    let fps = manifest("es_mpeg2").fps;
    assert_eq!((mpeg2.frame_rate, mpeg2.low_delay), (rate(fps, 1), false));
    assert_eq!(timing_decl(Codec::H264, None, &[0x67], None), None);
}

/// Cadence fixe d'un HEVC progressif qui annonce `pic_struct` : elle dépend de lui (H.265, tableau E.7), donc
/// elle ne se dit qu'avec celui d'une image.
#[ma_trace::covers("TIME.CADENCE.01")]
#[test]
fn hevc_fixed_rate_follows_the_pic_struct_of_a_picture() {
    let set = |fixed, pic_struct| hevc::sps(Some(HevcClock { fixed, pic_struct }))[4..].to_vec();
    let timing = |set: &[u8], shown| timing_decl(Codec::Hevc, None, set, shown).unwrap();
    let decl = |set: &[u8], shown| stream_decl(Codec::Hevc, &[set], shown).unwrap();

    let told = set(true, true);
    for (shown, fps, comparable) in [
        (0, 50, true),
        (3, 25, true),
        (4, 25, true),
        (5, 25, false),
        (7, 50, false),
    ] {
        let t = timing(&told, Some(shown));
        assert_eq!(
            (t.frame_rate, t.wants_pic_struct),
            (rate(fps, 1), false),
            "{shown}"
        );
        let d = decl(&told, Some(shown));
        assert_eq!(d.seq.frame_rate, rate(fps, 1), "{shown}");
        assert_eq!(
            (d.frame_timing, d.wants_pic_struct),
            (comparable, false),
            "{shown}"
        );
    }
    let t = timing(&told, None);
    assert_eq!((t.frame_rate, t.wants_pic_struct), (None, true));
    let d = decl(&told, None);
    assert_eq!((d.frame_timing, d.wants_pic_struct), (false, true));

    // Rien n'est annoncé : le SPS suffit.
    let plain = set(true, false);
    let t = timing(&plain, None);
    assert_eq!((t.frame_rate, t.wants_pic_struct), (rate(50, 1), false));
    let d = decl(&plain, None);
    assert_eq!((d.frame_timing, d.wants_pic_struct), (true, false));

    // Sans cadence fixe, le tic n'est qu'une unité de temps : aucun `pic_struct` ne donne la durée d'une image.
    let free = set(false, true);
    assert_eq!(timing(&free, Some(0)).frame_rate, None);
    for shown in [None, Some(0), Some(3)] {
        let d = decl(&free, shown);
        assert_eq!(
            (d.frame_timing, d.wants_pic_struct),
            (false, false),
            "{shown:?}"
        );
    }
}
