//! Ligne de commande en français (reports de la 0.6) : erreurs d'usage rendues par
//! [`Francais`] (à la place du `RichFormatter` anglais de clap), modèles de l'aide et lignes
//! d'utilisation écrits ici, options `-h` et `-V` décrites en français. Un usage invalide garde
//! le code 2 de clap ; l'aide et la version sortent avec le code 0, sur la sortie standard.

use std::fmt::Write as _;

use clap::builder::StyledStr;
use clap::error::{ContextKind, ContextValue, ErrorFormatter, ErrorKind};

/// Lignes d'utilisation du binaire (aide et erreurs sans sous-commande), alignées sous la
/// première après le titre « Utilisation : ».
pub const USAGE: &str = "media-analyzer [--static DIR] [FICHIER]
              media-analyzer --browser [--port N] [--no-browser] [--static DIR]
              media-analyzer serve [--port N] [--static DIR]
              media-analyzer url [--port N] [--with-token]";

/// Ligne d'utilisation de `serve`.
pub const USAGE_SERVE: &str = "media-analyzer serve [--port N] [--static DIR]";

/// Ligne d'utilisation de `url`.
pub const USAGE_URL: &str = "media-analyzer url [--port N] [--with-token]";

/// Modèle de l'aide du binaire.
pub const HELP: &str = "\
{about}

Utilisation : {usage}

Arguments :
{positionals}

Options :
{options}

Commandes :
{subcommands}
";

/// Modèle de l'aide d'une sous-commande.
pub const HELP_SUBCOMMAND: &str = "\
{about}

Utilisation : {usage}

Options :
{options}
";

/// Titre de la ligne d'utilisation que clap place dans le contexte d'une erreur.
const CLAP_USAGE: &str = "Usage: ";
/// Titre français, et retrait des lignes suivantes (aligné sous la première).
const USAGE_TITLE: &str = "Utilisation : ";

/// Port d'écoute : entier de 0 à 65535 (même plage que `u16`), message d'erreur en français.
///
/// # Errors
/// Texte qui n'est pas un entier de cette plage.
pub fn port(s: &str) -> Result<u16, String> {
    s.parse()
        .map_err(|_| "nombre entier de 0 à 65535 attendu".to_owned())
}

/// Rendu des erreurs de clap en français : message, suggestion éventuelle, ligne d'utilisation,
/// renvoi à `--help`. Sans couleur.
#[derive(Debug)]
pub struct Francais;

impl ErrorFormatter for Francais {
    fn format_error(error: &clap::error::Error<Self>) -> StyledStr {
        let mut out = String::from("erreur : ");
        out.push_str(&message(error));
        if let Some(ContextValue::String(s)) = error.get(ContextKind::SuggestedArg) {
            let _ = write!(out, "\n\n  vouliez-vous dire « {s} » ?");
        }
        if let Some(ContextValue::String(s)) = error.get(ContextKind::SuggestedSubcommand) {
            let _ = write!(out, "\n\n  vouliez-vous dire la sous-commande « {s} » ?");
        }
        if let Some(ContextValue::StyledStr(usage)) = error.get(ContextKind::Usage) {
            out.push_str("\n\n");
            out.push_str(&usage_fr(&usage.to_string()));
        }
        out.push_str("\n\nPour en savoir plus, essayer « --help ».\n");
        StyledStr::from(out)
    }
}

/// Ligne d'utilisation de clap (`Usage: …`, lignes suivantes en retrait) avec le titre français.
fn usage_fr(usage: &str) -> String {
    let body = usage.strip_prefix(CLAP_USAGE).unwrap_or(usage);
    let indent = " ".repeat(USAGE_TITLE.chars().count());
    let mut out = String::from(USAGE_TITLE);
    for (i, line) in body.lines().enumerate() {
        if i > 0 {
            out.push('\n');
            out.push_str(&indent);
        }
        out.push_str(line.trim_start());
    }
    out
}

