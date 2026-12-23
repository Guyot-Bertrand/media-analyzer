//! Tables d'échantillons, liste d'édition, horloge commune, enregistrements de configuration :
//! corpus comparé à `ffprobe`, fichiers construits par `ma_testkit::bmff`.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::similar_names,
    clippy::trivially_copy_pass_by_ref,
    clippy::assert_is_empty
)]

use std::sync::atomic::AtomicBool;

use ma_bmff::{
    BoxTree, CodecConfig, Limits, Movie, Sample, SampleBudget, SampleList, Timeline, Track,
    Truncation, parse_movie, read_tree, sample_tables, samples, to_90k,
};
use ma_testkit::bmff::{
    BoxBuf, EditSpec, Layout, Mp4Spec, SampleEntrySpec, SampleSpec, TrackSpec, aac_esds, build,
};
use ma_testkit::{corpus_file, ffprobe_packets};
use ma_trace::covers;

fn open(bytes: &[u8]) -> (BoxTree, Movie) {
    open_with(bytes, &Limits::default())
}

fn open_with(bytes: &[u8], limits: &Limits) -> (BoxTree, Movie) {
    let tree = read_tree(
        &bytes,
        0..bytes.len() as u64,
        limits,
        &AtomicBool::new(false),
    )
    .unwrap();
    let movie = parse_movie(&bytes, &tree, limits, &AtomicBool::new(false)).unwrap();
    (tree, movie)
}

fn list_with(
    bytes: &[u8],
    tree: &BoxTree,
    track: &Track,
    limits: &Limits,
    budget: &mut SampleBudget,
) -> SampleList {
    samples(&bytes, tree, track, limits, budget, &AtomicBool::new(false)).unwrap()
}

fn track_samples(bytes: &[u8], tree: &BoxTree, track: &Track) -> Vec<Sample> {
    let limits = Limits::default();
    let list = list_with(bytes, tree, track, &limits, &mut SampleBudget::new(&limits));
    assert_eq!(list.truncated, None);
    assert!(list.findings.is_empty(), "{:?}", list.findings);
    list.samples
}

fn handler<'a>(m: &'a Movie, h: &[u8; 4]) -> &'a Track {
    m.tracks.iter().find(|t| &t.handler == h).unwrap()
}

/// `|common − pts·90 000/ts| ≤ ½ tick`, en entiers.
fn assert_half_tick(common: i64, pts: i64, ts: u32) {
    let err = (i128::from(common) * i128::from(ts) - i128::from(pts) * 90_000).abs();
    assert!(
        2 * err <= i128::from(ts),
        "common {common} pour pts {pts}/{ts}"
    );
}

#[test]
#[covers("MP4.PARSE.02")]
fn bframes_presentation_matches_ffprobe() {
    let path = corpus_file("mp4_h264_aac");
    let bytes = std::fs::read(&path).unwrap();
    let (tree, movie) = open(&bytes);
    let video = handler(&movie, b"vide");
    assert_eq!(video.timescale, 12_800);
    let tl = Timeline::of(video, movie.timescale);
    assert!(tl.supported());
    let got = track_samples(&bytes, &tree, video);
    let probe = ffprobe_packets(&path);
    assert_eq!(got.len(), probe.len());
    for (i, (s, p)) in got.iter().zip(&probe).enumerate() {
        let pts = p.pts.unwrap();
        assert_eq!(tl.raw_presentation(s.dts, s.cts_offset), pts, "image {i}");
        assert_eq!(s.size, p.size, "image {i}");
        assert_eq!(Some(s.offset), p.pos, "image {i}");
        assert_eq!(s.sync, p.key, "image {i}");
        assert_half_tick(tl.common(s.dts, s.cts_offset), pts, video.timescale);
    }
    // Ordre de présentation : mêmes rangs que ceux de ffprobe.
    let order = |keys: Vec<i64>| {
        let mut idx: Vec<usize> = (0..keys.len()).collect();
        idx.sort_by_key(|&i| keys[i]);
        idx
    };
    let ours = order(
        got.iter()
            .map(|s| tl.raw_presentation(s.dts, s.cts_offset))
            .collect(),
    );
    let theirs = order(probe.iter().map(|p| p.pts.unwrap()).collect());
    assert_eq!(ours, theirs);
    assert_ne!(
        ours,
        (0..got.len()).collect::<Vec<_>>(),
        "images B attendues"
    );
}

