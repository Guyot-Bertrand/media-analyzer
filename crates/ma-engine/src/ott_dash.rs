//! Vues d'une session DASH (M8d) : arbre MPD › Period › `AdaptationSet` › Representation, lignes
//! du MPD, résumé par Period, segments calculés, place d'un message dans la table des segments.
//! `ott.rs` y renvoie dès que le manifeste est un MPD.
//!
//! **`seq` n'est pas un numéro** en DASH : c'est `(period << 32) | rang`, une clé. Un segment se
//! montre par sa Period et son `$Number$`, sinon son `$Time$`, sinon son rang dans la Period.
//!
//! **Constats d'un `AdaptationSet` ou d'une Period** : ceux dont le chemin (`path`) est sous le leur ;
//! d'une variante ou d'un rendu : ceux qui le nomment (`variant`, `rendition`).

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use ma_core::{Message, Param, Severity};
use ma_open::MediaFile;
use ma_open::ott::{
    AdaptationSet, AddressingKind, ContentKind, DashClock, DashIndexes, DashModel, DashSeg,
    DashSegments, EventStream, IndexState, MpdPos, RepRef, SegmentInfoDecl, SegmentOrigin,
    SegmentRow, SegmentTable, SidxIndex, VariantRef, indexed_segments, representation_chain,
    shown_url,
};

use crate::api::{
    AddressingName, AlignmentRow, ApiError, ComputedPage, ComputedSegmentLine, DashContentName,
    DashRepInfo, ManifestElement, ManifestLine, NodeKind, OttFormatName, PeriodMark, PeriodSummary,
    RequestField, SegmentOriginName, SegmentPlace, SegmentTally, SetSummary, Structure,
    StructureNode,
};
use crate::manifest_state::ManifestState;
use crate::ott::{node, rendition_kind, text_param, uint_param};

/// Références de `sidx` comparées au plus pour compter les segments par Representation, dans toute
/// la session ; au-delà, les comptes suivants restent inconnus (`None`).
const MAX_COUNT_COMPARISONS: usize = 1 << 27;

/// Ce que le MPD dit des segments d'une Representation, calculé une fois à l'ouverture.
#[derive(Debug, Clone, Copy)]
struct RepFacts {
    /// `None` : adressage incalculable (constat du manifeste).
    kind: Option<AddressingKind>,
    /// Ses segments sont dans un index (`SegmentBase`).
    has_index: bool,
    /// Ceux de la fenêtre pour un direct ; `None` : dans un index, ou incalculables.
    segments: Option<Covered>,
}

/// Des segments : leur nombre et leur durée (s).
type Covered = (u32, f64);

/// Comptes tirés des index lus. Les index eux-mêmes ne sont gardés que par `DashIndexes`.
#[derive(Debug, Default)]
struct IndexCounts {
    by_rep: HashMap<RepRef, Option<Covered>>,
    compared: usize,
}

/// Partie DASH de l'état d'un manifeste, partagée par le contrôle et par chaque session ouverte
/// sur lui.
pub(crate) struct DashState {
    pub model: Arc<DashModel>,
    /// **Seul** dépôt des index et des fichiers entiers de la session.
    pub indexes: Arc<DashIndexes>,
    pub clock: Arc<dyn DashClock>,
    facts: HashMap<RepRef, RepFacts>,
    roles: HashMap<RepRef, VariantRef>,
    counts: Mutex<IndexCounts>,
}

#[allow(clippy::cast_precision_loss)] // secondes, pour l'affichage
fn secs(ns: u64) -> f64 {
    ns as f64 / 1e9
}

fn index(i: usize) -> u32 {
    u32::try_from(i).unwrap_or(u32::MAX)
}

impl DashState {
    /// Faits de chaque Representation, sans requête, à l'heure que `indexes` garde ; `None` si
    /// `cancel` est levé.
    pub(crate) fn new(
        model: &Arc<DashModel>,
        indexes: Arc<DashIndexes>,
        clock: Arc<dyn DashClock>,
        cancel: &AtomicBool,
    ) -> Option<DashState> {
        let mut state = DashState {
            facts: HashMap::new(),
            roles: HashMap::new(),
            counts: Mutex::default(),
            model: Arc::clone(model),
            indexes,
            clock,
        };
        for (n, r) in (0u32..).zip(&model.variant_reps) {
            state.roles.insert(*r, VariantRef::Variant(n));
        }
        for (n, r) in (0u32..).zip(&model.rendition_reps) {
            state.roles.insert(*r, VariantRef::Rendition(n));
        }
        let mut sg = model.segmenter();
        let reps = [
            &model.variant_reps,
            &model.rendition_reps,
            &model.other_reps,
        ];
        for &r in reps.into_iter().flatten() {
            if cancel.load(Ordering::SeqCst) {
                return None;
            }
            let segs = model.segments_at(&mut sg, r, state.now()).ok();
            let facts = state.facts_of(r, segs.as_ref().map(|(s, _)| s));
            state.facts.insert(r, facts);
        }
        Some(state)
    }

