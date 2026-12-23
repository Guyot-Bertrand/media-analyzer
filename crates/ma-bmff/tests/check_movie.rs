//! Contrôles de conformité d'un film (`check_movie`) : structure des boîtes (MP4.CHECK.02),
//! tables d'échantillons (MP4.CHECK.03), liste d'édition (MP4.CHECK.04). Chaque fichier fautif
//! est construit par `ma_testkit::bmff` et lève exactement son message (aucun autre constat de
//! la lecture ni des contrôles), avec sa piste et son échantillon ; le corpus propre n'en lève
//! aucun.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::assert_is_empty
)]

use std::path::Path;
use std::sync::atomic::AtomicBool;

use ma_bmff::{
    Finding, Limits, MESSAGES, SampleBudget, SubFamily, check_movie, parse_movie, read_tree,
    sample_tables,
};
use ma_core::{Param, Severity};
use ma_testkit::bmff::{
    BoxBuf, EditSpec, FourCc, Layout, Mp4Spec, SampleEntrySpec, SampleSpec, TrackSpec, aac_esds,
    append_to_moov, build, find_boxes, patch_u32,
};
use ma_testkit::corpus_file;
use ma_trace::covers;

/// Tous les constats d'un fichier : arbre, film, tables, contrôles.
fn findings_with(bytes: &[u8], limits: &Limits) -> Vec<Finding> {
    let cancel = AtomicBool::new(false);
    let tree = read_tree(&bytes, 0..bytes.len() as u64, limits, &cancel).unwrap();
    let movie = parse_movie(&bytes, &tree, limits, &cancel).unwrap();
    let mut out = tree.findings.clone();
    out.extend(movie.findings.iter().cloned());
    let mut budget = SampleBudget::new(limits);
    let mut tables = Vec::new();
    for t in &movie.tracks {
        let tb = sample_tables(&bytes, &tree, t, limits, &budget, &cancel).unwrap();
        budget.consume(tb.bound());
        out.extend(tb.findings.iter().cloned());
        tables.push((t.track_id, tb));
    }
    let pairs: Vec<(u32, &ma_bmff::SampleTables)> = tables.iter().map(|(id, t)| (*id, t)).collect();
    out.extend(check_movie(&bytes, &tree, &movie, &pairs, &cancel).unwrap());
    out
}

fn findings(bytes: &[u8]) -> Vec<Finding> {
    findings_with(bytes, &Limits::default())
}

fn ids(f: &[Finding]) -> Vec<&'static str> {
    f.iter().map(|f| f.def.id).collect()
}

/// Le seul constat de `bytes`, d'identifiant `id`.
fn only(bytes: &[u8], id: &str) -> Finding {
    let f = findings(bytes);
    assert_eq!(ids(&f), vec![id], "{f:#?}");
    f.into_iter().next().unwrap()
}

fn param<'a>(f: &'a Finding, name: &str) -> &'a Param {
    &f.params
        .iter()
        .find(|(n, _)| *n == name)
        .unwrap_or_else(|| panic!("paramètre {name} absent : {f:?}"))
        .1
}

const STBL: [FourCc; 5] = [*b"moov", *b"trak", *b"mdia", *b"minf", *b"stbl"];

fn stbl_path(kind: FourCc) -> Vec<FourCc> {
    let mut p = STBL.to_vec();
    p.push(kind);
    p
}

/// Offset de la charge (après version et drapeaux pour une boîte complète, `full`) de la
/// `index`-ième boîte au chemin `path`.
fn body(bytes: &[u8], path: &[FourCc], index: usize, full: bool) -> usize {
    let (o, _) = find_boxes(bytes, path)[index];
    o + 8 + if full { 4 } else { 0 }
}

/// Change le type de la `index`-ième boîte au chemin `path` en `free` (boîte retirée).
fn remove(bytes: &mut [u8], path: &[FourCc], index: usize) {
    let (o, _) = find_boxes(bytes, path)[index];
    bytes[o + 4..o + 8].copy_from_slice(b"free");
}

fn be32(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap())
}

/// Vidéo de `n` échantillons de `size` octets, 512 ticks (timescale 12 800), décalage de
/// composition `cts(k)`, synchrones 1 et 9.
fn video(n: usize, size: usize, cts: impl Fn(usize) -> i32, edits: Vec<EditSpec>) -> TrackSpec {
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
        samples: (0..n)
            .map(|k| SampleSpec {
                data: vec![k as u8; size],
                duration: 512,
                cts: cts(k),
                sync: k % 8 == 0,
                entry: 1,
            })
            .collect(),
        edits,
        length_size: 4,
    }
}

