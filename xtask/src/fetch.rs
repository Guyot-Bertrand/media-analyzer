//! Corpus de conformité public (`cargo xtask corpus fetch`, décision D9).
//!
//! Pour chaque flux de `corpus/public.toml` absent du cache : `curl` de l'archive officielle,
//! SHA-256 comparé à `sha256`, extraction du seul membre `member` (`unzip -p`, sur la sortie
//! standard : rien d'autre de l'archive n'est écrit), SHA-256 comparé à `member_sha256`, écriture
//! de `<cache>/<name>.264` (ou `.265`) ; l'archive est supprimée. `--record` relève les empreintes
//! et les tailles au lieu de les comparer et les écrit dans le manifeste, flux après flux (premier
//! téléchargement seulement : des empreintes déjà figées ne sont remplacées qu'avec
//! `--force-record`).
//!
//! Le flux extrait est plafonné à [`MAX_MEMBER_BYTES`] dans tous les modes (en `--record`,
//! aucune empreinte ne protège d'une bombe zip).
//!
//! Les archives sont des données non sûres : elles ne sont qu'empreintées puis lues par `unzip
//! -p`, dans un dossier de travail propre au flux (`<cache>/.part-<name>/`), effacé ensuite.

use anyhow::{Context, bail};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Catégories que l'union des `covers` doit contenir (plan M4, Tâche 8).
pub const CATEGORIES: [&str; 22] = [
    "multi_slice",
    "fmo",
    "aso",
    "paff",
    "mbaff",
    "field",
    "cavlc",
    "cabac",
    "high10",
    "422",
    "multi_param_sets",
    "sei",
    "scaling_lists",
    "weighted_pred",
    "tiles_uniform",
    "tiles_explicit",
    "dependent_slices",
    "entry_points",
    "main10",
    "rps_inter",
    "long_term",
    "cra_bla",
];

/// Taille maximale d'une archive acceptée par `curl`.
const MAX_ARCHIVE_BYTES: u64 = 100 << 20;

/// Taille maximale du flux extrait (le plus gros du manifeste fait 3 Mo).
pub const MAX_MEMBER_BYTES: u64 = 64 << 20;

/// Empreintes : comparées (`Verify`), relevées pour un flux nouveau (`Record`), ou relevées en
/// remplaçant des empreintes déjà figées (`ForceRecord`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Verify,
    Record,
    ForceRecord,
}

impl Mode {
    fn records(self) -> bool {
        self != Mode::Verify
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    stream: Vec<Stream>,
}

/// Flux du manifeste (voir l'en-tête de `corpus/public.toml`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stream {
    pub name: String,
    pub codec: String,
    pub url: String,
    pub sha256: String,
    pub member: String,
    pub member_sha256: String,
    pub bytes: u64,
    pub member_bytes: u64,
    pub covers: Vec<String>,
    /// `false` : flux que `trace_headers` ne sait pas lire (raison dans `note`), lu par le test
    /// des fautes seulement.
    #[serde(default = "traced")]
    pub trace: bool,
    /// Source, remplacement, repli ; raison d'un `trace = false`.
    pub note: String,
    #[serde(default)]
    pub trace_gap: Vec<TraceGapEntry>,
    #[serde(default)]
    pub expected_fault: Vec<FaultEntry>,
}

/// Écart admis face à `trace_headers` (`[[stream.trace_gap]]`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TraceGapEntry {
    /// Utilisé par `ma-testkit`, qui lit le manifeste avec sa propre structure.
    #[allow(dead_code)]
    pub unit: String,
    pub name: String,
    pub reason: String,
}

/// Faute attendue (`[[stream.expected_fault]]`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FaultEntry {
    pub id: String,
    pub reason: String,
}

fn traced() -> bool {
    true
}

impl Stream {
    /// Nom du fichier gardé dans le cache.
    pub fn file_name(&self) -> String {
        let ext = if self.codec == "hevc" { "265" } else { "264" };
        format!("{}.{ext}", self.name)
    }
}

