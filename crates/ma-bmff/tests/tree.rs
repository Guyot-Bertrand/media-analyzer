//! Arbre des boîtes : positions sur le corpus, boîtes fautives construites par
//! `ma_testkit::bmff::BoxBuf`, limites, lecture paresseuse.
#![allow(clippy::cast_possible_truncation, clippy::assert_is_empty)]

use std::cell::RefCell;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use ma_bmff::{
    BoxHeader, BoxState, BoxTree, ByteSource, FourCc, Limits, MESSAGES, NO_KIND, ReadError,
    SubFamily, children, children_from, read_header, read_tree,
};
use ma_core::{Param, Severity};
use ma_testkit::bmff::{BoxBuf, find_boxes, top_level};
use ma_testkit::corpus_file;
use ma_trace::covers;

fn tree_with(bytes: &[u8], limits: &Limits) -> BoxTree {
    read_tree(
        &bytes,
        0..bytes.len() as u64,
        limits,
        &AtomicBool::new(false),
    )
    .unwrap()
}

/// Arbre sur toute la source ; chaque constat désigne un nœud, et l'arbre couvre la source sans
/// trou au premier niveau.
fn tree(bytes: &[u8]) -> BoxTree {
    let t = tree_with(bytes, &Limits::default());
    assert_findings_resolve(&t);
    let mut at = 0;
    for &r in &t.roots {
        let h = &t.nodes[r as usize].header;
        assert_eq!(h.offset, at, "trou avant {}", t.path_of(r));
        at = h.end().min(bytes.len() as u64);
    }
    assert_eq!(at, bytes.len() as u64);
    t
}

fn assert_findings_resolve(t: &BoxTree) {
    for f in &t.findings {
        if f.path.0.is_empty() {
            assert_eq!(f.def.id, "mp4-box-limit", "{f:?}");
            continue;
        }
        let n = t
            .node_at(&f.path)
            .unwrap_or_else(|| panic!("{} sans nœud", f.path));
        assert_eq!(t.path_of(n), f.path);
    }
}

fn corpus(name: &str) -> Vec<u8> {
    std::fs::read(corpus_file(name)).unwrap()
}

fn ids(t: &BoxTree) -> Vec<&'static str> {
    t.findings.iter().map(|f| f.def.id).collect()
}

fn root_kinds(t: &BoxTree) -> Vec<FourCc> {
    t.roots
        .iter()
        .map(|&r| t.nodes[r as usize].header.kind)
        .collect()
}

fn kinds_of(t: &BoxTree, node: u32) -> Vec<FourCc> {
    t.path_of(node).0.iter().map(|(k, _)| *k).collect()
}

fn leaf(kind: [u8; 4], body: usize) -> BoxBuf {
    let mut b = BoxBuf::new(kind);
    b.zeros(body);
    b
}

fn ftyp() -> Vec<u8> {
    let mut b = BoxBuf::new(*b"ftyp");
    b.fourcc(*b"isom").u32(0x200).fourcc(*b"isom");
    b.finish()
}

