//! Instant d'arrivée de chaque octet d'un TS.

use std::collections::VecDeque;
use std::iter::Fuse;

use ma_core::UnjudgedWhy;

use crate::TICKS;
use crate::segments::{BreakCause, Cuts, Place, Segment};

const PACKET: i128 = 188;
/// Octet daté par le PCR : celui du dernier bit de `program_clock_reference_base`.
const PCR_BYTE: u16 = 10;
/// Écart au-delà duquel deux PCR ne sont plus de la même base de temps.
const MAX_GAP: i128 = 10 * TICKS as i128;

/// PCR gardés pour répondre en arrière de la question la plus avancée.
///
/// C'est un nombre de PCR, pas une durée : 40 s à un PCR toutes les 40 ms, mais 1 024 paquets
/// (192 Kio, moins qu'une grosse image) si chaque paquet en porte un. Demander donc le début d'une
/// image avant sa fin, et dater chaque paquet à son passage ; [`ArrivalMap::forgotten`] dit une
/// question venue trop tard.
pub const WINDOW: usize = 1024;

/// PCR du programme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PcrPoint {
    /// Rang du paquet, quelle que soit la taille des paquets du fichier.
    pub packet: u64,
    /// Ticks de 27 MHz, déroulés au bouclage dans une même base de temps.
    pub pcr: i64,
    /// Nouvelle base de temps annoncée.
    pub discontinuity: bool,
    /// Des paquets ont pu être perdus entre le PCR d'avant et celui-ci. Une [`BreakCause::Loss`] donnée
    /// au premier paquet d'après la perte n'en dit que la fin ; elle a pu commencer quelques PCR plus
    /// tôt.
    pub loss: bool,
}

/// Valeur d'un instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Certainty {
    /// Défini par H.222.0, sans perte connue dans l'intervalle : il peut être jugé.
    Exact,
    /// Prolongé au dernier débit connu, ou faussé par une perte : à montrer, jamais à juger.
    Extrapolated,
}

/// Lien d'un PCR avec celui d'avant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Link {
    /// Même base de temps.
    Same,
    /// Nouvelle base annoncée, ou premier PCR.
    Announced,
    Anomaly,
}

/// Débit d'un intervalle entre deux PCR : `packets` paquets en `ticks`.
#[derive(Debug, Clone, Copy)]
struct Rate {
    ticks: i128,
    packets: i128,
}

/// PCR lu.
#[derive(Debug, Clone, Copy)]
struct Anchor {
    at: Place,
    pcr: i64,
    link: Link,
    /// Débit de l'intervalle qui finit ici ; à une nouvelle base, le dernier débit connu.
    rate: Option<Rate>,
    /// Des paquets manquent entre le PCR d'avant et celui-ci.
    loss: bool,
}

/// Instants d'arrivée des octets d'un TS, d'après les PCR de son programme (H.222.0 §2.4.2.3).
///
/// Un instant se compte dans la base de temps de son tronçon, comme les PCR donnés : deux instants
/// de tronçons différents ne se comparent pas.
///
/// Les PCR sont lus au fil des questions, une seule fois, et seuls les [`WINDOW`] derniers sont
/// gardés : la mémoire ne dépend pas de la durée. Les questions doivent donc avancer dans le flux,
/// à cette fenêtre près.
#[derive(Debug, Clone)]
pub struct ArrivalMap<I> {
    pcrs: Fuse<I>,
    window: VecDeque<Anchor>,
    /// Octet du premier PCR.
    first: Option<Place>,
    cuts: Cuts,
}

impl<I: Iterator<Item = PcrPoint>> ArrivalMap<I> {
    /// `pcrs` : ceux du programme, par rang de paquet croissant ; un rang qui n'avance pas est
    /// ignoré. `breaks` : autres ruptures (premier paquet d'après, cause), dans n'importe quel ordre ;
    /// elles coupent l'axe sans toucher aux instants. Une [`BreakCause::Loss`] rend en plus
    /// [`Certainty::Extrapolated`] tout l'intervalle de PCR qui la contient : les paquets restants
    /// s'étalent sur la durée des perdus, avant comme après la perte.
    #[must_use]
    pub fn new(pcrs: I, breaks: &[(u64, BreakCause)]) -> ArrivalMap<I> {
        ArrivalMap {
            pcrs: pcrs.fuse(),
            window: VecDeque::new(),
            first: None,
            cuts: Cuts::new(breaks),
        }
    }

    /// Tronçons ouverts jusqu'ici, au plus [`MAX_SEGMENTS`](crate::MAX_SEGMENTS) : ceux d'après la
    /// question la plus avancée peuvent manquer. Tous : [`ArrivalMap::finish`].
    #[must_use]
    pub fn segments(&self) -> &[Segment] {
        self.cuts.list()
    }

    /// Trop de tronçons : après le dernier, aucun octet n'a d'instant.
    #[must_use]
    pub fn capped(&self) -> bool {
        self.cuts.capped()
    }

    /// L'octet a eu un instant, mais il est avant les [`WINDOW`] PCR gardés : la question est venue
    /// trop tard.
    #[must_use]
    pub fn forgotten(&self, packet: u64, byte: u16) -> bool {
        let at = (packet, byte);
        self.first.is_some_and(|f| f <= at) && self.window.front().is_some_and(|a| at < a.at)
    }

    /// Lit les PCR restants et rend tous les tronçons.
    #[must_use]
    pub fn finish(mut self) -> Vec<Segment> {
        while self.read() {}
        self.cuts.into_list()
    }

