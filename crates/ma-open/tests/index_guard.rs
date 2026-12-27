//! Garde « index identique à c988648 » (M4, Tâche 9) : l'index de chaque piste vidéo de chaque
//! fichier du corpus (entrées `FrameEntry` et détail `AuInfo` ou `EsAuInfo`) doit rester celui
//! que produisait le code de `main` à c988648, avant que le découpeur ne passe sur `ma-h264`,
//! `ma-h265` et `ma-mpeg2v`, aux deux niveaux de syntaxe de l'indexation (`IndexOnly`, le défaut
//! livré avec le lancement à la demande, et `Full`).
//!
//! `fixtures/index_c988648.tsv` donne, par fichier et par piste vidéo, le nombre d'entrées et
//! une empreinte FNV-1a 64 bits par tranche de 64 entrées (champs encodés un à un). Il est
//! produit par `regen_index_fixture` (ignoré), lancé sur le code de c988648 dans un worktree
//! (`git worktree add target/guard c988648`, ce fichier copié dedans). Toute différence (chaque
//! tranche de 64 entrées différente, pas seulement la 1re d'une piste) est soit corrigée, soit
//! inscrite dans [`EXCEPTIONS`] avec sa raison ; une exception qui ne sert plus fait échouer le
//! test.

// Tailles et compteurs de tests : bornés par construction.
#![allow(clippy::cast_possible_truncation)]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use ma_core::{Codec, FrameEntry, RapKind, VecSink};
use ma_es::SyntaxLevel;
use ma_io::FileSource;
use ma_open::{ES_TRACK, EsAuInfo, EsFile};
use ma_store::{Store, StoreOptions, Workspace};
use ma_testkit::CorpusEntry;
use ma_ts::{AuInfo, IndexOptions, TsIndex};

/// Entrées par empreinte.
const CHUNK: u32 = 64;

/// Fixture, relative à la crate.
const FIXTURE: &str = "tests/fixtures/index_c988648.tsv";

/// Différences admises : (fichier, 1re entrée de la tranche, raison et clause de la norme).
const EXCEPTIONS: &[(&str, u32, &str)] = &[
    ("tr_pcr", 256, TR_PCR_SEGMENT),
    ("tr_pcr", 320, TR_PCR_SEGMENT),
    ("tr_pcr", 384, TR_PCR_SEGMENT),
    ("tr_pcr", 448, TR_PCR_SEGMENT),
    // Nombre d'entrées (signalé à l'entrée 0), puis chaque tranche à partir de l'image retrouvée.
    ("tr_sync", 0, TR_SYNC_SLOTS),
    ("tr_sync", 128, TR_SYNC_SLOTS),
    ("tr_sync", 192, TR_SYNC_SLOTS),
    ("tr_sync", 256, TR_SYNC_SLOTS),
    ("tr_sync", 320, TR_SYNC_SLOTS),
    ("tr_sync", 384, TR_SYNC_SLOTS),
    ("tr_sync", 448, TR_SYNC_SLOTS),
];

/// `tr_sync` (M5, D13 élargie par la Tâche 7) : les créneaux 20 000 et 20 001 (vidéo 0x100,
/// début de PES au 1er) ont un octet de synchro faux (ISO/IEC 13818-1 §2.4.3.2, 0x47) mais un
/// en-tête cohérent (PID vu, compteurs 8 et 9 dans la chaîne) ; suivis d'un paquet valide à la
/// période, ils sont désormais lus comme des paquets. L'image qu'ils portent, perdue à
/// c988648, est retrouvée : 500 entrées au lieu de 499, les suivantes décalées d'un rang.
const TR_SYNC_SLOTS: &str =
    "créneaux à octet de synchro faux lus quand leur en-tête est cohérent (D13)";

/// `tr_pcr` : le segment de PTS ouvert à l'entrée 300 par le `discontinuity_indicator` du PCR
/// (ISO/IEC 13818-1 §2.4.3.5) est décalé (R20) d'une durée d'image après le dernier PTS publié.
/// À c988648, cette durée était la médiane des écarts en ordre de décodage des AU lues à
/// l'instant de la publication (7 200 avec une publication par bloc de 4 Mio, 10 800 publiée à
/// la fin) ; elle est désormais celle des PTS du segment précédent triés, lus avant la
/// discontinuité (3 600 à 25 images/s, quelle que soit la cadence) : `pts` des entrées 300 à 499
/// baisse de 3 600 et égale le PTS du flux, comme ffprobe.
const TR_PCR_SEGMENT: &str = "durée d'image d'un segment ouvert par discontinuité (R20)";

