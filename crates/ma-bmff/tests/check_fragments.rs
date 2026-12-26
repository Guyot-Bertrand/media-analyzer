//! Contrôles des fragments (MP4.CHECK.05), contraintes CMAF (MP4.CHECK.06) et `emsg`
//! (MP4.CHECK.07) : chaque fMP4 fautif est construit par `ma_testkit::bmff` et lève exactement
//! son message (aucun constat de la lecture), avec son numéro de fragment ; le corpus propre
//! (`fmp4_ref`, `fmp4_emsg`, la variante `hls_cmaf`, le fragment seul `frag_lone`) n'en lève
//! aucun.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::assert_is_empty
)]

use std::sync::atomic::AtomicBool;

use ma_bmff::{
    Boundary, Finding, Fragment, FragmentChecker, FragmentReader, Limits, MESSAGES, Movie,
    SampleBudget, SubFamily, TFDT_TOLERANCE_TICKS, parse_movie, read_tree, sample_tables,
};
use ma_core::{Param, Severity};
use ma_testkit::bmff::{
    BoxBuf, DefaultsIn, EmsgSpec, FourCc, Layout, Mp4Spec, SampleEntrySpec, SampleSpec, TrackSpec,
    append_to_moov, build, emsg_box, find_boxes, insert_top, patch_u32, shift_tfdt, top_level,
};
use ma_testkit::{corpus_dir, corpus_file, ffmpeg_outputs};
use ma_trace::covers;

const CMAF_FTYP: (FourCc, [FourCc; 2]) = (*b"cmfc", [*b"iso6", *b"cmfc"]);

/// Piste de `n` échantillons de 40 octets, 512 ticks (timescale 12 800), synchrones selon
/// `sync`.
fn track(id: u32, handler: FourCc, n: usize, sync: impl Fn(usize) -> bool) -> TrackSpec {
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
                data: vec![(k as u8).wrapping_add(id as u8); 40],
                duration: 512,
                cts: 0,
                sync: sync(k),
                entry: 1,
            })
            .collect(),
        edits: Vec::new(),
        length_size: 4,
    }
}

/// Vidéo de 16 échantillons, synchrones tous les 4.
fn video() -> TrackSpec {
    track(1, *b"vide", 16, |k| k.is_multiple_of(4))
}

/// fMP4 de `tracks`, 4 échantillons par fragment, `tfdt` partout ; CMAF si `cmaf`.
fn spec(tracks: Vec<TrackSpec>, cmaf: bool, sidx: bool, styp: Option<Vec<FourCc>>) -> Mp4Spec {
    Mp4Spec {
        ftyp: Some(if cmaf {
            (CMAF_FTYP.0, CMAF_FTYP.1.to_vec())
        } else {
            (*b"iso6", vec![*b"iso6", *b"mp41"])
        }),
        movie_timescale: 1000,
        tracks,
        layout: Layout::Fragmented {
            samples_per_fragment: 4,
            sidx,
            styp,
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

fn open(bytes: &[u8]) -> Movie {
    let limits = Limits::default();
    let cancel = AtomicBool::new(false);
    let tree = read_tree(&bytes, 0..bytes.len() as u64, &limits, &cancel).unwrap();
    parse_movie(&bytes, &tree, &limits, &cancel).unwrap()
}

/// Constats de la lecture (coupes) et des contrôles.
struct Seen {
    read: Vec<Finding>,
    checks: Vec<Finding>,
}

/// Lit tous les fragments de `bytes` à partir de `from` et les contrôle : `at` donne la frontière
/// de chaque fragment, `declare` les rangs devant lesquels une discontinuité est déclarée.
fn run(
    bytes: &[u8],
    movie: Option<&Movie>,
    cmaf: bool,
    at: &dyn Fn(&Fragment) -> Boundary,
    declare: &[u32],
) -> Seen {
    let limits = Limits::default();
    let cancel = AtomicBool::new(false);
    let mut reader = FragmentReader::new(movie);
    let mut checker = FragmentChecker::new(movie, cmaf);
    let mut seen = Seen {
        read: Vec::new(),
        checks: Vec::new(),
    };
    let mut from = 0;
    while let Some(f) = reader
        .next(&bytes, from, bytes.len() as u64, &limits, &cancel)
        .unwrap()
    {
        if declare.contains(&f.index) {
            checker.declare();
        }
        seen.read.extend(f.findings.iter().cloned());
        seen.checks.extend(checker.see(&f, at(&f)));
        from = f.range.end;
    }
    if let Some(t) = reader.take_trailing() {
        seen.read.extend(t.findings.iter().cloned());
        seen.checks
            .extend(checker.see_trailing(&t, Boundary::default()));
    }
    seen.checks.extend(checker.finish());
    seen
}

/// Constats des contrôles d'un fichier (film lu, CMAF d'après ses marques), lecture sans coupe.
fn checks(bytes: &[u8]) -> Vec<Finding> {
    let movie = open(bytes);
    assert!(movie.findings.is_empty(), "{:#?}", movie.findings);
    let cmaf = movie.ftyp.as_ref().is_some_and(ma_bmff::Brands::is_cmaf);
    let s = run(bytes, Some(&movie), cmaf, &|_| Boundary::default(), &[]);
    assert!(s.read.is_empty(), "{:#?}", s.read);
    s.checks
}

fn ids(f: &[Finding]) -> Vec<&'static str> {
    f.iter().map(|f| f.def.id).collect()
}

/// Le seul constat de `bytes`, d'identifiant `id`, au fragment de numéro `fragment` (à partir
/// de 1).
fn only(bytes: &[u8], id: &str, fragment: u64) -> Finding {
    let f = checks(bytes);
    assert_eq!(ids(&f), vec![id], "{f:#?}");
    let f = f.into_iter().next().unwrap();
    assert_eq!(param(&f, "fragment"), &Param::UInt(fragment), "{f:#?}");
    assert_eq!(f.fragment, Some(fragment as u32 - 1));
    f
}

fn param<'a>(f: &'a Finding, name: &str) -> &'a Param {
    &f.params
        .iter()
        .find(|(n, _)| *n == name)
        .unwrap_or_else(|| panic!("paramètre {name} absent : {f:?}"))
        .1
}

