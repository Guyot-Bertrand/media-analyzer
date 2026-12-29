//! Têtes de segments et inits : faits gardés par Representation vidéo, et ce qu'ils disent
//! (`DASH.CHECK.06`, `.07`, `.08`, `.10`, `DASH.ENC.01`).
//!
//! - **Groupe** : les Representations vidéo d'un `AdaptationSet` d'une Period dont les segments se
//!   calculent (hors `WebM`). Rien n'est comparé d'un groupe à l'autre.
//! - **Base** ([`First`]) : la 1re du groupe, dans l'ordre du MPD, qui a au moins un début, déclaré
//!   pour les comparaisons déclarées, mesuré pour les autres. Elle n'est retenue que lorsque celles
//!   qui la précèdent sont closes : l'ordre des réponses n'y change rien.
//! - **Alignement** : instants déclarés (modèle, timeline) comparés avant toute requête, ceux des
//!   `sidx` et des têtes dès que la Representation et sa base sont lues. Un segment absent de la
//!   base est placé par ses voisins ([`Starts::fill_gaps`]).
//! - **Chiffré** : seuls l'init et les en-têtes de boîtes sont lus ; un TS protégé n'est pas jugé
//!   au-delà de ses horodatages.
//! - **Mémoire** : un début par segment ([`Starts`]), jusqu'à la fin de son groupe ; aucun octet lu.

use std::collections::BTreeMap;
use std::sync::Arc;

use ma_core::{Codec, MsgDef, Param, Severity};
use ma_dash::messages::DASH_BITSTREAM_SWITCHING_INCOMPATIBLE;
use ma_dash::{Finding, sub};
use url::Url;

use super::align::{Shift, Shifts, Start, Starts, declared_offset, measured_offset};
use super::declared::{self, Seen};
use super::head::{Head, Init};
use super::{Container, DashSegments, NS, Run, locate};
use crate::messages::{DASH_INIT_UNREADABLE, DASH_SEGMENT_MISALIGNED, DASH_SEGMENT_NOT_SAP};
use crate::ott::control::ticks_ms;
use crate::ott::head_probe::{InitDecl, ts_diff};
use crate::ott::{ControlEvent, InitInfo, shown_url};

/// Tolérance (ticks à 90 kHz) sans réglage ni durée d'image : 20 ms
/// ([`crate::ott::DEFAULT_ALIGN_TOLERANCE_MS`]).
const DEFAULT_TOLERANCE: i64 = 1_800;

/// Nanosecondes en ticks à 90 kHz.
pub(super) fn ns_to_90k(ns: i128) -> Option<i64> {
    i64::try_from((ns * 90_000).div_euclid(i128::from(NS))).ok()
}

/// Débuts déclarés des segments de `s`.
pub(super) fn declared_start(s: &DashSegments, rank: u64) -> Start {
    Start {
        declared: s.declared_start(rank).and_then(|t| ns_to_90k(t.into())),
        measured: None,
    }
}

/// Faits des têtes d'une Representation vidéo en cours de lecture.
pub(super) struct Facts {
    pub(super) starts: Starts,
    /// `presentationTimeOffset` à 90 kHz.
    pub(super) offset: i64,
    /// Type de point d'accès annoncé ; `first_only` : pour le 1er segment seulement.
    sap: Option<u8>,
    first_only: bool,
    /// Segments qui n'y répondent pas : le 1er et son type, et leur nombre.
    wrong: Option<(usize, u8)>,
    wrong_count: u64,
    /// De la tête de plus petit rang qui les montre.
    container: Option<(usize, Container)>,
    own_init: Option<(usize, Arc<InitInfo>)>,
    seen: Option<(usize, Seen)>,
    frame: Option<(usize, (u32, u32))>,
    /// Une tête au moins n'a pas montré sa 1re image.
    cut: bool,
}