/// Message de l'erreur, d'après son genre et son contexte.
fn message(error: &clap::error::Error<Francais>) -> String {
    let text = |k| match error.get(k) {
        Some(ContextValue::String(s)) => Some(s.clone()),
        _ => None,
    };
    let arg = text(ContextKind::InvalidArg);
    let value = text(ContextKind::InvalidValue);
    match error.kind() {
        ErrorKind::UnknownArgument => match arg {
            Some(a) => format!("argument inattendu « {a} »"),
            None => "argument inattendu".to_owned(),
        },
        ErrorKind::InvalidSubcommand => match text(ContextKind::InvalidSubcommand) {
            Some(s) => format!("sous-commande inconnue « {s} »"),
            None => "sous-commande inconnue".to_owned(),
        },
        ErrorKind::InvalidValue => match (arg, value) {
            (Some(a), Some(v)) if v.is_empty() => format!("une valeur est exigée pour « {a} »"),
            (Some(a), Some(v)) => {
                let mut m = format!("valeur « {v} » invalide pour « {a} »");
                if let Some(ContextValue::Strings(valid)) = error.get(ContextKind::ValidValue)
                    && !valid.is_empty()
                {
                    let _ = write!(m, " (valeurs possibles : {})", valid.join(", "));
                }
                m
            }
            _ => "valeur invalide".to_owned(),
        },
        ErrorKind::ValueValidation => {
            let mut m = match (arg, value) {
                (Some(a), Some(v)) => format!("valeur « {v} » invalide pour « {a} »"),
                _ => "valeur invalide".to_owned(),
            };
            // Cause écrite par nos analyseurs de valeur ([`port`]), en français.
            if let Some(cause) = std::error::Error::source(error) {
                let _ = write!(m, " : {cause}");
            }
            m
        }
        ErrorKind::MissingRequiredArgument => match error.get(ContextKind::InvalidArg) {
            Some(ContextValue::Strings(missing)) => {
                let mut m = String::from("arguments obligatoires absents :");
                for a in missing {
                    let _ = write!(m, "\n  {a}");
                }
                m
            }
            _ => "arguments obligatoires absents".to_owned(),
        },
        ErrorKind::ArgumentConflict => conflict(error, arg),
        ErrorKind::NoEquals => match arg {
            Some(a) => format!("un signe « = » est exigé pour donner une valeur à « {a} »"),
            None => "un signe « = » est exigé pour donner une valeur".to_owned(),
        },
        ErrorKind::TooManyValues => match (arg, value) {
            (Some(a), Some(v)) => format!("valeur « {v} » en trop pour « {a} »"),
            _ => "trop de valeurs".to_owned(),
        },
        ErrorKind::TooFewValues | ErrorKind::WrongNumberOfValues => match arg {
            Some(a) => format!("nombre de valeurs incorrect pour « {a} »"),
            None => "nombre de valeurs incorrect".to_owned(),
        },
        ErrorKind::MissingSubcommand | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand => {
            "sous-commande attendue".to_owned()
        }
        ErrorKind::InvalidUtf8 => "argument qui n'est pas de l'UTF-8 valide".to_owned(),
        ErrorKind::Io | ErrorKind::Format => "écriture impossible sur le terminal".to_owned(),
        // Aide, version (rendues par clap, jamais par ce formateur) et genres à venir.
        _ => "ligne de commande invalide".to_owned(),
    }
}

