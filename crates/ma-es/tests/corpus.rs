//! Découpage et classification sur le corpus généré, comparés à `ffprobe`.
//!
//! Le flux élémentaire vient de `ffmpeg -c copy` (concaténation exacte des paquets vus par
//! `ffprobe`, vérifiée par `es_is_the_concatenation_of_ffprobe_packets`).

// Offsets et tailles de tests : bornés par construction (fichiers de quelques Mo).
#![allow(clippy::cast_possible_truncation)]

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use ma_core::{Codec, ParamKind, PictureType};
use ma_es::{
    AuBoundary, AuFramer, EsEvent, Field, FramerOptions, NalLeading, ParamSet, ParamSetEvent, Poc,
    PocWalker, RapClass, SyntaxLevel, framer, framer_with, units,
};
use ma_testkit::{corpus_file, ffmpeg_es, ffprobe_packets, manifest};
use proptest::prelude::*;

/// Découpeur en `SyntaxLevel::Full` (le défaut est `IndexOnly`).
fn full_framer(codec: Codec) -> Box<dyn AuFramer> {
    framer_with(
        codec,
        FramerOptions {
            syntax: SyntaxLevel::Full,
        },
    )
}

fn codec_of(name: &str) -> Codec {
    match manifest(name).codec.as_str() {
        "h264" => Codec::H264,
        "hevc" => Codec::Hevc,
        "mpeg2video" => Codec::Mpeg2,
        other => panic!("codec inattendu : {other}"),
    }
}

/// Flux élémentaire de `name`, extrait une seule fois par processus.
fn es_of(name: &'static str) -> &'static [u8] {
    static CACHE: OnceLock<Mutex<HashMap<&'static str, &'static [u8]>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Mutex::default);
    let mut map = cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    map.entry(name)
        .or_insert_with(|| Vec::leak(ffmpeg_es(&corpus_file(name))))
}

/// Découpe `es` en morceaux de `chunk` octets.
fn frame(codec: Codec, es: &[u8], chunk: usize) -> Vec<AuBoundary> {
    let mut f = full_framer(codec);
    let mut out = Vec::new();
    for c in es.chunks(chunk) {
        f.push(c, &mut out);
    }
    f.finish(&mut out);
    out
}

fn frame_file(name: &'static str) -> Vec<AuBoundary> {
    frame(codec_of(name), es_of(name), 1 << 16)
}

/// Plage `[start, end)` privée de ses octets nuls de tête et de fin.
fn core(es: &[u8], start: u64, end: u64) -> (u64, u64) {
    let s = &es[start as usize..end as usize];
    let Some(last) = s.iter().rposition(|&b| b != 0) else {
        return (end, end);
    };
    let first = s.iter().position(|&b| b != 0).unwrap_or(0);
    (start + first as u64, start + last as u64 + 1)
}

#[test]
fn es_is_the_concatenation_of_ffprobe_packets() {
    for name in ["h264_720p_closed", "hevc_720p_main10", "mpeg2_576i_closed"] {
        let total: u64 = ffprobe_packets(&corpus_file(name))
            .iter()
            .map(|p| u64::from(p.size))
            .sum();
        assert_eq!(total, es_of(name).len() as u64, "{name}");
    }
}

