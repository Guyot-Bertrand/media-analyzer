//! MP4 (M8b, Tâche 8) : chaque image décodée d'une piste vidéo MP4 (AU rendues en Annex B par
//! `ma-open`) a la somme MD5 de l'image de même rang de présentation chez `ffmpeg -f framemd5`.

#![allow(dead_code)]

mod common;

use std::sync::Arc;

use common::{frame_bytes, md5_hex, navigator, never, quiet_ffmpeg, whole};
use ma_decode::{AuSource, ModePref};
use ma_open::{FsResolver, Location, MediaFile, Registry};
use ma_store::{StoreOptions, Workspace};
use ma_testkit::{corpus_file, ffmpeg_framemd5};

/// `name` ouvert par le registre et indexé en entier.
fn open(name: &str) -> Box<dyn MediaFile> {
    let m = Registry::mvp()
        .open(
            Location::File(corpus_file(name)),
            Arc::new(FsResolver),
            &Arc::new(Workspace::temporary().unwrap()),
            StoreOptions::default(),
        )
        .unwrap();
    let t0 = std::time::Instant::now();
    loop {
        if let Some(end) = m.index_end() {
            end.unwrap();
            break;
        }
        assert!(t0.elapsed().as_secs() < 60, "{name} : indexation sans fin");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    m
}

#[ma_trace::covers("MP4.DEMUX.01")]
#[test]
fn bmff_decode_matches_framemd5() {
    quiet_ffmpeg();
    for name in ["mp4_h264_aac", "mp4_hevc"] {
        let m = open(name);
        let video = m.videos()[0].id;
        let src: Arc<dyn AuSource> = m.source(video).unwrap();
        // Ordre de présentation : rang du PTS chez ffmpeg.
        let mut oracle = ffmpeg_framemd5(&corpus_file(name));
        oracle.sort_by_key(|(pts, _)| *pts);
        assert_eq!(oracle.len(), src.len() as usize, "{name}");
        let mut nav = navigator(Arc::clone(&src), ModePref::SoftwareOnly);
        let full = nav
            .probe_size(&never)
            .unwrap_or_else(|e| panic!("{name} : {e}"));
        for (pres, (pts, md5)) in (0u32..).zip(&oracle) {
            let frame = nav
                .frame(pres, whole(full), None, &never)
                .unwrap_or_else(|e| panic!("{name} : image {pres} : {e}"));
            assert_eq!(
                &md5_hex(&frame_bytes(&frame.image)),
                md5,
                "{name} : image {pres} (PTS ffmpeg {pts})"
            );
        }
    }
}

/// MP4.FRAG.01 (Tâche 16) : le fragment seul `frag_lone` rouvert avec son init désigné
/// (`Registry::open_with_init`) donne, image par image, la somme MD5 des images 100 à 149 (rang
/// de présentation) de `mp4_h264_aac` chez `ffmpeg -f framemd5`.
#[ma_trace::covers("MP4.FRAG.01")]
#[test]
fn lone_fragment_with_init_matches_framemd5() {
    use ma_open::VariantInput;
    use ma_testkit::corpus_annex;
    quiet_ffmpeg();
    let ws = Arc::new(Workspace::temporary().unwrap());
    let input = VariantInput {
        resolver: Arc::new(FsResolver),
        cache: ws.create_seg_cache().unwrap(),
        cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        workspace: Arc::clone(&ws),
        reconstructed: None,
        dash_indexes: None,
    };
    let m = Registry::mvp()
        .open_with_init(
            &Location::File(corpus_file("frag_lone")),
            &Location::File(corpus_annex("frag_lone", "frag_lone_init.mp4")),
            input,
            ws.create_store(StoreOptions::default()).unwrap(),
        )
        .unwrap();
    let t0 = std::time::Instant::now();
    while m.index_end().is_none() {
        assert!(t0.elapsed().as_secs() < 60, "indexation sans fin");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let src: Arc<dyn AuSource> = m.source(m.videos()[0].id).unwrap();
    assert_eq!(src.len(), 50);
    let mut oracle = ffmpeg_framemd5(&corpus_file("mp4_h264_aac"));
    oracle.sort_by_key(|(pts, _)| *pts);
    let mut nav = navigator(Arc::clone(&src), ModePref::SoftwareOnly);
    let full = nav.probe_size(&never).unwrap();
    for pres in 0..50u32 {
        let frame = nav.frame(pres, whole(full), None, &never).unwrap();
        assert_eq!(
            &md5_hex(&frame_bytes(&frame.image)),
            &oracle[100 + pres as usize].1,
            "image {pres} du fragment (image {} de la source)",
            100 + pres
        );
    }
    m.close();
}

/// MP4 HEVC à GOP ouverts : seule l'IDR initiale est dans `stss`, les CRA viennent du flux.
fn hevc_open_gop_mp4() -> Vec<u8> {
    use ma_testkit::bmff::{Layout, Mp4Spec, SampleEntrySpec, TrackSpec, build, es_samples};
    let ts = ma_ts::TsAuSource::open(&corpus_file("hevc_720p_open_gop")).unwrap();
    let mut es = Vec::new();
    let mut au = Vec::new();
    for d in 0..ts.len() {
        ts.read_au(d, &mut au).unwrap();
        es.extend_from_slice(&au);
    }
    let (config, samples) = es_samples(&es, ma_decode::Codec::Hevc, 4, 3600);
    build(&Mp4Spec {
        ftyp: Some((*b"isom", vec![*b"isom", *b"hvc1"])),
        movie_timescale: 1000,
        tracks: vec![TrackSpec {
            track_id: 1,
            handler: *b"vide",
            timescale: 90_000,
            language: *b"und",
            entries: vec![SampleEntrySpec::Hvc {
                config,
                width: 1280,
                height: 720,
            }],
            samples,
            edits: Vec::new(),
            length_size: 4,
        }],
        layout: Layout::MoovFirst,
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh: Vec::new(),
    })
}

/// I3 : un CRA absent de `stss`, demandé à un navigateur neuf (décodeur qui n'a vu aucun jeu),
/// se décode comme chez ffmpeg : les jeux de l'entrée sont devant lui.
#[ma_trace::covers("MP4.DEMUX.01")]
#[test]
fn cra_outside_stss_decodes_with_a_fresh_decoder() {
    quiet_ffmpeg();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("open_gop.mp4");
    std::fs::write(&path, hevc_open_gop_mp4()).unwrap();
    let m = Registry::mvp()
        .open(
            Location::File(path.clone()),
            Arc::new(FsResolver),
            &Arc::new(Workspace::temporary().unwrap()),
            StoreOptions::default(),
        )
        .unwrap();
    while m.index_end().is_none() {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let video = m.videos()[0].id;
    let src: Arc<dyn AuSource> = m.source(video).unwrap();
    let mut oracle = ffmpeg_framemd5(&path);
    oracle.sort_by_key(|(pts, _)| *pts);
    // 2e point d'accès (1er CRA) : son image en présentation.
    let cra = (1..src.len())
        .find(|&d| src.entry(d).unwrap().rap != ma_decode::RapKind::None)
        .expect("un CRA");
    let pres = src.entry(cra).unwrap().pres_idx;
    let full = navigator(Arc::clone(&src), ModePref::SoftwareOnly)
        .probe_size(&never)
        .unwrap();
    // Navigateur neuf : son 1er décodage part du CRA.
    let mut nav = navigator(Arc::clone(&src), ModePref::SoftwareOnly);
    let frame = nav.frame(pres, whole(full), None, &never).unwrap();
    assert_eq!(
        md5_hex(&frame_bytes(&frame.image)),
        oracle[pres as usize].1,
        "CRA {cra} (image {pres})"
    );
}
