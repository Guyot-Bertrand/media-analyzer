//! MP4 déclaré contre mesuré (M8c, Tâche 5 ; MP4.DECL.02 et 03) : en-tête et jeux de
//! paramètres de la configuration (`avcC`, `hvcC`) contre les jeux du flux, dimensions de
//! l'entrée, taille d'affichage du `tkhd`, `pasp` et `colr` contre le SPS de référence (son VUI).
//! Chaque cas modifie une source propre et vérifie qu'elle lève exactement son message.

// Offsets et tailles de tests : bornés par construction (fichiers de quelques Mo).
#![allow(clippy::cast_possible_truncation)]

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use ma_core::{Codec, Param, Severity};
use ma_net::{HttpClient, HttpConfig};
use ma_open::ott::{NetResolver, VariantRef, open_manifest};
use ma_open::{
    FsResolver, Launch, Location, MediaFile, OpenError, OpenOptions, Registry, Resolver,
    VariantInput,
};
use ma_store::{MessageFilter, PageFrom, StoreOptions, StoredMessage, Workspace};
use ma_testkit::bmff::{
    Layout, Mp4Spec, SampleEntrySpec, SampleSpec, TrackSpec, build, es_samples,
};
use ma_testkit::bmff_edit::{BoxEdit, BoxSel, apply, box_range};
use ma_testkit::corpus_file;
use ma_testkit::hls::{HlsFixture, HlsSpec};
use ma_testkit::http::TestServer;

/// Délai de garde des attentes.
const WAIT: Duration = Duration::from_secs(120);

const CONFIG_FIELD: &str = "mp4-decl-config-field";
const PARAM_SET: &str = "mp4-decl-param-set";
const DIMS: &str = "mp4-decl-dims";
const PASP: &str = "mp4-decl-pasp";
const COLR: &str = "mp4-decl-colr";

const STBL: &str = "moov/trak/mdia/minf/stbl";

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

/// `bytes` écrit dans `dir` sous `name`, indexé.
fn indexed_bytes(bytes: &[u8], dir: &Path, name: &str) -> Box<dyn MediaFile> {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    let m = open_file(&path);
    wait_end(&*m).unwrap();
    m
}

/// Messages de sous-famille `Declared`.
fn declared(m: &dyn MediaFile) -> Vec<StoredMessage> {
    m.store().flush().unwrap();
    m.store()
        .messages(&MessageFilter::default(), PageFrom::Start, 100_000)
        .unwrap()
        .into_iter()
        .filter(|x| x.sub_family == "Declared")
        .collect()
}

/// Messages `Declared` de `bytes` (fichier écrit dans un dossier temporaire).
fn declared_of(bytes: &[u8]) -> Vec<StoredMessage> {
    let dir = tempfile::tempdir().unwrap();
    let m = indexed_bytes(bytes, dir.path(), "x.mp4");
    declared(&*m)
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

/// Le seul message de `d`, d'identifiant `id` et de champ `field`.
fn only<'a>(d: &'a [StoredMessage], id: &str, field: &str) -> &'a StoredMessage {
    assert_eq!(d.len(), 1, "{d:#?}");
    let x = &d[0];
    assert_eq!(x.id, id, "{x:#?}");
    assert_eq!(text(x, "field"), field, "{x:#?}");
    assert_eq!(uint(x, "track"), 1);
    x
}

fn sel(s: &str) -> BoxSel {
    BoxSel::parse(s).unwrap()
}

fn set(at: &str, field: &str, value: i64) -> BoxEdit {
    BoxEdit::Set {
        at: sel(at),
        field: field.to_owned(),
        value,
    }
}

/// Octets de la boîte `at` de `bytes` (en-tête de 8 octets).
fn body<'a>(bytes: &'a [u8], at: &str) -> &'a [u8] {
    let (o, size) = box_range(bytes, &sel(at)).unwrap();
    &bytes[o + 8..o + size]
}

