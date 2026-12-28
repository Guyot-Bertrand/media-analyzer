//! Simulation du T-STD.
//!
//! Chaque octet a un instant d'entrée et un instant de sortie, exacts : le temps se compte en fractions
//! de tick où la durée d'un octet, à chaque débit, est entière. Le texte ne dit pas quand un octet en
//! cours de transfert change de buffer ; la lecture retenue est la plus favorable au flux :
//!
//! - un octet sort au plus tôt : dès son entrée dans un buffer vide, sinon la durée d'un octet après le
//!   précédent ;
//! - une faute doit rester vraie si les instants reçus, arrondis au tick, se trompent d'un tick.
//!
//! Un débordement d'un octet et un retard d'un tick sont donc vus ; une fraction d'octet, non.

use std::collections::VecDeque;

use ma_core::{EpisodeRule, TICKS_PER_SECOND, UnjudgedWhy};

use crate::messages::{
    AU_TOO_LARGE, DELAY, EB_OVERFLOW, EB_UNDERFLOW, MB_NOT_EMPTY, MB_OVERFLOW, MB_UNDERFLOW,
    TB_NOT_EMPTY, TB_OVERFLOW,
};
use crate::steps::{Steps, busy, catch_up, div};
use crate::wire::{Wire, checksum, wire};
use crate::{Transfer, TstdParams};

/// Images, suites d'octets ou intervalles en attente au plus : au-delà, la simulation repart vide
/// ([`UnjudgedWhy::Backlog`]).
pub const MAX_WAITING: usize = 65_536;

/// Bits d'un octet × ticks par seconde.
const BYTE: u64 = 8 * TICKS_PER_SECOND.unsigned_abs();
/// Intervalles entre les octets d'un paquet de 188.
const GAPS: u64 = 187;
/// Plus grand nombre de fractions par tick ; au-delà, les durées sont arrondies vers le bas, en faveur
/// du flux, à moins de 2^-35 tick par octet.
const MAX_SCALE: u64 = 1 << 36;
/// Plus grand écart avec l'origine, en ticks : 120 jours.
const MAX_SPAN: i64 = 1 << 48;
/// Hors de toute date possible, sans risque de dépassement.
const FAR: i128 = 1 << 120;
/// Derniers paquets gardés pour dater le premier octet d'une image.
const RECENT: usize = 256;

/// Buffer d'une courbe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Buf {
    Tb,
    Mb,
    Eb,
}

/// Paquet de la vidéo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    /// Arrivée du premier et du dernier octets, en ticks de 27 MHz, dans la même base de temps.
    pub t0: i64,
    pub t1: i64,
    /// Octets du paquet : 188.
    pub bytes: u16,
    /// Octets d'en-tête PES, puis de charge PES, à la fin du paquet.
    pub pes_header: u16,
    pub payload: u16,
    /// Paquet répété : il passe par TB seulement.
    pub duplicate: bool,
    /// Image dont il porte des octets, pour situer une faute.
    pub decode_idx: u32,
    /// Instants sûrs. Sinon, TB et MB ne sont plus jugés jusqu'à ce qu'ils se vident.
    pub judged: bool,
}

/// Image à retirer d'EB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Au {
    pub decode_idx: u32,
    /// Rang de son dernier octet parmi les octets de charge donnés au modèle, à partir de 0. Elle
    /// commence après la précédente.
    pub payload_end: u64,
    /// Instant de décodage, en ticks de 27 MHz.
    pub removal: i64,
    /// Entière, et datée avec certitude.
    pub judged: bool,
    /// Son dernier octet est arrivé avant son retrait. Sinon elle a déjà son message (`buf-late`).
    pub on_time: bool,
}

