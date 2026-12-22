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
//! - **Ordre d'écriture** : toute sortie de l'analyseur (information ou occurrence) prend son rang
//!   de génération dans une file d'écriture unique ; seul son plus long préfixe prêt est écrit
//!   (après chaque événement, à chaque point de contrôle et à chaque lot). L'ordre des messages
//!   d'une analyse en base (`seq`) est donc toujours l'ordre de génération. Une sortie attend
//!   derrière une occurrence antérieure encore en attente d'image ; à la fin, tout est écrit.
//! - **Garantie de la réanalyse** (passe `observe`, index complet : le seul mode du produit,
//!   lancement `OnDemand` par défaut) : à chaque point de contrôle (`PacketObserver::checkpoint`,
//!   cadence de données : chaque bloc de `chunk_size` octets et tous les `PUBLISH_CHECK_PACKETS`
//!   créneaux) et à chaque lot, toute la file est résolue, définitivement (`frame_at` avec
//!   `all_published`) : rien n'est retenu au-delà d'un intervalle de contrôle, et l'ordre, les
//!   images et le contenu ne dépendent ni de l'horloge, ni de la compilation, ni de la charge.
//! - **Pendant l'indexation** (`Launch::WithIndex`, hors défaut) : la résolution suit l'index
//!   publié, donc l'horloge de sa publication. L'ordre reste celui de la génération et chaque
//!   image est la bonne (une recherche ne répond que décidée) ; mais une occurrence qui ne peut
//!   être résolue qu'à la fin (vidéo déclarée jamais indexée ; occurrence après le début de la
//!   dernière image d'une vidéo qui s'arrête) retient les sorties suivantes jusqu'à la fin : leur
//!   apparition en direct est retardée, jamais leur contenu ni leur ordre.
//! - **Mémoire** : au-delà de [`MAX_HELD_OUTPUTS`] sorties tenues (constaté aux points de
//!   contrôle et aux lots, où l'index est accessible ; entre deux, la file croît au plus des
//!   sorties d'un intervalle), l'occurrence en attente la plus ancienne est résolue sur l'index
//!   tel qu'il est (définitif s'il est complet ; sinon sans image si la recherche n'est pas
//!   décidée, `unresolved`). En réanalyse, ce filet n'est jamais atteint. **Pendant
//!   l'indexation** (`WithIndex`, que le produit n'utilise pas), il peut l'être : un déluge
//!   d'occurrences en attente d'une image jamais publiée écrit alors **les premières** sans
//!   image, celle de la première occurrence du résumé comprise.
//! - **File d'attente d'image** : une occurrence attend que l'index ait publié une image qui
//!   commence après elle (`Pending`). La file est bornée à [`MAX_PENDING_OCCURRENCES`] : au-delà,
//!   l'occurrence entrante est prête sans image (à son rang) et comptée dans `unresolved` ; les
//!   plus anciennes, dont la première du résumé, gardent leur place. Les occurrences n'y
//!   sont pas dans l'ordre des paquets (un 2.4 sort huit PCR après le PCR jugé, à sa position) :
//!   la résolution ne suppose aucun ordre. Comme `Pending` est monotone en offset dans un
//!   programme (si `o` attend, tout `o' ≥ o` attend), la file est **indexée par programme** :
//!   chaque programme bloqué garde un seuil (plus petit offset en attente) et une marque de
//!   l'index (vidéo par défaut, images publiées). À chaque lot, les marques sont relevées
//!   sous un seul verrou ([`TsIndex::marks_since`]) : O(1) si les générations de l'index n'ont
//!   pas bougé. Seuls sont revus les programmes dont la vidéo par défaut a de nouvelles images
//!   (coût O(vidéos), celui de la publication de l'indexeur), ou tous les programmes bloqués
//!   quand la structure a changé. Une marque inchangée avec vidéo par défaut vaut `Pending`
//!   sans recherche (les images publiées ne changent plus) ; sans vidéo par défaut, une
//!   recherche au seuil, après un changement de structure seulement, peut rendre `NoVideo`
//!   (définitif). Un programme revu repasse toute sa file ; sinon seules ses nouvelles
//!   occurrences sont examinées, une occurrence au-delà du seuil ne coûtant qu'une
//!   comparaison. Un programme bloqué sans nouvelle occurrence ni nouvelle marque ne coûte
//!   rien.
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
//!   les lignes changées depuis le relevé précédent partent. Une clé d'état déjà émise garde sa
//!   ligne : les états sont remplacés clé par clé, jamais supprimés ; une clé que l'analyseur ne
//!   rend plus (PID passé dans un autre programme, PID retiré) garde son dernier état.
//! - **Détachement** : dès qu'une autre analyse Tr est lancée, l'observateur cesse tout travail
//!   et toute écriture (lot en cours abandonné, file vidée).
//! - **Fin** : `finish` clôt l'analyse en `Complete` ; `abort` (passe interrompue ou observateur
//!   en échec) écrit ce qu'il tient (file comprise, sans image) et la clôt en `Cancelled` ou
//!   `Failed`, résultats partiels gardés. Pendant le déroulement d'une panique (`abort` appelé
//!   par un `Drop`), seul l'état de l'analyse est écrit : ni l'analyseur ni le puits ne sont
//!   touchés, leur état pouvant être incohérent.
//! - Les informations ([`TrOutput::Info`]) vont au rapport telles quelles, sans résumé.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ma_core::{Discontinuities, Indicator, Message, MessageSink};
use ma_store::{
    HIST_BUCKETS, HistDelta, MAX_BATCH_ROWS, OccurrencePos, ReadLane, RunId, RunKind, RunReporter,
    RunStatus, Store, StoreError, StoreSink, TrBatch, TrStateRow, TrSummaryRow,
};
use ma_ts::{FrameLookup, IndexGenerations, PacketFormat, PacketObserver, ScanEvent, TsIndex};