impl Facts {
    /// Point d'accès annoncé pour le segment `rank`.
    pub(super) fn wants_sap(&self, rank: usize) -> bool {
        self.sap.is_some() && (rank == 0 || !self.first_only)
    }
}

/// Garde `v` si son rang est plus petit que celui déjà vu.
fn keep_first<T>(slot: &mut Option<(usize, T)>, rank: usize, v: Option<T>) {
    if let Some(v) = v
        && slot.as_ref().is_none_or(|(r, _)| rank < *r)
    {
        *slot = Some((rank, v));
    }
}

impl From<&InitDecl> for Seen {
    fn from(d: &InitDecl) -> Seen {
        Seen {
            codec: Some(d.codec),
            profile_level: d.profile_level,
            resolution: d.resolution,
            sar: d.sar,
        }
    }
}

/// 1re Representation d'un groupe qui a des débuts utiles, cherchée dans l'ordre du groupe.
#[derive(Default)]
struct First {
    /// Rang du 1er membre pas encore écarté.
    next: usize,
    found: Option<(usize, Arc<Starts>)>,
}

impl First {
    /// Avance parmi `members` clos (`closed`), jusqu'au 1er qui satisfait `useful`.
    fn advance(
        &mut self,
        members: &[usize],
        closed: &BTreeMap<usize, Arc<Starts>>,
        useful: impl Fn(&Start) -> bool,
    ) {
        while self.found.is_none()
            && let Some((t, s)) = members.get(self.next).and_then(|t| closed.get_key_value(t))
        {
            if s.all.iter().any(&useful) {
                self.found = Some((*t, Arc::clone(s)));
            }
            self.next += 1;
        }
    }
}

/// Representations vidéo comparées entre elles.
pub(super) struct Group {
    pub(super) set: (u32, u32),
    /// Cibles, dans l'ordre du MPD (celui de leurs rangs).
    pub(super) members: Vec<usize>,
    /// Cibles closes.
    done: usize,
    declared: First,
    measured: First,
    /// Débuts des cibles closes qui attendent la base ; comptés dans `Run::max_probes`.
    pub(super) waiting: BTreeMap<usize, Arc<Starts>>,
    /// Codecs et profils distincts des inits, avec leur 1re cible.
    profiles: Vec<(Codec, Option<u8>, usize, String)>,
}

impl Group {
    pub(super) fn new(set: (u32, u32)) -> Group {
        Group {
            set,
            members: Vec::new(),
            done: 0,
            declared: First::default(),
            measured: First::default(),
            waiting: BTreeMap::new(),
            profiles: Vec::new(),
        }
    }
}