/// Vidéo de 10 images de 512 ticks (timescale 12 800), ordre de présentation `I P B B…`.
fn video_track(edits: Vec<EditSpec>) -> TrackSpec {
    let present = [0i32, 3, 1, 2, 6, 4, 5, 9, 7, 8];
    let samples = present
        .iter()
        .enumerate()
        .map(|(k, &p)| SampleSpec {
            data: vec![k as u8; 30 + k],
            duration: 512,
            cts: (p - k as i32) * 512 + 1024,
            sync: k == 0,
            entry: 1,
        })
        .collect();
    TrackSpec {
        track_id: 1,
        handler: *b"vide",
        timescale: 12_800,
        language: *b"und",
        entries: vec![SampleEntrySpec::Avc {
            config: vec![1, 0x64, 0, 0x1F, 0xFF, 0xE0, 0],
            width: 320,
            height: 240,
        }],
        samples,
        edits,
        length_size: 4,
    }
}

fn audio_track() -> TrackSpec {
    TrackSpec {
        track_id: 2,
        handler: *b"soun",
        timescale: 48_000,
        language: *b"fra",
        entries: vec![SampleEntrySpec::Mp4a {
            esds: aac_esds(&[0x11, 0x90]),
            rate: 48_000,
            channels: 2,
            qt_version: 0,
        }],
        samples: (0..23)
            .map(|k| SampleSpec {
                data: vec![0xA0 ^ k as u8; 200 + 7 * k],
                duration: 1024,
                cts: 0,
                sync: true,
                entry: 1,
            })
            .collect(),
        edits: Vec::new(),
        length_size: 4,
    }
}

fn spec(tracks: Vec<TrackSpec>, layout: Layout) -> Mp4Spec {
    Mp4Spec {
        ftyp: Some((*b"isom", vec![*b"isom", *b"mp41"])),
        movie_timescale: 1000,
        tracks,
        layout,
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh: Vec::new(),
    }
}

fn edit(duration: u64, media_time: i64, rate: i32) -> EditSpec {
    EditSpec {
        duration,
        media_time,
        rate,
    }
}

#[test]
#[covers("MP4.PARSE.02")]
fn edit_list_shift_applied() {
    let bytes = build(&spec(
        vec![video_track(vec![edit(400, 1024, 0x0001_0000)])],
        Layout::MoovFirst,
    ));
    let (tree, movie) = open(&bytes);
    let v = &movie.tracks[0];
    assert_eq!(v.edits.len(), 1);
    assert_eq!(v.edits[0].media_time, 1024);
    let tl = Timeline::of(v, movie.timescale);
    assert!(tl.supported());
    let got = track_samples(&bytes, &tree, v);
    assert_eq!(got.len(), 10);
    let raw: Vec<i64> = got
        .iter()
        .map(|s| tl.raw_presentation(s.dts, s.cts_offset))
        .collect();
    assert_eq!(raw.iter().min(), Some(&0));
    for (s, r) in got.iter().zip(&raw) {
        assert_eq!(*r, s.dts as i64 + i64::from(s.cts_offset) - 1024);
    }
    let mut sorted = raw.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, (0..10).map(|k| k * 512).collect::<Vec<i64>>());
    // 512 ticks à 12 800 Hz = 3 600 ticks de 90 kHz.
    assert_eq!(tl.common(got[1].dts, got[1].cts_offset), 3 * 3_600);

    // Hors du cas pris en charge : la 1re entrée non vide s'applique, `supported` faux.
    for edits in [
        vec![edit(200, 1024, 0x0001_0000), edit(200, 4096, 0x0001_0000)],
        vec![edit(400, 1024, 0x0002_0000)],
        vec![edit(400, 1024, 0x0001_0000), edit(100, -1, 0x0001_0000)],
    ] {
        let bytes = build(&spec(vec![video_track(edits)], Layout::MoovFirst));
        let (_, movie) = open(&bytes);
        let tl = Timeline::of(&movie.tracks[0], movie.timescale);
        assert!(!tl.supported());
        assert_eq!(tl.raw_presentation(1024, 0), 0);
    }
    // Liste faite d'entrées vides seulement : rien n'est présenté, non pris en charge.
    let bytes = build(&spec(
        vec![video_track(vec![edit(400, -1, 0x0001_0000)])],
        Layout::MoovFirst,
    ));
    let (_, movie) = open(&bytes);
    assert!(!Timeline::of(&movie.tracks[0], movie.timescale).supported());
}

