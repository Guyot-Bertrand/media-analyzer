//! Une base de travail jetable : un fil écrivain (`ma-store`, seule connexion d'écriture, file
//! bornée) et trois connexions de lecture, une par voie ([`ReadLane`]) : « navigation » (détail
//! d'une image), « requêtes » (écran : PCR, pistes, unités, rapport) et « analyses » (passes de
//! fond : observateurs TR, contrôle de syntaxe). En WAL, une lecture n'attend jamais l'écrivain ;
//! chaque voie a son verrou, une voie n'attend donc jamais une autre.
//!
//! [`Store::discard`] interrompt (`sqlite3_interrupt`) la requête en cours sur chaque voie
//! (navigation comprise) avant de prendre leurs verrous : une requête longue rend
//! `Err(Discarded)` au lieu de retenir la fermeture.

use std::ops::{Range, RangeInclusive};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::Duration;

use ma_core::{
    ArrivalSource, AxisTime, Cause, Family, Indicator, Message, Param, Severity, TrackHorizon,
    TrackSegment, Unit,
};
use rusqlite::functions::FunctionFlags;
use rusqlite::{Connection, InterruptHandle};

use crate::bitrate::{self, BitrateStats, BrBatch, SeriesPoint};
use crate::curves::{
    self, CurveBatch, CurveCheckpoint, CurveId, CurveInfoRow, CurveSegmentRow, CurveSlice,
    EpisodeRow, RuleResultRow, RuleUnjudgedRow, TimingInfoRow,
};
use crate::error::StoreError;
use crate::events::{self, EventFilter, EventRow};
use crate::params::{self, ParamSetRow, ParamSetsFor};
use crate::report::{
    self, MessageCounts, MessageFilter, MessageGroup, NodeCounts, PageAt, PageFrom, ReportWriter,
    StoreSink, TrackCounts,
};
use crate::runs::{self, LiveRuns, RunId, RunInfo, RunKey, RunKind, RunStatus};
use crate::schema;
use crate::search;
use crate::tr::{self, PcrInfoRow, TrBatch, TrStateRow, TrSummaryRow};
use crate::units::{self, PcrRow, TrackRow, Untimed};
use crate::verdicts::{self, MeasuredRow, SequenceResults, UnjudgedRow, VerdictBatch, VerdictRow};
use crate::workspace::Workspace;
use crate::writer::{self, Cmd, MAX_BATCH_ROWS, Shared, WRITE_QUEUE, WriterStats};

/// Message relu depuis la base (rendu en texte par l'appelant via [`TextRenderer`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredMessage {
    pub seq: u64,
    /// Analyse du message (0 : indexation).
    pub run: RunId,
    pub id: String,
    pub severity: Severity,
    pub family: Family,
    pub sub_family: String,
    pub offset: Option<u64>,
    pub pid: Option<u16>,
    pub decode_idx: Option<u32>,
    pub params: Vec<(String, Param)>,
    /// Numéro du paquet (rang dans le fichier).
    pub packet: Option<u64>,
    pub program: Option<u16>,
    /// Instant d'arrivée, en ticks de 27 MHz.
    pub arrival: Option<i64>,
    pub cause: Option<Cause>,
    /// Origine de l'heure d'arrivée dont dépend le contrôle qui a levé le message ; `None` si
    /// le contrôle n'en dépend pas.
    pub arrival_source: Option<ArrivalSource>,
    /// `track_ID` de la piste déclarée du message (MP4, [`Message::track`]).
    pub track: Option<u32>,
}

/// Rend un message en texte (Fluent, côté appelant) ; le moteur n'émet jamais de phrase.
pub trait TextRenderer: Send + Sync {
    fn render(&self, m: &StoredMessage) -> String;
}

/// Sourdine par défaut : messages enregistrés au plus par clé (analyse, identifiant, PID).
pub const DEFAULT_MUTE_AFTER: u32 = 1_000;

/// Options de création d'une base.
#[derive(Clone)]
pub struct StoreOptions {
    /// Seuil de mise en sourdine des messages répétitifs, par clé (analyse, identifiant, PID) ;
    /// `None` : tout est enregistré. Par défaut [`DEFAULT_MUTE_AFTER`].
    pub mute_after: Option<u32>,
    /// Rendu texte pour la recherche plein texte (Tâche 5).
    pub renderer: Option<Arc<dyn TextRenderer>>,
    /// Tests : retard de chaque validation.
    pub commit_delay: Duration,
}

impl Default for StoreOptions {
    fn default() -> Self {
        StoreOptions {
            mute_after: Some(DEFAULT_MUTE_AFTER),
            renderer: None,
            commit_delay: Duration::ZERO,
        }
    }
}

/// Retenue de l'écrivain ([`Store::hold_writer`], tests) : relâchée en la lâchant, ou par
/// [`WriterHold::release`].
#[cfg(feature = "test-hooks")]
#[derive(Debug)]
pub struct WriterHold {
    /// Lâché : l'écrivain reprend.
    release: mpsc::Sender<()>,
    /// Point de synchronisation : un message quand l'écrivain prend la retenue.
    taken: mpsc::Receiver<()>,
    /// Retenue déjà vue prise par [`WriterHold::wait_taken`].
    seen_taken: AtomicBool,
    /// Lots arrivés pendant la retenue et joints à sa transaction.
    joined: Arc<AtomicUsize>,
}

#[cfg(feature = "test-hooks")]
impl WriterHold {
    /// Attend au plus `timeout` que l'écrivain ait pris la retenue : il attend alors, seul, et
    /// tout ce qui est envoyé ensuite arrive pendant la retenue. Vrai s'il l'a prise.
    #[must_use]
    pub fn wait_taken(&self, timeout: Duration) -> bool {
        if self.seen_taken.load(Ordering::SeqCst) {
            return true;
        }
        let taken = self.taken.recv_timeout(timeout).is_ok();
        self.seen_taken.store(taken, Ordering::SeqCst);
        taken
    }

    /// Relâche l'écrivain ; rend le compte des lots arrivés pendant la retenue et joints à sa
    /// transaction (à lire après la validation qui suit le relâchement).
    #[must_use]
    pub fn release(self) -> HoldJoined {
        let WriterHold {
            release, joined, ..
        } = self;
        drop(release);
        HoldJoined(joined)
    }
}

/// Lots joints à la transaction d'une retenue de l'écrivain ([`WriterHold::release`], tests).
#[cfg(feature = "test-hooks")]
#[derive(Debug)]
pub struct HoldJoined(Arc<AtomicUsize>);

#[cfg(feature = "test-hooks")]
impl HoldJoined {
    /// Lots arrivés pendant la retenue et validés avec elle (lu après cette validation).
    #[must_use]
    pub fn count(&self) -> usize {
        self.0.load(Ordering::SeqCst)
    }
}

/// Cache de page de la connexion d'écriture et des connexions « requêtes » et « analyses », en
/// Mio.
const WRITER_CACHE_MIB: u32 = 16;
const QUERY_CACHE_MIB: u32 = 16;
/// Cache de page de la connexion « navigation », en Mio.
const NAV_CACHE_MIB: u32 = 4;

/// Voie de lecture de la base : chaque voie a sa connexion et son verrou.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReadLane {
    /// Navigation (jamais derrière l'écrivain).
    Nav,
    /// Requêtes de l'écran.
    Query,
    /// Passes de fond.
    Analysis,
}

impl ReadLane {
    fn slot(self) -> usize {
        match self {
            ReadLane::Nav => 0,
            ReadLane::Query => 1,
            ReadLane::Analysis => 2,
        }
    }
}

/// Une connexion de lecture : `None` après `discard`.
struct Lane {
    conn: Mutex<Option<Connection>>,
    /// Interrompt la requête en cours (`discard` seulement). La navigation aussi : ses lectures
    /// sont ponctuelles, mais `close` attendrait sinon la fin de la plus longue d'entre elles.
    interrupt: InterruptHandle,
    /// Lectures faites sur la voie (tests : [`Store::lane_reads`]).
    reads: AtomicU64,
}

impl Lane {
    fn new(conn: Connection) -> Lane {
        Lane {
            interrupt: conn.get_interrupt_handle(),
            conn: Mutex::new(Some(conn)),
            reads: AtomicU64::new(0),
        }
    }

    /// Ferme la connexion. La requête en cours est interrompue tant que le verrou est tenu (une
    /// requête commencée juste après une interruption sans effet l'est au tour suivant) : l'attente
    /// est bornée par la partie hors SQL d'une lecture (`Store::read`), sur toutes les voies.
    fn close(&self) {
        loop {
            self.interrupt.interrupt();
            match self.conn.try_lock() {
                Ok(mut g) => {
                    drop(g.take());
                    return;
                }
                Err(TryLockError::Poisoned(p)) => {
                    drop(p.into_inner().take());
                    return;
                }
                Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(1)),
            }
        }
    }
}

/// Base SQLite jetable d'un fichier ouvert ; ses fichiers sont supprimés à la fermeture.
pub struct Store {
    workspace: Arc<Workspace>,
    path: PathBuf,
    /// File vers l'écrivain ; `None` après `discard`.
    tx: Mutex<Option<SyncSender<Cmd>>>,
    shared: Arc<Shared>,
    /// Voies de lecture, par `ReadLane::slot`.
    lanes: [Lane; 3],
    discarded: AtomicBool,
    /// Suppressions de fichiers en échec (retentées par le nettoyage du démarrage suivant).
    remove_failures: AtomicUsize,
    /// Un rendu existe : la recherche plein texte est possible.
    searchable: AtomicBool,
    /// Seuil de sourdine partagé avec l'écrivain (`report::NO_MUTE` : aucune), lu à chaque message.
    mute_after: Arc<AtomicU32>,
    /// Prochain identifiant d'analyse (à partir de 1).
    next_run: AtomicU32,
    /// Analyses courantes, avant même leur validation.
    current_runs: Mutex<LiveRuns>,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

/// Supprime la base, `-wal`, `-shm` et `-journal` (laissé par une création interrompue) ; rend
/// le nombre de suppressions en échec.
fn remove_files(path: &Path) -> usize {
    let mut failures = 0;
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let mut name = path.to_path_buf().into_os_string();
        name.push(suffix);
        match std::fs::remove_file(PathBuf::from(name)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => failures += 1,
        }
    }
    failures
}

/// Plus longue attente acceptée par `ma_test_sleep`, en millisecondes.
const MAX_TEST_SLEEP_MS: i64 = 60_000;

/// Connexion de lecture : lecture seule, cache de `cache_mib` Mio, fonction de test
/// `ma_test_sleep(ms)` (attend `ms` millisecondes, bornées à une minute, et rend `ms`).
fn open_reader(
    path: &Path,
    open: &dyn Fn(&Path) -> rusqlite::Result<Connection>,
    cache_mib: u32,
) -> rusqlite::Result<Connection> {
    let c = open(path)?;
    schema::configure_reader(&c, cache_mib)?;
    c.create_scalar_function("ma_test_sleep", 1, FunctionFlags::SQLITE_UTF8, |ctx| {
        let ms: i64 = ctx.get(0)?;
        let wait = u64::try_from(ms.clamp(0, MAX_TEST_SLEEP_MS)).unwrap_or(0);
        std::thread::sleep(Duration::from_millis(wait));
        Ok(ms)
    })?;
    Ok(c)
}

/// Connexions d'une base neuve : écrivain (schéma créé), puis une par voie de lecture.
fn open_connections(
    path: &Path,
    open: &dyn Fn(&Path) -> rusqlite::Result<Connection>,
) -> rusqlite::Result<(Connection, [Lane; 3])> {
    let w = open(path)?;
    schema::configure(&w, WRITER_CACHE_MIB)?;
    schema::create(&w)?;
    let nav = open_reader(path, open, NAV_CACHE_MIB)?;
    let query = open_reader(path, open, QUERY_CACHE_MIB)?;
    // La voie des analyses s'ouvre comme celle des requêtes.
    let analysis = open_reader(path, open, QUERY_CACHE_MIB)?;
    Ok((w, [Lane::new(nav), Lane::new(query), Lane::new(analysis)]))
}

/// Découpe `v` en lots de `max` éléments au plus, dans l'ordre ; chaque `split_off` ne copie que
/// le dernier lot (aucune recopie quadratique). Vide ⇒ aucun lot.
fn split_batches<T>(mut v: Vec<T>, max: usize) -> Vec<Vec<T>> {
    let max = max.max(1);
    let mut out = Vec::new();
    while v.len() > max {
        let at = (v.len() - 1) / max * max;
        out.push(v.split_off(at));
    }
    if !v.is_empty() {
        out.push(v);
    }
    out.reverse();
    out
}

