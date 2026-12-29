//! Une vidéo, du début ou d'un point de reprise, à la fin de la passe ou d'une fenêtre fine : chaque image
//! est lue, située, puis donnée à tous les modèles.

use std::sync::Arc;

use ma_buffer::STILL_DELAY;
use ma_buffer::messages::{self, Reason};
use ma_buffer::wire::{Wire, open, seal, wire};
use ma_core::{AxisTime, Codec, Message, PictureType, RapKind, UnjudgedWhy};
use ma_store::{
    CurveBatch, CurveCheckpoint, CurveId, CurveSegmentRow, MAX_CHECKPOINT_BYTES, ReadLane, RunId,
    Store,
};
use ma_timing::{BreakCause, Families, TICKS, to_ticks};
use ma_ts::{AuInfo, TsIndex};

use super::PictureMark;
use super::models::{Digest, Models, Unit, seconds};
use super::out::{Group, Out, Results, Spot, Window};
use super::packets::{Anchor, Got, Packets};
use super::params::{self, Declared};
use super::tstd::{Alone, Fed, Shot, Track};
use crate::bmff::{BmffAuSource, BmffFile, BmffSample, START_CODE};
use crate::check::{CheckError, Stop, Target, missing};
use crate::conform::{Carrier, Place, Unreachable};
use crate::es_file::{EsAuSource, read_full};
use crate::pass_reader::PassReader;
use crate::syntax::{has_sets, stored};
use crate::timing::order::{Cut, Doubt};
use crate::timing::pictures::{Pic, Pictures, Reader};
use crate::timing::walk::{AxisState, Ground, Step, blocks};
use crate::timing::{PAGE, Stopped, clock};

const VERSION: u32 = u32::from_le_bytes(*b"pas2");
/// Entre deux points de reprise ; les essais, sur des fichiers courts, en veulent plus.
const CHECKPOINT_EVERY: i64 = if cfg!(test) { TICKS } else { 10 * TICKS };
/// Octets de points de reprise au-delà desquels l'écart double.
const CHECKPOINTS_BYTES: usize = 16 << 20;
/// Une fenêtre fine s'arrête au plus à cette distance de sa fin : le plus long séjour admis d'un octet.
const PAST_WINDOW: i64 = 11 * TICKS;
/// De même d'une image fixe, si des paquets de la fenêtre sont encore à lire.
const PAST_STILLS: i64 = STILL_DELAY + TICKS;
/// PCR à lire avant un point de reprise pour retrouver les mêmes instants.
const PCRS_BEFORE: u32 = 64;
/// Images entre deux envois de blocs de courbe.
const SEND_EVERY: u32 = 256;
/// Durée d'une image dont la cadence est inconnue (ES).
const PICTURE: i64 = TICKS / 25;
/// `access_unit_delimiter` que l'échantillon d'un MP4 n'a pas à garder, code de début compris.
const DELIMITER: u64 = 7;

/// Ce qu'il faut pour suivre une vidéo.
pub(super) struct Job<'a> {
    pub target: &'a Target,
    pub video: u32,
    /// Règles à garder.
    pub families: Families,
    /// `None` : fenêtre fine, rien n'est rangé.
    pub run: Option<RunId>,
    /// Images, et ce qui les situe ; `None` pour un ES.
    pub known: Option<(Pictures<'a>, &'a Ground)>,
    pub reader: &'a PassReader,
    pub stopped: Stopped<'a>,
    /// Octet atteint dans le fichier.
    pub progress: &'a dyn Fn(u64),
}

/// Bilan d'une passe.
pub(super) struct Summary {
    pub results: Results,
    pub segments: Vec<CurveSegmentRow>,
    pub said: Vec<Message>,
    pub ended: Result<(), Stop>,
}

/// Tous les modèles d'une vidéo, et leurs résultats.
struct Engine {
    models: Models,
    track: Option<Track>,
    out: Out,
    said: Vec<Message>,
    unreachable: Unreachable,
    last: Spot,
    /// Fenêtre fine couverte : la suite du flux n'est pas lue.
    cut: bool,
}

impl Engine {
    fn step(&mut self, u: &Unit<'_>, kind: PictureType, ts: Option<(Shot, Vec<Fed>)>) -> Digest {
        self.last = u.at;
        if let Some(w) = self.out.window_mut() {
            w.picture(PictureMark {
                t: u.at.axis,
                decode_idx: u.at.idx,
                kind,
            });
        }
        let digest = self.models.unit(u, &mut self.out);
        if let (Some(track), Some((shot, batch))) = (&mut self.track, ts) {
            track.picture(&shot, &digest, batch, u.last, &mut self.out);
        }
        digest
    }