#[test]
#[covers("MP4.PARSE.01")]
fn corpus_mp4_boxes_with_positions() {
    let bytes = corpus("mp4_h264_aac");
    let t = tree(&bytes);
    assert!(t.findings.is_empty(), "{:?}", ids(&t));
    let top: Vec<(usize, FourCc, usize)> = t
        .roots
        .iter()
        .map(|&r| {
            let h = &t.nodes[r as usize].header;
            (h.offset as usize, h.kind, h.size as usize)
        })
        .collect();
    assert_eq!(top, top_level(&bytes));
    for k in [b"ftyp", b"moov", b"mdat"] {
        assert!(root_kinds(&t).contains(k), "{}", String::from_utf8_lossy(k));
    }
    let paths: &[&[&[u8; 4]]] = &[
        &[b"ftyp"],
        &[b"moov"],
        &[b"moov", b"mvhd"],
        &[b"moov", b"trak"],
        &[b"moov", b"trak", b"tkhd"],
        &[b"moov", b"trak", b"mdia"],
        &[b"moov", b"trak", b"mdia", b"mdhd"],
        &[b"moov", b"trak", b"mdia", b"hdlr"],
        &[b"moov", b"trak", b"mdia", b"minf"],
        &[b"moov", b"trak", b"mdia", b"minf", b"stbl"],
        &[b"moov", b"trak", b"mdia", b"minf", b"stbl", b"stsz"],
        &[b"mdat"],
    ];
    for p in paths {
        let path: Vec<FourCc> = p.iter().map(|k| **k).collect();
        let ours: Vec<(usize, usize)> = t
            .find(&path)
            .iter()
            .map(|&n| {
                let h = &t.nodes[n as usize].header;
                (h.offset as usize, h.size as usize)
            })
            .collect();
        assert!(!ours.is_empty(), "{path:?}");
        assert_eq!(ours, find_boxes(&bytes, &path), "{path:?}");
        for &n in &t.find(&path) {
            assert_eq!(t.nodes[n as usize].state, BoxState::Ok, "{path:?}");
        }
    }
    let stsz = t.find(&[*b"moov", *b"trak", *b"mdia", *b"minf", *b"stbl", *b"stsz"]);
    assert_eq!(stsz.len(), 2);
    assert_eq!(
        t.path_of(stsz[0]).to_string(),
        "moov/trak/mdia/minf/stbl/stsz"
    );
    assert_eq!(
        t.path_of(stsz[1]).to_string(),
        "moov/trak[1]/mdia/minf/stbl/stsz"
    );
    // Entrées d'échantillon descendues : `avc1` › `avcC`, `mp4a` › `esds`.
    let entries = [*b"moov", *b"trak", *b"mdia", *b"minf", *b"stbl", *b"stsd"];
    let mut avcc = entries.to_vec();
    avcc.extend([*b"avc1", *b"avcC"]);
    assert_eq!(t.find(&avcc).len(), 1);
    let mut esds = entries.to_vec();
    esds.extend([*b"mp4a", *b"esds"]);
    assert_eq!(t.find(&esds).len(), 1);
    // Parents et filles cohérents.
    for (i, n) in t.nodes.iter().enumerate() {
        for &c in &n.children {
            assert_eq!(t.nodes[c as usize].parent, Some(i as u32));
        }
    }
}

#[test]
#[covers("MP4.PARSE.01")]
fn corpus_fragmented_and_mov_read_without_findings() {
    for name in [
        "fmp4_ref",
        "mov_h264",
        "mov_noftyp",
        "frag_lone",
        "mp4_cenc",
    ] {
        let bytes = corpus(name);
        let t = tree(&bytes);
        assert!(t.findings.is_empty(), "{name} : {:?}", ids(&t));
        let top: Vec<(usize, FourCc, usize)> = t
            .roots
            .iter()
            .map(|&r| {
                let h = &t.nodes[r as usize].header;
                (h.offset as usize, h.kind, h.size as usize)
            })
            .collect();
        assert_eq!(top, top_level(&bytes), "{name}");
    }
    let t = tree(&corpus("fmp4_ref"));
    assert!(!t.find(&[*b"moof", *b"traf", *b"trun"]).is_empty());
    assert!(!t.find(&[*b"moov", *b"mvex", *b"trex"]).is_empty());
}

#[test]
#[covers("MP4.PARSE.01")]
fn unknown_box_is_opaque() {
    let mut bytes = ftyp();
    bytes.extend(leaf(*b"zzzz", 12).finish());
    let mut moov = BoxBuf::new(*b"moov");
    moov.child(leaf(*b"mvhd", 100)).child(leaf(*b"qqqq", 3));
    bytes.extend(moov.finish());
    let t = tree(&bytes);
    assert!(t.findings.is_empty(), "{:?}", ids(&t));
    assert_eq!(root_kinds(&t), vec![*b"ftyp", *b"zzzz", *b"moov"]);
    let z = &t.nodes[t.roots[1] as usize];
    assert_eq!(z.state, BoxState::Opaque);
    assert_eq!((z.header.offset, z.header.size), (20, 20));
    let q = t.find(&[*b"moov", *b"qqqq"]);
    assert_eq!(t.nodes[q[0] as usize].state, BoxState::Opaque);
    let mvhd = t.find(&[*b"moov", *b"mvhd"]);
    assert_eq!(t.nodes[mvhd[0] as usize].state, BoxState::Ok);
}

