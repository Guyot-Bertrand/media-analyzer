//! Locale du système passée à la page avant ses scripts (`window.__MA_SYSTEM_LANG`) : `WebKitGTK`
//! tire `navigator.languages` de la locale chargée par `setlocale` et annonce `en-US` quand elle
//! vaut `C` ou n'est pas générée sur la machine ; l'interface résout donc la langue du système sur
//! l'environnement, lu ici comme `gettext` choisit la langue des messages.

/// Locale des messages du système : la première valeur non vide de `LC_ALL`, `LC_MESSAGES` puis
/// `LANG` ; si elle désigne une langue (ni vide, ni `C`, ni `POSIX`), la première entrée non vide
/// de `LANGUAGE` (liste séparée par `:`) l'emporte, comme pour `gettext`. Vide : aucune langue.
pub fn system_locale(get: impl Fn(&str) -> Option<String>) -> String {
    let non_empty = |name: &str| get(name).filter(|v| !v.trim().is_empty());
    let Some(locale) = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(non_empty)
    else {
        return String::new();
    };
    let base = locale.split(['.', '@']).next().unwrap_or_default();
    if base == "C" || base == "POSIX" {
        return locale;
    }
    non_empty("LANGUAGE")
        .and_then(|list| {
            list.split(':')
                .find(|l| !l.trim().is_empty())
                .map(str::to_owned)
        })
        .unwrap_or(locale)
}

/// Script injecté avant ceux de la page : `window.__MA_SYSTEM_LANG` = `locale`, non modifiable.
pub fn init_script(locale: &str) -> String {
    let value = serde_json::to_string(locale).unwrap_or_else(|_| "\"\"".to_owned());
    format!("Object.defineProperty(window, '__MA_SYSTEM_LANG', {{ value: {value} }});\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn locale_of(vars: &[(&str, &str)]) -> String {
        let env: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        system_locale(|k| env.get(k).cloned())
    }

    #[test]
    fn lc_all_then_lc_messages_then_lang() {
        assert_eq!(locale_of(&[("LANG", "de_DE.UTF-8")]), "de_DE.UTF-8");
        assert_eq!(
            locale_of(&[("LANG", "fr_FR.UTF-8"), ("LC_MESSAGES", "en_US.UTF-8")]),
            "en_US.UTF-8"
        );
        assert_eq!(
            locale_of(&[
                ("LANG", "en_US.UTF-8"),
                ("LC_MESSAGES", "en_US.UTF-8"),
                ("LC_ALL", "fr_FR.UTF-8")
            ]),
            "fr_FR.UTF-8"
        );
        // Vide = absente.
        assert_eq!(
            locale_of(&[
                ("LANG", "en_US.UTF-8"),
                ("LC_ALL", ""),
                ("LC_MESSAGES", " ")
            ]),
            "en_US.UTF-8"
        );
    }

    #[test]
    fn nothing_set_or_c_locale_names_no_language() {
        assert_eq!(locale_of(&[]), "");
        assert_eq!(locale_of(&[("LANG", "")]), "");
        assert_eq!(locale_of(&[("LANG", "C")]), "C");
        // LANGUAGE ignorée sous C ou POSIX (comme gettext).
        assert_eq!(
            locale_of(&[("LANG", "C.UTF-8"), ("LANGUAGE", "en")]),
            "C.UTF-8"
        );
        assert_eq!(
            locale_of(&[("LC_ALL", "POSIX"), ("LANGUAGE", "en")]),
            "POSIX"
        );
        assert_eq!(locale_of(&[("LANGUAGE", "en")]), "");
    }

    #[test]
    fn language_list_wins_over_a_real_locale() {
        assert_eq!(
            locale_of(&[("LANG", "fr_FR.UTF-8"), ("LANGUAGE", "en_GB:fr")]),
            "en_GB"
        );
        assert_eq!(
            locale_of(&[("LANG", "fr_FR.UTF-8"), ("LANGUAGE", ":en")]),
            "en"
        );
    }

    #[test]
    fn init_script_sets_a_read_only_string() {
        assert_eq!(
            init_script("de_DE.UTF-8"),
            "Object.defineProperty(window, '__MA_SYSTEM_LANG', { value: \"de_DE.UTF-8\" });\n"
        );
        assert_eq!(
            init_script("a\"b"),
            "Object.defineProperty(window, '__MA_SYSTEM_LANG', { value: \"a\\\"b\" });\n"
        );
    }
}
