//! Observateur de passe TR 101 290 ([`TrObserver`]) : l'analyseur ([`TrAnalyzer`]) branché sur
//! les passes de `ma-ts` (indexation, ou passe `observe` d'une réanalyse : **le même** code), et
//! ses résultats écrits en base sous l'identifiant de son analyse.
//!
//! - **Occurrences** : chacune garde la position, le PID, le programme, l'arrivée et la cause que
//!   lui donne l'analyseur, et reçoit l'**image courante** de [`TsIndex::frame_at`] (règle
//!   unique des deux passes). Le programme de la recherche est celui du PID dans la carte de
//!   l'analyseur au moment de l'événement, sinon le premier programme de la PAT selon
//!   l'analyseur (C25) ; ce programme est aussi celui du message, pour que son image soit
//!   lisible. Sans aucun programme connu (avant la 1re PAT), l'occurrence n'a ni programme ni
//!   image : aucune image indexée ne peut commencer avant la PMT.
//! - **File d'attente d'image** : une occurrence attend que l'index ait publié une image qui
//!   commence après elle (`Pending`). La file est bornée à [`MAX_PENDING_OCCURRENCES`] : au-delà,
//!   la plus ancienne est écrite sans image et comptée dans `unresolved`. Les occurrences n'y
//!   sont pas dans l'ordre des paquets (un 2.4 sort huit PCR après le PCR jugé, à sa position) :
//!   la résolution ne suppose aucun ordre. Comme `Pending` est monotone en offset dans un
//!   programme (si `o` attend, tout `o' ≥ o` attend), la file est **indexée par programme** :
//!   chaque programme bloqué garde un seuil (plus petit offset en attente) et une marque de
//!   l'index (vidéo de référence, images publiées). À chaque lot, un programme bloqué coûte
//!   une recherche au seuil : si la marque a changé ou si la recherche ne rend plus `Pending`
//!   (image publiée, ou PMT arrivée sans vidéo : `NoVideo`), toute sa file est revue ; sinon
//!   seules ses nouvelles occurrences, une occurrence au-delà du seuil ne coûtant qu'une
//!   comparaison. Une file bloquée sans nouvelle image ne coûte donc rien, et un programme qui
//!   avance ne fait pas revoir les autres. L'éviction suit l'ordre d'arrivée, tous programmes
//!   confondus. Le curseur de `frame_at` évite toute lecture
//!   en base tant que l'image ne change pas (C12).
//! - **Résumé** par (indicateur, PID) : total exact, première et dernière occurrence **par
//!   numéro de paquet** (minimum et maximum, pas l'ordre d'arrivée), tenu ici et non par la
//!   sourdine du rapport ; **histogramme** : une tranche par occurrence,
//!   `(offset − début) × HIST_BUCKETS / (fin − début)`. Au plus 13 × 8 193 résumés ; les deltas
//!   d'histogramme sont envoyés au plus tard à 8 192 tranches touchées.
//! - **Lots** (`publish`) : résumés modifiés, deltas d'histogramme, informations PCR closes
//!   ([`TrAnalyzer::take_pcr_info`]), puis l'avancement : le coût suit ce qui a changé. Les
//!   **états** sont relevés à cadence lente ([`STATES_EVERY`], 1 s d'horloge murale ; au 1er lot,
//!   puis à `finish` et `abort`) : le relevé complet de l'analyseur (jusqu'à 13 × 8 193 lignes,
//!   dont les `checks` changent sans cesse) n'est fait qu'une fois par seconde au plus, et seules
//!   les lignes changées depuis le relevé précédent partent. Une clé d'état déjà émise garde sa ligne :
//!   les états sont remplacés clé par clé, jamais supprimés ; une clé que l'analyseur ne rend
//!   plus (PID passé dans un autre programme, PID retiré) garde son dernier état.
//! - **Détachement** : dès qu'une autre analyse Tr est lancée, l'observateur cesse tout travail
//!   et toute écriture (lot en cours abandonné, file vidée).
//! - **Fin** : `finish` clôt l'analyse en `Complete` ; `abort` (passe interrompue ou observateur
//!   en échec) écrit ce qu'il tient (file comprise, sans image) et la clôt en `Cancelled` ou
//!   `Failed`, résultats partiels gardés. Pendant le déroulement d'une panique (`abort` appelé
//!   par un `Drop`), seul l'état de l'analyse est écrit : ni l'analyseur ni le puits ne sont
//!   touchés, leur état pouvant être incohérent.
//! - Les informations ([`TrOutput::Info`]) vont au rapport telles quelles, sans résumé.