/// Empreintes et tailles relevées au téléchargement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Digests {
    pub sha256: String,
    pub member_sha256: String,
    pub bytes: u64,
    pub member_bytes: u64,
}

/// Issue de [`fetch_one`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fetched {
    /// Déjà dans le cache : aucun téléchargement.
    Cached,
    Downloaded(Digests),
}

pub fn parse_manifest(text: &str) -> anyhow::Result<Vec<Stream>> {
    Ok(toml::from_str::<Manifest>(text)?.stream)
}

fn is_digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

/// Défauts de forme du manifeste ; `digests = false` admet des empreintes encore vides (avant
/// `--record`).
pub fn check_manifest(streams: &[Stream], digests: bool) -> Vec<String> {
    let mut errors = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for s in streams {
        let n = &s.name;
        if !seen.insert(n.as_str()) {
            errors.push(format!("{n} : nom en double"));
        }
        if n.is_empty() || !n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            errors.push(format!("{n} : nom invalide (lettres, chiffres et « _ »)"));
        }
        if !matches!(s.codec.as_str(), "h264" | "hevc") {
            errors.push(format!("{n} : codec « {} » inconnu (h264, hevc)", s.codec));
        }
        if !s.url.starts_with("https://") {
            errors.push(format!("{n} : url hors https://"));
        }
        if s.member.is_empty() || s.member.starts_with('/') || s.member.contains("..") {
            errors.push(format!("{n} : membre « {} » invalide", s.member));
        }
        if digests {
            for (what, d) in [("sha256", &s.sha256), ("member_sha256", &s.member_sha256)] {
                if !is_digest(d) {
                    errors.push(format!("{n} : {what} n'a pas 64 chiffres hexadécimaux"));
                }
            }
            if s.bytes == 0 || s.member_bytes == 0 {
                errors.push(format!("{n} : tailles non relevées"));
            }
        }
        if s.covers.is_empty() {
            errors.push(format!("{n} : covers vide"));
        }
        if !s.trace && s.note.trim().is_empty() {
            errors.push(format!("{n} : trace = false sans raison dans note"));
        }
        for g in &s.trace_gap {
            if g.reason.trim().is_empty() {
                errors.push(format!("{n} : trace_gap {} sans raison", g.name));
            }
        }
        for f in &s.expected_fault {
            if f.reason.trim().is_empty() {
                errors.push(format!("{n} : expected_fault {} sans raison", f.id));
            }
        }
    }
    errors
}

/// Catégories de [`CATEGORIES`] qu'aucun flux ne couvre.
pub fn missing_categories(streams: &[Stream]) -> Vec<&'static str> {
    CATEGORIES
        .into_iter()
        .filter(|c| !streams.iter().any(|s| s.covers.iter().any(|x| x == c)))
        .collect()
}

/// Cache : `--out`, sinon `$MA_CORPUS_PUBLIC`, sinon `~/media-analyzer-corpus/public`.
pub fn public_dir(out: Option<PathBuf>) -> anyhow::Result<PathBuf> {
    if let Some(p) = out {
        return Ok(p);
    }
    if let Some(p) = std::env::var_os("MA_CORPUS_PUBLIC").filter(|p| !p.is_empty()) {
        return Ok(p.into());
    }
    let home =
        std::env::var_os("HOME").context("HOME non défini : utiliser --out ou MA_CORPUS_PUBLIC")?;
    Ok(PathBuf::from(home).join("media-analyzer-corpus/public"))
}

/// SHA-256 d'un fichier, en hexadécimal minuscule ; et sa taille.
fn sha256_file(path: &Path) -> anyhow::Result<(String, u64)> {
    let mut f =
        std::fs::File::open(path).with_context(|| format!("lecture de {}", path.display()))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    let mut total = 0u64;
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        total += n as u64;
    }
    let hex = h.finalize().iter().fold(String::new(), |mut s, b| {
        use std::fmt::Write;
        let _ = write!(s, "{b:02x}");
        s
    });
    Ok((hex, total))
}

