//! Contrôle de fond d'un MPD ([`DashControl`], spec M8 §3.3) : équivalent DASH de
//! [`crate::ott::ManifestControl`], une fois par ouverture, sans relire le MPD.
//!
//! - **Ordre** : fenêtres et reconstitution d'un direct ([`Phase1`]), puis lecture des index
//!   `sidx` (vidéo, audio, autres), puis sondage des inits et des segments. Un seul groupe de [`NET_CONNECTIONS`] fils sert le tout : un index
//!   lent n'en occupe qu'un, les autres avancent. Un index partagé (même fichier, `@indexRange` et
//!   init) est lu une fois, un index déjà lu par la session ne l'est pas. Un fichier n'est
//!   sondé qu'après son premier index, rendu ([`ControlEvent::Indexed`]) ou illisible ; ses autres
//!   index (autre `@indexRange` ou init) peuvent être rendus après ce sondage.
//! - **Têtes** ([`head`], [`heads`]) : un segment vidéo (fMP4 ou TS) est lu par sa tête, en une
//!   requête qui donne aussi sa présence, sa taille et sa durée (`HEAD` en plus si la réponse tait
//!   la taille) ; les sous-segments d'un `SegmentBase` le sont après le sondage de leur fichier.
//!   L'init d'une Representation vidéo ou audio est lu avant ses segments.
//! - **Sondage du reste** : `HEAD`, sinon début de la ressource ([`probe_job`]) ; le fichier d'un
//!   `SegmentBase` est sondé une fois, quel que soit le nombre de Representations qui le lisent.
//! - **Direct** : segments d'un modèle à `@duration` réduits à la fenêtre calculée ; ceux que la
//!   reconstitution trouve hors du MPD ne sont ni comptés ni jugés ici. Des segments absents à un
//!   bord de la fenêtre ne sont tolérés que dans la limite de ce que le direct explique (temps
//!   écoulé, publication en cours) ; au-delà, chacun est un défaut ([`Run::judge_edges`]).
//! - **Durées mesurées** : celles du `sidx`. Un segment de modèle à `@duration` (le MPD n'y
//!   donne qu'une durée nominale) est mesuré par le `sidx` placé en tête du segment, s'il le couvre
//!   entier ; sans lui, il n'est pas mesuré. Les timelines et les listes sont jugées à la lecture
//!   du MPD (`ma_dash::check`) : pas de second message ici.
//! - **Débit** (`DASH.CHECK.09`) : [`check_bandwidth`].
//! - **Bornes** : [`MAX_PROBES`] segments et têtes, [`MAX_INIT_BYTES`] par init, [`MAX_SIDX_COMPARISONS`] références
//!   (`dash-control-capped`), messages par Representation et par identifiant ([`Capped`] : une Representation toute absente ne tait pas les
//!   autres ; ce qui est tu est dit, de la gravité des messages tus), [`INDEX_DEADLINE`] par index.
//! - **Mémoire** : un index lu attend la taille de son fichier pour être jugé. Tant que ce fichier
//!   est en sondage, aucun autre de ses index n'est lu ([`Run::parked`]) : hors du budget de
//!   [`DashIndexes`], restent au plus, par fichier, le premier index et ceux alors en vol. D'une
//!   tête ne restent que ses faits ; les débuts gardés pour l'alignement comptent dans
//!   [`MAX_PROBES`], les inits lus et non encore utilisés sont au plus [`QUEUED`].
//! - **Annulation** : vue à chaque tranche d'attente ([`SLICE`]) et dans chaque boucle ; les
//!   messages déjà rendus restent.

mod align;
mod bandwidth;
mod declared;
mod head;
mod heads;

use std::collections::hash_map::Entry;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use ma_core::{MsgDef, Param, Severity};
use ma_dash::messages::{
    DASH_FINDINGS_CAPPED, DASH_INDEX_UNREACHABLE, DASH_REPRESENTATION_DURATION_MISMATCH,
    DASH_SEGMENT_DURATION_DEVIATION, sub_family,
};
use ma_dash::{
    AddressingKind, DateTime, Finding, Nanos, RepRef, SegmentBaseDecl, SegmentRef, Segmenter,
    closed_periods, duration_mismatch, sub,
};
use ma_io::{IoError, NetErrorKind};
use url::Url;

use self::align::{Start, Starts};
use self::bandwidth::{Overflow, Timed, average, check_bandwidth};
use self::head::{Deadline, Head, HeadJob, Init, MAX_INIT_BYTES, Reads};
use self::heads::{Facts, Group, declared_start, ns_to_90k};
use super::reconstruct::{Cuts, DashClock, PROBE_BUDGET, Phase1, SystemClock};
use super::sidx::IndexKey;
use super::variant::{
    Limits, MAX_SIDX_COMPARISONS, Place, byte_range, is_index_finding, not_kept,
    representation_chain, ticks_ns,
};
use super::{
    Container, DashIndexes, DashModel, DashSegments, IndexState, SidxError, SidxIndex, locate,
    read_sidx_index, situate,
};
use crate::messages::{
    DASH_BANDWIDTH_EXCEEDED, DASH_BANDWIDTH_MEASURED, DASH_BANDWIDTH_UNCHECKED,
    DASH_CONTROL_CAPPED, DASH_INIT_UNREACHABLE, DASH_LIVE_EDGE_MISSING, DASH_REP_NOT_COPIED,
    DASH_SEGMENT_EMPTY, DASH_SEGMENT_UNREACHABLE,
};
use crate::ott::capped::Capped;
use crate::ott::control::{
    Job, PROBE_PANIC, Pool, QUEUED, SLICE, fraction, probe_job, probe_segment,
};
use crate::ott::hls::{MAX_MANIFEST_SEGMENTS, error_code, net_kind};
use crate::ott::{
    ControlEvent, ControlOptions, HEAD_PROBE_BYTES, InitInfo, MAX_SEGMENTS, NET_CONNECTIONS,
    OttManifest, RECONSTRUCT_MAX, shown_url,
};
use crate::registry::Resolver;

/// Segments sondés au plus par contrôle : une Representation qui n'y tient plus n'est pas sondée
/// (`dash-control-capped`).
const MAX_PROBES: u64 = MAX_MANIFEST_SEGMENTS;

/// Délai d'un index, en plus de ceux de chaque requête : [`super::MAX_SIDX_FETCHES`] requêtes d'un
/// serveur lent ne doivent pas occuper une connexion des heures.
const INDEX_DEADLINE: Duration = Duration::from_mins(5);

/// Segments absents tolérés à un bord de la fenêtre d'un direct, au-delà de ce que le temps écoulé
/// explique : décalage d'horloge et délai de publication ou de retrait.
const EDGE_MARGIN: usize = 2;

/// Part de la progression donnée à la phase 1 d'un direct.
const PHASE1_SHARE: f32 = 0.2;

/// Nanosecondes par seconde : unité des instants calculés sur le MPD.
const NS: u32 = 1_000_000_000;

/// Contrôle de fond d'un MPD (voir le module).
#[derive(Debug, Clone, Copy)]
pub struct DashControl;

impl DashControl {
    /// Contrôle `manifest` et rend ses résultats à `sink` au fil de l'eau ; rend la main dès que
    /// `cancel` est levé, sans [`ControlEvent::Progress`] à 1. `opts.only` : cette variante
    /// seule. Les index sont cherchés dans `indexes` et y sont gardés ; le corps entier d'un
    /// serveur sans `Range` y est repris si la session a créé son cache
    /// ([`DashIndexes::whole_files`]) avant le contrôle. Sans effet sur un manifeste HLS. La
    /// fenêtre d'un direct est calculée à l'heure de la machine.
    pub fn run(
        manifest: &OttManifest,
        opts: &ControlOptions,
        indexes: &DashIndexes,
        resolver: &Arc<dyn Resolver>,
        cancel: &AtomicBool,
        sink: &mut dyn FnMut(ControlEvent),
    ) {
        Self::run_at(
            manifest,
            opts,
            indexes,
            resolver,
            cancel,
            &SystemClock,
            sink,
        );
    }

    /// [`Self::run`] à l'heure de `clock`. La fenêtre garde celle de la 1re lecture, faite par ce
    /// contrôle, un autre ou une ouverture avec les mêmes `indexes` ; l'horloge n'est relue que pour
    /// juger des segments absents au début de la fenêtre.
    pub fn run_at(
        manifest: &OttManifest,
        opts: &ControlOptions,
        indexes: &DashIndexes,
        resolver: &Arc<dyn Resolver>,
        cancel: &AtomicBool,
        clock: &dyn DashClock,
        sink: &mut dyn FnMut(ControlEvent),
    ) {
        let Some(m) = manifest.dash() else { return };
        let mut run = Run::new(m, opts, indexes, cancel, sink);
        run.advance(0.0);
        if run.cancelled() {
            return;
        }
        run.now = m.is_live().then(|| indexes.live_time(clock));
        run.clock = Some(clock);
        run.local_copy = manifest.local_copy.is_some();
        let finished = run
            .phase1(opts, resolver)
            .and_then(|()| run.scan(opts.only))
            .map(|()| run.put_first(opts.first))
            .and_then(|()| run.probe(resolver));
        run.finish(finished.is_some());
    }
}

