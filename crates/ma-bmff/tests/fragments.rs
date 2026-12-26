//! Fragments (`moof`/`mdat`), valeurs par défaut (`trun` > `tfhd` > `trex`), `sidx`, fragment
//! seul : corpus (`fmp4_ref`, `frag_lone`) comparé au MP4 d'origine, fichiers construits par
//! `ma_testkit::bmff`.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::similar_names,
    clippy::assert_is_empty
)]

use std::sync::atomic::AtomicBool;

use ma_bmff::{
    BoxTree, Fragment, FragmentReader, Limits, Movie, Sample, SampleBudget, Timeline, parse_movie,
    read_tree, samples,
};
use ma_testkit::bmff::{
    BoxBuf, DefaultsIn, Layout, Mp4Spec, SampleEntrySpec, SampleSpec, TrackSpec, build, find_boxes,
    top_level,
};
use ma_testkit::{corpus_annex, corpus_file};
use ma_trace::covers;

fn open(bytes: &[u8]) -> (BoxTree, Movie) {
    let limits = Limits::default();
    let cancel = AtomicBool::new(false);
    let tree = read_tree(&bytes, 0..bytes.len() as u64, &limits, &cancel).unwrap();
    let movie = parse_movie(&bytes, &tree, &limits, &cancel).unwrap();
    (tree, movie)
}

/// Tous les fragments à partir de `from`, chacun lu à la fin du précédent.
fn read_all(bytes: &[u8], movie: Option<&Movie>, from: u64, limits: &Limits) -> Vec<Fragment> {
    let mut r = FragmentReader::new(movie);
    let mut at = from;
    let mut out = Vec::new();
    while let Some(f) = r
        .next(
            &bytes,
            at,
            bytes.len() as u64,
            limits,
            &AtomicBool::new(false),
        )
        .unwrap()
    {
        assert!(f.range.end > at, "le lecteur avance");
        at = f.range.end;
        out.push(f);
    }
    out
}

/// Échantillons de la piste `id`, fragments mis bout à bout.
fn track_of(frags: &[Fragment], id: u32) -> Vec<Sample> {
    frags
        .iter()
        .flat_map(|f| f.trafs.iter())
        .filter(|t| t.track_id == id)
        .flat_map(|t| t.samples.iter().copied())
        .collect()
}

fn bytes_of<'a>(bytes: &'a [u8], s: &Sample) -> &'a [u8] {
    &bytes[s.offset as usize..s.offset as usize + s.size as usize]
}

fn moov_end(bytes: &[u8]) -> u64 {
    top_level(bytes)
        .iter()
        .find(|b| &b.1 == b"moov")
        .map(|b| (b.0 + b.2) as u64)
        .unwrap()
}

#[test]
#[covers("MP4.PARSE.03")]
fn fmp4_segment_per_moof() {
    let bytes = std::fs::read(corpus_file("fmp4_ref")).unwrap();
    let (_, movie) = open(&bytes);
    let frags = read_all(&bytes, Some(&movie), 0, &Limits::default());
    let top = top_level(&bytes);
    let moofs: Vec<_> = top.iter().filter(|b| &b.1 == b"moof").collect();
    assert_eq!(frags.len(), moofs.len());
    assert!(frags.len() >= 10);
    // Le 1er fragment commence après le `moov` (sidx globaux compris).
    assert_eq!(frags[0].range.start, moov_end(&bytes));
    for (i, (f, m)) in frags.iter().zip(&moofs).enumerate() {
        assert_eq!(f.index, i as u32);
        assert_eq!(f.moof_offset, m.0 as u64);
        assert_eq!(f.sequence, Some(i as u32 + 1));
        assert!(f.findings.is_empty(), "{:?}", f.findings);
        // `mdat` juste après le `moof` : la plage finit avec lui.
        let mdat = top.iter().find(|b| b.0 == m.0 + m.2).unwrap();
        assert_eq!(&mdat.1, b"mdat");
        assert_eq!(f.mdat, Some((mdat.0 + 8) as u64..(mdat.0 + mdat.2) as u64));
        assert_eq!(f.range.end, (mdat.0 + mdat.2) as u64);
        if let Some(next) = frags.get(i + 1) {
            assert_eq!(next.range.start, f.range.end, "fragment {i} : pas de trou");
        }
        let ids: Vec<u32> = f.trafs.iter().map(|t| t.track_id).collect();
        assert_eq!(ids, [1, 2]);
        // Échantillons dans le `mdat` du fragment.
        for s in f.trafs.iter().flat_map(|t| &t.samples) {
            let r = f.mdat.clone().unwrap();
            assert!(r.start <= s.offset && s.offset + u64::from(s.size) <= r.end);
        }
    }
    // Après le dernier fragment : `mfra`, plus de `moof`.
    assert!(top.iter().any(|b| &b.1 == b"mfra"));
    // `mvex` : un `trex` par piste, sans `mehd`.
    let ext = movie.extends.as_ref().unwrap();
    let ids: Vec<(u32, u32)> = ext.trex.iter().map(|t| (t.track_id, t.entry)).collect();
    assert_eq!(ids, [(1, 1), (2, 1)]);
    assert_eq!(ext.fragment_duration, None);
}

