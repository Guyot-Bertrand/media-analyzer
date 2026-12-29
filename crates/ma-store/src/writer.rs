//! Fil écrivain `ma-store` : la seule connexion d'écriture, alimentée par une file bornée.
//!
//! Chaque tour : attendre un lot, prendre ceux qui attendent déjà (au plus
//! [`MAX_BATCHES_PER_COMMIT`]), les écrire dans une transaction, valider, appliquer
//! `commit_delay` (tests ; attente interrompue par `discard`), puis publier ce qui est validé
//! (`committed_frames`, `unit_horizon`) et répondre aux `flush`. Les messages passent par
//! [`ReportWriter`] (sourdine, `seq`, compteurs, texte de la recherche). Les analyses courantes
//! sont tenues ici ([`LiveRuns`]) : `BeginRun` remplace l'analyse précédente du genre, et tout lot
//! d'une analyse qui n'est plus courante est jeté.
//!
//! La file compte des lots, pas des lignes : la borne mémoire au pire reste
//! [`WRITE_QUEUE`] × [`MAX_BATCH_ROWS`] (plus la transaction en cours,
//! [`MAX_UNCOMMITTED_BATCHES`]), et la file n'est pas approfondie. C'est aux producteurs
//! d'envoyer des lots pleins : l'indexeur réunit les unités de tous les programmes dans un même
//! envoi à chaque publication (lots de `MAX_BATCH_ROWS`, segments et horizons sur le dernier),
//! au lieu d'un reste par programme qui faisait déborder la file à chaque publication et
//! bloquait l'indexeur pendant que l'écrivain, ensuite, attendait.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use ma_core::{Message, TrackHorizon, TrackSegment, Unit};
use rusqlite::{Connection, Transaction, params};

use crate::bitrate::{self, BrBatch};
use crate::curves::{self, CurveBatch};
use crate::events::{self, EventRow};
use crate::params::{self, ParamSetRow};
use crate::report::ReportWriter;
use crate::runs::{self, LiveRuns, RunId, RunKey, RunKind, RunStatus};
use crate::store::TextRenderer;
use crate::tr::{self, TrBatch};
use crate::units::{
    PcrRow, TrackRow, insert_pcrs, insert_track_segments, insert_tracks, insert_units,
};
use crate::verdicts::{self, VerdictBatch};

/// Retenue de test (`Cmd::Hold`) : relâchement, point de synchronisation (prise de la
/// retenue), compte des lots joints à sa transaction pendant la retenue.
#[cfg(feature = "test-hooks")]
#[derive(Debug)]
pub(crate) struct HoldCmd {
    pub(crate) release: Receiver<()>,
    pub(crate) taken: std::sync::mpsc::Sender<()>,
    pub(crate) joined: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

/// Intervalle de consultation de l'arrêt pendant une retenue de test (`Cmd::Hold`).
#[cfg(feature = "test-hooks")]
const HOLD_CHECK: Duration = Duration::from_millis(10);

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
    /// Lignes écrites (images, PCR, pistes, unités, événements, messages, résultats TR et
    /// débits).
    pub rows: u64,
    /// Transactions validées.
    pub commits: u64,
    /// Plus grand nombre de lots trouvés en attente au début d'une transaction.
    pub max_queue: usize,
    /// Temps passé à écrire et valider (hors `commit_delay`).
    pub busy: Duration,
    /// Troncatures du journal `-wal` réussies (fin d'indexation, [`crate::Store::index_done`]).
    pub wal_truncations: u64,
    /// Troncatures du journal remises à plus tard : un lecteur tenait un instantané (ou le point
    /// de contrôle a échoué), l'écrivain n'a pas attendu.
    pub wal_truncations_deferred: u64,
}

