//! Écart de l'audio à sa propre durée, trame par trame, dans les tronçons de la vidéo.

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use ma_core::{Samples, Unit};
use ma_store::{ReadLane, Store};
use ma_timing::{AudioGap, AudioPoint, BreakCause, Rational, Reading, UnjudgedWhy};

use super::clock::Segs;
use super::{PAGE, Stopped};
use crate::check::Stop;

/// Ticks de 27 MHz par tick de 90 kHz.
const TICKS_90: i64 = 300;
/// Ce que l'itérateur de trames dit à côté des points.
#[derive(Default)]
pub(super) struct Notes {
    pub stop: RefCell<Option<Stop>>,
    /// Tronçons dont la suite ne se juge pas, et pourquoi.
    broken: RefCell<Vec<(u32, UnjudgedWhy)>>,
    /// Des trames existent, datées ou non.
    pub seen: Cell<bool>,
}

impl Notes {
    /// L'audio n'a pas de point à l'instant d'une image du tronçon `seg`.
    pub(super) fn absent(&self, segs: &Segs, seg: usize) -> Reading {
        let broken = self.broken.borrow();
        let at = |s: &(u32, UnjudgedWhy)| s.0 as usize;
        if let Ok(i) = broken.binary_search_by_key(&seg, at) {
            return Reading::Unjudged(broken[i].1);
        }
        // Des trames perdues au bord du tronçon ; sinon, il n'y a pas d'audio à cet instant.
        let lost = |i: usize| {
            let seg = segs.list.get(i);
            seg.is_some_and(|s| s.cause == BreakCause::Loss)
        };
        if lost(seg) || lost(seg + 1) {
            Reading::Unjudged(UnjudgedWhy::Loss)
        } else {
            Reading::NotApplicable
        }
    }
}

/// Points de l'écart de l'audio, trames lues par pages.
pub(super) struct Frames<'a> {
    store: &'a Arc<Store>,
    track: u32,
    /// TS : trames rangées par leur place ; sinon par leur instant.
    ts: bool,
    segs: &'a Segs,
    next: u64,
    page: std::vec::IntoIter<Unit>,
    seg: usize,
    run: Option<Run>,
    broken: bool,
    stopped: Stopped<'a>,
    notes: &'a Notes,
}

/// Suite de trames d'un tronçon.
struct Run {
    gap: AudioGap,
    /// Fréquence des durées ; 0 : inconnue.
    /// Voir [`common`].
    base: u64,
    /// Fréquence des PTS.
    clock: u32,
    /// Dernier PTS déroulé.
    last: i64,
}

impl<'a> Frames<'a> {
    pub(super) fn new(
        store: &'a Arc<Store>,
        (track, ts): (u32, bool),
        segs: &'a Segs,
        stopped: Stopped<'a>,
        notes: &'a Notes,
    ) -> Frames<'a> {
        Frames {
            store,
            track,
            ts,
            segs,
            next: 0,
            page: Vec::new().into_iter(),
            seg: 0,
            run: None,
            broken: false,
            stopped,
            notes,
        }
    }

    fn unit(&mut self) -> Result<Option<Unit>, Stop> {
        if let Some(u) = self.page.next() {
            return Ok(Some(u));
        }
        (self.stopped)()?;
        let to = self.next + u64::from(PAGE);
        let units = self
            .store
            .units_on(ReadLane::Analysis, self.track, self.next..to)?;
        self.next = units.last().map_or(to, |u| u.seq + 1);
        self.page = units.into_iter();
        Ok(self.page.next())
    }

    /// La suite du tronçon ne se juge pas.
    fn give_up(&mut self, why: UnjudgedWhy) {
        self.broken = true;
        let seg = u32::try_from(self.seg).unwrap_or(u32::MAX);
        self.notes.broken.borrow_mut().push((seg, why));
    }

    fn enter(&mut self, u: &Unit) {
        let before = self.seg;
        while self.segs.list.get(self.seg + 1).is_some_and(|s| {
            if self.ts {
                s.offset <= u.offset
            } else {
                u.time.is_some_and(|t| s.at <= (u.seg_hint, t))
            }
        }) {
            self.seg += 1;
        }
        if self.seg != before {
            self.run = None;
            self.broken = false;
        }
    }

    /// Point de la trame `u` ; `None` : elle n'en a pas.
    fn point(&mut self, u: &Unit) -> Option<AudioPoint> {
        self.enter(u);
        if self.broken {
            return None;
        }
        let stamp = if self.ts {
            u.pts33.map(i64::try_from).and_then(Result::ok)
        } else {
            u.raw_time
        };
        // En tête de tronçon, la 1re trame sûre est la référence ; ensuite, une trame abîmée ou sans
        // instant rompt la somme des durées.
        let (Some(stamp), false) = (stamp, u.damaged) else {
            if self.run.is_some() {
                self.give_up(if u.damaged {
                    UnjudgedWhy::Damaged
                } else {
                    UnjudgedWhy::NoStamp
                });
            }
            return None;
        };
        let duration = u.exact_duration();
        // Unité des PTS.
        let clock = if self.ts {
            90_000
        } else {
            duration.map_or(1, |d| d.rate)
        };
        if self.run.as_ref().is_some_and(|r| r.clock != clock) {
            self.give_up(UnjudgedWhy::UnknownDuration);
            return None;
        }
        let base = match (&self.run, duration) {
            (Some(run), _) => run.base,
            (None, d) => common(d.map_or(1, |d| d.rate)),
        };
        // 0 : durée inconnue, ou sans mesure commune avec celles d'avant.
        let count = duration.map_or(0, |d| in_units(d, base));
        let pts = if self.ts {
            let near = self.run.as_ref().map(|r| r.last);
            unwrap(stamp, near.or(self.segs.list[self.seg].base))
        } else {
            stamp
        };
        let unit = Rational { num: 1, den: base };
        let run = self.run.get_or_insert_with(|| Run {
            gap: AudioGap::new(unit),
            base,
            clock,
            last: pts,
        });
        run.last = pts;
        let time_base = Rational {
            num: 1,
            den: clock.into(),
        };
        let known = run.gap.deduced();
        let gap = run.gap.push(pts, count, time_base);
        if run.gap.deduced() > known {
            self.give_up(UnjudgedWhy::UnknownDuration);
            return None;
        }
        let at = if self.ts { pts } else { u.time? };
        Some(AudioPoint {
            segment: u32::try_from(self.seg).ok()?,
            pts: at.saturating_mul(TICKS_90),
            gap,
        })
    }
}

