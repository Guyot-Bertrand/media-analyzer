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
use ma_es::{AuBoundary, RapClass};
use ma_net::{HttpClient, HttpConfig};
use ma_open::ott::{NetResolver, VariantRef, open_manifest};
use ma_open::{
    BmffReader, FsResolver, Launch, Location, MediaFile, OpenError, OpenOptions, Registry,
    Resolver, VariantInput,
};
use ma_store::{MessageFilter, PageFrom, StoreOptions, StoredMessage, Workspace};
use ma_testkit::bmff::{
    DefaultsIn, Layout, Mp4Spec, SampleEntrySpec, SampleSpec, TrackSpec, build, es_samples,
    top_level,
};
use ma_testkit::bmff_edit::{BoxEdit, BoxSel, apply, box_range};
use ma_testkit::corpus_file;
use ma_testkit::hls::{HlsFixture, HlsSpec};
use ma_testkit::http::TestServer;

#[path = "common/gated.rs"]
mod gated;
use gated::{Gated, advance_until, open_gated};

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
        dash_indexes: None,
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

/// `pasp` 4:3 contre un VUI 1:1. La taille d'affichage se calcule avec la SAR du flux (MP4.DECL.03 :
/// le `tkhd` est comparé au SPS et à ses VUI) : le `tkhd` à 640, juste d'après le flux, n'est pas
/// mis en cause ; seul `pasp` l'est.
#[ma_trace::covers("MP4.DECL.03")]
#[test]
fn pasp_vs_vui_sar() {
    let pasp = format!("{AVC1}/pasp");
    let d = declared_of(&edited_decl(&[
        set(&pasp, "h_spacing", 4),
        set(&pasp, "v_spacing", 3),
    ]));
    let x = only(&d, PASP, "hSpacing:vSpacing");
    assert_eq!(text(x, "declared"), "4:3");
    assert_eq!(text(x, "measured"), "1:1");
    assert_eq!(text(x, "box"), format!("{STBL}/stsd/avc1/pasp"));
}

/// `pasp` 4:3 contre un VUI 1:1 et un `tkhd` à 853 (640 × 4/3, la largeur que dirait `pasp`) :
/// `pasp` et `tkhd` sont tous deux en cause, la largeur mesurée vient du flux (640).
#[ma_trace::covers("MP4.DECL.03")]
#[test]
fn pasp_and_tkhd_both_wrong_against_stream_sar() {
    let pasp = format!("{AVC1}/pasp");
    let d = declared_of(&edited_decl(&[
        set(&pasp, "h_spacing", 4),
        set(&pasp, "v_spacing", 3),
        set("moov/trak/tkhd", "width", 853),
    ]));
    let ids: Vec<&str> = d.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids.len(), 2, "{d:#?}");
    assert!(ids.contains(&PASP), "{d:#?}");
    let x = d.iter().find(|m| m.id == DIMS).expect("mp4-decl-dims");
    assert_eq!(text(x, "field"), "display_width");
    assert_eq!(uint(x, "declared"), 853);
    assert_eq!(uint(x, "measured"), 640);
    assert_eq!(text(x, "box"), "moov/trak/tkhd");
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
    // MPEG-2 : pas de SAR (le flux déclare un DAR). Un `pasp` 16:11 et un `tkhd` anamorphosé
    // (1024 de large) ne lèvent rien.
    let mut pasp = vec![0, 0, 0, 16, b'p', b'a', b's', b'p'];
    pasp.extend(16u32.to_be_bytes());
    pasp.extend(11u32.to_be_bytes());
    let anamorphic = apply(
        &bytes,
        &[
            BoxEdit::Insert {
                parent: Some(sel("moov/trak/mdia/minf/stbl/stsd/mp4v")),
                after: None,
                bytes: pasp,
            },
            set("moov/trak/tkhd", "width", 1024),
        ],
    )
    .unwrap();
    assert!(
        box_range(&anamorphic, &sel("moov/trak/mdia/minf/stbl/stsd/mp4v/pasp")).is_ok(),
        "pasp inséré"
    );
    let d = declared_of(&anamorphic);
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

/// AU de `es` lues par le découpeur.
fn es_aus(es: &[u8]) -> Vec<AuBoundary> {
    let mut framer = ma_es::framer(Codec::H264);
    let mut aus = Vec::new();
    framer.push(es, &mut aus);
    framer.finish(&mut aus);
    aus
}

/// 1er SPS d'un `avcC` (corps).
fn avcc_sps(config: &[u8]) -> Vec<u8> {
    let len = usize::from(u16::from_be_bytes([config[6], config[7]]));
    config[8..8 + len].to_vec()
}

/// `sps` (longueur sur 4 octets) en tête de chaque échantillon synchrone.
fn with_inband_sps(samples: &mut [SampleSpec], sps: &[u8]) {
    for s in samples.iter_mut().filter(|s| s.sync) {
        let mut d = (sps.len() as u32).to_be_bytes().to_vec();
        d.extend_from_slice(sps);
        d.extend_from_slice(&s.data);
        s.data = d;
    }
}