    /// Heure des fenêtres d'un direct, fixée à l'ouverture ; `None` pour un MPD statique.
    fn now(&self) -> Option<ma_open::ott::MpdTime> {
        self.model
            .is_live()
            .then(|| self.indexes.live_time(self.clock.as_ref()))
    }

    fn facts_of(&self, r: RepRef, segs: Option<&DashSegments>) -> RepFacts {
        let Some(s) = segs else {
            return RepFacts {
                kind: None,
                has_index: false,
                segments: None,
            };
        };
        if s.kind() == AddressingKind::Base {
            // `BaseURL` seule : le fichier entier, un segment ; sans elle, l'adresse est le MPD.
            let has_index = s.base().is_some();
            let whole = !has_index && s.file().is_some_and(|f| f != self.model.location);
            let period = &self.model.mpd.periods[r.period as usize];
            let lasts = period.resolved_duration.map_or(0.0, |d| secs(d.0));
            return RepFacts {
                kind: Some(AddressingKind::Base),
                has_index,
                segments: whole.then_some((1, lasts)),
            };
        }
        let last = s.len().checked_sub(1).and_then(|k| s.get(k));
        let covered = s.get(0).zip(last).map_or(0, |(a, b)| {
            let end = b.start.0.saturating_add(b.duration.0);
            end.saturating_sub(a.start.0)
        });
        RepFacts {
            kind: Some(s.kind()),
            has_index: false,
            segments: Some((u32::try_from(s.len()).unwrap_or(u32::MAX), secs(covered))),
        }
    }