/// Reçoit les résultats. Instants en ticks de 27 MHz ; dans l'ordre du temps pour un même buffer, à
/// quelques ticks près pour MB.
pub trait Sink {
    /// Octets dans un buffer. TB : au premier octet d'un paquet, avant et avec lui, puis au dernier.
    /// MB : de même à l'entrée d'un paquet, avant lui, et à son dernier octet. EB : à chaque retrait,
    /// avant et après. Entre deux points, TB et MB ne montent que pendant un paquet, EB qu'entre deux
    /// retraits.
    fn level(&mut self, buf: Buf, t: i64, bytes: u64);
    /// Faute d'une règle de [`crate::messages::RULES`] ; `value` : voir la règle.
    fn fault(&mut self, rule: &'static EpisodeRule, decode_idx: u32, t: i64, value: i64);
    /// Rien n'est jugé pour un temps à partir de cette image ; une fois par cause et par épisode.
    fn unjudged(&mut self, why: UnjudgedWhy, decode_idx: u32, t: i64);
}

/// Octets d'un paquet qui vont dans MB : en-tête PES, puis charge.
#[derive(Debug, Clone, Copy)]
struct Batch {
    /// Entrée dans MB de l'octet `i` du paquet : la plus tardive des deux.
    queued: Steps,
    direct: Steps,
    /// Premier octet pour lequel `direct` l'emporte.
    switch: u64,
    header: u64,
    payload: u64,
    end: u64,
    decode_idx: u32,
    judged: bool,
}
wire!(Batch {
    queued,
    direct,
    switch,
    header,
    payload,
    end,
    decode_idx,
    judged
});

impl Batch {
    fn at(&self, i: u64) -> i128 {
        self.queued.at(i).max(self.direct.at(i))
    }
}

/// Paquet qui entre dans MB octet par octet : MB peut déborder pendant son entrée.
#[derive(Debug, Clone, Copy)]
struct Entering {
    batch: Batch,
    /// Premier octet pas encore entré.
    next: u64,
}
wire!(Entering { batch, next });

/// Occupation de MB à compter après l'entrée d'un octet.
#[derive(Debug, Clone, Copy)]
struct Count {
    /// Quand compter.
    due: i128,
    /// Octets entrés dans MB jusqu'à celui-là, depuis le début.
    entered: u64,
    /// Dernier octet du paquet : son entrée.
    last: Option<i128>,
    decode_idx: u32,
    judged: bool,
}
wire!(Count {
    due,
    entered,
    last,
    decode_idx,
    judged
});

/// Octets de charge dans MB, entrés à intervalles égaux.
#[derive(Debug, Clone, Copy)]
struct Piece {
    n: u64,
    arrive: Steps,
    /// Octets d'en-tête PES juste avant, et entrée du premier.
    header: u64,
    header_at: i128,
}
wire!(Piece {
    n,
    arrive,
    header,
    header_at
});

wire!(Steps { t0, step });

/// Entrée dans EB fixée d'avance pour les octets `from` à `to`.
#[derive(Debug, Clone, Copy)]
struct Interval {
    from: u64,
    to: u64,
    /// `None` : instants inconnus, les octets passent aussitôt.
    span: Option<Span>,
}
wire!(Interval { from, to, span });

/// L'octet de rang `i` entre à `t0 + (i − origin + 1) × (t1 − t0) / n`.
#[derive(Debug, Clone, Copy)]
struct Span {
    origin: u64,
    n: u64,
    t0: i64,
    t1: i64,
}
wire!(Span { origin, n, t0, t1 });

/// Charge d'un paquet récent, par son arrivée dans TB.
#[derive(Debug, Clone, Copy)]
struct Recent {
    rank: u64,
    n: u64,
    arrive: Steps,
}
wire!(Recent { rank, n, arrive });

#[derive(Debug, Clone, Copy)]
struct Waiting {
    decode_idx: u32,
    start: u64,
    end: u64,
    /// Instant de décodage, et retrait simulé : jamais avant le précédent, ni avant l'annonce.
    due: i128,
    removal: i128,
    judged: bool,
    on_time: bool,
    /// Débordement d'EB déjà examiné.
    checked: bool,
    /// Entrée du dernier octet dans EB.
    complete: Option<i128>,
}
wire!(Waiting {
    decode_idx,
    start,
    end,
    due,
    removal,
    judged,
    on_time,
    checked,
    complete
});

#[derive(Debug, Clone)]
struct State {
    /// Tick de l'instant 0 ; `None` avant le premier paquet.
    base: Option<i64>,
    /// Dernier paquet reçu.
    last_t0: i64,
    last_t1: i64,
    last_idx: u32,

    /// Sortie du dernier octet de TB, et début de la période sans vide.
    tb_exit: i128,
    tb_since: i128,
    tb_doubt: bool,

    /// Octets de charge reçus.
    received: u64,
    /// Rang à partir duquel tout est connu.
    trusted: u64,
    recent: VecDeque<Recent>,
    /// Première image pas encore annoncée : son rang, et l'arrivée de son premier octet.
    au_start: u64,
    au_first: Option<i128>,

    /// Paquets encore dans TB, puis celui qui entre dans MB.
    coming: VecDeque<Batch>,
    entering: Option<Entering>,
    counts: VecDeque<Count>,
    /// Plus grande occupation comptée pour le paquet en cours.
    peak: u64,

    mb: VecDeque<Piece>,
    /// Octets entrés dans MB et sortis de MB, en-têtes compris.
    entered: u64,
    left: u64,
    /// En-tête PES dont la charge n'est pas encore entrée, et son entrée.
    tail: u64,
    tail_at: i128,
    mb_since: i128,
    mb_doubt: bool,

    /// Octets passés dans EB, sortie du dernier de MB, et dernier retrait : aucune sortie retenue par EB
    /// plein n'est plus tôt.
    out: u64,
    exit: i128,
    freed: i128,
    /// Octets retirés d'EB.
    removed: u64,
    /// Images annoncées, les plus anciennes d'abord ; `gone` d'entre elles sont retirées, et `full`
    /// entières dans EB.
    aus: VecDeque<Waiting>,
    gone: u64,
    full: u64,

