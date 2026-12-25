//! Index des Representations `SegmentBase` par leur `sidx` (`ma_open::ott::read_sidx_index`) :
//! un seul fichier découpé en segments par les références de son `sidx`, sur l'entrée
//! `dash_single_file` du corpus et sur des fichiers construits (`ma_testkit::bmff::sidx_tree`),
//! servis par le serveur de test (`ma_testkit::http`). Aucune requête ne sort de la machine.

#![allow(clippy::cast_possible_truncation, clippy::needless_pass_by_value)]

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ma_core::Severity;
use ma_io::NetErrorKind;
use ma_net::{HttpClient, HttpConfig, MAX_UNRANGED_BYTES};
use ma_open::ott::{
    DashIndexes, DashModel, NetResolver, SidxError, SidxIndex, WholeFiles, open_dash_manifest,
    read_sidx_index,
};
use ma_open::{FsResolver, Location, Resolver};
use ma_store::Workspace;
use ma_testkit::bmff::{BoxBuf, SidxLeaf, sidx_tree, top_level};
use ma_testkit::dash::{DashFixture, DashSpec, MpdEdit};
use ma_testkit::http::{Fault, TestServer};
use ma_trace::covers;
use url::Url;

fn resolver(cancel: Arc<AtomicBool>) -> Arc<dyn Resolver> {
    Arc::new(NetResolver::remote(
        Arc::new(HttpClient::new(HttpConfig::default()).unwrap()),
        cancel,
        Arc::new(FsResolver),
    ))
}

fn model(url: Url, resolver: &Arc<dyn Resolver>) -> Arc<DashModel> {
    let m = open_dash_manifest(&Location::Url(url), resolver, &AtomicBool::new(false)).unwrap();
    Arc::clone(m.dash().unwrap())
}

/// Index de la Representation `rep` (rang dans l'ordre du document, toutes confondues), lu par
/// les URL du modèle ; avec la déclaration lue.
fn index_of(
    d: &DashModel,
    rep: usize,
    resolver: &Arc<dyn Resolver>,
    cancel: &AtomicBool,
) -> (Result<SidxIndex, SidxError>, ma_dash::SegmentBaseDecl) {
    let r = d
        .variant_reps
        .iter()
        .chain(&d.rendition_reps)
        .chain(&d.other_reps)
        .copied()
        .find(|r| d.rep(*r).id.as_deref() == Some(&rep.to_string()))
        .unwrap();
    let segs = d.segments(r).unwrap();
    let decl = segs.base().unwrap().clone();
    let url = segs.file().unwrap();
    (read_sidx_index(&url, &decl, resolver, None, cancel), decl)
}

fn spec(edits: &[(&str, &str)]) -> DashSpec {
    let mut s = DashSpec::new("dash_single_file");
    s.edits = edits
        .iter()
        .map(|(from, to)| MpdEdit::Replace {
            from: (*from).to_owned(),
            to: (*to).to_owned(),
        })
        .collect();
    s
}

fn get_count(server: &TestServer, path: &str) -> usize {
    server
        .requests()
        .iter()
        .filter(|(m, p, _)| m == "GET" && p == path)
        .count()
}