    fn counts(&self) -> std::sync::MutexGuard<'_, IndexCounts> {
        self.counts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Index de `r` rendu par le contrôle : ses segments sont comptés, l'index n'est pas gardé (il
    /// ne l'est que dans la borne de `DashIndexes`).
    pub(crate) fn indexed(&self, r: RepRef, i: &SidxIndex) {
        let allowed = {
            let mut c = self.counts();
            c.compared = c.compared.saturating_add(i.segments.len());
            c.compared <= MAX_COUNT_COMPARISONS
        };
        let count = allowed
            .then(|| indexed_segments(&self.model, r, i))
            .flatten()
            .map(|(n, ns)| (n, secs(ns)));
        self.counts().by_rep.insert(r, count);
    }

    /// Representation de `which`.
    pub(crate) fn rep(&self, which: VariantRef) -> Option<RepRef> {
        let (reps, n) = match which {
            VariantRef::Variant(n) => (&self.model.variant_reps, n),
            VariantRef::Rendition(n) => (&self.model.rendition_reps, n),
        };
        reps.get(n as usize).copied()
    }

    /// Ce que le résumé et l'arbre disent de `r`.
    pub(crate) fn rep_info(&self, r: RepRef) -> DashRepInfo {
        let facts = self.facts.get(&r);
        let kind = facts.and_then(|f| f.kind);
        let counted = self.counts().by_rep.contains_key(&r);
        // Lu mais pas encore compté : le contrôle le rend juste après.
        let index_pending = facts.is_some_and(|f| f.has_index)
            && !counted
            && matches!(
                self.indexes.state(r),
                IndexState::ToRead | IndexState::Read(_)
            );
        DashRepInfo {
            period: r.period,
            aset: r.set,
            rep_id: rep_id(&self.model, r),
            segments: self.covered(r).map(|(n, _)| n),
            origin: match kind {
                Some(AddressingKind::TemplateNumber | AddressingKind::TemplateTimeline) => {
                    SegmentOriginName::Computed
                }
                Some(AddressingKind::List | AddressingKind::Base) | None => {
                    SegmentOriginName::Listed
                }
            },
            index_pending,
            index_failed: facts.is_some_and(|f| f.has_index)
                && matches!(self.indexes.state(r), IndexState::Failed(_)),
            bandwidth: self.model.rep(r).bandwidth,
            protected: !self.model.set(r).content_protection.is_empty()
                || !self.model.rep(r).content_protection.is_empty(),
        }
    }

    /// Segments connus de `r` : ceux de son index une fois lu, sinon ceux du MPD.
    fn covered(&self, r: RepRef) -> Option<Covered> {
        let counted = self.counts().by_rep.get(&r).copied();
        counted.unwrap_or_else(|| self.facts.get(&r)?.segments)
    }

    /// Durée des segments de `r` (s) ; `None` tant qu'ils ne sont pas connus.
    pub(crate) fn covered_s(&self, r: RepRef) -> Option<f64> {
        self.covered(r).map(|(_, s)| s)
    }

    /// Period du MPD.
    pub(crate) fn periods(&self) -> Vec<PeriodSummary> {
        (0u32..)
            .zip(&self.model.mpd.periods)
            .map(|(period, p)| PeriodSummary {
                period,
                id: p.id.clone(),
                start_s: secs(p.resolved_start.0),
                duration_s: p.resolved_duration.map(|d| secs(d.0)),
            })
            .collect()
    }

    /// `AdaptationSet` du MPD, par Period.
    pub(crate) fn sets(&self) -> Vec<SetSummary> {
        let mut out = Vec::new();
        for (period, p) in (0u32..).zip(&self.model.mpd.periods) {
            for (aset, a) in (0u32..).zip(&p.adaptation_sets) {
                out.push(self.set_summary(period, aset, a));
            }
        }
        out
    }

    fn set_summary(&self, period: u32, aset: u32, a: &AdaptationSet) -> SetSummary {
        let reps = || reps_of(period, aset, a);
        let kind = common(reps().map(|r| self.model.kind(r))).unwrap_or(a.kind);
        let addressing = common(reps().map(|r| self.facts.get(&r).and_then(|f| f.kind)));
        let shared = || common(a.representations.iter().map(|r| r.codecs.as_ref()));
        SetSummary {
            period,
            aset,
            content: match kind {
                ContentKind::Video => DashContentName::Video,
                ContentKind::Audio => DashContentName::Audio,
                ContentKind::Text => DashContentName::Text,
                ContentKind::Image => DashContentName::Image,
                ContentKind::Other => DashContentName::Other,
            },
            codecs: a.codecs.clone().or_else(|| shared().flatten().cloned()),
            addressing: addressing.flatten().map(|k| match k {
                AddressingKind::TemplateNumber => AddressingName::TemplateNumber,
                AddressingKind::TemplateTimeline => AddressingName::TemplateTimeline,
                AddressingKind::List => AddressingName::List,
                AddressingKind::Base => AddressingName::Base,
            }),
            lang: a.lang.clone(),
            protected: !a.content_protection.is_empty()
                || a.representations
                    .iter()
                    .any(|r| !r.content_protection.is_empty()),
        }
    }
}

fn reps_of(period: u32, set: u32, a: &AdaptationSet) -> impl Iterator<Item = RepRef> {
    (0..index(a.representations.len())).map(move |rep| RepRef { period, set, rep })
}

/// Valeur que tous partagent.
fn common<T: PartialEq>(mut all: impl Iterator<Item = T>) -> Option<T> {
    let first = all.next()?;
    all.all(|x| x == first).then_some(first)
}

fn rep_id(m: &DashModel, r: RepRef) -> String {
    let id = m.rep(r).id.clone();
    id.unwrap_or_else(|| r.rep.to_string())
}

// ------------------------------------------------------------------ comptes par élément

/// Erreurs et avertissements des messages du manifeste, relevés en une passe.
#[derive(Debug, Default)]
pub(crate) struct Tally {
    variants: HashMap<u64, (u64, u64)>,
    renditions: HashMap<u64, (u64, u64)>,
    /// Par chemin d'élément, descendants compris, jusqu'à la Representation.
    paths: HashMap<String, (u64, u64)>,
}

impl Tally {
    pub(crate) fn of(state: &ManifestState) -> Tally {
        state.fold(Tally::default(), Tally::add)
    }

    fn add(&mut self, m: &Message) {
        let bump = |c: &mut (u64, u64)| match m.severity {
            Severity::Error => c.0 += 1,
            Severity::Warning => c.1 += 1,
            Severity::Info => {}
        };
        if m.severity == Severity::Info {
            return;
        }
        // Entier seulement : `hls-average-bandwidth-unchecked` a un paramètre texte `rendition`.
        if let Some(n) = uint_param(&m.params, "variant") {
            bump(self.variants.entry(n).or_default());
        }
        if let Some(n) = uint_param(&m.params, "rendition") {
            bump(self.renditions.entry(n).or_default());
        }
        for prefix in prefixes(text_param(&m.params, "path").unwrap_or_default()) {
            if let Some(c) = self.paths.get_mut(prefix) {
                bump(c);
            } else {
                bump(self.paths.entry(prefix.to_owned()).or_default());
            }
        }
    }

    pub(crate) fn which(&self, w: VariantRef) -> (u64, u64) {
        let (all, n) = match w {
            VariantRef::Variant(n) => (&self.variants, n),
            VariantRef::Rendition(n) => (&self.renditions, n),
        };
        all.get(&u64::from(n)).copied().unwrap_or_default()
    }

