//! Contrôle de syntaxe d'un fichier ([`SyntaxAnalysis`]) : lancé avec l'indexation
//! (`Launch::WithIndex`, messages de l'indexation dans l'analyse `RunKind::Syntax` ouverte au
//! lancement, F8) ou à la demande ([`SyntaxAnalysis::check`]).
//!
//! Le contrôle (fil `ma-syntax`) attend la fin de l'indexation (attente annulable), puis, pour
//! chaque piste vidéo, relit les entrées de l'index dans l'ordre de décodage et pousse leurs
//! octets dans un découpeur neuf `framer_with(codec, Full)`, par morceaux de 512 octets comme
//! l'indexation d'un ES brut. Les fautes rendues passent par la même file que l'indexation
//! (`ma_ts::SyntaxEvents` : rattachement à l'entrée, message de `ma_es::fault_message`, cause,
//! événements perdus) ; leur position vient de la carte de l'entrée (TS : `ma_ts::read_entry`,
//! paquet de chaque octet et perte qui endommage l'entrée ; ES brut : octet du fichier). Les jeux
//! de paramètres rendus sont ignorés : ils sont déjà en base.
//!
//! Écarts admis avec l'indexation (F7) : les octets hors de toute entrée (AU écartées, unités
//! après la dernière image) ne sont pas relus ; un PID qui revient garde ici un seul découpeur.
//!
//! Avancement : l'analyse compte les octets du fichier (comme celle de l'indexation) ; avec `n`
//! pistes, la piste `k` couvre `[k × len / n, (k + 1) × len / n)`, parcourue selon la position
//! dans le fichier de la fin de chaque entrée. Fin : `Complete` (avancement = taille),
//! `Cancelled` ([`SyntaxAnalysis::cancel`], `MediaFile::close`) ou `Failed` (lecture, base,
//! indexation en échec).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use ma_core::{Cause, Codec, MessageSink};
use ma_es::{AuFramer, EsEvent, FramerOptions, SyntaxLevel};
use ma_io::{BlockCache, FileSource, IoError, ReadAt};
use ma_store::{RunId, RunInfo, RunKind, RunReporter, RunStatus, Store, StoreError, StoreSink};
use ma_tr101290::Launch;
use ma_ts::{BytePos, EsMap, PacketFormat, SyntaxEvents, TsIndex, VideoIndex};

use crate::es_file::{ES_TRACK, EsIndex, read_full};

/// Octets poussés au plus par appel au découpeur (comme l'indexation d'un ES brut) : sa file
/// d'événements est vidée après chaque `push`.
const PUSH_BLOCK: usize = 512;
/// Attente entre deux consultations de l'index (fin de l'indexation) ou de la base.
const POLL: Duration = Duration::from_millis(2);
/// Entrées déjà rattachées gardées pour situer un événement tardif.
const KEEP_ATTACHED: usize = 8;
/// Fraction de la taille du fichier entre deux envois d'avancement.
const PROGRESS_STEPS: u64 = 4096;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Fichier contrôlé : index, lecture directe (jamais le cache de navigation).
#[derive(Clone)]
enum Target {
    Ts {
        index: Arc<TsIndex>,
        reader: Arc<dyn ReadAt>,
        format: PacketFormat,
    },
    Es {
        index: Arc<EsIndex>,
        io: Arc<BlockCache<FileSource>>,
    },
}

/// Piste vidéo à contrôler.
struct Track {
    id: u16,
    codec: Codec,
    /// PID posé sur les messages (TS).
    pid: Option<u16>,
    entries: u32,
}

/// Entrée relue : position de chaque octet, cause de ses dégâts, fin dans le fichier.
enum Located {
    Ts(EsMap),
    Es { start: u64 },
}

struct Entry {
    located: Located,
    cause: Option<Cause>,
    file_end: u64,
}

/// Arrêt du contrôle avant la fin.
enum Stop {
    Cancelled,
    Failed,
}

impl From<StoreError> for Stop {
    fn from(_: StoreError) -> Stop {
        Stop::Failed
    }
}

impl From<IoError> for Stop {
    fn from(_: IoError) -> Stop {
        Stop::Failed
    }
}

impl Target {
    fn len(&self) -> u64 {
        match self {
            Target::Ts { index, .. } => index.progress().bytes_total,
            Target::Es { index, .. } => index.progress().bytes_total,
        }
    }

    /// Index complet (`Some(true)`), en cours (`Some(false)`), ou passe finie sans index
    /// complet (`None`, définitif). La fin de passe est lue avant `complete` (posée après lui).
    fn indexed(&self) -> Option<bool> {
        let (ended, complete) = match self {
            Target::Ts { index, .. } => (index.pass_ended(), index.progress().complete),
            Target::Es { index, .. } => (index.pass_ended(), index.progress().complete),
        };
        match (complete, ended) {
            (true, _) => Some(true),
            (false, false) => Some(false),
            (false, true) => None,
        }
    }

