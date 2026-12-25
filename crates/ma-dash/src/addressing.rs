//! Adressage des segments d'une `Representation` (ISO/IEC 23009-1 §5.3.9) : héritage des
//! déclarations `Period` › `AdaptationSet` › `Representation`, `SegmentTemplate` (`$Number$`,
//! `SegmentTimeline`), `SegmentList`, `SegmentBase`. Calcul paresseux et borné : seule la
//! timeline compacte (une entrée par `S`) est gardée ; `get` par recherche binaire.
//!
//! Toute valeur du MPD est non fiable : arithmétique vérifiée (u128 pour les conversions), `r`
//! négatif, `d` nul et débordements n'entraînent ni panique ni boucle.

use std::collections::HashMap;
use std::sync::Arc;

use ma_core::{Param, Severity};
use url::Url;

use crate::base_url::RepRef;
use crate::messages::{
    DASH_MALFORMED_ATTRIBUTE, DASH_SEGMENT_COUNT_CAPPED, DASH_SEGMENT_INFO_CONFLICT, sub_family,
};
use crate::{
    ByteRange, Finding, MAX_PARAM_CHARS, MAX_URL_BYTES, Mpd, MultiCommon, Nanos, Pos,
    SegmentBaseDecl, SegmentInfoDecl, SegmentUrl, Template, Timeline, UrlRange,
};

/// Segments calculés au plus par Representation ; au-delà, `dash-segment-count-capped`.
pub const MAX_SEGMENTS_PER_REPRESENTATION: u64 = 200_000;

const NS: u128 = 1_000_000_000;

/// Type d'adressage effectif.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressingKind {
    TemplateNumber,
    TemplateTimeline,
    List,
    Base,
}

/// Un segment : rang (à partir de 0), `$Number$` et `$Time$` le cas échéant, début dans la
/// Period, durée, URI résolue et plage d'octets (`SegmentList`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SegmentRef {
    pub rank: u32,
    pub number: Option<u64>,
    pub time: Option<u64>,
    pub start: Nanos,
    pub duration: Nanos,
    pub uri: Url,
    pub range: Option<ByteRange>,
}

/// Suite de segments de même durée d'une `SegmentTimeline` (un `S`).
#[derive(Debug, Clone, Copy)]
struct Run {
    first: u64,
    t: u64,
    d: u64,
    count: u64,
}

/// Source des URI des segments : modèle ou liste, **partagés** entre les Representations qui
/// héritent de la même déclaration ([`Segmenter`]).
#[derive(Debug, Clone)]
enum Source {
    Template(Arc<Template>),
    List(Arc<[SegmentUrl]>),
    None,
}

/// Segment d'initialisation : URL déjà résolue, ou modèle développé à la demande
/// ([`SegmentIter::init`]).
#[derive(Debug, Clone)]
enum Init {
    None,
    Url(Url, Option<ByteRange>),
    Template(Arc<Template>),
}

/// Segments d'une Representation, calculés à la demande.
#[derive(Debug, Clone)]
pub struct SegmentIter {
    kind: AddressingKind,
    len: u64,
    capped: bool,
    init: Init,
    base_decl: Option<SegmentBaseDecl>,
    anchor: Pos,
    findings: Vec<Finding>,
    base: Arc<Url>,
    source: Source,
    /// Vide (et `open` absent) : durée fixe `seg_d`. Partagée entre les Representations de
    /// même timeline.
    runs: Arc<[Run]>,
    /// Suite du `S` ouvert, propre à la Representation (après `runs`).
    open: Option<Run>,
    rep_id: String,
    bandwidth: u64,
    start_number: u64,
    timescale: u64,
    pto: u64,
    seg_d: u64,
    period_ns: Option<u64>,
}

fn ticks_to_ns(ticks: u128, timescale: u64) -> Nanos {
    let ns = ticks.saturating_mul(NS) / u128::from(timescale.max(1));
    Nanos(u64::try_from(ns).unwrap_or(u64::MAX))
}

fn malformed(pos: &Pos, attribute: &str, value: &str, reason: &str) -> Finding {
    Finding {
        pos: pos.clone(),
        def: &DASH_MALFORMED_ATTRIBUTE,
        severity: Severity::Error,
        sub_family: sub_family(&DASH_MALFORMED_ATTRIBUTE),
        params: vec![
            ("attribute", Param::Text(attribute.to_owned())),
            (
                "value",
                Param::Text(value.chars().take(MAX_PARAM_CHARS).collect()),
            ),
            ("reason", Param::Text(reason.to_owned())),
        ],
    }
}