    fn path(&self, p: &MpdPos) -> (u64, u64) {
        self.paths.get(&p.path.0).copied().unwrap_or_default()
    }
}

/// Chemins des trois premiers éléments de `path` (Period, `AdaptationSet`, Representation ou
/// `EventStream`), attribut retiré. `ma_dash` n'écrit ni « / » ni « @ » dans un `@id`.
fn prefixes(path: &str) -> impl Iterator<Item = &str> {
    let path = path.split(['@', '#']).next().unwrap_or(path);
    path.match_indices('/')
        .map(|(i, _)| i)
        .chain([path.len()])
        .filter(|&i| i > 0)
        .take(3)
        .map(|i| &path[..i])
}

// ------------------------------------------------------------------ arbre

/// Arbre d'une session DASH : MPD › Period › `AdaptationSet` › Representation, et les
/// `EventStream` de chaque Period. Une Representation vidéo ou audio est un nœud `variant:<n>` ou
/// `rendition:<n>` ; celle qui est analysée porte `sub` (son sous-arbre).
pub(crate) fn structure(
    inner: Structure,
    state: &ManifestState,
    dash: &DashState,
    which: Option<VariantRef>,
    indexed: bool,
) -> Structure {
    let m = &dash.model;
    let mut tree = Tree {
        state,
        dash,
        which,
        indexed,
        done: state.control_ended(),
        tally: Tally::of(state),
        sub: None,
    };
    let (errors, warnings) = (inner.root.errors, inner.root.warnings);
    tree.sub = Some(match inner.root.kind {
        NodeKind::TransportStream { .. } => vec![inner.root],
        // fMP4 : ses segments d'initialisation, sans racine `bmff`.
        NodeKind::Bmff { .. } => inner.root.children,
        _ => Vec::new(),
    });
    let children = (0u32..)
        .zip(&m.mpd.periods)
        .zip(dash.periods())
        .map(|((pi, p), s)| {
            let mut nodes: Vec<_> = (0u32..)
                .zip(&p.adaptation_sets)
                .map(|(si, a)| tree.set(pi, si, a))
                .collect();
            nodes.extend((0u32..).zip(event_streams(p)).map(|(k, e)| {
                let kind = NodeKind::EventStream {
                    period: pi,
                    stream: k,
                    scheme: e.scheme.clone(),
                    events: index(e.events.len()),
                };
                tree.parent(format!("events:{pi}:{k}"), kind, &e.pos, Vec::new())
            }));
            let kind = NodeKind::Period {
                period: pi,
                id: s.id,
                start_s: s.start_s,
                duration_s: s.duration_s,
            };
            tree.parent(format!("period:{pi}"), kind, &p.pos, nodes)
        })
        .collect();
    let root = node(
        "manifest".to_owned(),
        NodeKind::Manifest {
            format: OttFormatName::Dash,
            live: state.manifest.live,
            encrypted: state.manifest.encrypted,
            periods: Some(index(m.mpd.periods.len())),
        },
        errors,
        warnings,
        children,
        indexed && tree.done,
    );
    Structure {
        generation: inner.generation,
        root,
    }
}

/// `EventStream` d'une Period : les siens, puis ceux de ses `AdaptationSet` (numérotation de
/// `EventSourceView::DashEvent`).
fn event_streams(p: &ma_open::ott::MpdPeriod) -> impl Iterator<Item = &EventStream> {
    let sets = p.adaptation_sets.iter().flat_map(|a| &a.event_streams);
    p.event_streams.iter().chain(sets)
}

struct Tree<'a> {
    state: &'a ManifestState,
    dash: &'a DashState,
    which: Option<VariantRef>,
    indexed: bool,
    done: bool,
    tally: Tally,
    /// Sous-arbre de la Representation analysée, pris une fois.
    sub: Option<Vec<StructureNode>>,
}

