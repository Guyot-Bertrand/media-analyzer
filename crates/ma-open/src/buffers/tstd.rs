//! T-STD d'une vidéo de TS : quels octets lui donner, quand, et à quel instant retirer chaque image.
//!
//! Un modèle vaut pour un tronçon et des paramètres. Il commence au premier octet d'une image entière et
//! datée, et finit à la première qui ne l'est pas.

use std::mem;

use ma_buffer::messages::Reason;
use ma_buffer::wire::{Wire, open, seal, wire};
use ma_buffer::{Au, Entry, STILL_DELAY, Sink as _, Transfer, Tstd, TstdParams};
use ma_core::{Codec, STAMP_TOLERANCE, UnjudgedWhy};
use ma_timing::{Reading, margin};

use super::models::{Digest, Part};
use super::out::{Channel, Event, Group, Kind, Out, Spot, Tap};
use super::params::{self, Declared};

const VERSION: u32 = u32::from_le_bytes(*b"tst1");
/// Paquets d'une image au plus ; au-delà, son modèle s'arrête. La plus grosse image de l'index en a moins,
/// sauf paquets presque vides.
pub(super) const MAX_BATCH: usize = 1 << 18;

/// Paquet de la vidéo, daté.
#[derive(Debug, Clone, Copy)]
pub(super) struct Fed {
    /// Ses instants sont dans la base de temps de `seg`.
    pub entry: Entry,
    /// Rang de son premier octet de charge dans la vidéo.
    pub rank: u64,
    /// `None` : aucun instant.
    pub seg: Option<u32>,
    /// Déjà donné avec l'image d'avant.
    pub given: bool,
}

impl Fed {
    fn end(&self) -> u64 {
        self.rank + u64::from(self.entry.payload)
    }

    /// Instant de l'octet de charge `rank`.
    fn at(&self, rank: u64) -> i64 {
        let e = &self.entry;
        let last = i64::from(e.bytes) - 1;
        let back = i64::try_from(self.end() - 1 - rank).unwrap_or(0);
        e.t1 - (e.t1 - e.t0) * back / last.max(1)
    }

    /// Sans les octets de charge hors de `[from, to]`.
    fn trimmed(mut self, from: u64, to: u64) -> Fed {
        let (first, end) = (self.rank.max(from), self.end().min(to.saturating_add(1)));
        if first > self.rank {
            self.entry.pes_header = 0;
        }
        self.entry.payload = u16::try_from(end.saturating_sub(first)).unwrap_or(0);
        self.rank = first;
        self
    }
}

impl Wire for Fed {
    fn put(&self, out: &mut Vec<u8>) {
        let e = &self.entry;
        (e.t0, e.t1).put(out);
        (e.bytes, e.pes_header).put(out);
        (e.payload, e.duplicate).put(out);
        (e.decode_idx, e.judged).put(out);
        (self.rank, self.seg).put(out);
        self.given.put(out);
    }

    fn get(from: &mut &[u8]) -> Option<Fed> {
        let ((t0, t1), (bytes, pes_header)) = (Wire::get(from)?, Wire::get(from)?);
        let ((payload, duplicate), (decode_idx, judged)) = (Wire::get(from)?, Wire::get(from)?);
        let (rank, seg) = Wire::get(from)?;
        Some(Fed {
            entry: Entry {
                t0,
                t1,
                bytes,
                pes_header,
                payload,
                duplicate,
                decode_idx,
                judged,
            },
            rank,
            seg,
            given: Wire::get(from)?,
        })
    }
}

/// Image, telle que la lecture la voit.
#[derive(Debug, Clone, Copy)]
pub(super) struct Shot {
    pub at: Spot,
    /// Rangs de son premier et de son dernier octets.
    pub bytes: (u64, u64),
    /// DTS (90 kHz), et le même instant sur l'axe.
    pub dts: Option<(i64, i64)>,
    /// Marge de `buf-late`, pour que les deux règles se raccordent.
    pub margin: Reading,
    pub trick: bool,
    pub pmt: Option<Declared>,
    /// Peut-être seule dans sa séquence : écart de son PTS à celui de la suivante (90 kHz), s'il est connu.
    pub alone: Option<Alone>,
}

/// Image d'accès dont la séquence peut finir avec elle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Alone(pub Option<i64>);