fn audio() -> TrackSpec {
    TrackSpec {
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
                data: vec![0xA5; 20],
                duration: 1024,
                cts: 0,
                sync: true,
                entry: 1,
            };
            24
        ],
        edits: Vec::new(),
        length_size: 0,
    }
}

fn file(tracks: Vec<TrackSpec>) -> Vec<u8> {
    build(&Mp4Spec {
        ftyp: Some((*b"isom", vec![*b"isom", *b"mp41"])),
        movie_timescale: 1000,
        tracks,
        layout: Layout::MoovFirst,
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh: Vec::new(),
    })
}

/// Fichier propre : vidéo (16 échantillons de 50 octets, décalage constant 1 024) et audio.
fn base() -> Vec<u8> {
    file(vec![video(16, 50, |_| 1024, Vec::new()), audio()])
}

fn edit(duration: u64, media_time: i64, rate: i32) -> EditSpec {
    EditSpec {
        duration,
        media_time,
        rate,
    }
}

#[test]
fn base_is_clean() {
    assert!(findings(&base()).is_empty(), "{:#?}", findings(&base()));
}

// ------------------------------------------------------------------------- MP4.CHECK.02

/// Retire la 1re boîte au chemin `path` : un seul constat `mp4-box-missing`, du type `kind`,
/// dans le parent `parent` (chemin du constat : le parent).
fn assert_missing(path: &[FourCc], parent: &str) {
    let mut b = base();
    remove(&mut b, path, 0);
    let f = only(&b, "mp4-box-missing");
    let kind = String::from_utf8(path.last().unwrap().to_vec()).unwrap();
    assert_eq!(param(&f, "kind"), &Param::Text(kind));
    assert_eq!(param(&f, "parent"), &Param::Text(parent.to_owned()));
    assert_eq!(f.severity, Severity::Error);
    assert_eq!(f.sub, SubFamily::Structure);
    if parent == "top" {
        assert!(f.path.0.is_empty());
    } else {
        assert_eq!(f.path.to_string(), parent);
    }
}

#[test]
#[covers("MP4.CHECK.02")]
fn missing_mandatory_box_ftyp() {
    assert_missing(&[*b"ftyp"], "top");
}

#[test]
#[covers("MP4.CHECK.02")]
fn missing_mandatory_box_moov() {
    // `ftyp` + `mdat` sans `moof` : `moov` absent (avec un `moof`, ce serait un fragment seul).
    assert_missing(&[*b"moov"], "top");
}

#[test]
#[covers("MP4.CHECK.02")]
fn missing_mandatory_box_mvhd() {
    assert_missing(&[*b"moov", *b"mvhd"], "moov");
}

#[test]
#[covers("MP4.CHECK.02")]
fn missing_mandatory_box_trak() {
    let mut b = base();
    remove(&mut b, &[*b"moov", *b"trak"], 1);
    remove(&mut b, &[*b"moov", *b"trak"], 0);
    let f = only(&b, "mp4-box-missing");
    assert_eq!(param(&f, "kind"), &Param::Text("trak".into()));
    assert_eq!(f.path.to_string(), "moov");
}

#[test]
#[covers("MP4.CHECK.02")]
fn missing_mandatory_box_tkhd() {
    assert_missing(&[*b"moov", *b"trak", *b"tkhd"], "moov/trak");
}

#[test]
#[covers("MP4.CHECK.02")]
fn missing_mandatory_box_mdia() {
    assert_missing(&[*b"moov", *b"trak", *b"mdia"], "moov/trak");
}

#[test]
#[covers("MP4.CHECK.02")]
fn missing_mandatory_box_mdhd() {
    assert_missing(&[*b"moov", *b"trak", *b"mdia", *b"mdhd"], "moov/trak/mdia");
}

#[test]
#[covers("MP4.CHECK.02")]
fn missing_mandatory_box_hdlr() {
    assert_missing(&[*b"moov", *b"trak", *b"mdia", *b"hdlr"], "moov/trak/mdia");
}

#[test]
#[covers("MP4.CHECK.02")]
fn missing_mandatory_box_minf() {
    assert_missing(&[*b"moov", *b"trak", *b"mdia", *b"minf"], "moov/trak/mdia");
}