#[test]
#[covers("MP4.PARSE.01", "MP4.CHECK.02")]
fn child_overflowing_parent_reported_reading_continues() {
    let mut bytes = ftyp();
    let mut moov = BoxBuf::new(*b"moov");
    let mut trak = BoxBuf::new(*b"trak");
    trak.child(leaf(*b"tkhd", 84));
    // `trak` annonce 400 octets de plus qu'il n'en a : il déborde du `moov`.
    let real = 8 + 92;
    moov.child(leaf(*b"mvhd", 100))
        .child(trak.size_override(real + 400));
    let moov = moov.finish();
    let moov_end = (bytes.len() + moov.len()) as u64;
    bytes.extend(moov);
    bytes.extend(leaf(*b"free", 500).finish());
    bytes.extend(leaf(*b"mdat", 16).finish());
    let t = tree(&bytes);
    assert_eq!(ids(&t), vec!["mp4-box-overflow"]);
    let f = &t.findings[0];
    assert_eq!(f.severity, Severity::Error);
    assert_eq!(f.sub, SubFamily::Structure);
    assert_eq!(f.path.to_string(), "moov/trak");
    assert_eq!(f.params, vec![("parent", Param::Text("moov".into()))]);
    let trak = t.find(&[*b"moov", *b"trak"]);
    assert_eq!(f.offset, t.nodes[trak[0] as usize].header.offset);
    assert_eq!(
        t.nodes[trak[0] as usize].state,
        BoxState::Overflow {
            parent_end: moov_end
        }
    );
    // Ce qui est lisible du `trak` est lu ; les boîtes suivant le `moov` aussi.
    assert_eq!(t.find(&[*b"moov", *b"trak", *b"tkhd"]).len(), 1);
    assert_eq!(root_kinds(&t), vec![*b"ftyp", *b"moov", *b"free", *b"mdat"]);
}

#[test]
#[covers("MP4.PARSE.01", "MP4.CHECK.02")]
fn box_beyond_eof_truncated() {
    // `mdat` annoncé plus long que le fichier.
    let mut bytes = ftyp();
    bytes.extend(leaf(*b"free", 4).finish());
    let mdat_at = bytes.len() as u64;
    bytes.extend(leaf(*b"mdat", 100).size_override(10_000).finish());
    let t = tree(&bytes);
    assert_eq!(ids(&t), vec!["mp4-box-truncated"]);
    let f = &t.findings[0];
    assert_eq!((f.offset, f.path.to_string()), (mdat_at, "mdat".to_owned()));
    assert_eq!(
        f.params,
        vec![
            ("size", Param::UInt(10_000)),
            ("available", Param::UInt(108))
        ]
    );
    assert_eq!(root_kinds(&t), vec![*b"ftyp", *b"free", *b"mdat"]);
    let mdat = &t.nodes[t.roots[2] as usize];
    assert_eq!(mdat.state, BoxState::Truncated { available: 108 });

    // Fichier coupé au milieu du `moov` : un seul message (le `moov`), ses filles lisibles lues.
    let mut bytes = ftyp();
    let mut moov = BoxBuf::new(*b"moov");
    let mut trak = BoxBuf::new(*b"trak");
    trak.child(leaf(*b"tkhd", 84)).child(leaf(*b"mdia", 200));
    moov.child(leaf(*b"mvhd", 100)).child(trak);
    bytes.extend(moov.finish());
    bytes.truncate(bytes.len() - 150);
    let t = tree(&bytes);
    assert_eq!(ids(&t), vec!["mp4-box-truncated"]);
    assert_eq!(t.findings[0].path.to_string(), "moov");
    assert_eq!(t.find(&[*b"moov", *b"mvhd"]).len(), 1);
    assert_eq!(t.find(&[*b"moov", *b"trak", *b"tkhd"]).len(), 1);
    let mdia = t.find(&[*b"moov", *b"trak", *b"mdia"]);
    assert!(matches!(
        t.nodes[mdia[0] as usize].state,
        BoxState::Truncated { .. }
    ));

    // Moins de 8 octets en fin de fichier : un en-tête coupé, gardé en boîte invalide.
    let mut bytes = ftyp();
    bytes.extend([0, 0, 0]);
    let t = tree(&bytes);
    assert_eq!(ids(&t), vec!["mp4-box-header-truncated"]);
    let f = &t.findings[0];
    assert_eq!(f.offset, 20);
    assert_eq!(
        f.params,
        vec![("needed", Param::UInt(8)), ("available", Param::UInt(3))]
    );
    assert_eq!(root_kinds(&t), vec![*b"ftyp", NO_KIND]);
    let rest = &t.nodes[t.roots[1] as usize];
    assert_eq!(rest.state, BoxState::Invalid { declared: None });
    assert_eq!(
        (rest.header.offset, rest.header.size, rest.header.header_len),
        (20, 3, 0)
    );

    // `largesize` coupé : type lu, 16 octets d'en-tête attendus.
    let mut bytes = ftyp();
    bytes.extend([0, 0, 0, 1]);
    bytes.extend(*b"mdat");
    bytes.extend([0, 0]);
    let t = tree(&bytes);
    assert_eq!(ids(&t), vec!["mp4-box-header-truncated"]);
    assert_eq!(
        t.findings[0].params,
        vec![("needed", Param::UInt(16)), ("available", Param::UInt(10))]
    );
    assert_eq!(t.findings[0].path.to_string(), "mdat");
}

