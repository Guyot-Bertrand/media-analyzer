//! MP4 déclaré contre mesuré (M8c, Tâche 4 ; MP4.DECL.01) : images-clés déclarées (`stss`, drapeaux
//! des `trun`) contre les vrais points d'accès du flux. Chaque cas compte les messages de
//! sous-famille `Declared` de la base après l'indexation.

// Offsets et tailles de tests : bornés par construction (fichiers de quelques Mo).
#![allow(clippy::cast_possible_truncation)]

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ma_core::{Codec, Param, PictureType, Severity};
use ma_es::{AuBoundary, RapClass};
use ma_open::{
    BmffReader, FsResolver, Launch, Location, MediaFile, OpenError, OpenOptions, Registry,
};
use ma_store::{MessageFilter, PageFrom, StoreOptions, StoredMessage, Workspace};
use ma_testkit::bmff::{
    DefaultsIn, Layout, Mp4Spec, SampleEntrySpec, SampleSpec, TrackSpec, build, es_samples,
    find_boxes, top_level,
};
use ma_testkit::bmff_edit::{BoxEdit, BoxSel, apply};
use ma_testkit::{annexb_units, corpus_file};

#[path = "common/gated.rs"]
mod gated;
use gated::{Gated, advance_until, open_gated};

/// Délai de garde des attentes.
const WAIT: Duration = Duration::from_secs(120);

const SYNC_NOT_RAP: &str = "mp4-decl-sync-not-rap";
const RAP_NOT_SYNC: &str = "mp4-decl-rap-not-sync";

fn open_file(path: &Path) -> Box<dyn MediaFile> {
    Registry::mvp_opts(OpenOptions {
        syntax: Launch::WithIndex,
        ..OpenOptions::default()
    })
    .open(
        Location::File(path.to_path_buf()),
        Arc::new(FsResolver),
        &Arc::new(Workspace::temporary().unwrap()),
        StoreOptions::default(),
    )
    .unwrap()
}

/// Fin de l'indexation (au plus `WAIT`).
fn wait_end(m: &dyn MediaFile) -> Result<(), OpenError> {
    let t0 = Instant::now();
    loop {
        if let Some(end) = m.index_end() {
            return end;
        }
        assert!(t0.elapsed() < WAIT, "indexation sans fin");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn indexed(path: &Path) -> Box<dyn MediaFile> {
    let m = open_file(path);
    wait_end(&*m).unwrap();
    m
}

/// `bytes` écrit dans `dir` sous `name`, indexé.
fn indexed_bytes(bytes: &[u8], dir: &Path, name: &str) -> Box<dyn MediaFile> {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    indexed(&path)
}

fn messages(m: &dyn MediaFile) -> Vec<StoredMessage> {
    m.store().flush().unwrap();
    m.store()
        .messages(&MessageFilter::default(), PageFrom::Start, 100_000)
        .unwrap()
}

/// Messages de sous-famille `Declared`.
fn declared(m: &dyn MediaFile) -> Vec<StoredMessage> {
    messages(m)
        .into_iter()
        .filter(|x| x.sub_family == "Declared")
        .collect()
}

fn param<'a>(m: &'a StoredMessage, name: &str) -> &'a Param {
    m.params
        .iter()
        .find(|(k, _)| k == name)
        .map_or_else(|| panic!("paramètre {name} absent : {m:#?}"), |(_, v)| v)
}

fn text(m: &StoredMessage, name: &str) -> String {
    match param(m, name) {
        Param::Text(t) => t.clone(),
        p => panic!("{name} : {p:?}"),
    }
}

fn uint(m: &StoredMessage, name: &str) -> u64 {
    match param(m, name) {
        Param::UInt(v) => *v,
        p => panic!("{name} : {p:?}"),
    }
}

/// AU d'un flux Annex B, métadonnées lues par le découpeur (index de l'ES).
fn es_aus(es: &[u8]) -> Vec<AuBoundary> {
    let mut framer = ma_es::framer(Codec::H264);
    let mut aus = Vec::new();
    framer.push(es, &mut aus);
    framer.finish(&mut aus);
    aus
}

/// MP4 vidéo seule (piste 1, H.264, 40 ms par image) de configuration `config`.
fn h264_spec(config: Vec<u8>, samples: Vec<SampleSpec>, layout: Layout) -> Mp4Spec {
    Mp4Spec {
        ftyp: Some((*b"isom", vec![*b"isom", *b"avc1"])),
        movie_timescale: 1000,
        tracks: vec![TrackSpec {
            track_id: 1,
            handler: *b"vide",
            timescale: 90_000,
            language: *b"und",
            entries: vec![SampleEntrySpec::Avc {
                config,
                width: 1280,
                height: 720,
            }],
            samples,
            edits: Vec::new(),
            length_size: 4,
        }],
        layout,
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh: Vec::new(),
    }
}

