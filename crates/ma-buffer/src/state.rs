//! État d'une simulation, et son écriture en octets.

use std::collections::VecDeque;

use crate::steps::{Steps, div};
use crate::wire::{Follow, Run, Wire, wire};
use crate::{Tolerance, Transfer, TstdParams};

/// Hors de toute date possible, sans risque de dépassement.
pub(crate) const FAR: i128 = 1 << 120;

/// Octets d'un paquet qui vont dans MB : en-tête PES, puis charge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Batch {
    /// Entrée dans MB de l'octet `i` du paquet : la plus tardive des deux.
    pub queued: Steps,
    pub direct: Steps,
    /// Premier octet pour lequel `direct` l'emporte.
    pub switch: u64,
    pub header: u64,
    pub payload: u64,
    pub end: u64,
    pub decode_idx: u32,
    pub judged: bool,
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

/// Dernier paquet passé par TB : ses `n` octets, et la sortie du dernier d'avant lui.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Passing {
    pub arrive: Steps,
    pub queued: Steps,
    pub n: u64,
    pub before: i128,
}
wire!(Passing {
    arrive,
    queued,
    n,
    before
});

impl Passing {
    /// Octets dans TB juste avant l'instant `t`, qui n'est pas avant le premier du paquet ; `rx` : durée d'un octet.
    pub(crate) fn held(&self, t: i128, rx: i128) -> u64 {
        let old = match self.before - t {
            left if left < 0 => 0,
            _ if rx == 0 => 1,
            left => u64::try_from(div(left, rx))
                .unwrap_or(u64::MAX)
                .saturating_add(1),
        };
        let entered = self.arrive.count(t - 1).min(self.n);
        old.saturating_add(entered - self.queued.count(t - 1).min(entered))
    }
}

impl Follow for Batch {
    fn put_after(&self, before: Option<&Batch>, out: &mut Vec<u8>) {
        let same = before.map(Batch::next) == Some(*self);
        same.put(out);
        if !same {
            self.put(out);
        }
    }

    fn get_after(before: Option<&Batch>, from: &mut &[u8]) -> Option<Batch> {
        if bool::get(from)? {
            before.map(Batch::next)
        } else {
            Batch::get(from)
        }
    }
}

impl Batch {
    /// Paquet semblable, qui suit celui-ci dans TB sans l'avoir vu vide.
    fn next(&self) -> Batch {
        let queued = Steps {
            t0: self.queued.at(self.end),
            ..self.queued
        };
        Batch {
            queued,
            direct: queued,
            ..*self
        }
    }

    /// Octets entrés dans MB jusqu'à l'instant `t` compris, parmi ceux du paquet d'avant `to`.
    pub(crate) fn entered(&self, t: i128, to: u64) -> u64 {
        let first = self.end - self.payload - self.header;
        let n = self.queued.count(t).min(self.direct.count(t));
        n.clamp(first, to.max(first)) - first
    }

    pub(crate) fn at(&self, i: u64) -> i128 {
        self.queued.at(i).max(self.direct.at(i))
    }
}

/// Paquet qui entre dans MB octet par octet : MB peut déborder pendant son entrée.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Entering {
    pub batch: Batch,
    /// Premier octet pas encore entré.
    pub next: u64,
}
wire!(Entering { batch, next });

/// Occupation de MB à compter après l'entrée d'un octet.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Count {
    /// Quand compter.
    pub due: i128,
    /// Octets entrés dans MB jusqu'à celui-là, depuis le début.
    pub entered: u64,
    /// Dernier octet du paquet : son entrée.
    pub last: Option<i128>,
    pub decode_idx: u32,
    pub judged: bool,
}
wire!(Count {
    due,
    entered,
    last,
    decode_idx,
    judged
});

/// Instant d'entrée qui ne sert plus.
pub(crate) const PAST: Steps = Steps { t0: -FAR, step: 0 };

/// Octets de charge dans MB, entrés à intervalles égaux ; [`PAST`] : l'octet d'avant y est encore, et plus rien ne
/// dépend de leur entrée.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Piece {
    pub n: u64,
    pub arrive: Steps,
    /// Octets d'en-tête PES juste avant, et entrée du premier.
    pub header: u64,
    pub header_at: i128,
}

impl Follow for Piece {
    fn put_after(&self, before: Option<&Piece>, out: &mut Vec<u8>) {
        let past = self.arrive == PAST;
        let same = before.is_some_and(|b| b.n == self.n);
        let led = self.header > 0;
        out.push(u8::from(past) | u8::from(same) << 1 | u8::from(led) << 2);
        if !same {
            self.n.put(out);
        }
        if led {
            self.header.put(out);
            self.header_at.put(out);
        }
        if !past {
            self.arrive.put(out);
        }
    }

    fn get_after(before: Option<&Piece>, from: &mut &[u8]) -> Option<Piece> {
        let how = u8::get(from)?;
        let n = if how & 2 == 0 {
            u64::get(from)?
        } else {
            before?.n
        };
        let (header, header_at) = if how & 4 == 0 {
            (0, 0)
        } else {
            (u64::get(from)?, i128::get(from)?)
        };
        let arrive = if how & 1 == 0 {
            Steps::get(from)?
        } else {
            PAST
        };
        Some(Piece {
            n,
            arrive,
            header,
            header_at,
        })
    }
}

wire!(Steps { t0, step });

/// Entrée dans EB fixée d'avance pour les octets `from` à `to`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Interval {
    pub from: u64,
    pub to: u64,
    /// `None` : instants inconnus, les octets passent aussitôt.
    pub span: Option<Span>,
}
wire!(Interval { from, to, span });