fn mp4_decl() -> Vec<u8> {
    std::fs::read(corpus_file("mp4_decl")).unwrap()
}

fn edited_decl(edits: &[BoxEdit]) -> Vec<u8> {
    apply(&mp4_decl(), edits).unwrap()
}

const AVCC: &str = "moov/trak/mdia/minf/stbl/stsd/avc1/avcC";
const AVC1: &str = "moov/trak/mdia/minf/stbl/stsd/avc1";

/// MP4 vidéo seule (piste 1, 40 ms par image) de l'entrée `entry`.
fn video_spec(entry: SampleEntrySpec, samples: Vec<SampleSpec>) -> Mp4Spec {
    Mp4Spec {
        ftyp: Some((*b"isom", vec![*b"isom"])),
        movie_timescale: 1000,
        tracks: vec![TrackSpec {
            track_id: 1,
            handler: *b"vide",
            timescale: 90_000,
            language: *b"und",
            entries: vec![entry],
            samples,
            edits: Vec::new(),
            length_size: 4,
        }],
        layout: Layout::MoovFirst,
        co64: false,
        stz2: false,
        emsg: Vec::new(),
        pssh: Vec::new(),
    }
}

#[ma_trace::covers("MP4.DECL.02")]
#[test]
fn avcc_level_31_vs_sps_40() {
    let es = std::fs::read(corpus_file("es_h264")).unwrap();
    let (mut config, samples) = es_samples(&es, Codec::H264, 4, 3600);
    // `avcC` : [3] AVCLevelIndication ; 1er SPS à [8] (longueur à [6]), `level_idc` à [11].
    assert_eq!(config[8] & 0x1F, 7, "SPS en tête de l'avcC");
    config[3] = 31;
    config[11] = 40;
    let bytes = build(&video_spec(
        SampleEntrySpec::Avc {
            config,
            width: 1280,
            height: 720,
        },
        samples,
    ));
    let (avcc, _) = box_range(&bytes, &sel(AVCC)).unwrap();
    let d = declared_of(&bytes);
    let x = only(&d, CONFIG_FIELD, "level");
    assert_eq!(x.severity, Severity::Warning);
    assert_eq!(uint(x, "declared"), 31);
    assert_eq!(uint(x, "measured"), 40);
    assert_eq!(text(x, "box"), format!("{STBL}/stsd/avc1/avcC"));
    assert_eq!(x.offset, Some(avcc as u64));
}

#[ma_trace::covers("MP4.DECL.02")]
#[test]
fn identical_sps_no_message() {
    let d = declared_of(&mp4_decl());
    assert!(d.is_empty(), "{d:#?}");
}

#[ma_trace::covers("MP4.DECL.02")]
#[test]
fn inband_sps_differs_lists_fields() {
    let src = mp4_decl();
    let avcc = body(&src, AVCC);
    assert_eq!(avcc[8] & 0x1F, 7, "SPS en tête de l'avcC");
    let level = avcc[11];
    assert_eq!(avcc[3], level);
    let new = level + 1;
    let stss = body(&src, &format!("{STBL}/stss"));
    let syncs = u64::from(u32::from_be_bytes(stss[4..8].try_into().unwrap()));
    let bytes = apply(
        &src,
        &[
            BoxEdit::Bytes {
                at: sel(AVCC),
                offset: 11,
                bytes: vec![new],
            },
            set(AVCC, "level", i64::from(new)),
        ],
    )
    .unwrap();
    let (at, _) = box_range(&bytes, &sel(AVCC)).unwrap();
    let d = declared_of(&bytes);
    let x = only(&d, PARAM_SET, "level_idc");
    assert_eq!(x.severity, Severity::Error);
    assert_eq!(text(x, "kind"), "SPS");
    assert_eq!(uint(x, "id"), 0);
    assert_eq!(uint(x, "declared"), u64::from(new));
    assert_eq!(uint(x, "measured"), u64::from(level));
    assert_eq!(uint(x, "count"), syncs);
    assert_eq!(text(x, "box"), format!("{STBL}/stsd/avc1/avcC"));
    assert_eq!(x.offset, Some(at as u64));
    assert_eq!(x.decode_idx, Some(0));
}