fn be32(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap())
}

/// Offset de la `k`-ième boîte au chemin `path` (après l'en-tête, version et drapeaux compris
/// si `full`).
fn body(bytes: &[u8], path: &[FourCc], k: usize, full: bool) -> usize {
    find_boxes(bytes, path)[k].0 + 8 + if full { 4 } else { 0 }
}

/// Fin du `moof` de rang `k`.
fn moof_end(bytes: &[u8], k: usize) -> usize {
    let (o, _, size) = top_level(bytes)
        .into_iter()
        .filter(|b| &b.1 == b"moof")
        .nth(k)
        .unwrap();
    o + size
}

fn rename(bytes: &mut [u8], at: usize, kind: FourCc) {
    bytes[at + 4..at + 8].copy_from_slice(&kind);
}

fn emsg(scheme: &str, id: u32, data: &[u8], before: u32) -> EmsgSpec {
    EmsgSpec {
        version: 0,
        scheme: scheme.into(),
        value: "1".into(),
        timescale: 12_800,
        time: 0,
        duration: 0,
        id,
        data: data.to_vec(),
        before_fragment: before,
    }
}

// ------------------------------------------------------------------------- MP4.CHECK.05

#[test]
#[covers("MP4.CHECK.05")]
fn mfhd_not_increasing() {
    let mut bytes = build(&spec(vec![video()], false, false, None));
    assert!(checks(&bytes).is_empty());
    let at = body(&bytes, &[*b"moof", *b"mfhd"], 2, true);
    assert_eq!(be32(&bytes, at), 3);
    patch_u32(&mut bytes, at, 2);
    let f = only(&bytes, "mp4-mfhd-not-increasing", 3);
    assert_eq!(f.severity, Severity::Error);
    assert_eq!(f.sub, SubFamily::Fragments);
    assert_eq!(param(&f, "sequence"), &Param::UInt(2));
    assert_eq!(param(&f, "previous"), &Param::UInt(2));
    assert_eq!(f.path.to_string(), "moof[2]/mfhd");
}

/// fMP4 d'une vidéo dont les `tfdt` des fragments 2 et suivants sont décalés de `delta`.
fn shifted(delta: i64) -> Vec<u8> {
    let mut bytes = build(&spec(vec![video()], false, false, None));
    for k in 2..4 {
        shift_tfdt(&mut bytes, k, delta);
    }
    bytes
}

#[test]
#[covers("MP4.CHECK.05")]
fn tfdt_gap() {
    let f = only(&shifted(100), "mp4-tfdt-gap", 3);
    assert_eq!(f.severity, Severity::Error);
    assert_eq!(f.track, Some(1));
    assert_eq!(param(&f, "track"), &Param::UInt(1));
    assert_eq!(param(&f, "expected"), &Param::UInt(2 * 4 * 512));
    assert_eq!(param(&f, "found"), &Param::UInt(2 * 4 * 512 + 100));
    assert_eq!(param(&f, "delta"), &Param::Int(100));
    assert_eq!(f.path.to_string(), "moof[2]/traf/tfdt");
    assert_eq!(f.segment, None);
}

#[test]
#[covers("MP4.CHECK.05")]
fn tfdt_overlap() {
    let f = only(&shifted(-100), "mp4-tfdt-gap", 3);
    assert_eq!(param(&f, "delta"), &Param::Int(-100));
}

#[test]
#[covers("MP4.CHECK.05")]
fn tfdt_within_one_tick_ok() {
    assert_eq!(TFDT_TOLERANCE_TICKS, 1);
    assert!(checks(&shifted(1)).is_empty());
    assert!(checks(&shifted(-1)).is_empty());
    assert_eq!(ids(&checks(&shifted(2))), ["mp4-tfdt-gap"]);
}