#[ma_trace::covers("DATA.PIC.01")]
#[test]
fn au_count_and_sizes_match_ffprobe() {
    // AU dont la taille brute diffère de ffprobe (octets nuls seulement, voir plus bas). H.264 :
    // ffprobe commence aussi au `zero_byte`, aucun écart. HEVC : le décalage d'un octet de
    // chaque début n'est pas compensé à la 1re et à la dernière AU. MPEG-2 : le code de début
    // fait 3 octets, un `00` qui le précède finit l'AU précédente, comme chez ffprobe : aucun
    // écart (ces `00` sont parfois des données de la dernière tranche, voir `ma-ts`,
    // `framemd5_oracle_checks_out_on_the_generated_corpus`).
    for (name, expected_raw_diff) in [
        ("h264_720p_closed", 0),
        ("hevc_720p_main10", 2),
        ("mpeg2_576i_closed", 0),
        ("h264_1080i_mbaff", 0),
        ("hevc_720p_open_gop", 2),
        ("h264_720p_recovery", 0),
    ] {
        let es = es_of(name);
        let packets = ffprobe_packets(&corpus_file(name));
        let aus = frame_file(name);
        assert_eq!(aus.len(), packets.len(), "{name} : nombre d'AU");
        assert_eq!(aus.last().unwrap().end, es.len() as u64, "{name}");
        let mut p_start = 0u64;
        let mut raw_diff = 0usize;
        for (k, (au, p)) in aus.iter().zip(&packets).enumerate() {
            let p_end = p_start + u64::from(p.size);
            // `trailing_zero_8bits` : ffprobe coupe au `00 00 01` et laisse le `zero_byte` qui
            // le précède (code de début de 4 octets) à la fin de l'AU précédente (HEVC) ; nous
            // coupons avant ce `zero_byte`. L'écart ne porte que sur des octets nuls : la
            // comparaison les retire aux deux bouts.
            assert_eq!(
                core(es, au.start, au.end),
                core(es, p_start, p_end),
                "{name} AU {k} : [{}, {}) contre [{p_start}, {p_end}) (ffprobe)",
                au.start,
                au.end
            );
            if au.end - au.start != u64::from(p.size) {
                raw_diff += 1;
            }
            assert_eq!(
                au.meta.rap != RapClass::None,
                p.key,
                "{name} AU {k} : RAP {:?} contre key={}",
                au.meta.rap,
                p.key
            );
            p_start = p_end;
        }
        assert_eq!(
            raw_diff, expected_raw_diff,
            "{name} : AU de taille brute différente (octets nuls seulement)"
        );
    }
}

#[test]
fn hevc_open_gop_has_cra_and_rasl() {
    let aus = frame_file("hevc_720p_open_gop");
    assert_eq!(aus.len(), 250);
    assert_eq!(aus[0].meta.rap, RapClass::Idr);
    let cra: Vec<usize> = (0..aus.len())
        .filter(|&i| aus[i].meta.rap == RapClass::Cra)
        .collect();
    assert_eq!(cra.len(), 4, "CRA aux positions {cra:?}");
    assert!(cra.iter().all(|&i| aus[i].meta.picture == PictureType::I));
    assert!(cra.iter().all(|&i| aus[i].meta.first_vcl_type == 21));
    let rasl: Vec<usize> = (0..aus.len())
        .filter(|&i| aus[i].meta.leading == Some(NalLeading::Skippable))
        .collect();
    assert_ne!(rasl.len(), 0);
    for &r in &rasl {
        assert!(matches!(aus[r].meta.first_vcl_type, 8 | 9), "AU {r}");
        let last_rap = (0..r).rev().find(|&i| aus[i].meta.rap != RapClass::None);
        assert_eq!(
            last_rap.map(|i| aus[i].meta.rap),
            Some(RapClass::Cra),
            "RASL {r} : le RAP précédent doit être une CRA"
        );
    }
}

#[test]
fn h264_recovery_points() {
    let name = "h264_720p_recovery";
    let aus = frame_file(name);
    assert_eq!(aus.len(), 250);
    let idr: Vec<usize> = (0..aus.len())
        .filter(|&i| aus[i].meta.rap == RapClass::Idr)
        .collect();
    assert_eq!(idr, [0], "une seule IDR, en tête");
    let recovery: Vec<usize> = (0..aus.len())
        .filter(|&i| matches!(aus[i].meta.rap, RapClass::Recovery { .. }))
        .collect();
    assert_eq!(recovery.len(), 9);
    for &i in &recovery {
        // x264 (`open-gop=1`) écrit `recovery_frame_cnt = 0`.
        assert_eq!(
            aus[i].meta.rap,
            RapClass::Recovery {
                frame_cnt: 0,
                broken_link: false
            }
        );
        assert_eq!(aus[i].meta.picture, PictureType::I);
        assert_eq!(aus[i].meta.first_vcl_type, 1);
    }
    // Même positions que les paquets `key` de ffprobe.
    let keys: Vec<usize> = ffprobe_packets(&corpus_file(name))
        .iter()
        .enumerate()
        .filter(|(_, p)| p.key)
        .map(|(i, _)| i)
        .collect();
    let mut raps = idr.clone();
    raps.extend(&recovery);
    assert_eq!(raps, keys);
}