impl Alone {
    /// Une image fixe est suivie deux périodes plus tard au moins (H.222.0 §2.1.139), à l'arrondi du PTS près.
    fn still(self, decl: &ma_es::BufferDecl) -> bool {
        let period = params::picture(decl).map(super::models::seconds);
        self.0
            .zip(period)
            .is_none_or(|(gap, period)| gap.saturating_add(1).saturating_mul(300) >= 2 * period)
    }
}

/// Image à retirer ; ses rangs partent du premier octet du modèle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Leaving {
    decode_idx: u32,
    end: u64,
    removal: i64,
    judged: bool,
    on_time: bool,
    maybe_still: bool,
}
wire!(Leaving {
    decode_idx,
    end,
    removal,
    judged,
    on_time,
    maybe_still
});

/// Image dont l'intervalle de la suivante n'est pas encore connu.
struct Held {
    batch: Vec<Fed>,
    aus: Vec<Leaving>,
    end: u64,
    at: Spot,
}

/// Dernier code de début d'image MPEG-2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Code {
    /// Rang de son dernier octet, et son entrée.
    rank: u64,
    t: i64,
    /// Octets d'avant lui, au début du modèle : ils entrent au même débit.
    lead: u64,
}
wire!(Code { rank, t, lead });

struct Live {
    model: Tstd,
    params: TstdParams,
    seg: u32,
    /// Instant de l'axe − instant du modèle.
    shift: i64,
    /// Rang dans la vidéo de son premier octet.
    base: u64,
    held: Option<Held>,
    code: Option<Code>,
    /// Instant de l'axe du dernier paquet donné depuis la reprise.
    reached: Option<i64>,
}

#[derive(Default)]
pub(super) struct Track {
    live: Option<Live>,
    /// Derniers paquets donnés : ils peuvent porter le début de l'image suivante.
    tail: Vec<Fed>,
    tap: Tap,
}

fn leave(out: &mut Out, why: impl Into<Reason>, at: Spot) {
    let why = why.into();
    for g in Group::TSTD {
        out.leave(g, why, at);
    }
}

impl Track {
    pub(super) fn new(out: &Out) -> Track {
        Track {
            tap: out.tap(),
            ..Track::default()
        }
    }

    /// Image suivante, et les paquets reçus depuis la fin de la précédente.
    pub(super) fn picture(
        &mut self,
        shot: &Shot,
        digest: &Digest,
        mut batch: Vec<Fed>,
        last: bool,
        out: &mut Out,
    ) {
        let start = shot.bytes.0;
        // Le paquet partagé avec l'image d'avant, s'il faut repartir ici.
        let mut own = mem::take(&mut self.tail);
        own.retain(|f| f.end() > start && f.entry.payload > 0);
        for f in &mut own {
            f.given = true;
        }
        own.append(&mut batch);
        let from = own.iter().rposition(|f| f.entry.payload > 0).unwrap_or(0);
        self.tail = own[from..].to_vec();
        if let Err(why) = self.advance(shot, digest, own, out) {
            self.close(last, shot.at, out);
            leave(out, why, shot.at);
        }
    }

