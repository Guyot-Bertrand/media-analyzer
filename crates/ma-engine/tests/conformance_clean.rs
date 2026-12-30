//! Absence de faux positifs de la conformité vidéo (M8e) : la passe entière, comme l'application la
//! lance, sur tout ce que le corpus tient pour sain et sur les flux de conformité de l'UIT-T ; et la
//! liste des règles, chacune avec un cas qui la déclenche.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use ma_core::{Codec, Family, Severity};
use ma_open::ott::{open_dash_manifest, open_manifest};
use ma_open::{
    CheckOptions, Enabled, FsResolver, Launch, Location, MESSAGES, MediaFile, OpenOptions, RULES,
    Registry, Resolver, VariantInput, VariantRef,
};
use ma_store::{MessageFilter, PageFrom, RunStatus, StoreOptions, StoredMessage, Workspace};
use ma_testkit::{all, corpus_file, corpus_file_if_present, public_file, public_streams};
use ma_trace::covers;

const WAIT: Duration = Duration::from_mins(30);

fn registry() -> Registry {
    Registry::mvp_opts(OpenOptions {
        syntax: Launch::OnDemand,
        ..OpenOptions::default()
    })
}

/// Messages `vid-*` du média, contrôlé en entier avec les réglages par défaut (la sous-famille DVB
/// n'est active qu'à la demande : le corpus n'est pas fait pour la diffusion).
fn found(media: &dyn MediaFile) -> Vec<StoredMessage> {
    let t0 = Instant::now();
    while !media.progress().complete {
        assert!(t0.elapsed() < WAIT, "indexation");
        std::thread::sleep(Duration::from_millis(2));
    }
    let sa = media.syntax_analysis().expect("contrôle");
    sa.check_with(CheckOptions {
        conformance: Some(Enabled::default()),
        first: None,
    })
    .expect("lancement");
    let end = sa.wait(WAIT);
    assert_eq!(end, Some(RunStatus::Complete), "{:?}", sa.failure());
    let filter = MessageFilter {
        families: vec![Family::Video],
        ..MessageFilter::default()
    };
    let store = media.store();
    let mut rows = store
        .messages(&filter, PageFrom::Start, 5_000)
        .expect("messages");
    rows.retain(|m| m.id.starts_with("vid-"));
    media.close();
    rows
}

fn file(path: &Path) -> Vec<StoredMessage> {
    let ws = Arc::new(Workspace::temporary().expect("espace"));
    let media = registry()
        .open(
            Location::File(path.to_path_buf()),
            Arc::new(FsResolver),
            &ws,
            StoreOptions::default(),
        )
        .unwrap_or_else(|e| panic!("{} : {e}", path.display()));
    found(media.as_ref())
}

/// Première variante du manifeste local `path`.
fn variant(path: &Path) -> Vec<StoredMessage> {
    let ws = Arc::new(Workspace::temporary().expect("espace"));
    let cancel = Arc::new(AtomicBool::new(false));
    let resolver: Arc<dyn Resolver> = Arc::new(FsResolver);
    let at = Location::File(path.to_path_buf());
    let dash = path.extension().is_some_and(|e| e == "mpd");
    let open = if dash {
        open_dash_manifest
    } else {
        open_manifest
    };
    let manifest = open(&at, &resolver, &cancel).expect("manifeste");
    let input = VariantInput {
        resolver,
        cache: ws.create_seg_cache().expect("cache"),
        cancel,
        workspace: Arc::clone(&ws),
        reconstructed: None,
        dash_indexes: dash.then(Arc::default),
    };
    let store = ws.create_store(StoreOptions::default()).expect("base");
    let media = registry()
        .open_variant(&manifest, VariantRef::Variant(0), input, store)
        .unwrap_or_else(|e| panic!("{} : {e}", path.display()));
    found(media.as_ref())
}

fn silent(name: &str, messages: &[StoredMessage]) {
    assert!(messages.is_empty(), "{name} : {messages:#?}");
}

/// Dossiers HLS et DASH sains : `clean` ne parle que des fichiers seuls.
const HEALTHY: [&str; 12] = [
    "hls_ts_ref",
    "hls_ts_window",
    "hls_cmaf",
    "dash_template_number",
    "dash_template_time",
    "dash_timeline_number",
    "dash_single_file",
    "dash_list",
    "dash_events",
    "dash_ts",
    "dash_multiperiod",
    "dash_dynamic",
];

/// Fichiers fautifs par ailleurs (transport, MP4, manifeste), dont la vidéo reste saine : la
/// conformité n'y accuse pas l'encodeur. Les entrées qui attendent un message vidéo sont à part.
const FAULTY_ELSEWHERE: [&str; 5] = [
    "tr_cc",
    "tr_pts",
    "tr_flood",
    "hls_ts_faults",
    "dash_faults",
];