/// fMP4 de piste 1 (H.264 1280×720), `per` échantillons par fragment, drapeaux dans les `trun`.
fn fmp4(config: Vec<u8>, samples: Vec<SampleSpec>, per: u32) -> Vec<u8> {
    let mut spec = video_spec(
        SampleEntrySpec::Avc {
            config,
            width: 1280,
            height: 720,
        },
        samples,
    );
    spec.ftyp = Some((*b"iso6", vec![*b"iso6"]));
    spec.layout = Layout::Fragmented {
        samples_per_fragment: per,
        sidx: false,
        styp: None,
        tfdt: true,
        one_track_per_fragment: false,
        defaults_in: DefaultsIn::Trun,
    };
    build(&spec)
}

/// Décision C3 : `es_h264` en fMP4 (25 échantillons par fragment), chaque IDR précédée d'un
/// SPS du flux dont le `level_idc` diffère de celui de l'`avcC`. L'indexation est annulée une
/// fois le fragment 1 publié : seuls les SPS des images publiées sont comptés, jamais ceux des
/// échantillons poussés au découpeur mais non publiés.
#[ma_trace::covers("MP4.DECL.02")]
#[test]
fn cancelled_index_param_set_counts_only_published() {
    let es = std::fs::read(corpus_file("es_h264")).unwrap();
    let aus = es_aus(&es);
    let (config, mut samples) = es_samples(&es, Codec::H264, 4, 3600);
    let mut sps = avcc_sps(&config);
    sps[3] = sps[3].wrapping_add(1);
    with_inband_sps(&mut samples, &sps);
    let idr: Vec<u32> = (0u32..)
        .zip(&aus)
        .filter(|(_, a)| a.meta.rap == RapClass::Idr)
        .map(|(k, _)| k)
        .collect();
    let bytes = fmp4(config, samples, 25);
    let ends: Vec<u64> = top_level(&bytes)
        .iter()
        .filter(|b| &b.1 == b"mdat")
        .map(|b| (b.0 + b.2) as u64)
        .collect();
    let src = Arc::new(Gated::new(bytes, ends[0]));
    let m = open_gated(&src, &BmffReader::default());
    advance_until(
        &src,
        &ends,
        0,
        ends.len() - 2,
        |k| m.fragments().len() as usize > k,
        || m.index().published(1) >= 50,
    );
    m.cancel_index();
    src.release();
    assert!(m.index().wait_pass_end(Duration::from_secs(10)));
    assert!(
        !m.progress().complete,
        "indexation complète malgré l'annulation"
    );
    let published = m.index().published(1);
    let counted = idr.iter().filter(|&&d| d < published).count() as u64;
    assert!(
        idr.iter().any(|&d| d >= published),
        "toutes les IDR publiées ({published} images)"
    );
    m.store().flush().unwrap();
    let d: Vec<StoredMessage> = m
        .store()
        .messages(&MessageFilter::default(), PageFrom::Start, 100_000)
        .unwrap()
        .into_iter()
        .filter(|x| x.sub_family == "Declared")
        .collect();
    let x = only(&d, PARAM_SET, "level_idc");
    assert_eq!(uint(x, "count"), counted, "{published} images publiées");
    assert!(x.decode_idx.is_some_and(|i| i < published));
}

/// Point d'attention 1, contrôle positif et rang des entrées après un nouvel init : un fMP4
/// fait de deux inits. Le 1er (`avcC` de `es_h264`) et ses fragments n'ont aucun SPS dans le
/// flux. Le 2e a un `avcC` dont le SPS et l'en-tête disent `level_idc` + 1 (autre entrée de la
/// piste, rang 2) ; ses IDR portent le SPS d'origine. Le jeu du flux est comparé à la
/// configuration de sa propre entrée (2e init), jamais à celle du 1er.
#[ma_trace::covers("MP4.DECL.02")]
#[test]
fn second_init_entry_compared_with_its_own_config() {
    let es = std::fs::read(corpus_file("es_h264")).unwrap();
    let (config, samples) = es_samples(&es, Codec::H264, 4, 3600);
    let sps = avcc_sps(&config);
    let level = sps[3];
    let first = fmp4(config.clone(), samples.clone(), 25);
    let mut config2 = config;
    config2[3] = level + 1;
    config2[11] = level + 1;
    let mut samples2 = samples;
    with_inband_sps(&mut samples2, &sps);
    let syncs = samples2.iter().filter(|s| s.sync).count() as u64;
    let second = fmp4(config2, samples2, 25);
    let mut bytes = first;
    for (at, kind, size) in top_level(&second) {
        if &kind != b"ftyp" {
            bytes.extend_from_slice(&second[at..at + size]);
        }
    }
    let d = declared_of(&bytes);
    let x = only(&d, PARAM_SET, "level_idc");
    assert_eq!(uint(x, "declared"), u64::from(level) + 1);
    assert_eq!(uint(x, "measured"), u64::from(level));
    assert_eq!(uint(x, "count"), syncs);
}