#[test]
#[covers("MP4.PARSE.03")]
fn fragment_pts_equal_plain_mp4() {
    let plain = std::fs::read(corpus_file("mp4_h264_aac")).unwrap();
    let (ptree, pmovie) = open(&plain);
    let frag = std::fs::read(corpus_file("fmp4_ref")).unwrap();
    let (_, fmovie) = open(&frag);
    let frags = read_all(&frag, Some(&fmovie), moov_end(&frag), &Limits::default());
    let limits = Limits::default();
    let mut budget = SampleBudget::new(&limits);
    for (pt, ft) in pmovie.tracks.iter().zip(&fmovie.tracks) {
        assert_eq!(pt.track_id, ft.track_id);
        let want = samples(
            &plain,
            &ptree,
            pt,
            &limits,
            &mut budget,
            &AtomicBool::new(false),
        )
        .unwrap()
        .samples;
        let got = track_of(&frags, ft.track_id);
        assert_eq!(got.len(), want.len(), "piste {}", pt.track_id);
        // `fmp4_ref` garde la liste d'édition du MP4 dans son init (`delay_moov`) : mêmes
        // instants de présentation, échantillon par échantillon, amorce AAC comprise (durée
        // d'édition 0 en fragmenté : inconnue à l'écriture de l'init).
        let media = |t: &ma_bmff::Track| -> Vec<(i64, i32)> {
            t.edits.iter().map(|e| (e.media_time, e.rate)).collect()
        };
        assert_eq!(media(ft), media(pt));
        let tl = Timeline::of(pt, pmovie.timescale);
        let ftl = Timeline::of(ft, fmovie.timescale);
        assert!(ftl.supported());
        for (i, (g, w)) in got.iter().zip(&want).enumerate() {
            let what = format!("piste {} échantillon {i}", pt.track_id);
            assert_eq!(
                ftl.common(g.dts, g.cts_offset),
                tl.common(w.dts, w.cts_offset),
                "{what}"
            );
            assert_eq!(
                ftl.raw_presentation(g.dts, g.cts_offset),
                tl.raw_presentation(w.dts, w.cts_offset),
                "{what}"
            );
            assert_eq!(
                (g.dts, g.duration, g.size, g.sync, g.entry, g.cts_offset),
                (w.dts, w.duration, w.size, w.sync, w.entry, w.cts_offset),
                "{what}"
            );
            assert_eq!(bytes_of(&frag, g), bytes_of(&plain, w), "{what}");
        }
    }
}

/// Piste de `n` échantillons uniformes (taille `size`, durée `duration`), synchrones tous les
/// `gop`, décalages de composition variés.
fn uniform_track(id: u32, handler: [u8; 4], n: usize, size: usize, gop: usize) -> TrackSpec {
    let entry = if &handler == b"vide" {
        SampleEntrySpec::Avc {
            config: vec![1, 0x64, 0, 0x1F, 0xFF, 0xE0, 0],
            width: 320,
            height: 240,
        }
    } else {
        SampleEntrySpec::Raw {
            fourcc: *b"mp4a",
            body: vec![0; 28],
        }
    };
    TrackSpec {
        track_id: id,
        handler,
        timescale: 12_800,
        language: *b"und",
        entries: vec![entry],
        samples: (0..n)
            .map(|k| SampleSpec {
                data: vec![(k as u8).wrapping_mul(7).wrapping_add(id as u8); size],
                duration: 512,
                cts: if gop > 1 { ((k % 3) as i32) * 512 } else { 0 },
                sync: k % gop == 0,
                entry: 1,
            })
            .collect(),
        edits: Vec::new(),
        length_size: 4,
    }
}

