//! L'image rendue est l'image demandée : numéro incrusté lu sur des images décodées par
//! libavcodec, en logiciel et en VA-API.

mod common;

use std::path::Path;
use std::sync::Arc;

use common::{
    Lcg, band, check, frame_bytes, is_not_decodable, md5_hex, navigator, never, oracle_walk,
    oracle_walk_steps, quiet_ffmpeg, require_vpp, source, whole,
};
use ma_decode::{
    AuSource, ConvertPath, DecodeEvent, DecodeMode, Leading, ModePref, NavConfig, NotDecodable,
    RapKind, start_for,
};
use ma_ffmpeg::FfmpegFactory;
use ma_testkit::{corpus_file, ffmpeg_framemd5, manifest, private_corpus, require_vaapi};
use ma_ts::TsAuSource;

#[ma_trace::covers("NAV.ORACLE.01")]
#[test]
fn oracle_h264_hevc_sw() {
    for name in ["h264_720p_closed", "hevc_720p_main10"] {
        oracle_walk(name, ModePref::SoftwareOnly, 50, whole);
    }
}

#[ma_trace::covers("NAV.ORACLE.01")]
#[test]
fn oracle_hevc_vaapi() {
    if !require_vaapi() {
        return;
    }
    let name = "hevc_720p_main10";
    oracle_walk(name, ModePref::Auto, 50, whole);
    if !require_vpp() {
        return;
    }
    // Mode réel et transferts : une bande 1:1 passe par la VPP (seule la bande est transférée),
    // l'image entière en 1:1 est un transfert pleine résolution.
    let mut nav = navigator(source(name), ModePref::Auto);
    let dims = manifest(name).dims();
    for p in [0, 1, 2, 120] {
        check(&mut nav, name, p, band(dims), 0);
    }
    assert_eq!(nav.mode(), DecodeMode::Hardware);
    let stats = nav.stats().decoder;
    assert!(stats.converted >= 4, "{stats:?}");
    assert_eq!(stats.path, ConvertPath::VaapiVpp);
    assert_eq!(stats.full_res_transfers, 0);
    check(&mut nav, name, 121, whole(dims), 0);
    let after = nav.stats().decoder;
    assert_eq!(
        after.full_res_transfers,
        after.converted - stats.converted,
        "{after:?}"
    );
    assert!(
        nav.take_events()
            .iter()
            .all(|e| !matches!(e, DecodeEvent::FellBackToSoftware { .. }))
    );
}

#[test]
fn h264_and_mpeg2_vaapi() {
    if !require_vaapi() {
        return;
    }
    for name in ["h264_720p_closed", "mpeg2_576i_closed"] {
        oracle_walk(name, ModePref::Auto, 10, band);
        let mut nav = navigator(source(name), ModePref::Auto);
        check(&mut nav, name, 3, band(manifest(name).dims()), 0);
        assert_eq!(nav.mode(), DecodeMode::Hardware, "{name}");
    }
}

/// Toutes les images RASL de `name`, demandées une à une de la dernière à la première (chaque
/// demande repart d'un RAP) : bon numéro (décalé de `offset`), sauf celles du premier CRA,
/// signalées non décodables. Rend (RASL correctes, RASL refusées).
fn rasl_frames(name: &str, pref: ModePref, offset: u32) -> (u32, u32) {
    let src = source(name);
    let vp = band(manifest(name).dims());
    let mut nav = navigator(src.clone(), pref);
    let mut rasl: Vec<_> = (0..src.len())
        .map(|d| src.entry(d).unwrap())
        .filter(|e| e.leading == Leading::Skippable)
        .collect();
    rasl.sort_by_key(|e| std::cmp::Reverse(e.pres_idx));
    let (mut ok, mut refused) = (0, 0);
    for e in rasl {
        match start_for(&*src, e.decode_idx) {
            Ok(start) => {
                assert!(start < e.decode_idx);
                check(&mut nav, name, e.pres_idx, vp, offset);
                ok += 1;
            }
            Err(reason) => {
                assert_eq!(reason, NotDecodable::LeadingOfFirstRap);
                let err = nav.frame(e.pres_idx, vp, None, &never).unwrap_err();
                assert!(is_not_decodable(&err), "{err}");
                refused += 1;
            }
        }
    }
    assert_eq!(nav.take_events(), []);
    (ok, refused)
}

fn prefs() -> Vec<ModePref> {
    let mut prefs = vec![ModePref::SoftwareOnly];
    if require_vaapi() {
        prefs.push(ModePref::Auto);
    }
    prefs
}

#[ma_trace::covers("NAV.ORACLE.02")]
#[test]
fn open_gop_rasl_frames_correct() {
    for pref in prefs() {
        let (ok, refused) = rasl_frames("hevc_720p_open_gop", pref, 0);
        assert!(ok >= 3, "{pref:?} : {ok} RASL décodées");
        assert_eq!(refused, 0, "le fichier commence par une IDR");
    }
}

