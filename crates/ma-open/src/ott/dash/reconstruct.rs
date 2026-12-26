//! Phase 1 du contrôle d'un MPD dynamique : fenêtre du direct (`DASH.LIVE.01`), puis segments que
//! le serveur garde avant et après elle (`DASH.RECON.01`).
//!
//! - **Heure** ([`DashClock`]) : lue une fois par session ([`DashIndexes::live_time`]) ; phase 1,
//!   sondage, têtes, débit et ouverture d'une Representation partent de la même fenêtre
//!   ([`DashModel::segments_at`]).
//! - **Motif** ([`template_pattern`]) : le modèle lui-même, `$Number$` de 1 en 1 ou `$Time$` d'une
//!   durée à l'autre si elle est constante. Pas de listage de dossier : sondage seul, avec les règles
//!   de `HLS.RECON.03` ([`walk`]).
//! - **Où** : une variante est la suite d'une Representation de Period en Period
//!   ([`representation_chain`]). On cherche avant elle si elle commence dans la 1re Period qui a des
//!   segments, après elle si elle finit dans la dernière ; une même fin n'est sondée qu'une fois.
//!   Jamais sous zéro, ni (modèle à `@duration`) sous `@startNumber`, ni au-delà d'une fin de Period
//!   connue.
//! - **Bornes** : [`RECONSTRUCT_MAX`] segments par sens, [`PROBE_BUDGET`] pour le MPD, et la place
//!   que les segments du MPD laissent sous [`MAX_SEGMENTS`] dans la table (au-delà, elle serait
//!   refusée entière) ; les trois sont dites (`dash-control-capped`).
//! - **`seq`** d'un segment trouvé : `(period << 32) | rang` ; le rang suit ceux du MPD après eux ;
//!   avant eux il est compté à rebours depuis 2^32 (−1 : `0xFFFF_FFFF`), sans rencontrer un rang du
//!   MPD, dont les clés d'alignement ne bougent pas.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use ma_core::{Message, MsgDef, Param, Severity};
use ma_dash::messages::{DASH_LIVE_WINDOW_EMPTY, DASH_SEGMENT_COUNT_CAPPED, sub_family};
use ma_dash::{
    AddressingKind, DateTime, Finding, MAX_SEGMENTS_PER_REPRESENTATION, RepRef, Segmenter, sub,
};
use url::Url;

use super::{DashModel, DashSegments, representation_chain, situate};
use crate::messages::{
    DASH_RECONSTRUCT_NO_PATTERN, DASH_RECONSTRUCT_NOT_TEMPLATE, DASH_RECONSTRUCT_VARIABLE_DURATION,
    DASH_RECONSTRUCTED,
};
use crate::ott::capped::Capped;
use crate::ott::control::fraction;
use crate::ott::reconstruct::{Prober, walk};
use crate::ott::{
    ControlEvent, DashSeg, Discovery, MAX_SEGMENTS, RECONSTRUCT_MAX, RECONSTRUCT_STOP_AFTER,
    Reconstructed, SegmentOrigin, SegmentPlan, UriPattern,
};
use crate::registry::Resolver;

/// Sondages de la reconstitution au plus, pour tout le MPD. Une Period parcourue en compte un ; une
/// adresse, un de plus par tranche de [`COST_BYTES`] octets, sondée ou gardée une fois de plus : la
/// mémoire des segments trouvés (environ 100 Mo au pire) est donc bornée aussi.
pub(super) const PROBE_BUDGET: u64 = 100_000;
const COST_BYTES: usize = 512;

/// Horloge du contrôle d'un MPD dynamique.
pub trait DashClock: Send + Sync {
    fn now(&self) -> DateTime;
}

/// Horloge de la machine.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl DashClock for SystemClock {
    fn now(&self) -> DateTime {
        let ns = |d: std::time::Duration| i128::try_from(d.as_nanos()).unwrap_or(i128::MAX);
        let unix_ns = match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(d) => ns(d),
            Err(e) => -ns(e.duration()),
        };
        DateTime { unix_ns }
    }
}

/// Numéros disponibles à l'heure `now` de la Representation `rep` d'un direct en modèle à
/// `@duration` ou à timeline sans fin (vide : aucun) ; `None` pour tout autre MPD ou adressage, ou sans
/// `availabilityStartTime`.
#[must_use]
pub fn live_window(m: &DashModel, rep: RepRef, now: DateTime) -> Option<std::ops::Range<u64>> {
    let at = m.segments_at(&mut m.segmenter(), rep, Some(now)).ok()?;
    at.1.map(|w| w.numbers)
}