    /// Les images suivantes sont d'un autre codec.
    fn turn(&mut self, codec: Codec) {
        let new = Models::new(codec, self.track.is_some(), &[]);
        let old = std::mem::replace(&mut self.models, new);
        self.close(old, false);
    }

    fn close(&mut self, models: Models, at_end: bool) {
        let idle = models.idle();
        let said = models.finish(at_end, self.last, &mut self.out);
        if let Some(m) = said.filter(|m| self.said.iter().all(|s| s.id != m.id)) {
            self.said.push(m);
        }
        for g in idle {
            self.out.forget(g);
        }
    }
}

/// État de la lecture entre deux images, hors des modèles.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct TsPlace {
    anchor: Anchor,
    /// Octet d'où lire les PCR.
    pcrs: u64,
    axis: AxisState,
    /// Raccord des PTS, et dernier PTS.
    shift: i64,
    pts: Option<i64>,
}
wire!(TsPlace {
    anchor,
    pcrs,
    axis,
    shift,
    pts
});

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct FilePlace {
    axis: AxisState,
    /// Entrée d'échantillon dont les jeux sont en vigueur.
    given: Option<u32>,
    inband: bool,
    /// Offset et période de l'échantillon précédent ; ES : sa fin.
    before: Option<(u64, u32)>,
    /// ES : instant de l'image suivante.
    next: i64,
}
wire!(FilePlace {
    axis,
    given,
    inband,
    before,
    next
});

/// Écriture des points de reprise.
struct Checkpoints {
    every: i64,
    next: i64,
    written: usize,
    /// Attente après un état trop gros ; elle double tant qu'il le reste.
    retry: i64,
}

impl Checkpoints {
    fn new() -> Checkpoints {
        Checkpoints {
            every: CHECKPOINT_EVERY,
            next: CHECKPOINT_EVERY,
            written: 0,
            retry: TICKS,
        }
    }

    fn due(&self, axis: i64) -> bool {
        axis >= self.next
    }

    /// L'état est trop gros pour être gardé : le précédent servira. L'écrire coûte sa taille : réessayer à pas
    /// constants serait quadratique tant qu'il grossit.
    fn oversize(&mut self, axis: i64) {
        self.next = axis.saturating_add(self.retry);
        self.retry = self.retry.saturating_mul(2);
    }

    fn wrote(&mut self, axis: i64, bytes: usize) {
        self.retry = TICKS;
        self.next = axis.saturating_add(self.every);
        self.written += bytes;
        if self.written >= CHECKPOINTS_BYTES {
            self.written = 0;
            self.every = self.every.saturating_mul(2);
        }
    }
}