/// `Representation@id` utilisable dans un chemin (C6) : ni « . », ni « .. », ni « / », ni blanc,
/// au plus [`crate::MAX_REP_ID_BYTES`] octets (S21-2).
pub(crate) fn safe_id(id: &str) -> bool {
    id.len() <= crate::MAX_REP_ID_BYTES
        && id != "."
        && id != ".."
        && !id.contains('/')
        && !id.chars().any(char::is_whitespace)
}

fn kinds(d: &SegmentInfoDecl) -> usize {
    usize::from(d.base.is_some())
        + usize::from(d.list.is_some())
        + usize::from(d.template.is_some())
}

/// Fusion attribut par attribut, le niveau le plus bas l'emportant.
fn merge_common(levels: &[&MultiCommon]) -> MultiCommon {
    let mut m = MultiCommon::default();
    for c in levels {
        m.timescale = c.timescale.or(m.timescale);
        m.duration = c.duration.or(m.duration);
        m.start_number = c.start_number.or(m.start_number);
        m.presentation_time_offset = c.presentation_time_offset.or(m.presentation_time_offset);
        m.timeline = c.timeline.clone().or(m.timeline);
    }
    m
}

/// Timeline compacte d'une déclaration, indépendante de la Representation (S23) : suites
/// fermées, leur nombre total (borné à `MAX + 1`), et le dernier `S` ouvert (`r="-1"` sans `S`
/// suivant daté) dont le nombre dépend de la fin de la Period, donc du décalage.
#[derive(Debug, Clone)]
struct Prefix {
    runs: Arc<[Run]>,
    total: u64,
    /// `(t, d)` du `S` ouvert ; la timeline s'y arrête.
    open: Option<(u64, u64)>,
}

fn build_prefix(tl: &Timeline) -> Prefix {
    let mut runs = Vec::new();
    let mut total: u64 = 0;
    let mut open = None;
    // Premier `S` sans `@t` : 0 (ISO/IEC 23009-1, `S@t`).
    let mut prev_end: u128 = 0;
    for (i, s) in tl.entries.iter().enumerate() {
        if s.d == 0 {
            continue;
        }
        let t: u128 = s.t.map_or(prev_end, u128::from);
        let Ok(t64) = u64::try_from(t) else { break };
        let d = u128::from(s.d);
        let count: u128 = if s.r >= 0 {
            u128::from(s.r.unsigned_abs()) + 1
        } else if s.r == -1 {
            let until = tl.entries[i + 1..]
                .iter()
                .find(|n| n.d != 0)
                .and_then(|n| n.t.map(u128::from));
            match until {
                Some(u) if u > t => (u - t).div_ceil(d),
                Some(_) => 0,
                None => {
                    // Ouvert : jusqu'à la fin de la Period ; la timeline s'arrête là (un `S`
                    // suivant non daté est invalide, `dash-timeline-repeat-invalid`).
                    open = Some((t64, s.d));
                    break;
                }
            }
        } else {
            1
        };
        if count == 0 {
            continue;
        }
        let count64 = u64::try_from(count).unwrap_or(u64::MAX);
        runs.push(Run {
            first: total,
            t: t64,
            d: s.d,
            count: count64,
        });
        total = total.saturating_add(count64);
        prev_end = t.saturating_add(d.saturating_mul(count));
        if total > MAX_SEGMENTS_PER_REPRESENTATION {
            open = None;
            break;
        }
    }
    Prefix {
        runs: Arc::from(runs),
        total,
        open,
    }
}

/// Suite du `S` ouvert pour une Representation : jusqu'à la fin de sa Period (décalage et
/// échelle compris), un seul segment si cette fin est inconnue.
fn open_run(
    (t, d): (u64, u64),
    first: u64,
    pto: u64,
    timescale: u64,
    period_ns: Option<u64>,
) -> Option<Run> {
    let end: Option<u128> =
        period_ns.map(|ns| u128::from(pto) + u128::from(ns) * u128::from(timescale) / NS);
    let count = match end {
        Some(u) if u > u128::from(t) => (u - u128::from(t)).div_ceil(u128::from(d)),
        Some(_) => 0,
        None => 1,
    };
    (count > 0).then(|| Run {
        first,
        t,
        d,
        count: u64::try_from(count).unwrap_or(u64::MAX),
    })
}