fn fragmented(defaults_in: DefaultsIn) -> Mp4Spec {
    Mp4Spec {
        ftyp: Some((*b"iso6", vec![*b"iso6", *b"mp41"])),
        movie_timescale: 1000,
        tracks: vec![
            uniform_track(1, *b"vide", 12, 100, 4),
            uniform_track(2, *b"soun", 13, 50, 1),
        ],
        layout: Layout::Fragmented {
            samples_per_fragment: 4,
            sidx: false,
            styp: None,
            tfdt: true,
            one_track_per_fragment: false,
            defaults_in,
        },
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh: Vec::new(),
    }
}

/// `(dts, cts, durée, taille, synchrone, entrée, octets)` de chaque échantillon de chaque piste.
type Seen = Vec<(u64, i32, u32, u32, bool, u32, Vec<u8>)>;

fn seen(bytes: &[u8], frags: &[Fragment], id: u32) -> Seen {
    track_of(frags, id)
        .iter()
        .map(|s| {
            (
                s.dts,
                s.cts_offset,
                s.duration,
                s.size,
                s.sync,
                s.entry,
                bytes_of(bytes, s).to_vec(),
            )
        })
        .collect()
}

#[test]
#[covers("MP4.PARSE.03")]
fn trex_tfhd_defaults_applied() {
    let reference = build(&fragmented(DefaultsIn::Trun));
    let (_, m) = open(&reference);
    let frags = read_all(&reference, Some(&m), 0, &Limits::default());
    assert_eq!(frags.len(), 4);
    let want: Vec<Seen> = [1, 2]
        .iter()
        .map(|&id| seen(&reference, &frags, id))
        .collect();
    assert_eq!(want[0].len(), 12);
    assert_eq!(want[1].len(), 13);
    for mode in [DefaultsIn::Tfhd, DefaultsIn::Trex] {
        let bytes = build(&fragmented(mode));
        // `trun` sans durées ni tailles.
        for (at, _) in find_boxes(&bytes, &[*b"moof", *b"traf", *b"trun"]) {
            let flags = u32::from_be_bytes(bytes[at + 8..at + 12].try_into().unwrap());
            assert_eq!(flags & 0x300, 0, "{mode:?}");
        }
        let (_, m) = open(&bytes);
        let frags = read_all(&bytes, Some(&m), 0, &Limits::default());
        for (k, id) in [1u32, 2].iter().enumerate() {
            assert_eq!(seen(&bytes, &frags, *id), want[k], "{mode:?} piste {id}");
        }
    }
}

#[test]
fn lone_fragment_without_movie_has_zero_defaults() {
    // `trex` seul porteur des durées et tailles : sans `moov`, elles valent 0.
    let bytes = build(&fragmented(DefaultsIn::Trex));
    let start = moov_end(&bytes);
    let frags = read_all(&bytes, None, start, &Limits::default());
    assert_eq!(frags.len(), 4);
    let v = track_of(&frags, 1);
    assert_eq!(v.len(), 12);
    assert!(v.iter().all(|s| s.size == 0 && s.duration == 0));
    // Décalages de composition (dans le `trun`) gardés ; temps de décodage de `tfdt`.
    assert_eq!(v[4].dts, 4 * 512);
    assert_eq!(v[1].cts_offset, 512);
}

