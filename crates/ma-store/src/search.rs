//! Recherche plein texte (FTS5, D2) : table `messages_fts(text)` sans contenu (`content = ''`,
//! seul l'index est gardé), `rowid = seq`, tokeniseur `unicode61 remove_diacritics 2`. Le texte
//! est rendu par l'appelant ([`TextRenderer`]) ; le moteur n'en produit jamais.
//!
//! Limites de `content = ''` (assumées : le texte se rend à la volée côté appelant) :
//! - le texte n'est pas relu depuis l'index : `snippet()`, `highlight()` et la colonne `text`
//!   rendent `NULL` ; un surlignage des mots trouvés se fait côté appelant, sur le texte rendu ;
//! - pas de `DELETE`/`UPDATE` d'une ligne (il faudrait redonner le texte d'origine) : l'index ne
//!   se vide qu'en entier (`'delete-all'`, [`rebuild`]). Les messages d'une analyse remplacée
//!   sont supprimés de `messages` (`runs.rs`) mais leurs lignes restent dans l'index : elles
//!   disparaissent à la jointure avec `messages` (toute requête de recherche la fait) et au
//!   prochain [`rebuild`]. Un `seq` n'est jamais réutilisé : une ligne restée ne désigne jamais
//!   un autre message.
//!
//! Requête : découpée en mots aux espaces ; chaque mot qui porte au moins une lettre ou un chiffre
//! devient `"mot"*` (préfixe d'un mot, guillemets doublés : les opérateurs FTS5 restent du texte),
//! et les mots sont combinés par `AND`.

use std::sync::Arc;

use rusqlite::{Transaction, params};

use crate::report::{MESSAGE_COLUMNS, read_message};
use crate::store::TextRenderer;

/// Expression FTS5 de la requête `text` ; `None` si elle ne porte aucun mot.
pub(crate) fn fts_query(text: &str) -> Option<String> {
    let words: Vec<String> = text
        .split_whitespace()
        .filter(|w| w.chars().any(char::is_alphanumeric))
        .map(|w| format!("\"{}\"*", w.replace('"', "\"\"")))
        .collect();
    (!words.is_empty()).then(|| words.join(" AND "))
}

/// Ajoute le texte du message `seq` à l'index.
pub(crate) fn index(tx: &Transaction<'_>, seq: u64, text: &str) -> rusqlite::Result<()> {
    tx.prepare_cached("INSERT INTO messages_fts(rowid, text) VALUES (?1, ?2)")?
        .execute(params![seq, text])?;
    Ok(())
}

/// Vide l'index et le reconstruit avec `renderer` pour tous les messages enregistrés, ceux qu'une analyse
/// masque compris : ils peuvent revenir.
pub(crate) fn rebuild(
    tx: &Transaction<'_>,
    renderer: &Arc<dyn TextRenderer>,
) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO messages_fts(messages_fts) VALUES ('delete-all')",
        [],
    )?;
    let mut st = tx.prepare(&format!(
        "SELECT {MESSAGE_COLUMNS} FROM messages
         UNION ALL SELECT {MESSAGE_COLUMNS} FROM masked_messages ORDER BY seq"
    ))?;
    let mut rows = st.query([])?;
    while let Some(row) = rows.next()? {
        let m = read_message(row)?;
        index(tx, m.seq, &renderer.render(&m))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::fts_query;

    #[test]
    fn fts5_is_available() {
        let c = rusqlite::Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE VIRTUAL TABLE t USING fts5(text, tokenize = 'unicode61 remove_diacritics 2');
             INSERT INTO t(rowid, text) VALUES (7, 'Discontinuité de référence');",
        )
        .unwrap();
        let n: i64 = c
            .query_row(
                "SELECT rowid FROM t WHERE t MATCH '\"reference\"*'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 7);
    }

    #[test]
    fn query_words_become_quoted_prefixes() {
        assert_eq!(fts_query("pcr"), Some("\"pcr\"*".into()));
        assert_eq!(
            fts_query("  a\"b  OR -- c "),
            Some("\"a\"\"b\"* AND \"OR\"* AND \"c\"*".into())
        );
        assert_eq!(fts_query(" -- \"\" "), None);
        assert_eq!(fts_query(""), None);
    }
}
