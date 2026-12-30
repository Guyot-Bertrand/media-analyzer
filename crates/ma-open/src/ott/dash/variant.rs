//! Representation DASH lue comme une ressource virtuelle (`DASH.SEG.06`, `DASH.VAR.01` à
//! `DASH.VAR.03`) : sa suite de Period en Period ([`representation_chain`], `DASH.PERIOD.01`), le
//! plan de ses segments et de ses inits ([`representation_plan`]), puis son ouverture par les
//! lecteurs TS ou BMFF ([`open_representation`]).
//!
//! - **URI** : toutes viennent de [`DashModel::segments`], donc confinées par la règle d'origine
//!   (Ruling 11) ; jamais de `OttVariant::uri` (à montrer seulement). Une URI refusée, ou un
//!   `SegmentURL` fautif (Ruling 17), garde sa ligne, `Missing`, et le reste s'analyse.
//! - **Jonction de Period** : un init par (Period, Representation), même si l'URL se répète : le
//!   changement d'init ouvre la discontinuité ; sans init, le 1er segment de la Period est marqué
//!   discontinu.
//! - **`SegmentBase`** : segments dans l'ordre des références du `sidx` (offsets ni croissants ni
//!   disjoints) qui recouvrent la Period (Ruling 23 : `presentationTimeOffset` et durée ; les
//!   autres sont comptés, `dash-sidx-outside-period`), lus par plages à travers les fichiers
//!   entiers de la session ([`WholeFileResolver`]). Un recouvrement d'une milliseconde au plus est
//!   un arrondi du MPD (Ruling 24) ; au-delà, le segment est dans les deux Period
//!   (`dash-sidx-straddles-period`).
//! - **Bornes** : [`MAX_SEGMENTS`] segments et [`MAX_URI_BYTES`] octets d'URI en tout, vérifiés
//!   avant d'ajouter ; de même les références de `sidx` lues ([`MAX_SIDX_REFERENCES`]) et
//!   comparées ([`MAX_SIDX_COMPARISONS`]) ; au-delà, un message et aucune table. `cancel` est vu dans chaque boucle.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ma_core::{Message, Param, Severity};
use ma_dash::{
    AddressingKind, ContentKind, Descriptor, Finding, Nanos, Period, RepRef, Representation,
};
use ma_io::{IoError, NetErrorKind, Source};
use ma_store::Store;
use url::Url;

use super::copied::not_copied;
use super::events::{inband_not_checked, mpd_events};
use super::model::{container_of, is_mp2t_profile, rep_kind};
use super::reconstruct::SystemClock;
use super::sidx::IndexKey;
use super::{
    Capped, Container, DashIndexes, DashModel, DashSegments, SidxError, SidxIndex, SidxSegment,
    read_sidx_index, situate,
};
use crate::bmff::{BmffExtras, BmffReader};
use crate::messages::{
    DASH_INDEX_NOT_KEPT, DASH_RECONSTRUCTED_CUT, OTT_AUDIO_RENDITION_M9, OTT_ENCRYPTED_NO_DECODE,
};
use crate::ott::hls::{
    OttOnly, error_code, lost_severity, open_error, open_fmp4, probe_variant, soft_boundaries,
    variant_message,
};
use crate::ott::manifest::{OttManifest, OttMedia};
use crate::ott::reconstruct::Reconstructed;
use crate::ott::table::{DashSeg, InitPlan, SegmentOrigin, SegmentPlan};
use crate::ott::whole_files::{WholeFileResolver, WholeFiles};
use crate::ott::{
    ByteRange, Identity, LostSegments, MAX_SEGMENTS, OTT_PLAN_OVERFLOW, OTT_TOO_MANY_SEGMENTS,
    REFUSED_SCHEME, SegmentTable, SegmentedSource, VariantRef, report, shown_url,
};
use crate::readers::{TsExtras, TsReader};
use crate::registry::{MediaFile, OpenError, Resolver, VariantInput};

/// Octets d'URI d'un plan au plus : une `BaseURL` de 16 Kio devant 200 000 segments ne doit pas
/// en demander 3 Gio. 64 Mio : 200 000 URI de 335 octets, ou 60 000 de 1 Kio.
pub(crate) const MAX_URI_BYTES: usize = 64 << 20;

/// Bornes d'une table : segments, et octets de leurs URI.
#[derive(Debug, Clone, Copy)]
pub(super) struct Bounds {
    pub(super) segments: u64,
    pub(super) uri_bytes: usize,
}

const BOUNDS: Bounds = Bounds {
    segments: MAX_SEGMENTS as u64,
    uri_bytes: MAX_URI_BYTES,
};

/// Descripteur d'un `AdaptationSet` qui prolonge celui d'une Period antérieure (`@value` : son
/// `@id`).
const PERIOD_CONTINUITY: &str = "urn:mpeg:dash:period-continuity:2015";

/// Règle qui a désigné la suite d'une Representation dans une Period (Q2 : B, C prioritaire).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchRule {
    /// Suite déclarée par le MPD : `SupplementalProperty` `period-continuity` de
    /// l'`AdaptationSet`, sinon même `AssetIdentifier` qu'une Period déjà suivie.
    Declared,
    /// Mêmes `@id` d'`AdaptationSet` et de Representation que dans la Period précédente (et la
    /// Representation de départ elle-même).
    SameIds,
    /// Même type de contenu, débit le plus proche.
    ClosestBandwidth,
}

/// Representation candidate à la suite, dans sa Period.
struct Candidate<'a> {
    at: RepRef,
    set_id: Option<u32>,
    rep: &'a Representation,
}

/// Parmi `all`, la Representation de même `@id` que `like`, sinon celle du débit le plus proche
/// (la 1re du document à égalité).
fn closest<'c, 'a>(
    all: impl Iterator<Item = &'c Candidate<'a>> + Clone,
    like: &Representation,
) -> Option<&'c Candidate<'a>>
where
    'a: 'c,
{
    all.clone()
        .find(|c| c.rep.id.is_some() && c.rep.id == like.id)
        .or_else(|| by_bandwidth(all, like))
}

/// Parmi `all`, la Representation du débit le plus proche de `like` (la 1re à égalité).
fn by_bandwidth<'c, 'a: 'c>(
    all: impl Iterator<Item = &'c Candidate<'a>>,
    like: &Representation,
) -> Option<&'c Candidate<'a>> {
    let bandwidth = like.bandwidth.unwrap_or(0);
    all.min_by_key(|c| c.rep.bandwidth.unwrap_or(0).abs_diff(bandwidth))
}

fn asset(p: &Period) -> Option<(&str, Option<&str>)> {
    let d: &Descriptor = p.asset_identifier.as_ref()?;
    Some((d.scheme.trim(), d.value.as_deref().map(str::trim)))
}