#[test]
#[covers("MP4.CHECK.02")]
fn missing_mandatory_box_stbl() {
    assert_missing(&STBL, "moov/trak/mdia/minf");
}

#[test]
#[covers("MP4.CHECK.02")]
fn missing_mandatory_box_stsd() {
    assert_missing(&stbl_path(*b"stsd"), "moov/trak/mdia/minf/stbl");
}

#[test]
#[covers("MP4.CHECK.02")]
fn missing_mandatory_box_stts() {
    assert_missing(&stbl_path(*b"stts"), "moov/trak/mdia/minf/stbl");
}

#[test]
#[covers("MP4.CHECK.02")]
fn missing_mandatory_box_stsc() {
    assert_missing(&stbl_path(*b"stsc"), "moov/trak/mdia/minf/stbl");
}

#[test]
#[covers("MP4.CHECK.02")]
fn missing_mandatory_box_stsz() {
    assert_missing(&stbl_path(*b"stsz"), "moov/trak/mdia/minf/stbl");
}

#[test]
#[covers("MP4.CHECK.02")]
fn missing_mandatory_box_stco() {
    assert_missing(&stbl_path(*b"stco"), "moov/trak/mdia/minf/stbl");
}

#[test]
#[covers("MP4.CHECK.02")]
fn ftyp_absent_in_mov_is_fine() {
    let bytes = std::fs::read(corpus_file("mov_noftyp")).unwrap();
    assert!(findings(&bytes).is_empty(), "{:#?}", findings(&bytes));
}

#[test]
#[covers("MP4.CHECK.02")]
fn duplicate_mvhd() {
    let mut b = base();
    let (o, size) = find_boxes(&b, &[*b"moov", *b"mvhd"])[0];
    let mvhd = b[o..o + size].to_vec();
    append_to_moov(&mut b, &mvhd);
    let f = only(&b, "mp4-box-duplicate");
    assert_eq!(param(&f, "kind"), &Param::Text("mvhd".into()));
    assert_eq!(param(&f, "count"), &Param::UInt(1));
    assert_eq!(f.path.to_string(), "moov/mvhd[1]");
    assert_eq!(f.severity, Severity::Error);
}

/// Fichier hostile (revue T11, I2) : 900 000 `stts` en trop dans un `stbl` et 50 000 `ftyp` en
/// trop au premier niveau ; un constat par conteneur et par groupe, avec le nombre de boîtes en
/// trop (mémoire des constats indépendante du nombre de doublons).
#[test]
fn many_duplicates_one_finding_per_group() {
    let mut b = base();
    let empty_stts = [0, 0, 0, 16, b's', b't', b't', b's', 0, 0, 0, 0, 0, 0, 0, 0];
    let (stts, size) = find_boxes(&b, &stbl_path(*b"stts"))[0];
    let extra: Vec<u8> = empty_stts.repeat(900_000);
    b.splice(stts + size..stts + size, extra.iter().copied());
    // Tailles des parents du `stts` (stbl, minf, mdia, trak, moov) et offsets des morceaux
    // (le `moov` est en tête : les données reculent).
    for depth in 1..=5 {
        let (o, _) = find_boxes(&b, &STBL[..6 - depth])[0];
        let old = be32(&b, o);
        patch_u32(&mut b, o, old + extra.len() as u32);
    }
    for k in 0..2 {
        let at = body(&b, &stbl_path(*b"stco"), k, true);
        for e in 0..be32(&b, at) as usize {
            let v = be32(&b, at + 4 + 4 * e);
            patch_u32(&mut b, at + 4 + 4 * e, v + extra.len() as u32);
        }
    }
    let ftyp = [
        0, 0, 0, 16, b'f', b't', b'y', b'p', b'i', b's', b'o', b'm', 0, 0, 0, 0,
    ];
    b.extend(ftyp.repeat(50_000));
    let start = std::time::Instant::now();
    let f = findings(&b);
    assert!(start.elapsed() < std::time::Duration::from_secs(20));
    let dups: Vec<_> = f
        .iter()
        .filter(|f| f.def.id == "mp4-box-duplicate")
        .collect();
    assert_eq!(dups.len(), 2, "{dups:#?}");
    assert_eq!(dups[0].path.to_string(), "ftyp[1]");
    assert_eq!(param(dups[0], "count"), &Param::UInt(50_000));
    assert_eq!(dups[1].path.to_string(), "moov/trak/mdia/minf/stbl/stts[1]");
    assert_eq!(param(dups[1], "count"), &Param::UInt(900_000));
}

