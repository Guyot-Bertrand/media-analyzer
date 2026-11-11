//! PCR, pistes et unités : lignes, écriture (fil écrivain) et requêtes (connexion « requêtes »).

use std::ops::RangeInclusive;

use ma_core::{AudioCodec, TimeKind, TrackKind, Unit, UnitKind};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};

/// Durée maximale d'une unité prise en compte par [`crate::Store::units_overlapping`] (ticks
/// de 90 kHz ; une trame audio plus longue est comptée pour cette durée).
pub const MAX_UNIT_TICKS: i64 = 45_000;

/// Piste d'un programme (autre qu'une vidéo analysée).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TrackRow {
    pub pid: u16,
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
         seg_hint, damaged) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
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
            u.damaged
        ])?;
    }
    Ok(())
}

pub(crate) fn pcrs(c: &Connection, pid: u16, from: u64, to: u64) -> rusqlite::Result<Vec<PcrRow>> {
    let mut st = c.prepare_cached(
        "SELECT pid, packet_index, offset, pcr, discontinuity FROM pcrs \
         WHERE pid = ?1 AND offset BETWEEN ?2 AND ?3 ORDER BY offset",
    )?;
    st.query_map(params![pid, sql_offset(from), sql_offset(to)], |r| {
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

const UNIT_COLUMNS: &str =
    "pid, seq, offset, size, kind, time_kind, pts33, duration, time, seg, seg_hint, damaged";

fn unit_of(r: &Row<'_>) -> rusqlite::Result<Unit> {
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
    })
}

/// `time < to && time + max(min(duration, MAX_UNIT_TICKS), 1) > from` (sans durée ou de durée
/// nulle : un tick, pour qu'une unité au début exact d'une image tombe dans cette image).
pub(crate) fn units_overlapping(
    c: &Connection,
    pid: u16,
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

pub(crate) fn last_unit_at_or_before(
    c: &Connection,
    pid: u16,
    seg: u32,
    t: i64,
) -> rusqlite::Result<Option<Unit>> {
    let mut st = c.prepare_cached(&format!(
        "SELECT {UNIT_COLUMNS} FROM units WHERE pid = ?1 AND seg = ?2 AND time <= ?3 \
         ORDER BY time DESC, seq DESC LIMIT 1"
    ))?;
    st.query_row(params![pid, seg, t], unit_of).optional()
}

/// Unités du PID de rang dans `[from, to)`, par rang (alignées ou non, avec ou sans instant).
pub(crate) fn units_by_seq(
    c: &Connection,
    pid: u16,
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
    pid: u16,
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

/// Unités `time IS NULL` de rang strictement compris entre celui de la dernière unité d'instant
/// `< from` et celui de la première d'instant `≥ to` (bornes ouvertes si elles manquent ; dans
/// l'ordre des rangs, quel que soit celui des instants).
pub(crate) fn untimed_between(
    c: &Connection,
    pid: u16,
    from: i64,
    to: i64,
) -> rusqlite::Result<Untimed> {
    let mut st = c.prepare_cached(
        "WITH b AS (SELECT \
           coalesce((SELECT seq FROM units WHERE pid = ?1 AND time < ?2 \
                     ORDER BY time DESC, seq DESC LIMIT 1), -1) AS lo, \
           coalesce((SELECT seq FROM units WHERE pid = ?1 AND time >= ?3 \
                     ORDER BY time, seq LIMIT 1), ?4) AS hi) \
         SELECT coalesce(sum(pts33 IS NULL), 0), coalesce(sum(pts33 IS NOT NULL), 0) \
         FROM units, b WHERE pid = ?1 AND time IS NULL \
         AND seq > min(b.lo, b.hi) AND seq < max(b.lo, b.hi)",
    )?;
    st.query_row(params![pid, from, to, i64::MAX], |r| {
        Ok(Untimed {
            unplaced: r.get(0)?,
            unaligned: r.get(1)?,
        })
    })
}

/// Unités non alignées (instant brut connu, segment ambigu) dont `seg_hint` est dans `hints`.
pub(crate) fn unaligned_count(
    c: &Connection,
    pid: u16,
    hints: &RangeInclusive<u32>,
) -> rusqlite::Result<u32> {
    let mut st = c.prepare_cached(
        "SELECT count(*) FROM units WHERE pid = ?1 AND seg_hint BETWEEN ?2 AND ?3 \
         AND time IS NULL AND pts33 IS NOT NULL",
    )?;
    st.query_row(params![pid, hints.start(), hints.end()], |r| r.get(0))
}