/// Suite de la Representation `start` dans les Period suivantes (décision Q2), chacune avec la
/// règle qui l'a désignée. Dans l'ordre : `period-continuity` d'un `AdaptationSet` de même `@id`
/// que celui qui a été suivi dans la Period désignée ; Period du même
/// `AssetIdentifier` qu'une Period déjà suivie (la suite est alors celle de **cette** Period, même
/// si une publicité les sépare : même `@id` d'`AdaptationSet` s'il existe, puis même `@id` de
/// Representation, sinon débit le plus proche) ; mêmes `@id` ; même type de contenu et débit le
/// plus proche. Seules les Representations de même type et de même conteneur (TS ou fMP4)
/// sont candidates.
///
/// Sans candidate, la chaîne s'arrête : le message `dash-period-no-match` (Info, Period) situe
/// la Period qui l'interrompt.
///
/// # Panics
/// Si `start` ne désigne aucune Representation du MPD.
#[must_use]
pub fn representation_chain(
    m: &DashModel,
    start: RepRef,
) -> (Vec<(RepRef, MatchRule)>, Option<Message>) {
    let kind = rep_kind(m.set(start), m.rep(start));
    let mp2t = is_mp2t_profile(&m.mpd);
    let container = container_of(mp2t, m.rep(start));
    let mut chain = vec![(start, MatchRule::SameIds)];
    // Dernière étape de la chaîne par `Period@id` et par `AssetIdentifier`.
    let mut by_id: HashMap<&str, RepRef> = HashMap::new();
    let mut by_asset: HashMap<(&str, Option<&str>), RepRef> = HashMap::new();
    let mut prev = start;
    for (pi, p) in (0u32..).zip(&m.mpd.periods).skip(start.period as usize) {
        if pi > start.period {
            let candidates = candidates(p, pi, (kind, container, mp2t));
            let Some((next, rule)) = next_of(m, p, &candidates, prev, &by_id, &by_asset) else {
                return (chain, Some(no_match(m, pi)));
            };
            chain.push((next, rule));
            prev = next;
        }
        if let Some(id) = p.id.as_deref() {
            by_id.insert(id.trim(), prev);
        }
        if let Some(a) = asset(p) {
            by_asset.insert(a, prev);
        }
    }
    (chain, None)
}

/// Representations de la Period `p` (rang `pi`) de ce type et de ce conteneur.
fn candidates(
    p: &Period,
    pi: u32,
    (kind, container, mp2t): (ContentKind, Container, bool),
) -> Vec<Candidate<'_>> {
    let mut out = Vec::new();
    for (si, a) in (0u32..).zip(&p.adaptation_sets) {
        for (ri, r) in (0u32..).zip(&a.representations) {
            if rep_kind(a, r) == kind && container_of(mp2t, r) == container {
                out.push(Candidate {
                    at: RepRef {
                        period: pi,
                        set: si,
                        rep: ri,
                    },
                    set_id: a.id,
                    rep: r,
                });
            }
        }
    }
    out
}

fn next_of<'a>(
    m: &'a DashModel,
    p: &'a Period,
    all: &[Candidate<'a>],
    prev: RepRef,
    by_id: &HashMap<&'a str, RepRef>,
    by_asset: &HashMap<(&'a str, Option<&'a str>), RepRef>,
) -> Option<(RepRef, MatchRule)> {
    // `period-continuity` : `@value` désigne la Period prolongée ; l'ensemble prolongé y est celui
    // de même `@id`. Une déclaration dont l'`@id` n'est pas celui de l'ensemble suivi continue
    // autre chose.
    for set in all.chunk_by(|a, b| a.at.set == b.at.set) {
        let a = &p.adaptation_sets[set[0].at.set as usize];
        let from = a
            .supplemental
            .iter()
            .filter(|d| d.scheme.trim() == PERIOD_CONTINUITY)
            .filter_map(|d| by_id.get(d.value.as_deref()?.trim()))
            .find(|from| a.id.is_some() && a.id == m.set(**from).id);
        if let Some(from) = from {
            return closest(set.iter(), m.rep(*from)).map(|c| (c.at, MatchRule::Declared));
        }
    }
    if let Some(from) = asset(p).and_then(|a| by_asset.get(&a)) {
        let id = m.set(*from).id;
        let same_set = all.iter().filter(|c| id.is_some() && c.set_id == id);
        let like = m.rep(*from);
        return closest(same_set, like)
            .or_else(|| closest(all.iter(), like))
            .map(|c| (c.at, MatchRule::Declared));
    }
    let (set_id, like) = (m.set(prev).id, m.rep(prev));
    all.iter()
        .find(|c| c.set_id == set_id && c.rep.id.is_some() && c.rep.id == like.id)
        .map(|c| (c.at, MatchRule::SameIds))
        .or_else(|| by_bandwidth(all.iter(), like).map(|c| (c.at, MatchRule::ClosestBandwidth)))
}

fn finding(
    def: &'static ma_core::MsgDef,
    severity: Severity,
    pos: ma_dash::Pos,
    params: Vec<(&'static str, Param)>,
) -> Message {
    Finding {
        pos,
        def,
        severity,
        sub_family: ma_dash::messages::sub_family(def),
        params,
    }
    .to_message()
}

/// `dash-period-no-match` : la Period de rang `pi` interrompt la chaîne.
fn no_match(m: &DashModel, pi: u32) -> Message {
    about_period(m, pi, &ma_dash::messages::DASH_PERIOD_NO_MATCH)
}

/// Information `def` (paramètre `period` seul) située sur la Period de rang `pi`.
fn about_period(m: &DashModel, pi: u32, def: &'static ma_core::MsgDef) -> Message {
    let pos = m
        .mpd
        .periods
        .get(pi as usize)
        .map_or_else(ma_dash::Pos::default, |p| p.pos.clone());
    finding(
        def,
        Severity::Info,
        pos,
        vec![("period", Param::UInt(u64::from(pi)))],
    )
}

/// Plan d'une Representation et de sa suite.
pub(crate) struct RepPlan {
    pub(crate) segments: Vec<SegmentPlan>,
    pub(crate) inits: Vec<InitPlan>,
    pub(crate) container: Container,
    /// Segments reconstitués placés avant les autres.
    pub(crate) before: usize,
    /// Constats du plan : `sidx` fils vides, segments du `sidx` hors ou à cheval, Period sans
    /// segment, Period illisible qui arrête la suite.
    pub(crate) messages: Vec<Message>,
    /// Une Period illisible a arrêté le plan avant la fin de la chaîne.
    pub(crate) stopped: bool,
}

/// Plan impossible.
#[derive(Debug)]
pub(crate) enum PlanError {
    Cancelled,
    /// Adressage incalculable, déjà situé au rapport du manifeste.
    Reported {
        url: String,
    },
    /// Requête d'index en échec : rien ne l'a encore dit.
    Net {
        kind: NetErrorKind,
        url: String,
    },
    /// Refus à signaler : borne, index incohérent.
    Refused(Box<Message>),
    /// Index incohérent, déjà dit par la session ([`DashIndexes::on_finding`]).
    Said,
}

/// Ce qu'il faut pour lire l'index d'un `SegmentBase`.
pub(crate) struct IndexSource<'a> {
    pub(crate) indexes: &'a DashIndexes,
    pub(crate) files: &'a WholeFiles,
    pub(crate) resolver: &'a Arc<dyn Resolver>,
}

