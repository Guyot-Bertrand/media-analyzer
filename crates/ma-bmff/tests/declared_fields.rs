//! Champs déclarés lus par `ma-bmff` pour les comparaisons de M8c : dimensions, `pasp`, `colr`,
//! `btrt` des entrées, débits de l'`esds`, drapeaux de compatibilité et de contrainte du `hvcC`,
//! boîte qui déclare les drapeaux d'un échantillon fragmenté, nœud d'un offset ; débits mesurés
//! (`ma_bmff::rates`). Fichiers construits par `ma_testkit::bmff`, corpus (`mp4_hevc`).
#![allow(clippy::cast_possible_truncation)]

use std::sync::atomic::AtomicBool;

use ma_bmff::rates::{SlidingMax, avg_bitrate};
use ma_bmff::{
    BoxTree, Btrt, CodecConfig, Colr, DeclOffsets, FlagSource, FragmentReader, Limits, Movie,
    SampleEntry, VisualInfo, parse_dovi_config, parse_movie, read_tree,
};
use ma_core::hdr::{ContentLight, DoviConfig, Mastering};
use ma_testkit::bmff::{
    BoxBuf, DefaultsIn, Layout, Mp4Spec, SampleEntrySpec, SampleSpec, TrackSpec, aac_esds,
    btrt_box, build, colr_nclx_box, find_boxes, pasp_box,
};
use ma_testkit::corpus_file;
use ma_trace::covers;

fn open(bytes: &[u8]) -> (BoxTree, Movie) {
    let limits = Limits::default();
    let cancel = AtomicBool::new(false);
    let tree = read_tree(&bytes, 0..bytes.len() as u64, &limits, &cancel).unwrap();
    let movie = parse_movie(&bytes, &tree, &limits, &cancel).unwrap();
    (tree, movie)
}

const AVCC: [u8; 7] = [1, 0x64, 0, 0x1F, 0xFF, 0xE0, 0];

fn avc(width: u16, height: u16) -> SampleEntrySpec {
    SampleEntrySpec::Avc {
        config: AVCC.to_vec(),
        width,
        height,
    }
}

/// Piste de `n` échantillons uniformes (taille `size`, durée 512), synchrones tous les `gop`.
fn track(id: u32, handler: [u8; 4], entry: SampleEntrySpec, n: usize, gop: usize) -> TrackSpec {
    TrackSpec {
        track_id: id,
        handler,
        timescale: 12_800,
        language: *b"und",
        entries: vec![entry],
        samples: (0..n)
            .map(|k| SampleSpec {
                data: vec![k as u8; 64],
                duration: 512,
                cts: 0,
                sync: k % gop == 0,
                entry: 1,
            })
            .collect(),
        edits: Vec::new(),
        length_size: 4,
    }
}

fn spec(ftyp: Ftyp, tracks: Vec<TrackSpec>) -> Mp4Spec {
    Mp4Spec {
        ftyp,
        movie_timescale: 1000,
        tracks,
        layout: Layout::MoovFirst,
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh: Vec::new(),
    }
}

type Ftyp = Option<(ma_bmff::FourCc, Vec<ma_bmff::FourCc>)>;

/// `ftyp` de marque majeure et compatible `b`.
#[allow(clippy::unnecessary_wraps)]
fn ftyp(b: ma_bmff::FourCc) -> Ftyp {
    Some((b, vec![b]))
}

fn iso() -> Ftyp {
    ftyp(*b"isom")
}

/// Entrée unique de l'unique piste d'un MP4 construit avec l'entrée `entry`.
fn video_entry(entry: SampleEntrySpec) -> (Vec<u8>, SampleEntry) {
    let bytes = build(&spec(iso(), vec![track(1, *b"vide", entry, 4, 2)]));
    let (_, movie) = open(&bytes);
    let e = movie.tracks[0].entries[0].clone();
    (bytes, e)
}

const STSD: [ma_bmff::FourCc; 6] = [*b"moov", *b"trak", *b"mdia", *b"minf", *b"stbl", *b"stsd"];

/// Offset de la 1re boîte au chemin `stsd` › `rest`.
fn in_stsd(bytes: &[u8], rest: &[ma_bmff::FourCc]) -> u64 {
    let mut path = STSD.to_vec();
    path.extend_from_slice(rest);
    find_boxes(bytes, &path)[0].0 as u64
}