use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ma_core::{Indicator, Message, MessageSink};
use ma_store::{
    HIST_BUCKETS, HistDelta, MAX_BATCH_ROWS, OccurrencePos, RunId, RunKind, RunReporter, RunStatus,
    Store, StoreError, StoreSink, TrBatch, TrStateRow, TrSummaryRow,
};
use ma_ts::{FrameLookup, PacketFormat, PacketObserver, ScanEvent, TsIndex};

use crate::analyzer::{TrAnalyzer, TrOutput};
use crate::config::TrConfig;

/// Occurrences en attente d'image, au plus.
pub const MAX_PENDING_OCCURRENCES: usize = 65_536;

/// Intervalle minimal entre deux relevés des états pendant la passe.
pub const STATES_EVERY: Duration = Duration::from_secs(1);

/// Compteurs d'un observateur.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TrObserverStats {
    /// Occurrences rendues par l'analyseur.
    pub occurrences: u64,
    /// Plus longue file d'attente d'image.
    pub pending_peak: usize,
    /// Occurrences écrites sans image faute de place (file pleine) ou de fin de passe (`abort`).
    pub unresolved: u64,
}

/// Occurrence en attente de son image.
struct Pending {
    /// Rang d'arrivée dans la file (éviction de la plus ancienne).
    seq: u64,
    indicator: Indicator,
    program: u16,
    offset: u64,
    message: Message,
}

/// Résumé d'un (indicateur, PID) et drapeau « modifié depuis le dernier lot ».
struct Summary {
    row: TrSummaryRow,
    dirty: bool,
}

/// File d'un programme : occurrences dans leur ordre d'arrivée ; les `fresh` dernières n'ont
/// pas encore été examinées ; `blocked` : constat d'attente des autres.
#[derive(Default)]
struct Queue {
    items: VecDeque<Pending>,
    fresh: usize,
    blocked: Option<Blocked>,
}

/// Programme bloqué : marque de l'index lors du constat, plus petit offset en attente.
#[derive(Debug, Clone, Copy)]
struct Blocked {
    mark: Mark,
    min: u64,
}

/// Marque de l'index pour un programme : vidéo de référence et images publiées.
type Mark = (Option<u16>, u32);

type SummaryKey = (Indicator, Option<u16>);
/// (indicateur, PID, programme pour une ligne sans PID) : une ligne par PID et par indicateur
/// chez l'analyseur, le programme d'un PID pouvant changer.
type StateKey = (Indicator, Option<u16>, Option<u16>);

/// Analyse TR 101 290 d'une passe (voir la documentation du module).
pub struct TrObserver {
    analyzer: TrAnalyzer,
    reporter: RunReporter,
    /// Puits de l'analyse ; `None` une fois l'observateur détaché ou clos.
    sink: Option<StoreSink>,
    out: Vec<TrOutput>,
    /// Files d'attente d'image, par programme.
    queues: HashMap<u16, Queue>,
    /// Ordre d'arrivée (rang, programme) de toutes les occurrences en file, plus celles déjà
    /// résolues (entrées périmées, sautées à l'éviction, purgées par `compact_order`).
    order: VecDeque<(u64, u16)>,
    /// Occurrences en file, tous programmes confondus.
    queued: usize,
    next_seq: u64,
    summaries: HashMap<SummaryKey, Summary>,
    dirty: Vec<SummaryKey>,
    hist: HashMap<(Indicator, Option<u16>, u32), u64>,
    sent: HashMap<StateKey, TrStateRow>,
    span: Range<u64>,
    stats: TrObserverStats,
    states_every: Duration,
    /// Dernier relevé des états.
    states_at: Option<Instant>,
    /// Compteurs de coût (tests) : occurrences examinées par la résolution, recherches d'image
    /// faites pour elles, lignes d'état envoyées.
    visits: u64,
    lookups: u64,
    state_rows: u64,
}

