//! Modèles que nourrissent les seuls octets de la vidéo : CPB déclaré ou estimé, DPB, VBV, et l'accord du
//! HRD avec les horodatages. Le T-STD, qui date aussi l'arrivée des paquets, est à part.
//!
//! Après une perte, rien ne se juge jusqu'à un point d'accès qui porte ses jeux de paramètres : un jeu perdu
//! ferait juger la suite avec les valeurs d'avant.

use std::sync::Arc;

use ma_buffer::messages::{self, MissingHrd, Reason};
use ma_buffer::wire::{Wire, open, seal, wire};
use ma_buffer::{
    Assumptions, Buf, Cpb, CpbParams, Dpb, DpbClock, DpbPicture, EstimatedCpb, HRD_UNITS, HrdAu,
    HrdTest, HrdTimes, MAX_WAITING, NoModel, OutputPicture, OutputRegularity, StampAgreement, Vbv,
    VbvIntervals, VbvParams, VbvPicture, output_ticks,
};
use ma_core::{
    Codec, MAX_START_WAIT, Marking, Message, PictureRefs, Rational, TICKS_PER_SECOND, UnjudgedWhy,
};
use ma_es::{BufferDecl, BufferPicture, BufferWalker, RefsWalker, StoredParam};
use ma_store::CurveId;

use super::out::{Channel, Event, Group, Kind, Out, Spot, Tap};
use super::params;
use crate::syntax::has_sets;

/// Écart au-delà duquel l'horloge du HRD se recale sur celle du flux : elles dérivent l'une de l'autre.
const DRIFT: i64 = TICKS_PER_SECOND / 1_000;

const VERSION: u32 = u32::from_le_bytes(*b"mod3");

/// Entrée de l'index à donner aux modèles.
#[derive(Debug, Clone, Copy)]
#[allow(clippy::struct_excessive_bools)] // faits indépendants
pub(super) struct Unit<'a> {
    pub at: Spot,
    pub bytes: &'a [u8],
    /// De combien `bytes` peut se tromper sur la taille d'origine, en octets.
    pub slack: u64,
    /// Son début est perdu : `bytes` est vide, et rien ici ne vient d'elle.
    pub start_lost: Option<UnjudgedWhy>,
    /// Ses octets ne sont pas là, ou pas tous.
    pub damaged: Option<Reason>,
    /// Des images manquent devant elle.
    pub broken: Option<Reason>,
    /// Une nouvelle base de temps commence, sans perte.
    pub rebased: bool,
    /// Jonction déclarée hors bande (discontinuité HLS, Period, init) : ce qui suit est un autre codage.
    /// Pas un `discontinuity_indicator` : il n'annonce qu'une base de temps, dont les données suivent les autres dans
    /// les mêmes buffers (H.222.0 §2.4.3.5).
    pub joined: bool,
    /// Avant le premier point d'accès.
    pub before: Option<UnjudgedWhy>,
    /// La première à juger.
    pub start: bool,
    pub rap: bool,
    pub last: bool,
    /// Instants de décodage et de présentation, sur l'axe ; `None` : inconnus.
    pub dts: Option<i64>,
    pub pts: Option<i64>,
    /// Ceux que son PES porte.
    pub carried: (bool, bool),
    /// Ce que la PMT en dit.
    pub managed: Option<params::Declared>,
}

/// Image codée d'une entrée, pour le T-STD.
#[derive(Debug, Clone, Copy)]
pub(super) struct Part {
    pub bytes: u32,
    pub header: u32,
    pub delay: Option<u16>,
    /// Entrée de son premier et de son dernier octets selon le HRD qui date ceux du T-STD, sur l'axe.
    pub arrival: Option<(i64, i64)>,
    /// Retrait nominal selon le HRD, sur l'axe.
    pub decode: Option<i64>,
}

/// Ce que l'entrée dit au T-STD ; `Err` : rien ne s'y lit, et pourquoi.
pub(super) type Digest = Result<(Arc<BufferDecl>, Vec<Part>), Reason>;

struct Test {
    params: CpbParams,
    model: Result<Cpb, NoModel>,
    /// Instant de l'axe − instant du modèle.
    anchor: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DpbSpec {
    size: u32,
    max_refs: u32,
    clock: DpbClock,
}

/// Images d'avant la première SEI de timing : on ne sait pas encore si le flux en a.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Early {
    idx: u32,
    seg: u32,
    axis: i64,
    count: u32,
}
wire!(Early {
    idx,
    seg,
    axis,
    count
});

/// Cadence fixe déclarée : tick, portée entre séquences, durée élémentaire.
type Fixed = (Rational, bool, u16);

