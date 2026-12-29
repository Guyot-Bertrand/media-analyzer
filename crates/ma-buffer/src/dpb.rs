//! Occupation du DPB (H.264 §8.2.5 et annexe C ; H.265 §8.3.2 et annexe C).
//!
//! Une image reste dans le DPB tant qu'elle sert de référence ou qu'elle attend sa sortie. L'instant de
//! sortie vient du HRD, ou des horodatages dans un flux de transport, où ils en tiennent lieu (H.222.0
//! §2.14.3.1 et §2.17.2). Ailleurs, rien ne le donne : le DPB suit l'ordre de sortie seul (H.264 §C.4,
//! H.265 §C.5) et sort une image quand la place manque. Il ne la sort jamais plus tôt que ne le ferait
//! un flux conforme : ce qui n'y tient pas ne tient à aucun instant de sortie.

use ma_core::{KeptRef, Marking, Mmco, PictureRefs, STAMP_TOLERANCE, UnjudgedWhy};

use crate::messages::DPB_OVERFLOW;
use crate::wire::{Wire, open, seal, wire};
use crate::{Buf, HRD_UNITS, NoModel, Sink};

/// Plus grand DPB de la norme (`MaxDpbFrames`, `MaxDpbSize`).
const MAX_SIZE: u32 = 16;
/// Images gardées au plus : au-delà, leurs instants de sortie n'ont plus de sens.
const MAX_KEPT: usize = 64;

/// D'où viennent les instants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DpbClock {
    /// HRD ([`crate::HrdTimes`]) : exacts.
    Hrd,
    /// DTS et PTS d'un flux de transport, à [`STAMP_TOLERANCE`] près, en faveur du flux.
    Stamps,
    /// Aucun : l'ordre de sortie seul.
    Order,
}

/// Image codée, dans l'ordre de décodage.
#[derive(Debug, Clone, Copy)]
pub struct DpbPicture<'a> {
    pub decode_idx: u32,
    pub refs: &'a PictureRefs,
    /// Retrait du CPB et sortie du DPB, en 1/[`HRD_UNITS`] de tick de 27 MHz. Un second champ sans
    /// instants prend ceux du premier. [`DpbClock::Order`] : `removal` ne sert qu'à dater les résultats.
    pub removal: Option<i128>,
    pub output: Option<i128>,
    /// Point d'accès : le jugement peut commencer, ou reprendre, ici. Une IDR, et une IRAP qui ouvre une
    /// séquence HEVC, le permettent toujours.
    pub access: bool,
}

/// Place du DPB : une trame, une paire de champs ou un champ seul. Bits des champs : 1 haut, 2 bas.
#[allow(clippy::struct_field_names)] // `frame_num` est le nom de la norme
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Frame {
    /// Champs qui servent de référence à court terme, et à long terme.
    short: u8,
    long: u8,
    frame_num: u32,
    long_idx: u32,
    poc: i32,
    /// Sortie, en 1/[`HRD_UNITS`] de tick.
    output: i128,
    /// Elle attend cette sortie.
    waiting: bool,
    /// Premier champ : l'image suivante peut le compléter.
    open: bool,
}
wire!(Frame {
    short,
    long,
    frame_num,
    long_idx,
    poc,
    output,
    waiting,
    open
});

#[derive(Debug, Clone)]
struct State {
    frames: Vec<Frame>,
    /// Pourquoi rien n'est jugé, si c'est le cas, et si c'est dit.
    idle: Option<UnjudgedWhy>,
    said: bool,
    /// H.264 : toutes les références à long terme sont connues.
    complete: bool,
    /// Dernier retrait.
    last: i128,
    /// Ordre seul : `PicOrderCnt` de la dernière image sortie de la séquence.
    left: Option<i32>,
}
wire!(State {
    frames,
    idle,
    said,
    complete,
    last,
    left
});

/// Simulation d'une séquence codée. Une séquence de taille différente demande un nouveau DPB : le
/// précédent se vide (H.264 §C.4.4).
#[derive(Debug, Clone)]
pub struct Dpb {
    size: u32,
    max_refs: u32,
    clock: DpbClock,
    s: State,
}

const VERSION: u32 = u32::from_le_bytes(*b"dpb1");

impl Wire for DpbClock {
    fn put(&self, out: &mut Vec<u8>) {
        out.push(*self as u8);
    }