/// Fichiers ajoutés au corpus après c988648, sans index de référence (la fixture n'est produite
/// que sur le code de c988648) : (fichier, raison).
const ADDED_AFTER: &[(&str, &str)] = &[
    (
        "h264_size_change",
        "changement de taille dans le flux (lot fix/dette-post-m5, test d'image de ma-engine)",
    ),
    (
        "tr_flood",
        "rapport de plus de 100 000 messages pour l'interface (M6a, Tâche 10)",
    ),
    (
        "mpeg2_576i_open",
        "MPEG-2 à GOP ouvert pour le mode RAP de l'interface (M6a, Tâche 10)",
    ),
    (
        "h264_576p_bt601",
        "matrice BT.601 déclarée, couleurs du rendu (M7, Tâche 8)",
    ),
    (
        "h264_720p_full_range",
        "plage pleine déclarée, couleurs du rendu (M7, Tâche 8)",
    ),
    (
        "h264_720p_unspecified",
        "couleurs non déclarées, repli du rendu (M7, Tâche 8)",
    ),
    (
        "bars_8bit",
        "mire de barres 8 bits, IMG.VIEW.01 (M7, Tâche 12)",
    ),
    (
        "bars_10bit",
        "mire de barres 10 bits, IMG.VIEW.01 (M7, Tâche 12)",
    ),
    (
        "h264_360p_intra_refresh",
        "rafraîchissement progressif, modes RAP et I de NAV.MODE.01 (M7, Tâche 9 de la 3e partie)",
    ),
    (
        "h264_360p_afd",
        "AFD inséré, affichage de DATA.PIC.01 (M7, Tâche 9 de la 3e partie)",
    ),
    (
        "ts_two_videos",
        "deux vidéos dans un programme, alignement de DATA.ALIGN.01 (M8-0, Tâche 4)",
    ),
    (
        "bars_vbr",
        "mire à débit variable, arrivée extrapolée de RPT.ARRIVAL.02 (M8a, Tâche 9)",
    ),
    (
        "hls_ts_ref",
        "dossier HLS de référence, servi en HTTP aux tests e2e (M8a, Tâche 20)",
    ),
    (
        "hls_ts_faults",
        "dossier HLS à défauts, dérivé de hls_ts_ref (M8a, Tâche 20)",
    ),
    (
        "hls_ts_window",
        "dossier HLS dont la playlist ne liste qu'une fenêtre, reconstitution (M8a, Tâche 20)",
    ),
];

/// Index d'une piste vidéo : nombre d'entrées, empreinte de chaque tranche de [`CHUNK`].
#[derive(Debug, Clone, PartialEq, Eq)]
struct Track {
    entries: u32,
    hashes: Vec<u64>,
}

/// Index d'un fichier, par piste (PID, ou `ES_TRACK`).
type FileIndex = BTreeMap<u32, Track>;

/// FNV-1a 64 bits, en flux.
struct Fnv(u64);

impl Fnv {
    fn new() -> Fnv {
        Fnv(0xcbf2_9ce4_8422_2325)
    }

