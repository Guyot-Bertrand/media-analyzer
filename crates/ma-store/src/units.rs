//! PCR, pistes et unités : lignes, écriture (fil écrivain) et requêtes (connexion « requêtes »).

use std::ops::RangeInclusive;

use ma_core::{AudioCodec, Samples, TimeKind, TrackKind, TrackSegment, Unit, UnitKind};
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, Null, ToSql, ToSqlOutput, ValueRef};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};

/// Durée maximale d'une unité prise en compte par [`crate::Store::units_overlapping`] (ticks
/// de 90 kHz ; une trame audio plus longue est comptée pour cette durée).
pub const MAX_UNIT_TICKS: i64 = 45_000;

/// Piste d'un programme (autre qu'une vidéo analysée).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TrackRow {
    /// Identifiant de piste : PID d'un TS, `track_ID` d'un MP4.
    pub pid: u32,
    pub program: u16,
    pub stream_type: u8,
    pub kind: TrackKind,
    pub unit: UnitKind,
}

/// Échantillon de PCR.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PcrRow {
    pub pid: u16,
    pub packet_index: u64,
    /// Offset de l'octet 0x47 du paquet.
    pub offset: u64,
    /// Ticks de 27 MHz, déroulés.
    pub pcr: i64,
    /// Nouvelle base de temps annoncée : `discontinuity_indicator` du paquet, ou d'un paquet sans PCR
    /// du même PID depuis le PCR d'avant, ou discontinuité déclarée hors bande depuis ce PCR
    /// (`EXT-X-DISCONTINUITY`, segment perdu).
    pub discontinuity: bool,
}

fn out_of_range(col: usize, v: i64) -> rusqlite::Error {
    rusqlite::Error::IntegralValueOutOfRange(col, v)
}

fn track_code(k: TrackKind) -> (u8, Option<u8>) {
    match k {
        TrackKind::Audio(c) => (
            0,
            c.map(|c| match c {
                AudioCodec::AacAdts => 0,
                AudioCodec::AacLatm => 1,
                AudioCodec::Ac3 => 2,
                AudioCodec::Eac3 => 3,
                AudioCodec::MpegAudio => 4,
                AudioCodec::Aac => 5,
            }),
        ),
        TrackKind::Subtitles => (1, None),
        TrackKind::Teletext => (2, None),
        TrackKind::Scte35 => (3, None),
        TrackKind::VideoOther => (4, None),
        TrackKind::Data => (5, None),
    }
}

fn track_kind(kind: u8, codec: Option<u8>) -> Option<TrackKind> {
    Some(match kind {
        0 => TrackKind::Audio(match codec {
            None => None,
            Some(0) => Some(AudioCodec::AacAdts),
            Some(1) => Some(AudioCodec::AacLatm),
            Some(2) => Some(AudioCodec::Ac3),
            Some(3) => Some(AudioCodec::Eac3),
            Some(4) => Some(AudioCodec::MpegAudio),
            Some(5) => Some(AudioCodec::Aac),
            Some(_) => return None,
        }),
        1 => TrackKind::Subtitles,
        2 => TrackKind::Teletext,
        3 => TrackKind::Scte35,
        4 => TrackKind::VideoOther,
        5 => TrackKind::Data,
        _ => return None,
    })
}

fn unit_code(k: UnitKind) -> u8 {
    match k {
        UnitKind::AudioFrame => 0,
        UnitKind::Pes => 1,
        UnitKind::Section => 2,
    }
}

fn unit_kind(col: usize, v: u8) -> rusqlite::Result<UnitKind> {
    match v {
        0 => Ok(UnitKind::AudioFrame),
        1 => Ok(UnitKind::Pes),
        2 => Ok(UnitKind::Section),
        _ => Err(out_of_range(col, i64::from(v))),
    }
}

fn time_code(k: TimeKind) -> u8 {
    match k {
        TimeKind::Pts => 0,
        TimeKind::Derived => 1,
        TimeKind::Arrival => 2,
        TimeKind::None => 3,
    }
}

fn time_kind(col: usize, v: u8) -> rusqlite::Result<TimeKind> {
    match v {
        0 => Ok(TimeKind::Pts),
        1 => Ok(TimeKind::Derived),
        2 => Ok(TimeKind::Arrival),
        3 => Ok(TimeKind::None),
        _ => Err(out_of_range(col, i64::from(v))),
    }
}