impl Tree<'_> {
    /// Nœud compté par son chemin, prêt quand ses enfants le sont.
    fn parent(
        &self,
        id: String,
        kind: NodeKind,
        pos: &MpdPos,
        children: Vec<StructureNode>,
    ) -> StructureNode {
        let (errors, warnings) = self.tally.path(pos);
        let pending = |c: &StructureNode| c.state == crate::api::NodeState::Pending;
        let ready = self.done && !children.iter().any(pending);
        node(id, kind, errors, warnings, children, ready)
    }

    fn set(&mut self, period: u32, aset: u32, a: &AdaptationSet) -> StructureNode {
        let s = self.dash.set_summary(period, aset, a);
        let children = reps_of(period, aset, a).map(|r| self.rep(r)).collect();
        let kind = NodeKind::AdaptationSet {
            period,
            aset,
            content: s.content,
            codecs: s.codecs,
            addressing: s.addressing,
            lang: s.lang,
            protected: s.protected,
        };
        self.parent(format!("aset:{period}:{aset}"), kind, &a.pos, children)
    }

    fn rep(&mut self, r: RepRef) -> StructureNode {
        let info = self.dash.rep_info(r);
        let role = self.dash.roles.get(&r).copied();
        let analyzed = role.is_some() && role == self.which;
        let ready = self.done && (!analyzed || self.indexed);
        let (id, kind) = match role {
            Some(VariantRef::Variant(n)) => {
                let v = &self.state.manifest.variants[n as usize];
                let extra = self.state.reconstructed_of(n);
                let kind = NodeKind::Variant {
                    variant: n,
                    bandwidth: v.bandwidth,
                    resolution: v.resolution,
                    codecs: v.codecs.clone(),
                    analyzed,
                    encrypted: v.encryption.is_some(),
                    error: v.error.as_ref().map(crate::convert::net_short),
                    listed_s: self.dash.covered_s(r).filter(|_| v.error.is_none()),
                    reconstructed: extra.map(|x| index(x.len())),
                    reconstructed_s: None,
                    dash: Some(info),
                };
                (format!("variant:{n}"), kind)
            }
            Some(VariantRef::Rendition(n)) => {
                let x = &self.state.manifest.renditions[n as usize];
                let kind = NodeKind::Rendition {
                    rendition: n,
                    kind: rendition_kind(x.kind),
                    language: x.language.clone(),
                    name: x.name.clone(),
                    analyzed,
                    dash: Some(info),
                };
                (format!("rendition:{n}"), kind)
            }
            None => {
                let rep = self.dash.model.rep(r);
                let kind = NodeKind::DashRepresentation {
                    period: r.period,
                    aset: r.set,
                    rep_id: info.rep_id,
                    bandwidth: rep.bandwidth,
                    codecs: rep.codecs.clone(),
                };
                let id = format!("rep:{}:{}:{}", r.period, r.set, r.rep);
                return self.parent(id, kind, &rep.pos, Vec::new());
            }
        };
        let (errors, warnings) = role.map_or((0, 0), |w| self.tally.which(w));
        let children = if matches!(role, Some(VariantRef::Variant(_))) && analyzed {
            self.sub.take().unwrap_or_default()
        } else {
            Vec::new()
        };
        node(id, kind, errors, warnings, children, ready)
    }
}

// ------------------------------------------------------------------ texte du MPD

/// Éléments situés dans leur ligne (`ManifestLine::elements`), au plus par texte (les premiers) :
/// borne d'un MPD hostile ; au-delà, le renvoi mène à la ligne.
const MAX_LINE_ELEMENTS: usize = 20_000;

/// Élément qui commence à une ligne du MPD, et fin de son bloc.
#[derive(Debug, Default)]
struct LineMark<'a> {
    path: &'a str,
    fold_end: Option<u32>,
    /// Tous ceux qui y commencent.
    all: Vec<&'a MpdPos>,
}

/// Met sur chaque ligne du MPD l'élément qui y commence (le plus extérieur) et la fin de son bloc.
/// `text` : le texte dont viennent ces lignes.
pub(crate) fn mark_lines(m: &DashModel, text: &str, lines: &mut [ManifestLine]) {
    let mut marks: HashMap<u32, LineMark<'_>> = HashMap::new();
    each_element(m, &mut |p| {
        let mark = marks.entry(p.line).or_insert_with(|| LineMark {
            path: &p.path.0,
            fold_end: None,
            all: Vec::new(),
        });
        mark.all.push(p);
        if p.end_line > p.line {
            mark.fold_end = mark.fold_end.max(Some(p.end_line));
        }
    });
    let mut left = MAX_LINE_ELEMENTS;
    let mut start = 0usize;
    for ((n, l), raw) in (1u32..).zip(lines).zip(text.split_inclusive('\n')) {
        if let Some(mark) = marks.get_mut(&n) {
            l.path = Some(mark.path.to_owned());
            l.fold_end = mark.fold_end;
            if mark.all.len() > 1 && left > 0 {
                mark.all.sort_by_key(|p| p.start);
                mark.all.truncate(left);
                left -= mark.all.len();
                l.elements = Some(columns(&mark.all, &l.text, start));
            }
        }
        start += raw.len();
    }
}

/// Place de chaque élément dans la ligne `line`, qui commence à l'octet `start` du texte, en un
/// seul passage (`all` : dans l'ordre du texte).
fn columns(all: &[&MpdPos], line: &str, start: usize) -> Vec<ManifestElement> {
    let mut out = Vec::with_capacity(all.len());
    let (mut at, mut column) = (0usize, 0usize);
    for p in all {
        let to = (p.start as usize).saturating_sub(start);
        let Some(between) = line.get(at..to) else {
            continue;
        };
        column += between.encode_utf16().count();
        at = to;
        out.push(ManifestElement {
            path: p.path.0.clone(),
            column: u32::try_from(column).unwrap_or(u32::MAX),
        });
    }
    out
}