impl std::fmt::Debug for TrObserver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrObserver")
            .field("reporter", &self.reporter)
            .field("queued", &self.queued)
            .field("stats", &self.stats)
            .finish_non_exhaustive()
    }
}

// `PacketObserver` exige `Send` (l'analyseur, qui contient un `Cell`, n'est pas `Sync`).
const _: fn() = || {
    fn send<T: Send>() {}
    send::<TrObserver>();
};

impl TrObserver {
    /// Observateur de l'analyse `run` (déjà lancée par [`Store::begin_run`]) ; `span` : offset
    /// de la 1re synchro et taille du fichier (`start..len`), bornes de l'histogramme.
    #[must_use]
    pub fn new(
        store: Arc<Store>,
        run: RunId,
        cfg: TrConfig,
        format: PacketFormat,
        span: Range<u64>,
    ) -> TrObserver {
        TrObserver {
            analyzer: TrAnalyzer::new(cfg, format),
            sink: Some(store.message_sink_in(run)),
            reporter: RunReporter::new(store, RunKind::Tr, run),
            out: Vec::new(),
            queues: HashMap::new(),
            order: VecDeque::new(),
            queued: 0,
            next_seq: 0,
            summaries: HashMap::new(),
            dirty: Vec::new(),
            hist: HashMap::new(),
            sent: HashMap::new(),
            span,
            stats: TrObserverStats::default(),
            states_every: STATES_EVERY,
            states_at: None,
            visits: 0,
            lookups: 0,
            state_rows: 0,
        }
    }

    #[must_use]
    pub fn stats(&self) -> TrObserverStats {
        self.stats
    }

    /// Sorties de l'analyseur : informations au rapport, occurrences dans la file d'attente
    /// d'image (ou écrites sans image si aucun programme n'est connu).
    fn take_outputs(&mut self) {
        if self.out.is_empty() {
            return;
        }
        let fallback = self.analyzer.reference_program();
        let mut out = std::mem::take(&mut self.out);
        for o in out.drain(..) {
            match o {
                TrOutput::Info(m) => self.push(m),
                TrOutput::Occurrence { indicator, message } => {
                    self.stats.occurrences += 1;
                    match (message.program.or(fallback), message.offset) {
                        (Some(program), Some(offset)) => self.enqueue(Pending {
                            seq: 0,
                            indicator,
                            program,
                            offset,
                            // Programme de la recherche d'image : celui du message (C25).
                            message: message.program(program),
                        }),
                        _ => self.resolve(indicator, message, None),
                    }
                }
            }
        }
        self.out = out;
    }

    /// File bornée : la plus ancienne (tous programmes confondus) part sans image quand la file
    /// est pleine.
    fn enqueue(&mut self, mut p: Pending) {
        if self.queued >= MAX_PENDING_OCCURRENCES
            && let Some(old) = self.pop_oldest()
        {
            self.stats.unresolved += 1;
            self.resolve(old.indicator, old.message, None);
        }
        p.seq = self.next_seq;
        self.next_seq += 1;
        self.order.push_back((p.seq, p.program));
        let q = self.queues.entry(p.program).or_default();
        q.items.push_back(p);
        q.fresh += 1;
        self.queued += 1;
        self.stats.pending_peak = self.stats.pending_peak.max(self.queued);
        if self.order.len() > 2 * self.queued + 1_024 {
            self.compact_order();
        }
    }

    /// Retire la plus ancienne occurrence en file. Elle est en tête de la file de son programme
    /// (ordre d'arrivée gardé) ; une entrée d'ordre qui n'est plus une tête est périmée.
    fn pop_oldest(&mut self) -> Option<Pending> {
        while let Some((seq, program)) = self.order.pop_front() {
            let Some(q) = self.queues.get_mut(&program) else {
                continue;
            };
            if q.items.front().is_some_and(|p| p.seq == seq) {
                let p = q.items.pop_front();
                q.fresh = q.fresh.min(q.items.len());
                if q.items.is_empty() {
                    self.queues.remove(&program);
                }
                self.queued -= 1;
                return p;
            }
        }
        None
    }