/// Rien sur ce que le corpus tient pour sain, information comprise.
#[covers("VCONF.CLEAN.01")]
#[test]
fn clean_corpus_has_no_finding() {
    let files = all();
    let mut n = 0;
    for e in files.iter().filter(|e| e.clean && !e.big) {
        silent(&e.name, &file(&corpus_file(&e.name)));
        n += 1;
    }
    assert!(n >= 45, "{n}");
    for name in HEALTHY {
        silent(name, &variant(&corpus_file(name)));
    }
    for name in FAULTY_ELSEWHERE {
        let path = corpus_file(name);
        let ott = path.extension().is_some_and(|e| e == "m3u8" || e == "mpd");
        silent(name, &if ott { variant(&path) } else { file(&path) });
    }
    // Coupé au milieu d'un GOP : les images d'avant le point d'accès ne sont pas jugées, et c'est dit.
    let cut = file(&corpus_file("hevc_720p_cut"));
    let ids: Vec<_> = cut.iter().map(|m| (m.id.as_str(), m.severity)).collect();
    assert_eq!(
        ids,
        [("vid-pass-before-access", Severity::Info)],
        "{cut:#?}"
    );
}

/// Même chose sur les gros fichiers sains présents (`cargo xtask corpus gen --big`).
#[covers("VCONF.CLEAN.01")]
#[test]
fn big_clean_files_have_no_finding() {
    for e in all().iter().filter(|e| e.clean && e.big) {
        match corpus_file_if_present(&e.name) {
            Some(path) => silent(&e.name, &file(&path)),
            None => eprintln!("{} absent : non contrôlé", e.name),
        }
    }
}

/// Flux de conformité de l'UIT-T, par la passe entière : aucun constat. Seule information admise,
/// l'amplitude annoncée des vecteurs, au-delà du niveau dans deux flux (borne annoncée, vecteurs non
/// lus : `vid-level-mv` n'est qu'une information).
#[covers("VCONF.CLEAN.01")]
#[test]
fn itu_streams_have_no_finding() {
    for codec in [Codec::H264, Codec::Hevc] {
        for s in public_streams(codec) {
            let got = file(&public_file(&s.name));
            let ids: Vec<_> = got.iter().map(|m| (m.id.as_str(), m.severity)).collect();
            let known: &[_] = match s.name.as_str() {
                "CVSE2_Sony_B" | "CVSEFDFT3_Sony_E" => &[("vid-level-mv", Severity::Info)],
                _ => &[],
            };
            assert_eq!(ids, known, "{} : {got:#?}", s.name);
        }
    }
}

