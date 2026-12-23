//! MOV (`QuickTime`) : corpus du muxeur `mov` de `FFmpeg`, MOV sans `ftyp`, descriptions de son
//! `QuickTime` v1 et v2 construites par `ma_testkit::bmff`.
#![allow(clippy::cast_possible_truncation, clippy::similar_names)]

use std::sync::atomic::AtomicBool;

use ma_bmff::{
    BoxState, BoxTree, CodecConfig, Limits, Movie, Sample, SampleBudget, parse_movie, read_tree,
    samples,
};
use ma_testkit::bmff::{
    BoxBuf, Layout, Mp4Spec, SampleEntrySpec, SampleSpec, TrackSpec, aac_esds, build,
};
use ma_testkit::{corpus_file, ffprobe_packets, manifest};
use ma_trace::covers;

fn open(bytes: &[u8]) -> (BoxTree, Movie) {
    let limits = Limits::default();
    let tree = read_tree(
        &bytes,
        0..bytes.len() as u64,
        &limits,
        &AtomicBool::new(false),
    )
    .unwrap();
    let movie = parse_movie(&bytes, &tree, &limits, &AtomicBool::new(false)).unwrap();
    assert!(movie.findings.is_empty(), "{:?}", movie.findings);
    (tree, movie)
}

fn all_samples(bytes: &[u8], tree: &BoxTree, movie: &Movie) -> Vec<Vec<Sample>> {
    movie
        .tracks
        .iter()
        .map(|t| one_track(bytes, tree, t))
        .collect()
}