#[ma_trace::covers("MP4.DECL.02")]
#[test]
fn hvcc_tier_level_mismatch() {
    let src = std::fs::read(corpus_file("mp4_hevc")).unwrap();
    let hvcc = "moov/trak/mdia/minf/stbl/stsd/hvc1/hvcC";
    // `hvcC` : [12] general_level_idc.
    let level = body(&src, hvcc)[12];
    let bytes = apply(&src, &[set(hvcc, "level", i64::from(level) + 3)]).unwrap();
    let d = declared_of(&bytes);
    let x = only(&d, CONFIG_FIELD, "level");
    assert_eq!(uint(x, "declared"), u64::from(level) + 3);
    assert_eq!(uint(x, "measured"), u64::from(level));
    assert_eq!(text(x, "box"), format!("{STBL}/stsd/hvc1/hvcC"));
}

/// Point d'attention 1 : variante HLS fMP4 dont l'init change au segment 3 (jeux de
/// paramètres et taille différents) ; la comparaison repart à chaque init.
#[test]
fn init_change_rekeys_config_comparison() {
    let mut spec = HlsSpec::fmp4("hls_cmaf", 1, 5);
    spec.map_change_at = Some(3);
    let fx = HlsFixture::build(&spec);
    let server = TestServer::start(fx.dir().to_path_buf());
    let cancel = Arc::new(AtomicBool::new(false));
    let client = Arc::new(HttpClient::new(HttpConfig::default()).unwrap());
    let resolver: Arc<dyn Resolver> = Arc::new(NetResolver::remote(
        client,
        Arc::clone(&cancel),
        Arc::new(FsResolver),
    ));
    let ws = Arc::new(Workspace::temporary().unwrap());
    let manifest = open_manifest(
        &Location::Url(server.url(fx.master())),
        &resolver,
        &AtomicBool::new(false),
    )
    .unwrap();
    let input = VariantInput {
        resolver: Arc::clone(&resolver),
        cache: ws.create_seg_cache().unwrap(),
        cancel,
        workspace: Arc::clone(&ws),
        reconstructed: None,
    };
    let store = ws.create_store(StoreOptions::default()).unwrap();
    let m = Registry::mvp()
        .open_variant(&manifest, VariantRef::Variant(0), input, store)
        .unwrap();
    wait_end(&*m).unwrap();
    let d = declared(&*m);
    assert!(d.is_empty(), "{d:#?}");
    m.close();
}

#[ma_trace::covers("MP4.DECL.03")]
#[test]
fn entry_width_mismatch() {
    let d = declared_of(&edited_decl(&[set(AVC1, "width", 640 + 16)]));
    let x = only(&d, DIMS, "width");
    assert_eq!(x.severity, Severity::Warning);
    assert_eq!(uint(x, "declared"), 656);
    assert_eq!(uint(x, "measured"), 640);
    assert_eq!(text(x, "box"), format!("{STBL}/stsd/avc1"));
}

#[ma_trace::covers("MP4.DECL.03")]
#[test]
fn entry_height_mismatch() {
    let d = declared_of(&edited_decl(&[set(AVC1, "height", 360 - 8)]));
    let x = only(&d, DIMS, "height");
    assert_eq!(uint(x, "declared"), 352);
    assert_eq!(uint(x, "measured"), 360);
}

#[ma_trace::covers("MP4.DECL.03")]
#[test]
fn tkhd_display_size_mismatch() {
    let d = declared_of(&edited_decl(&[set("moov/trak/tkhd", "width", 640 + 100)]));
    let x = only(&d, DIMS, "display_width");
    assert_eq!(uint(x, "declared"), 740);
    assert_eq!(uint(x, "measured"), 640);
    assert_eq!(text(x, "box"), "moov/trak/tkhd");
}