/// fMP4 : `samples_per_fragment` échantillons par fragment, drapeaux par échantillon dans le
/// `trun`.
fn trun_layout(samples_per_fragment: u32) -> Layout {
    Layout::Fragmented {
        samples_per_fragment,
        sidx: false,
        styp: None,
        tfdt: true,
        one_track_per_fragment: false,
        defaults_in: DefaultsIn::Trun,
    }
}

fn es_h264() -> Vec<u8> {
    std::fs::read(corpus_file("es_h264")).unwrap()
}

/// Rangs des AU de `aus` qui ne sont pas des points d'accès.
fn non_rap(aus: &[AuBoundary]) -> Vec<usize> {
    (0..aus.len())
        .filter(|&k| aus[k].meta.rap == RapClass::None)
        .collect()
}

/// Image synchrone qui n'est qu'un point de reprise HEVC approché : aucun décodage n'en part.
#[ma_trace::covers("MP4.DECL.01")]
#[test]
fn stss_cites_approximate_recovery_point_error() {
    let es = ma_testkit::ffmpeg_es(&corpus_file("hevc_recovery"));
    let (config, mut samples) = es_samples(&es, Codec::Hevc, 4, 3600);
    assert!(!samples[25].sync);
    samples[25].sync = true;
    let mut spec = h264_spec(Vec::new(), samples, Layout::MoovFirst);
    spec.tracks[0].entries = vec![SampleEntrySpec::Hvc {
        config,
        width: 640,
        height: 360,
    }];
    let dir = tempfile::tempdir().unwrap();
    let m = indexed_bytes(&build(&spec), dir.path(), "approx.mp4");
    let d: Vec<_> = declared(&*m)
        .into_iter()
        .filter(|x| x.id == SYNC_NOT_RAP)
        .collect();
    assert_eq!(d.len(), 1, "{d:#?}");
    assert_eq!((uint(&d[0], "sample"), uint(&d[0], "count")), (26, 1));
    assert_eq!(text(&d[0], "measured"), "P");
}

#[ma_trace::covers("MP4.DECL.01")]
#[test]
fn stss_cites_p_frame_error() {
    let es = es_h264();
    let aus = es_aus(&es);
    let (config, mut samples) = es_samples(&es, Codec::H264, 4, 3600);
    let k = (0..aus.len())
        .find(|&k| aus[k].meta.picture == PictureType::P)
        .expect("une image P");
    assert!(!samples[k].sync);
    samples[k].sync = true;
    let bytes = build(&h264_spec(config, samples, Layout::MoovFirst));
    let stss = find_boxes(
        &bytes,
        &[*b"moov", *b"trak", *b"mdia", *b"minf", *b"stbl", *b"stss"],
    )[0]
    .0 as u64;
    let dir = tempfile::tempdir().unwrap();
    let m = indexed_bytes(&bytes, dir.path(), "stss.mp4");
    let d = declared(&*m);
    assert_eq!(d.len(), 1, "{d:#?}");
    let x = &d[0];
    assert_eq!(x.id, SYNC_NOT_RAP);
    assert_eq!(x.severity, Severity::Error);
    assert_eq!(x.family, ma_core::Family::Mp4);
    assert_eq!(uint(x, "track"), 1);
    assert_eq!(uint(x, "sample"), k as u64 + 1);
    assert_eq!(uint(x, "count"), 1);
    assert_eq!(text(x, "field"), "stss");
    assert_eq!(text(x, "declared"), "sync");
    assert_eq!(text(x, "measured"), "P");
    assert_eq!(uint(x, "nal_type"), u64::from(aus[k].meta.first_vcl_type));
    assert_eq!(text(x, "box"), "moov/trak/mdia/minf/stbl/stss");
    assert_eq!(x.offset, Some(stss));
    assert_eq!(x.decode_idx, Some(k as u32));
}

/// fMP4 de `es_h264` (25 échantillons par fragment, drapeaux dans les `trun`), échantillons du
/// fragment de rang 2 (50 à 74) tous synchrones. Rend les octets et les AU de l'ES.
fn trun_defect() -> (Vec<u8>, Vec<AuBoundary>) {
    let es = es_h264();
    let aus = es_aus(&es);
    let (config, mut samples) = es_samples(&es, Codec::H264, 4, 3600);
    for s in &mut samples[50..75] {
        s.sync = true;
    }
    (build(&h264_spec(config, samples, trun_layout(25))), aus)
}