#[test]
#[covers("MP4.PARSE.01")]
fn largesize_and_size_zero() {
    let mut bytes = ftyp();
    bytes.extend(leaf(*b"mdat", 40).large().finish());
    bytes.extend(leaf(*b"mdat", 33).to_end().finish());
    let t = tree(&bytes);
    assert!(t.findings.is_empty(), "{:?}", ids(&t));
    let large = &t.nodes[t.roots[1] as usize].header;
    assert!(large.large && !large.to_end);
    assert_eq!((large.offset, large.header_len, large.size), (20, 16, 56));
    assert_eq!(large.payload(), 36..76);
    let zero = &t.nodes[t.roots[2] as usize].header;
    assert!(zero.to_end && !zero.large);
    assert_eq!((zero.offset, zero.header_len, zero.size), (76, 8, 41));
    assert_eq!(zero.end(), bytes.len() as u64);

    // `read_header` seul : taille 0 jusqu'à la fin demandée ; `uuid`.
    let h = read_header(&bytes.as_slice(), 76, 100).unwrap().unwrap();
    assert_eq!(h.size, 24);
    let mut u = vec![0, 0, 0, 40];
    u.extend(*b"uuid");
    u.extend(1..=16u8);
    u.extend([0; 16]);
    let h = read_header(&u.as_slice(), 0, 40).unwrap().unwrap();
    assert_eq!(h.uuid, Some(core::array::from_fn(|i| i as u8 + 1)));
    assert_eq!((h.header_len, h.payload()), (24, 24..40));
    assert_eq!(read_header(&u.as_slice(), 40, 40).unwrap(), None);
}

#[test]
#[covers("MP4.PARSE.01")]
fn size_smaller_than_header() {
    let mut bytes = ftyp();
    let mut moov = BoxBuf::new(*b"moov");
    moov.child(leaf(*b"mvhd", 100))
        .child(leaf(*b"free", 0).size_override(3))
        .child(leaf(*b"trak", 20));
    bytes.extend(moov.finish());
    bytes.extend(leaf(*b"mdat", 8).finish());
    let t = tree(&bytes);
    assert_eq!(ids(&t), vec!["mp4-box-size-invalid"]);
    let f = &t.findings[0];
    assert_eq!(f.path.to_string(), "moov/free");
    assert_eq!(f.offset, 20 + 8 + 108);
    assert_eq!(f.params, vec![("size", Param::UInt(3))]);
    // La boîte fautive couvre le reste du `moov` (le `trak` compris) ; la lecture du fichier
    // continue.
    let free = &t.nodes[t.find(&[*b"moov", *b"free"])[0] as usize];
    assert_eq!(free.state, BoxState::Invalid { declared: Some(3) });
    assert_eq!(
        (free.header.size, free.header.end()),
        (8 + 28, 20 + 8 + 108 + 8 + 28)
    );
    assert!(free.children.is_empty());
    assert_eq!(t.find(&[*b"moov", *b"mvhd"]).len(), 1);
    assert!(t.find(&[*b"moov", *b"trak"]).is_empty());
    assert_eq!(root_kinds(&t), vec![*b"ftyp", *b"moov", *b"mdat"]);

    // Moins de 8 octets en fin de `moov` : reste gardé en boîte invalide.
    let mut bytes = ftyp();
    let mut moov = BoxBuf::new(*b"moov");
    moov.child(leaf(*b"mvhd", 100)).zeros(5);
    bytes.extend(moov.finish());
    bytes.extend(leaf(*b"mdat", 8).finish());
    let t = tree(&bytes);
    assert_eq!(ids(&t), vec!["mp4-box-remnant"]);
    assert_eq!(t.findings[0].params, vec![("size", Param::UInt(5))]);
    let rest = t.node_at(&t.findings[0].path).unwrap();
    assert_eq!(t.nodes[rest as usize].header.size, 5);
    assert_eq!(root_kinds(&t), vec![*b"ftyp", *b"moov", *b"mdat"]);

    // `largesize` inférieur à son en-tête de 16 octets.
    let mut bytes = ftyp();
    bytes.extend(leaf(*b"mdat", 8).large().size_override(12).finish());
    let t = tree(&bytes);
    assert_eq!(ids(&t), vec!["mp4-box-size-invalid"]);
    assert_eq!(t.findings[0].params, vec![("size", Param::UInt(12))]);
    let mdat = &t.nodes[t.roots[1] as usize];
    assert_eq!(mdat.state, BoxState::Invalid { declared: Some(12) });
    assert_eq!(mdat.header.end(), bytes.len() as u64);
}

