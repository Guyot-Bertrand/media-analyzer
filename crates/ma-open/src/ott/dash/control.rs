//! Contrôle de fond d'un MPD ([`DashControl`], spec M8 §3.3) : équivalent DASH de
//! [`crate::ott::ManifestControl`], une fois par ouverture, sans relire le MPD.
//!
//! - **Ordre** : [`phase1`], puis lecture des index `sidx` (vidéo, audio, autres), puis sondage des
//!   inits et des segments. Un seul groupe de [`NET_CONNECTIONS`] fils sert le tout : un index
//!   lent n'en occupe qu'un, les autres avancent. Un index partagé (même fichier, `@indexRange` et
//!   init) est lu une fois, un index déjà lu par la session ne l'est pas. Un fichier n'est
//!   sondé qu'après son premier index, rendu ([`ControlEvent::Indexed`]) ou illisible ; ses autres
//!   index (autre `@indexRange` ou init) peuvent être rendus après ce sondage.
//! - **Sondage** : `HEAD`, sinon début de la ressource ([`probe_job`]) ; le fichier d'un
//!   `SegmentBase` est sondé une fois, quel que soit le nombre de Representations qui le lisent.
//! - **Durées mesurées** : celles du `sidx`. Un segment de modèle à `@duration` (le MPD n'y
//!   donne qu'une durée nominale) est mesuré par le `sidx` placé en tête du segment, s'il le couvre
//!   entier ; sans lui, il n'est pas mesuré. Les timelines et les listes sont jugées à la lecture
//!   du MPD (`ma_dash::check`) : pas de second message ici.
//! - **Débit** (`DASH.CHECK.09`) : [`check_bandwidth`].
//! - **Bornes** : [`MAX_PROBES`] segments, [`MAX_SIDX_COMPARISONS`] références
//!   (`dash-control-capped`), messages par identifiant ([`Capped`]), [`INDEX_DEADLINE`] par index.
//! - **Mémoire** : un index lu attend la taille de son fichier pour être jugé. Tant que ce fichier
//!   est en sondage, aucun autre de ses index n'est lu ([`Run::parked`]) : hors du budget de
//!   [`DashIndexes`], seuls restent ceux dont la lecture était en vol quand le sondage a commencé.
//! - **Annulation** : vue à chaque tranche d'attente ([`SLICE`]) et dans chaque boucle ; les
//!   messages déjà rendus restent.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use ma_core::{MsgDef, Param, Severity};
use ma_dash::messages::{
    DASH_INDEX_UNREACHABLE, DASH_REPRESENTATION_DURATION_MISMATCH, DASH_SEGMENT_DURATION_DEVIATION,
};
use ma_dash::{
    AddressingKind, Finding, Nanos, RepRef, SegmentBaseDecl, SegmentRef, Segmenter, sub,
};
use ma_io::{IoError, NetErrorKind, Source};
use url::Url;

use super::sidx::{IndexKey, header};
use super::variant::{Limits, MAX_SIDX_COMPARISONS, Place, byte_range, not_kept, ticks_ns};
use super::{
    Capped, Container, DashIndexes, DashModel, DashSegments, SidxError, SidxIndex, locate,
    read_sidx_index, situate,
};
use crate::messages::{
    DASH_BANDWIDTH_EXCEEDED, DASH_BANDWIDTH_MEASURED, DASH_BANDWIDTH_UNCHECKED,
    DASH_CONTROL_CAPPED, DASH_INIT_UNREACHABLE, DASH_SEGMENT_UNREACHABLE,
};
use crate::ott::control::{Job, Outcome, PROBE_PANIC, Pool, QUEUED, SLICE, fraction, probe_job};
use crate::ott::hls::{MAX_MANIFEST_SEGMENTS, error_code, net_kind};
use crate::ott::{ControlEvent, ControlOptions, NET_CONNECTIONS, OttManifest, shown_url};
use crate::registry::{Location, RangeBody, Resolver};

/// Segments sondés au plus par contrôle : une Representation qui n'y tient plus n'est pas sondée
/// (`dash-control-capped`).
const MAX_PROBES: u64 = MAX_MANIFEST_SEGMENTS;