#[ma_trace::covers("MP4.DECL.01")]
#[test]
fn trun_marks_non_idr_sync_error() {
    let (bytes, aus) = trun_defect();
    let bad: Vec<usize> = non_rap(&aus)
        .into_iter()
        .filter(|k| (50..75).contains(k))
        .collect();
    assert!(
        !bad.is_empty(),
        "aucune image non point d'accès au fragment 2"
    );
    let trun = find_boxes(&bytes, &[*b"moof", *b"traf", *b"trun"])[2].0 as u64;
    let dir = tempfile::tempdir().unwrap();
    let m = indexed_bytes(&bytes, dir.path(), "trun.mp4");
    let d = declared(&*m);
    assert_eq!(d.len(), 1, "{d:#?}");
    let x = &d[0];
    assert_eq!(x.id, SYNC_NOT_RAP);
    assert_eq!(x.severity, Severity::Error);
    assert_eq!(text(x, "field"), "trun");
    assert_eq!(text(x, "box"), "moof[2]/traf/trun");
    assert_eq!(x.offset, Some(trun));
    assert_eq!(uint(x, "count"), bad.len() as u64);
    assert_eq!(uint(x, "sample"), bad[0] as u64 + 1);
    assert_eq!(x.decode_idx, Some(bad[0] as u32));
}

#[ma_trace::covers("MP4.DECL.01")]
#[test]
fn idr_not_marked_warning() {
    let es = es_h264();
    let aus = es_aus(&es);
    let (config, mut samples) = es_samples(&es, Codec::H264, 4, 3600);
    let k = (0..aus.len())
        .filter(|&k| aus[k].meta.rap == RapClass::Idr)
        .nth(1)
        .expect("une 2e IDR");
    assert!(samples[k].sync);
    samples[k].sync = false;
    let bytes = build(&h264_spec(config, samples, Layout::MoovFirst));
    let dir = tempfile::tempdir().unwrap();
    let m = indexed_bytes(&bytes, dir.path(), "idr.mp4");
    let d = declared(&*m);
    assert_eq!(d.len(), 1, "{d:#?}");
    let x = &d[0];
    assert_eq!(x.id, RAP_NOT_SYNC);
    assert_eq!(x.severity, Severity::Warning);
    assert_eq!(text(x, "field"), "stss");
    assert_eq!(text(x, "measured"), "IDR");
    assert_eq!(uint(x, "sample"), k as u64 + 1);
    assert_eq!(uint(x, "count"), 1);
    assert_eq!(x.decode_idx, Some(k as u32));
}

/// Sources propres (liste reprise par les Tâches 5 à 7).
const CLEAN: &[&str] = &[
    "mp4_h264_aac",
    "mp4_hevc",
    "mp4_aac_ac3",
    "mov_h264",
    "fmp4_ref",
    "mp4_decl",
    "fmp4_decl",
    "mp4_intra_refresh",
    "mp4_open_gop",
];

#[ma_trace::covers("MP4.DECL.01")]
#[test]
fn clean_corpus_no_declared_message() {
    for name in CLEAN {
        let m = indexed(&corpus_file(name));
        let d = declared(&*m);
        assert!(d.is_empty(), "{name} : {d:#?}");
    }
}

/// ES de `h264_360p_intra_refresh`, AU lues par l'index TS.
fn intra_refresh_es() -> Vec<u8> {
    let m = indexed(&corpus_file("h264_360p_intra_refresh"));
    let v = m.videos()[0].id;
    let src = m.source(v).unwrap();
    let mut es = Vec::new();
    let mut au = Vec::new();
    for d in 0..src.len() {
        au.clear();
        src.read_au(d, &mut au).unwrap();
        es.extend_from_slice(&au);
    }
    es
}

#[test]
fn recovery_point_sync_either_way_fine() {
    let es = intra_refresh_es();
    let aus = es_aus(&es);
    let recovery: Vec<usize> = (0..aus.len())
        .filter(|&k| {
            matches!(aus[k].meta.rap, RapClass::Recovery { .. })
                && aus[k].meta.picture == PictureType::P
        })
        .collect();
    assert!(!recovery.is_empty(), "aucun point de reprise sur P");
    let dir = tempfile::tempdir().unwrap();
    for marked in [true, false] {
        let (config, mut samples) = es_samples(&es, Codec::H264, 4, 3600);
        for &k in &recovery {
            samples[k].sync = marked;
        }
        let mut spec = h264_spec(config, samples, Layout::MoovFirst);
        // Taille de `h264_360p_intra_refresh` (entrée et `tkhd`, contrôlés depuis la Tâche 5).
        if let SampleEntrySpec::Avc { width, height, .. } = &mut spec.tracks[0].entries[0] {
            (*width, *height) = (640, 360);
        }
        let bytes = build(&spec);
        let m = indexed_bytes(&bytes, dir.path(), &format!("recovery_{marked}.mp4"));
        let d = declared(&*m);
        assert!(d.is_empty(), "marqués {marked} : {d:#?}");
    }
}