    fn tracks(&self) -> Vec<Track> {
        match self {
            Target::Ts { index, .. } => index
                .videos()
                .into_iter()
                .map(|(pid, codec)| Track {
                    id: pid,
                    codec,
                    pid: Some(pid),
                    entries: index.with_video(pid, VideoIndex::published).unwrap_or(0),
                })
                .collect(),
            Target::Es { index, .. } => vec![Track {
                id: ES_TRACK,
                codec: index.codec(),
                pid: None,
                entries: index.published(),
            }],
        }
    }

    /// Relit l'entrée `i` de la piste `track` dans `buf`.
    fn read(&self, track: u16, i: u32, buf: &mut Vec<u8>) -> Result<Entry, Stop> {
        match self {
            Target::Ts {
                index,
                reader,
                format,
            } => {
                let au = index.au(track, i)?.ok_or(Stop::Failed)?;
                let mut map = EsMap::default();
                ma_ts::read_entry(&**reader, *format, track, &au, buf, &mut map)?;
                let cause = au
                    .damaged
                    .then(|| map.loss_packet())
                    .flatten()
                    .map(Cause::loss);
                Ok(Entry {
                    located: Located::Ts(map),
                    cause,
                    file_end: au.end.packet_offset,
                })
            }
            Target::Es { index, io } => {
                let au = index.au(i)?.ok_or(Stop::Failed)?;
                buf.clear();
                buf.resize(au.size as usize, 0);
                read_full(io.source(), au.start, buf)?;
                Ok(Entry {
                    located: Located::Es { start: au.start },
                    cause: None,
                    file_end: au.end,
                })
            }
        }
    }
}

/// Entrée poussée au découpeur : ses octets `[start, end)` dans le flux poussé.
struct Pushed {
    start: u64,
    end: u64,
    decode_idx: u32,
    entry: Entry,
}

/// Contrôle d'une piste : découpeur neuf, file d'événements de l'indexation.
struct TrackCheck {
    framer: Box<dyn AuFramer>,
    events: SyntaxEvents,
    pushed: VecDeque<Pushed>,
    /// Rang dans `pushed` de la prochaine entrée à rattacher.
    next_attach: usize,
    /// Entrées rattachées.
    attached: u32,
    total: u64,
    /// Fin de la dernière AU rendue par le découpeur.
    emitted: u64,
    out: Vec<ma_es::AuBoundary>,
    ev: Vec<EsEvent>,
}

impl TrackCheck {
    fn new(t: &Track) -> TrackCheck {
        TrackCheck {
            framer: ma_es::framer_with(
                t.codec,
                FramerOptions {
                    syntax: SyntaxLevel::Full,
                },
            ),
            events: SyntaxEvents::new(t.codec, t.id, t.pid),
            pushed: VecDeque::new(),
            next_attach: 0,
            attached: 0,
            total: 0,
            emitted: 0,
            out: Vec::new(),
            ev: Vec::new(),
        }
    }

    /// Position dans le fichier de l'octet `off` du flux poussé.
    fn locate(&self, off: u64) -> Option<BytePos> {
        let i = self.pushed.partition_point(|p| p.end <= off);
        let p = self.pushed.get(i).filter(|p| p.start <= off)?;
        let rel = off - p.start;
        match &p.entry.located {
            Located::Ts(map) => map.pos(rel),
            Located::Es { start } => Some(BytePos {
                offset: start + rel,
                packet: None,
            }),
        }
    }

    fn push(&mut self, decode_idx: u32, entry: Entry, bytes: &[u8]) {
        let start = self.total;
        self.total += bytes.len() as u64;
        self.pushed.push_back(Pushed {
            start,
            end: self.total,
            decode_idx,
            entry,
        });
        for part in bytes.chunks(PUSH_BLOCK) {
            self.framer.push(part, &mut self.out);
            self.step();
        }
    }

    /// Événements du découpeur (fautes situées, jeux ignorés), puis rattachement des entrées
    /// dont la dernière AU est rendue (comme l'ajout d'une entrée à l'indexation).
    fn step(&mut self) {
        let mut ev = std::mem::take(&mut self.ev);
        self.framer.events(&mut ev);
        for e in ev.drain(..) {
            if let EsEvent::Fault(f) = e {
                let at = self.locate(f.es_offset + u64::from(f.stream_byte));
                self.events.push_fault(f, at, self.attached);
            }
        }
        self.ev = ev;
        for b in self.out.drain(..) {
            self.emitted = self.emitted.max(b.end);
        }
        while let Some(p) = self
            .pushed
            .get(self.next_attach)
            .filter(|p| p.end <= self.emitted)
        {
            self.events.attach(p.end, p.decode_idx, p.entry.cause);
            self.attached = p.decode_idx + 1;
            self.next_attach += 1;
        }
        while self.next_attach > KEEP_ATTACHED {
            self.pushed.pop_front();
            self.next_attach -= 1;
        }
    }