fn one_track(bytes: &[u8], tree: &BoxTree, t: &ma_bmff::Track) -> Vec<Sample> {
    let limits = Limits::default();
    let list = samples(
        &bytes,
        tree,
        t,
        &limits,
        &mut SampleBudget::new(&limits),
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(list.truncated, None);
    list.samples
}

/// Ni constat ni boîte opaque ou invalide : les atomes `QuickTime` sont connus.
fn assert_clean(tree: &BoxTree) {
    assert!(tree.findings.is_empty(), "{:?}", tree.findings);
    for (i, n) in tree.nodes.iter().enumerate() {
        assert!(
            !matches!(n.state, BoxState::Opaque | BoxState::Invalid { .. }),
            "{} : {:?}",
            tree.path_of(i as u32),
            n.state
        );
    }
}

fn assert_manifest_tracks(name: &str, movie: &Movie, counts: &[Vec<Sample>]) {
    let expected = manifest(name);
    let expected = expected.tracks();
    assert_eq!(movie.tracks.len(), expected.len());
    for ((t, e), n) in movie.tracks.iter().zip(expected).zip(counts) {
        assert_eq!(t.track_id, e.track_id);
        assert_eq!(t.handler, e.handler.as_bytes());
        assert_eq!(n.len(), e.samples as usize, "piste {}", t.track_id);
    }
}

#[test]
#[covers("MP4.PARSE.04")]
fn mov_corpus_reads_tracks() {
    let path = corpus_file("mov_h264");
    let bytes = std::fs::read(&path).unwrap();
    let (tree, movie) = open(&bytes);
    assert_clean(&tree);
    assert!(movie.mov);
    let brands = movie.ftyp.as_ref().unwrap();
    assert!(brands.is_qt());
    assert!(!brands.is_cmaf());
    assert!(movie.timescale > 0 && movie.duration > 0);
    let all = all_samples(&bytes, &tree, &movie);
    assert_manifest_tracks("mov_h264", &movie, &all);
    let video = &movie.tracks[0];
    assert!(matches!(video.entries[0].config, CodecConfig::Avc(_)));
    assert_eq!((video.width, video.height), (640, 360));
    assert!(matches!(
        movie.tracks[1].entries[0].config,
        CodecConfig::Aac {
            object_type: 2,
            rate: 48_000,
            ..
        }
    ));
    // Positions et tailles de la vidéo : celles de ffprobe.
    let probe = ffprobe_packets(&path);
    assert_eq!(probe.len(), all[0].len());
    for (s, p) in all[0].iter().zip(&probe) {
        assert_eq!((Some(s.offset), s.size), (p.pos, p.size));
    }
}

#[test]
#[covers("MP4.PARSE.04")]
fn mov_without_ftyp_reads() {
    let read = |name: &str| {
        let bytes = std::fs::read(corpus_file(name)).unwrap();
        let (tree, movie) = open(&bytes);
        assert_clean(&tree);
        let all = all_samples(&bytes, &tree, &movie);
        (movie, all)
    };
    let (plain, plain_samples) = read("mov_h264");
    let (bare, bare_samples) = read("mov_noftyp");
    assert!(bare.ftyp.is_none());
    assert!(bare.mov);
    assert_manifest_tracks("mov_noftyp", &bare, &bare_samples);
    assert_eq!(bare.tracks, plain.tracks);
    assert_eq!(bare_samples, plain_samples);
}

fn qt_audio(qt_version: u8, rate: u32, asc: &[u8]) -> Vec<u8> {
    build(&Mp4Spec {
        ftyp: Some((*b"qt  ", vec![*b"qt  "])),
        movie_timescale: 1000,
        tracks: vec![TrackSpec {
            track_id: 1,
            handler: *b"soun",
            timescale: rate,
            language: *b"eng",
            entries: vec![SampleEntrySpec::Mp4a {
                esds: aac_esds(asc),
                rate,
                channels: 2,
                qt_version,
            }],
            samples: (0..12)
                .map(|k| SampleSpec {
                    data: vec![k as u8; 100 + k],
                    duration: 1024,
                    cts: 0,
                    sync: true,
                    entry: 1,
                })
                .collect(),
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

#[test]
#[covers("MP4.PARSE.04")]
fn qt_sound_description_v1_v2() {
    // v1 à 48 kHz (AAC LC stéréo), v2 à 96 kHz (fréquence au-delà des 16 bits de v0/v1).
    for (version, rate, asc) in [(1u8, 48_000u32, [0x11, 0x90]), (2, 96_000, [0x10, 0x10])] {
        let bytes = qt_audio(version, rate, &asc);
        let (tree, movie) = open(&bytes);
        assert_clean(&tree);
        let entry = &movie.tracks[0].entries[0];
        assert_eq!(
            entry.config,
            CodecConfig::Aac {
                object_type: 2,
                rate,
                channels: 2
            },
            "v{version}"
        );
        // L'`esds` lu est celui du `wave`, à sa place.
        let esds = tree.find(&[
            *b"moov", *b"trak", *b"mdia", *b"minf", *b"stbl", *b"stsd", *b"mp4a", *b"wave",
            *b"esds",
        ]);
        assert_eq!(esds.len(), 1, "v{version}");
        assert_eq!(
            entry.config_offset,
            Some(tree.nodes[esds[0] as usize].header.offset)
        );
        let mp4a = tree.find(&[
            *b"moov", *b"trak", *b"mdia", *b"minf", *b"stbl", *b"stsd", *b"mp4a",
        ]);
        assert_eq!(tree.nodes[mp4a[0] as usize].children.len(), 1, "v{version}");
        let got = one_track(&bytes, &tree, &movie.tracks[0]);
        assert_eq!(got.len(), 12);
        let s = &got[11];
        assert_eq!(
            &bytes[s.offset as usize..][..s.size as usize],
            &[11u8; 111][..]
        );
    }
    // Corpus : le muxeur `mov` écrit une description v1 avec `wave`.
    let bytes = std::fs::read(corpus_file("mov_h264")).unwrap();
    let (tree, _) = open(&bytes);
    let esds = tree.find(&[
        *b"moov", *b"trak", *b"mdia", *b"minf", *b"stbl", *b"stsd", *b"mp4a", *b"wave", *b"esds",
    ]);
    assert_eq!(esds.len(), 1);
    let entry = tree.nodes[tree.nodes[esds[0] as usize].parent.unwrap() as usize]
        .parent
        .unwrap();
    let at = tree.nodes[entry as usize].header.offset as usize;
    assert_eq!(&bytes[at + 16..at + 18], &[0, 1], "description de son v1");
}

/// `stsd` › une entrée PCM `QuickTime` `fourcc` (2 voies de 16 bits, version `version`).
fn pcm_entry(fourcc: [u8; 4], version: u16) -> BoxBuf {
    let mut e = BoxBuf::new(fourcc);
    e.zeros(6).u16(1).u16(version).u16(0).u32(0);
    e.u16(2).u16(16).u16(0).u16(0).u32(48_000 << 16);
    if version == 1 {
        e.u32(1).u32(2).u32(4).u32(2);
    }
    e
}

/// MOV PCM : `stsz` de taille constante 1 qui compte 12 trames de 4 octets, 6 par morceau.
fn pcm_mov(entry: BoxBuf) -> Vec<u8> {
    let mut mdat = BoxBuf::new(*b"mdat");
    for k in 0..12u8 {
        mdat.bytes(&[k; 4]);
    }
    let mdat = mdat.finish();
    let mut ftyp = BoxBuf::new(*b"ftyp");
    ftyp.fourcc(*b"qt  ").u32(0).fourcc(*b"qt  ");
    let ftyp = ftyp.finish();
    let data = (ftyp.len() + 8) as u32;
    let mut mvhd = BoxBuf::full(*b"mvhd", 0, 0);
    mvhd.u32(0).u32(0).u32(1000).u32(0).zeros(80);
    let mut tkhd = BoxBuf::full(*b"tkhd", 0, 3);
    tkhd.u32(0).u32(0).u32(1).u32(0).u32(0).zeros(60);
    let mut mdhd = BoxBuf::full(*b"mdhd", 0, 0);
    mdhd.u32(0).u32(0).u32(48_000).u32(12).u16(0).u16(0);
    let mut hdlr = BoxBuf::full(*b"hdlr", 0, 0);
    hdlr.u32(0).fourcc(*b"soun").zeros(13);
    let mut stsd = BoxBuf::full(*b"stsd", 0, 0);
    stsd.u32(1).child(entry);
    let mut stts = BoxBuf::full(*b"stts", 0, 0);
    stts.u32(1).u32(12).u32(1);
    let mut stsc = BoxBuf::full(*b"stsc", 0, 0);
    stsc.u32(1).u32(1).u32(6).u32(1);
    let mut stsz = BoxBuf::full(*b"stsz", 0, 0);
    stsz.u32(1).u32(12);
    let mut stco = BoxBuf::full(*b"stco", 0, 0);
    stco.u32(2).u32(data).u32(data + 24);
    let mut stbl = BoxBuf::new(*b"stbl");
    stbl.child(stsd)
        .child(stts)
        .child(stsc)
        .child(stsz)
        .child(stco);
    let mut minf = BoxBuf::new(*b"minf");
    minf.child(stbl);
    let mut mdia = BoxBuf::new(*b"mdia");
    mdia.child(mdhd).child(hdlr).child(minf);
    let mut trak = BoxBuf::new(*b"trak");
    trak.child(tkhd).child(mdia);
    let mut moov = BoxBuf::new(*b"moov");
    moov.child(mvhd).child(trak);
    let mut bytes = ftyp;
    bytes.extend(mdat);
    bytes.extend(moov.finish());
    bytes
}

#[test]
#[covers("MP4.PARSE.04")]
fn qt_pcm_frames_counted_by_stsz() {
    for (fourcc, version) in [(*b"twos", 1u16), (*b"sowt", 0), (*b"lpcm", 1)] {
        let bytes = pcm_mov(pcm_entry(fourcc, version));
        let (tree, movie) = open(&bytes);
        assert_clean(&tree);
        assert_eq!(movie.tracks[0].entries[0].pcm_frame_bytes, Some(4));
        let got = one_track(&bytes, &tree, &movie.tracks[0]);
        assert_eq!(got.len(), 12);
        for (k, s) in got.iter().enumerate() {
            assert_eq!(s.size, 4, "{fourcc:?} trame {k}");
            let at = s.offset as usize;
            assert_eq!(&bytes[at..at + 4], &[k as u8; 4], "{fourcc:?} trame {k}");
            assert_eq!(s.dts, k as u64);
        }
    }
    // Hors PCM, un `stsz` de taille 1 reste une taille d'un octet.
    let bytes = pcm_mov(pcm_entry(*b"ulaw", 0));
    let (tree, movie) = open(&bytes);
    assert_eq!(movie.tracks[0].entries[0].pcm_frame_bytes, None);
    let got = one_track(&bytes, &tree, &movie.tracks[0]);
    assert_eq!((got[1].offset - got[0].offset, got[1].size), (1, 1));
}

#[test]
#[covers("MP4.PARSE.04")]
fn mac_language_codes_translated() {
    let mut bytes = qt_audio(1, 48_000, &[0x11, 0x90]);
    let at = ma_testkit::bmff::find_boxes(&bytes, &[*b"moov", *b"trak", *b"mdia", *b"mdhd"])[0].0;
    for (code, lang) in [(0u16, Some("eng")), (2, Some("deu")), (0x7FFF, None)] {
        bytes[at + 28..at + 30].copy_from_slice(&code.to_be_bytes());
        let (_, movie) = open(&bytes);
        assert_eq!(movie.tracks[0].language.as_deref(), lang, "code {code}");
    }
    // `mov_h264` : langue non spécifiée (0x7FFF).
    let bytes = std::fs::read(corpus_file("mov_h264")).unwrap();
    let (_, movie) = open(&bytes);
    assert!(movie.tracks.iter().all(|t| t.language.is_none()));
}