#[allow(clippy::struct_excessive_bools)] // faits indépendants
pub(super) struct Models {
    codec: Codec,
    ts: bool,
    walker: BufferWalker,
    refs: Option<RefsWalker>,
    /// Les références ne se suivent plus, jusqu'au point d'accès suivant.
    refs_lost: bool,
    decl: Option<Arc<BufferDecl>>,
    /// Rien ne se juge, jusqu'à un point d'accès.
    waiting: Option<Reason>,
    /// Ce point d'accès doit porter ses jeux.
    need_sets: bool,
    /// Des jeux arrivent avec les images.
    in_band: bool,
    tests: Vec<Test>,
    /// Le flux a déclaré un HRD, une cadence fixe ; il porte des SEI de timing, ou des SEI illisibles.
    any_hrd: bool,
    any_fixed: bool,
    sei: bool,
    early: Option<Early>,
    stamps: StampAgreement,
    output: Option<(Fixed, OutputRegularity)>,
    sequence: u32,
    dpb: Option<(DpbSpec, Dpb)>,
    /// Le premier DPB est ouvert : le suivant commence au milieu du flux.
    dpb_opened: bool,
    vbv: Option<(VbvParams, Vbv)>,
    vbv_opened: bool,
    /// Images perdues ou absentes depuis la dernière donnée au VBV.
    vbv_joined: bool,
    intervals: VbvIntervals,
    estimated: Option<(Assumptions, EstimatedCpb)>,
    tap: Tap,
}

fn units(t: i64) -> i128 {
    i128::from(t) * HRD_UNITS
}

fn ticks(t: i128) -> i64 {
    i64::try_from(t.div_euclid(HRD_UNITS)).unwrap_or(i64::MAX)
}