#[test]
fn global_sidx_references() {
    let bytes = std::fs::read(corpus_file("fmp4_ref")).unwrap();
    let (_, movie) = open(&bytes);
    let frags = read_all(&bytes, Some(&movie), moov_end(&bytes), &Limits::default());
    // Deux `sidx` globaux (un par piste) devant le 1er fragment, aucun ensuite.
    let sidx = &frags[0].sidx;
    assert_eq!(sidx.len(), 2);
    assert!(frags[1..].iter().all(|f| f.sidx.is_empty()));
    let ids: Vec<u32> = sidx.iter().map(|s| s.reference_id).collect();
    assert_eq!(ids, [1, 2]);
    assert_eq!(sidx[0].timescale, 12_800);
    assert_eq!(sidx[1].timescale, 48_000);
    // Le 1er `sidx` saute le second pour atteindre le 1er `moof`.
    assert_eq!(sidx[0].offset, frags[0].range.start);
    assert_eq!(sidx[1].offset + sidx[0].first_offset, frags[0].moof_offset);
    assert_eq!(
        sidx[1].offset + 160 + sidx[1].first_offset,
        frags[0].moof_offset
    );
    for s in sidx {
        assert_eq!(s.refs.len(), frags.len());
        for (r, f) in s.refs.iter().zip(&frags) {
            assert!(!r.is_sidx);
            assert_eq!(u64::from(r.size), f.range.end - f.moof_offset);
            assert!(r.starts_with_sap);
        }
    }
    // Durées : celles des échantillons de la piste dans chaque fragment.
    for (r, f) in sidx[0].refs.iter().zip(&frags) {
        let d: u64 = f.trafs[0]
            .samples
            .iter()
            .map(|s| u64::from(s.duration))
            .sum();
        assert_eq!(u64::from(r.duration), d);
    }
}

#[test]
fn lone_fragment_reads_without_moov() {
    let bytes = std::fs::read(corpus_file("frag_lone")).unwrap();
    let limits = Limits::default();
    let frags = read_all(&bytes, None, 0, &limits);
    assert_eq!(frags.len(), 1);
    let f = &frags[0];
    assert_eq!(f.range, 0..bytes.len() as u64);
    let top = top_level(&bytes);
    let kinds: Vec<[u8; 4]> = top.iter().map(|b| b.1).collect();
    assert_eq!(
        kinds,
        [*b"styp", *b"emsg", *b"emsg", *b"sidx", *b"moof", *b"mdat"]
    );
    assert_eq!(f.styp.as_ref().unwrap().major, *b"msdh");
    assert_eq!(f.emsg.len(), 2);
    assert_eq!(f.sidx.len(), 1);
    assert_eq!(f.moof_offset, top[4].0 as u64);
    assert_eq!(f.sequence, Some(3));
    assert_eq!(f.trafs.len(), 1);
    let t = &f.trafs[0];
    assert_eq!(t.track_id, 1);
    assert_eq!(t.samples.len(), 50);
    assert_eq!(t.tfdt, Some(4 * 12_800));
    assert_eq!(t.samples[0].dts, 4 * 12_800);
    assert!(t.samples[0].sync);
    assert!(t.samples.iter().all(|s| s.duration == 512 && s.size > 0));
    assert!(f.findings.is_empty(), "{:?}", f.findings);
    // Carry M1 (Tâche 5) : sans `ftyp` ni `moov`, ce n'est pas un MOV.
    let (_, lone) = open(&bytes);
    assert!(lone.ftyp.is_none() && lone.moov.is_none());
    assert!(!lone.mov);
    // Avec l'init de la représentation : mêmes échantillons.
    let init = std::fs::read(corpus_annex("frag_lone", "frag_lone_init.mp4")).unwrap();
    let (_, m) = open(&init);
    assert_eq!(m.extends.as_ref().unwrap().trex.len(), 1);
    let with = read_all(&bytes, Some(&m), 0, &limits);
    assert_eq!(with[0].trafs[0].samples, t.samples);
}

/// `moof` à la main : `trafs` = `(tfhd_flags, base_data_offset, data_offset du trun, tailles)`.
fn moof(seq: u32, trafs: &[(u32, u64, Option<i32>, &[u32])]) -> Vec<u8> {
    let mut m = BoxBuf::new(*b"moof");
    let mut mfhd = BoxBuf::full(*b"mfhd", 0, 0);
    mfhd.u32(seq);
    m.child(mfhd);
    for (k, &(flags, base, off, sizes)) in trafs.iter().enumerate() {
        let mut traf = BoxBuf::new(*b"traf");
        let mut tfhd = BoxBuf::full(*b"tfhd", 0, flags);
        tfhd.u32(k as u32 + 1);
        if flags & 1 != 0 {
            tfhd.u64(base);
        }
        traf.child(tfhd);
        let mut trun = BoxBuf::full(*b"trun", 0, 0x300 | u32::from(off.is_some()));
        trun.u32(sizes.len() as u32);
        if let Some(o) = off {
            trun.i32(o);
        }
        for &s in sizes {
            trun.u32(10).u32(s);
        }
        traf.child(trun);
        m.child(traf);
    }
    m.finish()
}

