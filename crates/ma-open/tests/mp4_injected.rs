//! Injecteur de défauts MP4 (M8c, Tâche 9, `MP4.DECL.06`) : chaque fichier fautif du corpus
//! (feature `mp4_injected`, construit par `cargo xtask corpus gen` à partir d'une entrée propre,
//! recette `[[file.mp4_edit]]` de `corpus/manifest.toml`) lève exactement ses messages de famille
//! `Mp4` (`[[file.mp4_expect]]`, liste exhaustive), et les sources propres n'en lèvent aucun.
//! Chaque message `mp4-*` du catalogue (`ma_bmff::MESSAGES`, `ma_open::MESSAGES`) a un cas
//! injecté ou est classé hors contrôle avec sa raison.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use ma_core::{Family, Param};
use ma_open::ott::{VariantRef, open_manifest};
use ma_open::{
    FsResolver, Launch, Location, MediaFile, OpenError, OpenOptions, Registry, Resolver,
    VariantInput,
};
use ma_store::{MessageFilter, PageFrom, StoreOptions, StoredMessage, Workspace};
use ma_testkit::{CorpusEntry, Mp4Expect, all, corpus_file};

/// Délai de l'indexation d'un fichier.
const WAIT: Duration = Duration::from_secs(60);

/// Messages `mp4-*` qui ne sont pas des contrôles du fichier : limites de l'analyseur (toujours
/// des avertissements, Ruling 13 de M8b) ou informations sur ce qui est lu. Un `mp4_expect` peut
/// en contenir un, en conséquence d'une recette.
const NOT_CONTROLS: &[(&str, &str)] = &[
    (
        "mp4-codec-unsupported",
        "information : codec vidéo non lu (av01, vp09…)",
    ),
    ("mp4-no-video", "information : fichier sans vidéo (.m4a)"),
    (
        "mp4-too-many-fragments",
        "limite de l'analyseur : liste des fragments",
    ),
    (
        "mp4-encrypted",
        "information : piste chiffrée (MP4.ENC.01, corpus mp4_cenc)",
    ),
    (
        "mp4-fragment-no-init",
        "information : fragment ouvert sans init (MP4.FRAG.01)",
    ),
    (
        "mp4-init-incompatible",
        "refus d'un init désigné à l'ouverture, pas un constat d'indexation",
    ),
    (
        "mp4-sample-limit",
        "limite de l'analyseur : échantillons d'une piste",
    ),
    (
        "mp4-box-read-limit",
        "limite de l'analyseur : octets lus d'une boîte",
    ),
    (
        "mp4-count-limit",
        "limite de l'analyseur : éléments gardés (pistes, entrées, traf, emsg, sidx…)",
    ),
    (
        "mp4-head-units-limit",
        "limite de l'analyseur : unités lues en tête d'échantillon",
    ),
    (
        "mp4-param-sets-limit",
        "limite de l'analyseur : jeux de paramètres gardés",
    ),
    (
        "mp4-video-tracks-limit",
        "limite de l'analyseur : pistes vidéo indexées",
    ),
    (
        "mp4-events-capped",
        "limite de l'analyseur : événements relevés",
    ),
    (
        "mp4-events-unsettled",
        "limite de l'analyseur : événements en attente d'image",
    ),
    (
        "mp4-event-bytes-capped",
        "limite de l'analyseur : octets des pistes d'événements",
    ),
    (
        "mp4-event-sample-too-large",
        "limite de l'analyseur : taille d'un échantillon d'événement",
    ),
    (
        "mp4-presentation-order",
        "limite de l'analyseur : fenêtre de réordonnancement",
    ),
    (
        "mp4-track-order",
        "limite de l'analyseur : fenêtre d'alignement des pistes",
    ),
    (
        "mp4-init-change-track",
        "description d'un nouvel init de variante (piste absente, codec changé et images \
         indexées dans le nouveau…), couverte par dash_variant et hls_fmp4",
    ),
    (
        "mp4-decl-limit",
        "limite du contrôleur déclaré/mesuré (kind : flags, findings, edits, durations), \
         couverte par bmff_declared_durations::long_video_edit_list_limit_warned",
    ),
];

/// Contrôles sans cas injecté, avec la raison (aucun).
const NOT_INJECTED: &[(&str, &str)] = &[(
    "mp4-samples-beyond-segment",
    "variante à segment coupé : hls_fmp4.rs, segment_cut_in_its_mdat_does_not_borrow_from_the_next",
)];