/// `es_h264` aux unités coupées à 200 octets (le découpeur ne lit que les en-têtes).
fn short_h264() -> Vec<u8> {
    let mut short = Vec::new();
    for (_, u) in annexb_units(&es_h264(), true) {
        short.extend([0, 0, 0, 1]);
        short.extend(&u[..u.len().min(200)]);
    }
    short
}

/// Point d'attention 5 : 40 000 fragments d'un échantillon, tous synchrones ⇒ un seul message,
/// avec le compte.
#[test]
fn many_fragments_one_message_with_count() {
    const FRAGMENTS: usize = 40_000;
    let es = short_h264();
    let aus = es_aus(&es);
    let (config, base) = es_samples(&es, Codec::H264, 4, 3600);
    let samples: Vec<SampleSpec> = base
        .iter()
        .cycle()
        .take(FRAGMENTS)
        .cloned()
        .map(|s| SampleSpec { sync: true, ..s })
        .collect();
    let per_cycle = non_rap(&aus).len();
    let expected = (0..FRAGMENTS)
        .filter(|i| aus[i % aus.len()].meta.rap == RapClass::None)
        .count();
    assert!(per_cycle > 0);
    let bytes = build(&h264_spec(config, samples, trun_layout(1)));
    let dir = tempfile::tempdir().unwrap();
    let m = indexed_bytes(&bytes, dir.path(), "many.mp4");
    drop(bytes);
    let d = declared(&*m);
    assert!(d.len() <= 2, "{d:#?}");
    let sync: Vec<&StoredMessage> = d.iter().filter(|x| x.id == SYNC_NOT_RAP).collect();
    assert_eq!(sync.len(), 1, "{d:#?}");
    assert_eq!(uint(sync[0], "count"), expected as u64);
}

/// Point d'attention 2 : deux fragments faux (rangs 1 et 8, échantillons 25 à 49 et 200 à 224,
/// tous synchrones). La barrière avance fragment par fragment (une publication a lieu au plus
/// toutes les 100 ms) jusqu'à ce que le 1er fragment faux soit publié, bien avant le 2e ; puis
/// `cancel_index`, levée, fin de passe. Le 1er défaut est compté exactement, le 2e jamais : le
/// constat ne sort que par `finish(false)` (chemin d'erreur de la passe).
#[test]
fn cancelled_index_rap_counts_only_indexed() {
    let es = es_h264();
    let aus = es_aus(&es);
    let (config, mut samples) = es_samples(&es, Codec::H264, 4, 3600);
    for k in (25..50).chain(200..225) {
        samples[k].sync = true;
    }
    let bytes = build(&h264_spec(config, samples, trun_layout(25)));
    let first: Vec<usize> = non_rap(&aus)
        .into_iter()
        .filter(|k| (25..50).contains(k))
        .collect();
    assert!(
        !first.is_empty(),
        "aucune image non point d'accès au fragment 1"
    );
    let ends: Vec<u64> = top_level(&bytes)
        .iter()
        .filter(|b| &b.1 == b"mdat")
        .map(|b| (b.0 + b.2) as u64)
        .collect();
    let src = Arc::new(Gated::new(bytes, ends[0]));
    let m = open_gated(&src, &BmffReader::default());
    // Barrière avancée d'un fragment à la fois, sur état (`advance_until`) : fragment `k` lu et
    // passe bloquée à la barrière, puis une cadence écoulée avant d'ouvrir le suivant.
    // La publication suit la lecture d'un fragment environ (lecture anticipée) : le fragment 1
    // est publié quand la barrière atteint le fragment 4. Le fragment 7 au plus : le 2e fragment
    // faux (8) reste derrière la barrière.
    advance_until(
        &src,
        &ends,
        0,
        7,
        |k| m.fragments().len() as usize > k,
        || m.index().published(1) >= 50,
    );
    m.cancel_index();
    // La passe, bloquée dans `read_at` à la barrière, voit l'annulation à son prochain contrôle.
    src.release();
    assert!(m.index().wait_pass_end(Duration::from_secs(10)));
    assert!(
        !m.progress().complete,
        "indexation complète malgré l'annulation"
    );
    let indexed = m.index().published(1);
    assert!(indexed < 200, "2e fragment faux indexé ({indexed} images)");
    let d = declared(&m);
    assert_eq!(d.len(), 1, "{d:#?}");
    let x = &d[0];
    assert_eq!(x.id, SYNC_NOT_RAP);
    assert_eq!(text(x, "box"), "moof[1]/traf/trun");
    assert_eq!(uint(x, "sample"), first[0] as u64 + 1);
    assert_eq!(uint(x, "count"), first.len() as u64);
}