#[test]
fn mpeg2_gop_flags() {
    let aus = frame_file("mpeg2_576i_closed");
    assert_eq!(aus.len(), 125);
    let intra: Vec<usize> = (0..aus.len())
        .filter(|&i| aus[i].meta.rap != RapClass::None)
        .collect();
    assert_eq!(intra, (0..10).map(|k| k * 13).collect::<Vec<_>>());
    for &i in &intra {
        assert_eq!(
            aus[i].meta.rap,
            RapClass::Intra {
                closed_gop: true,
                broken_link: false
            },
            "AU {i}"
        );
        assert_eq!(aus[i].meta.picture, PictureType::I);
        assert!(aus[i].meta.params.contains(ParamSet::SEQ_HEADER));
        assert!(aus[i].meta.params.contains(ParamSet::SEQ_EXT));
    }
    // Images entières (pas d'images de champ), références I et P seulement.
    for au in &aus {
        assert_eq!(au.meta.field, Field::Frame);
        assert_eq!(au.meta.reference, au.meta.picture != PictureType::B);
    }
    assert!(aus.iter().any(|a| a.meta.picture == PictureType::B));
}

#[ma_trace::covers("NAV.THUMB.02")]
#[test]
fn params_present_in_au() {
    let hevc = frame_file("hevc_720p_main10");
    assert_eq!(hevc[0].meta.rap, RapClass::Idr);
    assert_eq!(
        hevc[0].meta.params.labels(Codec::Hevc),
        ["VPS", "SPS", "PPS", "SEI"]
    );
    assert!(hevc[0].meta.params.contains(ParamSet::AUD));
    assert_eq!(hevc[1].meta.params.labels(Codec::Hevc), Vec::<&str>::new());
    let h264 = frame_file("h264_720p_closed");
    assert_eq!(
        h264[0].meta.params.labels(Codec::H264),
        ["SPS", "PPS", "SEI"]
    );
    let mpeg2 = frame_file("mpeg2_576i_closed");
    assert_eq!(mpeg2[0].meta.params.labels(Codec::Mpeg2), ["SH", "GH"]);
    assert_eq!(
        mpeg2[1].meta.params.labels(Codec::Mpeg2),
        Vec::<&str>::new()
    );
}

#[test]
fn mbaff_is_one_au_per_frame() {
    let aus = frame_file("h264_1080i_mbaff");
    assert_eq!(aus.len(), 100);
    assert!(aus.iter().all(|a| a.meta.field == Field::Frame));
    assert!(aus.iter().all(|a| a.meta.frame_num.is_some()));
    assert_eq!(
        aus.iter().filter(|a| a.meta.rap == RapClass::Idr).count(),
        4
    );
}

#[test]
fn closed_h264_frame_num_and_reference() {
    let aus = frame_file("h264_720p_closed");
    assert_eq!(aus.len(), 250);
    for au in &aus {
        if au.meta.rap == RapClass::Idr {
            assert_eq!(au.meta.frame_num, Some(0));
            assert!(au.meta.reference);
            assert_eq!(au.meta.first_vcl_type, 5);
        }
    }
    assert!(aus.iter().any(|a| !a.meta.reference));
}

