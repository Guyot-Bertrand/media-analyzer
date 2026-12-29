//! PCR d'une vidéo, lus par pages, et tronçons de l'axe.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};

use ma_store::{PcrRow, ReadLane};
use ma_timing::{ArrivalMap, BreakCause, MAX_SEGMENTS, PcrPoint, TICKS};
use ma_ts::{Loss, TsIndex};

use super::{PAGE, Stopped};
use crate::check::Stop;

/// Écart au-delà duquel [`ArrivalMap`] ouvre une nouvelle base de temps.
const MAX_GAP: i64 = 10 * TICKS;

/// Morceau du flux ; rien n'est comparé d'un morceau à l'autre.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Seg {
    /// 1re place : paquet d'un TS, rang de décodage d'un MP4.
    pub first: u64,
    /// Octet du fichier où il commence (TS).
    pub offset: u64,
    pub cause: BreakCause,
    /// PTS (90 kHz) de sa 1re image, dans le repère de l'index ; `None` : aucune image.
    pub base: Option<i64>,
    /// MP4 : période, et plus petit PTS de ses images dans l'horloge commune.
    pub at: (u32, i64),
}

/// Rupture connue de l'index : 1re place, octet du fichier, cause.
pub(crate) type Break = (u64, u64, BreakCause);

/// Tronçons d'une vidéo.
#[derive(Debug, Default)]
pub(crate) struct Segs {
    pub list: Vec<Seg>,
    /// Place à partir de laquelle plus rien n'est daté : trop de tronçons ou de pertes.
    pub capped: Option<u64>,
    /// Octet à partir duquel l'index ne suit plus le PID du PCR : trop de changements.
    pub untracked: Option<u64>,
}

impl Segs {
    /// Rang du tronçon de `place`, cherché en avant depuis `from`.
    pub(crate) fn find(&self, from: usize, place: u64) -> usize {
        let mut i = from;
        while self.list.get(i + 1).is_some_and(|s| s.first <= place) {
            i += 1;
        }
        i
    }
}

/// Ce que l'itérateur de PCR dit à côté des points.
#[derive(Default)]
pub(crate) struct Notes {
    /// Arrêt ou erreur de lecture : l'itérateur a fini trop tôt.
    pub stop: RefCell<Option<Stop>>,
    /// Paquet et octet de chaque PCR qui ouvre une base de temps.
    bases: RefCell<Vec<(u64, u64)>>,
    /// Paquets de ceux qui le font seulement parce que leur PID a changé.
    moved: RefCell<HashSet<u64>>,
    /// Paquet du premier PCR.
    pub first: Cell<Option<u64>>,
}

/// PCR du programme d'une vidéo, dans l'ordre du flux.
pub(crate) struct Pcrs<'a> {
    index: &'a TsIndex,
    /// (PID, premier et dernier octets où il est celui du programme), le prochain en dernier.
    spans: Vec<(u16, u64, u64)>,
    page: VecDeque<PcrRow>,
    /// Des PCR du PID en cours ont été lus.
    opened: bool,
    /// Le prochain PCR suit un changement de PID : rien ne dit que son horloge continue la précédente.
    moved: bool,
    last: Option<PcrRow>,
    /// Pertes par dernier paquet d'avant croissant : (ce paquet, premier d'après).
    losses: &'a [(u64, u64)],
    lost_to: u64,
    stopped: Stopped<'a>,
    notes: &'a Notes,
}