    /// Fin de la piste : dernière AU, entrées restantes, événements perdus.
    fn finish(&mut self, entries: u32) {
        self.framer.finish(&mut self.out);
        self.emitted = u64::MAX;
        self.step();
        self.events.finish(entries);
        self.events.report_lost(self.framer.dropped_events());
    }

    fn drain(&mut self, sink: &mut StoreSink) {
        for m in self.events.take_messages() {
            sink.push(m);
        }
        // Lignes `param_sets` : aucune (jeux ignorés, déjà en base).
        let _ = self.events.take_rows();
    }
}

/// Contrôle lancé : son analyse, sa demande d'arrêt, son issue.
struct Job {
    run: RunId,
    cancel: AtomicBool,
    status: Mutex<Option<RunStatus>>,
    done: Condvar,
}

impl Job {
    fn finish(&self, status: RunStatus) {
        *lock(&self.status) = Some(status);
        self.done.notify_all();
    }

    fn wait(&self, timeout: Duration) -> Option<RunStatus> {
        let guard = lock(&self.status);
        let (guard, _) = self
            .done
            .wait_timeout_while(guard, timeout, |s| s.is_none())
            .unwrap_or_else(PoisonError::into_inner);
        *guard
    }
}

/// Contrôle de syntaxe d'un fichier ouvert (voir la documentation du module).
pub struct SyntaxAnalysis {
    launch: Launch,
    target: Target,
    store: Arc<Store>,
    job: Mutex<Option<Arc<Job>>>,
}

impl std::fmt::Debug for SyntaxAnalysis {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SyntaxAnalysis")
            .field("launch", &self.launch)
            .finish_non_exhaustive()
    }
}

impl SyntaxAnalysis {
    /// Contrôle d'un TS indexé dans `index`, relu par `reader` (lecture directe).
    pub(crate) fn ts(
        launch: Launch,
        index: Arc<TsIndex>,
        reader: Arc<dyn ReadAt>,
        store: Arc<Store>,
    ) -> SyntaxAnalysis {
        let format = index.format();
        SyntaxAnalysis {
            launch,
            target: Target::Ts {
                index,
                reader,
                format,
            },
            store,
            job: Mutex::new(None),
        }
    }

    /// Contrôle d'un ES brut indexé dans `index`, relu par la source de `io`.
    pub(crate) fn es(
        launch: Launch,
        index: Arc<EsIndex>,
        io: Arc<BlockCache<FileSource>>,
        store: Arc<Store>,
    ) -> SyntaxAnalysis {
        SyntaxAnalysis {
            launch,
            target: Target::Es { index, io },
            store,
            job: Mutex::new(None),
        }
    }

    /// Lancement choisi à l'ouverture.
    #[must_use]
    pub fn launch(&self) -> Launch {
        self.launch
    }

    /// Lance (ou relance) le contrôle de tout le fichier ; l'analyse précédente est remplacée
    /// (M3, D4) : celle de l'indexation, ou celle d'un contrôle précédent, dont le fil s'arrête
    /// sans plus rien écrire. Rend l'analyse commencée (sur la taille du fichier).
    ///
    /// # Errors
    /// Celles de `begin_run` (`Discarded` après `close` du média…) ; `Io` si le fil ne peut pas
    /// être créé (l'analyse finit alors `Failed`).
    pub fn check(&self) -> Result<RunId, StoreError> {
        let mut slot = lock(&self.job);
        if self.store.is_discarded() {
            return Err(StoreError::Discarded);
        }
        let run = self
            .store
            .begin_run(RunKind::Syntax, String::new(), self.target.len())?;
        if let Some(old) = slot.take() {
            old.cancel.store(true, Ordering::SeqCst);
        }
        let job = Arc::new(Job {
            run,
            cancel: AtomicBool::new(false),
            status: Mutex::new(None),
            done: Condvar::new(),
        });
        let (target, store, thread_job) = (
            self.target.clone(),
            Arc::clone(&self.store),
            Arc::clone(&job),
        );
        let spawned = std::thread::Builder::new()
            .name("ma-syntax".into())
            .spawn(move || {
                let status = run_check(&target, &store, &thread_job);
                thread_job.finish(status);
            });
        if let Err(e) = spawned {
            RunReporter::new(Arc::clone(&self.store), RunKind::Syntax, run)
                .abort(RunStatus::Failed);
            job.finish(RunStatus::Failed);
            return Err(StoreError::Io(e));
        }
        *slot = Some(job);
        Ok(run)
    }

