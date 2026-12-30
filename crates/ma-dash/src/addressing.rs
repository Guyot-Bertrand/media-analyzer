//! Adressage des segments d'une `Representation` (ISO/IEC 23009-1 §5.3.9) : héritage des
//! déclarations `Period` › `AdaptationSet` › `Representation`, `SegmentTemplate` (`$Number$`,
//! `SegmentTimeline`), `SegmentList`, `SegmentBase`. Calcul paresseux et borné : seule la
//! timeline compacte (une entrée par `S`) est gardée ; `get` par recherche binaire.
//!
//! Toute valeur du MPD est non fiable : arithmétique vérifiée (u128 pour les conversions), `r`
//! négatif, `d` nul et débordements n'entraînent ni panique ni boucle.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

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

/// Écart admis entre deux instants écrits dans un MPD, en nanosecondes : ses durées y sont souvent
/// arrondies à la milliseconde, quand ses segments se comptent en ticks (Ruling 24).
pub const ROUNDING_NS: u64 = 1_000_000;

/// Type d'adressage effectif.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressingKind {
    TemplateNumber,
    TemplateTimeline,
    List,
    Base,
}

/// Un segment : rang (à partir de 0), `$Number$` et `$Time$` le cas échéant, début dans la
/// Period, durée, URI résolue et plage d'octets, ligne du `SegmentURL` (`SegmentList`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SegmentRef {
    pub rank: u32,
    pub number: Option<u64>,
    pub time: Option<u64>,
    pub start: Nanos,
    pub duration: Nanos,
    pub uri: Url,
    pub range: Option<ByteRange>,
    /// Ligne du `SegmentURL` ; `None` pour un modèle.
    pub line: Option<u32>,
    /// `SegmentURL` fautif : `@media` (jonction impossible, ou URL de plus de [`MAX_URL_BYTES`] ;
    /// constat de [`SegmentIter::findings`]) ou `@mediaRange` inutilisable (constat de la
    /// lecture). Segment à marquer absent ; `uri` ne désigne rien ([`INVALID_SCHEME`] et le texte
    /// de `media`, borné).
    pub invalid: bool,
}

/// Suite de segments de même durée d'une `SegmentTimeline` (un `S`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Run {
    pub(crate) first: u64,
    pub(crate) t: u64,
    pub(crate) d: u64,
    pub(crate) count: u64,
}

/// Source des URI des segments : modèle ou liste, **partagés** entre les Representations qui
/// héritent de la même déclaration ([`Segmenter`]).
#[derive(Debug, Clone)]
enum Source {
    Template(Arc<Template>),
    List(Arc<SharedList>, JoinBase),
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

/// URL d'un segment de modèle, de part et d'autre de sa valeur variable ([`SegmentIter::uri_shape`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UriShape {
    pub prefix: String,
    /// Largeur complétée de zéros, au plus 19 (0 : sans zéros) ; les zéros d'une largeur plus grande
    /// sont dans `prefix`.
    pub width: usize,
    pub suffix: String,
    /// La valeur est `$Time$`, sinon `$Number$`.
    pub time: bool,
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
    /// Segments de la Period avant le rang 0 ([`SegmentIter::window`]).
    skip: u64,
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

/// Vrai si l'information de segment des niveaux `levels` (Period, `AdaptationSet`,
/// Representation) liste au moins un segment : `SegmentTimeline` ou `SegmentURL`. Même héritage que
/// [`Segmenter::segments`], sans calculer aucune adresse.
pub(crate) fn lists_a_segment(levels: [&SegmentInfoDecl; 3]) -> bool {
    let Some(lowest) = levels.iter().rev().find(|d| kinds(d) > 0) else {
        return false;
    };
    if lowest.template.is_some() {
        let timeline = levels
            .iter()
            .rev()
            .find_map(|d| d.template.as_ref()?.common.timeline.as_ref());
        return timeline.is_some_and(|t| !t.entries.is_empty());
    }
    lowest.list.is_some()
        && levels
            .iter()
            .any(|d| d.list.as_ref().is_some_and(|l| !l.urls.is_empty()))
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

/// Forme d'une `SegmentURL@media` : part de la base que garde sa jonction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// `schéma://…` (ou `media` absente : la base même) : rien de la base.
    Absolute,
    /// Chemin absolu (`/…`) : l'origine de la base.
    Root,
    /// Relative : au plus la base entière.
    Relative,
}

/// Ce que la lecture d'une `SegmentURL@media` (une fois, sans la base réelle) permet de juger de
/// sa jonction sous une base quelconque, en O(1).
#[derive(Debug, Clone, Copy)]
struct Join {
    /// Longueur jointe à une base courte : jointe à la base réelle, au plus la part que garde
    /// [`Shape`] plus celle-ci. `u32::MAX` : `media` trop longue seule.
    len: u32,
    shape: Shape,
    /// Jonction impossible sous une base à schéma spécial (`http`…), puis non spécial.
    syntax: [bool; 2],
}

/// Ce que la jonction dépend de la base réelle.
#[derive(Debug, Clone, Copy)]
struct JoinBase {
    /// 0 : schéma spécial ; 1 : non spécial ([`PROBE_BASES`]).
    probe: usize,
    opaque: bool,
    len: usize,
    origin: usize,
}

impl JoinBase {
    fn of(base: &Url) -> JoinBase {
        JoinBase {
            probe: usize::from(!special(base)),
            opaque: base.cannot_be_a_base(),
            len: base.as_str().len(),
            origin: base[..url::Position::BeforePath].len(),
        }
    }