/// Dossier de travail effacé à la sortie, quelle qu'elle soit.
struct Part(PathBuf);

impl Drop for Part {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Extrait `member` de `archive` vers `dest` par `unzip -p`, au plus `cap` octets.
pub fn extract(archive: &Path, member: &str, dest: &Path, cap: u64) -> anyhow::Result<()> {
    let mut child = Command::new("unzip")
        .arg("-p")
        .arg(archive)
        .arg(member)
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .context("unzip introuvable (voir BUILD.md §4)")?;
    let mut out = std::fs::File::create(dest)?;
    let stdout = child.stdout.take().context("sortie de unzip")?;
    let copied = std::io::copy(&mut stdout.take(cap + 1), &mut out);
    if copied.as_ref().is_ok_and(|&n| n > cap) {
        let _ = child.kill();
        let _ = child.wait();
        bail!("membre « {member} » de plus de {cap} octets : extraction arrêtée");
    }
    let status = child.wait()?;
    copied?;
    if !status.success() {
        bail!("membre « {member} » absent de l'archive ({status})");
    }
    Ok(())
}

/// Télécharge et extrait `s` dans `cache` s'il n'y est pas déjà ; voir [`Mode`].
pub fn fetch_one(s: &Stream, cache: &Path, mode: Mode) -> anyhow::Result<Fetched> {
    let dest = cache.join(s.file_name());
    if dest.is_file() {
        return Ok(Fetched::Cached);
    }
    let frozen = is_digest(&s.sha256) && is_digest(&s.member_sha256);
    match mode {
        Mode::Verify if !frozen => bail!(
            "{} : empreintes absentes du manifeste (premier téléchargement : --record)",
            s.name
        ),
        Mode::Record if frozen => bail!(
            "{} : empreintes déjà figées dans le manifeste ; --force-record pour les remplacer",
            s.name
        ),
        _ => {}
    }
    let record = mode.records();
    std::fs::create_dir_all(cache).with_context(|| format!("création de {}", cache.display()))?;
    let part = Part(cache.join(format!(".part-{}", s.name)));
    let _ = std::fs::remove_dir_all(&part.0);
    std::fs::create_dir(&part.0)?;
    let archive = part.0.join("archive.zip");
    let status = Command::new("curl")
        .args(["-fsSL", "--retry", "3", "--proto", "=https,file"])
        .args(["--max-filesize", &MAX_ARCHIVE_BYTES.to_string(), "-o"])
        .arg(&archive)
        .arg(&s.url)
        .status()
        .context("curl introuvable (voir BUILD.md §4)")?;
    if !status.success() {
        bail!(
            "{} : échec du téléchargement de {} ({status})",
            s.name,
            s.url
        );
    }
    let (sha256, bytes) = sha256_file(&archive)?;
    if !record && sha256 != s.sha256 {
        bail!(
            "{} : empreinte de l'archive {sha256} au lieu de {} : archive changée sur le serveur",
            s.name,
            s.sha256
        );
    }
    let member = part.0.join("member");
    extract(&archive, &s.member, &member, MAX_MEMBER_BYTES)
        .map_err(|e| anyhow::anyhow!("{} : {e:#}", s.name))?;
    let (member_sha256, member_bytes) = sha256_file(&member)?;
    if member_bytes == 0 {
        bail!("{} : membre « {} » vide", s.name, s.member);
    }
    if !record && member_sha256 != s.member_sha256 {
        bail!(
            "{} : empreinte du flux {member_sha256} au lieu de {}",
            s.name,
            s.member_sha256
        );
    }
    std::fs::rename(&member, &dest).with_context(|| format!("écriture de {}", dest.display()))?;
    Ok(Fetched::Downloaded(Digests {
        sha256,
        member_sha256,
        bytes,
        member_bytes,
    }))
}

/// Réécrit, dans le texte du manifeste, les empreintes et tailles du flux `name`.
pub fn record(text: &str, name: &str, d: &Digests) -> anyhow::Result<String> {
    let mut out = String::with_capacity(text.len());
    let mut inside = false;
    let mut found = false;
    for line in text.split_inclusive('\n') {
        let t = line.trim_start();
        if t.starts_with("[[stream]]") {
            inside = false;
        }
        if t.starts_with("name = ") && t.trim_end() == format!("name = \"{name}\"") {
            inside = true;
            found = true;
        }
        let eol = if line.ends_with('\n') { "\n" } else { "" };
        let replaced = if !inside {
            None
        } else if t.starts_with("sha256 = ") {
            Some(format!("sha256 = \"{}\"{eol}", d.sha256))
        } else if t.starts_with("member_sha256 = ") {
            Some(format!("member_sha256 = \"{}\"{eol}", d.member_sha256))
        } else if t.starts_with("bytes = ") {
            Some(format!("bytes = {}{eol}", d.bytes))
        } else if t.starts_with("member_bytes = ") {
            Some(format!("member_bytes = {}{eol}", d.member_bytes))
        } else {
            None
        };
        out.push_str(replaced.as_deref().unwrap_or(line));
    }
    if !found {
        bail!("{name} : flux absent du manifeste");
    }
    Ok(out)
}

/// Réécrit dans le manifeste `path` les empreintes et tailles du flux `name`.
pub fn record_into(path: &Path, name: &str, d: &Digests) -> anyhow::Result<()> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("lecture de {}", path.display()))?;
    std::fs::write(path, record(&text, name, d)?)
        .with_context(|| format!("écriture de {}", path.display()))
}