#[test]
#[covers("MP4.CHECK.02")]
fn unknown_version() {
    let mut b = base();
    let at = body(&b, &[*b"moov", *b"trak", *b"mdia", *b"mdhd"], 0, false);
    b[at] = 2;
    let f = only(&b, "mp4-box-version-unknown");
    assert_eq!(param(&f, "kind"), &Param::Text("mdhd".into()));
    assert_eq!(param(&f, "version"), &Param::UInt(2));
    assert_eq!(f.path.to_string(), "moov/trak/mdia/mdhd");
    assert_eq!(f.severity, Severity::Warning);
}

#[test]
#[covers("MP4.CHECK.02")]
fn unknown_flags() {
    let mut b = base();
    let at = body(&b, &stbl_path(*b"stts"), 0, false);
    b[at + 3] = 1;
    let f = only(&b, "mp4-box-flags-unknown");
    assert_eq!(param(&f, "kind"), &Param::Text("stts".into()));
    assert_eq!(param(&f, "flags"), &Param::UInt(1));
    assert_eq!(f.severity, Severity::Warning);
}

/// `mp4-box-limit` est une limite de l'analyseur : un avertissement, pas une faute du fichier
/// (Ruling 13) ; les boîtes non lues ne sont pas dites absentes.
#[test]
fn box_limit_is_a_warning_without_missing_boxes() {
    let limits = Limits {
        max_boxes: 12,
        ..Limits::default()
    };
    let f = findings_with(&base(), &limits);
    assert!(f.iter().any(|f| f.def.id == "mp4-box-limit"), "{f:#?}");
    for f in &f {
        assert_eq!(f.severity, Severity::Warning, "{f:?}");
        assert_ne!(f.def.id, "mp4-box-missing");
    }
}

// ------------------------------------------------------------------------- MP4.CHECK.03

/// Constat de la piste vidéo (1) sur la table `table`.
fn assert_on(f: &Finding, table: &str, sample: Option<u64>) {
    assert_eq!(f.track, Some(1), "{f:?}");
    assert_eq!(f.sample, sample, "{f:?}");
    assert_eq!(param(f, "track"), &Param::UInt(1));
    if let Some(s) = sample {
        assert_eq!(param(f, "sample"), &Param::UInt(s));
    }
    assert_eq!(
        f.path.to_string(),
        format!("moov/trak/mdia/minf/stbl/{table}")
    );
    assert_eq!(f.sub, SubFamily::Samples);
}

#[test]
#[covers("MP4.CHECK.03")]
fn count_mismatch_stts_stsz() {
    let mut b = base();
    let at = body(&b, &stbl_path(*b"stts"), 0, true);
    patch_u32(&mut b, at + 4, 17);
    let f = only(&b, "mp4-sample-count-mismatch");
    assert_on(&f, "stts", None);
    assert_eq!(param(&f, "table"), &Param::Text("stts".into()));
    assert_eq!(param(&f, "count"), &Param::UInt(17));
    assert_eq!(param(&f, "expected"), &Param::UInt(16));
    assert_eq!(f.severity, Severity::Error);
}

#[test]
#[covers("MP4.CHECK.03")]
fn count_mismatch_ctts() {
    let mut b = base();
    let at = body(&b, &stbl_path(*b"ctts"), 0, true);
    patch_u32(&mut b, at + 4, 15);
    let f = only(&b, "mp4-sample-count-mismatch");
    assert_on(&f, "ctts", None);
    assert_eq!(param(&f, "count"), &Param::UInt(15));
}

#[test]
#[covers("MP4.CHECK.03")]
fn count_mismatch_stsc() {
    // Une seule entrée (1, 8, 1) : 7 par morceau, 2 morceaux → 14 échantillons sur 16.
    let mut b = base();
    let at = body(&b, &stbl_path(*b"stsc"), 0, true);
    assert_eq!(be32(&b, at), 1);
    patch_u32(&mut b, at + 8, 7);
    let f = only(&b, "mp4-sample-count-mismatch");
    assert_on(&f, "stsc", None);
    assert_eq!(param(&f, "count"), &Param::UInt(14));
    assert_eq!(param(&f, "expected"), &Param::UInt(16));
}