/// Cas fautif des messages qu'aucun fichier du corpus ne porte : fichier de tests (depuis `crates/`)
/// et test, qui nomme le message.
const FAULTY_TESTS: &[(&str, &str, &str)] = &[
    (
        "vid-dvb-chroma-loc",
        "ma-conform/src/tests/dvb.rs",
        "chroma_loc_by_codec",
    ),
    (
        "vid-dvb-colour",
        "ma-conform/src/tests/dvb.rs",
        "colour_by_set",
    ),
    (
        "vid-dvb-hlg-sei",
        "ma-conform/src/tests/dvb.rs",
        "hlg14_without_sei",
    ),
    (
        "vid-dvb-mpeg2-rap",
        "ma-conform/src/tests/dvb.rs",
        "mpeg2_1s_warning",
    ),
    (
        "vid-dvb-range",
        "ma-conform/src/tests/dvb.rs",
        "full_range_hevc",
    ),
    (
        "vid-dvb-rap-params",
        "ma-conform/src/tests/dvb.rs",
        "hevc_rap_without_vps",
    ),
    (
        "vid-hdr-10plus-without-pq",
        "ma-conform/src/tests/hdr.rs",
        "hdr10plus_without_pq",
    ),
    (
        "vid-hdr-cll-over-mastering",
        "ma-conform/src/tests/hdr.rs",
        "cll_over_mastering_is_info",
    ),
    (
        "vid-hdr-dovi-signalling",
        "ma-conform/src/tests/hdr.rs",
        "dovi_without_signalling",
    ),
    (
        "vid-hdr-primaries",
        "ma-conform/src/tests/hdr.rs",
        "pq_without_bt2020",
    ),
    (
        "vid-level-coding",
        "ma-conform/src/tests/level.rs",
        "h264_coding_forbidden_by_level",
    ),
    (
        "vid-level-ctb",
        "ma-conform/src/tests/level.rs",
        "hevc_ctb_16_from_level_5",
    ),
    (
        "vid-level-dpb",
        "ma-conform/src/tests/level.rs",
        "h264_dpb_and_references",
    ),
    (
        "vid-level-hrd-cpb",
        "ma-conform/src/tests/level.rs",
        "vbv_112_ok_113_error",
    ),
    (
        "vid-level-mv",
        "ma-conform/src/tests/level.rs",
        "vertical_vectors_are_only_announced",
    ),
    (
        "vid-level-slices",
        "ma-conform/src/tests/level.rs",
        "hevc_slice_segments",
    ),
    (
        "vid-level-tiles",
        "ma-conform/src/tests/level.rs",
        "hevc_tiles_over",
    ),
    (
        "vid-level-measured-rate",
        "ma-conform/src/tests/level.rs",
        "several_pictures_per_pes",
    ),
    (
        "vid-order-buffering-period",
        "ma-conform/src/tests/avc.rs",
        "buffering_period_second",
    ),
    (
        "vid-order-incomplete-au",
        "ma-conform/src/tests/avc.rs",
        "sei_after_first_slice",
    ),
    (
        "vid-order-mpeg2-sequence",
        "ma-conform/src/tests/mpeg2.rs",
        "mpeg2_sequence_header_misplaced",
    ),
    (
        "vid-order-param-unavailable",
        "ma-conform/src/tests/avc.rs",
        "param_unavailable",
    ),
    (
        "vid-order-prefix-late",
        "ma-conform/src/tests/hevc.rs",
        "hevc_prefix_late",
    ),
    (
        "vid-output-idr-poc",
        "ma-conform/src/tests/output.rs",
        "idr_poc_not_zero",
    ),
    (
        "vid-output-mpeg2-temporal-reference",
        "ma-conform/src/tests/output.rs",
        "mpeg2_temporal_reference",
    ),
    (
        "vid-output-reorder",
        "ma-conform/src/tests/output.rs",
        "reorder_over_declared",
    ),
    (
        "vid-profile-constraint",
        "ma-conform/src/tests/avc.rs",
        "high_cannot_claim_main",
    ),
    (
        "vid-sys-descriptor",
        "ma-conform/src/tests/pass.rs",
        "descriptors_follow_the_pmt",
    ),
    (
        "vid-dvb-format",
        "ma-conform/src/tests/dvb.rs",
        "dvb_off_by_default",
    ),
    (
        "vid-pass-au-cut",
        "ma-open/tests/conformance.rs",
        "units_beyond_the_limit_are_said",
    ),
    (
        "vid-pass-au-skipped",
        "ma-open/tests/conformance.rs",
        "oversized_au_skipped_and_said",
    ),
    (
        "vid-pass-before-access",
        "ma-open/tests/conformance.rs",
        "pictures_before_the_first_access_point_are_not_accused",
    ),
    (
        "vid-pass-sequences-cut",
        "ma-open/tests/conformance.rs",
        "too_many_sequences_are_cut_and_said",
    ),
    (
        "vid-pass-encrypted",
        "ma-open/tests/conformance_bmff.rs",
        "encrypted_track_skipped",
    ),
    (
        "vid-pass-segments-unreachable",
        "ma-open/tests/conformance_bmff.rs",
        "unreachable_segment_is_said",
    ),
];

/// Corps du test `name` dans le source `text`.
fn body<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let head = text.find(&format!("fn {name}()"))?;
    let (before, rest) = text.split_at(head);
    let attrs = before.rsplit("\n\n").next()?;
    let ignored = attrs.contains("#[ignore");
    (attrs.contains("#[test]") && !ignored).then(|| rest.split("\n}\n").next())?
}

/// Chaque message de la conformité vidéo a un cas qui le déclenche : une entrée du corpus (tenue par
/// `faulty_corpus_has_exactly_its_messages`, ma-conform) ou un test nommé.
#[covers("VCONF.CLEAN.01")]
#[test]
fn every_rule_has_a_faulty_case() {
    let corpus: BTreeSet<String> = all()
        .iter()
        .flat_map(|e| e.conf_expects().iter().map(|x| x.id.clone()))
        .collect();
    let pass = MESSAGES
        .iter()
        .map(|m| m.id)
        .filter(|id| id.starts_with("vid-pass-"));
    let expected: BTreeSet<&str> = RULES.iter().map(|r| r.def.id).chain(pass).collect();
    let crates = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates");
    let mut named = BTreeSet::new();
    for (id, path, test) in FAULTY_TESTS {
        let text = std::fs::read_to_string(crates.join(path)).expect("source");
        let body = body(&text, test).unwrap_or_else(|| panic!("{test} absent de {path}"));
        assert!(body.contains(&format!("\"{id}\"")), "{test} : {id}");
        assert!(!corpus.contains(*id), "{id} : déjà dans le corpus");
        assert!(named.insert(*id), "{id} cité deux fois");
    }
    let covered: BTreeSet<&str> = corpus.iter().map(String::as_str).chain(named).collect();
    assert_eq!(covered, expected);
}