/// Plage DASH (bornes incluses) en plage d'origine (R10) ; `None` si sa longueur déborde (jamais :
/// `ma_dash` refuse une telle plage, et le `sidx` contrôle les siennes).
pub(super) fn byte_range(r: ma_dash::ByteRange) -> Option<ByteRange> {
    let len = r.end_incl.checked_sub(r.start)?.checked_add(1)?;
    r.start.checked_add(len)?;
    Some(ByteRange {
        len,
        offset: r.start,
    })
}

/// Plage d'une ressource à lire. Refusée ou fautive : sans plage, pour que le dimensionnement la
/// voie `Missing` (une plage a une taille connue, elle ne serait refusée qu'à la lecture).
fn range_of(uri: &Url, r: Option<ma_dash::ByteRange>) -> Option<ByteRange> {
    r.filter(|_| uri.scheme() != REFUSED_SCHEME && uri.scheme() != ma_dash::INVALID_SCHEME)
        .and_then(byte_range)
}

#[allow(clippy::cast_precision_loss)] // secondes, pour l'affichage
fn secs(ns: u128) -> f64 {
    ns as f64 / 1e9
}

pub(super) fn ticks_ns(ticks: u64, timescale: u32) -> u128 {
    u128::from(ticks) * 1_000_000_000 / u128::from(timescale.max(1))
}

/// Références de `sidx` d'un plan au plus, toutes Period comprises, segments écartés compris : un
/// index partagé n'est compté qu'une fois.
const MAX_SIDX_REFERENCES: u64 = MAX_SEGMENTS as u64;

/// Références comparées aux limites d'une Period au plus dans un plan : beaucoup de Period sur un
/// même grand index se refusent au lieu de durer (24 h en segments de 2 s dans 3 000 Period
/// passent).
pub(super) const MAX_SIDX_COMPARISONS: u64 = 1 << 27;

/// Travail d'un plan sur les index, compté avant de le faire.
#[derive(Debug, Default)]
struct IndexBudget {
    references: u64,
    compared: u64,
    /// Index déjà comptés, tenus pour que leur adresse ne resserve pas.
    seen: HashMap<*const SidxIndex, Arc<SidxIndex>>,
}

impl IndexBudget {
    fn spend(total: &mut u64, more: usize, limit: u64) -> Result<(), (u64, u64)> {
        *total = total.saturating_add(more as u64);
        if *total <= limit {
            Ok(())
        } else {
            Err((*total, limit))
        }
    }

    /// Compte `i`, sauf s'il l'est déjà ; (total, limite) au-delà.
    fn read(&mut self, i: &Arc<SidxIndex>) -> Result<(), (u64, u64)> {
        if self.seen.contains_key(&Arc::as_ptr(i)) {
            return Ok(());
        }
        // Un `sidx` fils vide coûte sa lecture sans donner de segment.
        let more = i.segments.len().saturating_add(i.empty_children as usize);
        Self::spend(&mut self.references, more, MAX_SIDX_REFERENCES)?;
        self.seen.insert(Arc::as_ptr(i), Arc::clone(i));
        Ok(())
    }

    fn compare(&mut self, i: &SidxIndex) -> Result<(), (u64, u64)> {
        Self::spend(&mut self.compared, i.segments.len(), MAX_SIDX_COMPARISONS)
    }
}

/// Place d'un segment du `sidx` par rapport à une Period.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    Outside,
    Inside,
    /// Gardé, mais il dépasse une limite de plus que la tolérance.
    Straddling,
}

/// Intervalle d'une Period dans le temps du `sidx`, comparé exactement : chaque instant est mis au
/// dénominateur commun (`timescale` du `sidx` × celui de la déclaration × 10⁹), sans arrondi.
pub(super) struct Limits {
    /// Facteur d'un instant du `sidx` (moins de 2^62 : un instant y tient dans 126 bits).
    scale: u128,
    start: u128,
    /// `None` : sans limite (durée inconnue, ou fin au-delà de tout instant du `sidx`).
    end: Option<u128>,
    /// Arrondi admis d'une limite écrite dans le MPD ([`ma_dash::ROUNDING_NS`], Ruling 24).
    tolerance: u128,
}

impl Limits {
    pub(super) fn new(
        decl: &ma_dash::SegmentBaseDecl,
        sidx: u32,
        duration: Option<Nanos>,
    ) -> Limits {
        const NS: u128 = 1_000_000_000;
        let declared = u128::from(decl.timescale.unwrap_or(1).max(1));
        let sidx = u128::from(sidx.max(1));
        // Au plus 2^64 × 2^32 × 2^30.
        let start = u128::from(decl.presentation_time_offset.unwrap_or(0)) * sidx * NS;
        Limits {
            scale: declared * NS,
            start,
            end: duration
                .and_then(|d| u128::from(d.0).checked_mul(declared)?.checked_mul(sidx))
                .and_then(|d| d.checked_add(start)),
            tolerance: declared * sidx * u128::from(ma_dash::ROUNDING_NS),
        }
    }

    /// Un segment est de la Period s'il la recouvre de plus de [`Self::tolerance`], ou si son
    /// milieu y est : de deux Period qui se suivent, l'une a toujours le milieu, donc la
    /// tolérance n'écarte jamais un segment des deux, même plus court qu'elle.
    pub(super) fn place(&self, s: &SidxSegment) -> Place {
        let from = u128::from(s.start) * self.scale;
        // Au plus 2^65 × 2^62 ; la somme des deux instants tient donc dans 128 bits.
        let to = (u128::from(s.start) + u128::from(s.duration)) * self.scale;
        let end = self.end.unwrap_or(u128::MAX);
        let middle = u128::midpoint(from, to);
        let shared = to.min(end).saturating_sub(from.max(self.start));
        if shared <= self.tolerance && !(self.start..end).contains(&middle) {
            Place::Outside
        } else if self.start.saturating_sub(from) > self.tolerance
            || to.saturating_sub(end) > self.tolerance
        {
            Place::Straddling
        } else {
            Place::Inside
        }
    }
}

/// Segment d'une Period, avant sa place dans la ressource virtuelle.
struct Item {
    uri: Url,
    range: Option<ma_dash::ByteRange>,
    origin: SegmentOrigin,
    /// Début dans la Period et durée, en nanosecondes.
    start: u128,
    duration: u128,
    number: Option<u64>,
    time: Option<u64>,
}