/// Attente au plus d'un lecteur par le point de contrôle qui tronque le journal : l'écrivain
/// n'attend pas (un lecteur qui tient un instantané reporte la troncature).
const TRUNCATE_BUSY_TIMEOUT: Duration = Duration::ZERO;
/// Délai d'attente de l'écrivain de SQLite rétabli après le point de contrôle (celui que
/// `rusqlite` pose à l'ouverture).
const WRITER_BUSY_TIMEOUT: Duration = Duration::from_secs(5);
/// Intervalle entre deux essais d'une troncature remise à plus tard (écrivain inoccupé).
const TRUNCATE_RETRY: Duration = Duration::from_millis(500);
/// Essais rapprochés d'une troncature remise à plus tard, après le premier (après chaque
/// transaction, ou toutes les [`TRUNCATE_RETRY`] écrivain inoccupé).
const TRUNCATE_RETRIES: u32 = 10;
/// Ensuite, intervalle des essais espacés, écrivain inoccupé seulement, jusqu'à la réussite (la
/// fermeture de la base supprime ses fichiers : rien à tronquer après).
const TRUNCATE_SLOW_RETRY: Duration = Duration::from_secs(10);

/// Troncature du journal remise à plus tard (un lecteur tenait un instantané).
#[derive(Debug, Default)]
struct Deferred {
    /// Une troncature attend.
    pending: bool,
    /// Essais rapprochés restants (0 : essais espacés).
    fast: u32,
}

impl Deferred {
    /// Attente de la file : bloquante sans troncature en attente, sinon jusqu'au prochain essai.
    fn wait(&self) -> Option<Duration> {
        match (self.pending, self.fast) {
            (false, _) => None,
            (true, 0) => Some(TRUNCATE_SLOW_RETRY),
            (true, _) => Some(TRUNCATE_RETRY),
        }
    }

    /// Fin de l'indexation reçue : premier essai.
    fn start(&mut self, conn: &Connection, shared: &Shared) {
        if truncate_wal(conn, shared) {
            *self = Deferred::default();
        } else {
            if !self.pending {
                eprintln!(
                    "ma-store : troncature du journal -wal remise à plus tard (un lecteur tient un instantané)"
                );
            }
            self.pending = true;
            self.fast = TRUNCATE_RETRIES;
        }
    }

    /// Nouvel essai ; `idle` : écrivain inoccupé (les essais espacés ne se font qu'alors).
    fn retry(&mut self, conn: &Connection, shared: &Shared, idle: bool) {
        if !self.pending || (self.fast == 0 && !idle) {
            return;
        }
        if truncate_wal(conn, shared) {
            *self = Deferred::default();
            return;
        }
        if self.fast > 0 {
            self.fast -= 1;
            if self.fast == 0 {
                eprintln!(
                    "ma-store : troncature du journal -wal toujours remise, essais espacés de {} s",
                    TRUNCATE_SLOW_RETRY.as_secs()
                );
            }
        }
    }
}

