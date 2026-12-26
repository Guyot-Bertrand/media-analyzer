//! MP4 fragmentés (M8b, Tâche 10) : index lu fragment par fragment, mêmes images et même
//! alignement que le MP4 d'origine, liste des fragments (plages, `sequence_number`, 1re image),
//! 1re image publiée sans attendre la fin, liste bornée.

// Offsets et tailles de tests : bornés par construction (fichiers de quelques Mo).
#![allow(clippy::cast_possible_truncation)]

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use ma_core::Codec;
use ma_open::{
    BmffReader, FormatKind, FsResolver, Launch, Location, MediaFile, OpenError, OpenOptions,
    Registry,
};
use ma_store::{MessageFilter, PageFrom, StoreOptions, StoredMessage, Workspace};
use ma_testkit::bmff::{
    BoxBuf, DefaultsIn, Layout, Mp4Spec, SampleEntrySpec, SampleSpec, TrackSpec, aac_esds, build,
    es_samples, find_boxes, patch_u32, top_level,
};
use ma_testkit::{annexb_units, corpus_file};

#[path = "common/gated.rs"]
mod gated;
use gated::{Gated, open_gated, open_gated_head};

/// Délai de garde des attentes.
const WAIT: Duration = Duration::from_secs(60);

fn workspace() -> Arc<Workspace> {
    Arc::new(Workspace::temporary().unwrap())
}