struct Builder<'a> {
    m: &'a DashModel,
    source: IndexSource<'a>,
    cancel: &'a AtomicBool,
    out: RepPlan,
    uri_bytes: usize,
    bounds: Bounds,
    budget: IndexBudget,
    /// Constats du plan, bornés par message comme ceux du manifeste.
    capped: Capped,
}

impl Builder<'_> {
    /// Ajoute un constat au plan, dans la borne de son message.
    fn note(&mut self, m: Message) {
        if self.capped.admit(m.id) {
            self.out.messages.push(m);
        }
    }

    /// Constat d'index de `r` : au rapport de la session, une fois, si elle les rassemble ; sinon au
    /// plan.
    fn say(&mut self, r: RepRef, f: &Finding) {
        let Some(to) = self.source.indexes.findings() else {
            return self.note(f.to_message());
        };
        if self.source.indexes.first_time(r, f.def.id) && self.capped.admit(f.def.id) {
            to(situate(self.m, r, f));
        }
    }

    /// Plan fini : les constats écartés sont comptés.
    fn finish(mut self) -> RepPlan {
        let mut over = Vec::new();
        self.capped.finish(&self.m.mpd.pos, &mut over);
        self.out
            .messages
            .extend(over.iter().map(Finding::to_message));
        self.out
    }

    fn check(&self) -> Result<(), PlanError> {
        if self.cancel.load(Ordering::SeqCst) {
            Err(PlanError::Cancelled)
        } else {
            Ok(())
        }
    }

    /// Place pour `more` segments de plus, avant d'en ajouter un seul.
    fn room(&self, more: u64) -> Result<(), PlanError> {
        let count = (self.out.segments.len() as u64).saturating_add(more);
        if count <= self.bounds.segments {
            return Ok(());
        }
        Err(PlanError::Refused(Box::new(too_many(
            count,
            self.bounds.segments,
        ))))
    }

    fn charge(&mut self, uri: &Url) -> Result<(), PlanError> {
        self.uri_bytes = self.uri_bytes.saturating_add(uri.as_str().len());
        if self.uri_bytes <= self.bounds.uri_bytes {
            return Ok(());
        }
        Err(PlanError::Refused(Box::new(finding(
            &ma_dash::messages::DASH_SEGMENT_URIS_TOO_LARGE,
            Severity::Error,
            self.m.mpd.pos.clone(),
            vec![("limit", Param::UInt(self.bounds.uri_bytes as u64))],
        ))))
    }

    /// Init de la Period : une entrée neuve, même si l'URL se répète.
    fn init(&mut self, uri: Url, range: Option<ma_dash::ByteRange>) -> Result<u32, PlanError> {
        self.charge(&uri)?;
        let k = u32::try_from(self.out.inits.len()).unwrap_or(u32::MAX);
        self.out.inits.push(InitPlan {
            byterange: range_of(&uri, range),
            uri,
        });
        Ok(k)
    }

    /// Segment de rang `rank` dans la Period de `r`.
    fn push(
        &mut self,
        r: RepRef,
        rank: u64,
        init: Option<u32>,
        item: Item,
    ) -> Result<(), PlanError> {
        self.check()?;
        self.charge(&item.uri)?;
        let base = u128::from(self.m.mpd.periods[r.period as usize].resolved_start.0);
        // Jonction de Period : le changement d'init l'ouvre (en TS aussi) ; à défaut, le segment.
        let discontinuity = rank == 0 && !self.out.segments.is_empty() && init.is_none();
        self.out.segments.push(SegmentPlan {
            seq: (u64::from(r.period) << 32) | rank,
            byterange: range_of(&item.uri, item.range),
            uri: item.uri,
            origin: item.origin,
            declared_start: Some(secs(base + item.start)),
            declared_duration: Some(secs(item.duration)),
            discontinuity,
            gap: false,
            key: None,
            init,
            dash: Some(DashSeg {
                period: r.period,
                number: item.number,
                time: item.time,
            }),
        });
        Ok(())
    }

    /// Segments de `r` à la suite du plan.
    fn period(&mut self, segs: &DashSegments, r: RepRef) -> Result<(), PlanError> {
        if segs.kind() == AddressingKind::Base {
            return self.single_file(segs, r);
        }
        self.room(segs.len())?;
        if segs.is_empty() {
            return Ok(());
        }
        let init = match segs.init() {
            Some((uri, range)) => Some(self.init(uri, range)?),
            None => None,
        };
        for rank in 0..segs.len() {
            let item =
                match segs.get(rank) {
                    Some(s) => Item {
                        origin: s.line.map_or(SegmentOrigin::Computed, |line| {
                            SegmentOrigin::Listed { line }
                        }),
                        uri: s.uri,
                        range: s.range,
                        start: u128::from(s.start.0),
                        duration: u128::from(s.duration.0),
                        number: s.number,
                        time: s.time,
                    },
                    // Numéro ou instant hors des entiers : la ligne reste, injoignable.
                    None => Item {
                        uri: invalid(),
                        range: None,
                        origin: SegmentOrigin::Computed,
                        start: 0,
                        duration: 0,
                        number: None,
                        time: None,
                    },
                };
            self.push(r, rank, init, item)?;
        }
        Ok(())
    }

    /// Representation d'un seul fichier : les références de son `sidx`, ou le fichier entier sans
    /// déclaration `SegmentBase` (`BaseURL` seule).
    fn single_file(&mut self, segs: &DashSegments, r: RepRef) -> Result<(), PlanError> {
        let Some(file) = segs.file() else {
            return Ok(());
        };
        let Some(decl) = segs.base() else {
            // Sans `BaseURL`, la base est le MPD : `dash-no-segment-info` au rapport du manifeste.
            if file == self.m.location {
                return Err(PlanError::Reported {
                    url: shown_url(&file),
                });
            }
            self.room(1)?;
            let p = &self.m.mpd.periods[r.period as usize];
            let item = Item {
                uri: file,
                range: None,
                origin: SegmentOrigin::Listed {
                    line: self.m.rep(r).pos.line,
                },
                start: 0,
                duration: u128::from(p.resolved_duration.map_or(0, |d| d.0)),
                number: None,
                time: None,
            };
            return self.push(r, 0, None, item);
        };
        let index = self.index(&file, decl, r)?;
        let kept = self.in_period(&index, decl, r)?;
        self.room(kept.len() as u64)?;
        if kept.is_empty() {
            return Ok(());
        }
        let first = index.segments.iter().map(|s| s.range.start).min();
        // Sans `Initialization` : le fichier s'initialise seul, par ce qui précède son index.
        // `Initialization` sans URL ni plage : de même, jamais le fichier entier.
        let declared = segs.init().filter(|(u, r)| r.is_some() || *u != file);
        let init = declared.or_else(|| {
            let index = decl.index_range.map(|x| x.start).filter(|&x| x > 0);
            let end = index.into_iter().chain(first).min()?.checked_sub(1)?;
            let range = ma_dash::ByteRange {
                start: 0,
                end_incl: end,
            };
            (self.out.container == Container::Mp4).then(|| (file.clone(), Some(range)))
        });
        let init = match init {
            Some((uri, range)) => Some(self.init(uri, range)?),
            None => None,
        };
        let part = part_in_period(self.m, r, decl, index.timescale);
        for (rank, s) in (0u64..).zip(kept) {
            let (start, end) = part(&s);
            let item = Item {
                uri: file.clone(),
                range: Some(s.range),
                origin: SegmentOrigin::Listed {
                    line: decl.pos.line,
                },
                start,
                duration: end - start,
                number: None,
                time: None,
            };
            self.push(r, rank, init, item)?;
        }
        Ok(())
    }

    /// Segments de `index` de la Period de `r`, dans l'ordre des références :
    /// `[presentationTimeOffset, presentationTimeOffset + durée)`, sans limite haute si la durée
    /// est inconnue ([`Limits::place`]). Les autres sont comptés dans un constat, ceux qui
    /// traversent une limite dans un autre.
    fn in_period(
        &mut self,
        index: &SidxIndex,
        decl: &ma_dash::SegmentBaseDecl,
        r: RepRef,
    ) -> Result<Vec<SidxSegment>, PlanError> {
        let spent = self.budget.compare(index);
        spent.map_err(|over| too_many_references(decl, over))?;
        let limits = Limits::new(
            decl,
            index.timescale,
            self.m.mpd.periods[r.period as usize].resolved_duration,
        );
        let mut kept = Vec::new();
        let mut straddling = 0u64;
        for s in &index.segments {
            self.check()?;
            match limits.place(s) {
                Place::Outside => continue,
                Place::Inside => {}
                Place::Straddling => straddling += 1,
            }
            kept.push(*s);
        }
        let out = (index.segments.len() - kept.len()) as u64;
        for (def, count) in [
            (&ma_dash::messages::DASH_SIDX_OUTSIDE_PERIOD, out),
            (&ma_dash::messages::DASH_SIDX_STRADDLES_PERIOD, straddling),
        ] {
            if count > 0 {
                self.note(finding(
                    def,
                    Severity::Info,
                    decl.pos.clone(),
                    vec![
                        ("count", Param::UInt(count)),
                        ("period", Param::UInt(u64::from(r.period))),
                    ],
                ));
            }
        }
        Ok(kept)
    }

    /// Index de `r` : celui de la session (le sien, ou celui d'une Representation de même
    /// fichier, `@indexRange` et init), sinon lu maintenant et partagé. Compté avant d'être gardé.
    fn index(
        &mut self,
        file: &Url,
        decl: &ma_dash::SegmentBaseDecl,
        r: RepRef,
    ) -> Result<Arc<SidxIndex>, PlanError> {
        let key = IndexKey::new(file, decl);
        let known = self.source.indexes.find(r, &key);
        let i = match &known {
            Some(i) => Arc::clone(i),
            None => Arc::new(self.read_index(file, decl, r)?),
        };
        let spent = self.budget.read(&i);
        spent.map_err(|over| too_many_references(decl, over))?;
        if known.is_none() {
            // La clé garde l'URL.
            self.charge(file)?;
            if !self.source.indexes.share(r, key, &i) {
                self.say(r, &not_kept(self.source.indexes, decl));
            }
            if let Some(f) = i.finding(decl) {
                self.say(r, &f);
            }
        }
        Ok(i)
    }

    /// Lecture de l'index de `r` ; un échec est noté dans la session ([`IndexState::Failed`]).
    fn read_index(
        &mut self,
        file: &Url,
        decl: &ma_dash::SegmentBaseDecl,
        r: RepRef,
    ) -> Result<SidxIndex, PlanError> {
        let read = read_sidx_index(
            file,
            decl,
            self.source.resolver,
            Some(self.source.files),
            self.cancel,
        );
        let e = match read {
            Ok(i) => return Ok(i),
            Err(SidxError::Net(NetErrorKind::Cancelled)) => return Err(PlanError::Cancelled),
            Err(e) => e,
        };
        self.source.indexes.fail(r, e.clone());
        Err(match e.finding(decl) {
            Some(f) if self.source.indexes.findings().is_some() => {
                self.say(r, &f);
                PlanError::Said
            }
            Some(f) => PlanError::Refused(Box::new(f.to_message())),
            None => PlanError::Net {
                kind: e.net_kind(),
                url: shown_url(file),
            },
        })
    }

    /// Reconstitués avant et après les segments du MPD (comme HLS), avec l'init et la Period du
    /// segment qu'ils touchent. Ils ne font jamais refuser la table : dans les bornes, les plus
    /// proches de la fenêtre restent, un de chaque côté à son tour, et la coupe est dite.
    fn reconstructed(&mut self, extra: &Reconstructed) -> Result<(), PlanError> {
        let edge = |s: Option<&SegmentPlan>| {
            let init = s.and_then(|s| s.init);
            let period = s.and_then(|s| s.dash).map_or(0, |d| d.period);
            move |p: &SegmentPlan| {
                let mut p = p.clone();
                p.init = init;
                p.dash = p.dash.or(Some(DashSeg {
                    period,
                    number: None,
                    time: None,
                }));
                p
            }
        };
        // Un côté s'arrête au 1er qui n'a pas de place : pas de trou.
        let (mut before, mut after) = (0, 0);
        let (mut open_before, mut open_after) = (true, true);
        while open_before || open_after {
            self.check()?;
            let near = extra.before.iter().rev().nth(before);
            open_before = open_before && near.is_some_and(|p| self.fits(before + after, p));
            before += usize::from(open_before);
            let near = extra.after.get(after);
            open_after = open_after && near.is_some_and(|p| self.fits(before + after, p));
            after += usize::from(open_after);
        }
        let first = edge(self.out.segments.first());
        let last = edge(self.out.segments.last());
        let skipped = extra.before.len() - before;
        let head: Vec<_> = extra.before[skipped..].iter().map(first).collect();
        let tail: Vec<_> = extra.after[..after].iter().map(last).collect();
        self.out.before = before;
        self.out.segments.splice(0..0, head);
        self.out.segments.extend(tail);
        let left_out = skipped + (extra.after.len() - after);
        if left_out > 0 {
            let f = Finding {
                pos: self.m.mpd.pos.clone(),
                def: &DASH_RECONSTRUCTED_CUT,
                severity: Severity::Info,
                sub_family: ma_dash::sub::LIVE,
                params: vec![
                    ("kept", Param::UInt((before + after) as u64)),
                    ("left_out", Param::UInt(left_out as u64)),
                    ("segments", Param::UInt(self.bounds.segments)),
                    ("bytes", Param::UInt(self.bounds.uri_bytes as u64)),
                ],
            };
            self.note(f.to_message());
        }
        Ok(())
    }

    /// Compte l'URI de `p` si la table, `more` segments ajoutés, a encore la place de le recevoir.
    fn fits(&mut self, more: usize, p: &SegmentPlan) -> bool {
        let count = self.out.segments.len().saturating_add(more) as u64;
        let bytes = self.uri_bytes.saturating_add(p.uri.as_str().len());
        let fits = count < self.bounds.segments && bytes <= self.bounds.uri_bytes;
        if fits {
            self.uri_bytes = bytes;
        }
        fits
    }
}