#[test]
fn base_data_offset_rules() {
    // Sans `default-base-is-moof` ni `base_data_offset` : 1er `traf` depuis le `moof`, le suivant
    // à la fin des données du précédent.
    let len = moof(1, &[(0, 0, Some(0), &[3, 4]), (0, 0, None, &[5])]).len();
    let mut bytes = moof(
        1,
        &[(0, 0, Some(len as i32 + 8), &[3, 4]), (0, 0, None, &[5])],
    );
    let mut mdat = BoxBuf::new(*b"mdat");
    mdat.bytes(&[1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 3]);
    bytes.extend(mdat.finish());
    let frags = read_all(&bytes, None, 0, &Limits::default());
    let offs: Vec<Vec<u64>> = frags[0]
        .trafs
        .iter()
        .map(|t| t.samples.iter().map(|s| s.offset).collect())
        .collect();
    let d = len as u64 + 8;
    assert_eq!(offs, [vec![d, d + 3], vec![d + 7]]);
    assert_eq!(frags[0].trafs[1].samples[0].dts, 0);
    // `base_data_offset` explicite (drapeaux 0x000001, comme FFmpeg sans
    // `default_base_moof`), puis une 2e paire : temps de décodage continués sans `tfdt`.
    let mut bytes = Vec::new();
    for seq in 1..=2u32 {
        let at = bytes.len() as u64;
        let probe = moof(seq, &[(1, 0, Some(0), &[2])]).len() as u64;
        bytes.extend(moof(seq, &[(1, at + probe + 8, Some(0), &[2])]));
        let mut mdat = BoxBuf::new(*b"mdat");
        mdat.bytes(&[seq as u8; 2]);
        bytes.extend(mdat.finish());
    }
    let frags = read_all(&bytes, None, 0, &Limits::default());
    assert_eq!(frags.len(), 2);
    for f in &frags {
        let s = f.trafs[0].samples[0];
        assert_eq!(s.offset, f.mdat.clone().unwrap().start);
        assert_eq!(bytes_of(&bytes, &s), [f.sequence.unwrap() as u8; 2]);
    }
    assert_eq!(frags[1].trafs[0].samples[0].dts, 10);
    assert_eq!(frags[1].trafs[0].tfdt, None);
}

#[test]
fn fragment_limits_are_findings() {
    let bytes = build(&fragmented(DefaultsIn::Trun));
    let (_, m) = open(&bytes);
    // Budget d'échantillons du lecteur : 6 pour tout le fichier.
    let limits = Limits {
        max_samples: 6,
        ..Limits::default()
    };
    let frags = read_all(&bytes, Some(&m), 0, &limits);
    let total: usize = frags
        .iter()
        .flat_map(|f| &f.trafs)
        .map(|t| t.samples.len())
        .sum();
    assert_eq!(total, 6);
    let ids: Vec<&str> = frags
        .iter()
        .flat_map(|f| &f.findings)
        .map(|f| f.def.id)
        .collect();
    assert!(!ids.is_empty() && ids.iter().all(|&i| i == "mp4-sample-limit"));
    // `moof` plus grand que `max_box_bytes` : lu en partie, constat.
    let limits = Limits {
        max_box_bytes: 40,
        ..Limits::default()
    };
    let frags = read_all(&bytes, Some(&m), 0, &limits);
    assert_eq!(frags.len(), 4);
    assert!(
        frags
            .iter()
            .all(|f| f.findings.iter().any(|x| x.def.id == "mp4-box-read-limit"))
    );
    // Nombre de `traf` d'un `moof` au-delà de `max_tracks`.
    let limits = Limits {
        max_tracks: 1,
        ..Limits::default()
    };
    let frags = read_all(&bytes, Some(&m), 0, &limits);
    assert!(frags.iter().all(|f| f.trafs.len() == 1));
    assert!(
        frags[0]
            .findings
            .iter()
            .any(|x| x.def.id == "mp4-count-limit")
    );
}