/// Corps d'un `dvcC` ou `dvvC` : profil, niveau, drapeaux (RPU, EL, BL), compatibilité ; 24 octets.
fn dovi_record(profile: u16, level: u16, flags: u16, compatibility: u8) -> Vec<u8> {
    let mut v = vec![1, 0];
    v.extend((profile << 9 | level << 3 | flags).to_be_bytes());
    v.push(compatibility << 4);
    v.resize(24, 0);
    v
}

fn dovi_box(kind: ma_bmff::FourCc, body: &[u8]) -> Vec<u8> {
    let mut b = BoxBuf::new(kind);
    b.bytes(body);
    b.finish()
}

#[covers("SYN.DOVI.01")]
#[test]
fn dovi_bytes() {
    let body = dovi_record(8, 6, 0b101, 4);
    let want = DoviConfig {
        profile: 8,
        level: 6,
        rpu: true,
        el: false,
        bl: true,
        compatibility: 4,
    };
    assert_eq!(parse_dovi_config(&body), Some(want));
    assert_eq!(parse_dovi_config(&body[..3]), None);
    for kind in [*b"dvcC", *b"dvvC"] {
        let with = |body: &[u8]| {
            video_entry(SampleEntrySpec::With {
                inner: Box::new(avc(640, 360)),
                extra: vec![dovi_box(kind, body)],
            })
            .1
        };
        assert_eq!(with(&body).dovi, Some(want));
        assert_eq!(with(&body[..3]).dovi, None);
    }
    assert_eq!(video_entry(avc(640, 360)).1.dovi, None);
}

/// `mdcv` et `clli` d'une entrée visuelle ; coupées : absentes.
#[covers("SHEET.HDR.01")]
#[test]
fn hdr_boxes_read() {
    let mastering = Mastering {
        primaries: [(13_250, 34_500), (7_500, 3_000), (34_000, 16_000)],
        white: (15_635, 16_450),
        max_luminance: 10_000_000,
        min_luminance: 50,
    };
    let mut mdcv = Vec::new();
    for (x, y) in mastering.primaries.into_iter().chain([mastering.white]) {
        mdcv.extend(x.to_be_bytes());
        mdcv.extend(y.to_be_bytes());
    }
    mdcv.extend(mastering.max_luminance.to_be_bytes());
    mdcv.extend(mastering.min_luminance.to_be_bytes());
    let clli = [3, 0xE8, 1, 0x90];
    let light = ContentLight {
        max_cll: 1000,
        max_fall: 400,
    };
    let read = |mdcv: &[u8], clli: &[u8]| {
        let e = video_entry(SampleEntrySpec::With {
            inner: Box::new(avc(640, 360)),
            extra: vec![dovi_box(*b"mdcv", mdcv), dovi_box(*b"clli", clli)],
        })
        .1;
        (e.mastering, e.content_light)
    };
    assert_eq!(read(&mdcv, &clli), (Some(mastering), Some(light)));
    assert_eq!(read(&mdcv[..23], &clli[..3]), (None, None));
    let bare = video_entry(avc(640, 360)).1;
    assert_eq!((bare.mastering, bare.content_light), (None, None));
}

#[covers("SYN.DOVI.01")]
#[test]
fn dolby_vision_entries_read() {
    let mut hvcc = vec![1, 0x02];
    hvcc.extend([0x20, 0, 0, 0, 0x90, 0, 0, 0, 0, 0, 153]);
    hvcc.extend([0xF0, 0, 0xFC, 0xFD, 0xFA, 0xFA, 0, 0, 0x0F, 0]);
    for (format, conf, config, hevc) in [
        (*b"dvh1", *b"hvcC", &hvcc[..], true),
        (*b"dvhe", *b"hvcC", &hvcc, true),
        (*b"dva1", *b"avcC", &AVCC, false),
        (*b"dvav", *b"avcC", &AVCC, false),
    ] {
        // VisualSampleEntry : 78 octets, dimensions en 24.
        let mut body = vec![0u8; 78];
        body[7] = 1;
        body[24..28].copy_from_slice(&[0x0F, 0x00, 0x08, 0x70]);
        body.extend(dovi_box(conf, config));
        body.extend(dovi_box(*b"dvcC", &dovi_record(5, 6, 0b101, 0)));
        let (_, e) = video_entry(SampleEntrySpec::Raw {
            fourcc: format,
            body,
        });
        assert_eq!(e.format, format);
        match &e.config {
            CodecConfig::Hevc(c) if hevc => {
                assert_eq!((c.profile, c.level, c.length_size), (2, 153, 4));
            }
            CodecConfig::Avc(c) if !hevc => assert_eq!((c.profile, c.length_size), (100, 4)),
            c => panic!("{format:?} : {c:?}"),
        }
        assert_eq!(e.config_offset, Some(e.offset + 8 + 78));
        assert_eq!(e.visual.map(|v| (v.width, v.height)), Some((3840, 2160)));
        assert_eq!(e.dovi.map(|d| (d.profile, d.bl)), Some((5, true)));
    }
}