/// Mégaoctets, une décimale.
#[allow(clippy::cast_precision_loss)]
fn mb(bytes: u64) -> String {
    format!("{:.1} Mo", bytes as f64 / 1e6).replace('.', ",")
}

/// `cargo xtask corpus fetch` ; renvoie `false` si un flux a échoué.
pub fn run(
    root: &Path,
    only: Option<&str>,
    out: Option<PathBuf>,
    mode: Mode,
) -> anyhow::Result<bool> {
    let path = root.join("corpus/public.toml");
    let text =
        std::fs::read_to_string(&path).with_context(|| format!("lecture de {}", path.display()))?;
    let streams = parse_manifest(&text)?;
    let errors = check_manifest(&streams, false);
    if !errors.is_empty() {
        bail!("corpus/public.toml invalide :\n{}", errors.join("\n"));
    }
    let missing = missing_categories(&streams);
    if !missing.is_empty() {
        eprintln!(
            "attention : catégories non couvertes : {}",
            missing.join(", ")
        );
    }
    if let Some(o) = only
        && !streams.iter().any(|s| s.name == o)
    {
        bail!("flux « {o} » inconnu de corpus/public.toml");
    }
    let cache = public_dir(out)?;
    let chosen: Vec<&Stream> = streams
        .iter()
        .filter(|s| only.is_none_or(|o| s.name == o))
        .collect();
    fetch_all(&path, &chosen, &cache, mode)
}