#[test]
#[covers("MP4.PARSE.01")]
fn depth_limit_stops_branch() {
    let bytes = corpus("mp4_h264_aac");
    let limits = Limits {
        max_depth: 2,
        ..Limits::default()
    };
    let t = tree_with(&bytes, &limits);
    let traks = t.find(&[*b"moov", *b"trak"]);
    assert_eq!(traks.len(), 2);
    // Une branche coupée par conteneur de profondeur 2 qui a des filles (`trak`, `udta`).
    let cut: Vec<u32> = (0..t.nodes.len() as u32)
        .filter(|&n| t.nodes[n as usize].state == BoxState::LimitReached)
        .collect();
    assert!(traks.iter().all(|n| cut.contains(n)));
    assert_eq!(ids(&t), vec!["mp4-box-limit"; cut.len()]);
    for (f, &n) in t.findings.iter().zip(&cut) {
        assert!(t.nodes[n as usize].children.is_empty());
        assert_eq!(f.offset, t.nodes[n as usize].header.offset);
        assert_eq!(f.path, t.path_of(n));
        assert_eq!(
            f.params,
            vec![
                ("kind", Param::Text("depth".into())),
                ("limit", Param::UInt(2))
            ]
        );
    }
    assert!((0..t.nodes.len() as u32).all(|n| t.path_of(n).0.len() <= 2));
    // Les boîtes suivantes du premier niveau restent lues.
    assert_eq!(t.find(&[*b"mdat"]).len(), 1);
}

#[test]
#[covers("MP4.PARSE.01")]
fn box_count_limit() {
    let bytes = corpus("mp4_h264_aac");
    let limits = Limits {
        max_boxes: 5,
        ..Limits::default()
    };
    let t = tree_with(&bytes, &limits);
    assert_eq!(t.nodes.len(), 5);
    assert_eq!(ids(&t), vec!["mp4-box-limit"]);
    assert_eq!(
        t.findings[0].params,
        vec![
            ("kind", Param::Text("boxes".into())),
            ("limit", Param::UInt(5))
        ]
    );
    assert!(t.nodes.iter().any(|n| n.state == BoxState::LimitReached));
}

/// Source qui note chaque lecture.
struct Counting<'a> {
    bytes: &'a [u8],
    reads: RefCell<Vec<(u64, usize)>>,
}

impl ByteSource for Counting<'_> {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<(), ReadError> {
        self.reads.borrow_mut().push((offset, buf.len()));
        self.bytes.read_at(offset, buf)
    }
}

#[test]
fn mdat_payload_never_read() {
    let bytes = corpus("mp4_h264_aac");
    let src = Counting {
        bytes: &bytes,
        reads: RefCell::new(Vec::new()),
    };
    let t = read_tree(
        &src,
        0..bytes.len() as u64,
        &Limits::default(),
        &AtomicBool::new(false),
    )
    .unwrap();
    let mdat = &t.nodes[t.find(&[*b"mdat"])[0] as usize].header;
    let payload = mdat.payload();
    assert!(payload.end - payload.start > 100_000);
    let reads = src.reads.borrow();
    assert!(!reads.is_empty());
    for &(o, n) in reads.iter() {
        let end = o + n as u64;
        assert!(
            end <= payload.start || o >= payload.end,
            "lecture {o}..{end} dans la charge du mdat {payload:?}"
        );
    }
    // Seuls les en-têtes (et quelques octets de conteneurs) sont lus.
    let total: usize = reads.iter().map(|r| r.1).sum();
    assert!(total < 8 * 1024, "{total} octets lus");
}

#[test]
fn cancel_stops_reading() {
    let bytes = corpus("mp4_h264_aac");
    let r = read_tree(
        &bytes.as_slice(),
        0..bytes.len() as u64,
        &Limits::default(),
        &AtomicBool::new(true),
    );
    assert_eq!(r.err(), Some(ReadError::Cancelled));
}