/// L'octet de rang `i` entre à `t0 + (i − origin + 1) × (t1 − t0) / n`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Span {
    pub origin: u64,
    pub n: u64,
    pub t0: i64,
    pub t1: i64,
}
wire!(Span { origin, n, t0, t1 });

/// Charge d'un paquet récent, par son arrivée dans TB.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Recent {
    pub rank: u64,
    pub n: u64,
    pub arrive: Steps,
}
wire!(Recent { rank, n, arrive });

#[derive(Debug, Clone, Copy)]
pub(crate) struct Waiting {
    pub decode_idx: u32,
    pub start: u64,
    pub end: u64,
    /// Instant de décodage, et retrait simulé : jamais avant le précédent, ni avant l'annonce.
    pub due: i128,
    pub removal: i128,
    pub judged: bool,
    pub on_time: bool,
    /// Quand compter EB, un peu avant le retrait ; `None` : débordement pas jugé.
    pub check: Option<i128>,
    /// Octets passés dans EB à cet instant.
    pub before: Option<u64>,
    /// Entrée du dernier octet dans EB.
    pub complete: Option<i128>,
}
wire!(Waiting {
    decode_idx,
    start,
    end,
    due,
    removal,
    judged,
    on_time,
    check,
    before,
    complete
});

#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)] // faits indépendants
pub(crate) struct State {
    /// Tick de l'instant 0 ; `None` avant le premier paquet.
    pub base: Option<i64>,
    /// Dernier paquet reçu.
    pub last_t0: i64,
    pub last_t1: i64,
    pub last_idx: u32,

    /// Sortie du dernier octet de TB, et début de la période sans vide.
    pub tb_exit: i128,
    pub tb_since: i128,
    pub tb_doubt: bool,
    pub passing: Option<Passing>,

    /// Octets de charge reçus.
    pub received: u64,
    /// Rang à partir duquel tout est connu.
    pub trusted: u64,
    pub recent: VecDeque<Recent>,
    /// Première image pas encore annoncée : son rang, et l'arrivée de son premier octet.
    pub au_start: u64,
    pub au_first: Option<i128>,

    /// Paquets encore dans TB, puis celui qui entre dans MB.
    pub coming: Run<Batch>,
    pub entering: Option<Entering>,
    /// Dernier paquet entré dans MB, et [`State::entered`] avant lui.
    pub newest: Option<(Batch, u64)>,
    pub counts: VecDeque<Count>,
    /// Plus grande occupation comptée pour le paquet en cours.
    pub peak: u64,

    pub mb: Run<Piece>,
    /// Octets entrés dans MB et sortis de MB, en-têtes compris.
    pub entered: u64,
    pub left: u64,
    /// En-tête PES dont la charge n'est pas encore entrée, et son entrée.
    pub tail: u64,
    pub tail_at: i128,
    pub mb_since: i128,
    pub mb_doubt: bool,

    /// Octets passés dans EB, sortie du dernier de MB, et dernier retrait : aucune sortie retenue par EB
    /// plein n'est plus tôt.
    pub out: u64,
    pub exit: i128,
    pub freed: i128,
    /// Octets retirés d'EB.
    pub removed: u64,
    /// La dernière image retirée est sûre.
    pub sure: bool,
    /// Images annoncées, les plus anciennes d'abord ; `checked` d'entre elles ont leur compte d'EB,
    /// `gone` sont retirées, et `full` entières dans EB.
    pub aus: VecDeque<Waiting>,
    pub checked: u64,
    pub gone: u64,
    pub full: u64,

    pub intervals: VecDeque<Interval>,
    /// Premier octet sans intervalle, et fin des derniers instants inconnus.
    pub planned: u64,
    pub unplanned: u64,
    pub said_unplanned: bool,
    /// (rang, retard) d'octets entrés dans EB après l'instant fixé.
    pub behind: VecDeque<Behind>,
}
wire!(State {
    base,
    last_t0,
    last_t1,
    last_idx,
    tb_exit,
    tb_since,
    tb_doubt,
    passing,
    received,
    trusted,
    recent,
    au_start,
    au_first,
    coming,
    entering,
    newest,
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
    sure,
    aus,
    checked,
    gone,
    full,
    intervals,
    planned,
    unplanned,
    said_unplanned,
    behind,
});

#[derive(Debug, Clone, Copy)]
pub(crate) struct Behind {
    pub rank: u64,
    pub late: i128,
}
wire!(Behind { rank, late });

impl State {
    /// Image annoncée de rang `n`.
    pub(crate) fn image(&self, n: u64) -> Option<&Waiting> {
        self.aus.get(usize::try_from(n).ok()?)
    }

    pub(crate) fn new() -> State {
        State {
            base: None,
            last_t0: 0,
            last_t1: 0,
            last_idx: 0,
            tb_exit: -FAR,
            tb_since: 0,
            tb_doubt: false,
            passing: None,
            received: 0,
            trusted: 0,
            recent: VecDeque::new(),
            au_start: 0,
            au_first: None,
            coming: Run::default(),
            entering: None,
            newest: None,
            counts: VecDeque::new(),
            peak: 0,
            mb: Run::default(),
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
            sure: true,
            aus: VecDeque::new(),
            checked: 0,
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

/// À augmenter dès que l'état change de forme ou de sens.
pub(crate) const VERSION: u32 = 3;

wire!(TstdParams {
    tb_bytes,
    rx,
    mb_bytes,
    eb_bytes,
    transfer,
    max_delay,
    mb_must_empty,
    low_delay,
    tolerance
});
wire!(Tolerance { late, delay, span });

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
    pub(crate) fn find(&self, rank: u64) -> Option<i128> {
        let i = rank.checked_sub(self.rank)?;
        (i < self.n).then(|| self.arrive.at(i))
    }
}