#[test]
fn visual_entry_dims_pasp_colr_btrt() {
    let (bytes, e) = video_entry(SampleEntrySpec::With {
        inner: Box::new(avc(640, 360)),
        extra: vec![
            pasp_box(4, 3),
            colr_nclx_box(1, 1, 1, false),
            btrt_box(0, 2_000_000, 1_000_000),
        ],
    });
    assert_eq!(
        e.visual,
        Some(VisualInfo {
            width: 640,
            height: 360,
            pasp: Some((4, 3)),
            colr: Some(Colr::Nclx {
                primaries: 1,
                transfer: 1,
                matrix: 1,
                full_range: false
            }),
        })
    );
    assert_eq!(
        e.btrt,
        Some(Btrt {
            buffer_size: 0,
            max_bitrate: 2_000_000,
            avg_bitrate: 1_000_000
        })
    );
    assert_eq!(e.esds_rates, None);
    assert_eq!(
        e.decl,
        DeclOffsets {
            pasp: Some(in_stsd(&bytes, &[*b"avc1", *b"pasp"])),
            colr: Some(in_stsd(&bytes, &[*b"avc1", *b"colr"])),
            btrt: Some(in_stsd(&bytes, &[*b"avc1", *b"btrt"])),
            esds: None,
        }
    );
    // `With` ne change pas la configuration lue.
    assert!(matches!(e.config, CodecConfig::Avc(_)));
    // Sans boîte déclarante : dimensions seules.
    let (_, e) = video_entry(avc(320, 240));
    assert_eq!(
        e.visual,
        Some(VisualInfo {
            width: 320,
            height: 240,
            pasp: None,
            colr: None
        })
    );
    assert_eq!((e.btrt, e.decl), (None, DeclOffsets::default()));
    // `colr` plein intervalle.
    let (_, e) = video_entry(SampleEntrySpec::With {
        inner: Box::new(avc(320, 240)),
        extra: vec![colr_nclx_box(9, 16, 9, true)],
    });
    assert_eq!(
        e.visual.unwrap().colr,
        Some(Colr::Nclx {
            primaries: 9,
            transfer: 16,
            matrix: 9,
            full_range: true
        })
    );
}

fn colr_of(kind: ma_bmff::FourCc, body: &[u8]) -> Option<Colr> {
    let mut b = BoxBuf::new(*b"colr");
    b.fourcc(kind).bytes(body);
    let (_, e) = video_entry(SampleEntrySpec::With {
        inner: Box::new(avc(320, 240)),
        extra: vec![b.finish()],
    });
    e.visual.unwrap().colr
}

#[test]
fn colr_nclc_and_icc() {
    assert_eq!(
        colr_of(*b"nclc", &[0, 1, 0, 1, 0, 6]),
        Some(Colr::Nclc {
            primaries: 1,
            transfer: 1,
            matrix: 6
        })
    );
    assert_eq!(colr_of(*b"prof", &[0; 32]), Some(Colr::Icc));
    assert_eq!(colr_of(*b"rICC", &[0; 32]), Some(Colr::Icc));
    // Type inconnu : rien de déclaré.
    assert_eq!(colr_of(*b"xxxx", &[0; 8]), None);
}