#[test]
#[covers("MP4.CHECK.05")]
fn tfdt_gap_at_segment_start_without_declare_cites_segment() {
    let bytes = shifted(100);
    let movie = open(&bytes);
    // Chaque fragment est un segment de variante (numéro = rang + 10).
    let at = |f: &Fragment| Boundary {
        segment: Some(f.index + 10),
        segment_start: true,
    };
    let s = run(&bytes, Some(&movie), false, &at, &[]);
    assert_eq!(ids(&s.checks), ["mp4-tfdt-gap"]);
    assert_eq!(s.checks[0].segment, Some(12));
    assert_eq!(param(&s.checks[0], "fragment"), &Param::UInt(3));
}

#[test]
#[covers("MP4.CHECK.05")]
fn tfdt_gap_after_declare_not_reported() {
    let mut bytes = shifted(100);
    // Suite des `mfhd` réamorcée elle aussi.
    let at = body(&bytes, &[*b"moof", *b"mfhd"], 2, true);
    patch_u32(&mut bytes, at, 1);
    let movie = open(&bytes);
    let at = |f: &Fragment| Boundary {
        segment: Some(f.index),
        segment_start: true,
    };
    let s = run(&bytes, Some(&movie), false, &at, &[2]);
    assert!(s.checks.is_empty(), "{:#?}", s.checks);
    // Sans la déclaration : les deux défauts.
    let s = run(&bytes, Some(&movie), false, &at, &[]);
    assert_eq!(ids(&s.checks), ["mp4-mfhd-not-increasing", "mp4-tfdt-gap"]);
}

#[test]
#[covers("MP4.CHECK.05")]
fn trun_outside_mdat() {
    let mut bytes = build(&spec(vec![video()], false, false, None));
    // `data_offset` du `trun` du fragment 1 : dans le `moof` lui-même.
    let at = body(&bytes, &[*b"moof", *b"traf", *b"trun"], 1, true) + 4;
    patch_u32(&mut bytes, at, 8);
    let f = only(&bytes, "mp4-trun-outside-mdat", 2);
    assert_eq!(f.severity, Severity::Error);
    assert_eq!(f.track, Some(1));
    assert_eq!(param(&f, "track"), &Param::UInt(1));
    assert_eq!(param(&f, "count"), &Param::UInt(4));
    assert_eq!(f.path.to_string(), "moof[1]/traf/trun");
}

#[test]
#[covers("MP4.CHECK.05")]
fn tfhd_unknown_track() {
    let mut bytes = build(&spec(vec![video()], false, false, None));
    // Dernier fragment : piste 99, absente du `moov`.
    let at = body(&bytes, &[*b"moof", *b"traf", *b"tfhd"], 3, true);
    patch_u32(&mut bytes, at, 99);
    let f = only(&bytes, "mp4-tfhd-unknown-track", 4);
    assert_eq!(f.severity, Severity::Error);
    // Piste forgée : pas de piste de message (sourdine).
    assert_eq!(f.track, None);
    assert_eq!(param(&f, "track"), &Param::UInt(99));
    assert_eq!(f.path.to_string(), "moof[3]/traf/tfhd");
}

/// fMP4 d'une vidéo à un `sidx` par fragment ; `patch(bytes, ref)` modifie la référence du
/// `sidx` du fragment 1 (`ref` : offset de son 1er mot).
fn sidx_fault(sync: impl Fn(usize) -> bool, patch: impl Fn(&mut [u8], usize)) -> Vec<u8> {
    let mut bytes = build(&spec(vec![track(1, *b"vide", 16, sync)], false, true, None));
    let b = body(&bytes, &[*b"sidx"], 1, false);
    assert_eq!(bytes[b], 1, "sidx v1");
    patch(&mut bytes, b + 32);
    bytes
}

#[test]
#[covers("MP4.CHECK.05")]
fn sidx_size_mismatch() {
    assert!(checks(&sidx_fault(|k| k.is_multiple_of(4), |_, _| {})).is_empty());
    let bytes = sidx_fault(
        |k| k.is_multiple_of(4),
        |b, r| {
            let v = be32(b, r);
            patch_u32(b, r, v + 4);
        },
    );
    let f = only(&bytes, "mp4-sidx-mismatch", 2);
    assert_eq!(f.severity, Severity::Error);
    assert_eq!(param(&f, "field"), &Param::Text("size".into()));
    assert_eq!(param(&f, "reference"), &Param::UInt(1));
    assert_eq!(f.path.to_string(), "sidx[1]");
}

#[test]
#[covers("MP4.CHECK.05")]
fn sidx_duration_mismatch() {
    let bytes = sidx_fault(
        |k| k.is_multiple_of(4),
        |b, r| {
            let v = be32(b, r + 4);
            patch_u32(b, r + 4, v + 1);
        },
    );
    let f = only(&bytes, "mp4-sidx-mismatch", 2);
    assert_eq!(param(&f, "field"), &Param::Text("duration".into()));
}

#[test]
#[covers("MP4.CHECK.05")]
fn sidx_sap_mismatch() {
    // Fragment 1 : 1er échantillon non synchrone ; le `sidx` annonce un SAP de type 1.
    let sync = |k: usize| k.is_multiple_of(8);
    assert!(checks(&sidx_fault(sync, |_, _| {})).is_empty());
    let bytes = sidx_fault(sync, |b, r| patch_u32(b, r + 8, 0x9000_0000));
    let f = only(&bytes, "mp4-sidx-mismatch", 2);
    assert_eq!(param(&f, "field"), &Param::Text("sap".into()));
}

