//! Événements (spec M8 §3.4, `SEG.EVENT`) : ceux portés par les segments (ID3, SCTE-35 en TS ;
//! `emsg`, `emib` en M8b), dont la source est une position d'octet, et ceux déclarés dans le
//! manifeste (`EXT-X-DATERANGE`, `EXT-X-CUE-*`, `Event` d'un MPD), dont la source est une ligne.
//!
//! - **Table** `events` : `seq` = rowid, attribué par l'écrivain dans l'ordre d'envoi, à partir
//!   de 1, sans trou (aucune suppression : la base est jetée avec le fichier) ;
//! - **segment HLS** : stocké pour un événement de manifeste seulement ; celui d'un événement
//!   d'octets se lit par sa position (`SegmentTable::locate`, à la lecture, M4 du pré-vol), et le
//!   filtre d'un segment ([`EventFilter`]) prend sa plage virtuelle ;
//! - **index** : `events_unit (track, offset)` (événements d'une unité alignée, positions d'une
//!   piste), `events_bytes (offset)` (plage d'un segment), `events_segment (segment)`
//!   (événements de manifeste d'un segment), tous partiels (sur les lignes qui ont la colonne) ;
//!   plans vérifiés par `event_queries_use_their_indexes` ;
//! - **bornes** (entrée hostile) : charge utile coupée à [`MAX_EVENT_PAYLOAD`] octets, taille
//!   d'origine gardée ([`EventRow::payload_len`]) ; `scheme`, `value`, `id` coupés à
//!   [`MAX_EVENT_TEXT`] octets (à une frontière de caractère) ; lots de [`crate::MAX_BATCH_ROWS`]
//!   lignes et d'au plus [`EVENT_BATCH_BYTES`] octets de charge. Le nombre d'événements est borné
//!   par leurs producteurs (message quand la borne est atteinte).

use std::ops::Range;

use rusqlite::{Connection, Row, Transaction, params};

use crate::MAX_BATCH_ROWS;

/// Charge utile gardée au plus par événement (octets) ; au-delà, coupée.
pub const MAX_EVENT_PAYLOAD: usize = 4096;
/// Longueur au plus de `scheme`, `value` et `id` (octets UTF-8) ; au-delà, coupés.
pub const MAX_EVENT_TEXT: usize = 256;
/// Charge utile au plus par lot d'événements envoyé à l'écrivain (octets) : la file
/// (`WRITE_QUEUE` lots) ne retient pas plus de 64 Mio d'événements.
pub const EVENT_BATCH_BYTES: usize = 4 << 20;

/// Genre d'un événement. Fermé : un genre oublié par un lecteur ne compile pas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EventKind {
    /// PES ID3 (métadonnées temporisées HLS) d'une piste TS.
    Id3,
    /// Section SCTE-35 d'une piste TS (non décodée, M10).
    Scte35Section,
    /// `EXT-X-DATERANGE`.
    HlsDateRange,
    /// `EXT-X-CUE-OUT`, `EXT-X-CUE-OUT-CONT`, `EXT-X-CUE-IN`.
    HlsCue,
    /// Boîte `emsg` d'un MP4 fragmenté (ISO/IEC 23009-1 §5.10.3.3), versions 0 et 1.
    Emsg,
    /// `emib` d'un échantillon d'une piste d'événements `evte` (ISO/IEC 23001-18).
    Emib,
    /// `Event` d'un `EventStream` d'un MPD (ISO/IEC 23009-1 §5.10.2).
    DashEvent,
}

impl EventKind {
    /// Code en base.
    fn code(self) -> u8 {
        match self {
            EventKind::Id3 => 0,
            EventKind::Scte35Section => 1,
            EventKind::HlsDateRange => 2,
            EventKind::HlsCue => 3,
            EventKind::Emsg => 4,
            EventKind::Emib => 5,
            EventKind::DashEvent => 6,
        }
    }

    fn of(code: u8) -> Option<EventKind> {
        Some(match code {
            0 => EventKind::Id3,
            1 => EventKind::Scte35Section,
            2 => EventKind::HlsDateRange,
            3 => EventKind::HlsCue,
            4 => EventKind::Emsg,
            5 => EventKind::Emib,
            6 => EventKind::DashEvent,
            _ => return None,
        })
    }
}