/// Les segments du `sidx` d'un fichier du corpus : autant que de références, plages contiguës
/// du 1er octet après le `sidx` à la fin du fichier, chacune commençant par un `moof` et
/// couvrant ce fragment entier (MP4.CHECK.05 : le `sidx` concorde avec les fragments).
#[covers("DASH.SEG.04")]
#[covers("MP4.CHECK.05")]
#[test]
fn single_file_matches_sidx() {
    let fx = DashFixture::build(&DashSpec::new("dash_single_file"));
    let server = TestServer::start(fx.dir.path().to_path_buf());
    let res = resolver(Arc::new(AtomicBool::new(false)));
    let d = model(fx.url(&server), &res);
    for rep in 0..3 {
        let (idx, decl) = index_of(&d, rep, &res, &AtomicBool::new(false));
        let idx = idx.unwrap();
        let bytes = std::fs::read(fx.dir.path().join(format!("manifest-stream{rep}.mp4"))).unwrap();
        let ir = decl.index_range.unwrap();
        let at = ir.start as usize;
        let sidx = ma_bmff::read_sidx(&bytes[at..=ir.end_incl as usize], ir.start).unwrap();
        assert_eq!(idx.segments.len(), sidx.refs.len(), "rep {rep}");
        assert_eq!(idx.timescale, sidx.timescale);
        assert_eq!(idx.earliest_pt, sidx.earliest_pt);
        assert_eq!(idx.init, decl.initialization.and_then(|i| i.range));
        let mut next = sidx.end + sidx.first_offset;
        let mut start = sidx.earliest_pt;
        let moofs: Vec<u64> = top_level(&bytes)
            .iter()
            .filter(|t| t.1 == *b"moof")
            .map(|t| t.0 as u64)
            .collect();
        assert_eq!(moofs.len(), idx.segments.len());
        for ((s, r), moof) in idx.segments.iter().zip(&sidx.refs).zip(&moofs) {
            assert_eq!(s.range.start, next);
            assert_eq!(s.range.start, *moof);
            assert_eq!(s.range.end_incl + 1 - s.range.start, u64::from(r.size));
            assert_eq!((s.start, s.duration), (start, r.duration));
            assert_eq!(
                (s.starts_with_sap, s.sap_type),
                (r.starts_with_sap, r.sap_type)
            );
            next = s.range.end_incl + 1;
            start += u64::from(r.duration);
        }
        assert_eq!(next, bytes.len() as u64, "rep {rep} : fichier couvert");
    }
}

/// Fichier `SegmentBase` construit : init (`ftyp`), puis l'index et ses données ; MPD qui le
/// désigne (avec ou sans `indexRange`). Rend le dossier, la longueur de l'init et celle du
/// `sidx` de tête.
fn single_file(dir: &Path, index: &[u8], with_range: bool) -> (u64, u64) {
    let mut ftyp = BoxBuf::new(*b"ftyp");
    ftyp.bytes(b"iso6").u32(0).bytes(b"iso6dash");
    let mut file = ftyp.finish();
    let init = file.len() as u64;
    file.extend_from_slice(index);
    std::fs::write(dir.join("media.mp4"), &file).unwrap();
    let top = top_level(index)[0].2 as u64;
    let range = if with_range {
        format!(r#" indexRange="{init}-{}""#, init + top - 1)
    } else {
        String::new()
    };
    let mpd = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" profiles="urn:mpeg:dash:profile:isoff-on-demand:2011" mediaPresentationDuration="PT10S" minBufferTime="PT2S">
  <Period id="0" start="PT0S">
    <AdaptationSet contentType="video" mimeType="video/mp4">
      <Representation id="0" codecs="avc1.64001e" bandwidth="1000000" width="64" height="64">
        <BaseURL>media.mp4</BaseURL>
        <SegmentBase{range}>
          <Initialization range="0-{}" />
        </SegmentBase>
      </Representation>
    </AdaptationSet>
  </Period>
</MPD>
"#,
        init - 1
    );
    std::fs::write(dir.join("m.mpd"), mpd).unwrap();
    (init, top)
}