use crate::analyzer::{TrAnalyzer, TrOutput};
use crate::config::TrConfig;

/// Occurrences en attente d'image, au plus.
pub const MAX_PENDING_OCCURRENCES: usize = 65_536;

/// Sorties tenues au plus dans la file d'écriture (en attente d'image, ou prêtes derrière une
/// occurrence en attente) : au-delà, l'occurrence la plus ancienne est écrite sans image.
pub const MAX_HELD_OUTPUTS: usize = 2 * MAX_PENDING_OCCURRENCES;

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
    /// Sorties tenues dans la file d'écriture (en attente d'image, ou prêtes derrière une
    /// occurrence en attente), après la dernière écriture.
    pub held: usize,
    /// Plus longue file d'écriture constatée après une écriture.
    pub held_peak: usize,
    /// Occurrences résolues par le filet de la mémoire (file d'écriture au-delà de
    /// [`MAX_HELD_OUTPUTS`]) : seul ce filet les compte.
    pub evicted: u64,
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

/// Sortie de l'analyseur prête à écrire.
enum Ready {
    Info(Message),
    Occurrence {
        indicator: Indicator,
        message: Message,
        frame: Option<u32>,
    },
}

/// Place d'une sortie dans la file d'écriture : occurrence en attente de son image (programme de
/// sa file d'attente), ou sortie prête.
enum Slot {
    Waiting(u16),
    Ready(Ready),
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

/// Marque de l'index pour un programme : vidéo par défaut et images publiées.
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
    /// Occurrences en file, tous programmes confondus.
    queued: usize,
    /// Rang de génération de la prochaine sortie.
    next_seq: u64,
    /// File d'écriture, dans l'ordre de génération : sorties pas encore écrites, la première de
    /// rang `written`. Seul son plus long préfixe prêt est écrit.
    fifo: VecDeque<Slot>,
    written: u64,
    /// Programmes qui ont des occurrences pas encore examinées.
    fresh: BTreeSet<u16>,
    /// Programmes bloqués, par vidéo par défaut de leur marque ; `blind` : bloqués sans vidéo
    /// de référence connue (revus seulement quand la structure de l'index change).
    watch: HashMap<u16, BTreeSet<u16>>,
    blind: BTreeSet<u16>,
    /// Dernières marques relevées de l'index : générations, vidéos par défaut, images
    /// publiées.
    known: Option<IndexGenerations>,
    references: HashMap<u16, u16>,
    published: HashMap<u16, u32>,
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
    /// Recherches de contrôle d'un constat d'attente (programme sans vidéo par défaut, après
    /// un changement de structure).
    probes: u64,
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
            queued: 0,
            next_seq: 0,
            fifo: VecDeque::new(),
            written: 0,
            fresh: BTreeSet::new(),
            watch: HashMap::new(),
            blind: BTreeSet::new(),
            known: None,
            references: HashMap::new(),
            published: HashMap::new(),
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
            probes: 0,
            state_rows: 0,
        }
    }

    /// Discontinuités déclarées hors bande : voir [`TrAnalyzer::set_discontinuities`].
    #[must_use]
    pub fn with_discontinuities(mut self, d: &Arc<Discontinuities>) -> TrObserver {
        self.analyzer.set_discontinuities(d);
        self
    }

    /// Limites reconstituées : voir [`TrAnalyzer::set_soft_boundaries`].
    #[must_use]
    pub fn with_soft_boundaries(mut self, b: &Arc<[u64]>) -> TrObserver {
        self.analyzer.set_soft_boundaries(b);
        self
    }

    #[must_use]
    pub fn stats(&self) -> TrObserverStats {
        self.stats
    }

    /// Sorties de l'analyseur, chacune à son rang dans la file d'écriture : informations
    /// prêtes, occurrences dans la file d'attente d'image (ou prêtes sans image si aucun
    /// programme n'est connu) ; puis le préfixe prêt est écrit.
    fn take_outputs(&mut self) {
        if self.out.is_empty() {
            return;
        }
        let fallback = self.analyzer.reference_program();
        let mut out = std::mem::take(&mut self.out);
        for o in out.drain(..) {
            match o {
                TrOutput::Info(m) => self.ready(Ready::Info(m)),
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
                        _ => self.ready(Ready::Occurrence {
                            indicator,
                            message,
                            frame: None,
                        }),
                    }
                }
            }
        }
        self.out = out;
        self.flush_ready();
    }

    /// Sortie prête, au rang suivant de la file d'écriture.
    fn ready(&mut self, r: Ready) {
        self.next_seq += 1;
        self.fifo.push_back(Slot::Ready(r));
    }

    /// Écrit le plus long préfixe prêt de la file d'écriture, dans l'ordre de génération.
    fn flush_ready(&mut self) {
        self.write_prefix();
        self.stats.held = self.fifo.len();
        self.stats.held_peak = self.stats.held_peak.max(self.fifo.len());
    }

    fn write_prefix(&mut self) {
        while matches!(self.fifo.front(), Some(Slot::Ready(_))) {
            let Some(Slot::Ready(r)) = self.fifo.pop_front() else {
                unreachable!("préfixe prêt");
            };
            self.written += 1;
            match r {
                Ready::Info(m) => self.push(m),
                Ready::Occurrence {
                    indicator,
                    message,
                    frame,
                } => self.resolve(indicator, message, frame),
            }
        }
    }

    /// Filet de la mémoire : au-delà de [`MAX_HELD_OUTPUTS`] sorties tenues, l'occurrence en
    /// attente la plus ancienne (celle qui retient le reste) est résolue sur l'index tel qu'il
    /// est (`complete` : définitif, sinon `Pending` ⇒ sans image, `unresolved`), puis le
    /// préfixe prêt est écrit. Appelé aux points de contrôle et aux lots (où l'index est
    /// accessible) : entre deux, la file croît au plus des sorties d'un intervalle de contrôle.
    fn bound(&mut self, index: &TsIndex, complete: bool) -> Result<(), StoreError> {
        self.flush_ready();
        while self.fifo.len() > MAX_HELD_OUTPUTS {
            let Some(&Slot::Waiting(program)) = self.fifo.front() else {
                break;
            };
            let seq = self.written;
            let q = self.queues.get_mut(&program).expect("file du programme");
            let at = q
                .items
                .iter()
                .position(|p| p.seq == seq)
                .expect("occurrence en attente dans sa file");
            let p = q.items.remove(at).expect("occurrence");
            if q.items.is_empty() {
                let q = self.queues.remove(&program).expect("file");
                self.unwatch(program, q.blocked.as_ref());
                self.fresh.remove(&program);
            }
            self.lookups += 1;
            self.stats.evicted += 1;
            let frame = match index.frame_at(ReadLane::Analysis, program, p.offset, complete)? {
                FrameLookup::Frame(k) => Some(k),
                FrameLookup::BeforeFirst | FrameLookup::NoVideo => None,
                FrameLookup::Pending => {
                    self.stats.unresolved += 1;
                    None
                }
            };
            self.settle(p, frame);
            self.flush_ready();
        }
        Ok(())
    }

    /// Met l'occurrence en attente d'image, à son rang de la file d'écriture. File d'attente
    /// bornée à [`MAX_PENDING_OCCURRENCES`] : pleine, l'occurrence **entrante** est prête sans
    /// image (à son rang, `unresolved`) ; les premières d'un déluge gardent la leur (la première
    /// du résumé, celle que l'on ouvre), sauf filet de la mémoire sous `WithIndex`. En
    /// réanalyse, la file est vidée à chaque point de contrôle et n'approche jamais de ce
    /// plafond ; pendant l'indexation, il dépend de la publication de l'index (horloge).
    fn enqueue(&mut self, mut p: Pending) {
        if self.queued >= MAX_PENDING_OCCURRENCES {
            self.stats.unresolved += 1;
            self.ready(Ready::Occurrence {
                indicator: p.indicator,
                message: p.message,
                frame: None,
            });
            return;
        }
        p.seq = self.next_seq;
        self.next_seq += 1;
        self.fifo.push_back(Slot::Waiting(p.program));
        self.fresh.insert(p.program);
        let q = self.queues.entry(p.program).or_default();
        q.items.push_back(p);
        q.fresh += 1;
        self.queued += 1;
        self.stats.pending_peak = self.stats.pending_peak.max(self.queued);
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
            // Programme de la recherche d'image (C25) : celui du message, à défaut le programme
            // de repli ; seulement avec une image, que lui seul permet de relire.
            program: m.decode_idx.and(m.program),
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

    fn unwatch(&mut self, program: u16, b: Option<&Blocked>) {
        match b.map(|b| b.mark.0) {
            Some(Some(pid)) => {
                if let Some(set) = self.watch.get_mut(&pid) {
                    set.remove(&program);
                    if set.is_empty() {
                        self.watch.remove(&pid);
                    }
                }
            }
            Some(None) => {
                self.blind.remove(&program);
            }
            None => {}
        }
    }

    /// Marque d'un programme d'après le dernier relevé : vidéo par défaut, images publiées.
    fn mark_of(&self, program: u16) -> Mark {
        let video = self.references.get(&program).copied();
        let published = video
            .and_then(|pid| self.published.get(&pid).copied())
            .unwrap_or(0);
        (video, published)
    }

    /// Relève les marques de l'index (un verrou, O(1) si rien n'a changé) et rend les programmes
    /// bloqués dont le constat est à revoir : tous si la structure a changé, sinon ceux dont la
    /// vidéo par défaut a de nouvelles images. Coût O(vidéos) quand des images ont été
    /// publiées (le prix de la publication de l'indexeur), O(bloqués) quand la structure a
    /// changé.
    fn refresh(&mut self, index: &TsIndex) -> BTreeSet<u16> {
        let Some(m) = index.marks_since(self.known) else {
            return BTreeSet::new();
        };
        self.known = Some(m.generations);
        let structure = m.references.is_some();
        if let Some(r) = m.references {
            self.references = r.into_iter().collect();
        }
        let published: HashMap<u16, u32> = m.published.into_iter().collect();
        let mut changed = BTreeSet::new();
        if structure {
            changed.extend(self.blind.iter().copied());
            changed.extend(self.watch.values().flatten().copied());
        } else {
            for (pid, n) in &published {
                if self.published.get(pid) != Some(n)
                    && let Some(set) = self.watch.get(pid)
                {
                    changed.extend(set.iter().copied());
                }
            }
        }
        self.published = published;
        changed
    }

    /// Le constat d'attente de `program` tient-il encore ? Marque inchangée avec une vidéo par
    /// défaut : oui, sans recherche (les images publiées ne changent plus). Sans vidéo par
    /// défaut (revu seulement après un changement de structure) : une recherche au seuil,
    /// qui peut rendre `NoVideo`, définitif.
    fn still_blocked(
        &mut self,
        index: &TsIndex,
        program: u16,
        b: Blocked,
    ) -> Result<bool, StoreError> {
        let mark = self.mark_of(program);
        if mark != b.mark {
            return Ok(false);
        }
        if mark.0.is_some() {
            return Ok(true);
        }
        self.probes += 1;
        Ok(index.frame_at(ReadLane::Analysis, program, b.min, false)? == FrameLookup::Pending)
    }

    /// Passe de résolution. Les programmes bloqués dont la marque a changé sont revus (toute
    /// leur file) ; les autres n'examinent que leurs nouvelles occurrences ; un programme
    /// bloqué sans nouvelle occurrence ni nouvelle marque ne coûte rien. Avec `all_published`,
    /// toute la file est résolue. Les occurrences résolues prennent leur rang dans la file
    /// d'écriture, dont le préfixe prêt est écrit.
    fn resolve_pending(&mut self, index: &TsIndex, all_published: bool) -> Result<(), StoreError> {
        let work: Vec<u16> = if all_published {
            self.watch.clear();
            self.blind.clear();
            self.fresh.clear();
            let mut v: Vec<u16> = self.queues.keys().copied().collect();
            v.sort_unstable();
            for program in &v {
                if let Some(q) = self.queues.get_mut(program) {
                    q.blocked = None;
                    q.fresh = q.items.len();
                }
            }
            v
        } else {
            for program in self.refresh(index) {
                let Some(b) = self.queues.get(&program).and_then(|q| q.blocked) else {
                    continue;
                };
                if !self.still_blocked(index, program, b)? {
                    self.unwatch(program, Some(&b));
                    if let Some(q) = self.queues.get_mut(&program) {
                        q.blocked = None;
                        q.fresh = q.items.len();
                    }
                    self.fresh.insert(program);
                }
            }
            std::mem::take(&mut self.fresh).into_iter().collect()
        };
        let mut resolved: Vec<(Pending, Option<u32>, bool)> = Vec::new();
        let mut result = Ok(());
        for program in work {
            let Some(mut q) = self.queues.remove(&program) else {
                continue;
            };
            let was_blocked = q.blocked;
            let n = q.fresh.min(q.items.len());
            let todo: Vec<Pending> = q.items.drain(q.items.len() - n..).collect();
            q.fresh = 0;
            for p in todo {
                self.visits += 1;
                if result.is_err() || q.blocked.as_ref().is_some_and(|b| b.min <= p.offset) {
                    q.items.push_back(p);
                    continue;
                }
                // Marque du relevé du lot, antérieur à la recherche : une image publiée entre
                // les deux fera revoir le programme au lot suivant.
                let mark = self.mark_of(program);
                self.lookups += 1;
                match index.frame_at(ReadLane::Analysis, program, p.offset, all_published) {
                    Ok(FrameLookup::Frame(k)) => resolved.push((p, Some(k), false)),
                    Ok(FrameLookup::BeforeFirst | FrameLookup::NoVideo) => {
                        resolved.push((p, None, false));
                    }
                    Ok(FrameLookup::Pending) if all_published => resolved.push((p, None, true)),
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
            if q.items.is_empty() {
                self.unwatch(program, q.blocked.as_ref());
            } else {
                if was_blocked.is_none()
                    && let Some(b) = q.blocked
                {
                    match b.mark.0 {
                        Some(pid) => {
                            self.watch.entry(pid).or_default().insert(program);
                        }
                        None => {
                            self.blind.insert(program);
                        }
                    }
                }
                if result.is_err() {
                    // Rien n'est perdu : le programme sera revu au prochain lot.
                    q.fresh = q.items.len();
                    self.fresh.insert(program);
                }
                self.queues.insert(program, q);
            }
        }
        for (p, frame, unresolved) in resolved {
            if unresolved {
                self.stats.unresolved += 1;
            }
            self.settle(p, frame);
        }
        self.flush_ready();
        result
    }

    /// Occurrence en attente résolue : prête à son rang de la file d'écriture.
    fn settle(&mut self, p: Pending, frame: Option<u32>) {
        self.queued -= 1;
        let at = usize::try_from(p.seq - self.written).expect("rang dans la file d'écriture");
        self.fifo[at] = Slot::Ready(Ready::Occurrence {
            indicator: p.indicator,
            message: p.message,
            frame,
        });
    }

    /// Toute la file, sans image, puis toute la file d'écriture dans l'ordre de génération (fin
    /// interrompue).
    fn drain_queues(&mut self) {
        let all: Vec<Pending> = std::mem::take(&mut self.queues)
            .into_values()
            .flat_map(|q| q.items)
            .collect();
        self.fresh.clear();
        self.watch.clear();
        self.blind.clear();
        for p in all {
            self.stats.unresolved += 1;
            self.settle(p, None);
        }
        self.flush_ready();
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
        self.queued = 0;
        self.fifo = VecDeque::new();
        self.fresh = BTreeSet::new();
        self.watch = HashMap::new();
        self.blind = BTreeSet::new();
        self.summaries = HashMap::new();
        self.dirty = Vec::new();
        self.hist = HashMap::new();
        self.sent = HashMap::new();
    }
}

impl PacketObserver for TrObserver {
    fn reference_time(&mut self, time: Option<(u16, i64)>) {
        self.analyzer.reference_time(time);
    }

    fn event(&mut self, ev: &ScanEvent<'_>, arrival: Option<i64>) {
        if self.sink.is_none() {
            return;
        }
        self.analyzer.event(ev, arrival, &mut self.out);
        self.take_outputs();
    }

    /// Index complet (passe `observe`, réanalyse) : toute la file est résolue, définitivement,
    /// à chaque point de contrôle (cadence de données) : rien n'attend, l'ordre et les images ne
    /// dépendent ni de l'horloge ni de la charge. Pendant l'indexation : le filet de la mémoire
    /// seul.
    fn checkpoint(&mut self, index: &TsIndex, _done: u64) -> Result<(), StoreError> {
        if self.sink.is_none() {
            return Ok(());
        }
        if !self.reporter.check() {
            self.detach();
            return Ok(());
        }
        let complete = index.progress().complete;
        if complete {
            self.resolve_pending(index, true)?;
        }
        self.bound(index, complete)
    }

    fn publish(&mut self, index: &TsIndex, done: u64) -> Result<(), StoreError> {
        if self.sink.is_none() {
            return Ok(());
        }
        if !self.reporter.check() {
            self.detach();
            return Ok(());
        }
        let complete = index.progress().complete;
        self.resolve_pending(index, complete)?;
        self.bound(index, complete)?;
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
        debug_assert!(self.fifo.is_empty(), "file d'écriture vidée à la fin");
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
    use crate::messages::{CC_ERROR, PCR_ACCURACY_VBR, info, occurrence};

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
            index.frame_at(ReadLane::Analysis, 1, tail, false).unwrap(),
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
        let frame = |p: u64| match index
            .frame_at(ReadLane::Analysis, 1, p * 188, true)
            .unwrap()
        {
            FrameLookup::Frame(k) => Some(k),
            _ => None,
        };
        assert_eq!(s[0].total, 4);
        assert_eq!(s[0].first.decode_idx, frame(500));
        assert!(s[0].first.decode_idx.is_some());
        assert_eq!(s[0].last.decode_idx, frame(len / 188 - 1));
    }

    /// Identifiants et paquets des messages de l'analyse, dans l'ordre de la base (`seq`).
    fn written(o: &mut TrObserver, store: &Store) -> Vec<(String, Option<u64>)> {
        o.sink.as_mut().unwrap().flush().unwrap();
        store
            .messages(
                &ma_store::MessageFilter {
                    families: vec![ma_core::Family::Tr101290],
                    ..ma_store::MessageFilter::default()
                },
                ma_store::PageFrom::Start,
                100,
            )
            .unwrap()
            .into_iter()
            .map(|m| (m.id, m.packet))
            .collect()
    }

    /// Ordre d'écriture = ordre de génération, qu'un lot (cadence d'horloge murale) tombe ou non
    /// entre une occurrence et une information qui la suit : sans lot, l'occurrence attend la
    /// fin ; avec un lot, elle est résolue avant l'information ; les deux bases sont identiques.
    /// Une information générée derrière une occurrence encore en attente d'image attend avec
    /// elle ; sans rien devant elle, elle est écrite aussitôt.
    #[test]
    fn written_order_is_generation_order_whatever_the_publications() {
        let path = ma_testkit::corpus_file("tr_cc");
        let (file, format, start) = ma_ts::probe(&path).unwrap();
        let (mut o, store, _run) = observer(0..1);
        let mut f = ma_ts::TsFile::start(file, format, start, Arc::clone(&store));
        f.join().unwrap();
        let index = f.index();
        let tail = f.reader().len() / 188 - 1;
        let vbr = || TrOutput::Info(info(&PCR_ACCURACY_VBR).pid(0x100));
        let occ = |p: u64| TrOutput::Occurrence {
            indicator: Indicator::Continuity,
            message: cc(p).program(1),
        };
        let run = |publish: bool| {
            let (mut o, store, _run) = observer(0..1);
            o.out.push(occ(500));
            o.take_outputs();
            if publish {
                o.resolve_pending(index, false).unwrap();
            }
            o.out.push(vbr());
            o.take_outputs();
            o.resolve_pending(index, true).unwrap();
            written(&mut o, &store)
        };
        let expected = vec![
            ("tr-cc-error".to_owned(), Some(500)),
            ("tr-pcr-accuracy-vbr".to_owned(), None),
        ];
        assert_eq!(run(true), expected, "lot entre les deux");
        assert_eq!(run(false), expected, "sans lot");
        // Une information sans rien devant elle part aussitôt ; derrière une occurrence en
        // attente (fin du fichier, image pas encore publiée), elle attend la fin avec elle.
        o.out.push(vbr());
        o.take_outputs();
        assert_eq!(o.written, 1);
        o.out.push(occ(tail));
        o.out.push(vbr());
        o.take_outputs();
        o.resolve_pending(index, false).unwrap();
        assert_eq!((o.written, o.fifo.len()), (1, 2));
        o.resolve_pending(index, true).unwrap();
        assert_eq!((o.written, o.fifo.len()), (3, 0));
        let ids: Vec<Option<u64>> = written(&mut o, &store).into_iter().map(|m| m.1).collect();
        assert_eq!(ids, [None, Some(tail), None]);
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

    /// N1 : des milliers de programmes bloqués, sans nouvelle image ni nouvelle structure ⇒ un
    /// lot ne fait aucune recherche d'image, aucune lecture en base, n'examine aucune
    /// occurrence. Programmes sans vidéo connue (3 000) et programme à vidéo, bloqué en fin
    /// d'index publié.
    #[test]
    fn blocked_programs_cost_nothing_without_new_marks() {
        let path = ma_testkit::corpus_file("tr_cc");
        let (file, format, start) = ma_ts::probe(&path).unwrap();
        let (mut o, store, _run) = observer(0..1);
        let mut f = ma_ts::TsFile::start(file, format, start, Arc::clone(&store));
        f.join().unwrap();
        let index = f.index();
        let packets = f.reader().len() / 188;
        for program in 1_000..4_000u16 {
            o.enqueue(Pending {
                seq: 0,
                indicator: Indicator::Continuity,
                program,
                offset: 188,
                message: cc(1),
            });
        }
        for p in packets - 100..packets {
            o.enqueue(Pending {
                seq: 0,
                indicator: Indicator::Continuity,
                program: 1,
                offset: p * 188,
                message: cc(p),
            });
        }
        o.resolve_pending(index, false).unwrap();
        assert_eq!(o.queued, 3_100, "tout attend");
        assert_eq!(o.blind.len(), 3_000);
        assert_eq!(o.watch.values().map(BTreeSet::len).sum::<usize>(), 1);
        let before = (o.visits, o.lookups, o.probes, index.frame_reads());
        for _ in 0..10 {
            o.resolve_pending(index, false).unwrap();
        }
        assert_eq!(
            (o.visits, o.lookups, o.probes, index.frame_reads()),
            before,
            "un lot sans changement de l'index ne coûte rien"
        );
        o.resolve_pending(index, true).unwrap();
        assert_eq!(o.queued, 0);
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