/// Source d'un événement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EventSource {
    /// Porté par les octets : unité de piste (paquet de début `offset`, piste `track` : PID d'un
    /// TS, `track_ID` d'un MP4 en M8b ; `seg` : segment de cette piste, [`ma_core::TrackSegment`]).
    Bytes { offset: u64, track: u32, seg: u32 },
    /// Déclaré par la ligne `line` (à partir de 1) de la playlist média.
    ManifestLine { line: u32 },
    /// `Event` de rang `event` de l'`EventStream` de rang `stream` de la Period de rang `period`
    /// d'un MPD (à partir de 0), à la ligne `line` (à partir de 1). `stream` compte les
    /// `EventStream` de la Period, puis ceux de ses `AdaptationSet` dans l'ordre du document.
    DashEvent {
        period: u32,
        stream: u32,
        event: u32,
        line: u32,
    },
}

/// Événement relevé.
#[derive(Debug, Clone, PartialEq)]
pub struct EventRow {
    /// Rang attribué par l'écrivain (à partir de 1) ; ignoré à l'envoi.
    pub seq: u64,
    pub kind: EventKind,
    pub source: EventSource,
    /// Segment HLS (rang dans la table des segments) : stocké pour un événement de manifeste
    /// seulement ; pour un événement d'octets, rempli à la lecture par le moteur
    /// (`SegmentTable::locate`).
    pub segment: Option<u32>,
    /// Instant de l'unité dans le repère de sa piste (ticks de 90 kHz), affichage seulement :
    /// le placement sur les images passe par l'alignement, jamais par cet instant. `Event` d'un MPD :
    /// son instant dans le temps du média de sa Period, qui sert à trouver son image.
    pub pts: Option<i64>,
    /// Instant dans la variante (secondes) : événement de manifeste placé.
    pub time_s: Option<f64>,
    pub duration_s: Option<f64>,
    pub scheme: Option<String>,
    pub value: Option<String>,
    pub id: Option<String>,
    /// Charge utile, coupée à [`MAX_EVENT_PAYLOAD`] octets.
    pub payload: Vec<u8>,
    /// Taille d'origine de la charge utile (octets), avant la coupe.
    pub payload_len: u32,
    /// Événement placé dans le temps ; faux : gardé dans la liste, « non placé ».
    pub placed: bool,
    /// `timescale` de l'événement MP4 (`emsg` : le sien ; `emib` : celui de sa piste) ou de
    /// l'`EventStream` d'un MPD ; `None` pour un événement TS ou d'une playlist HLS.
    pub timescale: Option<u32>,
    /// Rang (`seq`) de l'unité de la pseudo-piste des événements MP4 qui porte l'événement à
    /// son instant ([`crate::Store::events_of_units`]) ; `None` pour un événement TS ou de
    /// manifeste, ou MP4 non placé. Un événement MP4 (`timescale` renseigné) n'est jamais rendu
    /// par l'octet ([`crate::Store::events_at`]).
    pub unit: Option<u64>,
}

/// Événements d'un segment HLS : ceux d'octets dans `bytes` (plage virtuelle du segment,
/// `SegmentTable`) et ceux de manifeste de `segment`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventFilter {
    pub segment: u32,
    pub bytes: Range<u64>,
}

/// Texte coupé à [`MAX_EVENT_TEXT`] octets, à une frontière de caractère.
fn bounded_text(s: Option<String>) -> Option<String> {
    s.map(|mut s| {
        if s.len() > MAX_EVENT_TEXT {
            let mut at = MAX_EVENT_TEXT;
            while !s.is_char_boundary(at) {
                at -= 1;
            }
            s.truncate(at);
        }
        s
    })
}

/// Bornes de la table appliquées à une ligne envoyée (voir le module).
pub(crate) fn bounded(mut e: EventRow) -> EventRow {
    let len = u32::try_from(e.payload.len()).unwrap_or(u32::MAX);
    e.payload_len = e.payload_len.max(len);
    if e.payload.len() > MAX_EVENT_PAYLOAD {
        e.payload.truncate(MAX_EVENT_PAYLOAD);
        e.payload.shrink_to_fit();
    }
    e.scheme = bounded_text(e.scheme);
    e.value = bounded_text(e.value);
    e.id = bounded_text(e.id);
    e
}

