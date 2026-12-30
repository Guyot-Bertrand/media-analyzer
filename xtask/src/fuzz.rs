//! Fuzzing des parseurs TS et ES, de l'analyseur TR 101 290, de la lecture des playlists HLS et
//! de l'arbre des boîtes ISO BMFF (`cargo xtask fuzz`).
//!
//! Les cibles `cargo-fuzz` vivent dans `fuzz/` (hors workspace, nightly). La commande prépare un
//! corpus d'amorce (les 64 premiers Kio des fichiers du corpus généré, l'ES vidéo pour les cibles
//! `es_*` vidéo, les ES audio de `ts_tracks` et `ts_ref` pour `es_audio`, les têtes des TS et
//! des ES bruts du corpus pour `es_detect`, les unités des ES du corpus et des flux de conformité
//! pour les cibles différentielles `syn_*`, le début des ES vidéo du corpus pour `es_syntax` et
//! `conform`, des octets quelconques pour `timing` et `buffers`, les
//! playlists de test de `ma-hls` pour `hls_parse` et, avec les MPD de test, pour `copy_rewrite`, la tête des MP4, MOV et fragments du corpus
//! pour `bmff_parse`),
//! construit les cibles (`cargo +nightly fuzz build`), lance `cargo +nightly fuzz run` à raison de
//! `--jobs` cibles à la fois (sortie de chacune dans `target/fuzz-logs/<cible>.log`), résume
//! l'exécution et échoue, après la dernière cible, si l'une d'elles sort en erreur, dépasse son
//! délai ou écrit un artefact de plantage.

use anyhow::Context;
use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Cibles du dossier `fuzz/fuzz_targets/` (un test vérifie la correspondance).
pub const TARGETS: [&str; 21] = [
    "ts_scan",
    "ts_scan_events",
    "ts_index",
    "tr_analyzer",
    "es_h264",
    "es_hevc",
    "es_mpeg2",
    "es_audio",
    "es_detect",
    "syn_h264",
    "syn_hevc",
    "syn_mpeg2",
    "es_syntax",
    "conform",
    "timing",
    "buffers",
    "hls_parse",
    "bmff_parse",
    "dash_parse",
    "copy_table",
    "copy_rewrite",
];
/// Durée par défaut d'une session (secondes).
pub const DEFAULT_SECS: u64 = 600;
/// Durée de l'étape de fuzzing court de la CI (secondes par cible).
pub const SHORT_SECS: u64 = 20;
/// Taille d'une amorce : les 64 premiers Kio d'un fichier.
const SEED_BYTES: usize = 64 << 10;
/// Taille maximale d'une entrée générée par libFuzzer.
const MAX_LEN: usize = SEED_BYTES;

/// Noms (sans extension) des fichiers `.rs` de `dir`.
#[cfg(test)]
pub fn targets_in(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "rs"))
        .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .collect();
    v.sort();
    v
}

/// Version de `cargo +nightly --version` (« cargo 1.97.0-nightly (…) ») ; `None` si ce n'est pas
/// un cargo nightly.
pub fn parse_nightly_version(output: &str) -> Option<String> {
    let v = output
        .trim()
        .strip_prefix("cargo ")?
        .split_whitespace()
        .next()?;
    v.contains("-nightly").then(|| v.to_owned())
}

/// Version du nightly installé, `None` s'il est absent.
pub fn nightly_version() -> Option<String> {
    let out = Command::new("cargo")
        .args(["+nightly", "--version"])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| parse_nightly_version(&String::from_utf8_lossy(&out.stdout)))
        .flatten()
}

/// Installation du fuzzing (message commun aux deux absences).
const INSTALL: &str = "rustup toolchain install nightly --profile minimal ; cargo install cargo-fuzz --locked (BUILD.md)";

/// Compilation des cibles sans fuzzing, sur la chaîne courante (stable) : une casse d'API des
/// crates se voit en CI même sans nightly.
const CHECK_ARGS: [&str; 5] = [
    "check",
    "--manifest-path",
    "fuzz/Cargo.toml",
    "--bins",
    "--locked",
];

/// Étapes de `cargo xtask ci` sur la crate `fuzz/` (hors workspace, chaîne courante, sans
/// nightly) : formatage, compilation et clippy des cibles et de la bibliothèque, tests de la
/// lecture différentielle commune.
pub const GATE: [(&str, &[&str]); 4] = [
    (
        "formatage des cibles de fuzzing",
        &["fmt", "--manifest-path", "fuzz/Cargo.toml", "--check"],
    ),
    ("compilation des cibles de fuzzing", &CHECK_ARGS),
    (
        "clippy des cibles de fuzzing",
        &[
            "clippy",
            "--manifest-path",
            "fuzz/Cargo.toml",
            "--bins",
            "--lib",
            "--tests",
            "--locked",
            "--",
            "-D",
            "warnings",
        ],
    ),
    (
        "tests de la bibliothèque de fuzzing",
        &[
            "test",
            "--manifest-path",
            "fuzz/Cargo.toml",
            "--lib",
            "--locked",
        ],
    ),
];

/// Version du nightly si le fuzzing est possible ; sinon la raison (`nightly absent`,
/// `cargo-fuzz absent`). `cargo_fuzz` n'est sondé que si nightly est présent.
fn fuzz_status(
    nightly: Option<String>,
    cargo_fuzz: impl FnOnce() -> bool,
) -> Result<String, &'static str> {
    let version = nightly.ok_or("nightly absent")?;
    if cargo_fuzz() {
        Ok(version)
    } else {
        Err("cargo-fuzz absent")
    }
}

/// `cargo +nightly fuzz --version` réussit.
fn cargo_fuzz_installed() -> bool {
    Command::new("cargo")
        .args(["+nightly", "fuzz", "--version"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Version du nightly si nightly et `cargo-fuzz` sont installés ; sinon la raison.
fn fuzz_available() -> Result<String, &'static str> {
    fuzz_status(nightly_version(), cargo_fuzz_installed)
}

/// `cargo check` des cibles (sans nightly) ; faux s'il échoue.
fn check_targets(root: &Path) -> anyhow::Result<bool> {
    println!("==> cibles de fuzzing : cargo {}", CHECK_ARGS.join(" "));
    let status = Command::new("cargo")
        .args(CHECK_ARGS)
        .current_dir(root)
        .status()?;
    if !status.success() {
        eprintln!("échec de l'étape : compilation des cibles de fuzzing ({status})");
    }
    Ok(status.success())
}

/// Chiffres d'une session libFuzzer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stats {
    pub runs: u64,
    pub secs: u64,
    /// Blocs de base couverts (`cov:`).
    pub cov: u64,
}

impl Stats {
    /// Exécutions par seconde.
    #[allow(clippy::cast_precision_loss)]
    pub fn exec_per_sec(&self) -> f64 {
        self.runs as f64 / self.secs.max(1) as f64
    }
}

/// Extrait `cov:` et le nombre d'exécutions d'une ligne de progression (`#123 REDUCE cov: 456
/// ft: …`, seul compte connu après un plantage) ou `runs`/`secs` de la
/// ligne finale (`Done 1234 runs in 10 second(s)`), et les cumule dans `stats`.
pub fn absorb_line(stats: &mut Stats, line: &str) {
    if let Some(rest) = line.strip_prefix("Done ") {
        let mut it = rest.split_whitespace();
        if let (Some(runs), Some("runs"), Some("in"), Some(secs)) =
            (it.next(), it.next(), it.next(), it.next())
        {
            stats.runs = runs.parse().unwrap_or(stats.runs);
            stats.secs = secs.parse().unwrap_or(stats.secs);
        }
    } else if let Some(rest) = line.strip_prefix('#') {
        let mut it = rest.split_whitespace();
        stats.runs = it.next().and_then(|n| n.parse().ok()).unwrap_or(stats.runs);
        while let Some(w) = it.next() {
            if w == "cov:"
                && let Some(n) = it.next().and_then(|n| n.parse().ok())
            {
                stats.cov = n;
            }
        }
    }
}

/// 1er octet des amorces des cibles `es_h264`, `es_hevc`, `es_mpeg2` et `es_audio`, qui le
/// prennent pour la taille des blocs (`sel % 251 + 1`) : blocs de 187 octets. Sans lui, l'ES
/// commençait l'amorce et son `00` donnait des blocs d'un octet (environ 200 exécutions par
/// seconde).
const ES_CHUNK_SELECTOR: u8 = 186;

/// 2e octet des amorces de `es_audio`, qui le prend pour les trous (bit 0) : sans trous.
const AUDIO_GAP_SELECTOR: u8 = 0;

/// Octets de sélection qui précèdent l'ES dans une amorce de `target` (cible `es_*` à blocs).
fn es_selectors(target: &str) -> &'static [u8] {
    if target == "es_audio" {
        &[ES_CHUNK_SELECTOR, AUDIO_GAP_SELECTOR]
    } else {
        &[ES_CHUNK_SELECTOR]
    }
}