    /// Ordre d'arrivée reconstruit depuis les files (entrées périmées retirées) : coût amorti
    /// sur au moins autant d'arrivées.
    fn compact_order(&mut self) {
        let mut v: Vec<(u64, u16)> = self
            .queues
            .iter()
            .flat_map(|(&program, q)| q.items.iter().map(move |p| (p.seq, program)))
            .collect();
        v.sort_unstable();
        self.order = v.into();
    }

    /// Occurrence écrite (avec son image si elle en a une) : résumé, histogramme, rapport.
    fn resolve(&mut self, indicator: Indicator, mut m: Message, frame: Option<u32>) {
        if let Some(k) = frame {
            m = m.frame(k);
        }
        let pos = OccurrencePos {
            packet: m.packet.unwrap_or(0),
            offset: m.offset.unwrap_or(self.span.start),
            arrival: m.arrival,
            decode_idx: m.decode_idx,
        };
        let key = (indicator, m.pid);
        let s = self.summaries.entry(key).or_insert(Summary {
            row: TrSummaryRow {
                indicator,
                pid: m.pid,
                total: 0,
                first: pos,
                last: pos,
            },
            dirty: false,
        });
        s.row.total += 1;
        if pos.packet < s.row.first.packet {
            s.row.first = pos;
        }
        if pos.packet > s.row.last.packet {
            s.row.last = pos;
        }
        if !s.dirty {
            s.dirty = true;
            self.dirty.push(key);
        }
        *self
            .hist
            .entry((indicator, m.pid, self.bucket(pos.offset)))
            .or_insert(0) += 1;
        self.push(m);
        if self.hist.len() >= MAX_BATCH_ROWS {
            // Deltas bornés entre deux lots ; l'erreur éventuelle est gardée par le magasin.
            let hist = self.take_hist();
            let _ = self.reporter.store().put_tr(
                self.reporter.run(),
                TrBatch {
                    hist,
                    ..TrBatch::default()
                },
            );
        }
    }

    fn push(&mut self, m: Message) {
        if let Some(s) = &mut self.sink {
            s.push(m);
        }
    }

    /// Tranche de l'histogramme d'un offset.
    fn bucket(&self, offset: u64) -> u32 {
        let (start, end) = (self.span.start, self.span.end);
        if end <= start {
            return 0;
        }
        let b = u128::from(offset.saturating_sub(start)) * u128::from(HIST_BUCKETS)
            / u128::from(end - start);
        u32::try_from(b).unwrap_or(u32::MAX).min(HIST_BUCKETS - 1)
    }

    /// Marque de l'index pour `program` : vidéo de référence et nombre d'images publiées.
    fn mark(index: &TsIndex, program: u16) -> Mark {
        let video = index.reference_video(program);
        let published = video
            .and_then(|pid| index.with_video(pid, ma_ts::VideoIndex::published))
            .unwrap_or(0);
        (video, published)
    }

    /// Le constat d'attente d'un programme bloqué tient-il encore ? Il tombe si la marque de
    /// l'index a changé (image publiée, vidéo de référence connue) ou si la recherche au seuil
    /// ne rend plus `Pending` (PMT arrivée sans vidéo : `NoVideo`, définitif). Un appel à
    /// `frame_at` par programme bloqué et par lot.
    fn still_blocked(index: &TsIndex, program: u16, b: &Blocked) -> Result<bool, StoreError> {
        Ok(Self::mark(index, program) == b.mark
            && index.frame_at(program, b.min, false)? == FrameLookup::Pending)
    }