    /// Plus longue `len` admise d'une `media` de forme `shape`.
    fn room(self, shape: Shape) -> usize {
        MAX_URL_BYTES.saturating_sub(match shape {
            Shape::Absolute => 0,
            Shape::Root => self.origin,
            Shape::Relative => self.len,
        })
    }

    /// Raison (`syntax`, `too_long`) d'une `media` inutilisable sous cette base.
    fn fault(self, j: Join) -> Option<&'static str> {
        if j.len == u32::MAX {
            Some("too_long")
        } else if j.syntax[self.probe] || (self.opaque && j.shape != Shape::Absolute) {
            Some("syntax")
        } else {
            (j.len as usize > self.room(j.shape)).then_some("too_long")
        }
    }
}

/// Liste partagée entre les Representations qui en héritent, et le jugement de la jonction de
/// chaque `SegmentURL@media` (re-revue T6 n° 3) : aucune jonction contre la base réelle, dont la
/// copie (jusqu'à 16 Kio) par entrée serait une amplification.
#[derive(Debug)]
struct SharedList {
    urls: Arc<[SegmentUrl]>,
    joins: Vec<Join>,
    /// Rangs des entrées dont la jonction échoue, par sorte de base ([`JoinBase::probe`]).
    syntax: [Vec<u32>; 2],
    /// Rangs des entrées de chaque forme ([`Shape`]), de la plus longue à la plus courte : celles
    /// qui débordent sous une base sont un préfixe.
    by_len: [Vec<u32>; 3],
}

/// Entrées fautives d'une liste déjà signalées (préfixes de [`SharedList::syntax`] et
/// [`SharedList::by_len`]) : chaque entrée n'est parcourue qu'une fois, quel que soit le nombre de
/// Representations qui héritent de la liste.
#[derive(Debug, Default)]
struct Reported {
    syntax: [usize; 2],
    by_len: [usize; 3],
}

/// Schéma des URI qui ne désignent rien (adresse ou plage fautive) : aucun résolveur ne l'ouvre.
pub const INVALID_SCHEME: &str = "invalid";

/// URL d'une `media` inutilisable : schéma [`INVALID_SCHEME`] et son texte, borné à
/// [`MAX_PARAM_CHARS`] caractères.
fn invalid_url(media: &str) -> Url {
    let shown: String = media.trim().chars().take(MAX_PARAM_CHARS).collect();
    Url::parse(&format!("invalid:{shown}")).unwrap_or_else(|_| INVALID_URL.clone())
}

static INVALID_URL: std::sync::LazyLock<Url> = std::sync::LazyLock::new(|| {
    // Constante, vérifiée par `invalid_url_never_panics`.
    Url::parse("invalid:segment").unwrap_or_else(|_| unreachable!("constante"))
});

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

/// `SegmentURL` jugées entre deux lectures du jeton d'annulation.
const CANCEL_URLS: u32 = 256;

