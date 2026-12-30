//! Images qui dépendent d'une image perdue ou abîmée, ou d'un segment absent ([`crate::AuInfo::depends_on`]), en ordre de
//! décodage. Pur : ni flux, ni base.
//!
//! Une image ne dépend que de ce qui suit le point d'accès d'où son décodage peut partir, choisi
//! comme `ma_decode::start_for` le choisit : le dernier qui suffise, donc celui d'avant pour une
//! image de tête sautable ou une image de la fenêtre d'une reprise. Sa cause est la première image
//! perdue ou abîmée, ou le premier segment absent, depuis ce point.

use std::collections::VecDeque;

use ma_core::{DependsOn, Leading, RapKind};

/// Points d'accès gardés au plus. Au-delà d'une IDR, seuls s'accumulent les points de reprise ; il
/// faudrait que plus de fenêtres se recouvrent pour qu'un point oublié serve encore : l'image
/// prend alors la plus ancienne cause connue.
const MAX_ACCESSES: usize = 256;

/// Ce que l'état d'une image fait aux autres.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Harm {
    None,
    /// Abîmée, et d'autres images peuvent s'en servir.
    Damaged,
    StartLost,
}

/// Image publiée : ses rangs sont définitifs.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Picture {
    pub(crate) decode_idx: u32,
    pub(crate) pres_idx: u32,
    pub(crate) rap: RapKind,
    pub(crate) leading: Leading,
    pub(crate) harm: Harm,
}

/// Cause, dans l'ordre de décodage : un segment absent passe avant l'image qui le suit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Cause {
    /// Rang de l'image, ou de celle qui suit le segment absent.
    at: u32,
    picture: bool,
}

impl Cause {
    fn picture(at: u32) -> Cause {
        Cause { at, picture: true }
    }

    fn named(self) -> DependsOn {
        if self.picture {
            DependsOn::Picture(self.at)
        } else {
            DependsOn::AbsentSegment
        }
    }
}

/// Point d'accès, et les causes venues depuis, avant le suivant.
#[derive(Debug, Default)]
struct Access {
    /// Premier rang de présentation correct quand le décodage en part ; 0 : tous.
    clean_from: u32,
    pres_idx: u32,
    /// Le début d'une image est perdu depuis.
    lost: bool,
    first: Option<Cause>,
    /// Première cause parmi ses images de tête sautables : ce qui le suit en présentation n'en dépend
    /// pas.
    leading: Option<Cause>,
}

/// État d'une vidéo.
#[derive(Debug, Default)]
pub(crate) struct Taint {
    accesses: VecDeque<Access>,
    /// Première cause d'avant les points gardés.
    before: Option<Cause>,
    /// Le dernier point d'accès de la vidéo est le dernier gardé (ni approché, ni au début perdu) :
    /// les images sautables sont les siennes.
    leads: bool,
    /// Dernière image abîmée, si elle est une cause.
    damaged: Option<u32>,
    /// Une cause est gardée quelque part.
    any: bool,
}

/// La plus ancienne de deux causes.
fn older(a: Option<Cause>, b: Option<Cause>) -> Option<Cause> {
    a.into_iter().chain(b).min()
}

impl Taint {
    /// Suit l'image `p` ; rend la cause dont elle dépend.
    pub(crate) fn follow(&mut self, p: &Picture) -> Option<DependsOn> {
        if p.rap != RapKind::None {
            self.leads = p.rap.is_start() && p.harm != Harm::StartLost;
            if self.leads {
                self.enter(p);
            }
        }
        // Même règle que `FrameEntry::leads` : la tête d'une CRA perdue n'est pas celle du point d'avant.
        let skippable = self.leads
            && p.leading == Leading::Skippable
            && self
                .accesses
                .back()
                .is_none_or(|a| !a.lost || p.pres_idx < a.pres_idx);
        let cause = if self.any {
            self.cause_of(p, skippable)
        } else {
            None
        };
        if p.harm != Harm::None {
            self.mark(p, skippable);
        }
        cause.map(Cause::named)
    }

    /// Un segment manque devant l'image `next`, la prochaine suivie.
    pub(crate) fn absent(&mut self, next: u32) {
        let slot = match self.accesses.back_mut() {
            Some(a) => {
                // Un point d'accès y est peut-être : les images de tête qui restent ne sont pas celles d'avant.
                a.lost = true;
                &mut a.first
            }
            None => &mut self.before,
        };
        slot.get_or_insert(Cause {
            at: next,
            picture: false,
        });
        self.damaged = None;
        self.any = true;
    }

