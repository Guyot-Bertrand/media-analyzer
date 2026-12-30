//! Schéma de la base de travail. Chaque tâche ajoute ses tables ici ; aucune migration (base
//! jetable, schéma créé en une fois à l'ouverture).
//!
//! - `meta` : version du schéma ;
//! - `frames` : détail des images, `(track, idx) → data` ;
//! - `pcrs` : échantillons de PCR, clé `(pid, offset)` ;
//! - `tracks` : pistes autres que les vidéos analysées ;
//! - `units` : unités horodatées dans le repère de leur piste (instant brut d'un MP4 en
//!   `raw_time`), clé `(pid, seq)`, index `(pid, time)` (recouvrement, début), `(pid, seg,
//!   time)` (requêtes dans un segment de piste) et un index partiel sur les unités sans `time`
//!   (rares) : `(pid, seq, pts33, time)` (unités sans instant entre deux rangs, couvrant) ;
//! - `track_segments` : segments de PTS de chaque piste (repère, bornes en temps et en position),
//!   clé `(pid, seg)`, une ligne par segment (voir `units.rs`) ;
//! - `messages` : messages enregistrés, `seq` = rowid, `run` (analyse, 0 : indexation), position
//!   TR 101 290 (`packet`, `program`, `arrival`, cause `cause_ind`/`cause_packet`), origine de
//!   l'heure d'arrivée dont dépend le contrôle (`arrival_source`, 1 : estimée, `NULL` : aucune), index
//!   `(id, pid)` (dépliage d'un groupe), `(severity)` (filtre de gravité, position dans la barre de
//!   défilement), `(pid)`, `(run, seq)` (suppression d'une analyse remplacée, rang par marques) et
//!   `(decode_idx, pid)` partiel (messages d'une image), `(offset)` (messages situés
//!   par leur position dans une image, avec ou sans `decode_idx`) ; position d'un message de
//!   manifeste (`manifest_playlist`, `manifest_line` : paramètres `playlist` et `line`, `NULL`
//!   ailleurs), index partiel `(manifest_playlist, manifest_line)` (filtre par ligne) ; piste
//!   d'un message MP4 (`track` : paramètre `track` d'un message de la famille `Mp4`, `NULL`
//!   ailleurs) ;
//! - `message_marks` : `seq` du message de rang `k × MARK_STEP` de chaque analyse (rang d'une
//!   ligne du rapport sans `OFFSET` long), index `(run, seq)` (plus grande marque sous un `seq`) ;
//! - `message_counts` : compteurs par `(run, id, pid, program, severity, family, sub_family,
//!   manifest_playlist, manifest_line, track)` (sourdine par `(run, id, pid, track)`), « aucun
//!   PID », « aucun programme » et « aucune piste » = -1, « aucune ligne de manifeste » =
//!   `('', -1)` ; index `(manifest_playlist, manifest_line)` (compteurs et sourdine d'une
//!   ligne) ; compteurs des nœuds `track:<id>` par la colonne `track` ;
//! - `masked_messages` : messages d'indexation retirés de `messages` tant que l'analyse `by_run` est courante,
//!   parce qu'elle dit la même chose des mêmes images (voir [`crate::Store::mask_messages`]) ;
//! - `messages_fts` : recherche plein texte (FTS5, sans contenu, `rowid = seq`) ;
//! - `runs` : analyse courante de chaque genre, ou de chaque genre et piste (voir `runs.rs`) ;
//! - `tr_states`, `tr_summary`, `tr_hist`, `tr_pcr_info` : résultats TR 101 290 (voir `tr.rs`) ;
//! - `param_sets` : jeux de paramètres vidéo, une ligne par changement de contenu, clé
//!   `(track, serial)`, index `(track, kind, id, decode_idx)` (voir `params.rs`) ;
//! - `br_slices`, `br_slice_pos`, `br_totals`, `br_timing` : débits (voir `bitrate.rs`) ;
//! - `verdicts`, `unjudged`, `measured` : conformité vidéo par séquence : verdicts par fait et règle,
//!   règles non jugées, valeurs mesurées (voir `verdicts.rs`) ;
//! - `curves`, `curve_info`, `curve_segments`, `curve_checkpoints`, `timing_info`, `episodes`, `rule_results`,
//!   `rule_unjudged` : analyses par piste, timing et buffers (voir `curves.rs`) ;
//! - `events` : événements des segments et du manifeste, `seq` = rowid, index partiels
//!   `(track, offset)`, `(offset)`, `(segment)` et `(unit)`, index d'expression `events_time`
//!   (ordre par instant affiché, voir `events.rs`).
//!
//! Version 33 (M8f-bis, Tâche 2) : tables inchangées ; les lignes de détail de `frames` d'un TS
//! portent aussi l'intégrité de l'image, l'origine de ses horodatages, si elle sert de référence et
//! l'image perdue dont elle dépend.
//! Version 31 (M8f, Tâche 13) : table `curve_checkpoints`.
//! Version 30 (M8f, Tâche 8) : `timing_info.no_access`.
//! Version 29 (M8f, Tâche 7) : `timing_info.first_access`.
//! Version 28 (M8f, Tâche 7) : table `masked_messages` ; les blocs de `curves` portent aussi la plus grande
//! marche de chaque tranche et si elle est jugée.
//! Version 27 (M8f, Tâche 6) : tables de `curves.rs`, colonne `track` de `runs`, `raw_time` de `units`
//! porte aussi la durée exacte d'une trame audio (voir `units.rs`).
//! Version 26 (M8f, Tâche 3) : tables inchangées ; les lignes de détail de `frames` portent aussi la
//! durée affichée et, pour un TS, les horodatages présents et le nombre de paquets de l'image.
//! Version 25 (M8e, Tâche 13) : table `measured`, colonne `messages` de `verdicts`, index
//! `messages_span` de tous les messages (il ne prenait que ceux sans image). Version 24 (M8e, Tâche 11) : tables `verdicts` et `unjudged`. Version 23 (M8e, Tâche 6) : tables inchangées ; les lignes de détail de `frames` disent aussi
//! l'indicateur d'accès aléatoire et les fins de séquence et de flux (bits jusque-là nuls), et les
//! points de reprise HEVC sont des points d'accès. Version 22 (M8d, Tâche 12) : colonnes `mpd_period`, `mpd_stream` et `mpd_event` de `events`
//! (`Event` d'un MPD). Version 21 (M8b, Tâche 19) : index `events_time` (liste des événements par temps, rang d'un
//! événement dans cet ordre). Version 20 (M8b, Tâche 17) : index partiel `messages_mp4` des messages MP4 par position
//! (LED des boîtes, une requête par boîte). Version 19 (M8b, Tâche 13) : colonnes `timescale` et `unit` de `events` (événements MP4,
//! index partiel `(unit)`). Version 18 (M8b, Tâche 11) : colonne `track` de `messages` et de `message_counts` (dans la
//! clé). Version 17 (M8b, Tâche 9) : colonne `raw_time` de `units` (instant brut signé d'un échantillon
//! MP4, `NULL` pour un TS). Version 16 (M8a, Tâche 17c) : colonnes `manifest_playlist` et
//! `manifest_line` de `messages` (et leur index partiel) et de `message_counts` (dans la clé, et
//! leur index) ; la 15 (M8a, Tâche 13)
//! avait ajouté la table `events`, la 14 (M8-0) `track_segments` et l'index partiel des unités
//! sans instant. Une base n'est jamais rouverte (jetable, créée à l'ouverture d'une session) :
//! aucune migration.