/// Format `ffmpeg` (`-f`) de l'ES brut d'une cible `es_*`, et préfixe des fichiers du corpus.
fn es_source(target: &str) -> Option<(&'static str, &'static str)> {
    match target {
        "es_h264" => Some(("h264", "h264_")),
        "es_hevc" => Some(("hevc", "hevc_")),
        "es_mpeg2" => Some(("mpeg2video", "mpeg2_")),
        _ => None,
    }
}

/// Sources des amorces d'une cible `syn_*` : ES brut du corpus généré, extension des flux de
/// conformité publics (`None` : pas de flux de conformité pour la norme).
fn syn_source(target: &str) -> Option<(&'static str, Option<&'static str>)> {
    match target {
        "syn_h264" => Some(("es_h264.h264", Some("264"))),
        "syn_hevc" => Some(("es_hevc.hevc", Some("265"))),
        "syn_mpeg2" => Some(("es_mpeg2.m2v", None)),
        _ => None,
    }
}

/// 1er octet d'une amorce `syn_*` : bit 0, unité entière (`whole`) ; bit 1, contexte amorcé.
const SYN_SELECTOR: u8 = 0b11;
/// Unités gardées en amorces : d'un ES du corpus, d'un flux de conformité.
const SYN_CORPUS_UNITS: usize = 64;
const SYN_PUBLIC_UNITS: usize = 16;

/// Amorces `syn_*` tirées des `max` premières unités de `es` : le sélecteur, puis l'unité avec
/// son code de début `00 00 01` et ses zéros de fin (la cible les découpe avec la règle du
/// découpeur), bornée à `SEED_BYTES` octets.
fn syn_seeds(es: &[u8], max: usize) -> Vec<Vec<u8>> {
    let units = crate::corpus::annexb_units(es);
    let starts: Vec<usize> = units.iter().map(|(p, _)| *p).collect();
    units
        .iter()
        .enumerate()
        .filter(|(_, (_, u))| !u.is_empty())
        .take(max)
        .map(|(k, (p, _))| {
            let end = starts.get(k + 1).map_or(es.len(), |n| n - 3);
            let region = &es[p - 3..end];
            let mut v = vec![SYN_SELECTOR];
            v.extend_from_slice(&region[..region.len().min(SEED_BYTES - 1)]);
            v
        })
        .collect()
}

/// Amorces d'une cible `syn_*` : unités de l'ES du corpus, puis de chaque flux de conformité de
/// `public` (s'il existe). Renvoie le nombre de fichiers écrits.
fn seed_syn(
    target: &str,
    corpus: &Path,
    public: Option<&Path>,
    dest: &Path,
) -> anyhow::Result<usize> {
    let (es_file, public_ext) = syn_source(target).context("cible syn_* inconnue")?;
    std::fs::create_dir_all(dest)?;
    let mut sources: Vec<(PathBuf, usize)> = vec![(corpus.join(es_file), SYN_CORPUS_UNITS)];
    if let (Some(dir), Some(ext)) = (public, public_ext) {
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == ext))
            .collect();
        files.sort();
        sources.extend(files.into_iter().map(|f| (f, SYN_PUBLIC_UNITS)));
    }
    let mut n = 0;
    for (path, max) in sources {
        let Ok(es) = std::fs::read(&path) else {
            continue;
        };
        let stem = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        for (k, s) in syn_seeds(&es, max).iter().enumerate() {
            write_seed(dest, &format!("{stem}_{k:03}"), s)?;
            n += 1;
        }
    }
    Ok(n)
}

/// 1er octet d'une amorce `es_syntax` (`ma_fuzz::run_syntax`) : bits 0–1, la norme ; bits 2
/// et 3, jeux d'amorce et jeux tirés de l'entrée.
const ES_SYNTAX_SELECTOR: u8 = 0b1100;

/// Amorces de `es_syntax` : le début de chaque ES vidéo du corpus (jeux, premières AU), après le
/// sélecteur de sa norme. Renvoie le nombre de fichiers écrits.
fn seed_es_syntax(corpus: &Path, dest: &Path) -> anyhow::Result<usize> {
    let mut n = 0;
    for (codec, name, file) in [
        (0u8, "es_h264", "es_h264.h264"),
        (1, "es_hevc", "es_hevc.hevc"),
        (2, "es_mpeg2", "es_mpeg2.m2v"),
    ] {
        let Ok(es) = std::fs::read(corpus.join(file)) else {
            continue;
        };
        let mut v = vec![ES_SYNTAX_SELECTOR | codec];
        v.extend_from_slice(&es[..es.len().min(SEED_BYTES - 1)]);
        write_seed(dest, name, &v)?;
        n += 1;
    }
    Ok(n)
}

/// Playlists de test de `ma-hls`, amorces de `hls_parse`.
const HLS_FIXTURES: &str = "crates/ma-hls/tests/fixtures";

/// MPD de test de `ma-dash`, amorces de `dash_parse`.
const DASH_FIXTURES: &str = "crates/ma-dash/tests/fixtures";

/// Amorce de `copy_table` : une table valide (le corpus n'en contient pas).
const COPY_TABLE_SEED: &str = "media-analyzer correspondance 1\n\
etat\ten-cours\n\
format\tdash\n\
adresse\thttps://demo:motdepasse@exemple.invalid/a.mpd\n\
copie\t1798502400000000000\n\
direct\tnon\n\
choix\treps=0.0.0,0.0.1\taudio=1\ttext=0\timages=0\n\
manifeste\tmanifest.mpd\torigine/manifest.mpd\t\
000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f\t\
https://exemple.invalid/a.mpd\thttps://exemple.invalid/final/a.mpd\n\
--\n\
copie\tv1/init.mp4\t812\thttps://exemple.invalid/init.mp4\t=\n\
absent\tv1/seg-00004.m4s\thttp-404\thttps://exemple.invalid/4.m4s\t=\n\
attendu\tv1/seg-00005.m4s\t-\thttps://exemple.invalid/5.m4s\t=\n\
distant\t-\t-\tskd://exemple.invalid/cle\t=\n";

/// Amorce de `copy_rewrite` : une source `@refId` citée dans deux `AdaptationSet` qui restent. Les MPD de test
/// n'en ont pas.
const REFID_SEED: &[u8] = include_bytes!("../../fuzz/priming/refid.mpd");
/// Son octet de tête : un MPD, dont la première Representation n'est pas choisie.
const REFID_HEAD: u8 = 7;

/// Amorce de `copy_rewrite` trouvée par elle : une playlist (octet de tête compris) dont une balise a un attribut au
/// nom mal formé qui finit par `URI`.
const NAME_SEED: &[u8] = include_bytes!("../../fuzz/priming/uri-name.m3u8.seed");

/// De même, un MPD dont un texte de plusieurs lignes se lit `file:`.
const FILE_TEXT_SEED: &[u8] = include_bytes!("../../fuzz/priming/file-text.mpd.seed");

/// Amorces de `hls_parse` : les playlists `*.m3u8` de `dir`. Renvoie le nombre de fichiers
/// écrits.
fn seed_hls(dir: &Path, dest: &Path) -> anyhow::Result<usize> {
    seed_fixtures(dir, "m3u8", dest)
}

/// Fichiers `*.<ext>` de `dir`, triés.
fn files_of(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == ext))
        .collect();
    files.sort();
    files
}

/// Amorces d'une cible de lecture de manifeste : les fichiers `*.<ext>` de `dir`. Renvoie le
/// nombre de fichiers écrits.
fn seed_fixtures(dir: &Path, ext: &str, dest: &Path) -> anyhow::Result<usize> {
    let mut n = 0;
    for p in files_of(dir, ext) {
        let name = p
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        write_seed(dest, &name, &std::fs::read(&p)?)?;
        n += 1;
    }
    Ok(n)
}

/// Amorces de `copy_rewrite` : les playlists et les MPD de test, après l'octet qui les distingue.
fn seed_rewrite(root: &Path, dest: &Path) -> anyhow::Result<usize> {
    let mut n = 0;
    for (head, ext, dir) in [(0u8, "m3u8", HLS_FIXTURES), (1, "mpd", DASH_FIXTURES)] {
        for p in files_of(&root.join(dir), ext) {
            let name = p.file_stem().unwrap_or_default().to_string_lossy();
            let seed = [&[head][..], &std::fs::read(&p)?].concat();
            write_seed(dest, &format!("{ext}_{name}"), &seed)?;
            n += 1;
        }
    }
    write_seed(dest, "mpd_refid", &[&[REFID_HEAD][..], REFID_SEED].concat())?;
    write_seed(dest, "m3u8_uri_name", NAME_SEED)?;
    write_seed(dest, "mpd_file_text", FILE_TEXT_SEED)?;
    Ok(n + 3)
}