fn assert_lazy_equal(bytes: &[u8]) {
    let t = tree(bytes);
    let limits = Limits::default();
    for (i, n) in t.nodes.iter().enumerate() {
        let kinds = kinds_of(&t, i as u32);
        let lazy = children(&bytes, &n.header, &n.state, &kinds, &limits).unwrap();
        let eager: Vec<(BoxHeader, BoxState)> = n
            .children
            .iter()
            .map(|&c| {
                let c = &t.nodes[c as usize];
                (c.header.clone(), c.state.clone())
            })
            .collect();
        assert_eq!(lazy, eager, "{}", t.path_of(i as u32));
    }
}

#[test]
fn lazy_children_equal_tree() {
    let bytes = corpus("mp4_h264_aac");
    assert_lazy_equal(&bytes);
    assert_lazy_equal(&corpus("fmp4_ref"));
    let mut cut = bytes.clone();
    let moov = top_level(&bytes)
        .into_iter()
        .find(|b| b.1 == *b"moov")
        .unwrap();
    cut.truncate(moov.0 + moov.2 / 2);
    assert_lazy_equal(&cut);
    assert_lazy_equal(&nested_overflow());
    assert_lazy_equal(&overflow_beyond_eof());
    assert_lazy_equal(&quicktime_entry(1, 16, true));
    let mut invalid = ftyp();
    let mut moov = BoxBuf::new(*b"moov");
    moov.child(leaf(*b"mvhd", 100))
        .child(leaf(*b"free", 0).size_override(3))
        .child(leaf(*b"trak", 20));
    invalid.extend(moov.finish());
    assert_lazy_equal(&invalid);
}

/// `moov` › `trak` › `mdia` qui déborde du `trak` sans dépasser le fichier : ses dernières filles
/// franchissent la fin du `trak`, les octets suivants sont des sœurs du `trak`.
fn nested_overflow() -> Vec<u8> {
    let mut mdia = BoxBuf::new(*b"mdia");
    mdia.child(leaf(*b"mdhd", 24))
        .child(leaf(*b"hdlr", 40))
        .child(leaf(*b"minf", 60));
    let mdia = mdia.size_override(8 + 32 + 48 + 68);
    let mut trak = BoxBuf::new(*b"trak");
    // Le `trak` s'arrête au milieu du `minf`.
    let mut inner = mdia.finish();
    inner.truncate(8 + 32 + 48 + 20);
    trak.child(leaf(*b"tkhd", 84)).bytes(&inner);
    let mut moov = BoxBuf::new(*b"moov");
    moov.child(trak)
        .child(leaf(*b"udta", 40))
        .child(leaf(*b"free", 12));
    let mut bytes = ftyp();
    bytes.extend(moov.finish());
    bytes.extend(leaf(*b"mdat", 16).finish());
    bytes
}

/// `trak` qui déborde du `moov` et dont le `mdia` annonce une taille au-delà de la fin du
/// fichier, suivi d'un long `free` : le `mdia` déborde (de la fin lisible du `trak`, celle du
/// `moov`), il n'est pas tronqué.
fn overflow_beyond_eof() -> Vec<u8> {
    let mut mdia = BoxBuf::new(*b"mdia");
    mdia.child(leaf(*b"mdhd", 24));
    let mut trak = BoxBuf::new(*b"trak");
    trak.child(leaf(*b"tkhd", 84))
        .child(mdia.size_override(100_000));
    let mut moov = BoxBuf::new(*b"moov");
    moov.child(leaf(*b"mvhd", 100))
        .child(trak.size_override(50_000));
    let mut bytes = ftyp();
    bytes.extend(moov.finish());
    bytes.extend(leaf(*b"free", 2_000).finish());
    bytes
}

#[test]
#[covers("MP4.PARSE.01", "MP4.CHECK.02")]
fn overflow_chain_beyond_eof_stays_overflow() {
    let bytes = overflow_beyond_eof();
    let t = tree(&bytes);
    assert_eq!(ids(&t), vec!["mp4-box-overflow"]);
    let moov = &t.nodes[t.find(&[*b"moov"])[0] as usize];
    let mdia = &t.nodes[t.find(&[*b"moov", *b"trak", *b"mdia"])[0] as usize];
    assert_eq!(
        mdia.state,
        BoxState::Overflow {
            parent_end: moov.header.end()
        }
    );
    assert_eq!(root_kinds(&t), vec![*b"ftyp", *b"moov", *b"free"]);
}