    fn bytes(&mut self, b: &[u8]) {
        for &x in b {
            self.0 ^= u64::from(x);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    fn u64(&mut self, v: u64) {
        self.bytes(&v.to_le_bytes());
    }

    fn i64(&mut self, v: i64) {
        self.bytes(&v.to_le_bytes());
    }

    /// Valeur énumérée : son nom (et ses champs) tel que `Debug` l'écrit.
    fn debug(&mut self, v: &impl std::fmt::Debug) {
        let s = format!("{v:?}");
        self.u64(s.len() as u64);
        self.bytes(s.as_bytes());
    }
}

/// Empreinte de `rap` : texte `Debug` d'avant M8-0 pour `broken_link == false` (la fixture reste
/// valable), texte distinct sinon ; de même pour `exact == false` (M8e).
fn rap(h: &mut Fnv, r: RapKind) {
    match r {
        RapKind::Recovery {
            pres_span,
            broken_link,
            exact,
        } => h.debug(&format_args!(
            "Recovery {{ pres_span: {pres_span} }}{}{}",
            if broken_link { " broken_link" } else { "" },
            if exact { "" } else { " approx" }
        )),
        other => h.debug(&other),
    }
}

fn frame(h: &mut Fnv, e: &FrameEntry) {
    h.u64(u64::from(e.decode_idx));
    h.u64(u64::from(e.pres_idx));
    h.i64(e.pts);
    h.debug(&e.picture);
    rap(h, e.rap);
    h.debug(&e.leading);
}

fn ts_au(h: &mut Fnv, a: &AuInfo) {
    h.u64(a.start.packet_offset);
    h.u64(u64::from(a.start.skip));
    h.u64(a.end.packet_offset);
    h.u64(u64::from(a.end.skip));
    h.u64(u64::from(a.size));
    h.i64(a.pts);
    h.i64(a.pts_raw);
    h.debug(&a.dts);
    h.bytes(&[u8::from(a.pts_estimated), u8::from(a.damaged)]);
    h.debug(&a.params);
    h.u64(a.pes_packet);
    h.u64(a.packet_index);
    h.bytes(&[a.nal_type, a.fields, u8::from(a.captions)]);
}

fn es_au(h: &mut Fnv, a: &EsAuInfo) {
    h.u64(a.start);
    h.u64(a.end);
    h.u64(u64::from(a.size));
    h.debug(&a.params);
    h.bytes(&[a.nal_type, a.fields, u8::from(a.captions)]);
}

/// Empreintes par tranche : `row(i, h)` verse l'entrée `i` dans `h`.
fn track(entries: u32, mut row: impl FnMut(u32, &mut Fnv)) -> Track {
    let mut hashes = Vec::new();
    let mut first = 0;
    while first < entries {
        let mut h = Fnv::new();
        for i in first..entries.min(first + CHUNK) {
            row(i, &mut h);
        }
        hashes.push(h.0);
        first += CHUNK;
    }
    Track { entries, hashes }
}

fn store() -> Arc<Store> {
    Arc::new(Workspace::temporary().unwrap())
        .create_store(StoreOptions::default())
        .unwrap()
}

fn es_codec(e: &CorpusEntry) -> Codec {
    match e.codec.as_str() {
        "h264" => Codec::H264,
        "hevc" => Codec::Hevc,
        "mpeg2video" => Codec::Mpeg2,
        other => panic!("{} : codec {other} inattendu pour un ES brut", e.name),
    }
}

fn index_es(e: &CorpusEntry, path: &Path, level: SyntaxLevel) -> FileIndex {
    let mut f = EsFile::start_with_syntax(
        ma_io::Source::File(FileSource::open(path).unwrap()),
        es_codec(e),
        store(),
        level,
    );
    f.join().unwrap();
    let idx = f.index();
    let t = track(idx.published(), |i, h| {
        frame(h, &idx.entry(i).unwrap());
        es_au(h, &idx.au(i).unwrap().unwrap());
    });
    BTreeMap::from([(ES_TRACK, t)])
}

fn index_ts(path: &Path, level: SyntaxLevel) -> FileIndex {
    let (src, format, start) = ma_ts::probe(path).unwrap();
    let idx = TsIndex::new(format, ma_io::ReadAt::len(&src), store());
    let mut sink = VecSink::default();
    let cancel = AtomicBool::new(false);
    // Réglages par défaut (publication toutes les 100 ms) : l'index ne dépend pas du minutage.
    let opts = IndexOptions {
        syntax: level,
        ..IndexOptions::default()
    };
    ma_ts::index(&src, start, &idx, &opts, &mut sink, &cancel).unwrap();
    let mut out = BTreeMap::new();
    for (pid, _) in idx.videos() {
        let n = idx.with_video(pid, ma_ts::VideoIndex::published).unwrap();
        let t = track(n, |i, h| {
            frame(h, &idx.with_video(pid, |v| v.entry(i)).flatten().unwrap());
            ts_au(h, &idx.au(pid, i).unwrap().unwrap());
        });
        out.insert(u32::from(pid), t);
    }
    out
}

fn index_file(e: &CorpusEntry, path: &Path, level: SyntaxLevel) -> FileIndex {
    if e.has("raw_es") {
        index_es(e, path, level)
    } else {
        index_ts(path, level)
    }
}

/// Chemin du fichier `e`, ou `None` pour un fichier `big` non généré (message explicite).
fn path_of(e: &CorpusEntry) -> Option<PathBuf> {
    if e.big {
        let p = ma_testkit::corpus_file_if_present(&e.name);
        if p.is_none() {
            eprintln!(
                "{} absent : garde non exécutée sur ce fichier (cargo xtask corpus gen --big)",
                e.name
            );
        }
        p
    } else {
        Some(ma_testkit::corpus_file(&e.name))
    }
}

/// Index de tous les fichiers présents, en parallèle (un fil par fichier, au plus le nombre de
/// cœurs à la fois).
fn index_corpus(entries: &[&CorpusEntry], level: SyntaxLevel) -> BTreeMap<String, FileIndex> {
    let jobs: Vec<(&CorpusEntry, PathBuf)> = entries
        .iter()
        .filter_map(|e| path_of(e).map(|p| (*e, p)))
        .collect();
    let width = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
    let mut out = BTreeMap::new();
    for batch in jobs.chunks(width) {
        std::thread::scope(|s| {
            let handles: Vec<_> = batch
                .iter()
                .map(|(e, p)| (e.name.clone(), s.spawn(move || index_file(e, p, level))))
                .collect();
            for (name, h) in handles {
                out.insert(name, h.join().unwrap());
            }
        });
    }
    out
}

fn fixture_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(FIXTURE)
}

/// Une ligne par piste : `fichier`, `piste`, `entrées`, empreintes en hexadécimal séparées par
/// des espaces.
fn render(all: &BTreeMap<String, FileIndex>) -> String {
    let mut s = String::from("# fichier\tpiste\tentrées\tempreintes par tranche de 64 entrées\n");
    for (name, tracks) in all {
        for (id, t) in tracks {
            let hashes: Vec<String> = t.hashes.iter().map(|h| format!("{h:016x}")).collect();
            writeln!(s, "{name}\t{id}\t{}\t{}", t.entries, hashes.join(" ")).unwrap();
        }
    }
    s
}

fn parse(text: &str) -> BTreeMap<String, FileIndex> {
    let mut out: BTreeMap<String, FileIndex> = BTreeMap::new();
    for line in text
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
    {
        let cols: Vec<&str> = line.split('\t').collect();
        assert_eq!(cols.len(), 4, "ligne de fixture invalide : {line}");
        let hashes = cols[3]
            .split_whitespace()
            .map(|h| u64::from_str_radix(h, 16).unwrap())
            .collect();
        out.entry(cols[0].to_owned()).or_default().insert(
            cols[1].parse().unwrap(),
            Track {
                entries: cols[2].parse().unwrap(),
                hashes,
            },
        );
    }
    out
}

/// Différences d'un fichier : (1re entrée de la tranche, description), une par tranche.
fn diff(old: &FileIndex, new: &FileIndex) -> Vec<(u32, String)> {
    let mut out = Vec::new();
    for (id, o) in old {
        let Some(n) = new.get(id) else {
            out.push((0, format!("piste {id} disparue")));
            continue;
        };
        if o.entries != n.entries {
            out.push((
                0,
                format!(
                    "piste {id} : {} entrées au lieu de {}",
                    n.entries, o.entries
                ),
            ));
        }
        // Chaque tranche différente est signalée, et doit avoir son exception.
        let differing = o.hashes.iter().zip(&n.hashes).enumerate();
        for (k, _) in differing.filter(|(_, (a, b))| a != b) {
            let at = k as u32 * CHUNK;
            out.push((
                at,
                format!(
                    "piste {id} : tranche d'entrées [{at}, {}) différente",
                    at + CHUNK
                ),
            ));
        }
    }
    for id in new.keys().filter(|id| !old.contains_key(id)) {
        out.push((0, format!("piste {id} nouvelle")));
    }
    out
}

#[test]
fn diff_reports_every_differing_slice() {
    let track = |hashes: &[u64]| Track {
        entries: 64 * hashes.len() as u32,
        hashes: hashes.to_vec(),
    };
    let old = FileIndex::from([(7, track(&[1, 2, 3, 4]))]);
    let new = FileIndex::from([(7, track(&[1, 9, 3, 9]))]);
    let at: Vec<u32> = diff(&old, &new).into_iter().map(|(at, _)| at).collect();
    assert_eq!(at, [CHUNK, 3 * CHUNK]);
}

/// Fichier soumis à la garde : tout le corpus de M8-0 ; les entrées ISO BMFF (feature `bmff`,
/// M8b et M8c) et DASH (feature `dash`, M8d) n'existaient pas à c988648 et sont lues par leur
/// propre chemin.
fn guarded(e: &CorpusEntry) -> bool {
    !e.has("bmff") && !e.has("dash")
}

#[test]
fn bmff_entries_are_not_guarded() {
    let bmff: Vec<&CorpusEntry> = ma_testkit::all().iter().filter(|e| e.has("bmff")).collect();
    // 17 entrées de M8b et sources propres de M8c, 2 de M8e, 2 de M8f, plus les fichiers de l'injecteur MP4
    // (M8c).
    assert_eq!(
        bmff.iter().filter(|e| !e.has("mp4_injected")).count(),
        17 + 2 + 2
    );
    assert_eq!(bmff.iter().filter(|e| e.has("mp4_injected")).count(), 67);
    assert!(bmff.iter().all(|e| !guarded(e)));
    assert!(
        ma_testkit::all()
            .iter()
            .filter(|e| !e.has("bmff") && !e.has("dash"))
            .all(guarded)
    );
    let text = std::fs::read_to_string(fixture_path()).expect("fixture de la garde absente");
    let old = parse(&text);
    assert!(bmff.iter().all(|e| !old.contains_key(&e.name)));
    let dash: Vec<&CorpusEntry> = ma_testkit::all().iter().filter(|e| e.has("dash")).collect();
    assert_eq!(dash.len(), 11);
    assert!(
        dash.iter()
            .all(|e| !guarded(e) && !old.contains_key(&e.name))
    );
}

/// Régénère la fixture, à lancer **sur le code de c988648** (voir le module).
#[test]
#[ignore = "produit la fixture : à lancer sur le code de c988648"]
fn regen_index_fixture() {
    let entries: Vec<&CorpusEntry> = ma_testkit::all().iter().filter(|e| guarded(e)).collect();
    let all = index_corpus(&entries, SyntaxLevel::Full);
    std::fs::create_dir_all(fixture_path().parent().unwrap()).unwrap();
    std::fs::write(fixture_path(), render(&all)).unwrap();
}

#[test]
fn index_is_identical_to_c988648() {
    let text = std::fs::read_to_string(fixture_path()).expect("fixture de la garde absente");
    let old = parse(&text);
    // Un fichier du manifeste absent de la fixture n'est admis que s'il est fautif par
    // construction (`syntax_error`, ajoutés après c988648), du corpus de conformité (`conf`, M8e),
    // de celui de timing (`timing`, M8f),
    // `big` non généré à l'époque, ou
    // inscrit dans `ADDED_AFTER` (qui ne nomme que des fichiers absents de la fixture). Les
    // entrées ISO BMFF ne sont pas gardées ([`guarded`]).
    let added = |name: &str| ADDED_AFTER.iter().any(|(f, _)| *f == name);
    for e in ma_testkit::all().iter().filter(|e| guarded(e)) {
        assert!(
            old.contains_key(&e.name)
                || e.has("syntax_error")
                || e.has("conf")
                || e.has("timing")
                || e.big
                || added(&e.name),
            "{} absent de la fixture : la régénérer sur c988648",
            e.name
        );
    }
    for (f, why) in ADDED_AFTER {
        assert!(
            !old.contains_key(*f) && ma_testkit::all().iter().any(|e| e.name == *f),
            "ADDED_AFTER : {f} ({why}) présent dans la fixture ou absent du manifeste"
        );
    }
    let entries: Vec<&CorpusEntry> = ma_testkit::all()
        .iter()
        .filter(|e| guarded(e) && old.contains_key(&e.name))
        .collect();
    let mut failures = Vec::new();
    // Les deux niveaux de syntaxe de l'indexation : `IndexOnly` (lancement à la demande, le
    // défaut livré) et `Full` (contrôle avec l'indexation) donnent le même index.
    for level in [SyntaxLevel::IndexOnly, SyntaxLevel::Full] {
        let new = index_corpus(&entries, level);
        let mut used = vec![false; EXCEPTIONS.len()];
        for (name, n) in &new {
            for (at, what) in diff(&old[name], n) {
                match EXCEPTIONS
                    .iter()
                    .position(|(f, first, _)| f == name && *first == at)
                {
                    Some(k) => used[k] = true,
                    None => failures.push(format!("{level:?} {name} : {what}")),
                }
            }
        }
        for ((f, at, why), used) in EXCEPTIONS.iter().zip(&used) {
            // Une exception sur un fichier `big` absent n'a pas pu servir : elle n'est pas jugée.
            if !used && new.contains_key(*f) {
                failures.push(format!("{level:?} exception inutile : {f} @{at} ({why})"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