    fn get(from: &mut &[u8]) -> Option<DpbClock> {
        [DpbClock::Hrd, DpbClock::Stamps, DpbClock::Order]
            .get(usize::from(u8::get(from)?))
            .copied()
    }
}

impl Frame {
    fn used(&self) -> bool {
        self.short | self.long != 0
    }

    /// `FrameNumWrap` vu d'une image de numéro `current` (8-27).
    fn wrapped(&self, current: u32, max: u32) -> i64 {
        i64::from(self.frame_num)
            - if self.frame_num > current {
                i64::from(max)
            } else {
                0
            }
    }
}

impl Dpb {
    /// `size` : taille déclarée ou tirée du niveau, en images (0 vaut 1, H.264 §E.2.1) ; `max_refs` :
    /// `max_num_ref_frames`, sans effet en HEVC.
    ///
    /// # Errors
    /// [`NoModel::DpbTooLarge`] : plus que la norme n'admet, rien n'est simulé.
    pub fn new(size: u32, max_refs: u32, clock: DpbClock) -> Result<Dpb, NoModel> {
        if size > MAX_SIZE {
            return Err(NoModel::DpbTooLarge);
        }
        Ok(Dpb {
            size: size.max(1),
            max_refs: max_refs.clamp(1, MAX_SIZE),
            clock,
            s: State {
                frames: Vec::new(),
                idle: Some(UnjudgedWhy::BeforeAccess),
                said: false,
                complete: false,
                last: 0,
                left: None,
            },
        })
    }

    /// D'où viennent ses instants.
    #[must_use]
    pub fn clock(&self) -> DpbClock {
        self.clock
    }

    /// Image suivante. Niveaux ([`Buf::Dpb`], en images) : avant elle, puis avec elle.
    pub fn push(&mut self, p: &DpbPicture<'_>, out: &mut dyn Sink) {
        let resets = match &p.refs.marking {
            Marking::Idr { .. } | Marking::Irap { .. } => true,
            Marking::Adaptive(ops) => ops.contains(&Mmco::DropAll),
            _ => false,
        };
        let hevc = matches!(p.refs.marking, Marking::Irap { .. } | Marking::Keep(_));
        let timed = self.clock != DpbClock::Order;
        let tolerance = match self.clock {
            DpbClock::Stamps => i128::from(STAMP_TOLERANCE) * HRD_UNITS,
            _ => 0,
        };
        let back = |at: i128| timed && at.saturating_add(tolerance) < self.s.last;
        if self.s.idle.is_none() && p.removal.is_some_and(back) {
            // Les sorties en attente sont dans l'ancienne base.
            self.skip(UnjudgedWhy::ClockBreak, p.decode_idx, out);
        }
        if let Some(why) = self.s.idle {
            // Une référence inconnue le reste jusqu'à une remise à zéro.
            if !(resets || p.access && why != UnjudgedWhy::UnknownRefs) {
                self.say(why, p.decode_idx, out);
                return;
            }
            self.s.idle = None;
            self.s.frames.clear();
            self.s.left = None;
            self.s.complete = false;
        }
        self.s.complete |= resets || hevc;
        let Some((now, output)) = self.times(p) else {
            let why = match self.clock {
                DpbClock::Stamps => UnjudgedWhy::NoStamp,
                _ => UnjudgedWhy::NoSchedule,
            };
            self.skip(why, p.decode_idx, out);
            return;
        };
        self.s.last = now;
        if let Marking::Adaptive(ops) = &p.refs.marking {
            let long = |op: &Mmco| !matches!(op, Mmco::DropShort(_) | Mmco::DropAll);
            if !self.s.complete && ops.iter().any(long) {
                self.skip(UnjudgedWhy::UnknownRefs, p.decode_idx, out);
                return;
            }
        }
        // Sortie au plus tard à cet instant : la place est libre.
        let horizon = now.saturating_add(tolerance);

        self.infer(p.refs, horizon);
        let drops = match p.refs.marking {
            Marking::Idr {
                no_output_of_prior, ..
            }
            | Marking::Irap { no_output_of_prior } => no_output_of_prior,
            _ => false,
        };
        if drops {
            self.s.frames.clear();
        }
        if resets && !timed {
            // §C.4.4 : tout sort avant l'image.
            for f in &mut self.s.frames {
                f.waiting = false;
            }
            self.s.left = None;
        }
        let long_idx = self.mark(p.refs);
        self.purge(horizon);
        let t = clamp(now.div_euclid(HRD_UNITS));
        let held = self.s.frames.len() as u64;
        out.held(Buf::Dpb, p.decode_idx, Some(held));
        out.level(Buf::Dpb, t, held);
        self.store(p, long_idx, (now, output, horizon), t, out);
        out.level(Buf::Dpb, t, self.s.frames.len() as u64);
        if self.s.frames.len() > MAX_KEPT {
            self.skip(UnjudgedWhy::Backlog, p.decode_idx, out);
        }
    }