    fn enter(&mut self, p: &Picture) {
        // Aucune image à venir ne remonte au-delà d'un point sans fenêtre qui n'est plus le dernier.
        if self.accesses.back().is_some_and(|a| a.clean_from == 0) {
            self.accesses.drain(..self.accesses.len() - 1);
            self.before = None;
        }
        if self.accesses.len() == MAX_ACCESSES
            && let Some(a) = self.accesses.pop_front()
        {
            self.before = self.before.or(older(a.first, a.leading));
        }
        self.accesses.push_back(Access {
            clean_from: match p.rap {
                RapKind::Recovery { pres_span, .. } => p.pres_idx.saturating_add(pres_span),
                _ => 0,
            },
            pres_idx: p.pres_idx,
            ..Access::default()
        });
        self.any = self.before.is_some()
            || self
                .accesses
                .iter()
                .any(|a| a.first.is_some() || a.leading.is_some());
    }

    /// Première cause depuis le dernier point d'accès qui suffise à l'image `p`.
    fn cause_of(&self, p: &Picture, skippable: bool) -> Option<Cause> {
        let mut found = None;
        let mut nearest = true;
        for a in self.accesses.iter().rev() {
            if !(nearest && skippable) && p.pres_idx >= a.clean_from {
                return older(a.first, found);
            }
            found = older(found, older(a.first, a.leading));
            nearest = false;
        }
        older(self.before, found)
    }

