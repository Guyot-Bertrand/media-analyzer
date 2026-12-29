//! Contrôle des catalogues Fluent (`cargo xtask i18n check`) : mêmes clés et mêmes paramètres en
//! français et en anglais, aucune clé inutilisée, aucun texte identique dans les deux langues sans
//! déclaration (`locales/i18n.toml`), une piste de solution par règle de timing ou de buffer.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use ma_testkit::{CatalogEntry, read_entries};
use serde::Deserialize;
use walkdir::WalkDir;

/// Catalogues contrôlés (nom de fichier sous `locales/<langue>/`).
const FILES: [&str; 2] = ["ui", "engine"];

/// Préfixes des règles de timing et de buffer (`engine.ftl`), qui ont chacune une piste.
const HINTED: [&str; 2] = ["tim-", "buf-"];
const HINT: &str = "-hint";

/// Déclarations de `locales/i18n.toml`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    /// Clés dont le texte est volontairement identique en français et en anglais (noms normatifs).
    #[serde(default)]
    same_text: Vec<String>,
    /// Clés composées dans le code : tout identifiant qui commence par `prefix` est utilisé.
    #[serde(default)]
    dynamic_prefixes: Vec<Dynamic>,
    /// Clés composées dans le code : `tb-open-tip` est utilisé quand `tb-open` est cité dans
    /// `file` et que `suffix` vaut `-tip`.
    #[serde(default)]
    dynamic_suffixes: Vec<Dynamic>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Dynamic {
    #[serde(alias = "suffix")]
    prefix: String,
    /// Fichier (relatif à la racine) qui compose la clé.
    file: String,
    /// Forme écrite dans `file` quand elle diffère du préfixe ou du suffixe (`open-${kind}`,
    /// `video-${k}-tip`) ; par défaut, le préfixe ou le suffixe lui-même.
    #[serde(default)]
    needle: Option<String>,
}

/// Fichiers sources où une clé peut être citée : `app/src` et `crates/*/src`, hors tests.
fn source_files(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for base in [root.join("app/src"), root.join("crates")] {
        for e in WalkDir::new(base).into_iter().filter_map(Result::ok) {
            let p = e.path();
            let name = e.file_name().to_string_lossy();
            let rel = p.strip_prefix(root).unwrap_or(p).to_string_lossy();
            let ext_ok = [".ts", ".tsx", ".rs"].iter().any(|x| name.ends_with(x));
            let in_src = rel.starts_with("app/src/") || rel.contains("/src/");
            let is_test = name.contains(".test.")
                || rel.starts_with("app/src/test/")
                || rel.contains("/tests/")
                || name == "tests.rs";
            if e.file_type().is_file() && ext_ok && in_src && !is_test {
                out.push(p.to_path_buf());
            }
        }
    }
    out.sort();
    out
}

/// Texte d'un fichier source sans son module de tests Rust (`#[cfg(test)]` et ce qui suit).
fn production_text(path: &Path) -> String {
    let src = std::fs::read_to_string(path).unwrap_or_default();
    match src.find("#[cfg(test)]") {
        Some(i) if path.extension().is_some_and(|e| e == "rs") => src[..i].to_string(),
        _ => src,
    }
}

/// Identifiants cités entiers dans un texte source (`"clé"`, `'clé'` ou `` `clé` ``) : pas de
/// saut d'une chaîne à l'autre, pour que `` `${t("clé")}` `` soit vu.
fn quoted_strings(text: &str, out: &mut BTreeSet<String>) {
    let b = text.as_bytes();
    for (i, &q) in b.iter().enumerate() {
        if q != b'"' && q != b'\'' && q != b'`' {
            continue;
        }
        let start = i + 1;
        let len = b[start..]
            .iter()
            .take_while(|c| c.is_ascii_alphanumeric() || **c == b'-' || **c == b'_')
            .count();
        if len > 0 && b.get(start + len) == Some(&q) {
            out.insert(text[start..start + len].to_string());
        }
    }
}