    intervals: VecDeque<Interval>,
    /// Premier octet sans intervalle, et fin des derniers instants inconnus.
    planned: u64,
    unplanned: u64,
    said_unplanned: bool,
    /// (rang, retard) d'octets entrés dans EB après l'instant fixé.
    behind: VecDeque<Behind>,
}
wire!(State {
    base,
    last_t0,
    last_t1,
    last_idx,
    tb_exit,
    tb_since,
    tb_doubt,
    received,
    trusted,
    recent,
    au_start,
    au_first,
    coming,
    entering,
    counts,
    peak,
    mb,
    entered,
    left,
    tail,
    tail_at,
    mb_since,
    mb_doubt,
    out,
    exit,
    freed,
    removed,
    aus,
    gone,
    full,
    intervals,
    planned,
    unplanned,
    said_unplanned,
    behind,
});

#[derive(Debug, Clone, Copy)]
struct Behind {
    rank: u64,
    late: i128,
}
wire!(Behind { rank, late });

impl State {
    fn new() -> State {
        State {
            base: None,
            last_t0: 0,
            last_t1: 0,
            last_idx: 0,
            tb_exit: -FAR,
            tb_since: 0,
            tb_doubt: false,
            received: 0,
            trusted: 0,
            recent: VecDeque::new(),
            au_start: 0,
            au_first: None,
            coming: VecDeque::new(),
            entering: None,
            counts: VecDeque::new(),
            peak: 0,
            mb: VecDeque::new(),
            entered: 0,
            left: 0,
            tail: 0,
            tail_at: 0,
            mb_since: 0,
            mb_doubt: false,
            out: 0,
            exit: -FAR,
            freed: -FAR,
            removed: 0,
            aus: VecDeque::new(),
            gone: 0,
            full: 0,
            intervals: VecDeque::new(),
            planned: 0,
            unplanned: 0,
            said_unplanned: false,
            behind: VecDeque::new(),
        }
    }
}

/// Fractions de tick, et durées dans cette unité.
#[derive(Debug, Clone, Copy)]
struct Scale {
    tick: i128,
    /// Durée d'un octet à Rx, puis à Rbx (0 sans fuite).
    rx: i128,
    rbx: i128,
    /// Attente avant de compter TB et MB.
    tb_wait: i128,
    mb_wait: i128,
    /// Durée sans vide au-delà de laquelle il y a faute.
    second: i128,
}

impl Scale {
    fn new(p: &TstdParams) -> Scale {
        let rx = p.rx.max(1);
        let rbx = match p.transfer {
            Transfer::Leak { rbx } => Some(rbx.max(1)),
            Transfer::Schedule => None,
        };
        // Plus petite échelle où tout est entier.
        let need = [Some(rx), rbx]
            .into_iter()
            .flatten()
            .try_fold(GAPS, |all, rate| {
                let part = rate / gcd(rate, BYTE);
                let all = (all / gcd(all, part)).checked_mul(part)?;
                (all <= MAX_SCALE).then_some(all)
            });
        let scale = i128::from(need.unwrap_or(GAPS << 28));
        let byte = |rate: u64| i128::from(BYTE) * scale / i128::from(rate);
        let (rx, rbx) = (byte(rx), rbx.map_or(0, byte));
        Scale {
            tick: scale,
            rx,
            rbx,
            // La marge d'un octet couvre l'arrondi d'un tick, sauf aux très hauts débits.
            tb_wait: (scale - rx).max(0),
            // Entre le premier bit d'un octet et le dernier, MB se vide aussi.
            mb_wait: (scale + rx - rbx).max(0),
            second: i128::from(TICKS_PER_SECOND + 1) * scale,
        }
    }

    fn ticks(&self, t: i128) -> i64 {
        i64::try_from(t.div_euclid(self.tick)).unwrap_or(if t < 0 { i64::MIN } else { i64::MAX })
    }
}

fn signed(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// Ce qui arrive ensuite dans MB et EB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Next {
    Enter,
    /// Débordement d'EB, un tick avant un retrait.
    Check,
    Remove,
    Count,
}

/// T-STD d'une vidéo : TB, MB et EB.
///
/// Il part vide : un contenu inconnu ne peut que cacher un débordement, pas en inventer un. L'appelant
/// donne les paquets dans l'ordre, et :
///
/// - une image aussitôt après le paquet qui la finit ([`Tstd::access_unit`]) ;
/// - avec [`Transfer::Schedule`], l'intervalle d'un octet avant le paquet qui le porte
///   ([`Tstd::schedule`]) ;
/// - un nouveau modèle à chaque tronçon et après une perte.
///
/// Une image retirée incomplète (retard, faible délai, trop grosse pour EB) n'arrête rien : ses octets
/// suivants traversent EB sans l'occuper. Une image en retard quitte EB dès son annonce.
#[derive(Debug, Clone)]
pub struct Tstd {
    p: TstdParams,
    u: Scale,
    s: State,
}

impl Tstd {
    #[must_use]
    pub fn new(p: TstdParams) -> Tstd {
        Tstd {
            p,
            u: Scale::new(&p),
            s: State::new(),
        }
    }

    /// Instant dans l'unité du modèle, borné à [`MAX_SPAN`] de l'origine.
    fn time(&self, t: i64) -> i128 {
        let d = t.saturating_sub(self.s.base.unwrap_or(0));
        i128::from(d.clamp(-MAX_SPAN, MAX_SPAN)) * self.u.tick
    }