/// Offset `u64` borné à `i64::MAX` pour une comparaison SQL.
fn sql_offset(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

pub(crate) fn insert_pcrs(tx: &Transaction<'_>, rows: &[PcrRow]) -> rusqlite::Result<()> {
    let mut st = tx.prepare_cached(
        "INSERT INTO pcrs(pid, offset, packet_index, pcr, discontinuity) VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    for r in rows {
        st.execute(params![
            r.pid,
            r.offset,
            r.packet_index,
            r.pcr,
            r.discontinuity
        ])?;
    }
    Ok(())
}

pub(crate) fn insert_tracks(tx: &Transaction<'_>, rows: &[TrackRow]) -> rusqlite::Result<()> {
    let mut st = tx.prepare_cached(
        "INSERT OR REPLACE INTO tracks(pid, program, stream_type, kind, codec, unit) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?;
    for r in rows {
        let (kind, codec) = track_code(r.kind);
        st.execute(params![
            r.pid,
            r.program,
            r.stream_type,
            kind,
            codec,
            unit_code(r.unit)
        ])?;
    }
    Ok(())
}

pub(crate) fn insert_units(tx: &Transaction<'_>, rows: &[Unit]) -> rusqlite::Result<()> {
    let mut st = tx.prepare_cached(
        "INSERT INTO units(pid, seq, offset, size, kind, time_kind, pts33, duration, time, seg, \
         seg_hint, damaged, raw_time) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
    )?;
    for u in rows {
        st.execute(params![
            u.pid,
            u.seq,
            u.offset,
            u.size,
            unit_code(u.kind),
            time_code(u.time_kind),
            u.pts33,
            u.duration,
            u.time,
            u.seg,
            u.seg_hint,
            u.damaged,
            Raw::of(u)
        ])?;
    }
    Ok(())
}

/// Segments de piste : remplace ceux déjà écrits (le dernier segment d'une piste est renvoyé
/// tant qu'il change).
pub(crate) fn insert_track_segments(
    tx: &Transaction<'_>,
    rows: &[TrackSegment],
) -> rusqlite::Result<()> {
    let mut st = tx.prepare_cached(
        "INSERT OR REPLACE INTO track_segments(pid, seg, anchor_raw33, anchor, lo, hi, \
         first_offset, end_offset) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )?;
    for r in rows {
        st.execute(params![
            r.pid,
            r.seg,
            r.anchor_raw33,
            r.anchor,
            r.lo,
            r.hi,
            sql_offset(r.first_offset),
            r.end_offset.map(sql_offset)
        ])?;
    }
    Ok(())
}

/// Segments de la piste `pid`, par numéro croissant.
pub(crate) fn track_segments(c: &Connection, pid: u32) -> rusqlite::Result<Vec<TrackSegment>> {
    let mut st = c.prepare_cached(
        "SELECT pid, seg, anchor_raw33, anchor, lo, hi, first_offset, end_offset \
         FROM track_segments WHERE pid = ?1 ORDER BY seg",
    )?;
    st.query_map(params![pid], |r| {
        Ok(TrackSegment {
            pid: r.get(0)?,
            seg: r.get(1)?,
            anchor_raw33: r.get(2)?,
            anchor: r.get(3)?,
            lo: r.get(4)?,
            hi: r.get(5)?,
            first_offset: r.get(6)?,
            end_offset: r.get(7)?,
        })
    })?
    .collect()
}

pub(crate) fn pcrs(
    c: &Connection,
    pid: u16,
    from: u64,
    to: u64,
    limit: u32,
) -> rusqlite::Result<Vec<PcrRow>> {
    let mut st = c.prepare_cached(
        "SELECT pid, packet_index, offset, pcr, discontinuity FROM pcrs \
         WHERE pid = ?1 AND offset BETWEEN ?2 AND ?3 ORDER BY offset LIMIT ?4",
    )?;
    st.query_map(params![pid, sql_offset(from), sql_offset(to), limit], |r| {
        Ok(PcrRow {
            pid: r.get(0)?,
            packet_index: r.get(1)?,
            offset: r.get(2)?,
            pcr: r.get(3)?,
            discontinuity: r.get(4)?,
        })
    })?
    .collect()
}

pub(crate) fn tracks(c: &Connection) -> rusqlite::Result<Vec<TrackRow>> {
    let mut st = c.prepare_cached(
        "SELECT pid, program, stream_type, kind, codec, unit FROM tracks ORDER BY pid",
    )?;
    st.query_map([], |r| {
        let kind: u8 = r.get(3)?;
        Ok(TrackRow {
            pid: r.get(0)?,
            program: r.get(1)?,
            stream_type: r.get(2)?,
            kind: track_kind(kind, r.get(4)?).ok_or_else(|| out_of_range(3, i64::from(kind)))?,
            unit: unit_kind(5, r.get(5)?)?,
        })
    })?
    .collect()
}

/// Colonne `raw_time` de `units` : l'instant brut seul, en entier ; avec une durée exacte, un blob
/// (nombre et fréquence, puis l'instant s'il existe, petit-boutistes).
///
/// Pas de colonne de plus : au-delà de 13, SQLite quitte sa comparaison rapide des clés, et l'index se
/// construit nettement moins vite (test `units_keep_thirteen_columns`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Raw {
    time: Option<i64>,
    samples: Option<Samples>,
}

impl Raw {
    fn of(u: &Unit) -> Raw {
        Raw {
            time: u.raw_time,
            samples: u.samples,
        }
    }
}

impl ToSql for Raw {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        let Some(s) = self.samples else {
            return Ok(self.time.map_or(ToSqlOutput::from(Null), ToSqlOutput::from));
        };
        let mut out = Vec::with_capacity(16);
        out.extend(s.count.to_le_bytes());
        out.extend(s.rate.to_le_bytes());
        out.extend(self.time.into_iter().flat_map(i64::to_le_bytes));
        Ok(ToSqlOutput::from(out))
    }
}

impl FromSql for Raw {
    fn column_result(v: ValueRef<'_>) -> FromSqlResult<Raw> {
        let ValueRef::Blob(b) = v else {
            return Ok(Raw {
                time: Option::column_result(v)?,
                samples: None,
            });
        };
        let bad = || FromSqlError::InvalidType;
        let (count, rest) = b.split_first_chunk().ok_or_else(bad)?;
        let (rate, rest) = rest.split_first_chunk().ok_or_else(bad)?;
        let time = match rest {
            [] => None,
            _ => Some(i64::from_le_bytes(rest.try_into().map_err(|_| bad())?)),
        };
        Ok(Raw {
            time,
            samples: Some(Samples {
                count: u32::from_le_bytes(*count),
                rate: u32::from_le_bytes(*rate),
            }),
        })
    }
}

const UNIT_COLUMNS: &str = "pid, seq, offset, size, kind, time_kind, pts33, duration, time, \
     seg, seg_hint, damaged, raw_time";

fn unit_of(r: &Row<'_>) -> rusqlite::Result<Unit> {
    let Raw { time, samples } = r.get(12)?;
    Ok(Unit {
        pid: r.get(0)?,
        seq: r.get(1)?,
        offset: r.get(2)?,
        size: r.get(3)?,
        kind: unit_kind(4, r.get(4)?)?,
        time_kind: time_kind(5, r.get(5)?)?,
        pts33: r.get(6)?,
        duration: r.get(7)?,
        time: r.get(8)?,
        seg: r.get(9)?,
        seg_hint: r.get(10)?,
        damaged: r.get(11)?,
        raw_time: time,
        samples,
    })
}

/// `time < to && time + max(min(duration, MAX_UNIT_TICKS), 1) > from` (sans durée ou de durée
/// nulle : un tick, pour qu'une unité au début exact d'une image tombe dans cette image).
pub(crate) fn units_overlapping(
    c: &Connection,
    pid: u32,
    from: i64,
    to: i64,
) -> rusqlite::Result<Vec<Unit>> {
    let mut st = c.prepare_cached(&format!(
        "SELECT {UNIT_COLUMNS} FROM units WHERE pid = ?1 AND time > ?2 AND time < ?3 \
         AND time + max(min(coalesce(duration, 0), ?4), 1) > ?5 ORDER BY time, seq"
    ))?;
    st.query_map(
        params![
            pid,
            from.saturating_sub(MAX_UNIT_TICKS),
            to,
            MAX_UNIT_TICKS,
            from
        ],
        unit_of,
    )?
    .collect()
}

/// Unités du segment `seg` de la piste telles que `time < to && time + max(min(duration,
/// MAX_UNIT_TICKS), 1) > from` (index `units_seg` imposé : sans statistiques, SQLite
/// préférerait `units_time` et parcourrait les autres segments), par instant croissant, au plus
/// `?7`.
fn overlapping_in_seg_sql() -> String {
    format!(
        "SELECT {UNIT_COLUMNS} FROM units INDEXED BY units_seg WHERE pid = ?1 AND seg = ?2 \
         AND time > ?3 AND time < ?4 AND time + max(min(coalesce(duration, 0), ?5), 1) > ?6 \
         ORDER BY time, seq LIMIT ?7"
    )
}

/// Comme [`units_overlapping`], dans le segment `seg` de la piste seulement, au plus `limit`.
pub(crate) fn units_overlapping_in_seg(
    c: &Connection,
    pid: u32,
    seg: u32,
    (from, to): (i64, i64),
    limit: usize,
) -> rusqlite::Result<Vec<Unit>> {
    let mut st = c.prepare_cached(&overlapping_in_seg_sql())?;
    st.query_map(
        params![
            pid,
            seg,
            from.saturating_sub(MAX_UNIT_TICKS),
            to,
            MAX_UNIT_TICKS,
            from,
            sql_limit(limit)
        ],
        unit_of,
    )?
    .collect()
}

/// Unités du segment `seg` de la piste telles que `from <= time < to` (index `units_seg`
/// imposé), au plus `?5`.
fn starting_in_seg_sql() -> String {
    format!(
        "SELECT {UNIT_COLUMNS} FROM units INDEXED BY units_seg WHERE pid = ?1 AND seg = ?2 \
         AND time >= ?3 AND time < ?4 ORDER BY time, seq LIMIT ?5"
    )
}

/// Comme [`units_starting_in`], dans le segment `seg` de la piste seulement, au plus `limit`.
pub(crate) fn units_starting_in_seg(
    c: &Connection,
    pid: u32,
    seg: u32,
    (from, to): (i64, i64),
    limit: usize,
) -> rusqlite::Result<Vec<Unit>> {
    let mut st = c.prepare_cached(&starting_in_seg_sql())?;
    st.query_map(params![pid, seg, from, to, sql_limit(limit)], unit_of)?
        .collect()
}

/// Limite SQL (`LIMIT`) bornée à `i64::MAX`.
fn sql_limit(v: usize) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

/// Dernière unité d'un segment d'offset `≤ ?4` (index `units_seg`).
fn last_sql() -> String {
    format!(
        "SELECT {UNIT_COLUMNS} FROM units WHERE pid = ?1 AND seg = ?2 AND time <= ?3 \
         AND offset <= ?4 ORDER BY time DESC, seq DESC LIMIT 1"
    )
}

pub(crate) fn last_unit_at_or_before(
    c: &Connection,
    pid: u32,
    seg: u32,
    t: i64,
    max_offset: u64,
) -> rusqlite::Result<Option<Unit>> {
    let mut st = c.prepare_cached(&last_sql())?;
    st.query_row(params![pid, seg, t, sql_offset(max_offset)], unit_of)
        .optional()
}

/// Unités du PID de rang dans `[from, to)`, par rang (alignées ou non, avec ou sans instant).
pub(crate) fn units_by_seq(
    c: &Connection,
    pid: u32,
    from: u64,
    to: u64,
) -> rusqlite::Result<Vec<Unit>> {
    let mut st = c.prepare_cached(&format!(
        "SELECT {UNIT_COLUMNS} FROM units WHERE pid = ?1 AND seq >= ?2 AND seq < ?3 ORDER BY seq"
    ))?;
    st.query_map(params![pid, sql_offset(from), sql_offset(to)], unit_of)?
        .collect()
}

/// `from <= time < to`.
pub(crate) fn units_starting_in(
    c: &Connection,
    pid: u32,
    from: i64,
    to: i64,
) -> rusqlite::Result<Vec<Unit>> {
    let mut st = c.prepare_cached(&format!(
        "SELECT {UNIT_COLUMNS} FROM units WHERE pid = ?1 AND time >= ?2 AND time < ?3 \
         ORDER BY time, seq"
    ))?;
    st.query_map(params![pid, from, to], unit_of)?.collect()
}

/// Unités sans instant de la piste entre deux instants (voir [`crate::Store::untimed_between`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Untimed {
    /// Sans instant (`pts33` absent).
    pub unplaced: u32,
    /// Non alignées (`pts33` présent, `time` absent).
    pub unaligned: u32,
}