#[test]
#[covers("MP4.PARSE.01", "MP4.CHECK.02")]
fn nested_overflow_one_message() {
    let bytes = nested_overflow();
    let t = tree(&bytes);
    assert_eq!(ids(&t), vec!["mp4-box-overflow"]);
    assert_eq!(t.findings[0].path.to_string(), "moov/trak/mdia");
    let trak = &t.nodes[t.find(&[*b"moov", *b"trak"])[0] as usize];
    let minf = &t.nodes[t.find(&[*b"moov", *b"trak", *b"mdia", *b"minf"])[0] as usize];
    assert_eq!(
        minf.state,
        BoxState::Overflow {
            parent_end: trak.header.end()
        }
    );
    // Lecture paresseuse : la fin lisible du `mdia` est celle du `trak`.
    let mdia = t.find(&[*b"moov", *b"trak", *b"mdia"])[0];
    let n = &t.nodes[mdia as usize];
    let lazy = children(
        &bytes.as_slice(),
        &n.header,
        &n.state,
        &kinds_of(&t, mdia),
        &Limits::default(),
    )
    .unwrap();
    assert_eq!(lazy.len(), 3);
    assert_eq!(lazy[2].1, minf.state);
}

/// `stsd` › une entrée `mp4a` de version `version` suivie de `extra` octets de champs, puis (si
/// `with_wave`) `wave` › `frma`, `mp4a`, `esds`, terminateur ; sinon `esds` directement.
fn quicktime_entry(version: u16, extra: usize, with_wave: bool) -> Vec<u8> {
    let mut entry = BoxBuf::new(*b"mp4a");
    entry.zeros(6).u16(1); // réservé, data_reference_index
    entry.u16(version).u16(0).u32(0); // version, révision, vendeur
    entry.u16(2).u16(16).u16(0xfffe).u16(0).u32(48_000 << 16);
    // Champs QuickTime v1 (16 octets) ou v2 (36) : valeurs non nulles, jamais un en-tête plausible.
    for i in 0..extra / 4 {
        entry.u32(0x0000_0400 + i as u32);
    }
    if with_wave {
        let mut wave = BoxBuf::new(*b"wave");
        let mut frma = BoxBuf::new(*b"frma");
        frma.fourcc(*b"mp4a");
        wave.child(frma)
            .child(leaf(*b"mp4a", 4))
            .child(leaf(*b"esds", 20))
            .child(BoxBuf::new([0; 4]));
        entry.child(wave);
    } else {
        entry.child(leaf(*b"esds", 20));
    }
    let mut stsd = BoxBuf::full(*b"stsd", 0, 0);
    stsd.u32(1).child(entry);
    stsd.finish()
}

#[test]
#[covers("MP4.PARSE.01")]
fn quicktime_sound_description_v1_children() {
    let t = tree(&quicktime_entry(1, 16, true));
    assert!(t.findings.is_empty(), "{:?}", ids(&t));
    assert_eq!(t.find(&[*b"stsd", *b"mp4a", *b"wave", *b"esds"]).len(), 1);
    let inner = t.find(&[*b"stsd", *b"mp4a", *b"wave", *b"mp4a"]);
    assert!(t.nodes[inner[0] as usize].children.is_empty());
}

#[test]
#[covers("MP4.PARSE.01")]
fn quicktime_sound_description_v2_children() {
    let t = tree(&quicktime_entry(2, 36, true));
    assert!(t.findings.is_empty(), "{:?}", ids(&t));
    assert_eq!(t.find(&[*b"stsd", *b"mp4a", *b"wave", *b"esds"]).len(), 1);
    let mp4a = &t.nodes[t.find(&[*b"stsd", *b"mp4a"])[0] as usize];
    assert_eq!(mp4a.children.len(), 1);
}

#[test]
#[covers("MP4.PARSE.01")]
fn iso_audio_sample_entry_v1_and_fallback() {
    // ISO `AudioSampleEntryV1` : version 1 sans champs QuickTime, filles dès 28 octets.
    let t = tree(&quicktime_entry(1, 0, false));
    assert!(t.findings.is_empty(), "{:?}", ids(&t));
    assert_eq!(t.find(&[*b"stsd", *b"mp4a", *b"esds"]).len(), 1);
    // Version 2 annoncée, rien de plausible à +64 : repli sur 28, `esds` lu.
    let t = tree(&quicktime_entry(2, 0, false));
    assert!(t.findings.is_empty(), "{:?}", ids(&t));
    assert_eq!(t.find(&[*b"stsd", *b"mp4a", *b"esds"]).len(), 1);
}