// ------------------------------------------------------------------------- MP4.CHECK.06

#[test]
#[covers("MP4.CHECK.06")]
fn cmaf_clean_construction() {
    assert!(checks(&build(&spec(vec![video()], true, true, None))).is_empty());
    let styp = Some(vec![*b"msdh", *b"cmfs"]);
    assert!(checks(&build(&spec(vec![video()], true, true, styp))).is_empty());
}

#[test]
#[covers("MP4.CHECK.06")]
fn cmaf_multiple_tracks() {
    // Piste 2 : seulement dans le 1er fragment.
    let audio = track(2, *b"soun", 4, |_| true);
    let f = only(
        &build(&spec(vec![video(), audio], true, false, None)),
        "mp4-cmaf-multiple-tracks",
        1,
    );
    assert_eq!(f.severity, Severity::Error);
    assert_eq!(f.sub, SubFamily::Cmaf);
    assert_eq!(param(&f, "count"), &Param::UInt(2));
}

#[test]
#[covers("MP4.CHECK.06")]
fn cmaf_multiple_fragments() {
    let styp = Some(vec![*b"msdh", *b"cmfs"]);
    let mut bytes = build(&spec(vec![video()], true, false, styp));
    // Fragment 1 sans `styp` : dans le segment du fragment 0.
    let (o, _) = find_boxes(&bytes, &[*b"styp"])[1];
    rename(&mut bytes, o, *b"free");
    let f = only(&bytes, "mp4-cmaf-multiple-fragments", 2);
    assert_eq!(f.sub, SubFamily::Cmaf);
    // Ruling 26 : plusieurs fragments par segment sont admis (ISO/IEC 23000-19) : description.
    assert_eq!(f.severity, Severity::Info);
}

#[test]
#[covers("MP4.CHECK.06")]
fn cmaf_not_sap() {
    // Fragment 2 : 1er échantillon (8) non synchrone ; un `styp` ouvre chaque segment.
    let v = track(1, *b"vide", 16, |k| k.is_multiple_of(4) && k != 8);
    let styp = Some(vec![*b"msdh", *b"cmfs"]);
    let f = only(
        &build(&spec(vec![v.clone()], true, false, styp)),
        "mp4-cmaf-not-sap",
        3,
    );
    // Sans `styp` ni variante : un `moof` sans point d'accès est un morceau du segment ouvert
    // par le précédent (Ruling 27) ; décrit, pas fautif.
    let g = only(
        &build(&spec(vec![v], true, false, None)),
        "mp4-cmaf-multiple-fragments",
        3,
    );
    assert_eq!(g.severity, Severity::Info);
    assert_eq!(f.track, Some(1));
    assert_eq!(param(&f, "track"), &Param::UInt(1));
}

#[test]
#[covers("MP4.CHECK.06")]
fn cmaf_tfdt_missing() {
    let mut bytes = build(&spec(vec![video()], true, false, None));
    let (o, _) = find_boxes(&bytes, &[*b"moof", *b"traf", *b"tfdt"])[1];
    rename(&mut bytes, o, *b"free");
    let f = only(&bytes, "mp4-cmaf-tfdt-missing", 2);
    assert_eq!(param(&f, "track"), &Param::UInt(1));
}

#[test]
#[covers("MP4.CHECK.06")]
fn cmaf_init_has_samples() {
    let mut s = spec(vec![video()], true, false, None);
    s.layout = Layout::MoovFirst;
    let mut bytes = build(&s);
    let mut trex_box = BoxBuf::full(*b"trex", 0, 0);
    trex_box.u32(1).u32(1).u32(0).u32(0).u32(0);
    let mut mvex = BoxBuf::new(*b"mvex");
    mvex.child(trex_box);
    append_to_moov(&mut bytes, &mvex.finish());
    let limits = Limits::default();
    let cancel = AtomicBool::new(false);
    let tree = read_tree(&bytes, 0..bytes.len() as u64, &limits, &cancel).unwrap();
    let movie = parse_movie(&bytes, &tree, &limits, &cancel).unwrap();
    let budget = SampleBudget::new(&limits);
    let tables = sample_tables(&bytes, &tree, &movie.tracks[0], &limits, &budget, &cancel).unwrap();
    for (cmaf, want) in [(true, vec!["mp4-cmaf-init-has-samples"]), (false, vec![])] {
        let mut c = FragmentChecker::new(Some(&movie), cmaf);
        let f = c.init_samples(&tree, &[(1, &tables)]);
        assert_eq!(ids(&f), want);
        if let Some(f) = f.first() {
            assert_eq!(f.sub, SubFamily::Cmaf);
            assert_eq!(param(f, "track"), &Param::UInt(1));
            assert_eq!(param(f, "count"), &Param::UInt(16));
            assert_eq!(f.path.to_string(), "moov/trak");
        }
    }
    // Fragment seul : sans film, rien à dire.
    let mut c = FragmentChecker::new(None, true);
    assert!(c.init_samples(&tree, &[(1, &tables)]).is_empty());
}

