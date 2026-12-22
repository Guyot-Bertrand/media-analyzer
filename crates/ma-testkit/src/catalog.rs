//! Vérification des catalogues Fluent (`locales/{fr,en}/engine.ftl`) contre les messages déclarés.

use std::collections::BTreeSet;
use std::path::Path;

use fluent_syntax::ast::{
    CallArguments, Entry, Expression, InlineExpression, Pattern, PatternElement,
};
use fluent_syntax::parser;
use ma_core::{CONTEXT_PARAMS, MsgDef};

const LANGS: [&str; 2] = ["fr", "en"];

fn vars_in_pattern(p: &Pattern<&str>, out: &mut BTreeSet<String>) {
    for el in &p.elements {
        if let PatternElement::Placeable { expression } = el {
            vars_in_expression(expression, out);
        }
    }
}

fn vars_in_args(a: &CallArguments<&str>, out: &mut BTreeSet<String>) {
    for e in &a.positional {
        vars_in_inline(e, out);
    }
    for n in &a.named {
        vars_in_inline(&n.value, out);
    }
}

fn vars_in_inline(e: &InlineExpression<&str>, out: &mut BTreeSet<String>) {
    match e {
        InlineExpression::VariableReference { id } => {
            out.insert(id.name.to_string());
        }
        InlineExpression::FunctionReference { arguments, .. } => vars_in_args(arguments, out),
        InlineExpression::TermReference {
            arguments: Some(a), ..
        } => vars_in_args(a, out),
        InlineExpression::Placeable { expression } => vars_in_expression(expression, out),
        _ => {}
    }
}

fn vars_in_expression(e: &Expression<&str>, out: &mut BTreeSet<String>) {
    match e {
        Expression::Inline(i) => vars_in_inline(i, out),
        Expression::Select { selector, variants } => {
            vars_in_inline(selector, out);
            for v in variants {
                vars_in_pattern(&v.value, out);
            }
        }
    }
}

/// Message d'un catalogue : identifiant, variables utilisées et texte (placeables normalisés).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogEntry {
    pub id: String,
    pub vars: BTreeSet<String>,
    /// Texte du message et de ses attributs ; une variable devient `{$nom}`, toute autre
    /// expression un marqueur stable : sert à comparer deux langues, pas à l'affichage.
    pub text: String,
}

fn text_in_pattern(p: &Pattern<&str>, out: &mut String) {
    for el in &p.elements {
        match el {
            PatternElement::TextElement { value } => out.push_str(value),
            PatternElement::Placeable { expression } => {
                out.push('{');
                text_in_expression(expression, out);
                out.push('}');
            }
        }
    }
}

fn text_in_expression(e: &Expression<&str>, out: &mut String) {
    match e {
        Expression::Inline(InlineExpression::VariableReference { id }) => {
            out.push('$');
            out.push_str(id.name);
        }
        Expression::Inline(InlineExpression::MessageReference { id, .. }) => out.push_str(id.name),
        Expression::Inline(InlineExpression::StringLiteral { value }) => out.push_str(value),
        Expression::Inline(_) => out.push('?'),
        Expression::Select { selector, variants } => {
            text_in_expression(&Expression::Inline(selector.clone()), out);
            for v in variants {
                out.push('[');
                out.push_str(if v.default { "*" } else { "" });
                text_in_pattern(&v.value, out);
                out.push(']');
            }
        }
    }
}

/// Lit un catalogue : identifiant de message → variables utilisées et texte.
///
/// # Errors
/// Fichier illisible ou entrée Fluent invalide.
pub fn read_entries(path: &Path) -> Result<Vec<CatalogEntry>, String> {
    let src = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let res = parser::parse(src.as_str()).map_err(|(_, errs)| {
        format!(
            "{}: {} erreur(s) de syntaxe Fluent",
            path.display(),
            errs.len()
        )
    })?;
    let mut out = Vec::new();
    for entry in &res.body {
        if let Entry::Message(m) = entry {
            let mut vars = BTreeSet::new();
            let mut text = String::new();
            if let Some(p) = &m.value {
                vars_in_pattern(p, &mut vars);
                text_in_pattern(p, &mut text);
            }
            for a in &m.attributes {
                vars_in_pattern(&a.value, &mut vars);
                text.push_str("\n.");
                text.push_str(a.id.name);
                text.push('=');
                text_in_pattern(&a.value, &mut text);
            }
            out.push(CatalogEntry {
                id: m.id.name.to_string(),
                vars,
                text,
            });
        }
    }
    Ok(out)
}

/// Lit un catalogue : identifiant de message → variables utilisées.
fn load(path: &Path) -> Result<Vec<(String, BTreeSet<String>)>, String> {
    Ok(read_entries(path)?
        .into_iter()
        .map(|e| (e.id, e.vars))
        .collect())
}