    /// Passe de résolution, programme par programme : chaque occurrence dont l'image est
    /// décidable est écrite, les autres restent dans leur ordre. Dans un programme dont le
    /// constat d'attente tient, seules les nouvelles occurrences sont examinées ; sinon (ou avec
    /// `all_published`), toute sa file. Avec `all_published`, rien ne reste.
    fn resolve_pending(&mut self, index: &TsIndex, all_published: bool) -> Result<(), StoreError> {
        let programs: Vec<u16> = self.queues.keys().copied().collect();
        for program in programs {
            let Some(mut q) = self.queues.remove(&program) else {
                continue;
            };
            let keep_blocked = match (&q.blocked, all_published) {
                (Some(b), false) => match Self::still_blocked(index, program, b) {
                    Ok(v) => v,
                    Err(e) => {
                        self.queues.insert(program, q);
                        return Err(e);
                    }
                },
                _ => false,
            };
            if !keep_blocked {
                q.blocked = None;
                q.fresh = q.items.len();
            }
            let n = q.fresh;
            let todo: Vec<Pending> = q.items.drain(q.items.len() - n..).collect();
            q.fresh = 0;
            let mut result = Ok(());
            for p in todo {
                self.visits += 1;
                if result.is_err() || q.blocked.as_ref().is_some_and(|b| b.min <= p.offset) {
                    q.items.push_back(p);
                    continue;
                }
                // Marque relevée avant la recherche : une image publiée entre les deux fera
                // revoir la file au lot suivant.
                let mark = Self::mark(index, program);
                self.lookups += 1;
                match index.frame_at(program, p.offset, all_published) {
                    Ok(FrameLookup::Frame(k)) => self.resolve_queued(p, Some(k)),
                    Ok(FrameLookup::BeforeFirst | FrameLookup::NoVideo) => {
                        self.resolve_queued(p, None);
                    }
                    Ok(FrameLookup::Pending) if all_published => {
                        self.stats.unresolved += 1;
                        self.resolve_queued(p, None);
                    }
                    Ok(FrameLookup::Pending) => {
                        let b = q.blocked.get_or_insert(Blocked {
                            mark,
                            min: p.offset,
                        });
                        b.min = b.min.min(p.offset);
                        q.items.push_back(p);
                    }
                    Err(e) => {
                        result = Err(e);
                        q.items.push_back(p);
                    }
                }
            }
            if !q.items.is_empty() {
                self.queues.insert(program, q);
            }
            result?;
        }
        Ok(())
    }

    fn resolve_queued(&mut self, p: Pending, frame: Option<u32>) {
        self.queued -= 1;
        self.resolve(p.indicator, p.message, frame);
    }

    /// Toute la file, sans image (fin interrompue).
    fn drain_queues(&mut self) {
        let queues = std::mem::take(&mut self.queues);
        self.order.clear();
        for (_, q) in queues {
            for p in q.items {
                self.stats.unresolved += 1;
                self.resolve_queued(p, None);
            }
        }
    }

    fn take_hist(&mut self) -> Vec<HistDelta> {
        self.hist
            .drain()
            .map(|((indicator, pid, bucket), count)| HistDelta {
                indicator,
                pid,
                bucket,
                count,
            })
            .collect()
    }

    /// États qui ont changé depuis le lot précédent (une clé déjà émise n'est jamais oubliée).
    fn state_changes(&mut self) -> Vec<TrStateRow> {
        let mut v = Vec::new();
        for row in self.analyzer.states() {
            let key = (
                row.indicator,
                row.pid,
                row.pid.map_or(row.program, |_| None),
            );
            if self.sent.get(&key) != Some(&row) {
                self.sent.insert(key, row);
                v.push(row);
            }
        }
        v
    }

    /// Lot de ce qui a changé depuis le précédent : résumés, histogramme, PCR, et les états
    /// si `states` (relevé à cadence lente, ou de fin).
    fn send_batch(&mut self, states: bool) -> Result<(), StoreError> {
        let mut b = TrBatch::default();
        if states {
            b.states = self.state_changes();
            self.state_rows += b.states.len() as u64;
            self.states_at = Some(Instant::now());
        }
        for key in self.dirty.drain(..) {
            if let Some(s) = self.summaries.get_mut(&key) {
                s.dirty = false;
                b.summary.push(s.row);
            }
        }
        b.hist = self.take_hist();
        b.pcr_info = self.analyzer.take_pcr_info();
        if b == TrBatch::default() {
            return Ok(());
        }
        self.reporter.store().put_tr(self.reporter.run(), b)
    }

    /// Analyse remplacée : plus aucun travail ni écriture ; la mémoire est rendue.
    fn detach(&mut self) {
        if let Some(s) = self.sink.take() {
            s.discard();
        }
        self.queues = HashMap::new();
        self.order = VecDeque::new();
        self.queued = 0;
        self.summaries = HashMap::new();
        self.dirty = Vec::new();
        self.hist = HashMap::new();
        self.sent = HashMap::new();
    }
}

