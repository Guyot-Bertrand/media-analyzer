//! Débits par PID d'une analyse (spec M3 §3.4) : tranches fixes de 100 ms d'arrivée, totaux en
//! paquets, base de temps du multiplex ; statistiques et série du graphe calculées à la requête.
//!
//! Tables (`WITHOUT ROWID`, `run` en tête de clé) :
//! - `br_slices(run, pid, slice, packets)` : paquets d'un PID dans une tranche non vide ; les
//!   lots s'ajoutent (`packets = packets + excluded.packets`), une tranche peut donc arriver en
//!   plusieurs fois ;
//! - `br_slice_pos(run, slice, offset, packet)` : premier paquet de chaque tranche non vide (le
//!   plus petit numéro reçu l'emporte) ; il borne aussi la série (première et dernière tranche) ;
//! - `br_totals(run, pid, packets)` : paquets par PID (avec ou sans arrivée), remplacés par
//!   chaque lot ;
//! - `br_timing(run, first_offset, last_offset, ticks, packet_size)` : base de temps du
//!   multiplex, remplacée par chaque lot.
//!
//! Débit d'un paquet : 188 octets, quel que soit le format du fichier (192, 204, 208) ; le débit
//! du multiplex est ramené à 188 octets par paquet (C27 du pre-flight M3).

use std::collections::VecDeque;

use ma_core::TICKS_PER_SECOND;
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::tr::{group_of, group_start};

/// Largeur d'une tranche de débit : 100 ms d'arrivée, en ticks de 27 MHz.
pub const SLICE_TICKS: i64 = 2_700_000;

/// Points d'une série de débits ([`crate::Store::bitrate_series`]) au plus : une demande au-delà
/// est ramenée à cette valeur. 4 096 couvre un graphe de la largeur d'un écran 4K (3 840 pixels)
/// à un point par pixel ; la mémoire de la requête (un compteur de 8 octets par PID et par
/// point) reste sous 32 Kio par PID, et le nombre de requêtes de position (une par point) est
/// borné.
pub const MAX_SERIES_POINTS: u32 = 4_096;

/// Tranches par seconde.
const SLICES_PER_SECOND: f64 = 10.0;
/// Bits utiles d'un paquet.
const PACKET_BITS: f64 = 188.0 * 8.0;

/// Paquets d'un PID dans une tranche (`slice = arrivée / SLICE_TICKS`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BrSliceRow {
    pub pid: u16,
    pub slice: i64,
    pub packets: u32,
}

/// Premier paquet d'une tranche (clic sur le graphe).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BrSlicePos {
    pub slice: i64,
    pub offset: u64,
    pub packet: u64,
}

/// Base de temps du multiplex : premier et dernier paquet qui ont une arrivée (C6 du pre-flight
/// M3), `ticks = arrivée du dernier − arrivée du premier` (27 MHz).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BrTiming {
    pub first_offset: u64,
    pub last_offset: u64,
    pub ticks: i64,
    /// Taille d'un paquet dans le fichier (188, 192, 204, 208) : l'écart d'offsets est ramené à
    /// 188 octets par paquet (C27).
    pub packet_size: u16,
}

/// Lot de débits d'une analyse.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BrBatch {
    /// S'ajoutent aux tranches.
    pub slices: Vec<BrSliceRow>,
    /// Premier paquet de tranches (le plus petit numéro l'emporte).
    pub positions: Vec<BrSlicePos>,
    /// Paquets par PID, remplacent.
    pub totals: Vec<(u16, u64)>,
    /// Remplace la base de temps.
    pub timing: Option<BrTiming>,
}

impl BrBatch {
    /// Lignes du lot.
    pub(crate) fn rows(&self) -> usize {
        self.slices.len()
            + self.positions.len()
            + self.totals.len()
            + usize::from(self.timing.is_some())
    }
}

/// Débits d'un PID.
#[derive(Debug, Clone, PartialEq)]
pub struct PidRate {
    pub pid: u16,
    pub packets: u64,
    /// Part en paquets (somme des parts = 1).
    pub share: f64,
    /// `share × mux_bps`.
    pub mean_bps: Option<f64>,
    /// Extrêmes sur la fenêtre glissante, tranches vides comptées à 0, entre la première et la
    /// dernière tranche du PID ; `None` sans base de temps ou sans tranche.
    pub min_bps: Option<f64>,
    pub max_bps: Option<f64>,
}

/// Débits d'une analyse.
#[derive(Debug, Clone, PartialEq)]
pub struct BitrateStats {
    pub total_packets: u64,
    /// Débit du multiplex ; `None` sans base de temps.
    pub mux_bps: Option<f64>,
    /// Par PID croissant.
    pub pids: Vec<PidRate>,
}

