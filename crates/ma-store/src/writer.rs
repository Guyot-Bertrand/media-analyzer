//! Fil écrivain `ma-store` : la seule connexion d'écriture, alimentée par une file bornée.
//!
//! Chaque tour : attendre un lot, prendre ceux qui attendent déjà (au plus
//! [`MAX_BATCHES_PER_COMMIT`]), les écrire dans une transaction, valider, appliquer
//! `commit_delay` (tests ; attente interrompue par `discard`), puis publier ce qui est validé
//! (`committed_frames`, `unit_horizon`) et répondre aux `flush`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use ma_core::Unit;
use rusqlite::{Connection, Transaction, params};

use crate::units::{PcrRow, TrackRow, insert_pcrs, insert_tracks, insert_units};

/// Lots au plus dans la file d'écriture ; au-delà, l'envoi bloque.
pub const WRITE_QUEUE: usize = 16;
/// Lignes au plus par lot (les envois plus grands sont découpés).
pub const MAX_BATCH_ROWS: usize = 8_192;
/// Lots au plus écrits dans une même transaction.
pub const MAX_BATCHES_PER_COMMIT: usize = WRITE_QUEUE;
/// Lots acceptés et non encore validés, au plus : la file plus la transaction en cours (C7).
pub const MAX_UNCOMMITTED_BATCHES: usize = WRITE_QUEUE + MAX_BATCHES_PER_COMMIT;

/// Statistiques de l'écrivain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WriterStats {
    /// Lignes écrites (images, PCR, pistes, unités).
    pub rows: u64,
    /// Transactions validées.
    pub commits: u64,
    /// Plus grand nombre de lots trouvés en attente au début d'une transaction.
    pub max_queue: usize,
    /// Temps passé à écrire et valider (hors `commit_delay`).
    pub busy: Duration,
}

/// Lot envoyé à l'écrivain.
pub(crate) enum Cmd {
    Frames {
        track: u16,
        first: u32,
        row_len: usize,
        rows: Vec<u8>,
    },
    Pcrs(Vec<PcrRow>),
    Tracks(Vec<TrackRow>),
    Units {
        rows: Vec<Unit>,
        horizon: Option<(u16, i64)>,
    },
    /// Répondre quand tout ce qui précède est validé.
    Flush(Sender<()>),
    #[cfg(test)]
    Inspect(Box<dyn FnOnce(&Connection) + Send>),
}

/// Ce que l'écrivain a validé, lu sans attendre une transaction.
#[derive(Debug, Default)]
struct Committed {
    /// Lignes validées `[0, n)` par piste.
    frames: HashMap<u16, u32>,
    /// Horizon validé des unités par programme (ne recule jamais).
    horizons: HashMap<u16, i64>,
}

/// État partagé entre le [`crate::Store`] et son fil écrivain.
#[derive(Debug, Default)]
pub(crate) struct Shared {
    stop: Mutex<bool>,
    wake: Condvar,
    committed: Mutex<Committed>,
    rows: AtomicU64,
    commits: AtomicU64,
    max_queue: AtomicUsize,
    busy_ns: AtomicU64,
    /// Erreur qui a arrêté l'écrivain (rendue une fois par `flush`).
    failure: Mutex<Option<rusqlite::Error>>,
}

impl Shared {
    /// Demande l'arrêt et réveille l'écrivain s'il attend `commit_delay`.
    pub(crate) fn stop(&self) {
        *self.stop.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.wake.notify_all();
    }