    /// Image `decode_idx` perdue, abîmée, illisible ou sans instant sûr : plus rien n'est jugé jusqu'à un
    /// point d'accès. Dit une fois.
    pub fn skip(&mut self, why: UnjudgedWhy, decode_idx: u32, out: &mut dyn Sink) {
        if self.s.idle.is_none() {
            self.s.said = false;
        }
        if !self.s.said {
            self.s.idle = Some(why);
        }
        self.say(why, decode_idx, out);
    }

    fn say(&mut self, why: UnjudgedWhy, decode_idx: u32, out: &mut dyn Sink) {
        if !std::mem::replace(&mut self.s.said, true) {
            out.unjudged(why, decode_idx, clamp(self.s.last.div_euclid(HRD_UNITS)));
        }
    }

    #[must_use]
    pub fn save(&self) -> Vec<u8> {
        seal(VERSION, |out| {
            self.size.put(out);
            self.max_refs.put(out);
            self.clock.put(out);
            self.s.put(out);
        })
    }

    /// `None` : octets abîmés, ou écrits par une autre version.
    #[must_use]
    pub fn restore(b: &[u8]) -> Option<Dpb> {
        let mut from = open(VERSION, b)?;
        let dpb = Dpb {
            size: u32::get(&mut from)?,
            max_refs: u32::get(&mut from)?,
            clock: DpbClock::get(&mut from)?,
            s: State::get(&mut from)?,
        };
        from.is_empty().then_some(dpb)
    }

    /// Retrait et sortie ; `None` s'ils manquent.
    fn times(&self, p: &DpbPicture<'_>) -> Option<(i128, i128)> {
        if self.clock == DpbClock::Order {
            return Some((p.removal.unwrap_or(self.s.last), 0));
        }
        match (p.removal, p.output) {
            (Some(removal), Some(output)) => Some((removal, output)),
            _ if p.refs.second_field => {
                let first = self.s.frames.iter().find(|f| f.open);
                // Premier champ déjà sorti : le second l'est avec lui.
                Some((self.s.last, first.map_or(self.s.last, |f| f.output)))
            }
            _ => None,
        }
    }

    /// Images « non existantes » (H.264 §8.2.5.2) : seules les dernières peuvent rester.
    fn infer(&mut self, p: &PictureRefs, horizon: i128) {
        let max = p.max_frame_num.max(1);
        for back in (1..=p.missing.min(self.max_refs)).rev() {
            let frame_num =
                (u64::from(p.frame_num) + u64::from(max) - u64::from(back % max)) % u64::from(max);
            let frame_num = u32::try_from(frame_num).unwrap_or(0);
            self.slide(frame_num, max);
            self.purge(horizon);
            if self.clock == DpbClock::Order {
                while self.full() && self.bump().is_some() {}
            }
            self.s.frames.push(Frame {
                short: 3,
                long: 0,
                frame_num,
                long_idx: 0,
                poc: 0,
                output: 0,
                waiting: false,
                open: false,
            });
        }
    }

    /// Fenêtre glissante (§8.2.5.3) : la plus ancienne référence à court terme laisse sa place.
    fn slide(&mut self, current: u32, max: u32) {
        let used = self.s.frames.iter().filter(|f| f.used()).count();
        if used < self.max_refs as usize {
            return;
        }
        let shorts = self.s.frames.iter_mut().filter(|f| f.short != 0);
        if let Some(f) = shorts.min_by_key(|f| f.wrapped(current, max)) {
            f.short = 0;
        }
    }