/// Joint `rel` à `base` sous la borne [`MAX_URL_BYTES`] : texte trop long refusé avant la
/// jonction, URL trop longue refusée après (S22-2).
pub(crate) fn join_bounded(base: &Url, rel: &str) -> Option<Url> {
    let rel = rel.trim();
    if rel.len() > MAX_URL_BYTES {
        return None;
    }
    base.join(rel)
        .ok()
        .filter(|u| u.as_str().len() <= MAX_URL_BYTES)
}

/// Liste partagée et ce que sa lecture (une fois, sans la base) permet de juger de la jonction
/// de chaque `SegmentURL@media` sous une base quelconque, en O(1) par Representation (re-revue
/// T6 n° 3) : aucune jonction contre la base réelle, dont la copie (jusqu'à 16 Kio) par entrée
/// serait une amplification.
#[derive(Debug, Clone)]
struct SharedList {
    urls: Arc<[SegmentUrl]>,
    /// Première `media` trop longue seule, ou absolue (`schéma://…`) et trop longue.
    long: Option<usize>,
    /// Première `media` dont la jonction échoue, sous une base à schéma spécial (`http`…) puis
    /// non spécial.
    syntax: [Option<usize>; 2],
    /// Première `media` relative (jonction impossible sous une base sans chemin).
    relative: Option<usize>,
    /// `media` relative (hors chemin absolu) la plus longue, jointe à une base courte : rang et
    /// longueur. Jointe à `base`, sa longueur est au plus `base` + celle-ci.
    max_rel: Option<(usize, usize)>,
    /// Idem pour les `media` à chemin absolu (`/…`), jointes à l'origine de la base seule.
    max_root: Option<(usize, usize)>,
}

/// Bases courtes de référence, à schéma spécial et non spécial.
const PROBE_BASES: [&str; 2] = ["http://x/", "x-ma-probe://x/"];

/// Schéma spécial au sens de WHATWG URL (analyse des chemins et des hôtes).
fn special(u: &Url) -> bool {
    matches!(u.scheme(), "http" | "https" | "ws" | "wss" | "ftp" | "file")
}

/// `media` absolue : un schéma suivi de `//` (jointe sans la base).
fn absolute(m: &str) -> bool {
    m.split_once(':').is_some_and(|(scheme, rest)| {
        rest.starts_with("//")
            && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    })
}

fn shared_list(urls: &[SegmentUrl]) -> SharedList {
    let probes = PROBE_BASES.map(|b| Url::parse(b).ok());
    let mut l = SharedList {
        urls: Arc::from(urls),
        long: None,
        syntax: [None; 2],
        relative: None,
        max_rel: None,
        max_root: None,
    };
    let keep_max = |slot: &mut Option<(usize, usize)>, i: usize, n: usize| {
        if slot.is_none_or(|(_, m)| n > m) {
            *slot = Some((i, n));
        }
    };
    for (i, m) in urls.iter().enumerate() {
        let Some(m) = m.media.as_deref().map(str::trim) else {
            continue;
        };
        if m.len() > MAX_URL_BYTES {
            l.long.get_or_insert(i);
            continue;
        }
        let mut joined = 0;
        for (k, probe) in probes.iter().enumerate() {
            match probe.as_ref().map(|p| p.join(m)) {
                Some(Ok(u)) => joined = joined.max(u.as_str().len()),
                _ => {
                    l.syntax[k].get_or_insert(i);
                }
            }
        }
        if absolute(m) {
            if joined > MAX_URL_BYTES {
                l.long.get_or_insert(i);
            }
        } else {
            l.relative.get_or_insert(i);
            // `\…` n'est un chemin absolu que sous un schéma spécial : majorée comme relative.
            if m.starts_with('/') {
                keep_max(&mut l.max_root, i, joined);
            } else {
                keep_max(&mut l.max_rel, i, joined);
            }
        }
    }
    l
}

/// Déclarations lues par un [`Segmenter`] (chacune une fois).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct PreparedCounts {
    /// Modèles d'URL analysés (`@media`, `@initialization`).
    pub templates: u32,
    /// Timelines compactes construites (une par déclaration `SegmentTimeline`).
    pub timelines: u32,
    /// Listes de `SegmentURL` partagées.
    pub lists: u32,
    /// Suites gardées en tout par les timelines compactes (au plus une par `S` du MPD).
    pub retained_runs: u64,
    /// Bases résolues gardées : une pour le MPD, puis une par Period ou `AdaptationSet` dont
    /// la `BaseURL` se résout (un niveau sans `BaseURL` propre partage celle de son parent).
    pub bases: u32,
}