    /// Tronçon et instant d'arrivée de l'octet `byte` (0 à 187) du paquet `packet`.
    ///
    /// Entre le dernier PCR d'une base et l'octet 10 du premier de la suivante, l'instant est compté
    /// dans l'ancienne base, au débit de son dernier intervalle. Il n'est qu'extrapolé si la
    /// nouvelle base n'était pas annoncée, si l'ancienne n'a qu'un PCR, ou après le dernier PCR ; et
    /// partout où des paquets manquent, dans l'intervalle ou dans celui dont vient le débit.
    /// L'octet 10 d'un PCR est toujours exact.
    ///
    /// `None` : avant le premier PCR, sans aucun débit connu, avant la fenêtre gardée
    /// ([`ArrivalMap::forgotten`]), ou au-delà du plafond des tronçons ([`ArrivalMap::capped`]).
    pub fn arrival(&mut self, packet: u64, byte: u16) -> Option<(u32, i64, Certainty)> {
        if i128::from(byte) >= PACKET {
            return None;
        }
        let place = (packet, byte);
        while self.window.back().is_none_or(|a| a.at <= place) && self.read() {}
        let i = self
            .window
            .partition_point(|a| a.at <= place)
            .checked_sub(1)?;
        let from = self.window.get(i)?;
        let segment = self.cuts.index_at(place)?;
        if from.at == place {
            return Some((segment, from.pcr, Certainty::Exact));
        }
        let next = self.window.get(i + 1);
        let rate = next.map_or(from.rate, |to| to.rate)?;
        let exact = next.is_some_and(|to| {
            !to.loss
                && match to.link {
                    Link::Same => true,
                    Link::Announced => from.link == Link::Same && !from.loss,
                    Link::Anomaly => false,
                }
        });
        let bytes =
            i128::from(packet - from.at.0) * PACKET + i128::from(byte) - i128::from(PCR_BYTE);
        // Arrondi au plus proche.
        let per = rate.packets * PACKET;
        let t = i128::from(from.pcr) + (2 * bytes * rate.ticks + per).div_euclid(2 * per);
        let certainty = if exact {
            Certainty::Exact
        } else {
            Certainty::Extrapolated
        };
        // Seule une entrée hostile atteint la borne.
        Some((segment, i64::try_from(t).unwrap_or(i64::MAX), certainty))
    }

    /// Pourquoi l'instant de cet octet ne se juge pas ; `None` s'il est [`Certainty::Exact`]. À demander
    /// après [`ArrivalMap::arrival`] du même octet.
    #[must_use]
    pub fn doubt(&self, packet: u64, byte: u16) -> Option<UnjudgedWhy> {
        let place = (packet, byte);
        if self.cuts.index_at(place).is_none() {
            return Some(UnjudgedWhy::TooManySegments);
        }
        let i = self
            .window
            .partition_point(|a| a.at <= place)
            .checked_sub(1);
        let Some((i, from)) = i.and_then(|i| Some((i, self.window.get(i)?))) else {
            return Some(UnjudgedWhy::BeforePcr);
        };
        if from.at == place {
            return None;
        }
        let Some(to) = self.window.get(i + 1) else {
            // Sans débit, la durée écoulée est inconnue ; aucun octet n'a alors d'instant.
            let since = from
                .rate
                .map_or(0, |r| i128::from(packet - from.at.0) * r.ticks / r.packets);
            return Some(if since > i128::from(TICKS) {
                UnjudgedWhy::PcrAbsent
            } else {
                UnjudgedWhy::AfterLastPcr
            });
        };
        match to.link {
            _ if to.loss => Some(UnjudgedWhy::Loss),
            Link::Same => None,
            Link::Announced if from.link != Link::Same => Some(UnjudgedWhy::ClockBreak),
            Link::Announced => from.loss.then_some(UnjudgedWhy::Loss),
            Link::Anomaly => Some(UnjudgedWhy::ClockBreak),
        }
    }

    /// Lit un PCR ; `false` : il n'y en a plus.
    fn read(&mut self) -> bool {
        let Some(p) = self.pcrs.next() else {
            self.cuts.follow(u64::MAX);
            return false;
        };
        let at = (p.packet, PCR_BYTE);
        let (link, rate) = match self.window.back() {
            None => (Link::Announced, None),
            Some(last) if p.packet <= last.at.0 => return true,
            Some(last) => {
                let ticks = i128::from(p.pcr) - i128::from(last.pcr);
                if p.discontinuity {
                    (Link::Announced, last.rate)
                } else if ticks <= 0 || ticks > MAX_GAP {
                    (Link::Anomaly, last.rate)
                } else {
                    let packets = i128::from(p.packet - last.at.0);
                    (Link::Same, Some(Rate { ticks, packets }))
                }
            }
        };
        self.first.get_or_insert(at);
        // Avant d'ouvrir les ruptures : celles qui restent suivent le PCR d'avant.
        let loss = p.loss || self.cuts.loss_ahead(p.packet);
        match link {
            Link::Announced if !self.window.is_empty() => {
                self.cuts.new_base(at, BreakCause::PcrDiscontinuity);
            }
            Link::Anomaly => self.cuts.new_base(at, BreakCause::PcrAnomaly),
            _ => {}
        }
        self.cuts.follow(p.packet);
        if self.window.len() == WINDOW {
            self.window.pop_front();
        }
        self.window.push_back(Anchor {
            at,
            pcr: p.pcr,
            link,
            rate,
            loss,
        });
        true
    }
}