#[test]
#[covers("MP4.CHECK.06")]
fn cmaf_checks_off_without_brand() {
    // Deux pistes par fragment, un `tfdt` absent, un fragment sans SAP : rien hors CMAF.
    let v = track(1, *b"vide", 16, |k| k.is_multiple_of(4) && k != 8);
    let audio = track(2, *b"soun", 4, |_| true);
    let mut bytes = build(&spec(vec![v, audio], false, false, None));
    let (o, _) = find_boxes(&bytes, &[*b"moof", *b"traf", *b"tfdt"])[2];
    rename(&mut bytes, o, *b"free");
    assert!(checks(&bytes).is_empty());
}

/// Fichiers de la variante `v` de `hls_cmaf` : init, segments.
fn cmaf_variant(v: u32) -> (Vec<u8>, Vec<Vec<u8>>) {
    let dir = corpus_dir().join("hls_cmaf").join(format!("v{v}"));
    let init = std::fs::read(dir.join(format!("init_{v}.mp4"))).unwrap();
    let segs = (0..5)
        .map(|k| std::fs::read(dir.join(format!("seg{k}.m4s"))).unwrap())
        .collect();
    (init, segs)
}

#[test]
#[covers("MP4.CHECK.06")]
fn clean_cmaf_variant_no_message() {
    for v in 0..2 {
        let (init, segs) = cmaf_variant(v);
        let movie = open(&init);
        assert!(movie.ftyp.as_ref().unwrap().is_cmaf());
        // Ressource segmentée : segments bout à bout (octets virtuels).
        let starts: Vec<u64> = segs
            .iter()
            .scan(0u64, |at, s| {
                let start = *at;
                *at += s.len() as u64;
                Some(start)
            })
            .collect();
        let bytes: Vec<u8> = segs.concat();
        let at = |f: &Fragment| {
            let k = starts.partition_point(|&s| s <= f.range.start) - 1;
            Boundary {
                segment: Some(k as u32),
                segment_start: starts[k] == f.range.start,
            }
        };
        let s = run(&bytes, Some(&movie), true, &at, &[]);
        assert!(s.read.is_empty(), "{:#?}", s.read);
        assert!(s.checks.is_empty(), "variante {v} : {:#?}", s.checks);
    }
}

// ------------------------------------------------------------------------- MP4.CHECK.07

fn with_emsg(e: Vec<EmsgSpec>, cmaf: bool) -> Vec<u8> {
    let mut s = spec(vec![video()], cmaf, false, None);
    s.emsg = e;
    build(&s)
}

#[test]
#[covers("MP4.CHECK.07")]
fn emsg_clean_construction() {
    let e = vec![
        emsg("urn:a", 1, &[1, 2], 1),
        emsg("urn:a", 1, &[1, 2], 2),
        emsg("urn:a", 2, &[3], 2),
    ];
    assert!(checks(&with_emsg(e.clone(), false)).is_empty());
    assert!(checks(&with_emsg(e, true)).is_empty());
}

#[test]
#[covers("MP4.CHECK.07")]
fn emsg_version_unknown() {
    let mut bytes = with_emsg(vec![emsg("urn:a", 1, &[1], 2)], false);
    let (o, _) = find_boxes(&bytes, &[*b"emsg"])[0];
    bytes[o + 8] = 2;
    let f = only(&bytes, "mp4-emsg-version-unknown", 3);
    assert_eq!(f.severity, Severity::Warning);
    assert_eq!(f.sub, SubFamily::Fragments);
    assert_eq!(param(&f, "version"), &Param::UInt(2));
    assert_eq!(f.path.to_string(), "emsg");
}

#[test]
#[covers("MP4.CHECK.07")]
fn emsg_scheme_empty() {
    let f = only(
        &with_emsg(vec![emsg("", 1, &[1], 1)], false),
        "mp4-emsg-scheme-empty",
        2,
    );
    assert_eq!(f.severity, Severity::Error);
}

#[test]
#[covers("MP4.CHECK.07")]
fn emsg_timescale_zero() {
    let mut e = emsg("urn:a", 1, &[1], 1);
    e.timescale = 0;
    let f = only(&with_emsg(vec![e], false), "mp4-emsg-timescale-zero", 2);
    assert_eq!(f.severity, Severity::Error);
}

/// `emsg` inséré entre le `moof` du fragment 1 et son `mdat`.
fn emsg_after_moof(cmaf: bool) -> Vec<u8> {
    let mut bytes = build(&spec(vec![video()], cmaf, false, None));
    let at = moof_end(&bytes, 1);
    insert_top(&mut bytes, at, &emsg_box(&emsg("urn:a", 1, &[1], 0)));
    bytes
}

#[test]
#[covers("MP4.CHECK.07")]
fn emsg_after_moof_outside_cmaf() {
    let f = only(&emsg_after_moof(false), "mp4-emsg-misplaced", 2);
    assert_eq!(f.severity, Severity::Error);
    assert_eq!(f.sub, SubFamily::Fragments);
    assert_eq!(f.path.to_string(), "emsg");
}