/// Rang de la dernière unité d'instant `< ?2` (index `units_time`).
const BEFORE_SQL: &str =
    "SELECT seq FROM units WHERE pid = ?1 AND time < ?2 ORDER BY time DESC, seq DESC LIMIT 1";
/// Rang de la première unité d'instant `≥ ?2` (index `units_time`).
const FROM_SQL: &str =
    "SELECT seq FROM units WHERE pid = ?1 AND time >= ?2 ORDER BY time, seq LIMIT 1";
/// Unités sans `time` de rang dans `(?2, ?3)` et de position dans `[?4, ?5]` (index partiel
/// couvrant `units_untimed`, imposé : seules les unités sans instant ou non alignées sont
/// parcourues, sans lecture de la table ; plan vérifié par `unit_queries_use_their_indexes`).
const UNTIMED_SQL: &str = "SELECT coalesce(sum(pts33 IS NULL), 0), \
     coalesce(sum(pts33 IS NOT NULL), 0) FROM units INDEXED BY units_untimed \
     WHERE pid = ?1 AND time IS NULL AND seq > ?2 AND seq < ?3 AND offset >= ?4 AND offset <= ?5";

/// Unités `time IS NULL` de rang strictement compris entre celui de la dernière unité d'instant
/// `< from` et celui de la première d'instant `≥ to` (bornes ouvertes si elles manquent ; dans
/// l'ordre des rangs, quel que soit celui des instants), de position dans `offsets`.
/// `(i64::MIN, i64::MAX)` : tous les rangs, sans les rechercher.
pub(crate) fn untimed_between(
    c: &Connection,
    pid: u32,
    from: i64,
    to: i64,
    offsets: RangeInclusive<u64>,
) -> rusqlite::Result<Untimed> {
    let seq_of = |sql: &str, t: i64| -> rusqlite::Result<Option<i64>> {
        c.prepare_cached(sql)?
            .query_row(params![pid, t], |r| r.get(0))
            .optional()
    };
    let (lo, hi) = if (from, to) == (i64::MIN, i64::MAX) {
        (-1, i64::MAX)
    } else {
        (
            seq_of(BEFORE_SQL, from)?.unwrap_or(-1),
            seq_of(FROM_SQL, to)?.unwrap_or(i64::MAX),
        )
    };
    let (first, last) = (sql_offset(*offsets.start()), sql_offset(*offsets.end()));
    c.prepare_cached(UNTIMED_SQL)?.query_row(
        params![pid, lo.min(hi), lo.max(hi), first, last],
        |r| {
            Ok(Untimed {
                unplaced: r.get(0)?,
                unaligned: r.get(1)?,
            })
        },
    )
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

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

    fn timed<T>(f: impl FnOnce() -> T) -> (T, Duration) {
        let t0 = Instant::now();
        let v = f();
        (v, t0.elapsed())
    }

    /// 250 000 unités d'une piste (3 segments ; le segment 2 commence loin) : chaque requête de
    /// l'alignement passe par son index, et reste rapide là où le segment n'a aucune unité avant
    /// l'instant demandé ou là où toute la piste précède la fenêtre (minors 2 et 3, T9 tour 1).
    /// Au-delà de 13 colonnes, SQLite compare les clés par sa voie lente : indexation 2 % plus longue.
    #[test]
    fn units_keep_thirteen_columns() {
        let c = Connection::open_in_memory().unwrap();
        crate::schema::create(&c).unwrap();
        let n: u32 = c
            .query_row("SELECT count(*) FROM pragma_table_info('units')", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(n, 13);
    }

    #[test]
    fn raw_column_round_trips() {
        let c = Connection::open_in_memory().unwrap();
        let samples = [
            None,
            Some(Samples {
                count: u32::MAX,
                rate: 44_100,
            }),
        ];
        for time in [None, Some(0), Some(i64::MIN), Some(-1), Some(i64::MAX)] {
            for samples in samples {
                let raw = Raw { time, samples };
                let back: Raw = c.query_row("SELECT ?1", [raw], |r| r.get(0)).unwrap();
                assert_eq!(back, raw);
            }
        }
        for len in [0, 1, 7, 9, 15, 17] {
            let bad = c.query_row("SELECT zeroblob(?1)", [len], |r| r.get::<_, Raw>(0));
            assert!(bad.is_err(), "{len}");
        }
    }

    #[test]
    fn unit_queries_use_their_indexes() {
        const N: u64 = 250_000;
        let mut c = Connection::open_in_memory().unwrap();
        crate::schema::create(&c).unwrap();
        let rows: Vec<Unit> = (0..N)
            .map(|i| {
                let seg = u32::try_from(i * 3 / N).unwrap();
                // 1 sur 1000 non alignée, 1 sur 1000 sans instant.
                let (time, pts33) = match i % 1000 {
                    0 => (None, Some(i)),
                    1 => (None, None),
                    _ => (Some(i64::try_from(i).unwrap() * 2160), Some(i)),
                };
                Unit {
                    pid: 0x101,
                    seq: i,
                    offset: i * 188,
                    size: 96,
                    kind: UnitKind::AudioFrame,
                    time_kind: TimeKind::Pts,
                    pts33,
                    raw_time: None,
                    samples: None,
                    duration: Some(2160),
                    time,
                    seg: time.map(|_| seg),
                    seg_hint: seg,
                    damaged: false,
                }
            })
            .collect();
        let tx = c.transaction().unwrap();
        insert_units(&tx, &rows).unwrap();
        tx.commit().unwrap();
        // Plans sans statistiques (la production ne lance jamais `ANALYZE`), puis avec.
        let expected = [
            (
                last_sql(),
                "SEARCH units USING INDEX units_seg (pid=? AND seg=? AND time<?)",
            ),
            (
                BEFORE_SQL.to_owned(),
                "SEARCH units USING COVERING INDEX units_time (pid=? AND time<?)",
            ),
            (
                FROM_SQL.to_owned(),
                "SEARCH units USING COVERING INDEX units_time (pid=? AND time>?)",
            ),
            (
                UNTIMED_SQL.to_owned(),
                "SEARCH units USING COVERING INDEX units_untimed (pid=? AND seq>? AND seq<?)",
            ),
            (
                overlapping_in_seg_sql(),
                "SEARCH units USING INDEX units_seg (pid=? AND seg=? AND time>? AND time<?)",
            ),
            (
                starting_in_seg_sql(),
                "SEARCH units USING INDEX units_seg (pid=? AND seg=? AND time>? AND time<?)",
            ),
        ];
        for analyzed in [false, true] {
            if analyzed {
                c.execute_batch("ANALYZE").unwrap();
            }
            for (sql, want) in &expected {
                assert_eq!(plan(&c, sql), *want, "ANALYZE {analyzed} : {sql}");
            }
        }
        let t_end = i64::try_from(N).unwrap() * 2160;
        // Segment 2 sans unité avant l'instant : `units_seg` le dit tout de suite.
        let (last, d1) = timed(|| last_unit_at_or_before(&c, 0x101, 2, 1000, u64::MAX).unwrap());
        assert_eq!(last, None);
        // Fenêtre au-delà de toute la piste : la borne basse est la dernière unité, aucune haute.
        let (u, d2) =
            timed(|| untimed_between(&c, 0x101, t_end + 10, t_end + 20, 0..=u64::MAX).unwrap());
        assert_eq!(u, Untimed::default());
        // Fenêtre avant toute la piste : borne basse absente, toute la piste avant la haute.
        let (u, d3) = timed(|| untimed_between(&c, 0x101, -20, 4320, 0..=u64::MAX).unwrap());
        assert_eq!(
            u,
            Untimed {
                unplaced: 1,
                unaligned: 1
            }
        );
        // Fenêtre sans borne : tout l'index partiel (500 unités).
        let (u, d4) =
            timed(|| untimed_between(&c, 0x101, i64::MIN, i64::MAX, 0..=u64::MAX).unwrap());
        assert_eq!((u.unplaced, u.unaligned), (250, 250));
        // Requêtes par segment de piste (Tâches 7 et 8 de M8-0) : fenêtre du segment 1 au début
        // du segment 2 (aucune unité du segment 1 rendue), puis au cœur du segment 1.
        let start2 = i64::try_from(2 * N / 3 + 1).unwrap() * 2160;
        let (v, d5) = timed(|| {
            units_starting_in_seg(&c, 0x101, 1, (start2, start2 + 4320), usize::MAX).unwrap()
        });
        assert_eq!(v, []);
        let mid1 = i64::try_from(N / 2 + 10).unwrap() * 2160;
        let (v, d6) = timed(|| {
            units_overlapping_in_seg(&c, 0x101, 1, (mid1, mid1 + 4320), usize::MAX).unwrap()
        });
        assert_eq!(v.len(), 2);
        assert!(v.iter().all(|u| u.seg == Some(1)));
        for d in [d1, d2, d3, d4, d5, d6] {
            assert!(d < Duration::from_millis(20), "{d:?}");
        }
    }
}