/// Message d'un conflit : argument répété, ou incompatible avec un autre.
fn conflict(error: &clap::error::Error<Francais>, arg: Option<String>) -> String {
    let prior = error.get(ContextKind::PriorArg);
    let Some(a) = arg else {
        return match error.get(ContextKind::InvalidSubcommand) {
            Some(ContextValue::String(s)) => {
                format!("la sous-commande « {s} » ne peut pas être utilisée avec ces arguments")
            }
            _ => "arguments incompatibles".to_owned(),
        };
    };
    match prior {
        Some(ContextValue::String(p)) if *p == a => {
            format!("l'argument « {a} » ne peut pas être répété")
        }
        Some(ContextValue::String(p)) => {
            format!("l'argument « {a} » ne peut pas être utilisé avec « {p} »")
        }
        Some(ContextValue::Strings(ps)) => {
            let mut m = format!("l'argument « {a} » ne peut pas être utilisé avec :");
            for p in ps {
                let _ = write!(m, "\n  {p}");
            }
            m
        }
        _ => format!("l'argument « {a} » ne peut pas être utilisé avec les autres arguments"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Cli;

    /// Erreur `kind` du binaire, contexte `ctx`, rendue en français.
    fn render(kind: ErrorKind, ctx: &[(ContextKind, ContextValue)]) -> String {
        let cmd = <Cli as clap::CommandFactory>::command();
        let mut e = clap::error::Error::<Francais>::new(kind).with_cmd(&cmd);
        for (k, v) in ctx {
            e.insert(*k, v.clone());
        }
        e.render().to_string()
    }

    fn s(v: &str) -> ContextValue {
        ContextValue::String(v.to_owned())
    }

    fn many(v: &[&str]) -> ContextValue {
        ContextValue::Strings(v.iter().map(|&x| x.to_owned()).collect())
    }

    #[test]
    fn port_parser_is_french() {
        assert_eq!(port("27820"), Ok(27820));
        assert_eq!(port("0"), Ok(0));
        for bad in ["", "abc", "-1", "65536"] {
            assert_eq!(
                port(bad),
                Err("nombre entier de 0 à 65535 attendu".to_owned())
            );
        }
    }

    #[test]
    fn usage_lines_get_the_french_title() {
        assert_eq!(
            usage_fr("Usage: a b\n       c d"),
            "Utilisation : a b\n              c d"
        );
        assert_eq!(usage_fr("x"), "Utilisation : x");
    }

    /// Genre d'erreur, contexte, message attendu.
    type Case = (ErrorKind, Vec<(ContextKind, ContextValue)>, &'static str);

    /// Chaque genre d'erreur, avec et sans contexte : un message français, jamais l'anglais de
    /// clap.
    #[test]
    #[allow(clippy::too_many_lines)] // table des cas
    fn every_error_kind_is_french() {
        use ContextKind as K;
        use ErrorKind as E;
        let cases: Vec<Case> = vec![
            (
                E::UnknownArgument,
                vec![(K::InvalidArg, s("-x"))],
                "argument inattendu « -x »",
            ),
            (E::UnknownArgument, vec![], "argument inattendu"),
            (
                E::InvalidSubcommand,
                vec![
                    (K::InvalidSubcommand, s("srv")),
                    (K::SuggestedSubcommand, s("serve")),
                ],
                "sous-commande inconnue « srv »\n\n  vouliez-vous dire la sous-commande « serve » ?",
            ),
            (E::InvalidSubcommand, vec![], "sous-commande inconnue"),
            (
                E::InvalidValue,
                vec![
                    (K::InvalidArg, s("--m")),
                    (K::InvalidValue, s("z")),
                    (K::ValidValue, many(&["a", "b"])),
                ],
                "valeur « z » invalide pour « --m » (valeurs possibles : a, b)",
            ),
            (
                E::InvalidValue,
                vec![(K::InvalidArg, s("--m")), (K::InvalidValue, s(""))],
                "une valeur est exigée pour « --m »",
            ),
            (E::InvalidValue, vec![], "valeur invalide"),
            (E::ValueValidation, vec![], "valeur invalide"),
            (
                E::MissingRequiredArgument,
                vec![(K::InvalidArg, many(&["--a", "--b"]))],
                "arguments obligatoires absents :\n  --a\n  --b",
            ),
            (
                E::MissingRequiredArgument,
                vec![],
                "arguments obligatoires absents",
            ),
            (
                E::ArgumentConflict,
                vec![(K::InvalidArg, s("--a")), (K::PriorArg, s("--a"))],
                "l'argument « --a » ne peut pas être répété",
            ),
            (
                E::ArgumentConflict,
                vec![(K::InvalidArg, s("--a")), (K::PriorArg, s("--b"))],
                "l'argument « --a » ne peut pas être utilisé avec « --b »",
            ),
            (
                E::ArgumentConflict,
                vec![
                    (K::InvalidArg, s("--a")),
                    (K::PriorArg, many(&["--b", "--c"])),
                ],
                "l'argument « --a » ne peut pas être utilisé avec :\n  --b\n  --c",
            ),
            (
                E::ArgumentConflict,
                vec![(K::InvalidArg, s("--a"))],
                "l'argument « --a » ne peut pas être utilisé avec les autres arguments",
            ),
            (
                E::ArgumentConflict,
                vec![(K::InvalidSubcommand, s("serve"))],
                "la sous-commande « serve » ne peut pas être utilisée avec ces arguments",
            ),
            (E::ArgumentConflict, vec![], "arguments incompatibles"),
            (
                E::NoEquals,
                vec![(K::InvalidArg, s("--a"))],
                "un signe « = » est exigé pour donner une valeur à « --a »",
            ),
            (
                E::NoEquals,
                vec![],
                "un signe « = » est exigé pour donner une valeur",
            ),
            (
                E::TooManyValues,
                vec![(K::InvalidArg, s("--a")), (K::InvalidValue, s("v"))],
                "valeur « v » en trop pour « --a »",
            ),
            (E::TooManyValues, vec![], "trop de valeurs"),
            (
                E::TooFewValues,
                vec![(K::InvalidArg, s("--a"))],
                "nombre de valeurs incorrect pour « --a »",
            ),
            (
                E::WrongNumberOfValues,
                vec![],
                "nombre de valeurs incorrect",
            ),
            (E::MissingSubcommand, vec![], "sous-commande attendue"),
            (
                E::InvalidUtf8,
                vec![],
                "argument qui n'est pas de l'UTF-8 valide",
            ),
            (E::Io, vec![], "écriture impossible sur le terminal"),
            (E::DisplayVersion, vec![], "ligne de commande invalide"),
        ];
        for (kind, ctx, want) in cases {
            let got = render(kind, &ctx);
            assert_eq!(
                got,
                format!("erreur : {want}\n\nPour en savoir plus, essayer « --help ».\n"),
                "{kind:?}"
            );
        }
    }

    /// Erreurs de l'analyse réelle : ligne d'utilisation française comprise.
    #[test]
    fn parse_errors_carry_the_french_usage() {
        let e = Cli::try_parse_fr(["media-analyzer", "serve", "--x"]).unwrap_err();
        assert_eq!(e.exit_code(), 2);
        let text = e.render().to_string();
        assert!(
            text.contains(&format!("Utilisation : {USAGE_SERVE}")),
            "{text}"
        );
        let e = Cli::try_parse_fr(["media-analyzer", "--x"]).unwrap_err();
        let text = e.render().to_string();
        assert!(
            text.contains("Utilisation : media-analyzer [--static DIR] [FICHIER]\n              media-analyzer --browser"),
            "{text}"
        );
        // Aide et version : code 0.
        for flag in ["--help", "-V"] {
            let e = Cli::try_parse_fr(["media-analyzer", flag]).unwrap_err();
            assert_eq!(e.exit_code(), 0, "{flag}");
        }
        assert!(Cli::try_parse_fr(["media-analyzer", "url"]).is_ok());
    }
}
