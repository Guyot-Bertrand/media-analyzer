//! Remise en ordre de présentation, et images dont l'écart ne se juge pas.
//!
//! Un écart se compte de proche en proche, en ordre de présentation : une image manquante, ou mal
//! rangée, fausse le jugement de ses voisines. Une rupture ne coupe pas la présentation au même endroit
//! que le décodage ; près d'elle, les images des deux côtés s'entremêlent.

use std::collections::{BTreeMap, VecDeque};

use ma_timing::UnjudgedWhy;

/// Profondeur de réordonnancement la plus grande (`max_num_reorder_frames`, H.264 et HEVC) : une image
/// absente ou mal rangée ne fausse que des images à cette distance au plus.
pub(crate) const REORDER: u32 = 16;

/// Ce qui sépare une image de celle d'avant, en ordre de décodage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cut {
    None,
    /// Nouvelle référence, sans image manquante.
    Clean(UnjudgedWhy),
    /// Des images manquent peut-être, ici ou dans la fenêtre de réordonnancement.
    Hole(UnjudgedWhy),
}

/// Ce que vaut le PTS d'une image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Doubt {
    None,
    /// Estimé par l'index : le rang de l'image aussi peut être faux.
    Estimated,
    /// Celui du second champ, dont le premier n'a rien.
    SecondField,
}

/// Place d'une image dans la suite des écarts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Spot {
    /// Première d'une suite : la référence, jamais une image au PTS incertain.
    Start,
    Next,
    /// Hors de toute suite.
    Out(UnjudgedWhy),
}

/// Image rendue en ordre de présentation.
#[derive(Debug)]
pub(crate) struct Placed<T> {
    pub item: T,
    pub spot: Spot,
    /// À [`REORDER`] images au plus d'une image à PTS estimé, dont la place peut être fausse.
    pub near_estimate: bool,
}

#[derive(Debug)]
struct Held<T> {
    item: T,
    pres: u32,
    run: u32,
    /// Les images de sa suite d'avant ce rang n'en sont pas.
    floor: u32,
    why: UnjudgedWhy,
    outside: Option<UnjudgedWhy>,
    second: bool,
}

/// Fin d'une suite devant un trou.
#[derive(Debug)]
struct Tail {
    from: u32,
    to: u32,
    run: u32,
    why: UnjudgedWhy,
}

/// Images données en ordre de décodage, rendues en ordre de présentation. La mémoire suit la
/// profondeur du réordonnancement, que l'index borne.
#[derive(Debug)]
pub(crate) struct Order<T> {
    next: u32,
    waiting: BTreeMap<u32, (Held<T>, bool)>,
    ahead: VecDeque<Held<T>>,
    /// Rang qui suit le plus grand rang donné.
    end: u32,
    run: u32,
    floor: u32,
    why: UnjudgedWhy,
    tails: VecDeque<Tail>,
    estimated: Option<u32>,
    /// Suite la plus avancée des images rendues, et sa cause.
    top: (u32, UnjudgedWhy),
    open: Option<u32>,
}

impl<T> Order<T> {
    pub(crate) fn new() -> Order<T> {
        Order {
            next: 0,
            waiting: BTreeMap::new(),
            ahead: VecDeque::new(),
            end: 0,
            run: 0,
            floor: 0,
            why: UnjudgedWhy::ClockBreak,
            tails: VecDeque::new(),
            estimated: None,
            top: (0, UnjudgedWhy::ClockBreak),
            open: None,
        }
    }

    /// Image suivante, de rang de présentation `pres`. `outside` : elle ne se juge pas, sans rien
    /// dire de ses voisines. `doubt` : son PTS n'est pas le sien.
    pub(crate) fn push(
        &mut self,
        pres: u32,
        cut: Cut,
        outside: Option<UnjudgedWhy>,
        doubt: Doubt,
        item: T,
        out: &mut Vec<Placed<T>>,
    ) {
        let before = self.end;
        self.end = before.max(pres.saturating_add(1));
        match cut {
            Cut::None => {}
            Cut::Clean(why) => {
                self.run += 1;
                self.floor = self.floor.max(before);
                self.why = why;
            }
            Cut::Hole(why) => {
                self.run += 1;
                self.floor = self.end.saturating_add(REORDER);
                self.why = why;
                self.tails.push_back(Tail {
                    from: before.saturating_sub(REORDER),
                    to: self.end,
                    run: self.run,
                    why,
                });
            }
        }
        let held = Held {
            item,
            pres,
            run: self.run,
            floor: self.floor,
            why: self.why,
            outside,
            second: doubt == Doubt::SecondField,
        };
        self.waiting.insert(pres, (held, doubt == Doubt::Estimated));
        while let Some((held, estimated)) = self.waiting.remove(&self.next) {
            self.advance(held, estimated, out);
            self.next += 1;
        }
    }

    /// Rend les dernières images.
    pub(crate) fn finish(mut self, out: &mut Vec<Placed<T>>) {
        for (_, (held, estimated)) in std::mem::take(&mut self.waiting) {
            self.advance(held, estimated, out);
        }
        while let Some(held) = self.ahead.pop_front() {
            out.push(self.settle(held));
        }
    }

    fn advance(&mut self, held: Held<T>, estimated: bool, out: &mut Vec<Placed<T>>) {
        if estimated {
            self.estimated = Some(held.pres);
        }
        self.ahead.push_back(held);
        // À la sortie d'une image, les `REORDER` suivantes sont connues, donc toute rupture proche.
        if self.ahead.len() > REORDER as usize
            && let Some(held) = self.ahead.pop_front()
        {
            out.push(self.settle(held));
        }
    }