/// URI d'un segment incalculable : aucun résolveur ne l'ouvre.
fn invalid() -> Url {
    Url::parse("invalid:segment").unwrap_or_else(|_| unreachable!("constante"))
}

fn too_many(count: u64, max: u64) -> Message {
    variant_message(
        super::OttFormat::Dash,
        &OTT_TOO_MANY_SEGMENTS,
        Severity::Error,
    )
    .param("count", Param::UInt(count))
    .param("max", Param::UInt(max))
}

fn too_many_references(decl: &ma_dash::SegmentBaseDecl, (count, limit): (u64, u64)) -> PlanError {
    PlanError::Refused(Box::new(finding(
        &ma_dash::messages::DASH_SIDX_REFERENCES_TOO_MANY,
        Severity::Error,
        decl.pos.clone(),
        vec![("count", Param::UInt(count)), ("limit", Param::UInt(limit))],
    )))
}

/// Plan des segments et des inits de `chain` ([`representation_chain`]), Period après Period ;
/// `extra` : segments reconstitués. L'index d'un `SegmentBase` absent de `source.indexes` est lu
/// ici. Une Period illisible **après la 1re** arrête le plan, avec son message et
/// `dash-period-no-match` : les précédentes restent analysables.
///
/// # Errors
/// [`PlanError`] : annulation, Representation de départ illisible, bornes dépassées par les segments
/// du MPD (`extra` est coupé pour y tenir).
pub(crate) fn representation_plan(
    m: &DashModel,
    chain: &[(RepRef, MatchRule)],
    source: IndexSource<'_>,
    extra: Option<&Reconstructed>,
    cancel: &AtomicBool,
) -> Result<RepPlan, PlanError> {
    bounded_plan(m, chain, source, extra, cancel, BOUNDS)
}