impl<'a> Run<'a> {
    fn new(
        m: &'a DashModel,
        opts: &ControlOptions,
        indexes: &'a DashIndexes,
        cancel: &'a AtomicBool,
        sink: &'a mut dyn FnMut(ControlEvent),
    ) -> Run<'a> {
        Run {
            m,
            closed: closed_periods(&m.mpd),
            sg: m.segmenter(),
            now: None,
            clock: None,
            indexes,
            cancel,
            sink,
            capped: Capped::new(),
            cuts: Cuts::default(),
            progress: -1.0,
            before: 0.0,
            done: 0,
            total: 0,
            targets: Vec::new(),
            sets: Vec::new(),
            tolerance_ms: opts.align_tolerance_ms,
            groups: VecDeque::new(),
            reading: HashMap::new(),
            ready: VecDeque::new(),
            files: HashMap::new(),
            parked: HashMap::new(),
            plain: VecDeque::new(),
            started: VecDeque::new(),
            cursor: None,
            live: HashMap::new(),
            compared: 0,
            uncompared: 0,
            max_probes: MAX_PROBES,
            probed: 0,
            local_copy: false,
            to_look: MAX_PROBES,
            unread_heads: 0,
            cut_heads: 0,
            cut_inits: 0,
        }
    }
}

/// Representation contrôlée.
struct Target {
    r: RepRef,
    /// `SegmentBase` : fichier et déclaration.
    base: Option<(Url, SegmentBaseDecl)>,
    /// Son fichier sert aussi une Representation d'une autre Period.
    across_periods: bool,
    index: Option<Arc<SidxIndex>>,
    /// Vidéo lue par ses têtes (hors `WebM`) : sa variante et son groupe ([`Run::sets`]).
    variant: Option<u32>,
    group: Option<usize>,
    /// Cible à laquelle ses instants déclarés ont été comparés à la lecture du MPD.
    compared: Option<usize>,
    /// Vidéo ou audio en MP4 : init lu, pas seulement sondé.
    read_init: bool,
    /// Init lu, le temps de ses segments.
    init: Option<Arc<InitInfo>>,
    /// Serveur de l'init sans `Range`.
    no_range: bool,
}

/// Representation dont les segments sont en cours de sondage.
#[allow(clippy::struct_excessive_bools)] // états indépendants
struct Live {
    /// `None` : un seul segment, `whole`.
    segs: Option<DashSegments>,
    whole: Option<SegmentRef>,
    /// Taille de chaque segment, et durée mesurée en nanosecondes.
    sizes: Vec<Option<u64>>,
    measured: Vec<Option<u64>>,
    left: usize,
    measure: bool,
    /// Sous-segments d'un `SegmentBase` : son fichier et leurs plages (débit et durées déjà jugés
    /// d'après l'index).
    parts: Option<(Url, Vec<ma_dash::ByteRange>)>,
    /// Têtes à lire, et ce qu'elles ont dit.
    facts: Option<Facts>,
    /// Pas d'init déclaré : il est dans les segments.
    own_init: bool,
    /// Serveur sans `Range` : les têtes suivantes ne sont pas lues.
    stopped: bool,
    /// Une tête au moins n'a pas été lue pour cela.
    skipped: bool,
    /// Segments d'un direct absents du serveur ou vides, jugés à la fin ([`Run::judge_edges`]).
    absent: Vec<(usize, Missing)>,
}

/// Segment d'un direct que le serveur n'a pas donné.
enum Missing {
    /// Refusé (404, 410).
    Gone(NetErrorKind),
    /// Servi sans aucun octet : à la fin d'une fenêtre, créé et pas encore écrit.
    Empty,
}

impl Missing {
    fn gone(&self) -> bool {
        matches!(self, Missing::Gone(_))
    }
}

impl Live {
    fn get(&self, rank: usize) -> Option<SegmentRef> {
        match &self.segs {
            Some(s) => s.get(rank as u64),
            None => self.whole.clone(),
        }
    }
}

/// Ce que sonde une tâche.
#[derive(Clone, Copy)]
enum What {
    Init(usize),
    /// Fichier d'un `SegmentBase` (URL de la tâche).
    File,
    Segment(usize, usize),
}

enum Work {
    Index {
        key: IndexKey,
        file: Url,
        decl: Box<SegmentBaseDecl>,
    },
    Probe {
        what: What,
        job: Job,
    },
    /// Tête du segment `rank` de la cible `t`.
    Head {
        t: usize,
        rank: usize,
        job: HeadJob,
    },
    /// Init de la cible `t`.
    Init {
        t: usize,
        url: Url,
        range: Option<ma_dash::ByteRange>,
    },
}

enum Done {
    Index(Result<SidxIndex, SidxError>),
    Probe(Result<Option<u64>, IoError>),
    Head(Result<Head, IoError>),
    Init(Result<Init, IoError>),
}

/// Sondage d'un fichier `SegmentBase`, partagé par ses Representations.
enum FileState {
    Waiting(Vec<usize>),
    Done(Result<Option<u64>, NetErrorKind>),
}

struct Run<'a> {
    m: &'a DashModel,
    /// Period closes d'un direct.
    closed: Vec<bool>,
    sg: Segmenter<'a>,
    /// Heure de la fenêtre d'un MPD dynamique.
    now: Option<DateTime>,
    /// Horloge relue pour juger les segments absents.
    clock: Option<&'a dyn DashClock>,
    indexes: &'a DashIndexes,
    cancel: &'a AtomicBool,
    sink: &'a mut dyn FnMut(ControlEvent),
    capped: Capped<RepRef>,
    /// Bornes atteintes par la phase 1.
    cuts: Cuts,
    progress: f32,
    /// Part de la phase 1 dans la progression.
    before: f32,
    done: usize,
    total: usize,
    targets: Vec<Target>,
    /// Representations vidéo de chaque `AdaptationSet`, comparées entre elles.
    sets: Vec<Group>,
    tolerance_ms: f64,
    /// Index à lire, dans l'ordre, avec les Representations qui les partagent.
    groups: VecDeque<(IndexKey, Vec<usize>)>,
    /// Index en cours de lecture : ceux qui l'attendent.
    reading: HashMap<IndexKey, Vec<usize>>,
    /// Sondages prêts, avant tout nouvel index (fichiers dont l'index est lu).
    ready: VecDeque<Work>,
    files: HashMap<Url, FileState>,
    /// Index à lire de chaque fichier en sondage, repris dès qu'il est fini.
    parked: HashMap<Url, Vec<(IndexKey, Vec<usize>)>>,
    /// Representations dont les segments restent à sonder, et (cible, rang suivant) en cours.
    plain: VecDeque<usize>,
    /// Celles dont l'init est lu, avant toute autre : au plus [`QUEUED`] inits en mémoire.
    started: VecDeque<usize>,
    cursor: Option<(usize, usize)>,
    live: HashMap<usize, Live>,
    /// Références de `sidx` comparées aux Period, et Representations écartées par la borne.
    compared: u64,
    uncompared: u64,
    /// Borne des segments et des têtes ([`MAX_PROBES`]), et ceux déjà comptés.
    max_probes: u64,
    probed: u64,
    /// Le MPD est celui d'une copie locale, et les fichiers qu'il reste à y chercher au plus
    /// ([`Run::absent_from_copy`]).
    local_copy: bool,
    to_look: u64,
    /// Representations dont des têtes ne sont pas lues, ou ne montrent pas d'image ; inits trop
    /// grands.
    unread_heads: u64,
    cut_heads: u64,
    cut_inits: u64,
}