    fn advance(
        &mut self,
        shot: &Shot,
        digest: &Digest,
        batch: Vec<Fed>,
        out: &mut Out,
    ) -> Result<(), Reason> {
        let at = shot.at;
        let (decl, parts) = digest.as_ref().map_err(|why| *why)?;
        if batch.len() > MAX_BATCH {
            return Err(UnjudgedWhy::Backlog.into());
        }
        let delay = parts.iter().all(|p| p.delay.is_some_and(|d| d != 0xFFFF));
        // Descripteurs qui changent pendant l'image : la méthode elle-même est inconnue.
        let pmt = shot.pmt.ok_or(UnjudgedWhy::NoSchedule)?;
        let params = params::tstd(decl, pmt, shot.trick, delay)?;
        let (start, end) = shot.bytes;
        let carries = |f: &&Fed| f.entry.payload > 0 && f.rank <= end && f.end() > start;
        let undated = match shot.margin {
            Reading::Unjudged(why) => why,
            _ => UnjudgedWhy::BeforePcr,
        };
        let finish = batch.iter().rev().find(carries).copied();
        let finish = finish.ok_or(UnjudgedWhy::Damaged)?;
        let seg = finish.seg.ok_or(undated)?;
        let whole = batch.iter().filter(carries).all(|f| f.seg == Some(seg));
        let codec = decl.facts.codec();
        let same = |l: &Live| l.seg == seg && l.params == params;
        if !self.live.as_ref().is_some_and(same) {
            self.close(false, at, out);
        }
        if !whole {
            return Err(match shot.margin {
                Reading::Unjudged(why @ UnjudgedWhy::Loss) => why,
                _ => UnjudgedWhy::ClockBreak,
            }
            .into());
        }
        let arrival = finish.at(end);
        let schedule = params.transfer == Transfer::Schedule;
        if schedule && codec != Codec::Mpeg2 && parts.iter().any(|p| p.arrival.is_none()) {
            return Err(UnjudgedWhy::NoSchedule.into());
        }
        let removal = match (shot.dts, &self.live) {
            (Some((dts, _)), _) => arrival + margin(arrival, dts),
            (None, Some(live)) => at.axis - live.shift,
            (None, None) => return Err(UnjudgedWhy::NoStamp.into()),
        };
        if self.live.is_none() {
            let axis = shot.dts.map_or(at.axis, |d| d.1);
            out.open(Channel::Tstd, Kind::Tstd(params), codec);
            self.live = Some(Live {
                model: Tstd::new(params),
                params,
                seg,
                shift: axis - removal,
                base: start,
                held: None,
                code: None,
                reached: None,
            });
        }
        let Some(live) = &mut self.live else {
            return Ok(());
        };
        if schedule {
            live.plan(codec, (start, end), removal, parts);
        }
        let aus = leaving(shot, params, removal, (decl, parts), &batch, live.base, out);
        let now = Held {
            batch,
            aus,
            end,
            at,
        };
        if schedule {
            // Ses derniers paquets portent aussi le début de la suivante, encore sans intervalle.
            if let Some(before) = live.held.replace(now) {
                live.feed(&before, None, &mut self.tap, out);
            }
        } else {
            live.feed(&now, None, &mut self.tap, out);
        }
        Ok(())
    }

    /// Fin du modèle ; `at_end` : le flux finit là.
    pub(super) fn close(&mut self, at_end: bool, at: Spot, out: &mut Out) {
        let Some(mut live) = self.live.take() else {
            return;
        };
        if let Some(held) = live.held.take() {
            // L'image suivante n'aura pas de modèle ici : ses octets n'ont pas à entrer.
            let end = held.end;
            live.feed(&held, Some((end, at_end)), &mut self.tap, out);
        }
        let (seg, shift) = (live.seg, live.shift);
        live.model.finish(&mut self.tap);
        out.take(Channel::Tstd, &mut self.tap, at, |e| place(e, seg, shift));
    }

    /// Le modèle en cours a reçu tous les paquets jusqu'à l'instant `t` de l'axe.
    pub(super) fn past(&self, t: i64) -> bool {
        let live = self.live.as_ref();
        live.is_none_or(|l| l.reached.is_some_and(|r| r > t))
    }

    pub(super) fn save(&self) -> Vec<u8> {
        seal(VERSION, |b| {
            self.tail.put(b);
            self.live.is_some().put(b);
            if let Some(l) = &self.live {
                l.model.save().put(b);
                l.params.put(b);
                (l.seg, l.shift).put(b);
                l.base.put(b);
                l.code.put(b);
                l.held.is_some().put(b);
                if let Some(h) = &l.held {
                    h.batch.put(b);
                    h.aus.put(b);
                    (h.end, h.at.idx).put(b);
                    (h.at.seg, h.at.axis).put(b);
                }
            }
        })
    }

    pub(super) fn resume(codec: Codec, b: &[u8], out: &mut Out) -> Option<Track> {
        let mut from = open(VERSION, b)?;
        let b = &mut from;
        let mut track = Track {
            tail: Wire::get(b)?,
            ..Track::new(out)
        };
        if bool::get(b)? {
            let model = Tstd::restore(&Vec::get(b)?)?;
            let params = Wire::get(b)?;
            let (seg, shift) = Wire::get(b)?;
            let (base, code) = (Wire::get(b)?, Wire::get(b)?);
            let held = if bool::get(b)? {
                let (batch, aus) = (Wire::get(b)?, Wire::get(b)?);
                let ((end, idx), (seg, axis)) = (Wire::get(b)?, Wire::get(b)?);
                let at = Spot { idx, seg, axis };
                Some(Held {
                    batch,
                    aus,
                    end,
                    at,
                })
            } else {
                None
            };
            out.open(Channel::Tstd, Kind::Tstd(params), codec);
            track.live = Some(Live {
                model,
                params,
                seg,
                shift,
                base,
                held,
                code,
                reached: None,
            });
        }
        b.is_empty().then_some(track)
    }
}