#[test]
#[covers("MP4.PARSE.02")]
fn empty_edit_delays_track() {
    // 500 ms vides (timescale du film 1 000) puis la piste depuis 0.
    let bytes = build(&spec(
        vec![video_track(vec![
            edit(500, -1, 0x0001_0000),
            edit(400, 0, 0x0001_0000),
        ])],
        Layout::MoovFirst,
    ));
    let (tree, movie) = open(&bytes);
    let v = &movie.tracks[0];
    let tl = Timeline::of(v, movie.timescale);
    assert!(tl.supported());
    let got = track_samples(&bytes, &tree, v);
    // 1re image présentée : dts 0 + cts 1024 → 1024/12 800 s + 0,5 s.
    let first = got
        .iter()
        .map(|s| tl.common(s.dts, s.cts_offset))
        .min()
        .unwrap();
    assert_eq!(first, 45_000 + 7_200);
    assert_eq!(tl.raw_presentation(0, 1024), 1024);
    assert_eq!(tl.duration_common(0, 512), 3_600);
}

#[test]
#[covers("MP4.PARSE.02")]
fn co64_and_stz2_read_like_stco_stsz() {
    let tracks = vec![video_track(Vec::new()), audio_track()];
    let plain = spec(tracks, Layout::MoovLast);
    let wide = Mp4Spec {
        co64: true,
        stz2: true,
        ..plain.clone()
    };
    let read = |s: &Mp4Spec| {
        let bytes = build(s);
        let (tree, movie) = open(&bytes);
        movie
            .tracks
            .iter()
            .map(|t| track_samples(&bytes, &tree, t))
            .collect::<Vec<_>>()
    };
    let a = read(&plain);
    let b = read(&wide);
    assert_eq!(a, b);
    assert_eq!(a[0].len(), 10);
    assert_eq!(a[1].len(), 23);
    // Chaque échantillon désigne ses propres octets dans le fichier construit.
    let bytes = build(&plain);
    for (t, track) in a.iter().zip(&plain.tracks) {
        for (s, spec) in t.iter().zip(&track.samples) {
            let at = s.offset as usize;
            assert_eq!(&bytes[at..at + s.size as usize], spec.data.as_slice());
            assert_eq!(s.duration, spec.duration);
            assert_eq!(s.cts_offset, spec.cts);
            assert_eq!(s.sync, spec.sync);
            assert_eq!(s.entry, 1);
        }
    }
}