/// Annulée : les entrées déjà jugées seules ; les autres ne se calculent pas.
fn shared_list(urls: &[SegmentUrl], cancel: Option<&AtomicBool>) -> SharedList {
    let probes = PROBE_BASES.map(|b| Url::parse(b).ok());
    let mut l = SharedList {
        urls: Arc::from(urls),
        joins: Vec::with_capacity(urls.len()),
        syntax: [Vec::new(), Vec::new()],
        by_len: [Vec::new(), Vec::new(), Vec::new()],
    };
    for (i, u) in (0u32..).zip(urls) {
        if i.is_multiple_of(CANCEL_URLS) && cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            break;
        }
        let mut j = Join {
            len: 0,
            shape: Shape::Absolute,
            syntax: [false; 2],
        };
        if let Some(m) = u.media.as_deref().map(str::trim) {
            if m.len() > MAX_URL_BYTES {
                j.len = u32::MAX;
            } else {
                j.shape = if absolute(m) {
                    Shape::Absolute
                } else if m.starts_with('/') {
                    // `\…` n'est un chemin absolu que sous un schéma spécial : majorée comme
                    // relative.
                    Shape::Root
                } else {
                    Shape::Relative
                };
                for (k, probe) in probes.iter().enumerate() {
                    if let Some(Ok(x)) = probe.as_ref().map(|p| p.join(m)) {
                        // Au plus 3 fois `MAX_URL_BYTES` et la base courte : tient dans `u32`.
                        j.len = j
                            .len
                            .max(u32::try_from(x.as_str().len()).unwrap_or(u32::MAX));
                    } else {
                        j.syntax[k] = true;
                        l.syntax[k].push(i);
                    }
                }
            }
            l.by_len[j.shape as usize].push(i);
        }
        l.joins.push(j);
    }
    let joins = &l.joins;
    for v in &mut l.by_len {
        // Tri stable : à longueur égale, dans l'ordre du document.
        v.sort_by_key(|&i| std::cmp::Reverse(joins[i as usize].len));
    }
    l
}