/// Chaque élément du modèle, un parent avant ses enfants.
fn each_element<'a>(m: &'a DashModel, see: &mut impl FnMut(&'a MpdPos)) {
    fn info<'a>(s: &'a SegmentInfoDecl, see: &mut impl FnMut(&'a MpdPos)) {
        if let Some(b) = &s.base {
            see(&b.pos);
        }
        let list = s.list.as_ref().map(|l| (&l.pos, &l.common));
        let template = s.template.as_ref().map(|t| (&t.pos, &t.common));
        for (pos, common) in list.into_iter().chain(template) {
            see(pos);
            if let Some(t) = &common.timeline {
                see(&t.pos);
            }
        }
    }
    fn streams<'a>(all: &'a [EventStream], see: &mut impl FnMut(&'a MpdPos)) {
        for s in all {
            see(&s.pos);
            s.events.iter().for_each(|e| see(&e.pos));
        }
    }
    let mpd = &m.mpd;
    see(&mpd.pos);
    mpd.base_urls.iter().for_each(|b| see(&b.pos));
    for p in &mpd.periods {
        see(&p.pos);
        p.base_urls.iter().for_each(|b| see(&b.pos));
        p.asset_identifier.iter().for_each(|d| see(&d.pos));
        p.supplemental.iter().for_each(|d| see(&d.pos));
        info(&p.segment_info, see);
        streams(&p.event_streams, see);
        for a in &p.adaptation_sets {
            see(&a.pos);
            let own = [
                &a.roles,
                &a.accessibility,
                &a.supplemental,
                &a.inband_event_streams,
            ];
            own.into_iter().flatten().for_each(|d| see(&d.pos));
            a.content_protection.iter().for_each(|c| see(&c.pos));
            a.base_urls.iter().for_each(|b| see(&b.pos));
            info(&a.segment_info, see);
            streams(&a.event_streams, see);
            for r in &a.representations {
                see(&r.pos);
                r.audio_channels.iter().for_each(|d| see(&d.pos));
                r.content_protection.iter().for_each(|c| see(&c.pos));
                r.inband_event_streams.iter().for_each(|d| see(&d.pos));
                r.base_urls.iter().for_each(|b| see(&b.pos));
                info(&r.segment_info, see);
            }
        }
    }
    mpd.elements.iter().for_each(see);
}

// ------------------------------------------------------------------ segments calculés

/// Page des segments calculés de `which` (`Engine::computed_segments`) ; `text` : le MPD.
///
/// # Errors
/// `InvalidRequest { variant }`, `InvalidRequest { rendition }`.
pub(crate) fn computed_segments(
    dash: &DashState,
    text: &str,
    which: VariantRef,
    from: u32,
    count: u32,
) -> Result<ComputedPage, ApiError> {
    let r = dash.rep(which).ok_or(ApiError::InvalidRequest {
        field: match which {
            VariantRef::Variant(_) => RequestField::Variant,
            VariantRef::Rendition(_) => RequestField::Rendition,
        },
    })?;
    let m = &dash.model;
    let Ok((segs, _)) = m.segments_at(&mut m.segmenter(), r, dash.now()) else {
        return Ok(ComputedPage::default());
    };
    if !matches!(
        segs.kind(),
        AddressingKind::TemplateNumber | AddressingKind::TemplateTimeline
    ) {
        return Ok(ComputedPage::default());
    }
    let period = m.mpd.periods[r.period as usize].resolved_start.0;
    let total = u32::try_from(segs.len()).unwrap_or(u32::MAX);
    let rows = (from..from.saturating_add(count).min(total))
        .filter_map(|rank| {
            let s = segs.get(u64::from(rank))?;
            Some(ComputedSegmentLine {
                rank,
                number: s.number,
                time: s.time,
                uri: shown_url(&s.uri),
                start_s: secs(period.saturating_add(s.start.0)),
                duration_s: secs(s.duration.0),
            })
        })
        .collect();
    Ok(ComputedPage {
        anchor_line: timeline(m, r).map_or_else(
            || segs.anchor().open_end_line(text),
            |p| p.open_end_line(text),
        ),
        total,
        capped: segs.capped(),
        rows,
    })
}

/// Position de la `SegmentTimeline` en vigueur : celle du niveau le plus bas qui en a une.
fn timeline(m: &DashModel, r: RepRef) -> Option<&MpdPos> {
    let levels = [
        &m.rep(r).segment_info,
        &m.set(r).segment_info,
        &m.mpd.periods[r.period as usize].segment_info,
    ];
    levels
        .into_iter()
        .find_map(|i| Some(&i.template.as_ref()?.common.timeline.as_ref()?.pos))
}

// ------------------------------------------------------------------ table des segments

/// Place d'un segment dans le MPD : Period, `$Number$`, `$Time$`.
pub(crate) type Place = (Option<u32>, Option<u64>, Option<u64>);

pub(crate) fn place(d: Option<DashSeg>) -> Place {
    d.map_or((None, None, None), |d| (Some(d.period), d.number, d.time))
}

