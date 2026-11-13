//! Schéma de la base de travail. Chaque tâche ajoute ses tables ici ; aucune migration (base
//! jetable, schéma créé en une fois à l'ouverture).
//!
//! - `meta` : version du schéma ;
//! - `frames` : détail des images, `(track, idx) → data` ;
//! - `pcrs` : échantillons de PCR, clé `(pid, offset)` ;
//! - `tracks` : pistes autres que les vidéos analysées ;
//! - `units` : unités horodatées, clé `(pid, seq)`, index `(pid, time)` (recouvrement, début),
//!   `(pid, seg, time)` (dernière unité d'un segment) et deux index partiels sur les unités sans
//!   `time` (rares) : `(pid, seq, pts33, time)` (unités sans instant entre deux rangs, couvrant) et
//!   `(pid, seg_hint, pts33, time)` des non alignées (`pts33` présent, couvrant) ;
//! - `messages` : messages enregistrés, `seq` = rowid, `run` (analyse, 0 : indexation), position
//!   TR 101 290 (`packet`, `program`, `arrival`, cause `cause_ind`/`cause_packet`), index
//!   `(id, pid)` (dépliage d'un groupe), `(severity)` (filtre de gravité, position dans la barre de
//!   défilement), `(pid)` et `(run)` (suppression d'une analyse remplacée) ;
//! - `message_counts` : compteurs par `(run, id, pid, severity, family, sub_family)` (sourdine par
//!   `(run, id, pid)`), « aucun PID » = -1 ;
//! - `messages_fts` : recherche plein texte (FTS5, sans contenu, `rowid = seq`) ;
//! - `runs` : analyse courante de chaque genre (voir `runs.rs`).

use rusqlite::Connection;

/// Version du schéma, consignée dans `meta`.
pub(crate) const SCHEMA_VERSION: &str = "6";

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
         CREATE INDEX units_seg ON units(pid, seg, time);
         CREATE INDEX units_untimed ON units(pid, seq, pts33, time) WHERE time IS NULL;
         CREATE INDEX units_unaligned ON units(pid, seg_hint, pts33, time)
             WHERE time IS NULL AND pts33 IS NOT NULL;
         CREATE TABLE messages(
             seq INTEGER PRIMARY KEY, run INTEGER NOT NULL, id TEXT NOT NULL,
             severity INTEGER NOT NULL, family INTEGER NOT NULL, sub_family TEXT NOT NULL,
             offset INTEGER, pid INTEGER, decode_idx INTEGER, params TEXT NOT NULL,
             packet INTEGER, program INTEGER, arrival INTEGER, cause_ind TEXT,
             cause_packet INTEGER);
         CREATE INDEX messages_key ON messages(id, pid);
         CREATE INDEX messages_severity ON messages(severity);
         CREATE INDEX messages_pid ON messages(pid);
         CREATE INDEX messages_run ON messages(run);
         CREATE TABLE message_counts(
             run INTEGER NOT NULL, id TEXT NOT NULL, pid INTEGER NOT NULL,
             severity INTEGER NOT NULL, family INTEGER NOT NULL, sub_family TEXT NOT NULL,
             stored INTEGER NOT NULL, total INTEGER NOT NULL, first_seq INTEGER,
             first_occ INTEGER NOT NULL,
             PRIMARY KEY(run, id, pid, severity, family, sub_family)) WITHOUT ROWID;
         CREATE VIRTUAL TABLE messages_fts USING fts5(
             text, content = '', tokenize = 'unicode61 remove_diacritics 2');
         CREATE TABLE runs(
             run INTEGER PRIMARY KEY, kind INTEGER NOT NULL, config TEXT NOT NULL,
             status INTEGER NOT NULL, bytes_done INTEGER NOT NULL, bytes_total INTEGER NOT NULL);",
    )?;
    conn.execute(
        "INSERT INTO meta(key, value) VALUES ('schema_version', ?1)",
        [SCHEMA_VERSION],
    )?;
    Ok(())
}