#[test]
#[covers("MP4.CHECK.03")]
fn sample_out_of_file() {
    // Dernier échantillon vidéo agrandi au-delà de la fin du fichier : sa taille est en cause.
    let mut b = base();
    let at = body(&b, &stbl_path(*b"stsz"), 0, true);
    patch_u32(&mut b, at + 8 + 4 * 15, 1 << 20);
    let f = only(&b, "mp4-sample-out-of-file");
    assert_on(&f, "stsz", Some(16));
    assert_eq!(f.severity, Severity::Error);
    assert_eq!(param(&f, "count"), &Param::UInt(1));
    assert_eq!(param(&f, "announced"), &Param::UInt(16));
}

#[test]
#[covers("MP4.CHECK.03")]
fn sample_outside_mdat() {
    // 1er morceau vidéo placé au début du fichier (`ftyp`, `moov`) : son offset est en cause.
    let mut b = base();
    let at = body(&b, &stbl_path(*b"stco"), 0, true);
    patch_u32(&mut b, at + 4, 0);
    let f = only(&b, "mp4-sample-outside-mdat");
    assert_on(&f, "stco", Some(1));
}

#[test]
#[covers("MP4.CHECK.03")]
fn samples_overlap() {
    // 1er morceau audio placé sur le 1er morceau vidéo.
    let mut b = base();
    let v = be32(&b, body(&b, &stbl_path(*b"stco"), 0, true) + 4);
    let at = body(&b, &stbl_path(*b"stco"), 1, true);
    patch_u32(&mut b, at + 4, v);
    let f = only(&b, "mp4-sample-overlap");
    assert_on(&f, "stco", Some(1));
    assert_eq!(param(&f, "other_track"), &Param::UInt(2));
    assert_eq!(param(&f, "other_sample"), &Param::UInt(1));
    assert_eq!(param(&f, "count"), &Param::UInt(1));
}

/// Référence de données externe (`dref` › `url ` sans le drapeau « auto-contenue », MOV de
/// référence) : l'emplacement des échantillons n'est pas contrôlé (un morceau hors de tout
/// `mdat` n'est pas une erreur), constat d'information à la place.
#[test]
#[covers("MP4.CHECK.03")]
fn external_data_reference_skips_location_checks() {
    let mut b = base();
    let url = [
        *b"moov", *b"trak", *b"mdia", *b"minf", *b"dinf", *b"dref", *b"url ",
    ];
    let (o, _) = find_boxes(&b, &url)[0];
    assert_eq!(b[o + 11], 1);
    b[o + 11] = 0;
    let at = body(&b, &stbl_path(*b"stco"), 0, true);
    patch_u32(&mut b, at + 4, 0);
    let f = only(&b, "mp4-data-external");
    assert_eq!(f.severity, Severity::Info);
    assert_eq!(f.track, Some(1));
    assert_eq!(f.path.to_string(), "moov/trak/mdia/minf/dinf/dref");
}

#[test]
#[covers("MP4.CHECK.03")]
fn stss_out_of_range() {
    let mut b = base();
    let at = body(&b, &stbl_path(*b"stss"), 0, true);
    assert_eq!(be32(&b, at), 2);
    patch_u32(&mut b, at + 8, 40);
    let f = only(&b, "mp4-stss-out-of-range");
    assert_on(&f, "stss", Some(40));
    assert_eq!(param(&f, "samples"), &Param::UInt(16));
    assert_eq!(param(&f, "count"), &Param::UInt(1));
}

#[test]
#[covers("MP4.CHECK.03")]
fn dts_not_increasing() {
    let mut b = base();
    let at = body(&b, &stbl_path(*b"stts"), 0, true);
    assert_eq!(be32(&b, at), 1);
    patch_u32(&mut b, at + 8, 0);
    let f = only(&b, "mp4-dts-not-increasing");
    assert_on(&f, "stts", Some(2));
    // Une durée nulle pour toute la piste : les 15 échantillons suivants (un seul constat).
    assert_eq!(param(&f, "count"), &Param::UInt(15));
}

#[test]
#[covers("MP4.CHECK.03")]
fn negative_pts_without_elst() {
    let b = file(vec![
        video(16, 50, |k| if k == 0 { -1024 } else { 0 }, Vec::new()),
        audio(),
    ]);
    let f = only(&b, "mp4-negative-pts");
    assert_on(&f, "ctts", Some(1));
    assert_eq!(f.severity, Severity::Error);
    assert_eq!(param(&f, "count"), &Param::UInt(1));
}

