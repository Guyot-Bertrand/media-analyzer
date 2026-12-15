//! Résultats TR 101 290 d'une analyse (spec M3 §3.2, §3.3) : états des indicateurs, résumé par
//! (indicateur, PID) indépendant de la sourdine, histogramme des occurrences sur la durée du
//! fichier et informations PCR (2.4) par tranche de 100 ms d'arrivée.
//!
//! Tables (`WITHOUT ROWID`, `run` en tête de clé, « aucun PID » ou « aucun programme » = −1,
//! indicateur rangé par son code normatif, « 1.4 ») :
//! - `tr_states(run, indicator, pid, program, state, checks, mean_bps)` : une ligne par clé,
//!   remplacée par chaque lot qui la porte ;
//! - `tr_summary(run, indicator, pid, total, first_*, last_*)` : remplacée par chaque lot ;
//!   `*_program` est le programme de la recherche d'image de l'occurrence (−1 : aucun) ;
//! - `tr_hist(run, indicator, pid, bucket, count)` : les deltas s'ajoutent
//!   (`count = count + excluded.count`) ;
//! - `tr_pcr_info(run, pid, slice, …)` : une ligne par tranche ; une tranche qui revient (même
//!   PID, même tranche, en deux lots) se fusionne : écarts extrêmes des deux, PCR additionnés
//!   (plafonnés à `u32::MAX`), débit moyen de la plus récente (pente de la droite à son dernier
//!   PCR, comme dans une tranche gardée en mémoire).
//!
//! Les requêtes lisent sur la connexion « requêtes » et ramènent les séries à `points` valeurs
//! par regroupement de tranches contiguës ([`group_of`]).

use ma_core::{Indicator, IndicatorState};
use rusqlite::types::Type;
use rusqlite::{Connection, Row, Transaction, params};

/// Tranches de l'histogramme d'un (indicateur, PID) sur la durée du fichier.
pub const HIST_BUCKETS: u32 = 1_024;

/// Groupes rendus au plus par `Store::pcr_info` (comme `MAX_SERIES_POINTS` pour les débits).
pub const MAX_PCR_POINTS: u32 = 4_096;

/// État d'un indicateur sur un PID, un programme ou le flux.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrStateRow {
    pub indicator: Indicator,
    pub pid: Option<u16>,
    pub program: Option<u16>,
    pub state: IndicatorState,
    /// Contrôles faits (créneaux évalués).
    pub checks: u64,
    /// Débit moyen mesuré par 2.4 (pente de la dernière minute), en bit/s.
    pub mean_bps: Option<u64>,
}

/// Position d'une occurrence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OccurrencePos {
    /// Numéro du paquet (rang dans le fichier, à partir de 0).
    pub packet: u64,
    /// Offset de l'octet 0x47 du paquet.
    pub offset: u64,
    /// Instant d'arrivée, en ticks de 27 MHz.
    pub arrival: Option<i64>,
    /// Image d'affichage la plus proche.
    pub decode_idx: Option<u32>,
    /// Programme dont la vidéo de référence porte `decode_idx` (celui de la recherche d'image,
    /// qui n'est pas toujours le programme du PID) ; `None` sans image.
    pub program: Option<u16>,
}

/// Résumé d'un (indicateur, PID) : total exact, première et dernière occurrence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrSummaryRow {
    pub indicator: Indicator,
    pub pid: Option<u16>,
    pub total: u64,
    pub first: OccurrencePos,
    pub last: OccurrencePos,
}

/// Occurrences à ajouter à une tranche de l'histogramme (`bucket < HIST_BUCKETS`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HistDelta {
    pub indicator: Indicator,
    pub pid: Option<u16>,
    pub bucket: u32,
    pub count: u64,
}

/// Informations PCR d'un PID sur une tranche de 100 ms d'arrivée (`slice = arrivée / SLICE_TICKS`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PcrInfoRow {
    pub pid: u16,
    pub slice: i64,
    /// Débit moyen (pente de la droite de la dernière minute), en bit/s.
    pub mean_bps: u64,
    /// Écarts extrêmes à cette droite, en ns, signés.
    pub dev_min_ns: i64,
    pub dev_max_ns: i64,
    /// PCR jugés dans la tranche.
    pub pcrs: u32,
}

/// Lot de résultats TR d'une analyse.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrBatch {
    /// Remplacent les lignes de même (indicateur, PID, programme).
    pub states: Vec<TrStateRow>,
    /// Remplacent les lignes de même (indicateur, PID).
    pub summary: Vec<TrSummaryRow>,
    /// S'ajoutent aux tranches.
    pub hist: Vec<HistDelta>,
    /// Se fusionnent avec les lignes de même (PID, tranche) : `dev_min_ns` et `dev_max_ns`
    /// extrêmes, `pcrs` additionnés, `mean_bps` de la ligne nouvelle.
    pub pcr_info: Vec<PcrInfoRow>,
}