#[test]
#[covers("MP4.CHECK.06", "MP4.CHECK.07")]
fn emsg_after_moof_in_cmaf_one_message() {
    let f = only(&emsg_after_moof(true), "mp4-cmaf-emsg-after-moof", 2);
    assert_eq!(f.severity, Severity::Error);
    assert_eq!(f.sub, SubFamily::Cmaf);
}

#[test]
#[covers("MP4.CHECK.07")]
fn emsg_after_last_fragment_misplaced() {
    // Dans un segment (`styp`) : un `emsg` qui traîne après le `mdat` suit le `moof`.
    let styp = Some(vec![*b"msdh", *b"msix"]);
    let mut bytes = build(&spec(vec![video()], false, false, styp));
    let n = bytes.len();
    insert_top(&mut bytes, n, &emsg_box(&emsg("urn:a", 1, &[1], 0)));
    let f = only(&bytes, "mp4-emsg-misplaced", 4);
    assert_eq!(f.path.to_string(), "emsg");
    // Sans `styp`, chaque `moof` est son propre segment : rien à dire.
    let mut bytes = build(&spec(vec![video()], false, false, None));
    let n = bytes.len();
    insert_top(&mut bytes, n, &emsg_box(&emsg("urn:a", 1, &[1], 0)));
    assert!(checks(&bytes).is_empty());
}

#[test]
#[covers("MP4.CHECK.07")]
fn emsg_conflicting_data() {
    let e = vec![emsg("urn:a", 7, &[1, 2], 1), emsg("urn:a", 7, &[1, 3], 2)];
    let f = only(&with_emsg(e, false), "mp4-emsg-conflict", 3);
    assert_eq!(f.severity, Severity::Error);
    assert_eq!(param(&f, "id"), &Param::UInt(7));
    assert_eq!(f.path.to_string(), "emsg[1]");
}

// ------------------------------------------------------------------------- corpus

#[test]
fn lone_fragment_checks_without_movie() {
    let bytes = std::fs::read(corpus_file("frag_lone")).unwrap();
    let s = run(&bytes, None, true, &|_| Boundary::default(), &[]);
    assert!(s.read.is_empty(), "{:#?}", s.read);
    assert!(s.checks.is_empty(), "{:#?}", s.checks);
    // Piste inconnue, suite des `tfdt` : jamais sans film.
    let mut bytes = bytes;
    let at = body(&bytes, &[*b"moof", *b"traf", *b"tfhd"], 0, true);
    patch_u32(&mut bytes, at, 99);
    let s = run(&bytes, None, true, &|_| Boundary::default(), &[]);
    assert!(s.checks.is_empty(), "{:#?}", s.checks);
}

#[test]
fn clean_fmp4_no_message() {
    for name in ["fmp4_ref", "fmp4_emsg"] {
        let bytes = std::fs::read(corpus_file(name)).unwrap();
        let f = checks(&bytes);
        assert!(f.is_empty(), "{name} : {f:#?}");
    }
}

#[test]
fn messages_in_catalogs() {
    let locales = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
    let issues = ma_testkit::check_catalog(MESSAGES, &locales);
    assert!(issues.is_empty(), "{issues:#?}");
}

// ------------------------------------------------------------------------- bornes

/// Fragment vide (sans `traf`) de rang `index`, `moof` à `100 × (index + 1)`.
fn bare(index: u32) -> Fragment {
    let at = 100 * u64::from(index + 1);
    Fragment {
        index,
        range: at - 50..at + 50,
        moof_offset: at,
        sequence: Some(index + 1),
        styp: None,
        sidx: Vec::new(),
        emsg: Vec::new(),
        trafs: Vec::new(),
        mdat: None,
        findings: Vec::new(),
        faults: Vec::new(),
    }
}

#[test]
fn pending_sidx_bounded() {
    // `sidx` dont l'unique référence vise loin devant : jamais close.
    let far = |k: u32| ma_bmff::Sidx {
        offset: 60,
        end: 70,
        reference_id: 1,
        timescale: 1000,
        earliest_pt: 0,
        first_offset: 1 << 40,
        refs: vec![ma_bmff::SidxRef {
            is_sidx: false,
            size: 10 + k,
            duration: 1,
            starts_with_sap: true,
            sap_type: 1,
            sap_delta: 0,
        }],
    };
    let mut c = FragmentChecker::new(None, false);
    let mut out = Vec::new();
    for k in 0..4 {
        let mut f = bare(k);
        f.sidx = (0..200).map(far).collect();
        out.extend(c.see(&f, Boundary::default()));
    }
    out.extend(c.finish());
    assert_eq!(ids(&out), ["mp4-count-limit"], "{out:#?}");
    assert_eq!(out[0].severity, Severity::Warning);
    assert_eq!(
        param(&out[0], "limit"),
        &Param::UInt(ma_bmff::MAX_ACTIVE_SIDX as u64)
    );
}