impl PacketObserver for TrObserver {
    fn event(&mut self, ev: &ScanEvent<'_>, arrival: Option<i64>) {
        if self.sink.is_none() {
            return;
        }
        self.analyzer.event(ev, arrival, &mut self.out);
        self.take_outputs();
    }

    fn publish(&mut self, index: &TsIndex, done: u64) -> Result<(), StoreError> {
        if self.sink.is_none() {
            return Ok(());
        }
        if !self.reporter.check() {
            self.detach();
            return Ok(());
        }
        self.resolve_pending(index, false)?;
        let states = self
            .states_at
            .is_none_or(|t| t.elapsed() >= self.states_every);
        self.send_batch(states)?;
        self.reporter.progress(done)
    }

    fn finish(&mut self, index: &TsIndex, end: u64) -> Result<(), StoreError> {
        if self.sink.is_none() {
            return Ok(());
        }
        if !self.reporter.check() {
            self.detach();
            return Ok(());
        }
        self.analyzer.finish(&mut self.out);
        self.take_outputs();
        self.resolve_pending(index, true)?;
        self.send_batch(true)?;
        if let Some(mut s) = self.sink.take() {
            s.flush()?;
        }
        self.reporter.complete(end)
    }

    fn abort(&mut self, status: RunStatus) {
        if std::thread::panicking() {
            // Déroulement d'une panique : l'état de l'analyse seul, rien d'autre n'est touché.
            self.reporter.abort(status);
            return;
        }
        if self.sink.is_some() && self.reporter.check() {
            // Résultats partiels : la file part sans image.
            self.drain_queues();
            let _ = self.send_batch(true);
            // Lot en cours envoyé sans attendre ; `abort` du rapporteur attend la validation.
            drop(self.sink.take());
        } else {
            self.detach();
        }
        self.reporter.abort(status);
    }
}

#[cfg(test)]
#[allow(clippy::assert_is_empty)]
mod tests {
    use ma_core::IndicatorState;
    use ma_store::{StoreOptions, Workspace};

    use super::*;
    use crate::messages::{CC_ERROR, occurrence};

    fn observer(span: Range<u64>) -> (TrObserver, Arc<Store>, RunId) {
        let store = Arc::new(Workspace::temporary().unwrap())
            .create_store(StoreOptions::default())
            .unwrap();
        let run = store
            .begin_run(RunKind::Tr, String::new(), span.end)
            .unwrap();
        let o = TrObserver::new(
            Arc::clone(&store),
            run,
            TrConfig::default(),
            PacketFormat::Ts188,
            span,
        );
        (o, store, run)
    }

    fn cc(packet: u64) -> Message {
        occurrence(&CC_ERROR, Indicator::Continuity)
            .at(packet * 188)
            .packet(packet)
            .pid(0x101)
    }

    /// Occurrences hors de l'ordre des paquets (un 2.4 sort après des occurrences plus loin
    /// dans le fichier) : première et dernière par numéro de paquet, pas par arrivée.
    #[test]
    fn summary_takes_min_and_max_packets_whatever_the_order() {
        let (mut o, store, run) = observer(0..100 * 188);
        for p in [50, 10, 90, 30] {
            o.resolve(
                Indicator::Continuity,
                cc(p),
                Some(u32::try_from(p).unwrap()),
            );
        }
        o.send_batch(true).unwrap();
        o.sink.as_mut().unwrap().flush().unwrap();
        let s = store.tr_summary(run, &[0x101]).unwrap();
        assert_eq!(s.len(), 1);
        assert_eq!(
            (s[0].total, s[0].first.packet, s[0].last.packet),
            (4, 10, 90)
        );
        assert_eq!(
            (s[0].first.decode_idx, s[0].last.decode_idx),
            (Some(10), Some(90))
        );
        let h = store
            .tr_histogram(run, Indicator::Continuity, Some(0x101), HIST_BUCKETS)
            .unwrap();
        assert_eq!(h.iter().sum::<u64>(), 4);
        // Les résumés non modifiés ne repartent pas.
        assert!(o.dirty.is_empty());
    }