/// Amorces de `es_audio` : (fichier du corpus, flux audio, format `ffmpeg`).
const AUDIO_SEEDS: [(&str, &str, &str); 5] = [
    ("ts_tracks", "0:a:0", "mp2"),
    ("ts_tracks", "0:a:1", "ac3"),
    ("ts_tracks", "0:a:2", "latm"),
    ("ts_ref", "0:a:0", "adts"),
    ("ts_ref", "0:a:1", "eac3"),
];

/// ES extrait par `ffmpeg -c copy` (outil de génération, jamais le moteur) ; `None` en cas
/// d'échec.
fn ffmpeg_extract(path: &Path, map: &str, fmt: &str, limit: &[&str]) -> Option<Vec<u8>> {
    let o = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-i"])
        .arg(path)
        .args(["-map", map, "-c", "copy"])
        .args(limit)
        .args(["-f", fmt, "-"])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    (o.status.success() && !o.stdout.is_empty()).then_some(o.stdout)
}

/// Amorces de `es_audio` ; renvoie le nombre de fichiers écrits.
fn seed_audio(corpus: &Path, dest: &Path) -> anyhow::Result<usize> {
    let mut n = 0;
    for (name, map, fmt) in AUDIO_SEEDS {
        let path = corpus.join(format!("{name}.ts"));
        if let Some(es) = ffmpeg_extract(&path, map, fmt, &[]) {
            write_seed(dest, &format!("{name}_{fmt}"), &es_seed("es_audio", &es))?;
            n += 1;
        }
    }
    Ok(n)
}

/// Amorce de `target`, cible à taille de blocs choisie par le 1er octet : ses octets de
/// sélection ([`es_selectors`]), puis l'ES (borné à `SEED_BYTES` octets en tout).
fn es_seed(target: &str, es: &[u8]) -> Vec<u8> {
    let sel = es_selectors(target);
    let mut v = Vec::with_capacity(SEED_BYTES);
    v.extend_from_slice(sel);
    v.extend_from_slice(&es[..es.len().min(SEED_BYTES - sel.len())]);
    v
}

fn write_seed(dir: &Path, name: &str, bytes: &[u8]) -> anyhow::Result<()> {
    std::fs::write(dir.join(name), &bytes[..bytes.len().min(SEED_BYTES)])?;
    Ok(())
}

/// Extensions des ES bruts du corpus (`es_*`), amorces de `es_detect` en plus des TS.
fn is_raw_es_seed(target: &str, ext: &std::ffi::OsStr) -> bool {
    target == "es_detect" && ["h264", "hevc", "m2v", "bin"].iter().any(|e| ext == *e)
}

/// Octets de tête des amorces `conform` (`ma_fuzz::run_conform`), après la norme : TS sans
/// descripteur ni perte ; puis descripteurs, Dolby Vision, pertes et PMT qui change.
const CONFORM_HEADS: [(&str, [u8; 4]); 2] = [
    ("plain", [0b1000, 0, 0, 0]),
    ("rough", [0b1100_1000, 7, 0xFF, 0x5A]),
];

/// Amorces de `conform` : l'ES vidéo de chaque TS du corpus dont le nom dit la norme (jeux, SEI HDR,
/// fautes de conformité), sous chaque tête de [`CONFORM_HEADS`].
fn seed_conform(corpus: &Path, dest: &Path) -> anyhow::Result<usize> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(corpus)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "ts"))
        .collect();
    files.sort();
    let mut n = 0;
    for p in files {
        let name = p.file_stem().unwrap_or_default().to_string_lossy();
        let sources = ["es_h264", "es_hevc", "es_mpeg2"].into_iter().zip(0u8..);
        let Some((format, codec)) = sources
            .filter_map(|(t, codec)| Some((es_source(t)?, codec)))
            .find_map(|((format, prefix), codec)| {
                name.starts_with(prefix).then_some((format, codec))
            })
        else {
            continue;
        };
        let Some(es) = ffmpeg_extract(&p, "0:v:0", format, &["-frames:v", "40"]) else {
            continue;
        };
        for (tag, mut head) in CONFORM_HEADS {
            head[0] |= codec;
            let seed = [&head[..], &es[..es.len().min(SEED_BYTES - head.len())]].concat();
            write_seed(dest, &format!("{name}-{tag}"), &seed)?;
            n += 1;
        }
    }
    Ok(n)
}

/// Amorces de `timing` et de `buffers`, qui lisent des nombres : des octets quelconques (générateur à graine fixe),
/// quelques-uns pour chaque modèle.
fn seed_numbers(dest: &Path) -> anyhow::Result<usize> {
    const SEEDS: u64 = 20;
    for seed in 0..SEEDS {
        let mut x = (seed + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut bytes: Vec<u8> = (0..4_096)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x.to_le_bytes()[3]
            })
            .collect();
        bytes[0] = seed.to_le_bytes()[0];
        write_seed(dest, &format!("noise-{seed}"), &bytes)?;
    }
    Ok(usize::try_from(SEEDS)?)
}

/// Amorces de `target` dans `dest` ; renvoie le nombre de fichiers écrits. Un corpus absent donne
/// zéro amorce (avertissement), pas une erreur.
fn seed(target: &str, corpus: &Path, dest: &Path) -> anyhow::Result<usize> {
    std::fs::create_dir_all(dest)?;
    if target == "es_audio" {
        return seed_audio(corpus, dest);
    }
    if target == "es_syntax" {
        return seed_es_syntax(corpus, dest);
    }
    if target == "conform" {
        return seed_conform(corpus, dest);
    }
    if ["timing", "buffers"].contains(&target) {
        return seed_numbers(dest);
    }
    if target == "hls_parse" {
        return seed_hls(&crate::repo_root().join(HLS_FIXTURES), dest);
    }
    if target == "copy_table" {
        write_seed(dest, "table", COPY_TABLE_SEED.as_bytes())?;
        return Ok(1);
    }
    if target == "copy_rewrite" {
        return seed_rewrite(&crate::repo_root(), dest);
    }
    if target == "dash_parse" {
        return seed_fixtures(&crate::repo_root().join(DASH_FIXTURES), "mpd", dest);
    }
    if target == "bmff_parse" {
        return seed_bmff(corpus, dest);
    }
    if syn_source(target).is_some() {
        let public = crate::fetch::public_dir(None);
        return seed_syn(target, corpus, Some(&public), dest);
    }
    let mut files: Vec<PathBuf> = std::fs::read_dir(corpus)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .is_some_and(|e| e == "ts" || is_raw_es_seed(target, e))
        })
        // Les gros fichiers ne servent qu'à la mesure de débit : leurs 64 Kio valent ceux des autres.
        .filter(|p| {
            !p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("uhd_big"))
        })
        .collect();
    files.sort();
    let mut n = 0;
    for p in files {
        let name = p
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        match es_source(target) {
            None => {
                let mut head = Vec::new();
                std::fs::File::open(&p)?
                    .take(SEED_BYTES as u64)
                    .read_to_end(&mut head)?;
                write_seed(dest, &name, &head)?;
                n += 1;
            }
            Some((fmt, prefix)) => {
                if !name.starts_with(prefix) {
                    continue;
                }
                if let Some(es) = ffmpeg_extract(&p, "0:v:0", fmt, &["-frames:v", "40"]) {
                    write_seed(dest, &name, &es_seed(target, &es))?;
                    n += 1;
                }
            }
        }
    }
    Ok(n)
}

/// Extensions des fichiers ISO BMFF du corpus (amorces de `bmff_parse`).
const BMFF_EXTENSIONS: [&str; 4] = ["mp4", "mov", "m4s", "m4a"];

/// Amorces de `bmff_parse` : les `SEED_BYTES` premiers et derniers octets de chaque MP4, MOV ou
/// fragment du corpus (le `moov` d'un fichier sans `+faststart` est en fin), plus des boîtes
/// construites ([`bmff_built_seeds`]).
fn seed_bmff(corpus: &Path, dest: &Path) -> anyhow::Result<usize> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(corpus)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .is_some_and(|e| BMFF_EXTENSIONS.iter().any(|x| e == *x))
        })
        .collect();
    files.sort();
    let mut n = 0;
    for p in &files {
        let (head, tail) = head_and_tail(p)?;
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        write_seed(dest, &name, &head)?;
        n += 1;
        if let Some(tail) = tail {
            write_seed(dest, &format!("{name}.tail"), &tail)?;
            n += 1;
        }
    }
    for (name, bytes) in bmff_built_seeds() {
        write_seed(dest, name, &bytes)?;
        n += 1;
    }
    Ok(n)
}