#[test]
fn emsg_events_bounded() {
    let mut c = FragmentChecker::new(None, false);
    let mut out = Vec::new();
    let per = 1024u32;
    let n = (ma_bmff::MAX_EMSG_EVENTS as u32).div_ceil(per) + 1;
    for k in 0..n {
        let mut f = bare(k);
        f.emsg = (0..per)
            .map(|i| ma_bmff::Emsg {
                offset: f.moof_offset - 10,
                size: 0,
                version: 0,
                scheme: "urn:a".into(),
                value: String::new(),
                timescale: 1000,
                time: ma_bmff::EmsgTime::Delta(0),
                duration: 0,
                id: k * per + i,
                data: Vec::new(),
                data_len: 0,
            })
            .collect();
        out.extend(c.see(&f, Boundary::default()));
    }
    assert_eq!(ids(&out), ["mp4-count-limit"]);
    assert_eq!(param(&out[0], "kind"), &Param::Text("emsg-events".into()));
}

// ------------------------------------------------------------------------- sorties de FFmpeg 6.1
//
// Revue de la Tâche 12 (Ruling 27) : sorties réelles des muxeurs `dash` et `mp4`, produites à
// partir de `mp4_h264_aac` sans réencodage, dans un dossier temporaire supprimé aussitôt.

/// Sorties de `ffmpeg -i mp4_h264_aac <args>` (`-c copy`, sortie déterministe).
fn remux(args: &[&str]) -> Vec<(String, Vec<u8>)> {
    let src = corpus_file("mp4_h264_aac");
    let mut all = vec![
        "-i",
        src.to_str().unwrap(),
        "-c",
        "copy",
        "-fflags",
        "+bitexact",
    ];
    all.extend_from_slice(args);
    ffmpeg_outputs(&all)
}

fn output<'a>(outs: &'a [(String, Vec<u8>)], name: &str) -> &'a [u8] {
    &outs
        .iter()
        .find(|(n, _)| n == name)
        .unwrap_or_else(|| {
            panic!(
                "{name} absent : {:?}",
                outs.iter().map(|o| &o.0).collect::<Vec<_>>()
            )
        })
        .1
}

/// Constats d'avertissement ou d'erreur.
fn faults(f: &[Finding]) -> Vec<&Finding> {
    f.iter().filter(|f| f.severity != Severity::Info).collect()
}

#[test]
#[covers("MP4.CHECK.05")]
fn sidx_duration_dash_single_file_audio_ok() {
    // DASH SegmentBase : `sidx` par segment, durée en temps du média (liste d'édition à 1 024
    // ignorée), alors que le muxeur `mp4` (`fmp4_ref`) la borne par la liste d'édition.
    let outs = remux(&[
        "-map",
        "0:a",
        "-f",
        "dash",
        "-single_file",
        "1",
        "-seg_duration",
        "2",
        "out.mpd",
    ]);
    let bytes = output(&outs, "out-stream0.mp4");
    assert!(top_level(bytes).iter().filter(|b| &b.1 == b"sidx").count() > 1);
    let f = checks(bytes);
    assert!(f.is_empty(), "{f:#?}");
}

#[test]
#[covers("MP4.CHECK.06")]
fn cmaf_chunked_track_file_no_fault() {
    // Fichier de piste CMAF sans `styp`, `moof` de 200 ms (GOP d'une seconde) : les `moof`
    // sans SAP en tête sont des morceaux du fragment ouvert par le précédent (Ruling 27, I2a).
    let outs = remux(&[
        "-map",
        "0:v",
        "-movflags",
        "+empty_moov+default_base_moof+cmaf",
        "-frag_duration",
        "200000",
        "-f",
        "mp4",
        "chunks.mp4",
    ]);
    let bytes = output(&outs, "chunks.mp4");
    let f = checks(bytes);
    assert!(faults(&f).is_empty(), "{f:#?}");
    // Un `moof` d'image-clé ouvre un segment ; les morceaux sont décrits (information).
    assert!(f.iter().all(|f| f.def.id == "mp4-cmaf-multiple-fragments"));
    assert!(!f.is_empty());
}

#[test]
#[covers("MP4.CHECK.06")]
fn cmaf_ldash_chunked_segments_no_fault() {
    // Segments LL-DASH à morceaux, init marqué `cmfc` (Ruling 26, I2b).
    let outs = remux(&[
        "-map",
        "0:v",
        "-f",
        "dash",
        "-ldash",
        "1",
        "-streaming",
        "1",
        "-seg_duration",
        "2",
        "-frag_type",
        "duration",
        "-frag_duration",
        "0.2",
        "-use_template",
        "1",
        "-use_timeline",
        "0",
        "out.mpd",
    ]);
    let mut init = output(&outs, "init-stream0.m4s").to_vec();
    ma_testkit::bmff::set_compatible_brand(&mut init, &[*b"ftyp"], 2, *b"cmfc");
    let movie = open(&init);
    assert!(movie.ftyp.as_ref().unwrap().is_cmaf());
    let segs: Vec<&[u8]> = outs
        .iter()
        .filter(|(n, _)| n.starts_with("chunk-stream0-"))
        .map(|(_, b)| b.as_slice())
        .collect();
    assert_eq!(segs.len(), 5);
    let starts: Vec<u64> = segs
        .iter()
        .scan(0u64, |at, s| {
            let start = *at;
            *at += s.len() as u64;
            Some(start)
        })
        .collect();
    let bytes = segs.concat();
    let at = |f: &Fragment| {
        let k = starts.partition_point(|&s| s <= f.range.start) - 1;
        Boundary {
            segment: Some(k as u32),
            segment_start: starts[k] == f.range.start,
        }
    };
    let s = run(&bytes, Some(&movie), true, &at, &[]);
    assert!(s.read.is_empty(), "{:#?}", s.read);
    assert!(faults(&s.checks).is_empty(), "{:#?}", s.checks);
    // Une description par segment.
    assert_eq!(s.checks.len(), 5, "{:#?}", s.checks);
}