#[test]
fn codec_configs_parsed() {
    let bytes = std::fs::read(corpus_file("mp4_hevc")).unwrap();
    let (_, movie) = open(&bytes);
    let v = handler(&movie, b"vide");
    assert_eq!(&v.entries[0].format, b"hvc1");
    assert_eq!((v.width, v.height), (640, 360));
    let CodecConfig::Hevc(h) = &v.entries[0].config else {
        panic!("{:?}", v.entries[0].config);
    };
    assert_eq!((h.profile, h.length_size), (1, 4));
    let types: Vec<u8> = h.arrays.iter().map(|(t, _)| *t).collect();
    // VPS, SPS, PPS (puis le SEI préfixe écrit par x265).
    assert_eq!(types[..3], [32, 33, 34]);
    for (_, nals) in &h.arrays[..3] {
        assert_eq!(nals.len(), 1);
        assert!(!nals[0].is_empty());
    }
    assert!(v.entries[0].config_offset.is_some());

    let bytes = std::fs::read(corpus_file("mp4_h264_aac")).unwrap();
    let (_, movie) = open(&bytes);
    let CodecConfig::Avc(a) = &handler(&movie, b"vide").entries[0].config else {
        panic!();
    };
    assert_eq!((a.profile, a.length_size), (100, 4));
    assert_eq!((a.sps.len(), a.pps.len()), (1, 1));
    assert_eq!(a.sps[0][0] & 0x1F, 7);
    assert_eq!(a.pps[0][0] & 0x1F, 8);

    let bytes = std::fs::read(corpus_file("mp4_aac_ac3")).unwrap();
    let (tree, movie) = open(&bytes);
    let configs: Vec<&CodecConfig> = movie.tracks.iter().map(|t| &t.entries[0].config).collect();
    assert!(matches!(configs[0], CodecConfig::Avc(_)));
    assert_eq!(
        *configs[1],
        CodecConfig::Aac {
            object_type: 2,
            rate: 48_000,
            channels: 2
        }
    );
    assert_eq!(*configs[2], CodecConfig::Ac3);
    let dac3 = tree.find(&[
        *b"moov", *b"trak", *b"mdia", *b"minf", *b"stbl", *b"stsd", *b"ac-3", *b"dac3",
    ]);
    assert_eq!(
        movie.tracks[2].entries[0].config_offset,
        Some(tree.nodes[dac3[0] as usize].header.offset)
    );
    assert_eq!(&movie.tracks[2].entries[0].format, b"ac-3");
    assert_eq!(movie.tracks[1].entries[0].original, *b"mp4a");
}

fn mvhd() -> BoxBuf {
    let mut mvhd = BoxBuf::full(*b"mvhd", 0, 0);
    mvhd.u32(0).u32(0).u32(1000).u32(0).zeros(80);
    mvhd
}

/// `trak` › `tkhd`, `edts` éventuel, `mdia` › `mdhd`, `hdlr`, `minf` › `stbl` › `stsd` (entrées
/// `entries`), `stbl_children`.
fn hand_trak(
    id: u32,
    entries: Vec<BoxBuf>,
    stbl_children: Vec<BoxBuf>,
    edts: Option<BoxBuf>,
) -> BoxBuf {
    let mut tkhd = BoxBuf::full(*b"tkhd", 0, 3);
    tkhd.u32(0).u32(0).u32(id).u32(0).u32(0).zeros(60);
    let mut mdhd = BoxBuf::full(*b"mdhd", 0, 0);
    mdhd.u32(0).u32(0).u32(1000).u32(0).u16(0x55C4).u16(0);
    let mut hdlr = BoxBuf::full(*b"hdlr", 0, 0);
    hdlr.u32(0).fourcc(*b"vide").zeros(13);
    let mut stsd = BoxBuf::full(*b"stsd", 0, 0);
    stsd.u32(entries.len() as u32);
    for e in entries {
        stsd.child(e);
    }
    let mut stbl = BoxBuf::new(*b"stbl");
    stbl.child(stsd);
    for c in stbl_children {
        stbl.child(c);
    }
    let mut minf = BoxBuf::new(*b"minf");
    minf.child(stbl);
    let mut mdia = BoxBuf::new(*b"mdia");
    mdia.child(mdhd).child(hdlr).child(minf);
    let mut trak = BoxBuf::new(*b"trak");
    trak.child(tkhd);
    if let Some(e) = edts {
        trak.child(e);
    }
    trak.child(mdia);
    trak
}

/// `moov` › `mvhd` et une piste (voir [`hand_trak`]) sans entrée.
fn hand_moov(stbl_children: Vec<BoxBuf>, edts: Option<BoxBuf>) -> Vec<u8> {
    let mut moov = BoxBuf::new(*b"moov");
    moov.child(mvhd())
        .child(hand_trak(1, Vec::new(), stbl_children, edts));
    moov.finish()
}