/// Découpe un lot TR de plus de `max` lignes en lots de `max` lignes au plus (un champ par lot) ;
/// chaque ligne s'écrit seule (remplacement ou ajout), le découpage ne change donc rien.
fn split_tr(b: TrBatch, max: usize) -> Vec<TrBatch> {
    if b.rows() <= max {
        return vec![b];
    }
    let mut out = Vec::new();
    out.extend(
        split_batches(b.states, max)
            .into_iter()
            .map(|states| TrBatch {
                states,
                ..TrBatch::default()
            }),
    );
    out.extend(
        split_batches(b.summary, max)
            .into_iter()
            .map(|summary| TrBatch {
                summary,
                ..TrBatch::default()
            }),
    );
    out.extend(split_batches(b.hist, max).into_iter().map(|hist| TrBatch {
        hist,
        ..TrBatch::default()
    }));
    out.extend(
        split_batches(b.pcr_info, max)
            .into_iter()
            .map(|pcr_info| TrBatch {
                pcr_info,
                ..TrBatch::default()
            }),
    );
    out
}

/// Découpe un lot de débits comme [`split_tr`] ; la base de temps part avec le dernier lot.
fn split_br(b: BrBatch, max: usize) -> Vec<BrBatch> {
    if b.rows() <= max {
        return vec![b];
    }
    let mut out = Vec::new();
    out.extend(
        split_batches(b.slices, max)
            .into_iter()
            .map(|slices| BrBatch {
                slices,
                ..BrBatch::default()
            }),
    );
    out.extend(
        split_batches(b.positions, max)
            .into_iter()
            .map(|positions| BrBatch {
                positions,
                ..BrBatch::default()
            }),
    );
    out.extend(
        split_batches(b.totals, max)
            .into_iter()
            .map(|totals| BrBatch {
                totals,
                ..BrBatch::default()
            }),
    );
    if let Some(last) = out.last_mut() {
        last.timing = b.timing;
    } else {
        out.push(BrBatch {
            timing: b.timing,
            ..BrBatch::default()
        });
    }
    out
}

impl Store {
    pub(crate) fn create(
        workspace: Arc<Workspace>,
        path: PathBuf,
        opts: StoreOptions,
    ) -> Result<Store, StoreError> {
        Store::create_with(workspace, path, opts, &|p| Connection::open(p))
    }

    /// `create` avec l'ouverture des connexions injectée (tests de la branche d'erreur).
    fn create_with(
        workspace: Arc<Workspace>,
        path: PathBuf,
        opts: StoreOptions,
        open: &dyn Fn(&Path) -> rusqlite::Result<Connection>,
    ) -> Result<Store, StoreError> {
        // Fichier créé en 0600 avant l'ouverture ; SQLite donne les mêmes droits à `-wal` et `-shm`.
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        // Dès ici, tout échec supprime les fichiers créés.
        let (conn, lanes) = match open_connections(&path, open) {
            Ok(c) => c,
            Err(e) => {
                remove_files(&path);
                return Err(e.into());
            }
        };
        let shared = Arc::new(Shared::default());
        let (tx, rx) = mpsc::sync_channel(WRITE_QUEUE);
        let delay = opts.commit_delay;
        let searchable = AtomicBool::new(opts.renderer.is_some());
        let mute_after = Arc::new(AtomicU32::new(opts.mute_after.unwrap_or(report::NO_MUTE)));
        let report = ReportWriter::new(Arc::clone(&mute_after), opts.renderer);
        let spawned = {
            let shared = Arc::clone(&shared);
            std::thread::Builder::new()
                .name("ma-store".into())
                .spawn(move || writer::run(conn, &rx, &shared, delay, report))
        };
        if let Err(e) = spawned {
            drop(lanes);
            remove_files(&path);
            return Err(e.into());
        }
        // Le fil n'est jamais joint : `discard` l'arrête sans attendre (C12).
        Ok(Store {
            workspace,
            path,
            tx: Mutex::new(Some(tx)),
            shared,
            lanes,
            discarded: AtomicBool::new(false),
            remove_failures: AtomicUsize::new(0),
            searchable,
            mute_after,
            next_run: AtomicU32::new(1),
            current_runs: Mutex::default(),
        })
    }

    /// Règle la sourdine (`None` : aucune) : vaut dès le message suivant, sans passer par la file
    /// de l'écrivain, donc sans attente même quand elle est pleine (RPT.MUTE.02). `u32::MAX`
    /// vaut `None`.
    pub fn set_mute_after(&self, mute_after: Option<u32>) {
        self.mute_after
            .store(mute_after.unwrap_or(report::NO_MUTE), Ordering::Relaxed);
    }

    /// Sourdine en vigueur (`None` : aucune).
    #[must_use]
    pub fn mute_after(&self) -> Option<u32> {
        match self.mute_after.load(Ordering::Relaxed) {
            report::NO_MUTE => None,
            n => Some(n),
        }
    }

    fn lane(&self, lane: ReadLane) -> &Lane {
        &self.lanes[lane.slot()]
    }

    /// Exécute `f` sur la connexion de la voie `lane` ; `Err(Discarded)` après `discard`, y
    /// compris pour une requête interrompue par lui.
    fn read<T>(
        &self,
        lane: ReadLane,
        f: impl FnOnce(&Connection) -> rusqlite::Result<T>,
    ) -> Result<T, StoreError> {
        let l = self.lane(lane);
        let guard = l.conn.lock().unwrap_or_else(PoisonError::into_inner);
        let c = guard.as_ref().ok_or(StoreError::Discarded)?;
        if self.is_discarded() {
            return Err(StoreError::Discarded);
        }
        l.reads.fetch_add(1, Ordering::Relaxed);
        f(c).map_err(|e| {
            if self.is_discarded() {
                StoreError::Discarded
            } else {
                e.into()
            }
        })
    }

    /// Lectures faites sur la voie `lane` depuis la création (tests : voie empruntée par un
    /// fil).
    #[doc(hidden)]
    #[must_use]
    pub fn lane_reads(&self, lane: ReadLane) -> u64 {
        self.lane(lane).reads.load(Ordering::Relaxed)
    }