/// Lot envoyé à l'écrivain.
pub(crate) enum Cmd {
    Frames {
        track: u32,
        first: u32,
        row_len: usize,
        rows: Vec<u8>,
    },
    Pcrs(Vec<PcrRow>),
    /// Jeux de paramètres vidéo, écrits dans le lot qui précède ou accompagne les images qui en
    /// dépendent.
    ParamSets(Vec<ParamSetRow>),
    Tracks(Vec<TrackRow>),
    /// Unités, segments de leurs pistes (remplacés), horizons de pistes, et événements relevés
    /// sur ces unités (joints à l'envoi de la publication, jamais un petit lot de plus).
    Units {
        rows: Vec<Unit>,
        segments: Vec<TrackSegment>,
        horizons: Vec<(u32, TrackHorizon)>,
        events: Vec<EventRow>,
    },
    /// Événements seuls (lot de `MAX_BATCH_ROWS` lignes et `EVENT_BATCH_BYTES` octets au plus).
    Events(Vec<EventRow>),
    /// Messages du rapport de l'analyse `run`, avec leurs verdicts (lots de `MESSAGE_BATCH` au
    /// plus).
    Messages {
        run: RunId,
        msgs: Vec<Message>,
        /// Verdicts des messages du lot, et règles non jugées.
        verdicts: VerdictBatch,
    },
    /// Résultats TR 101 290 de l'analyse `run` ([`crate::TrBatch`], `MAX_BATCH_ROWS` lignes au plus).
    Tr {
        run: RunId,
        batch: TrBatch,
    },
    /// Débits de l'analyse `run` ([`crate::BrBatch`], `MAX_BATCH_ROWS` lignes au plus).
    Bitrate {
        run: RunId,
        batch: BrBatch,
    },
    /// Résultats d'une piste de l'analyse `run` ([`crate::CurveBatch`], `CURVE_BATCH_ROWS` blocs au
    /// plus).
    Curves {
        run: RunId,
        batch: CurveBatch,
    },
    /// Messages d'indexation que l'analyse `run` remplace ([`crate::Store::mask_messages`]).
    Mask {
        run: RunId,
        id: &'static str,
        pid: u16,
        ranges: Vec<(u32, u32)>,
    },
    /// Commencer l'analyse `run` et supprimer l'analyse remplacée du même genre.
    BeginRun {
        run: RunId,
        key: RunKey,
        config: String,
        bytes_total: u64,
    },
    RunProgress {
        run: RunId,
        bytes_done: u64,
    },
    /// Résultats caducs ([`crate::Store::void_run`]).
    VoidRun(RunId),
    EndRun {
        run: RunId,
        status: RunStatus,
    },
    /// Changer de rendu et reconstruire l'index de la recherche ; répondre une fois validé.
    RebuildSearch(Arc<dyn TextRenderer>, Sender<()>),
    /// Répondre quand tout ce qui précède est validé.
    Flush(Sender<()>),
    /// Fin de l'indexation : une fois validé ce qui précède, tronquer le journal `-wal`
    /// (`wal_checkpoint(TRUNCATE)`), sans attendre un lecteur.
    IndexDone,
    /// Crochet de test (`Store::hold_writer`, feature `test-hooks`) : l'écrivain attend ici
    /// que l'expéditeur soit lâché (ou l'arrêt), dans la transaction en cours.
    #[cfg(feature = "test-hooks")]
    Hold(HoldCmd),
    #[cfg(test)]
    Inspect(Box<dyn FnOnce(&Connection) + Send>),
}

/// Lignes validées d'une piste : préfixe contigu `[0, prefix)` et plages validées au-delà d'un
/// trou (`début → fin`, disjointes et non adjacentes), fusionnées au préfixe quand le trou se comble.
#[derive(Debug, Default)]
struct TrackCommit {
    prefix: u32,
    ahead: BTreeMap<u32, u32>,
}

impl TrackCommit {
    /// Ajoute la plage validée `[first, end)`.
    fn add(&mut self, first: u32, end: u32) {
        if end <= first || end <= self.prefix {
            return;
        }
        let (mut a, mut b) = (first.max(self.prefix), end);
        // Fusion avec les plages qui chevauchent ou touchent `[a, b)`.
        let touching: Vec<u32> = self
            .ahead
            .range(..=b)
            .filter(|&(_, &e)| e >= a)
            .map(|(&s, _)| s)
            .collect();
        for k in touching {
            if let Some(e) = self.ahead.remove(&k) {
                a = a.min(k);
                b = b.max(e);
            }
        }
        if a <= self.prefix {
            self.prefix = b;
        } else {
            self.ahead.insert(a, b);
        }
    }
}

/// Ce que l'écrivain a validé, lu sans attendre une transaction.
#[derive(Debug, Default)]
struct Committed {
    /// Lignes validées par piste.
    frames: HashMap<u32, TrackCommit>,
    /// Horizon validé des unités par piste (ne recule jamais).
    horizons: HashMap<u32, TrackHorizon>,
    /// Transactions validées qui ont écrit des unités ou des segments de piste
    /// ([`crate::Store::track_units_generation`]).
    units_gen: u64,
}

/// État partagé entre le [`crate::Store`] et son fil écrivain.
#[derive(Debug, Default)]
pub(crate) struct Shared {
    stop: Mutex<bool>,
    wake: Condvar,
    /// Transactions validées (statistiques, [`Shared::commit_seq`]) ; chaque validation
    /// réveille [`Shared::wait_commit`] par `commit_cv`.
    commits: Mutex<u64>,
    commit_cv: Condvar,
    committed: Mutex<Committed>,
    rows: AtomicU64,
    max_queue: AtomicUsize,
    busy_ns: AtomicU64,
    wal_truncations: AtomicU64,
    wal_deferred: AtomicU64,
    /// Erreur qui a arrêté l'écrivain (rendue par toute opération suivante).
    failure: Mutex<Option<Arc<rusqlite::Error>>>,
}