#[test]
#[covers("MP4.PARSE.01")]
fn meta_full_box_or_quicktime_plain() {
    // ISO : `meta` est une boîte complète (version et drapeaux avant ses filles).
    let mut iso = BoxBuf::full(*b"meta", 0, 0);
    iso.child(leaf(*b"hdlr", 25)).child(leaf(*b"ilst", 0));
    // QuickTime : boîte simple.
    let mut qt = BoxBuf::new(*b"meta");
    qt.child(leaf(*b"hdlr", 25)).child(leaf(*b"keys", 8));
    let mut udta = BoxBuf::new(*b"udta");
    udta.child(iso);
    let mut bytes = udta.finish();
    bytes.extend(qt.finish());
    let t = tree(&bytes);
    assert!(t.findings.is_empty(), "{:?}", ids(&t));
    assert_eq!(t.find(&[*b"udta", *b"meta", *b"hdlr"]).len(), 1);
    assert_eq!(t.find(&[*b"udta", *b"meta", *b"ilst"]).len(), 1);
    assert_eq!(t.find(&[*b"meta", *b"keys"]).len(), 1);
}

#[test]
fn hostile_sizes_never_panic() {
    let cases: Vec<Vec<u8>> = vec![
        vec![],
        vec![0; 7],
        vec![0, 0, 0, 1, b'm', b'o', b'o', b'v'],
        [0, 0, 0, 1, b'm', b'o', b'o', b'v']
            .into_iter()
            .chain(u64::MAX.to_be_bytes())
            .collect(),
        [0xff, 0xff, 0xff, 0xff, b'm', b'o', b'o', b'v'].to_vec(),
        [0, 0, 0, 8, b'u', b'u', b'i', b'd'].to_vec(),
    ];
    for c in cases {
        let t = tree(&c);
        assert!(t.findings.len() <= 2, "{c:?} : {:?}", ids(&t));
    }
    // Plage au-delà de la source : bornée par la source.
    let b = ftyp();
    let t = read_tree(
        &b.as_slice(),
        0..1_000,
        &Limits::default(),
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(root_kinds(&t), vec![*b"ftyp"]);
}

#[test]
fn catalog_complete() {
    let locales = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
    let issues = ma_testkit::check_catalog(MESSAGES, &locales);
    assert!(issues.is_empty(), "{issues:?}");
}

/// Filles à partir d'un rang : les `skip` premières sautées sans être gardées (au plus `max`
/// en-têtes rendus), `skip + max` plafonné à `max_boxes`, annulable.
#[test]
fn children_from_skips_without_keeping() {
    let mut moov = Vec::new();
    for _ in 0..5_000 {
        moov.extend([0, 0, 0, 8, b'f', b'r', b'e', b'e']);
    }
    let mut bytes = Vec::new();
    bytes.extend(u32::try_from(moov.len() + 8).unwrap().to_be_bytes());
    bytes.extend(b"moov");
    bytes.extend(&moov);
    let limits = Limits::default();
    let cancel = AtomicBool::new(false);
    let t = tree(&bytes);
    let n = &t.nodes[t.find(&[*b"moov"])[0] as usize];
    let kinds = [*b"moov"];
    let page = children_from(
        &bytes,
        &n.header,
        &n.state,
        &kinds,
        (4_000, 10),
        &limits,
        &cancel,
    )
    .unwrap();
    assert_eq!(page.len(), 10);
    assert_eq!(page[0].0.offset, 8 + 4_000 * 8);
    // Au-delà de la dernière, ou d'un rang énorme : rien de gardé.
    let tail = children_from(
        &bytes,
        &n.header,
        &n.state,
        &kinds,
        (4_995, 10),
        &limits,
        &cancel,
    )
    .unwrap();
    assert_eq!(tail.len(), 5);
    let none = children_from(
        &bytes,
        &n.header,
        &n.state,
        &kinds,
        (u32::MAX, 10),
        &limits,
        &cancel,
    )
    .unwrap();
    assert!(none.is_empty(), "{none:?}");
    // `skip + max` plafonné à `max_boxes`.
    let small = Limits {
        max_boxes: 4_005,
        ..Limits::default()
    };
    let capped = children_from(
        &bytes,
        &n.header,
        &n.state,
        &kinds,
        (4_000, 10),
        &small,
        &cancel,
    )
    .unwrap();
    assert_eq!(capped.len(), 5);
    // Annulable.
    let stop = AtomicBool::new(true);
    assert!(matches!(
        children_from(
            &bytes,
            &n.header,
            &n.state,
            &kinds,
            (4_000, 10),
            &limits,
            &stop
        ),
        Err(ReadError::Cancelled)
    ));
}