/// Sources propres des recettes : aucun message de famille `Mp4`.
const CLEAN: &[&str] = &[
    "mp4_decl",
    "fmp4_decl",
    "mp4_h264_aac",
    "mp4_hevc",
    "fmp4_emsg",
    "fmp4_evte",
    "hls_cmaf",
];

fn injected() -> Vec<&'static CorpusEntry> {
    all().iter().filter(|e| e.has("mp4_injected")).collect()
}

/// Ids `mp4-*` du catalogue.
fn catalogue() -> BTreeSet<&'static str> {
    ma_bmff::MESSAGES
        .iter()
        .chain(ma_open::MESSAGES)
        .map(|m| m.id)
        .filter(|id| id.starts_with("mp4-"))
        .collect()
}

/// Fin de l'indexation (au plus [`WAIT`]).
fn wait_end(m: &dyn MediaFile, name: &str) -> Result<(), OpenError> {
    let t0 = Instant::now();
    loop {
        if let Some(end) = m.index_end() {
            return end;
        }
        assert!(t0.elapsed() < WAIT, "{name} : indexation sans fin");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn options() -> OpenOptions {
    OpenOptions {
        syntax: Launch::WithIndex,
        ..OpenOptions::default()
    }
}

/// Fichier ou variante 0 d'une playlist (`.m3u8`) indexé jusqu'au bout.
fn indexed(path: &Path, ws: &Arc<Workspace>, name: &str) -> Box<dyn MediaFile> {
    let registry = Registry::mvp_opts(options());
    let m = if path.extension().is_some_and(|x| x == "m3u8") {
        let resolver: Arc<dyn Resolver> = Arc::new(FsResolver);
        let manifest = open_manifest(
            &Location::File(path.to_path_buf()),
            &resolver,
            &AtomicBool::new(false),
        )
        .unwrap_or_else(|e| panic!("{name} : {e:?}"));
        let input = VariantInput {
            resolver,
            cache: ws.create_seg_cache().unwrap(),
            cancel: Arc::new(AtomicBool::new(false)),
            workspace: Arc::clone(ws),
            reconstructed: None,
            dash_indexes: None,
        };
        let store = ws.create_store(StoreOptions::default()).unwrap();
        registry
            .open_variant(&manifest, VariantRef::Variant(0), input, store)
            .unwrap_or_else(|e| panic!("{name} : {e:?}"))
    } else {
        registry
            .open(
                Location::File(path.to_path_buf()),
                Arc::new(FsResolver),
                ws,
                StoreOptions::default(),
            )
            .unwrap_or_else(|e| panic!("{name} : {e:?}"))
    };
    if let Err(e) = wait_end(&*m, name) {
        panic!("{name} : indexation en erreur {e:?}");
    }
    m
}

/// Messages de famille `Mp4` de l'entrée `name`, indexée.
fn mp4_messages(name: &str) -> Vec<StoredMessage> {
    let ws = Arc::new(Workspace::temporary().unwrap());
    let m = indexed(&corpus_file(name), &ws, name);
    m.store().flush().unwrap();
    let msgs = m
        .store()
        .messages(&MessageFilter::default(), PageFrom::Start, 100_000)
        .unwrap();
    m.close();
    msgs.into_iter()
        .filter(|x| x.family == Family::Mp4)
        .collect()
}

fn param<'a>(m: &'a StoredMessage, name: &str) -> Option<&'a Param> {
    m.params.iter().find(|(k, _)| k == name).map(|(_, v)| v)
}

fn uint(m: &StoredMessage, name: &str) -> Option<u64> {
    match param(m, name)? {
        Param::UInt(v) => Some(*v),
        Param::Int(v) => u64::try_from(*v).ok(),
        _ => None,
    }
}

fn text(m: &StoredMessage, name: &str) -> Option<String> {
    match param(m, name)? {
        Param::Text(t) => Some(t.clone()),
        _ => None,
    }
}

/// Forme lisible d'un message (pour écrire ou relire un `mp4_expect`).
fn show(m: &StoredMessage) -> String {
    let mut s = format!("{} ({:?})", m.id, m.severity);
    for k in ["track", "field", "count", "sample", "fragment"] {
        if let Some(p) = param(m, k) {
            let _ = write!(s, " {k}={p:?}");
        }
    }
    s
}

fn matches(m: &StoredMessage, x: &Mp4Expect) -> bool {
    m.id == x.id
        && x.track
            .is_none_or(|t| uint(m, "track") == Some(u64::from(t)))
        && x.field
            .as_ref()
            .is_none_or(|f| text(m, "field").as_ref() == Some(f))
        && x.count.is_none_or(|c| uint(m, "count") == Some(c))
        && x.sample.is_none_or(|s| uint(m, "sample") == Some(s))
        && x.fragment
            .is_none_or(|f| uint(m, "fragment") == Some(u64::from(f)))
}

