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