    /// Sort des références avant l'image `p`. Rend l'indice à long terme qu'elle prend.
    fn mark(&mut self, p: &PictureRefs) -> Option<u32> {
        match &p.marking {
            Marking::Unchanged => None,
            Marking::Idr { long_term, .. } => {
                self.release(|_| true);
                long_term.then_some(0)
            }
            Marking::Irap { .. } => {
                self.release(|_| true);
                None
            }
            Marking::Keep(kept) => {
                self.release(|f| !kept.iter().any(|k| names(*k, f.poc)));
                None
            }
            Marking::Sliding => {
                // Second champ d'une référence à court terme : elle est déjà comptée.
                let counted = self.s.frames.iter().any(|f| f.open && f.short != 0);
                if !(p.second_field && counted) {
                    self.slide(p.frame_num, p.max_frame_num);
                }
                None
            }
            Marking::Adaptive(ops) => {
                let mut own = None;
                for op in ops {
                    self.operate(*op, p, &mut own);
                }
                own
            }
        }
    }

    fn release(&mut self, gone: impl Fn(&Frame) -> bool) {
        for f in self.s.frames.iter_mut().filter(|f| gone(f)) {
            (f.short, f.long) = (0, 0);
        }
    }

    /// Une opération (§8.2.5.4).
    fn operate(&mut self, op: Mmco, p: &PictureRefs, own: &mut Option<u32>) {
        match op {
            Mmco::DropShort(diff) => {
                if let Some((f, bits)) = self.short(diff, p) {
                    f.short &= !bits;
                }
            }
            Mmco::DropLong(num) => {
                for f in &mut self.s.frames {
                    let bits = selected(p.bottom, u64::from(f.long_idx), |n| n == u64::from(num));
                    // Une trame se désigne entière.
                    if p.bottom.is_some() || f.long == 3 {
                        f.long &= !bits;
                    }
                }
            }
            Mmco::ToLong(diff, idx) => {
                let Some((f, bits)) = self.short(diff, p) else {
                    return;
                };
                f.short &= !bits;
                // L'autre champ de la même trame peut déjà avoir cet indice.
                f.long = if f.long_idx == idx {
                    f.long | bits
                } else {
                    bits
                };
                f.long_idx = idx;
                let kept = *f;
                self.release_index(idx, |f| *f == kept);
            }
            Mmco::MaxLong(plus1) => {
                for f in self.s.frames.iter_mut().filter(|f| f.long_idx >= plus1) {
                    f.long = 0;
                }
            }
            Mmco::DropAll => {
                self.release(|_| true);
                *own = None;
            }
            Mmco::KeepLong(idx) => {
                self.release_index(idx, |f| p.second_field && f.open);
                *own = Some(idx);
            }
        }
    }

    /// Libère l'indice à long terme `idx`, sauf pour la trame `kept`.
    fn release_index(&mut self, idx: u32, kept: impl Fn(&Frame) -> bool) {
        for f in &mut self.s.frames {
            if f.long_idx == idx && !kept(f) {
                f.long = 0;
            }
        }
    }

    /// Référence à court terme `picNumX` (8-39), et ses champs visés.
    fn short(&mut self, diff: u32, p: &PictureRefs) -> Option<(&mut Frame, u8)> {
        let current = i64::from(p.frame_num) * if p.bottom.is_some() { 2 } else { 1 }
            + i64::from(p.bottom.is_some());
        let wanted = current - i64::from(diff) - 1;
        self.s.frames.iter_mut().find_map(|f| {
            let wrap = f.wrapped(p.frame_num, p.max_frame_num);
            let bits = match p.bottom {
                None => u8::from(f.short == 3 && wrap == wanted) * 3,
                Some(bottom) => {
                    let of = |bit, same| {
                        if 2 * wrap + same == wanted {
                            f.short & bit
                        } else {
                            0
                        }
                    };
                    of(parity(bottom), 1) | of(parity(!bottom), 0)
                }
            };
            (bits != 0).then_some((f, bits))
        })
    }

    /// Ce qui ne sert plus et n'attend plus laisse sa place.
    fn purge(&mut self, horizon: i128) {
        let timed = self.clock != DpbClock::Order;
        self.s
            .frames
            .retain(|f| f.used() || f.waiting && !(timed && f.output <= horizon));
    }

    fn full(&self) -> bool {
        self.s.frames.len() >= self.size as usize
    }