impl Run<'_> {
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    /// `None` si `cancel` est levé (sortie par `?`).
    fn check(&self) -> Option<()> {
        (!self.cancelled()).then_some(())
    }

    /// Progression `p`, rendue seulement si elle avance d'au moins 0,1 %.
    fn advance(&mut self, p: f32) {
        if p >= self.progress + 0.001 {
            self.progress = p;
            (self.sink)(ControlEvent::Progress(p));
        }
    }

    /// `n` unités de travail finies. 1 est réservé à la fin du contrôle.
    fn step(&mut self, n: usize) {
        self.done += n;
        let done = self.before + (1.0 - self.before) * fraction(self.done, self.total);
        self.advance(done.min(0.998));
    }

    /// Phase 1 : fenêtres et reconstitution d'un MPD dynamique ; rien pour un autre.
    fn phase1(&mut self, opts: &ControlOptions, resolver: &Arc<dyn Resolver>) -> Option<()> {
        if let Some(now) = self.now {
            let (sink, progress) = (&mut *self.sink, &mut self.progress);
            let mut relay = |e| match e {
                ControlEvent::Progress(p) => {
                    let p = p * PHASE1_SHARE;
                    if p >= *progress + 0.001 {
                        *progress = p;
                        sink(ControlEvent::Progress(p));
                    }
                }
                e => sink(e),
            };
            let bounds = (&mut self.capped, &mut self.cuts);
            Phase1::new((self.m, now), resolver, self.cancel, bounds, &mut relay)
                .run(opts.only, opts.reconstruct_live)?;
            self.before = self.progress.max(0.0);
        }
        (self.sink)(ControlEvent::ReconstructionDone);
        Some(())
    }

    /// Segments de `r`, dans la fenêtre du direct.
    fn segments(&mut self, r: RepRef) -> Result<DashSegments, Finding> {
        let at = self.m.segments_at(&mut self.sg, r, self.now);
        at.map(|(segs, _)| segs)
    }

    /// Constat de la cible `t`, dans la borne de son message ; un constat d'index que la session a déjà
    /// dit n'est ni redit ni compté.
    fn note(&mut self, t: usize, f: &Finding) {
        if is_index_finding(f.def.id) && !self.indexes.first_time(self.targets[t].r, f.def.id) {
            return;
        }
        let r = self.targets[t].r;
        if self.capped.admit(r, f.def.id, f.severity) {
            let msg = situate(self.m, r, f);
            (self.sink)(ControlEvent::Message(msg));
        }
    }

    /// Constat situé sur la Representation `t` ; `line` : celle de son `SegmentURL`.
    fn finding(
        &self,
        t: usize,
        line: Option<u32>,
        (def, severity, sub_family): (&'static MsgDef, Severity, &'static str),
        params: Vec<(&'static str, Param)>,
    ) -> Finding {
        let mut pos = self.m.rep(self.targets[t].r).pos.clone();
        if let Some(l) = line {
            (pos.line, pos.end_line) = (l, l);
        }
        Finding {
            pos,
            def,
            severity,
            sub_family,
            params,
        }
    }

    fn bandwidth_info(&mut self, t: usize, def: &'static MsgDef, p: Vec<(&'static str, Param)>) {
        let f = self.finding(t, None, (def, Severity::Info, sub::DECLARED), p);
        self.note(t, &f);
    }

    fn unreachable(
        &mut self,
        t: usize,
        segment: Option<(u64, Option<u32>)>,
        kind: &NetErrorKind,
        url: Option<&Url>,
    ) {
        let (code, status) = error_code(kind);
        let mut params = vec![
            ("error", Param::Text(code.to_owned())),
            ("status", Param::UInt(status)),
        ];
        let def = match segment {
            Some((n, _)) => {
                params.push(("segment", Param::UInt(n)));
                &DASH_SEGMENT_UNREACHABLE
            }
            None => &DASH_INIT_UNREACHABLE,
        };
        if let Some(u) = url {
            params.push(("uri", Param::Text(shown_url(u))));
        }
        let line = segment.and_then(|(_, l)| l);
        let f = self.finding(t, line, (def, Severity::Error, sub::REACHABILITY), params);
        self.note(t, &f);
    }

    /// Constat du contrôle entier, situé sur la racine.
    fn capped_control(&mut self, what: &str, skipped: u64, limit: u64) {
        self.bounded(Severity::Warning, what, skipped, limit);
    }

    fn bounded(&mut self, severity: Severity, what: &str, skipped: u64, limit: u64) {
        if skipped == 0 {
            return;
        }
        let f = Finding {
            pos: self.m.mpd.pos.clone(),
            def: &DASH_CONTROL_CAPPED,
            severity,
            sub_family: sub::REACHABILITY,
            params: vec![
                ("what", Param::Text(what.to_owned())),
                ("skipped", Param::UInt(skipped)),
                ("limit", Param::UInt(limit)),
            ],
        };
        (self.sink)(ControlEvent::Message(f.to_message()));
    }

    /// Messages de fin (rendus aussi après une annulation) ; `finished` : contrôle complet.
    fn finish(mut self, finished: bool) {
        self.capped_control("reconstruct", self.cuts.budget, PROBE_BUDGET);
        let (side, limit) = (self.cuts.side, u64::from(RECONSTRUCT_MAX));
        self.bounded(Severity::Info, "reconstruct_side", side, limit);
        let (table, limit) = (self.cuts.table, u64::from(MAX_SEGMENTS));
        self.bounded(Severity::Info, "reconstruct_table", table, limit);
        self.capped_control("references", self.uncompared, MAX_SIDX_COMPARISONS);
        self.capped_control("heads", self.unread_heads, self.max_probes);
        self.capped_control("head_bytes", self.cut_heads, HEAD_PROBE_BYTES);
        self.capped_control("inits", self.cut_inits, MAX_INIT_BYTES);
        let (model, sink) = (self.m, &mut *self.sink);
        self.capped.close(self.cancel, |o| {
            let def = &DASH_FINDINGS_CAPPED;
            let f = Finding {
                pos: o
                    .place
                    .map_or(&model.mpd.pos, |r| &model.rep(r).pos)
                    .clone(),
                def,
                severity: o.severity,
                sub_family: sub_family(def),
                params: vec![
                    ("message", Param::Text(o.id.to_owned())),
                    ("omitted", Param::UInt(o.count)),
                ],
            };
            sink(ControlEvent::Message(match o.place {
                Some(r) => situate(model, r, &f),
                None => f.to_message(),
            }));
        });
        if finished {
            self.advance(1.0);
        }
    }

    /// Representations à contrôler, leur travail compté.
    fn scan(&mut self, only: Option<u32>) -> Option<()> {
        let m = self.m;
        let only = only.map(|v| m.variant_reps.get(v as usize).copied());
        // Period qui lisent chaque fichier `SegmentBase`, hors de `only` aussi.
        let mut periods: HashMap<Url, BTreeSet<u32>> = HashMap::new();
        let mut groups: HashMap<IndexKey, usize> = HashMap::new();
        let mut skipped = 0u64;
        // Segments de la base du dernier groupe.
        let mut base_segs: Option<DashSegments> = None;
        let videos = (0u32..)
            .zip(&m.variant_reps)
            .map(|(n, r)| (Some(n), true, r));
        let audios = m.rendition_reps.iter().map(|r| (None, true, r));
        let others = m.other_reps.iter().map(|r| (None, false, r));
        for (variant, media, &r) in videos.chain(audios).chain(others) {
            self.check()?;
            // Adressage incalculable : déjà signalé à l'ouverture.
            let Ok(segs) = self.segments(r) else {
                continue;
            };
            let file = segs.file();
            if let Some(file) = &file {
                periods.entry(file.clone()).or_default().insert(r.period);
            }
            if only.is_some_and(|o| o != Some(r)) {
                continue;
            }
            if self.local_copy
                && let Some(online) = self.absent_from_copy(&segs)?
            {
                self.not_copied(r, online);
                continue;
            }
            let t = self.targets.len();
            let container = m.container(r);
            let mut target = Target {
                r,
                base: None,
                across_periods: false,
                index: None,
                variant: variant.filter(|_| container != Container::WebM),
                group: None,
                compared: None,
                read_init: media && container == Container::Mp4,
                init: None,
                no_range: false,
            };
            let init = init_of(&segs, target.read_init).is_some();
            if let (Some(file), Some(decl)) = (&file, segs.base()) {
                target.base = Some((file.clone(), decl.clone()));
                self.targets.push(target);
                // Index, puis fichier.
                self.total += 2;
                let key = IndexKey::new(file, decl);
                if let Some(&g) = groups.get(&key) {
                    self.groups[g].1.push(t);
                } else {
                    groups.insert(key.clone(), self.groups.len());
                    self.groups.push_back((key, vec![t]));
                }
            } else {
                // Ni adressage ni `BaseURL` : la base est le MPD, déjà signalé à l'ouverture.
                if file.as_ref() == Some(&m.location) {
                    continue;
                }
                let count = if file.is_some() { 1 } else { segs.len() };
                if self.probed.saturating_add(count) > self.max_probes {
                    skipped += 1;
                    continue;
                }
                self.probed += count;
                self.total += usize::try_from(count).unwrap_or(usize::MAX);
                self.targets.push(target);
                self.plain.push_back(t);
            }
            self.total += usize::from(init);
            if self.targets[t].variant.is_some() {
                self.join_group(t, &segs, &mut base_segs)?;
            }
        }
        for t in &mut self.targets {
            t.across_periods = t
                .base
                .as_ref()
                .and_then(|(file, _)| periods.get(file))
                .is_some_and(|p| p.len() > 1);
        }
        let groups: Vec<Vec<u32>> = self.sets.iter().map(|g| self.variants(g)).collect();
        if !groups.is_empty() {
            (self.sink)(ControlEvent::AlignmentGroups(groups));
        }
        self.capped_control("segments", skipped, self.max_probes);
        Some(())
    }

    /// Representation d'une copie locale dont aucun segment n'y est : `Some(vrai)` si ses adresses
    /// désignent encore le serveur, `Some(faux)` si leurs fichiers manquent tous (modèle partagé avec
    /// une Representation copiée). Un seul fichier présent, init compris, et ceux qui manquent
    /// restent des erreurs. `None` : annulé.
    #[allow(clippy::option_option)] // annulation, puis réponse
    fn absent_from_copy(&mut self, segs: &DashSegments) -> Option<Option<bool>> {
        // `None` : adresse distante ; sinon le fichier est là, ou non.
        let present = |u: &Url| match u.scheme() {
            "http" | "https" => None,
            "file" => Some(u.to_file_path().is_ok_and(|p| p.is_file())),
            _ => Some(false),
        };
        let whole = segs.file();
        let count = if whole.is_some() { 1 } else { segs.len() };
        let mut online = count > 0;
        for k in 0..count {
            if k % 256 == 0 {
                self.check()?;
            }
            // Au-delà de la borne, jugée comme une Representation copiée.
            let Some(left) = self.to_look.checked_sub(1) else {
                return Some(None);
            };
            self.to_look = left;
            let url = whole.clone().or_else(|| segs.get(k).map(|s| s.uri));
            match url.as_ref().map(present) {
                Some(None) => {}
                Some(Some(true)) => return Some(None),
                _ => online = false,
            }
        }
        if online {
            return Some(Some(true));
        }
        let init = segs.init().and_then(|(u, _)| present(&u));
        Some((count > 0 && init != Some(true)).then_some(false))
    }

    /// Constat unique d'une Representation absente de la copie locale.
    fn not_copied(&mut self, r: RepRef, online: bool) {
        let f = Finding {
            pos: self.m.rep(r).pos.clone(),
            def: &DASH_REP_NOT_COPIED,
            severity: Severity::Info,
            sub_family: sub::REACHABILITY,
            params: vec![(
                "online",
                Param::Text(if online { "yes" } else { "no" }.to_owned()),
            )],
        };
        if self.capped.admit(r, f.def.id, f.severity) {
            (self.sink)(ControlEvent::Message(situate(self.m, r, &f)));
        }
    }

    /// Demande d'abord les index et les segments de la suite de la variante `first` ; l'ordre du MPD
    /// est gardé pour le reste, et pour les cibles elles-mêmes (la base des groupes n'en dépend pas).
    fn put_first(&mut self, first: Option<u32>) {
        let Some(&r) = first.and_then(|v| self.m.variant_reps.get(v as usize)) else {
            return;
        };
        let (chain, _) = representation_chain(self.m, r);
        let chain: HashSet<RepRef> = chain.into_iter().map(|(r, _)| r).collect();
        let wanted = |t: &usize| chain.contains(&self.targets[*t].r);
        self.groups
            .make_contiguous()
            .sort_by_key(|(_, all)| !all.iter().any(wanted));
        self.plain.make_contiguous().sort_by_key(|t| !wanted(t));
    }

    /// Range la cible vidéo `t` dans le groupe de son `AdaptationSet`, et compare ses instants
    /// déclarés à ceux de la base (un `SegmentBase` : quand son index est lu).
    fn join_group(
        &mut self,
        t: usize,
        segs: &DashSegments,
        base_segs: &mut Option<DashSegments>,
    ) -> Option<()> {
        let r = self.targets[t].r;
        let set = (r.period, r.set);
        // Les Representations d'un `AdaptationSet` se suivent.
        if self.sets.last().is_none_or(|g| g.set != set) {
            self.sets.push(Group::new(set));
            *base_segs = Some(segs.clone());
        }
        let g = self.sets.len() - 1;
        self.sets[g].members.push(t);
        self.targets[t].group = Some(g);
        let base = self.sets[g].members[0];
        let indexed = |t: usize| self.targets[t].base.is_some();
        match base_segs {
            Some(b) if t != base && !indexed(t) && !indexed(base) => {
                self.targets[t].compared = Some(base);
                self.compare_declared(t, segs, base, b)
            }
            _ => Some(()),
        }
    }

    /// Lit les index et sonde tout ; `None` si `cancel` est levé, ou sans plus aucun fil.
    fn probe(&mut self, resolver: &Arc<dyn Resolver>) -> Option<()> {
        let resolver = Arc::clone(resolver);
        let files = self.indexes.known_files();
        let pool = Pool::new(NET_CONNECTIONS, "ma-dash-control", move |w: &Work, stop| {
            let reads = |stop| Reads {
                resolver: resolver.as_ref(),
                files: files.as_deref(),
                stop,
            };
            match w {
                Work::Index { file, decl, .. } => {
                    let limited: Arc<dyn Resolver> = Arc::new(Deadline {
                        inner: Arc::clone(&resolver),
                        until: Instant::now() + INDEX_DEADLINE,
                    });
                    Done::Index(read_sidx_index(
                        file,
                        decl,
                        &limited,
                        files.as_deref(),
                        stop,
                    ))
                }
                Work::Probe { what, job } => {
                    let read = match what {
                        What::Segment(..) => probe_segment(resolver.as_ref(), job, stop),
                        What::Init(_) | What::File => probe_job(resolver.as_ref(), job, stop),
                    };
                    Done::Probe(read.map(|(size, _)| size))
                }
                Work::Head { job, .. } => Done::Head(reads(stop).head(job)),
                Work::Init { url, range, .. } => {
                    Done::Init(reads(stop).init(url, range.and_then(byte_range)))
                }
            }
        });
        let mut in_flight = 0usize;
        loop {
            while in_flight < QUEUED {
                self.check()?;
                let Some(w) = self.next()? else { break };
                pool.jobs.as_ref()?.send(w).ok()?;
                in_flight += 1;
            }
            if in_flight == 0 {
                return Some(());
            }
            self.check()?;
            match pool.results.recv_timeout(SLICE) {
                Ok((w, r)) => {
                    in_flight -= 1;
                    self.settle(w, r)?;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return None,
            }
        }
    }

    /// Tâche suivante (`Some(None)` : plus aucune pour l'instant) ; `None` : annulé.
    #[allow(clippy::option_option)] // annulation, puis fin de la file
    fn next(&mut self) -> Option<Option<Work>> {
        loop {
            self.check()?;
            if let Some(w) = self.ready.pop_front() {
                return Some(Some(w));
            }
            if let Some((key, group)) = self.groups.pop_front() {
                if let Some(w) = self.request_index(key, group)? {
                    return Some(Some(w));
                }
                continue;
            }
            let Some((t, rank)) = self.cursor else {
                if let Some(t) = self.started.pop_front() {
                    self.open(t)?;
                } else if let Some(t) = self.plain.pop_front() {
                    if let Some(w) = self.init_work(t) {
                        return Some(Some(w));
                    }
                    self.open(t)?;
                } else {
                    return Some(None);
                }
                continue;
            };
            let Some(live) = self.live.get_mut(&t).filter(|l| rank < l.sizes.len()) else {
                self.cursor = None;
                continue;
            };
            self.cursor = Some((t, rank + 1));
            let video = live.facts.is_some();
            let sap = live.facts.as_ref().is_some_and(|f| f.wants_sap(rank));
            if live.stopped && live.parts.is_some() {
                live.skipped = true;
                self.segment_done(t, rank, None, None)?;
                continue;
            }
            let place = match &live.parts {
                Some((file, parts)) => Some((file.clone(), parts.get(rank).copied(), false)),
                None => live.get(rank).map(|s| (s.uri, s.range, s.invalid)),
            };
            match place {
                Some((url, range, false)) => {
                    // Serveur sans `Range` : une plage n'est plus que sondée.
                    if (!video && !live.measure) || (live.stopped && range.is_some()) {
                        live.skipped |= video;
                        return Some(Some(probe(What::Segment(t, rank), url, range)));
                    }
                    let job = HeadJob {
                        url,
                        range: range.and_then(byte_range),
                        init: self.targets[t].init.clone(),
                        own_init: live.own_init,
                        video,
                        sap,
                        measure: live.measure,
                    };
                    return Some(Some(Work::Head { t, rank, job }));
                }
                // `SegmentURL` fautif : déjà signalé, taille inconnue.
                Some(_) => {}
                // Adresse incalculable.
                None => {
                    let segment = Some((rank as u64, None));
                    self.unreachable(t, segment, &NetErrorKind::Protocol, None);
                }
            }
            self.segment_done(t, rank, None, None)?;
        }
    }

    /// Lecture (ou sondage) de l'init de `t`, s'il en a un.
    fn init_work(&mut self, t: usize) -> Option<Work> {
        let segs = self.segments(self.targets[t].r).ok()?;
        let read = self.targets[t].read_init;
        let (url, range) = init_of(&segs, read)?;
        Some(if read {
            Work::Init { t, url, range }
        } else {
            probe(What::Init(t), url, range)
        })
    }

    /// Commence le sondage des segments de `t`, son init lu ; `None` : annulé.
    fn open(&mut self, t: usize) -> Option<()> {
        let r = self.targets[t].r;
        let Ok(segs) = self.segments(r) else {
            return self.close(t, Starts::default());
        };
        if self.targets[t].base.is_some() {
            return self.open_indexed(t, &segs);
        }
        let whole = segs.file().map(|uri| SegmentRef {
            rank: 0,
            number: None,
            time: None,
            start: Nanos(0),
            duration: self.period(r).unwrap_or(Nanos(0)),
            uri,
            range: None,
            line: None,
            invalid: false,
        });
        let count = if whole.is_some() {
            1
        } else {
            usize::try_from(segs.len()).unwrap_or(usize::MAX)
        };
        if count == 0 {
            return self.close(t, Starts::default());
        }
        let measure =
            segs.kind() == AddressingKind::TemplateNumber && self.m.container(r) == Container::Mp4;
        let facts = self.targets[t].variant.is_some().then(|| {
            let starts = Starts {
                all: (0..count as u64)
                    .map(|k| declared_start(&segs, k))
                    .collect(),
                frame: None,
                segs: whole.is_none().then(|| segs.clone()),
            };
            self.facts(t, &segs, starts)
        });
        let own_init = segs.init().is_none();
        self.live.insert(
            t,
            Live {
                segs: whole.is_none().then_some(segs),
                whole,
                sizes: vec![None; count],
                measured: vec![None; if measure { count } else { 0 }],
                left: count,
                measure,
                parts: None,
                facts,
                own_init,
                stopped: false,
                skipped: false,
                absent: Vec::new(),
            },
        );
        self.cursor = Some((t, 0));
        Some(())
    }

    /// Sous-segments vidéo d'un `SegmentBase`, son fichier sondé : ceux de la Period, jusqu'au 1er
    /// au-delà de la fin du fichier (déjà dit). L'index est repris de la session.
    fn open_indexed(&mut self, t: usize, segs: &DashSegments) -> Option<()> {
        let target = &self.targets[t];
        let (Some((file, decl)), Some(_)) = (target.base.clone(), target.variant) else {
            return self.close(t, Starts::default());
        };
        let Some(i) = self.indexes.find(target.r, &IndexKey::new(&file, &decl)) else {
            // Index illisible : déjà dit.
            let lost = self.indexes.state(target.r) == IndexState::NotKept;
            self.unread_heads += u64::from(lost);
            return self.close(t, Starts::default());
        };
        // Un index que beaucoup de Representations se partagent : ni relu ni recopié sans borne.
        let compared = self.compared.saturating_add(i.segments.len() as u64);
        if compared > MAX_SIDX_COMPARISONS {
            self.unread_heads += 1;
            return self.close(t, Starts::default());
        }
        self.compared = compared;
        let size = match self.files.get(&file) {
            // Déjà dit : aucune tête à y lire.
            Some(FileState::Done(Err(_))) => return self.close(t, Starts::default()),
            Some(FileState::Done(Ok(Some(size)))) => *size,
            _ => u64::MAX,
        };
        let offset = i128::try_from(ticks_ns(
            decl.presentation_time_offset.unwrap_or(0),
            decl.timescale.unwrap_or(1),
        ))
        .unwrap_or(i128::MAX);
        let mut starts = Starts::default();
        let mut parts = Vec::new();
        for (_, s) in self.kept(t, &i) {
            self.check()?;
            if parts.len() == starts.all.len() && s.range.end_incl < size {
                parts.push(s.range);
            }
            let at = i128::try_from(ticks_ns(s.start, i.timescale)).unwrap_or(i128::MAX);
            starts.all.push(Start {
                declared: at.checked_sub(offset).and_then(ns_to_90k),
                measured: None,
            });
        }
        // Les débuts gardés comptent, lus ou non : ils attendent peut-être ceux d'une base figée.
        let probed = self.probed.saturating_add(starts.all.len() as u64);
        if probed > self.max_probes {
            self.unread_heads += 1;
            return self.close(t, Starts::default());
        }
        self.probed = probed;
        let count = parts.len();
        // Sans `Range`, chaque tête ferait relire tout ce qui la précède.
        let unread = self.targets[t].no_range;
        if unread || count == 0 {
            self.unread_heads += u64::from(unread && count > 0);
            return self.close(t, starts);
        }
        self.total += count;
        let facts = self.facts(t, segs, starts);
        self.live.insert(
            t,
            Live {
                segs: None,
                whole: None,
                sizes: vec![None; count],
                measured: Vec::new(),
                left: count,
                measure: false,
                parts: Some((file, parts)),
                own_init: self.targets[t].init.is_none(),
                facts: Some(facts),
                stopped: false,
                skipped: false,
                absent: Vec::new(),
            },
        );
        self.cursor = Some((t, 0));
        Some(())
    }

    fn period(&self, r: RepRef) -> Option<Nanos> {
        self.m.mpd.periods[r.period as usize].resolved_duration
    }

    /// Rend l'index de chaque Representation de `group` que la session connaît ; pour les autres,
    /// sa lecture, remise à plus tard si le fichier est en sondage.
    #[allow(clippy::option_option)] // comme `next`
    fn request_index(&mut self, key: IndexKey, group: Vec<usize>) -> Option<Option<Work>> {
        let mut waiting = Vec::new();
        for t in group {
            match self.indexes.find(self.targets[t].r, &key) {
                Some(i) => self.indexed(t, &i)?,
                None => waiting.push(t),
            }
        }
        let first = waiting.first().and_then(|&t| self.targets[t].base.clone());
        let Some((file, decl)) = first else {
            return Some(None);
        };
        if matches!(self.files.get(&file), Some(FileState::Waiting(_))) {
            self.parked.entry(file).or_default().push((key, waiting));
            return Some(None);
        }
        self.reading.insert(key.clone(), waiting);
        Some(Some(Work::Index {
            key,
            file,
            decl: Box::new(decl),
        }))
    }

    /// Index `i` de `t` : rendu, constats, durées et débit, puis sondage du fichier.
    fn indexed(&mut self, t: usize, i: &Arc<SidxIndex>) -> Option<()> {
        self.check()?;
        let Some((file, decl)) = self.targets[t].base.clone() else {
            return Some(());
        };
        (self.sink)(ControlEvent::Indexed {
            rep: self.targets[t].r,
            index: Arc::clone(i),
        });
        if let Some(f) = i.finding(&decl) {
            self.note(t, &f);
        }
        let compared = self.compared.saturating_add(i.segments.len() as u64);
        if compared > MAX_SIDX_COMPARISONS {
            self.uncompared += 1;
        } else {
            self.compared = compared;
            self.judge_index(t, i, &decl)?;
            self.targets[t].index = Some(Arc::clone(i));
        }
        self.step(1);
        self.request_file(t, file)
    }

    /// Sonde le fichier de `t`, ou reprend son sondage.
    fn request_file(&mut self, t: usize, file: Url) -> Option<()> {
        match self.files.get_mut(&file) {
            Some(FileState::Waiting(all)) => all.push(t),
            Some(FileState::Done(r)) => {
                let r = r.clone();
                return self.file_done(t, &file, &r);
            }
            None => {
                self.files.insert(file.clone(), FileState::Waiting(vec![t]));
                self.ready.push_front(probe(What::File, file, None));
            }
        }
        Some(())
    }

    /// Fichier de `t` sondé : absent, ou plus court que ce que dit son index ; puis son init et ses
    /// têtes.
    fn file_done(
        &mut self,
        t: usize,
        file: &Url,
        r: &Result<Option<u64>, NetErrorKind>,
    ) -> Option<()> {
        let index = self.targets[t].index.take();
        match (r, index) {
            (Err(k), Some(_)) => self.unreachable(t, Some((0, None)), k, Some(file)),
            // Sans index, aucun segment à citer.
            (Err(k), None) => self.index_unreachable(t, k, file),
            (Ok(Some(size)), Some(i)) => {
                let beyond = self
                    .kept(t, &i)
                    .position(|(_, s)| s.range.end_incl >= *size);
                if let Some(rank) = beyond {
                    let segment = Some((rank as u64, None));
                    self.unreachable(t, segment, &NetErrorKind::Protocol, Some(file));
                }
            }
            (Ok(_), _) => {}
        }
        self.step(1);
        if r.is_err() {
            return self.without_file(t, file);
        }
        self.plain.push_back(t);
        Some(())
    }

    /// Fichier de `t` injoignable, dit : il reste à lire son init, si le MPD le place ailleurs.
    fn without_file(&mut self, t: usize, file: &Url) -> Option<()> {
        let read = self.targets[t].read_init;
        let segs = self.segments(self.targets[t].r).ok();
        let init = segs.and_then(|s| init_of(&s, read));
        if init.is_some_and(|(url, _)| url != *file) {
            self.plain.push_back(t);
            return Some(());
        }
        self.close(t, Starts::default())
    }

    fn index_unreachable(&mut self, t: usize, kind: &NetErrorKind, file: &Url) {
        let Some((_, decl)) = &self.targets[t].base else {
            return;
        };
        let (code, status) = error_code(kind);
        let f = Finding {
            pos: decl.pos.clone(),
            def: &DASH_INDEX_UNREACHABLE,
            severity: Severity::Error,
            sub_family: sub::REACHABILITY,
            params: vec![
                ("error", Param::Text(code.to_owned())),
                ("status", Param::UInt(status)),
                ("uri", Param::Text(shown_url(file))),
            ],
        };
        self.note(t, &f);
    }

    /// Segments de `i` de la Period de `t` (mêmes que l'ouverture de la Representation), dans
    /// l'ordre des références, avec leur place.
    fn kept<'i>(
        &self,
        t: usize,
        i: &'i SidxIndex,
    ) -> impl Iterator<Item = (Place, &'i super::SidxSegment)> + use<'i> {
        let target = &self.targets[t];
        let limits = target
            .base
            .as_ref()
            .map(|(_, d)| Limits::new(d, i.timescale, self.period(target.r)));
        i.segments.iter().filter_map(move |s| {
            let place = limits.as_ref()?.place(s);
            (place != Place::Outside).then_some((place, s))
        })
    }

    /// Résultat d'une tâche ; `None` : annulé.
    fn settle(&mut self, w: Work, r: Option<Done>) -> Option<()> {
        match w {
            Work::Index { key, file, .. } => {
                let read = match r {
                    Some(Done::Index(i)) => i,
                    _ => Err(SidxError::Net(NetErrorKind::Protocol)),
                };
                let waiting = self.reading.remove(&key).unwrap_or_default();
                match read {
                    Err(SidxError::Net(NetErrorKind::Cancelled)) => None,
                    Ok(i) => self.index_read(&key, &waiting, &Arc::new(i)),
                    Err(e) => {
                        for t in waiting {
                            self.check()?;
                            self.index_failed(t, &e, &file)?;
                        }
                        Some(())
                    }
                }
            }
            Work::Probe { what, job } => {
                let out = match r {
                    Some(Done::Probe(o)) => o,
                    _ => Err(IoError::InvalidData(PROBE_PANIC)),
                };
                self.probed(what, &job.url, read_or_stop(out)?)
            }
            Work::Head { t, rank, job } => {
                let out = match r {
                    Some(Done::Head(o)) => o,
                    _ => Err(IoError::InvalidData(PROBE_PANIC)),
                };
                match read_or_stop(out)? {
                    Ok(h) => {
                        let (size, duration) = (h.size, h.duration);
                        if h.unranged
                            && job.range.is_some()
                            && let Some(live) = self.live.get_mut(&t)
                        {
                            live.stopped = true;
                        }
                        self.head_read(t, rank, h);
                        self.segment_done(t, rank, size, duration)
                    }
                    Err(k) => self.probed(What::Segment(t, rank), &job.url, Err(k)),
                }
            }
            Work::Init { t, url, .. } => {
                let out = match r {
                    Some(Done::Init(o)) => o,
                    _ => Err(IoError::InvalidData(PROBE_PANIC)),
                };
                let out = read_or_stop(out)?;
                let probed = out.as_ref().map(|_| None).map_err(Clone::clone);
                if let Ok(i) = out {
                    self.init_read(t, i, &url);
                }
                self.probed(What::Init(t), &url, probed)
            }
        }
    }

    fn index_read(&mut self, key: &IndexKey, waiting: &[usize], i: &Arc<SidxIndex>) -> Option<()> {
        for &t in waiting {
            if !self.indexes.share(self.targets[t].r, key.clone(), i)
                && let Some((_, decl)) = &self.targets[t].base
            {
                let f = not_kept(self.indexes, decl);
                self.note(t, &f);
            }
            self.indexed(t, i)?;
        }
        Some(())
    }

    /// Index illisible : la Representation garde sa ligne, et son fichier est sondé, sauf si
    /// c'est lui qui n'a pas répondu.
    fn index_failed(&mut self, t: usize, e: &SidxError, file: &Url) -> Option<()> {
        self.indexes.fail(self.targets[t].r, e.clone());
        let found = match &self.targets[t].base {
            Some((_, decl)) => e.finding(decl),
            None => None,
        };
        self.step(1);
        if let Some(f) = found {
            self.note(t, &f);
            self.request_file(t, file.clone())
        } else {
            self.index_unreachable(t, &e.net_kind(), file);
            self.step(1);
            self.without_file(t, file)
        }
    }

    fn probed(
        &mut self,
        what: What,
        url: &Url,
        out: Result<Option<u64>, NetErrorKind>,
    ) -> Option<()> {
        match what {
            What::Init(t) => {
                if let Err(k) = &out {
                    self.unreachable(t, None, k, Some(url));
                }
                self.started.push_back(t);
                self.step(1);
                Some(())
            }
            What::File => {
                let known = FileState::Done(out.clone());
                if let Some(FileState::Waiting(all)) = self.files.insert(url.clone(), known) {
                    for t in all {
                        self.check()?;
                        self.file_done(t, url, &out)?;
                    }
                }
                // Ses index en attente reprennent leur place, devant les autres.
                for group in self.parked.remove(url).into_iter().flatten().rev() {
                    self.groups.push_front(group);
                }
                Some(())
            }
            What::Segment(t, rank) => {
                if let Err(k) = &out {
                    let live = self.live.get_mut(&t);
                    let gone = matches!(k, NetErrorKind::Status(404 | 410));
                    if let Some(live) = live.filter(|_| gone && self.now.is_some())
                        && live.segs.as_ref().is_some_and(is_template)
                    {
                        live.absent.push((rank, Missing::Gone(k.clone())));
                    } else {
                        self.lost_segment(t, rank, k, Some(url));
                    }
                }
                self.segment_done(t, rank, out.ok().flatten(), None)
            }
        }
    }

    fn lost_segment(&mut self, t: usize, rank: usize, k: &NetErrorKind, url: Option<&Url>) {
        let s = self.live.get(&t).and_then(|l| l.get(rank));
        let number = s.as_ref().and_then(|s| s.number).unwrap_or(rank as u64);
        let line = s.as_ref().and_then(|s| s.line);
        let url = url.or(s.as_ref().map(|s| &s.uri));
        self.unreachable(t, Some((number, line)), k, url);
    }

    /// Segments absents (404, 410) ou, à la fin seulement, encore vides ([`Missing`]) d'un
    /// direct en modèle, `t` finie : des défauts, sauf une suite que le direct explique, dite par
    /// une information :
    ///
    /// - au début, ceux qui ont pu quitter le serveur depuis l'heure de la fenêtre
    ///   ([`Run::expired`]), et [`EDGE_MARGIN`] ;
    /// - à la fin d'une fenêtre calculée, [`EDGE_MARGIN`] pas encore publiés ou pas
    ///   encore écrits (horloge de la machine en avance), sauf si la Period est finie ;
    /// - toute la fenêtre, comptée à la fin, si la Period commence : pas finie, d'au plus
    ///   [`EDGE_MARGIN`] segments, dont son premier ; sinon, comptée au début, si son dernier
    ///   segment a pu partir ([`DashModel::leaves_at`]).
    ///
    /// Une suite plus longue est un défaut entier.
    fn judge_edges(&mut self, t: usize) -> Option<()> {
        let Some(live) = self.live.get_mut(&t).filter(|l| !l.absent.is_empty()) else {
            return Some(());
        };
        let mut absent = std::mem::take(&mut live.absent);
        absent.sort_unstable_by_key(|a| a.0);
        let count = live.sizes.len();
        let growing = live.segs.as_ref().is_some_and(DashSegments::growing);
        let (mut before, mut after) = (0, 0);
        if absent.len() == count {
            let segs = live.segs.as_ref();
            let r = self.targets[t].r;
            if growing && count <= EDGE_MARGIN && segs.is_some_and(DashSegments::starts_period) {
                after = count;
            } else if absent.iter().all(|a| a.1.gone())
                && let Some(leaves) = segs.and_then(|s| self.m.leaves_at(r, s))
                && self.clock.is_some_and(|c| c.now() >= leaves)
            {
                before = count;
            }
        } else {
            let before_run = (0..)
                .zip(&absent)
                .take_while(|(k, a)| *k == a.0 && a.1.gone());
            before = before_run.count();
            let ends = (0..count).rev().zip(absent.iter().rev());
            after = ends.take_while(|(k, a)| *k == a.0).count();
            if before > EDGE_MARGIN && before > self.expired(t, before)? + EDGE_MARGIN {
                before = 0;
            }
            if !growing || after > EDGE_MARGIN {
                after = 0;
            }
        }
        let last = absent.len() - after;
        for (rank, k) in &absent[before..last] {
            self.check()?;
            match k {
                Missing::Gone(k) => self.lost_segment(t, *rank, k, None),
                Missing::Empty => self.empty_segment(t, *rank),
            }
        }
        if before + after > 0 {
            let first = |n: usize, at: usize| {
                let rank = absent.get(at).filter(|_| n > 0).map(|a| a.0);
                let s = rank.and_then(|k| self.live.get(&t)?.get(k));
                let number = s.as_ref().and_then(|s| s.number).unwrap_or(0);
                (number, s.map_or_else(String::new, |s| shown_url(&s.uri)))
            };
            let ((b_number, b_uri), (a_number, a_uri)) = (first(before, 0), first(after, last));
            let params = vec![
                ("before", Param::UInt(before as u64)),
                ("before_number", Param::UInt(b_number)),
                ("before_uri", Param::Text(b_uri)),
                ("after", Param::UInt(after as u64)),
                ("after_number", Param::UInt(a_number)),
                ("after_uri", Param::Text(a_uri)),
            ];
            let kind = (&DASH_LIVE_EDGE_MISSING, Severity::Info, sub::LIVE);
            let f = self.finding(t, None, kind, params);
            self.note(t, &f);
        }
        Some(())
    }

    /// Combien des `most` premiers segments de `t` ont pu expirer depuis l'heure de la fenêtre. Aucun
    /// si aucun temps n'a passé (ou si l'horloge recule), ni sans `timeShiftBufferDepth` : rien n'est
    /// censé partir. Sinon le premier, qui pouvait être près
    /// d'expirer, puis les suivants tant que leurs durées tiennent dans le temps écoulé. Une durée
    /// nulle ou inconnue arrête le compte. `None` : annulé.
    fn expired(&self, t: usize, most: usize) -> Option<usize> {
        let (Some(then), Some(clock)) = (self.now, self.clock) else {
            return Some(0);
        };
        let elapsed = clock.now().unix_ns.saturating_sub(then.unix_ns);
        let elapsed = u128::try_from(elapsed).unwrap_or(0);
        let segs = self.live.get(&t).and_then(|l| l.segs.as_ref());
        let Some(segs) =
            segs.filter(|_| elapsed > 0 && self.m.mpd.time_shift_buffer_depth.is_some())
        else {
            return Some(0);
        };
        let (_, timescale) = segs.presentation_offset();
        let elapsed = elapsed.saturating_mul(u128::from(timescale));
        let mut sum = 0u128;
        let mut n = 1;
        while n < most {
            self.check()?;
            let Some(d) = segs.ticks(n as u64).filter(|&d| d > 0) else {
                break;
            };
            sum = sum.saturating_add(u128::from(d) * u128::from(NS));
            if sum > elapsed {
                break;
            }
            n += 1;
        }
        Some(n.min(most))
    }

    /// Segment `rank` de `t` servi sans aucun octet, une lecture l'a confirmé.
    fn empty_segment(&mut self, t: usize, rank: usize) {
        let s = self.live.get(&t).and_then(|l| l.get(rank));
        let number = s.as_ref().and_then(|s| s.number).unwrap_or(rank as u64);
        let mut params = vec![("segment", Param::UInt(number))];
        if let Some(s) = &s {
            params.push(("uri", Param::Text(shown_url(&s.uri))));
        }
        let kind = (&DASH_SEGMENT_EMPTY, Severity::Error, sub::REACHABILITY);
        let f = self.finding(t, s.and_then(|s| s.line), kind, params);
        self.note(t, &f);
    }

    /// Segment `rank` de `t` fini ; le dernier fait juger la Representation.
    fn segment_done(
        &mut self,
        t: usize,
        rank: usize,
        mut size: Option<u64>,
        measured: Option<u64>,
    ) -> Option<()> {
        if size == Some(0) {
            let live = self.live.get_mut(&t).filter(|_| self.now.is_some());
            let growing = |s: &DashSegments| is_template(s) && s.growing();
            if let Some(live) = live.filter(|l| l.segs.as_ref().is_some_and(growing)) {
                live.absent.push((rank, Missing::Empty));
                size = None;
            } else {
                self.empty_segment(t, rank);
            }
        }
        if let Some(live) = self.live.get_mut(&t) {
            live.sizes[rank] = size;
            if let Some(m) = live.measured.get_mut(rank) {
                *m = measured;
            }
            live.left -= 1;
            if live.left == 0 {
                self.judge_edges(t)?;
            }
            if let Entry::Occupied(live) = self.live.entry(t)
                && live.get().left == 0
            {
                let mut live = live.remove();
                if live.parts.is_none() {
                    self.judge_segments(t, &live)?;
                }
                self.unread_heads += u64::from(live.skipped);
                if let Some(facts) = live.facts.take() {
                    self.heads_done(t, facts)?;
                }
            }
        }
        self.step(1);
        Some(())
    }

    /// Durées mesurées et débit d'une Representation dont chaque segment est sondé.
    fn judge_segments(&mut self, t: usize, live: &Live) -> Option<()> {
        let mut timed = Vec::with_capacity(live.sizes.len());
        let mut deviation = None;
        for (rank, &size) in live.sizes.iter().enumerate() {
            self.check()?;
            let Some(s) = live.get(rank) else {
                // Adresse incalculable : ni instant ni taille.
                timed.push(Timed {
                    segment: rank as u64,
                    start: 0,
                    duration: 0,
                    size: None,
                });
                continue;
            };
            let segment = s.number.unwrap_or(rank as u64);
            let measured = live.measured.get(rank).copied().flatten();
            // `@duration` à 50 % près (DASH-IF IOP), sauf le dernier segment.
            let declared = s.duration.0;
            if let Some(ns) = measured
                && deviation.is_none()
                && rank + 1 < live.sizes.len()
                && ns.abs_diff(declared) > declared / 2
            {
                deviation = Some((segment, ns, declared));
            }
            timed.push(Timed {
                segment,
                start: s.start.0,
                // Un dernier segment coupé à la Period garde sa vraie durée.
                duration: declared.max(measured.unwrap_or(0)),
                size,
            });
        }
        if let Some((segment, ns, declared)) = deviation {
            let params = vec![
                ("segment", Param::UInt(segment)),
                ("ms", Param::UInt(ns / 1_000_000)),
                ("declared_ms", Param::UInt(declared / 1_000_000)),
            ];
            let def = &DASH_SEGMENT_DURATION_DEVIATION;
            let f = self.finding(t, None, (def, Severity::Warning, sub::ADDRESSING), params);
            self.note(t, &f);
        }
        // Somme mesurée, si chaque segment de la Period l'est.
        let known: Option<Vec<u64>> = live.measured.iter().copied().collect();
        if let Some(all) = known.filter(|a| !a.is_empty())
            && live
                .segs
                .as_ref()
                .is_some_and(|s| !s.capped() && !s.windowed())
        {
            let total = all.iter().map(|&d| u128::from(d)).sum();
            let longest = all.iter().copied().max().unwrap_or(0);
            let end = timed
                .last()
                .map_or(0, |s| u128::from(s.start) + u128::from(s.duration));
            self.judge_duration(t, (total, end, u128::from(longest)));
        }
        self.judge_bandwidth(t, &timed, NS)
    }

    /// Durées et débit d'une Representation d'après son `sidx`.
    fn judge_index(&mut self, t: usize, i: &Arc<SidxIndex>, decl: &SegmentBaseDecl) -> Option<()> {
        let r = self.targets[t].r;
        let ns = |ticks: u128| ticks * u128::from(NS) / u128::from(i.timescale.max(1));
        let offset = ticks_ns(
            decl.presentation_time_offset.unwrap_or(0),
            decl.timescale.unwrap_or(1),
        );
        let first = i.segments.first().map_or(0, |s| u128::from(s.start));
        let last = i
            .segments
            .last()
            .map_or(0, |s| u128::from(s.start) + u128::from(s.duration));
        let longest = i.segments.iter().map(|s| s.duration).max().unwrap_or(0);
        // Part de l'index qui suit le début de la Period ; un index que plusieurs Period se
        // partagent continue légitimement après celle-ci.
        let from = ns(first).max(offset);
        let mut to = ns(last);
        if self.targets[t].across_periods
            && let Some(d) = self.period(r)
        {
            to = to.min(offset.saturating_add(u128::from(d.0)));
        }
        let measured = (
            to.saturating_sub(from),
            to.saturating_sub(offset),
            ns(u128::from(longest)),
        );
        self.judge_duration(t, measured);
        let mut timed = Vec::new();
        for (rank, (_, s)) in (0u64..).zip(self.kept(t, i)) {
            self.check()?;
            timed.push(Timed {
                segment: rank,
                start: s.start,
                duration: u64::from(s.duration),
                size: s
                    .range
                    .end_incl
                    .checked_sub(s.range.start)
                    .and_then(|d| d.checked_add(1)),
            });
        }
        // Aucun segment dans la Period : dit à l'ouverture de la Representation.
        if timed.is_empty() {
            return Some(());
        }
        self.judge_bandwidth(t, &timed, i.timescale)
    }

    /// Durées mesurées (somme, fin du dernier segment, plus longue ; ns) contre celle de la Period.
    fn judge_duration(&mut self, t: usize, measured: (u128, u128, u128)) {
        let period = self.targets[t].r.period as usize;
        let Some(params) = duration_mismatch(&self.m.mpd, &self.closed, period, measured) else {
            return;
        };
        let def = &DASH_REPRESENTATION_DURATION_MISMATCH;
        let f = self.finding(t, None, (def, Severity::Warning, sub::ADDRESSING), params);
        self.note(t, &f);
    }

    /// Débit moyen et `@bandwidth` des segments `timed` (instants en `timescale`).
    fn judge_bandwidth(&mut self, t: usize, timed: &[Timed], timescale: u32) -> Option<()> {
        let declared = self.m.rep(self.targets[t].r).bandwidth;
        let buffer = self.m.mpd.min_buffer_time;
        let unknown = timed.iter().filter(|s| s.size.is_none()).count() as u64;
        let first = timed.iter().find(|s| s.size.is_none());
        self.check()?;
        let unchecked = |reason: &str, segment, count| {
            vec![
                ("reason", Param::Text(reason.to_owned())),
                ("segment", Param::UInt(segment)),
                ("count", Param::UInt(count)),
            ]
        };
        if let Some(s) = first {
            let p = unchecked("size", s.segment, unknown);
            self.bandwidth_info(t, &DASH_BANDWIDTH_UNCHECKED, p);
        }
        // Durée inconnue (fichier entier d'une Period sans durée) : rien à comparer.
        let bounded = timed.iter().any(|s| s.duration > 0);
        match (declared, buffer) {
            (Some(bw), Some(buffer)) if bounded => {
                match check_bandwidth(timed, timescale, bw, buffer) {
                    Ok(None) => {}
                    Ok(Some((segment, needed))) => {
                        let params = vec![
                            ("segment", Param::UInt(segment)),
                            ("needed", Param::UInt(needed)),
                            ("declared", Param::UInt(bw)),
                            ("buffer_ms", Param::UInt(buffer.0 / 1_000_000)),
                        ];
                        let def = &DASH_BANDWIDTH_EXCEEDED;
                        let kind = (def, Severity::Warning, sub::DECLARED);
                        let f = self.finding(t, None, kind, params);
                        self.note(t, &f);
                    }
                    Err(Overflow) => {
                        let p = unchecked("overflow", 0, 0);
                        self.bandwidth_info(t, &DASH_BANDWIDTH_UNCHECKED, p);
                    }
                }
            }
            _ => {
                let p = unchecked("undeclared", 0, 0);
                self.bandwidth_info(t, &DASH_BANDWIDTH_UNCHECKED, p);
            }
        }
        if let Some(measured) = average(timed, timescale) {
            let p = vec![
                ("measured", Param::UInt(measured)),
                ("declared", Param::UInt(declared.unwrap_or(0))),
            ];
            self.bandwidth_info(t, &DASH_BANDWIDTH_MEASURED, p);
        }
        Some(())
    }
}