    fn tick(&self, t: i128) -> i64 {
        self.s.base.unwrap_or(0).saturating_add(self.u.ticks(t))
    }

    /// Repart vide à l'instant `at` ; ce qui a déjà été reçu n'est plus suivi.
    fn restart(&mut self, at: i64, why: UnjudgedWhy, out: &mut dyn Sink) {
        let old = std::mem::replace(&mut self.s, State::new());
        let seen = old.received;
        self.s = State {
            base: Some(at),
            last_t0: at,
            last_t1: at,
            last_idx: old.last_idx,
            received: seen,
            trusted: seen,
            au_start: old.au_start,
            out: seen,
            removed: seen,
            intervals: old.intervals,
            planned: old.planned.max(seen),
            unplanned: old.unplanned,
            said_unplanned: old.said_unplanned,
            ..State::new()
        };
        out.unjudged(why, self.s.last_idx, at);
    }

    /// Paquet suivant de la vidéo. Un instant qui recule, ou un premier octet daté après le dernier,
    /// fait repartir la simulation ([`UnjudgedWhy::ClockBreak`]).
    pub fn packet(&mut self, e: &Entry, out: &mut dyn Sink) {
        let n = u64::from(e.bytes);
        if n == 0 {
            return;
        }
        let mut e = *e;
        self.s.last_idx = e.decode_idx;
        let near = |from: i64, to: i64| {
            to.checked_sub(from)
                .is_some_and(|d| (0..=MAX_SPAN).contains(&d))
        };
        let torn = !near(e.t0, e.t1);
        if torn {
            // Daté de part et d'autre d'un saut : seul le dernier octet compte.
            e.t0 = e.t1;
            e.judged = false;
        }
        let follows = match self.s.base {
            None => true,
            Some(base) => near(base, e.t1) && e.t0 >= self.s.last_t1,
        };
        if torn || !follows {
            self.restart(e.t0, UnjudgedWhy::ClockBreak, out);
        }
        self.s.base.get_or_insert(e.t0);
        (self.s.last_t0, self.s.last_t1) = (e.t0, e.t1);
        let t0 = self.time(e.t0);
        self.run(t0, out);
        if self.s.coming.len() >= MAX_WAITING || self.s.mb.len() >= MAX_WAITING {
            self.restart(e.t0, UnjudgedWhy::Backlog, out);
        }
        // Un nouveau départ a pu changer l'origine.
        let arrive = Steps {
            t0: self.time(e.t0),
            step: if n == 1 {
                0
            } else {
                div(self.time(e.t1) - self.time(e.t0), i128::from(n - 1))
            },
        };
        let queued = self.transport(&e, arrive, n, out);
        if !e.duplicate {
            self.deliver(&e, arrive, queued, n, out);
        }
    }

    /// TB : tous les octets du paquet ; rend leurs sorties au débit Rx (jamais avant leur arrivée).
    fn transport(&mut self, e: &Entry, arrive: Steps, n: u64, out: &mut dyn Sink) -> Steps {
        let (s, u) = (&mut self.s, &self.u);
        let before = s.tb_exit;
        let empty = before <= arrive.t0;
        let queued = Steps {
            t0: arrive.t0.max(before + u.rx),
            step: u.rx,
        };
        let held = |exit: i128, t: i128| {
            let left = exit - t - u.tb_wait;
            if left < 0 {
                0
            } else if u.rx == 0 {
                1
            } else {
                u64::try_from(div(left, u.rx))
                    .unwrap_or(u64::MAX)
                    .saturating_add(1)
            }
        };
        let last = arrive.at(n - 1);
        s.tb_exit = queued.at(n - 1).max(last);
        let first = held(queued.t0, arrive.t0);
        let end = held(s.tb_exit, last);
        out.level(Buf::Tb, e.t0, held(before, arrive.t0));
        out.level(Buf::Tb, e.t0, first);
        out.level(Buf::Tb, e.t1, end);
        if empty {
            s.tb_doubt = false;
        }
        s.tb_doubt |= !e.judged;
        let (longest, end_of) = busy(&mut s.tb_since, empty, queued, arrive, n, u.second);
        if !s.tb_doubt {
            // L'occupation varie dans un seul sens pendant un paquet, tant que TB n'est pas vide.
            let peak = first.max(end);
            if peak > self.p.tb_bytes.into() {
                out.fault(&TB_OVERFLOW, e.decode_idx, e.t1, signed(peak));
            }
            if longest > u.second {
                let at = self.tick(end_of);
                out.fault(&TB_NOT_EMPTY, e.decode_idx, at, u.ticks(longest));
            }
        }
        queued
    }