#[test]
fn hostile_bytes_never_loop() {
    // Taille invalide, `moof` vide, `mdat` absent, `moof` tronqué : lecture finie, jamais de
    // panique.
    let mut bytes = BoxBuf::new(*b"moof").finish();
    bytes.extend([0, 0, 0, 4, b'f', b'r', b'e', b'e']);
    let frags = read_all(&bytes, None, 0, &Limits::default());
    assert_eq!(frags.len(), 1);
    assert_eq!(frags[0].mdat, None);
    assert!(frags[0].trafs.is_empty());
    let mut cut = moof(1, &[(0, 0, Some(0), &[3, 4])]);
    cut.truncate(cut.len() - 5);
    let frags = read_all(&cut, None, 0, &Limits::default());
    assert_eq!(frags.len(), 1);
    assert_eq!(frags[0].trafs[0].samples.len(), 1);
}

#[test]
fn mdat_found_after_interleaved_boxes() {
    // `moof`, `free`, `emsg`, `mdat` : le `mdat` est trouvé, l'`emsg` intercalé rendu avec le
    // fragment (offset après le `moof`), la plage couvre le tout.
    let free = BoxBuf::new(*b"free").finish();
    let emsg = ma_testkit::bmff::emsg_box(&ma_testkit::bmff::EmsgSpec {
        version: 1,
        scheme: "s".into(),
        value: String::new(),
        timescale: 1000,
        time: 0,
        duration: 0,
        id: 1,
        data: Vec::new(),
        before_fragment: 0,
    });
    let len = moof(1, &[(0, 0, Some(0), &[3])]).len();
    let gap = free.len() + emsg.len();
    let mut bytes = moof(1, &[(0, 0, Some((len + gap + 8) as i32), &[3])]);
    bytes.extend(&free);
    bytes.extend(&emsg);
    let mut mdat = BoxBuf::new(*b"mdat");
    mdat.bytes(&[7, 7, 7]);
    bytes.extend(mdat.finish());
    let frags = read_all(&bytes, None, 0, &Limits::default());
    assert_eq!(frags.len(), 1);
    let f = &frags[0];
    let start = (len + gap + 8) as u64;
    assert_eq!(f.mdat, Some(start..start + 3));
    assert_eq!(f.range, 0..bytes.len() as u64);
    assert_eq!(f.emsg.len(), 1);
    assert_eq!(f.emsg[0].offset, (len + free.len()) as u64);
    assert!(f.emsg[0].offset > f.moof_offset);
    assert_eq!(bytes_of(&bytes, &f.trafs[0].samples[0]), [7, 7, 7]);
    // Un `sidx` (début du fragment suivant) arrête la recherche : pas de `mdat`.
    let mut bytes = moof(1, &[(0, 0, Some(0), &[3])]);
    let mut sidx = BoxBuf::full(*b"sidx", 0, 0);
    sidx.u32(1).u32(1000).u32(0).u32(0).u16(0).u16(0);
    bytes.extend(sidx.finish());
    bytes.extend(BoxBuf::new(*b"mdat").finish());
    let frags = read_all(&bytes, None, 0, &Limits::default());
    assert_eq!(frags[0].mdat, None);
}

#[test]
fn cancel_and_sidx_read_bound() {
    let bytes = std::fs::read(corpus_file("frag_lone")).unwrap();
    let mut r = FragmentReader::new(None);
    let cancelled = AtomicBool::new(true);
    assert_eq!(
        r.next(
            &bytes,
            0,
            bytes.len() as u64,
            &Limits::default(),
            &cancelled
        ),
        Err(ma_bmff::ReadError::Cancelled)
    );
    // `sidx` au-delà de 65 535 références (impossible : compte sur 16 bits) : lu sur
    // 32 + 12 × 65 535 octets, coupe constatée.
    let mut sidx = BoxBuf::full(*b"sidx", 1, 0);
    sidx.u32(1).u32(1000).u64(0).u64(0).u16(0).u16(0xFFFF);
    sidx.zeros(12 * 65_535 + 4_000);
    let mut bytes = sidx.finish();
    bytes.extend(moof(1, &[(0, 0, None, &[1])]));
    let frags = read_all(&bytes, None, 0, &Limits::default());
    let f = &frags[0];
    assert_eq!(f.sidx[0].refs.len(), 65_535);
    let cut: Vec<_> = f
        .findings
        .iter()
        .filter(|x| x.def.id == "mp4-box-read-limit")
        .collect();
    assert_eq!(cut.len(), 1);
    assert_eq!(cut[0].offset, 0);
}