/// Calcul des segments des Representations d'un MPD, chaque déclaration héritée
/// (`SegmentTemplate`, `SegmentTimeline`, `SegmentList`) n'étant lue **qu'une fois** et partagée
/// entre les Representations qui en héritent : le travail par Representation ne dépend plus de
/// la taille de la déclaration héritée (revue T6).
#[derive(Debug)]
pub struct Segmenter<'a> {
    mpd: &'a Mpd,
    location: &'a Url,
    templates: HashMap<(usize, usize), Result<Arc<Template>, Finding>>,
    /// Par déclaration seule (adresse) : la partie propre à la Representation est calculée
    /// à part ([`open_run`]), rien n'est gardé par décalage (S23).
    timelines: HashMap<usize, Prefix>,
    /// Liste partagée et rang de la première `SegmentURL@media` trop longue.
    lists: HashMap<(usize, usize), SharedList>,
    /// Base résolue au niveau du MPD.
    mpd_base: Option<Arc<Url>>,
    /// Base résolue jusqu'à la Period (rang) : celle du MPD partagée si la Period n'en
    /// déclare pas (S24).
    period_bases: HashMap<u32, Arc<Url>>,
    /// Base résolue jusqu'à l'`AdaptationSet` (Period, rang) : celle de la Period partagée si
    /// l'`AdaptationSet` n'en déclare pas (S24) ; aucune copie par Representation.
    bases: HashMap<(u32, u32), Arc<Url>>,
    counts: PreparedCounts,
}

/// Segments de la Representation `rep` du MPD lu depuis `location` (un calcul isolé : pour
/// toutes les Representations d'un MPD, un seul [`Segmenter`]).
///
/// # Errors
/// Ceux de [`Segmenter::segments`].
pub fn segments(mpd: &Mpd, rep: RepRef, location: &Url) -> Result<SegmentIter, Finding> {
    Segmenter::new(mpd, location).segments(rep)
}