    /// En-tête et charge PES, à leur sortie de TB.
    fn deliver(&mut self, e: &Entry, arrive: Steps, queued: Steps, n: u64, out: &mut dyn Sink) {
        let payload = u64::from(e.payload).min(n);
        let header = u64::from(e.pes_header).min(n - payload);
        if payload + header == 0 {
            return;
        }
        let s = &mut self.s;
        s.coming.push_back(Batch {
            queued,
            direct: arrive,
            switch: catch_up(queued, arrive, n),
            header,
            payload,
            end: n,
            decode_idx: e.decode_idx,
            judged: e.judged,
        });
        if payload == 0 {
            return;
        }
        let rank = s.received;
        s.received += payload;
        let seen = Recent {
            rank,
            n: payload,
            arrive: Steps {
                t0: arrive.at(n - payload),
                ..arrive
            },
        };
        if s.au_first.is_none() {
            s.au_first = seen.find(s.au_start);
        }
        if s.recent.len() == RECENT {
            s.recent.pop_front();
        }
        s.recent.push_back(seen);
        if self.p.transfer == Transfer::Schedule {
            self.unplanned(rank + payload);
            if rank >= self.s.unplanned {
                self.s.said_unplanned = false;
            } else if !self.s.said_unplanned {
                self.s.said_unplanned = true;
                out.unjudged(UnjudgedWhy::NoSchedule, e.decode_idx, e.t0);
            }
        }
    }

    /// Les octets sans intervalle, jusqu'à `to` exclu, passent aussitôt dans EB.
    fn unplanned(&mut self, to: u64) {
        let s = &mut self.s;
        if s.planned >= to {
            return;
        }
        match s.intervals.back_mut() {
            Some(last) if last.span.is_none() => last.to = to - 1,
            _ => s.intervals.push_back(Interval {
                from: s.planned,
                to: to - 1,
                span: None,
            }),
        }
        (s.planned, s.unplanned) = (to, to);
    }

    /// Méthode [`Transfer::Schedule`] : les octets de charge `from` à `to` entrent dans EB à
    /// intervalles égaux, `to` à `t1`, et `from` un intervalle après `t0`. À donner dans l'ordre, avant
    /// les paquets qui les portent ; un octet sans intervalle n'est pas jugé
    /// ([`UnjudgedWhy::NoSchedule`]).
    pub fn schedule(&mut self, from: u64, to: u64, t0: i64, t1: i64) {
        if self.p.transfer != Transfer::Schedule
            || to < from.max(self.s.planned)
            || to == u64::MAX
            || t1 < t0
            || self.s.intervals.len() + 1 >= MAX_WAITING
        {
            return;
        }
        self.unplanned(from);
        self.s.intervals.push_back(Interval {
            from: self.s.planned,
            to,
            span: Some(Span {
                origin: from,
                n: to - from + 1,
                t0,
                t1,
            }),
        });
        self.s.planned = to + 1;
    }

    /// Image suivante, dans l'ordre de décodage. À donner aussitôt après le paquet qui la finit : un
    /// paquet reçu après son retrait compte sur la place qu'elle a laissée.
    pub fn access_unit(&mut self, au: &Au, out: &mut dyn Sink) {
        let start = self.s.au_start;
        if au.payload_end < start || self.s.base.is_none() {
            return;
        }
        let end = au.payload_end;
        let first = self.s.au_first.take();
        self.s.au_start = end.saturating_add(1);
        let next = self.s.au_start;
        self.s.au_first = self.s.recent.iter().rev().find_map(|r| r.find(next));
        if end < self.s.trusted {
            return;
        }
        if self.s.aus.len() >= MAX_WAITING {
            self.restart(self.s.last_t0, UnjudgedWhy::Backlog, out);
            return;
        }
        let due = self.time(au.removal);
        let mut judged = au.judged && start >= self.s.trusted;
        if judged && end >= self.s.received {
            // Tous ses octets n'ont pas été donnés.
            judged = false;
            out.unjudged(UnjudgedWhy::Damaged, au.decode_idx, au.removal);
        }
        if judged {
            match first {
                Some(first) => {
                    let delay = due - first;
                    if delay >= (i128::from(self.p.max_delay) + 1) * self.u.tick {
                        let v = self.u.ticks(delay);
                        out.fault(&DELAY, au.decode_idx, au.removal, v);
                    }
                }
                // Annoncée plus de `RECENT` paquets trop tard.
                None => out.unjudged(UnjudgedWhy::Backlog, au.decode_idx, au.removal),
            }
        }
        let now = self.time(self.s.last_t0);
        let before = self.s.aus.back().map_or(self.s.freed, |a| a.removal);
        let s = &mut self.s;
        let complete = (end < s.out).then_some(-FAR);
        s.full += u64::from(complete.is_some());
        s.aus.push_back(Waiting {
            decode_idx: au.decode_idx,
            start,
            end,
            due,
            removal: due.max(before).max(now),
            judged,
            on_time: au.on_time,
            checked: self.p.transfer != Transfer::Schedule,
            complete,
        });
    }

    /// Fin du flux : les images restantes sont retirées et jugées.
    pub fn finish(mut self, out: &mut dyn Sink) {
        self.run(FAR, out);
        self.drain(FAR, out);
        let s = &self.s;
        let left = s.out.saturating_sub(s.removed);
        if self.p.transfer == Transfer::Schedule
            && left > self.p.eb_bytes
            && s.removed >= s.unplanned
        {
            out.fault(&EB_OVERFLOW, s.last_idx, self.tick(s.exit), signed(left));
        }
    }