/// Revue T10 I1 : au plus `max_fragment_samples` échantillons par fragment (toutes pistes),
/// coupe en constat ; le budget du lecteur ne décompte que les échantillons gardés.
#[test]
fn fragment_sample_cap_is_a_finding() {
    let bytes = build(&fragmented(DefaultsIn::Trun));
    let (_, m) = open(&bytes);
    let limits = Limits {
        max_fragment_samples: 6,
        ..Limits::default()
    };
    let frags = read_all(&bytes, Some(&m), 0, &limits);
    // 4 + 4 échantillons par fragment, 1 dans le dernier.
    assert_eq!(frags.len(), 4);
    for f in &frags[..3] {
        let n: usize = f.trafs.iter().map(|t| t.samples.len()).sum();
        assert_eq!(n, 6, "fragment {}", f.index);
    }
    // Revue T11 : un constat par piste (la 1re coupe), pas un par fragment.
    assert!(
        frags[0]
            .findings
            .iter()
            .any(|x| x.def.id == "mp4-sample-limit" && x.severity == ma_core::Severity::Warning)
    );
    assert!(frags[1..].iter().all(|f| f.findings.is_empty()));
    assert_eq!(frags[3].trafs[0].samples.len(), 1);
}

/// Revue T11 (sécurité) : des `track_ID` forgés dans les `traf` (aucun `trex`) ne multiplient
/// pas `mp4-sample-limit` : un constat en tout pour les pistes inconnues, sans piste.
#[test]
fn forged_track_ids_give_one_sample_limit() {
    let sizes: &[u32] = &[1, 1];
    let trafs: Vec<_> = (0..50).map(|_| (0u32, 0u64, None, sizes)).collect();
    let bytes = moof(1, &trafs);
    let limits = Limits {
        max_fragment_samples: 1,
        ..Limits::default()
    };
    let frags = read_all(&bytes, None, 0, &limits);
    let cut: Vec<_> = frags
        .iter()
        .flat_map(|f| &f.findings)
        .filter(|x| x.def.id == "mp4-sample-limit")
        .collect();
    assert_eq!(cut.len(), 1, "{cut:#?}");
    assert_eq!(cut[0].track, None);
}

/// Revue T10 I2 : sans `tfdt`, le 1er `traf` d'une piste continue la fin de ses tables du `moov`
/// ([`FragmentReader::seed_dts`]).
#[test]
fn seeded_dts_continue_the_moov_tables() {
    let mut spec = fragmented(DefaultsIn::Trun);
    if let Layout::Fragmented { tfdt, .. } = &mut spec.layout {
        *tfdt = false;
    }
    let bytes = build(&spec);
    let (_, m) = open(&bytes);
    let limits = Limits::default();
    let mut r = FragmentReader::new(Some(&m));
    r.seed_dts(1, 1200, &limits);
    let f = r
        .next(
            &bytes,
            0,
            bytes.len() as u64,
            &limits,
            &AtomicBool::new(false),
        )
        .unwrap()
        .unwrap();
    let video = f.trafs.iter().find(|t| t.track_id == 1).unwrap();
    assert_eq!(video.tfdt, None);
    assert_eq!(video.samples[0].dts, 1200);
    let audio = f.trafs.iter().find(|t| t.track_id == 2).unwrap();
    assert_eq!(audio.samples[0].dts, 0);
}