/// `sidx` à deux niveaux (tête vers deux `sidx` fils placés chacun avant ses données) : les
/// segments sont les feuilles, dans l'ordre, et les `sidx` fils sont lus hors de `indexRange`.
#[covers("DASH.SEG.04")]
#[test]
fn hierarchical_sidx() {
    let leaf = |size, duration, sap_type| SidxLeaf {
        size,
        duration,
        sap_type,
    };
    let groups = vec![
        vec![leaf(1000, 90_000, 1), leaf(800, 90_000, 0)],
        vec![
            leaf(600, 45_000, 2),
            leaf(400, 45_000, 1),
            leaf(200, 30_000, 1),
        ],
    ];
    let index = sidx_tree(1, 90_000, 3_000, &groups);
    let dir = tempfile::tempdir().unwrap();
    let (init, top) = single_file(dir.path(), &index, true);
    let server = TestServer::start(dir.path().to_path_buf());
    let res = resolver(Arc::new(AtomicBool::new(false)));
    let d = model(server.url("/m.mpd"), &res);
    let idx = index_of(&d, 0, &res, &AtomicBool::new(false)).0.unwrap();
    assert_eq!((idx.timescale, idx.earliest_pt), (90_000, 3_000));
    let boxes = top_level(&index);
    // Feuilles : les `mdat` du fichier, dans l'ordre.
    let mdats: Vec<_> = boxes.iter().filter(|b| b.1 == *b"mdat").collect();
    let leaves: Vec<_> = groups.iter().flatten().collect();
    assert_eq!(idx.segments.len(), leaves.len());
    let mut start = 3_000;
    for ((s, l), m) in idx.segments.iter().zip(&leaves).zip(&mdats) {
        assert_eq!(s.range.start, init + m.0 as u64);
        assert_eq!(s.range.end_incl - s.range.start + 1, u64::from(l.size));
        assert_eq!((s.start, s.duration), (start, l.duration));
        assert_eq!(
            (s.starts_with_sap, s.sap_type),
            (l.sap_type != 0, l.sap_type)
        );
        start += u64::from(l.duration);
    }
    assert!(top < index.len() as u64);
}