/// Les `SEED_BYTES` premiers octets de `path` et, s'il est plus long, ses `SEED_BYTES` derniers ;
/// le reste du fichier n'est pas lu (un fichier du corpus peut peser des centaines de Mo).
fn head_and_tail(path: &Path) -> std::io::Result<(Vec<u8>, Option<Vec<u8>>)> {
    use std::io::{Seek, SeekFrom};
    let mut f = std::fs::File::open(path)?;
    let len = f.metadata()?.len();
    let mut head = Vec::new();
    (&mut f).take(SEED_BYTES as u64).read_to_end(&mut head)?;
    if len <= SEED_BYTES as u64 {
        return Ok((head, None));
    }
    f.seek(SeekFrom::Start(len - SEED_BYTES as u64))?;
    let mut tail = Vec::with_capacity(SEED_BYTES);
    f.take(SEED_BYTES as u64).read_to_end(&mut tail)?;
    Ok((head, Some(tail)))
}

/// Boîtes construites que le corpus n'a pas : descriptions de son `QuickTime` v1 et v2, `meta`
/// ISO et `QuickTime`, `uuid`, `largesize`, taille 0, `stsd` à plusieurs entrées.
fn bmff_built_seeds() -> Vec<(&'static str, Vec<u8>)> {
    use ma_testkit::bmff::BoxBuf;
    let leaf = |kind: [u8; 4], n: usize| {
        let mut b = BoxBuf::new(kind);
        b.zeros(n);
        b
    };
    let sound = |version: u16, extra: usize| {
        let mut e = BoxBuf::new(*b"mp4a");
        e.zeros(6).u16(1).u16(version).u16(0).u32(0);
        e.u16(2).u16(16).u16(0xfffe).u16(0).u32(48_000 << 16);
        for _ in 0..extra / 4 {
            e.u32(0x400);
        }
        let mut wave = BoxBuf::new(*b"wave");
        let mut frma = BoxBuf::new(*b"frma");
        frma.fourcc(*b"mp4a");
        wave.child(frma)
            .child(leaf(*b"mp4a", 4))
            .child(leaf(*b"esds", 20))
            .child(BoxBuf::new([0; 4]));
        e.child(wave);
        let mut stsd = BoxBuf::full(*b"stsd", 0, 0);
        stsd.u32(1).child(e);
        let mut stbl = BoxBuf::new(*b"stbl");
        stbl.child(stsd);
        stbl.finish()
    };
    let meta = {
        let mut iso = BoxBuf::full(*b"meta", 0, 0);
        iso.child(leaf(*b"hdlr", 25));
        let mut item = BoxBuf::new(*b"\xa9nam");
        item.child(leaf(*b"data", 12));
        let mut ilst = BoxBuf::new(*b"ilst");
        ilst.child(item);
        iso.child(ilst);
        let mut qt = BoxBuf::new(*b"meta");
        qt.child(leaf(*b"hdlr", 25)).child(leaf(*b"keys", 8));
        let mut udta = BoxBuf::new(*b"udta");
        udta.child(iso).child(qt);
        let mut moov = BoxBuf::new(*b"moov");
        moov.child(udta);
        moov.finish()
    };
    let sizes = {
        let mut uuid = BoxBuf::new(*b"uuid");
        uuid.bytes(&[7; 16]).zeros(8);
        let mut v = uuid.finish();
        v.extend(leaf(*b"free", 8).large().finish());
        v.extend(leaf(*b"mdat", 16).to_end().finish());
        v
    };
    let entries = {
        let mut avc = BoxBuf::new(*b"avc1");
        avc.zeros(78)
            .child(leaf(*b"avcC", 10))
            .child(leaf(*b"pasp", 8));
        let mut hvc = BoxBuf::new(*b"hvc1");
        hvc.zeros(78).child(leaf(*b"hvcC", 23));
        let mut stsd = BoxBuf::full(*b"stsd", 0, 0);
        stsd.u32(3).child(avc).child(hvc).child(leaf(*b"evte", 8));
        stsd.finish()
    };
    vec![
        ("built_qt_sound_v1", sound(1, 16)),
        ("built_qt_sound_v2", sound(2, 36)),
        ("built_meta", meta),
        ("built_sizes", sizes),
        ("built_stsd_entries", entries),
    ]
}

/// Préfixes des artefacts de plantage de libFuzzer (`-artifact_prefix` : `fuzz/artifacts/<cible>/`).
const CRASH_PREFIXES: [&str; 4] = ["crash-", "leak-", "oom-", "timeout-"];
/// Marge sur la date de modification : le noyau date les fichiers avec une horloge grossière,
/// qui peut retarder de quelques millisecondes sur `SystemTime::now()`.
const MTIME_SLACK: std::time::Duration = std::time::Duration::from_secs(1);

/// Artefacts de plantage de `target` écrits depuis `since` (début de l'exécution). Les artefacts
/// plus anciens (plantage d'une session passée, pas encore traité) et les autres fichiers ne
/// sont pas comptés : ils feraient échouer chaque fuzzing court.
fn crash_artifacts(fuzz_dir: &Path, target: &str, since: std::time::SystemTime) -> Vec<PathBuf> {
    std::fs::read_dir(fuzz_dir.join("artifacts").join(target))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            CRASH_PREFIXES.iter().any(|p| name.starts_with(p))
        })
        .filter(|e| {
            e.metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|t| t + MTIME_SLACK >= since)
        })
        .map(|e| e.path())
        .collect()
}

/// Corpus de travail d'une cible : celui de `fuzz/corpus/<cible>` (accumulé d'un long fuzzing à
/// l'autre), ou un dossier temporaire neuf qui ne contient que les amorces (`fresh` : fuzzing
/// court de la CI, dont la durée ne doit pas croître avec le corpus accumulé).
enum WorkCorpus {
    Kept(PathBuf),
    Fresh(PathBuf),
}