/// `moof` forgé : `mfhd`, `n` boîtes `free` vides, puis un `traf` (piste 1, un échantillon de
/// 3 octets) ; si `in_traf`, les `free` sont dans le `traf`, devant son `trun`.
fn moof_with_frees(n: usize, in_traf: bool) -> Vec<u8> {
    let free = [0u8, 0, 0, 8, b'f', b'r', b'e', b'e'];
    let mut m = BoxBuf::new(*b"moof");
    let mut mfhd = BoxBuf::full(*b"mfhd", 0, 0);
    mfhd.u32(1);
    m.child(mfhd);
    if !in_traf {
        m.bytes(&free.repeat(n));
    }
    let mut traf = BoxBuf::new(*b"traf");
    let mut tfhd = BoxBuf::full(*b"tfhd", 0, 0x02_0000);
    tfhd.u32(1);
    traf.child(tfhd);
    if in_traf {
        traf.bytes(&free.repeat(n));
    }
    let mut trun = BoxBuf::full(*b"trun", 0, 0x300);
    trun.u32(1).u32(10).u32(3);
    traf.child(trun);
    m.child(traf);
    m.finish()
}

#[test]
#[covers("MP4.PARSE.03", "PERF.INDEX.02")]
fn forged_moof_children_are_bounded_and_reported() {
    let kinds = |f: &Fragment| -> Vec<String> {
        f.findings
            .iter()
            .filter(|x| x.def.id == "mp4-count-limit")
            .map(|x| format!("{:?}", x.params))
            .collect()
    };
    // 200 000 filles sous les limites par défaut : lues à la demande, le `traf` qui suit est lu.
    let bytes = moof_with_frees(200_000, false);
    let frags = read_all(&bytes, None, 0, &Limits::default());
    assert_eq!(frags.len(), 1);
    assert_eq!(frags[0].trafs.len(), 1);
    assert_eq!(frags[0].trafs[0].samples.len(), 1);
    assert!(kinds(&frags[0]).is_empty());
    // Plafond `max_boxes` atteint dans le `moof` : parcours arrêté, constat `child-boxes`.
    let limits = Limits {
        max_boxes: 1_000,
        ..Limits::default()
    };
    let frags = read_all(&bytes, None, 0, &limits);
    assert_eq!(frags.len(), 1);
    assert!(frags[0].trafs.is_empty());
    let k = kinds(&frags[0]);
    assert_eq!(k.len(), 1);
    assert!(
        k[0].contains("child-boxes") && k[0].contains("1000"),
        "{k:?}"
    );
    // Dans un `traf` : même plafond, même constat, `tfhd` gardé.
    let bytes = moof_with_frees(5_000, true);
    let frags = read_all(&bytes, None, 0, &limits);
    assert_eq!(frags[0].trafs.len(), 1);
    assert_eq!(frags[0].trafs[0].track_id, 1);
    assert!(frags[0].trafs[0].samples.is_empty());
    let k = kinds(&frags[0]);
    assert_eq!(k.len(), 1);
    assert!(k[0].contains("child-boxes"), "{k:?}");
}

/// Boîte qui déborde de la fin de lecture (segment de variante) : signalée une fois, et décodée
/// sans les octets d'après (ceux du segment suivant).
#[test]
#[covers("MP4.PARSE.01", "MP4.PARSE.03")]
fn boxes_never_read_past_the_end_of_their_segment() {
    // `moof` de deux échantillons, taille de chacun en fin de `trun` ; coupé avant la 2e.
    let whole = moof(1, &[(1, 0, None, &[10, 20])]);
    let end = whole.len() - 4;
    let bytes = [whole.clone(), moof(2, &[(1, 0, None, &[1])])].concat();
    let mut r = FragmentReader::new(None);
    let never = AtomicBool::new(false);
    let limits = Limits::default();
    let f = r
        .next(&bytes, 0, end as u64, &limits, &never)
        .unwrap()
        .unwrap();
    let sizes: Vec<u32> = f.trafs[0].samples.iter().map(|s| s.size).collect();
    assert_eq!(sizes, [10]);
    let ids: Vec<_> = f.faults.iter().map(|x| (x.def.id, x.offset)).collect();
    assert_eq!(ids, [("mp4-box-truncated", 0)]);
    assert!(f.findings.is_empty());
    // Sain : aucune faute.
    let frags = read_all(&bytes, None, 0, &limits);
    assert!(frags.iter().all(|f| f.faults.is_empty()));
}