/// Résultat d'une lecture, son échec réduit à son genre ; `None` : annulée.
fn read_or_stop<T>(r: Result<T, IoError>) -> Option<Result<T, NetErrorKind>> {
    let r = r.map_err(|e| net_kind(&e));
    (!matches!(r, Err(NetErrorKind::Cancelled))).then_some(r)
}

/// Init à lire (`read`) ou à sonder. Celui du fichier d'un `SegmentBase` a été sondé avec lui ;
/// non déclaré, il est cherché du début du fichier à l'index, ou dans ses [`MAX_INIT_BYTES`]
/// premiers octets. Plage ou URL fautive : déjà signalée.
fn init_of(segs: &DashSegments, read: bool) -> Option<(Url, Option<ma_dash::ByteRange>)> {
    let file = segs.file();
    if let Some((url, range)) = segs.init() {
        let valid = url.scheme() != ma_dash::INVALID_SCHEME;
        return (valid && (read || file.as_ref() != Some(&url))).then_some((url, range));
    }
    let index = segs.base()?.index_range.map(|r| r.start);
    let end_incl = index.filter(|&at| at > 0).unwrap_or(MAX_INIT_BYTES) - 1;
    let range = ma_dash::ByteRange { start: 0, end_incl };
    file.filter(|_| read).map(|f| (f, Some(range)))
}