impl WorkCorpus {
    fn new(fuzz_dir: &Path, target: &str, fresh: bool) -> anyhow::Result<WorkCorpus> {
        if !fresh {
            return Ok(WorkCorpus::Kept(fuzz_dir.join("corpus").join(target)));
        }
        let dir = std::env::temp_dir().join(format!(
            "ma-fuzz-{target}-{}-{:x}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        std::fs::create_dir_all(&dir)?;
        Ok(WorkCorpus::Fresh(dir))
    }

    fn path(&self) -> &Path {
        match self {
            WorkCorpus::Kept(p) | WorkCorpus::Fresh(p) => p,
        }
    }
}

impl Drop for WorkCorpus {
    fn drop(&mut self) {
        if let WorkCorpus::Fresh(dir) = self
            && let Err(e) = std::fs::remove_dir_all(&*dir)
        {
            eprintln!("avertissement : {} non supprimé : {e}", dir.display());
        }
    }
}

/// Cibles lancées à la fois par défaut (`--jobs`). libFuzzer borne chacune à 2 Go : 6 tiennent
/// dans les 18 Go de la garde de charge.
pub const DEFAULT_JOBS: usize = 5;
/// Borne haute de `--jobs`.
const MAX_JOBS: usize = 8;
/// Délai de la construction des cibles.
const BUILD_LIMIT: Duration = Duration::from_hours(1);
/// Marge du délai d'une cible sur sa durée de fuzzing : lecture du corpus, et plus que le
/// `-timeout` de libFuzzer (1200 s), qui doit écrire son artefact avant l'arrêt.
const TARGET_MARGIN: Duration = Duration::from_mins(25);
/// Délai d'une cible sans durée de fin (`--time 0`).
const UNBOUNDED_LIMIT: Duration = Duration::from_hours(7 * 24);

/// Valeur de `--jobs` : de 1 à [`MAX_JOBS`].
pub fn parse_jobs(v: &str) -> Result<usize, String> {
    v.parse()
        .ok()
        .filter(|n| (1..=MAX_JOBS).contains(n))
        .ok_or_else(|| format!("de 1 à {MAX_JOBS} attendu"))
}

/// Une cible prête à lancer.
struct Job {
    cmd: Command,
    /// Artefacts de plantage écrits par cette exécution.
    crashes: Box<dyn Fn() -> Vec<PathBuf>>,
    /// Gardé jusqu'à la fin de la cible (corpus de travail).
    _keep: Option<WorkCorpus>,
}

/// Résultat d'une cible.
struct Outcome {
    target: String,
    stats: Stats,
    /// Code de retour, signal, ou « délai » ; « - » si la cible n'a pas été menée à son terme.
    code: String,
    log: PathBuf,
    crashes: Vec<PathBuf>,
    /// Raison de la faute ; `None` : réussite.
    fault: Option<String>,
}

impl Outcome {
    fn new(target: &str, logs: &Path) -> Outcome {
        Outcome {
            target: target.to_owned(),
            stats: Stats::default(),
            code: "-".to_owned(),
            log: logs.join(format!("{target}.log")),
            crashes: Vec::new(),
            fault: None,
        }
    }

    /// Ligne du tableau final : durée, exécutions, exec/s, couverture, code de retour.
    fn row(&self) -> String {
        let s = &self.stats;
        format!(
            "{:<14} {:>4} s {:>11} {:>8.0} {:>6} {:>6}",
            self.target,
            s.secs,
            s.runs,
            s.exec_per_sec(),
            s.cov,
            self.code
        )
    }
}

/// Chaque cible en faute, sa raison, sa sortie et ses artefacts.
fn failure_report(outcomes: &[Outcome]) -> String {
    let mut text = String::new();
    for o in outcomes {
        let Some(why) = &o.fault else { continue };
        let artifacts = if o.crashes.is_empty() {
            "aucun".to_owned()
        } else {
            let paths: Vec<String> = o.crashes.iter().map(|p| p.display().to_string()).collect();
            paths.join(", ")
        };
        let _ = writeln!(
            text,
            "erreur : {} : {why}\n  sortie : {}\n  artefact : {artifacts}",
            o.target,
            o.log.display()
        );
    }
    text
}

/// Lance la cible de `outcome` dans son groupe de processus, sortie et erreurs dans son fichier,
/// et remplit ses chiffres, son code et sa faute éventuelle.
fn run_job(outcome: &mut Outcome, mut job: Job, limit: Duration) -> anyhow::Result<()> {
    let log = std::fs::File::create(&outcome.log)
        .with_context(|| format!("création de {}", outcome.log.display()))?;
    job.cmd.stdout(log.try_clone()?).stderr(log);
    let name = format!("fuzz {}", outcome.target);
    let start = Instant::now();
    let ended = crate::proc::status_limited(&name, &mut job.cmd, limit);
    // Lus même après un arrêt : la sortie partielle et un artefact déjà écrit restent utiles.
    let file = std::fs::File::open(&outcome.log)?;
    for line in BufReader::new(file).split(b'\n') {
        absorb_line(&mut outcome.stats, &String::from_utf8_lossy(&line?));
    }
    if outcome.stats.secs == 0 {
        // Pas de ligne finale (plantage, arrêt) : temps écoulé.
        outcome.stats.secs = start.elapsed().as_secs().max(1);
    }
    outcome.crashes = (job.crashes)();
    outcome.fault = match ended? {
        None => {
            "délai".clone_into(&mut outcome.code);
            Some(format!("délai de {} s dépassé", limit.as_secs()))
        }
        Some(status) => {
            outcome.code = match (status.code(), status.signal()) {
                (Some(c), _) => c.to_string(),
                (None, Some(s)) => format!("sig {s}"),
                (None, None) => "?".to_owned(),
            };
            (!status.success() || !outcome.crashes.is_empty())
                .then(|| format!("plantage ({status})"))
        }
    };
    Ok(())
}

/// Construit (`build`), puis lance les cibles préparées par `prepare`, `jobs` à la fois, chacune
/// bornée à `limit`. La faute d'une cible n'arrête pas les autres ; une demande d'arrêt arrête
/// tous les groupes lancés et ne lance plus rien. Résultats dans l'ordre de `targets`.
fn run_parallel(
    targets: &[&str],
    jobs: usize,
    logs: &Path,
    limit: Duration,
    build: &mut Command,
    prepare: &(dyn Fn(&str) -> anyhow::Result<Job> + Sync),
) -> anyhow::Result<Vec<Outcome>> {
    anyhow::ensure!(
        (1..=MAX_JOBS).contains(&jobs),
        "--jobs {jobs} : de 1 à {MAX_JOBS} attendu"
    );
    // Entre deux cibles, aucun groupe n'est inscrit : un Ctrl+C ne doit pas couper court au
    // retrait des corpus temporaires.
    let _hold = crate::proc::hold_exit();
    std::fs::create_dir_all(logs)?;
    anyhow::ensure!(
        crate::proc::run_limited("construction des cibles de fuzzing", build, BUILD_LIMIT)?,
        "construction des cibles de fuzzing en échec (sortie ci-dessus)"
    );
    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..jobs.min(targets.len()) {
            scope.spawn(|| {
                loop {
                    let k = next.fetch_add(1, Ordering::SeqCst);
                    let Some(target) = targets.get(k) else { break };
                    let mut outcome = Outcome::new(target, logs);
                    let run = if crate::proc::stop_requested() {
                        Err(anyhow::anyhow!("arrêt demandé, non lancée"))
                    } else {
                        prepare(target).and_then(|job| run_job(&mut outcome, job, limit))
                    };
                    if let Err(e) = run {
                        outcome.fault = Some(format!("{e:#}"));
                    }
                    println!(
                        "==> fuzz {target} : {}",
                        if outcome.fault.is_none() {
                            "terminé"
                        } else {
                            "en faute"
                        }
                    );
                    done.lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push((k, outcome));
                }
            });
        }
    });
    let mut done = done.into_inner().unwrap_or_else(PoisonError::into_inner);
    done.sort_by_key(|(k, _)| *k);
    Ok(done.into_iter().map(|(_, o)| o).collect())
}

/// Amorces et commande `cargo fuzz run` d'une cible.
fn prepare_target(
    root: &Path,
    corpus: &Path,
    target: &str,
    secs: u64,
    fresh: bool,
) -> anyhow::Result<Job> {
    let fuzz_dir = root.join("fuzz");
    let work = WorkCorpus::new(&fuzz_dir, target, fresh)?;
    let seeds = seed(target, corpus, work.path())?;
    println!("==> fuzz {target} : {secs} s, {seeds} amorce(s)");
    if seeds == 0 {
        eprintln!(
            "avertissement : aucune amorce pour {target} (corpus absent : cargo xtask corpus gen)"
        );
    }
    let mut cmd = Command::new("cargo");
    cmd.args(["+nightly", "fuzz", "run", target])
        .arg(work.path())
        .args(["--", "-print_final_stats=1"])
        .arg(format!("-max_total_time={secs}"))
        .arg(format!("-max_len={MAX_LEN}"))
        .current_dir(root);
    let start = std::time::SystemTime::now();
    let target = target.to_owned();
    Ok(Job {
        cmd,
        crashes: Box::new(move || crash_artifacts(&fuzz_dir, &target, start)),
        _keep: Some(work),
    })
}

/// Étape « fuzzing court » de la CI : `SHORT_SECS` par cible si nightly et `cargo-fuzz` sont
/// présents ; sinon un avertissement (D5) et la seule compilation des cibles ([`CHECK_ARGS`]).
/// Renvoie `false` si une cible plante ou ne compile pas.
pub fn short_run(root: &Path) -> anyhow::Result<bool> {
    short_run_with(
        fuzz_available(),
        || check_targets(root),
        || run_with(root, SHORT_SECS, &[], DEFAULT_JOBS, true),
    )
}

/// [`short_run`], disponibilité du fuzzing (`available`), compilation seule des cibles (`check`)
/// et fuzzing court (`fuzz`) injectés : sans fuzzing, seul `check` est lancé, et son résultat est
/// celui de l'étape.
fn short_run_with(
    available: Result<String, &'static str>,
    check: impl FnOnce() -> anyhow::Result<bool>,
    fuzz: impl FnOnce() -> anyhow::Result<bool>,
) -> anyhow::Result<bool> {
    let version = match available {
        Ok(v) => v,
        Err(why) => {
            eprintln!("avertissement : {why} : fuzzing court non exécuté ({INSTALL})");
            return check();
        }
    };
    println!("==> fuzzing court ({SHORT_SECS} s par cible, amorces seules, cargo {version})");
    let ok = fuzz()?;
    if !ok {
        eprintln!("échec de l'étape : fuzzing court");
    }
    Ok(ok)
}

/// `cargo xtask fuzz` : lance `targets` (toutes si vide) `secs` secondes chacune, `jobs` à la
/// fois.
pub fn run(root: &Path, secs: u64, targets: &[String], jobs: usize) -> anyhow::Result<bool> {
    run_with(root, secs, targets, jobs, false)
}

/// Cibles demandées, dans l'ordre et sans doublon (deux exécutions d'une même cible
/// partageraient corpus et sortie) ; toutes si `only` est vide.
fn select_targets(only: &[String]) -> anyhow::Result<Vec<&'static str>> {
    if only.is_empty() {
        return Ok(TARGETS.to_vec());
    }
    let mut targets = Vec::new();
    for name in only {
        let t = TARGETS.iter().find(|t| **t == name).with_context(|| {
            format!(
                "cible inconnue « {name} » (cibles : {})",
                TARGETS.join(", ")
            )
        })?;
        if !targets.contains(t) {
            targets.push(*t);
        }
    }
    Ok(targets)
}