    /// Un état inchangé n'est pas renvoyé ; un état changé l'est, sous la même clé.
    #[test]
    fn only_changed_states_are_sent() {
        let (mut o, _store, _run) = observer(0..1_000);
        let first = o.state_changes();
        assert!(
            first
                .iter()
                .any(|r| r.indicator == Indicator::Pat && r.state == IndicatorState::Pending)
        );
        assert!(o.state_changes().is_empty());
        o.analyzer.finish(&mut o.out);
        let after = o.state_changes();
        assert!(
            !after.iter().any(|r| r.indicator == Indicator::SyncLoss),
            "{after:?}"
        );
    }

    /// La file ne suppose aucun ordre : une occurrence en attente placée devant n'empêche pas
    /// la résolution d'une occurrence antérieure placée derrière ; celles qui attendent gardent
    /// leur ordre et sont résolues à la fin.
    #[test]
    fn pending_resolution_does_not_assume_order() {
        let path = ma_testkit::corpus_file("tr_cc");
        let (file, format, start) = ma_ts::probe(&path).unwrap();
        let (mut o, store, run) = observer(0..1);
        let mut f = ma_ts::TsFile::start(file, format, start, Arc::clone(&store));
        f.join().unwrap();
        let index = f.index();
        let len = f.reader().len();
        let tail = (len / 188 - 1) * 188;
        for p in [len / 188 - 1, 1_000, len / 188 - 2, 500] {
            let message = cc(p);
            o.enqueue(Pending {
                seq: 0,
                indicator: Indicator::Continuity,
                program: 1,
                offset: p * 188,
                message,
            });
        }
        assert!(matches!(
            index.frame_at(1, tail, false).unwrap(),
            FrameLookup::Pending
        ));
        o.resolve_pending(index, false).unwrap();
        let left: Vec<u64> = o.queues[&1].items.iter().map(|p| p.offset / 188).collect();
        assert_eq!(left, [len / 188 - 1, len / 188 - 2]);
        o.resolve_pending(index, true).unwrap();
        assert!(o.queues.is_empty());
        assert_eq!(o.queued, 0);
        assert_eq!(o.stats.unresolved, 0);
        o.send_batch(true).unwrap();
        o.sink.as_mut().unwrap().flush().unwrap();
        let s = store.tr_summary(run, &[0x101]).unwrap();
        let frame = |p: u64| match index.frame_at(1, p * 188, true).unwrap() {
            FrameLookup::Frame(k) => Some(k),
            _ => None,
        };
        assert_eq!(s[0].total, 4);
        assert_eq!(s[0].first.decode_idx, frame(500));
        assert!(s[0].first.decode_idx.is_some());
        assert_eq!(s[0].last.decode_idx, frame(len / 188 - 1));
    }