use rusqlite::Connection;

/// Version du schéma, consignée dans `meta` (publique : vérifiée par les tests des lecteurs).
pub const SCHEMA_VERSION: &str = "33";

/// Réglages de la connexion d'écriture : base jetable (`synchronous=OFF`), cache de `cache_mib`.
/// `synchronous=OFF` est posé avant le passage en WAL : sinon ce passage (journal de retour
/// arrière, réglage par défaut `FULL`) fait quatre `fsync` à l'ouverture, qui attendent toute
/// l'écriture en cours du système de fichiers (ext4) — plus d'une seconde sous charge avant la
/// 1re image (`many_fragments_first_frame_early`).
pub(crate) fn configure(conn: &Connection, cache_mib: u32) -> rusqlite::Result<()> {
    conn.pragma_update(None, "synchronous", "OFF")?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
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

/// Tables des PCR, des pistes et de leurs unités.
const TRACKS_SCHEMA: &str = "CREATE TABLE pcrs(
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
         seg_hint INTEGER NOT NULL, damaged INTEGER NOT NULL, raw_time,
         PRIMARY KEY(pid, seq)) WITHOUT ROWID;
     CREATE INDEX units_time ON units(pid, time);
     CREATE INDEX units_seg ON units(pid, seg, time);
     CREATE INDEX units_untimed ON units(pid, seq, pts33, time, offset) WHERE time IS NULL;
     CREATE TABLE track_segments(
         pid INTEGER NOT NULL, seg INTEGER NOT NULL, anchor_raw33 INTEGER NOT NULL,
         anchor INTEGER NOT NULL, lo INTEGER NOT NULL, hi INTEGER NOT NULL,
         first_offset INTEGER NOT NULL, end_offset INTEGER,
         PRIMARY KEY(pid, seg)) WITHOUT ROWID;";