#[test]
#[covers("MP4.CHECK.03")]
fn negative_pts_compensated_by_elst() {
    // Durée de la piste : 16 × 512 / 12 800 s = 640 ms.
    let b = file(vec![
        video(
            16,
            50,
            |k| if k == 0 { -1024 } else { 0 },
            vec![edit(640, 0, 0x0001_0000)],
        ),
        audio(),
    ]);
    assert!(findings(&b).is_empty(), "{:#?}", findings(&b));
}

/// Tables coupées par une limite : pas de contrôle de compte (Ruling 11), seul le constat de la
/// limite (un avertissement).
#[test]
#[covers("MP4.CHECK.03")]
fn truncated_tables_skip_count_check() {
    let limits = Limits {
        max_samples: 10,
        ..Limits::default()
    };
    let f = findings_with(&base(), &limits);
    assert!(!f.is_empty());
    for f in &f {
        assert_eq!(f.def.id, "mp4-sample-limit", "{f:?}");
        assert_eq!(f.severity, Severity::Warning);
    }
}

/// Taille constante et compte borné par la source (`Truncation::Source`) : le dernier
/// échantillon listé est hors du fichier, constaté ; pas de contrôle de compte.
#[test]
#[covers("MP4.CHECK.03")]
fn constant_size_beyond_source_is_out_of_file() {
    let mut b = file(vec![video(16, 50, |_| 1024, Vec::new())]);
    let at = body(&b, &stbl_path(*b"stsz"), 0, true);
    // Taille constante 50, compte annoncé 10⁹.
    let stsz_size = find_boxes(&b, &stbl_path(*b"stsz"))[0].1;
    assert!(stsz_size >= 20);
    patch_u32(&mut b, at, 50);
    patch_u32(&mut b, at + 4, 1_000_000_000);
    // Un seul morceau de 10⁹ échantillons : la liste va jusqu'à la fin de la source.
    let stsc = body(&b, &stbl_path(*b"stsc"), 0, true);
    patch_u32(&mut b, stsc + 8, 1_000_000_000);
    let f = findings(&b);
    let out: Vec<&Finding> = f
        .iter()
        .filter(|f| f.def.id == "mp4-sample-out-of-file")
        .collect();
    assert_eq!(out.len(), 1, "{f:#?}");
    assert!(f.iter().all(|f| f.def.id != "mp4-sample-count-mismatch"));
}

// ------------------------------------------------------------------------- MP4.CHECK.04

fn elst_finding(edits: Vec<EditSpec>, id: &str) -> Finding {
    let b = file(vec![video(16, 50, |_| 0, edits), audio()]);
    let f = only(&b, id);
    assert_eq!(f.track, Some(1));
    assert_eq!(param(&f, "track"), &Param::UInt(1));
    assert_eq!(f.path.to_string(), "moov/trak/edts/elst");
    assert_eq!(f.sub, SubFamily::Samples);
    f
}

#[test]
#[covers("MP4.CHECK.04")]
fn elst_beyond_track() {
    let f = elst_finding(vec![edit(2000, 0, 0x0001_0000)], "mp4-elst-beyond-track");
    assert_eq!(param(&f, "entry"), &Param::UInt(1));
    assert_eq!(f.severity, Severity::Warning);
}

#[test]
#[covers("MP4.CHECK.04")]
fn elst_rate_unsupported() {
    let f = elst_finding(vec![edit(320, 0, 0x0002_0000)], "mp4-elst-rate-unsupported");
    assert_eq!(param(&f, "rate"), &Param::Text("2".into()));
    assert_eq!(f.severity, Severity::Warning);
    // Vitesse fractionnaire : 0,5 n'est pas lue « 0 » (partie entière).
    let f = elst_finding(vec![edit(320, 0, 0x0000_8000)], "mp4-elst-rate-unsupported");
    assert_eq!(param(&f, "rate"), &Param::Text("0.5".into()));
    let f = elst_finding(vec![edit(320, 0, 0x0001_4000)], "mp4-elst-rate-unsupported");
    assert_eq!(param(&f, "rate"), &Param::Text("1.25".into()));
}

#[test]
#[covers("MP4.CHECK.04")]
fn elst_empty_list_info() {
    let mut b = file(vec![
        video(16, 50, |_| 0, vec![edit(640, 0, 0x0001_0000)]),
        audio(),
    ]);
    let at = body(&b, &[*b"moov", *b"trak", *b"edts", *b"elst"], 0, true);
    patch_u32(&mut b, at, 0);
    let f = only(&b, "mp4-elst-partial");
    assert_eq!(param(&f, "entries"), &Param::UInt(0));
    assert_eq!(f.severity, Severity::Info);
    assert_eq!(f.track, Some(1));
}

