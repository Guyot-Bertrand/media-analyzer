//! `cargo xtask mock record` : enregistrements du mock de M6 (`contract/recordings/`, D8), tirés
//! du corpus généré par l'exemple `record_mock` de `ma-engine` (compilé en `--release`, avec la
//! feature de `ma-ffmpeg` de la libavcodec du système). `--check` enregistre dans
//! `target/mock-check/` et compare aux fichiers commités, sans rien écrire dans le dépôt.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::ci;

/// Options de `mock record`.
#[derive(Debug, Clone, Default, PartialEq, Eq, clap::Args)]
pub struct RecordArgs {
    /// Compare aux enregistrements commités au lieu de les écrire ; échoue sur un écart.
    #[arg(long)]
    pub check: bool,
    /// Un seul fichier (nom du manifeste : `ts_ref`, `tr_cc`, `mpts_3prog`, `es_h264`, `ts_lost`, ou `hls_ts`).
    #[arg(long)]
    pub only: Option<String>,
    /// Dossier des enregistrements (défaut : `contract/recordings`).
    #[arg(long)]
    pub out: Option<PathBuf>,
}

/// Lance l'enregistreur ; avec `--check`, rend `false` (et imprime les écarts) si un
/// enregistrement diffère du fichier commité.
pub fn record(root: &Path, args: &RecordArgs) -> anyhow::Result<bool> {
    let committed = args
        .out
        .clone()
        .unwrap_or_else(|| root.join("contract/recordings"));
    let target = if args.check {
        let dir = root.join("target/mock-check");
        if dir.exists() {
            std::fs::remove_dir_all(&dir)?;
        }
        dir
    } else {
        committed.clone()
    };
    let (version, feature) = ci::libavcodec_feature()?;
    println!("==> FFmpeg : libavcodec {version} ⇒ feature {feature}");
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let features = format!("ma-ffmpeg/{feature}");
    let mut cmd = Command::new(cargo);
    cmd.current_dir(root).args([
        "run",
        "--release",
        "-p",
        "ma-engine",
        "--example",
        "record_mock",
        "--features",
        &features,
        "--",
        "--out",
    ]);
    cmd.arg(&target);
    if let Some(name) = &args.only {
        cmd.args(["--only", name]);
    }
    let status = cmd.status()?;
    anyhow::ensure!(status.success(), "record_mock en échec ({status})");
    if !args.check {
        return Ok(true);
    }
    let differences = compare(&committed, &target, args.only.as_deref())?;
    for d in &differences {
        eprintln!("écart : {d}");
    }
    if differences.is_empty() {
        println!("enregistrements à jour ({})", committed.display());
    } else {
        eprintln!("enregistrements périmés : cargo xtask mock record");
    }
    Ok(differences.is_empty())
}

/// `.json` du dossier, par nom.
fn json_files(dir: &Path) -> anyhow::Result<Vec<String>> {
    let mut names = Vec::new();
    if dir.is_dir() {
        for entry in std::fs::read_dir(dir)? {
            let name = entry?.file_name().to_string_lossy().into_owned();
            if Path::new(&name).extension().is_some_and(|e| e == "json") {
                names.push(name);
            }
        }
    }
    names.sort();
    Ok(names)
}

/// Écarts entre les enregistrements commités et ceux de `fresh` : fichier absent, de trop
/// (sans `only`), ou différent (première ligne qui diffère).
pub fn compare(committed: &Path, fresh: &Path, only: Option<&str>) -> anyhow::Result<Vec<String>> {
    let mut out = Vec::new();
    let produced = json_files(fresh)?;
    anyhow::ensure!(
        !produced.is_empty(),
        "aucun enregistrement produit dans {}",
        fresh.display()
    );
    for name in &produced {
        let new = std::fs::read_to_string(fresh.join(name))?;
        let Ok(old) = std::fs::read_to_string(committed.join(name)) else {
            out.push(format!("{name} : absent de {}", committed.display()));
            continue;
        };
        if old == new {
            continue;
        }
        let line = old
            .lines()
            .zip(new.lines())
            .position(|(a, b)| a != b)
            .unwrap_or_else(|| old.lines().count().min(new.lines().count()));
        out.push(format!(
            "{name} : ligne {} : commité « {} », rejoué « {} »",
            line + 1,
            old.lines().nth(line).unwrap_or("(fin)").trim(),
            new.lines().nth(line).unwrap_or("(fin)").trim()
        ));
    }
    if only.is_none() {
        for name in json_files(committed)? {
            if !produced.contains(&name) {
                out.push(format!("{name} : commité mais plus enregistré"));
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, text: &str) {
        std::fs::write(dir.join(name), text).unwrap();
    }

    /// Dossier temporaire neuf, supprimé au `Drop`.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> TempDir {
            let p = std::env::temp_dir().join(format!("xtask-mock-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            TempDir(p)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn mock_check_fails_on_a_difference() {
        let committed = TempDir::new("committed");
        let fresh = TempDir::new("fresh");
        write(committed.path(), "a.json", "{\n  \"x\": 1\n}\n");
        write(fresh.path(), "a.json", "{\n  \"x\": 1\n}\n");
        assert_eq!(
            compare(committed.path(), fresh.path(), None).unwrap(),
            Vec::<String>::new()
        );
        write(fresh.path(), "a.json", "{\n  \"x\": 2\n}\n");
        let d = compare(committed.path(), fresh.path(), None).unwrap();
        assert_eq!(d.len(), 1);
        assert!(d[0].contains("a.json : ligne 2"), "{d:?}");
        // Fichier de trop dans le dépôt (sans --only), ou absent du dépôt.
        write(fresh.path(), "a.json", "{\n  \"x\": 1\n}\n");
        write(committed.path(), "b.json", "{}\n");
        let d = compare(committed.path(), fresh.path(), None).unwrap();
        assert_eq!(d, ["b.json : commité mais plus enregistré"]);
        assert_eq!(
            compare(committed.path(), fresh.path(), Some("a")).unwrap(),
            Vec::<String>::new()
        );
        write(fresh.path(), "c.json", "{}\n");
        let d = compare(committed.path(), fresh.path(), Some("c")).unwrap();
        assert_eq!(d.len(), 1);
        assert!(d[0].starts_with("c.json : absent"), "{d:?}");
        // Rien d'enregistré : erreur, jamais un succès vide.
        let empty = TempDir::new("empty");
        assert!(compare(committed.path(), empty.path(), None).is_err());
    }
}