impl Shared {
    /// Demande l'arrêt et réveille l'écrivain s'il attend `commit_delay`.
    pub(crate) fn stop(&self) {
        *self.stop.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.wake.notify_all();
        // Sous le verrou du compteur : un `wait_commit` entre son constat et son attente ne
        // manque pas le réveil.
        let _g = self.commits.lock().unwrap_or_else(PoisonError::into_inner);
        self.commit_cv.notify_all();
    }

    /// L'écrivain s'est arrêté sur erreur (`failure` posée) : réveille les attentes de
    /// [`Shared::wait_commit`], sous le verrou du compteur comme [`Shared::stop`].
    fn failed(&self) {
        let _g = self.commits.lock().unwrap_or_else(PoisonError::into_inner);
        self.commit_cv.notify_all();
    }

    /// Une transaction de plus est validée : compte, et réveille les attentes.
    fn validated(&self) {
        *self.commits.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        self.commit_cv.notify_all();
    }

    /// Transactions validées depuis la création.
    pub(crate) fn commit_seq(&self) -> u64 {
        *self.commits.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Attend au plus `timeout` qu'une transaction soit validée après les `seen` premières,
    /// l'arrêt, ou l'arrêt de l'écrivain sur erreur ; rend le nombre de transactions validées.
    pub(crate) fn wait_commit(&self, seen: u64, timeout: Duration) -> u64 {
        let g = self.commits.lock().unwrap_or_else(PoisonError::into_inner);
        let (g, _) = self
            .commit_cv
            .wait_timeout_while(g, timeout, |n| {
                *n == seen && !self.stopped() && self.failure().is_none()
            })
            .unwrap_or_else(PoisonError::into_inner);
        *g
    }

    /// Retenue de `Cmd::Hold` : jusqu'au relâchement (expéditeur lâché) ou à l'arrêt.
    #[cfg(feature = "test-hooks")]
    fn hold(&self, release: &Receiver<()>) {
        loop {
            match release.recv_timeout(HOLD_CHECK) {
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) if !self.stopped() => {}
                _ => return,
            }
        }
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

    pub(crate) fn committed_frames(&self, track: u32) -> u32 {
        let c = self
            .committed
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        c.frames.get(&track).map_or(0, |t| t.prefix)
    }

    pub(crate) fn frame_gaps(&self, track: u32) -> usize {
        let c = self
            .committed
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        c.frames.get(&track).map_or(0, |t| t.ahead.len())
    }

    pub(crate) fn unit_horizon(&self, pid: u32) -> Option<TrackHorizon> {
        let c = self
            .committed
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        c.horizons.get(&pid).copied()
    }

    pub(crate) fn units_generation(&self) -> u64 {
        self.committed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .units_gen
    }

    pub(crate) fn stats(&self) -> WriterStats {
        WriterStats {
            rows: self.rows.load(Ordering::Relaxed),
            commits: self.commit_seq(),
            max_queue: self.max_queue.load(Ordering::Relaxed),
            busy: Duration::from_nanos(self.busy_ns.load(Ordering::Relaxed)),
            wal_truncations: self.wal_truncations.load(Ordering::Relaxed),
            wal_truncations_deferred: self.wal_deferred.load(Ordering::Relaxed),
        }
    }

    pub(crate) fn failure(&self) -> Option<Arc<rusqlite::Error>> {
        self.failure
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// Effets d'une transaction, publiés après sa validation.
#[derive(Default)]
struct Pending {
    /// `(piste, premier, nombre)` dans l'ordre d'envoi.
    frames: Vec<(u32, u32, u32)>,
    horizons: Vec<(u32, TrackHorizon)>,
    /// La transaction écrit des unités ou des segments de piste.
    units: bool,
    /// Fin de l'indexation reçue : tronquer le journal après la validation.
    truncate_wal: bool,
    flushes: Vec<Sender<()>>,
    rows: u64,
}

/// Corps du fil écrivain ; rend la main à l'arrêt, à la fermeture de la file ou sur erreur.
pub(crate) fn run(
    mut conn: Connection,
    rx: &Receiver<Cmd>,
    shared: &Shared,
    delay: Duration,
    mut report: ReportWriter,
) {
    let mut live = LiveRuns::default();
    // Essais restants d'une troncature du journal remise à plus tard.
    let mut deferred = Deferred::default();
    loop {
        let first = match deferred.wait() {
            None => match rx.recv() {
                Ok(c) => c,
                Err(_) => return,
            },
            Some(d) => match rx.recv_timeout(d) {
                Ok(c) => c,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    // Inoccupé : nouvel essai.
                    deferred.retry(&conn, shared, true);
                    continue;
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
            },
        };
        let mut cmds = vec![first];
        while cmds.len() < MAX_BATCHES_PER_COMMIT {
            match rx.try_recv() {
                Ok(c) => cmds.push(c),
                Err(_) => break,
            }
        }
        shared.max_queue.fetch_max(cmds.len(), Ordering::Relaxed);
        let start = Instant::now();
        let mut cmds = std::collections::VecDeque::from(cmds);
        let mut pending = Pending::default();
        match write(
            &mut conn,
            rx,
            &mut cmds,
            &mut pending,
            shared,
            &mut report,
            &mut live,
        ) {
            Ok(true) => {}
            Ok(false) => return,
            Err(e) => {
                // Consignée avant de lâcher les lots restants (dont les réponses des `flush`).
                *shared
                    .failure
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(e));
                shared.failed();
                return;
            }
        }
        let busy = u64::try_from(start.elapsed().as_nanos()).unwrap_or(u64::MAX);
        shared.busy_ns.fetch_add(busy, Ordering::Relaxed);
        shared.rows.fetch_add(pending.rows, Ordering::Relaxed);
        shared.validated();
        if !delay.is_zero() && shared.wait_stop(delay) {
            return;
        }
        publish(shared, &pending);
        // Avant les réponses des `flush` : un `flush` après `index_done` voit la troncature faite.
        if pending.truncate_wal {
            deferred.start(&conn, shared);
        } else {
            deferred.retry(&conn, shared, false);
        }
        for f in pending.flushes {
            let _ = f.send(());
        }
    }
}

/// Écrit `cmds` dans une transaction validée, effets dans `p` ; faux si l'arrêt est demandé
/// entre deux lots (la transaction est alors abandonnée). Sur erreur, l'appelant consigne
/// l'erreur avant de lâcher `cmds` et `p` (réponses des `flush` en attente).
///
/// Après une retenue (`Cmd::Hold`, tests), les lots arrivés pendant la retenue rejoignent la
/// même transaction (dans la limite de [`MAX_BATCHES_PER_COMMIT`] lots par transaction) : la
/// validation qui suit le relâchement porte tout ce qui a été envoyé avant lui.
fn write(
    conn: &mut Connection,
    #[cfg_attr(not(feature = "test-hooks"), allow(unused_variables))] rx: &Receiver<Cmd>,
    cmds: &mut std::collections::VecDeque<Cmd>,
    p: &mut Pending,
    shared: &Shared,
    report: &mut ReportWriter,
    live: &mut LiveRuns,
) -> rusqlite::Result<bool> {
    let tx = conn.transaction()?;
    #[cfg(feature = "test-hooks")]
    let mut taken = cmds.len();
    while let Some(cmd) = cmds.pop_front() {
        if shared.stopped() {
            return Ok(false);
        }
        #[cfg(feature = "test-hooks")]
        if let Cmd::Hold(h) = cmd {
            // Point de synchronisation : le test sait que l'écrivain attend, seul.
            let _ = h.taken.send(());
            shared.hold(&h.release);
            while taken < MAX_BATCHES_PER_COMMIT {
                match rx.try_recv() {
                    Ok(c) => {
                        cmds.push_back(c);
                        taken += 1;
                        h.joined.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    }
                    Err(_) => break,
                }
            }
            continue;
        }
        apply(&tx, cmd, p, report, live)?;
    }
    report.finish(&tx)?;
    tx.commit()?;
    Ok(true)
}

/// Écrit des lignes d'image de la piste `track` à partir du rang `first` ; rend leur nombre.
fn insert_frames<'a>(
    tx: &Transaction<'_>,
    track: u32,
    first: u32,
    rows: impl Iterator<Item = &'a [u8]>,
) -> rusqlite::Result<u32> {
    let mut st = tx.prepare_cached("INSERT INTO frames(track, idx, data) VALUES (?1, ?2, ?3)")?;
    // `first + n ≤ u32::MAX` est vérifié à l'envoi ; aucune addition ne déborde ici.
    let mut n = 0u32;
    for row in rows {
        let Some(idx) = first.checked_add(n) else {
            break;
        };
        st.execute(params![track, idx, row])?;
        n += 1;
    }
    Ok(n)
}

/// Jetés si `run` n'est pas l'analyse courante de leur piste.
fn insert_curves(
    tx: &Transaction<'_>,
    live: &LiveRuns,
    run: RunId,
    batch: &CurveBatch,
) -> rusqlite::Result<u64> {
    let of_track = |k: RunKey| k.1 == Some(batch.track);
    if live.key(run).is_some_and(of_track) {
        curves::insert(tx, run, batch)
    } else {
        Ok(0)
    }
}

fn insert_messages(
    tx: &Transaction<'_>,
    report: &mut ReportWriter,
    run: RunId,
    msgs: &[Message],
    verdicts: &VerdictBatch,
) -> rusqlite::Result<u64> {
    let (mut rows, seqs) = report.insert(tx, run, msgs)?;
    if !verdicts.is_empty() {
        rows += verdicts::insert(tx, run, verdicts, &seqs)?;
    }
    Ok(rows)
}

#[allow(clippy::too_many_lines, reason = "un bras par commande de l'écrivain")]
fn apply(
    tx: &Transaction<'_>,
    cmd: Cmd,
    p: &mut Pending,
    report: &mut ReportWriter,
    live: &mut LiveRuns,
) -> rusqlite::Result<()> {
    match cmd {
        Cmd::Frames {
            track,
            first,
            row_len,
            rows,
        } => {
            let n = insert_frames(tx, track, first, rows.chunks_exact(row_len))?;
            p.frames.push((track, first, n));
            p.rows += u64::from(n);
        }
        Cmd::Pcrs(rows) => {
            insert_pcrs(tx, &rows)?;
            p.rows += rows.len() as u64;
        }
        Cmd::ParamSets(rows) => {
            params::insert(tx, &rows)?;
            p.rows += rows.len() as u64;
        }
        Cmd::Tracks(rows) => {
            insert_tracks(tx, &rows)?;
            p.rows += rows.len() as u64;
        }
        Cmd::Units {
            mut rows,
            segments,
            horizons,
            events,
        } => {
            events::insert(tx, &events)?;
            p.rows += events.len() as u64;
            // Par (PID, rang) : chaque piste remplit ses pages d'affilée (unités de plusieurs
            // pistes entrelacées dans l'ordre du fichier : pages moins pleines, base plus grosse).
            rows.sort_unstable_by_key(|u| (u.pid, u.seq));
            insert_units(tx, &rows)?;
            insert_track_segments(tx, &segments)?;
            p.units |= !rows.is_empty() || !segments.is_empty();
            p.rows += (rows.len() + segments.len()) as u64;
            p.horizons.extend(horizons);
        }
        Cmd::Events(rows) => {
            events::insert(tx, &rows)?;
            p.rows += rows.len() as u64;
        }
        Cmd::Messages {
            run,
            msgs,
            verdicts,
        } => {
            // Lot d'une analyse remplacée (ou jamais commencée) : jeté.
            if live.is_live(run) {
                p.rows += insert_messages(tx, report, run, &msgs, &verdicts)?;
            }
        }
        // Lots TR et débits d'une analyse remplacée, jamais commencée, de l'indexation (0) ou
        // de l'autre genre : jetés.
        Cmd::Tr { run, batch } => {
            if live.is_live_as(run, RunKind::Tr) {
                p.rows += tr::insert(tx, run, &batch)?;
            }
        }
        Cmd::Bitrate { run, batch } => {
            if live.is_live_as(run, RunKind::Bitrate) {
                p.rows += bitrate::insert(tx, run, &batch)?;
            }
        }
        Cmd::Curves { run, batch } => p.rows += insert_curves(tx, live, run, &batch)?,
        Cmd::Mask {
            run,
            id,
            pid,
            ranges,
        } => {
            if run != 0 && live.is_live(run) {
                report.mask(tx, run, id, pid, &ranges)?;
            }
        }
        Cmd::BeginRun {
            run,
            key,
            config,
            bytes_total,
        } => {
            // `None` : un commencement plus récent du même genre est déjà passé.
            if let Some(prev) = live.begin(key, run) {
                report.unmask(tx, prev)?;
                runs::begin(tx, key, run, prev, &config, bytes_total)?;
                report.forget_run(prev);
            }
        }
        Cmd::RunProgress { run, bytes_done } => {
            if live.is_live(run) {
                runs::set_progress(tx, run, bytes_done)?;
            }
        }
        Cmd::VoidRun(run) => {
            if live.is_live(run) && run != 0 {
                report.unmask(tx, run)?;
                runs::clear(tx, run)?;
                report.forget_run(run);
            }
        }
        Cmd::EndRun { run, status } => {
            if live.is_live(run) {
                runs::end(tx, run, status)?;
            }
        }
        Cmd::RebuildSearch(renderer, reply) => {
            report.rebuild_search(tx, renderer)?;
            p.flushes.push(reply);
        }
        Cmd::Flush(reply) => p.flushes.push(reply),
        Cmd::IndexDone => p.truncate_wal = true,
        // Retenue : faite par `write`, dans la transaction en cours.
        #[cfg(feature = "test-hooks")]
        Cmd::Hold(_) => {}
        #[cfg(test)]
        Cmd::Inspect(f) => f(tx),
    }
    Ok(())
}

/// Tronque le journal `-wal` (`wal_checkpoint(TRUNCATE)`) hors transaction, sans attendre de
/// lecteur ; vrai si c'est fait. Remise à plus tard (faux, comptée dans
/// `wal_truncations_deferred`) si un lecteur tient un instantané ou si le point de contrôle
/// échoue : jamais une erreur de l'écrivain, l'indexation n'en dépend pas.
fn truncate_wal(conn: &Connection, shared: &Shared) -> bool {
    let done = conn.busy_timeout(TRUNCATE_BUSY_TIMEOUT).is_ok()
        && conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
                r.get::<_, i64>(0)
            })
            .is_ok_and(|busy| busy == 0);
    let _ = conn.busy_timeout(WRITER_BUSY_TIMEOUT);
    let counter = if done {
        &shared.wal_truncations
    } else {
        &shared.wal_deferred
    };
    counter.fetch_add(1, Ordering::Relaxed);
    done
}