/// Compare `defs` aux catalogues `locales/<langue>/engine.ftl` : renvoie les écarts (identifiant
/// absent en `fr` ou en `en`, variables différentes de `MsgDef::params`). Vide si tout concorde.
/// Les paramètres de contexte ([`CONTEXT_PARAMS`] : ligne de manifeste, segment…) sont ignorés
/// des deux côtés : ils situent le message sans faire partie de sa phrase.
#[must_use]
pub fn check_catalog(defs: &[MsgDef], locales: &Path) -> Vec<String> {
    let mut issues = Vec::new();
    for lang in LANGS {
        let path = locales.join(lang).join("engine.ftl");
        let catalog = match load(&path) {
            Ok(c) => c,
            Err(e) => {
                issues.push(format!("{lang}: catalogue illisible ({e})"));
                continue;
            }
        };
        for def in defs {
            let Some((_, vars)) = catalog.iter().find(|(id, _)| id == def.id) else {
                issues.push(format!("{}: identifiant absent en {lang}", def.id));
                continue;
            };
            let declared: BTreeSet<String> = def
                .params
                .iter()
                .filter(|p| !CONTEXT_PARAMS.contains(p))
                .map(|s| (*s).to_string())
                .collect();
            let vars: BTreeSet<String> = vars
                .iter()
                .filter(|v| !CONTEXT_PARAMS.contains(&v.as_str()))
                .cloned()
                .collect();
            if vars != declared {
                issues.push(format!(
                    "{}: variables différentes en {lang} (catalogue {vars:?}, déclarées {declared:?})",
                    def.id
                ));
            }
        }
    }
    issues
}

/// Vérifie que le catalogue `path` se lit sans erreur de syntaxe Fluent : une entrée illisible
/// (`Junk`) est ignorée en silence par `@fluent/bundle` côté interface, jamais ici.
///
/// # Errors
/// Le nombre d'erreurs de syntaxe, ou la lecture du fichier en échec.
pub fn check_syntax(path: &Path) -> Result<(), String> {
    load(path).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ma_core::MsgDef;

    /// Les paramètres de contexte (ligne de manifeste…) ne comptent ni côté déclaration ni côté
    /// catalogue ; les autres écarts restent signalés.
    #[test]
    fn context_params_are_ignored_by_check_catalog() {
        let dir = tempfile::tempdir().unwrap();
        for lang in LANGS {
            std::fs::create_dir_all(dir.path().join(lang)).unwrap();
            std::fs::write(
                dir.path().join(lang).join("engine.ftl"),
                "a = Valeur { $x }.\nb = Valeur { $x } ligne { $line }.\nc = { $x }\n",
            )
            .unwrap();
        }
        let defs = [
            MsgDef {
                id: "a",
                params: &["x", "playlist", "line"],
            },
            MsgDef {
                id: "b",
                params: &["x"],
            },
            MsgDef {
                id: "c",
                params: &["x", "y", "segment"],
            },
        ];
        let issues = check_catalog(&defs, dir.path());
        assert_eq!(issues.len(), 2, "{issues:?}");
        assert!(issues.iter().all(|i| i.starts_with("c: ")), "{issues:?}");
    }

    /// Revue finale M6a C-m1 : les catalogues de l'interface et du moteur, dans les deux langues,
    /// n'ont aucune entrée illisible.
    #[test]
    fn every_catalog_parses_without_junk() {
        let locales = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales");
        for lang in LANGS {
            for file in ["ui.ftl", "engine.ftl"] {
                let path = locales.join(lang).join(file);
                assert_eq!(check_syntax(&path), Ok(()), "{}", path.display());
            }
        }
        let junk = std::env::temp_dir().join(format!("ma-junk-{}.ftl", std::process::id()));
        std::fs::write(&junk, "a = { $n ->\n   *[other] x\n}\n}\n").unwrap();
        assert!(check_syntax(&junk).is_err());
        std::fs::remove_file(&junk).unwrap();
    }

    #[ma_trace::covers("I18N.KEYS.01")]
    #[test]
    fn catalog_detects_missing_and_mismatched_keys() {
        let dir = std::env::temp_dir().join(format!("ma-catalog-{}", std::process::id()));
        for l in ["fr", "en"] {
            std::fs::create_dir_all(dir.join(l)).unwrap();
        }
        let w = |l: &str, s: &str| std::fs::write(dir.join(l).join("engine.ftl"), s).unwrap();
        let defs = [
            MsgDef {
                id: "a-ok",
                params: &["pid"],
            },
            MsgDef {
                id: "b-miss",
                params: &[],
            },
        ];
        w("fr", "a-ok = PID { $pid }\nb-miss = x\n");
        w("en", "a-ok = PID { $pid }\n");
        let r = check_catalog(&defs, &dir);
        assert_eq!(r.len(), 1, "{r:?}");
        assert!(r[0].contains("b-miss") && r[0].contains("en"));
        w("fr", "a-ok = PID { $pid } { $extra }\nb-miss = x\n");
        w("en", "a-ok = PID { $pid }\nb-miss = y\n");
        let r = check_catalog(&defs, &dir);
        assert_eq!(r.len(), 1, "{r:?}");
        assert!(r[0].contains("a-ok") && r[0].contains("extra"));
        w("fr", "a-ok = PID { $pid }\nb-miss = x\n");
        assert_eq!(check_catalog(&defs, &dir), Vec::<String>::new());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