/// Motif des adresses de la Representation `rep`, celui de son `SegmentTemplate` : la séquence 0 est
/// son 1er segment.
///
/// # Errors
/// `dash-reconstruct-not-template`, `dash-reconstruct-variable-duration`,
/// `dash-reconstruct-no-pattern`, ou le constat d'un adressage incalculable.
#[allow(clippy::result_large_err)] // le message, rendu une fois par Representation
pub fn template_pattern(m: &DashModel, rep: RepRef) -> Result<UriPattern, Message> {
    let segs = m.segments(rep);
    let p = segs.and_then(|s| pattern_of(m, rep, &s));
    p.map_err(|f| situate(m, rep, &f))
}

/// Constat d'information sur la Representation `r`.
fn info(
    m: &DashModel,
    r: RepRef,
    def: &'static MsgDef,
    params: Vec<(&'static str, Param)>,
) -> Finding {
    Finding {
        pos: m.rep(r).pos.clone(),
        def,
        severity: Severity::Info,
        sub_family: sub::LIVE,
        params,
    }
}

fn pattern_of(m: &DashModel, r: RepRef, segs: &DashSegments) -> Result<UriPattern, Finding> {
    let other = |addressing: &str| {
        let params = vec![("addressing", Param::Text(addressing.to_owned()))];
        Err(info(m, r, &DASH_RECONSTRUCT_NOT_TEMPLATE, params))
    };
    let timeline = match segs.kind() {
        AddressingKind::List => return other("SegmentList"),
        AddressingKind::Base if segs.base().is_some() => return other("SegmentBase"),
        AddressingKind::Base => return other("BaseURL"),
        AddressingKind::TemplateTimeline => true,
        AddressingKind::TemplateNumber => false,
    };
    let none = || info(m, r, &DASH_RECONSTRUCT_NO_PATTERN, Vec::new());
    let shape = segs.inner().uri_shape().ok_or_else(none)?;
    let step = match segs.inner().constant_duration() {
        _ if !shape.time => 1,
        Some(d) => d,
        None if timeline => {
            let def = &DASH_RECONSTRUCT_VARIABLE_DURATION;
            return Err(info(m, r, def, Vec::new()));
        }
        None => return Err(none()),
    };
    let first = segs.inner().first_value(shape.time).ok_or_else(none)?;
    let p = UriPattern {
        prefix: shape.prefix,
        width: shape.width,
        suffix: shape.suffix,
        offset: i64::try_from(first).map_err(|_| none())?,
        step,
    };
    // Le motif doit rendre l'adresse du MPD ; une adresse refusée (fichier local) ne le fait pas,
    // même s'il n'y a aucun segment à comparer.
    let made = Url::parse(&p.name(first)).map_err(|_| none())?;
    let same = |uri: &Url| *uri == made;
    if !same(&m.confine(made.clone())) || segs.get(0).is_some_and(|s| !same(&s.uri)) {
        return Err(none());
    }
    Ok(p)
}

/// Ce que la phase 1 n'a pas pu finir, en Representations.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Cuts {
    /// [`PROBE_BUDGET`] épuisé.
    pub(super) budget: u64,
    /// [`RECONSTRUCT_MAX`] segments examinés d'un côté sans en voir la fin.
    pub(super) side: u64,
    /// Table pleine ([`MAX_SEGMENTS`]).
    pub(super) table: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Before,
    After,
}

/// Phase 1 (voir le module).
pub(super) struct Phase1<'a, 's> {
    m: &'a DashModel,
    sg: Segmenter<'a>,
    now: DateTime,
    resolver: &'a Arc<dyn Resolver>,
    cancel: &'a AtomicBool,
    capped: &'s mut Capped<RepRef>,
    sink: &'s mut dyn FnMut(ControlEvent),
    prober: Option<Prober<'a>>,
    budget: u64,
    cuts: &'s mut Cuts,
    /// La variante en cours manque de budget.
    cut: bool,
    /// Un de ses côtés a [`RECONSTRUCT_MAX`] segments examinés.
    wide: bool,
    /// Place qui reste dans sa table, et si elle a manqué.
    left: u64,
    full: bool,
    /// Representations dont l'absence de motif est dite.
    told: HashSet<RepRef>,
    /// Segments trouvés après une Representation, partagés par les variantes qui y finissent.
    ends: HashMap<RepRef, Option<Vec<SegmentPlan>>>,
}