    fn settle(&mut self, held: Held<T>) -> Placed<T> {
        let pres = held.pres;
        while self.tails.front().is_some_and(|t| t.to <= pres) {
            self.tails.pop_front();
        }
        if held.run > self.top.0 {
            self.top = (held.run, held.why);
        }
        let mut tails = self.tails.iter().take_while(|t| t.from <= pres);
        let why = if held.outside.is_some() {
            held.outside
        } else if held.run < self.top.0 {
            Some(self.top.1)
        } else if pres < held.floor {
            Some(held.why)
        } else {
            tails.find(|t| t.run > held.run).map(|t| t.why)
        };
        let near_estimate = self
            .estimated
            .is_some_and(|e| e.saturating_add(REORDER) >= pres);
        // La référence vaut pour toute la suite : elle attend une image dont l'instant et le rang sont
        // sûrs.
        let why = why.or_else(|| {
            let opens = self.open != Some(held.run);
            match (opens, near_estimate, held.second) {
                (true, true, _) => Some(UnjudgedWhy::NoStamp),
                (true, _, true) => Some(UnjudgedWhy::SecondField),
                _ => None,
            }
        });
        let spot = match why {
            Some(why) => {
                self.open = None;
                Spot::Out(why)
            }
            None if self.open.replace(held.run) == Some(held.run) => Spot::Next,
            None => Spot::Start,
        };
        Placed {
            item: held.item,
            spot,
            near_estimate,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use UnjudgedWhy::{BeforeAccess, ClockBreak, Loss};

    /// (rang, rupture) en ordre de décodage → (rang, place).
    fn order(pics: &[(u32, Cut)]) -> Vec<(u32, Spot)> {
        let mut order = Order::new();
        let mut out = Vec::new();
        for &(pres, cut) in pics {
            order.push(pres, cut, None, Doubt::None, pres, &mut out);
        }
        order.finish(&mut out);
        out.into_iter().map(|p| (p.item, p.spot)).collect()
    }

    #[test]
    fn pictures_come_back_in_presentation_order() {
        let got = order(&[
            (0, Cut::None),
            (3, Cut::None),
            (1, Cut::None),
            (2, Cut::None),
        ]);
        assert_eq!(
            got,
            [
                (0, Spot::Start),
                (1, Spot::Next),
                (2, Spot::Next),
                (3, Spot::Next)
            ]
        );
    }

    /// La base change entre deux images entremêlées : rien n'est comparé dans la zone commune.
    #[test]
    fn clean_cut_restarts_after_the_interleaved_pictures() {
        let got = order(&[
            (0, Cut::None),
            (3, Cut::None),
            (1, Cut::Clean(ClockBreak)),
            (2, Cut::None),
            (4, Cut::None),
            (5, Cut::None),
        ]);
        let out = Spot::Out(ClockBreak);
        let want = [Spot::Start, out, out, out, Spot::Start, Spot::Next];
        assert_eq!(got.iter().map(|g| g.1).collect::<Vec<_>>(), want);
    }

    /// Une perte peut avoir pris des images à une profondeur de réordonnancement de part et d'autre.
    #[test]
    fn hole_leaves_out_both_sides() {
        let pics: Vec<_> = (0..80)
            .map(|i| (i, if i == 40 { Cut::Hole(Loss) } else { Cut::None }))
            .collect();
        let got = order(&pics);
        for (pres, spot) in got {
            let want = match pres {
                0 | 57 => Spot::Start,
                24..57 => Spot::Out(Loss),
                _ => Spot::Next,
            };
            assert_eq!(spot, want, "{pres}");
        }
    }

    #[test]
    fn estimate_reaches_sixteen_pictures() {
        let mut order = Order::new();
        let mut out = Vec::new();
        for i in 0..80 {
            let outside = (i < 2).then_some(BeforeAccess);
            let doubt = if i == 40 {
                Doubt::Estimated
            } else {
                Doubt::None
            };
            order.push(i, Cut::None, outside, doubt, i, &mut out);
        }
        order.finish(&mut out);
        for p in out {
            assert_eq!(p.near_estimate, (24..=56).contains(&p.item), "{}", p.item);
            let want = match p.item {
                0 | 1 => Spot::Out(BeforeAccess),
                2 => Spot::Start,
                _ => Spot::Next,
            };
            assert_eq!(p.spot, want);
        }
    }

    /// Référence : ni une image à PTS estimé, ni ses voisines, ni un second champ.
    #[test]
    fn a_run_waits_for_a_sure_reference() {
        let mut order = Order::new();
        let mut out = Vec::new();
        for i in 0..40 {
            let doubt = match i {
                3 => Doubt::Estimated,
                20 | 21 | 30 => Doubt::SecondField,
                _ => Doubt::None,
            };
            order.push(i, Cut::None, None, doubt, i, &mut out);
        }
        order.finish(&mut out);
        for p in out {
            let want = match p.item {
                0..=19 => Spot::Out(UnjudgedWhy::NoStamp),
                20 | 21 => Spot::Out(UnjudgedWhy::SecondField),
                22 => Spot::Start,
                _ => Spot::Next,
            };
            assert_eq!(p.spot, want, "{}", p.item);
        }
    }
}