/// Corps d'`esds` AAC (`aac_esds`) aux débits `max` et `avg` du `DecoderConfigDescriptor`.
fn esds_with_rates(max: u32, avg: u32) -> Vec<u8> {
    let mut body = aac_esds(&[0x11, 0x90]);
    // ES_Descriptor (3, longueur, ES_ID, drapeaux) › DecoderConfigDescriptor (4, longueur, oti,
    // streamType, bufferSizeDB sur 3 octets, maxBitrate, avgBitrate).
    assert_eq!((body[0], body[5], body[7]), (3, 4, 0x40));
    body[12..16].copy_from_slice(&max.to_be_bytes());
    body[16..20].copy_from_slice(&avg.to_be_bytes());
    body
}

#[test]
fn esds_bitrates_read() {
    for qt_version in [0u8, 1] {
        let entry = SampleEntrySpec::Mp4a {
            esds: esds_with_rates(192_000, 128_000),
            rate: 48_000,
            channels: 2,
            qt_version,
        };
        let ftyp = if qt_version == 0 {
            iso()
        } else {
            ftyp(*b"qt  ")
        };
        let bytes = build(&spec(ftyp, vec![track(1, *b"soun", entry, 4, 1)]));
        let (_, movie) = open(&bytes);
        let e = &movie.tracks[0].entries[0];
        assert_eq!(e.esds_rates, Some((192_000, 128_000)), "v{qt_version}");
        assert!(matches!(e.config, CodecConfig::Aac { .. }));
        assert_eq!(e.visual, None);
        let esds = if qt_version == 0 {
            in_stsd(&bytes, &[*b"mp4a", *b"esds"])
        } else {
            in_stsd(&bytes, &[*b"mp4a", *b"wave", *b"esds"])
        };
        assert_eq!(e.decl.esds, Some(esds));
        assert_eq!(e.config_offset, Some(esds));
    }
}

#[test]
fn hvcc_compat_and_constraint() {
    let bytes = std::fs::read(corpus_file("mp4_hevc")).unwrap();
    let (_, movie) = open(&bytes);
    let v = movie.tracks.iter().find(|t| &t.handler == b"vide").unwrap();
    let CodecConfig::Hevc(h) = &v.entries[0].config else {
        panic!("{:?}", v.entries[0].config);
    };
    // Profil Main : drapeau de compatibilité 1.
    assert_eq!(h.profile, 1);
    assert_eq!((h.compat >> (31 - 1)) & 1, 1);
    assert!(h.constraint < 1 << 48);
    // Valeurs égales aux octets du `hvcC` (après l'en-tête de 8 octets : version, profil, puis
    // 4 octets de compatibilité et 6 de contrainte).
    let at = find_boxes(&bytes, &[&STSD[..], &[*b"hvc1", *b"hvcC"]].concat())[0].0 + 8;
    let compat = u32::from_be_bytes(bytes[at + 2..at + 6].try_into().unwrap());
    let mut c = [0u8; 8];
    c[2..].copy_from_slice(&bytes[at + 6..at + 12]);
    assert_eq!((h.compat, h.constraint), (compat, u64::from_be_bytes(c)));
    // Visuel : dimensions de l'entrée.
    let vis = v.entries[0].visual.unwrap();
    assert_eq!((vis.width, vis.height), (640, 360));
}

fn fragmented(defaults_in: DefaultsIn) -> Vec<u8> {
    let mut s = spec(
        ftyp(*b"iso6"),
        vec![
            track(1, *b"vide", avc(320, 240), 12, 4),
            track(
                2,
                *b"soun",
                SampleEntrySpec::Raw {
                    fourcc: *b"mp4a",
                    body: vec![0; 28],
                },
                13,
                1,
            ),
        ],
    );
    s.layout = Layout::Fragmented {
        samples_per_fragment: 4,
        sidx: false,
        styp: None,
        tfdt: true,
        one_track_per_fragment: false,
        defaults_in,
    };
    build(&s)
}