/// Point d'attention 4 : vidéo chiffrée, typée depuis `stss` sans lecture du flux ; aucun
/// contrôle qui demande le flux.
#[test]
fn encrypted_track_no_stream_checks() {
    let path = corpus_file("mp4_cenc");
    let m = indexed(&path);
    assert!(declared(&*m).is_empty(), "{:#?}", declared(&*m));
    let bytes = std::fs::read(&path).unwrap();
    let stss_at = find_boxes(
        &bytes,
        &[*b"moov", *b"trak", *b"mdia", *b"minf", *b"stbl", *b"stss"],
    )[0];
    let body = &bytes[stss_at.0 + 16..stss_at.0 + stss_at.1];
    let stss: Vec<u32> = body
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_be_bytes(*c))
        .collect();
    let src = m.index_source(1).unwrap();
    for d in 0..src.len() {
        let e = src.entry(d).unwrap();
        let want = if stss.contains(&(d + 1)) {
            PictureType::I
        } else {
            PictureType::P
        };
        assert_eq!(e.picture, want, "image {d}");
    }
    // `stss` qui cite une image P : toujours aucun message `Declared`.
    let p = stss[1] + 1;
    assert!(!stss.contains(&p));
    let edited = apply(
        &bytes,
        &[BoxEdit::Entry {
            at: BoxSel::parse("moov/trak/mdia/minf/stbl/stss").unwrap(),
            entry: 1,
            column: "sample".into(),
            value: i64::from(p),
        }],
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let m = indexed_bytes(&edited, dir.path(), "cenc_stss.mp4");
    assert!(declared(&*m).is_empty(), "{:#?}", declared(&*m));
}

/// Drapeaux déclarés par le seul `trex` (Ruling 18 de la revue) : `short_h264` dont chaque
/// échantillon est complété par une unité de remplissage (NAL 12) à une taille commune, tous
/// synchrones ; durées et tailles uniformes ⇒ `DefaultsIn::Trex`. Le constat est rangé sous
/// `trex`, à la boîte `moov/mvex/trex` de l'init.
#[ma_trace::covers("MP4.DECL.01")]
#[test]
fn trex_default_flags_positioned_in_init() {
    let es = short_h264();
    let aus = es_aus(&es);
    let (config, mut samples) = es_samples(&es, Codec::H264, 4, 3600);
    let target = samples.iter().map(|s| s.data.len()).max().unwrap() + 8;
    for s in &mut samples {
        let n = target - s.data.len() - 4;
        s.data.extend(u32::try_from(n).unwrap().to_be_bytes());
        s.data.push(0x0C);
        s.data.extend(std::iter::repeat_n(0xFF, n - 2));
        s.data.push(0x80);
        s.sync = true;
    }
    let bad = non_rap(&aus);
    let layout = Layout::Fragmented {
        samples_per_fragment: 25,
        sidx: false,
        styp: None,
        tfdt: true,
        one_track_per_fragment: false,
        defaults_in: DefaultsIn::Trex,
    };
    let bytes = build(&h264_spec(config, samples, layout));
    let trex = find_boxes(&bytes, &[*b"moov", *b"mvex", *b"trex"])[0].0 as u64;
    let dir = tempfile::tempdir().unwrap();
    let m = indexed_bytes(&bytes, dir.path(), "trex.mp4");
    let d = declared(&*m);
    assert_eq!(d.len(), 1, "{d:#?}");
    let x = &d[0];
    assert_eq!(x.id, SYNC_NOT_RAP);
    assert_eq!(text(x, "field"), "trex");
    assert_eq!(text(x, "box"), "moov/mvex/trex");
    assert_eq!(x.offset, Some(trex));
    assert_eq!(uint(x, "count"), bad.len() as u64);
    assert_eq!(uint(x, "sample"), bad[0] as u64 + 1);
}