#[test]
#[covers("MP4.CHECK.04")]
fn elst_two_entries_info() {
    let f = elst_finding(
        vec![edit(320, 0, 0x0001_0000), edit(320, 4096, 0x0001_0000)],
        "mp4-elst-partial",
    );
    assert_eq!(param(&f, "entries"), &Param::UInt(2));
    assert_eq!(f.severity, Severity::Info);
}

// ------------------------------------------------------------------------- corpus, catalogue

#[test]
#[covers("MP4.CHECK.02")]
fn clean_corpus_no_mp4_message() {
    for name in [
        "mp4_h264_aac",
        "mp4_hevc",
        "mp4_aac_ac3",
        "mov_h264",
        "mov_noftyp",
        "fmp4_ref",
    ] {
        let bytes = std::fs::read(corpus_file(name)).unwrap();
        let f = findings(&bytes);
        assert!(f.is_empty(), "{name} : {f:#?}");
    }
}

/// Un fichier hors de toute forme connue (boîte isolée) ne panique pas et reste borné.
#[test]
fn lone_box_is_handled() {
    let mut b = BoxBuf::new(*b"mdat");
    b.zeros(16);
    let bytes = b.finish();
    let f = findings(&bytes);
    assert_eq!(ids(&f), vec!["mp4-box-missing"], "{f:#?}");
}

/// Fichier hostile : un `moov` à 200 000 filles de types tous différents ; le contrôle de
/// structure reste linéaire (seuls les types qui ont une règle sont comptés).
#[test]
fn many_distinct_children_stay_linear() {
    let mut moov = BoxBuf::new(*b"moov");
    for k in 0u32..200_000 {
        moov.child(BoxBuf::new((k | 0x8000_0000).to_be_bytes()));
    }
    let mut bytes = BoxBuf::new(*b"ftyp");
    bytes.fourcc(*b"isom").u32(0);
    let mut bytes = bytes.finish();
    bytes.extend(moov.finish());
    let start = std::time::Instant::now();
    let f = findings(&bytes);
    let mut got = ids(&f);
    got.sort_unstable();
    assert_eq!(got, vec!["mp4-box-missing"; 2], "{f:#?}");
    assert!(start.elapsed() < std::time::Duration::from_secs(20));
}

/// `ftyp`, `mdat`, puis `moov` = `mvhd`, `frees` boîtes `free` vides, `traks` copies du `trak`
/// vidéo de [`base`] (mêmes échantillons, `track_ID` 1 à `traks`).
fn siblings_before_tracks(frees: usize, traks: u32) -> Vec<u8> {
    let one = build(&Mp4Spec {
        ftyp: Some((*b"isom", vec![*b"isom"])),
        movie_timescale: 1000,
        tracks: vec![video(16, 50, |_| 1024, Vec::new())],
        layout: Layout::MoovLast,
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh: Vec::new(),
    });
    let (moov, _) = find_boxes(&one, &[*b"moov"])[0];
    let (mvhd, mvhd_len) = find_boxes(&one, &[*b"moov", *b"mvhd"])[0];
    let (trak, trak_len) = find_boxes(&one, &[*b"moov", *b"trak"])[0];
    let (tkhd, _) = find_boxes(&one, &[*b"moov", *b"trak", *b"tkhd"])[0];
    // track_ID : après version/drapeaux et deux dates de 32 bits (tkhd v0).
    let id_at = tkhd - trak + 8 + 4 + 8;
    let mut body = one[mvhd..mvhd + mvhd_len].to_vec();
    body.reserve(frees * 8 + traks as usize * trak_len);
    for _ in 0..frees {
        body.extend_from_slice(&[0, 0, 0, 8, b'f', b'r', b'e', b'e']);
    }
    for id in 1..=traks {
        let at = body.len();
        body.extend_from_slice(&one[trak..trak + trak_len]);
        body[at + id_at..at + id_at + 4].copy_from_slice(&id.to_be_bytes());
    }
    let mut out = one[..moov].to_vec();
    out.extend_from_slice(&(u32::try_from(body.len() + 8).unwrap()).to_be_bytes());
    out.extend_from_slice(b"moov");
    out.extend(body);
    out
}