#[ma_trace::covers("NAV.ORACLE.02")]
#[test]
fn rasl_of_the_first_cra_are_not_decodable() {
    let name = "hevc_720p_open_gop_from_cra";
    // Numérotation du fichier d'origine : décalage lu sur le CRA de tête.
    let src = source(name);
    let vp = band(manifest(name).dims());
    let cra = src.entry(0).unwrap();
    assert_eq!(cra.rap, RapKind::Cra);
    let mut nav = navigator(src, ModePref::SoftwareOnly);
    let f = nav.frame(cra.pres_idx, vp, None, &never).unwrap();
    let offset = common::code_of(&f, vp).unwrap() - cra.pres_idx;
    for pref in prefs() {
        let (ok, refused) = rasl_frames(name, pref, offset);
        assert!(refused >= 1, "{pref:?} : RASL du premier CRA attendues");
        assert!(ok >= 2, "{pref:?} : {ok} RASL décodées");
    }
}

#[ma_trace::covers("NAV.ORACLE.03")]
#[test]
fn recovery_point_seek_mid_file() {
    let name = "h264_720p_recovery";
    let m = manifest(name);
    let src = source(name);
    // Première image du milieu du fichier qui n'est pas une image de tête.
    let target = (src.len() / 2..src.len())
        .map(|p| src.entry(src.decode_idx_of(p).unwrap()).unwrap())
        .find(|e| e.leading == Leading::None)
        .unwrap();
    let start = start_for(&*src, target.decode_idx).unwrap();
    assert!(
        matches!(src.entry(start).unwrap().rap, RapKind::Recovery { .. }),
        "départ sur un recovery point"
    );
    let latency = {
        use ma_decode::{Codec, DecoderFactory};
        let factory = FfmpegFactory { render_node: None };
        let decoder = factory.open(Codec::H264, ModePref::SoftwareOnly).unwrap();
        decoder.latency()
    };
    let mut nav = navigator(src.clone(), ModePref::SoftwareOnly);
    check(&mut nav, name, target.pres_idx, whole(m.dims()), 0);
    // Au plus un intervalle de reprise (GOP et B de tête), plus la marge de réordonnancement et
    // la latence du pipeline ; bien moins que depuis le début du fichier.
    let bound = u64::from(m.gop + m.bframes + NavConfig::default().reorder_margin + latency);
    let sent = nav.stats().aus_sent;
    assert!(sent <= bound, "{sent} AU envoyées (borne {bound})");
    assert!(bound < u64::from(target.decode_idx), "borne non probante");
}

#[ma_trace::covers("NAV.ORACLE.04")]
#[test]
fn cut_file_frames_before_rap_not_decodable() {
    let name = "hevc_720p_cut";
    let src = source(name);
    let vp = band(manifest(name).dims());
    let mut nav = navigator(src.clone(), ModePref::SoftwareOnly);
    let first_rap = (0..src.len())
        .find(|&d| src.entry(d).unwrap().rap != RapKind::None)
        .unwrap();
    assert!(first_rap > 0);
    for d in 0..first_rap {
        let pres = src.entry(d).unwrap().pres_idx;
        let err = nav.frame(pres, vp, None, &never).unwrap_err();
        assert!(is_not_decodable(&err), "AU {d} : {err}");
    }
    // Les images suivantes sont décodables ; le numéro incrusté est celui du fichier d'origine,
    // décalé d'une constante.
    let rap = src.entry(first_rap).unwrap().pres_idx;
    let f = nav.frame(rap, vp, None, &never).unwrap();
    let code = common::code_of(&f, vp).unwrap();
    let offset = code - rap;
    for d in first_rap..src.len() {
        let pres = src.entry(d).unwrap().pres_idx;
        check(&mut nav, name, pres, vp, offset);
    }
}

#[test]
fn mpeg2_oracle() {
    oracle_walk("mpeg2_576i_closed", ModePref::SoftwareOnly, 20, whole);
}

/// Démultiplexage réel : AU coupées entre deux PES, entrelacé MBAFF, PTS qui franchissent 2^33.
/// 30 sauts, 10 pas avant et 10 arrière, en logiciel : numéro incrusté correct.
#[ma_trace::covers("NAV.ORACLE.01")]
#[test]
fn oracle_on_split_pes_mbaff_and_pts_wrap() {
    for name in [
        "h264_720p_pes_split",
        "h264_1080i_mbaff",
        "h264_720p_pts_wrap",
    ] {
        oracle_walk_steps(name, ModePref::SoftwareOnly, (30, 10), whole);
    }
}

