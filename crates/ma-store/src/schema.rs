//! Schéma de la base de travail. Chaque tâche ajoute ses tables ici ; aucune migration (base
//! jetable). Cette version : tables du cycle de vie seulement.

use rusqlite::Connection;

/// Version du schéma, consignée dans `meta`.
pub(crate) const SCHEMA_VERSION: &str = "1";

/// Réglages de la connexion d'écriture : base jetable (`synchronous=OFF`), cache de 16 Mio.
pub(crate) fn configure(conn: &Connection, cache_mib: u32) -> rusqlite::Result<()> {
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "OFF")?;
    conn.pragma_update(None, "cache_size", -i64::from(cache_mib) * 1024)?;
    Ok(())
}

/// Crée le schéma d'une base neuve.
pub(crate) fn create(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;",
    )?;
    conn.execute(
        "INSERT INTO meta(key, value) VALUES ('schema_version', ?1)",
        [SCHEMA_VERSION],
    )?;
    Ok(())
}