/// Télécharge `streams` dans `cache` ; en relevé, écrit les empreintes de chaque flux dans le
/// manifeste `path` dès qu'il est téléchargé. Rend `false` si un flux a échoué.
fn fetch_all(path: &Path, streams: &[&Stream], cache: &Path, mode: Mode) -> anyhow::Result<bool> {
    let (mut ok, mut downloaded, mut kept) = (true, 0u64, 0u64);
    for s in streams {
        match fetch_one(s, cache, mode) {
            Ok(Fetched::Cached) => println!("{} : présent", s.name),
            Ok(Fetched::Downloaded(d)) => {
                println!(
                    "{} : téléchargé ({} ; flux {})",
                    s.name,
                    mb(d.bytes),
                    mb(d.member_bytes)
                );
                downloaded += d.bytes;
                // Écrit tout de suite : un arrêt en route garde les relevés déjà faits.
                if mode.records() {
                    record_into(path, &s.name, &d)?;
                }
            }
            Err(e) => {
                eprintln!("erreur : {e:#}");
                ok = false;
            }
        }
        if let Ok(m) = std::fs::metadata(cache.join(s.file_name())) {
            kept += m.len();
        }
    }
    println!(
        "téléchargé : {} ; gardé : {} dans {}",
        mb(downloaded),
        mb(kept),
        cache.display()
    );
    Ok(ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo_manifest() -> Vec<Stream> {
        parse_manifest(include_str!("../../corpus/public.toml")).expect("corpus/public.toml")
    }

    #[test]
    fn public_manifest_is_well_formed() {
        let streams = repo_manifest();
        let errors = check_manifest(&streams, true);
        assert!(errors.is_empty(), "{errors:#?}");
        assert!(streams.iter().any(|s| s.codec == "h264"));
        assert!(streams.iter().any(|s| s.codec == "hevc"));
    }

    #[test]
    fn coverage_categories_are_all_present() {
        assert_eq!(missing_categories(&repo_manifest()), Vec::<&str>::new());
    }

    #[test]
    fn check_manifest_reports_each_defect() {
        let mut s = repo_manifest()[0].clone();
        s.codec = "vp9".into();
        s.url = "http://x/y.zip".into();
        s.sha256 = "ABC".into();
        s.covers.clear();
        s.member = "../x".into();
        s.trace_gap.push(TraceGapEntry {
            unit: "*".into(),
            name: "x".into(),
            reason: " ".into(),
        });
        s.expected_fault.push(FaultEntry {
            id: "x".into(),
            reason: String::new(),
        });
        s.bytes = 0;
        s.trace = false;
        s.note = String::new();
        let errors = check_manifest(&[s.clone(), s], true);
        let all = errors.join("\n");
        for want in [
            "nom en double",
            "codec « vp9 »",
            "https://",
            "sha256 n'a pas",
            "covers vide",
            "membre « ../x »",
            "trace_gap x sans raison",
            "expected_fault x sans raison",
            "tailles non relevées",
            "trace = false sans raison",
        ] {
            assert!(all.contains(want), "{want} absent de {all}");
        }
        let mut bad = repo_manifest()[0].clone();
        bad.name = "a b".into();
        assert!(check_manifest(&[bad], false)[0].contains("nom invalide"));
    }

    #[test]
    fn missing_categories_lists_the_uncovered() {
        let mut s = repo_manifest()[0].clone();
        s.covers = vec!["fmo".into()];
        let missing = missing_categories(&[s]);
        assert_eq!(missing.len(), CATEGORIES.len() - 1);
        assert!(!missing.contains(&"fmo"));
    }

    #[test]
    fn public_dir_prefers_explicit_out() {
        assert_eq!(public_dir(Some("/x".into())).unwrap(), PathBuf::from("/x"));
        // Sans --out : variable d'environnement ou ~/media-analyzer-corpus/public.
        let d = public_dir(None).unwrap();
        match std::env::var_os("MA_CORPUS_PUBLIC").filter(|p| !p.is_empty()) {
            Some(p) => assert_eq!(d, PathBuf::from(p)),
            None => assert!(d.ends_with("media-analyzer-corpus/public")),
        }
    }

    #[test]
    fn file_name_follows_the_codec() {
        let mut s = repo_manifest()[0].clone();
        s.name = "X".into();
        s.codec = "h264".into();
        assert_eq!(s.file_name(), "X.264");
        s.codec = "hevc".into();
        assert_eq!(s.file_name(), "X.265");
    }

    /// CRC-32 (ISO 3309) d'une archive zip.
    fn crc32(data: &[u8]) -> u32 {
        let mut c = !0u32;
        for &b in data {
            c ^= u32::from(b);
            for _ in 0..8 {
                c = if c & 1 == 1 {
                    (c >> 1) ^ 0xEDB8_8320
                } else {
                    c >> 1
                };
            }
        }
        !c
    }

    /// Archive zip « stockée » (sans compression) des fichiers donnés.
    fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, data) in files {
            let offset = u32::try_from(out.len()).unwrap();
            let (crc, len) = (crc32(data), u32::try_from(data.len()).unwrap());
            let name_len = u16::try_from(name.len()).unwrap();
            let common = |v: &mut Vec<u8>| {
                for x in [20u16, 0, 0, 0, 33] {
                    v.extend(x.to_le_bytes());
                }
                for x in [crc, len, len] {
                    v.extend(x.to_le_bytes());
                }
                v.extend(name_len.to_le_bytes());
                v.extend(0u16.to_le_bytes());
            };
            out.extend(0x0403_4b50u32.to_le_bytes());
            common(&mut out);
            out.extend(name.as_bytes());
            out.extend(*data);
            central.extend(0x0201_4b50u32.to_le_bytes());
            central.extend(20u16.to_le_bytes());
            common(&mut central);
            for x in [0u16, 0, 0] {
                central.extend(x.to_le_bytes());
            }
            central.extend(0u32.to_le_bytes());
            central.extend(offset.to_le_bytes());
            central.extend(name.as_bytes());
        }
        let cd_offset = u32::try_from(out.len()).unwrap();
        let cd_len = u32::try_from(central.len()).unwrap();
        out.extend(central);
        out.extend(0x0605_4b50u32.to_le_bytes());
        let n = u16::try_from(files.len()).unwrap();
        for x in [0u16, 0, n, n] {
            out.extend(x.to_le_bytes());
        }
        out.extend(cd_len.to_le_bytes());
        out.extend(cd_offset.to_le_bytes());
        out.extend(0u16.to_le_bytes());
        out
    }

    /// Dossier temporaire propre au test, effacé à la fin.
    struct Tmp(PathBuf);

    impl Tmp {
        fn new(tag: &str) -> Tmp {
            let p = std::env::temp_dir().join(format!("xtask-fetch-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Tmp(p)
        }
    }

    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const PAYLOAD: &[u8] = b"\0\0\0\x01\x67flux de test";

    /// Flux servi par `file://` depuis `dir`, avec ses empreintes vraies.
    fn served(dir: &Path) -> Stream {
        let archive = dir.join("served.zip");
        std::fs::write(
            &archive,
            zip(&[("doc/readme.txt", b"lisez-moi"), ("doc/X.264", PAYLOAD)]),
        )
        .unwrap();
        let (sha256, _) = sha256_file(&archive).unwrap();
        let mut s = repo_manifest()[0].clone();
        s.name = "X".into();
        s.codec = "h264".into();
        s.url = format!("file://{}", archive.display());
        s.sha256 = sha256;
        s.member = "doc/X.264".into();
        let m = dir.join("m");
        std::fs::write(&m, PAYLOAD).unwrap();
        s.member_sha256 = sha256_file(&m).unwrap().0;
        s
    }

    #[test]
    fn fetch_refuses_a_wrong_digest() {
        let tmp = Tmp::new("wrong");
        let cache = tmp.0.join("cache");
        let mut s = served(&tmp.0);
        s.sha256 = "0".repeat(64);
        let e = fetch_one(&s, &cache, Mode::Verify).unwrap_err().to_string();
        assert!(e.contains("empreinte de l'archive"), "{e}");
        assert_eq!(
            std::fs::read_dir(&cache).unwrap().count(),
            0,
            "cache non vide"
        );
        // Empreinte du membre fausse : même refus, cache vide.
        let mut s = served(&tmp.0);
        s.member_sha256 = "f".repeat(64);
        let e = fetch_one(&s, &cache, Mode::Verify).unwrap_err().to_string();
        assert!(e.contains("empreinte du flux"), "{e}");
        assert_eq!(
            std::fs::read_dir(&cache).unwrap().count(),
            0,
            "cache non vide"
        );
        // Empreintes vides sans --record : refus avant tout téléchargement.
        let mut s = served(&tmp.0);
        s.sha256 = String::new();
        let e = fetch_one(&s, &cache, Mode::Verify).unwrap_err().to_string();
        assert!(e.contains("--record"), "{e}");
    }

    #[test]
    fn fetch_extracts_the_member_once() {
        let tmp = Tmp::new("once");
        let cache = tmp.0.join("cache");
        let s = served(&tmp.0);
        let got = fetch_one(&s, &cache, Mode::Verify).unwrap();
        let Fetched::Downloaded(d) = got else {
            panic!("{got:?}")
        };
        assert_eq!(d.member_bytes, PAYLOAD.len() as u64);
        assert_eq!(d.member_sha256, s.member_sha256);
        assert_eq!(std::fs::read(cache.join("X.264")).unwrap(), PAYLOAD);
        // Seul le flux reste dans le cache : ni archive, ni dossier de travail, ni readme.
        let names: Vec<_> = std::fs::read_dir(&cache)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["X.264"]);
        // Second appel : rien n'est téléchargé (l'archive servie a disparu).
        std::fs::remove_file(tmp.0.join("served.zip")).unwrap();
        assert_eq!(
            fetch_one(&s, &cache, Mode::Verify).unwrap(),
            Fetched::Cached
        );
    }

    #[test]
    fn fetch_reports_a_missing_member_or_archive() {
        let tmp = Tmp::new("missing");
        let cache = tmp.0.join("cache");
        let mut s = served(&tmp.0);
        s.member = "absent.264".into();
        let e = fetch_one(&s, &cache, Mode::Verify).unwrap_err().to_string();
        assert!(e.contains("absent de l'archive"), "{e}");
        let mut s = served(&tmp.0);
        s.url = format!("file://{}/nope.zip", tmp.0.display());
        let e = fetch_one(&s, &cache, Mode::Verify).unwrap_err().to_string();
        assert!(e.contains("échec du téléchargement"), "{e}");
        assert_eq!(std::fs::read_dir(&cache).unwrap().count(), 0);
    }

    #[test]
    fn record_mode_returns_the_digests() {
        let tmp = Tmp::new("record");
        let cache = tmp.0.join("cache");
        let mut s = served(&tmp.0);
        let want = (s.sha256.clone(), s.member_sha256.clone());
        s.sha256 = String::new();
        s.member_sha256 = String::new();
        let Fetched::Downloaded(d) = fetch_one(&s, &cache, Mode::Record).unwrap() else {
            panic!("téléchargement attendu")
        };
        assert_eq!((d.sha256.clone(), d.member_sha256.clone()), want);
        assert!(d.bytes > d.member_bytes);
    }

    #[test]
    fn record_rewrites_only_the_named_stream() {
        let text = "[[stream]]\nname = \"A\"\nsha256 = \"\"\nmember_sha256 = \"\"\nbytes = 0\n\
                    member_bytes = 0\n\n[[stream]]\nname = \"B\"\nsha256 = \"\"\n\
                    member_sha256 = \"\"\nbytes = 0\nmember_bytes = 0\n";
        let d = Digests {
            sha256: "a".repeat(64),
            member_sha256: "b".repeat(64),
            bytes: 12,
            member_bytes: 3,
        };
        let out = record(text, "B", &d).unwrap();
        let (a, b) = out.split_once("name = \"B\"").unwrap();
        assert!(a.contains("sha256 = \"\"\nmember_sha256 = \"\"\nbytes = 0\nmember_bytes = 0"));
        assert!(b.contains(&format!("\nsha256 = \"{}\"\n", "a".repeat(64))));
        assert!(b.contains(&format!("\nmember_sha256 = \"{}\"\n", "b".repeat(64))));
        assert!(b.contains("\nbytes = 12\nmember_bytes = 3\n"));
        assert!(record(text, "C", &d).is_err());
    }

    #[test]
    fn record_refuses_frozen_digests_without_force() {
        let tmp = Tmp::new("frozen");
        let cache = tmp.0.join("cache");
        let s = served(&tmp.0);
        // Empreintes déjà figées et flux absent du cache : --record ne les remplace pas.
        let e = fetch_one(&s, &cache, Mode::Record).unwrap_err().to_string();
        assert!(e.contains("--force-record"), "{e}");
        assert!(!cache.exists() || std::fs::read_dir(&cache).unwrap().count() == 0);
        // --force-record : relevé, comme un premier téléchargement.
        let Fetched::Downloaded(d) = fetch_one(&s, &cache, Mode::ForceRecord).unwrap() else {
            panic!("téléchargement attendu")
        };
        assert_eq!(d.sha256, s.sha256);
    }

    #[test]
    fn extraction_is_capped() {
        let tmp = Tmp::new("cap");
        let archive = tmp.0.join("a.zip");
        std::fs::write(&archive, zip(&[("m", &[7u8; 1000])])).unwrap();
        let dest = tmp.0.join("out");
        let e = extract(&archive, "m", &dest, 999).unwrap_err().to_string();
        assert!(e.contains("plus de 999 octets"), "{e}");
        extract(&archive, "m", &dest, 1000).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), [7u8; 1000]);
    }

    /// Racine de dépôt temporaire : `corpus/public.toml` avec les flux donnés.
    fn root_with(tmp: &Path, streams: &[Stream]) -> PathBuf {
        let root = tmp.join("root");
        std::fs::create_dir_all(root.join("corpus")).unwrap();
        let mut text = String::new();
        for s in streams {
            use std::fmt::Write;
            let _ = write!(
                text,
                "[[stream]]\nname = \"{}\"\ncodec = \"{}\"\nurl = \"{}\"\nsha256 = \"{}\"\n\
                 member = \"{}\"\nmember_sha256 = \"{}\"\nbytes = {}\nmember_bytes = {}\n\
                 covers = [\"fmo\"]\nnote = \"\"\n\n",
                s.name,
                s.codec,
                s.url,
                s.sha256,
                s.member,
                s.member_sha256,
                s.bytes,
                s.member_bytes
            );
        }
        std::fs::write(root.join("corpus/public.toml"), text).unwrap();
        root
    }

    #[test]
    fn record_writes_the_manifest_after_each_stream() {
        let tmp = Tmp::new("each");
        let mut a = served(&tmp.0);
        let want = (a.sha256.clone(), a.member_sha256.clone());
        a.sha256 = String::new();
        a.member_sha256 = String::new();
        let mut b = a.clone();
        b.name = "Y".into();
        b.url = format!("file://{}/nope.zip", tmp.0.display());
        let root = root_with(&tmp.0, &[a, b]);
        let manifest = root.join("corpus/public.toml");
        let path = record_into(
            &manifest,
            "X",
            &Digests {
                sha256: want.0.clone(),
                member_sha256: want.1.clone(),
                bytes: 1,
                member_bytes: 2,
            },
        );
        path.unwrap();
        let text = std::fs::read_to_string(&manifest).unwrap();
        assert!(text.contains(&want.0) && text.contains("member_bytes = 2"));
        // Parcours : X relevé et écrit, Y en échec ; le relevé de X est gardé.
        std::fs::write(&manifest, text.replace(&want.0, "").replace(&want.1, "")).unwrap();
        let streams = parse_manifest(&std::fs::read_to_string(&manifest).unwrap()).unwrap();
        let chosen: Vec<&Stream> = streams.iter().collect();
        let ok = fetch_all(&manifest, &chosen, &tmp.0.join("cache"), Mode::Record).unwrap();
        assert!(!ok);
        let text = std::fs::read_to_string(&manifest).unwrap();
        let (x, y) = text.split_once("name = \"Y\"").unwrap();
        assert!(x.contains(&want.0) && x.contains(&want.1), "{x}");
        assert!(y.contains("sha256 = \"\""), "{y}");
    }
}