pub(crate) fn origin_name(o: SegmentOrigin) -> SegmentOriginName {
    match o {
        SegmentOrigin::Listed { .. } => SegmentOriginName::Listed,
        SegmentOrigin::Reconstructed => SegmentOriginName::Reconstructed,
        SegmentOrigin::Computed => SegmentOriginName::Computed,
    }
}

/// Segments de toute la table par Period et par origine (`SegmentPage::tallies`) ; `None` pour HLS.
pub(crate) fn tallies(table: &SegmentTable) -> Option<Vec<SegmentTally>> {
    let mut out: Vec<SegmentTally> = Vec::new();
    for (d, origin) in table.dash_places() {
        let origin = origin_name(origin);
        let numbers = d.number.map(|n| (n, n));
        let times = d.time.map(|t| (t, t));
        // Une Period a au plus trois origines, et ses lignes se suivent.
        let same = |t: &&mut SegmentTally| (t.period, t.origin) == (d.period, origin);
        match out.iter_mut().rev().take(3).find(same) {
            Some(t) => {
                t.count += 1;
                t.numbers = t.numbers.zip(numbers).map(|(a, b)| (a.0, b.1));
                t.times = t.times.zip(times).map(|(a, b)| (a.0, b.1));
            }
            None => out.push(SegmentTally {
                period: d.period,
                origin,
                count: 1,
                numbers,
                times,
            }),
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Débuts de Period (`OttMarks::periods`) ; `None` pour HLS.
pub(crate) fn period_marks(
    rows: &[SegmentRow],
    fraction: impl Fn(u64) -> f64,
) -> Option<Vec<PeriodMark>> {
    rows.first()?.dash?;
    let changes = rows.iter().filter(|r| r.marks.period_change);
    let mark = |r: &SegmentRow| {
        Some(PeriodMark {
            period: r.dash?.period,
            fraction: fraction(r.virt.start),
        })
    };
    Some(changes.filter_map(mark).collect())
}

/// Numéro à montrer d'une ligne : `$Number$`, sinon `$Time$`, sinon rang dans la Period ; HLS,
/// numéro de séquence.
pub(crate) fn shown_number(r: &SegmentRow) -> u64 {
    match r.dash {
        Some(d) => d.number.or(d.time).unwrap_or(r.seq & u64::from(u32::MAX)),
        None => r.seq,
    }
}

/// Representations de la suite ouverte : seuls leurs messages ont une ligne dans la table.
pub(crate) struct OpenReps {
    model: Arc<DashModel>,
    chain: HashSet<RepRef>,
}

impl OpenReps {
    /// `None` hors d'une Representation DASH ouverte.
    pub(crate) fn of(media: &dyn MediaFile) -> Option<OpenReps> {
        let ott = media.ott()?;
        let model = ott.manifest.dash()?;
        let start = match ott.variant? {
            VariantRef::Variant(n) => model.variant_reps.get(n as usize),
            VariantRef::Rendition(n) => model.rendition_reps.get(n as usize),
        };
        let (chain, _) = representation_chain(model, *start?);
        Some(OpenReps {
            model: Arc::clone(model),
            chain: chain.into_iter().map(|(r, _)| r).collect(),
        })
    }

    /// Ligne de la table que désigne un message sans position d'octet. Un message du contrôle (qui a
    /// une `variant` ou une `rendition`) nomme son `segment` par numéro dans sa Period ; un message
    /// de la table (`ott-segment-lost`, sans `path`), par sa ligne.
    pub(crate) fn segment<K: AsRef<str>>(
        &self,
        table: &SegmentTable,
        params: &[(K, Param)],
    ) -> Option<u32> {
        let segment = uint_param(params, "segment")?;
        let rank = |reps: &[RepRef], n: u64| reps.get(usize::try_from(n).ok()?).copied();
        let r = if let Some(n) = uint_param(params, "variant") {
            rank(&self.model.variant_reps, n)?
        } else if let Some(n) = uint_param(params, "rendition") {
            rank(&self.model.rendition_reps, n)?
        } else if text_param(params, "path").is_some() {
            return None;
        } else {
            let line = u32::try_from(segment).ok()?;
            return (line < table.len()).then_some(line);
        };
        self.chain
            .contains(&r)
            .then(|| table.dash_index(r.period, segment))?
    }
}

/// [`OpenReps`] d'un média, cherché une fois par réponse et seulement s'il sert.
#[derive(Default)]
pub(crate) struct LazyReps(OnceCell<Option<OpenReps>>);

impl LazyReps {
    pub(crate) fn get(&self, media: &dyn MediaFile) -> Option<&OpenReps> {
        self.0.get_or_init(|| OpenReps::of(media)).as_ref()
    }
}

/// Erreurs et avertissements du contrôle par ligne de `table`, en une passe des messages.
pub(crate) fn row_counts(
    state: &ManifestState,
    reps: &OpenReps,
    table: &SegmentTable,
) -> HashMap<u32, (u64, u64)> {
    state.fold(HashMap::new(), |out, m| {
        if m.severity == Severity::Info {
            return;
        }
        if let Some(i) = reps.segment(table, &m.params) {
            let c: &mut (u64, u64) = out.entry(i).or_default();
            if m.severity == Severity::Error {
                c.0 += 1;
            } else {
                c.1 += 1;
            }
        }
    })
}

// ------------------------------------------------------------------ alignement

/// Période des PTS (33 bits à 90 kHz), en secondes.
const PTS_WRAP_S: f64 = 8_589_934_592.0 / 90_000.0;

/// Instant dans la présentation d'un PTS mesuré `at`, relatif à sa Period et connu modulo 2^33 : le
/// tour est celui du début déclaré du segment, quand il est connu.
fn in_presentation(period_start: f64, at: f64, declared: Option<f64>) -> f64 {
    let turns = declared.map_or(0.0, |d| ((d - at) / PTS_WRAP_S).round());
    period_start + at + turns * PTS_WRAP_S
}

/// Donne à chaque ligne de l'alignement sa Period et la place de son segment dans chaque colonne, et
/// met ses instants dans la présentation (le contrôle les mesure dans la Period). `seq` porte la
/// Period et le rang.
pub(crate) fn place_alignment(dash: &DashState, columns: &[u32], rows: &mut [AlignmentRow]) {
    let m = &dash.model;
    let mut sg = m.segmenter();
    let columns: Vec<_> = columns
        .iter()
        .map(|&v| {
            let r = dash.rep(VariantRef::Variant(v))?;
            let segs = m.segments_at(&mut sg, r, dash.now()).ok().map(|(s, _)| s);
            Some((r, segs, dash.covered(r).map_or(0, |(n, _)| u64::from(n))))
        })
        .collect();
    for row in rows {
        let period = u32::try_from(row.seq >> 32).ok();
        let rank = row.seq & u64::from(u32::MAX);
        row.period = period;
        let mut places = Vec::with_capacity(columns.len());
        for (k, column) in columns.iter().enumerate() {
            let Some((r, segs, indexed)) = column.as_ref().filter(|c| Some(c.0.period) == period)
            else {
                places.push(None);
                continue;
            };
            let at = row.starts_s.get_mut(k).and_then(Option::as_mut);
            let measured = at.is_some();
            // Un index ne donne ni numéro ni instant, seulement un nombre de segments.
            let own = segs.as_ref().filter(|s| s.kind() != AddressingKind::Base);
            let declared = own.and_then(|s| s.get(rank));
            if let Some(at) = at {
                let start = secs(m.mpd.periods[r.period as usize].resolved_start.0);
                *at = in_presentation(start, *at, declared.as_ref().map(|s| secs(s.start.0)));
            }
            let exists = measured || declared.is_some() || (own.is_none() && rank < *indexed);
            places.push(exists.then(|| SegmentPlace {
                number: declared.as_ref().and_then(|s| s.number),
                time: declared.as_ref().and_then(|s| s.time),
            }));
        }
        let first = row.starts_s.iter().position(Option::is_some);
        if let Some(p) = first.and_then(|k| places.get(k).copied().flatten()) {
            (row.number, row.time) = (p.number, p.time);
        }
        row.places = Some(places);
    }
}

/// Chemin de l'`Event` de rang `event` du flux `stream` (numérotation de
/// `EventSourceView::DashEvent`) dans le MPD.
pub(crate) fn event_path(m: &DashModel, period: u32, stream: u32, event: u32) -> Option<String> {
    let p = m.mpd.periods.get(period as usize)?;
    let s = event_streams(p).nth(stream as usize)?;
    Some(s.events.get(event as usize)?.pos.path.0.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measured_start_follows_the_declared_turn() {
        // Period à 100 s ; segment déclaré après 300 jours, mesuré modulo 2^33 et 20 ms plus tard.
        let declared = 300.0 * 86_400.0;
        let at = (declared + 0.02) % PTS_WRAP_S;
        let got = in_presentation(100.0, at, Some(declared));
        assert!((got - declared - 100.02).abs() < 1e-3, "{got}");
    }

    #[test]
    fn prefixes_stop_at_the_representation() {
        let all = |p| prefixes(p).collect::<Vec<_>>();
        assert_eq!(
            all("Period[0]/AdaptationSet[1]/Representation[v720]/SegmentTemplate[0]@media"),
            [
                "Period[0]",
                "Period[0]/AdaptationSet[1]",
                "Period[0]/AdaptationSet[1]/Representation[v720]"
            ]
        );
        assert_eq!(all("Period[1]@start"), ["Period[1]"]);
        assert_eq!(all("MPD@type"), ["MPD"]);
        assert_eq!(all(""), [""; 0]);
    }
}