/// Fichier hostile (revue T11, I1) : 980 000 `free` puis 1 024 pistes dans le `moov` ; lecture
/// de l'arbre, du film et contrôles en temps borné (aucune recherche parmi les sœurs par
/// boîte lue), annulation vue par les contrôles.
#[test]
fn many_siblings_before_tracks_stay_bounded() {
    let bytes = siblings_before_tracks(980_000, 1024);
    let limits = Limits::default();
    let cancel = AtomicBool::new(false);
    let start = std::time::Instant::now();
    let tree = read_tree(&bytes, 0..bytes.len() as u64, &limits, &cancel).unwrap();
    let movie = parse_movie(&bytes, &tree, &limits, &cancel).unwrap();
    let parsed = start.elapsed();
    assert!(movie.tracks.len() >= 1000, "{}", movie.tracks.len());
    let mut budget = SampleBudget::new(&limits);
    let tables: Vec<_> = movie
        .tracks
        .iter()
        .map(|t| {
            let tb = sample_tables(&bytes, &tree, t, &limits, &budget, &cancel).unwrap();
            budget.consume(tb.bound());
            (t.track_id, tb)
        })
        .collect();
    let pairs: Vec<(u32, &ma_bmff::SampleTables)> = tables.iter().map(|(id, t)| (*id, t)).collect();
    let start = std::time::Instant::now();
    let f = check_movie(&bytes, &tree, &movie, &pairs, &cancel).unwrap();
    let checked = start.elapsed();
    eprintln!("lecture {parsed:?}, contrôles {checked:?}");
    // Les pistes partagent leurs échantillons : un recouvrement par piste, rien d'autre.
    assert!(
        f.iter().all(|f| f.def.id == "mp4-sample-overlap"),
        "{:#?}",
        &f[..f.len().min(4)]
    );
    assert!(
        parsed < std::time::Duration::from_secs(5),
        "lecture : {parsed:?}"
    );
    assert!(
        checked < std::time::Duration::from_secs(5),
        "contrôles : {checked:?}"
    );
    // Annulation : vue avant la fin.
    cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(matches!(
        check_movie(&bytes, &tree, &movie, &pairs, &cancel),
        Err(ma_bmff::ReadError::Cancelled)
    ));
}

#[test]
fn catalog_complete() {
    let locales = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
    let issues = ma_testkit::check_catalog(MESSAGES, &locales);
    assert!(issues.is_empty(), "{issues:?}");
}

/// Coût de `check_movie` au budget d'échantillons (`Limits::max_samples`, 8 millions) : report de
/// la Tâche 11, re-mesuré en Tâche 21 (`docs/18-mesures-m8b.md`). Vidéo de 8 M échantillons d'un
/// octet, décalages de composition d'un GOP I P B B (table `ctts` non constante), synchrone 1 sur
/// 8. Mesure, pas de seuil : `cargo test --release -p ma-bmff --test check_movie --
/// --ignored --nocapture check_movie_cost_at_sample_budget`.
#[test]
#[ignore = "mesure (release), environ 1 Go de mémoire"]
fn check_movie_cost_at_sample_budget() {
    let limits = Limits::default();
    let n = usize::try_from(limits.max_samples).unwrap();
    let bytes = file(vec![video(
        n,
        1,
        |k| [1024, 2560, 0, 512][k % 4],
        Vec::new(),
    )]);
    let cancel = AtomicBool::new(false);
    let tree = read_tree(&bytes, 0..bytes.len() as u64, &limits, &cancel).unwrap();
    let movie = parse_movie(&bytes, &tree, &limits, &cancel).unwrap();
    let budget = SampleBudget::new(&limits);
    let t = &movie.tracks[0];
    let tb = sample_tables(&bytes, &tree, t, &limits, &budget, &cancel).unwrap();
    assert_eq!(tb.bound(), limits.max_samples);
    let pairs = [(t.track_id, &tb)];
    let mut runs = Vec::new();
    for _ in 0..3 {
        let start = std::time::Instant::now();
        let f = check_movie(&bytes, &tree, &movie, &pairs, &cancel).unwrap();
        runs.push(start.elapsed().as_secs_f64() * 1e3);
        std::hint::black_box(f);
    }
    runs.sort_by(f64::total_cmp);
    println!(
        "check_movie : {n} échantillons, fichier de {} octets ; 3 exécutions {runs:.1?} ms, médiane {:.1} ms ({:.1} ns par échantillon)",
        bytes.len(),
        runs[1],
        runs[1] * 1e6 / f64::from(u32::try_from(n).unwrap())
    );
}