/// [`representation_plan`] dans les bornes `bounds`.
pub(super) fn bounded_plan(
    m: &DashModel,
    chain: &[(RepRef, MatchRule)],
    source: IndexSource<'_>,
    extra: Option<&Reconstructed>,
    cancel: &AtomicBool,
    bounds: Bounds,
) -> Result<RepPlan, PlanError> {
    let container = chain
        .first()
        .map_or(Container::Mp4, |(r, _)| m.container(*r));
    let now = m.is_live().then(|| source.indexes.live_time(&SystemClock));
    let mut b = Builder {
        m,
        source,
        cancel,
        out: RepPlan {
            segments: Vec::new(),
            inits: Vec::new(),
            container,
            before: 0,
            messages: Vec::new(),
            stopped: false,
        },
        uri_bytes: 0,
        bounds,
        budget: IndexBudget::default(),
        capped: Capped::default(),
    };
    let mut sg = m.segmenter();
    for (k, (r, _)) in chain.iter().enumerate() {
        b.check()?;
        let rows = b.out.segments.len();
        // Erreur d'adressage : déjà au rapport du manifeste, située.
        let done = match m.segments_at(&mut sg, *r, now) {
            Ok((segs, _)) => b.period(&segs, *r).map_err(|e| (e, segs.anchor())),
            Err(f) => Err((
                PlanError::Reported {
                    url: shown_url(&m.base_url(*r)),
                },
                f.pos,
            )),
        };
        let Err((e, pos)) = done else {
            if b.out.segments.len() == rows {
                let def = &ma_dash::messages::DASH_PERIOD_NO_SEGMENT;
                b.note(about_period(m, r.period, def));
            }
            continue;
        };
        match e {
            PlanError::Cancelled => return Err(e),
            _ if k == 0 => return Err(e),
            // Borne dépassée : la table entière est refusée, comme en HLS.
            PlanError::Refused(msg) if is_bound(&msg) => {
                return Err(PlanError::Refused(msg));
            }
            PlanError::Refused(msg) => b.note(*msg),
            PlanError::Net { kind, url } => {
                let (code, status) = error_code(&kind);
                let def = &ma_dash::messages::DASH_INDEX_UNREACHABLE;
                let f = Finding {
                    pos,
                    def,
                    severity: lost_severity(&kind),
                    sub_family: ma_dash::messages::sub_family(def),
                    params: vec![
                        ("error", Param::Text(code.to_owned())),
                        ("status", Param::UInt(status)),
                        ("uri", Param::Text(url)),
                    ],
                };
                b.say(*r, &f);
            }
            PlanError::Reported { .. } | PlanError::Said => {}
        }
        b.note(no_match(m, r.period));
        b.out.stopped = true;
        break;
    }
    if let Some(x) = extra {
        b.reconstructed(x)?;
    }
    Ok(b.finish())
}

/// Protection déclarée d'une variante TS (échantillons chiffrés) : indexée, pas décodée, comme
/// `SAMPLE-AES` ; un fMP4 la porte dans ses boîtes (`sinf`).
fn report_ts_protection(manifest: &OttManifest, n: u32, store: &Arc<Store>) -> bool {
    let v = manifest.variants.get(n as usize);
    let Some(k) = v.and_then(|v| v.encryption.as_ref()) else {
        return false;
    };
    let m = variant_message(manifest.format, &OTT_ENCRYPTED_NO_DECODE, Severity::Warning);
    report(
        store,
        vec![m.param("method", Param::Text(k.method.clone()))],
    );
    true
}

fn net_error(kind: NetErrorKind, url: String) -> OpenError {
    open_error(IoError::Net { kind, url })
}

/// Suite de `start` et son plan, message de fin de suite compris.
fn planned(
    m: &DashModel,
    start: RepRef,
    source: IndexSource<'_>,
    extra: Option<&Reconstructed>,
    cancel: &AtomicBool,
) -> Result<RepPlan, PlanError> {
    let (chain, end) = representation_chain(m, start);
    let mut plan = representation_plan(m, &chain, source, extra, cancel)?;
    // Une Period illisible a déjà arrêté le plan plus tôt, avec le même message.
    plan.messages.extend(end.filter(|_| !plan.stopped));
    Ok(plan)
}

/// Messages d'une borne du plan entier, pas d'une Period.
fn is_bound(m: &Message) -> bool {
    [
        OTT_TOO_MANY_SEGMENTS.id,
        ma_dash::messages::DASH_SEGMENT_URIS_TOO_LARGE.id,
        ma_dash::messages::DASH_SIDX_REFERENCES_TOO_MANY.id,
    ]
    .contains(&m.id)
}