/// `count` images de `path` tirées au hasard (graine fixe), décodées en logiciel à 1:1 à la
/// profondeur native : MD5 des plans égal à celui de `ffmpeg -f framemd5` pour le même PTS.
fn check_framemd5(path: &Path, count: u32) {
    quiet_ffmpeg();
    let src = Arc::new(TsAuSource::open(path).unwrap());
    let oracle: std::collections::HashMap<i64, String> =
        ffmpeg_framemd5(path).into_iter().collect();
    let len = src.len();
    let mut nav = navigator(src.clone(), ModePref::SoftwareOnly);
    let full = nav
        .probe_size(&never)
        .unwrap_or_else(|e| panic!("{} : {e}", path.display()));
    let mut rng = Lcg(0x5EED_0005);
    let mut compared = 0;
    for _ in 0..count {
        let pres = rng.below(len);
        // PTS du flux (celui de `framemd5`), pas celui de l'index (R20).
        let pts = src
            .au_info(src.decode_idx_of(pres).unwrap())
            .unwrap()
            .unwrap()
            .pts_raw;
        let frame = match nav.frame(pres, whole(full), None, &never) {
            Ok(f) => f,
            // Image de tête non décodable (fichier coupé) : ffmpeg ne la sort pas non plus.
            Err(e) if is_not_decodable(&e) => continue,
            Err(e) => panic!("{} : image {pres} : {e}", path.display()),
        };
        let expected = oracle
            .get(&pts)
            .unwrap_or_else(|| panic!("{} : PTS {pts} absent de framemd5", path.display()));
        assert_eq!(
            &md5_hex(&frame_bytes(&frame.image)),
            expected,
            "{} : image {pres} (PTS {pts})",
            path.display()
        );
        compared += 1;
    }
    assert!(compared > 0, "{} : aucune image comparée", path.display());
}

#[ma_trace::covers("NAV.ORACLE.01")]
#[test]
fn oracle_framemd5_private() {
    for path in private_corpus() {
        check_framemd5(&path, 20);
    }
}

/// L'oracle MD5 lui-même, sur le corpus généré (8 et 10 bits, MPEG-2) : sans lui, un corpus
/// privé absent laisserait `check_framemd5` sans vérification.
#[test]
fn framemd5_oracle_checks_out_on_the_generated_corpus() {
    assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
    assert_eq!(
        md5_hex(b"The quick brown fox jumps over the lazy dog"),
        "9e107d9d372bb6826bd81d3542a419d6"
    );
    for name in ["h264_720p_closed", "hevc_720p_main10", "mpeg2_576i_closed"] {
        check_framemd5(&corpus_file(name), 4);
    }
}

/// ES brut `name` (dérivé de `derived`) indexé en entier sur une base temporaire.
fn raw_es_source(name: &str, codec: ma_decode::Codec) -> Arc<ma_open::EsAuSource> {
    quiet_ffmpeg();
    let store = Arc::new(ma_store::Workspace::temporary().unwrap())
        .create_store(ma_store::StoreOptions::default())
        .unwrap();
    let file = ma_io::Source::File(ma_io::FileSource::open(&corpus_file(name)).unwrap());
    let mut es = ma_open::EsFile::start(file, codec, store);
    es.join().unwrap();
    Arc::new(es.source())
}

/// `count` images de l'ES brut `name` tirées au hasard (graine fixe), demandées par leur rang de
/// décodage en logiciel : numéro incrusté = rang de présentation du paquet de même rang de
/// décodage dans `derived` (le fichier TS d'où l'ES a été extrait), c.-à-d. le rang de son PTS
/// parmi ceux de `ffprobe_packets`.
fn check_raw_es(name: &str, derived: &str, codec: ma_decode::Codec, count: u32) {
    let src = raw_es_source(name, codec);
    assert_eq!(src.pts_order(), ma_decode::PtsOrder::Decode);
    let pts: Vec<i64> = ma_testkit::ffprobe_packets(&corpus_file(derived))
        .iter()
        .map(|p| p.pts.unwrap())
        .collect();
    assert_eq!(pts.len(), src.len() as usize, "{name}");
    let mut sorted = pts.clone();
    sorted.sort_unstable();
    let rank = |d: u32| u32::try_from(sorted.binary_search(&pts[d as usize]).unwrap()).unwrap();
    let m = manifest(name);
    let vp = band(m.dims());
    let mut nav = navigator(
        Arc::clone(&src) as Arc<dyn AuSource>,
        ModePref::SoftwareOnly,
    );
    let mut rng = Lcg(0x5EED_00E5);
    let mut asked: Vec<u32> = (0..count).map(|_| rng.below(src.len())).collect();
    // Et quelques pas en avant puis en arrière (session poursuivie, cache).
    let mid = src.len() / 2;
    asked.extend(mid..mid + 8);
    asked.extend((mid - 4..mid + 7).rev());
    for d in asked {
        let f = nav
            .frame(d, vp, None, &never)
            .unwrap_or_else(|e| panic!("{name} : image {d} : {e}"));
        assert_eq!(f.pres_idx, d);
        assert_eq!(
            common::code_of(&f, vp),
            Some(rank(d) % m.code_modulo),
            "{name} : image de décodage {d}"
        );
    }
    assert!(
        nav.take_events().is_empty(),
        "{name} : événements inattendus"
    );
}