fn open_file(path: &Path) -> Box<dyn MediaFile> {
    Registry::mvp_opts(OpenOptions {
        syntax: Launch::WithIndex,
        ..OpenOptions::default()
    })
    .open(
        Location::File(path.to_path_buf()),
        Arc::new(FsResolver),
        &workspace(),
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
    m.store().flush().unwrap();
    m
}

fn messages(m: &dyn MediaFile) -> Vec<StoredMessage> {
    m.store().flush().unwrap();
    m.store()
        .messages(&MessageFilter::default(), PageFrom::Start, 100_000)
        .unwrap()
}

/// `es_h264` aux unités coupées à 200 octets (le découpeur ne lit que les en-têtes).
fn short_h264() -> Vec<u8> {
    let es = std::fs::read(corpus_file("es_h264")).unwrap();
    let mut short = Vec::new();
    for (_, u) in annexb_units(&es, true) {
        short.extend([0, 0, 0, 1]);
        short.extend(&u[..u.len().min(200)]);
    }
    short
}

/// fMP4 : vidéo (piste 1, `frames` images de `short_h264` répété, 40 ms) et, si `audio`, AAC
/// (piste 2, 48 kHz, une trame de 1 920 ticks, 40 ms, par image),
/// `per_fragment` échantillons de chaque piste par fragment, `styp` devant chaque fragment.
fn fmp4(frames: usize, per_fragment: u32, audio: bool) -> Vec<u8> {
    build(&fmp4_spec(frames, per_fragment, audio))
}

/// Description de [`fmp4`].
fn fmp4_spec(frames: usize, per_fragment: u32, audio: bool) -> Mp4Spec {
    let es = short_h264();
    let (config, base) = es_samples(&es, Codec::H264, 4, 3600);
    // Images répétées par cycles entiers de `es_h264` (GOP fermés).
    let samples: Vec<SampleSpec> = base.iter().cycle().take(frames).cloned().collect();
    let mut tracks = vec![TrackSpec {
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
    }];
    if audio {
        tracks.push(TrackSpec {
            track_id: 2,
            handler: *b"soun",
            timescale: 48_000,
            language: *b"und",
            entries: vec![SampleEntrySpec::Mp4a {
                esds: aac_esds(&[0x11, 0x90]),
                rate: 48_000,
                channels: 2,
                qt_version: 0,
            }],
            samples: vec![
                SampleSpec {
                    data: vec![0; 16],
                    duration: 1920,
                    cts: 0,
                    sync: true,
                    entry: 1,
                };
                frames
            ],
            edits: Vec::new(),
            length_size: 0,
        });
    }
    Mp4Spec {
        ftyp: Some((*b"iso6", vec![*b"iso6", *b"cmfc"])),
        movie_timescale: 1000,
        tracks,
        layout: Layout::Fragmented {
            samples_per_fragment: per_fragment,
            sidx: false,
            styp: Some(vec![*b"msdh", *b"msix"]),
            tfdt: true,
            one_track_per_fragment: false,
            defaults_in: DefaultsIn::Trun,
        },
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh: Vec::new(),
    }
}

fn video(m: &dyn MediaFile) -> u32 {
    m.videos().first().expect("une vidéo").id
}

#[ma_trace::covers("MP4.OPEN.01")]
#[ma_trace::covers("MP4.PARSE.03")]
#[test]
fn fmp4_frames_equal_plain_mp4() {
    let frag = indexed(&corpus_file("fmp4_ref"));
    let plain = indexed(&corpus_file("mp4_h264_aac"));
    assert!(matches!(
        frag.format(),
        FormatKind::Bmff(ma_open::BmffKind::Fragmented)
    ));
    let (a, b) = (
        frag.source(video(&*frag)).unwrap(),
        plain.source(video(&*plain)).unwrap(),
    );
    assert_eq!(a.len(), 250);
    assert_eq!(a.len(), b.len());
    for d in 0..a.len() {
        let (x, y) = (a.entry(d).unwrap(), b.entry(d).unwrap());
        assert_eq!(x.pts, y.pts, "image {d}");
        assert_eq!(x.pres_idx, y.pres_idx, "image {d}");
        assert_eq!(x.picture, y.picture, "image {d}");
        assert_eq!(x.rap, y.rap, "image {d}");
        // Mêmes octets d'AU (jeux insérés devant les points d'accès compris).
        let (mut au_frag, mut au_plain) = (Vec::new(), Vec::new());
        a.read_au(d, &mut au_frag).unwrap();
        b.read_au(d, &mut au_plain).unwrap();
        assert_eq!(au_frag, au_plain, "image {d}");
    }
    assert!(frag.progress().complete);
}

#[ma_trace::covers("MP4.ALIGN.01")]
#[test]
fn fmp4_alignment_equals_mp4() {
    let frag = indexed(&corpus_file("fmp4_ref"));
    let plain = indexed(&corpus_file("mp4_h264_aac"));
    let (vf, vp) = (video(&*frag), video(&*plain));
    let n = frag.source(vf).unwrap().len();
    let key = |al: &ma_core::Alignment| {
        al.tracks
            .iter()
            .map(|t| {
                let units: Vec<(Option<i64>, Option<u32>)> =
                    t.units.iter().map(|u| (u.time, u.duration)).collect();
                (t.pid, t.status.clone(), units)
            })
            .collect::<Vec<_>>()
    };
    let mut seen = 0;
    for p in 0..n {
        let (a, b) = (
            frag.alignment(vf, p).unwrap(),
            plain.alignment(vp, p).unwrap(),
        );
        assert_eq!((a.time, a.duration), (b.time, b.duration), "image {p}");
        assert_eq!(key(&a), key(&b), "image {p}");
        seen += a.tracks.iter().map(|t| t.units.len()).sum::<usize>();
    }
    assert!(seen > 0, "aucune unité alignée");
}

#[ma_trace::covers("MP4.PARSE.03")]
#[test]
fn fragment_rows_ranges() {
    // Corpus : un `moof` par image-clé, `sidx` en tête du 1er fragment, `mfra` en fin.
    let bytes = std::fs::read(corpus_file("fmp4_ref")).unwrap();
    let src = Arc::new(Gated::new(bytes.clone(), u64::MAX));
    let m = open_gated(&src, &BmffReader::default());
    wait_end(&m).unwrap();
    let list = m.fragments();
    let top = top_level(&bytes);
    let moofs: Vec<_> = top.iter().filter(|b| &b.1 == b"moof").collect();
    assert_eq!(list.len() as usize, moofs.len());
    let rows = list.rows(0, u32::MAX);
    assert_eq!(rows.len(), moofs.len());
    let moov_end = top
        .iter()
        .find(|b| &b.1 == b"moov")
        .map(|b| (b.0 + b.2) as u64)
        .unwrap();
    assert_eq!(rows[0].range.start, moov_end);
    let mut last_first = None;
    for (i, (r, moof)) in rows.iter().zip(&moofs).enumerate() {
        assert_eq!(r.index, i as u32);
        assert_eq!(r.moof_offset, moof.0 as u64);
        assert_eq!(r.sequence, Some(i as u32 + 1));
        assert_eq!(r.period, 0);
        let mdat = top.iter().find(|b| b.0 == moof.0 + moof.2).unwrap();
        assert_eq!(&mdat.1, b"mdat");
        assert_eq!(r.range.end, (mdat.0 + mdat.2) as u64);
        if let Some(next) = rows.get(i + 1) {
            assert_eq!(next.range.start, r.range.end, "fragment {i}");
        }
        assert_eq!(r.tracks, [1, 2]);
        // 1re image : 0 au 1er fragment, croissante, et c'est un point d'accès (un `moof` par
        // image-clé).
        let first = r.first_frame.expect("une image");
        assert!(last_first.is_none_or(|l| first > l), "fragment {i}");
        assert_eq!(i == 0, first == 0);
        let src = m.source(1).unwrap();
        assert_ne!(
            src.entry(first).unwrap().rap,
            ma_core::RapKind::None,
            "fragment {i}"
        );
        last_first = Some(first);
        assert!(r.samples > 0);
        assert!(r.start_s.is_some() && r.duration_s.is_some_and(|d| d > 0.0));
        assert_eq!(r.emsg, 0);
        // `locate` : le `moof` et le dernier octet du fragment.
        assert_eq!(list.locate(r.moof_offset), Some(i as u32));
        assert_eq!(list.locate(r.range.end - 1), Some(i as u32));
    }
    // 1re image d'un fragment = images vidéo des fragments précédents : fichier construit,
    // 10 images (et 10 trames) par fragment.
    let bytes = fmp4(100, 10, true);
    let src = Arc::new(Gated::new(bytes.clone(), u64::MAX));
    let m = open_gated(&src, &BmffReader::default());
    wait_end(&m).unwrap();
    let list = m.fragments();
    assert_eq!(list.len(), 10);
    let rows = list.rows(2, 3);
    assert_eq!(rows.len(), 3);
    for (k, r) in (2u32..).zip(&rows) {
        assert_eq!(r.index, k);
        assert_eq!(r.sequence, Some(k + 1));
        assert_eq!(r.samples, 20);
        assert_eq!(r.first_frame, Some(k * 10));
        assert_eq!(r.tracks, [1, 2]);
        // 10 images de 40 ms.
        let start = r.start_s.unwrap();
        assert!((start - f64::from(k) * 0.4).abs() < 1e-6, "{start}");
        assert!((r.duration_s.unwrap() - 0.4).abs() < 1e-6);
    }
    assert!(list.rows(9, 10).len() == 1 && list.rows(10, 1).is_empty());
    assert_eq!(list.locate(0), None, "`ftyp` hors de tout fragment");
    assert_eq!(
        m.source(1).unwrap().len(),
        100,
        "toutes les images indexées"
    );
}

#[test]
fn fmp4_first_frame_before_end() {
    let bytes = std::fs::read(corpus_file("fmp4_ref")).unwrap();
    let moofs: Vec<usize> = top_level(&bytes)
        .iter()
        .filter(|b| &b.1 == b"moof")
        .map(|b| b.0)
        .collect();
    // Lectures arrêtées au 5e fragment.
    let src = Arc::new(Gated::new(bytes, moofs[4] as u64));
    let m = open_gated(&src, &BmffReader::default());
    m.wait_first_frame().unwrap();
    let published = m.source(1).unwrap().len();
    assert!(published > 0 && published < 250, "{published} images");
    assert!(!m.progress().complete);
    assert!(m.index_end().is_none());
    assert!(m.fragments().len() < 5);
    src.gate.store(u64::MAX, Ordering::SeqCst);
    wait_end(&m).unwrap();
    assert_eq!(m.source(1).unwrap().len(), 250);
}

/// Point d'attention 5 : 40 000 fragments d'un échantillon ; la 1re image ne dépend pas du
/// nombre de fragments.
#[test]
fn many_fragments_first_frame_early() {
    let bytes = fmp4(40_000, 1, false);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("many.mp4");
    std::fs::write(&path, &bytes).unwrap();
    drop(bytes);
    let t0 = Instant::now();
    let m = open_file(&path);
    m.wait_first_frame().unwrap();
    let first = t0.elapsed();
    assert!(m.index_end().is_none(), "indexation déjà finie");
    assert!(first < Duration::from_secs(1), "1re image en {first:?}");
    wait_end(&*m).unwrap();
    assert_eq!(m.source(1).unwrap().len(), 40_000);
    m.close();
    // Liste des fragments : ouverture directe (type concret).
    let src = Arc::new(Gated::new(std::fs::read(&path).unwrap(), u64::MAX));
    let m = open_gated(&src, &BmffReader::default());
    wait_end(&m).unwrap();
    assert_eq!(m.fragments().len(), 40_000);
    let last = m.fragments().rows(39_999, 1);
    assert_eq!(last[0].first_frame, Some(39_999));
}

#[test]
fn fragments_beyond_cap_stop_listing() {
    let bytes = fmp4(300, 10, true);
    let src = Arc::new(Gated::new(bytes, u64::MAX));
    let reader = BmffReader {
        max_fragments: 12,
        ..BmffReader::default()
    };
    let m = open_gated(&src, &reader);
    wait_end(&m).unwrap();
    // L'indexation continue, la liste ne grandit plus.
    assert_eq!(m.source(1).unwrap().len(), 300);
    assert_eq!(m.fragments().len(), 12);
    let msgs = messages(&m);
    let cut: Vec<_> = msgs
        .iter()
        .filter(|x| x.id == "mp4-too-many-fragments")
        .collect();
    assert_eq!(cut.len(), 1, "{msgs:?}");
    assert_eq!(cut[0].severity, ma_core::Severity::Warning);
    // Sans la borne : les 30 fragments.
    let m = open_gated(
        &Arc::new(Gated::new(fmp4(300, 10, true), u64::MAX)),
        &BmffReader::default(),
    );
    wait_end(&m).unwrap();
    assert_eq!(m.fragments().len(), 30);
    assert!(
        messages(&m)
            .iter()
            .all(|x| x.id != "mp4-too-many-fragments")
    );
}

#[ma_trace::covers("MP4.PARSE.03")]
#[test]
fn emsg_counted_per_fragment() {
    // `fmp4_emsg` : un `emsg` devant les fragments 2, 3 et 4 (rangs à partir de 0).
    let bytes = std::fs::read(corpus_file("fmp4_emsg")).unwrap();
    let src = Arc::new(Gated::new(bytes, u64::MAX));
    let m = open_gated(&src, &BmffReader::default());
    wait_end(&m).unwrap();
    let rows = m.fragments().rows(0, u32::MAX);
    assert!(rows.len() >= 5);
    let emsg: Vec<u32> = rows.iter().map(|r| r.emsg).collect();
    for (k, &n) in emsg.iter().enumerate() {
        assert_eq!(n, u32::from((2..=4).contains(&k)), "{emsg:?}");
    }
    assert_eq!(m.source(1).unwrap().len(), 250);
}

/// fMP4 coupé au milieu du dernier `mdat` : les images d'avant la coupe restent, la coupe est
/// signalée.
#[test]
fn truncated_fmp4_keeps_frames_before_the_cut() {
    let mut bytes = fmp4(100, 10, true);
    let last_mdat = top_level(&bytes)
        .iter()
        .rev()
        .find(|b| &b.1 == b"mdat")
        .map(|b| b.0)
        .unwrap();
    bytes.truncate(last_mdat + 8 + 40);
    let src = Arc::new(Gated::new(bytes, u64::MAX));
    let m = open_gated(&src, &BmffReader::default());
    wait_end(&m).unwrap();
    let n = m.source(1).unwrap().len();
    assert!((90..100).contains(&n), "{n} images");
    assert_eq!(m.fragments().len(), 10);
    let msgs = messages(&m);
    let cut: Vec<_> = msgs
        .iter()
        .filter(|x| x.id == "mp4-samples-beyond-file")
        .collect();
    assert!(!cut.is_empty(), "{msgs:?}");
    assert!(cut.iter().all(|x| x.severity == ma_core::Severity::Warning));
    // La boîte coupée, avec son offset, une seule fois (Ruling 36 de M8b).
    assert_eq!(structure(&msgs), [("mp4-box-truncated", last_mdat as u64)]);
}

/// Constats de structure des boîtes : identifiant et offset.
fn structure(msgs: &[StoredMessage]) -> Vec<(&str, u64)> {
    msgs.iter()
        .filter(|m| m.id.starts_with("mp4-box-"))
        .map(|m| (m.id.as_str(), m.offset.expect("offset")))
        .collect()
}

/// Boîtes de premier niveau de type `kind` : leurs offsets.
fn offsets_of(bytes: &[u8], kind: [u8; 4]) -> Vec<usize> {
    let all = top_level(bytes);
    all.iter().filter(|b| b.1 == kind).map(|b| b.0).collect()
}

/// fMP4 indexé depuis la mémoire jusqu'à la fin : images de la vidéo, constats de structure.
fn structure_of(bytes: Vec<u8>) -> (u32, Vec<(String, u64)>) {
    let src = Arc::new(Gated::new(bytes, u64::MAX));
    let m = open_gated(&src, &BmffReader::default());
    wait_end(&m).unwrap();
    let found = structure(&messages(&m))
        .into_iter()
        .map(|(id, at)| (id.to_owned(), at))
        .collect();
    (m.source(1).unwrap().len(), found)
}

/// Boîte de premier niveau abîmée après le `moov` : la lecture s'arrête là (rien ne dit où est la
/// suivante), et le dit, avec la boîte et son offset (MP4.PARSE.01, MP4.CHECK.02).
#[ma_trace::covers("MP4.PARSE.01", "MP4.CHECK.02")]
#[test]
fn damaged_box_between_fragments_is_reported() {
    let bytes = fmp4(100, 10, true);
    // Rien à dire du fichier sain.
    assert_eq!(structure_of(bytes.clone()), (100, vec![]));
    // Taille du 6e `moof` : 4, moins que son en-tête.
    let moof = offsets_of(&bytes, *b"moof")[5];
    let mut b = bytes.clone();
    patch_u32(&mut b, moof, 4);
    let expected = vec![("mp4-box-size-invalid".to_owned(), moof as u64)];
    assert_eq!(structure_of(b), (50, expected));
    // Taille du 6e `mdat` au-delà de la fin du fichier, données entières : ses images restent.
    let mdat = offsets_of(&bytes, *b"mdat")[5];
    let mut b = bytes.clone();
    patch_u32(&mut b, mdat, 0x7000_0000);
    let expected = vec![("mp4-box-truncated".to_owned(), mdat as u64)];
    assert_eq!(structure_of(b), (60, expected));
}

/// Fichier coupé dans le `styp` ou dans le `moof` du dernier fragment, ou dans un en-tête : dit
/// une fois, à la boîte en cause.
#[ma_trace::covers("MP4.PARSE.01", "MP4.CHECK.02")]
#[test]
fn cut_before_the_last_samples_is_reported() {
    let bytes = fmp4(100, 10, true);
    let styp = *offsets_of(&bytes, *b"styp").last().unwrap();
    let moof = *offsets_of(&bytes, *b"moof").last().unwrap();
    for (cut, at, id) in [
        (styp + 10, styp, "mp4-box-truncated"),
        (moof + 12, moof, "mp4-box-truncated"),
        (moof + 5, moof, "mp4-box-header-truncated"),
    ] {
        let expected = vec![(id.to_owned(), at as u64)];
        assert_eq!(structure_of(bytes[..cut].to_vec()), (90, expected), "{cut}");
    }
}

/// `moov` coupé par la fin du fichier : jugé par la lecture de l'arbre, pas une 2e fois par celle
/// des fragments.
#[test]
fn boxes_up_to_the_moov_are_judged_once() {
    let mut b = fmp4(20, 10, false);
    let moov = offsets_of(&b, *b"moov")[0];
    let end = offsets_of(&b, *b"styp")[0];
    b.truncate(end);
    let size = u32::try_from(end - moov).unwrap();
    patch_u32(&mut b, moov, size + 100);
    let (_, found) = structure_of(b);
    let n = found.iter().filter(|f| f.1 == moov as u64).count();
    assert_eq!(n, 1, "{found:?}");
}

/// `mvex` hors de la tête lue à l'ouverture (`moov` plus grand que la tête) : film fragmenté
/// reconnu à la lecture du `moov` (arbre lu jusqu'au `moov` seulement : 1re image sans lire
/// les fragments suivants), fragments lus.
#[test]
fn mvex_beyond_the_head_is_still_fragmented() {
    let bytes = fmp4(100, 10, true);
    let moofs: Vec<usize> = top_level(&bytes)
        .iter()
        .filter(|b| &b.1 == b"moof")
        .map(|b| b.0)
        .collect();
    let src = Arc::new(Gated::new(bytes, moofs[4] as u64));
    let m = open_gated_head(&src, &BmffReader::default(), 64);
    m.wait_first_frame().unwrap();
    // Forme corrigée à la lecture du `moov`.
    assert_eq!(m.format(), FormatKind::Bmff(ma_open::BmffKind::Fragmented));
    assert!(m.index_end().is_none());
    src.gate.store(u64::MAX, Ordering::SeqCst);
    wait_end(&m).unwrap();
    assert_eq!(m.source(1).unwrap().len(), 100);
    assert_eq!(m.fragments().len(), 10);
}

/// Fichier `spec` écrit en entier par le registre (`name` dans `dir`), indexé.
fn indexed_bytes(bytes: &[u8], dir: &Path, name: &str) -> Box<dyn MediaFile> {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    indexed(&path)
}

/// `(pts, pres_idx, type)` de chaque image, ordre de décodage.
fn frames_of(m: &dyn MediaFile) -> Vec<(i64, u32, ma_core::PictureType)> {
    let src = m.source(video(m)).unwrap();
    (0..src.len())
        .map(|d| {
            let e = src.entry(d).unwrap();
            (e.pts, e.pres_idx, e.picture)
        })
        .collect()
}

/// Revue m2 : fragments coupés au milieu des GOP à images B (1, 2, 3, 7 échantillons par
/// fragment) : mêmes images que le MP4 plat, aucun constat d'ordre.
#[ma_trace::covers("MP4.PARSE.03")]
#[test]
fn mid_gop_fragments_equal_plain_mp4() {
    let dir = tempfile::tempdir().unwrap();
    let mut plain = fmp4_spec(250, 1, false);
    plain.layout = Layout::MoovFirst;
    let reference = frames_of(&*indexed_bytes(&build(&plain), dir.path(), "plain.mp4"));
    assert_eq!(reference.len(), 250);
    for n in [1u32, 2, 3, 7] {
        let m = indexed_bytes(&fmp4(250, n, false), dir.path(), &format!("f{n}.mp4"));
        assert_eq!(frames_of(&*m), reference, "{n} par fragment");
        assert!(
            messages(&*m)
                .iter()
                .all(|x| x.id != "mp4-presentation-order"),
            "{n} par fragment"
        );
    }
}

/// Revue I2 : `moov` à échantillons puis fragments sans `tfdt` : les temps de décodage des
/// fragments suivent ceux des tables (ISO 14496-12), PTS égaux au MP4 plat.
#[ma_trace::covers("MP4.PARSE.03")]
#[test]
fn fragments_without_tfdt_continue_the_moov_tables() {
    let dir = tempfile::tempdir().unwrap();
    let mut all = fmp4_spec(100, 10, false);
    all.layout = Layout::MoovFirst;
    let reference = frames_of(&*indexed_bytes(&build(&all), dir.path(), "plain.mp4"));
    // 1er GOP (25 images) dans les tables, le reste en fragments sans `tfdt`.
    let mut head = all.clone();
    head.tracks[0].samples.truncate(25);
    let mut bytes = build(&head);
    let mut mvex = BoxBuf::new(*b"mvex");
    let mut trex = BoxBuf::full(*b"trex", 0, 0);
    trex.u32(1).u32(1).u32(0).u32(0).u32(0);
    mvex.child(trex);
    ma_testkit::bmff::append_to_moov(&mut bytes, &mvex.finish());
    let mut tail = fmp4_spec(100, 10, false);
    tail.tracks[0].samples.drain(..25);
    if let Layout::Fragmented { tfdt, .. } = &mut tail.layout {
        *tfdt = false;
    }
    let frags = build(&tail);
    let moov = top_level(&frags)
        .into_iter()
        .find(|b| &b.1 == b"moov")
        .unwrap();
    bytes.extend_from_slice(&frags[moov.0 + moov.2..]);
    let m = indexed_bytes(&bytes, dir.path(), "mixed.mp4");
    assert_eq!(frames_of(&*m), reference);
    assert!(
        messages(&*m)
            .iter()
            .all(|x| x.id != "mp4-presentation-order")
    );
}

/// Revue m4 : `moof` sans `mvex` dans le `moov` (fichier non conforme) : index des tables seules
/// et constat, au lieu de fragments ignorés en silence.
#[test]
fn moof_without_mvex_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let mut plain = fmp4_spec(50, 10, false);
    plain.layout = Layout::MoovFirst;
    let mut bytes = build(&plain);
    // Sans `styp` : le `moof` est la 4e boîte, vue par la détection.
    let mut tail = fmp4_spec(20, 10, false);
    if let Layout::Fragmented { styp, .. } = &mut tail.layout {
        *styp = None;
    }
    let frags = build(&tail);
    let moov = top_level(&frags)
        .into_iter()
        .find(|b| &b.1 == b"moov")
        .unwrap();
    bytes.extend_from_slice(&frags[moov.0 + moov.2..]);
    assert_eq!(
        ma_open::detect_bmff(&bytes),
        Some(ma_open::BmffKind::Fragmented),
        "`moof` vu dans la tête"
    );
    let m = indexed_bytes(&bytes, dir.path(), "nomvex.mp4");
    // Forme alignée sur la décision : MP4 non fragmenté (et constat).
    assert_eq!(m.format(), FormatKind::Bmff(ma_open::BmffKind::Mp4));
    assert_eq!(m.source(1).unwrap().len(), 50);
    let found: Vec<_> = messages(&*m)
        .into_iter()
        .filter(|x| x.id == "mp4-fragments-without-mvex")
        .collect();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].severity, ma_core::Severity::Warning);
}