impl Live {
    /// Entrée dans EB des octets de l'image, avant tout paquet qui les porte.
    fn plan(&mut self, codec: Codec, (start, end): (u64, u64), removal: i64, parts: &[Part]) {
        let (base, shift) = (self.base, self.shift);
        if codec != Codec::Mpeg2 {
            let mut from = start;
            for (n, p) in parts.iter().enumerate() {
                let to = if n + 1 == parts.len() {
                    end
                } else {
                    (from + u64::from(p.bytes)).saturating_sub(1).min(end)
                };
                if let Some((t0, t1)) = p.arrival.filter(|_| to >= from) {
                    self.model
                        .schedule(from - base, to - base, t0 - shift, t1 - shift);
                }
                from = to + 1;
            }
            return;
        }
        // `vbv_delay` va d'un code de début d'image au suivant (H.222.0 §2.4.2.3).
        let [p] = parts else {
            // Deux codes, un seul délai sûr.
            self.code = None;
            return;
        };
        let Some(delay) = p.delay.filter(|_| p.header > 0) else {
            self.code = None;
            return;
        };
        let rank = start + u64::from(p.header) - 1;
        let t = removal - i64::from(delay) * 300;
        if let Some(c) = self.code.filter(|c| c.rank < rank) {
            let bytes = i64::try_from(rank - c.rank).unwrap_or(i64::MAX);
            let lead = i64::try_from(c.lead).unwrap_or(0);
            let before = i128::from(t - c.t) * i128::from(lead) / i128::from(bytes);
            let t0 = c.t - i64::try_from(before).unwrap_or(0);
            let from = c.rank + 1 - c.lead - base;
            self.model.schedule(from, rank - base, t0, t);
        }
        let first = start == base;
        self.code = Some(Code {
            rank,
            t,
            lead: if first { p.header.into() } else { 0 },
        });
    }

    /// Donne les paquets, et chaque image aussitôt après celui qui la finit. `cut` : dernier rang à donner,
    /// et si le flux finit là.
    fn feed(&mut self, h: &Held, cut: Option<(u64, bool)>, tap: &mut Tap, out: &mut Out) {
        let mut aus = h.aus.iter().peekable();
        let to = cut.map_or(u64::MAX, |c| c.0);
        for f in &h.batch {
            if tap.stopped() {
                break;
            }
            let starts = f.given && f.rank < self.base && f.end() > self.base;
            let other = f.seg != Some(self.seg);
            if other || (f.given && !starts) || (f.entry.payload > 0 && f.end() <= self.base) {
                continue;
            }
            let f = f.trimmed(self.base, to);
            let entry = Entry {
                decode_idx: h.at.idx,
                ..f.entry
            };
            self.model.packet(&entry, tap);
            self.reached = Some(entry.t0.saturating_add(self.shift));
            while let Some(a) = aus.next_if(|a| self.base + a.end < f.end()) {
                let au = Au {
                    decode_idx: a.decode_idx,
                    payload_end: a.end,
                    removal: a.removal,
                    judged: a.judged,
                    on_time: a.on_time,
                    maybe_still: a.maybe_still,
                };
                self.model.access_unit(&au, tap);
            }
        }
        if cut.is_some_and(|c| c.1) {
            // Le débit d'entrée de la dernière image dépend d'une suivante, qui n'existe pas.
            for e in &mut tap.0 {
                if let Event::Unjudged(why @ UnjudgedWhy::NoSchedule, _) = e {
                    *why = UnjudgedWhy::StreamEdge;
                }
            }
        }
        let (seg, shift) = (self.seg, self.shift);
        out.take(Channel::Tstd, tap, h.at, |e| place(e, seg, shift));
    }
}