impl TrBatch {
    /// Lignes du lot.
    pub(crate) fn rows(&self) -> usize {
        self.states.len() + self.summary.len() + self.hist.len() + self.pcr_info.len()
    }
}

/// Groupe (de 0 à `points − 1`) du rang `k` parmi `n` rangs ramenés à `points ≤ n` groupes
/// contigus : le groupe `i` commence au rang `⌊i × n / points⌋` ; tailles `⌊n / points⌋` ou
/// `⌈n / points⌉`, exactement `points` groupes.
pub(crate) fn group_of(k: u64, n: u64, points: u64) -> usize {
    let g = (u128::from(k) + 1) * u128::from(points);
    usize::try_from((g - 1) / u128::from(n)).unwrap_or(usize::MAX)
}

/// Premier rang du groupe `i` (voir [`group_of`]).
pub(crate) fn group_start(i: u64, n: u64, points: u64) -> u64 {
    u64::try_from(u128::from(i) * u128::from(n) / u128::from(points)).unwrap_or(u64::MAX)
}

pub(crate) fn opt_id(v: Option<u16>) -> i64 {
    v.map_or(-1, i64::from)
}

fn id_of(v: i64, col: usize) -> rusqlite::Result<Option<u16>> {
    if v == -1 {
        return Ok(None);
    }
    u16::try_from(v)
        .map(Some)
        .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(col, v))
}

fn state_code(s: IndicatorState) -> i64 {
    match s {
        IndicatorState::Pending => 0,
        IndicatorState::Correct => 1,
        IndicatorState::NotEvaluable => 2,
        IndicatorState::Warning => 3,
        IndicatorState::Error => 4,
        IndicatorState::Disabled => 5,
    }
}

fn state_of(code: i64, col: usize) -> rusqlite::Result<IndicatorState> {
    Ok(match code {
        0 => IndicatorState::Pending,
        1 => IndicatorState::Correct,
        2 => IndicatorState::NotEvaluable,
        3 => IndicatorState::Warning,
        4 => IndicatorState::Error,
        5 => IndicatorState::Disabled,
        _ => return Err(rusqlite::Error::IntegralValueOutOfRange(col, code)),
    })
}

fn indicator_of(r: &Row<'_>, col: usize) -> rusqlite::Result<Indicator> {
    let code: String = r.get(col)?;
    Indicator::from_code(&code).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(col, Type::Text, "indicateur inconnu".into())
    })
}

/// Écrit un lot (fil écrivain) ; rend le nombre de lignes.
pub(crate) fn insert(tx: &Transaction<'_>, run: u32, b: &TrBatch) -> rusqlite::Result<u64> {
    let mut st = tx.prepare_cached(
        "INSERT OR REPLACE INTO tr_states(run, indicator, pid, program, state, checks, mean_bps)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;
    for r in &b.states {
        st.execute(params![
            run,
            r.indicator.code(),
            opt_id(r.pid),
            opt_id(r.program),
            state_code(r.state),
            r.checks,
            r.mean_bps
        ])?;
    }
    let mut st = tx.prepare_cached(
        "INSERT OR REPLACE INTO tr_summary(run, indicator, pid, total,
             first_packet, first_offset, first_arrival, first_decode, first_program,
             last_packet, last_offset, last_arrival, last_decode, last_program)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
    )?;
    for r in &b.summary {
        st.execute(params![
            run,
            r.indicator.code(),
            opt_id(r.pid),
            r.total,
            r.first.packet,
            r.first.offset,
            r.first.arrival,
            r.first.decode_idx,
            opt_id(r.first.program),
            r.last.packet,
            r.last.offset,
            r.last.arrival,
            r.last.decode_idx,
            opt_id(r.last.program)
        ])?;
    }
    let mut st = tx.prepare_cached(
        "INSERT INTO tr_hist(run, indicator, pid, bucket, count) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT DO UPDATE SET count = count + excluded.count",
    )?;
    for r in &b.hist {
        st.execute(params![
            run,
            r.indicator.code(),
            opt_id(r.pid),
            r.bucket,
            r.count
        ])?;
    }
    let mut st = tx.prepare_cached(
        "INSERT INTO tr_pcr_info(run, pid, slice, mean_bps, dev_min_ns, dev_max_ns, pcrs)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(run, pid, slice) DO UPDATE SET
             mean_bps = excluded.mean_bps,
             dev_min_ns = min(dev_min_ns, excluded.dev_min_ns),
             dev_max_ns = max(dev_max_ns, excluded.dev_max_ns),
             pcrs = min(pcrs + excluded.pcrs, 4294967295)",
    )?;
    for r in &b.pcr_info {
        st.execute(params![
            run,
            r.pid,
            r.slice,
            r.mean_bps,
            r.dev_min_ns,
            r.dev_max_ns,
            r.pcrs
        ])?;
    }
    Ok(b.rows() as u64)
}

