//! Observateur de passe TR 101 290 ([`TrObserver`]) : l'analyseur ([`TrAnalyzer`]) branché sur
//! les passes de `ma-ts` (indexation, ou passe `observe` d'une réanalyse : **le même** code), et
//! ses résultats écrits en base sous l'identifiant de son analyse.
//!
//! - **Occurrences** : chacune garde la position, le PID, le programme, l'arrivée et la cause que
//!   lui donne l'analyseur, et reçoit l'**image courante** de [`TsIndex::frame_at`] (règle
//!   unique des deux passes). Le programme de la recherche est celui du PID dans la carte de
//!   l'analyseur au moment de l'événement, sinon le premier programme de la PAT selon
//!   l'analyseur (C25). Sans aucun programme connu (avant la 1re PAT), l'occurrence n'a pas
//!   d'image : aucune image indexée ne peut commencer avant la PMT.
//! - **File d'attente d'image** : une occurrence attend que l'index ait publié une image qui
//!   commence après elle (`Pending`). La file est bornée à [`MAX_PENDING_OCCURRENCES`] : au-delà,
//!   la plus ancienne est écrite sans image et comptée dans `unresolved`. Les occurrences n'y
//!   sont pas dans l'ordre des paquets (un 2.4 sort huit PCR après le PCR jugé, à sa position) :
//!   la résolution ne suppose aucun ordre. Comme `Pending` est monotone en offset dans un
//!   programme (si `o` attend, tout `o' ≥ o` attend), une passe de résolution ne consulte
//!   l'index que pour les occurrences résolues et celles qui abaissent le seuil d'attente de leur
//!   programme ; les autres ne coûtent qu'une comparaison. Le curseur de `frame_at` évite toute
//!   lecture en base tant que l'image ne change pas (C12).
//! - **Résumé** par (indicateur, PID) : total exact, première et dernière occurrence **par
//!   numéro de paquet** (minimum et maximum, pas l'ordre d'arrivée), tenu ici et non par la
//!   sourdine du rapport ; **histogramme** : une tranche par occurrence,
//!   `(offset − début) × HIST_BUCKETS / (fin − début)`. Au plus 13 × 8 193 résumés ; les deltas
//!   d'histogramme sont envoyés au plus tard à 8 192 tranches touchées.
//! - **Lots** (`publish`) : états qui ont changé depuis le lot précédent, résumés modifiés,
//!   deltas d'histogramme, informations PCR closes ([`TrAnalyzer::take_pcr_info`]), puis
//!   l'avancement. Le coût suit ce qui a changé. Une clé d'état déjà émise garde sa ligne :
//!   les états sont remplacés clé par clé, jamais supprimés ; une clé que l'analyseur ne rend
//!   plus (PID passé dans un autre programme, PID retiré) garde son dernier état.
//! - **Détachement** : dès qu'une autre analyse Tr est lancée, l'observateur cesse tout travail
//!   et toute écriture (lot en cours abandonné, file vidée).
//! - **Fin** : `finish` clôt l'analyse en `Complete` ; `abort` (passe interrompue ou observateur
//!   en échec) écrit ce qu'il tient (file comprise, sans image) et la clôt en `Cancelled` ou
//!   `Failed`, résultats partiels gardés.
//! - Les informations ([`TrOutput::Info`]) vont au rapport telles quelles, sans résumé.

use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::sync::Arc;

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
    pending: VecDeque<Pending>,
    summaries: HashMap<SummaryKey, Summary>,
    dirty: Vec<SummaryKey>,
    hist: HashMap<(Indicator, Option<u16>, u32), u64>,
    sent: HashMap<StateKey, TrStateRow>,
    /// Seuil d'attente par programme pendant une passe de résolution.
    blocked: HashMap<u16, u64>,
    span: Range<u64>,
    stats: TrObserverStats,
}