    /// MB et EB jusqu'à l'instant `to` compris.
    fn run(&mut self, to: i128, out: &mut dyn Sink) {
        loop {
            // À égalité : un octet qui entre, puis un retrait, puis le compte.
            let enter = match (&self.s.entering, self.s.coming.front()) {
                (Some(e), _) => e.batch.at(e.next),
                (None, Some(b)) => b.at(b.end - b.payload - b.header),
                (None, None) => i128::MAX,
            };
            let count = self.s.counts.front().map_or(i128::MAX, |c| c.due);
            let remove = usize::try_from(self.s.gone)
                .ok()
                .and_then(|i| self.s.aus.get(i))
                .map_or((i128::MAX, Next::Remove), |a| {
                    if a.checked {
                        (a.removal, Next::Remove)
                    } else {
                        (a.removal - self.u.tick, Next::Check)
                    }
                });
            // `min_by_key` garde le premier à égalité.
            let (t, next) = [(enter, Next::Enter), remove, (count, Next::Count)]
                .into_iter()
                .min_by_key(|e| e.0)
                .unwrap_or(remove);
            if t > to {
                return;
            }
            match next {
                Next::Enter => self.enter(t, to, out),
                Next::Count => self.count(t, out),
                Next::Check => self.check(t, out),
                Next::Remove => self.remove(t, out),
            }
        }
    }

    /// Le paquet suivant entre dans MB, ou son octet suivant quand MB peut déborder. `to` : instant
    /// jusqu'où tous les retraits sont connus.
    fn enter(&mut self, t: i128, to: i128, out: &mut dyn Sink) {
        if let Some(e) = self.s.entering.take() {
            self.fill(&e.batch, e.next, e.next + 1);
            return;
        }
        let Some(batch) = self.s.coming.pop_front() else {
            return;
        };
        self.drain(t - 1, out);
        let held = self.s.entered - self.s.left;
        out.level(Buf::Mb, self.tick(t), held);
        if held == 0 {
            self.s.mb_doubt = false;
        }
        self.s.mb_doubt |= !batch.judged;
        let size = batch.payload + batch.header;
        let first = batch.end - size;
        let end = batch.at(batch.end - 1) + self.u.mb_wait;
        if held.saturating_add(size) > self.p.mb_bytes && !self.stalled(end, to) {
            self.fill(&batch, first, first + 1);
        } else {
            self.fill(&batch, first, batch.end);
        }
    }

    /// EB est plein et le reste jusqu'à l'instant `end` : rien ne sort de MB, qui ne fait que monter.
    fn stalled(&self, end: i128, to: i128) -> bool {
        let s = &self.s;
        let next = usize::try_from(s.gone).ok().and_then(|i| s.aus.get(i));
        matches!(self.p.transfer, Transfer::Leak { .. })
            && s.out >= s.removed.saturating_add(self.p.eb_bytes)
            && next.map_or(end <= to, |a| a.removal > end)
    }

    /// Les octets `from` à `to` exclu du paquet entrent dans MB.
    fn fill(&mut self, b: &Batch, from: u64, to: u64) {
        let s = &mut self.s;
        s.entered += to - from;
        s.counts.push_back(Count {
            due: b.at(to - 1) + self.u.mb_wait - 1,
            entered: s.entered,
            last: (to == b.end).then(|| b.at(to - 1)),
            decode_idx: b.decode_idx,
            judged: !s.mb_doubt,
        });
        s.entering = (to < b.end).then_some(Entering {
            batch: *b,
            next: to,
        });
        let body = b.end - b.payload;
        if from < body {
            let n = to.min(body) - from;
            if s.tail == 0 {
                s.tail_at = b.at(from);
            }
            s.tail += n;
        }
        let from = from.max(body);
        let turn = b.switch.clamp(from, to.max(from));
        for (from, to, steps) in [(from, turn, b.queued), (turn, to, b.direct)] {
            if from >= to {
                continue;
            }
            let t0 = steps.at(from);
            // Octet par octet : une seule suite tant que l'intervalle ne change pas.
            if s.tail == 0
                && let Some(last) = s.mb.back_mut()
                && last.arrive.step == steps.step
                && last.arrive.at(last.n) == t0
            {
                last.n += to - from;
                continue;
            }
            s.mb.push_back(Piece {
                n: to - from,
                arrive: Steps { t0, ..steps },
                header: std::mem::take(&mut s.tail),
                header_at: s.tail_at,
            });
        }
    }

    /// Occupation de MB après un octet entré.
    fn count(&mut self, t: i128, out: &mut dyn Sink) {
        self.drain(t, out);
        let Some(c) = self.s.counts.pop_front() else {
            return;
        };
        // Des octets entrés depuis ont pu sortir aussi.
        let held = c.entered.saturating_sub(self.s.left);
        self.s.peak = self.s.peak.max(held);
        let Some(last) = c.last else {
            return;
        };
        let peak = std::mem::take(&mut self.s.peak);
        let at = self.tick(last);
        out.level(Buf::Mb, at, held);
        if peak > self.p.mb_bytes && c.judged {
            out.fault(&MB_OVERFLOW, c.decode_idx, at, signed(peak));
        }
    }