/// Constats d'un index, que la session dit une fois par Representation
/// ([`DashIndexes::on_finding`]).
pub(super) fn is_index_finding(id: &str) -> bool {
    use ma_dash::messages as m;
    [
        m::DASH_SIDX_EMPTY_CHILD.id,
        m::DASH_INDEX_RANGE_INVALID.id,
        m::DASH_INDEX_UNREACHABLE.id,
        DASH_INDEX_NOT_KEPT.id,
    ]
    .contains(&id)
}

/// Part d'un segment d'index dans la Period de `r` : début et fin déclarés, en nanosecondes depuis le
/// début de la Period.
fn part_in_period(
    m: &DashModel,
    r: RepRef,
    decl: &ma_dash::SegmentBaseDecl,
    timescale: u32,
) -> impl Fn(&SidxSegment) -> (u128, u128) + use<> {
    let offset = ticks_ns(
        decl.presentation_time_offset.unwrap_or(0),
        decl.timescale.unwrap_or(1),
    );
    let whole = m.mpd.periods[r.period as usize]
        .resolved_duration
        .map_or(u128::MAX, |d| u128::from(d.0));
    let at = move |ticks: u128| {
        let ns = ticks * 1_000_000_000 / u128::from(timescale.max(1));
        ns.saturating_sub(offset).min(whole)
    };
    move |s| {
        let start = u128::from(s.start);
        (at(start), at(start + u128::from(s.duration)))
    }
}

/// Segments de `index` dans la Period de `r`, ceux de son ouverture (`open_representation`) : leur
/// nombre et la somme de leurs durées déclarées, en nanosecondes.
/// `None` : `r` n'est pas un `SegmentBase`. Coûte une comparaison par référence.
///
/// # Panics
/// Si `r` ne désigne aucune Representation du MPD.
#[must_use]
pub fn indexed_segments(m: &DashModel, r: RepRef, index: &SidxIndex) -> Option<(u32, u64)> {
    let segs = m.segments(r).ok()?;
    let duration = m.mpd.periods[r.period as usize].resolved_duration;
    let decl = segs.base()?;
    let limits = Limits::new(decl, index.timescale, duration);
    let part = part_in_period(m, r, decl, index.timescale);
    let (mut count, mut covered) = (0u32, 0u128);
    for s in &index.segments {
        if limits.place(s) != Place::Outside {
            let (start, end) = part(s);
            count = count.saturating_add(1);
            covered = covered.saturating_add(end - start);
        }
    }
    Some((count, u64::try_from(covered).unwrap_or(u64::MAX)))
}

/// Constat `dash-index-not-kept` : l'index de `decl` dépasse ce que la session garde.
pub(super) fn not_kept(indexes: &DashIndexes, decl: &ma_dash::SegmentBaseDecl) -> Finding {
    Finding {
        pos: decl.pos.clone(),
        def: &DASH_INDEX_NOT_KEPT,
        severity: Severity::Info,
        sub_family: ma_dash::sub::ADDRESSING,
        params: vec![("limit", Param::UInt(indexes.limit() as u64))],
    }
}

/// Representation de départ de `which`, et son rang. `WebM` refusé : aucun lecteur, et surtout pas
/// la détection d'un TS ; un rendu, lui, n'a que sa table.
fn first_representation(m: &DashModel, which: VariantRef) -> Result<(RepRef, u32), OpenError> {
    let (r, n) = match which {
        VariantRef::Variant(n) => (m.variant_reps.get(n as usize), n),
        VariantRef::Rendition(n) => (m.rendition_reps.get(n as usize), n),
    };
    let r = *r.ok_or(OpenError::NotFound)?;
    if matches!(which, VariantRef::Variant(_)) && m.container(r) == Container::WebM {
        return Err(OpenError::Unrecognized);
    }
    Ok((r, n))
}

/// Refuse une Representation sans aucun fichier dans la copie locale : la cause, plutôt qu'une table
/// de segments absents.
fn check_copied(
    manifest: &OttManifest,
    m: &DashModel,
    start: RepRef,
    cancel: &AtomicBool,
) -> Result<(), OpenError> {
    match not_copied(manifest, m, start, cancel) {
        None => Err(OpenError::Abandoned),
        Some(true) => Err(OpenError::NotCopied),
        Some(false) => Ok(()),
    }
}

/// Index de la session ; les fenêtres d'une copie sont celles de son heure.
fn session_indexes(manifest: &OttManifest, input: &VariantInput) -> Arc<DashIndexes> {
    let indexes = input.dash_indexes.clone().unwrap_or_default();
    if let Some(copy) = &manifest.copy {
        indexes.live_time(&copy.head);
    }
    indexes
}