/// 2 premiers Mo de l'ES de `name`.
fn head(name: &'static str) -> &'static [u8] {
    let es = es_of(name);
    &es[..es.len().min(2 << 20)]
}

fn chunked(codec: Codec, es: &[u8], sizes: &[usize]) -> Vec<AuBoundary> {
    let mut f = full_framer(codec);
    let mut out = Vec::new();
    let mut pos = 0;
    for &n in sizes.iter().cycle() {
        if pos >= es.len() {
            break;
        }
        let end = (pos + n).min(es.len());
        f.push(&es[pos..end], &mut out);
        pos = end;
    }
    f.finish(&mut out);
    out
}

fn reference(name: &'static str) -> &'static [AuBoundary] {
    static CACHE: OnceLock<Mutex<HashMap<&'static str, &'static [AuBoundary]>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Mutex::default);
    let mut map = cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    map.entry(name).or_insert_with(|| {
        let aus = frame(codec_of(name), head(name), usize::MAX);
        assert!(aus.len() > 20, "{name} : {} AU seulement", aus.len());
        Vec::leak(aus)
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(16))]

    #[test]
    fn framing_is_independent_of_chunking(
        sizes in proptest::collection::vec(
            prop_oneof![1usize..=4, 5usize..=300, 1000usize..=300_000],
            1..48,
        ),
        hevc in any::<bool>(),
    ) {
        let name = if hevc { "hevc_720p_main10" } else { "h264_720p_closed" };
        let got = chunked(codec_of(name), head(name), &sizes);
        prop_assert_eq!(got.as_slice(), reference(name));
    }
}

#[test]
fn closed_gop_file_has_no_captions() {
    let aus = frame_file("h264_720p_closed");
    assert!(aus.len() > 100);
    assert!(aus.iter().all(|a| !a.meta.captions));
}

/// Découpage et événements d'un fichier d'ES brut du corpus, poussé par blocs de 64 Kio.
fn raw_events(name: &str) -> (Vec<u8>, Vec<AuBoundary>, Vec<EsEvent>) {
    let es = std::fs::read(corpus_file(name)).unwrap();
    let mut f = full_framer(codec_of(name));
    let mut out = Vec::new();
    let mut ev = Vec::new();
    for c in es.chunks(1 << 16) {
        f.push(c, &mut out);
        f.events(&mut ev);
    }
    f.finish(&mut out);
    f.events(&mut ev);
    (es, out, ev)
}

#[test]
fn param_set_event_only_on_content_change() {
    // SPS et PPS répétés, identiques, à chaque IDR : un événement par contenu.
    let (es, aus, ev) = raw_events("es_h264");
    assert!(
        aus.iter()
            .filter(|a| a.meta.params.contains(ParamSet::SPS))
            .count()
            > 2
    );
    let sets: Vec<&ParamSetEvent> = ev
        .iter()
        .filter_map(|e| match e {
            EsEvent::ParamSet(p) => Some(p),
            EsEvent::Fault(_) => None,
        })
        .collect();
    assert_eq!(sets.len(), 2, "{sets:?}");
    assert_eq!(
        (sets[0].kind, sets[0].serial, sets[0].dep),
        (ParamKind::Sps, 0, None)
    );
    assert_eq!(
        (sets[1].kind, sets[1].serial, sets[1].dep),
        (ParamKind::Pps, 1, Some(0))
    );
    for s in sets {
        let at = s.es_offset as usize;
        assert_eq!(&es[at - 3..at], [0, 0, 1]);
        assert_eq!(&s.bytes[..], &es[at..at + s.bytes.len()]);
        // L'unité s'arrête au code de début suivant.
        assert_eq!(&es[at + s.bytes.len()..at + s.bytes.len() + 2], [0, 0]);
    }
}

#[test]
fn clean_raw_es_files_give_no_fault_event() {
    for name in ["es_h264", "es_hevc", "es_mpeg2"] {
        let (_, aus, ev) = raw_events(name);
        assert!(aus.len() > 100, "{name}");
        let faults: Vec<&EsEvent> = ev
            .iter()
            .filter(|e| matches!(e, EsEvent::Fault(_)))
            .collect();
        assert!(faults.is_empty(), "{name} : {faults:?}");
        assert!(
            ev.iter().any(|e| matches!(e, EsEvent::ParamSet(_))),
            "{name}"
        );
    }
}

/// Couleurs déclarées de chaque AU de `name`, AU par AU dans l'ordre `order` (rangs de décodage).
fn declared(name: &'static str, order: &[usize]) -> Vec<ma_es::DeclaredColors> {
    let es: &[u8] = if manifest(name).has("raw_es") {
        Vec::leak(std::fs::read(corpus_file(name)).unwrap())
    } else {
        es_of(name)
    };
    let aus = frame(codec_of(name), es, 1 << 16);
    let mut t = ma_es::ColorTracker::new(codec_of(name));
    order
        .iter()
        .map(|&i| t.au(&es[aus[i].start as usize..aus[i].end as usize]))
        .collect()
}

#[test]
fn color_tracker_reads_the_active_sequence_colors() {
    let none = ma_es::DeclaredColors::default();
    let colors = |m, f| ma_es::DeclaredColors {
        matrix_coefficients: m,
        full_range: f,
    };
    // `h264_720p_full_range` : BT.601 (6) en plage pleine ; `h264_576p_bt601` : 6, limitée.
    assert!(
        declared("h264_720p_full_range", &[0, 1, 2, 25])
            .iter()
            .all(|&c| c == colors(Some(6), Some(true)))
    );
    assert!(
        declared("h264_576p_bt601", &[0, 1, 25])
            .iter()
            .all(|&c| c == colors(Some(6), Some(false)))
    );
    assert!(
        declared("h264_720p_unspecified", &[0, 1, 25])
            .iter()
            .all(|&c| c == none)
    );
    // `h264_size_change` : 1re séquence (images 0 à 9, GOP de 5) sans couleurs, 2e (10 à 19) en
    // BT.709 (1) pleine. Commencé par la 2e séquence puis revenu à la 1re (chaque saut part d'un
    // point d'accès, comme le navigateur) : rien d'hérité.
    let sc = declared("h264_size_change", &[15, 16, 5, 6, 10, 0, 15, 19]);
    let second = colors(Some(1), Some(true));
    assert_eq!(
        sc,
        [second, second, none, none, second, none, second, second]
    );
    // MPEG-2 sans `sequence_display_extension` colorée : rien de déclaré.
    assert!(
        declared("mpeg2_576i_open", &[0, 1])
            .iter()
            .all(|&c| c == none)
    );
    // HEVC (x265) : plage limitée déclarée, matrice non précisée.
    assert!(
        declared("hevc_720p_main10", &[0, 1])
            .iter()
            .all(|&c| c == colors(None, Some(false)))
    );
}

/// POC suivi par le découpeur (`IndexOnly` : 1re tranche sur 64 octets) : celui du parcours à la
/// demande ; une séquence vidéo codée par IDR.
#[ma_trace::covers("SYN.HEVC.RECOVERY.01")]
#[test]
fn framer_poc_matches_the_walk() {
    for name in [
        "hevc_720p_open_gop",
        "hevc_720p_open_gop_from_cra",
        "hevc_720p_main10",
        "hevc_recovery",
        "hevc_interlaced_fields",
    ] {
        let es = es_of(name);
        let mut f = framer(Codec::Hevc);
        let mut aus = Vec::new();
        f.push(es, &mut aus);
        f.finish(&mut aus);
        let mut walk = PocWalker::new(Codec::Hevc, &[]);
        for (i, a) in aus.iter().enumerate() {
            let want = walk.next(&es[a.start as usize..a.end as usize]);
            assert!(want.is_some(), "{name} {i}");
            assert_eq!(a.meta.poc.map(|p| p.value), want, "{name} {i}");
        }
        // Une séquence par IDR, et une par CRA de tête.
        let starts = (0..aus.len())
            .filter(|&i| i == 0 || aus[i].meta.rap == RapClass::Idr)
            .count();
        let last = aus.last().and_then(|a| a.meta.poc).map(|p| p.cvs);
        assert_eq!(last, Some(starts as u32), "{name}");
    }
}

/// L'image qui suit une fin de séquence HEVC ouvre une séquence vidéo codée, même CRA (qui, au
/// milieu d'un flux, n'en ouvre pas) ; une seule fois.
#[test]
fn hevc_end_of_sequence_opens_a_coded_video_sequence() {
    let es = es_of("hevc_720p_open_gop");
    let plain = frame_file("hevc_720p_open_gop");
    let cra = (1..plain.len())
        .find(|&i| plain[i].meta.rap == RapClass::Cra)
        .unwrap();
    let cvs =
        |aus: &[AuBoundary]| -> Vec<u32> { aus.iter().map(|a| a.meta.poc.unwrap().cvs).collect() };
    let before = cvs(&plain);
    assert_eq!(before[cra - 1], before[cra]);
    let cut = plain[cra].start as usize;
    let data = [&es[..cut], &[0, 0, 1, 36 << 1, 1], &es[cut..]].concat();
    let aus = frame(Codec::Hevc, &data, 1 << 16);
    assert!(aus[cra - 1].meta.ends.end_of_seq);
    let want: Vec<u32> = (0..)
        .zip(&before)
        .map(|(i, c)| c + u32::from(i >= cra))
        .collect();
    assert_eq!(cvs(&aus), want);
}

/// SEI « recovery point » HEVC : `recovery_poc_cnt`, `broken_link_flag`, `exact_match_flag`.
fn hevc_recovery_sei(cnt: i32, broken_link: bool, exact: bool) -> Vec<u8> {
    let mut w = ma_bits::BitWriter::new();
    w.se(cnt);
    w.u(1, u64::from(exact));
    w.u(1, u64::from(broken_link));
    let payload = w.finish();
    let mut v = vec![0, 0, 0, 1, 39 << 1, 1, 6, payload.len() as u8];
    v.extend(payload);
    v.push(0x80);
    v
}

/// SEI « recovery point » posé devant l'image `at` de `hevc_720p_open_gop` : point d'accès, sauf
/// sur une IRAP ou une image de tête ; les images décodées après lui mais sorties avant sont ses
/// images de tête, décodables à partir du POC que couvre un compte négatif, jusqu'à l'IRAP
/// suivante. Un point approché (`exact_match_flag` = 0) n'a pas d'image de tête.
#[ma_trace::covers("SYN.HEVC.RECOVERY.01")]
#[test]
fn hevc_recovery_point_and_its_leading_pictures() {
    let es = es_of("hevc_720p_open_gop");
    let plain = frame_file("hevc_720p_open_gop");
    let poc = |i: usize| plain[i].meta.poc.map(|p: Poc| p.value).unwrap();
    let with = |at: usize, cnt: i32, broken: bool, exact: bool| {
        // Devant la 1re tranche de l'image, après ses éventuels jeux.
        let au = &es[plain[at].start as usize..plain[at].end as usize];
        let (off, _) = units(Codec::Hevc, au)
            .find(|(_, u)| ma_es::is_slice(Codec::Hevc, (u[0] >> 1) & 0x3F))
            .unwrap();
        let cut = plain[at].start as usize + off - 3;
        let data = [
            &es[..cut],
            &hevc_recovery_sei(cnt, broken, exact),
            &es[cut..],
        ]
        .concat();
        let aus = frame(Codec::Hevc, &data, 1 << 16);
        assert_eq!(aus.len(), plain.len());
        aus
    };
    // 1re image, loin de l'IDR, suivie d'au moins deux images de POC inférieur.
    let at = (10..200)
        .find(|&i| {
            plain[i].meta.rap == RapClass::None
                && plain[i].meta.leading.is_none()
                && (1..=2).all(|k| plain[i + k].meta.leading.is_none() && poc(i + k) < poc(i))
        })
        .expect("image de référence suivie de B");
    let irap = (at..plain.len())
        .find(|&i| plain[i].meta.rap != RapClass::None)
        .unwrap();
    for (cnt, broken) in [(0, false), (3, true), (-1, false)] {
        let aus = with(at, cnt, broken, true);
        assert_eq!(
            aus[at].meta.rap,
            RapClass::PocRecovery {
                poc_cnt: cnt,
                broken_link: broken,
                exact: true
            }
        );
        let mut leading = 0;
        for i in 0..aus.len() {
            let want = if (at + 1..irap).contains(&i) && poc(i) < poc(at) {
                leading += 1;
                Some(if poc(i) >= poc(at) + cnt {
                    NalLeading::Decodable
                } else {
                    NalLeading::Skippable
                })
            } else {
                plain[i].meta.leading
            };
            assert_eq!(aus[i].meta.leading, want, "{cnt} image {i}");
        }
        assert!(leading >= 2, "{leading}");
    }
    let aus = with(at, 0, false, false);
    assert!(matches!(
        aus[at].meta.rap,
        RapClass::PocRecovery { exact: false, .. }
    ));
    assert!((0..aus.len()).all(|i| aus[i].meta.leading == plain[i].meta.leading));
    let cra = (0..plain.len())
        .find(|&i| plain[i].meta.rap == RapClass::Cra)
        .unwrap();
    assert_eq!(with(cra, 0, false, true)[cra].meta.rap, RapClass::Cra);
    assert_eq!(
        with(cra + 1, 0, false, true)[cra + 1].meta.rap,
        RapClass::None
    );
}