/// Publie les effets validés : les lignes de chaque piste (préfixe contigu, plages au-delà d'un
/// trou), l'horizon de chaque piste (il ne recule jamais).
fn publish(shared: &Shared, p: &Pending) {
    let mut c = shared
        .committed
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    for &(track, first, n) in &p.frames {
        c.frames
            .entry(track)
            .or_default()
            .add(first, first.saturating_add(n));
    }
    for &(pid, h) in &p.horizons {
        let cur = c.horizons.entry(pid).or_insert(h);
        // (segment, instant) et position fusionnés séparément : chacun ne recule jamais.
        if (h.seg, h.time) > (cur.seg, cur.time) {
            (cur.seg, cur.time) = (h.seg, h.time);
        }
        cur.offset = cur.offset.max(h.offset);
    }
    // Sous le même verrou que les horizons : un horizon lu garantit une génération au moins
    // égale à celle de la transaction qui l'a validé.
    if p.units {
        c.units_gen += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::TrackCommit;

    #[test]
    fn ranges_merge_into_the_prefix() {
        let mut t = TrackCommit::default();
        t.add(10, 20);
        t.add(30, 40);
        t.add(20, 25); // adjacente à [10, 20)
        assert_eq!(t.prefix, 0);
        assert_eq!(t.ahead.len(), 2);
        t.add(25, 30); // relie les deux plages
        assert_eq!(t.ahead.len(), 1);
        t.add(0, 12); // chevauche : tout rejoint le préfixe
        assert_eq!((t.prefix, t.ahead.len()), (40, 0));
        t.add(5, 8); // déjà validée
        t.add(9, 9); // vide
        assert_eq!((t.prefix, t.ahead.len()), (40, 0));
    }
}