    /// EB déborde-t-il avant ce retrait ?
    fn check(&mut self, t: i128, out: &mut dyn Sink) {
        self.drain(t, out);
        let s = &mut self.s;
        let inside = s.out.saturating_sub(s.removed);
        let known = s.removed >= s.unplanned;
        let Some(a) = usize::try_from(s.gone).ok().and_then(|i| s.aus.get_mut(i)) else {
            return;
        };
        a.checked = true;
        // En retard, elle aurait déjà dû quitter EB.
        if inside > self.p.eb_bytes && known && a.judged && a.on_time {
            let (idx, at) = (a.decode_idx, a.removal);
            out.fault(&EB_OVERFLOW, idx, self.tick(at), signed(inside));
        }
    }

    /// Retrait de l'image suivante.
    fn remove(&mut self, t: i128, out: &mut dyn Sink) {
        self.drain(t, out);
        let at = self.tick(t);
        let s = &mut self.s;
        let Some(a) = usize::try_from(s.gone)
            .ok()
            .and_then(|i| s.aus.get(i))
            .copied()
        else {
            return;
        };
        out.level(Buf::Eb, at, s.out.saturating_sub(s.removed));
        s.removed = s.removed.max(a.end.saturating_add(1));
        out.level(Buf::Eb, at, s.out.saturating_sub(s.removed));
        s.freed = t;
        s.gone += 1;
        let size = (a.end - a.start).saturating_add(1);
        if a.judged && size > self.p.eb_bytes {
            out.fault(&AU_TOO_LARGE, a.decode_idx, self.tick(a.due), signed(size));
        }
        self.settle(out);
    }

    /// Juge les images à la fois retirées et entières.
    fn settle(&mut self, out: &mut dyn Sink) {
        while self.s.gone > 0 && self.s.full > 0 {
            let Some(a) = self.s.aus.pop_front() else {
                return;
            };
            self.s.gone -= 1;
            self.s.full -= 1;
            let mut behind = 0;
            while let Some(b) = self.s.behind.pop_front_if(|b| b.rank <= a.end) {
                behind = behind.max(b.late);
            }
            let size = (a.end - a.start).saturating_add(1);
            let exempt = self.p.low_delay || size > self.p.eb_bytes;
            if !a.judged || !a.on_time || exempt {
                continue;
            }
            let late = a.complete.unwrap_or(-FAR) - a.due;
            let (rule, late) = if late >= self.u.tick {
                (&EB_UNDERFLOW, late)
            } else {
                (&MB_UNDERFLOW, behind)
            };
            if late >= self.u.tick {
                let v = self.u.ticks(late);
                out.fault(rule, a.decode_idx, self.tick(a.due), v);
            }
        }
    }

    /// Passe de MB à EB tous les octets qui le peuvent jusqu'à l'instant `to` compris.
    fn drain(&mut self, to: i128, out: &mut dyn Sink) {
        while let Some(piece) = self.s.mb.front().copied() {
            let left = match self.p.transfer {
                Transfer::Leak { .. } => self.leak(&piece, to, out),
                Transfer::Schedule => self.follow(&piece, to),
            };
            let Some((n, leave)) = left else {
                return;
            };
            // Images dont le dernier octet vient d'entrer dans EB.
            let s = &mut self.s;
            let from = s.out;
            s.out += n;
            let mut done = false;
            while let Some(a) = usize::try_from(s.full).ok().and_then(|i| s.aus.get_mut(i)) {
                if a.end >= s.out {
                    break;
                }
                let i = a.end - from;
                a.complete = Some(leave.at(i).max(piece.arrive.at(i)));
                // Retardée peut-être par des données mal datées.
                a.judged &= !s.mb_doubt;
                s.full += 1;
                done = true;
            }
            s.left += n + piece.header;
            if n == piece.n {
                s.mb.pop_front();
            } else if let Some(p) = s.mb.front_mut() {
                p.n -= n;
                p.arrive.t0 = piece.arrive.at(n);
                p.header = 0;
            }
            if done {
                self.settle(out);
            }
        }
    }

