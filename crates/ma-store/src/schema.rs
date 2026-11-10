//! Schéma de la base de travail. Chaque tâche ajoute ses tables ici ; aucune migration (base
//! jetable, schéma créé en une fois à l'ouverture).
//!
//! - `meta` : version du schéma ;
//! - `frames` : détail des images, `(track, idx) → data` ;
//! - `pcrs` : échantillons de PCR, clé `(pid, offset)` ;
//! - `tracks` : pistes autres que les vidéos analysées ;
//! - `units` : unités horodatées, clé `(pid, seq)`, index `(pid, time)` et `(pid, seg_hint)`.

use rusqlite::Connection;

/// Version du schéma, consignée dans `meta`.
pub(crate) const SCHEMA_VERSION: &str = "2";

/// Réglages de la connexion d'écriture : base jetable (`synchronous=OFF`), cache de `cache_mib`.
pub(crate) fn configure(conn: &Connection, cache_mib: u32) -> rusqlite::Result<()> {
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "OFF")?;
    set_cache(conn, cache_mib)
}

/// Réglages d'une connexion de lecture : lecture seule, cache de `cache_mib`.
pub(crate) fn configure_reader(conn: &Connection, cache_mib: u32) -> rusqlite::Result<()> {
    conn.pragma_update(None, "query_only", true)?;
    set_cache(conn, cache_mib)
}

fn set_cache(conn: &Connection, cache_mib: u32) -> rusqlite::Result<()> {
    conn.pragma_update(None, "cache_size", -i64::from(cache_mib) * 1024)
}

/// Crée le schéma d'une base neuve.
pub(crate) fn create(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
         CREATE TABLE frames(
             track INTEGER NOT NULL, idx INTEGER NOT NULL, data BLOB NOT NULL,
             PRIMARY KEY(track, idx)) WITHOUT ROWID;
         CREATE TABLE pcrs(
             pid INTEGER NOT NULL, offset INTEGER NOT NULL, packet_index INTEGER NOT NULL,
             pcr INTEGER NOT NULL, discontinuity INTEGER NOT NULL,
             PRIMARY KEY(pid, offset)) WITHOUT ROWID;
         CREATE TABLE tracks(
             pid INTEGER PRIMARY KEY, program INTEGER NOT NULL, stream_type INTEGER NOT NULL,
             kind INTEGER NOT NULL, codec INTEGER, unit INTEGER NOT NULL);
         CREATE TABLE units(
             pid INTEGER NOT NULL, seq INTEGER NOT NULL, offset INTEGER NOT NULL,
             size INTEGER NOT NULL, kind INTEGER NOT NULL, time_kind INTEGER NOT NULL,
             pts33 INTEGER, duration INTEGER, time INTEGER, seg INTEGER,
             seg_hint INTEGER NOT NULL, damaged INTEGER NOT NULL,
             PRIMARY KEY(pid, seq)) WITHOUT ROWID;
         CREATE INDEX units_time ON units(pid, time);
         CREATE INDEX units_hint ON units(pid, seg_hint);",
    )?;
    conn.execute(
        "INSERT INTO meta(key, value) VALUES ('schema_version', ?1)",
        [SCHEMA_VERSION],
    )?;
    Ok(())
}