/// Retrait de chaque image codée de l'entrée ; dit ce qui n'en est pas jugé.
fn leaving(
    shot: &Shot,
    params: TstdParams,
    removal: i64,
    (decl, parts): (&ma_es::BufferDecl, &[Part]),
    batch: &[Fed],
    base: u64,
    out: &mut Out,
) -> Vec<Leaving> {
    let at = shot.at;
    let (start, end) = shot.bytes;
    let pair = parts.len() > 1;
    let mut why = match shot.margin {
        Reading::Unjudged(UnjudgedWhy::UnknownByte | UnjudgedWhy::SecondField) => None,
        Reading::Unjudged(why) => Some(why),
        _ => None,
    };
    if shot.trick {
        why = Some(UnjudgedWhy::TrickMode);
    } else if shot.dts.is_none() {
        why = Some(UnjudgedWhy::NoStamp);
    }
    if let Some(why) = why {
        leave(out, why, at);
    }
    let quiet = shot.pmt.is_none_or(|p| p.still.is_none());
    let maybe = quiet && shot.alone.is_some_and(|a| a.still(decl));
    let of = |f: &&Fed| f.entry.payload > 0 && f.rank <= start && f.end() > start;
    let entered = batch.iter().find(of).map(|f| f.at(start));
    // Séjour qu'une image fixe peut avoir, et aucune autre.
    let long = params.max_delay..=STILL_DELAY + i64::from(params.tolerance.delay);
    let maybe_still = maybe && entered.is_some_and(|t| long.contains(&(removal - t)));
    let mut all = Vec::with_capacity(parts.len());
    for n in 0..parts.len() {
        let rest: u64 = parts[n + 1..].iter().map(|p| u64::from(p.bytes)).sum();
        let last = end.saturating_sub(rest);
        let step = match n {
            0 => Some(0),
            _ => field(decl, parts, n),
        };
        if why.is_none() && step.is_none() {
            leave(out, UnjudgedWhy::SecondField, at);
        }
        let judged = why.is_none() && step.is_some();
        let removal = removal.saturating_add(step.unwrap_or(0));
        let on_time = match shot.margin {
            Reading::Value(v) if !pair => v >= -i64::from(STAMP_TOLERANCE),
            Reading::Unjudged(UnjudgedWhy::UnknownByte) if !pair => false,
            _ => {
                let of = |f: &&Fed| f.entry.payload > 0 && f.rank <= last && f.end() > last;
                let arrival = batch.iter().find(of).map(|f| f.at(last));
                arrival.is_some_and(|a| a <= removal.saturating_add(STAMP_TOLERANCE.into()))
            }
        };
        if judged {
            out.judge(Group::Tstd);
            if maybe_still {
                out.leave(Group::Delay, Reason::MaybeStill, at);
            } else {
                out.judge(Group::Delay);
            }
            if params.low_delay {
                out.leave(Group::Late, UnjudgedWhy::LowDelay, at);
            } else if on_time || matches!(shot.margin, Reading::Value(_)) && !pair {
                // En retard, elle a déjà son message `buf-late`.
                out.judge(Group::Late);
            } else {
                let why = if pair {
                    UnjudgedWhy::SecondField
                } else {
                    UnjudgedWhy::UnknownByte
                };
                out.leave(Group::Late, why, at);
            }
        }
        all.push(Leaving {
            decode_idx: at.idx,
            end: last - base,
            removal,
            judged,
            on_time,
            maybe_still,
        });
    }
    all
}

/// Du retrait du premier champ à celui du second.
fn field(decl: &ma_es::BufferDecl, parts: &[Part], n: usize) -> Option<i64> {
    let declared = parts[n]
        .decode
        .zip(parts[0].decode)
        .map(|(second, first)| second - first);
    let steady = decl.facts.codec() == Codec::Mpeg2 || decl.fixed.is_some();
    let half = params::picture(decl).filter(|_| steady);
    declared
        .filter(|d| *d > 0)
        .or(half.map(|p| super::models::seconds(p) / 2))
}

fn place(e: &Event, seg: u32, shift: i64) -> Option<(u32, i64)> {
    let (Event::Level(_, t, _) | Event::Fault(_, _, t, _)) = e else {
        return None;
    };
    Some((seg, t.saturating_add(shift)))
}