    /// Fuite : nombre d'octets de `piece` qui sortent de MB jusqu'à `to`, et leurs instants (jamais avant
    /// leur entrée).
    fn leak(&mut self, piece: &Piece, to: i128, out: &mut dyn Sink) -> Option<(u64, Steps)> {
        let (s, u) = (&mut self.s, &self.u);
        let room = s
            .removed
            .saturating_add(self.p.eb_bytes)
            .saturating_sub(s.out);
        let most = piece.n.min(room);
        let leave = Steps {
            t0: piece.arrive.t0.max(s.exit + u.rbx).max(s.freed),
            step: u.rbx,
        };
        if most == 0 || leave.t0 > to {
            return None;
        }
        let exit = |i| leave.at(i).max(piece.arrive.at(i));
        let n = if exit(most - 1) <= to {
            most
        } else {
            leave.count(to).min(piece.arrive.count(to)).min(most)
        };
        let mut longest = (i128::MIN, 0);
        let mut before = s.exit;
        if piece.header > 0 {
            // L'en-tête attend seul ; il part avec le premier octet.
            if before <= piece.header_at {
                s.mb_since = piece.header_at;
            }
            before = leave.t0;
            longest = (before - s.mb_since, before);
        }
        let empty = before <= piece.arrive.t0;
        let body = busy(&mut s.mb_since, empty, leave, piece.arrive, n, u.second);
        longest = longest.max(body);
        s.exit = exit(n - 1);
        if self.p.mb_must_empty && longest.0 > u.second && !s.mb_doubt {
            let (idx, at) = (s.last_idx, self.tick(longest.1));
            out.fault(&MB_NOT_EMPTY, idx, at, self.u.ticks(longest.0));
        }
        Some((n, leave))
    }

    /// HRD ou `vbv_delay` : de même, à l'instant fixé, ou dès l'entrée dans MB si elle est plus tardive.
    fn follow(&mut self, piece: &Piece, to: i128) -> Option<(u64, Steps)> {
        while self.s.intervals.front().is_some_and(|w| w.to < self.s.out) {
            self.s.intervals.pop_front();
        }
        let w = *self.s.intervals.front()?;
        let from = self.s.out;
        // Jamais au-delà d'une image : l'instant de son dernier octet est à connaître.
        let image = usize::try_from(self.s.full)
            .ok()
            .and_then(|i| self.s.aus.get(i))
            .map_or(u64::MAX, |a| a.end);
        let most = piece.n.min(w.to.min(image) - from + 1);
        let entry = |i: u64| {
            w.span.map_or(-FAR, |p| {
                let d = self.time(p.t1) - self.time(p.t0);
                let rank = i128::from(from + i - p.origin) + 1;
                let part = rank.checked_mul(d).map_or(d, |v| div(v, p.n.into()));
                self.time(p.t0) + part
            })
        };
        let exit = |i: u64| entry(i).max(piece.arrive.at(i));
        let n = if exit(most - 1) <= to {
            most
        } else {
            // Premier octet qui sort après `to`.
            let (mut low, mut high) = (0, most - 1);
            while low < high {
                let mid = low + (high - low) / 2;
                if exit(mid) <= to {
                    low = mid + 1;
                } else {
                    high = mid;
                }
            }
            low
        };
        if n == 0 {
            return None;
        }
        let last = exit(n - 1);
        if w.span.is_some() {
            let (rank, late) = [0, n - 1]
                .map(|i| (from + i, piece.arrive.at(i) - entry(i)))
                .into_iter()
                .max_by_key(|b| b.1)?;
            if late >= self.u.tick && self.s.behind.len() < MAX_WAITING {
                self.s.behind.push_back(Behind { rank, late });
            }
        }
        // Seul l'instant du dernier octet sert ensuite.
        let leave = Steps {
            t0: self.s.exit.max(last),
            step: 0,
        };
        self.s.exit = leave.t0;
        Some((n, leave))
    }

    /// État complet, pour reprendre plus tard au même point.
    #[must_use]
    pub fn save(&self) -> Vec<u8> {
        let mut out = Vec::new();
        VERSION.put(&mut out);
        self.p.put(&mut out);
        self.s.put(&mut out);
        checksum(&out).put(&mut out);
        out
    }

    /// `None` : octets abîmés, ou écrits par une autre version.
    #[must_use]
    pub fn restore(b: &[u8]) -> Option<Tstd> {
        let (body, sum) = b.split_last_chunk::<8>()?;
        if checksum(body) != u64::from_le_bytes(*sum) {
            return None;
        }
        let mut from = body;
        if u32::get(&mut from)? != VERSION {
            return None;
        }
        let p = TstdParams::get(&mut from)?;
        let s = State::get(&mut from)?;
        from.is_empty().then(|| Tstd {
            p,
            u: Scale::new(&p),
            s,
        })
    }
}

/// À augmenter dès que l'état change de forme ou de sens.
const VERSION: u32 = 1;

wire!(TstdParams {
    tb_bytes,
    rx,
    mb_bytes,
    eb_bytes,
    transfer,
    max_delay,
    mb_must_empty,
    low_delay
});

impl Wire for Transfer {
    fn put(&self, out: &mut Vec<u8>) {
        match self {
            Transfer::Leak { rbx } => Some(*rbx),
            Transfer::Schedule => None,
        }
        .put(out);
    }

    fn get(from: &mut &[u8]) -> Option<Transfer> {
        Some(match Option::get(from)? {
            Some(rbx) => Transfer::Leak { rbx },
            None => Transfer::Schedule,
        })
    }
}

impl Recent {
    /// Arrivée de l'octet de rang `rank`, s'il est dans ce paquet.
    fn find(&self, rank: u64) -> Option<i128> {
        let i = rank.checked_sub(self.rank)?;
        (i < self.n).then(|| self.arrive.at(i))
    }
}