/// [`run`] ; `fresh` : corpus temporaire réduit aux amorces (voir [`WorkCorpus`]).
fn run_with(
    root: &Path,
    secs: u64,
    only: &[String],
    jobs: usize,
    fresh: bool,
) -> anyhow::Result<bool> {
    let version = match fuzz_available() {
        Ok(v) => v,
        Err(why) => anyhow::bail!("{why} : {INSTALL}"),
    };
    let targets = select_targets(only)?;
    println!("==> fuzz : cargo {version}, {jobs} cible(s) à la fois");
    let corpus = crate::corpus::corpus_dir(None);
    let mut build = Command::new("cargo");
    build.args(["+nightly", "fuzz", "build"]).current_dir(root);
    // `cargo fuzz build` prend une cible ou toutes.
    if let [one] = targets[..] {
        build.arg(one);
    }
    let limit = if secs == 0 {
        UNBOUNDED_LIMIT
    } else {
        Duration::from_secs(secs).saturating_add(TARGET_MARGIN)
    };
    let outcomes = run_parallel(
        &targets,
        jobs,
        &root.join("target/fuzz-logs"),
        limit,
        &mut build,
        &|t| prepare_target(root, &corpus, t, secs, fresh),
    )?;
    println!("cible           durée  exécutions   exec/s    cov   code");
    for o in &outcomes {
        println!("{}", o.row());
    }
    eprint!("{}", failure_report(&outcomes));
    anyhow::ensure!(!crate::proc::stop_requested(), "fuzz : arrêt demandé");
    Ok(outcomes.iter().all(|o| o.fault.is_none()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzz_targets_match_directory() {
        let dir = crate::repo_root().join("fuzz/fuzz_targets");
        let mut on_disk = targets_in(&dir);
        on_disk.sort();
        let mut listed: Vec<String> = TARGETS.iter().map(|t| (*t).to_owned()).collect();
        listed.sort();
        assert_eq!(listed, on_disk);
        assert_eq!(TARGETS.len(), 21);
    }

    /// Jeux d'amorce des cibles `syn_*` (`fuzz/priming/`, inclus par `fuzz/src/lib.rs`) : des
    /// octets des ES du corpus, unités du type attendu.
    #[test]
    fn priming_sets_are_those_of_the_corpus() {
        let corpus = crate::corpus::corpus_dir(None);
        let priming = crate::repo_root().join("fuzz/priming");
        for (file, es_file, types) in [
            ("h264.es", "es_h264.h264", &[7u8, 8][..]),
            ("hevc.es", "es_hevc.hevc", &[32, 33, 34]),
            ("mpeg2.es", "es_mpeg2.m2v", &[0xB3, 0xB5]),
        ] {
            let sets = std::fs::read(priming.join(file)).unwrap();
            let got: Vec<u8> = crate::corpus::annexb_units(&sets)
                .iter()
                .map(|(_, u)| match file {
                    "h264.es" => u[0] & 0x1F,
                    "hevc.es" => (u[0] >> 1) & 0x3F,
                    _ => u[0],
                })
                .collect();
            assert_eq!(got, types, "{file}");
            let Ok(es) = std::fs::read(corpus.join(es_file)) else {
                eprintln!(
                    "corpus absent : lancer cargo xtask corpus gen ({es_file} manquant, \
                     {file} non vérifié)"
                );
                continue;
            };
            assert!(
                es.windows(sets.len()).any(|w| w == sets),
                "fuzz/priming/{file} n'est pas un extrait de {es_file}"
            );
        }
    }

    #[test]
    fn syn_targets_are_seeded_from_units() {
        assert_eq!(syn_source("syn_h264"), Some(("es_h264.h264", Some("264"))));
        assert_eq!(syn_source("syn_hevc"), Some(("es_hevc.hevc", Some("265"))));
        assert_eq!(syn_source("syn_mpeg2"), Some(("es_mpeg2.m2v", None)));
        assert_eq!(syn_source("es_h264"), None);
        // Une amorce par unité : sélecteur (unité entière, contexte amorcé), puis l'unité avec
        // son code de début et ses zéros de fin.
        let es = [
            &[0, 0, 0, 1, 0x67, 0x64, 0, 0][..],
            &[0, 0, 1, 0x68, 0xEE],
            &[0, 0, 1, 0x65, 0x88, 0x84],
        ]
        .concat();
        assert_eq!(
            syn_seeds(&es, 8),
            [
                vec![SYN_SELECTOR, 0, 0, 1, 0x67, 0x64, 0, 0],
                vec![SYN_SELECTOR, 0, 0, 1, 0x68, 0xEE],
                vec![SYN_SELECTOR, 0, 0, 1, 0x65, 0x88, 0x84],
            ]
        );
        assert_eq!(syn_seeds(&es, 2).len(), 2);
        assert_eq!(SYN_SELECTOR & 3, 3);
        let big = [&[0, 0, 1][..], &vec![0x41; 2 * SEED_BYTES]].concat();
        assert_eq!(syn_seeds(&big, 8)[0].len(), SEED_BYTES);
        // Les cibles syn_* ont des amorces tirées des ES du corpus et des flux de conformité.
        let dir = std::env::temp_dir().join(format!("ma-xtask-syn-{}", std::process::id()));
        let (corpus, public, dest) = (dir.join("c"), dir.join("p"), dir.join("d"));
        for d in [&corpus, &public] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(corpus.join("es_h264.h264"), &es).unwrap();
        std::fs::write(public.join("BA1.264"), &es[..9]).unwrap();
        std::fs::write(public.join("X.265"), &es).unwrap();
        let n = seed_syn("syn_h264", &corpus, Some(&public), &dest).unwrap();
        let mut files: Vec<_> = std::fs::read_dir(&dest)
            .unwrap()
            .map(|e| std::fs::read(e.unwrap().path()).unwrap())
            .collect();
        files.sort();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(n, 4);
        assert_eq!(files.len(), 4);
        assert!(files.contains(&vec![SYN_SELECTOR, 0, 0, 1, 0x68, 0xEE]));
    }

    #[test]
    fn bmff_seeds_read_head_and_tail_only() {
        let dir = std::env::temp_dir().join(format!("ma-xtask-bmff-{}", std::process::id()));
        let (corpus, dest) = (dir.join("c"), dir.join("d"));
        std::fs::create_dir_all(&corpus).unwrap();
        // Fichier de 2 × SEED_BYTES + 1000 octets, octet i = i mod 251.
        let big: Vec<u8> = (0..2 * SEED_BYTES + 1000)
            .map(|i| u8::try_from(i % 251).unwrap())
            .collect();
        std::fs::write(corpus.join("big.mp4"), &big).unwrap();
        std::fs::write(corpus.join("small.m4s"), [1, 2, 3]).unwrap();
        std::fs::write(corpus.join("other.ts"), [0x47]).unwrap();
        let (head, tail) = head_and_tail(&corpus.join("big.mp4")).unwrap();
        let n = seed("bmff_parse", &corpus, &dest).unwrap();
        let read = |name: &str| std::fs::read(dest.join(name)).unwrap();
        let (h, t, small) = (read("big.mp4"), read("big.mp4.tail"), read("small.m4s"));
        let small_tail = dest.join("small.m4s.tail").exists();
        let ts = dest.join("other.ts").exists();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(head, big[..SEED_BYTES]);
        assert_eq!(tail.as_deref(), Some(&big[big.len() - SEED_BYTES..]));
        assert_eq!((h, t), (head, tail.unwrap()));
        assert_eq!(small, [1, 2, 3]);
        assert!(!small_tail && !ts);
        assert_eq!(n, 3 + bmff_built_seeds().len());
    }

    #[test]
    fn es_syntax_is_seeded_from_the_corpus_es() {
        // Une amorce par ES du corpus : sélecteur (norme, jeux d'amorce et jeux de l'entrée),
        // puis le début de l'ES (jeux et premières AU).
        let dir = std::env::temp_dir().join(format!("ma-xtask-ess-{}", std::process::id()));
        let (corpus, dest) = (dir.join("c"), dir.join("d"));
        std::fs::create_dir_all(&corpus).unwrap();
        std::fs::write(corpus.join("es_h264.h264"), [0, 0, 1, 0x67]).unwrap();
        std::fs::write(corpus.join("es_mpeg2.m2v"), vec![0xB3; 2 * SEED_BYTES]).unwrap();
        let n = seed("es_syntax", &corpus, &dest).unwrap();
        let read = |name: &str| std::fs::read(dest.join(name)).unwrap();
        let (h264, mpeg2) = (read("es_h264"), read("es_mpeg2"));
        let hevc_absent = !dest.join("es_hevc").exists();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(n, 2);
        assert!(hevc_absent);
        assert_eq!(h264, [ES_SYNTAX_SELECTOR, 0, 0, 1, 0x67]);
        assert_eq!(mpeg2.len(), SEED_BYTES);
        assert_eq!(mpeg2[0], ES_SYNTAX_SELECTOR | 2);
        assert_eq!(ES_SYNTAX_SELECTOR, 0b1100);
    }

    #[test]
    fn conform_is_seeded_from_the_corpus_ts() {
        let corpus = crate::corpus::corpus_dir(None);
        let tmp = std::env::temp_dir().join(format!("ma-xtask-conf-{}", std::process::id()));
        let (one, dest) = (tmp.join("c"), tmp.join("d"));
        std::fs::create_dir_all(&one).unwrap();
        for f in ["hevc_hdr10.ts", "ts_ref.ts"] {
            std::os::unix::fs::symlink(corpus.join(f), one.join(f)).unwrap();
        }
        let n = seed("conform", &one, &dest).unwrap();
        let rough = std::fs::read(dest.join("hevc_hdr10-rough")).unwrap();
        std::fs::remove_dir_all(&tmp).unwrap();
        assert_eq!(n, 2);
        assert_eq!(rough[..4], [0b1100_1001, 7, 0xFF, 0x5A]);
        assert!(rough[4..].starts_with(&[0, 0]) && rough.len() <= SEED_BYTES);
    }

    #[test]
    fn raw_es_files_seed_only_es_detect() {
        use std::ffi::OsStr;
        for ext in ["h264", "hevc", "m2v", "bin"] {
            assert!(is_raw_es_seed("es_detect", OsStr::new(ext)), "{ext}");
            assert!(!is_raw_es_seed("ts_scan", OsStr::new(ext)), "{ext}");
        }
        assert!(!is_raw_es_seed("es_detect", OsStr::new("ts")));
        assert!(!is_raw_es_seed("es_detect", OsStr::new("txt")));
    }

    #[test]
    fn nightly_detection_parses_version() {
        assert_eq!(
            parse_nightly_version("cargo 1.97.0-nightly (abc123def 2026-11-01)\n"),
            Some("1.97.0-nightly".to_owned())
        );
        assert_eq!(parse_nightly_version("cargo 1.95.0 (abc 2026-01-01)"), None);
        assert_eq!(
            parse_nightly_version("error: toolchain 'nightly' is not installed"),
            None
        );
        assert_eq!(parse_nightly_version(""), None);
    }

    #[test]
    fn libfuzzer_output_is_summarised() {
        let mut s = Stats::default();
        absorb_line(
            &mut s,
            "#2\tINITED cov: 120 ft: 300 corp: 2/9Kb exec/s: 0 rss: 40Mb",
        );
        absorb_line(
            &mut s,
            "#9000\tREDUCE cov: 150 ft: 340 corp: 5/20Kb lim: 4096 exec/s: 900",
        );
        absorb_line(&mut s, "Done 9500 runs in 10 second(s)");
        assert_eq!(
            s,
            Stats {
                runs: 9500,
                secs: 10,
                cov: 150
            }
        );
        assert!((s.exec_per_sec() - 950.0).abs() < 1e-9);
    }

    /// Nightly sans `cargo-fuzz` : fuzzing indisponible (et non « no such command: fuzz »).
    #[test]
    fn fuzzing_needs_nightly_and_cargo_fuzz() {
        let v = || Some("1.97.0-nightly".to_owned());
        assert_eq!(fuzz_status(v(), || true), Ok("1.97.0-nightly".to_owned()));
        assert_eq!(fuzz_status(v(), || false), Err("cargo-fuzz absent"));
        assert_eq!(
            fuzz_status(None, || panic!("cargo-fuzz non sondé sans nightly")),
            Err("nightly absent")
        );
    }

    /// Sans fuzzing, l'étape compile les cibles et rend le résultat de cette compilation ; le
    /// fuzzing n'est jamais lancé. Avec le fuzzing, la compilation seule n'est pas lancée.
    #[test]
    fn short_run_checks_targets_when_fuzzing_is_unavailable() {
        use std::cell::Cell;
        for (check_ok, why) in [(true, "nightly absent"), (false, "cargo-fuzz absent")] {
            let checked = Cell::new(false);
            let ok = short_run_with(
                Err(why),
                || {
                    checked.set(true);
                    Ok(check_ok)
                },
                || panic!("fuzzing lancé sans fuzzing disponible"),
            )
            .unwrap();
            assert!(checked.get(), "{why}");
            assert_eq!(ok, check_ok, "{why}");
        }
        for fuzz_ok in [true, false] {
            let ok = short_run_with(
                Ok("1.97.0-nightly".to_owned()),
                || panic!("compilation seule avec le fuzzing disponible"),
                || Ok(fuzz_ok),
            )
            .unwrap();
            assert_eq!(ok, fuzz_ok);
        }
    }

    #[test]
    fn targets_are_checked_without_fuzzing() {
        assert_eq!(
            CHECK_ARGS,
            [
                "check",
                "--manifest-path",
                "fuzz/Cargo.toml",
                "--bins",
                "--locked"
            ]
        );
    }

    /// Les cibles `es_h264`, `es_hevc`, `es_mpeg2` et `es_audio` prennent le 1er octet pour la
    /// taille des blocs (et `es_audio` le 2e pour les trous) : chaque amorce commence par ses
    /// octets de sélection, pas par l'ES (dont le `00` d'un code de début donnait des blocs d'un
    /// octet). Comme les autres tests sur le corpus généré, un fichier absent le fait échouer
    /// (`cargo xtask corpus gen` d'abord) ; un seul fichier par cible (un ou deux `ffmpeg`).
    #[test]
    fn es_seeds_start_with_the_chunk_selector() {
        assert_eq!(usize::from(ES_CHUNK_SELECTOR) % 251 + 1, 187);
        assert_eq!(AUDIO_GAP_SELECTOR & 1, 0, "sans trous pour es_audio");
        let corpus = crate::corpus::corpus_dir(None);
        for (target, file) in [
            ("es_h264", "h264_720p_closed.ts"),
            ("es_hevc", "hevc_720p_cut.ts"),
            ("es_mpeg2", "mpeg2_576i_closed.ts"),
            ("es_audio", "ts_ref.ts"),
        ] {
            let tmp =
                std::env::temp_dir().join(format!("ma-xtask-es-{target}-{}", std::process::id()));
            let (one, dest) = (tmp.join("corpus"), tmp.join("seeds"));
            std::fs::create_dir_all(&one).unwrap();
            let src = corpus.join(file);
            assert!(
                src.exists(),
                "{} absent : lancer cargo xtask corpus gen",
                src.display()
            );
            std::os::unix::fs::symlink(&src, one.join(file)).unwrap();
            let n = seed(target, &one, &dest).unwrap();
            let heads: Vec<(String, Vec<u8>)> = std::fs::read_dir(&dest)
                .unwrap()
                .map(|e| {
                    let e = e.unwrap();
                    let bytes = std::fs::read(e.path()).unwrap();
                    (e.file_name().to_string_lossy().into_owned(), bytes)
                })
                .collect();
            std::fs::remove_dir_all(&tmp).unwrap();
            assert!(n > 0, "{target}");
            let sel = es_selectors(target);
            for (name, bytes) in heads {
                assert_eq!(&bytes[..sel.len()], sel, "{target} : {name}");
                // Puis l'ES.
                assert!(
                    bytes.len() > sel.len() && bytes.len() <= SEED_BYTES,
                    "{target} : {name}"
                );
            }
        }
        assert_eq!(
            es_selectors("es_audio"),
            [ES_CHUNK_SELECTOR, AUDIO_GAP_SELECTOR]
        );
        assert_eq!(es_selectors("es_h264"), [ES_CHUNK_SELECTOR]);
    }

    /// Seuls les artefacts de plantage (`crash-`, `leak-`, `oom-`, `timeout-`) écrits pendant
    /// l'exécution la font échouer : un artefact ancien, ou un autre fichier, n'est pas compté.
    #[test]
    fn only_crash_artifacts_written_during_the_run_count() {
        use std::time::{Duration, SystemTime};
        let fuzz_dir = std::env::temp_dir().join(format!("ma-xtask-art-{}", std::process::id()));
        let dir = fuzz_dir.join("artifacts").join("es_h264");
        std::fs::create_dir_all(&dir).unwrap();
        let start = SystemTime::now();
        let write = |name: &str, age: Option<Duration>| {
            let f = std::fs::File::create(dir.join(name)).unwrap();
            if let Some(age) = age {
                f.set_modified(start - age).unwrap();
            }
        };
        write("crash-old", Some(Duration::from_secs(3600)));
        write("timeout-old", Some(Duration::from_secs(60)));
        for name in [
            "crash-new",
            "leak-new",
            "oom-new",
            "timeout-new",
            "slow-unit-new",
            "notes",
        ] {
            write(name, None);
        }
        let mut got: Vec<String> = crash_artifacts(&fuzz_dir, "es_h264", start)
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        got.sort();
        let none = crash_artifacts(&fuzz_dir, "es_hevc", start);
        std::fs::remove_dir_all(&fuzz_dir).unwrap();
        assert_eq!(got, ["crash-new", "leak-new", "oom-new", "timeout-new"]);
        assert_eq!(none, Vec::<PathBuf>::new());
    }

    #[test]
    fn es_targets_map_to_ffmpeg_formats() {
        assert_eq!(es_source("es_hevc"), Some(("hevc", "hevc_")));
        assert_eq!(es_source("ts_scan"), None);
    }

    /// Dossier d'un essai en parallèle, retiré en fin de test (même sur échec).
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("ma-xtask-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Scratch(dir)
        }

        /// Fausse commande : `script` dans le dossier de l'essai, `$T` = la cible.
        fn sh(&self, target: &str, script: &str) -> Command {
            let mut c = Command::new("sh");
            c.args(["-c", script]).env("T", target).current_dir(&self.0);
            c
        }

        fn job(&self, target: &str, script: &str) -> Job {
            Job {
                cmd: self.sh(target, script),
                crashes: Box::new(Vec::new),
                _keep: None,
            }
        }

        /// Lance `targets` sur le script `script`, construction réussie.
        fn run(&self, targets: &[&str], jobs: usize, script: &str) -> Vec<Outcome> {
            run_parallel(
                targets,
                jobs,
                &self.0.join("logs"),
                LIMIT,
                &mut self.sh("", "true"),
                &|t| Ok(self.job(t, script)),
            )
            .unwrap()
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const LIMIT: Duration = Duration::from_secs(30);

    #[test]
    fn at_most_n_at_once() {
        let s = Scratch::new("atmost");
        std::fs::create_dir(s.0.join("live")).unwrap();
        let out = s.run(
            &["a", "b", "c", "d", "e", "f"],
            3,
            "mkdir live/$T; sleep 0.3; ls live | wc -l >> seen; sleep 0.3; rmdir live/$T",
        );
        assert!(out.iter().all(|o| o.fault.is_none()));
        let seen: Vec<usize> = std::fs::read_to_string(s.0.join("seen"))
            .unwrap()
            .split_whitespace()
            .map(|n| n.parse().unwrap())
            .collect();
        assert_eq!(seen.len(), 6);
        assert_eq!(seen.iter().max(), Some(&3), "{seen:?}");
    }

    #[test]
    fn builds_before_any_run() {
        let s = Scratch::new("build");
        let out = run_parallel(
            &["a", "b"],
            2,
            &s.0.join("logs"),
            LIMIT,
            &mut s.sh("", "sleep 0.3; echo x >> built"),
            &|t| {
                assert!(
                    s.0.join("built").exists(),
                    "{t} préparée avant la construction"
                );
                Ok(s.job(t, "test \"$(wc -l < built)\" -eq 1"))
            },
        )
        .unwrap();
        assert!(out.iter().all(|o| o.fault.is_none()));
        // Échec de construction : tout s'arrête, aucune cible n'est préparée.
        let err = run_parallel(
            &["a"],
            1,
            &s.0.join("logs"),
            LIMIT,
            &mut s.sh("", "exit 101"),
            &|_| panic!("cible préparée après un échec de construction"),
        )
        .err()
        .unwrap();
        assert!(err.to_string().contains("construction"), "{err}");
    }

    #[test]
    fn one_failure_does_not_stop_others() {
        let s = Scratch::new("onefail");
        let out = run_parallel(
            &["a", "b", "c", "d"],
            1,
            &s.0.join("logs"),
            LIMIT,
            &mut s.sh("", "true"),
            &|t| {
                anyhow::ensure!(t != "b", "amorces impossibles");
                Ok(s.job(t, "touch ran-$T; test $T != a"))
            },
        )
        .unwrap();
        for t in ["a", "c", "d"] {
            assert!(s.0.join(format!("ran-{t}")).exists(), "{t}");
        }
        let faults: Vec<bool> = out.iter().map(|o| o.fault.is_some()).collect();
        assert_eq!(faults, [true, true, false, false]);
        assert!(
            out[1]
                .fault
                .as_deref()
                .unwrap()
                .contains("amorces impossibles")
        );
        // Chaque faute nomme la cible, sa sortie et son artefact.
        let report = failure_report(&out);
        assert!(
            report.contains("a :") && report.contains("a.log"),
            "{report}"
        );
        assert!(
            report.contains("b :") && !report.contains("c :"),
            "{report}"
        );
    }

    #[test]
    fn summary_has_exit_code_per_target() {
        let s = Scratch::new("summary");
        let out = run_parallel(
            &["ok", "crash", "quiet"],
            3,
            &s.0.join("logs"),
            LIMIT,
            &mut s.sh("", "true"),
            &|t| {
                let script = "if [ $T = crash ]; then echo '#77 NEW cov: 9' >&2; exit 77; fi; \
                              printf '#5\\tREDUCE cov: 150 ft: 3\\n\\377\\nDone 9500 runs in 10 second(s)\\n' >&2";
                let mut job = s.job(t, script);
                if t == "quiet" {
                    // Sortie 0 mais un artefact : faute quand même.
                    job.crashes = Box::new(|| vec![PathBuf::from("artifacts/quiet/crash-1")]);
                }
                Ok(job)
            },
        )
        .unwrap();
        let cells = |k: usize| {
            out[k]
                .row()
                .split_whitespace()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        assert_eq!(cells(0), ["ok", "10", "s", "9500", "950", "150", "0"]);
        assert_eq!(cells(1)[0], "crash");
        assert_eq!(cells(1)[3], "77", "exécutions lues avant le plantage");
        assert_eq!(cells(1).last().unwrap(), "77");
        assert!(out[0].fault.is_none() && out[1].fault.is_some() && out[2].fault.is_some());
        assert_eq!(cells(2).last().unwrap(), "0");
        assert!(failure_report(&out).contains("artifacts/quiet/crash-1"));
    }

    #[test]
    fn outputs_not_interleaved() {
        let s = Scratch::new("outputs");
        let out = s.run(
            &["a", "b", "c"],
            3,
            "for i in $(seq 50); do echo $T; echo $T >&2; sleep 0.01; done",
        );
        for o in &out {
            let text = std::fs::read_to_string(&o.log).unwrap();
            assert_eq!(text, format!("{}\n", o.target).repeat(100), "{}", o.target);
        }
        assert_ne!(out[0].log, out[1].log);
    }

    #[test]
    fn jobs_out_of_range_refused() {
        assert_eq!(parse_jobs("1"), Ok(1));
        assert_eq!(parse_jobs("8"), Ok(8));
        for bad in ["0", "9", "-1", "deux"] {
            assert!(parse_jobs(bad).is_err(), "{bad}");
        }
        let s = Scratch::new("range");
        for jobs in [0, MAX_JOBS + 1] {
            let r = run_parallel(
                &["a"],
                jobs,
                &s.0.join("logs"),
                LIMIT,
                &mut s.sh("", "touch built"),
                &|_| panic!("cible préparée"),
            );
            assert!(r.is_err(), "{jobs}");
        }
        assert!(!s.0.join("built").exists());
    }

    #[test]
    fn deadline_stops_only_the_late_target() {
        let s = Scratch::new("late");
        let out = run_parallel(
            &["slow", "fast"],
            2,
            &s.0.join("logs"),
            Duration::from_secs(2),
            &mut s.sh("", "true"),
            &|t| Ok(s.job(t, "echo $$ > g-$T; if [ $T = slow ]; then sleep 60; fi")),
        )
        .unwrap();
        assert_eq!(out[0].code, "délai");
        assert!(out[0].fault.is_some() && out[1].fault.is_none());
        let g = std::fs::read_to_string(s.0.join("g-slow")).unwrap();
        assert_eq!(
            crate::proc::live_members(g.trim().parse().unwrap()).unwrap(),
            0
        );
    }

    // `request_stop` est global au processus : ce test demande nextest (voir `proc.rs`).
    #[test]
    fn cancel_kills_every_group() {
        let s = Scratch::new("cancel");
        let groups = || -> Vec<u32> {
            std::fs::read_to_string(s.0.join("groups"))
                .unwrap_or_default()
                .split_whitespace()
                .filter_map(|g| g.parse().ok())
                .collect()
        };
        let out = std::thread::scope(|sc| {
            sc.spawn(|| {
                let deadline = std::time::Instant::now() + LIMIT;
                while groups().len() < 3 && std::time::Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(50));
                }
                crate::proc::request_stop();
            });
            // Chef et petit-fils : le groupe entier doit tomber, pas le seul enfant direct.
            s.run(
                &["a", "b", "c", "d"],
                3,
                "echo $$ >> groups; sleep 60 & sleep 60",
            )
        });
        let groups = groups();
        assert_eq!(groups.len(), 3, "la 4e cible n'est pas lancée");
        for g in groups {
            assert_eq!(crate::proc::live_members(g).unwrap(), 0, "groupe {g}");
        }
        assert!(out.iter().all(|o| o.fault.is_some()));
    }
}