/// `VmHWM` du processus, en octets.
fn vm_hwm() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap()
        .lines()
        .find_map(|l| l.strip_prefix("VmHWM:"))
        .and_then(|v| v.trim().trim_end_matches("kB").trim().parse::<u64>().ok())
        .unwrap()
        * 1024
}

/// Revue I1 : fragment hostile d'environ 1 Mo dont huit `trun` sans champ par échantillon
/// (taille par défaut 1) annoncent un million d'échantillons chacun : plafond par fragment
/// (`mp4-sample-limit`), mémoire de l'indexation bornée (PERF.INDEX.02, 200 Mo).
#[ma_trace::covers("PERF.INDEX.02")]
#[test]
fn hostile_fragment_memory_bounded() {
    let mut bytes = fmp4(20, 10, true);
    let mut moof = BoxBuf::new(*b"moof");
    let mut mfhd = BoxBuf::full(*b"mfhd", 0, 0);
    mfhd.u32(3);
    moof.child(mfhd);
    let mut traf = BoxBuf::new(*b"traf");
    // `default-base-is-moof`, durée, taille et drapeaux par défaut.
    let mut tfhd = BoxBuf::full(*b"tfhd", 0, 0x02_0038);
    tfhd.u32(2).u32(1024).u32(1).u32(0x0200_0000);
    traf.child(tfhd);
    for _ in 0..8 {
        let mut trun = BoxBuf::full(*b"trun", 0, 0x01);
        trun.u32(1_000_000).i32(0);
        traf.child(trun);
    }
    moof.child(traf);
    bytes.extend(moof.finish());
    let mut mdat = BoxBuf::new(*b"mdat");
    mdat.zeros(1 << 20);
    bytes.extend(mdat.finish());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hostile.mp4");
    std::fs::write(&path, &bytes).unwrap();
    drop(bytes);
    let before = vm_hwm();
    let m = open_file(&path);
    wait_end(&*m).unwrap();
    let grown = vm_hwm().saturating_sub(before);
    assert!(grown < 200 << 20, "VmHWM +{} Mio", grown >> 20);
    let msgs = messages(&*m);
    assert!(
        msgs.iter()
            .any(|x| x.id == "mp4-sample-limit" && x.severity == ma_core::Severity::Warning),
        "{:?}",
        msgs.iter().map(|x| &x.id).collect::<Vec<_>>()
    );
    assert_eq!(m.source(1).unwrap().len(), 20);
}