impl<'a> Segmenter<'a> {
    #[must_use]
    pub fn new(mpd: &'a Mpd, location: &'a Url) -> Segmenter<'a> {
        Segmenter {
            mpd,
            location,
            templates: HashMap::new(),
            timelines: HashMap::new(),
            lists: HashMap::new(),
            mpd_base: None,
            period_bases: HashMap::new(),
            bases: HashMap::new(),
            counts: PreparedCounts::default(),
        }
    }

    /// Déclarations lues jusqu'ici.
    #[must_use]
    pub fn prepared(&self) -> PreparedCounts {
        self.counts
    }

    /// Modèle `raw`, analysé une fois par déclaration ; trop long : refusé sans analyse (S22-3).
    fn template(&mut self, raw: &str) -> Result<Arc<Template>, Finding> {
        let key = (raw.as_ptr() as usize, raw.len());
        if let Some(t) = self.templates.get(&key) {
            return t.clone();
        }
        self.counts.templates += 1;
        let t = Template::parse(raw).map(Arc::new);
        self.templates.insert(key, t.clone());
        t
    }

    fn list(&mut self, urls: &[SegmentUrl]) -> SharedList {
        let key = (urls.as_ptr() as usize, urls.len());
        if let Some(l) = self.lists.get(&key) {
            return l.clone();
        }
        self.counts.lists += 1;
        let l = shared_list(urls);
        self.lists.insert(key, l.clone());
        l
    }

    fn prefix(&mut self, tl: &Arc<Timeline>) -> Prefix {
        let key = Arc::as_ptr(tl) as usize;
        if let Some(p) = self.timelines.get(&key) {
            return p.clone();
        }
        self.counts.timelines += 1;
        let p = build_prefix(tl);
        self.counts.retained_runs += p.runs.len() as u64;
        self.timelines.insert(key, p.clone());
        p
    }

    /// URL de base effective de `rep` (comme [`resolve_base`]), chaque niveau résolu une fois ;
    /// un niveau sans `BaseURL` résoluble partage l'URL de son parent, sans copie (S24), et la
    /// Representation sans `BaseURL` propre celle de son `AdaptationSet`.
    pub(crate) fn base(&mut self, rep: RepRef) -> Arc<Url> {
        let Some(levels) = crate::base_url::levels(self.mpd, rep) else {
            return Arc::new(self.location.clone());
        };
        // Niveau `own` sous `parent` : nouvelle URL seulement si sa `BaseURL` se résout.
        let next =
            |counts: &mut PreparedCounts, parent: &Arc<Url>, own: &[crate::BaseUrl]| match own
                .first()
                .and_then(|b| join_bounded(parent, &b.url))
            {
                Some(u) => {
                    counts.bases += 1;
                    Arc::new(u)
                }
                None => Arc::clone(parent),
            };
        let m = if let Some(m) = &self.mpd_base {
            Arc::clone(m)
        } else {
            self.counts.bases += 1;
            let m = Arc::new(
                levels[0]
                    .first()
                    .and_then(|b| join_bounded(self.location, &b.url))
                    .unwrap_or_else(|| self.location.clone()),
            );
            self.mpd_base = Some(Arc::clone(&m));
            m
        };
        let p = if let Some(p) = self.period_bases.get(&rep.period) {
            Arc::clone(p)
        } else {
            let p = next(&mut self.counts, &m, levels[1]);
            self.period_bases.insert(rep.period, Arc::clone(&p));
            p
        };
        let set = if let Some(b) = self.bases.get(&(rep.period, rep.set)) {
            Arc::clone(b)
        } else {
            let b = next(&mut self.counts, &p, levels[2]);
            self.bases.insert((rep.period, rep.set), Arc::clone(&b));
            b
        };
        match levels[3].first().and_then(|b| join_bounded(&set, &b.url)) {
            Some(u) => Arc::new(u),
            None => set,
        }
    }

    /// Segments de la Representation `rep`.
    ///
    /// # Errors
    /// `dash-malformed-attribute` (`reason` `unsafe_id` : `@id` inutilisable dans un chemin ;
    /// `zero` : `@duration` ou `@timescale` nul), `dash-segment-info-conflict`,
    /// `dash-template-invalid` (modèle invalide, ou URL qui dépasserait [`MAX_URL_BYTES`]) ;
    /// `dash-malformed-attribute` sur une `SegmentList` dont une `media` ne se joint pas à la
    /// base (`syntax`) ou donnerait une URL de plus de [`MAX_URL_BYTES`] (`too_long`) ;
    /// rang inconnu : `dash-malformed-attribute` (`syntax`).
    #[allow(clippy::too_many_lines, clippy::many_single_char_names)]
    pub fn segments(&mut self, rep: RepRef) -> Result<SegmentIter, Finding> {
        let mpd = self.mpd;
        let missing = || malformed(&mpd.pos, "rank", "", "syntax");
        let p = mpd.periods.get(rep.period as usize).ok_or_else(missing)?;
        let s = p
            .adaptation_sets
            .get(rep.set as usize)
            .ok_or_else(missing)?;
        let r = s
            .representations
            .get(rep.rep as usize)
            .ok_or_else(missing)?;
        let rep_id = match &r.id {
            Some(id) if !safe_id(id) => return Err(malformed(&r.pos, "id", id, "unsafe_id")),
            Some(id) => id.clone(),
            None => rep.rep.to_string(),
        };
        let levels: [(&SegmentInfoDecl, &Pos, &str); 3] = [
            (&p.segment_info, &p.pos, "Period"),
            (&s.segment_info, &s.pos, "AdaptationSet"),
            (&r.segment_info, &r.pos, "Representation"),
        ];
        for (d, pos, name) in levels {
            if kinds(d) > 1 {
                return Err(Finding {
                    pos: pos.clone(),
                    def: &DASH_SEGMENT_INFO_CONFLICT,
                    severity: Severity::Error,
                    sub_family: sub_family(&DASH_SEGMENT_INFO_CONFLICT),
                    params: vec![("level", Param::Text(name.to_owned()))],
                });
            }
        }
        // Constats des `BaseURL` : une fois par élément, par `crate::base_url_findings` (S21-1).
        let base = self.base(rep);
        let mut findings = Vec::new();
        let lowest = levels.iter().rev().map(|l| l.0).find(|d| kinds(d) > 0);
        let period_ns = p.resolved_duration.map(|n| n.0);
        let mut it = SegmentIter {
            kind: AddressingKind::Base,
            len: 0,
            capped: false,
            init: Init::None,
            base_decl: None,
            anchor: r.pos.clone(),
            findings: Vec::new(),
            base: base.clone(),
            source: Source::None,
            runs: Arc::from(Vec::new()),
            open: None,
            rep_id,
            bandwidth: r.bandwidth.unwrap_or(0),
            start_number: 1,
            timescale: 1,
            pto: 0,
            seg_d: 0,
            period_ns,
        };
        // Init d'une liste ou de `SegmentBase` : URL trop longue, seule ou jointe, signalée
        // (re-revue T6 n° 2, Minor 1).
        let resolve_init = |u: &UrlRange, pos: &Pos| -> Result<Init, Finding> {
            match &u.url {
                Some(s) => join_bounded(&base, s)
                    .map(|x| Init::Url(x, u.range))
                    .ok_or_else(|| malformed(pos, "sourceURL", s, "too_long")),
                None => Ok(Init::Url((*base).clone(), u.range)),
            }
        };
        let Some(lowest) = lowest else {
            it.findings = findings;
            return Ok(it);
        };
        let common;
        let anchor;
        if lowest.template.is_some() {
            let decls: Vec<_> = levels
                .iter()
                .filter_map(|l| l.0.template.as_ref())
                .collect();
            // Textes empruntés au modèle du MPD, jamais copiés (S22-3).
            let mut media: Option<&str> = None;
            let mut init: Option<&str> = None;
            for d in &decls {
                media = d.media.as_deref().or(media);
                init = d.initialization.as_deref().or(init);
            }
            anchor = decls.last().map_or_else(Pos::default, |d| d.pos.clone());
            common = merge_common(&decls.iter().map(|d| &d.common).collect::<Vec<_>>());
            let locate = |mut f: Finding| {
                f.pos = anchor.clone();
                f
            };
            let Some(raw_media) = media else {
                return Err(malformed(&anchor, "media", "", "missing"));
            };
            // Développement borné (S21-2) : la longueur de tout développement de ce modèle se
            // majore une fois, sans allocation. Base comprise, la majoration dépassée, l'URL
            // jointe la plus longue est jugée une fois (re-revue T6 n° 2, Minor 1) : `get` ne
            // rend alors jamais `None` pour cette raison.
            let fits = |t: &Template| {
                let max = t.max_len(&it.rep_id);
                max <= MAX_URL_BYTES
                    && (base.as_str().len().saturating_add(max) <= MAX_URL_BYTES
                        || t.expand(&it.rep_id, u64::MAX, u64::MAX, u64::MAX)
                            .and_then(|u| join_bounded(&base, &u))
                            .is_some())
            };
            let media = self.template(raw_media).map_err(locate)?;
            if !fits(&media) {
                return Err(locate(crate::template::invalid(raw_media)));
            }
            if let Some(raw) = init {
                let t = self.template(raw).map_err(locate)?;
                if !fits(&t) {
                    return Err(locate(crate::template::invalid(raw)));
                }
                it.init = Init::Template(t);
            }
            it.source = Source::Template(media);
            it.kind = if common.timeline.is_some() {
                AddressingKind::TemplateTimeline
            } else {
                AddressingKind::TemplateNumber
            };
        } else if lowest.list.is_some() {
            let decls: Vec<_> = levels.iter().filter_map(|l| l.0.list.as_ref()).collect();
            anchor = decls.last().map_or_else(Pos::default, |d| d.pos.clone());
            common = merge_common(&decls.iter().map(|d| &d.common).collect::<Vec<_>>());
            let urls = match decls.iter().rev().find(|d| !d.urls.is_empty()) {
                Some(d) => {
                    let l = self.list(&d.urls);
                    // Jonction de chaque `media` jugée en O(1) sous cette base : erreur de
                    // syntaxe, ou URL jointe de plus de 16 Kio (majorée par la base et la plus
                    // longue `media` de chaque sorte), signalée ; `get` ne rend alors jamais
                    // `None` pour une entrée de la liste.
                    let origin = &base[..url::Position::BeforePath];
                    let over = |m: Option<(usize, usize)>, keep: usize| {
                        m.filter(|(_, n)| keep.saturating_add(*n) > MAX_URL_BYTES)
                            .map(|(i, _)| i)
                    };
                    let syntax = l.syntax[usize::from(!special(&base))]
                        .or(l.relative.filter(|_| base.cannot_be_a_base()));
                    let bad = syntax.map(|i| (i, "syntax")).or_else(|| {
                        l.long
                            .or_else(|| over(l.max_rel, base.as_str().len()))
                            .or_else(|| over(l.max_root, origin.len()))
                            .map(|i| (i, "too_long"))
                    });
                    if let Some((i, reason)) = bad {
                        let m = l.urls[i].media.as_deref().unwrap_or_default();
                        return Err(malformed(&d.pos, "media", m, reason));
                    }
                    l.urls
                }
                None => Arc::from(Vec::new()),
            };
            if let Some(d) = decls.iter().rev().find(|d| d.initialization.is_some())
                && let Some(i) = &d.initialization
            {
                it.init = resolve_init(i, &d.pos)?;
            }
            it.source = Source::List(urls);
            it.kind = AddressingKind::List;
        } else {
            // Fusion attribut par attribut, le niveau le plus bas l'emportant ; une URL d'init
            // trop longue n'est pas copiée (S22-2).
            let mut b = SegmentBaseDecl::default();
            for d in levels.iter().filter_map(|l| l.0.base.as_ref()) {
                b.pos = d.pos.clone();
                b.timescale = d.timescale.or(b.timescale);
                b.presentation_time_offset =
                    d.presentation_time_offset.or(b.presentation_time_offset);
                if d.index_range.is_some() {
                    b.index_range = d.index_range;
                    b.index_range_exact = d.index_range_exact;
                }
                if let Some(i) = &d.initialization {
                    // Trop longue : signalée, jamais copiée.
                    if let Some(u) = i.url.as_ref().filter(|u| u.len() > MAX_URL_BYTES) {
                        return Err(malformed(&d.pos, "sourceURL", u, "too_long"));
                    }
                    b.initialization = Some(i.clone());
                }
            }
            it.anchor = b.pos.clone();
            if let Some(i) = &b.initialization {
                it.init = resolve_init(i, &b.pos)?;
            }
            if b.timescale == Some(0) {
                return Err(malformed(&b.pos, "timescale", "0", "zero"));
            }
            it.base_decl = Some(b);
            it.findings = findings;
            return Ok(it);
        }
        it.anchor = anchor.clone();
        if common.timescale == Some(0) {
            return Err(malformed(&anchor, "timescale", "0", "zero"));
        }
        it.timescale = u64::from(common.timescale.unwrap_or(1));
        it.pto = common.presentation_time_offset.unwrap_or(0);
        it.start_number = common.start_number.unwrap_or(1);
        let total = if let Some(tl) = &common.timeline {
            let prefix = self.prefix(tl);
            let mut total = prefix.total;
            if let Some(o) = prefix.open {
                it.open = open_run(o, total, it.pto, it.timescale, period_ns);
                total = total.saturating_add(it.open.map_or(0, |r| r.count));
            }
            it.runs = prefix.runs;
            total
        } else {
            match common.duration {
                Some(0) => return Err(malformed(&anchor, "duration", "0", "zero")),
                Some(d) => {
                    it.seg_d = d;
                    match period_ns {
                        Some(ns) => {
                            let num = u128::from(ns) * u128::from(it.timescale);
                            let den = u128::from(d) * NS;
                            u64::try_from(num.div_ceil(den)).unwrap_or(u64::MAX)
                        }
                        None => 0,
                    }
                }
                // Ni durée ni timeline : un seul segment, celui de la Period.
                None => 1,
            }
        };
        let total = match &it.source {
            // Liste : autant de segments que de `SegmentURL` (bornés par la timeline s'il y en a
            // une).
            Source::List(urls) if common.timeline.is_some() => total.min(urls.len() as u64),
            Source::List(urls) => urls.len() as u64,
            _ => total,
        };
        if total > MAX_SEGMENTS_PER_REPRESENTATION {
            it.capped = true;
            it.len = MAX_SEGMENTS_PER_REPRESENTATION;
            findings.push(Finding {
                pos: anchor,
                def: &DASH_SEGMENT_COUNT_CAPPED,
                severity: Severity::Warning,
                sub_family: sub_family(&DASH_SEGMENT_COUNT_CAPPED),
                params: vec![("limit", Param::UInt(MAX_SEGMENTS_PER_REPRESENTATION))],
            });
        } else {
            it.len = total;
        }
        it.findings = findings;
        Ok(it)
    }
}