/// Table des événements (voir `events.rs`) : source d'octets (`offset`, `track`, `tseg`) ou ligne
/// de manifeste (`line`, `segment` ; `mpd_*` pour l'`Event` d'un MPD).
const EVENTS_SCHEMA: &str = "CREATE TABLE events(
         seq INTEGER PRIMARY KEY, kind INTEGER NOT NULL,
         offset INTEGER, track INTEGER, tseg INTEGER, line INTEGER, segment INTEGER,
         pts INTEGER, time_s REAL, duration_s REAL, scheme TEXT, value TEXT, ident TEXT,
         payload BLOB NOT NULL, payload_len INTEGER NOT NULL, placed INTEGER NOT NULL,
         timescale INTEGER, unit INTEGER,
         mpd_period INTEGER, mpd_stream INTEGER, mpd_event INTEGER);
     CREATE INDEX events_unit ON events(track, offset) WHERE offset IS NOT NULL;
     CREATE INDEX events_mp4_unit ON events(unit) WHERE unit IS NOT NULL;
     CREATE INDEX events_bytes ON events(offset) WHERE offset IS NOT NULL;
     CREATE INDEX events_segment ON events(segment) WHERE segment IS NOT NULL;
     CREATE INDEX events_time ON events((CASE WHEN offset IS NULL THEN time_s ELSE pts / 90000.0 END) IS NULL,
         (CASE WHEN offset IS NULL THEN time_s ELSE pts / 90000.0 END), seq);";

/// Conformité vidéo.
const VERDICTS_SCHEMA: &str = "
         CREATE TABLE verdicts(
             run INTEGER NOT NULL, track INTEGER NOT NULL, seq INTEGER NOT NULL,
             fact INTEGER NOT NULL, rule TEXT NOT NULL, severity INTEGER NOT NULL,
             count INTEGER NOT NULL, messages INTEGER NOT NULL, first_message INTEGER,
             PRIMARY KEY(run, track, seq, fact, rule)) WITHOUT ROWID;
         CREATE TABLE measured(
             run INTEGER NOT NULL, track INTEGER NOT NULL, seq INTEGER NOT NULL,
             max_bps INTEGER, rap_max INTEGER, rap_mean INTEGER,
             PRIMARY KEY(run, track, seq)) WITHOUT ROWID;
         CREATE TABLE unjudged(
             run INTEGER NOT NULL, track INTEGER NOT NULL, seq INTEGER NOT NULL,
             rule TEXT NOT NULL, why TEXT NOT NULL,
             PRIMARY KEY(run, track, seq, rule, why)) WITHOUT ROWID;";

/// Analyses par piste (voir `curves.rs`).
const CURVES_SCHEMA: &str = "
         CREATE TABLE curves(
             run INTEGER NOT NULL, track INTEGER NOT NULL, curve INTEGER NOT NULL,
             level INTEGER NOT NULL, block INTEGER NOT NULL, data BLOB NOT NULL,
             PRIMARY KEY(run, track, curve, level, block)) WITHOUT ROWID;
         CREATE TABLE curve_info(
             run INTEGER NOT NULL, track INTEGER NOT NULL, curve INTEGER NOT NULL,
             reason TEXT, min INTEGER, max INTEGER, slope REAL, max_step INTEGER,
             partial INTEGER NOT NULL, least INTEGER, most INTEGER, rate INTEGER, size INTEGER,
             declared INTEGER, start_delay INTEGER, varies INTEGER,
             faults INTEGER NOT NULL,
             PRIMARY KEY(run, track, curve)) WITHOUT ROWID;
         CREATE TABLE curve_segments(
             run INTEGER NOT NULL, track INTEGER NOT NULL, seg INTEGER NOT NULL,
             start INTEGER NOT NULL, end INTEGER NOT NULL, cause TEXT NOT NULL,
             first_idx INTEGER NOT NULL, rate_num INTEGER, rate_den INTEGER, source TEXT,
             PRIMARY KEY(run, track, seg)) WITHOUT ROWID;
         CREATE TABLE curve_checkpoints(
             run INTEGER NOT NULL, track INTEGER NOT NULL, t INTEGER NOT NULL,
             decode_idx INTEGER NOT NULL, packet INTEGER NOT NULL, state BLOB NOT NULL,
             PRIMARY KEY(run, track, t));
         CREATE TABLE timing_info(
             run INTEGER NOT NULL, track INTEGER NOT NULL, audio INTEGER, rate_num INTEGER,
             rate_den INTEGER, source TEXT, ppm INTEGER, first_access INTEGER,
             no_access INTEGER NOT NULL,
             PRIMARY KEY(run, track)) WITHOUT ROWID;
         CREATE TABLE episodes(
             run INTEGER NOT NULL, track INTEGER NOT NULL, seq INTEGER NOT NULL,
             rule TEXT NOT NULL, severity INTEGER NOT NULL, segment INTEGER NOT NULL,
             first_idx INTEGER NOT NULL, last_idx INTEGER NOT NULL, start INTEGER NOT NULL,
             end INTEGER NOT NULL, worst INTEGER NOT NULL, worst_idx INTEGER NOT NULL,
             count INTEGER NOT NULL, message INTEGER,
             PRIMARY KEY(run, track, seq)) WITHOUT ROWID;
         CREATE TABLE rule_results(
             run INTEGER NOT NULL, track INTEGER NOT NULL, rule TEXT NOT NULL,
             judged INTEGER NOT NULL, episodes INTEGER NOT NULL,
             PRIMARY KEY(run, track, rule)) WITHOUT ROWID;
         CREATE TABLE rule_unjudged(
             run INTEGER NOT NULL, track INTEGER NOT NULL, rule TEXT NOT NULL, why TEXT NOT NULL,
             edge INTEGER NOT NULL, partial INTEGER NOT NULL, count INTEGER NOT NULL,
             PRIMARY KEY(run, track, rule, why)) WITHOUT ROWID;";