#[test]
fn flag_source_per_sample() {
    let names: Vec<&str> = [
        FlagSource::Stss,
        FlagSource::NoStss,
        FlagSource::TrunSample,
        FlagSource::TrunFirst,
        FlagSource::Tfhd,
        FlagSource::Trex,
    ]
    .iter()
    .map(|s| s.name())
    .collect();
    assert_eq!(
        names,
        ["stss", "stss-absent", "trun", "trun-first", "tfhd", "trex"]
    );
    for mode in [DefaultsIn::Trun, DefaultsIn::Tfhd, DefaultsIn::Trex] {
        let bytes = fragmented(mode);
        let (_, movie) = open(&bytes);
        let tfhd = find_boxes(&bytes, &[*b"moof", *b"traf", *b"tfhd"]);
        let trun = find_boxes(&bytes, &[*b"moof", *b"traf", *b"trun"]);
        let trex: Vec<(u32, u64)> = find_boxes(&bytes, &[*b"moov", *b"mvex", *b"trex"])
            .iter()
            .map(|&(at, _)| {
                let id = u32::from_be_bytes(bytes[at + 12..at + 16].try_into().unwrap());
                (id, at as u64)
            })
            .collect();
        let mut reader = FragmentReader::new(Some(&movie));
        let mut at = 0;
        let mut k = 0;
        let mut seen = 0;
        while let Some(f) = reader
            .next(
                &bytes,
                at,
                bytes.len() as u64,
                &Limits::default(),
                &AtomicBool::new(false),
            )
            .unwrap()
        {
            at = f.range.end;
            for t in &f.trafs {
                let (tf, tr) = (tfhd[k].0 as u64, trun[k].0 as u64);
                let tx = trex.iter().find(|x| x.0 == t.track_id).unwrap().1;
                for i in 0..t.samples.len() as u32 {
                    let video = t.track_id == 1;
                    let want = match mode {
                        DefaultsIn::Trun => (FlagSource::TrunSample, tr),
                        // `first_sample_flags` : 1er échantillon vidéo (synchrone, les
                        // suivants non).
                        DefaultsIn::Tfhd | DefaultsIn::Trex if video && i == 0 => {
                            (FlagSource::TrunFirst, tr)
                        }
                        DefaultsIn::Tfhd => (FlagSource::Tfhd, tf),
                        DefaultsIn::Trex => (FlagSource::Trex, tx),
                    };
                    assert_eq!(t.flag_source(i), want, "{mode:?} traf {k} échantillon {i}");
                    seen += 1;
                }
                k += 1;
            }
        }
        assert_eq!((k, seen), (tfhd.len(), 25), "{mode:?}");
    }
}

/// `moof` à la main : `tfhd` à drapeaux par défaut, un `trun` vide (avec `first_sample_flags`),
/// puis un `trun` de deux échantillons à `first_sample_flags`, puis un `trun` à drapeaux par
/// échantillon ; sans film.
#[test]
fn flag_source_skips_empty_trun() {
    let mut tfhd = BoxBuf::full(*b"tfhd", 0, 0x02_0000 | 0x38);
    tfhd.u32(1).u32(10).u32(4).u32(0x0101_0000);
    let mut empty = BoxBuf::full(*b"trun", 0, 0x04);
    empty.u32(0).u32(0x0200_0000);
    let mut first = BoxBuf::full(*b"trun", 0, 0x04);
    first.u32(2).u32(0x0200_0000);
    let mut each = BoxBuf::full(*b"trun", 0, 0x400);
    each.u32(1).u32(0x0200_0000);
    let mut traf = BoxBuf::new(*b"traf");
    traf.child(tfhd).child(empty).child(first).child(each);
    let mut moof = BoxBuf::new(*b"moof");
    moof.child(traf);
    let mut bytes = moof.finish();
    let mut mdat = BoxBuf::new(*b"mdat");
    mdat.zeros(12);
    bytes.extend(mdat.finish());
    let truns = find_boxes(&bytes, &[*b"moof", *b"traf", *b"trun"]);
    let tfhd = find_boxes(&bytes, &[*b"moof", *b"traf", *b"tfhd"])[0].0 as u64;
    let f = FragmentReader::new(None)
        .next(
            &bytes,
            0,
            bytes.len() as u64,
            &Limits::default(),
            &AtomicBool::new(false),
        )
        .unwrap()
        .unwrap();
    let t = &f.trafs[0];
    assert_eq!(t.samples.len(), 3);
    assert_eq!(t.flag_source(0), (FlagSource::TrunFirst, truns[1].0 as u64));
    assert_eq!(t.flag_source(1), (FlagSource::Tfhd, tfhd));
    assert_eq!(
        t.flag_source(2),
        (FlagSource::TrunSample, truns[2].0 as u64)
    );
    // Au-delà des échantillons : le défaut.
    assert_eq!(t.flag_source(3), (FlagSource::Tfhd, tfhd));
    assert_eq!((t.samples[0].sync, t.samples[1].sync), (true, false));
    // Chemin du `traf` ; rang d'un `trun` parmi ses sœurs = `chunk` − 1 (`trun` vide compté).
    assert_eq!(t.flag_decl.traf_path().to_string(), "moof/traf");
    assert_eq!(t.samples[2].chunk, 3);
}

