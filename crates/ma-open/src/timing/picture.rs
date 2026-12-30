//! Horodatages et arrivée d'une seule image, pour la montrer : les PCR ne sont lus qu'autour d'elle.

use ma_core::{StampFlags, StampSource, UnjudgedWhy};
use ma_store::ReadLane;
use ma_timing::{ArrivalMap, BreakCause, Reading, margin, to_ticks};
use ma_ts::{MAX_PCR_PIDS, TsIndex};

use super::clock::{Notes, Pcrs, Seg, Segs};
use super::pictures::{Declared, Pic, Pictures};
use super::walk::{Dates, Losses, arrivals};
use super::{PAGE, Stopped};
use crate::check::Stop;

/// PCR lus au moins avant l'image : son instant dépend de ceux qui l'entourent et des deux débits d'avant.
const BEFORE: usize = 64;
/// Premier recul, en octets ; il est multiplié tant qu'il ne contient pas [`BEFORE`] PCR.
const FIRST_REACH: u64 = 1 << 20;

/// Une image, en ticks de 27 MHz. Les quatre instants sont dans le repère du PTS de l'index : une arrivée se
/// compare au DTS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PictureTimes {
    /// Arrivée du premier et du dernier octet, au paquet près ; `None` hors d'un TS, si aucun PCR ne la
    /// date, ou pour un dernier octet venu après un saut d'horloge ou une perte, que le DTS n'a pas suivi.
    pub arrival_first: Option<i64>,
    pub arrival_last: Option<i64>,
    /// `None` : l'image n'en porte pas, et rien ne le remplace.
    pub dts: Option<i64>,
    pub pts: Option<i64>,
    /// L'image ne porte pas de DTS : c'est son PTS.
    pub dts_derived: bool,
    /// Marge avant décodage, celle de la courbe.
    pub margin: Option<i64>,
    /// Pourquoi cette marge ne se juge pas, ou pourquoi il n'y en a pas ; `None` aussi si elle est sans objet
    /// (hors d'un TS).
    pub why: Option<UnjudgedWhy>,
    /// Octet du fichier où commence son PES (TS).
    pub pes: Option<u64>,
    /// Octets de l'image.
    pub size: u32,
}

/// Temps de l'axe entre la 1re image d'un tronçon, `first`, et l'image `idx` du même tronçon, comme
/// [`Clock`](super::walk) le compte ; `picture` : place d'une image sans instant de décodage. `None` : `idx` n'en
/// a pas, ou n'existe pas.
pub(super) fn axis_offset(
    pictures: &Pictures<'_>,
    (first, idx): (u32, u32),
    picture: i64,
    stopped: Stopped<'_>,
) -> Result<Option<i64>, Stop> {
    let time = |p: &Pic| p.sure_dts().map(|t| to_ticks(t, p.time_base));
    if idx >= pictures.count() {
        return Ok(None);
    }
    let Some(to) = pictures.read(idx..idx + 1)?.first().and_then(time) else {
        return Ok(None);
    };
    // Des images perdues ouvrent peut-être le tronçon : la 1re datée le cale. Une seule lecture d'ordinaire.
    let (mut from, mut page) = (first, 1);
    while from <= idx {
        stopped()?;
        let end = from.saturating_add(page).min(idx.saturating_add(1));
        let pics = pictures.read(from..end)?;
        if let Some((p, base)) = pics.iter().find_map(|p| Some((p, time(p)?))) {
            let before = i64::from(p.idx - first).saturating_mul(picture);
            return Ok(Some(before.saturating_add(to.saturating_sub(base))));
        }
        (from, page) = (end, PAGE);
    }
    Ok(None)
}

/// `None` : aucune image de ce rang.
pub(super) fn times(
    pictures: &Pictures<'_>,
    idx: u32,
    stopped: Stopped<'_>,
) -> Result<Option<PictureTimes>, Stop> {
    if idx >= pictures.count() {
        return Ok(None);
    }
    let from = idx.saturating_sub(1);
    let pics = pictures.read(from..idx + 1)?;
    let Some((p, before)) = pics.split_last() else {
        return Ok(None);
    };
    let mut out = PictureTimes {
        dts: p.dts.map(|t| to_ticks(t, p.time_base)),
        pts: Some(to_ticks(p.pts, p.time_base)),
        ..PictureTimes::default()
    };
    match *pictures {
        Pictures::Bmff { index, track } => {
            let sample = index.sample_on(ReadLane::Query, track, idx)?;
            out.size = sample.map_or(0, |s| s.size);
        }
        Pictures::Ts { index, pid } => {
            let Some(au) = index.au_on(ReadLane::Query, pid, idx)? else {
                return Ok(None);
            };
            out.size = au.size;
            out.pes = Some(au.pes_packet);
            let stamps = p.stamps.unwrap_or(StampFlags::NONE);
            // Un PTS estimé par l'index ne se montre pas comme celui du flux.
            out.pts = out.pts.filter(|_| stamps.pts());
            out.dts_derived = out.dts.is_some() && !stamps.dts();
            let first_byte = au.start.skip.saturating_add(4).min(187);
            // Sans PTS lu, une image au début perdu n'a pas d'instant où ramener son arrivée.
            if p.start_lost.is_none() || p.pts_source == StampSource::Read {
                arrival(&mut out, (index, pid), (p, first_byte), stopped)?;
            }
            let low_delay =
                out.margin.is_some() && Declared::read(pictures, stopped)?.low_delay(idx);
            let access = pictures.first_access(stopped)?.unwrap_or(0);
            out.why = if p.start_lost.is_some() {
                p.start_lost
            } else if low_delay {
                Some(UnjudgedWhy::LowDelay)
            } else if stamps.trick() && out.margin.is_some() {
                Some(UnjudgedWhy::TrickMode)
            } else if p.damaged {
                Some(UnjudgedWhy::Damaged)
            } else if before.last().is_some_and(|b| lost((index, pid), b, p)) {
                Some(UnjudgedWhy::Loss)
            } else if idx < access {
                Some(UnjudgedWhy::BeforeAccess)
            } else {
                let dated = out.margin.is_none() || stamps.pts();
                out.why.or((!dated).then_some(UnjudgedWhy::NoStamp))
            };
        }
    }
    Ok(Some(out))
}