/// Délai d'un index, en plus de ceux de chaque requête : [`super::MAX_SIDX_FETCHES`] requêtes d'un
/// serveur lent ne doivent pas occuper une connexion des heures.
const INDEX_DEADLINE: Duration = Duration::from_mins(5);

/// Octets lus en tête d'un segment pour y trouver son `sidx` (`styp`, `emsg` le précèdent).
const HEAD_BYTES: u64 = 4 << 10;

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
    /// ([`DashIndexes::whole_files`]) avant le contrôle. Sans effet sur un manifeste HLS.
    pub fn run(
        manifest: &OttManifest,
        opts: &ControlOptions,
        indexes: &DashIndexes,
        resolver: &Arc<dyn Resolver>,
        cancel: &AtomicBool,
        sink: &mut dyn FnMut(ControlEvent),
    ) {
        let Some(m) = manifest.dash() else { return };
        let mut run = Run {
            m,
            sg: m.segmenter(),
            indexes,
            cancel,
            sink,
            capped: Capped::default(),
            progress: -1.0,
            done: 0,
            total: 0,
            targets: Vec::new(),
            groups: VecDeque::new(),
            reading: HashMap::new(),
            ready: VecDeque::new(),
            files: HashMap::new(),
            parked: HashMap::new(),
            plain: VecDeque::new(),
            cursor: None,
            live: HashMap::new(),
            compared: 0,
            uncompared: 0,
        };
        run.advance(0.0);
        if run.cancelled() {
            return;
        }
        phase1(run.sink);
        let finished = run.scan(opts.only).and_then(|()| run.probe(resolver));
        run.finish(finished.is_some());
    }
}

/// Phase 1 : reconstitution d'un MPD dynamique (Tâche 11 de M8d) ; vide jusque-là.
fn phase1(sink: &mut dyn FnMut(ControlEvent)) {
    sink(ControlEvent::ReconstructionDone);
}

/// Representation contrôlée.
struct Target {
    r: RepRef,
    /// `SegmentBase` : fichier et déclaration.
    base: Option<(Url, SegmentBaseDecl)>,
    /// Son fichier sert aussi une Representation d'une autre Period.
    across_periods: bool,
    index: Option<Arc<SidxIndex>>,
}

/// Representation dont les segments sont en cours de sondage.
struct Live {
    /// `None` : un seul segment, `whole`.
    segs: Option<DashSegments>,
    whole: Option<SegmentRef>,
    /// Taille de chaque segment, et durée mesurée en nanosecondes.
    sizes: Vec<Option<u64>>,
    measured: Vec<Option<u64>>,
    left: usize,
    measure: bool,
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
        /// Lire aussi la durée du `sidx` de tête.
        measure: bool,
    },
}

enum Done {
    Index(Result<SidxIndex, SidxError>),
    Probe(Outcome, Option<u64>),
}

/// Sondage d'un fichier `SegmentBase`, partagé par ses Representations.
enum FileState {
    Waiting(Vec<usize>),
    Done(Result<Option<u64>, NetErrorKind>),
}