/// Revue m1 : réordonnancement que l'échantillon suivant ne trahit pas (motif `M, X ≥ M,
/// Y < M` coupé après X) : constat d'ordre, fenêtre réellement vue (pas 4 096).
#[test]
fn hidden_reorder_reports_the_real_window() {
    let dir = tempfile::tempdir().unwrap();
    let mut spec = fmp4_spec(12, 3, false);
    // Présentation 0, 2, 3, 1 par groupe de quatre (décalage de 2 images pour rester positif).
    for (k, s) in spec.tracks[0].samples.iter_mut().enumerate() {
        s.cts = [2, 3, 3, 0][k % 4] * 3600;
    }
    let m = indexed_bytes(&build(&spec), dir.path(), "hidden.mp4");
    let msgs = messages(&*m);
    let order: Vec<_> = msgs
        .iter()
        .filter(|x| x.id == "mp4-presentation-order")
        .collect();
    assert_eq!(order.len(), 1);
    let window = order[0]
        .params
        .iter()
        .find(|(k, _)| k == "window")
        .map(|(_, v)| v.clone());
    assert!(
        matches!(window, Some(ma_core::Param::UInt(w)) if w < 4),
        "{window:?}"
    );
}

/// Relecture 1, I1 : cent pistes non vidéo en avance sur la vidéo, chacune sous la borne par
/// piste (`moof` hostile de 65 000 échantillons sans champ par échantillon) : la somme des
/// arriérés est bornée (PERF.INDEX.02, 200 Mo), sans effet sur l'indexation.
#[ma_trace::covers("PERF.INDEX.02")]
#[test]
fn many_tracks_backlog_memory_bounded() {
    const TRACKS: u32 = 100;
    let mut spec = fmp4_spec(20, 10, true);
    let audio = spec.tracks[1].clone();
    for id in 3..=TRACKS + 1 {
        let mut t = audio.clone();
        t.track_id = id;
        spec.tracks.push(t);
    }
    let mut bytes = build(&spec);
    for id in 2..=TRACKS + 1 {
        let mut moof = BoxBuf::new(*b"moof");
        let mut mfhd = BoxBuf::full(*b"mfhd", 0, 0);
        mfhd.u32(id + 10);
        moof.child(mfhd);
        let mut traf = BoxBuf::new(*b"traf");
        let mut tfhd = BoxBuf::full(*b"tfhd", 0, 0x02_0038);
        tfhd.u32(id).u32(1024).u32(0).u32(0x0200_0000);
        traf.child(tfhd);
        let mut trun = BoxBuf::full(*b"trun", 0, 0x01);
        trun.u32(65_000).i32(0);
        traf.child(trun);
        moof.child(traf);
        bytes.extend(moof.finish());
        let mut mdat = BoxBuf::new(*b"mdat");
        mdat.zeros(16);
        bytes.extend(mdat.finish());
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tracks.mp4");
    std::fs::write(&path, &bytes).unwrap();
    drop(bytes);
    let before = vm_hwm();
    let m = open_file(&path);
    wait_end(&*m).unwrap();
    let grown = vm_hwm().saturating_sub(before);
    assert!(grown < 200 << 20, "VmHWM +{} Mio", grown >> 20);
    assert_eq!(m.source(1).unwrap().len(), 20);
    // Toutes les unités publiées.
    let units = m.store().units(TRACKS + 1, 0..u64::MAX).unwrap();
    assert_eq!(units.len(), 20 + 65_000);
}

/// Pistes AAC ajoutées à `spec` (identifiants 3 et suivants, copies de la piste 2) jusqu'à
/// `tracks` pistes non vidéo.
fn with_audio_tracks(spec: &mut Mp4Spec, tracks: u32) {
    let audio = spec.tracks[1].clone();
    for id in 3..=tracks + 1 {
        let mut t = audio.clone();
        t.track_id = id;
        spec.tracks.push(t);
    }
}

/// Ruling 23 : mille pistes non vidéo de 4 100 échantillons chacune (tables à taille constante,
/// fichier de quelques Mo) : l'anticipation de toutes ces pistes est bornée en commun
/// (PERF.INDEX.02, 200 Mo).
#[ma_trace::covers("PERF.INDEX.02")]
#[test]
fn thousand_tracks_lookahead_bounded_plain() {
    const TRACKS: u32 = 1000;
    const SAMPLES: u32 = 4100;
    let mut spec = fmp4_spec(20, 10, true);
    spec.layout = Layout::MoovFirst;
    spec.tracks[1].samples.truncate(1);
    spec.tracks[1].samples[0].data = vec![0];
    with_audio_tracks(&mut spec, TRACKS);
    let mut bytes = build(&spec);
    // Chaque piste audio : un échantillon écrit, annoncé `SAMPLES` fois (taille constante 1).
    let stbl = |k: &[u8; 4]| {
        find_boxes(
            &bytes,
            &[*b"moov", *b"trak", *b"mdia", *b"minf", *b"stbl", *k],
        )
    };
    let (times, chunks, sizes) = (stbl(b"stts"), stbl(b"stsc"), stbl(b"stsz"));
    for t in 1..=TRACKS as usize {
        patch_u32(&mut bytes, times[t].0 + 16, SAMPLES);
        patch_u32(&mut bytes, chunks[t].0 + 20, SAMPLES);
        patch_u32(&mut bytes, sizes[t].0 + 12, 1);
        patch_u32(&mut bytes, sizes[t].0 + 16, SAMPLES);
    }
    // Octets des échantillons annoncés présents dans le fichier.
    let mut pad = BoxBuf::new(*b"free");
    pad.zeros(SAMPLES as usize + 16);
    bytes.extend(pad.finish());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plain.mp4");
    std::fs::write(&path, &bytes).unwrap();
    drop(bytes);
    let before = vm_hwm();
    let m = open_file(&path);
    wait_end(&*m).unwrap();
    let grown = vm_hwm().saturating_sub(before);
    assert!(grown < 200 << 20, "VmHWM +{} Mio", grown >> 20);
    assert_eq!(m.source(1).unwrap().len(), 20);
    let units = m.store().units(TRACKS + 1, 0..u64::MAX).unwrap();
    assert_eq!(units.len(), SAMPLES as usize);
}

/// Ruling 23, fMP4 : mille pistes non vidéo d'un `moof` de 4 100 échantillons chacune.
#[ma_trace::covers("PERF.INDEX.02")]
#[test]
fn thousand_tracks_lookahead_bounded_fragmented() {
    const TRACKS: u32 = 1000;
    const SAMPLES: u32 = 4100;
    let mut spec = fmp4_spec(20, 10, true);
    with_audio_tracks(&mut spec, TRACKS);
    let mut bytes = build(&spec);
    for id in 2..=TRACKS + 1 {
        let mut moof = BoxBuf::new(*b"moof");
        let mut mfhd = BoxBuf::full(*b"mfhd", 0, 0);
        mfhd.u32(id + 10);
        moof.child(mfhd);
        let mut traf = BoxBuf::new(*b"traf");
        let mut tfhd = BoxBuf::full(*b"tfhd", 0, 0x02_0038);
        tfhd.u32(id).u32(1024).u32(0).u32(0x0200_0000);
        traf.child(tfhd);
        let mut trun = BoxBuf::full(*b"trun", 0, 0x01);
        trun.u32(SAMPLES).i32(0);
        traf.child(trun);
        moof.child(traf);
        bytes.extend(moof.finish());
        let mut mdat = BoxBuf::new(*b"mdat");
        mdat.zeros(16);
        bytes.extend(mdat.finish());
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("frag.mp4");
    std::fs::write(&path, &bytes).unwrap();
    drop(bytes);
    let before = vm_hwm();
    let m = open_file(&path);
    wait_end(&*m).unwrap();
    let grown = vm_hwm().saturating_sub(before);
    assert!(grown < 200 << 20, "VmHWM +{} Mio", grown >> 20);
    let units = m.store().units(TRACKS + 1, 0..u64::MAX).unwrap();
    assert_eq!(units.len(), 20 + SAMPLES as usize);
}

/// Ruling 24 : 400 pistes vidéo en fMP4, un `moof` de 4 000 échantillons de 8 octets chacune :
/// seules les 16 premières sont indexées image par image (les suivantes sont listées sans index
/// d'images, `VideoOther`), constat `mp4-video-tracks-limit` (PERF.INDEX.02, 200 Mo).
#[ma_trace::covers("PERF.INDEX.02")]
#[test]
fn many_video_tracks_capped() {
    const TRACKS: u32 = 400;
    const SAMPLES: u32 = 4000;
    let mut spec = fmp4_spec(20, 10, false);
    let video = spec.tracks[0].clone();
    for id in 2..=TRACKS {
        let mut t = video.clone();
        t.track_id = id;
        spec.tracks.push(t);
    }
    let mut bytes = build(&spec);
    for id in 1..=TRACKS {
        let mut moof = BoxBuf::new(*b"moof");
        let mut mfhd = BoxBuf::full(*b"mfhd", 0, 0);
        mfhd.u32(id + 10);
        moof.child(mfhd);
        let mut traf = BoxBuf::new(*b"traf");
        // default-base-is-moof, durée, taille et drapeaux par défaut (synchro).
        let mut tfhd = BoxBuf::full(*b"tfhd", 0, 0x02_0038);
        tfhd.u32(id).u32(3600).u32(8).u32(0x0200_0000);
        traf.child(tfhd);
        let mut trun = BoxBuf::full(*b"trun", 0, 0x01);
        trun.u32(SAMPLES).i32(0);
        traf.child(trun);
        moof.child(traf);
        bytes.extend(moof.finish());
        let mut mdat = BoxBuf::new(*b"mdat");
        mdat.zeros(8 * SAMPLES as usize);
        bytes.extend(mdat.finish());
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("videos.mp4");
    std::fs::write(&path, &bytes).unwrap();
    drop(bytes);
    drop(spec);
    let before = vm_hwm();
    let m = open_file(&path);
    wait_end(&*m).unwrap();
    let grown = vm_hwm().saturating_sub(before);
    assert!(grown < 200 << 20, "VmHWM +{} Mio", grown >> 20);
    let videos: Vec<u32> = m.videos().iter().map(|v| v.id).collect();
    assert_eq!(videos, (1..=16).collect::<Vec<u32>>());
    assert!(m.source(1).unwrap().len() >= 20);
    let msgs = messages(&*m);
    let cap: Vec<_> = msgs
        .iter()
        .filter(|x| x.id == "mp4-video-tracks-limit")
        .collect();
    assert_eq!(cap.len(), 1);
    let param = |k: &str| {
        cap[0]
            .params
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.clone())
    };
    assert_eq!(param("tracks"), Some(ma_core::Param::UInt(400)));
    assert_eq!(param("limit"), Some(ma_core::Param::UInt(16)));
    // Les suivantes restent listées (unités sans index d'images).
    let rows = m.store().tracks().unwrap();
    assert!(rows.iter().any(|r| r.pid == 17));
    assert!(rows.iter().any(|r| r.pid == TRACKS));
}

/// Tâche 12 : les contrôles des fragments passent dans la passe d'indexation : un `tfdt`
/// décalé lève `mp4-tfdt-gap` (famille MP4, numéro de fragment, piste) ; une seule piste par
/// fragment sous la marque CMAF du fichier (`cmfc`), le fMP4 propre ne lève aucun message de
/// contrôle des fragments ; `fmp4_ref` non plus.
#[ma_trace::covers("MP4.CHECK.05")]
#[test]
fn fragment_checks_run_in_the_pass() {
    let dir = tempfile::tempdir().unwrap();
    let checks = |m: &dyn MediaFile| -> Vec<StoredMessage> {
        messages(m)
            .into_iter()
            .filter(|x| x.sub_family == "Fragments" || x.sub_family == "Cmaf")
            .collect()
    };
    let clean = indexed_bytes(&fmp4(100, 25, false), dir.path(), "clean.mp4");
    assert_eq!(checks(&*clean), Vec::new());
    assert_eq!(checks(&*indexed(&corpus_file("fmp4_ref"))), Vec::new());
    let mut bytes = fmp4(100, 25, false);
    for k in 2..4 {
        ma_testkit::bmff::shift_tfdt(&mut bytes, k, 900);
    }
    let m = indexed_bytes(&bytes, dir.path(), "gap.mp4");
    let found = checks(&*m);
    assert_eq!(found.len(), 1, "{found:#?}");
    let g = &found[0];
    assert_eq!(g.id, "mp4-tfdt-gap");
    assert_eq!(g.family, ma_core::Family::Mp4);
    assert_eq!(g.severity, ma_core::Severity::Error);
    let p = |n: &str| {
        g.params
            .iter()
            .find(|(k, _)| k == n)
            .map(|(_, v)| v.clone())
    };
    assert_eq!(p("fragment"), Some(ma_core::Param::UInt(3)));
    assert_eq!(p("track"), Some(ma_core::Param::UInt(1)));
    assert_eq!(p("delta"), Some(ma_core::Param::Int(900)));
    assert_eq!(
        p("box"),
        Some(ma_core::Param::Text("moof[2]/traf/tfdt".into()))
    );
}