impl SharedList {
    /// Entrées fautives sous `base`, pas encore parcourues d'après `done`, dans l'ordre du
    /// document. Coût : une recherche binaire, plus les entrées nouvelles.
    fn new_faults(&self, base: JoinBase, done: &mut Reported) -> Vec<u32> {
        let mut out = Vec::new();
        let mut take = |all: &[u32], upto: usize, from: &mut usize| {
            if upto > *from {
                out.extend_from_slice(&all[*from..upto]);
                *from = upto;
            }
        };
        let k = base.probe;
        take(&self.syntax[k], self.syntax[k].len(), &mut done.syntax[k]);
        for shape in [Shape::Absolute, Shape::Root, Shape::Relative] {
            let v = &self.by_len[shape as usize];
            let upto = if base.opaque && shape != Shape::Absolute {
                v.len()
            } else {
                let room = base.room(shape);
                v.partition_point(|&i| self.joins[i as usize].len as usize > room)
            };
            take(v, upto, &mut done.by_len[shape as usize]);
        }
        out.sort_unstable();
        out.dedup();
        out
    }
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
    lists: HashMap<(usize, usize), (Arc<SharedList>, Reported)>,
    /// Constats de `SegmentURL` fautives rendus, et ceux au-delà de la borne.
    url_faults: usize,
    omitted_urls: u64,
    /// Base résolue au niveau du MPD.
    mpd_base: Option<Arc<Url>>,
    /// Base résolue jusqu'à la Period (rang) : celle du MPD partagée si la Period n'en
    /// déclare pas (S24).
    period_bases: HashMap<u32, Arc<Url>>,
    /// Base résolue jusqu'à l'`AdaptationSet` (Period, rang) : celle de la Period partagée si
    /// l'`AdaptationSet` n'en déclare pas (S24) ; aucune copie par Representation.
    bases: HashMap<(u32, u32), Arc<Url>>,
    counts: PreparedCounts,
    cancel: Option<&'a AtomicBool>,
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
            url_faults: 0,
            omitted_urls: 0,
            mpd_base: None,
            period_bases: HashMap::new(),
            bases: HashMap::new(),
            counts: PreparedCounts::default(),
            cancel: None,
        }
    }

    /// Comme [`Segmenter::new`], la lecture d'une longue liste étant arrêtée par `cancel`. Annulé, le
    /// résultat de [`Segmenter::segments`] est incomplet : l'appelant relit `cancel` avant de s'en
    /// servir.
    #[must_use]
    pub fn cancellable(mpd: &'a Mpd, location: &'a Url, cancel: &'a AtomicBool) -> Segmenter<'a> {
        Segmenter {
            cancel: Some(cancel),
            ..Segmenter::new(mpd, location)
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

    /// `SegmentURL` fautives (Ruling 17) non rendues par les `findings` des itérateurs : au plus
    /// [`crate::MAX_FINDINGS_PER_MESSAGE`] constats sont rendus en tout par ce [`Segmenter`].
    #[must_use]
    pub fn omitted_urls(&self) -> u64 {
        self.omitted_urls
    }

    /// Liste `urls` lue une fois, et les constats de ses entrées fautives sous `base` qui n'ont
    /// pas encore été rendus (une fois par entrée, bornés ; les suivants sont comptés).
    fn list(
        &mut self,
        d: &crate::SegmentListDecl,
        base: JoinBase,
        findings: &mut Vec<Finding>,
    ) -> Arc<SharedList> {
        let key = (d.urls.as_ptr() as usize, d.urls.len());
        let (counts, cancel) = (&mut self.counts, self.cancel);
        let (l, done) = self.lists.entry(key).or_insert_with(|| {
            counts.lists += 1;
            (Arc::new(shared_list(&d.urls, cancel)), Reported::default())
        });
        for i in l.new_faults(base, done) {
            let i = i as usize;
            let Some(reason) = base.fault(l.joins[i]) else {
                continue;
            };
            if self.url_faults >= crate::MAX_FINDINGS_PER_MESSAGE {
                self.omitted_urls += 1;
                continue;
            }
            self.url_faults += 1;
            let u = &l.urls[i];
            let pos = Pos {
                line: u.line,
                end_line: u.line,
                start: 0,
                path: crate::ElementPath(format!("{}/SegmentURL[{i}]", d.pos.path.0)),
            };
            findings.push(malformed(
                &pos,
                "media",
                u.media.as_deref().unwrap_or_default(),
                reason,
            ));
        }
        Arc::clone(l)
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
    /// rang inconnu : `dash-malformed-attribute` (`syntax`).
    ///
    /// Une `SegmentURL@media` qui ne se joint pas à la base (`syntax`) ou donnerait une URL de
    /// plus de [`MAX_URL_BYTES`] (`too_long`) n'est pas une erreur (Ruling 17) : constat sur
    /// l'entrée ([`SegmentIter::findings`]) et [`SegmentRef::invalid`].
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
            skip: 0,
        };
        // Init d'une liste ou de `SegmentBase` : URL trop longue, seule ou jointe, signalée
        // (re-revue T6 n° 2, Minor 1). Plage inutilisable (signalée à la lecture) : l'init ne
        // désigne rien, surtout pas la ressource entière.
        let resolve_init = |u: &UrlRange, pos: &Pos| -> Result<Init, Finding> {
            match &u.url {
                Some(s) => join_bounded(&base, s)
                    .map(|x| {
                        if u.bad_range {
                            Init::Url(invalid_url(s), None)
                        } else {
                            Init::Url(x, u.range)
                        }
                    })
                    .ok_or_else(|| malformed(pos, "sourceURL", s, "too_long")),
                None if u.bad_range => Ok(Init::Url(invalid_url(""), None)),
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
            // Élément `Initialization` à plage : une URL et non un modèle.
            let mut ranged: Option<(&UrlRange, &Pos)> = None;
            for d in &decls {
                media = d.media.as_deref().or(media);
                let element = d.init_element.as_ref();
                match (d.initialization.as_deref(), element) {
                    (Some(t), _) => (init, ranged) = (Some(t), None),
                    (None, Some(u)) if u.range.is_some() || u.bad_range => {
                        (init, ranged) = (None, Some((u, &d.pos)));
                    }
                    (None, Some(u)) => (init, ranged) = (u.url.as_deref(), None),
                    (None, None) => {}
                }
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
            if let Some((u, pos)) = ranged {
                it.init = resolve_init(u, pos)?;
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
            let join = JoinBase::of(&base);
            let urls = match decls.iter().rev().find(|d| !d.urls.is_empty()) {
                Some(d) => self.list(d, join, &mut findings),
                None => Arc::new(shared_list(&[], None)),
            };
            if let Some(d) = decls.iter().rev().find(|d| d.initialization.is_some())
                && let Some(i) = &d.initialization
            {
                it.init = resolve_init(i, &d.pos)?;
            }
            it.source = Source::List(urls, join);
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
            Source::List(l, _) if common.timeline.is_some() => total.min(l.urls.len() as u64),
            Source::List(l, _) => l.urls.len() as u64,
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
    /// [`MAX_URL_BYTES`]. Un modèle est développé à chaque appel. `@range` inutilisable : URI de
    /// schéma [`INVALID_SCHEME`], qui ne désigne rien (l'init est déclaré, et illisible).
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

    /// Constats du calcul : `dash-segment-count-capped`, et `dash-malformed-attribute` sur chaque
    /// `SegmentURL` fautive que le même [`Segmenter`] n'a pas déjà rendue (ceux des `BaseURL` : une
    /// fois pour tout le MPD, [`crate::base_url_findings`]).
    #[must_use]
    pub fn findings(&self) -> &[Finding] {
        &self.findings
    }

    /// Constats du calcul, sortis (sans copie).
    #[must_use]
    pub fn into_findings(self) -> Vec<Finding> {
        self.findings
    }

    /// `presentationTimeOffset` et son `timescale` (non nul) ; `SegmentBase` : 0 et 1, sa
    /// déclaration ([`Self::base`]) donne les siens.
    #[must_use]
    pub fn presentation_offset(&self) -> (u64, u64) {
        (self.pto, self.timescale)
    }

    /// Vrai si `other` donne à chaque rang le même début déclaré, établi sans les comparer (même
    /// timeline partagée, ou même durée fixe) ; faux : à comparer rang par rang.
    #[must_use]
    pub fn same_timing(&self, other: &SegmentIter) -> bool {
        (self.pto, self.timescale, self.seg_d, self.open, self.skip)
            == (
                other.pto,
                other.timescale,
                other.seg_d,
                other.open,
                other.skip,
            )
            && (Arc::ptr_eq(&self.runs, &other.runs)
                || (self.runs.is_empty() && other.runs.is_empty()))
    }

    /// Suite du `S` sans fin (`r="-1"`) d'un modèle à timeline, si elle a un segment.
    pub(crate) fn open_run(&self) -> Option<Run> {
        self.open
            .filter(|_| self.kind == AddressingKind::TemplateTimeline)
    }

    /// Suites (instant, durée, nombre) des segments d'un modèle dont le nombre dépend de la fin de la
    /// Period ou de l'heure (durée fixe, `S` sans fin) ; `None` : tout autre adressage.
    pub(crate) fn unfixed_runs(&self) -> Option<Vec<(u64, u64, u64)>> {
        if !matches!(self.source, Source::Template(_)) || self.len == 0 {
            return None;
        }
        if self.runs.is_empty() && self.open.is_none() {
            let (t, d) = self.time(0)?;
            return (d > 0).then(|| vec![(t, d, self.len)]);
        }
        let open = self.open?;
        let mut left = self.len;
        let mut out = Vec::new();
        for r in self.runs.iter().chain([&open]) {
            let n = r.count.min(left);
            if n > 0 {
                out.push((r.t, r.d, n));
            }
            left -= n;
        }
        Some(out)
    }

    /// `@startNumber`.
    pub(crate) fn start_number(&self) -> u64 {
        self.start_number
    }

    /// Vrai si la timeline finit par un `S` sans fin (`r="-1"`) dans une Period de fin inconnue : son
    /// nombre de segments dépend de l'heure ([`crate::live_segments`]).
    #[must_use]
    pub fn open_ended(&self) -> bool {
        self.open_run().is_some() && self.period_ns.is_none()
    }

    /// Réduit un modèle à durée fixe, ou à timeline sans fin, aux segments de numéros `numbers`
    /// (fenêtre d'un direct, [`crate::live_segments`]) : le rang 0 est celui du 1er. Sans effet sur un
    /// autre adressage.
    #[must_use]
    pub fn window(mut self, numbers: &std::ops::Range<u64>) -> SegmentIter {
        let fixed = self.kind == AddressingKind::TemplateNumber && self.seg_d > 0;
        let open = self.open_run();
        if !fixed && open.is_none() {
            return self;
        }
        self.skip = numbers.start.saturating_sub(self.start_number);
        let len = numbers.end.saturating_sub(numbers.start);
        self.capped = len > MAX_SEGMENTS_PER_REPRESENTATION;
        self.len = len.min(MAX_SEGMENTS_PER_REPRESENTATION);
        if let Some(open) = open {
            // Suite `r` sans ses segments de rang inférieur à `skip`, comptée depuis ce rang.
            let skip = self.skip;
            let cut = |r: Run| {
                let gone = skip.saturating_sub(r.first).min(r.count);
                let skipped = u128::from(gone) * u128::from(r.d);
                Run {
                    first: r.first.saturating_sub(skip),
                    t: u64::try_from(u128::from(r.t) + skipped).unwrap_or(u64::MAX),
                    count: r.count - gone,
                    ..r
                }
            };
            // Fenêtre dans la suite sans fin, ordinaire en direct : aucun `S` fini n'est relu.
            if skip >= open.first {
                self.runs = Arc::default();
            } else if skip > 0 {
                let gone = |r: &Run| r.first.saturating_add(r.count) <= skip;
                let from = self.runs.partition_point(gone);
                self.runs = self.runs[from..].iter().map(|r| cut(*r)).collect();
            }
            // Gardée même vide : son `@t` et sa durée restent ceux des segments à venir.
            let end = self.skip.saturating_add(self.len);
            let count = end.saturating_sub(open.first);
            self.open = Some(cut(Run { count, ..open }));
        }
        self
    }

    /// URL des segments d'un modèle qui varie par une seule valeur, écrite une fois (la base
    /// comprise, **non confinée**) ; `None` sinon.
    #[must_use]
    pub fn uri_shape(&self) -> Option<UriShape> {
        // Autant de chiffres qu'en gardent toujours un `u64` et `UriShape::width`.
        const MARK: u64 = 1_111_111_111_111_111_111;
        let Source::Template(t) = &self.source else {
            return None;
        };
        let (time, width) = t.variable()?;
        let u = t.expand(&self.rep_id, MARK, self.bandwidth, MARK)?;
        let url = String::from(join_bounded(&self.base, &u)?);
        let mark = MARK.to_string();
        let mut found = url.match_indices(&mark).map(|(i, _)| i);
        let at = found.next().filter(|_| found.next().is_none())?;
        Some(UriShape {
            prefix: url[..at].to_owned(),
            width: width.min(mark.len()),
            suffix: url[at + mark.len()..].to_owned(),
            time,
        })
    }

    /// Vrai si l'URL d'un segment dépend de `$Number$`.
    #[must_use]
    pub fn uses_number(&self) -> bool {
        matches!(&self.source, Source::Template(t) if t.uses_number())
    }

    /// Vrai si l'URL d'un segment dépend de `$Time$`.
    #[must_use]
    pub fn uses_time(&self) -> bool {
        matches!(&self.source, Source::Template(t) if t.uses_time())
    }

    /// `$Time$` (`time`) ou `$Number$` du rang 0 d'un modèle, même sans segment ; `None` hors des
    /// entiers.
    #[must_use]
    pub fn first_value(&self, time: bool) -> Option<u64> {
        if !time {
            return self.start_number.checked_add(self.skip);
        }
        match self.runs.first().or(self.open.as_ref()) {
            Some(r) => Some(r.t),
            None => self.pto.checked_add(self.skip.checked_mul(self.seg_d)?),
        }
    }

    /// Durée commune à tous les segments d'un modèle, en ticks ; `None` si elle change ou manque.
    #[must_use]
    pub fn constant_duration(&self) -> Option<u64> {
        let mut all = self.runs.iter().chain(&self.open).map(|r| r.d);
        let d = all.next().unwrap_or(self.seg_d);
        (d > 0 && all.all(|x| x == d)).then_some(d)
    }

    /// Segments d'un modèle qui peuvent précéder le rang 0 dans la Period, puis suivre le dernier ;
    /// `None` : inconnu (timeline, fin de Period ou durée inconnues).
    #[must_use]
    pub fn room(&self) -> (Option<u64>, Option<u64>) {
        let before = (self.runs.is_empty() && self.open.is_none()).then_some(self.skip);
        let after = || {
            let d = u128::from(self.constant_duration()?);
            let (last, _) = self.time(self.len.checked_sub(1)?)?;
            let rel = u128::from(last).saturating_sub(u128::from(self.pto));
            let end = u128::from(self.period_ns?) * u128::from(self.timescale);
            // Le dernier commence avant la fin de la Period.
            let starts = end.saturating_sub(rel.saturating_mul(NS)).div_ceil(d * NS);
            u64::try_from(starts.saturating_sub(1)).ok()
        };
        (before, after())
    }

    /// Instant du segment `rank` sur la ligne de temps du média, en [`Self::presentation_offset`]`.1`
    /// par seconde, et sa durée ; aucune URI calculée. `None` comme [`Self::get`].
    #[must_use]
    pub fn time(&self, rank: u64) -> Option<(u64, u64)> {
        if rank >= self.len {
            return None;
        }
        if self.runs.is_empty() && self.open.is_none() {
            let rel = (u128::from(self.skip) + u128::from(rank)) * u128::from(self.seg_d);
            let time = u64::try_from(u128::from(self.pto) + rel).ok()?;
            return Some((time, self.seg_d));
        }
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
        Some((time, run.d))
    }

    /// Segment de rang `rank` ; `None` au-delà de [`Self::len`] ou sur débordement.
    #[must_use]
    pub fn get(&self, rank: u64) -> Option<SegmentRef> {
        let (time, dur) = self.time(rank)?;
        let rank32 = u32::try_from(rank).ok()?;
        let timeline = !self.runs.is_empty() || self.open.is_some();
        let (rel, dur) = (
            u128::from(time).saturating_sub(u128::from(self.pto)),
            u128::from(dur),
        );
        let start = ticks_to_ns(rel, self.timescale);
        let mut duration = ticks_to_ns(dur, self.timescale);
        if !timeline {
            match (self.seg_d, self.period_ns) {
                (0, Some(p)) => duration = Nanos(p),
                (_, Some(p)) => duration = Nanos(duration.0.min(p.saturating_sub(start.0))),
                _ => {}
            }
        }
        let number = self
            .start_number
            .checked_add(self.skip)?
            .checked_add(rank)?;
        let mut line = None;
        let mut invalid = false;
        let (uri, range, time) = match &self.source {
            Source::Template(t) => {
                let u = t.expand(&self.rep_id, number, self.bandwidth, time)?;
                (join_bounded(&self.base, &u)?, None, Some(time))
            }
            Source::List(list, base) => {
                let i = usize::try_from(rank).ok()?;
                let (s, join) = (list.urls.get(i)?, *list.joins.get(i)?);
                line = Some(s.line);
                let uri = match &s.media {
                    Some(m) => (!s.bad_range && base.fault(join).is_none())
                        .then(|| join_bounded(&self.base, m))
                        .flatten()
                        .unwrap_or_else(|| {
                            invalid = true;
                            invalid_url(m)
                        }),
                    None if s.bad_range => {
                        invalid = true;
                        invalid_url("")
                    }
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
            line,
            invalid,
        })
    }

    /// Segments dans l'ordre, calculés un à un.
    pub fn iter(&self) -> impl Iterator<Item = SegmentRef> + '_ {
        (0..self.len).map_while(|k| self.get(k))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Annulée, la lecture d'une liste s'arrête : aucune entrée n'est jugée.
    #[test]
    fn long_list_is_cancellable() {
        let at = Url::parse("http://h.test/m.mpd").unwrap();
        let text = format!(
            "<MPD><Period duration=\"PT9S\"><AdaptationSet><Representation><SegmentList duration=\"1\">{}</SegmentList></Representation></AdaptationSet></Period></MPD>",
            "<SegmentURL media=\"a\"/>".repeat(9)
        );
        let (mpd, _) = crate::parse_str(&text, &at).unwrap();
        let rep = RepRef {
            period: 0,
            set: 0,
            rep: 0,
        };
        let cancel = AtomicBool::new(false);
        let read = |cancel| {
            Segmenter::cancellable(&mpd, &at, cancel)
                .segments(rep)
                .unwrap()
        };
        assert_eq!(read(&cancel).iter().count(), 9);
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(read(&cancel).iter().count(), 0);
    }

    #[test]
    fn invalid_url_never_panics() {
        assert_eq!(INVALID_URL.as_str(), "invalid:segment");
        for m in ["", "//[bad/", "http://[bad/", "\u{0}\u{7f}", "é"] {
            assert_eq!(invalid_url(m).scheme(), "invalid");
        }
        assert!(invalid_url(&"é".repeat(20_000)).as_str().len() < 1_000);
    }
}