    /// Sort l'image de plus petit `PicOrderCnt` (§C.4.5.3), si une attend.
    fn bump(&mut self) -> Option<()> {
        let waiting = self.s.frames.iter_mut().filter(|f| f.waiting);
        let f = waiting.min_by_key(|f| f.poc)?;
        f.waiting = false;
        self.s.left = self.s.left.max(Some(f.poc));
        self.purge(0);
        Some(())
    }

    /// Range l'image, si elle doit l'être, et juge la place qu'elle prend.
    fn store(
        &mut self,
        p: &DpbPicture<'_>,
        long_idx: Option<u32>,
        (now, output, horizon): (i128, i128, i128),
        t: i64,
        out: &mut dyn Sink,
    ) {
        let r = p.refs;
        let bits = r.bottom.map_or(3, parity);
        let (short, long) = match (r.reference, long_idx) {
            (false, _) => (0, 0),
            (true, None) => (bits, 0),
            (true, Some(_)) => (0, bits),
        };
        let first = self.s.frames.iter().position(|f| f.open);
        for f in &mut self.s.frames {
            f.open = false;
        }
        if let Some(f) = first
            .filter(|_| r.second_field)
            .map(|i| &mut self.s.frames[i])
        {
            f.short |= short;
            f.long |= long;
            f.long_idx = long_idx.unwrap_or(f.long_idx);
            f.poc = f.poc.min(r.poc);
            f.output = f.output.max(output);
            return;
        }
        let order = self.clock == DpbClock::Order;
        let (mut waiting, mut told) = (r.shown, false);
        if order {
            // Second champ d'une image sortie sans être rangée.
            if r.second_field && !r.reference {
                return;
            }
            if r.shown && self.s.left.is_some_and(|left| r.poc < left) {
                // Une image qu'elle précède est déjà sortie, faute de place.
                let needed = i64::from(self.size) + 1;
                out.fault(&DPB_OVERFLOW, p.decode_idx, t, needed);
                waiting = false;
                told = true;
            }
            while self.full() {
                let least = self.s.frames.iter().filter(|f| f.waiting).map(|f| f.poc);
                if !r.reference && least.min().is_none_or(|poc| r.poc < poc) {
                    self.s.left = self.s.left.max(Some(r.poc));
                    return;
                }
                if self.bump().is_none() {
                    break;
                }
            }
            if !r.reference && !waiting {
                return;
            }
        } else if !r.reference && (!waiting || output <= horizon) {
            return;
        }
        let after_reset =
            matches!(&r.marking, Marking::Adaptive(ops) if ops.contains(&Mmco::DropAll));
        self.s.frames.push(Frame {
            short,
            long,
            frame_num: if after_reset { 0 } else { r.frame_num },
            long_idx: long_idx.unwrap_or(0),
            poc: r.poc,
            output: output.max(now),
            waiting,
            open: r.bottom.is_some() && !r.second_field,
        });
        let count = self.s.frames.len();
        if count > self.size as usize && !told {
            let count = i64::try_from(count).unwrap_or(i64::MAX);
            out.fault(&DPB_OVERFLOW, p.decode_idx, t, count);
        }
    }
}

fn parity(bottom: bool) -> u8 {
    1 << u8::from(bottom)
}

/// Champs dont `LongTermPicNum` (8-29 à 8-32) convient, vus d'une trame (`None`) ou d'un champ ; `base` :
/// `LongTermFrameIdx`.
fn selected(bottom: Option<bool>, base: u64, wanted: impl Fn(u64) -> bool) -> u8 {
    match bottom {
        None => u8::from(wanted(base)) * 3,
        Some(b) => {
            let of = |num, bit| if wanted(num) { bit } else { 0 };
            of(2 * base + 1, parity(b)) | of(2 * base, parity(!b))
        }
    }
}

/// `k` désigne l'image de `PicOrderCntVal` `poc`.
fn names(k: KeptRef, poc: i32) -> bool {
    k.lsb_bits.map_or(poc == k.poc, |bits| {
        let mask = 1i32.checked_shl(bits.into()).unwrap_or(0).wrapping_sub(1);
        poc & mask == k.poc
    })
}

fn clamp(v: i128) -> i64 {
    i64::try_from(v).unwrap_or(if v < 0 { i64::MIN } else { i64::MAX })
}