fn is_template(segs: &DashSegments) -> bool {
    matches!(
        segs.kind(),
        AddressingKind::TemplateNumber | AddressingKind::TemplateTimeline
    )
}

/// Sondage de `url` (plage DASH `range`).
fn probe(what: What, url: Url, range: Option<ma_dash::ByteRange>) -> Work {
    Work::Probe {
        what,
        job: Job {
            target: 0,
            index: 0,
            url,
            byterange: range.and_then(byte_range),
            head: false,
            init: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use ma_trace::covers;

    use super::*;
    use crate::ott::dash::SidxSegment;
    use crate::ott::open_dash_manifest;
    use crate::{FsResolver, Location};

    /// Les bornes de la reconstitution sont dites, chacune avec sa limite.
    #[covers("DASH.RECON.01")]
    #[test]
    fn reconstruction_bounds_are_said() {
        let mpd = r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" profiles="urn:mpeg:dash:profile:isoff-live:2011" minBufferTime="PT2S"><Period duration="PT2S"><AdaptationSet contentType="video" mimeType="video/mp4"><Representation id="a" bandwidth="1"><BaseURL>a.mp4</BaseURL></Representation></AdaptationSet></Period></MPD>"#;
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("manifest.mpd"), mpd).unwrap();
        let url = Url::from_file_path(dir.path().join("manifest.mpd")).unwrap();
        let resolver: Arc<dyn Resolver> = Arc::new(FsResolver);
        let no = AtomicBool::new(false);
        let manifest = open_dash_manifest(&Location::Url(url), &resolver, &no).unwrap();
        let (indexes, opts) = (DashIndexes::default(), ControlOptions::default());
        let mut said = Vec::new();
        let mut sink = |e| {
            if let ControlEvent::Message(m) = e {
                said.push((m.id, m.severity, m.params));
            }
        };
        let mut run = Run::new(manifest.dash().unwrap(), &opts, &indexes, &no, &mut sink);
        run.cuts = Cuts {
            budget: 1,
            side: 2,
            table: 3,
        };
        run.finish(false);
        let want = |severity, what: &str, skipped, limit| {
            let params = vec![
                ("what", Param::Text(what.to_owned())),
                ("skipped", Param::UInt(skipped)),
                ("limit", Param::UInt(limit)),
            ];
            (severity, params)
        };
        let got: Vec<_> = said
            .into_iter()
            .map(|(id, severity, mut params)| {
                assert_eq!(id, "dash-control-capped");
                params.retain(|(k, _)| ["what", "skipped", "limit"].contains(k));
                (severity, params)
            })
            .collect();
        assert_eq!(
            got,
            [
                want(Severity::Warning, "reconstruct", 1, 100_000),
                want(Severity::Info, "reconstruct_side", 2, 10_000),
                want(Severity::Info, "reconstruct_table", 3, 200_000),
            ]
        );
    }

    /// Base au fichier figé, autres Representations d'un même index : leurs débuts, lus ou non
    /// (serveur sans `Range`), attendent la base sans dépasser la borne, et c'est dit.
    #[covers("DASH.CHECK.06", "DASH.CHECK.12")]
    #[test]
    #[allow(clippy::format_push_string)]
    fn starts_waiting_for_a_frozen_base_are_bounded() {
        const SEGMENTS: usize = 6;
        const LIMIT: u64 = 15;
        let mut mpd = r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" profiles="urn:mpeg:dash:profile:isoff-on-demand:2011" minBufferTime="PT2S"><Period duration="PT6S"><AdaptationSet contentType="video" mimeType="video/mp4">"#.to_owned();
        for (id, file) in ["slow", "fast", "fast", "fast", "fast", "fast"]
            .iter()
            .enumerate()
        {
            mpd += &format!(
                r#"<Representation id="{id}" bandwidth="{id}1000"><BaseURL>{file}.mp4</BaseURL><SegmentBase timescale="90000" indexRange="100-199"/></Representation>"#
            );
        }
        mpd += "</AdaptationSet></Period></MPD>";
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("manifest.mpd"), mpd).unwrap();
        let url = Url::from_file_path(dir.path().join("manifest.mpd")).unwrap();
        let resolver: Arc<dyn Resolver> = Arc::new(FsResolver);
        let no = AtomicBool::new(false);
        let manifest = open_dash_manifest(&Location::Url(url), &resolver, &no).unwrap();
        let index = Arc::new(SidxIndex {
            init: None,
            timescale: 90_000,
            earliest_pt: 0,
            segments: (0..SEGMENTS as u64)
                .map(|k| SidxSegment {
                    range: ma_dash::ByteRange {
                        start: 200 + 10 * k,
                        end_incl: 209 + 10 * k,
                    },
                    start: 90_000 * k,
                    duration: 90_000,
                    starts_with_sap: true,
                    sap_type: 1,
                })
                .collect(),
            empty_children: 0,
        });
        for no_range in [false, true] {
            let indexes = DashIndexes::default();
            let mut sink = |_| ();
            let opts = ControlOptions::default();
            let mut run = Run::new(manifest.dash().unwrap(), &opts, &indexes, &no, &mut sink);
            run.max_probes = LIMIT;
            run.scan(None).unwrap();
            assert_eq!(run.targets.len(), 6);
            // La base (cible 0) n'est jamais close.
            for t in 1..6 {
                let (file, decl) = run.targets[t].base.clone().unwrap();
                assert!(indexes.share(run.targets[t].r, IndexKey::new(&file, &decl), &index));
                run.targets[t].no_range = no_range;
                run.open(t).unwrap();
                let count = run.live.get(&t).map_or(0, |l| l.sizes.len());
                for rank in 0..count {
                    run.segment_done(t, rank, None, None).unwrap();
                }
            }
            assert!(run.live.is_empty());
            let waiting = &run.sets[0].waiting;
            assert_eq!(waiting.len(), 5);
            let kept: usize = waiting.values().map(|s| s.all.len()).sum();
            assert_eq!(kept, 2 * SEGMENTS, "sans Range : {no_range}");
            assert_eq!(run.probed, 2 * SEGMENTS as u64);
            let unread = if no_range { 5 } else { 3 };
            assert_eq!(run.unread_heads, unread);
        }
    }
}