/// Un écart par ligne ; vide si les catalogues concordent.
///
/// # Errors
/// Lecture impossible : `locales/i18n.toml` invalide, catalogue illisible.
pub fn check(root: &Path) -> anyhow::Result<Vec<String>> {
    let locales = root.join("locales");
    let cfg_path = locales.join("i18n.toml");
    let cfg: Config = match std::fs::read_to_string(&cfg_path) {
        Ok(s) => toml::from_str(&s).map_err(|e| anyhow::anyhow!("{} : {e}", cfg_path.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Config::default(),
        Err(e) => anyhow::bail!("{} : {e}", cfg_path.display()),
    };

    let mut cited = BTreeSet::new();
    for f in source_files(root) {
        quoted_strings(&production_text(&f), &mut cited);
    }

    // Pour un suffixe : les clés citées par le fichier qui compose la clé, pas par tout le dépôt.
    let mut stems: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for d in &cfg.dynamic_suffixes {
        let mut set = BTreeSet::new();
        quoted_strings(&production_text(&root.join(&d.file)), &mut set);
        stems.insert(d.file.clone(), set);
    }

    let mut issues = Vec::new();
    let mut all_keys = BTreeSet::new();
    for file in FILES {
        let read = |lang: &str| -> anyhow::Result<BTreeMap<String, CatalogEntry>> {
            let p = locales.join(lang).join(format!("{file}.ftl"));
            let v = read_entries(&p).map_err(|e| anyhow::anyhow!(e))?;
            Ok(v.into_iter().map(|e| (e.id.clone(), e)).collect())
        };
        let fr = read("fr")?;
        let en = read("en")?;
        if file == "engine" {
            check_hints("fr", &fr, &mut issues);
            check_hints("en", &en, &mut issues);
        }
        let keys: BTreeSet<&String> = fr.keys().chain(en.keys()).collect();
        for key in keys {
            all_keys.insert(key.clone());
            let (Some(f), Some(e)) = (fr.get(key), en.get(key)) else {
                let lang = if fr.contains_key(key) { "en" } else { "fr" };
                issues.push(format!("{file}.ftl : {key} : clé absente en {lang}"));
                continue;
            };
            if f.vars != e.vars {
                issues.push(format!(
                    "{file}.ftl : {key} : paramètres différents (fr {:?}, en {:?})",
                    f.vars, e.vars
                ));
            }
            if f.text == e.text && !cfg.same_text.contains(key) {
                issues.push(format!(
                    "{file}.ftl : {key} : texte identique en français et en anglais (à traduire, ou à déclarer dans same_text)"
                ));
            }
            if cfg.same_text.contains(key) && f.text != e.text {
                issues.push(format!(
                    "{file}.ftl : {key} : déclarée dans same_text mais les textes diffèrent"
                ));
            }
            let by_prefix = cfg
                .dynamic_prefixes
                .iter()
                .any(|d| key.starts_with(&d.prefix));
            let by_suffix = cfg.dynamic_suffixes.iter().any(|d| {
                key.strip_suffix(&d.prefix).is_some_and(|stem| {
                    !stem.is_empty() && stems.get(&d.file).is_some_and(|c| c.contains(stem))
                })
            });
            if !cited.contains(key) && !by_prefix && !by_suffix {
                issues.push(format!("{file}.ftl : {key} : clé inutilisée"));
            }
        }
    }
    for k in &cfg.same_text {
        if !all_keys.contains(k) {
            issues.push(format!("i18n.toml : same_text : {k} : clé inconnue"));
        }
    }
    check_declarations(root, &cfg, &all_keys, &mut issues);
    Ok(issues)
}

/// Pistes de solution (RPT.HINT.01) : chaque règle de [`HINTED`] en a une, sans paramètre, et chaque
/// piste a sa règle.
fn check_hints(lang: &str, catalog: &BTreeMap<String, CatalogEntry>, issues: &mut Vec<String>) {
    for (key, entry) in catalog {
        if !HINTED.iter().any(|p| key.starts_with(p)) {
            continue;
        }
        let Some(rule) = key.strip_suffix(HINT) else {
            if !catalog.contains_key(&format!("{key}{HINT}")) {
                issues.push(format!(
                    "engine.ftl : {key} : piste {key}{HINT} absente en {lang}"
                ));
            }
            continue;
        };
        if !catalog.contains_key(rule) {
            issues.push(format!("engine.ftl : {key} : piste sans règle en {lang}"));
        }
        if !entry.vars.is_empty() {
            issues.push(format!(
                "engine.ftl : {key} : une piste n'a pas de paramètre ({lang} : {:?})",
                entry.vars
            ));
        }
    }
}

/// Déclarations de préfixes et de suffixes : chacune correspond à une clé, et son fichier contient
/// la forme qui compose la clé.
fn check_declarations(
    root: &Path,
    cfg: &Config,
    all_keys: &BTreeSet<String>,
    issues: &mut Vec<String>,
) {
    for (kind, list) in [
        ("dynamic_prefixes", &cfg.dynamic_prefixes),
        ("dynamic_suffixes", &cfg.dynamic_suffixes),
    ] {
        for d in list {
            let is_prefix = kind == "dynamic_prefixes";
            let matches = all_keys.iter().any(|k| {
                if is_prefix {
                    k.starts_with(&d.prefix)
                } else {
                    k.strip_suffix(&d.prefix).is_some_and(|s| !s.is_empty())
                }
            });
            if !matches {
                issues.push(format!(
                    "i18n.toml : {kind} : « {} » ne correspond à aucune clé",
                    d.prefix
                ));
            }
            let needle = d.needle.as_deref().unwrap_or(&d.prefix);
            match std::fs::read_to_string(root.join(&d.file)) {
                Ok(src) if src.contains(needle) => {}
                Ok(_) => issues.push(format!(
                    "i18n.toml : {kind} : « {} » : {} ne contient pas « {needle} »",
                    d.prefix, d.file
                )),
                Err(_) => issues.push(format!(
                    "i18n.toml : {kind} : « {} » : fichier {} introuvable",
                    d.prefix, d.file
                )),
            }
        }
    }
}

/// `cargo xtask i18n check` : imprime les écarts, `false` s'il y en a.
///
/// # Errors
/// Voir [`check`].
pub fn run(root: &Path) -> anyhow::Result<bool> {
    let issues = check(root)?;
    for i in &issues {
        eprintln!("erreur : {i}");
    }
    if issues.is_empty() {
        println!("catalogues i18n concordants");
    }
    Ok(issues.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ma_trace::covers;

    /// Dépôt fabriqué : catalogues, configuration et une source TS citant `used`.
    struct Fake(PathBuf);

    impl Fake {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("ma-i18n-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            for d in ["locales/fr", "locales/en", "app/src", "crates/c/src"] {
                std::fs::create_dir_all(dir.join(d)).unwrap();
            }
            let f = Self(dir);
            f.put("locales/fr/engine.ftl", "");
            f.put("locales/en/engine.ftl", "");
            f
        }
        fn put(&self, rel: &str, s: &str) {
            std::fs::write(self.0.join(rel), s).unwrap();
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn one(issues: &[String], key: &str) {
        assert_eq!(issues.len(), 1, "{issues:?}");
        assert!(issues[0].contains(key), "{issues:?}");
    }

    #[covers("I18N.KEYS.01")]
    #[test]
    fn missing_key_is_reported() {
        let f = Fake::new("missing");
        f.put("locales/fr/ui.ftl", "a = Un\nb = Deux\n");
        f.put("locales/en/ui.ftl", "a = One\n");
        f.put("app/src/x.tsx", "t(\"a\"); t(\"b\");");
        one(&check(&f.0).unwrap(), "b");
    }

    #[covers("I18N.KEYS.01")]
    #[test]
    fn different_params_are_reported() {
        let f = Fake::new("params");
        f.put("locales/fr/ui.ftl", "a = Un { $n }\n");
        f.put("locales/en/ui.ftl", "a = One { $count }\n");
        f.put("app/src/x.tsx", "t(\"a\");");
        one(&check(&f.0).unwrap(), "a");
    }

    #[covers("I18N.KEYS.01")]
    #[test]
    fn unused_key_is_reported() {
        let f = Fake::new("unused");
        f.put("locales/fr/ui.ftl", "a = Un\nb = Deux\n");
        f.put("locales/en/ui.ftl", "a = One\nb = Two\n");
        f.put("app/src/x.tsx", "t(\"a\");");
        f.put("app/src/x.test.tsx", "t(\"b\");");
        one(&check(&f.0).unwrap(), "b");
    }

    #[covers("I18N.KEYS.01")]
    #[test]
    fn dynamic_key_is_not_reported_as_unused() {
        let f = Fake::new("dynamic");
        f.put(
            "locales/fr/ui.ftl",
            "panel-video = Vidéo\nopen = Ouvrir\nopen-tip = Ouvre\n",
        );
        f.put(
            "locales/en/ui.ftl",
            "panel-video = Video\nopen = Open\nopen-tip = Opens\n",
        );
        f.put("app/src/x.tsx", "t(`panel-${id}`); t(`${k}-tip`);");
        f.put("app/src/y.tsx", "t(\"open\");");
        f.put(
            "locales/i18n.toml",
            "[[dynamic_prefixes]]\nprefix = \"panel-\"\nfile = \"app/src/x.tsx\"\n\
             [[dynamic_suffixes]]\nsuffix = \"-tip\"\nfile = \"app/src/x.tsx\"\n",
        );
        // `open` n'est pas cité par le fichier qui compose `-tip` : `open-tip` reste inutilisée.
        one(&check(&f.0).unwrap(), "open-tip");
        f.put(
            "app/src/x.tsx",
            "t(`panel-${id}`); t(`${k}-tip`); t(\"open\");",
        );
        assert_eq!(check(&f.0).unwrap(), Vec::<String>::new());
    }

    #[covers("I18N.KEYS.01")]
    #[test]
    fn declared_prefix_matching_no_key_is_reported() {
        let f = Fake::new("prefix");
        f.put("locales/fr/ui.ftl", "a = Un\n");
        f.put("locales/en/ui.ftl", "a = One\n");
        f.put("app/src/x.tsx", "t(\"a\"); t(`ghost-${id}`);");
        f.put(
            "locales/i18n.toml",
            "[[dynamic_prefixes]]\nprefix = \"ghost-\"\nfile = \"app/src/x.tsx\"\n",
        );
        one(&check(&f.0).unwrap(), "ghost-");
    }

    #[covers("I18N.KEYS.01")]
    #[test]
    fn identical_text_outside_same_text_is_reported() {
        let f = Fake::new("same");
        f.put("locales/fr/ui.ftl", "a = PID\nb = Un\n");
        f.put("locales/en/ui.ftl", "a = PID\nb = One\n");
        f.put("app/src/x.tsx", "t(\"a\"); t(\"b\");");
        one(&check(&f.0).unwrap(), "a");
        f.put("locales/i18n.toml", "same_text = [\"a\"]\n");
        assert_eq!(check(&f.0).unwrap(), Vec::<String>::new());
    }

    #[covers("I18N.KEYS.01")]
    #[test]
    fn declared_file_not_composing_prefix_is_reported() {
        let f = Fake::new("composing");
        f.put("locales/fr/ui.ftl", "panel-a = Un\nopen-home = Maison\n");
        f.put("locales/en/ui.ftl", "panel-a = One\nopen-home = Home\n");
        f.put("app/src/x.tsx", "t(`panel-${id}`);");
        f.put("app/src/y.tsx", "t(`open-${kind}`);");
        let cfg = |panel_file: &str, needle: &str| {
            format!(
                "[[dynamic_prefixes]]\nprefix = \"panel-\"\nfile = \"{panel_file}\"\n\
                 [[dynamic_prefixes]]\nprefix = \"open-home\"\nfile = \"app/src/y.tsx\"\n{needle}"
            )
        };
        // Le fichier déclaré pour `panel-` ne le compose pas ; `open-home` sans needle non plus.
        f.put("locales/i18n.toml", &cfg("app/src/y.tsx", ""));
        let issues = check(&f.0).unwrap();
        assert_eq!(issues.len(), 2, "{issues:?}");
        assert!(
            issues
                .iter()
                .any(|i| i.contains("panel-") && i.contains("y.tsx"))
        );
        assert!(issues.iter().any(|i| i.contains("open-home")));
        // Fichier juste et needle explicite : plus d'écart.
        f.put(
            "locales/i18n.toml",
            &cfg("app/src/x.tsx", "needle = \"open-${kind}\"\n"),
        );
        assert_eq!(check(&f.0).unwrap(), Vec::<String>::new());
    }

    #[covers("RPT.HINT.01")]
    #[test]
    fn rule_without_hint_is_reported() {
        let f = Fake::new("hint");
        f.put("locales/fr/ui.ftl", "");
        f.put("locales/en/ui.ftl", "");
        f.put(
            "crates/c/src/x.rs",
            r#"["tim-a", "tim-a-hint", "buf-b", "buf-c-hint"]"#,
        );
        let put = |fr: &str, en: &str| {
            f.put("locales/fr/engine.ftl", fr);
            f.put("locales/en/engine.ftl", en);
            check(&f.0).unwrap()
        };
        let (fr, en) = (
            "tim-a = Un\ntim-a-hint = Peut-être\n",
            "tim-a = One\ntim-a-hint = Maybe\n",
        );
        assert_eq!(put(fr, en), Vec::<String>::new());
        let more = |a: &str, b: &str| put(&format!("{fr}{a}"), &format!("{en}{b}"));
        // Règle sans piste, piste sans règle, piste à paramètre : dans chaque langue.
        for (issues, key) in [
            (more("buf-b = Deux\n", "buf-b = Two\n"), "buf-b-hint"),
            (
                more("buf-c-hint = Trois\n", "buf-c-hint = Three\n"),
                "buf-c-hint",
            ),
            (
                put(
                    "tim-a = Un\ntim-a-hint = À { $n }\n",
                    "tim-a = One\ntim-a-hint = At { $n }\n",
                ),
                "tim-a-hint",
            ),
        ] {
            assert_eq!(issues.len(), 2, "{issues:?}");
            assert!(issues.iter().all(|i| i.contains(key)), "{issues:?}");
        }
    }
}