impl<'a, 's> Phase1<'a, 's> {
    pub(super) fn new(
        (m, now): (&'a DashModel, DateTime),
        resolver: &'a Arc<dyn Resolver>,
        cancel: &'a AtomicBool,
        (capped, cuts): (&'s mut Capped<RepRef>, &'s mut Cuts),
        sink: &'s mut dyn FnMut(ControlEvent),
    ) -> Phase1<'a, 's> {
        Phase1 {
            m,
            sg: m.segmenter(),
            now,
            resolver,
            cancel,
            capped,
            sink,
            prober: None,
            budget: PROBE_BUDGET,
            cuts,
            cut: false,
            wide: false,
            left: 0,
            full: false,
            told: HashSet::new(),
            ends: HashMap::new(),
        }
    }

    fn check(&self) -> Option<()> {
        (!self.cancel.load(Ordering::SeqCst)).then_some(())
    }

    fn tell(&mut self, r: RepRef, f: &Finding) {
        if self.capped.admit(r, f.def.id, f.severity) {
            (self.sink)(ControlEvent::Message(situate(self.m, r, f)));
        }
    }

    /// Fenêtres dites, puis segments cherchés si `reconstruct` ; `only` : cette variante seule. La
    /// progression rendue est celle de la phase. `None` : annulé.
    pub(super) fn run(&mut self, only: Option<u32>, reconstruct: bool) -> Option<()> {
        let m = self.m;
        let kept = only.map(|v| m.variant_reps.get(v as usize).copied());
        let others = m.rendition_reps.iter().chain(&m.other_reps);
        // Representations vidéo qui ont des segments, et leur nombre (un fichier : au moins un).
        let mut described = HashMap::new();
        let videos = m.variant_reps.iter().map(|r| (true, r));
        for (video, &r) in videos.chain(others.map(|r| (false, r))) {
            self.check()?;
            // Adressage incalculable : déjà signalé à l'ouverture.
            let Ok((segs, window)) = m.segments_at(&mut self.sg, r, Some(self.now)) else {
                continue;
            };
            if video && (segs.kind() == AddressingKind::Base || !segs.is_empty()) {
                described.insert(r, segs.len().max(1));
            }
            if kept.is_none_or(|k| k == Some(r)) {
                self.tell_window(r, &segs, window);
            }
        }
        if !reconstruct {
            return Some(());
        }
        let periods = || described.keys().map(|r| r.period);
        let (Some(first), Some(last)) = (periods().min(), periods().max()) else {
            return Some(());
        };
        let count = m.variant_reps.len();
        for (n, &r) in (0u32..).zip(&m.variant_reps) {
            self.check()?;
            if only.is_none_or(|o| o == n) {
                self.variant(n, r, &described, (first, last))?;
            }
            (self.sink)(ControlEvent::Progress(fraction(n as usize + 1, count)));
        }
        Some(())
    }

    fn tell_window(&mut self, r: RepRef, segs: &DashSegments, window: Option<ma_dash::LiveWindow>) {
        if let Some(w) = window {
            self.tell(r, &w.finding);
            if w.capped {
                let limit = Param::UInt(MAX_SEGMENTS_PER_REPRESENTATION);
                let def = &DASH_SEGMENT_COUNT_CAPPED;
                let f = Finding {
                    severity: Severity::Warning,
                    sub_family: sub_family(def),
                    ..info(self.m, r, def, vec![("limit", limit)])
                };
                self.tell(r, &f);
            }
        } else if segs.inner().open_ended()
            || (segs.kind() == AddressingKind::TemplateNumber && segs.is_empty())
        {
            let now = ma_dash::format_datetime(self.now);
            let params = vec![
                ("now", Param::Text(now)),
                ("reason", Param::Text("undated".to_owned())),
            ];
            self.tell(r, &info(self.m, r, &DASH_LIVE_WINDOW_EMPTY, params));
        }
    }

    /// Cherche autour de la variante `n`, qui commence à `r` ; `first`, `last` : Period extrêmes qui
    /// ont des segments vidéo.
    fn variant(
        &mut self,
        n: u32,
        r: RepRef,
        described: &HashMap<RepRef, u64>,
        (first, last): (u32, u32),
    ) -> Option<()> {
        if self.budget == 0 {
            self.cuts.budget += 1;
            return Some(());
        }
        (self.cut, self.wide, self.full) = (false, false, false);
        let (chain, _) = representation_chain(self.m, r);
        self.spend(chain.len() as u64);
        let listed = chain.iter().filter_map(|c| described.get(&c.0)).sum();
        self.left = u64::from(MAX_SEGMENTS).saturating_sub(listed);
        let mut described = chain
            .iter()
            .map(|c| c.0)
            .filter(|r| described.contains_key(r));
        let start = described.next();
        let end = described.next_back().or(start);
        let before = match start.filter(|s| s.period == first) {
            Some(s) => self.side(s, Side::Before, self.left)?,
            None => None,
        };
        self.left -= before.as_ref().map_or(0, |b| b.len() as u64);
        let after = match end.filter(|e| e.period == last) {
            Some(e) => self.end(e)?,
            None => None,
        };
        self.cuts.budget += u64::from(self.cut);
        self.cuts.side += u64::from(self.wide);
        self.cuts.table += u64::from(self.full);
        if before.is_none() && after.is_none() {
            return Some(());
        }
        let result = Reconstructed {
            before: before.unwrap_or_default(),
            after: after.unwrap_or_default(),
            via: Discovery::Probe,
        };
        let params = vec![
            ("before", Param::UInt(result.before.len() as u64)),
            ("after", Param::UInt(result.after.len() as u64)),
        ];
        (self.sink)(ControlEvent::Reconstructed {
            variant: n,
            result: Arc::new(result),
        });
        self.tell(r, &info(self.m, r, &DASH_RECONSTRUCTED, params));
        Some(())
    }

    fn spend(&mut self, n: u64) {
        self.budget = self.budget.saturating_sub(n);
    }

    /// Segments après la Representation `r`, dans la place qui reste ; sondés une fois sans elle,
    /// une autre variante pouvant en avoir davantage. Chaque copie compte.
    #[allow(clippy::option_option)] // annulation, puis Representation sans motif
    fn end(&mut self, r: RepRef) -> Option<Option<Vec<SegmentPlan>>> {
        let left = usize::try_from(self.left).unwrap_or(usize::MAX);
        if let Some(known) = self.ends.get(&r) {
            let Some(all) = known else {
                return Some(None);
            };
            let cost = all.first().map_or(1, |p| cost(&p.uri));
            let room = usize::try_from(self.budget / cost).unwrap_or(usize::MAX);
            self.full |= left < all.len();
            self.cut |= room < all.len().min(left);
            let copy: Vec<_> = all.iter().take(room.min(left)).cloned().collect();
            self.spend(cost * copy.len() as u64);
            return Some(Some(copy));
        }
        if left == 0 {
            return self.side(r, Side::After, 0);
        }
        let mut found = self.side(r, Side::After, u64::MAX)?;
        self.ends.insert(r, found.clone());
        if let Some(all) = &mut found {
            self.full |= left < all.len();
            all.truncate(left);
        }
        Some(found)
    }

    /// Au plus `left` segments d'un côté de ceux du MPD de `r`, dans l'ordre du temps ; `None` : sans
    /// motif.
    #[allow(clippy::option_option)] // comme `end`
    fn side(&mut self, r: RepRef, side: Side, left: u64) -> Option<Option<Vec<SegmentPlan>>> {
        let m = self.m;
        let Ok((segs, _)) = m.segments_at(&mut self.sg, r, Some(self.now)) else {
            return Some(None);
        };
        let p = match pattern_of(m, r, &segs) {
            Ok(p) => p,
            Err(f) => {
                if self.told.insert(r) {
                    self.tell(r, &f);
                }
                return Some(None);
            }
        };
        let seq = match side {
            Side::Before => 0,
            Side::After => segs.len().saturating_sub(1),
        };
        let time = segs.inner().uses_time();
        let edge = segs.get(seq);
        let Some((edge, uri)) =
            edge.and_then(|s| Some((if time { s.time } else { s.number }?, s.uri)))
        else {
            return Some(None);
        };
        let (before, after) = segs.inner().room();
        let room = match side {
            Side::Before => before,
            Side::After => after,
        };
        let most = room.unwrap_or(u64::MAX).min(u64::from(RECONSTRUCT_MAX));
        let cost = cost(&uri);
        let steps = most.min(self.budget / cost).min(left);
        let away = |k: u64| {
            let d = k.checked_mul(p.step)?;
            match side {
                Side::Before => edge.checked_sub(d),
                Side::After => edge.checked_add(d),
            }
        };
        let numbers: Vec<u64> = (1..=steps).map_while(away).collect();
        let url = |n: u64| Url::parse(&p.name(n)).ok().map(|u| m.confine(u));
        let (resolver, cancel) = (self.resolver, self.cancel);
        let prober = self
            .prober
            .get_or_insert_with(|| Prober::new(resolver, cancel, &m.location));
        let (mut asked, mut absent) = (0usize, 0u32);
        let mut oracle = |batch: &[u64]| {
            asked += batch.len();
            let urls: Vec<_> = batch.iter().map(|&n| url(n)).collect();
            let present = prober.probe(&urls)?;
            for &here in &present {
                if absent < RECONSTRUCT_STOP_AFTER {
                    absent = if here { 0 } else { absent + 1 };
                }
            }
            Ok(present)
        };
        // Seule l'annulation est une erreur.
        let kept = walk(&numbers, u64::MAX, &mut oracle).ok()?;
        self.spend(cost * asked as u64);
        // Arrêté par une borne, pas par la fin des segments ni par celle des entiers.
        if absent < RECONSTRUCT_STOP_AFTER && numbers.len() as u64 == steps {
            if steps == left && steps < most {
                self.full = true;
            } else if steps < most {
                self.cut = true;
            } else if room.is_none_or(|r| r > most) {
                self.wide = true;
            }
        }
        let plan = |n: u64| {
            let k = n.abs_diff(edge) / p.step;
            let rank = match side {
                Side::Before => (1u64 << 32) - k,
                Side::After => seq + k,
            };
            Some(SegmentPlan {
                seq: (u64::from(r.period) << 32) | rank,
                uri: url(n)?,
                origin: SegmentOrigin::Reconstructed,
                declared_start: None,
                declared_duration: None,
                byterange: None,
                discontinuity: false,
                gap: false,
                key: None,
                init: None,
                dash: Some(DashSeg {
                    period: r.period,
                    number: (!time).then_some(n),
                    time: time.then_some(n),
                }),
            })
        };
        let mut found: Vec<_> = kept.into_iter().filter_map(plan).collect();
        if side == Side::Before {
            found.reverse();
        }
        Some(Some(found))
    }
}

/// Part de [`PROBE_BUDGET`] d'une adresse comme `uri`.
fn cost(uri: &Url) -> u64 {
    1 + (uri.as_str().len() / COST_BYTES) as u64
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use ma_dash::parse_datetime;
    use ma_io::{IoError, Source};
    use ma_trace::covers;

    use super::*;
    use crate::ott::dash::DashIndexes;
    use crate::ott::dash::variant::{
        Bounds, IndexSource, MAX_URI_BYTES, PlanError, RepPlan, bounded_plan, representation_plan,
    };
    use crate::ott::dash::{SidxIndex, SidxSegment};
    use crate::ott::{OttManifest, open_dash_manifest};
    use crate::{FsResolver, Location};

    /// Serveur qui a tous les segments ; adresses sondées.
    #[derive(Default)]
    struct Endless(Mutex<Vec<String>>);

    impl Resolver for Endless {
        fn open(&self, _: &Location) -> Result<Source, IoError> {
            Err(IoError::InvalidData("test"))
        }

        fn exists(&self, loc: &Location) -> Result<bool, IoError> {
            if let Location::Url(u) = loc {
                self.0.lock().unwrap().push(u.to_string());
            }
            Ok(true)
        }
    }

    fn endless(reps: &[(&str, u64)], budget: u64) -> (Vec<(u32, usize, usize)>, Cuts, Vec<String>) {
        endless_in("s", reps, budget)
    }

    /// Variantes `(id, startNumber)` d'une Period, segments dans `folder`, reconstituées avec `budget` : ce que chacune a
    /// trouvé avant et après, bornes atteintes, sondages.
    #[allow(clippy::format_collect)]
    fn endless_in(
        folder: &str,
        reps: &[(&str, u64)],
        budget: u64,
    ) -> (Vec<(u32, usize, usize)>, Cuts, Vec<String>) {
        let reps: String = reps
            .iter()
            .map(|(id, n)| {
                format!(
                    r#"<Representation id="{id}" bandwidth="1"><SegmentTemplate media="{folder}/$RepresentationID$-$Number$.m4s" startNumber="{n}"><SegmentTimeline><S t="0" d="1"/></SegmentTimeline></SegmentTemplate></Representation>"#
                )
            })
            .collect();
        let manifest = live(&reps);
        let now = parse_datetime("2026-01-01T00:01:00Z").unwrap();
        let (found, cuts, asked) = phase(manifest.dash().unwrap(), now, budget);
        let found = found
            .iter()
            .map(|(v, r)| (*v, r.before.len(), r.after.len()))
            .collect();
        (found, cuts, asked)
    }

    /// Direct d'une Period sans durée, de Representations vidéo `reps`.
    fn live(reps: &str) -> Arc<OttManifest> {
        let mpd = format!(
            r#"<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="dynamic" availabilityStartTime="2026-01-01T00:00:00Z" profiles="urn:mpeg:dash:profile:isoff-live:2011" minBufferTime="PT2S"><Period start="PT0S"><AdaptationSet contentType="video" mimeType="video/mp4">{reps}</AdaptationSet></Period></MPD>"#
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("manifest.mpd");
        std::fs::write(&path, mpd).unwrap();
        let files: Arc<dyn Resolver> = Arc::new(FsResolver);
        let url = Url::from_file_path(path).unwrap();
        open_dash_manifest(&Location::Url(url), &files, &AtomicBool::new(false)).unwrap()
    }

    type Found = Vec<(u32, Arc<Reconstructed>)>;

    fn phase(m: &DashModel, now: DateTime, budget: u64) -> (Found, Cuts, Vec<String>) {
        let no = AtomicBool::new(false);
        let server = Arc::new(Endless::default());
        let resolver: Arc<dyn Resolver> = server.clone();
        let (mut capped, mut cuts, mut found) = (Capped::new(), Cuts::default(), Vec::new());
        let mut sink = |e| {
            if let ControlEvent::Reconstructed { variant, result } = e {
                found.push((variant, result));
            }
        };
        let bounds = (&mut capped, &mut cuts);
        let mut phase = Phase1::new((m, now), &resolver, &no, bounds, &mut sink);
        phase.budget = budget;
        phase.run(None, true).unwrap();
        drop(phase);
        let asked = std::mem::take(&mut *server.0.lock().unwrap());
        (found, cuts, asked)
    }

    /// Long direct (segments de 2 s, sans `timeShiftBufferDepth`) : ce que le serveur garde hors de
    /// la fenêtre ne fait pas refuser la table, bornée à [`MAX_SEGMENTS`] segments.
    #[covers("DASH.RECON.01")]
    #[test]
    fn a_full_window_still_opens() {
        let rep = r#"<Representation id="a" bandwidth="1"><SegmentTemplate media="$Number$.m4s" timescale="1" duration="2"/></Representation>"#;
        let manifest = live(rep);
        let m = manifest.dash().unwrap();
        for (now, added) in [
            // 199 995 segments, puis 200 000, puis 200 010 dont les 10 premiers hors de la table.
            ("2026-01-05T15:06:30Z", (0, 5)),
            ("2026-01-05T15:06:40Z", (0, 0)),
            ("2026-01-05T15:07:00Z", (0, 0)),
        ] {
            let now = parse_datetime(now).unwrap();
            let (found, cuts, asked) = phase(m, now, PROBE_BUDGET);
            let extra = found.first().map(|f| Arc::clone(&f.1));
            let ws = Arc::new(ma_store::Workspace::temporary().unwrap());
            let indexes = DashIndexes::default();
            assert_eq!(indexes.live_time(&At(now)), now);
            let files = indexes.whole_files(&ws).unwrap();
            let resolver: Arc<dyn Resolver> = Arc::new(FsResolver);
            let source = IndexSource {
                indexes: &indexes,
                files: &files,
                resolver: &resolver,
            };
            let (chain, _) = representation_chain(m, m.variant_reps[0]);
            let no = AtomicBool::new(false);
            let plan = representation_plan(m, &chain, source, extra.as_deref(), &no);
            let Ok(plan) = plan else {
                let n = extra.map_or(0, |r| r.len());
                panic!("table refusée, {n} segments reconstitués");
            };
            assert_eq!(plan.segments.len(), MAX_SEGMENTS as usize);
            let counts = extra.map_or((0, 0), |r| (r.before.len(), r.after.len()));
            assert_eq!(counts, added);
            // La place manque, pas les segments : dit. Aucun sondage pour rien.
            assert_eq!(cuts.table, 1);
            assert_eq!(asked.is_empty(), added.1 == 0);
        }
    }

    /// Table de la 1re variante de `m` dans `bounds`, avec 5 reconstitués avant (`b0` à `b4`) et 5
    /// après (`a0` à `a4`), d'URI de même longueur que celles du MPD.
    fn table(m: &DashModel, indexes: &DashIndexes, bounds: Bounds) -> Result<RepPlan, PlanError> {
        let plans = |side: char| {
            (0..5u64)
                .map(|k| SegmentPlan {
                    seq: k,
                    uri: m.location.join(&format!("{side}{k}.m4s")).unwrap(),
                    origin: SegmentOrigin::Reconstructed,
                    declared_start: None,
                    declared_duration: None,
                    byterange: None,
                    discontinuity: false,
                    gap: false,
                    key: None,
                    init: None,
                    dash: None,
                })
                .collect()
        };
        let extra = Reconstructed {
            before: plans('b'),
            after: plans('a'),
            via: Discovery::Probe,
        };
        let ws = Arc::new(ma_store::Workspace::temporary().unwrap());
        let files = indexes.whole_files(&ws).unwrap();
        let resolver: Arc<dyn Resolver> = Arc::new(FsResolver);
        let source = IndexSource {
            indexes,
            files: &files,
            resolver: &resolver,
        };
        let (chain, _) = representation_chain(m, m.variant_reps[0]);
        bounded_plan(
            m,
            &chain,
            source,
            Some(&extra),
            &AtomicBool::new(false),
            bounds,
        )
    }

    /// Reconstitués gardés par `plan`, dans l'ordre, et constat de la coupe (gardés, écartés).
    fn cut(plan: Result<RepPlan, PlanError>) -> (Vec<String>, Vec<(Param, Param)>) {
        let plan = plan.unwrap_or_else(|e| panic!("table refusée : {e:?}"));
        let kept = plan
            .segments
            .iter()
            .filter(|s| s.origin == SegmentOrigin::Reconstructed)
            .map(|s| s.uri.path().rsplit('/').next().unwrap().to_owned())
            .collect::<Vec<_>>();
        assert_eq!(
            plan.before,
            kept.iter().filter(|k| k.starts_with('b')).count()
        );
        let said = plan
            .messages
            .iter()
            .filter(|m| m.id == "dash-reconstructed-cut");
        let param = |m: &Message, name| {
            let p = m.params.iter().find(|(k, _)| *k == name);
            p.unwrap().1.clone()
        };
        let said = said
            .map(|m| {
                assert_eq!((m.severity, m.sub_family), (Severity::Info, "Live"));
                (param(m, "kept"), param(m, "left_out"))
            })
            .collect();
        (kept, said)
    }

    /// Timeline de 4 segments, `s0.m4s` à `s3.m4s`.
    const FOUR: &str = r#"<Representation id="a" bandwidth="1"><SegmentTemplate media="s$Number$.m4s" startNumber="0"><SegmentTimeline><S t="0" d="1" r="3"/></SegmentTimeline></SegmentTemplate></Representation>"#;

    /// Octets d'URI atteints : les reconstitués les plus proches restent, la coupe est dite.
    #[covers("DASH.RECON.01")]
    #[test]
    fn uri_bytes_cut_the_reconstructed_only() {
        let manifest = live(FOUR);
        let m = manifest.dash().unwrap();
        let one = m.location.join("s0.m4s").unwrap().as_str().len();
        let bounds = |uris: usize| Bounds {
            segments: 100,
            uri_bytes: uris * one + one / 2,
        };
        let (kept, said) = cut(table(m, &DashIndexes::default(), bounds(7)));
        assert_eq!(kept, ["b3.m4s", "b4.m4s", "a0.m4s"]);
        assert_eq!(said, [(Param::UInt(3), Param::UInt(7))]);
    }

    /// `SegmentBase` puis modèle : le `sidx`, inconnu de la phase 1, a pris la place.
    #[covers("DASH.RECON.01")]
    #[test]
    fn a_mixed_chain_cuts_the_reconstructed_only() {
        let base = r#"<Representation id="a" bandwidth="1"><BaseURL>v.mp4</BaseURL><SegmentBase timescale="1" indexRange="100-199"/></Representation>"#;
        let manifest = live(&format!(
            r#"{base}</AdaptationSet></Period><Period start="PT10S"><AdaptationSet contentType="video" mimeType="video/mp4">{FOUR}"#
        ));
        let m = manifest.dash().unwrap();
        let indexes = DashIndexes::default();
        let segments = (0..10u64)
            .map(|k| SidxSegment {
                range: ma_dash::ByteRange {
                    start: 200 + 10 * k,
                    end_incl: 209 + 10 * k,
                },
                start: k,
                duration: 1,
                starts_with_sap: true,
                sap_type: 1,
            })
            .collect();
        let index = Arc::new(SidxIndex {
            init: None,
            timescale: 1,
            earliest_pt: 0,
            segments,
            empty_children: 0,
        });
        indexes.insert(m.variant_reps[0], index);
        let bounds = |segments| Bounds {
            segments,
            uri_bytes: MAX_URI_BYTES,
        };
        let (kept, said) = cut(table(m, &indexes, bounds(17)));
        assert_eq!(kept, ["b3.m4s", "b4.m4s", "a0.m4s"]);
        assert_eq!(said, [(Param::UInt(3), Param::UInt(7))]);
    }

    /// Tout tient : rien à dire. Trop de segments dans le MPD : la table reste refusée.
    #[covers("DASH.RECON.01")]
    #[test]
    fn only_the_mpd_can_refuse_the_table() {
        let manifest = live(FOUR);
        let m = manifest.dash().unwrap();
        let bounds = |segments| Bounds {
            segments,
            uri_bytes: MAX_URI_BYTES,
        };
        let indexes = DashIndexes::default();
        let (kept, said) = cut(table(m, &indexes, bounds(14)));
        assert_eq!((kept.len(), said.len()), (10, 0));
        let refused = table(m, &indexes, bounds(3));
        assert!(matches!(refused, Err(PlanError::Refused(_))));
    }

    struct At(DateTime);

    impl DashClock for At {
        fn now(&self) -> DateTime {
            self.0
        }
    }

    /// Budget de tout le MPD : la 1re variante le partage entre ses deux côtés, les suivantes
    /// n'en ont plus, et chacune est comptée.
    #[covers("DASH.RECON.01")]
    #[test]
    fn budget_is_shared_by_the_whole_mpd() {
        let (found, cuts, asked) = endless(&[("a", 6), ("b", 6), ("c", 6)], 20);
        // Une Period parcourue, 6 numéros avant (0 à 5), le reste après.
        assert_eq!(found, [(0, 6, 13)]);
        assert_eq!(asked.len(), 19);
        let budget = Cuts {
            budget: 3,
            ..Cuts::default()
        };
        assert_eq!(cuts, budget);
    }

    /// Adresses longues : elles pèsent davantage.
    #[covers("DASH.RECON.01")]
    #[test]
    fn long_addresses_cost_more() {
        let dir = "x".repeat(COST_BYTES * 3);
        let (found, cuts, asked) = endless_in(&dir, &[("a", 0)], 41);
        assert_eq!(found, [(0, 0, 10)]);
        assert_eq!((asked.len(), cuts.budget), (10, 1));
    }

    #[covers("DASH.RECON.01")]
    #[test]
    fn each_side_is_bounded_and_said() {
        let max = RECONSTRUCT_MAX as usize;
        let (found, cuts, asked) = endless(&[("a", 100_000)], PROBE_BUDGET);
        assert_eq!(found, [(0, max, max)]);
        assert_eq!(asked.len(), 2 * max);
        // Une Representation, quel que soit le nombre de ses côtés.
        let side = Cuts {
            side: 1,
            ..Cuts::default()
        };
        assert_eq!(cuts, side);
        // Fin des entiers : rien de plus à chercher, aucune borne à dire.
        let (found, cuts, _) = endless(&[("a", 5)], PROBE_BUDGET);
        assert_eq!((found[0].1, cuts.side), (5, 1));
    }
}