/// Unités par seconde où se comptent les durées d'un tronçon qui commence à la fréquence `rate` : un
/// multiple de celle-ci, de 90 kHz et des fréquences audio courantes. Les trames d'une même piste n'ont pas
/// toutes la même unité ([`ma_core::Samples::rounded`]).
fn common(rate: u32) -> u64 {
    const USUAL: u64 = 705_600_000;
    let rate = u64::from(rate.max(1));
    let (mut a, mut b) = (USUAL, rate);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    USUAL / a * rate
}

/// Durée en unités de `1 / base` seconde ; 0 si elle n'est pas un nombre entier d'unités.
fn in_units(d: Samples, base: u64) -> u64 {
    let units = u128::from(d.count) * u128::from(base);
    let rate = u128::from(d.rate.max(1));
    if units.is_multiple_of(rate) {
        u64::try_from(units / rate).unwrap_or(0)
    } else {
        0
    }
}

/// `stamp` (33 bits) au plus près de `near`.
fn unwrap(stamp: i64, near: Option<i64>) -> i64 {
    const HALF: i64 = 1 << 32;
    near.map_or(stamp, |near| {
        let gap = (stamp.wrapping_sub(near).wrapping_add(HALF)).rem_euclid(2 * HALF) - HALF;
        near.saturating_add(gap)
    })
}

impl Iterator for Frames<'_> {
    type Item = AudioPoint;

    fn next(&mut self) -> Option<AudioPoint> {
        loop {
            if self.notes.stop.borrow().is_some() {
                return None;
            }
            let unit = match self.unit() {
                Ok(unit) => unit?,
                Err(stop) => {
                    *self.notes.stop.borrow_mut() = Some(stop);
                    return None;
                }
            };
            self.notes.seen.set(true);
            if let Some(point) = self.point(&unit) {
                return Some(point);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_unit_for_every_usual_duration() {
        for first in [90_000, 48_000, 44_100, 32_000, 11_025, 192_000] {
            let base = common(first);
            for rate in [90_000, 48_000, 44_100, 22_050, 24_000, 96_000] {
                let d = Samples { count: 1_024, rate };
                let units = u128::from(in_units(d, base));
                assert_eq!(units * u128::from(rate), 1_024 * u128::from(base));
            }
        }
        // Échelle d'un MP4 en nanosecondes : elle a sa propre unité, sans débordement.
        let nano = 1_000_000_000;
        let d = Samples {
            count: 21_333_333,
            rate: nano,
        };
        assert!(in_units(d, common(nano)) > 0);
        assert_eq!(in_units(d, common(48_000)), 0);
        let worst = Samples {
            count: u32::MAX,
            rate: u32::MAX,
        };
        assert_eq!(in_units(worst, common(u32::MAX)), common(u32::MAX));
    }
}