impl std::fmt::Debug for TrObserver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrObserver")
            .field("reporter", &self.reporter)
            .field("pending", &self.pending.len())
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
            pending: VecDeque::new(),
            summaries: HashMap::new(),
            dirty: Vec::new(),
            hist: HashMap::new(),
            sent: HashMap::new(),
            blocked: HashMap::new(),
            span,
            stats: TrObserverStats::default(),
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
                            indicator,
                            program,
                            offset,
                            message,
                        }),
                        _ => self.resolve(indicator, message, None),
                    }
                }
            }
        }
        self.out = out;
    }

    /// File bornée : la plus ancienne part sans image quand la file est pleine.
    fn enqueue(&mut self, p: Pending) {
        if self.pending.len() >= MAX_PENDING_OCCURRENCES
            && let Some(old) = self.pending.pop_front()
        {
            self.stats.unresolved += 1;
            self.resolve(old.indicator, old.message, None);
        }
        self.pending.push_back(p);
        self.stats.pending_peak = self.stats.pending_peak.max(self.pending.len());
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

    /// Passe de résolution de la file : chaque occurrence dont l'image est décidable est écrite,
    /// les autres restent dans leur ordre. Avec `all_published`, rien ne reste.
    fn resolve_pending(&mut self, index: &TsIndex, all_published: bool) -> Result<(), StoreError> {
        self.blocked.clear();
        for _ in 0..self.pending.len() {
            let Some(p) = self.pending.pop_front() else {
                break;
            };
            if self.blocked.get(&p.program).is_some_and(|&b| b <= p.offset) {
                self.pending.push_back(p);
                continue;
            }
            let lookup = match index.frame_at(p.program, p.offset, all_published) {
                Ok(l) => l,
                Err(e) => {
                    self.pending.push_back(p);
                    return Err(e);
                }
            };
            match lookup {
                FrameLookup::Frame(k) => self.resolve(p.indicator, p.message, Some(k)),
                FrameLookup::BeforeFirst | FrameLookup::NoVideo => {
                    self.resolve(p.indicator, p.message, None);
                }
                FrameLookup::Pending if all_published => {
                    self.stats.unresolved += 1;
                    self.resolve(p.indicator, p.message, None);
                }
                FrameLookup::Pending => {
                    let b = self.blocked.entry(p.program).or_insert(p.offset);
                    *b = (*b).min(p.offset);
                    self.pending.push_back(p);
                }
            }
        }
        Ok(())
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

    /// Lot de ce qui a changé depuis le précédent : états, résumés, histogramme, PCR.
    fn send_batch(&mut self) -> Result<(), StoreError> {
        let mut b = TrBatch {
            states: self.state_changes(),
            ..TrBatch::default()
        };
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
        self.pending = VecDeque::new();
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
        self.send_batch()?;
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
        self.send_batch()?;
        if let Some(mut s) = self.sink.take() {
            s.flush()?;
        }
        self.reporter.complete(end)
    }

    fn abort(&mut self, status: RunStatus) {
        if self.sink.is_some() && self.reporter.check() {
            // Résultats partiels : la file part sans image.
            while let Some(p) = self.pending.pop_front() {
                self.stats.unresolved += 1;
                self.resolve(p.indicator, p.message, None);
            }
            let _ = self.send_batch();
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
        o.send_batch().unwrap();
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
        let left: Vec<u64> = o.pending.iter().map(|p| p.offset / 188).collect();
        assert_eq!(left, [len / 188 - 1, len / 188 - 2]);
        o.resolve_pending(index, true).unwrap();
        assert!(o.pending.is_empty());
        assert_eq!(o.stats.unresolved, 0);
        o.send_batch().unwrap();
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
        o.send_batch().unwrap();
        store.flush().unwrap();
        let h = store
            .tr_histogram(run, Indicator::Continuity, None, HIST_BUCKETS)
            .unwrap();
        assert_eq!(h.iter().sum::<u64>(), 8_193);
    }
}