#[test]
fn pending_sidx_capacity_bounded() {
    // Revue de sécurité : 65 534 références nulles (closes aussitôt) et une lointaine ; la file
    // garde sa capacité tant que la lointaine attend : elle compte jusqu'à sa libération.
    let mut refs = vec![
        ma_bmff::SidxRef {
            is_sidx: false,
            size: 0,
            duration: 0,
            starts_with_sap: false,
            sap_type: 0,
            sap_delta: 0,
        };
        65_534
    ];
    refs.push(ma_bmff::SidxRef {
        is_sidx: false,
        size: 1 << 30,
        duration: 0,
        starts_with_sap: false,
        sap_type: 0,
        sap_delta: 0,
    });
    let mut c = FragmentChecker::new(None, false);
    let mut out = Vec::new();
    for k in 0..4 {
        let mut f = bare(k);
        f.sidx = vec![ma_bmff::Sidx {
            offset: f.moof_offset - 40,
            end: f.moof_offset - 30,
            reference_id: 1,
            timescale: 1000,
            earliest_pt: 0,
            first_offset: 0,
            refs: refs.clone(),
        }];
        out.extend(c.see(&f, Boundary::default()));
    }
    out.extend(c.finish());
    assert_eq!(
        ids(&out),
        ["mp4-sidx-mismatch", "mp4-sidx-mismatch", "mp4-count-limit"],
        "{out:#?}"
    );
    assert_eq!(
        param(&out[2], "limit"),
        &Param::UInt(ma_bmff::MAX_PENDING_REFS as u64)
    );
}

fn event(f: &Fragment, id: u32, data: u8) -> ma_bmff::Emsg {
    ma_bmff::Emsg {
        offset: f.moof_offset - 10,
        size: 0,
        version: 0,
        scheme: "urn:a".into(),
        value: String::new(),
        timescale: 1000,
        time: ma_bmff::EmsgTime::Delta(0),
        duration: 0,
        id,
        data: vec![data],
        data_len: 1,
    }
}

#[test]
#[covers("MP4.CHECK.07")]
fn declare_forgets_emsg_events() {
    // Nouvelle période : un même `id` peut porter d'autres données (SCTE-35, direct relancé).
    let mut c = FragmentChecker::new(None, false);
    let mut f0 = bare(0);
    f0.emsg = vec![event(&f0, 7, 1)];
    assert!(c.see(&f0, Boundary::default()).is_empty());
    c.declare();
    let mut f1 = bare(1);
    f1.emsg = vec![event(&f1, 7, 2)];
    assert!(c.see(&f1, Boundary::default()).is_empty());
    let mut f2 = bare(2);
    f2.emsg = vec![event(&f2, 7, 3)];
    assert_eq!(ids(&c.see(&f2, Boundary::default())), ["mp4-emsg-conflict"]);
}

#[test]
#[covers("MP4.CHECK.05")]
fn sidx_finding_cites_the_segment_of_its_reference() {
    // Taille fausse de la référence du fragment 1, vue au fragment 2 : segment du fragment 1.
    let bytes = sidx_fault(
        |k| k.is_multiple_of(4),
        |b, r| {
            let v = be32(b, r);
            patch_u32(b, r, v + 4);
        },
    );
    let movie = open(&bytes);
    let at = |f: &Fragment| Boundary {
        segment: Some(f.index + 10),
        segment_start: true,
    };
    let s = run(&bytes, Some(&movie), false, &at, &[]);
    assert_eq!(ids(&s.checks), ["mp4-sidx-mismatch"]);
    assert_eq!(s.checks[0].segment, Some(11));
}

#[test]
#[covers("MP4.CHECK.05")]
fn tracks_beyond_the_limit_are_not_unknown() {
    // Pistes au-delà de `Limits::max_tracks` : absentes du film par une limite (Ruling 13), pas
    // par une faute ; aucun `mp4-tfhd-unknown-track`.
    let bytes = build(&spec(
        vec![video(), track(2, *b"soun", 16, |_| true)],
        false,
        false,
        None,
    ));
    let limits = Limits {
        max_tracks: 1,
        ..Limits::default()
    };
    let cancel = AtomicBool::new(false);
    let tree = read_tree(&bytes, 0..bytes.len() as u64, &limits, &cancel).unwrap();
    let movie = parse_movie(&bytes, &tree, &limits, &cancel).unwrap();
    assert_eq!(movie.tracks.len(), 1);
    let s = run(&bytes, Some(&movie), false, &|_| Boundary::default(), &[]);
    assert!(s.checks.is_empty(), "{:#?}", s.checks);
}