/// Une perte a pu toucher la vidéo entre deux images voisines.
fn lost((index, pid): (&TsIndex, u16), before: &Pic, p: &Pic) -> bool {
    let losses = index.losses();
    let on_video = losses.iter().filter(|l| l.pid.is_none_or(|p| p == pid));
    let mut at = on_video.map(|l| l.packet);
    at.any(|at| before.place < at && at <= p.place)
        || index.video_dropped_between(pid, before.offset, p.offset)
}

/// Arrivée et marge, d'après les PCR qui entourent l'image `p` ; `first_byte` : son 1er octet dans son 1er
/// paquet.
fn arrival(
    out: &mut PictureTimes,
    (index, pid): (&TsIndex, u16),
    (p, first_byte): (&Pic, u16),
    stopped: Stopped<'_>,
) -> Result<(), Stop> {
    let Some(end) = p.end else {
        return Ok(());
    };
    let losses = Losses::of(index, pid);
    let breaks: Vec<_> = losses.breaks.iter().map(|b| (b.0, b.2)).collect();
    let mut reach = FIRST_REACH;
    let (from, before) = loop {
        let from = p.offset.saturating_sub(reach);
        let notes = Notes::default();
        let pcrs = Pcrs::new(index, pid, &losses.reaches, stopped, &notes).from(from);
        let before = pcrs.take_while(|c| c.packet < p.place).count();
        if let Some(stop) = notes.stop.take() {
            return Err(stop);
        }
        if before >= BEFORE || from == 0 {
            break (from, before);
        }
        reach = reach.saturating_mul(8);
    };
    let notes = Notes::default();
    let pcrs = Pcrs::new(index, pid, &losses.reaches, stopped, &notes).from(from);
    let mut map = ArrivalMap::new(pcrs, &breaks);
    // Son début d'abord : la fenêtre de PCR ne recule pas.
    let first = map.arrival(p.place, first_byte).map(|a| a.1);
    let (_, end_at, _) = arrivals(&mut map, end.packet, end.first_byte);
    let known = map.segments().iter().map(|s| Seg {
        first: s.first_packet,
        offset: 0,
        cause: s.cause,
        base: None,
        at: (0, 0),
    });
    let mut list: Vec<_> = known.collect();
    if list.is_empty() {
        list.push(Seg {
            first: 0,
            offset: 0,
            cause: BreakCause::Start,
            base: None,
            at: (0, 0),
        });
    }
    let segs = Segs {
        list,
        capped: None,
        untracked: index.pcr_pids(pid).get(MAX_PCR_PIDS - 1).map(|p| p.0),
    };
    let first_pcr = notes.first.get();
    let mut dates = Dates {
        map: Some(map),
        segs: &segs,
        first_pcr,
        dts_at_pcr: match first_pcr {
            // Aucun PCR avant l'image : il dit si elle est au bord normal d'une capture.
            Some(at) if before == 0 => dts_from((index, pid), p.idx, at, stopped)?,
            _ => None,
        },
    };
    let seg = segs.find(0, p.place);
    let (value, reading) = dates.margin(p, seg);
    if let Some(stop) = notes.stop.take() {
        return Err(stop);
    }
    out.margin = value;
    out.why = match reading {
        Reading::Unjudged(why) => Some(why),
        _ => None,
    };
    // Les arrivées, ramenées dans le repère des horodatages.
    let near = p.dts.unwrap_or(p.pts);
    let place = |at: i64| near.saturating_mul(300).saturating_sub(margin(at, near));
    out.arrival_first = first.map(place);
    out.arrival_last = match value {
        Some(margin) => Some(near.saturating_mul(300).saturating_sub(margin)),
        // Dans un autre tronçon, elle n'est pas dans la base de temps du DTS.
        None => end_at
            .filter(|_| segs.find(seg, end.packet) == seg)
            .map(|at| place(at.1)),
    };
    Ok(())
}

/// DTS de la 1re image datée à partir du paquet `at`, cherchée depuis `idx`.
fn dts_from(
    (index, pid): (&TsIndex, u16),
    idx: u32,
    at: u64,
    stopped: Stopped<'_>,
) -> Result<Option<i64>, Stop> {
    let pictures = Pictures::Ts { index, pid };
    let count = pictures.count();
    let mut from = idx;
    while from < count {
        stopped()?;
        let to = count.min(from.saturating_add(PAGE));
        let pics = pictures.read(from..to)?;
        if let Some(p) = pics
            .iter()
            .find(|p| p.place >= at && p.sure_dts().is_some())
        {
            return Ok(p.dts);
        }
        from = to;
    }
    Ok(None)
}