#[test]
fn node_starting_at_finds_box() {
    let bytes = build(&spec(iso(), vec![track(1, *b"vide", avc(320, 240), 8, 4)]));
    let (tree, _) = open(&bytes);
    let stss = find_boxes(&bytes, &[&STSD[..5], &[*b"stss"]].concat())[0].0 as u64;
    let n = tree.node_starting_at(stss).unwrap();
    assert_eq!(&tree.nodes[n as usize].header.kind, b"stss");
    assert_eq!(tree.nodes[n as usize].header.offset, stss);
    // Au milieu d'une boîte, ou au-delà du fichier : aucune.
    assert_eq!(tree.node_starting_at(stss + 1), None);
    assert_eq!(tree.node_starting_at(bytes.len() as u64 + 100), None);
    // Chaque nœud se retrouve par son offset ; `node_at` est inchangé.
    for (k, node) in tree.nodes.iter().enumerate() {
        assert_eq!(tree.node_starting_at(node.header.offset), Some(k as u32));
        assert_eq!(tree.node_at(&tree.path_of(k as u32)), Some(k as u32));
    }
}

#[test]
fn truncated_declared_box_is_none() {
    let mut colr = BoxBuf::new(*b"colr");
    colr.bytes(b"nc");
    let colr = colr.finish();
    assert_eq!(colr.len(), 10);
    let mut pasp = BoxBuf::new(*b"pasp");
    pasp.u32(1);
    let mut btrt = BoxBuf::new(*b"btrt");
    btrt.u32(0).u32(1);
    let (bytes, e) = video_entry(SampleEntrySpec::With {
        inner: Box::new(avc(320, 240)),
        extra: vec![colr, pasp.finish(), btrt.finish()],
    });
    assert_eq!(
        e.visual,
        Some(VisualInfo {
            width: 320,
            height: 240,
            pasp: None,
            colr: None
        })
    );
    assert_eq!(e.btrt, None);
    // La boîte est là : son offset reste connu.
    assert_eq!(e.decl.colr, Some(in_stsd(&bytes, &[*b"avc1", *b"colr"])));
    // `colr` nclx coupé après les primaires.
    let mut colr = BoxBuf::new(*b"colr");
    colr.fourcc(*b"nclx").u16(1).u16(1);
    let (_, e) = video_entry(SampleEntrySpec::With {
        inner: Box::new(avc(320, 240)),
        extra: vec![colr.finish()],
    });
    assert_eq!(e.visual.unwrap().colr, None);
}

/// Générateur congruentiel (graine fixe).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self, below: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % below
    }
}

/// Débit max par la définition : max sur `k` de `Σ 8·taille_j`, `dts_k − T < dts_j ≤ dts_k`.
fn brute_max(samples: &[(u64, u32)], timescale: u32) -> u64 {
    let t = u64::from(timescale);
    samples
        .iter()
        .map(|&(dk, _)| {
            samples
                .iter()
                .filter(|&&(dj, _)| dj <= dk && dj + t > dk)
                .map(|&(_, s)| 8 * u64::from(s))
                .sum::<u64>()
        })
        .max()
        .unwrap_or(0)
}

#[test]
fn sliding_max_one_second_exact() {
    for (seed, timescale) in [(7u64, 90_000u32), (11, 1000), (13, 48_000)] {
        let mut rng = Lcg(seed);
        let mut samples = Vec::new();
        let (mut dts, mut bytes, mut ticks) = (0u64, 0u128, 0u128);
        let mut m = SlidingMax::new(timescale);
        for _ in 0..300 {
            let size = rng.next(200_000) as u32 + 1;
            let duration = rng.next(u64::from(timescale) / 10) + 1;
            m.push(dts, size);
            samples.push((dts, size));
            bytes += u128::from(size);
            ticks += u128::from(duration);
            dts += duration;
        }
        assert_eq!(m.max_bps(), brute_max(&samples, timescale), "graine {seed}");
        let want = (bytes * 8 * u128::from(timescale) / ticks) as u64;
        assert_eq!(avg_bitrate(bytes, ticks, timescale), want);
    }
    // Rien poussé, durée nulle, timescale nul : 0.
    assert_eq!(SlidingMax::new(1000).max_bps(), 0);
    assert_eq!(avg_bitrate(1000, 0, 1000), 0);
    let mut m = SlidingMax::new(0);
    m.push(0, 10);
    assert_eq!(m.max_bps(), 0);
    // Saturation plutôt que débordement.
    assert_eq!(avg_bitrate(u128::MAX / 2, 1, u32::MAX), u64::MAX);
}