fn huge_tables(sample_size: u32) -> Vec<BoxBuf> {
    let mut stts = BoxBuf::full(*b"stts", 0, 0);
    stts.u32(1).u32(1 << 31).u32(1);
    let mut stsc = BoxBuf::full(*b"stsc", 0, 0);
    stsc.u32(1).u32(1).u32(1 << 31).u32(1);
    let mut stsz = BoxBuf::full(*b"stsz", 0, 0);
    stsz.u32(sample_size).u32(1 << 31);
    let mut stco = BoxBuf::full(*b"stco", 0, 0);
    stco.u32(1).u32(0);
    vec![stts, stsc, stsz, stco]
}

fn ids(findings: &[ma_bmff::Finding]) -> Vec<&'static str> {
    findings.iter().map(|f| f.def.id).collect()
}

#[test]
fn announced_counts_bounded_by_box() {
    // 2³¹ tailles annoncées dans un `stsz` de 20 octets : aucune présente.
    let bytes = hand_moov(huge_tables(0), None);
    let (tree, movie) = open(&bytes);
    let got = track_samples(&bytes, &tree, &movie.tracks[0]);
    assert!(got.is_empty());
    assert!(got.capacity() <= 20 / 4);
    // Comptes d'entrées annoncés dans `elst` : rien d'alloué au-delà des octets.
    let mut elst = BoxBuf::full(*b"elst", 0, 0);
    elst.u32(u32::MAX);
    let mut edts = BoxBuf::new(*b"edts");
    edts.child(elst);
    let bytes = hand_moov(huge_tables(0), Some(edts));
    let (_, movie) = open(&bytes);
    assert!(movie.tracks[0].edits.is_empty());
    assert_eq!(movie.tracks[0].language.as_deref(), Some("und"));
}

#[test]
fn constant_size_bounded_by_source_and_budget() {
    // Taille constante 1, 2³¹ annoncés : borné par la source (len + 1), marqué.
    let bytes = hand_moov(huge_tables(1), None);
    let (tree, movie) = open(&bytes);
    let limits = Limits::default();
    let mut budget = SampleBudget::new(&limits);
    let list = list_with(&bytes, &tree, &movie.tracks[0], &limits, &mut budget);
    assert_eq!(list.samples.len(), bytes.len() + 1);
    assert_eq!(list.announced, 1 << 31);
    assert_eq!(list.truncated, Some(Truncation::Source));
    assert_eq!(
        budget.remaining(),
        limits.max_samples - list.samples.len() as u64
    );

    // Budget commun à tout le film : 8 pistes hostiles, 1 000 échantillons en tout.
    let mut moov = BoxBuf::new(*b"moov");
    moov.child(mvhd());
    for id in 1..=8 {
        moov.child(hand_trak(id, Vec::new(), huge_tables(1), None));
    }
    let bytes = moov.finish();
    let limits = Limits {
        max_samples: 1000,
        ..Limits::default()
    };
    let (tree, movie) = open_with(&bytes, &limits);
    let mut budget = SampleBudget::new(&limits);
    let lists: Vec<SampleList> = movie
        .tracks
        .iter()
        .map(|t| list_with(&bytes, &tree, t, &limits, &mut budget))
        .collect();
    let total: usize = lists.iter().map(|l| l.samples.len()).sum();
    assert_eq!(total, 1000);
    assert_eq!(budget.remaining(), 0);
    let last = &lists[7];
    assert!(last.samples.is_empty());
    assert_eq!(last.truncated, Some(Truncation::Budget));
    assert_eq!(ids(&last.findings), ["mp4-sample-limit"]);
    assert_eq!(last.findings[0].track, Some(8));
    let first = &lists[0];
    assert_eq!(first.samples[999].offset, 999);
    assert_eq!(first.samples[999].dts, 999);
    assert_eq!(first.truncated, Some(Truncation::Budget));
    assert_eq!(ids(&first.findings), ["mp4-sample-limit"]);
}