/// `pasp` 4:3 contre un VUI 1:1. La taille d'affichage se calcule avec la SAR de `pasp` : le
/// `tkhd` est mis à 640 × 4/3 pour que seul `pasp` soit en cause.
#[ma_trace::covers("MP4.DECL.03")]
#[test]
fn pasp_vs_vui_sar() {
    let pasp = format!("{AVC1}/pasp");
    let d = declared_of(&edited_decl(&[
        set(&pasp, "h_spacing", 4),
        set(&pasp, "v_spacing", 3),
        set("moov/trak/tkhd", "width", 853),
    ]));
    let x = only(&d, PASP, "hSpacing:vSpacing");
    assert_eq!(text(x, "declared"), "4:3");
    assert_eq!(text(x, "measured"), "1:1");
    assert_eq!(text(x, "box"), format!("{STBL}/stsd/avc1/pasp"));
}

/// `colr` de `mp4_decl` dont le champ `field` vaut `value` : un message `mp4-decl-colr`.
fn colr_case(field: &str, value: i64, name: &str, declared: u64, measured: u64) {
    let d = declared_of(&edited_decl(&[set(&format!("{AVC1}/colr"), field, value)]));
    let x = only(&d, COLR, name);
    assert_eq!(uint(x, "declared"), declared);
    assert_eq!(uint(x, "measured"), measured);
    assert_eq!(text(x, "box"), format!("{STBL}/stsd/avc1/colr"));
}

#[ma_trace::covers("MP4.DECL.03")]
#[test]
fn colr_primaries_mismatch() {
    colr_case("primaries", 9, "colour_primaries", 9, 1);
}

#[ma_trace::covers("MP4.DECL.03")]
#[test]
fn colr_transfer_mismatch() {
    colr_case("transfer", 16, "transfer_characteristics", 16, 1);
}

#[ma_trace::covers("MP4.DECL.03")]
#[test]
fn colr_matrix_mismatch() {
    colr_case("matrix", 9, "matrix_coefficients", 9, 1);
}

#[ma_trace::covers("MP4.DECL.03")]
#[test]
fn colr_full_range_mismatch() {
    colr_case("full_range", 1, "full_range", 1, 0);
}

#[ma_trace::covers("MP4.DECL.03")]
#[test]
fn colr_or_vui_absent_no_message() {
    let d = declared_of(&edited_decl(&[BoxEdit::Remove {
        at: sel(&format!("{AVC1}/colr")),
    }]));
    assert!(d.is_empty(), "{d:#?}");
    let d = declared_of(&std::fs::read(corpus_file("mp4_h264_aac")).unwrap());
    assert!(d.is_empty(), "{d:#?}");
}

#[ma_trace::covers("MP4.DECL.03")]
#[test]
fn mpeg2_entry_dims_vs_sequence_header() {
    let es = std::fs::read(corpus_file("es_mpeg2")).unwrap();
    let (_, samples) = es_samples(&es, Codec::Mpeg2, 4, 3600);
    let bytes = build(&video_spec(
        SampleEntrySpec::Mpeg2 {
            width: 720,
            height: 576,
        },
        samples,
    ));
    // Source propre : rien (taille d'affichage du `tkhd` comprise).
    let d = declared_of(&bytes);
    assert!(d.is_empty(), "{d:#?}");
    let bytes = apply(
        &bytes,
        &[set("moov/trak/mdia/minf/stbl/stsd/mp4v", "width", 704)],
    )
    .unwrap();
    let d = declared_of(&bytes);
    let x = only(&d, DIMS, "width");
    assert_eq!(uint(x, "declared"), 704);
    assert_eq!(uint(x, "measured"), 720);
    assert_eq!(text(x, "box"), format!("{STBL}/stsd/mp4v"));
}