/// Écart entre les messages levés et attendus (vide : égaux, chaque attendu pris une fois).
fn mismatch(got: &[StoredMessage], want: &[Mp4Expect]) -> Option<String> {
    let mut free: Vec<&StoredMessage> = got.iter().collect();
    let mut missing = Vec::new();
    for x in want {
        match free.iter().position(|m| matches(m, x)) {
            Some(i) => {
                free.remove(i);
            }
            None => missing.push(format!("{x:?}")),
        }
    }
    if missing.is_empty() && free.is_empty() {
        return None;
    }
    let extra: Vec<String> = free.iter().map(|m| show(m)).collect();
    let all: Vec<String> = got.iter().map(show).collect();
    Some(format!(
        "absents : {missing:#?}\nen trop : {extra:#?}\nlevés : {all:#?}"
    ))
}

#[ma_trace::covers("MP4.DECL.06")]
#[test]
fn every_mp4_check_has_injected_case() {
    let cat = catalogue();
    // 40 messages de `ma-bmff`, 22 `mp4-*` de M8b et 12 de M8c (déclaré/mesuré) dans `ma-open`.
    assert_eq!(cat.len(), 74, "{cat:?}");
    let not_controls: BTreeSet<&str> = NOT_CONTROLS.iter().map(|(id, _)| *id).collect();
    let not_injected: BTreeSet<&str> = NOT_INJECTED.iter().map(|(id, _)| *id).collect();
    assert_eq!(not_controls.len(), NOT_CONTROLS.len(), "doublon");
    assert_eq!(not_injected.len(), NOT_INJECTED.len(), "doublon");
    assert!(
        not_controls.is_disjoint(&not_injected),
        "{:?}",
        not_controls.intersection(&not_injected)
    );
    let files = injected();
    // Message principal : le 1er attendu de chaque recette.
    let primary: BTreeSet<&str> = files
        .iter()
        .map(|e| {
            e.mp4_expects()
                .first()
                .unwrap_or_else(|| panic!("{} : mp4_expect vide", e.name))
                .id
                .as_str()
        })
        .collect();
    let expected: BTreeSet<&str> = files
        .iter()
        .flat_map(|e| e.mp4_expects().iter().map(|x| x.id.as_str()))
        .collect();
    for set in [&not_controls, &not_injected] {
        assert!(
            set.is_disjoint(&primary),
            "message principal d'une recette classé hors injection : {:?}",
            set.intersection(&primary)
        );
    }
    let union: BTreeSet<&str> = not_controls
        .iter()
        .chain(&not_injected)
        .chain(&expected)
        .copied()
        .collect();
    let unclassified: Vec<&&str> = cat.difference(&union).collect();
    assert!(
        unclassified.is_empty(),
        "sans classement : {unclassified:?}"
    );
    let unknown: Vec<&&str> = union.difference(&cat).collect();
    assert!(unknown.is_empty(), "hors du catalogue : {unknown:?}");
    // Chaque contrôle a une recette dont il est le message principal.
    let controls: BTreeSet<&str> = cat
        .difference(&not_controls)
        .copied()
        .filter(|id| !not_injected.contains(id))
        .collect();
    let without: Vec<&&str> = controls.difference(&primary).collect();
    assert!(without.is_empty(), "contrôles sans recette : {without:?}");
}

#[ma_trace::covers(
    "MP4.DECL.06",
    "MP4.CHECK.02",
    "MP4.CHECK.03",
    "MP4.CHECK.04",
    "MP4.CHECK.05",
    "MP4.CHECK.06",
    "MP4.CHECK.07"
)]
#[test]
fn injected_files_raise_exactly_expected() {
    let files = injected();
    assert_eq!(files.len(), 67);
    let mut failures = Vec::new();
    for name in CLEAN {
        let got = mp4_messages(name);
        if !got.is_empty() {
            let all: Vec<String> = got.iter().map(show).collect();
            failures.push(format!("source propre {name} : {all:#?}"));
        }
    }
    for e in files {
        let got = mp4_messages(&e.name);
        if let Some(why) = mismatch(&got, e.mp4_expects()) {
            failures.push(format!("{} :\n{why}", e.name));
        }
    }
    assert!(
        failures.is_empty(),
        "{} écart(s) :\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}