    /// Coût d'un lot (compteurs, sans minutage) : 8 192 PID actifs ⇒ le relevé complet des
    /// états n'a lieu qu'au 1er lot et à la fin (cadence lente, ici jamais atteinte) ; une file
    /// bloquée sans nouvelle image n'est pas revue, seules les nouvelles occurrences le sont.
    #[test]
    fn publish_cost_follows_changes() {
        use ma_core::VecSink;
        use ma_io::testing::MemSource;
        use ma_ts::PacketScanner;
        use ma_ts::testutil::packet;

        let (mut o, store, run) = observer(0..1);
        o.states_every = Duration::from_secs(3_600);
        let index = TsIndex::for_test(PacketFormat::Ts188, 0);
        let round = |o: &mut TrObserver, cc: u8| {
            let bytes: Vec<u8> = (0..8_192u16)
                .flat_map(|pid| packet(pid, false, cc, None, &[0xFF; 184]))
                .collect();
            let src = MemSource::new(bytes);
            let mut sc = PacketScanner::new(&src, PacketFormat::Ts188, 0, None);
            let mut sink = VecSink::default();
            while let Some(ev) = sc.next_event(&mut sink).unwrap() {
                o.event(&ev, None);
            }
        };
        round(&mut o, 0);
        o.publish(&index, 1).unwrap();
        let first = o.state_rows;
        // 1.4 et 2.1 sur chaque PID (le PID nul n'a pas de 1.4).
        assert!(first >= 2 * 8_191, "{first}");
        for cc in 1..6 {
            round(&mut o, cc);
            o.publish(&index, 2).unwrap();
        }
        assert_eq!(o.state_rows, first, "relevé complet hors cadence");

        // File bloquée : programme dont la vidéo n'est jamais publiée.
        for p in 10..10_010 {
            o.enqueue(Pending {
                seq: 0,
                indicator: Indicator::Continuity,
                program: 7,
                offset: p * 188,
                message: cc(p),
            });
        }
        let v0 = o.visits;
        o.publish(&index, 3).unwrap();
        assert_eq!(o.visits - v0, 10_000);
        assert_eq!(o.queued, 10_000);
        let (v1, l1) = (o.visits, o.lookups);
        for _ in 0..5 {
            o.publish(&index, 4).unwrap();
        }
        assert_eq!(o.visits, v1, "file bloquée revue sans nouvelle image");
        for p in [20_000, 5] {
            o.enqueue(Pending {
                seq: 0,
                indicator: Indicator::Continuity,
                program: 7,
                offset: p * 188,
                message: cc(p),
            });
        }
        o.publish(&index, 5).unwrap();
        // Les deux nouvelles sont examinées ; seule celle sous le seuil (5 < 10) coûte une
        // recherche, l'autre une comparaison.
        assert_eq!(o.visits - v1, 2);
        assert_eq!(o.lookups - l1, 1);
        // Fin : relevé complet et file résolue (sans image : vidéo jamais connue).
        o.finish(&index, 6).unwrap();
        assert!(o.state_rows > first);
        assert!(o.queues.is_empty() && o.queued == 0);
        assert_eq!(store.tr_summary(run, &[0x101]).unwrap()[0].total, 10_002);
    }

    /// `abort` pendant le déroulement d'une panique : seul l'état de l'analyse est écrit, la
    /// file et l'analyseur ne sont pas touchés.
    #[test]
    fn abort_while_panicking_only_ends_the_run() {
        struct Guard(TrObserver);
        impl Drop for Guard {
            fn drop(&mut self) {
                self.0.abort(RunStatus::Failed);
                assert_eq!(self.0.stats.unresolved, 0);
                assert_eq!(self.0.queued, 1);
            }
        }
        let (mut o, store, run) = observer(0..1);
        o.enqueue(Pending {
            seq: 0,
            indicator: Indicator::Continuity,
            program: 1,
            offset: 188,
            message: cc(1),
        });
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _g = Guard(o);
            panic!("panique voulue");
        }));
        assert!(r.is_err());
        store.flush().unwrap();
        let info = store.run_info(RunKind::Tr).unwrap().unwrap();
        assert_eq!((info.run, info.status), (run, RunStatus::Failed));
        assert!(store.tr_summary(run, &[]).unwrap().is_empty());
    }

    #[test]
    fn buckets_cover_the_span() {
        let (o, _, _) = observer(188..188 + 1_024 * 188);
        assert_eq!(o.bucket(0), 0);
        assert_eq!(o.bucket(188), 0);
        assert_eq!(o.bucket(188 + 188), 1);
        assert_eq!(o.bucket(188 + 1_023 * 188), 1_023);
        assert_eq!(o.bucket(u64::MAX), HIST_BUCKETS - 1);
        let (o, _, _) = observer(500..500);
        assert_eq!(o.bucket(10_000), 0);
    }

    /// Les deltas d'histogramme sont envoyés avant de dépasser un lot.
    #[test]
    fn histogram_deltas_stay_bounded() {
        let (mut o, store, run) = observer(0..8_193 * 188 * 4);
        for p in 0..8_193u64 {
            // Un PID et une tranche par occurrence : 8 193 tranches touchées.
            let m = occurrence(&CC_ERROR, Indicator::Continuity)
                .at(p * 188 * 4)
                .packet(p * 4)
                .pid(u16::try_from(p % 8_000).unwrap());
            o.resolve(Indicator::Continuity, m, None);
            assert!(o.hist.len() < MAX_BATCH_ROWS);
        }
        o.send_batch(true).unwrap();
        store.flush().unwrap();
        let h = store
            .tr_histogram(run, Indicator::Continuity, None, HIST_BUCKETS)
            .unwrap();
        assert_eq!(h.iter().sum::<u64>(), 8_193);
    }
}