/// Messages retirés du rapport par une analyse : colonnes de `messages`, puis l'analyse.
const MASKED_SCHEMA: &str = "
         CREATE TABLE masked_messages(
             seq INTEGER PRIMARY KEY, run INTEGER NOT NULL, id TEXT NOT NULL,
             severity INTEGER NOT NULL, family INTEGER NOT NULL, sub_family TEXT NOT NULL,
             offset INTEGER, pid INTEGER, decode_idx INTEGER, params TEXT NOT NULL,
             packet INTEGER, program INTEGER, arrival INTEGER, cause_ind TEXT,
             cause_packet INTEGER, arrival_source INTEGER, manifest_playlist TEXT,
             manifest_line INTEGER, track INTEGER, by_run INTEGER NOT NULL);
         CREATE INDEX masked_messages_run ON masked_messages(by_run);";

/// Crée le schéma d'une base neuve.
pub(crate) fn create(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(VERDICTS_SCHEMA)?;
    conn.execute_batch(CURVES_SCHEMA)?;
    conn.execute_batch(MASKED_SCHEMA)?;
    conn.execute_batch(TRACKS_SCHEMA)?;
    conn.execute_batch(EVENTS_SCHEMA)?;
    conn.execute_batch(
        "CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
         CREATE TABLE frames(
             track INTEGER NOT NULL, idx INTEGER NOT NULL, data BLOB NOT NULL,
             PRIMARY KEY(track, idx)) WITHOUT ROWID;
         CREATE TABLE messages(
             seq INTEGER PRIMARY KEY, run INTEGER NOT NULL, id TEXT NOT NULL,
             severity INTEGER NOT NULL, family INTEGER NOT NULL, sub_family TEXT NOT NULL,
             offset INTEGER, pid INTEGER, decode_idx INTEGER, params TEXT NOT NULL,
             packet INTEGER, program INTEGER, arrival INTEGER, cause_ind TEXT,
             cause_packet INTEGER, arrival_source INTEGER, manifest_playlist TEXT,
             manifest_line INTEGER, track INTEGER);
         CREATE INDEX messages_key ON messages(id, pid);
         CREATE INDEX messages_severity ON messages(severity);
         CREATE INDEX messages_pid ON messages(pid);
         CREATE INDEX messages_run ON messages(run, seq);
         CREATE INDEX messages_frame ON messages(decode_idx, pid) WHERE decode_idx IS NOT NULL;
         CREATE INDEX messages_span ON messages(offset);
         CREATE INDEX messages_mp4 ON messages(offset, run, severity) WHERE family = 7;
         CREATE INDEX messages_manifest ON messages(manifest_playlist, manifest_line)
             WHERE manifest_line IS NOT NULL;
         CREATE TABLE message_marks(
             run INTEGER NOT NULL, k INTEGER NOT NULL, seq INTEGER NOT NULL,
             PRIMARY KEY(run, k)) WITHOUT ROWID;
         CREATE INDEX message_marks_seq ON message_marks(run, seq);
         CREATE TABLE message_counts(
             run INTEGER NOT NULL, id TEXT NOT NULL, pid INTEGER NOT NULL,
             program INTEGER NOT NULL, severity INTEGER NOT NULL, family INTEGER NOT NULL,
             sub_family TEXT NOT NULL, manifest_playlist TEXT NOT NULL DEFAULT '',
             manifest_line INTEGER NOT NULL DEFAULT -1, track INTEGER NOT NULL DEFAULT -1,
             stored INTEGER NOT NULL, total INTEGER NOT NULL, first_seq INTEGER,
             first_occ INTEGER NOT NULL,
             PRIMARY KEY(run, id, pid, program, severity, family, sub_family, manifest_playlist,
                         manifest_line, track)) WITHOUT ROWID;
         CREATE INDEX message_counts_manifest
             ON message_counts(manifest_playlist, manifest_line);
         CREATE VIRTUAL TABLE messages_fts USING fts5(
             text, content = '', tokenize = 'unicode61 remove_diacritics 2');
         CREATE TABLE runs(
             run INTEGER PRIMARY KEY, kind INTEGER NOT NULL, config TEXT NOT NULL,
             status INTEGER NOT NULL, bytes_done INTEGER NOT NULL, bytes_total INTEGER NOT NULL,
             track INTEGER NOT NULL DEFAULT -1);
         CREATE TABLE tr_states(
             run INTEGER NOT NULL, indicator TEXT NOT NULL, pid INTEGER NOT NULL,
             program INTEGER NOT NULL, state INTEGER NOT NULL, checks INTEGER NOT NULL,
             mean_bps INTEGER,
             PRIMARY KEY(run, indicator, pid, program)) WITHOUT ROWID;
         CREATE TABLE tr_summary(
             run INTEGER NOT NULL, indicator TEXT NOT NULL, pid INTEGER NOT NULL,
             total INTEGER NOT NULL,
             first_packet INTEGER NOT NULL, first_offset INTEGER NOT NULL, first_arrival INTEGER,
             first_decode INTEGER, first_program INTEGER NOT NULL,
             last_packet INTEGER NOT NULL, last_offset INTEGER NOT NULL, last_arrival INTEGER,
             last_decode INTEGER, last_program INTEGER NOT NULL,
             PRIMARY KEY(run, indicator, pid)) WITHOUT ROWID;
         CREATE TABLE tr_hist(
             run INTEGER NOT NULL, indicator TEXT NOT NULL, pid INTEGER NOT NULL,
             bucket INTEGER NOT NULL, count INTEGER NOT NULL,
             PRIMARY KEY(run, indicator, pid, bucket)) WITHOUT ROWID;
         CREATE TABLE tr_pcr_info(
             run INTEGER NOT NULL, pid INTEGER NOT NULL, slice INTEGER NOT NULL,
             mean_bps INTEGER NOT NULL, dev_min_ns INTEGER NOT NULL, dev_max_ns INTEGER NOT NULL,
             pcrs INTEGER NOT NULL,
             PRIMARY KEY(run, pid, slice)) WITHOUT ROWID;
         CREATE TABLE br_slices(
             run INTEGER NOT NULL, pid INTEGER NOT NULL, slice INTEGER NOT NULL,
             packets INTEGER NOT NULL,
             PRIMARY KEY(run, pid, slice)) WITHOUT ROWID;
         CREATE TABLE br_slice_pos(
             run INTEGER NOT NULL, slice INTEGER NOT NULL, offset INTEGER NOT NULL,
             packet INTEGER NOT NULL,
             PRIMARY KEY(run, slice)) WITHOUT ROWID;
         CREATE TABLE br_totals(
             run INTEGER NOT NULL, pid INTEGER NOT NULL, packets INTEGER NOT NULL,
             PRIMARY KEY(run, pid)) WITHOUT ROWID;
         CREATE TABLE br_timing(
             run INTEGER PRIMARY KEY, first_offset INTEGER NOT NULL, last_offset INTEGER NOT NULL,
             ticks INTEGER NOT NULL, packet_size INTEGER NOT NULL) WITHOUT ROWID;
         CREATE TABLE param_sets(
             track INTEGER NOT NULL, serial INTEGER NOT NULL, kind INTEGER NOT NULL,
             id INTEGER NOT NULL, dep INTEGER, decode_idx INTEGER NOT NULL,
             offset INTEGER NOT NULL, bytes BLOB NOT NULL,
             PRIMARY KEY(track, serial)) WITHOUT ROWID;
         CREATE INDEX param_sets_in_force ON param_sets(track, kind, id, decode_idx);",
    )?;
    conn.execute(
        "INSERT INTO meta(key, value) VALUES ('schema_version', ?1)",
        [SCHEMA_VERSION],
    )?;
    Ok(())
}