    /// L'image `p` devient une cause.
    fn mark(&mut self, p: &Picture, skippable: bool) {
        let mut spare = None;
        if p.harm == Harm::StartLost
            && let Some(a) = self.accesses.back_mut()
        {
            a.lost = true;
        }
        let (first, leading) = match self.accesses.back_mut() {
            Some(a) => (&mut a.first, &mut a.leading),
            None => (&mut self.before, &mut spare),
        };
        // Même perte que l'image d'avant, abîmée à sa fin : c'est celle-ci qui manque.
        let previous = self
            .damaged
            .filter(|&d| d.checked_add(1) == Some(p.decode_idx))
            .map(Cause::picture);
        if p.harm == Harm::StartLost && previous.is_some() {
            for slot in [&mut *first, &mut *leading] {
                *slot = slot.filter(|_| *slot != previous);
            }
        }
        let slot = if skippable { leading } else { first };
        slot.get_or_insert(Cause::picture(p.decode_idx));
        self.damaged = (p.harm == Harm::Damaged).then_some(p.decode_idx);
        self.any = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDR: RapKind = RapKind::Idr;

    fn recovery(pres_span: u32, exact: bool) -> RapKind {
        RapKind::Recovery {
            pres_span,
            broken_link: false,
            exact,
        }
    }

    /// Rang de l'image en cause.
    fn rank(cause: Option<DependsOn>) -> Option<u32> {
        cause.map(|c| match c {
            DependsOn::Picture(idx) => idx,
            DependsOn::AbsentSegment => panic!("aucun segment absent"),
        })
    }

    /// Causes d'images en ordre de présentation = ordre de décodage : points d'accès et dégâts donnés.
    fn causes(n: u32, raps: &[(u32, RapKind)], harms: &[(u32, Harm)]) -> Vec<Option<u32>> {
        let mut t = Taint::default();
        let at = |i: u32| {
            raps.iter()
                .find(|r| r.0 == i)
                .map_or(RapKind::None, |r| r.1)
        };
        (0..n)
            .map(|i| {
                rank(t.follow(&Picture {
                    decode_idx: i,
                    pres_idx: i,
                    rap: at(i),
                    leading: Leading::None,
                    harm: harms.iter().find(|h| h.0 == i).map_or(Harm::None, |h| h.1),
                }))
            })
            .collect()
    }

    /// Images `r` dépendantes de `cause`, et aucune autre.
    fn only(n: u32, r: std::ops::Range<u32>, cause: u32) -> Vec<Option<u32>> {
        (0..n).map(|i| r.contains(&i).then_some(cause)).collect()
    }

    #[test]
    fn first_cause_since_the_access() {
        let raps = [(0, IDR), (10, IDR)];
        let two = [(3, Harm::StartLost), (6, Harm::Damaged)];
        assert_eq!(causes(20, &raps, &two), only(20, 4..10, 3));
        // Avant tout point d'accès : depuis le début.
        assert_eq!(
            causes(20, &raps[1..], &[(0, Harm::StartLost)]),
            only(20, 1..10, 0)
        );
        // Un point d'accès abîmé reste un point d'accès, et devient une cause.
        assert_eq!(
            causes(20, &raps, &[(3, Harm::StartLost), (10, Harm::Damaged)]),
            [only(10, 4..10, 3), only(10, 1..10, 10)].concat()
        );
        assert_eq!(causes(20, &raps, &[]), vec![None; 20]);
    }

    /// Point d'accès au début perdu (champ seul lu) : il n'arrête rien.
    #[test]
    fn lost_access_stops_nothing() {
        let raps = [(0, IDR), (10, IDR), (20, IDR)];
        let harms = [(3, Harm::StartLost), (10, Harm::StartLost)];
        let mut want = only(30, 4..20, 3);
        // Une entrée au début perdu ne garde pas sa cause, mais elle en a une.
        assert_eq!(causes(30, &raps, &harms), want);
        want = only(30, 11..20, 10);
        assert_eq!(causes(30, &raps, &harms[1..]), want);
    }

    /// Une perte à cheval sur deux images abîme la fin de l'une et emporte le début de l'autre :
    /// c'est celle qui manque qui est nommée.
    #[test]
    fn the_missing_picture_is_named() {
        let raps = [(0, IDR), (10, IDR)];
        let same = [
            (4, Harm::Damaged),
            (5, Harm::StartLost),
            (6, Harm::StartLost),
        ];
        let got = causes(20, &raps, &same);
        assert_eq!(got[5..7], [Some(4), Some(5)]);
        assert_eq!(got[7..], only(20, 7..10, 5)[7..]);
        // Une cause plus ancienne reste la cause.
        let older = [(2, Harm::Damaged), (4, Harm::Damaged), (5, Harm::StartLost)];
        assert_eq!(causes(20, &raps, &older), only(20, 3..10, 2));
    }

    #[test]
    fn recovery_clears_at_the_end_of_its_window() {
        let raps = [(0, IDR), (10, recovery(5, true)), (30, recovery(0, true))];
        let lost = |d| [(d, Harm::StartLost)];
        assert_eq!(causes(40, &raps, &lost(3)), only(40, 4..15, 3));
        assert_eq!(causes(40, &raps, &lost(12)), only(40, 13..30, 12));
        // Approché ou jamais résolu : il n'arrête rien.
        for weak in [recovery(5, false), recovery(u32::MAX, true)] {
            let raps = [(0, IDR), (10, weak), (30, IDR)];
            assert_eq!(causes(40, &raps, &lost(3)), only(40, 4..30, 3));
        }
        // Fenêtres qui se recouvrent : la première qui se ferme suffit.
        let raps = [(0, IDR), (10, recovery(8, true)), (14, recovery(8, true))];
        assert_eq!(causes(30, &raps, &lost(3)), only(30, 4..18, 3));
        assert_eq!(causes(30, &raps, &lost(12)), only(30, 13..22, 12));
    }

    /// GOP ouvert : I (4), têtes (2, 3), puis la suite. Rangs de décodage 0, puis 1 à 6.
    fn open_gop(rap: RapKind, harms: &[(u32, Harm)]) -> Vec<Option<u32>> {
        let mut t = Taint::default();
        [
            (0, IDR, Leading::None),
            (1, RapKind::None, Leading::None),
            (4, rap, Leading::None),
            (2, RapKind::None, Leading::Skippable),
            (3, RapKind::None, Leading::Skippable),
            (5, RapKind::None, Leading::None),
            (6, RapKind::None, Leading::Decodable),
        ]
        .into_iter()
        .zip(0u32..)
        .map(|((pres_idx, rap, leading), decode_idx)| {
            rank(
                t.follow(&Picture {
                    decode_idx,
                    pres_idx,
                    rap,
                    leading,
                    harm: harms
                        .iter()
                        .find(|h| h.0 == decode_idx)
                        .map_or(Harm::None, |h| h.1),
                }),
            )
        })
        .collect()
    }

    #[test]
    fn skippable_pictures_look_before_their_access() {
        let intra = RapKind::Intra { closed_gop: false };
        for rap in [RapKind::Cra, RapKind::Bla, intra, recovery(0, true)] {
            let before = open_gop(rap, &[(1, Harm::StartLost)]);
            assert_eq!(before, only(7, 3..5, 1), "{rap:?}");
            // Une image de tête abîmée ne touche que les têtes suivantes.
            let head = open_gop(rap, &[(3, Harm::Damaged)]);
            assert_eq!(head, only(7, 4..5, 3), "{rap:?}");
            // Le point d'accès abîmé touche tout ce qui le suit.
            let access = open_gop(rap, &[(2, Harm::Damaged)]);
            assert_eq!(access, only(7, 3..7, 2), "{rap:?}");
        }
        // Têtes d'un point approché : aucun nouveau départ, la perte reste la leur et la suivante.
        let weak = open_gop(recovery(0, false), &[(3, Harm::Damaged)]);
        assert_eq!(weak, only(7, 4..7, 3));
    }

    /// CRA perdue : ses images de tête, sautables d'après leur type de NAL, sont présentées après le point
    /// d'accès précédent. Elles ne sont pas les siennes : c'est la CRA qui leur manque.
    #[test]
    fn heads_of_a_lost_access_name_it() {
        for with_loss in [false, true] {
            let mut t = Taint::default();
            let mut got = Vec::new();
            for i in 0..26 {
                // CRA en 10 et 20 (décodage), chacune suivie de 2 têtes ; celle de 20 est perdue.
                let (pres_idx, leading) = match i {
                    10 | 20 => (i + 2, Leading::None),
                    11 | 12 | 21 | 22 => (i - 1, Leading::Skippable),
                    _ => (i, Leading::None),
                };
                got.push(rank(t.follow(&Picture {
                    decode_idx: i,
                    pres_idx,
                    rap: match i {
                        0 => IDR,
                        10 => RapKind::Cra,
                        _ => RapKind::None,
                    },
                    leading,
                    harm: match i {
                        20 => Harm::StartLost,
                        3 if with_loss => Harm::StartLost,
                        _ => Harm::None,
                    },
                })));
            }
            assert_eq!(got[21..], [Some(20); 5], "{with_loss}");
            let heads = with_loss.then_some(3);
            assert_eq!(got[10..14], [None, heads, heads, None], "{with_loss}");
        }
    }

    /// Points de reprise jamais résolus sans fin : état borné, cause gardée.
    #[test]
    fn hostile_recoveries_are_bounded() {
        let mut t = Taint::default();
        for i in 0..10_000 {
            let got = t.follow(&Picture {
                decode_idx: i,
                pres_idx: i,
                rap: recovery(5_000, true),
                leading: Leading::None,
                harm: if i == 0 { Harm::StartLost } else { Harm::None },
            });
            assert_eq!(rank(got), (i > 0).then_some(0), "{i}");
            assert!(t.accesses.len() <= MAX_ACCESSES);
        }
    }

    /// Segment absent devant l'image `absent` : causes de 20 images, comme [`causes`].
    fn after_absent(
        absent: u32,
        raps: &[(u32, RapKind)],
        harms: &[(u32, Harm)],
    ) -> Vec<Option<DependsOn>> {
        let mut t = Taint::default();
        (0..20)
            .map(|i| {
                if i == absent {
                    t.absent(i);
                }
                t.follow(&Picture {
                    decode_idx: i,
                    pres_idx: i,
                    rap: raps
                        .iter()
                        .find(|r| r.0 == i)
                        .map_or(RapKind::None, |r| r.1),
                    leading: Leading::None,
                    harm: harms.iter().find(|h| h.0 == i).map_or(Harm::None, |h| h.1),
                })
            })
            .collect()
    }

    #[test]
    fn an_absent_segment_is_a_cause() {
        let raps = [(0, IDR), (10, IDR)];
        let marked = |r: std::ops::Range<u32>, cause| -> Vec<_> {
            (0..20).map(|i| r.contains(&i).then_some(cause)).collect()
        };
        let absent = DependsOn::AbsentSegment;
        // Jusqu'au point d'accès suivant ; devant lui, rien.
        assert_eq!(after_absent(5, &raps, &[]), marked(5..10, absent));
        assert_eq!(after_absent(10, &raps, &[]), vec![None; 20]);
        // Avant tout point d'accès.
        assert_eq!(after_absent(0, &raps[1..], &[]), marked(0..10, absent));
        // Une reprise n'est juste qu'à la fin de sa fenêtre.
        let window = [(0, IDR), (10, recovery(5, true))];
        assert_eq!(after_absent(10, &window, &[]), marked(10..15, absent));
        // La première cause reste la cause, d'un côté comme de l'autre.
        for harm in [Harm::Damaged, Harm::StartLost] {
            let got = after_absent(5, &raps, &[(5, harm), (7, harm)]);
            assert_eq!(got, marked(5..10, absent), "{harm:?}");
            let got = after_absent(5, &raps, &[(4, Harm::Damaged), (5, harm)]);
            assert_eq!(got, marked(5..10, DependsOn::Picture(4)), "{harm:?}");
        }
    }
}