#[ma_trace::covers("STRUCT.OPEN.03")]
#[test]
fn raw_h264_navigation_shows_the_right_frames() {
    check_raw_es("es_h264", "h264_720p_closed", ma_decode::Codec::H264, 20);
    check_raw_es("es_hevc", "hevc_720p_main10", ma_decode::Codec::Hevc, 10);
}

/// Mineur de revue de M5, côté libavcodec : la taille change à l'IDR de la 2e séquence de
/// `h264_size_change` ; une demande qui poursuit la session de la 1re séquence avec un viewport
/// de son ancienne taille (aucune taille de séquence donnée : borné par la dernière image) rend
/// une erreur pour l'image de la nouvelle taille, jamais une autre image ; la navigation
/// continue, chaque image à sa taille et avec son numéro.
#[test]
fn size_change_never_gives_another_frame() {
    let name = "h264_size_change";
    let src = raw_es_source(name, ma_decode::Codec::H264);
    assert_eq!(src.len(), 20);
    let big = manifest(name).dims();
    let small = ma_decode::Size { w: 160, h: 120 };
    let mut nav = navigator(
        Arc::clone(&src) as Arc<dyn AuSource>,
        ModePref::SoftwareOnly,
    );
    // Coin bas droit de l'image 320 × 240, hors d'une image 160 × 120.
    let corner = ma_decode::Viewport::region_1to1(
        big,
        ma_decode::Rect {
            x: 240,
            y: 160,
            w: 64,
            h: 64,
        },
    );
    let f = nav.frame(9, band(big), None, &never).unwrap();
    assert_eq!(
        (f.pres_idx, f.full, common::code_of(&f, band(big))),
        (9, big, Some(9))
    );
    let err = nav.frame(10, corner, None, &never).unwrap_err();
    assert!(
        matches!(&err, ma_decode::FrameError::Decoder(e)
            if e.kind == ma_decode::DecodeErrorKind::Unsupported),
        "{err:?}"
    );
    for (pres, full) in [(10, small), (12, small), (19, small), (3, big)] {
        let f = nav.frame(pres, band(full), None, &never).unwrap();
        assert_eq!(f.pres_idx, pres);
        assert_eq!(f.full, full, "taille de l'image {pres}");
        assert_eq!(common::code_of(&f, band(full)), Some(pres), "image {pres}");
    }
}

/// Review Focus 4 de M7 (Tâche 8) : les couleurs suivent chaque image d'un changement de séquence
/// (1re séquence sans couleurs déclarées : repli BT.601 limitée ; 2e : BT.709 pleine déclarée),
/// y compris en revenant sur la 1re séquence après la 2e, sans reprendre celles de la séquence
/// décodée auparavant ; en logiciel et en VA-API. Deux ordres : depuis l'image 0, et depuis la 2e
/// séquence (15 puis 3 : libavcodec garderait les couleurs de la 2e pour la 1re).
#[test]
fn colors_follow_each_sequence() {
    use ma_decode::{ColorMatrix, ColorSpec};
    let name = "h264_size_change";
    let mut prefs = vec![ModePref::SoftwareOnly];
    if require_vaapi() {
        prefs.push(ModePref::Auto);
    }
    for pref in prefs {
        for order in [
            &[0, 9, 10, 19, 12, 3, 0, 15, 4, 14, 5][..],
            &[15, 3, 12, 4, 19, 0][..],
        ] {
            let src = raw_es_source(name, ma_decode::Codec::H264);
            let mut nav = navigator(Arc::clone(&src) as Arc<dyn AuSource>, pref);
            for &pres in order {
                let full = if pres < 10 {
                    manifest(name).dims()
                } else {
                    ma_decode::Size { w: 160, h: 120 }
                };
                let want = if pres < 10 {
                    ColorSpec {
                        matrix: ColorMatrix::Bt601,
                        full_range: false,
                    }
                } else {
                    ColorSpec {
                        matrix: ColorMatrix::Bt709,
                        full_range: true,
                    }
                };
                let f = nav.frame(pres, band(full), None, &never).unwrap();
                assert_eq!(f.pres_idx, pres);
                assert_eq!(f.color, want, "{pref:?} {order:?} : image {pres}");
            }
        }
    }
}