/// Point de la série du graphe : tranches `[slice_from, slice_to)`.
#[derive(Debug, Clone, PartialEq)]
pub struct SeriesPoint {
    pub slice_from: i64,
    pub slice_to: i64,
    /// Premier paquet du groupe (ou, groupe vide, de la première tranche qui suit).
    pub offset: u64,
    pub packet: u64,
    /// Débit moyen de chaque PID demandé sur le groupe, par PID croissant.
    pub bps: Vec<(u16, f64)>,
    /// Débit du multiplex (tous les PID) sur le groupe.
    pub total_bps: f64,
}

#[allow(clippy::cast_precision_loss)]
fn f(v: u64) -> f64 {
    v as f64
}

/// Écrit un lot (fil écrivain) ; rend le nombre de lignes.
pub(crate) fn insert(tx: &Transaction<'_>, run: u32, b: &BrBatch) -> rusqlite::Result<u64> {
    let mut st = tx.prepare_cached(
        "INSERT INTO br_slices(run, pid, slice, packets) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT DO UPDATE SET packets = packets + excluded.packets",
    )?;
    for r in &b.slices {
        st.execute(params![run, r.pid, r.slice, r.packets])?;
    }
    let mut st = tx.prepare_cached(
        "INSERT INTO br_slice_pos(run, slice, offset, packet) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT DO UPDATE SET offset = excluded.offset, packet = excluded.packet
         WHERE excluded.packet < packet",
    )?;
    for r in &b.positions {
        st.execute(params![run, r.slice, r.offset, r.packet])?;
    }
    let mut st = tx.prepare_cached(
        "INSERT OR REPLACE INTO br_totals(run, pid, packets) VALUES (?1, ?2, ?3)",
    )?;
    for &(pid, packets) in &b.totals {
        st.execute(params![run, pid, packets])?;
    }
    if let Some(t) = b.timing {
        tx.prepare_cached(
            "INSERT OR REPLACE INTO br_timing(run, first_offset, last_offset, ticks, packet_size)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )?
        .execute(params![
            run,
            t.first_offset,
            t.last_offset,
            t.ticks,
            t.packet_size
        ])?;
    }
    Ok(b.rows() as u64)
}

/// Débit du multiplex : `Δoffset × 188 / packet_size × 8 × 27e6 / ticks` ; `None` si la durée
/// ou la taille de paquet est nulle.
fn mux_bps(t: &BrTiming) -> Option<f64> {
    if t.ticks <= 0 || t.packet_size == 0 {
        return None;
    }
    let bytes = f(t.last_offset.saturating_sub(t.first_offset)) * 188.0 / f64::from(t.packet_size);
    #[allow(clippy::cast_precision_loss)]
    let secs = t.ticks as f64 / TICKS_PER_SECOND as f64;
    Some(bytes * 8.0 / secs)
}

fn timing(c: &Connection, run: u32) -> rusqlite::Result<Option<BrTiming>> {
    c.prepare_cached(
        "SELECT first_offset, last_offset, ticks, packet_size FROM br_timing WHERE run = ?1",
    )?
    .query_row([run], |r| {
        Ok(BrTiming {
            first_offset: r.get(0)?,
            last_offset: r.get(1)?,
            ticks: r.get(2)?,
            packet_size: r.get(3)?,
        })
    })
    .optional()
}

/// Fenêtre glissante de `w` tranches sur les tranches d'un PID, lues dans l'ordre ; tranches
/// absentes à 0. Les fenêtres finissent de `première + w − 1` à la dernière tranche ; un PID
/// présent sur moins de `w` tranches a une seule fenêtre, finissant à sa dernière tranche.
struct WindowScan {
    w: i64,
    /// Fin de la prochaine fenêtre à évaluer.
    next_end: i64,
    queue: VecDeque<(i64, u64)>,
    sum: u64,
    /// Paquets extrêmes d'une fenêtre (`None` : aucune évaluée).
    min_max: Option<(u64, u64)>,
}

impl WindowScan {
    fn new(w: u32, first: i64) -> WindowScan {
        let w = i64::from(w.max(1));
        WindowScan {
            w,
            next_end: first.saturating_add(w - 1),
            queue: VecDeque::new(),
            sum: 0,
            min_max: None,
        }
    }

    /// Évalue la fenêtre `(end − w, end]` (toutes ses tranches présentes sont dans la file).
    fn measure(&mut self, end: i64) {
        while let Some(&(s, p)) = self.queue.front() {
            if s > end - self.w {
                break;
            }
            self.sum -= p;
            self.queue.pop_front();
        }
        let (lo, hi) = self.min_max.unwrap_or((self.sum, self.sum));
        self.min_max = Some((lo.min(self.sum), hi.max(self.sum)));
    }

    /// Évalue les fenêtres qui finissent avant `slice`, puis ajoute la tranche.
    fn push(&mut self, slice: i64, packets: u64) {
        while self.next_end < slice {
            self.measure(self.next_end);
            self.next_end += 1;
            if self.queue.is_empty() {
                // Fenêtres suivantes vides jusqu'à `slice` : le minimum (0) est déjà pris.
                self.next_end = self.next_end.max(slice);
            }
        }
        self.queue.push_back((slice, packets));
        self.sum += packets;
    }

    /// Paquets extrêmes d'une fenêtre.
    fn finish(mut self) -> (u64, u64) {
        let last = self.queue.back().map_or(self.next_end, |&(s, _)| s);
        if self.min_max.is_none() && self.next_end > last {
            self.next_end = last;
        }
        while self.next_end <= last {
            self.measure(self.next_end);
            self.next_end += 1;
        }
        self.min_max.unwrap_or((0, 0))
    }
}

/// Débit (bit/s) de `packets` paquets sur `slices` tranches.
fn rate(packets: u64, slices: u64) -> f64 {
    f(packets) * PACKET_BITS * SLICES_PER_SECOND / f(slices.max(1))
}

/// Extrêmes (bit/s) par PID croissant, lecture en flux de `br_slices` par (PID, tranche).
fn window_extremes(c: &Connection, run: u32, w: u32) -> rusqlite::Result<Vec<(u16, f64, f64)>> {
    let mut st = c.prepare_cached(
        "SELECT pid, slice, packets FROM br_slices WHERE run = ?1 ORDER BY pid, slice",
    )?;
    let mut rows = st.query([run])?;
    let mut out = Vec::new();
    let mut cur: Option<(u16, WindowScan)> = None;
    let w64 = u64::from(w.max(1));
    let done = |out: &mut Vec<(u16, f64, f64)>, cur: Option<(u16, WindowScan)>| {
        if let Some((pid, scan)) = cur {
            let (lo, hi) = scan.finish();
            out.push((pid, rate(lo, w64), rate(hi, w64)));
        }
    };
    while let Some(r) = rows.next()? {
        let pid: u16 = r.get(0)?;
        let slice: i64 = r.get(1)?;
        let packets: u64 = r.get(2)?;
        if cur.as_ref().is_none_or(|(p, _)| *p != pid) {
            done(&mut out, cur.take());
            cur = Some((pid, WindowScan::new(w, slice)));
        }
        if let Some((_, scan)) = cur.as_mut() {
            scan.push(slice, packets);
        }
    }
    done(&mut out, cur);
    Ok(out)
}

/// Statistiques de `run` ; fenêtre glissante de `window_slices` tranches (au moins 1).
pub(crate) fn stats(
    c: &Connection,
    run: u32,
    window_slices: u32,
) -> rusqlite::Result<BitrateStats> {
    let totals: Vec<(u16, u64)> = c
        .prepare_cached("SELECT pid, packets FROM br_totals WHERE run = ?1 ORDER BY pid")?
        .query_map([run], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let total_packets = totals
        .iter()
        .map(|&(_, p)| p)
        .fold(0u64, u64::saturating_add);
    let mux = timing(c, run)?.as_ref().and_then(mux_bps);
    let extremes = if mux.is_some() {
        window_extremes(c, run, window_slices)?
    } else {
        Vec::new()
    };
    let pids = totals
        .into_iter()
        .map(|(pid, packets)| {
            let share = if total_packets == 0 {
                0.0
            } else {
                f(packets) / f(total_packets)
            };
            let ext = extremes
                .binary_search_by_key(&pid, |e| e.0)
                .ok()
                .map(|i| extremes[i]);
            PidRate {
                pid,
                packets,
                share,
                // `mux × paquets / total` plutôt que `share × mux` : exact sur un CBR entier.
                mean_bps: mux.map(|m| m * f(packets) / f(total_packets.max(1))),
                min_bps: ext.map(|e| e.1),
                max_bps: ext.map(|e| e.2),
            }
        })
        .collect();
    Ok(BitrateStats {
        total_packets,
        mux_bps: mux,
        pids,
    })
}

/// Série de `run` : tranches de la première à la dernière (bornes de `br_slice_pos`), ramenées à
/// `min(points, tranches)` groupes contigus de tailles `⌊n / points⌋` ou `⌈n / points⌉`
/// (`points` nul ou aucune tranche : vide). `pids` vide : tous les PID qui ont une tranche.
pub(crate) fn series(
    c: &Connection,
    run: u32,
    pids: &[u16],
    points: u32,
) -> rusqlite::Result<Vec<SeriesPoint>> {
    if points == 0 {
        return Ok(Vec::new());
    }
    let range: (Option<i64>, Option<i64>) = c
        .prepare_cached("SELECT min(slice), max(slice) FROM br_slice_pos WHERE run = ?1")?
        .query_row([run], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let (Some(first), Some(last)) = range else {
        return Ok(Vec::new());
    };
    let n = last.abs_diff(first) + 1;
    let points = u64::from(points.min(MAX_SERIES_POINTS)).min(n);
    let groups = usize::try_from(points).unwrap_or(usize::MAX);
    let mut wanted: Vec<u16> = pids.to_vec();
    wanted.sort_unstable();
    wanted.dedup();
    // Colonnes : (PID, paquets par groupe), par PID croissant.
    let mut cols: Vec<(u16, Vec<u64>)> = wanted.iter().map(|&p| (p, vec![0; groups])).collect();
    let mut totals = vec![0u64; groups];
    let mut st = c.prepare_cached(
        "SELECT pid, slice, packets FROM br_slices WHERE run = ?1 ORDER BY pid, slice",
    )?;
    let mut rows = st.query([run])?;
    while let Some(r) = rows.next()? {
        let pid: u16 = r.get(0)?;
        let slice: i64 = r.get(1)?;
        let packets: u64 = r.get(2)?;
        if slice < first || slice > last {
            continue;
        }
        let g = group_of(slice.abs_diff(first), n, points);
        totals[g] += packets;
        let col = if wanted.is_empty() {
            if cols.last().is_none_or(|(p, _)| *p != pid) {
                cols.push((pid, vec![0; groups]));
            }
            cols.last_mut()
        } else {
            wanted
                .binary_search(&pid)
                .ok()
                .and_then(|i| cols.get_mut(i))
        };
        if let Some((_, v)) = col {
            v[g] += packets;
        }
    }
    let mut pos = c.prepare_cached(
        "SELECT offset, packet FROM br_slice_pos WHERE run = ?1 AND slice >= ?2
         ORDER BY slice LIMIT 1",
    )?;
    let mut out = Vec::with_capacity(groups);
    let mut prev = (0u64, 0u64);
    for g in 0..groups {
        let gi = g as u64;
        let from = group_start(gi, n, points);
        let to = group_start(gi + 1, n, points);
        let len = to - from;
        let slice_from = first.saturating_add_unsigned(from);
        let slice_to = first.saturating_add_unsigned(to);
        let (offset, packet) = pos
            .query_row(params![run, slice_from], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?
            .unwrap_or(prev);
        prev = (offset, packet);
        out.push(SeriesPoint {
            slice_from,
            slice_to,
            offset,
            packet,
            bps: cols.iter().map(|(p, v)| (*p, rate(v[g], len))).collect(),
            total_bps: rate(totals[g], len),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extremes(w: u32, slices: &[(i64, u64)]) -> (u64, u64) {
        let mut s = WindowScan::new(w, slices[0].0);
        for &(k, p) in slices {
            s.push(k, p);
        }
        s.finish()
    }

    #[test]
    fn window_scan_counts_gaps_as_zero() {
        assert_eq!(extremes(1, &[(0, 5), (1, 7)]), (5, 7));
        assert_eq!(extremes(2, &[(0, 5), (1, 7), (2, 1)]), (8, 12));
        assert_eq!(extremes(2, &[(0, 5), (5, 7)]), (0, 7));
        // Moins de tranches que la fenêtre : une seule fenêtre.
        assert_eq!(extremes(10, &[(3, 5), (4, 7)]), (12, 12));
        assert_eq!(extremes(3, &[(-4, 1), (-3, 1), (-2, 1)]), (3, 3));
    }

    #[test]
    fn mux_needs_duration_and_packet_size() {
        let t = BrTiming {
            first_offset: 0,
            last_offset: 192 * 10,
            ticks: TICKS_PER_SECOND,
            packet_size: 192,
        };
        assert_eq!(mux_bps(&t), Some(188.0 * 8.0 * 10.0));
        assert_eq!(
            mux_bps(&BrTiming {
                packet_size: 0,
                ..t
            }),
            None
        );
        assert_eq!(mux_bps(&BrTiming { ticks: -1, ..t }), None);
    }
}