/// `indexRange` qui désigne le `moov` : `IndexRangeInvalid`, constat `dash-index-range-invalid`
/// (Erreur, Adressage) qui cite la plage.
#[covers("DASH.SEG.04")]
#[test]
fn index_range_invalid() {
    let original = DashFixture::build(&DashSpec::new("dash_single_file"));
    let bytes = std::fs::read(original.dir.path().join("manifest-stream0.mp4")).unwrap();
    let moov = top_level(&bytes)
        .into_iter()
        .find(|t| t.1 == *b"moov")
        .unwrap();
    let range = format!("{}-{}", moov.0, moov.0 + moov.2 - 1);
    let fx = DashFixture::build(&spec(&[(
        r#"indexRange="801-912""#,
        &format!(r#"indexRange="{range}""#),
    )]));
    let server = TestServer::start(fx.dir.path().to_path_buf());
    let res = resolver(Arc::new(AtomicBool::new(false)));
    let d = model(fx.url(&server), &res);
    let (idx, decl) = index_of(&d, 0, &res, &AtomicBool::new(false));
    let e = idx.unwrap_err();
    assert_eq!(e, SidxError::IndexRangeInvalid);
    let f = e.finding(&decl).unwrap();
    assert_eq!(f.def.id, "dash-index-range-invalid");
    assert_eq!(f.severity, Severity::Error);
    assert_eq!(f.sub_family, ma_dash::sub::ADDRESSING);
    let msg = f.to_message();
    let text = |n: &str| {
        msg.params
            .iter()
            .find(|(k, _)| *k == n)
            .map(|(_, v)| match v {
                ma_core::Param::Text(t) => t.clone(),
                other => panic!("{other:?}"),
            })
    };
    assert_eq!(text("range").as_deref(), Some(range.as_str()));
    assert_eq!(text("reason").as_deref(), Some("not_sidx"));
    // Les autres Representations restent lisibles.
    assert!(index_of(&d, 1, &res, &AtomicBool::new(false)).0.is_ok());
}

/// Sans `indexRange`, le `sidx` est cherché juste après l'init (`Initialization@range`), puis,
/// sans plage d'init, depuis le début du fichier : même index que par `indexRange`.
#[covers("DASH.SEG.04")]
#[test]
fn no_index_range_found_after_init() {
    let res = resolver(Arc::new(AtomicBool::new(false)));
    let reference = {
        let fx = DashFixture::build(&DashSpec::new("dash_single_file"));
        let server = TestServer::start(fx.dir.path().to_path_buf());
        let d = model(fx.url(&server), &res);
        index_of(&d, 0, &res, &AtomicBool::new(false)).0.unwrap()
    };
    let after_init = DashFixture::build(&spec(&[(r#" indexRange="801-912""#, "")]));
    let from_start = DashFixture::build(&spec(&[
        (r#" indexRange="801-912""#, ""),
        (r#"<Initialization range="0-800" />"#, ""),
    ]));
    for (fx, init) in [(after_init, reference.init), (from_start, None)] {
        let server = TestServer::start(fx.dir.path().to_path_buf());
        let d = model(fx.url(&server), &res);
        let (idx, decl) = index_of(&d, 0, &res, &AtomicBool::new(false));
        assert!(decl.index_range.is_none());
        let idx = idx.unwrap();
        assert_eq!(idx.init, init);
        assert_eq!(idx.segments, reference.segments);
        assert_eq!(
            (idx.timescale, idx.earliest_pt),
            (reference.timescale, reference.earliest_pt)
        );
        assert_eq!(get_count(&server, "/manifest-stream0.mp4"), 1);
    }
    // Aucun `sidx` dans la fenêtre lue : `NotFound`, constat `not_found`.
    let dir = tempfile::tempdir().unwrap();
    let mut free = BoxBuf::new(*b"free");
    free.zeros(100);
    single_file(dir.path(), &free.finish(), false);
    let server = TestServer::start(dir.path().to_path_buf());
    let d = model(server.url("/m.mpd"), &res);
    let (idx, decl) = index_of(&d, 0, &res, &AtomicBool::new(false));
    let e = idx.unwrap_err();
    assert_eq!(e, SidxError::NotFound);
    assert_eq!(e.finding(&decl).unwrap().def.id, "dash-index-range-invalid");
}

/// Fichier figé : l'annulation rend la main en moins de 500 ms (`Net(Cancelled)`).
#[covers("DASH.SEG.04")]
#[test]
fn cancel_under_500ms() {
    let fx = DashFixture::build(&DashSpec::new("dash_single_file"));
    let server = TestServer::start(fx.dir.path().to_path_buf());
    let cancel = Arc::new(AtomicBool::new(false));
    let res = resolver(Arc::clone(&cancel));
    let d = model(fx.url(&server), &res);
    server.fault("/manifest-stream0.mp4", Fault::Stall);
    let worker = {
        let (d, res, cancel) = (Arc::clone(&d), Arc::clone(&res), Arc::clone(&cancel));
        std::thread::spawn(move || index_of(&d, 0, &res, &cancel).0)
    };
    std::thread::sleep(Duration::from_millis(200));
    let t = Instant::now();
    cancel.store(true, Ordering::SeqCst);
    let r = worker.join().unwrap();
    assert!(
        t.elapsed() < Duration::from_millis(500),
        "{:?}",
        t.elapsed()
    );
    assert_eq!(r.unwrap_err(), SidxError::Net(NetErrorKind::Cancelled));
}

/// Serveur sans lecture partielle (point d'attention 5) : index juste en une seule requête du
/// fichier ; fichier au-delà de `MAX_UNRANGED_BYTES` : `TooLarge`, constat `too_large`.
#[covers("DASH.SEG.04")]
#[test]
fn segment_base_without_range() {
    let res = resolver(Arc::new(AtomicBool::new(false)));
    let reference = {
        let fx = DashFixture::build(&DashSpec::new("dash_single_file"));
        let server = TestServer::start(fx.dir.path().to_path_buf());
        let d = model(fx.url(&server), &res);
        index_of(&d, 0, &res, &AtomicBool::new(false)).0.unwrap()
    };
    let fx = DashFixture::build(&DashSpec::new("dash_single_file"));
    let server = TestServer::start(fx.dir.path().to_path_buf());
    server.fault("/manifest-stream0.mp4", Fault::NoRange);
    let d = model(fx.url(&server), &res);
    let idx = index_of(&d, 0, &res, &AtomicBool::new(false)).0.unwrap();
    assert_eq!(idx, reference);
    assert_eq!(get_count(&server, "/manifest-stream0.mp4"), 1);

    let dir = tempfile::tempdir().unwrap();
    single_file(
        dir.path(),
        &sidx_tree(
            1,
            90_000,
            0,
            &[vec![SidxLeaf {
                size: 100,
                duration: 1,
                sap_type: 1,
            }]],
        ),
        true,
    );
    let f = std::fs::OpenOptions::new()
        .write(true)
        .open(dir.path().join("media.mp4"))
        .unwrap();
    f.set_len(MAX_UNRANGED_BYTES + 1).unwrap();
    drop(f);
    let server = TestServer::start(dir.path().to_path_buf());
    server.fault("/media.mp4", Fault::NoRange);
    let d = model(server.url("/m.mpd"), &res);
    let (idx, decl) = index_of(&d, 0, &res, &AtomicBool::new(false));
    let e = idx.unwrap_err();
    assert!(matches!(e, SidxError::TooLarge { .. }), "{e:?}");
    assert_eq!(e.net_kind(), NetErrorKind::TooLarge);
    assert_eq!(e.finding(&decl).unwrap().def.id, "dash-index-range-invalid");
}

/// Index gardés par Representation.
#[test]
fn indexes_by_representation() {
    let idx = Arc::new(SidxIndex {
        init: None,
        timescale: 1,
        earliest_pt: 0,
        segments: Vec::new(),
        empty_children: 0,
    });
    let r = ma_dash::RepRef {
        period: 0,
        set: 1,
        rep: 2,
    };
    let all = DashIndexes::default();
    assert!(all.get(r).is_none());
    all.insert(r, Arc::clone(&idx));
    assert!(Arc::ptr_eq(&all.get(r).unwrap(), &idx));
}

/// Raison d'un constat `dash-index-range-invalid`.
fn reason(e: &SidxError, decl: &ma_dash::SegmentBaseDecl) -> String {
    let f = e.finding(decl).expect("constat");
    assert_eq!(f.def.id, "dash-index-range-invalid");
    match f.params.iter().find(|(k, _)| *k == "reason") {
        Some((_, ma_core::Param::Text(t))) => t.clone(),
        other => panic!("{other:?}"),
    }
}

/// `n` groupes d'une feuille de `size` octets : `n` `sidx` fils mêlés à leurs données.
fn groups(n: usize, size: u32) -> Vec<Vec<SidxLeaf>> {
    vec![
        vec![SidxLeaf {
            size,
            duration: 90_000,
            sap_type: 1,
        }];
        n
    ]
}

/// Plage qui commence après la fin du fichier : le serveur répond `416`, jamais un échec réseau
/// sans constat (`indexRange`, recherche après l'init, `sidx` fils).
#[covers("DASH.SEG.04")]
#[test]
fn range_past_end_has_finding() {
    let res = resolver(Arc::new(AtomicBool::new(false)));
    let no = AtomicBool::new(false);
    let read = |edits: &[(&str, &str)]| {
        let fx = DashFixture::build(&spec(edits));
        let server = TestServer::start(fx.dir.path().to_path_buf());
        let d = model(fx.url(&server), &res);
        let (idx, decl) = index_of(&d, 0, &res, &no);
        (idx.unwrap_err(), decl)
    };
    let (e, decl) = read(&[("801-912", "900000000-900000111")]);
    assert_eq!(e, SidxError::IndexRangeInvalid);
    assert_eq!(reason(&e, &decl), "not_sidx");
    let (e, decl) = read(&[
        (r#" indexRange="801-912""#, ""),
        (r#"range="0-800""#, r#"range="0-900000000""#),
    ]);
    assert_eq!(e, SidxError::NotFound);
    assert_eq!(reason(&e, &decl), "not_found");
    // Fichier coupé juste avant le 2e `sidx` fils.
    let dir = tempfile::tempdir().unwrap();
    let index = sidx_tree(1, 90_000, 0, &groups(2, 100_000));
    let (init, _) = single_file(dir.path(), &index, true);
    let cut = init + top_level(&index)[3].0 as u64;
    std::fs::OpenOptions::new()
        .write(true)
        .open(dir.path().join("media.mp4"))
        .unwrap()
        .set_len(cut)
        .unwrap();
    let server = TestServer::start(dir.path().to_path_buf());
    let d = model(server.url("/m.mpd"), &res);
    let (idx, decl) = index_of(&d, 0, &res, &no);
    let e = idx.unwrap_err();
    assert_eq!(e, SidxError::Malformed);
    assert_eq!(reason(&e, &decl), "malformed");
}

/// Serveur qui ignore `Range`, `sidx` fils éloignés : le fichier est lu une seule fois, avec ou
/// sans `indexRange` ; gardé en cache, il ne l'est plus du tout à la lecture suivante.
#[covers("DASH.SEG.04")]
#[test]
fn hierarchical_without_range_reads_file_once() {
    let res = resolver(Arc::new(AtomicBool::new(false)));
    let no = AtomicBool::new(false);
    let index = sidx_tree(1, 90_000, 0, &groups(10, 100_000));
    for with_range in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        single_file(dir.path(), &index, with_range);
        let server = TestServer::start(dir.path().to_path_buf());
        server.fault("/media.mp4", Fault::NoRange);
        let d = model(server.url("/m.mpd"), &res);
        let idx = index_of(&d, 0, &res, &no).0.unwrap();
        assert_eq!(idx.segments.len(), 10);
        assert_eq!(get_count(&server, "/media.mp4"), 1);

        let ws = Arc::new(Workspace::temporary().unwrap());
        let files = WholeFiles::new(ws.create_seg_cache().unwrap());
        let segs = d.segments(d.variant_reps[0]).unwrap();
        let (url, decl) = (segs.file().unwrap(), segs.base().unwrap());
        for _ in 0..2 {
            let again = read_sidx_index(&url, decl, &res, Some(&files), &no).unwrap();
            assert_eq!(again, idx);
        }
        assert_eq!(get_count(&server, "/media.mp4"), 2);
        // Mêmes octets, par plage, pour la lecture des segments.
        let bytes = std::fs::read(dir.path().join("media.mp4")).unwrap();
        assert_eq!(files.size(&url), Some(bytes.len() as u64));
        let r = idx.segments[3].range;
        assert_eq!(
            files.read(&url, r.start..r.end_incl + 1, &no).unwrap(),
            bytes[r.start as usize..=r.end_incl as usize]
        );
    }
}

/// Fichier valide de 300 `sidx` fils mêlés à leurs données : tous lus.
#[covers("DASH.SEG.04")]
#[test]
fn hierarchical_with_many_children() {
    let res = resolver(Arc::new(AtomicBool::new(false)));
    let dir = tempfile::tempdir().unwrap();
    single_file(
        dir.path(),
        &sidx_tree(1, 90_000, 0, &groups(300, 20_000)),
        true,
    );
    let server = TestServer::start(dir.path().to_path_buf());
    let d = model(server.url("/m.mpd"), &res);
    let idx = index_of(&d, 0, &res, &AtomicBool::new(false)).0.unwrap();
    assert_eq!(idx.segments.len(), 300);
    assert_eq!(get_count(&server, "/media.mp4"), 301);
}

/// `sidx` sans référence : constat `empty`, jamais une Representation vide sans explication.
#[covers("DASH.SEG.04")]
#[test]
fn empty_sidx_has_finding() {
    let res = resolver(Arc::new(AtomicBool::new(false)));
    let dir = tempfile::tempdir().unwrap();
    single_file(dir.path(), &sidx_tree(1, 90_000, 0, &[]), true);
    let server = TestServer::start(dir.path().to_path_buf());
    let d = model(server.url("/m.mpd"), &res);
    let (idx, decl) = index_of(&d, 0, &res, &AtomicBool::new(false));
    assert_eq!(reason(&idx.unwrap_err(), &decl), "empty");
}
