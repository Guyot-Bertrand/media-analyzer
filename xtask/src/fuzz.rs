//! Fuzzing des parseurs TS et ES, de l'analyseur TR 101 290, de la lecture des playlists HLS et
//! de l'arbre des boîtes ISO BMFF (`cargo xtask fuzz`).
//!
//! Les cibles `cargo-fuzz` vivent dans `fuzz/` (hors workspace, nightly). La commande prépare un
//! corpus d'amorce (les 64 premiers Kio des fichiers du corpus généré, l'ES vidéo pour les cibles
//! `es_*` vidéo, les ES audio de `ts_tracks` et `ts_ref` pour `es_audio`, les têtes des TS et
//! des ES bruts du corpus pour `es_detect`, les unités des ES du corpus et des flux de conformité
//! pour les cibles différentielles `syn_*`, le début des ES vidéo du corpus pour `es_syntax` et
//! `conform`, les
//! playlists de test de `ma-hls` pour `hls_parse`, la tête des MP4, MOV et fragments du corpus
//! pour `bmff_parse`),
//! lance `cargo +nightly fuzz run` cible par cible, résume l'exécution et échoue si un artefact de
//! plantage apparaît.

use anyhow::Context;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Cibles du dossier `fuzz/fuzz_targets/` (un test vérifie la correspondance).
pub const TARGETS: [&str; 17] = [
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
    "hls_parse",
    "bmff_parse",
    "dash_parse",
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

/// Extrait `cov:` d'une ligne de progression (`#123 REDUCE cov: 456 ft: …`) ou `runs`/`secs` de la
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
    } else if line.starts_with('#') {
        let mut it = line.split_whitespace();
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

/// Amorces de `hls_parse` : les playlists `*.m3u8` de `dir`. Renvoie le nombre de fichiers
/// écrits.
fn seed_hls(dir: &Path, dest: &Path) -> anyhow::Result<usize> {
    seed_fixtures(dir, "m3u8", dest)
}

/// Amorces d'une cible de lecture de manifeste : les fichiers `*.<ext>` de `dir`. Renvoie le
/// nombre de fichiers écrits.
fn seed_fixtures(dir: &Path, ext: &str, dest: &Path) -> anyhow::Result<usize> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == ext))
        .collect();
    files.sort();
    let mut n = 0;
    for p in files {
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
    if target == "hls_parse" {
        return seed_hls(&crate::repo_root().join(HLS_FIXTURES), dest);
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

/// Lance une cible `secs` secondes ; renvoie ses chiffres, ou une erreur si elle plante.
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

fn run_target(
    root: &Path,
    corpus: &Path,
    target: &str,
    secs: u64,
    fresh: bool,
) -> anyhow::Result<Stats> {
    let fuzz_dir = root.join("fuzz");
    let work = WorkCorpus::new(&fuzz_dir, target, fresh)?;
    let seeds = seed(target, corpus, work.path())?;
    println!("==> fuzz {target} : {secs} s, {seeds} amorce(s)");
    if seeds == 0 {
        eprintln!(
            "avertissement : aucune amorce pour {target} (corpus absent : cargo xtask corpus gen)"
        );
    }
    let start = std::time::SystemTime::now();
    let mut child = Command::new("cargo")
        .args(["+nightly", "fuzz", "run", target])
        .arg(work.path())
        .args(["--", "-print_final_stats=1"])
        .arg(format!("-max_total_time={secs}"))
        .arg(format!("-max_len={MAX_LEN}"))
        .current_dir(root)
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stats = Stats::default();
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| anyhow::anyhow!("stderr non capturé"))?;
    for line in BufReader::new(stderr).lines().map_while(Result::ok) {
        eprintln!("{line}");
        absorb_line(&mut stats, &line);
    }
    let exit = child.wait()?;
    let crashes = crash_artifacts(&fuzz_dir, target, start);
    anyhow::ensure!(
        exit.success() && crashes.is_empty(),
        "{target} : plantage ({}) ; entrées dans fuzz/artifacts/{target}/ : {}",
        exit,
        crashes
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    );
    Ok(stats)
}

/// Étape « fuzzing court » de la CI : `SHORT_SECS` par cible si nightly et `cargo-fuzz` sont
/// présents ; sinon un avertissement (D5) et la seule compilation des cibles ([`CHECK_ARGS`]).
/// Renvoie `false` si une cible plante ou ne compile pas.
pub fn short_run(root: &Path) -> anyhow::Result<bool> {
    short_run_with(
        fuzz_available(),
        || check_targets(root),
        || run_with(root, SHORT_SECS, None, true),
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

/// `cargo xtask fuzz` : lance `targets` (toutes si vide) `secs` secondes chacune.
pub fn run(root: &Path, secs: u64, only: Option<&str>) -> anyhow::Result<bool> {
    run_with(root, secs, only, false)
}

/// [`run`] ; `fresh` : corpus temporaire réduit aux amorces (voir [`WorkCorpus`]).
fn run_with(root: &Path, secs: u64, only: Option<&str>, fresh: bool) -> anyhow::Result<bool> {
    let version = match fuzz_available() {
        Ok(v) => v,
        Err(why) => anyhow::bail!("{why} : {INSTALL}"),
    };
    println!("==> fuzz : cargo {version}");
    let targets: Vec<&str> = match only {
        Some(t) => {
            anyhow::ensure!(
                TARGETS.contains(&t),
                "cible inconnue « {t} » (cibles : {})",
                TARGETS.join(", ")
            );
            vec![t]
        }
        None => TARGETS.to_vec(),
    };
    let corpus = crate::corpus::corpus_dir(None);
    let mut ok = true;
    println!("cible       durée  exécutions   exec/s    cov");
    let mut rows = Vec::new();
    for t in targets {
        match run_target(root, &corpus, t, secs, fresh) {
            Ok(s) => rows.push(format!(
                "{t:<10} {:>4} s {:>11} {:>8.0} {:>6}",
                s.secs,
                s.runs,
                s.exec_per_sec(),
                s.cov
            )),
            Err(e) => {
                eprintln!("erreur : {e}");
                ok = false;
                break;
            }
        }
    }
    for r in rows {
        println!("{r}");
    }
    Ok(ok)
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
        assert_eq!(TARGETS.len(), 17);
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
}