    fn stopped(&self) -> bool {
        *self.stop.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Attend `d` ou l'arrêt ; vrai si l'arrêt est demandé.
    fn wait_stop(&self, d: Duration) -> bool {
        let g = self.stop.lock().unwrap_or_else(PoisonError::into_inner);
        let (g, _) = self
            .wake
            .wait_timeout_while(g, d, |stopped| !*stopped)
            .unwrap_or_else(PoisonError::into_inner);
        *g
    }

    pub(crate) fn committed_frames(&self, track: u16) -> u32 {
        let c = self
            .committed
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        c.frames.get(&track).copied().unwrap_or(0)
    }

    pub(crate) fn unit_horizon(&self, program: u16) -> Option<i64> {
        let c = self
            .committed
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        c.horizons.get(&program).copied()
    }

    pub(crate) fn stats(&self) -> WriterStats {
        WriterStats {
            rows: self.rows.load(Ordering::Relaxed),
            commits: self.commits.load(Ordering::Relaxed),
            max_queue: self.max_queue.load(Ordering::Relaxed),
            busy: Duration::from_nanos(self.busy_ns.load(Ordering::Relaxed)),
        }
    }

    pub(crate) fn take_failure(&self) -> Option<rusqlite::Error> {
        self.failure
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }
}

/// Effets d'une transaction, publiés après sa validation.
#[derive(Default)]
struct Pending {
    /// `(piste, premier, nombre)` dans l'ordre d'envoi.
    frames: Vec<(u16, u32, u32)>,
    horizons: Vec<(u16, i64)>,
    flushes: Vec<Sender<()>>,
    rows: u64,
}

/// Corps du fil écrivain ; rend la main à l'arrêt, à la fermeture de la file ou sur erreur.
pub(crate) fn run(mut conn: Connection, rx: &Receiver<Cmd>, shared: &Shared, delay: Duration) {
    while let Ok(first) = rx.recv() {
        let mut cmds = vec![first];
        while cmds.len() < MAX_BATCHES_PER_COMMIT {
            match rx.try_recv() {
                Ok(c) => cmds.push(c),
                Err(_) => break,
            }
        }
        shared.max_queue.fetch_max(cmds.len(), Ordering::Relaxed);
        let start = Instant::now();
        let mut cmds = cmds.into_iter();
        let mut pending = Pending::default();
        match write(&mut conn, &mut cmds, &mut pending, shared) {
            Ok(true) => {}
            Ok(false) => return,
            Err(e) => {
                // Consignée avant de lâcher les lots restants (dont les réponses des `flush`).
                *shared
                    .failure
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = Some(e);
                return;
            }
        }
        let busy = u64::try_from(start.elapsed().as_nanos()).unwrap_or(u64::MAX);
        shared.busy_ns.fetch_add(busy, Ordering::Relaxed);
        shared.commits.fetch_add(1, Ordering::Relaxed);
        shared.rows.fetch_add(pending.rows, Ordering::Relaxed);
        if !delay.is_zero() && shared.wait_stop(delay) {
            return;
        }
        publish(shared, &pending);
        for f in pending.flushes {
            let _ = f.send(());
        }
    }
}

/// Écrit `cmds` dans une transaction validée, effets dans `p` ; faux si l'arrêt est demandé
/// entre deux lots (la transaction est alors abandonnée). Sur erreur, l'appelant consigne
/// l'erreur avant de lâcher `cmds` et `p` (réponses des `flush` en attente).
fn write(
    conn: &mut Connection,
    cmds: &mut std::vec::IntoIter<Cmd>,
    p: &mut Pending,
    shared: &Shared,
) -> rusqlite::Result<bool> {
    let tx = conn.transaction()?;
    for cmd in cmds.by_ref() {
        if shared.stopped() {
            return Ok(false);
        }
        apply(&tx, cmd, p)?;
    }
    tx.commit()?;
    Ok(true)
}

fn apply(tx: &Transaction<'_>, cmd: Cmd, p: &mut Pending) -> rusqlite::Result<()> {
    match cmd {
        Cmd::Frames {
            track,
            first,
            row_len,
            rows,
        } => {
            let mut st =
                tx.prepare_cached("INSERT INTO frames(track, idx, data) VALUES (?1, ?2, ?3)")?;
            let mut n = 0u32;
            for (idx, row) in (first..).zip(rows.chunks_exact(row_len)) {
                st.execute(params![track, idx, row])?;
                n += 1;
            }
            p.frames.push((track, first, n));
            p.rows += u64::from(n);
        }
        Cmd::Pcrs(rows) => {
            insert_pcrs(tx, &rows)?;
            p.rows += rows.len() as u64;
        }
        Cmd::Tracks(rows) => {
            insert_tracks(tx, &rows)?;
            p.rows += rows.len() as u64;
        }
        Cmd::Units { rows, horizon } => {
            insert_units(tx, &rows)?;
            p.rows += rows.len() as u64;
            p.horizons.extend(horizon);
        }
        Cmd::Flush(reply) => p.flushes.push(reply),
        #[cfg(test)]
        Cmd::Inspect(f) => f(tx),
    }
    Ok(())
}

/// Publie les effets validés : le préfixe contigu `[0, n)` de chaque piste avance, l'horizon de
/// chaque programme ne recule jamais.
fn publish(shared: &Shared, p: &Pending) {
    let mut c = shared
        .committed
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    for &(track, first, n) in &p.frames {
        let end = c.frames.entry(track).or_insert(0);
        if first <= *end {
            *end = (*end).max(first.saturating_add(n));
        }
    }
    for &(program, h) in &p.horizons {
        let cur = c.horizons.entry(program).or_insert(h);
        *cur = (*cur).max(h);
    }
}