impl SegmentIter {
    #[must_use]
    pub fn kind(&self) -> AddressingKind {
        self.kind
    }

    /// Nombre de segments (au plus [`MAX_SEGMENTS_PER_REPRESENTATION`]).
    #[must_use]
    pub fn len(&self) -> u64 {
        self.len
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Vrai si la liste a été bornée.
    #[must_use]
    pub fn capped(&self) -> bool {
        self.capped
    }

    /// Segment d'initialisation (URI et plage) ; `None` si absent, ou si son URL dépasserait
    /// [`MAX_URL_BYTES`]. Un modèle est développé à chaque appel.
    #[must_use]
    pub fn init(&self) -> Option<(Url, Option<ByteRange>)> {
        match &self.init {
            Init::None => None,
            Init::Url(u, r) => Some((u.clone(), *r)),
            Init::Template(t) => {
                let u = t.expand(&self.rep_id, 0, self.bandwidth, 0)?;
                join_bounded(&self.base, &u).map(|u| (u, None))
            }
        }
    }

    /// URL de base effective de la Representation (chaîne des `BaseURL`, **non confinée**) : le
    /// fichier d'une Representation `SegmentBase`, que désignent `@indexRange` et les
    /// références de son `sidx`.
    #[must_use]
    pub fn base_url(&self) -> &Url {
        &self.base
    }

    /// Déclaration `SegmentBase` effective (`kind() == Base`).
    #[must_use]
    pub fn base(&self) -> Option<&SegmentBaseDecl> {
        self.base_decl.as_ref()
    }

    /// Position de la déclaration effective (la Representation à défaut).
    #[must_use]
    pub fn anchor(&self) -> Pos {
        self.anchor.clone()
    }

    /// Constats du calcul : `dash-segment-count-capped` (ceux des `BaseURL` : une fois pour tout
    /// le MPD, [`crate::base_url_findings`]).
    #[must_use]
    pub fn findings(&self) -> &[Finding] {
        &self.findings
    }

    /// Constats du calcul, sortis (sans copie).
    #[must_use]
    pub fn into_findings(self) -> Vec<Finding> {
        self.findings
    }

    /// Segment de rang `rank` ; `None` au-delà de [`Self::len`] ou sur débordement.
    #[must_use]
    pub fn get(&self, rank: u64) -> Option<SegmentRef> {
        if rank >= self.len {
            return None;
        }
        let rank32 = u32::try_from(rank).ok()?;
        let timeline = !self.runs.is_empty() || self.open.is_some();
        let (time, rel, dur): (u64, u128, u128) = if timeline {
            let run = match self.open {
                Some(o) if rank >= o.first => o,
                _ => {
                    let i = self
                        .runs
                        .partition_point(|r| r.first <= rank)
                        .checked_sub(1)?;
                    self.runs[i]
                }
            };
            let k = rank - run.first;
            if k >= run.count {
                return None;
            }
            let time = u64::try_from(u128::from(run.t) + u128::from(k) * u128::from(run.d)).ok()?;
            let rel = u128::from(time).saturating_sub(u128::from(self.pto));
            (time, rel, u128::from(run.d))
        } else {
            let rel = u128::from(rank) * u128::from(self.seg_d);
            let time = u64::try_from(u128::from(self.pto) + rel).ok()?;
            (time, rel, u128::from(self.seg_d))
        };
        let start = ticks_to_ns(rel, self.timescale);
        let mut duration = ticks_to_ns(dur, self.timescale);
        if !timeline {
            match (self.seg_d, self.period_ns) {
                (0, Some(p)) => duration = Nanos(p),
                (_, Some(p)) => duration = Nanos(duration.0.min(p.saturating_sub(start.0))),
                _ => {}
            }
        }
        let number = self.start_number.checked_add(rank)?;
        let (uri, range, time) = match &self.source {
            Source::Template(t) => {
                let u = t.expand(&self.rep_id, number, self.bandwidth, time)?;
                (join_bounded(&self.base, &u)?, None, Some(time))
            }
            Source::List(urls) => {
                let s = urls.get(usize::try_from(rank).ok()?)?;
                let uri = match &s.media {
                    Some(m) => join_bounded(&self.base, m)?,
                    None => (*self.base).clone(),
                };
                (uri, s.media_range, None)
            }
            Source::None => return None,
        };
        Some(SegmentRef {
            rank: rank32,
            number: Some(number),
            time,
            start,
            duration,
            uri,
            range,
        })
    }

    /// Segments dans l'ordre, calculés un à un.
    pub fn iter(&self) -> impl Iterator<Item = SegmentRef> + '_ {
        (0..self.len).map_while(|k| self.get(k))
    }
}