struct Run<'a> {
    m: &'a DashModel,
    sg: Segmenter<'a>,
    indexes: &'a DashIndexes,
    cancel: &'a AtomicBool,
    sink: &'a mut dyn FnMut(ControlEvent),
    capped: Capped,
    progress: f32,
    done: usize,
    total: usize,
    targets: Vec<Target>,
    /// Index à lire, dans l'ordre, avec les Representations qui les partagent.
    groups: VecDeque<(IndexKey, Vec<usize>)>,
    /// Index en cours de lecture : ceux qui l'attendent.
    reading: HashMap<IndexKey, Vec<usize>>,
    /// Sondages prêts, avant tout nouvel index (fichiers dont l'index est lu, inits).
    ready: VecDeque<Work>,
    files: HashMap<Url, FileState>,
    /// Index à lire de chaque fichier en sondage, repris dès qu'il est fini.
    parked: HashMap<Url, Vec<(IndexKey, Vec<usize>)>>,
    /// Representations dont les segments restent à sonder, et (cible, rang suivant) en cours.
    plain: VecDeque<usize>,
    cursor: Option<(usize, usize)>,
    live: HashMap<usize, Live>,
    /// Références de `sidx` comparées aux Period, et Representations écartées par la borne.
    compared: u64,
    uncompared: u64,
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
        self.advance(fraction(self.done, self.total).min(0.998));
    }

    /// Constat de la cible `t`, dans la borne de son message.
    fn note(&mut self, t: usize, f: &Finding) {
        if self.capped.admit(f.def.id) {
            let msg = situate(self.m, self.targets[t].r, f);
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
        if skipped == 0 {
            return;
        }
        let f = Finding {
            pos: self.m.mpd.pos.clone(),
            def: &DASH_CONTROL_CAPPED,
            severity: Severity::Warning,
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
        self.capped_control("references", self.uncompared, MAX_SIDX_COMPARISONS);
        let mut over = Vec::new();
        std::mem::take(&mut self.capped).finish(&self.m.mpd.pos, &mut over);
        for f in &over {
            (self.sink)(ControlEvent::Message(locate(self.m, f)));
        }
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
        let (mut probes, mut skipped) = (0u64, 0u64);
        let reps = [&m.variant_reps, &m.rendition_reps, &m.other_reps];
        for &r in reps.into_iter().flatten() {
            self.check()?;
            // Adressage incalculable : déjà signalé à l'ouverture.
            let Ok(segs) = m.segments_in(&mut self.sg, r) else {
                continue;
            };
            let file = segs.file();
            if let Some(file) = &file {
                periods.entry(file.clone()).or_default().insert(r.period);
            }
            if only.is_some_and(|o| o != Some(r)) {
                continue;
            }
            let t = self.targets.len();
            let mut target = Target {
                r,
                base: None,
                across_periods: false,
                index: None,
            };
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
                if probes.saturating_add(count) > MAX_PROBES {
                    skipped += 1;
                    continue;
                }
                probes += count;
                self.total += usize::try_from(count).unwrap_or(usize::MAX);
                self.targets.push(target);
                self.plain.push_back(t);
            }
            // Init d'un autre fichier que celui de l'index (sondé avec lui) ; plage ou URL fautive :
            // déjà signalée.
            if let Some((url, range)) = segs.init()
                && url.scheme() != ma_dash::INVALID_SCHEME
                && file.as_ref() != Some(&url)
            {
                self.total += 1;
                self.ready
                    .push_back(probe(What::Init(t), url, range, false));
            }
        }
        for t in &mut self.targets {
            t.across_periods = t
                .base
                .as_ref()
                .and_then(|(file, _)| periods.get(file))
                .is_some_and(|p| p.len() > 1);
        }
        self.capped_control("segments", skipped, MAX_PROBES);
        Some(())
    }

    /// Lit les index et sonde tout ; `None` si `cancel` est levé, ou sans plus aucun fil.
    fn probe(&mut self, resolver: &Arc<dyn Resolver>) -> Option<()> {
        let resolver = Arc::clone(resolver);
        let files = self.indexes.known_files();
        let pool = Pool::new(
            NET_CONNECTIONS,
            "ma-dash-control",
            move |w: &Work, stop| match w {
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
                Work::Probe { job, measure, .. } => {
                    let out = probe_job(resolver.as_ref(), job, stop);
                    let measured = match &out {
                        Ok((Some(size), _)) if *measure && !stop.load(Ordering::SeqCst) => {
                            own_duration(resolver.as_ref(), &job.url, *size)
                        }
                        _ => None,
                    };
                    Done::Probe(out, measured)
                }
            },
        );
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
            // Les inits prêts attendent la fin des index : un fichier lu passe devant eux.
            let file = matches!(
                self.ready.front(),
                Some(Work::Probe {
                    what: What::File,
                    ..
                })
            );
            if (file || self.groups.is_empty())
                && let Some(w) = self.ready.pop_front()
            {
                return Some(Some(w));
            }
            if let Some((key, group)) = self.groups.pop_front() {
                if let Some(w) = self.request_index(key, group)? {
                    return Some(Some(w));
                }
                continue;
            }
            let Some((t, rank)) = self.cursor else {
                let Some(t) = self.plain.pop_front() else {
                    return Some(None);
                };
                self.open(t);
                continue;
            };
            let Some(live) = self.live.get(&t).filter(|l| rank < l.sizes.len()) else {
                self.cursor = None;
                continue;
            };
            self.cursor = Some((t, rank + 1));
            match live.get(rank) {
                Some(s) if !s.invalid => {
                    let what = What::Segment(t, rank);
                    return Some(Some(probe(what, s.uri, s.range, live.measure)));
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

    /// Commence le sondage des segments de `t`.
    fn open(&mut self, t: usize) {
        let r = self.targets[t].r;
        let Ok(segs) = self.m.segments_in(&mut self.sg, r) else {
            return;
        };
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
            return;
        }
        let measure =
            segs.kind() == AddressingKind::TemplateNumber && self.m.container(r) == Container::Mp4;
        self.live.insert(
            t,
            Live {
                segs: whole.is_none().then_some(segs),
                whole,
                sizes: vec![None; count],
                measured: vec![None; if measure { count } else { 0 }],
                left: count,
                measure,
            },
        );
        self.cursor = Some((t, 0));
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
        self.request_file(t, file);
        Some(())
    }

    /// Sonde le fichier de `t`, ou reprend son sondage.
    fn request_file(&mut self, t: usize, file: Url) {
        match self.files.get_mut(&file) {
            Some(FileState::Waiting(all)) => all.push(t),
            Some(FileState::Done(r)) => {
                let r = r.clone();
                self.file_done(t, &file, &r);
            }
            None => {
                self.files.insert(file.clone(), FileState::Waiting(vec![t]));
                self.ready.push_front(probe(What::File, file, None, false));
            }
        }
    }

    /// Fichier de `t` sondé : absent, ou plus court que ce que dit son index.
    fn file_done(&mut self, t: usize, file: &Url, r: &Result<Option<u64>, NetErrorKind>) {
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
                            self.index_failed(t, &e, &file);
                        }
                        Some(())
                    }
                }
            }
            Work::Probe { what, job, .. } => {
                let (out, measured) = match r {
                    Some(Done::Probe(o, m)) => (o, m),
                    _ => (Err(IoError::InvalidData(PROBE_PANIC)), None),
                };
                let out = out.map(|(size, _)| size).map_err(|e| net_kind(&e));
                if out == Err(NetErrorKind::Cancelled) {
                    return None;
                }
                self.probed(what, &job.url, out, measured)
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
    fn index_failed(&mut self, t: usize, e: &SidxError, file: &Url) {
        self.indexes.fail(self.targets[t].r, e.clone());
        let found = match &self.targets[t].base {
            Some((_, decl)) => e.finding(decl),
            None => None,
        };
        self.step(1);
        if let Some(f) = found {
            self.note(t, &f);
            self.request_file(t, file.clone());
        } else {
            self.index_unreachable(t, &e.net_kind(), file);
            self.step(1);
        }
    }

    fn probed(
        &mut self,
        what: What,
        url: &Url,
        out: Result<Option<u64>, NetErrorKind>,
        measured: Option<u64>,
    ) -> Option<()> {
        match what {
            What::Init(t) => {
                if let Err(k) = &out {
                    self.unreachable(t, None, k, Some(url));
                }
                self.step(1);
                Some(())
            }
            What::File => {
                let known = FileState::Done(out.clone());
                if let Some(FileState::Waiting(all)) = self.files.insert(url.clone(), known) {
                    for t in all {
                        self.check()?;
                        self.file_done(t, url, &out);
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
                    let s = self.live.get(&t).and_then(|l| l.get(rank));
                    let number = s.as_ref().and_then(|s| s.number).unwrap_or(rank as u64);
                    let line = s.and_then(|s| s.line);
                    self.unreachable(t, Some((number, line)), k, Some(url));
                }
                self.segment_done(t, rank, out.ok().flatten(), measured)
            }
        }
    }

    /// Segment `rank` de `t` fini ; le dernier fait juger la Representation.
    fn segment_done(
        &mut self,
        t: usize,
        rank: usize,
        size: Option<u64>,
        measured: Option<u64>,
    ) -> Option<()> {
        if let Some(live) = self.live.get_mut(&t) {
            live.sizes[rank] = size;
            if let Some(m) = live.measured.get_mut(rank) {
                *m = measured;
            }
            live.left -= 1;
            if live.left == 0
                && let Some(live) = self.live.remove(&t)
            {
                self.judge_segments(t, &live)?;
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
        // Somme mesurée, si chaque segment l'est.
        let known: Option<Vec<u64>> = live.measured.iter().copied().collect();
        if let Some(all) = known.filter(|a| !a.is_empty())
            && live.segs.as_ref().is_some_and(|s| !s.capped())
        {
            let total = all.iter().map(|&d| u128::from(d)).sum();
            let longest = all.iter().copied().max().unwrap_or(0);
            self.judge_duration(t, total, u128::from(longest));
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
        self.judge_duration(t, to.saturating_sub(from), ns(u128::from(longest)));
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

    /// Somme `total` des durées mesurées contre celle de la Period (ns), à un segment près.
    fn judge_duration(&mut self, t: usize, total: u128, longest: u128) {
        let Some(period) = self.period(self.targets[t].r) else {
            return;
        };
        if total.abs_diff(u128::from(period.0)) <= longest {
            return;
        }
        let ms = u64::try_from(total / 1_000_000).unwrap_or(u64::MAX);
        let params = vec![
            ("ms", Param::UInt(ms)),
            ("period_ms", Param::UInt(period.0 / 1_000_000)),
        ];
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

/// Sondage de `url` (plage DASH `range`).
fn probe(what: What, url: Url, range: Option<ma_dash::ByteRange>, measure: bool) -> Work {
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
        measure,
    }
}

/// Segment d'une Representation, pour le débit : instants entiers dans l'unité de l'appelant.
struct Timed {
    segment: u64,
    start: u64,
    duration: u64,
    size: Option<u64>,
}

/// Valeurs hors des entiers du calcul.
#[derive(Debug, PartialEq, Eq)]
struct Overflow;

/// `@bandwidth` selon sa définition (ISO/IEC 23009-1 §5.3.5.2) : livrée à `bw` b/s à partir de
/// n'importe quel début de segment `i`, avec `buffer` d'avance, la Representation a reçu tout
/// segment `j ≥ i` avant sa fin. Avec `B(j)` les bits cumulés :
/// `B(j) − B(i−1) ≤ bw · (fin(j) − début(i) + buffer)` ; une passe, avec le minimum courant de
/// `B(i−1) − bw · début(i)`. Rend le 1er segment `j` en défaut, et le débit qu'il demande depuis
/// le début le plus défavorable. Un segment de taille inconnue coupe le calcul, qui reprend après
/// lui. Entiers vérifiés, dans une unité d'au moins 2^29 par seconde (`buffer` y est arrondi par
/// excès).
fn check_bandwidth(
    timed: &[Timed],
    timescale: u32,
    bw: u64,
    buffer: Nanos,
) -> Result<Option<(u64, u64)>, Overflow> {
    let timescale = timescale.max(1);
    let factor = i128::from((NS / timescale).max(1));
    let unit = i128::from(timescale) * factor;
    let buffer = (i128::from(buffer.0) * unit + i128::from(NS) - 1) / i128::from(NS);
    // Instants du MPD arrondis à la nanoseconde : 2 ns d'incertitude.
    let slack = if timescale == NS { 2 } else { 0 };
    let bw = i128::from(bw);
    let mut bits = 0i128;
    // Plus petit `B(i−1)·unité − bw·début(i)`, avec ce `B(i−1)` et ce début.
    let mut low: Option<(i128, i128, i128)> = None;
    for s in timed {
        let Some(size) = s.size else {
            (bits, low) = (0, None);
            continue;
        };
        let start = i128::from(s.start) * factor;
        let end = start + i128::from(s.duration) * factor + buffer + slack;
        let level = |bits: i128, at: i128| {
            let paid = bw.checked_mul(at).ok_or(Overflow)?;
            bits.checked_mul(unit)
                .and_then(|b| b.checked_sub(paid))
                .ok_or(Overflow)
        };
        let here = level(bits, start)?;
        let (floor, before, from) = match low {
            Some(l) if l.0 <= here => l,
            _ => (here, bits, start),
        };
        low = Some((floor, before, from));
        bits += i128::from(size) * 8;
        if level(bits, end)? > floor {
            let span = (end - from).max(1);
            let asked = (bits - before).checked_mul(unit).ok_or(Overflow)?;
            let needed = u64::try_from((asked + span - 1) / span).unwrap_or(u64::MAX);
            return Ok(Some((s.segment, needed)));
        }
    }
    Ok(None)
}

/// Débit moyen (b/s) des segments de taille connue.
fn average(timed: &[Timed], timescale: u32) -> Option<u64> {
    let (bits, ticks) = timed.iter().fold((0u128, 0u128), |(b, t), s| match s.size {
        Some(size) => (b + u128::from(size) * 8, t + u128::from(s.duration)),
        None => (b, t),
    });
    let per_second = bits.checked_mul(u128::from(timescale.max(1)))?;
    u64::try_from(per_second.checked_div(ticks)?).ok()
}

/// Durée (ns) du segment `url` de `size` octets, d'après le `sidx` qui le précède ; `None` s'il
/// n'en a pas dans ses [`HEAD_BYTES`] premiers octets, ou s'il ne le couvre pas jusqu'au bout.
fn own_duration(resolver: &dyn Resolver, url: &Url, size: u64) -> Option<u64> {
    let loc = Location::Url(url.clone());
    let head = resolver.read_head(&loc, 0..size.min(HEAD_BYTES)).ok()?;
    head_duration(&head, size)
}

fn head_duration(head: &[u8], size: u64) -> Option<u64> {
    let mut at = 0u64;
    // Chaque boîte avance d'au moins 8 octets.
    loop {
        let b = head.get(usize::try_from(at).ok()?..)?;
        let (kind, len, hlen) = header(b)?;
        if len < hlen {
            return None;
        }
        match &kind {
            b"styp" | b"emsg" | b"prft" => at = at.checked_add(len)?,
            b"sidx" => {
                let s = ma_bmff::read_sidx(b, at)?;
                if s.timescale == 0 || s.refs.iter().any(|r| r.is_sidx) {
                    return None;
                }
                let (bytes, ticks) = s.refs.iter().fold((0u64, 0u64), |(b, t), r| {
                    (b + u64::from(r.size), t + u64::from(r.duration))
                });
                let end = s.end.checked_add(s.first_offset)?.checked_add(bytes)?;
                let ns = ticks_ns(ticks, s.timescale);
                return (end == size && ticks > 0)
                    .then(|| u64::try_from(ns).ok())
                    .flatten();
            }
            _ => return None,
        }
    }
}

/// Résolveur d'une lecture d'index : plus aucune requête après `until`.
struct Deadline {
    inner: Arc<dyn Resolver>,
    until: Instant,
}

impl Deadline {
    fn check(&self, loc: &Location) -> Result<(), IoError> {
        if Instant::now() < self.until {
            return Ok(());
        }
        Err(IoError::Net {
            kind: NetErrorKind::Timeout,
            url: match loc {
                Location::Url(u) => shown_url(u),
                _ => String::new(),
            },
        })
    }
}

impl Resolver for Deadline {
    fn open(&self, loc: &Location) -> Result<Source, IoError> {
        self.check(loc)?;
        self.inner.open(loc)
    }

    fn allows_local_files(&self) -> bool {
        self.inner.allows_local_files()
    }

    fn read_range(&self, loc: &Location, range: Range<u64>) -> Result<RangeBody, IoError> {
        self.check(loc)?;
        self.inner.read_range(loc, range)
    }
}

#[cfg(test)]
mod tests {
    use ma_trace::covers;

    use super::*;

    fn timed(all: &[(u64, Option<u64>)]) -> Vec<Timed> {
        let mut start = 0;
        (1u64..)
            .zip(all)
            .map(|(segment, &(duration, size))| {
                let s = Timed {
                    segment,
                    start,
                    duration,
                    size,
                };
                start += duration;
                s
            })
            .collect()
    }

    /// Définition appliquée depuis **tout** début de segment : comparée à l'énoncé, terme à terme.
    #[covers("DASH.CHECK.09")]
    #[test]
    fn bandwidth_matches_the_definition() {
        let mut x = 7u64;
        let mut next = |n: u64| {
            x = x
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695);
            (x >> 33) % n
        };
        let mut seen = [0u32; 2];
        for _ in 0..500 {
            let all: Vec<_> = (0..12).map(|_| (1 + next(4), Some(next(1000)))).collect();
            let t = timed(&all);
            let bw = 1500 + next(2000);
            let expected = (0..t.len()).find(|&j| {
                (0..=j).any(|i| {
                    let bits: u64 = t[i..=j].iter().map(|s| s.size.unwrap() * 8).sum();
                    // `minBufferTime` : 1 s ; instants en secondes.
                    bits > bw * (t[j].start + t[j].duration - t[i].start + 1)
                })
            });
            let got = check_bandwidth(&t, 1, bw, Nanos(1_000_000_000)).unwrap();
            assert_eq!(got.map(|g| g.0), expected.map(|j| t[j].segment));
            if let Some((_, needed)) = got {
                assert!(needed > bw);
            }
            seen[usize::from(got.is_some())] += 1;
        }
        assert!(seen.iter().all(|n| *n > 50), "{seen:?}");
    }

    /// Taille inconnue : le calcul reprend après elle ; valeurs extrêmes : dites, sans panique.
    #[covers("DASH.CHECK.09")]
    #[test]
    fn bandwidth_restarts_and_never_overflows() {
        let s = Nanos(0);
        // 100 octets par seconde pour 800 b/s, puis 101.
        let t = timed(&[(1, Some(100)), (1, None), (1, Some(100)), (1, Some(101))]);
        assert_eq!(check_bandwidth(&t, 1, 800, s), Ok(Some((4, 804))));
        let t = timed(&[(1, Some(101)), (1, None)]);
        assert_eq!(check_bandwidth(&t, 1, 800, s), Ok(Some((1, 808))));
        assert_eq!(average(&t, 1), Some(808));
        let huge = [Timed {
            segment: 0,
            start: u64::MAX,
            duration: u64::MAX,
            size: Some(u64::MAX),
        }];
        for scale in [0, 1, NS, u32::MAX] {
            assert_eq!(
                check_bandwidth(&huge, scale, u64::MAX, Nanos(u64::MAX)),
                Err(Overflow)
            );
        }
        assert_eq!(average(&timed(&[(0, Some(1))]), 1), None);
    }

    /// `sidx` de tête d'un segment : seulement s'il le couvre jusqu'au bout.
    #[covers("DASH.CHECK.04")]
    #[test]
    fn segment_measured_by_its_own_sidx() {
        let mut b = vec![0, 0, 0, 12];
        b.extend(b"stypmsdh");
        b.extend([0, 0, 0, 44]);
        b.extend(b"sidx");
        for v in [0u32, 1, 90_000, 0, 0, 1, 100, 180_000, 0x9000_0000] {
            b.extend(v.to_be_bytes());
        }
        assert_eq!(head_duration(&b, 156), Some(2_000_000_000));
        assert_eq!(head_duration(&b, 157), None);
        for cut in 0..b.len() {
            assert_eq!(head_duration(&b[..cut], 156), None);
        }
        // Taille de boîte nulle ou plus petite que son en-tête.
        for size in [0, 4] {
            b[3] = size;
            assert_eq!(head_duration(&b, 156), None);
        }
    }

    /// Index au-delà de son délai : échec dit, sans autre requête.
    #[covers("DASH.SEG.04")]
    #[test]
    fn index_deadline_stops_its_requests() {
        let limited: Arc<dyn Resolver> = Arc::new(Deadline {
            inner: Arc::new(crate::FsResolver),
            until: Instant::now(),
        });
        let decl = SegmentBaseDecl {
            pos: ma_dash::Pos {
                line: 1,
                end_line: 1,
                path: ma_dash::ElementPath(String::new()),
            },
            timescale: None,
            presentation_time_offset: None,
            index_range: None,
            index_range_exact: false,
            initialization: None,
        };
        let url = Url::parse("file:///home/demo/absent.mp4").unwrap();
        let no = AtomicBool::new(false);
        assert_eq!(
            read_sidx_index(&url, &decl, &limited, None, &no),
            Err(SidxError::Net(NetErrorKind::Timeout))
        );
    }
}