    /// Crochet de test (pré-vol F4) : requête récursive qui appelle `ms` fois `ma_test_sleep(1)`
    /// sur la voie `lane` (environ `ms` millisecondes) ; la fonction SQL est enregistrée sur
    /// chaque connexion de lecture. Utilisé par les tests de `ma-store` et de `ma-engine`.
    ///
    /// Pas de `SELECT ma_test_sleep(ms)` unique : SQLite ne voit une interruption qu'entre deux
    /// instructions de sa machine, jamais pendant l'appel d'une fonction ; découpée ainsi, la
    /// requête est interrompue par `discard` en une milliseconde environ.
    ///
    /// # Errors
    /// `Discarded` (y compris interrompue par `discard`), `Sqlite`.
    #[doc(hidden)]
    pub fn sleep_on(&self, lane: ReadLane, ms: u32) -> Result<(), StoreError> {
        self.read(lane, |c| {
            c.query_row(
                "WITH RECURSIVE t(n) AS (
                     SELECT 0 UNION ALL
                     SELECT n + 1 FROM t WHERE n < ?1 AND ma_test_sleep(1) >= 0)
                 SELECT count(*) FROM t",
                [ms],
                |r| r.get::<_, i64>(0),
            )
        })
        .map(|_| ())
    }

    /// Chemin de la base (`.sqlite`).
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Espace de travail propriétaire.
    #[must_use]
    pub fn workspace(&self) -> &Arc<Workspace> {
        &self.workspace
    }

    /// Erreur d'un envoi ou d'une attente qui a échoué : écrivain arrêté.
    fn writer_error(&self) -> StoreError {
        if self.is_discarded() {
            StoreError::Discarded
        } else if let Some(e) = self.shared.failure() {
            StoreError::WriterFailed(e)
        } else {
            StoreError::WriterStopped
        }
    }

    /// Envoie un lot ; bloque quand `WRITE_QUEUE` lots attendent (jamais sous un verrou du
    /// magasin : `discard` reste immédiat).
    fn send(&self, cmd: Cmd) -> Result<(), StoreError> {
        if self.is_discarded() || self.shared.failure().is_some() {
            return Err(self.writer_error());
        }
        let tx = self
            .tx
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or(StoreError::Discarded)?;
        tx.send(cmd).map_err(|_| self.writer_error())
    }

    /// Envoie `rows` par lots de [`MAX_BATCH_ROWS`] au plus, le dernier par `last`.
    fn send_split<T>(
        &self,
        rows: Vec<T>,
        wrap: impl Fn(Vec<T>) -> Cmd,
        last: impl FnOnce(Vec<T>) -> Cmd,
    ) -> Result<(), StoreError> {
        if self.is_discarded() {
            return Err(StoreError::Discarded);
        }
        let mut batches = split_batches(rows, MAX_BATCH_ROWS);
        let tail = batches.pop();
        for b in batches {
            self.send(wrap(b))?;
        }
        match tail {
            Some(b) => self.send(last(b)),
            None => Ok(()),
        }
    }

    /// Détail des images `[first, first + n)` de la piste `track` (`row_len` octets chacune).
    ///
    /// # Errors
    /// `BadRowLength` si `rows` n'est pas fait de lignes entières ; `FrameIndexOverflow` si
    /// `first + n` dépasse `u32::MAX` ; `Discarded`, `WriterStopped`, `WriterFailed`.
    pub fn put_frames(
        &self,
        track: u32,
        first: u32,
        row_len: usize,
        rows: Vec<u8>,
    ) -> Result<(), StoreError> {
        if row_len == 0 || !rows.len().is_multiple_of(row_len) {
            return Err(StoreError::BadRowLength {
                len: rows.len(),
                row_len,
            });
        }
        u32::try_from(rows.len() / row_len)
            .ok()
            .and_then(|n| first.checked_add(n))
            .ok_or(StoreError::FrameIndexOverflow)?;
        if self.is_discarded() {
            return Err(StoreError::Discarded);
        }
        // `n ≤ MAX_BATCH_ROWS` par lot et `first + total` vérifié : aucune addition ne déborde.
        let step = u32::try_from(MAX_BATCH_ROWS).unwrap_or(u32::MAX);
        let mut idx = first;
        for b in split_batches(rows, MAX_BATCH_ROWS * row_len) {
            self.send(Cmd::Frames {
                track,
                first: idx,
                row_len,
                rows: b,
            })?;
            idx = idx.saturating_add(step);
        }
        Ok(())
    }

    /// Échantillons de PCR, ajoutés à la table `pcrs`. Mis en file pour l'écrivain par lots de
    /// [`MAX_BATCH_ROWS`] lignes au plus (bloque si la file est pleine) : `Ok` ne dit pas qu'ils
    /// sont écrits ([`Store::flush`] l'attend).
    ///
    /// # Errors
    /// `Discarded` ; `WriterStopped`, ou `WriterFailed` si l'écrivain s'est arrêté sur une erreur.
    pub fn put_pcrs(&self, rows: Vec<PcrRow>) -> Result<(), StoreError> {
        self.send_split(rows, Cmd::Pcrs, Cmd::Pcrs)
    }

    /// Jeux de paramètres vidéo, ajoutés à la table `param_sets` et mis en file comme
    /// [`Store::put_pcrs`]. Ils s'envoient dans un lot qui précède ou accompagne les lignes
    /// d'image qui en dépendent (l'écrivain applique les lots dans l'ordre d'envoi).
    ///
    /// # Errors
    /// `Discarded` ; `WriterStopped`, ou `WriterFailed` si l'écrivain s'est arrêté sur une erreur.
    pub fn put_param_sets(&self, rows: Vec<ParamSetRow>) -> Result<(), StoreError> {
        self.send_split(rows, Cmd::ParamSets, Cmd::ParamSets)
    }

    /// Jeux en vigueur à l'image `decode_idx` de la piste `track` : pour chaque (genre,
    /// identifiant), la ligne de plus grand `serial` dont `decode_idx` ≤ celui demandé, plus les
    /// lignes citées par leur `dep` (sans effet quand `dep` est absent) ; triées par `serial`.
    /// Voie des requêtes.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn param_sets_at(
        &self,
        track: u32,
        decode_idx: u32,
    ) -> Result<Vec<ParamSetRow>, StoreError> {
        self.param_sets_on(ReadLane::Query, track, decode_idx)
    }

    /// Comme [`Store::param_sets_at`], sur la voie `lane`.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn param_sets_on(
        &self,
        lane: ReadLane,
        track: u32,
        decode_idx: u32,
    ) -> Result<Vec<ParamSetRow>, StoreError> {
        self.read(lane, |c| params::at(c, track, decode_idx))
    }

    /// Tous les jeux de la piste `track`, une ligne par changement de contenu, dans l'ordre du flux
    /// (`serial`), par page d'au plus `limit` lignes : `after` est le `serial` de la dernière ligne
    /// de la page précédente. Une page plus courte que `limit` est la dernière. Voie des requêtes.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn param_sets_all(
        &self,
        track: u32,
        after: Option<u64>,
        limit: u32,
    ) -> Result<Vec<ParamSetRow>, StoreError> {
        self.param_sets_all_on(ReadLane::Query, track, after, limit)
    }

    /// [`Store::param_sets_all`] sur la voie `lane`.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn param_sets_all_on(
        &self,
        lane: ReadLane,
        track: u32,
        after: Option<u64>,
        limit: u32,
    ) -> Result<Vec<ParamSetRow>, StoreError> {
        self.read(lane, |c| params::all(c, track, after, limit))
    }

    /// Verdicts de la conformité de la piste `track` dans l'analyse `run`, par séquence, fait et
    /// règle ; ceux d'une analyse remplacée sont supprimés. Voie des requêtes.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn verdicts(&self, run: RunId, track: u32) -> Result<Vec<VerdictRow>, StoreError> {
        self.read(ReadLane::Query, |c| verdicts::verdicts(c, run, track))
    }

    /// Règles que l'analyse `run` n'a pas pu juger sur la piste `track`, et pourquoi : sans verdict,
    /// elles ne sont pas pour autant tenues. Voie des requêtes.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn unjudged(&self, run: RunId, track: u32) -> Result<Vec<UnjudgedRow>, StoreError> {
        self.read(ReadLane::Query, |c| verdicts::unjudged(c, run, track))
    }

    /// Verdicts, règles non jugées et mesures de l'analyse `run` dans la séquence `seq` de la piste
    /// `track`, lus d'un même instant. `None` : analyse remplacée, dont les résultats sont supprimés ;
    /// leur absence ne dit rien du flux. Voie des requêtes.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn sequence_results(
        &self,
        run: RunId,
        track: u32,
        seq: u32,
    ) -> Result<Option<SequenceResults>, StoreError> {
        self.read(ReadLane::Query, |c| {
            let tx = c.unchecked_transaction()?;
            let found = verdicts::of_sequence(&tx, run, (track, seq))?;
            tx.commit()?;
            Ok(found)
        })
    }

    /// Valeurs que l'analyse `run` a mesurées dans la séquence `seq` de la piste `track`. Voie des
    /// requêtes.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn measured(
        &self,
        run: RunId,
        track: u32,
        seq: u32,
    ) -> Result<Option<MeasuredRow>, StoreError> {
        self.read(ReadLane::Query, |c| {
            verdicts::measured(c, run, (track, seq))
        })
    }

    /// Jeux de l'entrée `decode_idx` de la piste `track`, sur la voie `lane` (une lecture) :
    /// ceux en vigueur à l'entrée précédente ([`ParamSetsFor::before`], comme
    /// [`Store::param_sets_at`] pour `decode_idx − 1`) et ceux que porte l'entrée
    /// ([`ParamSetsFor::own`]). La syntaxe d'une image part des premiers et lit les seconds dans
    /// l'ordre du flux (D10 de M5).
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn param_sets_for(
        &self,
        lane: ReadLane,
        track: u32,
        decode_idx: u32,
    ) -> Result<ParamSetsFor, StoreError> {
        self.read(lane, |c| params::split_at(c, track, decode_idx))
    }

    /// Pistes (une ligne existante du même PID est remplacée), mises en file comme
    /// [`Store::put_pcrs`].
    ///
    /// # Errors
    /// `Discarded` ; `WriterStopped`, ou `WriterFailed` si l'écrivain s'est arrêté sur une erreur.
    pub fn put_tracks(&self, rows: Vec<TrackRow>) -> Result<(), StoreError> {
        self.send_split(rows, Cmd::Tracks, Cmd::Tracks)
    }

    /// Unités, ajoutées à la table `units` et mises en file comme [`Store::put_pcrs`] ;
    /// `horizons` : `(PID, horizon)` des pistes dont l'horizon a avancé ([`TrackHorizon`]). Ils
    /// partent avec le dernier lot (seuls si `rows` est vide) et ne sont publiés par
    /// [`Store::unit_horizon`] qu'une fois ce lot validé (un horizon ne recule jamais).
    ///
    /// # Errors
    /// `Discarded` ; `WriterStopped`, ou `WriterFailed` si l'écrivain s'est arrêté sur une erreur.
    pub fn put_units(
        &self,
        rows: Vec<Unit>,
        horizons: Vec<(u32, TrackHorizon)>,
    ) -> Result<(), StoreError> {
        self.put_units_with_segments(rows, Vec::new(), horizons)
    }

    /// Comme [`Store::put_units`], avec les segments des pistes de ces unités
    /// ([`Store::track_segments`] ; une ligne existante du même (PID, segment) est remplacée),
    /// écrits avec le dernier lot, dans la même transaction que lui et que les horizons.
    ///
    /// # Errors
    /// `Discarded` ; `WriterStopped`, ou `WriterFailed` si l'écrivain s'est arrêté sur une erreur.
    pub fn put_units_with_segments(
        &self,
        rows: Vec<Unit>,
        segments: Vec<TrackSegment>,
        horizons: Vec<(u32, TrackHorizon)>,
    ) -> Result<(), StoreError> {
        self.put_units_with_events(rows, segments, horizons, Vec::new())
    }

    /// Comme [`Store::put_units_with_segments`], avec les événements relevés sur ces unités
    /// ([`Store::put_events`]) : le dernier lot d'événements est joint au dernier lot d'unités
    /// (un seul envoi par publication), les précédents (au-delà de `MAX_BATCH_ROWS` lignes ou
    /// [`crate::EVENT_BATCH_BYTES`] octets) partent seuls avant lui.
    ///
    /// # Errors
    /// `Discarded` ; `WriterStopped`, ou `WriterFailed` si l'écrivain s'est arrêté sur une erreur.
    pub fn put_units_with_events(
        &self,
        rows: Vec<Unit>,
        segments: Vec<TrackSegment>,
        horizons: Vec<(u32, TrackHorizon)>,
        events: Vec<EventRow>,
    ) -> Result<(), StoreError> {
        if self.is_discarded() {
            return Err(StoreError::Discarded);
        }
        let mut lots = events::split(events.into_iter().map(events::bounded).collect());
        let events = lots.pop().unwrap_or_default();
        for lot in lots {
            self.send(Cmd::Events(lot))?;
        }
        if rows.is_empty() {
            // Segments, horizons et événements seuls sont envoyés aussi.
            return self.send(Cmd::Units {
                rows,
                segments,
                horizons,
                events,
            });
        }
        // Segments, horizons et événements accompagnent le dernier lot (publiés une fois toutes
        // les unités validées).
        self.send_split(
            rows,
            |rows| Cmd::Units {
                rows,
                segments: Vec::new(),
                horizons: Vec::new(),
                events: Vec::new(),
            },
            |rows| Cmd::Units {
                rows,
                segments,
                horizons,
                events,
            },
        )
    }

    /// Événements, ajoutés à la table `events` (rangs `seq` attribués dans l'ordre d'envoi) et
    /// mis en file par lots de `MAX_BATCH_ROWS` lignes et [`crate::EVENT_BATCH_BYTES`] octets au
    /// plus ; charge utile et textes bornés ([`crate::MAX_EVENT_PAYLOAD`],
    /// [`crate::MAX_EVENT_TEXT`]).
    ///
    /// # Errors
    /// `Discarded` ; `WriterStopped`, ou `WriterFailed` si l'écrivain s'est arrêté sur une erreur.
    pub fn put_events(&self, rows: Vec<EventRow>) -> Result<(), StoreError> {
        if self.is_discarded() {
            return Err(StoreError::Discarded);
        }
        for lot in events::split(rows.into_iter().map(events::bounded).collect()) {
            self.send(Cmd::Events(lot))?;
        }
        Ok(())
    }

    /// Page d'au plus `count` événements de `seq ≥ from`, par `seq` croissant ; `filter` : ceux
    /// d'un segment HLS ([`EventFilter`] : d'octets dans sa plage virtuelle, de manifeste du
    /// segment).
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn events(
        &self,
        lane: ReadLane,
        from: u64,
        count: u32,
        filter: Option<EventFilter>,
    ) -> Result<Vec<EventRow>, StoreError> {
        self.read(lane, move |c| events::page(c, from, count, filter.as_ref()))
    }

    /// Page d'au plus `count` événements par temps à partir du rang `from` (1er = 1) : instant
    /// affiché croissant (PTS d'un événement d'octets, instant de la variante d'un événement de
    /// manifeste), ceux sans instant en dernier, `seq` à égalité ; `filter` comme
    /// [`Store::events`].
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn events_by_time(
        &self,
        lane: ReadLane,
        from: u64,
        count: u32,
        filter: Option<EventFilter>,
    ) -> Result<Vec<EventRow>, StoreError> {
        self.read(lane, move |c| {
            events::page_by_time(c, from, count, filter.as_ref())
        })
    }

    /// Rang (1er = 1) de l'événement `seq` dans l'ordre de [`Store::events_by_time`] sous
    /// `filter` ; `None` s'il n'y est pas.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn event_time_rank(
        &self,
        lane: ReadLane,
        seq: u64,
        filter: Option<EventFilter>,
    ) -> Result<Option<u64>, StoreError> {
        self.read(lane, move |c| events::time_rank(c, seq, filter.as_ref()))
    }

    /// Nombre d'événements (sous `filter`, comme [`Store::events`]).
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn event_count(
        &self,
        lane: ReadLane,
        filter: Option<EventFilter>,
    ) -> Result<u64, StoreError> {
        self.read(lane, move |c| events::count(c, filter.as_ref()))
    }

    /// Événements des unités `(piste, offset du paquet de début)` rendues par l'alignement d'une
    /// image (jamais par comparaison d'instants bruts), par `seq` croissant, sans doublon.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn events_at(
        &self,
        lane: ReadLane,
        units: &[(u32, u64)],
    ) -> Result<Vec<EventRow>, StoreError> {
        self.events_at_most(lane, units, usize::MAX)
    }

    /// [`Store::events_at`], au plus `limit` événements en tout (plafond appliqué en SQL et
    /// sur toute la boucle ; unités triées et dédoublonnées).
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn events_at_most(
        &self,
        lane: ReadLane,
        units: &[(u32, u64)],
        limit: usize,
    ) -> Result<Vec<EventRow>, StoreError> {
        if units.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        self.read(lane, |c| events::at(c, units, limit))
    }

    /// Événements MP4 portés par les unités de rangs `units` de la pseudo-piste des événements
    /// ([`EventRow::unit`] ; unités rendues par l'alignement d'une image), au plus `limit`, par
    /// `seq` croissant, sans doublon.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn events_of_units(
        &self,
        lane: ReadLane,
        units: &[u64],
        limit: usize,
    ) -> Result<Vec<EventRow>, StoreError> {
        if units.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        self.read(lane, |c| events::of_units(c, units, limit))
    }

    /// Positions (paquet de début) des événements d'octets de la piste `track`, croissantes
    /// (contrôle de cohérence : bornées par le nombre d'événements relevés).
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn event_offsets(&self, lane: ReadLane, track: u32) -> Result<Vec<u64>, StoreError> {
        self.read(lane, |c| events::offsets(c, track))
    }

    /// Rend la main quand tout ce qui a été envoyé avant l'appel est validé.
    ///
    /// # Errors
    /// `Discarded` ; `WriterFailed` (à chaque appel) si l'écrivain s'est arrêté sur une erreur.
    pub fn flush(&self) -> Result<(), StoreError> {
        let (reply, done) = mpsc::channel();
        self.send(Cmd::Flush(reply))?;
        done.recv().map_err(|_| self.writer_error())
    }

    /// Fin de l'indexation : une fois validé ce qui précède, l'écrivain tronque le journal
    /// `-wal` (`wal_checkpoint(TRUNCATE)`), pour que la place occupée retombe à la taille du
    /// contenu (`WORK.MAX.01`). Sans attendre : si un lecteur tient un instantané, la troncature
    /// est remise à plus tard (essais rapprochés, puis espacés écrivain inoccupé, jusqu'à la
    /// réussite ; notée sur la sortie d'erreur et comptée dans
    /// [`WriterStats::wal_truncations_deferred`]) ; jamais une erreur de l'indexation. Un
    /// [`Store::flush`] qui suit rend la main après l'essai.
    ///
    /// # Errors
    /// `Discarded` ; `WriterFailed` si l'écrivain s'est arrêté sur une erreur.
    pub fn index_done(&self) -> Result<(), StoreError> {
        self.send(Cmd::IndexDone)
    }

    /// Numéro de la dernière transaction validée par l'écrivain (nombre de transactions
    /// validées depuis la création de la base, celui de [`WriterStats::commits`]) : à passer à
    /// [`Store::wait_commit`].
    #[must_use]
    pub fn commit_seq(&self) -> u64 {
        self.shared.commit_seq()
    }

    /// Attend au plus `timeout` qu'une transaction soit validée au-delà des `seen` premières
    /// ([`Store::commit_seq`]), sans rien envoyer à l'écrivain (jamais derrière sa file) ; rend
    /// la main aussitôt après [`Store::discard`] ou l'arrêt de l'écrivain (sur erreur SQLite
    /// compris : [`Store::flush`] rend alors `WriterFailed`). Rend le numéro de la
    /// dernière transaction validée. Le réveil suit la validation en base (visible par les
    /// lectures) : avec `commit_delay`, il précède la mise à jour de
    /// [`Store::committed_frames`] et de [`Store::unit_horizon`], et les réponses des `flush`.
    #[must_use]
    pub fn wait_commit(&self, seen: u64, timeout: Duration) -> u64 {
        self.shared.wait_commit(seen, timeout)
    }

    /// Crochet de test (feature `test-hooks`, absente du produit) : retient l'écrivain jusqu'à
    /// ce que la retenue rendue soit lâchée (ou la base supprimée). [`WriterHold::wait_taken`]
    /// attend que l'écrivain l'ait prise ; [`WriterHold::release`] rend le compte des lots joints
    /// à sa transaction pendant la retenue. Rien de ce qui est envoyé
    /// après l'appel n'est validé avant ; les lots déjà envoyés et non validés qui partagent sa
    /// transaction non plus. **La retenue bloque aussi les envois** dès que [`WRITE_QUEUE`] lots
    /// attendent dans la file (puis `MAX_BATCHES_PER_COMMIT` dans la transaction retenue) : un
    /// test qui retient l'écrivain pendant une indexation doit en rester en deçà.
    ///
    /// # Errors
    /// `Discarded`, `WriterStopped`, `WriterFailed`.
    #[cfg(feature = "test-hooks")]
    pub fn hold_writer(&self) -> Result<WriterHold, StoreError> {
        let (release, rx) = mpsc::channel();
        let (taken_tx, taken) = mpsc::channel();
        let joined = Arc::new(AtomicUsize::new(0));
        self.send(Cmd::Hold(crate::writer::HoldCmd {
            release: rx,
            taken: taken_tx,
            joined: Arc::clone(&joined),
        }))?;
        Ok(WriterHold {
            release,
            taken,
            seen_taken: AtomicBool::new(false),
            joined,
        })
    }

    /// Lignes de détail validées `[0, n)` de la piste `track`.
    #[must_use]
    pub fn committed_frames(&self, track: u32) -> u32 {
        self.shared.committed_frames(track)
    }

    /// Plages validées au-delà d'un trou de la piste `track` (lots validés hors de l'ordre, ou
    /// lot jamais envoyé) : 0 en régime normal ; elles rejoignent `committed_frames` quand le
    /// trou se comble.
    #[must_use]
    pub fn frame_gaps(&self, track: u32) -> usize {
        self.shared.frame_gaps(track)
    }

    /// Horizon validé des unités de la piste `pid`, dans son repère ([`TrackHorizon`]) ; `None`
    /// : aucun encore.
    #[must_use]
    pub fn unit_horizon(&self, pid: u32) -> Option<TrackHorizon> {
        self.shared.unit_horizon(pid)
    }

    /// Génération des unités et segments de piste validés : avance à chaque transaction validée
    /// qui en écrit, publiée avec ses horizons. Lue **après** un horizon, elle est au moins celle
    /// de la transaction qui l'a validé : des segments ou décomptes lus après l'avoir relevée
    /// sont au moins ceux de cette transaction (cache de [`Store::track_segments`] et de
    /// [`Store::untimed_total`] par publication).
    #[must_use]
    pub fn track_units_generation(&self) -> u64 {
        self.shared.units_generation()
    }

    #[must_use]
    pub fn writer_stats(&self) -> WriterStats {
        self.shared.stats()
    }

    /// Détail validé d'une image (voie de la navigation) ; `None` s'il n'est pas en base.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn frame_row(&self, track: u32, idx: u32) -> Result<Option<Vec<u8>>, StoreError> {
        self.frame_row_on(ReadLane::Nav, track, idx)
    }

    /// Comme [`Store::frame_row`], sur la voie `lane` : les analyses (`TsIndex::frame_at`,
    /// contrôle de syntaxe) lisent par [`ReadLane::Analysis`] et ne prennent jamais le verrou de
    /// la navigation ni celui des requêtes de l'écran.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn frame_row_on(
        &self,
        lane: ReadLane,
        track: u32,
        idx: u32,
    ) -> Result<Option<Vec<u8>>, StoreError> {
        use rusqlite::OptionalExtension;
        self.read(lane, |c| {
            c.prepare_cached("SELECT data FROM frames WHERE track = ?1 AND idx = ?2")?
                .query_row(rusqlite::params![track, idx], |r| r.get(0))
                .optional()
        })
    }

    /// Détail validé des images `range` de la piste `track`, lu d'un bloc sur la voie `lane` : celles
    /// qui se suivent sans trou depuis `range.start`, moins que demandé si la suite n'est pas en base.
    /// `range` borne la mémoire : à l'appelant de la choisir courte.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn frame_rows_on(
        &self,
        lane: ReadLane,
        track: u32,
        range: Range<u32>,
    ) -> Result<Vec<Vec<u8>>, StoreError> {
        self.read(lane, |c| {
            let mut st = c.prepare_cached(
                "SELECT idx, data FROM frames WHERE track = ?1 AND idx >= ?2 AND idx < ?3
                 ORDER BY idx",
            )?;
            let mut rows = st.query(rusqlite::params![track, range.start, range.end])?;
            let mut out = Vec::new();
            for want in range {
                let Some(r) = rows.next()? else { break };
                if r.get::<_, u32>(0)? != want {
                    break;
                }
                out.push(r.get(1)?);
            }
            Ok(out)
        })
    }

    /// PCR du PID `pid` d'offset dans `[from_offset, to_offset]`, par offset croissant.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn pcrs(
        &self,
        pid: u16,
        from_offset: u64,
        to_offset: u64,
    ) -> Result<Vec<PcrRow>, StoreError> {
        self.read(ReadLane::Query, |c| {
            units::pcrs(c, pid, from_offset, to_offset, u32::MAX)
        })
    }

    /// [`Store::pcrs`] sur la voie `lane`, les `limit` premiers.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn pcrs_on(
        &self,
        lane: ReadLane,
        pid: u16,
        offsets: RangeInclusive<u64>,
        limit: u32,
    ) -> Result<Vec<PcrRow>, StoreError> {
        self.read(lane, |c| {
            units::pcrs(c, pid, *offsets.start(), *offsets.end(), limit)
        })
    }

    /// Pistes validées, par PID croissant.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn tracks(&self) -> Result<Vec<TrackRow>, StoreError> {
        self.tracks_on(ReadLane::Query)
    }

    /// [`Store::tracks`] sur la voie `lane`.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn tracks_on(&self, lane: ReadLane) -> Result<Vec<TrackRow>, StoreError> {
        self.read(lane, units::tracks)
    }

    /// Unités du PID telles que `time < to && time + max(min(duration, MAX_UNIT_TICKS), 1) > from`
    /// (sans durée ou de durée nulle : un tick), par instant croissant.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn units_overlapping(&self, pid: u32, from: i64, to: i64) -> Result<Vec<Unit>, StoreError> {
        self.read(ReadLane::Query, |c| {
            units::units_overlapping(c, pid, from, to)
        })
    }

    /// Dernière unité du segment `seg` d'instant `≤ t` dont le paquet de début est à un offset
    /// `≤ max_offset` (`u64::MAX` : sans borne).
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn last_unit_at_or_before(
        &self,
        pid: u32,
        seg: u32,
        t: i64,
        max_offset: u64,
    ) -> Result<Option<Unit>, StoreError> {
        self.read(ReadLane::Query, |c| {
            units::last_unit_at_or_before(c, pid, seg, t, max_offset)
        })
    }

    /// Unités du PID telles que `from <= time < to`, par instant croissant.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn units_starting_in(&self, pid: u32, from: i64, to: i64) -> Result<Vec<Unit>, StoreError> {
        self.read(ReadLane::Query, |c| {
            units::units_starting_in(c, pid, from, to)
        })
    }

    /// Unités validées du PID de rang dans `seqs`, par rang croissant, quel que soit leur
    /// alignement (y compris les unités sans instant, qu'aucune requête temporelle ne rend).
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn units(&self, pid: u32, seqs: Range<u64>) -> Result<Vec<Unit>, StoreError> {
        self.read(ReadLane::Query, |c| {
            units::units_by_seq(c, pid, seqs.start, seqs.end)
        })
    }

    /// [`Store::units`] sur la voie `lane`.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn units_on(
        &self,
        lane: ReadLane,
        pid: u32,
        seqs: Range<u64>,
    ) -> Result<Vec<Unit>, StoreError> {
        self.read(lane, |c| units::units_by_seq(c, pid, seqs.start, seqs.end))
    }

    /// Unités sans instant (`pts33` absent) et non alignées (`pts33` présent, `time` absent) qui
    /// peuvent tomber dans `[from, to)` : de rang strictement compris entre celui de la dernière
    /// unité d'instant `< from` et celui de la première d'instant `≥ to` (début ou fin de la piste
    /// si l'une manque). Spec M2b §5 et C20 : une unité sans instant n'est rendue par aucune
    /// requête temporelle, ce décompte dit qu'elle peut manquer. Seules comptent les unités dont
    /// le paquet de début est dans `offsets` (écart de multiplexage autour de l'image, spec M8-0
    /// §6.3) ; `(i64::MIN, i64::MAX)` : sans recherche des rangs.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn untimed_between(
        &self,
        pid: u32,
        from: i64,
        to: i64,
        offsets: RangeInclusive<u64>,
    ) -> Result<Untimed, StoreError> {
        self.read(ReadLane::Query, |c| {
            units::untimed_between(c, pid, from, to, offsets)
        })
    }

    /// Toutes les unités sans `time` de la piste `pid` (sans instant, non alignées).
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn untimed_total(&self, pid: u32) -> Result<Untimed, StoreError> {
        self.read(ReadLane::Query, |c| {
            units::untimed_between(c, pid, i64::MIN, i64::MAX, 0..=u64::MAX)
        })
    }

    /// Segments validés de la piste `pid` (repère de ses unités, bornes en temps et en
    /// position), par numéro croissant.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn track_segments(&self, pid: u32) -> Result<Vec<TrackSegment>, StoreError> {
        self.read(ReadLane::Query, |c| units::track_segments(c, pid))
    }

    /// Comme [`Store::units_overlapping`], dans le segment `seg` de la piste seulement (fenêtre
    /// `(from, to)` dans le repère de la piste), les `limit` premières par instant.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn units_overlapping_in_seg(
        &self,
        pid: u32,
        seg: u32,
        window: (i64, i64),
        limit: usize,
    ) -> Result<Vec<Unit>, StoreError> {
        self.read(ReadLane::Query, |c| {
            units::units_overlapping_in_seg(c, pid, seg, window, limit)
        })
    }

    /// Comme [`Store::units_starting_in`], dans le segment `seg` de la piste seulement, les
    /// `limit` premières par instant.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn units_starting_in_seg(
        &self,
        pid: u32,
        seg: u32,
        window: (i64, i64),
        limit: usize,
    ) -> Result<Vec<Unit>, StoreError> {
        self.read(ReadLane::Query, |c| {
            units::units_starting_in_seg(c, pid, seg, window, limit)
        })
    }

    /// Puits de messages du rapport pour l'indexation (`message_sink_in(0)`).
    #[must_use]
    pub fn message_sink(self: &Arc<Self>) -> StoreSink {
        self.message_sink_in(0)
    }

    /// Puits de messages du rapport pour l'analyse `run` (0 : indexation) : lots de
    /// [`report::MESSAGE_BATCH`], sourdine selon `StoreOptions::mute_after` par (analyse,
    /// identifiant, PID). Les lots d'une analyse qui n'est plus courante sont jetés par
    /// l'écrivain. À vider par [`StoreSink::flush`] avant de lire le rapport.
    #[must_use]
    pub fn message_sink_in(self: &Arc<Self>, run: RunId) -> StoreSink {
        StoreSink::new(Arc::clone(self), run)
    }

    /// Envoie un lot de messages de l'analyse `run`, et ses verdicts, à l'écrivain.
    pub(crate) fn put_messages(
        &self,
        run: RunId,
        msgs: Vec<Message>,
        verdicts: VerdictBatch,
    ) -> Result<(), StoreError> {
        self.send(Cmd::Messages {
            run,
            msgs,
            verdicts,
        })
    }

    /// Commence une analyse du genre `kind` (réglages `config`, sérialisés par l'appelant ;
    /// `bytes_total` octets à parcourir) et rend son identifiant (croissant à partir de 1). Elle
    /// devient tout de suite l'analyse courante du genre ([`Store::current_run`]). L'écrivain,
    /// dans l'ordre des envois, l'enregistre et supprime l'analyse précédente du même genre
    /// (messages, compteurs et résultats) ; les lots de l'analyse remplacée envoyés ensuite sont
    /// jetés. Ne rend pas la main sur la validation : [`Store::flush`] l'attend.
    ///
    /// # Errors
    /// `Discarded`, `WriterStopped`, `WriterFailed`.
    pub fn begin_run(
        &self,
        kind: RunKind,
        config: String,
        bytes_total: u64,
    ) -> Result<RunId, StoreError> {
        self.begin((kind, None), config, bytes_total)
    }

    /// [`Store::begin_run`] pour une analyse par piste ([`RunKind::Timing`], [`RunKind::Buffers`]) :
    /// elle ne remplace que l'analyse du même genre de la même piste.
    ///
    /// # Errors
    /// Celles de [`Store::begin_run`].
    pub fn begin_track_run(
        &self,
        kind: RunKind,
        track: u32,
        config: String,
        bytes_total: u64,
    ) -> Result<RunId, StoreError> {
        self.begin((kind, Some(track)), config, bytes_total)
    }

    fn begin(&self, key: RunKey, config: String, bytes_total: u64) -> Result<RunId, StoreError> {
        if self.is_discarded() {
            return Err(StoreError::Discarded);
        }
        let run = self.next_run.fetch_add(1, Ordering::SeqCst);
        self.live().begin(key, run);
        self.send(Cmd::BeginRun {
            run,
            key,
            config,
            bytes_total,
        })?;
        Ok(run)
    }

    /// Analyse courante du genre `kind` (la dernière commencée), avant même sa validation.
    #[must_use]
    pub fn current_run(&self, kind: RunKind) -> Option<RunId> {
        self.live().current((kind, None))
    }

    /// Analyse courante du genre `kind` pour la piste `track` ([`Store::begin_track_run`]).
    #[must_use]
    pub fn current_track_run(&self, kind: RunKind, track: u32) -> Option<RunId> {
        self.live().current((kind, Some(track)))
    }

    /// Analyses courantes de toutes les pistes, tous genres par piste confondus.
    #[must_use]
    pub fn current_track_runs(&self) -> Vec<RunId> {
        self.live().of_tracks()
    }

    fn live(&self) -> MutexGuard<'_, LiveRuns> {
        self.current_runs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Octets parcourus par l'analyse `run` (sans effet si elle a été remplacée).
    ///
    /// # Errors
    /// `Discarded`, `WriterStopped`, `WriterFailed`.
    pub fn set_run_progress(&self, run: RunId, bytes_done: u64) -> Result<(), StoreError> {
        self.send(Cmd::RunProgress { run, bytes_done })
    }

    /// Fin de l'analyse `run` : `Complete`, ou `Cancelled`/`Failed` pour une passe interrompue
    /// (résultats partiels gardés). Sans effet si elle a été remplacée.
    ///
    /// # Errors
    /// `Discarded`, `WriterStopped`, `WriterFailed`.
    pub fn end_run(&self, run: RunId, status: RunStatus) -> Result<(), StoreError> {
        self.send(Cmd::EndRun { run, status })
    }

    /// Supprime tout ce que l'analyse `run` a écrit : le fichier lu n'est plus celui de l'index. Elle reste
    /// l'analyse courante, à clore par [`Store::end_run`].
    ///
    /// # Errors
    /// `Discarded`, `WriterStopped`, `WriterFailed`.
    pub fn void_run(&self, run: RunId) -> Result<(), StoreError> {
        self.send(Cmd::VoidRun(run))
    }

    /// Dernière analyse validée du genre `kind` (connexion « requêtes »).
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn run_info(&self, kind: RunKind) -> Result<Option<RunInfo>, StoreError> {
        self.run_info_on(ReadLane::Query, kind)
    }

    /// [`Store::run_info`] sur la voie `lane` (le suivi d'une passe de fond lit par
    /// [`ReadLane::Analysis`], jamais derrière une requête de l'écran).
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn run_info_on(
        &self,
        lane: ReadLane,
        kind: RunKind,
    ) -> Result<Option<RunInfo>, StoreError> {
        self.read(lane, |c| runs::info(c, (kind, None)))
    }

    /// Dernière analyse validée du genre `kind` pour la piste `track`, sur la voie `lane`.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn track_run_info_on(
        &self,
        lane: ReadLane,
        kind: RunKind,
        track: u32,
    ) -> Result<Option<RunInfo>, StoreError> {
        self.read(lane, |c| runs::info(c, (kind, Some(track))))
    }

    /// Résultats d'une piste de l'analyse `run` (voir [`CurveBatch`]) ; une ligne de même clé est
    /// remplacée. Jetés par l'écrivain si `run` n'est plus l'analyse courante de cette piste.
    ///
    /// # Errors
    /// `Discarded`, `WriterStopped`, `WriterFailed`.
    pub fn put_curves(&self, run: RunId, b: CurveBatch) -> Result<(), StoreError> {
        for batch in b.split() {
            self.send(Cmd::Curves { run, batch })?;
        }
        Ok(())
    }

    /// Retire du rapport, le temps de l'analyse `run`, les messages d'indexation `id` du PID `pid` des
    /// images `ranges` (rangs de décodage, dernier compris) : `run` dit déjà ce qu'ils disent. Compteurs,
    /// groupes, recherche et exports ne les ont plus ; ils reviennent quand une autre analyse remplace
    /// `run`. Sans effet si `run` n'est plus courante.
    ///
    /// # Errors
    /// `Discarded`, `WriterStopped`, `WriterFailed`.
    pub fn mask_messages(
        &self,
        run: RunId,
        id: &'static str,
        pid: u16,
        ranges: Vec<(u32, u32)>,
    ) -> Result<(), StoreError> {
        if ranges.is_empty() {
            return Ok(());
        }
        self.send(Cmd::Mask {
            run,
            id,
            pid,
            ranges,
        })
    }

    /// Courbe `id` de la piste sur la fenêtre `[from, to)` de l'axe, en `points` points au plus
    /// ([`crate::MAX_CURVE_POINTS`]) qui la couvrent sans trou : un pic d'une seule image n'est jamais perdu.
    /// Un point sans image est marqué ([`CurveSlice::is_empty`]) ; aucun point s'il n'y a rien près de
    /// la fenêtre. Les points sont alignés sur des tranches de 100 ms au moins : ceux des bords peuvent
    /// en déborder.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn curve(
        &self,
        run: RunId,
        track: u32,
        id: CurveId,
        from: AxisTime,
        to: AxisTime,
        points: u32,
    ) -> Result<Vec<CurveSlice>, StoreError> {
        self.read(ReadLane::Query, |c| {
            curves::curve(c, run, track, id, (from.0, to.0), points, false)
        })
    }

    /// Comme [`Store::curve`], pour une analyse pas finie ou arrêtée : lit les tranches de 100 ms, les seules
    /// écrites au fil de l'eau jusqu'à [`Store::curve_end`].
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn curve_live(
        &self,
        run: RunId,
        track: u32,
        id: CurveId,
        (from, to): (AxisTime, AxisTime),
        points: u32,
    ) -> Result<Vec<CurveSlice>, StoreError> {
        self.read(ReadLane::Query, |c| {
            curves::curve(c, run, track, id, (from.0, to.0), points, true)
        })
    }

    /// Fin des tranches écrites de la courbe `id`, au bloc près ; `None` : aucune.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn curve_end(
        &self,
        run: RunId,
        track: u32,
        id: CurveId,
    ) -> Result<Option<AxisTime>, StoreError> {
        self.curve_end_on(ReadLane::Query, run, track, id)
    }

    /// [`Store::curve_end`] sur la voie `lane`.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn curve_end_on(
        &self,
        lane: ReadLane,
        run: RunId,
        track: u32,
        id: CurveId,
    ) -> Result<Option<AxisTime>, StoreError> {
        self.read(lane, |c| Ok(curves::end(c, run, track, id)?.map(AxisTime)))
    }

    /// Courbes de la piste qui ont déjà des tranches écrites, analyse finie ou non.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn curve_ids(&self, run: RunId, track: u32) -> Result<Vec<CurveId>, StoreError> {
        self.curve_ids_on(ReadLane::Query, run, track)
    }

    /// [`Store::curve_ids`] sur la voie `lane`.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn curve_ids_on(
        &self,
        lane: ReadLane,
        run: RunId,
        track: u32,
    ) -> Result<Vec<CurveId>, StoreError> {
        self.read(lane, |c| curves::ids(c, run, track))
    }

    /// Donne à `each`, dans l'ordre, les tranches de 100 ms non vides de la courbe `id` qui touchent la
    /// fenêtre `[from, to)` de l'axe. Rien n'est gardé : 24 h ne coûtent que du temps.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn curve_scan(
        &self,
        run: RunId,
        track: u32,
        id: CurveId,
        (from, to): (AxisTime, AxisTime),
        each: &mut dyn FnMut(&CurveSlice),
    ) -> Result<(), StoreError> {
        self.read(ReadLane::Query, |c| {
            curves::scan(c, (run, track, id), (from.0, to.0), each)
        })
    }

    /// Chiffres clés de chaque courbe de la piste, ou la raison de son absence.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn curve_infos(&self, run: RunId, track: u32) -> Result<Vec<CurveInfoRow>, StoreError> {
        self.curve_infos_on(ReadLane::Query, run, track)
    }

    /// [`Store::curve_infos`] sur la voie `lane`.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn curve_infos_on(
        &self,
        lane: ReadLane,
        run: RunId,
        track: u32,
    ) -> Result<Vec<CurveInfoRow>, StoreError> {
        self.read(lane, |c| curves::infos(c, run, track))
    }

    /// Tronçons de l'axe de la piste, dans l'ordre (65 536 au plus pour une analyse de timing).
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn curve_segments(
        &self,
        run: RunId,
        track: u32,
    ) -> Result<Vec<CurveSegmentRow>, StoreError> {
        self.curve_segments_on(ReadLane::Query, run, track)
    }

    /// [`Store::curve_segments`] sur la voie `lane`.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn curve_segments_on(
        &self,
        lane: ReadLane,
        run: RunId,
        track: u32,
    ) -> Result<Vec<CurveSegmentRow>, StoreError> {
        self.read(lane, |c| curves::segments(c, run, track))
    }

    /// Dernier point de reprise de la piste à `at` ou avant ; `None` : repartir du début.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn curve_checkpoint(
        &self,
        run: RunId,
        track: u32,
        at: AxisTime,
    ) -> Result<Option<CurveCheckpoint>, StoreError> {
        self.curve_checkpoint_on(ReadLane::Query, run, track, at)
    }

    /// [`Store::curve_checkpoint`] sur la voie `lane`.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn curve_checkpoint_on(
        &self,
        lane: ReadLane,
        run: RunId,
        track: u32,
        at: AxisTime,
    ) -> Result<Option<CurveCheckpoint>, StoreError> {
        self.read(lane, |c| curves::checkpoint(c, run, track, at.0))
    }

    /// Références de l'analyse de timing `run` de la piste ; `None` : pas encore connues.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn timing_info(&self, run: RunId, track: u32) -> Result<Option<TimingInfoRow>, StoreError> {
        self.timing_info_on(ReadLane::Query, run, track)
    }

    /// [`Store::timing_info`] sur la voie `lane`.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn timing_info_on(
        &self,
        lane: ReadLane,
        run: RunId,
        track: u32,
    ) -> Result<Option<TimingInfoRow>, StoreError> {
        self.read(lane, |c| curves::timing(c, run, track))
    }

    /// Épisodes de la piste, par ordre d'ouverture.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn episodes(&self, run: RunId, track: u32) -> Result<Vec<EpisodeRow>, StoreError> {
        self.episodes_on(ReadLane::Query, run, track)
    }

    /// [`Store::episodes`] sur la voie `lane`.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn episodes_on(
        &self,
        lane: ReadLane,
        run: RunId,
        track: u32,
    ) -> Result<Vec<EpisodeRow>, StoreError> {
        self.read(lane, |c| curves::episodes(c, run, track))
    }

    /// Bilan des règles de la piste, et images qu'elles n'ont pas jugées. Une règle absente des deux
    /// était sans objet.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn rule_results(
        &self,
        run: RunId,
        track: u32,
    ) -> Result<(Vec<RuleResultRow>, Vec<RuleUnjudgedRow>), StoreError> {
        self.rule_results_on(ReadLane::Query, run, track)
    }

    /// [`Store::rule_results`] sur la voie `lane`.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn rule_results_on(
        &self,
        lane: ReadLane,
        run: RunId,
        track: u32,
    ) -> Result<(Vec<RuleResultRow>, Vec<RuleUnjudgedRow>), StoreError> {
        self.read(lane, |c| curves::rules(c, run, track))
    }

    /// Résultats TR 101 290 de l'analyse `run` (voir [`TrBatch`] : états et résumés remplacent,
    /// histogramme cumulé, informations PCR remplacent la tranche), en lots de
    /// [`MAX_BATCH_ROWS`] lignes au plus. Jetés par l'écrivain si `run` n'est plus l'analyse
    /// courante de son genre.
    ///
    /// # Errors
    /// `Discarded`, `WriterStopped`, `WriterFailed`.
    pub fn put_tr(&self, run: RunId, b: TrBatch) -> Result<(), StoreError> {
        if self.is_discarded() {
            return Err(StoreError::Discarded);
        }
        for batch in split_tr(b, MAX_BATCH_ROWS) {
            self.send(Cmd::Tr { run, batch })?;
        }
        Ok(())
    }

    /// Débits de l'analyse `run` (voir [`BrBatch`] : tranches cumulées, totaux et base de temps
    /// remplacés), en lots de [`MAX_BATCH_ROWS`] lignes au plus. Jetés par l'écrivain si `run`
    /// n'est plus l'analyse courante de son genre.
    ///
    /// # Errors
    /// `Discarded`, `WriterStopped`, `WriterFailed`.
    pub fn put_bitrate(&self, run: RunId, b: BrBatch) -> Result<(), StoreError> {
        if self.is_discarded() {
            return Err(StoreError::Discarded);
        }
        for batch in split_br(b, MAX_BATCH_ROWS) {
            self.send(Cmd::Bitrate { run, batch })?;
        }
        Ok(())
    }

    /// États validés de l'analyse `run`, par (indicateur, PID, programme) croissants, « aucun »
    /// en tête (connexion « requêtes »).
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn tr_states(&self, run: RunId) -> Result<Vec<TrStateRow>, StoreError> {
        self.tr_states_on(ReadLane::Query, run)
    }

    /// [`Store::tr_states`] sur la voie `lane` (export d'une vue : [`ReadLane::Analysis`]).
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn tr_states_on(&self, lane: ReadLane, run: RunId) -> Result<Vec<TrStateRow>, StoreError> {
        self.read(lane, |c| tr::states(c, run))
    }

    /// Résumés validés de l'analyse `run` pour les PID `pids` (vide : tous, « aucun PID »
    /// compris), par (indicateur, PID) croissants.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn tr_summary(&self, run: RunId, pids: &[u16]) -> Result<Vec<TrSummaryRow>, StoreError> {
        self.tr_summary_on(ReadLane::Query, run, pids)
    }

    /// [`Store::tr_summary`] sur la voie `lane` (export d'une vue : [`ReadLane::Analysis`]).
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn tr_summary_on(
        &self,
        lane: ReadLane,
        run: RunId,
        pids: &[u16],
    ) -> Result<Vec<TrSummaryRow>, StoreError> {
        self.read(lane, |c| tr::summary(c, run, pids))
    }

    /// Histogramme des occurrences de `ind` sur le PID `pid` (`None` : tous les PID), ramené à
    /// `min(points, HIST_BUCKETS)` sommes de tranches contiguës (`points` nul : vide).
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn tr_histogram(
        &self,
        run: RunId,
        ind: Indicator,
        pid: Option<u16>,
        points: u32,
    ) -> Result<Vec<u64>, StoreError> {
        let pids: Vec<u16> = pid.into_iter().collect();
        self.tr_histogram_of(run, ind, &pids, points)
    }

    /// Histogramme des occurrences de `ind` sur les PID `pids` réunis, en une seule lecture
    /// (vide : tous les PID), ramené comme [`Store::tr_histogram`].
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn tr_histogram_of(
        &self,
        run: RunId,
        ind: Indicator,
        pids: &[u16],
        points: u32,
    ) -> Result<Vec<u64>, StoreError> {
        self.read(ReadLane::Query, |c| {
            tr::histogram(c, run, ind, pids, points)
        })
    }

    /// Informations PCR du PID, de sa première à sa dernière tranche, ramenées à `points`
    /// groupes contigus au plus (plafonné à [`MAX_PCR_POINTS`](crate::MAX_PCR_POINTS) ; un groupe
    /// sans tranche n'a pas de ligne).
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn pcr_info(
        &self,
        run: RunId,
        pid: u16,
        points: u32,
    ) -> Result<Vec<PcrInfoRow>, StoreError> {
        self.read(ReadLane::Query, |c| tr::pcr_info(c, run, pid, points))
    }

    /// Débits de l'analyse `run` : parts en paquets, débit du multiplex et débit moyen de chaque
    /// PID (`None` sans base de temps), extrêmes sur une fenêtre glissante de `window_slices`
    /// tranches de 100 ms (au moins 1), calculés à la requête.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn bitrate_stats(
        &self,
        run: RunId,
        window_slices: u32,
    ) -> Result<BitrateStats, StoreError> {
        self.bitrate_stats_on(ReadLane::Query, run, window_slices)
    }

    /// [`Store::bitrate_stats`] sur la voie `lane` (export d'une vue : [`ReadLane::Analysis`]).
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn bitrate_stats_on(
        &self,
        lane: ReadLane,
        run: RunId,
        window_slices: u32,
    ) -> Result<BitrateStats, StoreError> {
        self.read(lane, |c| bitrate::stats(c, run, window_slices))
    }

    /// Série du graphe de l'analyse `run` pour les PID `pids` (vide : tous), ramenée à `points`
    /// groupes de tranches contiguës au plus (voir [`SeriesPoint`]), `points` étant plafonné à
    /// [`MAX_SERIES_POINTS`](crate::MAX_SERIES_POINTS).
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn bitrate_series(
        &self,
        run: RunId,
        pids: &[u16],
        points: u32,
    ) -> Result<Vec<SeriesPoint>, StoreError> {
        self.read(ReadLane::Query, |c| bitrate::series(c, run, pids, points))
    }

    /// Expression FTS5 du filtre ; `SearchUnavailable` si un texte est cherché sans rendu.
    fn fts(&self, f: &MessageFilter) -> Result<Option<String>, StoreError> {
        match f.text.as_deref().and_then(search::fts_query) {
            Some(_) if !self.searchable.load(Ordering::SeqCst) => {
                Err(StoreError::SearchUnavailable)
            }
            q => Ok(q),
        }
    }

    /// Page de `limit` messages au plus à partir de `from` (curseur sur `seq`), par `seq`
    /// croissant ; `End` et `Before` rendent les messages les plus proches du curseur.
    ///
    /// # Errors
    /// `SearchUnavailable` (texte cherché sans rendu), `Discarded`, `Sqlite`.
    pub fn messages(
        &self,
        f: &MessageFilter,
        from: PageFrom,
        limit: u32,
    ) -> Result<Vec<StoredMessage>, StoreError> {
        self.messages_on(ReadLane::Query, f, from, limit)
    }

    /// [`Store::messages`] sur la voie `lane` (parcours d'une tâche de fond, export du rapport :
    /// [`ReadLane::Analysis`], pour ne pas tenir la voie des requêtes de l'écran).
    ///
    /// # Errors
    /// `SearchUnavailable`, `Discarded`, `Sqlite`.
    pub fn messages_on(
        &self,
        lane: ReadLane,
        f: &MessageFilter,
        from: PageFrom,
        limit: u32,
    ) -> Result<Vec<StoredMessage>, StoreError> {
        let fts = self.fts(f)?;
        self.read(lane, |c| {
            report::messages(c, f, fts.as_deref(), from, limit)
        })
    }

    /// `limit` messages au plus à partir de la ligne `row` du filtre (0 = premier) : position
    /// d'une barre de défilement.
    ///
    /// # Errors
    /// `SearchUnavailable`, `Discarded`, `Sqlite`.
    pub fn messages_at(
        &self,
        f: &MessageFilter,
        row: u64,
        limit: u32,
    ) -> Result<Vec<StoredMessage>, StoreError> {
        let fts = self.fts(f)?;
        self.read(ReadLane::Query, |c| {
            report::messages_at(c, f, fts.as_deref(), row, limit)
        })
    }

    /// Page de `limit` messages au plus à partir de `at` (comme [`Store::messages`] ou
    /// [`Store::messages_at`]) et compteurs sous `f` ([`Store::message_counts`]), lus dans une
    /// même transaction de lecture : la page et le total s'accordent.
    ///
    /// # Errors
    /// `SearchUnavailable`, `Discarded`, `Sqlite`.
    pub fn page_with_counts(
        &self,
        f: &MessageFilter,
        at: PageAt,
        limit: u32,
    ) -> Result<(Vec<StoredMessage>, MessageCounts), StoreError> {
        let fts = self.fts(f)?;
        self.read(ReadLane::Query, |c| {
            let tx = c.unchecked_transaction()?;
            let rows = match at {
                PageAt::Cursor(from) => report::messages(&tx, f, fts.as_deref(), from, limit)?,
                PageAt::Row(row) => report::messages_at(&tx, f, fts.as_deref(), row, limit)?,
            };
            let counts = report::counts(&tx, f, fts.as_deref())?;
            tx.commit()?;
            Ok((rows, counts))
        })
    }

    /// `seq` de la ligne `row` (0 = première) sous `f` ; `None` au-delà de la dernière.
    ///
    /// # Errors
    /// `SearchUnavailable`, `Discarded`, `Sqlite`.
    pub fn seq_at_row(&self, f: &MessageFilter, row: u64) -> Result<Option<u64>, StoreError> {
        let fts = self.fts(f)?;
        self.read(ReadLane::Query, |c| {
            report::seq_at_row(c, f, fts.as_deref(), row)
        })
    }

    /// Messages rattachés à l'image `decode_idx` du PID `pid` (`None` : ES brut), par `seq`,
    /// `limit` au plus.
    ///
    /// # Errors
    /// `SearchUnavailable`, `Discarded`, `Sqlite`.
    pub fn messages_of_frame(
        &self,
        f: &MessageFilter,
        pid: Option<u16>,
        decode_idx: u32,
        limit: u32,
    ) -> Result<Vec<StoredMessage>, StoreError> {
        let scope = report::FrameScope {
            decode_idx,
            pid,
            ..report::FrameScope::default()
        };
        self.messages_in_frame(f, &scope, limit)
    }

    /// Messages de l'image `scope` sous `f` (voir [`report::FrameScope`] : rattachés à l'image,
    /// ou situés par leur position dans l'image), par `seq`, `limit` au plus.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn messages_in_frame(
        &self,
        f: &MessageFilter,
        scope: &report::FrameScope,
        limit: u32,
    ) -> Result<Vec<StoredMessage>, StoreError> {
        let fts = self.fts(f)?;
        self.read(ReadLane::Query, |c| {
            report::messages_of_frame(c, f, fts.as_deref(), scope, limit)
        })
    }

    /// Erreurs et avertissements des analyses courantes situés dans une zone du fichier
    /// (segment d'une variante) : messages sans image dont la position est dans `offsets`, et
    /// messages rattachés à une image de rang de décodage dans `frames`.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn span_counts(
        &self,
        lane: ReadLane,
        offsets: std::ops::Range<u64>,
        frames: Option<std::ops::Range<u32>>,
    ) -> Result<(u64, u64), StoreError> {
        self.read(lane, move |c| {
            report::span_counts(c, &offsets, frames.as_ref())
        })
    }

    /// Message de `seq` donné.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn message(&self, seq: u64) -> Result<Option<StoredMessage>, StoreError> {
        self.message_on(ReadLane::Query, seq)
    }

    /// [`Store::message`] sur la voie `lane`.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn message_on(
        &self,
        lane: ReadLane,
        seq: u64,
    ) -> Result<Option<StoredMessage>, StoreError> {
        self.read(lane, |c| report::message(c, seq))
    }

    /// Erreurs et avertissements enregistrés sous `f` (analyses de `f.runs`), par couple
    /// `(pid, program)` (`None` : sans PID ou sans programme) ; lu dans `message_counts` tenue par
    /// l'écrivain, sans parcours des messages. La recherche plein texte de `f` est ignorée.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn message_counts_by_node(&self, f: &MessageFilter) -> Result<Vec<NodeCounts>, StoreError> {
        self.message_counts_by_node_on(ReadLane::Query, f)
    }

    /// [`Store::message_counts_by_node`] sur la voie `lane` (export d'une vue :
    /// [`ReadLane::Analysis`]).
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn message_counts_by_node_on(
        &self,
        lane: ReadLane,
        f: &MessageFilter,
    ) -> Result<Vec<NodeCounts>, StoreError> {
        self.read(lane, |c| report::counts_by_node(c, f))
    }

    /// Erreurs et avertissements enregistrés sous `f`, par piste MP4 (`track_ID` du paramètre
    /// `track` d'un message de la famille `Mp4`) ; lu dans `message_counts` par sa colonne
    /// `track` (F3 de M8b), sans parcours des messages ni de leurs paramètres. La recherche plein
    /// texte de `f` est ignorée.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn message_counts_by_track(
        &self,
        f: &MessageFilter,
    ) -> Result<Vec<TrackCounts>, StoreError> {
        self.read(ReadLane::Query, |c| report::counts_by_track(c, f))
    }

    /// Pire gravité et 1er message de la famille `family` dans chaque plage de positions de
    /// `ranges` (dans l'ordre), analyses courantes : LED des boîtes d'un MP4 (voir
    /// [`crate::report::RangeMark`]), sans plafond de positions.
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn range_marks(
        &self,
        lane: ReadLane,
        ranges: Vec<std::ops::Range<u64>>,
        family: ma_core::Family,
    ) -> Result<Vec<Option<crate::report::RangeMark>>, StoreError> {
        self.read(lane, move |c| report::range_marks(c, &ranges, family))
    }

    /// Positions distinctes des messages de la famille `family` dans `range`, croissantes, au
    /// plus `limit`, analyses courantes (boîtes que vise un message, recherche d'un MP4).
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn mark_offsets(
        &self,
        lane: ReadLane,
        range: std::ops::Range<u64>,
        family: ma_core::Family,
        limit: u32,
    ) -> Result<Vec<u64>, StoreError> {
        self.read(lane, move |c| {
            report::mark_offsets(c, &range, family, limit)
        })
    }

    /// Compteurs du rapport sous le filtre (voir [`MessageCounts`]).
    ///
    /// # Errors
    /// `SearchUnavailable`, `Discarded`, `Sqlite`.
    pub fn message_counts(&self, f: &MessageFilter) -> Result<MessageCounts, StoreError> {
        self.message_counts_on(ReadLane::Query, f)
    }

    /// [`Store::message_counts`] sur la voie `lane` (suivi d'une passe de fond :
    /// [`ReadLane::Analysis`]).
    ///
    /// # Errors
    /// `SearchUnavailable`, `Discarded`, `Sqlite`.
    pub fn message_counts_on(
        &self,
        lane: ReadLane,
        f: &MessageFilter,
    ) -> Result<MessageCounts, StoreError> {
        let fts = self.fts(f)?;
        self.read(lane, |c| report::counts(c, f, fts.as_deref()))
    }

    /// Groupes `(id, pid)` sous le filtre, par `first_seq` croissant (RPT.GROUP.01).
    ///
    /// # Errors
    /// `SearchUnavailable`, `Discarded`, `Sqlite`.
    pub fn message_groups(&self, f: &MessageFilter) -> Result<Vec<MessageGroup>, StoreError> {
        let fts = self.fts(f)?;
        self.read(ReadLane::Query, |c| {
            report::groups(c, f, fts.as_deref(), None)
        })
    }

    /// Comme [`Store::message_groups`], les `limit` premiers seulement ; le plafond est appliqué
    /// par la requête (temps et mémoire bornés par `limit`, pas par le nombre de clés).
    ///
    /// # Errors
    /// `SearchUnavailable`, `Discarded`, `Sqlite`.
    pub fn message_groups_first(
        &self,
        f: &MessageFilter,
        limit: u32,
    ) -> Result<Vec<MessageGroup>, StoreError> {
        self.message_groups_first_on(ReadLane::Query, f, limit)
    }

    /// [`Store::message_groups_first`] sur la voie `lane`.
    ///
    /// # Errors
    /// `SearchUnavailable`, `Discarded`, `Sqlite`.
    pub fn message_groups_first_on(
        &self,
        lane: ReadLane,
        f: &MessageFilter,
        limit: u32,
    ) -> Result<Vec<MessageGroup>, StoreError> {
        let fts = self.fts(f)?;
        self.read(lane, |c| report::groups(c, f, fts.as_deref(), Some(limit)))
    }

    /// Change de rendu (changement de langue) : l'index de la recherche est reconstruit pour
    /// tous les messages enregistrés, puis les suivants sont rendus par `renderer`. Rend la main
    /// une fois l'index validé (tout ce qui a été envoyé avant l'est aussi).
    ///
    /// Durée **proportionnelle au nombre de messages enregistrés** (une seule transaction de
    /// l'écrivain ; ordre de grandeur mesuré par `report_bench`, `rebuild_ms`) : appel bloquant,
    /// à ne **jamais** faire depuis le fil d'interface. Pendant la reconstruction, l'écrivain
    /// n'écrit rien d'autre : l'indexation qui envoie des images, unités ou messages attend
    /// (file bornée pleine). Les lectures (navigation, pages du rapport) n'attendent pas.
    ///
    /// # Errors
    /// `Discarded`, `WriterStopped`, `WriterFailed`.
    pub fn rebuild_search(&self, renderer: Arc<dyn TextRenderer>) -> Result<(), StoreError> {
        let (reply, done) = mpsc::channel();
        self.send(Cmd::RebuildSearch(renderer, reply))?;
        done.recv().map_err(|_| self.writer_error())?;
        self.searchable.store(true, Ordering::SeqCst);
        Ok(())
    }

    /// Supprime tout de suite la base, `-wal` et `-shm` ; toute opération suivante rend
    /// `Err(Discarded)`. La requête en cours sur chaque voie de lecture (navigation comprise) est
    /// interrompue (elle rend `Err(Discarded)`) ; l'écrivain est réveillé et s'arrête sans être
    /// attendu. Idempotent.
    pub fn discard(&self) {
        self.discarded.store(true, Ordering::SeqCst);
        self.shared.stop();
        drop(
            self.tx
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take(),
        );
        // Interrompt les requêtes en cours avant de prendre le moindre verrou de lecture : une
        // requête longue rend `Discarded` et libère sa voie.
        for lane in &self.lanes {
            lane.interrupt.interrupt();
        }
        // Ferme les connexions de lecture d'abord (leurs fichiers sont alors libres), puis supprime.
        for lane in &self.lanes {
            lane.close();
        }
        let failures = remove_files(&self.path);
        self.remove_failures.fetch_add(failures, Ordering::SeqCst);
        self.workspace.forget_base(&self.path);
    }

    /// Nombre de suppressions de fichiers en échec lors de `discard` (jamais avalées).
    #[must_use]
    pub fn remove_failures(&self) -> usize {
        self.remove_failures.load(Ordering::SeqCst)
    }

    /// Vrai si la base a été supprimée.
    #[must_use]
    pub fn is_discarded(&self) -> bool {
        self.discarded.load(Ordering::SeqCst)
    }

    /// Tests : exécute `f` sur la connexion d'écriture, dans la transaction de l'écrivain.
    #[cfg(test)]
    fn inspect<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Connection) -> T + Send + 'static,
    ) -> Result<T, StoreError> {
        let (out, back) = mpsc::channel();
        self.send(Cmd::Inspect(Box::new(move |c| {
            let _ = out.send(f(c));
        })))?;
        back.recv().map_err(|_| self.writer_error())
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        self.discard();
    }
}