#[test]
fn per_sample_sizes_capped_by_budget_and_box_bytes() {
    let bytes = build(&spec(vec![audio_track()], Layout::MoovFirst));
    let limits = Limits {
        max_samples: 10,
        ..Limits::default()
    };
    let (tree, movie) = open_with(&bytes, &limits);
    let list = list_with(
        &bytes,
        &tree,
        &movie.tracks[0],
        &limits,
        &mut SampleBudget::new(&limits),
    );
    assert_eq!(list.samples.len(), 10);
    assert_eq!(
        (list.announced, list.truncated),
        (23, Some(Truncation::Budget))
    );
    assert_eq!(ids(&list.findings), ["mp4-sample-limit"]);

    // `stsz` coupé par `max_box_bytes` (20 + 4·5 octets lus) : 5 tailles, coupe constatée.
    let limits = Limits {
        max_box_bytes: 32,
        ..Limits::default()
    };
    let (tree, movie) = open_with(&bytes, &limits);
    let list = list_with(
        &bytes,
        &tree,
        &movie.tracks[0],
        &limits,
        &mut SampleBudget::new(&limits),
    );
    assert_eq!(list.truncated, Some(Truncation::TableBytes));
    assert!(ids(&list.findings).contains(&"mp4-box-read-limit"));
    assert_eq!(list.samples.len(), 5);
}