#[test]
fn sliding_window_bounded() {
    let timescale = 1000u32;
    let mut rng = Lcg(3);
    let mut m = SlidingMax::new(timescale);
    let mut samples = Vec::new();
    let mut dts = 0u64;
    for _ in 0..5000 {
        m.push(dts, 100);
        samples.push((dts, 100));
        dts += rng.next(40) + 20;
    }
    // Échantillons au plus dans une fenêtre d'une seconde.
    let per_second = samples
        .iter()
        .map(|&(dk, _)| {
            samples
                .iter()
                .filter(|&&(dj, _)| dj <= dk && dj + u64::from(timescale) > dk)
                .count()
        })
        .max()
        .unwrap();
    assert!(per_second <= 50);
    assert!(
        m.peak_len() <= per_second + 1,
        "{} > {per_second} + 1",
        m.peak_len()
    );
    assert_eq!(m.max_bps(), brute_max(&samples, timescale));
}

/// `dts` qui recule (fMP4 hostile, `tfdt` remis à zéro) : la fenêtre repart ; le max est celui
/// de chaque suite non décroissante, et la mémoire reste bornée à une fenêtre.
#[test]
fn sliding_backward_dts_resets_window() {
    let timescale = 1000u32;
    let mut rng = Lcg(5);
    let mut m = SlidingMax::new(timescale);
    let mut runs: Vec<Vec<(u64, u32)>> = Vec::new();
    // Six suites de 2 000 échantillons, chacune repartant en arrière (dont une au même point de
    // départ qu'une autre et une juste sous le dernier `dts`).
    let starts = [10_000u64, 0, 50_000, 49_999, 0, 7];
    let mut last = 0;
    for (r, &start) in starts.iter().enumerate() {
        let mut dts = if r == 3 { last - 1 } else { start };
        let mut run = Vec::new();
        for _ in 0..2000 {
            let size = rng.next(50_000) as u32 + 1;
            m.push(dts, size);
            run.push((dts, size));
            last = dts;
            dts += rng.next(40) + 20;
        }
        runs.push(run);
    }
    let want = runs.iter().map(|r| brute_max(r, timescale)).max().unwrap();
    assert_eq!(m.max_bps(), want);
    // Au plus 50 échantillons par seconde (pas de 20 ticks au moins).
    assert!(m.peak_len() <= 51, "{}", m.peak_len());
}

/// Échantillons de même `dts` (durées nulles d'un `trun` hostile) : une seule entrée, le débit
/// les compte tous.
#[test]
fn sliding_equal_dts_merged() {
    let timescale = 1000u32;
    let mut m = SlidingMax::new(timescale);
    let mut samples = Vec::new();
    for k in 0..100_000u64 {
        // 50 000 échantillons au `dts` 0, puis des suites de 1 000 au même `dts`.
        let dts = if k < 50_000 { 0 } else { 300 * (k / 1000) };
        m.push(dts, 10);
        samples.push((dts, 10u32));
    }
    assert!(m.peak_len() <= 4, "{}", m.peak_len());
    // Force brute groupée par `dts` (la définition, sans le coût quadratique sur 100 000).
    let mut grouped: Vec<(u64, u64)> = Vec::new();
    for &(d, s) in &samples {
        match grouped.last_mut() {
            Some(g) if g.0 == d => g.1 += 8 * u64::from(s),
            _ => grouped.push((d, 8 * u64::from(s))),
        }
    }
    let want = grouped
        .iter()
        .map(|&(dk, _)| {
            grouped
                .iter()
                .filter(|&&(dj, _)| dj <= dk && dj + u64::from(timescale) > dk)
                .map(|g| g.1)
                .sum::<u64>()
        })
        .max()
        .unwrap();
    assert_eq!(m.max_bps(), want);
    assert_eq!(want, 50_000 * 80);
}