/// États de `run`, par (indicateur, PID, programme) croissants (« aucun » en tête).
pub(crate) fn states(c: &Connection, run: u32) -> rusqlite::Result<Vec<TrStateRow>> {
    let mut rows = c
        .prepare_cached(
            "SELECT indicator, pid, program, state, checks, mean_bps FROM tr_states
             WHERE run = ?1",
        )?
        .query_map([run], |r| {
            Ok(TrStateRow {
                indicator: indicator_of(r, 0)?,
                pid: id_of(r.get(1)?, 1)?,
                program: id_of(r.get(2)?, 2)?,
                state: state_of(r.get(3)?, 3)?,
                checks: r.get(4)?,
                mean_bps: r.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.sort_by_key(|r| (r.indicator, r.pid, r.program));
    Ok(rows)
}

fn occurrence(r: &Row<'_>, col: usize) -> rusqlite::Result<OccurrencePos> {
    Ok(OccurrencePos {
        packet: r.get(col)?,
        offset: r.get(col + 1)?,
        arrival: r.get(col + 2)?,
        decode_idx: r.get(col + 3)?,
        program: id_of(r.get(col + 4)?, col + 4)?,
    })
}

/// Résumés de `run` des PID `pids` (vide : tous, « aucun PID » compris), par (indicateur, PID).
pub(crate) fn summary(
    c: &Connection,
    run: u32,
    pids: &[u16],
) -> rusqlite::Result<Vec<TrSummaryRow>> {
    let mut rows = c
        .prepare_cached(
            "SELECT indicator, pid, total,
                    first_packet, first_offset, first_arrival, first_decode, first_program,
                    last_packet, last_offset, last_arrival, last_decode, last_program
             FROM tr_summary WHERE run = ?1",
        )?
        .query_map([run], |r| {
            Ok(TrSummaryRow {
                indicator: indicator_of(r, 0)?,
                pid: id_of(r.get(1)?, 1)?,
                total: r.get(2)?,
                first: occurrence(r, 3)?,
                last: occurrence(r, 8)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if !pids.is_empty() {
        rows.retain(|r| r.pid.is_some_and(|p| pids.contains(&p)));
    }
    rows.sort_by_key(|r| (r.indicator, r.pid));
    Ok(rows)
}

/// Histogramme de `ind` sur les PID `pids` réunis (vide : tous les PID, « aucun PID » compris),
/// ramené à `min(points, HIST_BUCKETS)` sommes de tranches contiguës (`points` nul : vide). Une
/// tranche hors de `[0, HIST_BUCKETS)` compte dans la dernière.
pub(crate) fn histogram(
    c: &Connection,
    run: u32,
    ind: Indicator,
    pids: &[u16],
    points: u32,
) -> rusqlite::Result<Vec<u64>> {
    let points = points.min(HIST_BUCKETS);
    let mut out = vec![0u64; points as usize];
    if points == 0 {
        return Ok(out);
    }
    // Les PID demandés en une seule lecture (`pid IN (…)`) ; aucun : tous les PID.
    let sql = if pids.is_empty() {
        "SELECT bucket, count FROM tr_hist WHERE run = ? AND indicator = ?".to_owned()
    } else {
        format!(
            "SELECT bucket, count FROM tr_hist WHERE run = ? AND indicator = ? AND pid IN ({})",
            vec!["?"; pids.len()].join(", ")
        )
    };
    let mut args: Vec<rusqlite::types::Value> =
        vec![i64::from(run).into(), ind.code().to_owned().into()];
    args.extend(
        pids.iter()
            .map(|&p| rusqlite::types::Value::from(i64::from(p))),
    );
    let mut st = c.prepare_cached(&sql)?;
    let mut rows = st.query(rusqlite::params_from_iter(args))?;
    while let Some(r) = rows.next()? {
        let bucket: u32 = r.get(0)?;
        let count: u64 = r.get(1)?;
        let k = bucket.min(HIST_BUCKETS - 1);
        let g = group_of(u64::from(k), u64::from(HIST_BUCKETS), u64::from(points));
        if let Some(v) = out.get_mut(g) {
            *v = v.saturating_add(count);
        }
    }
    Ok(out)
}

/// Informations PCR du PID, de sa première à sa dernière tranche, ramenées à
/// `min(points, MAX_PCR_POINTS)` groupes contigus au plus (`points` nul : vide) ; un groupe sans
/// tranche n'a pas de ligne. Ligne d'un groupe : `slice` de sa première tranche, écarts
/// extrêmes, PCR sommés, `mean_bps` moyen pondéré par les PCR (moyenne simple si aucun PCR).
pub(crate) fn pcr_info(
    c: &Connection,
    run: u32,
    pid: u16,
    points: u32,
) -> rusqlite::Result<Vec<PcrInfoRow>> {
    if points == 0 {
        return Ok(Vec::new());
    }
    let range: Option<(i64, i64)> = c
        .prepare_cached(
            "SELECT min(slice), max(slice) FROM tr_pcr_info WHERE run = ?1 AND pid = ?2",
        )?
        .query_row(params![run, pid], |r| {
            Ok(
                match (r.get::<_, Option<i64>>(0)?, r.get::<_, Option<i64>>(1)?) {
                    (Some(a), Some(b)) => Some((a, b)),
                    _ => None,
                },
            )
        })?;
    let Some((first, last)) = range else {
        return Ok(Vec::new());
    };
    let n = last.abs_diff(first) + 1;
    let points = u64::from(points.min(MAX_PCR_POINTS)).min(n);
    let mut st = c.prepare_cached(
        "SELECT slice, mean_bps, dev_min_ns, dev_max_ns, pcrs FROM tr_pcr_info
         WHERE run = ?1 AND pid = ?2 ORDER BY slice",
    )?;
    let mut rows = st.query(params![run, pid])?;
    let mut out: Vec<PcrInfoRow> = Vec::new();
    // Groupe en cours : (groupe, Σ mean × pcrs, Σ mean, lignes).
    let mut acc: Option<(usize, u128, u128, u64)> = None;
    let close = |out: &mut Vec<PcrInfoRow>, acc: Option<(usize, u128, u128, u64)>| {
        if let (Some((_, weighted, plain, lines)), Some(row)) = (acc, out.last_mut()) {
            let mean = if row.pcrs > 0 {
                weighted / u128::from(row.pcrs)
            } else {
                plain / u128::from(lines.max(1))
            };
            row.mean_bps = u64::try_from(mean).unwrap_or(u64::MAX);
        }
    };
    while let Some(r) = rows.next()? {
        let row = PcrInfoRow {
            pid,
            slice: r.get(0)?,
            mean_bps: r.get(1)?,
            dev_min_ns: r.get(2)?,
            dev_max_ns: r.get(3)?,
            pcrs: r.get(4)?,
        };
        let g = group_of(row.slice.abs_diff(first), n, points);
        let mean = u128::from(row.mean_bps);
        match acc.as_mut() {
            Some((cur, weighted, plain, lines)) if *cur == g => {
                if let Some(o) = out.last_mut() {
                    o.dev_min_ns = o.dev_min_ns.min(row.dev_min_ns);
                    o.dev_max_ns = o.dev_max_ns.max(row.dev_max_ns);
                    o.pcrs = o.pcrs.saturating_add(row.pcrs);
                }
                *weighted += mean * u128::from(row.pcrs);
                *plain += mean;
                *lines += 1;
            }
            _ => {
                close(&mut out, acc);
                out.push(row);
                acc = Some((g, mean * u128::from(row.pcrs), mean, 1));
            }
        }
    }
    close(&mut out, acc);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_cover_every_rank_once() {
        for (n, points) in [
            (1_000u64, 100u64),
            (1_024, 16),
            (1_000, 300),
            (7, 7),
            (10, 3),
        ] {
            let mut sizes = vec![0u64; usize::try_from(points).unwrap()];
            for k in 0..n {
                let g = group_of(k, n, points);
                assert!(group_start(g as u64, n, points) <= k, "{n} {points} {k}");
                sizes[g] += 1;
            }
            let (lo, hi) = (n / points, n.div_ceil(points));
            assert!(sizes.iter().all(|&s| s == lo || s == hi), "{sizes:?}");
            assert_eq!(group_start(points, n, points), n);
        }
    }

    #[test]
    fn bad_codes_are_errors() {
        assert!(state_of(9, 3).is_err());
        assert!(id_of(70_000, 1).is_err());
        assert_eq!(id_of(-1, 1).unwrap(), None);
        for s in [
            IndicatorState::Pending,
            IndicatorState::Correct,
            IndicatorState::NotEvaluable,
            IndicatorState::Warning,
            IndicatorState::Error,
            IndicatorState::Disabled,
        ] {
            assert_eq!(state_of(state_code(s), 0).unwrap(), s);
        }
        let c = Connection::open_in_memory().unwrap();
        crate::schema::create(&c).unwrap();
        c.execute(
            "INSERT INTO tr_states(run, indicator, pid, program, state, checks, mean_bps)
             VALUES (1, '9.9', -1, -1, 1, 0, NULL)",
            [],
        )
        .unwrap();
        assert!(states(&c, 1).is_err());
    }
}