#[cfg(test)]
mod tests {
    use ma_core::MessageSink;
    use rusqlite::types::Value;

    use super::*;

    #[test]
    fn schema_and_writer_settings() {
        let w = Arc::new(Workspace::temporary().unwrap());
        let s = w.create_store(StoreOptions::default()).unwrap();
        let (version, mode, sync, cache) = s
            .inspect(|c| {
                let q = |sql: &str| c.query_row(sql, [], |r| r.get::<_, Value>(0));
                (
                    q("SELECT value FROM meta WHERE key='schema_version'").unwrap(),
                    q("PRAGMA journal_mode").unwrap(),
                    q("PRAGMA synchronous").unwrap(),
                    q("PRAGMA cache_size").unwrap(),
                )
            })
            .unwrap();
        assert_eq!(version, Value::Text("33".into()));
        assert_eq!(schema::SCHEMA_VERSION, "33");
        assert_eq!(mode, Value::Text("wal".into()));
        assert_eq!(sync, Value::Integer(0));
        assert_eq!(cache, Value::Integer(-16 * 1024));
        let nav = s.read(ReadLane::Nav, |c| {
            c.query_row("PRAGMA cache_size", [], |r| r.get::<_, i64>(0))
        });
        assert_eq!(nav.unwrap(), -4 * 1024);
        let query_only = s.read(ReadLane::Query, |c| {
            c.query_row("PRAGMA query_only", [], |r| r.get::<_, i64>(0))
        });
        assert_eq!(query_only.unwrap(), 1);
        let tables = s
            .read(ReadLane::Query, |c| {
                c.prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")?
                    .query_map([], |r| r.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()
            })
            .unwrap();
        let tables: Vec<&str> = tables
            .iter()
            .map(String::as_str)
            .filter(|t| !t.starts_with("messages_fts_"))
            .collect();
        assert_eq!(
            tables,
            [
                "br_slice_pos",
                "br_slices",
                "br_timing",
                "br_totals",
                "curve_checkpoints",
                "curve_info",
                "curve_segments",
                "curves",
                "episodes",
                "events",
                "frames",
                "masked_messages",
                "measured",
                "message_counts",
                "message_marks",
                "messages",
                "messages_fts",
                "meta",
                "param_sets",
                "pcrs",
                "rule_results",
                "rule_unjudged",
                "runs",
                "timing_info",
                "tr_hist",
                "tr_pcr_info",
                "tr_states",
                "tr_summary",
                "track_segments",
                "tracks",
                "units",
                "unjudged",
                "verdicts"
            ]
        );
    }

    const MARKED: ma_core::MsgDef = ma_core::MsgDef {
        id: "marked",
        params: &[],
    };

    fn marked() -> Message {
        Message::new(&MARKED, Severity::Error, Family::Tr101290, "p1")
    }

    /// Marques `(k, seq)` de `run`, lues par la connexion de lecture.
    fn marks(s: &Store, run: RunId) -> Vec<(u64, u64)> {
        s.read(ReadLane::Query, |c| {
            c.prepare("SELECT k, seq FROM message_marks WHERE run = ?1 ORDER BY k")?
                .query_map([run], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect()
        })
        .unwrap()
    }

    #[test]
    fn marks_are_written_every_4096_messages() {
        let w = Arc::new(Workspace::temporary().unwrap());
        let s = w
            .create_store(StoreOptions {
                mute_after: None,
                ..StoreOptions::default()
            })
            .unwrap();
        let mut sink = s.message_sink();
        for _ in 0..10_000 {
            sink.push(marked());
        }
        sink.flush().unwrap();
        // `seq` part de 0 : les messages de rang 0, 4 096 et 8 192 sont les 1er, 4 097e et 8 193e.
        assert_eq!(marks(&s, 0), [(0, 0), (1, 4_096), (2, 8_192)]);
    }

    #[test]
    fn marks_count_stored_messages_only() {
        let w = Arc::new(Workspace::temporary().unwrap());
        let s = w
            .create_store(StoreOptions {
                mute_after: Some(5_000),
                ..StoreOptions::default()
            })
            .unwrap();
        let mut sink = s.message_sink();
        for _ in 0..8_000 {
            sink.push(marked());
        }
        sink.flush().unwrap();
        assert_eq!(marks(&s, 0), [(0, 0), (1, 4_096)]);
    }

    #[test]
    fn marks_follow_a_replaced_run() {
        let w = Arc::new(Workspace::temporary().unwrap());
        let s = w
            .create_store(StoreOptions {
                mute_after: None,
                ..StoreOptions::default()
            })
            .unwrap();
        let tr1 = s.begin_run(RunKind::Tr, String::new(), 0).unwrap();
        let mut sink = s.message_sink_in(tr1);
        for _ in 0..5_000 {
            sink.push(marked());
        }
        sink.flush().unwrap();
        assert_eq!(marks(&s, tr1).len(), 2);
        let tr2 = s.begin_run(RunKind::Tr, String::new(), 0).unwrap();
        let mut sink = s.message_sink_in(tr2);
        for _ in 0..100 {
            sink.push(marked());
        }
        sink.flush().unwrap();
        assert_eq!(marks(&s, tr1), []);
        // La nouvelle analyse recompte depuis 0.
        assert_eq!(marks(&s, tr2).len(), 1);
    }

    /// L'ancienne analyse encore en base pendant la relance (lignes de `runs` et de
    /// `message_counts` des deux) : `Current` ne cite que la plus récente de chaque genre.
    #[test]
    fn groups_and_counts_follow_current_runs() {
        let w = Arc::new(Workspace::temporary().unwrap());
        let s = w.create_store(StoreOptions::default()).unwrap();
        s.inspect(|c| {
            for (run, errors) in [(1, 10), (2, 4)] {
                c.execute(
                    "INSERT INTO runs(run, kind, config, status, bytes_done, bytes_total)
                     VALUES (?1, 0, '', 0, 0, 0)",
                    [run],
                )
                .unwrap();
                c.execute(
                    "INSERT INTO message_counts(run, id, pid, program, severity, family,
                     sub_family, stored, total, first_seq, first_occ)
                     VALUES (?1, ?2, -1, -1, 0, 4, 'p1', ?3, ?3, NULL, ?1)",
                    rusqlite::params![run, format!("tr-run-{run}"), errors],
                )
                .unwrap();
            }
        })
        .unwrap();
        // `inspect` rend la main avant la validation de la transaction.
        s.flush().unwrap();
        let current = MessageFilter::default();
        assert_eq!(s.message_counts(&current).unwrap().errors, 4);
        let groups = s.message_groups(&current).unwrap();
        assert_eq!(
            groups.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(),
            ["tr-run-2"]
        );
        let nodes = s.message_counts_by_node(&current).unwrap();
        assert_eq!(nodes.iter().map(|n| n.errors).sum::<u64>(), 4);
        let all = MessageFilter {
            runs: crate::RunScope::All,
            ..MessageFilter::default()
        };
        assert_eq!(s.message_counts(&all).unwrap().errors, 14);
        assert_eq!(s.message_groups(&all).unwrap().len(), 2);
    }

    /// Fichier déjà au chemin de la nouvelle base (ici d'un schéma antérieur) : jamais repris ni
    /// touché, quelle que soit sa version.
    #[test]
    fn old_schema_refused() {
        let w = Arc::new(Workspace::temporary().unwrap());
        let path = w.dir().join("ancienne.sqlite");
        let old = Connection::open(&path).unwrap();
        schema::create(&old).unwrap();
        old.execute(
            "UPDATE meta SET value = '25' WHERE key = 'schema_version'",
            [],
        )
        .unwrap();
        old.close().unwrap();
        let before = std::fs::read(&path).unwrap();
        let err = Store::create(Arc::clone(&w), path.clone(), StoreOptions::default()).unwrap_err();
        assert!(
            matches!(&err, StoreError::Io(e) if e.kind() == std::io::ErrorKind::AlreadyExists),
            "{err:?}"
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    /// La requête des messages d'une image passe par `messages_frame`.
    #[test]
    fn messages_of_frame_uses_its_index() {
        let c = Connection::open_in_memory().unwrap();
        schema::create(&c).unwrap();
        let plan = |scope: &report::FrameScope| {
            let (sql, args) =
                report::frame_query(&c, &MessageFilter::default(), None, scope, 10).unwrap();
            let mut st = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
            let plan: Vec<String> = st
                .query_map(rusqlite::params_from_iter(args), |r| r.get::<_, String>(3))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            plan.join(" ; ")
        };
        let own = report::FrameScope {
            decode_idx: 12,
            pid: Some(0x100),
            ..report::FrameScope::default()
        };
        let p = plan(&own);
        assert!(p.contains("messages_frame"), "{p}");
        // Avec les messages du programme et ceux situés par leur position : chaque voie par son
        // index, jamais un parcours de la table.
        let all = report::FrameScope {
            programs: vec![1],
            program_pids: vec![0x100, 0x101, 0x1000],
            video_pids: vec![0x100],
            span: Some((1_000, Some(2_000))),
            ..own.clone()
        };
        // Vidéo choisie qui n'est pas celle par défaut.
        let placed = report::FrameScope {
            placed: vec![1],
            placed_pids: vec![0x100, 0x101, 0x1000],
            video_pids: vec![0x100, 0x200],
            span: Some((1_000, Some(2_000))),
            ..own
        };
        for scope in [&all, &placed] {
            let p = plan(scope);
            assert!(p.contains("messages_frame"), "{p}");
            assert!(p.contains("messages_span"), "{p}");
            assert!(!p.contains("SCAN messages"), "{p}");
            // Tous les messages d'un PID : 0,5 s sur 5 millions (RPT.SCALE.01).
            assert!(!p.contains("messages_pid"), "{p}");
        }
        // Arguments liés (revue finale M6a R-m3) : une autre image, une autre position, d'autres
        // PID en même nombre donnent le même texte de requête (une seule entrée du cache).
        let sql = |scope: &report::FrameScope| {
            report::frame_query(&c, &MessageFilter::default(), None, scope, 10)
                .unwrap()
                .0
        };
        let moved = report::FrameScope {
            decode_idx: 4_000,
            pid: Some(0x300),
            programs: vec![7],
            program_pids: vec![0x300, 0x301, 0x1001],
            video_pids: vec![0x300],
            span: Some((80_000, Some(90_000))),
            ..report::FrameScope::default()
        };
        assert_eq!(sql(&all), sql(&moved));
    }

    /// Minor différé de la Tâche 3 : si l'ouverture échoue, la base vide créée est supprimée.
    #[test]
    fn failed_open_removes_the_empty_base() {
        let w = Arc::new(Workspace::temporary().unwrap());
        let path = w.dir().join(format!("{}-99.sqlite", w.instance()));
        let err = Store::create_with(
            Arc::clone(&w),
            path.clone(),
            StoreOptions::default(),
            &|_| Err(rusqlite::Error::InvalidQuery),
        )
        .unwrap_err();
        assert!(matches!(err, StoreError::Sqlite(_)), "{err:?}");
        assert!(!path.exists());
        // Échec plus tard (connexion de lecture) : base, `-wal` et `-shm` supprimés.
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let err = Store::create_with(
            Arc::clone(&w),
            path.clone(),
            StoreOptions::default(),
            &|p| {
                if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                    Connection::open(p)
                } else {
                    Err(rusqlite::Error::InvalidQuery)
                }
            },
        )
        .unwrap_err();
        assert!(matches!(err, StoreError::Sqlite(_)), "{err:?}");
        let left: Vec<_> = std::fs::read_dir(w.dir())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .filter(|n| n.to_string_lossy().contains("-99.sqlite"))
            .collect();
        assert!(left.is_empty(), "{left:?}");
    }

    #[test]
    fn writer_error_is_kept_and_reported_by_every_call() {
        use ma_core::{TrackKind, UnitKind};
        let w = Arc::new(Workspace::temporary().unwrap());
        let s = w.create_store(StoreOptions::default()).unwrap();
        s.put_frames(1, 0, 4, vec![0; 4]).unwrap();
        // Même ligne deux fois : clé primaire violée, l'écrivain s'arrête.
        s.put_frames(1, 0, 4, vec![0; 4]).unwrap();
        let first = s.flush();
        assert!(
            matches!(first, Err(StoreError::WriterFailed(_))),
            "{first:?}"
        );
        // Un envoi ne « consomme » pas l'erreur : le `flush` suivant la rend encore.
        let track = TrackRow {
            pid: 1,
            program: 1,
            stream_type: 3,
            kind: TrackKind::Audio(None),
            unit: UnitKind::Pes,
        };
        let put = s.put_tracks(vec![track]);
        assert!(matches!(put, Err(StoreError::WriterFailed(_))), "{put:?}");
        let again = s.flush();
        assert!(
            matches!(again, Err(StoreError::WriterFailed(_))),
            "{again:?}"
        );
        assert!(again.unwrap_err().to_string().contains("UNIQUE"));
        s.discard();
        assert!(matches!(s.flush(), Err(StoreError::Discarded)));
    }

    #[test]
    fn wait_commit_returns_when_the_writer_fails() {
        // Revue finale du lot fix/dette-post-m5 : un arrêt de l'écrivain sur erreur SQLite
        // réveille `wait_commit` (sa doc le dit), au lieu de le laisser attendre l'échéance.
        let w = Arc::new(Workspace::temporary().unwrap());
        let s = Arc::new(w.create_store(StoreOptions::default()).unwrap());
        s.put_frames(1, 0, 4, vec![0; 4]).unwrap();
        s.flush().unwrap();
        let seen = s.commit_seq();
        let waiter = {
            let s = Arc::clone(&s);
            std::thread::spawn(move || {
                let t = std::time::Instant::now();
                (s.wait_commit(seen, Duration::from_secs(20)), t.elapsed())
            })
        };
        // Même ligne deux fois : clé primaire violée, l'écrivain s'arrête sans valider.
        s.put_frames(1, 0, 4, vec![0; 4]).unwrap();
        assert!(matches!(s.flush(), Err(StoreError::WriterFailed(_))));
        let (got, elapsed) = waiter.join().unwrap();
        assert_eq!(got, seen);
        assert!(elapsed < Duration::from_secs(10), "{elapsed:?}");
        // Écrivain déjà en échec : rend la main aussitôt.
        let t = std::time::Instant::now();
        assert_eq!(s.wait_commit(seen, Duration::from_secs(20)), seen);
        assert!(t.elapsed() < Duration::from_secs(10), "{:?}", t.elapsed());
    }

    /// Verrou de la voie des requêtes tenu 2 s par un autre fil : la voie des analyses répond
    /// sans l'attendre.
    #[test]
    fn analysis_lane_does_not_wait_for_the_query_lane() {
        let w = Arc::new(Workspace::temporary().unwrap());
        let s = w.create_store(StoreOptions::default()).unwrap();
        s.put_frames(1, 0, 4, vec![7; 4]).unwrap();
        s.flush().unwrap();
        let (held, wait_held) = mpsc::channel();
        let holder = {
            let s = Arc::clone(&s);
            std::thread::spawn(move || {
                let guard = s.lane(ReadLane::Query).conn.lock().unwrap();
                held.send(()).unwrap();
                std::thread::sleep(Duration::from_secs(2));
                drop(guard);
            })
        };
        wait_held.recv().unwrap();
        let t0 = std::time::Instant::now();
        let row = s.frame_row_on(ReadLane::Analysis, 1, 0).unwrap();
        let took = t0.elapsed();
        assert_eq!(row, Some(vec![7; 4]));
        assert!(took < Duration::from_millis(100), "{took:?}");
        holder.join().unwrap();
    }

    /// Horizon d'une piste (M8-0, Tâche 7) : publié seulement une fois son lot validé (après le
    /// délai de validation), par piste, et il ne recule jamais dans l'ordre (segment, instant).
    #[test]
    fn horizon_published_after_commit_only() {
        use ma_core::{TimeKind, TrackHorizon, UnitKind};
        let w = Arc::new(Workspace::temporary().unwrap());
        let s = w
            .create_store(StoreOptions {
                commit_delay: Duration::from_millis(1500),
                ..StoreOptions::default()
            })
            .unwrap();
        let unit = Unit {
            pid: 0x101,
            seq: 0,
            offset: 0,
            size: 10,
            kind: UnitKind::AudioFrame,
            time_kind: TimeKind::Pts,
            pts33: Some(1_000),
            raw_time: None,
            samples: None,
            duration: Some(2_160),
            time: Some(1_000),
            seg: Some(0),
            seg_hint: 0,
            damaged: false,
        };
        let h = |seg, time, offset| TrackHorizon { seg, time, offset };
        s.put_units(vec![unit], vec![(0x101, h(0, 500, 1_000))])
            .unwrap();
        // Lot validé (l'unité se lit) : l'horizon attend la fin du délai.
        let t0 = std::time::Instant::now();
        while s.units(0x101, 0..1).unwrap().is_empty() {
            assert!(t0.elapsed() < Duration::from_secs(1), "lot jamais validé");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(s.unit_horizon(0x101), None);
        s.flush().unwrap();
        assert_eq!(s.unit_horizon(0x101), Some(h(0, 500, 1_000)));
        assert_eq!(s.unit_horizon(0x102), None);
        // (segment, instant) ne recule pas, mais la position avance seule ; chaque piste a le
        // sien.
        s.put_units(
            Vec::new(),
            vec![(0x101, h(0, 100, 9_000)), (0x102, h(2, 7, 50))],
        )
        .unwrap();
        s.flush().unwrap();
        assert_eq!(s.unit_horizon(0x101), Some(h(0, 500, 9_000)));
        assert_eq!(s.unit_horizon(0x102), Some(h(2, 7, 50)));
        // Un segment postérieur fait avancer (segment, instant) ; la position ne recule pas.
        s.put_units(Vec::new(), vec![(0x101, h(1, -5, 10))])
            .unwrap();
        s.flush().unwrap();
        assert_eq!(s.unit_horizon(0x101), Some(h(1, -5, 9_000)));
    }

    /// Génération des unités de piste (M8-0, Tâche 8) : elle n'avance qu'avec un lot validé qui
    /// écrit des unités ou des segments.
    #[test]
    fn units_generation_follows_committed_units() {
        use ma_core::{TrackHorizon, TrackSegment};
        let w = Arc::new(Workspace::temporary().unwrap());
        let s = w.create_store(StoreOptions::default()).unwrap();
        assert_eq!(s.track_units_generation(), 0);
        let h = TrackHorizon {
            seg: 0,
            time: 0,
            offset: 10,
        };
        s.put_units(Vec::new(), vec![(0x101, h)]).unwrap();
        s.flush().unwrap();
        assert_eq!(s.track_units_generation(), 0);
        // Une unité sans instant, sans segment : la génération avance aussi.
        let u = ma_core::Unit {
            pid: 0x101,
            seq: 0,
            offset: 0,
            size: 7,
            kind: ma_core::UnitKind::Section,
            time_kind: ma_core::TimeKind::Arrival,
            pts33: None,
            raw_time: None,
            samples: None,
            duration: None,
            time: None,
            seg: None,
            seg_hint: 0,
            damaged: false,
        };
        s.put_units(vec![u], vec![(0x101, h)]).unwrap();
        s.flush().unwrap();
        assert_eq!(s.track_units_generation(), 1);
        assert_eq!(s.untimed_total(0x101).unwrap().unplaced, 1);
        let seg = TrackSegment {
            pid: 0x101,
            seg: 0,
            anchor_raw33: 0,
            anchor: 0,
            lo: 0,
            hi: 0,
            first_offset: 0,
            end_offset: None,
        };
        s.put_units_with_segments(Vec::new(), vec![seg], vec![(0x101, h)])
            .unwrap();
        s.flush().unwrap();
        assert_eq!(s.track_units_generation(), 2);
        assert_eq!(s.track_segments(0x101).unwrap(), vec![seg]);
    }

    #[test]
    fn split_batches_keeps_order_and_bounds() {
        assert_eq!(split_batches(Vec::<u8>::new(), 3), Vec::<Vec<u8>>::new());
        assert_eq!(split_batches(vec![1, 2, 3], 3), vec![vec![1, 2, 3]]);
        assert_eq!(
            split_batches((0..7).collect(), 3),
            vec![vec![0, 1, 2], vec![3, 4, 5], vec![6]]
        );
        assert_eq!(split_batches(vec![1, 2], 0), vec![vec![1], vec![2]]);
    }
}