impl<'a> Pcrs<'a> {
    pub(crate) fn new(
        index: &'a TsIndex,
        video: u16,
        losses: &'a [(u64, u64)],
        stopped: Stopped<'a>,
        notes: &'a Notes,
    ) -> Pcrs<'a> {
        let mut pids = index.pcr_pids(video);
        pids.dedup_by_key(|p| p.1);
        let mut spans = Vec::new();
        for (i, &(from, pid)) in pids.iter().enumerate() {
            let to = pids.get(i + 1).map_or(u64::MAX, |n| n.0.saturating_sub(1));
            // Le premier connu vaut depuis le début : la PMT peut arriver après des PCR.
            let from = if i == 0 { 0 } else { from };
            spans.extend(pid.map(|pid| (pid, from, to)));
        }
        spans.reverse();
        Pcrs {
            index,
            spans,
            page: VecDeque::new(),
            opened: false,
            moved: false,
            last: None,
            losses,
            lost_to: 0,
            stopped,
            notes,
        }
    }

    /// Seulement ceux qui commencent à l'octet `offset` ou plus loin.
    pub(crate) fn from(mut self, offset: u64) -> Pcrs<'a> {
        self.spans.retain(|s| s.2 >= offset);
        for span in &mut self.spans {
            span.1 = span.1.max(offset);
        }
        self
    }

    fn row(&mut self) -> Result<Option<PcrRow>, Stop> {
        loop {
            if let Some(row) = self.page.pop_front() {
                return Ok(Some(row));
            }
            let Some((pid, from, to)) = self.spans.last_mut() else {
                return Ok(None);
            };
            (self.stopped)()?;
            let store = self.index.store();
            let rows = store.pcrs_on(ReadLane::Analysis, *pid, *from..=*to, PAGE)?;
            if !self.opened && !rows.is_empty() {
                self.opened = true;
                self.moved = self.last.is_some();
            }
            match rows.last() {
                Some(last) if last.offset < *to => *from = last.offset + 1,
                _ => {
                    self.spans.pop();
                    self.opened = false;
                }
            }
            self.page = rows.into();
        }
    }
}

impl Iterator for Pcrs<'_> {
    type Item = PcrPoint;

    fn next(&mut self) -> Option<PcrPoint> {
        if self.notes.stop.borrow().is_some() {
            return None;
        }
        let row = match self.row() {
            Ok(row) => row?,
            Err(stop) => {
                *self.notes.stop.borrow_mut() = Some(stop);
                return None;
            }
        };
        while let Some((_, to)) = self.losses.first().filter(|l| l.0 < row.packet_index) {
            self.lost_to = self.lost_to.max(*to);
            self.losses = &self.losses[1..];
        }
        let moved = std::mem::take(&mut self.moved);
        let discontinuity = moved || row.discontinuity;
        let gap = self.last.map(|l| row.pcr.saturating_sub(l.pcr));
        let mut bases = self.notes.bases.borrow_mut();
        if gap.is_some_and(|gap| discontinuity || gap <= 0 || gap > MAX_GAP)
            && bases.len() < MAX_SEGMENTS
        {
            bases.push((row.packet_index, row.offset));
            if moved && !row.discontinuity {
                self.notes.moved.borrow_mut().insert(row.packet_index);
            }
        }
        if self.last.is_none() {
            self.notes.first.set(Some(row.packet_index));
        }
        let loss = self.last.is_some_and(|l| self.lost_to > l.packet_index);
        self.last = Some(row);
        Some(PcrPoint {
            packet: row.packet_index,
            pcr: row.pcr,
            discontinuity,
            loss,
        })
    }
}

/// Pertes rangées pour [`Pcrs`].
pub(crate) fn reaches(losses: &[Loss]) -> Vec<(u64, u64)> {
    let mut out: Vec<_> = losses.iter().map(|l| (l.before, l.packet)).collect();
    out.sort_unstable();
    out
}

/// Tous les tronçons : ruptures `breaks` (triées par place) et bases de temps des PCR, lus une fois.
pub(crate) fn segments(pcrs: Pcrs<'_>, breaks: &[Break]) -> Result<Segs, Stop> {
    let notes = pcrs.notes;
    let given: Vec<_> = breaks.iter().map(|b| (b.0, b.2)).collect();
    let found = ArrivalMap::new(pcrs, &given).finish();
    if let Some(stop) = notes.stop.take() {
        return Err(stop);
    }
    let bases = notes.bases.take();
    let mut offsets: HashMap<u64, u64> = bases.into_iter().collect();
    offsets.extend(breaks.iter().map(|b| (b.0, b.1)));
    let capped = found.last().and_then(|s| s.end_packet);
    let moved = notes.moved.take();
    let cause = |s: &ma_timing::Segment| match s.cause {
        BreakCause::PcrDiscontinuity if moved.contains(&s.first_packet) => BreakCause::PcrPid,
        cause => cause,
    };
    let list = found.iter().map(|s| Seg {
        first: s.first_packet,
        offset: offsets.get(&s.first_packet).copied().unwrap_or(0),
        cause: cause(s),
        base: None,
        at: (0, 0),
    });
    Ok(Segs {
        list: list.collect(),
        capped,
        untracked: None,
    })
}