impl Run<'_> {
    fn is_protected(&self, t: usize) -> bool {
        let r = self.targets[t].r;
        !(self.m.set(r).content_protection.is_empty()
            && self.m.rep(r).content_protection.is_empty())
    }

    /// Faits vides de la cible vidéo `t`.
    pub(super) fn facts(&self, t: usize, segs: &DashSegments, starts: Starts) -> Facts {
        let a = self.m.set(self.targets[t].r);
        let start = self.m.rep(self.targets[t].r).start_with_sap;
        let (sap, first_only) = if self.targets[t].base.is_none() {
            (start, false)
        } else if a.subsegment_starts_with_sap.is_some() {
            (a.subsegment_starts_with_sap, false)
        } else {
            (start, true)
        };
        let (offset, scale) = segs.presentation_offset();
        let offset = u128::from(offset) * 90_000 / u128::from(scale.max(1));
        Facts {
            starts,
            // Modulo 2^33, comme les horodatages.
            offset: i64::try_from(offset % (1 << 33)).unwrap_or(0),
            sap: sap.filter(|s| (1..=3).contains(s)),
            first_only,
            wrong: None,
            wrong_count: 0,
            container: None,
            own_init: None,
            seen: None,
            frame: None,
            cut: false,
        }
    }

    /// Tête `h` du segment `rank` de `t`.
    pub(super) fn head_read(&mut self, t: usize, rank: usize, h: Head) {
        let opaque = h.container == Some(Container::Mp2t) && self.is_protected(t);
        let Some(facts) = self.live.get_mut(&t).and_then(|l| l.facts.as_mut()) else {
            return;
        };
        let p = &h.probe;
        let first_pts = p.first_pts.map(|pts| ts_diff(pts, facts.offset));
        if let Some(s) = facts.starts.all.get_mut(rank) {
            s.measured = first_pts;
        }
        facts.cut |= h.cut;
        facts.starts.frame = facts.starts.frame.or(p.frame_duration);
        keep_first(&mut facts.container, rank, h.container);
        keep_first(&mut facts.own_init, rank, h.own_init);
        if !opaque {
            keep_first(&mut facts.frame, rank, p.frame_exact);
            if h.container == Some(Container::Mp2t) {
                let seen = p.codec.map(|_| Seen {
                    codec: p.codec,
                    profile_level: p.profile_level,
                    resolution: p.resolution,
                    sar: p.sar,
                });
                keep_first(&mut facts.seen, rank, seen);
            }
            // Image chiffrée : sa boîte dit seulement si elle est un point d'accès.
            let sap = p
                .first_sap
                .or((p.first_is_rap == Some(false) && facts.sap != Some(3)).then_some(0));
            if let (Some(announced), Some(sap)) = (facts.sap, sap)
                && (sap == 0 || sap > announced)
                && facts.wants_sap(rank)
            {
                facts.wrong_count += 1;
                keep_first(&mut facts.wrong, rank, Some(sap));
            }
        }
        if let (Some(variant), Some(_)) = (self.targets[t].variant, first_pts) {
            let period = u64::from(self.targets[t].r.period);
            (self.sink)(ControlEvent::Alignment {
                seq: (period << 32) | rank as u64,
                variant,
                first_pts,
                frame_duration: p.frame_duration,
            });
        }
    }

    /// Init lu de `t` à `url` : protection, valeurs déclarées, ou illisible (`dash-init-unreadable`)
    /// si le MPD le déclare et ne le dit pas chiffré.
    pub(super) fn init_read(&mut self, t: usize, i: Init, url: &Url) {
        if i.unreadable && self.init_in_clear(t) {
            let kind = (&DASH_INIT_UNREADABLE, Severity::Error, sub::REACHABILITY);
            let uri = ("uri", Param::Text(shown_url(url)));
            self.faults(t, [(kind, vec![uri])]);
        }
        self.cut_inits += u64::from(i.cut);
        self.targets[t].no_range = i.unranged;
        let Some(movie) = i.movie else { return };
        self.judge_protection(t, &movie);
        if self.targets[t].variant.is_some()
            && let Some(info) = InitInfo::of(movie)
        {
            self.judge_init(t, &info);
            self.targets[t].init = Some(Arc::new(info));
        }
    }

    /// Vrai si le MPD déclare l'init de `t`, sans dire ses segments chiffrés entiers.
    fn init_in_clear(&mut self, t: usize) -> bool {
        let r = self.targets[t].r;
        let own = &self.m.rep(r).content_protection;
        let mut all = self.m.set(r).content_protection.iter().chain(own);
        !all.any(declared::is_sea) && self.segments(r).is_ok_and(|s| s.init().is_some())
    }

    fn judge_protection(&mut self, t: usize, movie: &ma_bmff::Movie) {
        let r = self.targets[t].r;
        let all = self.m.set(r).content_protection.iter();
        let all = all.chain(&self.m.rep(r).content_protection);
        let fault = declared::protection(all, movie);
        self.faults(t, fault);
    }

    fn judge_init(&mut self, t: usize, info: &InitInfo) {
        let Some(d) = info.declared() else { return };
        self.faults(
            t,
            declared::values(self.m.rep(self.targets[t].r), &(&d).into()),
        );
        if let Some(g) = self.targets[t].group {
            let profile = d.profile_level.map(|p| p.0);
            let known = &mut self.sets[g].profiles;
            match known.iter_mut().find(|p| (p.0, p.1) == (d.codec, profile)) {
                Some(p) if p.2 <= t => {}
                Some(p) => (p.2, p.3) = (t, d.name),
                None => known.push((d.codec, profile, t, d.name)),
            }
        }
    }

    fn faults(&mut self, t: usize, all: impl IntoIterator<Item = declared::Fault>) {
        for (kind, params) in all {
            let f = self.finding(t, None, kind, params);
            self.note(t, &f);
        }
    }

    /// Fin des têtes de `t` : ce qu'elles disent d'elle seule, puis son alignement.
    pub(super) fn heads_done(&mut self, t: usize, facts: Facts) -> Option<()> {
        let rep = self.m.rep(self.targets[t].r);
        self.cut_heads += u64::from(facts.cut);
        if let Some((_, c)) = facts.container {
            self.faults(t, declared::mime(rep.mime_type.as_deref(), c));
        }
        if let Some((_, i)) = &facts.own_init {
            self.judge_protection(t, i.movie());
            self.judge_init(t, i);
        }
        if let Some((_, s)) = &facts.seen {
            self.faults(t, declared::values(rep, s));
        }
        if let (Some(rate), Some((_, frame))) = (rep.frame_rate, facts.frame) {
            self.faults(t, declared::frame_rate(rate, frame));
        }
        if let (Some(announced), Some((rank, sap))) = (facts.sap, facts.wrong) {
            let params = vec![
                ("segment", Param::UInt(facts.starts.number(rank as u64))),
                ("declared", Param::UInt(u64::from(announced))),
                ("measured", Param::UInt(u64::from(sap))),
                ("count", Param::UInt(facts.wrong_count)),
            ];
            let kind = (&DASH_SEGMENT_NOT_SAP, Severity::Error, sub::ALIGNMENT);
            self.faults(t, [(kind, params)]);
        }
        self.close(t, facts.starts)
    }

    /// Variantes de `g`, dans l'ordre.
    pub(super) fn variants(&self, g: &Group) -> Vec<u32> {
        let of = |&t: &usize| self.targets[t].variant;
        g.members.iter().filter_map(of).collect()
    }

    /// Plus rien à lire de `t` : ses débuts sont comparés à ceux de la base, dès qu'elle est connue.
    /// Appelée une fois par cible vidéo.
    pub(super) fn close(&mut self, t: usize, starts: Starts) -> Option<()> {
        self.targets[t].init = None;
        let Some(g) = self.targets[t].group else {
            return Some(());
        };
        let group = &mut self.sets[g];
        group.waiting.insert(t, Arc::new(starts));
        group.done += 1;
        let done = group.done == group.members.len();
        let known = group.measured.found.is_some();
        let (members, waiting) = (&group.members, &group.waiting);
        group
            .declared
            .advance(members, waiting, |s| s.declared.is_some());
        group
            .measured
            .advance(members, waiting, |s| s.measured.is_some());
        let base = group.measured.found.as_ref().map(|f| f.0);
        if !known && let Some(b) = base {
            let placed = self.fill_base(g);
            if let Some(variant) = self.targets[b].variant {
                (self.sink)(ControlEvent::AlignmentBase { variant, placed });
            }
        }
        // Sans base mesurée à la fin, il reste les instants déclarés.
        if base.is_some() || done {
            for (t, s) in std::mem::take(&mut self.sets[g].waiting) {
                self.compare(g, t, &s)?;
            }
        }
        if done {
            self.sets[g].declared = First::default();
            self.sets[g].measured = First::default();
            self.judge_switching(g);
        }
        Some(())
    }

    /// Comble les trous de la base mesurée de `g`, tout juste retenue sur ses seuls débuts lus. Celle
    /// des débuts déclarés, et les cibles en attente, partagent les mêmes : aucune copie gardée. Rend les
    /// débuts déduits (Period et rang, début).
    fn fill_base(&mut self, g: usize) -> Vec<(u64, i64)> {
        let Some((b, mut starts)) = self.sets[g].measured.found.take() else {
            return Vec::new();
        };
        let tolerance = self.tolerance(starts.frame);
        let gap = |s: &Start| s.measured.is_none();
        let gaps: Vec<usize> = (0..starts.all.len())
            .filter(|&k| gap(&starts.all[k]))
            .collect();
        let period = u64::from(self.targets[b].r.period) << 32;
        let group = &mut self.sets[g];
        let waits = group.waiting.remove(&b).is_some();
        let declared = group.declared.found.take_if(|f| f.0 == b).is_some();
        Arc::make_mut(&mut starts).fill_gaps(tolerance);
        let start = |k: usize| Some((period | k as u64, starts.all[k].measured?));
        let placed = gaps.into_iter().filter_map(start).collect();
        if waits {
            group.waiting.insert(b, Arc::clone(&starts));
        }
        if declared {
            group.declared.found = Some((b, Arc::clone(&starts)));
        }
        group.measured.found = Some((b, starts));
        placed
    }

    /// Inits d'un `AdaptationSet` à `@bitstreamSwitching` : un même profil. Des `@codecs` déjà
    /// incompatibles ont été dits à l'ouverture.
    fn judge_switching(&mut self, g: usize) {
        let mut profiles = std::mem::take(&mut self.sets[g].profiles);
        let first = self.targets[self.sets[g].members[0]].r;
        let set = self.m.set(first);
        if set.bitstream_switching != Some(true)
            || profiles.len() < 2
            || ma_dash::mixed_profiles(set).is_some()
        {
            return;
        }
        profiles.sort_by_key(|p| p.2);
        let names: Vec<_> = profiles.into_iter().map(|p| p.3).collect();
        let def: &'static MsgDef = &DASH_BITSTREAM_SWITCHING_INCOMPATIBLE;
        let f = Finding {
            pos: set.pos.clone(),
            def,
            severity: Severity::Warning,
            sub_family: ma_dash::messages::sub_family(def),
            params: vec![("codecs", Param::Text(names.join(",")))],
        };
        if self.capped.admit(first, def.id, f.severity) {
            (self.sink)(ControlEvent::Message(locate(self.m, &f)));
        }
    }

    /// Tolérance d'un écart (ticks) : réglage, sinon demi-image `frame`, sinon 20 ms.
    fn tolerance(&self, frame: Option<i64>) -> i64 {
        if self.tolerance_ms > 0.0 {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "réglage en ms ; la conversion sature"
            )]
            return (self.tolerance_ms * 90.0).round() as i64;
        }
        frame.map_or(DEFAULT_TOLERANCE, |f| f / 2)
    }

    /// Durée d'image déclarée de `t`, sinon de `base`.
    fn declared_frame(&self, t: usize, base: usize) -> Option<i64> {
        [t, base].into_iter().find_map(|t| {
            let (n, m) = self.m.rep(self.targets[t].r).frame_rate?;
            (n > 0 && m > 0).then(|| i64::from(m) * 90_000 / i64::from(n))
        })
    }

    /// Débuts `s` de `t` contre ceux des bases de `g`.
    fn compare(&mut self, g: usize, t: usize, s: &Starts) -> Option<()> {
        let declared = self.sets[g].declared.found.clone();
        // Modèles et timelines : le plus souvent déjà comparés à la lecture du MPD.
        if let Some((d, ds)) = &declared
            && *d != t
            && self.targets[t].compared != Some(*d)
        {
            let pairs = s.all.iter().zip(&ds.all);
            self.offsets(t, *d, s, true, pairs.map(|(s, b)| declared_offset(s, b)))?;
        }
        let Some((base, base_starts)) = self.sets[g].measured.found.clone() else {
            return Some(());
        };
        if base == t {
            return Some(());
        }
        // Tolérance avec laquelle l'écart déclaré de chacune des deux a été jugé.
        let said = declared.map(|(d, ds)| {
            let tolerance = |t| self.tolerance(self.declared_frame(t, d));
            (tolerance(t), tolerance(base), ds)
        });
        let pairs = (0..).zip(s.all.iter().zip(&base_starts.all));
        let offsets = pairs.map(|(k, (s, b)): (usize, _)| {
            let known = said.as_ref().and_then(|(ts, tb, ds)| {
                let first = ds.all.get(k)?;
                let late = |s, t| declared_offset(s, first).is_some_and(|o| o.abs() > t);
                (late(s, *ts) || late(b, *tb)).then_some((*ts).max(*tb))
            });
            measured_offset(s, b, known)
        });
        let named = Starts {
            frame: s.frame.or(base_starts.frame),
            segs: s.segs.clone(),
            ..Starts::default()
        };
        self.offsets(t, base, &named, false, offsets)
    }

    /// Instants déclarés de `t` contre ceux de `base`, sans requête.
    pub(super) fn compare_declared(
        &mut self,
        t: usize,
        segs: &DashSegments,
        base: usize,
        base_segs: &DashSegments,
    ) -> Option<()> {
        if segs.same_timing(base_segs) {
            return Some(());
        }
        let s = Starts {
            segs: Some(segs.clone()),
            ..Starts::default()
        };
        let ranks = 0..segs.len().min(base_segs.len());
        let offsets =
            ranks.map(|k| declared_offset(&declared_start(segs, k), &declared_start(base_segs, k)));
        self.offsets(t, base, &s, true, offsets)
    }

    /// Écarts `offsets` des segments de `t` (dans l'ordre), dits au-delà de la tolérance.
    fn offsets(
        &mut self,
        t: usize,
        base: usize,
        s: &Starts,
        declared: bool,
        offsets: impl Iterator<Item = Option<i64>>,
    ) -> Option<()> {
        let frame = if declared {
            self.declared_frame(t, base)
        } else {
            s.frame
        };
        let tolerance = self.tolerance(frame);
        let mut shifts = Shifts::default();
        for (rank, offset) in (0u64..).zip(offsets) {
            self.check()?;
            let late = offset.filter(|o| o.abs() > tolerance);
            if let Some(shift) = shifts.push(rank, late) {
                self.misaligned(t, base, s, declared, shift);
            }
        }
        if let Some(shift) = shifts.end() {
            self.misaligned(t, base, s, declared, shift);
        }
        Some(())
    }

    fn misaligned(&mut self, t: usize, base: usize, s: &Starts, declared: bool, shift: Shift) {
        let a = self.m.set(self.targets[t].r);
        let announced = if self.targets[t].base.is_some() {
            a.subsegment_alignment
        } else {
            a.segment_alignment
        };
        let severity = if announced == Some(true) {
            Severity::Error
        } else {
            Severity::Warning
        };
        let base = self.targets[base].variant.unwrap_or(0);
        let params = vec![
            ("segment", Param::UInt(s.number(shift.rank))),
            (
                "offset_ms",
                Param::Text(format!("{:.1}", ticks_ms(shift.offset))),
            ),
            ("base", Param::UInt(u64::from(base))),
            ("declared", Param::Text(declared.to_string())),
            ("count", Param::UInt(shift.count)),
            ("steady", Param::Text(shift.steady.to_string())),
            (
                "worst_ms",
                Param::Text(format!("{:.1}", ticks_ms(shift.worst))),
            ),
        ];
        let kind = (&DASH_SEGMENT_MISALIGNED, severity, sub::ALIGNMENT);
        self.faults(t, [(kind, params)]);
    }
}