/// PERF.INDEX.02 (Ruling 19 de M8b) : à 8 M échantillons (tailles par échantillon, `ctts` à
/// runs de 2, 30 échantillons par morceau : un `moov` sous `max_box_bytes`), les tables tenues
/// en mémoire restent sous 100 Mo et sous deux fois les octets des boîtes ; elles ne consomment
/// pas le budget (la passe le fait, piste par piste).
#[test]
fn tables_at_max_samples_stay_bounded() {
    let n: u32 = 8_000_000;
    let per_chunk = 30;
    let chunks = n.div_ceil(per_chunk);
    let mut stts = BoxBuf::full(*b"stts", 0, 0);
    stts.u32(1).u32(n).u32(1);
    let mut ctts = BoxBuf::full(*b"ctts", 0, 0);
    ctts.u32(n / 2);
    for k in 0..n / 2 {
        ctts.u32(2).u32(k % 3);
    }
    let mut stsc = BoxBuf::full(*b"stsc", 0, 0);
    stsc.u32(1).u32(1).u32(per_chunk).u32(1);
    let mut stsz = BoxBuf::full(*b"stsz", 0, 0);
    stsz.u32(0).u32(n);
    for k in 0..n {
        stsz.u32(1 + k % 7);
    }
    let mut stco = BoxBuf::full(*b"stco", 0, 0);
    stco.u32(chunks);
    for k in 0..chunks {
        stco.u32(k);
    }
    let bytes = hand_moov(vec![stts, ctts, stsc, stsz, stco], None);
    let limits = Limits::default();
    assert!(bytes.len() as u64 <= limits.max_box_bytes);
    let (tree, movie) = open(&bytes);
    let budget = SampleBudget::new(&limits);
    let tables = sample_tables(
        &bytes.as_slice(),
        &tree,
        &movie.tracks[0],
        &limits,
        &budget,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(tables.bound(), u64::from(n));
    assert_eq!(budget.remaining(), limits.max_samples);
    let heap = tables.heap_bytes();
    assert!(heap <= 100 << 20, "{heap} octets");
    assert!(
        heap <= 2 * bytes.len(),
        "{heap} octets pour {}",
        bytes.len()
    );
}

#[test]
fn cancel_stops_samples() {
    let bytes = hand_moov(huge_tables(1), None);
    let (tree, movie) = open(&bytes);
    let limits = Limits::default();
    let res = samples(
        &bytes.as_slice(),
        &tree,
        &movie.tracks[0],
        &limits,
        &mut SampleBudget::new(&limits),
        &AtomicBool::new(true),
    );
    assert_eq!(res, Err(ma_bmff::ReadError::Cancelled));
    let tree = read_tree(
        &bytes.as_slice(),
        0..bytes.len() as u64,
        &limits,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(
        parse_movie(&bytes.as_slice(), &tree, &limits, &AtomicBool::new(true)),
        Err(ma_bmff::ReadError::Cancelled)
    );
}

#[test]
fn track_and_entry_counts_capped() {
    let mut moov = BoxBuf::new(*b"moov");
    moov.child(mvhd());
    for id in 1..=5 {
        let entries = (0..4).map(|_| BoxBuf::new(*b"evte")).collect();
        moov.child(hand_trak(id, entries, Vec::new(), None));
    }
    let bytes = moov.finish();
    let limits = Limits {
        max_tracks: 3,
        max_sample_entries: 2,
        ..Limits::default()
    };
    let (tree, movie) = open_with(&bytes, &limits);
    assert_eq!(movie.tracks.len(), 3);
    assert_eq!(movie.tracks[2].path.to_string(), "moov/trak[2]");
    assert_eq!(movie.tracks[2].path, tree.path_of(movie.tracks[2].node));
    assert!(movie.tracks.iter().all(|t| t.entries.len() == 2));
    let found = ids(&movie.findings);
    assert_eq!(found.iter().filter(|i| **i == "mp4-count-limit").count(), 4);
}

/// `stsc` à plusieurs séries, `stz2` à champs de 4 bits, `ctts` v0 lu signé.
#[test]
#[covers("MP4.PARSE.02")]
fn hand_built_tables() {
    let mut stts = BoxBuf::full(*b"stts", 0, 0);
    stts.u32(2).u32(4).u32(10).u32(3).u32(20);
    // ctts version 0, valeurs « non signées » 0xFFFF_FFF6 = −10.
    let mut ctts = BoxBuf::full(*b"ctts", 0, 0);
    ctts.u32(2).u32(2).u32(30).u32(5).u32(0xFFFF_FFF6);
    // Morceaux 1-2 : 2 échantillons, entrée 1 ; 3-4 : 1, entrée 2 ; 5 et suivants : 3, entrée 1.
    let mut stsc = BoxBuf::full(*b"stsc", 0, 0);
    stsc.u32(3)
        .u32(1)
        .u32(2)
        .u32(1)
        .u32(3)
        .u32(1)
        .u32(2)
        .u32(5)
        .u32(3)
        .u32(1);
    let mut stz2 = BoxBuf::full(*b"stz2", 0, 0);
    stz2.zeros(3).u8(4).u32(7).bytes(&[0x12, 0x34, 0x56, 0x70]);
    let mut stco = BoxBuf::full(*b"stco", 0, 0);
    stco.u32(5).u32(100).u32(200).u32(300).u32(400).u32(500);
    let mut stss = BoxBuf::full(*b"stss", 0, 0);
    stss.u32(2).u32(6).u32(1);
    let entries = vec![BoxBuf::new(*b"evte"), BoxBuf::new(*b"evte")];
    let mut moov = BoxBuf::new(*b"moov");
    moov.child(mvhd()).child(hand_trak(
        1,
        entries,
        vec![stts, ctts, stsc, stz2, stco, stss],
        None,
    ));
    let bytes = moov.finish();
    let (tree, movie) = open(&bytes);
    let got = track_samples(&bytes, &tree, &movie.tracks[0]);
    let rows: Vec<_> = got
        .iter()
        .map(|s| {
            (
                (s.offset, s.size, s.dts, s.cts_offset),
                (s.duration, s.sync, s.entry, s.chunk),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ((100, 1, 0, 30), (10, true, 1, 1)),
            ((101, 2, 10, 30), (10, false, 1, 1)),
            ((200, 3, 20, -10), (10, false, 1, 2)),
            ((203, 4, 30, -10), (10, false, 1, 2)),
            ((300, 5, 40, -10), (20, false, 2, 3)),
            ((400, 6, 60, -10), (20, true, 2, 4)),
            ((500, 7, 80, -10), (20, false, 1, 5)),
        ]
    );
}

#[test]
#[covers("MP4.PARSE.02")]
fn negative_ctts_v1_and_v0() {
    let mut track = video_track(Vec::new());
    for s in &mut track.samples {
        s.cts -= 1024;
    }
    assert!(track.samples.iter().any(|s| s.cts < 0));
    let expected: Vec<i32> = track.samples.iter().map(|s| s.cts).collect();
    let mut bytes = build(&spec(vec![track], Layout::MoovFirst));
    let read = |bytes: &[u8]| {
        let (tree, movie) = open(bytes);
        track_samples(bytes, &tree, &movie.tracks[0])
            .iter()
            .map(|s| s.cts_offset)
            .collect::<Vec<i32>>()
    };
    assert_eq!(read(&bytes), expected);
    // Même table en version 0 (valeurs écrites telles quelles) : lue signée.
    let at = ma_testkit::bmff::find_boxes(
        &bytes,
        &[*b"moov", *b"trak", *b"mdia", *b"minf", *b"stbl", *b"ctts"],
    )[0]
    .0;
    assert_eq!(bytes[at + 8], 1);
    bytes[at + 8] = 0;
    assert_eq!(read(&bytes), expected);
}

#[test]
fn rounding_half_tick() {
    assert_eq!(to_90k(1, 44_100), 2);
    assert_eq!(to_90k(1, 48_000), 2);
    assert_eq!(to_90k(1001, 30_000), 3003);
    assert_eq!(to_90k(1, 180_000), 1, "moitié vers +∞");
    assert_eq!(to_90k(-1, 180_000), 0, "moitié vers +∞");
    assert_eq!(to_90k(-1, 44_100), -2);
    assert_eq!(to_90k(7, 0), 0);
    assert_eq!(to_90k(i128::MAX, 1), i64::MAX);

    let mut tracks = vec![audio_track()];
    tracks[0].timescale = 44_100;
    tracks[0].samples.truncate(1);
    let bytes = build(&spec(tracks, Layout::MoovFirst));
    let (_, movie) = open(&bytes);
    let tl = Timeline::of(&movie.tracks[0], movie.timescale);
    let mut total = 0;
    for k in 0..10_000u64 {
        let (a, b) = (k * 1024, (k + 1) * 1024);
        let d = tl.duration_common(a, b);
        assert!(d == 2089 || d == 2090, "trame {k} : {d}");
        assert_half_tick(tl.common(a, 0), a as i64, 44_100);
        total += d;
    }
    assert_eq!(total, tl.common(10_000 * 1024, 0));
}

/// HE-AAC : fréquence de sortie de la SBR, signalée explicitement (AOT 5 en tête) ou par
/// l'extension 0x2B7, égale à celle que lit `ffprobe` ; sans signalisation, celle du cœur.
#[test]
fn he_aac_rate_matches_ffprobe() {
    let dir = std::env::temp_dir().join(format!("ma-bmff-heaac-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cases: [(&[u8], u8, u32); 3] = [
        (&[0x2B, 0x11, 0x88, 0x00], 5, 48_000),
        (&[0x13, 0x10, 0x56, 0xE5, 0x98], 5, 48_000),
        (&[0x13, 0x10], 2, 24_000),
    ];
    let mut failures = Vec::new();
    for (k, (asc, object_type, rate)) in cases.iter().enumerate() {
        let mut track = audio_track();
        track.entries = vec![SampleEntrySpec::Mp4a {
            esds: aac_esds(asc),
            rate: 24_000,
            channels: 2,
            qt_version: 0,
        }];
        let bytes = build(&spec(vec![track], Layout::MoovFirst));
        let (_, movie) = open(&bytes);
        let got = movie.tracks[0].entries[0].config.clone();
        let path = dir.join(format!("{k}.mp4"));
        std::fs::write(&path, &bytes).unwrap();
        let probe = ma_testkit::ffprobe_audio_rate(&path);
        if got
            != (CodecConfig::Aac {
                object_type: *object_type,
                rate: *rate,
                channels: 2,
            })
            || probe != Some(*rate)
        {
            failures.push((k, got, probe));
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(failures.is_empty(), "{failures:?}");
}