impl Job<'_> {
    fn store(&self) -> &Arc<Store> {
        self.target.store()
    }

    fn of(&self) -> Carrier {
        match self.target {
            Target::Ts { .. } => Carrier::Ts(u16::try_from(self.video).unwrap_or(u16::MAX)),
            Target::Es { .. } => Carrier::Raw,
            Target::Bmff { .. } => Carrier::Bmff(self.video),
        }
    }

    fn missing(&self, decode_idx: u32) -> Stop {
        missing(self.video, decode_idx)
    }

    /// Suit la vidéo entière. Un arrêt garde ce qui est déjà mesuré.
    pub(super) fn whole(&self) -> Result<Summary, Stop> {
        let codec = self.codec(0).ok_or_else(|| self.missing(0))?;
        let mut e = self.engine(
            codec,
            Out::new(self.families, None, Arc::clone(self.reader.stop())),
        );
        let mut segments = Vec::new();
        let ended = self.follow(&mut e, None, &mut segments);
        let at_end = ended.is_ok();
        let codec = e.models.codec();
        let old = std::mem::replace(&mut e.models, Models::new(codec, false, &[]));
        e.close(old, at_end);
        if let Some(track) = &mut e.track {
            track.close(at_end, e.last, &mut e.out);
        }
        e.said.extend(e.unreachable.message(self.of()));
        let absent = self.absent(&e.out, &e.said);
        Ok(Summary {
            results: e.out.finish(&absent),
            segments,
            said: e.said,
            ended,
        })
    }

    /// Points exacts de la fenêtre, depuis le point de reprise `from` s'il y en a un.
    pub(super) fn fine(
        &self,
        window: Window,
        from: Option<&CurveCheckpoint>,
    ) -> Result<Window, Stop> {
        let mut out = Out::new(self.families, Some(window), Arc::clone(self.reader.stop()));
        let at = from.map(|c| {
            let mut b = open(VERSION, &c.state)?;
            let codec = CODECS.get(usize::from(u8::get(&mut b)?))?;
            let models = Vec::<u8>::get(&mut b)?;
            let track = Option::<Vec<u8>>::get(&mut b)?;
            Some((c.decode_idx, *codec, models, track, b.to_vec()))
        });
        let mut e = if let Some(at) = at {
            // Écrit par cette même version, il se relit toujours.
            let broken = || Stop::Failed(CheckError::Panicked);
            let (idx, codec, models, track, place) = at.ok_or_else(broken)?;
            let sets = self
                .store()
                .param_sets_for(ReadLane::Analysis, self.video, idx)?;
            let sets = stored(&sets.before);
            let ts = track.is_some();
            let models = Models::resume((codec, ts), &sets, &models, &mut out);
            let track = track.map(|t| Track::resume(codec, &t, &mut out).ok_or_else(broken));
            let e = Engine {
                models: models.ok_or_else(broken)?,
                track: track.transpose()?,
                ..self.engine(codec, out)
            };
            (e, Some((idx, place)))
        } else {
            let codec = self.codec(0).ok_or_else(|| self.missing(0))?;
            (self.engine(codec, out), None)
        };
        self.follow(&mut e.0, e.1, &mut Vec::new())?;
        let mut e = e.0;
        if e.cut {
            // Une attente initiale plus longue que ce qui a été lu : des images à venir entraient déjà.
            let pending = e.models.pending();
            if let Some(w) = e.out.window_mut() {
                w.cut(pending);
            }
        }
        // Fin du flux : ce que les modèles gardent encore sort maintenant.
        let codec = e.models.codec();
        let old = std::mem::replace(&mut e.models, Models::new(codec, false, &[]));
        old.finish(true, e.last, &mut e.out);
        if let Some(track) = &mut e.track {
            track.close(true, e.last, &mut e.out);
        }
        let mut window = e.out.into_window();
        if let Some(r) = window.as_mut().and_then(|w| w.removals.as_mut()) {
            r.settle(i64::MAX, true);
        }
        let window = window.map(Window::settled);
        window.ok_or(Stop::Failed(CheckError::Panicked))
    }

    fn engine(&self, codec: Codec, out: Out) -> Engine {
        let ts = matches!(self.target, Target::Ts { .. });
        Engine {
            models: Models::new(codec, ts, &[]),
            track: ts.then(|| Track::new(&out)),
            out,
            said: Vec::new(),
            unreachable: Unreachable::default(),
            last: Spot::default(),
            cut: false,
        }
    }

    fn codec(&self, idx: u32) -> Option<Codec> {
        match (self.target, &self.known) {
            (Target::Es { source, .. }, _) => Some(source.index().codec()),
            (_, Some((pictures, _))) => pictures.codec(idx),
            _ => None,
        }
    }

    fn follow(
        &self,
        e: &mut Engine,
        from: Option<(u32, Vec<u8>)>,
        segments: &mut Vec<CurveSegmentRow>,
    ) -> Result<(), Stop> {
        let done = match (self.target, self.known) {
            (Target::Es { source, .. }, _) => self.raw(source, e, from, segments),
            (Target::Ts { .. }, Some((pictures @ Pictures::Ts { index, pid }, ground))) => {
                self.ts((index, pid), (pictures, ground), e, from, segments)
            }
            (Target::Bmff { file, .. }, Some((pictures, ground))) => {
                self.samples(file, (pictures, ground), e, from, segments)
            }
            _ => return Err(self.missing(0)),
        };
        // La vraie cause, et non ce qu'en dit la lecture qui l'a rencontrée.
        done.map_err(|e| match (e, self.reader.fatal()) {
            (Stop::Failed(_), Some(cause)) => cause.into(),
            (e, _) => e,
        })?;
        if let Some(e) = self.reader.nothing_read() {
            return Err(e.into());
        }
        Ok(())
    }

    /// La fenêtre fine est couverte : la lecture s'arrête là.
    fn covered(e: &mut Engine) -> bool {
        e.cut = Self::past(e);
        e.cut
    }

    /// La fenêtre fine est passée. Les retraits déjà sûrs s'en vont.
    fn past(e: &mut Engine) -> bool {
        let axis = e.last.axis;
        let reached = axis.saturating_sub(PAST_WINDOW);
        let fed = e.track.as_ref().is_none_or(|t| t.past(reached));
        if let Some(r) = e.out.window_mut().and_then(|w| w.removals.as_mut()) {
            let late = if fed { PAST_WINDOW } else { PAST_STILLS };
            r.settle(axis.saturating_sub(late), false);
            if r.gone {
                return true;
            }
        }
        e.out.window().is_some_and(|w| {
            let past = |by| e.last.axis > w.to.saturating_add(by);
            let fed = || e.track.as_ref().is_none_or(|t| t.past(w.to));
            past(0) && (w.done() || past(PAST_WINDOW) && fed() || past(PAST_STILLS))
        })
    }

    fn send(&self, e: &mut Engine, idx: u32) -> Result<(), Stop> {
        let Some(run) = self.run.filter(|_| idx.is_multiple_of(SEND_EVERY)) else {
            return Ok(());
        };
        let blocks = e.out.blocks();
        if !blocks.is_empty() {
            let batch = CurveBatch {
                track: self.video,
                blocks,
                ..CurveBatch::default()
            };
            self.store().put_curves(run, batch)?;
        }
        Ok(())
    }

    /// Point de reprise devant l'image `idx`.
    fn checkpoint(
        &self,
        e: &Engine,
        points: &mut Checkpoints,
        (idx, packet): (u32, u64),
        place: &impl Wire,
    ) -> Result<(), Stop> {
        let Some(run) = self.run else {
            return Ok(());
        };
        let state = seal(VERSION, |b| {
            let codec = CODECS.iter().position(|c| *c == e.models.codec());
            u8::try_from(codec.unwrap_or(0)).unwrap_or(0).put(b);
            e.models.save().put(b);
            e.track.as_ref().map(Track::save).put(b);
            place.put(b);
        });
        if state.len() > MAX_CHECKPOINT_BYTES {
            points.oversize(e.last.axis);
            return Ok(());
        }
        points.wrote(e.last.axis, state.len());
        let checkpoint = CurveCheckpoint {
            // Tout ce qui vient d'avant est déjà sorti des modèles.
            t: AxisTime(e.out.latest().max(e.last.axis).saturating_add(1)),
            decode_idx: idx,
            packet,
            state,
        };
        let batch = CurveBatch {
            track: self.video,
            checkpoints: vec![checkpoint],
            ..CurveBatch::default()
        };
        Ok(self.store().put_curves(run, batch)?)
    }

    #[allow(clippy::too_many_lines)] // une seule boucle, dont chaque étape sert à la suivante
    fn ts(
        &self,
        (index, pid): (&TsIndex, u16),
        (pictures, ground): (Pictures<'_>, &Ground),
        e: &mut Engine,
        from: Option<(u32, Vec<u8>)>,
        segments: &mut Vec<CurveSegmentRow>,
    ) -> Result<(), Stop> {
        let count = pictures.count();
        let mut place = TsPlace::default();
        let junctions = match self.target {
            Target::Ts { table, .. } => table.as_ref().map(|t| t.discontinuities()),
            _ => None,
        };
        // Offset de l'image d'avant.
        let mut behind = None;
        let mut packets = Packets::new(
            self.reader,
            junctions.clone(),
            (index.format(), pid),
            self.stopped,
        );
        let mut reader = Reader::new(pictures);
        let mut cutter = ground.cutter(pictures);
        let mut axis = ground.axis();
        let mut first = 0;
        if let Some((idx, state)) = from {
            place = get(&state)?;
            first = idx;
            packets.resume(place.anchor);
            reader.resume(idx, place.shift, place.pts);
            axis = ground.axis_from(place.axis);
            let before = reader.peek(idx - 1)?;
            behind = Some(before.offset);
            cutter.resume(before, place.axis.segment);
            place.pcrs = self.pcrs_from(index, pid, place)?;
        }
        let notes = clock::Notes::default();
        let mut dates = ground.dates(pictures, place.pcrs, self.stopped, &notes);
        let mut points = Checkpoints::new();
        points.next = points.next.saturating_add(place.axis.last.unwrap_or(0));
        let mut prev = None::<Pic>;
        let mut done = || -> Result<(), Stop> {
            for range in ranges(first, count) {
                (self.stopped)()?;
                let pics = reader.read(range.clone())?;
                cutter.block(&pics);
                let aus = index.aus_on(ReadLane::Analysis, pid, range.clone())?;
                let kinds = index
                    .with_video(pid, |v| {
                        let of = |i| v.entry(i).map(|e| (e.picture, e.rap != RapKind::None));
                        range.clone().map(of).collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                for (i, (p, au)) in pics.iter().zip(&aus).enumerate() {
                    let of = |i: usize| kinds.get(i).copied().flatten();
                    let kind = of(i).ok_or_else(|| self.missing(p.idx))?;
                    let alone = match (kind.1, aus.get(i + 1)) {
                        (false, _) => None,
                        (true, Some(next)) => {
                            alone(au, Some((next, of(i + 1).is_none_or(|k| k.1))))
                        }
                        (true, None) => {
                            // La suivante est dans le bloc d'après.
                            let after = p.idx + 1..count.min(p.idx + 2);
                            let next = index.aus_on(ReadLane::Analysis, pid, after)?.pop();
                            let rap = |v: &ma_ts::VideoIndex| v.entry(p.idx + 1).map(|e| e.rap);
                            let rap = index.with_video(pid, rap).flatten();
                            alone(au, next.as_ref().map(|n| (n, rap != Some(RapKind::None))))
                        }
                    };
                    if points.due(e.last.axis)
                        && let Some(anchor) = packets.anchor()
                    {
                        (place.shift, place.pts) = match &prev {
                            Some(prev) => reader.state_after(prev)?,
                            None => (0, None),
                        };
                        (place.anchor, place.axis) = (anchor, axis.state());
                        self.checkpoint(e, &mut points, (p.idx, anchor.packet), &place)?;
                        place.pcrs = anchor.offset;
                    }
                    let step = cutter.step(p);
                    let at = Spot {
                        idx: p.idx,
                        seg: u32::try_from(step.seg).unwrap_or(u32::MAX),
                        axis: axis.place(p, &step, &ground.segs).0,
                    };
                    let map = dates.map.as_mut().ok_or_else(|| self.missing(p.idx))?;
                    let got = packets.read(p.idx, au, map)?;
                    let margin = dates.margin(p, step.seg).1;
                    if let Some(stop) = notes.stop.take() {
                        return Err(stop);
                    }
                    let dts = axis
                        .shift()
                        .zip(p.sure_dts().filter(|_| p.doubt() == Doubt::None))
                        .map(|(shift, dts)| (dts, to_ticks(dts, p.time_base) + shift));
                    let shot = Shot {
                        at,
                        bytes: match got {
                            Got::Whole(bytes) if p.start_lost.is_none() => bytes,
                            _ => (0, 0),
                        },
                        dts,
                        margin,
                        trick: au.stamps.trick(),
                        pmt: declared(index, pid, au),
                        alone,
                    };
                    let lost = match got {
                        Got::Lost(lost) => {
                            e.unreachable.add(p.idx, located(au), lost);
                            Some(UnjudgedWhy::Loss)
                        }
                        Got::Torn => Some(UnjudgedWhy::Unreadable),
                        Got::Whole(_) => None,
                    };
                    let joined = behind.replace(p.offset).is_some_and(|b| {
                        let next = junctions.as_ref().and_then(|d| d.next_after(b));
                        next.is_some_and(|d| d.0 <= p.offset)
                    });
                    let batch = std::mem::take(&mut packets.batch);
                    let unit = Unit {
                        // D'une image au début perdu, ni octets ni taille.
                        bytes: if p.start_lost.is_none() {
                            &packets.es
                        } else {
                            &[]
                        },
                        last: p.idx + 1 == count,
                        managed: shot.pmt,
                        joined,
                        ..unit(p, &step, ground, (at, axis.shift()), (kind.1, lost))
                    };
                    let _ = e.step(&unit, kind.0, Some((shot, batch)));
                    self.send(e, p.idx)?;
                    (self.progress)(au.end.packet_offset);
                    prev = Some(*p);
                    if Self::covered(e) {
                        return Ok(());
                    }
                }
            }
            Ok(())
        };
        let done = done();
        segments.extend(axis.finish());
        done
    }

    /// Octet d'où lire les PCR pour retrouver au point `at` les mêmes instants que la passe.
    fn pcrs_from(&self, index: &TsIndex, pid: u16, at: TsPlace) -> Result<u64, Stop> {
        let pids = index.pcr_pids(pid);
        let current = pids.iter().rev().find(|p| p.0 <= at.pcrs).or(pids.first());
        let Some(pcr) = current.and_then(|p| p.1) else {
            return Ok(0);
        };
        let range = at.pcrs..=at.anchor.offset;
        let rows = self
            .store()
            .pcrs_on(ReadLane::Analysis, pcr, range, PCRS_BEFORE)?;
        Ok(if rows.len() < PCRS_BEFORE as usize {
            0
        } else {
            at.pcrs
        })
    }

    fn samples(
        &self,
        file: &BmffFile,
        (pictures, ground): (Pictures<'_>, &Ground),
        e: &mut Engine,
        from: Option<(u32, Vec<u8>)>,
        segments: &mut Vec<CurveSegmentRow>,
    ) -> Result<(), Stop> {
        let source = file.source(self.video).ok_or_else(|| self.missing(0))?;
        let count = pictures.count();
        let mut place = FilePlace::default();
        let mut reader = Reader::new(pictures);
        let mut cutter = ground.cutter(pictures);
        let mut axis = ground.axis();
        let mut first = 0;
        if let Some((idx, state)) = from {
            place = get(&state)?;
            first = idx;
            axis = ground.axis_from(place.axis);
            let before = reader.peek(idx - 1)?;
            cutter.resume(before, place.axis.segment);
        }
        let mut points = Checkpoints::new();
        points.next = points.next.saturating_add(place.axis.last.unwrap_or(0));
        let (mut raw, mut buf) = (Vec::new(), Vec::new());
        let mut done = || -> Result<(), Stop> {
            for range in ranges(first, count) {
                (self.stopped)()?;
                let pics = reader.read(range.clone())?;
                cutter.block(&pics);
                let rows = file
                    .index
                    .samples_on(ReadLane::Analysis, self.video, range)?;
                for (p, s) in pics.iter().zip(&rows) {
                    (self.stopped)()?;
                    if points.due(e.last.axis) {
                        place.axis = axis.state();
                        self.checkpoint(e, &mut points, (p.idx, 0), &place)?;
                    }
                    if let Some(codec) = file.index.codec_at(self.video, p.idx)
                        && codec != e.models.codec()
                    {
                        e.turn(codec);
                        (place.given, place.inband) = (None, false);
                    }
                    let entry = file.index.entry(self.video, p.idx);
                    let entry = entry.ok_or_else(|| self.missing(p.idx))?;
                    let step = cutter.step(p);
                    let at = Spot {
                        idx: p.idx,
                        seg: u32::try_from(step.seg).unwrap_or(u32::MAX),
                        axis: axis.place(p, &step, &ground.segs).0,
                    };
                    let before = place.before.replace((s.offset, s.period));
                    let (gone, _) =
                        Target::junction(file, self.reader, (self.video, p.idx), before, s);
                    let read = self.sample(&source, s, (&mut raw, &mut buf), e, &mut place);
                    let (slack, lost) = match read {
                        Ok(slack) => (slack, None),
                        Err(Failed::Sample(why)) => (0, Some(why)),
                        Err(Failed::Read(err)) => {
                            let lost = self.reader.absorb(err, (s.offset, s.end()))?;
                            let here = Place {
                                offset: s.offset,
                                packet: None,
                            };
                            e.unreachable.add(p.idx, here, lost);
                            (0, Some(UnjudgedWhy::Loss.into()))
                        }
                    };
                    let rap = entry.rap != RapKind::None;
                    let mut unit = Unit {
                        bytes: &buf,
                        slack,
                        joined: before.is_some_and(|b| b.1 != s.period),
                        last: p.idx + 1 == count,
                        ..unit(p, &step, ground, (at, axis.shift()), (rap, None))
                    };
                    unit.damaged = unit.damaged.or(lost);
                    if gone {
                        unit.broken = unit.broken.or(Some(UnjudgedWhy::Loss.into()));
                    }
                    let _ = e.step(&unit, entry.picture, None);
                    self.send(e, p.idx)?;
                    (self.progress)(s.end());
                    if Self::covered(e) {
                        return Ok(());
                    }
                }
            }
            Ok(())
        };
        let done = done();
        segments.extend(axis.finish());
        done
    }

    /// Échantillon `s` en Annexe B dans `buf` ; ses jeux d'avant vont aux modèles. Rend de combien sa taille
    /// peut différer de celle d'origine.
    fn sample(
        &self,
        source: &BmffAuSource,
        s: &BmffSample,
        (raw, buf): (&mut Vec<u8>, &mut Vec<u8>),
        e: &mut Engine,
        place: &mut FilePlace,
    ) -> Result<u64, Failed> {
        buf.clear();
        let conf = source.conf.entry(s.entry());
        if s.encrypted() || conf.is_some_and(|c| c.encrypted) {
            return Err(Failed::Sample(Reason::Encrypted));
        }
        source
            .read_sample(self.reader, s, raw)
            .and_then(|()| source.units(s, raw, buf, self.reader.stop()))
            .map_err(|err| match err {
                ma_io::IoError::InvalidData(_) => Failed::Sample(UnjudgedWhy::Unreadable.into()),
                err => Failed::Read(err),
            })?;
        let mut slack = 0;
        // Règle de l'indexation (`Pass::sample_head`).
        let due =
            (s.sync() || place.given.is_none()) && (place.given != Some(s.entry()) || place.inband);
        if let Some(c) = conf {
            let sets: Vec<u8> = c
                .params
                .iter()
                .filter(|p| !p.is_empty())
                .flat_map(|p| START_CODE.iter().chain(p))
                .copied()
                .collect();
            if due && !sets.is_empty() {
                e.models.sets(&sets);
                place.given = Some(s.entry());
                place.inband = false;
            }
            if s.sync() && !has_sets(e.models.codec(), buf) {
                slack += sets.len() as u64;
            }
        }
        let codec = e.models.codec();
        place.inband |= has_sets(codec, buf);
        if codec == Codec::Mpeg2 {
            return Ok(0);
        }
        let units = ma_es::units(codec, buf).count() as u64;
        Ok(slack + DELIMITER + units * START_CODE.len() as u64)
    }

    fn raw(
        &self,
        source: &EsAuSource,
        e: &mut Engine,
        from: Option<(u32, Vec<u8>)>,
        segments: &mut Vec<CurveSegmentRow>,
    ) -> Result<(), Stop> {
        let index = source.index();
        let count = index.published();
        let mut place = FilePlace::default();
        let mut first = 0;
        if let Some((idx, state)) = from {
            place = get(&state)?;
            first = idx;
        }
        let is_rap = |i| index.entry(i).is_some_and(|e| e.rap != RapKind::None);
        let access = (0..count).find(|&i| is_rap(i)).unwrap_or(0);
        let mut points = Checkpoints::new();
        points.next = points.next.saturating_add(place.next);
        let mut buf = Vec::new();
        let mut done = || -> Result<(), Stop> {
            for idx in first..count {
                (self.stopped)()?;
                if points.due(e.last.axis) {
                    self.checkpoint(e, &mut points, (idx, 0), &place)?;
                }
                let au = index
                    .au_on(ReadLane::Analysis, idx)?
                    .ok_or_else(|| self.missing(idx))?;
                let entry = index.entry(idx).ok_or_else(|| self.missing(idx))?;
                let size = au.end.saturating_sub(au.start);
                let big = size > ma_ts::MAX_AU_BYTES as u64;
                buf.clear();
                if !big {
                    buf.resize(usize::try_from(size).unwrap_or(0), 0);
                    read_full(self.reader, au.start, &mut buf)?;
                }
                // Octets que l'index n'a rattachés à aucune entrée.
                let lost = place.before.is_some_and(|b| au.start > b.0);
                let at = Spot {
                    idx,
                    seg: 0,
                    axis: place.next,
                };
                let unit = Unit {
                    at,
                    bytes: &buf,
                    slack: 0,
                    start_lost: None,
                    damaged: big.then_some(UnjudgedWhy::Unreadable.into()),
                    broken: lost.then_some(UnjudgedWhy::Loss.into()),
                    rebased: false,
                    joined: false,
                    before: (idx < access).then_some(UnjudgedWhy::BeforeAccess),
                    start: idx == access,
                    rap: is_rap(idx),
                    last: idx + 1 == count,
                    dts: None,
                    pts: None,
                    carried: (false, false),
                    managed: None,
                };
                let _ = e.step(&unit, entry.picture, None);
                let picture = e.models.decl().and_then(params::picture);
                let picture = picture.map_or(PICTURE, seconds).max(1);
                // Durée codée en trames, deux par image ; inconnue : une image.
                let shown = i64::from(if au.display_fields == 0 {
                    2
                } else {
                    au.display_fields
                });
                place.next = place.next.saturating_add(picture.saturating_mul(shown) / 2);
                place.before = Some((au.end, 0));
                self.send(e, idx)?;
                (self.progress)(au.end);
                if Self::covered(e) {
                    return Ok(());
                }
            }
            Ok(())
        };
        let done = done();
        segments.push(CurveSegmentRow {
            segment: 0,
            start: AxisTime(0),
            end: AxisTime(place.next),
            cause: BreakCause::Start.code().to_owned(),
            first_idx: 0,
            cadence: None,
        });
        done
    }

    /// Courbes attendues de cette vidéo, et pourquoi elles peuvent manquer.
    fn absent(&self, out: &Out, said: &[Message]) -> Vec<(CurveId, String)> {
        let of = |g| out.most_left(g).map(str::to_owned);
        let mut all = Vec::new();
        let none = "no-arrival".to_owned();
        let ts = matches!(self.target, Target::Ts { .. });
        let tstd = if ts {
            of(Group::Tstd).unwrap_or(none)
        } else {
            none
        };
        for id in [CurveId::Tb, CurveId::Mb, CurveId::Eb] {
            all.push((id, tstd.clone()));
        }
        let cpb = CurveId::Cpb {
            vcl: false,
            index: 0,
        };
        let no_hrd = said.iter().find_map(|m| match m.id {
            id if id == messages::NO_HRD.def.id => Some("no-hrd"),
            id if id == messages::HRD_NO_SEI.def.id => Some("no-sei"),
            _ => None,
        });
        let no_hrd = no_hrd.map(str::to_owned).or_else(|| of(Group::Cpb));
        // Un HRD VCL seul a sa propre courbe.
        if let Some(why) = no_hrd.filter(|_| !out.has_cpb()) {
            all.push((cpb, why));
        }
        let rest = [
            (CurveId::Dpb, Group::Dpb),
            (CurveId::Vbv, Group::Vbv),
            (CurveId::CpbEstimated, Group::Estimated),
        ];
        all.extend(rest.into_iter().filter_map(|(id, g)| Some((id, of(g)?))));
        all
    }
}

/// Échantillon qui ne se juge pas.
enum Failed {
    Sample(Reason),
    Read(ma_io::IoError),
}

const CODECS: [Codec; 3] = [Codec::H264, Codec::Hevc, Codec::Mpeg2];

fn get<T: Wire>(mut state: &[u8]) -> Result<T, Stop> {
    T::get(&mut state).ok_or(Stop::Failed(CheckError::Panicked))
}

/// [`blocks`], à partir de l'image `first`.
fn ranges(first: u32, count: u32) -> impl Iterator<Item = std::ops::Range<u32>> {
    blocks(count.saturating_sub(first))
        .map(move |r| r.start + first..r.end + first)
        .inspect(|r| debug_assert!(r.len() <= PAGE as usize))
}

/// Faits communs au TS et au MP4.
fn unit<'a>(
    p: &Pic,
    step: &Step,
    ground: &Ground,
    (at, shift): (Spot, Option<i64>),
    (rap, lost): (bool, Option<UnjudgedWhy>),
) -> Unit<'a> {
    let access = ground.access;
    let capped = (step.unjudged == Some(UnjudgedWhy::TooManySegments))
        .then_some(UnjudgedWhy::TooManySegments);
    let damaged = capped
        .or(p.damaged.then_some(UnjudgedWhy::Damaged))
        .or(lost);
    let broken = match step.cut {
        Cut::Hole(why) if !p.damaged => Some(why),
        _ => None,
    };
    let on = |t: i64| to_ticks(t, p.time_base).saturating_add(shift.unwrap_or(0));
    let own = p.doubt() == Doubt::None;
    Unit {
        at,
        bytes: &[],
        slack: 0,
        start_lost: p.start_lost,
        damaged: damaged.map(Reason::from),
        broken: broken.map(Reason::from),
        rebased: step.entered && p.idx > 0,
        joined: false,
        before: (p.idx < access.idx).then_some(access.before),
        start: p.idx == access.idx,
        rap,
        last: false,
        dts: p.dts.map(on),
        pts: Some(on(p.pts)),
        carried: match p.stamps {
            Some(s) => (own && s.dts(), own && s.pts()),
            None => (p.dts.is_some(), true),
        },
        managed: None,
    }
}

fn located(au: &AuInfo) -> Place {
    Place {
        offset: au.start.packet_offset,
        packet: Some(au.packet_index),
    }
}

/// Ce que la PMT dit de l'image ; `None` : elle change pendant l'image.
fn declared(index: &TsIndex, pid: u16, au: &AuInfo) -> Option<Declared> {
    let (from, to) = (au.start.packet_offset, au.end.packet_offset);
    let video = index.video_descriptors_between(pid, from, to)?;
    let timing = index.timing_descriptors_between(pid, from, to)?;
    let avc = video.avc.map(|d| d.still_present);
    let still = avc.or(video.hevc.map(|d| d.still_present));
    // `still_picture_flag` à 0 n'exclut pas les images fixes (H.222.0 §2.6.3).
    let mpeg2 = timing.stream.filter(|d| d.still_picture).map(|_| true);
    Some(Declared {
        timing,
        still: still.or(mpeg2),
    })
}

/// `au` est une image d'accès, et la suivante en est une aussi, ou n'est pas sûre : elle est peut-être seule
/// dans sa séquence. `next` : la suivante, et si c'est une image d'accès ; `None` : fin du flux.
fn alone(au: &AuInfo, next: Option<(&AuInfo, bool)>) -> Option<Alone> {
    let Some((next, rap)) = next else {
        return Some(Alone(None));
    };
    let ends = au.ends.end_of_seq || rap || next.damaged;
    let sure = !next.damaged && !next.pts_estimated;
    // PTS du flux, sur 33 bits.
    let gap = (next.pts_raw - au.pts_raw).rem_euclid(1 << 33);
    ends.then_some(Alone(sure.then_some(gap)))
}