/// Ouvre la Representation `which` de `manifest` (décisions Q2 et Q7) : sa suite de Period en
/// Period, son plan, sa table, puis le lecteur de son conteneur. Un rendu audio n'a que sa table
/// (`ott-audio-rendition-m9`, comme HLS).
///
/// # Errors
/// `Unrecognized` (`WebM`) ; `NotCopied` (aucun fichier dans la copie locale) ; `Abandoned` (jeton levé) ; `Io(Net)` : adressage de la Representation incalculable
/// (`Protocol`, situé au rapport du manifeste) ou index injoignable ; celles du
/// dimensionnement et du lecteur.
pub(crate) fn open_representation(
    (ts, bmff): (&TsReader, &BmffReader),
    manifest: &Arc<OttManifest>,
    which: VariantRef,
    input: VariantInput,
    store: Arc<Store>,
) -> Result<Box<dyn MediaFile>, OpenError> {
    let m = manifest.dash().ok_or(OpenError::Unrecognized)?;
    let (start, n) = first_representation(m, which)?;
    // Avant toute lecture : un index absent serait dit injoignable.
    check_copied(manifest, m, start, &input.cancel)?;
    let ott = |table: Option<Arc<SegmentTable>>| OttMedia {
        manifest: Arc::clone(manifest),
        variant: Some(which),
        table,
    };
    let only = |table, msgs: Vec<Message>| {
        report(&store, msgs);
        Ok(Box::new(OttOnly::new(
            Arc::clone(&store),
            ott(table),
            Arc::clone(&input.cancel),
        )) as Box<dyn MediaFile>)
    };
    let message = |def, severity| variant_message(manifest.format, def, severity);

    let indexes = session_indexes(manifest, &input);
    let files = indexes
        .whole_files(&input.workspace)
        .map_err(OpenError::Workspace)?;
    let source = IndexSource {
        indexes: &indexes,
        files: &files,
        resolver: &input.resolver,
    };
    let extra = input.reconstructed.as_deref();
    let mut plan = match planned(m, start, source, extra, &input.cancel) {
        Ok(p) => p,
        Err(PlanError::Refused(msg)) => return only(None, vec![*msg]),
        Err(PlanError::Said) => return only(None, Vec::new()),
        Err(PlanError::Cancelled) => return Err(OpenError::Abandoned),
        Err(PlanError::Reported { url }) => return Err(net_error(NetErrorKind::Protocol, url)),
        Err(PlanError::Net { kind, url }) => return Err(net_error(kind, url)),
    };
    report(&store, std::mem::take(&mut plan.messages));

    let resolver: Arc<dyn Resolver> = Arc::new(WholeFileResolver {
        inner: Arc::clone(&input.resolver),
        files,
        cancel: Arc::clone(&input.cancel) as _,
    });
    let count = plan.segments.len() as u64;
    let built = SegmentedSource::build_with_inits(
        plan.segments,
        plan.inits,
        resolver,
        Arc::clone(&input.cache),
        Arc::new(Identity),
        Arc::clone(&input.cancel),
    );
    let (src, table) = match built {
        Ok(b) => b,
        Err(IoError::InvalidData(id)) if id == OTT_PLAN_OVERFLOW.id => {
            return only(None, vec![message(&OTT_PLAN_OVERFLOW, Severity::Error)]);
        }
        Err(IoError::InvalidData(id)) if id == OTT_TOO_MANY_SEGMENTS.id => {
            return only(None, vec![too_many(count, u64::from(MAX_SEGMENTS))]);
        }
        Err(_) if input.cancel.load(Ordering::SeqCst) => return Err(OpenError::Abandoned),
        Err(e) => return Err(open_error(e)),
    };
    // Événements déclarés dans le MPD, placés sur la table, avant tout lecteur (comme HLS).
    let (rows, capped) = mpd_events(m, start, &table);
    let _ = store.put_events(rows);
    report(&store, capped.into_iter().collect());
    let lost = || LostSegments::new(Arc::clone(&table)).drain();
    if let VariantRef::Rendition(_) = which {
        let mut msgs = lost();
        let name = m.rep(start).id.clone();
        msgs.push(message(&OTT_AUDIO_RENDITION_M9, Severity::Info).param(
            "name",
            Param::Text(name.unwrap_or_else(|| start.rep.to_string())),
        ));
        return only(Some(Arc::clone(&table)), msgs);
    }
    // Aucun segment lisible : la table et la cause de chaque absence, plutôt qu'une erreur.
    if table.total_len() == 0 {
        return only(Some(Arc::clone(&table)), lost());
    }
    let limits = soft_boundaries(&table, plan.before);
    if plan.container == Container::Mp4 {
        let extras = BmffExtras {
            iframes_only: false,
            table: Arc::clone(&table),
            ott: Some(ott(Some(Arc::clone(&table)))),
            session: Arc::clone(&input.cancel),
            soft_boundaries: limits,
        };
        return open_fmp4(src, &table, (input.workspace, extras), store, bmff);
    }
    let kind = probe_variant(&src, &table)?;
    report(&store, inband_not_checked(m, start).into_iter().collect());
    let encrypted = report_ts_protection(manifest, n, &store);
    let extras = TsExtras {
        discontinuities: table.discontinuities(),
        soft_boundaries: limits,
        workspace: Some(Arc::clone(&input.workspace)),
        ott: Some(ott(Some(Arc::clone(&table)))),
        session: Some(Arc::clone(&input.cancel)),
        encrypted,
    };
    ts.open_media(Source::Segmented(Arc::new(src)), kind, store, extras)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decl(timescale: u32, offset: u64) -> ma_dash::SegmentBaseDecl {
        ma_dash::SegmentBaseDecl {
            pos: ma_dash::Pos::default(),
            timescale: Some(timescale),
            presentation_time_offset: Some(offset),
            index_range: None,
            index_range_exact: false,
            initialization: None,
        }
    }

    fn segment(start: u64, duration: u32) -> SidxSegment {
        SidxSegment {
            range: ma_dash::ByteRange {
                start: 0,
                end_incl: 0,
            },
            start,
            duration,
            starts_with_sap: true,
            sap_type: 1,
        }
    }

    /// Toute limite entre deux Period, tout segment, plus court ou plus long que la tolérance
    /// (1 ms = 10 tops) : dans l'une au moins, et dans les deux seulement s'il dépasse la limite
    /// de plus d'1 ms des deux côtés.
    #[test]
    fn tolerance_never_drops_a_segment_from_both_periods() {
        const TICKS: u32 = 10_000;
        for limit in 100..=160u64 {
            let first = Limits::new(&decl(TICKS, 0), TICKS, Some(Nanos(limit * 100_000)));
            let second = Limits::new(&decl(TICKS, limit), TICKS, None);
            for duration in 0..=60u32 {
                let s = segment(100, duration);
                let (a, b) = (first.place(&s), second.place(&s));
                let before = limit - 100;
                let after = u64::from(duration).saturating_sub(before);
                let both = before > 10 && after > 10;
                let what = format!("limite {limit}, durée {duration} : {a:?} {b:?}");
                assert_eq!(a != Place::Outside && b != Place::Outside, both, "{what}");
                assert!(a != Place::Outside || b != Place::Outside, "{what}");
                assert_eq!(a == Place::Straddling, both, "{what}");
                assert_eq!(b == Place::Straddling, both, "{what}");
            }
        }
    }

    /// Instants extrêmes : aucun débordement.
    #[test]
    fn extreme_instants_do_not_overflow() {
        let last = segment(u64::MAX, u32::MAX);
        let l = Limits::new(&decl(u32::MAX, u64::MAX), u32::MAX, Some(Nanos(u64::MAX)));
        assert_eq!(l.place(&last), Place::Inside);
        assert_eq!(l.place(&segment(0, 1)), Place::Outside);
        let l = Limits::new(&decl(1, 0), 1, None);
        assert_eq!(l.place(&last), Place::Inside);
    }

    #[test]
    fn index_budget_counts_before_the_work() {
        let index = |n: usize| {
            Arc::new(SidxIndex {
                init: None,
                timescale: 1,
                earliest_pt: 0,
                segments: vec![segment(0, 1); n],
                empty_children: 1,
            })
        };
        let max = MAX_SEGMENTS as usize;
        let mut b = IndexBudget::default();
        let a = index(max - 1);
        // Un index partagé n'est compté qu'une fois.
        assert_eq!(b.read(&a), Ok(()));
        assert_eq!(b.read(&a), Ok(()));
        let over = (MAX_SIDX_REFERENCES + 1, MAX_SIDX_REFERENCES);
        assert_eq!(b.read(&index(0)), Err(over));
        // Comparaisons : à chaque Period, index partagé compris.
        b.compared = MAX_SIDX_COMPARISONS - a.segments.len() as u64;
        assert_eq!(b.compare(&a), Ok(()));
        assert!(b.compare(&a).is_err());
    }
}