impl Models {
    pub(super) fn new(codec: Codec, ts: bool, sets: &[StoredParam<'_>]) -> Models {
        Models {
            codec,
            ts,
            walker: BufferWalker::new(codec, sets),
            refs: RefsWalker::new(codec, sets),
            refs_lost: false,
            decl: None,
            waiting: Some(UnjudgedWhy::BeforeAccess.into()),
            need_sets: false,
            in_band: false,
            tests: Vec::new(),
            any_hrd: false,
            any_fixed: false,
            sei: false,
            early: None,
            stamps: StampAgreement::default(),
            output: None,
            sequence: 0,
            dpb: None,
            dpb_opened: false,
            vbv: None,
            vbv_opened: false,
            vbv_joined: ts,
            intervals: VbvIntervals::default(),
            estimated: None,
            tap: Tap::default(),
        }
    }

    pub(super) fn codec(&self) -> Codec {
        self.codec
    }

    pub(super) fn decl(&self) -> Option<&BufferDecl> {
        self.decl.as_deref()
    }

    /// Jeux de paramètres reçus hors des images, en Annexe B.
    pub(super) fn sets(&mut self, sets: &[u8]) {
        self.walker.sets(sets);
        if let Some(r) = &mut self.refs {
            r.sets(sets);
        }
    }

    /// Aucun contrôle de ce module ne juge l'image.
    pub(super) fn leave(&self, why: Reason, at: Spot, out: &mut Out) {
        let mut groups = vec![Group::Cpb, Group::Output];
        if self.ts {
            groups.push(Group::Stamps);
        } else if self.codec != Codec::Mpeg2 {
            groups.push(Group::Estimated);
        }
        groups.push(if self.codec == Codec::Mpeg2 {
            Group::Vbv
        } else {
            Group::Dpb
        });
        for g in groups {
            out.leave(g, why, at);
        }
    }

    /// Images perdues, abîmées ou illisibles à partir de `at`.
    fn lose(&mut self, why: Reason, at: Spot, out: &mut Out) {
        let model = match why {
            Reason::Why(why) => why,
            _ => UnjudgedWhy::Unreadable,
        };
        if self.waiting.is_none() {
            if self.sei {
                for t in &mut self.tests {
                    if let Ok(cpb) = &mut t.model {
                        cpb.skip(model, at.idx, &mut self.tap);
                        let anchor = t.anchor;
                        out.take(Channel::Cpb(t.params.test), &mut self.tap, at, |e| {
                            hrd_place(e, anchor, at)
                        });
                    }
                }
            }
            if let Some((_, dpb)) = &mut self.dpb {
                dpb.skip(model, at.idx, &mut self.tap);
                out.take(Channel::Dpb, &mut self.tap, at, |_| None);
            }
            if let Some((_, vbv)) = &mut self.vbv {
                vbv.skip(model, at.idx, at.axis, &mut self.tap);
                out.take(Channel::Vbv, &mut self.tap, at, |e| on_axis(e, at));
            }
            self.close_output(false, at, out);
        }
        self.intervals.restart();
        self.vbv_joined = true;
        self.stamps = StampAgreement::default();
        self.estimated = None;
        self.waiting = Some(why);
        self.need_sets = self.ts || self.in_band;
    }

    fn close_output(&mut self, at_end: bool, at: Spot, out: &mut Out) {
        if let Some((_, o)) = self.output.take() {
            o.finish(at_end, &mut self.tap);
            let anchor = self.lead().and_then(|i| self.tests[i].anchor);
            out.take(Channel::Output, &mut self.tap, at, |e| {
                hrd_place(e, anchor, at)
            });
        }
    }

    /// Test qui donne les instants : le premier HRD NAL, sinon VCL.
    fn lead(&self) -> Option<usize> {
        self.tests.iter().position(|t| t.model.is_ok())
    }

    /// CPB déclarés dont des images entrées attendent encore leur retrait.
    pub(super) fn pending(&self) -> Vec<CurveId> {
        let waits = |t: &&Test| t.model.as_ref().is_ok_and(|m| m.waiting() > 0);
        let curve = |t: &Test| Channel::Cpb(t.params.test).curve(Buf::Cpb);
        self.tests.iter().filter(waits).map(curve).collect()
    }

    /// Entrée suivante.
    pub(super) fn unit(&mut self, u: &Unit<'_>, out: &mut Out) -> Digest {
        let at = u.at;
        self.in_band |= !self.in_band && has_sets(self.codec, u.bytes);
        if let Some(why) = u.start_lost {
            // Avant le premier point d'accès, ou coupée par le début de la capture : rien n'a commencé.
            if u.before.is_none() && why != UnjudgedWhy::CaptureStart {
                self.lose(why.into(), at, out);
            }
            self.leave(why.into(), at, out);
            return Err(why.into());
        }
        if let Some(why) = u.before {
            self.absorb(u.bytes);
            self.leave(why.into(), at, out);
            return Err(why.into());
        }
        if let Some(why) = u.broken {
            self.lose(why, at, out);
        }
        // Rien ne suit une dernière image coupée : c'est la fin de la capture, pas un défaut.
        let edge = |why: Reason| {
            if u.last {
                UnjudgedWhy::StreamEdge.into()
            } else {
                why
            }
        };
        if let Some(why) = u.damaged {
            let why = edge(why);
            if !u.last {
                self.lose(why, at, out);
            }
            self.leave(why, at, out);
            return Err(why);
        }
        if let Some(why) = self.waiting {
            let sets = !self.need_sets || has_sets(self.codec, u.bytes);
            if !(u.start || (u.rap && sets)) {
                self.absorb(u.bytes);
                self.leave(why, at, out);
                return Err(why);
            }
            self.waiting = None;
            self.refs_lost = true;
        }
        if self.refs_lost && (u.rap || u.start) {
            self.refs_lost = false;
            if let Some(r) = &mut self.refs {
                r.restart();
            }
        }
        if u.joined {
            self.join(u.rap, at, out);
        }
        if u.rebased || u.joined {
            self.rebase(u.rap, at, out);
        }
        let entry = self.walker.next(u.bytes);
        let refs = self.refs.as_mut().map(|r| r.next(u.bytes));
        let Some(entry) = entry else {
            let why = edge(UnjudgedWhy::Unreadable.into());
            if !u.last {
                self.lose(why, at, out);
            }
            self.leave(why, at, out);
            return Err(why);
        };
        self.declare(&entry.decl, at, out);
        self.refs_lost |= matches!(refs, Some(Err(_)));
        let managed = u.managed.filter(|m| m.managed(self.codec));
        let managed = managed.and_then(|m| m.test(&entry.decl.facts));
        let mut parts = Vec::with_capacity(entry.pictures.len());
        for (n, p) in entry.pictures.iter().enumerate() {
            let refs = match &refs {
                None => None,
                Some(Ok(all)) => all.get(n).map(Ok),
                Some(Err(why)) => Some(Err(*why)),
            };
            let (lead, arrival) = self.hrd((u, n), p, managed, out);
            let anchor = self.lead().and_then(|i| self.tests[i].anchor);
            let decode = lead.ok().zip(anchor);
            self.agree(u, n, lead, refs, out);
            self.outputs(p, lead, refs, at, out);
            self.decoded(u, n, lead, refs, out);
            self.vbv(u, n, p, out);
            parts.push(Part {
                bytes: p.timing.nal_bytes,
                header: p.timing.header_bytes,
                delay: p.timing.vbv_delay,
                arrival,
                decode: decode.map(|(t, a)| a.saturating_add(ticks(t.nominal))),
            });
        }
        self.estimate(u, &entry.decl, out);
        Ok((entry.decl, parts))
    }

    /// Lit les seuls jeux de paramètres d'une image qui ne se juge pas.
    fn absorb(&mut self, bytes: &[u8]) {
        if !bytes.is_empty() {
            self.sets(bytes);
        }
    }

    /// Nouvelle base de temps, sans perte : les horodatages ne se comparent plus à ceux d'avant.
    fn rebase(&mut self, rap: bool, at: Spot, out: &mut Out) {
        self.stamps = StampAgreement::default();
        self.estimated = None;
        for t in &mut self.tests {
            t.anchor = None;
        }
        let timed = |d: &(DpbSpec, Dpb)| d.0.clock != DpbClock::Order;
        if self.dpb.as_ref().is_some_and(timed) {
            if rap {
                self.dpb = None;
            } else if let Some((_, dpb)) = &mut self.dpb {
                dpb.skip(UnjudgedWhy::ClockBreak, at.idx, &mut self.tap);
                out.take(Channel::Dpb, &mut self.tap, at, |_| None);
            }
        }
    }

    /// Un autre codage commence : ni ses délais ni son contenu ne suivent ceux d'avant. Chaque CPB finit, et
    /// repart vide ; sans point d'accès, il attend la mise en buffer suivante, et c'est dit.
    fn join(&mut self, rap: bool, at: Spot, out: &mut Out) {
        self.close_output(false, at, out);
        if self.sei {
            for t in &mut self.tests {
                let Ok(cpb) = &mut t.model else {
                    continue;
                };
                if rap {
                    let old = std::mem::replace(&mut t.model, Cpb::new(t.params));
                    if let Ok(old) = old {
                        old.finish(&mut self.tap);
                    }
                } else {
                    cpb.skip(UnjudgedWhy::ClockBreak, at.idx, &mut self.tap);
                }
                let anchor = t.anchor.take();
                out.take(Channel::Cpb(t.params.test), &mut self.tap, at, |e| {
                    hrd_place(e, anchor, at)
                });
            }
        }
        self.close_vbv(false, at, out);
        self.intervals.restart();
        self.vbv_joined = true;
    }

    /// Un modèle dont les paramètres changent finit, et un autre commence.
    fn declare(&mut self, decl: &Arc<BufferDecl>, at: Spot, out: &mut Out) {
        if self.decl.as_ref().is_some_and(|d| Arc::ptr_eq(d, decl)) {
            return;
        }
        self.decl = Some(Arc::clone(decl));
        self.any_hrd |= decl.hrd.is_some() || decl.hrd_unreadable;
        let wanted = params::cpbs(decl);
        if self.tests.iter().map(|t| &t.params).ne(wanted.iter()) {
            self.close_output(false, at, out);
            self.close_tests(at, out);
            self.stamps = StampAgreement::default();
            for params in wanted {
                out.open(Channel::Cpb(params.test), Kind::Cpb(params), self.codec);
                self.tests.push(Test {
                    params,
                    model: Cpb::new(params),
                    anchor: None,
                });
            }
        }
        let vbv = params::vbv(decl)
            .ok()
            .filter(|_| self.codec == Codec::Mpeg2);
        if self.vbv.as_ref().map(|v| v.0) != vbv {
            self.close_vbv(false, at, out);
        }
    }

    fn close_tests(&mut self, at: Spot, out: &mut Out) {
        for t in std::mem::take(&mut self.tests) {
            if let Ok(cpb) = t.model {
                cpb.finish(&mut self.tap);
                out.take(Channel::Cpb(t.params.test), &mut self.tap, at, |e| {
                    hrd_place(e, t.anchor, at)
                });
            }
        }
    }

    fn close_vbv(&mut self, at_end: bool, at: Spot, out: &mut Out) {
        if let Some((_, vbv)) = self.vbv.take() {
            vbv.finish(at_end, &mut self.tap);
            out.take(Channel::Vbv, &mut self.tap, at, |e| on_axis(e, at));
        }
    }

    /// CPB de chaque test. Rend les instants du premier, ou pourquoi il n'en a pas, et l'entrée
    /// des octets selon le test `managed`. `rank` : celui de l'image codée dans l'entrée.
    fn hrd(
        &mut self,
        (u, rank): (&Unit<'_>, usize),
        p: &BufferPicture,
        managed: Option<HrdTest>,
        out: &mut Out,
    ) -> (Result<HrdTimes, Reason>, Option<(i64, i64)>) {
        let at = u.at;
        let none = Err(UnjudgedWhy::NoSchedule.into());
        let Some(decl) = self.decl.clone() else {
            return (none, None);
        };
        if decl.hrd_unreadable {
            let why = UnjudgedWhy::Unreadable.into();
            out.leave(Group::Cpb, why, at);
            return (Err(why), None);
        }
        if self.tests.is_empty() {
            return (none, None);
        }
        let t = &p.timing;
        if !self.sei {
            if t.buffering.is_none() && t.cpb_removal_delay.is_none() && !t.unreadable {
                let e = self.early.get_or_insert(Early {
                    idx: at.idx,
                    seg: at.seg,
                    axis: at.axis,
                    count: 0,
                });
                e.count = e.count.saturating_add(1);
                return (Err(wait(e, at.axis).into()), None);
            }
            self.sei = true;
            self.release(at, out);
        }
        if decl.hrd.is_some_and(|h| h.decoding_units) {
            out.leave(Group::Cpb, UnjudgedWhy::DecodingUnit, at);
        }
        let au = HrdAu {
            decode_idx: at.idx,
            time: Some(at.axis),
            nal_bits: u64::from(t.nal_bytes) * 8,
            vcl_bits: u64::from(t.vcl_bytes) * 8,
            nal_slack: u.slack * 8,
            buffering: t.buffering.as_ref(),
            removal_delay: t.cpb_removal_delay,
            output_delay: t.dpb_output_delay,
            discardable: p.discardable,
            bla_without_rasl: p.bla_without_rasl,
        };
        let lead = self.lead();
        let waiting = |t: &Test| t.model.as_ref().map_or(0, Cpb::waiting);
        let full = self.tests.iter().map(waiting).sum::<usize>() >= MAX_WAITING;
        let (mut first, mut own) = (none, None);
        for (i, test) in self.tests.iter_mut().enumerate() {
            let cpb = match &mut test.model {
                Ok(cpb) => cpb,
                Err(why) => {
                    out.leave(Group::Cpb, *why, at);
                    if lead.is_none() {
                        first = Err((*why).into());
                    }
                    continue;
                }
            };
            if full {
                cpb.skip(UnjudgedWhy::Backlog, at.idx, &mut self.tap);
            }
            let times = if t.unreadable {
                cpb.skip(UnjudgedWhy::Unreadable, at.idx, &mut self.tap);
                None
            } else {
                cpb.push(&au, &mut self.tap)
            };
            let before = test.anchor;
            if let Some(times) = &times {
                let now = at.axis.saturating_sub(ticks(times.nominal));
                let far = |a: i64| a.abs_diff(now) > DRIFT.unsigned_abs();
                // L'instant de l'axe est celui de la première image de l'entrée : le second champ garde l'ancre.
                if times.restarted || before.is_none_or(|a| rank == 0 && far(a)) {
                    test.anchor = Some(now);
                }
                out.expect(Channel::Cpb(test.params.test), Buf::Cpb);
                out.judge(Group::Cpb);
            }
            let restarted = times.is_some_and(|t| t.restarted);
            let anchor = test.anchor;
            if Some(i) == lead {
                let said = self.tap.0.iter().rev().find_map(|e| match e {
                    Event::Unjudged(why, _) => Some(*why),
                    _ => None,
                });
                first = times.ok_or_else(|| said.unwrap_or(UnjudgedWhy::HrdDelay).into());
            }
            if managed == Some(test.params.test) {
                own = times.zip(anchor).map(|(t, a)| {
                    let on = |t| a.saturating_add(ticks(t));
                    (on(t.arrival.0), on(t.arrival.1))
                });
            }
            out.take(Channel::Cpb(test.params.test), &mut self.tap, at, |e| {
                // Au départ, les niveaux et les images d'avant sont encore dans l'ancienne origine.
                let old = restarted && !matches!(e, Event::Fault(_, idx, ..) if *idx == at.idx);
                hrd_place(e, if old { before } else { anchor }, at)
            });
        }
        (first, own)
    }

    /// La première SEI de timing est là : les images d'avant attendaient leur mise en buffer.
    fn release(&mut self, at: Spot, out: &mut Out) {
        if let Some(e) = self.early.take() {
            let why = wait(&e, at.axis);
            for idx in e.idx..e.idx.saturating_add(e.count) {
                let at = Spot {
                    idx,
                    seg: e.seg,
                    axis: e.axis,
                };
                out.leave(Group::Cpb, why, at);
            }
        }
    }

    fn agree(
        &mut self,
        u: &Unit<'_>,
        n: usize,
        lead: Result<HrdTimes, Reason>,
        refs: Option<Result<&PictureRefs, UnjudgedWhy>>,
        out: &mut Out,
    ) {
        // Les horodatages d'un PES visent sa première image.
        if !self.ts || n > 0 || self.tests.is_empty() {
            return;
        }
        let times = match lead {
            Ok(times) => times,
            Err(why) => return out.leave(Group::Stamps, why, u.at),
        };
        let shown = !matches!(refs, Some(Ok(r)) if !r.shown);
        let dts = u.dts.filter(|_| u.carried.0);
        let pts = u.pts.filter(|_| u.carried.1 && shown);
        if dts.or(pts).is_none() {
            return;
        }
        out.open(Channel::Stamps, Kind::Stamps, self.codec);
        self.stamps.push(&times, u.at.idx, dts, pts, &mut self.tap);
        out.judge(Group::Stamps);
        out.take(Channel::Stamps, &mut self.tap, u.at, |_| None);
    }

    fn outputs(
        &mut self,
        p: &BufferPicture,
        lead: Result<HrdTimes, Reason>,
        refs: Option<Result<&PictureRefs, UnjudgedWhy>>,
        at: Spot,
        out: &mut Out,
    ) {
        let Some(decl) = self.decl.clone() else {
            return;
        };
        let fixed = decl
            .fixed
            .zip(decl.tick)
            .map(|(f, tick)| (tick, f.across, f.elemental));
        let fixed = fixed.filter(|_| !self.tests.is_empty());
        self.any_fixed |= fixed.is_some();
        if self.output.as_ref().is_some_and(|o| Some(o.0) != fixed) {
            self.close_output(false, at, out);
        }
        let Some((tick, across, elemental)) = fixed else {
            return;
        };
        let (times, refs) = match (lead, refs) {
            (Ok(times), Some(Ok(refs))) => (times, refs),
            (Err(why), _) => return out.leave(Group::Output, why, at),
            (_, Some(Err(why))) => {
                self.close_output(false, at, out);
                return out.leave(Group::Output, why, at);
            }
            (_, None) => return,
        };
        let drops_prior = match refs.marking {
            Marking::Idr {
                no_output_of_prior, ..
            }
            | Marking::Irap { no_output_of_prior } => {
                self.sequence = self.sequence.wrapping_add(1);
                no_output_of_prior
            }
            _ => false,
        };
        out.open(Channel::Output, Kind::Output, self.codec);
        let (_, o) = self.output.get_or_insert_with(|| {
            let fixed = (tick, across, elemental);
            (fixed, OutputRegularity::new(tick, across))
        });
        // Annoncée par le SPS, mais absente : la durée de l'image est inconnue.
        let known = !decl.pic_struct || p.pic_struct.is_some();
        let picture = OutputPicture {
            decode_idx: at.idx,
            shown: refs.shown,
            ticks: output_ticks(self.codec, p.pic_struct, refs.bottom.is_some(), elemental)
                .filter(|_| known),
            sequence: self.sequence,
            drops_prior,
        };
        o.push(&times, &picture, &mut self.tap);
        out.judge(Group::Output);
        let anchor = self.lead().and_then(|i| self.tests[i].anchor);
        out.take(Channel::Output, &mut self.tap, at, |e| {
            hrd_place(e, anchor, at)
        });
    }

    /// DPB.
    fn decoded(
        &mut self,
        u: &Unit<'_>,
        n: usize,
        lead: Result<HrdTimes, Reason>,
        refs: Option<Result<&PictureRefs, UnjudgedWhy>>,
        out: &mut Out,
    ) {
        let (Some(refs), Some(decl)) = (refs, self.decl.clone()) else {
            return;
        };
        let at = u.at;
        let clock = if !self.tests.is_empty() && self.sei && self.lead().is_some() {
            DpbClock::Hrd
        } else if self.ts {
            DpbClock::Stamps
        } else {
            DpbClock::Order
        };
        let Some(size) = ma_conform::dpb_pictures(&decl.facts) else {
            self.dpb = None;
            return out.leave(Group::Dpb, NoModel::UnknownLevel, at);
        };
        let spec = DpbSpec {
            size,
            max_refs: decl.facts.references.max_ref_frames.unwrap_or(0).into(),
            clock,
        };
        // Les instants du HRD repartent d'une autre origine.
        let restarted = clock == DpbClock::Hrd && lead.is_ok_and(|t| t.restarted);
        if self.dpb.as_ref().is_none_or(|d| d.0 != spec) || restarted {
            match Dpb::new(spec.size, spec.max_refs, clock) {
                Ok(mut dpb) => {
                    if self.dpb_opened && !u.rap {
                        dpb.skip(UnjudgedWhy::SequenceEdge, at.idx, &mut self.tap);
                    }
                    self.dpb = Some((spec, dpb));
                    self.dpb_opened = true;
                    out.open(Channel::Dpb, Kind::Dpb(size, clock), self.codec);
                }
                Err(why) => {
                    self.dpb = None;
                    return out.leave(Group::Dpb, why, at);
                }
            }
        }
        let Some((_, dpb)) = &mut self.dpb else {
            return;
        };
        let stamps = n == 0 && u.carried.1;
        let times = match (clock, lead) {
            (DpbClock::Hrd, Err(why)) => Err(match why {
                Reason::Why(why) => why,
                _ => UnjudgedWhy::NoSchedule,
            }),
            (DpbClock::Hrd, Ok(t)) if t.vague => Err(UnjudgedWhy::UnknownSize),
            (DpbClock::Hrd, Ok(t)) => Ok((Some(t.removal), t.output)),
            (DpbClock::Stamps, _) => Ok((
                u.dts.filter(|_| stamps).map(units),
                u.pts.filter(|_| stamps).map(units),
            )),
            (DpbClock::Order, _) => Ok((Some(units(at.axis)), None)),
        };
        match (refs, times) {
            (Ok(refs), Ok((removal, output))) => {
                let picture = DpbPicture {
                    decode_idx: at.idx,
                    refs,
                    removal,
                    output,
                    access: u.rap || u.start,
                };
                dpb.push(&picture, &mut self.tap);
            }
            (Err(why), _) | (_, Err(why)) => dpb.skip(why, at.idx, &mut self.tap),
        }
        if self.tap.0.iter().any(|e| matches!(e, Event::Level(..))) {
            out.judge(Group::Dpb);
        }
        let anchor = self.lead().and_then(|i| self.tests[i].anchor);
        out.take(Channel::Dpb, &mut self.tap, at, |e| match clock {
            DpbClock::Hrd => hrd_place(e, anchor, at),
            _ => on_axis(e, at),
        });
    }

    fn vbv(&mut self, u: &Unit<'_>, n: usize, p: &BufferPicture, out: &mut Out) {
        if self.codec != Codec::Mpeg2 {
            return;
        }
        let Some(decl) = self.decl.clone() else {
            return;
        };
        let at = u.at;
        let params = match params::vbv(&decl) {
            Ok(p) => p,
            Err(why) => return out.leave(Group::Vbv, why, at),
        };
        if self.vbv.is_none() {
            match Vbv::new(params, !self.vbv_opened) {
                Ok(vbv) => {
                    // Une capture commence n'importe où ; un fichier, à sa première image.
                    let midway = !self.vbv_opened && at.idx > 0;
                    let vbv = if self.vbv_joined || midway {
                        vbv.joined()
                    } else {
                        vbv
                    };
                    out.open(Channel::Vbv, Kind::Vbv(params), self.codec);
                    self.vbv = Some((params, vbv));
                    self.vbv_opened = true;
                }
                Err(why) => return out.leave(Group::Vbv, why, at),
            }
        }
        self.vbv_joined = false;
        let Some((_, vbv)) = &mut self.vbv else {
            return;
        };
        let half = seconds(params.picture) / 2;
        let time = at.axis.saturating_add(half * i64::try_from(n).unwrap_or(0));
        let t = &p.timing;
        if let (Some(cadence), Some(delay)) = (&t.cadence, t.vbv_delay) {
            let header = t.header_bytes.min(t.nal_bytes);
            let picture = VbvPicture {
                decode_idx: at.idx,
                time,
                header_bits: u64::from(header) * 8,
                body_bits: u64::from(t.nal_bytes - header) * 8,
                delay,
                halves: self.intervals.next(cadence),
            };
            vbv.push(&picture, &mut self.tap);
            out.expect(Channel::Vbv, Buf::Vbv);
        } else {
            self.intervals.restart();
            vbv.skip(UnjudgedWhy::Unreadable, at.idx, time, &mut self.tap);
        }
        // Sans `vbv_delay`, une image se juge même sans niveau à montrer, sauf si le contenu inconnu en décide.
        let has = |of: fn(&Event) -> bool| self.tap.0.iter().any(of);
        let sure = t.vbv_delay == Some(u16::MAX)
            && has(|e| matches!(e, Event::Held(..)))
            && !has(|e| matches!(e, Event::Unjudged(UnjudgedWhy::UnknownFill, _)));
        if sure || has(|e| matches!(e, Event::Level(..))) {
            out.judge(Group::Vbv);
        }
        out.take(Channel::Vbv, &mut self.tap, at, |e| on_axis(e, at));
    }

    /// CPB estimé : hors d'un TS, et seulement si le flux ne date pas lui-même ses images.
    fn estimate(&mut self, u: &Unit<'_>, decl: &BufferDecl, out: &mut Out) {
        if self.ts || self.codec == Codec::Mpeg2 || self.sei {
            return;
        }
        let at = u.at;
        if decl.hrd_unreadable {
            return out.leave(Group::Estimated, UnjudgedWhy::Unreadable, at);
        }
        let (nal, _) = params::rates(&decl.facts);
        let level = params::level(&decl.facts);
        let dated = u.carried.0 || params::picture(decl).is_some();
        let assumed = match (level, nal.is_empty()) {
            (Err(why), true) => return out.leave(Group::Estimated, why, at),
            (level, _) => Assumptions::new(nal, level.ok(), dated),
        };
        let a = match assumed {
            Ok(a) => a,
            Err(why) => return out.leave(Group::Estimated, why, at),
        };
        if self.estimated.as_ref().is_none_or(|e| e.0 != a) {
            out.open(Channel::Estimated, Kind::Estimated(a), self.codec);
            self.estimated = Some((a, EstimatedCpb::new(a)));
        }
        if let Some((_, model)) = &mut self.estimated {
            model.push(u.bytes.len() as u64 * 8, at.axis, at.idx, &mut self.tap);
            out.expect(Channel::Estimated, Buf::Estimated);
            out.judge(Group::Estimated);
            out.take(Channel::Estimated, &mut self.tap, at, |e| on_axis(e, at));
        }
    }

    /// Fin : du flux (`at_end`), ou d'une suite d'images de ce codec. Rend ce que le flux ne déclare pas.
    pub(super) fn finish(mut self, at_end: bool, at: Spot, out: &mut Out) -> Option<Message> {
        self.close_output(at_end, at, out);
        self.close_tests(at, out);
        self.close_vbv(at_end, at, out);
        if self.codec == Codec::Mpeg2 || self.decl.is_none() {
            return None;
        }
        if !self.any_hrd {
            Some(messages::no_hrd(MissingHrd::Hrd, self.codec))
        } else if !self.sei && self.early.is_some() {
            Some(messages::no_hrd(MissingHrd::Sei, self.codec))
        } else {
            None
        }
    }

    /// Groupes sans objet pour ce flux.
    pub(super) fn idle(&self) -> Vec<Group> {
        let mut all = Vec::new();
        if self.decl.is_some() {
            if !self.any_hrd || (!self.sei && self.early.is_some()) {
                all.extend([Group::Cpb, Group::Stamps, Group::Output]);
            } else {
                all.push(Group::Estimated);
                if !self.any_fixed {
                    all.push(Group::Output);
                }
            }
        }
        all
    }

    pub(super) fn save(&self) -> Vec<u8> {
        seal(VERSION, |b| {
            self.refs.as_ref().map(RefsWalker::save).put(b);
            self.walker.shown().put(b);
            for f in [
                self.refs_lost,
                self.need_sets,
                self.in_band,
                self.any_hrd,
                self.any_fixed,
                self.sei,
                self.dpb_opened,
                self.vbv_opened,
                self.vbv_joined,
            ] {
                f.put(b);
            }
            self.waiting.put(b);
            self.early.put(b);
            self.sequence.put(b);
            (self.tests.len() as u64).put(b);
            for t in &self.tests {
                t.params.put(b);
                t.anchor.put(b);
                t.model.as_ref().ok().map(Cpb::save).put(b);
            }
            self.stamps.save().put(b);
            let output = self.output.as_ref();
            output
                .map(|((tick, across, n), o)| ((*tick, *across), (*n, o.save())))
                .put(b);
            let dpb = self.dpb.as_ref();
            dpb.map(|(s, d)| ((s.size, s.max_refs), d.save())).put(b);
            self.vbv.as_ref().map(|(p, v)| (*p, v.save())).put(b);
            self.intervals.save().put(b);
            let estimated = self.estimated.as_ref();
            estimated.map(|(a, e)| (*a, e.save())).put(b);
        })
    }

    /// `sets` : jeux en vigueur avant l'image qui suit. Les canaux de `out` se rouvrent.
    pub(super) fn resume(
        (codec, ts): (Codec, bool),
        sets: &[StoredParam<'_>],
        b: &[u8],
        out: &mut Out,
    ) -> Option<Models> {
        let mut from = open(VERSION, b)?;
        let b = &mut from;
        let mut m = Models::new(codec, ts, sets);
        if let Some(state) = Option::<Vec<u8>>::get(b)? {
            m.refs = Some(RefsWalker::resume(codec, sets, &state)?);
        }
        m.walker.resume_shown(Wire::get(b)?);
        for f in [
            &mut m.refs_lost,
            &mut m.need_sets,
            &mut m.in_band,
            &mut m.any_hrd,
            &mut m.any_fixed,
            &mut m.sei,
            &mut m.dpb_opened,
            &mut m.vbv_opened,
            &mut m.vbv_joined,
        ] {
            *f = bool::get(b)?;
        }
        m.waiting = Wire::get(b)?;
        m.early = Wire::get(b)?;
        m.sequence = Wire::get(b)?;
        for _ in 0..u64::get(b)? {
            let params = CpbParams::get(b)?;
            let anchor = Wire::get(b)?;
            let model = match Option::<Vec<u8>>::get(b)? {
                Some(state) => Ok(Cpb::restore(&state)?),
                None => Err(Cpb::new(params).err()?),
            };
            out.open(Channel::Cpb(params.test), Kind::Cpb(params), codec);
            m.tests.push(Test {
                params,
                model,
                anchor,
            });
        }
        m.stamps = StampAgreement::restore(&Vec::get(b)?)?;
        if let Some(((tick, across), (n, o))) = Wire::get(b)? {
            let o: Vec<u8> = o;
            m.output = Some(((tick, across, n), OutputRegularity::restore(&o)?));
        }
        if let Some(((size, max_refs), d)) = Wire::get(b)? {
            let d: Vec<u8> = d;
            let dpb = Dpb::restore(&d)?;
            let clock = dpb.clock();
            let spec = DpbSpec {
                size,
                max_refs,
                clock,
            };
            m.dpb = Some((spec, dpb));
        }
        if let Some((p, v)) = Wire::get(b)? {
            let v: Vec<u8> = v;
            m.vbv = Some((p, Vbv::restore(&v)?));
        }
        m.intervals = VbvIntervals::restore(&Vec::get(b)?)?;
        if let Some((a, e)) = Wire::get(b)? {
            let e: Vec<u8> = e;
            m.estimated = Some((a, EstimatedCpb::restore(&e)?));
        }
        b.is_empty().then_some(m)
    }
}

/// Attente de la première SEI : un bord de capture tant qu'elle est courte.
fn wait(e: &Early, now: i64) -> UnjudgedWhy {
    if now.saturating_sub(e.axis) <= MAX_START_WAIT {
        UnjudgedWhy::BeforeBuffering
    } else {
        UnjudgedWhy::BufferingLate
    }
}

/// Durée en ticks.
pub(super) fn seconds(t: Rational) -> i64 {
    let v = u128::from(t.num) * u128::from(TICKS_PER_SECOND.unsigned_abs());
    i64::try_from(v / u128::from(t.den.max(1))).unwrap_or(i64::MAX)
}

/// Instant d'un modèle du HRD, sur l'axe.
fn hrd_place(e: &Event, anchor: Option<i64>, at: Spot) -> Option<(u32, i64)> {
    let (Event::Level(_, t, _) | Event::Fault(_, _, t, _)) = e else {
        return None;
    };
    Some((at.seg, anchor?.saturating_add(*t)))
}

/// Instant déjà sur l'axe.
fn on_axis(e: &Event, at: Spot) -> Option<(u32, i64)> {
    hrd_place(e, Some(0), at)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use super::*;

    /// Le dernier `pic_struct` lu, dont dépend la cadence HEVC, fait partie de l'état.
    #[test]
    fn a_checkpoint_keeps_the_last_pic_struct() {
        let out = || {
            Out::new(
                ma_timing::Families::default(),
                None,
                Arc::new(AtomicBool::new(false)),
            )
        };
        for shown in [None, Some(3)] {
            let mut m = Models::new(Codec::Hevc, false, &[]);
            m.walker.resume_shown(shown);
            let again = Models::resume((Codec::Hevc, false), &[], &m.save(), &mut out()).unwrap();
            assert_eq!(again.walker.shown(), shown);
            assert_eq!(again.save(), m.save());
        }
    }
}