/// Découpe `rows` en lots de [`MAX_BATCH_ROWS`] lignes et [`EVENT_BATCH_BYTES`] octets de
/// charge au plus (une ligne seule peut dépasser la borne d'octets : elle fait son lot), dans
/// l'ordre.
pub(crate) fn split(rows: Vec<EventRow>) -> Vec<Vec<EventRow>> {
    let mut out = Vec::new();
    let mut cur: Vec<EventRow> = Vec::new();
    let mut bytes = 0usize;
    for r in rows {
        let n = r.payload.len();
        if !cur.is_empty() && (cur.len() >= MAX_BATCH_ROWS || bytes + n > EVENT_BATCH_BYTES) {
            out.push(std::mem::take(&mut cur));
            bytes = 0;
        }
        bytes += n;
        cur.push(r);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Offset `u64` borné à `i64::MAX` pour SQLite.
fn sql_offset(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

pub(crate) fn insert(tx: &Transaction<'_>, rows: &[EventRow]) -> rusqlite::Result<()> {
    let mut st = tx.prepare_cached(
        "INSERT INTO events(kind, offset, track, tseg, line, segment, pts, time_s, duration_s, \
         scheme, value, ident, payload, payload_len, placed, timescale, unit, \
         mpd_period, mpd_stream, mpd_event) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, \
         ?18, ?19, ?20)",
    )?;
    for e in rows {
        let (offset, track, tseg, line) = match e.source {
            EventSource::Bytes { offset, track, seg } => {
                (Some(sql_offset(offset)), Some(track), Some(seg), None)
            }
            EventSource::ManifestLine { line } | EventSource::DashEvent { line, .. } => {
                (None, None, None, Some(line))
            }
        };
        let (period, stream, event) = match e.source {
            EventSource::DashEvent {
                period,
                stream,
                event,
                ..
            } => (Some(period), Some(stream), Some(event)),
            _ => (None, None, None),
        };
        // Segment stocké pour un événement de manifeste seulement (voir le module).
        let segment = line.and(e.segment);
        st.execute(params![
            e.kind.code(),
            offset,
            track,
            tseg,
            line,
            segment,
            e.pts,
            e.time_s,
            e.duration_s,
            e.scheme,
            e.value,
            e.id,
            e.payload,
            e.payload_len,
            e.placed,
            e.timescale,
            e.unit.map(sql_offset),
            period,
            stream,
            event
        ])?;
    }
    Ok(())
}

const COLUMNS: &str = "seq, kind, offset, track, tseg, line, segment, pts, time_s, duration_s, \
     scheme, value, ident, payload, payload_len, placed, timescale, unit, \
     mpd_period, mpd_stream, mpd_event";

fn row_of(r: &Row<'_>) -> rusqlite::Result<EventRow> {
    let code: u8 = r.get(1)?;
    let kind =
        EventKind::of(code).ok_or(rusqlite::Error::IntegralValueOutOfRange(1, i64::from(code)))?;
    let offset: Option<u64> = r.get(2)?;
    let source = match (offset, r.get::<_, Option<u32>>(5)?) {
        (Some(offset), _) => EventSource::Bytes {
            offset,
            track: r.get::<_, Option<u32>>(3)?.unwrap_or(0),
            seg: r.get::<_, Option<u32>>(4)?.unwrap_or(0),
        },
        (None, line) => {
            let line = line.unwrap_or(0);
            match r.get::<_, Option<u32>>(18)? {
                Some(period) => EventSource::DashEvent {
                    period,
                    stream: r.get::<_, Option<u32>>(19)?.unwrap_or(0),
                    event: r.get::<_, Option<u32>>(20)?.unwrap_or(0),
                    line,
                },
                None => EventSource::ManifestLine { line },
            }
        }
    };
    Ok(EventRow {
        seq: r.get(0)?,
        kind,
        source,
        segment: r.get(6)?,
        pts: r.get(7)?,
        time_s: r.get(8)?,
        duration_s: r.get(9)?,
        scheme: r.get(10)?,
        value: r.get(11)?,
        id: r.get(12)?,
        payload: r.get(13)?,
        payload_len: r.get(14)?,
        placed: r.get(15)?,
        timescale: r.get(16)?,
        unit: r.get(17)?,
    })
}

/// Page de tous les événements : `seq ≥ ?1` (clé de la table).
fn page_sql() -> String {
    format!("SELECT {COLUMNS} FROM events WHERE seq >= ?1 ORDER BY seq LIMIT ?2")
}

/// Page d'un segment : d'octets dans `[?2, ?3)` (index `events_bytes`), de manifeste du segment
/// `?4` (index `events_segment`), `seq ≥ ?1` ; un événement n'est jamais des deux (segment
/// stocké pour les seuls événements de manifeste). Index imposés : la clé de la table
/// parcourrait tout ce qui suit `?1`.
fn segment_page_sql() -> String {
    format!(
        "SELECT {COLUMNS} FROM events INDEXED BY events_bytes \
         WHERE offset >= ?2 AND offset < ?3 AND seq >= ?1 \
         UNION ALL \
         SELECT {COLUMNS} FROM events INDEXED BY events_segment WHERE segment = ?4 AND seq >= ?1 \
         ORDER BY seq LIMIT ?5"
    )
}

/// Nombre de tous les événements : le plus grand `seq` (rangs sans trou, aucune suppression).
const COUNT_SQL: &str = "SELECT coalesce(max(seq), 0) FROM events";
/// Nombre des événements d'un segment (comme [`segment_page_sql`]).
const SEGMENT_COUNT_SQL: &str = "SELECT \
     (SELECT count(*) FROM events INDEXED BY events_bytes WHERE offset >= ?1 AND offset < ?2) \
     + (SELECT count(*) FROM events INDEXED BY events_segment WHERE segment = ?3)";

/// Événements de l'unité (piste `?1`, paquet de début `?2`), au plus `?3`, sauf les MP4
/// (`timescale` non nul) : ceux-là ne sont rendus que par leur unité de la pseudo-piste
/// ([`EventRow::unit`] ; non placés : par aucune).
fn at_sql() -> String {
    format!(
        "SELECT {COLUMNS} FROM events WHERE track = ?1 AND offset = ?2 AND timescale IS NULL \
         ORDER BY seq LIMIT ?3"
    )
}

/// Événements MP4 portés par l'unité de rang `?1` de la pseudo-piste, au plus `?2`.
fn units_sql() -> String {
    format!("SELECT {COLUMNS} FROM events WHERE unit = ?1 ORDER BY seq LIMIT ?2")
}

/// Positions des événements de la piste `?1`, croissantes (index couvrant).
const OFFSETS_SQL: &str =
    "SELECT offset FROM events WHERE track = ?1 AND offset IS NOT NULL ORDER BY offset";

/// Bornes d'un filtre en SQL : plage d'octets.
fn range_sql(r: &Range<u64>) -> (i64, i64) {
    (sql_offset(r.start), sql_offset(r.end))
}

pub(crate) fn page(
    c: &Connection,
    from: u64,
    count: u32,
    filter: Option<&EventFilter>,
) -> rusqlite::Result<Vec<EventRow>> {
    let from = sql_offset(from);
    match filter {
        None => c
            .prepare_cached(&page_sql())?
            .query_map(params![from, count], row_of)?
            .collect(),
        Some(f) => {
            let (lo, hi) = range_sql(&f.bytes);
            c.prepare_cached(&segment_page_sql())?
                .query_map(params![from, lo, hi, f.segment, count], row_of)?
                .collect()
        }
    }
}

/// Instant affiché d'un événement (clé de l'index `events_time`, même texte exigé) : PTS (90 kHz)
/// d'un événement d'octets, instant de la variante d'un événement de manifeste.
const TIME_KEY: &str = "(CASE WHEN offset IS NULL THEN time_s ELSE pts / 90000.0 END)";

/// Événements retenus : tous, ou ceux d'un segment (comme [`segment_page_sql`], `?1` à `?3`).
fn scope_sql(filtered: bool) -> String {
    if filtered {
        "(SELECT * FROM events INDEXED BY events_bytes WHERE offset >= ?1 AND offset < ?2 \
         UNION ALL SELECT * FROM events INDEXED BY events_segment WHERE segment = ?3)"
            .to_owned()
    } else {
        "events".to_owned()
    }
}

/// Page par temps (index `events_time` sans filtre) : `?4` lignes sautées, `?5` lignes. Sans
/// filtre, `?1` à `?3` ne servent pas (liés quand même : numérotation commune).
fn time_page_sql(filtered: bool) -> String {
    let from = scope_sql(filtered);
    format!(
        "SELECT {COLUMNS} FROM {from} \
         ORDER BY {TIME_KEY} IS NULL, {TIME_KEY}, seq LIMIT ?5 OFFSET ?4"
    )
}

/// Instant de l'événement `?4` (une ligne, `NULL` sans instant ; aucune s'il n'est pas retenu).
fn time_key_sql(filtered: bool) -> String {
    format!(
        "SELECT {TIME_KEY} FROM {} WHERE seq = ?4",
        scope_sql(filtered)
    )
}

/// Événements avant un instant `?4` et un `seq` `?5` dans l'ordre par temps (index
/// `events_time` sans filtre) : instant plus petit, ou égal et `seq` plus petit.
fn time_before_sql(filtered: bool) -> String {
    let from = scope_sql(filtered);
    format!(
        "SELECT (SELECT count(*) FROM {from} WHERE ({TIME_KEY} IS NULL) = 0 AND {TIME_KEY} < ?4) \
         + (SELECT count(*) FROM {from} WHERE ({TIME_KEY} IS NULL) = 0 AND {TIME_KEY} = ?4 AND seq < ?5)"
    )
}

/// Événements avant un événement sans instant de `seq` `?4` : tous ceux qui ont un instant,
/// puis ceux sans instant de `seq` plus petit.
fn untimed_before_sql(filtered: bool) -> String {
    let from = scope_sql(filtered);
    format!(
        "SELECT (SELECT count(*) FROM {from} WHERE ({TIME_KEY} IS NULL) = 0) \
         + (SELECT count(*) FROM {from} WHERE ({TIME_KEY} IS NULL) = 1 AND {TIME_KEY} IS NULL AND seq < ?4)"
    )
}

/// Paramètres positionnels d'un filtre (`?1` à `?3`), neutres sans filtre.
fn scope_params(filter: Option<&EventFilter>) -> (i64, i64, Option<u32>) {
    filter.map_or((0, 0, None), |f| {
        let (lo, hi) = range_sql(&f.bytes);
        (lo, hi, Some(f.segment))
    })
}

pub(crate) fn page_by_time(
    c: &Connection,
    from: u64,
    count: u32,
    filter: Option<&EventFilter>,
) -> rusqlite::Result<Vec<EventRow>> {
    let (lo, hi, seg) = scope_params(filter);
    let skip = sql_offset(from.saturating_sub(1));
    c.prepare_cached(&time_page_sql(filter.is_some()))?
        .query_map(params![lo, hi, seg, skip, count], row_of)?
        .collect()
}

pub(crate) fn time_rank(
    c: &Connection,
    seq: u64,
    filter: Option<&EventFilter>,
) -> rusqlite::Result<Option<u64>> {
    use rusqlite::OptionalExtension as _;
    let (lo, hi, seg) = scope_params(filter);
    let filtered = filter.is_some();
    let seq = sql_offset(seq);
    let Some(key) = c
        .prepare_cached(&time_key_sql(filtered))?
        .query_row(params![lo, hi, seg, seq], |r| r.get::<_, Option<f64>>(0))
        .optional()?
    else {
        return Ok(None);
    };
    let before: u64 = match key {
        Some(k) => c
            .prepare_cached(&time_before_sql(filtered))?
            .query_row(params![lo, hi, seg, k, seq], |r| r.get(0))?,
        None => c
            .prepare_cached(&untimed_before_sql(filtered))?
            .query_row(params![lo, hi, seg, seq], |r| r.get(0))?,
    };
    Ok(Some(before + 1))
}

pub(crate) fn count(c: &Connection, filter: Option<&EventFilter>) -> rusqlite::Result<u64> {
    match filter {
        None => c.prepare_cached(COUNT_SQL)?.query_row([], |r| r.get(0)),
        Some(f) => {
            let (lo, hi) = range_sql(&f.bytes);
            c.prepare_cached(SEGMENT_COUNT_SQL)?
                .query_row(params![lo, hi, f.segment], |r| r.get(0))
        }
    }
}

/// Lignes de `keys` (triées, sans doublon) lues par `query` (clé, reste du plafond), au plus
/// `limit` en tout, sans doublon de `seq`, par `seq` croissant.
fn collect<K: Copy + Ord>(
    keys: &[K],
    limit: usize,
    mut query: impl FnMut(K, usize) -> rusqlite::Result<Vec<EventRow>>,
) -> rusqlite::Result<Vec<EventRow>> {
    let mut keys = keys.to_vec();
    keys.sort_unstable();
    keys.dedup();
    let mut out: Vec<EventRow> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for k in keys {
        if out.len() >= limit {
            break;
        }
        for e in query(k, limit - out.len())? {
            if out.len() < limit && seen.insert(e.seq) {
                out.push(e);
            }
        }
    }
    out.sort_unstable_by_key(|e| e.seq);
    Ok(out)
}

/// Limite SQL bornée à `i64::MAX`.
fn sql_limit(v: usize) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

pub(crate) fn at(
    c: &Connection,
    units: &[(u32, u64)],
    limit: usize,
) -> rusqlite::Result<Vec<EventRow>> {
    let mut st = c.prepare_cached(&at_sql())?;
    collect(units, limit, |(track, offset), n| {
        st.query_map(params![track, sql_offset(offset), sql_limit(n)], row_of)?
            .collect()
    })
}

pub(crate) fn of_units(
    c: &Connection,
    units: &[u64],
    limit: usize,
) -> rusqlite::Result<Vec<EventRow>> {
    let mut st = c.prepare_cached(&units_sql())?;
    collect(units, limit, |unit, n| {
        st.query_map(params![sql_offset(unit), sql_limit(n)], row_of)?
            .collect()
    })
}

pub(crate) fn offsets(c: &Connection, track: u32) -> rusqlite::Result<Vec<u64>> {
    c.prepare_cached(OFFSETS_SQL)?
        .query_map(params![track], |r| r.get(0))?
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Plan SQLite d'une requête (lignes `detail`).
    fn plan(c: &Connection, sql: &str) -> String {
        let mut st = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        let zeros = vec![0i64; st.parameter_count()];
        let rows: Vec<String> = st
            .query_map(rusqlite::params_from_iter(zeros), |r| r.get::<_, String>(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        rows.join(" ; ")
    }

    /// Aucune requête de la table ne la parcourt : pages, comptes, unités alignées, positions
    /// d'une piste passent par la clé ou par leur index, sans statistiques puis avec.
    #[test]
    fn event_queries_use_their_indexes() {
        let mut c = Connection::open_in_memory().unwrap();
        crate::schema::create(&c).unwrap();
        let rows: Vec<EventRow> = (0..20_000u32)
            .map(|i| EventRow {
                seq: 0,
                kind: if i % 10 == 0 {
                    EventKind::HlsCue
                } else {
                    EventKind::Id3
                },
                source: if i % 10 == 0 {
                    EventSource::ManifestLine { line: i }
                } else {
                    EventSource::Bytes {
                        offset: u64::from(i) * 188,
                        track: 0x100 + i % 3,
                        seg: 0,
                    }
                },
                segment: (i % 10 == 0).then_some(i / 100),
                pts: None,
                time_s: None,
                duration_s: None,
                scheme: None,
                value: None,
                id: None,
                payload: vec![1, 2, 3],
                payload_len: 3,
                placed: true,
                timescale: None,
                unit: None,
            })
            .collect();
        let tx = c.transaction().unwrap();
        insert(&tx, &rows).unwrap();
        tx.commit().unwrap();
        let expected = [
            (
                page_sql(),
                "SEARCH events USING INTEGER PRIMARY KEY (rowid>?)",
            ),
            (
                segment_page_sql(),
                "MERGE (UNION ALL) ; LEFT ; SEARCH events USING INDEX events_bytes (offset>? AND \
                 offset<?) ; USE TEMP B-TREE FOR ORDER BY ; RIGHT ; SEARCH events USING INDEX \
                 events_segment (segment=? AND rowid>?)",
            ),
            (COUNT_SQL.to_owned(), "SEARCH events"),
            (
                SEGMENT_COUNT_SQL.to_owned(),
                "SCAN CONSTANT ROW ; SCALAR SUBQUERY 1 ; SEARCH events USING COVERING INDEX events_bytes (offset>? AND \
                 offset<?) ; SCALAR SUBQUERY 2 ; SEARCH events USING COVERING INDEX \
                 events_segment (segment=?)",
            ),
            (
                at_sql(),
                "SEARCH events USING INDEX events_unit (track=? AND offset=?)",
            ),
            (
                units_sql(),
                "SEARCH events USING INDEX events_mp4_unit (unit=?)",
            ),
            (
                OFFSETS_SQL.to_owned(),
                "SEARCH events USING COVERING INDEX events_unit (track=? AND offset>?)",
            ),
            // Page par rang : parcours ordonné de l'index (sans tri), borné par le rang demandé.
            (time_page_sql(false), "SCAN events USING INDEX events_time"),
            (
                time_key_sql(false),
                "SEARCH events USING INTEGER PRIMARY KEY (rowid=?)",
            ),
            (
                time_before_sql(false),
                "SCAN CONSTANT ROW ; SCALAR SUBQUERY 1 ; SEARCH events USING COVERING INDEX \
                 events_time (<expr>=? AND <expr><?) ; SCALAR SUBQUERY 2 ; SEARCH events USING \
                 COVERING INDEX events_time (<expr>=? AND <expr>=? AND seq<?)",
            ),
            (
                untimed_before_sql(false),
                "SCAN CONSTANT ROW ; SCALAR SUBQUERY 1 ; SEARCH events USING COVERING INDEX \
                 events_time (<expr>=?) ; SCALAR SUBQUERY 2 ; SEARCH events USING COVERING INDEX \
                 events_time (<expr>=? AND <expr>=? AND seq<?)",
            ),
        ];
        for analyzed in [false, true] {
            if analyzed {
                c.execute_batch("ANALYZE").unwrap();
            }
            for (sql, want) in &expected {
                let got = plan(&c, sql);
                assert!(
                    !got.contains("SCAN events") || got == "SCAN events USING INDEX events_time",
                    "ANALYZE {analyzed} : {sql} : {got}"
                );
                assert_eq!(got, *want, "ANALYZE {analyzed} : {sql}");
            }
        }
    }

    /// Chaque genre garde son code en base (codes 4 et 5 : genres MP4 de M8b).
    #[test]
    fn kinds_round_trip_through_their_codes() {
        let all = [
            EventKind::Id3,
            EventKind::Scte35Section,
            EventKind::HlsDateRange,
            EventKind::HlsCue,
            EventKind::Emsg,
            EventKind::Emib,
            EventKind::DashEvent,
        ];
        for (k, kind) in all.into_iter().enumerate() {
            assert_eq!(usize::from(kind.code()), k);
            assert_eq!(EventKind::of(kind.code()), Some(kind));
        }
        assert_eq!(EventKind::of(7), None);
    }

    #[test]
    fn split_bounds_rows_and_bytes() {
        let ev = |n: usize| EventRow {
            seq: 0,
            kind: EventKind::Id3,
            source: EventSource::Bytes {
                offset: 0,
                track: 1,
                seg: 0,
            },
            segment: None,
            pts: None,
            time_s: None,
            duration_s: None,
            scheme: None,
            value: None,
            id: None,
            payload: vec![0; n],
            payload_len: 0,
            placed: true,
            timescale: None,
            unit: None,
        };
        assert_eq!(split(Vec::new()), Vec::<Vec<EventRow>>::new());
        let rows: Vec<EventRow> = (0..=MAX_BATCH_ROWS).map(|_| ev(0)).collect();
        let lots = split(rows);
        assert_eq!(
            lots.iter().map(Vec::len).collect::<Vec<_>>(),
            [MAX_BATCH_ROWS, 1]
        );
        let rows: Vec<EventRow> = (0..2_049).map(|_| ev(MAX_EVENT_PAYLOAD)).collect();
        let lots = split(rows);
        assert!(
            lots.iter()
                .all(|l| l.len() * MAX_EVENT_PAYLOAD <= EVENT_BATCH_BYTES)
        );
        assert_eq!(lots.iter().map(Vec::len).sum::<usize>(), 2_049);
    }
}