    /// Annule le contrôle en cours : son analyse passe à `Cancelled` (validation attendue :
    /// lisible au retour), ses messages partiels restent. Le fil s'arrête à l'entrée suivante,
    /// sans être attendu ([`SyntaxAnalysis::wait`]). Sans effet sur l'analyse de l'indexation.
    pub fn cancel(&self) {
        let slot = lock(&self.job);
        let Some(job) = slot.as_ref() else {
            return;
        };
        job.cancel.store(true, Ordering::SeqCst);
        if lock(&job.status).is_none()
            && self.store.current_run(RunKind::Syntax) == Some(job.run)
            && self.store.end_run(job.run, RunStatus::Cancelled).is_ok()
        {
            let _ = self.store.flush();
        }
    }

    /// Analyse de syntaxe courante validée (`None` : aucune, lancement `OnDemand` sans
    /// contrôle).
    ///
    /// # Errors
    /// `Discarded`, `Sqlite`.
    pub fn info(&self) -> Result<Option<RunInfo>, StoreError> {
        self.store.run_info(RunKind::Syntax)
    }

    /// Attend au plus `timeout` la fin du dernier contrôle lancé et rend son issue ; sans
    /// contrôle lancé, celle de l'analyse de l'indexation (`WithIndex`). `None` : pas finie à
    /// temps, ou aucune analyse.
    #[must_use]
    pub fn wait(&self, timeout: Duration) -> Option<RunStatus> {
        let job = lock(&self.job).clone();
        if let Some(job) = job {
            return job.wait(timeout);
        }
        let t0 = Instant::now();
        loop {
            let run = self.store.current_run(RunKind::Syntax)?;
            if let Ok(Some(info)) = self.info()
                && info.run == run
                && info.status != RunStatus::Running
            {
                return Some(info.status);
            }
            if t0.elapsed() >= timeout || self.store.is_discarded() {
                return None;
            }
            std::thread::sleep(POLL);
        }
    }
}

impl Drop for SyntaxAnalysis {
    fn drop(&mut self) {
        if let Some(job) = lock(&self.job).as_ref() {
            job.cancel.store(true, Ordering::SeqCst);
        }
    }
}

/// Fil `ma-syntax` : contrôle, puis fin de l'analyse (une seule, sans effet si elle a été
/// remplacée). Rend l'issue.
fn run_check(target: &Target, store: &Arc<Store>, job: &Job) -> RunStatus {
    let mut reporter = RunReporter::new(Arc::clone(store), RunKind::Syntax, job.run);
    let mut sink = store.message_sink_in(job.run);
    let r = pass(target, store, job, &reporter, &mut sink);
    // Messages partiels gardés, quelle que soit l'issue.
    let flushed = sink.flush();
    match r {
        Ok(()) => {
            if flushed
                .and_then(|()| reporter.complete(target.len()))
                .is_ok()
            {
                RunStatus::Complete
            } else {
                reporter.abort(RunStatus::Failed);
                RunStatus::Failed
            }
        }
        Err(stop) => {
            let status = match stop {
                Stop::Cancelled => RunStatus::Cancelled,
                Stop::Failed => RunStatus::Failed,
            };
            reporter.abort(status);
            status
        }
    }
}

/// Attend l'index complet (annulable), puis contrôle chaque piste.
fn pass(
    target: &Target,
    store: &Store,
    job: &Job,
    reporter: &RunReporter,
    sink: &mut StoreSink,
) -> Result<(), Stop> {
    let stopped = || {
        if job.cancel.load(Ordering::SeqCst) {
            Err(Stop::Cancelled)
        } else if store.is_discarded() {
            Err(Stop::Failed)
        } else {
            Ok(())
        }
    };
    loop {
        stopped()?;
        match target.indexed() {
            Some(true) => break,
            Some(false) => std::thread::sleep(POLL),
            None => return Err(Stop::Failed),
        }
    }
    let len = target.len();
    let tracks = target.tracks();
    let n = tracks.len().max(1) as u64;
    let step = (len / PROGRESS_STEPS).max(1);
    let mut last_sent = 0u64;
    let mut buf = Vec::new();
    for (k, t) in (0u64..).zip(&tracks) {
        let mut check = TrackCheck::new(t);
        for i in 0..t.entries {
            stopped()?;
            let entry = target.read(t.id, i, &mut buf)?;
            let end = entry.file_end.min(len);
            check.push(i, entry, &buf);
            check.drain(sink);
            let done =
                u64::try_from((u128::from(k) * u128::from(len) + u128::from(end)) / u128::from(n))
                    .unwrap_or(len);
            if done >= last_sent + step {
                last_sent = done;
                reporter.progress(done)?;
            }
        }
        check.finish(t.entries);
        check.drain(sink);
    }
    Ok(())
}
