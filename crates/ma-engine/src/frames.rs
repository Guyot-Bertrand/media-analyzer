//! Images d'une piste et navigation (NAV.BTN.01, NAV.MODE.01), sur la table d'images en mémoire
//! (`AuSource`) ; seule la fenêtre lit aussi le détail des images en base (`frame_info`).
//!
//! - **Modes** : voir [`NavMode`] (`Rap` garde tout point où le décodeur peut démarrer, dont les
//!   I MPEG-2 de GOP ouvert).
//! - **Bouts** ([`Ends`]) : `first` et `last` sont la première et la dernière image décodable de
//!   la partie publiée, calculées par les variantes bornées de `ma-decode`
//!   (`first_rap_within`, `first_decodable_within`, `last_decodable_within`), chaque marche
//!   lisant au plus [`MAX_NAV_SCAN`] entrées ; une marche qui abandonne donne `Unknown`. Ils sont
//!   gardés dans la session, un jeu par piste, par `(piste, images publiées, index complet)` : un
//!   index complet les calcule une fois ; le premier RAP et `first`, une fois trouvés, ne changent
//!   plus.
//! - **Cibles** (ordre de présentation) : `prev` et `next` cherchent l'image du mode la plus
//!   proche, `prev_intra` et `next_intra` l'image I la plus proche quel que soit le mode, entre
//!   `first` et `last`. Rien avant `first` : `None`. Rien jusqu'à `last` : `None` sur un index
//!   complet, sinon `Unknown` (la suite n'est pas indexée ; un index arrêté avant la fin, annulé
//!   ou en échec, n'est jamais complet et garde donc `Unknown`). `last` inconnu (marche
//!   abandonnée) : la recherche en avant va jusqu'à la fin de la partie publiée. `first` qui
//!   n'est pas une image (`None`, `Unknown`) : toutes les cibles valent `first`. Chaque recherche
//!   lit au plus `MAX_NAV_SCAN` entrées, puis rend `Unknown`. `last_nav_scan` rend la plus
//!   longue marche ou recherche du dernier calcul. En mode « Toutes », `prev` et `next` vont aussi
//!   jusqu'aux images au début perdu d'avant `first` ou d'après `last`, dans la même limite : sans
//!   cela, l'image coupée par le début d'une capture ne serait jamais atteinte pas à pas.
//! - **Fenêtre** : au plus [`MAX_WINDOW`] images du mode à partir de `from`, au plus
//!   `MAX_NAV_SCAN` images parcourues. `decodable` suit `start_for` sans l'appeler par image : une
//!   seule marche arrière bornée au début de la fenêtre relève les RAP qui précèdent sa 1re image
//!   ([`Raps`]), puis les RAP sont relevés en avant au fil des images (O(1) amorti par image). Si
//!   cette marche épuise son budget, une image n'est décodable que si un RAP relevé dans la
//!   fenêtre suffit à la décoder.

use std::cell::Cell;

use ma_core::{AuSource, DependsOn, FrameEntry, PictureType, RapKind, StampSource};
use ma_decode::{Exhausted, first_decodable_within, first_rap_within, last_decodable_within};
use ma_open::{FrameInfo, MediaFile};

use crate::api::{
    ApiError, DegradedBy, FrameItem, FramesWindow, NavMode, NavTarget, NavTargets,
    NotDecodableReason,
};
use crate::convert;
use crate::sched::CancelToken;

/// Images au plus d'une fenêtre (`Engine::frames_window`).
pub const MAX_WINDOW: u32 = 512;
/// Entrées lues au plus par une recherche de cible ou une marche vers un RAP : 2^18, pour qu'un
/// `nav_targets` dont les quatre recherches atteignent le plafond reste sous 50 ms (environ 38 ms
/// à 36 ns par entrée, `docs/11-mesures-m5.md` §9 ; 2^20 jusqu'à la Tâche 21).
pub const MAX_NAV_SCAN: u32 = 1 << 18;

thread_local! {
    /// Entrées lues par la plus longue marche ou recherche du dernier calcul de cibles de ce fil.
    static SCAN_READS: Cell<u32> = const { Cell::new(0) };
}

/// Crochet de test : entrées lues par la plus longue marche (bouts) ou recherche (cibles) du
/// dernier `nav_targets` du fil appelant (le calcul se fait sur ce fil) ; 0 pour des bouts pris
/// dans la session.
#[doc(hidden)]
#[must_use]
pub fn last_nav_scan() -> u32 {
    SCAN_READS.with(Cell::get)
}

fn record(reads: u32) {
    SCAN_READS.with(|c| c.set(c.get().max(reads)));
}

fn in_mode(mode: NavMode, e: &FrameEntry) -> bool {
    match mode {
        NavMode::All => true,
        NavMode::Rap => !matches!(e.rap, RapKind::None),
        NavMode::Intra => e.picture == PictureType::I,
    }
}

fn is_intra(e: &FrameEntry) -> bool {
    e.picture == PictureType::I
}

/// Entrée de l'image de présentation `pres_idx`, si elle est publiée.
fn entry_at(src: &dyn AuSource, pres_idx: u32) -> Option<FrameEntry> {
    src.decode_idx_of(pres_idx).and_then(|d| src.entry(d))
}

/// Bouts décodables d'une piste, gardés dans la session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ends {
    pub video: u32,
    /// Entrées publiées lors du calcul.
    pub published: u32,
    pub complete: bool,
    /// `decode_idx` du premier RAP, une fois trouvé.
    pub first_rap: Option<u32>,
    pub first: NavTarget,
    pub last: NavTarget,
}

/// Lance une marche bornée (`f` reçoit le budget) ; compte ses lectures.
fn walk<T>(f: impl FnOnce(&mut u32) -> Result<T, Exhausted>) -> Result<T, Exhausted> {
    let mut budget = MAX_NAV_SCAN;
    let out = f(&mut budget);
    record(MAX_NAV_SCAN - budget);
    out
}

/// Résultat d'une marche vers une image : `Unknown` si elle abandonne, `beyond` s'il n'y en a
/// pas.
fn target_of(found: Result<Option<u32>, Exhausted>, beyond: NavTarget) -> NavTarget {
    match found {
        Err(Exhausted) => NavTarget::Unknown,
        Ok(None) => beyond,
        Ok(Some(pres_idx)) => NavTarget::Frame { pres_idx },
    }
}

/// Bouts de la piste `video` (`published` entrées, `complete`) ; `cached` : ceux gardés dans la
/// session, repris tels quels pour la même clé, et pour la même piste, le premier RAP et `first`
/// une fois trouvés.
fn ends(
    src: &dyn AuSource,
    video: u32,
    published: u32,
    complete: bool,
    cached: Option<Ends>,
) -> Ends {
    if let Some(c) = cached
        && (c.video, c.published, c.complete) == (video, published, complete)
    {
        return c;
    }
    let same = cached.filter(|c| c.video == video);
    let beyond = if complete {
        NavTarget::None
    } else {
        NavTarget::Unknown
    };
    let rap = match same.and_then(|c| c.first_rap) {
        Some(r) => Ok(Some(r)),
        None => walk(|b| first_rap_within(src, b)),
    };
    let (first, last) = match rap {
        Err(Exhausted) => (NavTarget::Unknown, NavTarget::Unknown),
        Ok(None) => (beyond, beyond),
        Ok(Some(rap)) => {
            let first = match same.map(|c| c.first) {
                Some(f @ NavTarget::Frame { .. }) => f,
                _ => target_of(walk(|b| first_decodable_within(src, rap, b)), beyond),
            };
            let last = match first {
                NavTarget::Frame { .. } => {
                    target_of(walk(|b| last_decodable_within(src, rap, b)), beyond)
                }
                other => other,
            };
            (first, last)
        }
    };
    Ends {
        video,
        published,
        complete,
        first_rap: rap.ok().flatten(),
        first,
        last,
    }
}

/// Première image de `candidates` qui satisfait `pred` ; `exhausted` si aucune ; `Unknown` au-delà
/// de [`MAX_NAV_SCAN`] entrées lues ou sur une image non publiée.
fn scan(
    src: &dyn AuSource,
    candidates: impl Iterator<Item = u32>,
    pred: impl Fn(&FrameEntry) -> bool,
    exhausted: NavTarget,
) -> NavTarget {
    let mut reads = 0u32;
    let mut out = exhausted;
    for p in candidates {
        if reads == MAX_NAV_SCAN {
            out = NavTarget::Unknown;
            break;
        }
        reads += 1;
        match entry_at(src, p) {
            None => {
                out = NavTarget::Unknown;
                break;
            }
            Some(e) if pred(&e) => {
                out = NavTarget::Frame { pres_idx: p };
                break;
            }
            Some(_) => {}
        }
    }
    record(reads);
    out
}

/// Cibles des six boutons depuis `from` ; rend aussi les bouts, à garder dans la session.
pub(crate) fn targets(
    src: &dyn AuSource,
    video: u32,
    complete: bool,
    cached: Option<Ends>,
    mode: NavMode,
    from: u32,
) -> (NavTargets, Ends) {
    SCAN_READS.with(|c| c.set(0));
    // Lu avant les bouts : une table qui grandit pendant le calcul est vue à l'appel suivant.
    let published = src.len();
    let ends = ends(src, video, published, complete, cached);
    let NavTarget::Frame { pres_idx: first } = ends.first else {
        let t = NavTargets {
            video,
            pres_idx: from,
            mode,
            first: ends.first,
            prev_intra: ends.first,
            prev: ends.first,
            next: ends.first,
            next_intra: ends.first,
            last: ends.last,
        };
        return (t, ends);
    };
    let beyond = if complete {
        NavTarget::None
    } else {
        NavTarget::Unknown
    };
    // `last` inconnu : jusqu'à la fin de la partie publiée.
    let hi = match ends.last {
        NavTarget::Frame { pres_idx } => pres_idx,
        _ => published.saturating_sub(1),
    };
    let back = |(lo, hi): (u32, u32), pred: &dyn Fn(&FrameEntry) -> bool| {
        let end = from.min(hi.saturating_add(1));
        scan(src, (lo..end).rev(), pred, NavTarget::None)
    };
    let forward = |(lo, hi): (u32, u32), pred: &dyn Fn(&FrameEntry) -> bool| {
        let start = from.saturating_add(1).max(lo);
        scan(src, start..=hi, pred, beyond)
    };
    let ends_only = (first, hi);
    // Hors des bouts décodables, le mode « Toutes » ne prend que les images au début perdu.
    let reach = match mode {
        NavMode::All => (0, published.saturating_sub(1)),
        NavMode::Rap | NavMode::Intra => ends_only,
    };
    let of_mode =
        |e: &FrameEntry| in_mode(mode, e) && ((first..=hi).contains(&e.pres_idx) || e.start_lost);
    let t = NavTargets {
        video,
        pres_idx: from,
        mode,
        first: ends.first,
        prev_intra: back(ends_only, &is_intra),
        prev: back(reach, &of_mode),
        next: forward(reach, &of_mode),
        next_intra: forward(ends_only, &is_intra),
        last: ends.last,
    };
    (t, ends)
}

/// « Aller à l'image `pres_idx` » : `Frame` si elle est publiée (décodable ou non), `None`
/// au-delà de la dernière d'un index fini, `Unknown` si elle n'est pas encore indexée.
pub(crate) fn goto(src: &dyn AuSource, complete: bool, pres_idx: u32) -> NavTarget {
    if src.decode_idx_of(pres_idx).is_some() {
        NavTarget::Frame { pres_idx }
    } else if complete {
        NavTarget::None
    } else {
        NavTarget::Unknown
    }
}

/// Octets d'environ `2 × MAX_NAV_SCAN` entrées de `FrameEntry` (32 octets l'entrée), ordre de
/// grandeur de [`Raps::known`] : 16 Mio. Borne approchée : les entrées relevées en avant peuvent
/// la dépasser du réordonnancement d'un GOP (quelques entrées), sans marge comptée ici. La
/// relation est vérifiée à la compilation (pour qu'un `MAX_NAV_SCAN` ou un `FrameEntry` plus
/// grands se voient).
const RAPS_BOUND_BYTES: usize = 16 << 20;
const _: () = assert!(2 * MAX_NAV_SCAN as usize * size_of::<FrameEntry>() <= RAPS_BOUND_BYTES);

/// Le RAP `oldest`, le plus ancien relevé, arrête la marche arrière de [`Raps::new`] : ce n'est
/// pas un point de reprise, ou c'est une reprise résolue (`pres_span` fini) dont la fenêtre se
/// termine avant le RAP suivant déjà relevé, `next` : aucune image après `next` n'a besoin de
/// remonter plus loin.
///
/// Limite prudente (flux réordonné) : une image de tête de `next` (rang de présentation sous
/// celui de `next`) qui tombe dans la fenêtre de reprise de `oldest` n'est pas couverte par ce
/// test ; la marche s'arrête alors trop tôt et l'image peut être dite non décodable alors
/// qu'elle l'est, jamais l'inverse.
fn stops_walk(oldest: &FrameEntry, next: &FrameEntry) -> bool {
    match oldest.rap {
        RapKind::Recovery { pres_span, .. } => {
            pres_span != u32::MAX && oldest.pres_idx.saturating_add(pres_span) <= next.pres_idx
        }
        _ => true,
    }
}

/// RAP relevés autour d'une fenêtre, pour dire si une image est décodable comme `start_for`
/// sans remonter à chaque image.
///
/// Une marche arrière bornée part de l'entrée `d0` (celle de la 1re image de la fenêtre) et relève
/// les RAP jusqu'au premier qui arrête à coup sûr la recherche de `start_for` (un RAP qui n'est
/// pas un point de reprise, ou une reprise résolue dont la fenêtre se termine avant le RAP suivant
/// relevé, au-delà du plus proche), jusqu'à l'entrée 0, ou jusqu'à épuisement
/// du budget. Les entrées suivantes sont relevées en avant à la demande. `known` couvre donc
/// tous les RAP de `[low, frontier)`.
struct Raps<'a> {
    src: &'a dyn AuSource,
    /// RAP relevés, par `decode_idx` croissant. Borné par requête : la marche arrière en relève
    /// au plus [`MAX_NAV_SCAN`], et la fenêtre parcourt au plus `MAX_NAV_SCAN` images (les
    /// entrées relevées en avant ne dépassent la dernière que de son réordonnancement), soit
    /// environ `2 × MAX_NAV_SCAN` entrées sur un flux tout en points de reprise (environ
    /// [`RAPS_BOUND_BYTES`]), lâchées à la fin de la requête.
    known: Vec<FrameEntry>,
    /// Pour chaque RAP relevé suivi d'une perte avant le RAP suivant, la première image au début perdu
    /// (`decode_idx` croissants) : au plus une par RAP de `known`.
    lost: Vec<u32>,
    /// Plus petite entrée relevée par la marche arrière.
    low: u32,
    /// Première entrée pas encore relevée en avant.
    frontier: u32,
}

impl<'a> Raps<'a> {
    fn new(src: &'a dyn AuSource, d0: u32) -> Raps<'a> {
        let mut known = Vec::new();
        let mut lost = Vec::new();
        let mut lost_after = None;
        let mut low = d0.saturating_add(1);
        for d in (0..=d0).rev().take(MAX_NAV_SCAN as usize) {
            low = d;
            let Some(e) = src.entry(d) else { continue };
            if e.is_start() {
                known.push(e);
                lost.extend(lost_after.take());
                if known.len() >= 2 && stops_walk(&e, &known[known.len() - 2]) {
                    break;
                }
            } else if e.start_lost {
                lost_after = Some(d);
            }
        }
        known.reverse();
        lost.reverse();
        Raps {
            src,
            known,
            lost,
            low,
            frontier: d0.saturating_add(1),
        }
    }

    /// Relève en avant les RAP jusqu'à l'entrée `d` comprise.
    fn extend_to(&mut self, d: u32) {
        while self.frontier <= d {
            if let Some(e) = self.src.entry(self.frontier) {
                if e.is_start() {
                    self.known.push(e);
                } else if e.start_lost
                    && let Some(rap) = self.known.last()
                    && self.lost.last().is_none_or(|&l| l < rap.decode_idx)
                {
                    self.lost.push(e.decode_idx);
                }
            }
            self.frontier += 1;
        }
    }

    /// Le début d'une image est perdu entre le RAP `rap` et l'image `d` (celui-là étant le dernier RAP
    /// avant celle-ci).
    fn lost_between(&self, rap: u32, d: u32) -> bool {
        let next = self.lost.partition_point(|&l| l < rap);
        self.lost.get(next).is_some_and(|&l| l < d)
    }

    /// Même réponse que `start_for(src, e.decode_idx).is_ok()`, sur les RAP relevés : faux
    /// quand ils ne suffisent pas (marche arrière arrêtée par son budget).
    fn decodable(&mut self, e: &FrameEntry) -> bool {
        if e.start_lost {
            return false;
        }
        let d = e.decode_idx;
        // Sous `low`, les RAP ne sont pas relevés : faux. Une image de la fenêtre n'y tombe que si
        // la marche arrière a épuisé son budget, ou si son entrée précède celle de la 1re image
        // de la fenêtre au-delà de deux RAP : on suppose qu'aucun réordonnancement ne franchit
        // deux RAP (il reste dans un GOP).
        if d < self.low {
            return false;
        }
        self.extend_to(d);
        let upto = self.known.partition_point(|r| r.decode_idx <= d);
        let mut nearest = true;
        let codec = self.src.codec_at(d);
        for r in self.known[..upto].iter().rev() {
            // Aucun départ au-delà d'un changement de codec (nouvel init).
            if self.src.codec_at(r.decode_idx) != codec {
                return false;
            }
            let skipped = nearest && e.leads(r, self.lost_between(r.decode_idx, d));
            if skipped && r.rap == RapKind::Bla {
                return false;
            }
            let recovering = matches!(
                r.rap,
                RapKind::Recovery { pres_span, .. } if e.pres_idx < r.pres_idx.saturating_add(pres_span)
            );
            if nearest
                && recovering
                && matches!(
                    r.rap,
                    RapKind::Recovery {
                        broken_link: true,
                        ..
                    }
                )
            {
                return false;
            }
            if !skipped && !recovering {
                return true;
            }
            nearest = false;
        }
        false
    }
}

/// Image perdue ou abîmée dont peut dépendre l'image `info`.
fn degraded_by(src: &dyn AuSource, info: &FrameInfo) -> Option<DegradedBy> {
    let DependsOn::Picture(cause) = info.depends_on? else {
        return None;
    };
    let cause = src.entry(cause)?;
    Some(DegradedBy {
        pres_idx: cause.pres_idx,
        decode_idx: cause.decode_idx,
        lost: cause.start_lost,
    })
}

/// Raison d'une image entière que le décodeur ne rend pas, si une image perdue ou abîmée, ou un segment absent, peut
/// l'expliquer ;
/// `None` : cause inconnue ou illisible, ou image elle-même abîmée (ses propres octets perdus suffisent).
pub(crate) fn missing_reference(
    media: &dyn MediaFile,
    src: &dyn AuSource,
    video: u32,
    decode_idx: u32,
) -> Option<ApiError> {
    let info = media.frame_info(video, decode_idx).ok().flatten()?;
    if info.damaged {
        return None;
    }
    if info.depends_on == Some(DependsOn::AbsentSegment) {
        return Some(ApiError::NotDecodable {
            reason: NotDecodableReason::AbsentSegment,
            missing: None,
        });
    }
    let cause = degraded_by(src, &info)?;
    Some(ApiError::NotDecodable {
        reason: NotDecodableReason::MissingReference,
        missing: Some(cause.pres_idx),
    })
}

/// Au plus `count` images du mode à partir de `from` (incluse), en ordre de présentation ;
/// s'arrête à la première image non publiée ou après [`MAX_NAV_SCAN`] images parcourues. Lit le
/// détail de chaque image retenue (`frame_info`, en base pour une image validée).
///
/// # Errors
/// `Cancelled` si la tâche est annulée ; erreurs de la base.
pub(crate) fn window(
    media: &dyn MediaFile,
    src: &dyn AuSource,
    video: u32,
    mode: NavMode,
    from: u32,
    count: u32,
    cancel: &CancelToken,
) -> Result<FramesWindow, ApiError> {
    let mut items = Vec::new();
    let mut raps = src.decode_idx_of(from).map(|d0| Raps::new(src, d0));
    let mut pres_idx = from;
    for _ in 0..MAX_NAV_SCAN {
        if items.len() >= count as usize {
            break;
        }
        if cancel.is_cancelled() {
            return Err(ApiError::Cancelled);
        }
        let (Some(e), Some(raps)) = (entry_at(src, pres_idx), raps.as_mut()) else {
            break;
        };
        if in_mode(mode, &e) {
            let Some(info) = media
                .frame_info(video, e.decode_idx)
                .map_err(|err| convert::store_error(&err))?
            else {
                break;
            };
            items.push(FrameItem {
                pres_idx,
                decode_idx: e.decode_idx,
                picture: convert::picture(e.picture),
                rap: convert::rap(e.rap),
                leading: convert::leading(e.leading),
                param_sets: convert::param_sets(info.params),
                offset: info.offset,
                packet: info.packet,
                pts: info.pts,
                dts: info.dts,
                pts_estimated: info.pts_estimated,
                size: info.size,
                damaged: info.damaged,
                fields: info.fields,
                decodable: raps.decodable(&e),
                lost: convert::lost_picture(info.integrity),
                pts_unknown: info.pts_source == StampSource::Unknown,
                dts_estimated: info.dts_estimated,
                degraded_by: degraded_by(src, &info),
                absent_segment: info.depends_on == Some(DependsOn::AbsentSegment),
            });
        }
        let Some(next) = pres_idx.checked_add(1) else {
            break;
        };
        pres_idx = next;
    }
    Ok(FramesWindow {
        video,
        mode,
        published: src.len(),
        items,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ma_core::Codec;
    use ma_decode::fake::FakeSource;
    use ma_decode::{first_decodable, start_for};

    fn frame(pres_idx: u32) -> NavTarget {
        NavTarget::Frame { pres_idx }
    }

    fn nav(s: &FakeSource, complete: bool, mode: NavMode, from: u32) -> NavTargets {
        targets(s, 0, complete, None, mode, from).0
    }

    #[test]
    fn targets_stay_between_the_decodable_ends() {
        // GOP ouverts de 8 : les RASL du premier CRA ne sont pas décodables.
        let s = FakeSource::open_gops(3, 8, 2);
        let first = first_decodable(&s).unwrap();
        assert!(first > 0);
        let n = nav(&s, true, NavMode::All, 0);
        assert_eq!(n.prev, NavTarget::None);
        assert_eq!(n.next, frame(first));
        let n = nav(&s, false, NavMode::All, s.len() - 1);
        assert_eq!(
            (n.next, n.next_intra),
            (NavTarget::Unknown, NavTarget::Unknown)
        );
        let n = nav(&s, true, NavMode::All, u32::MAX);
        assert_eq!(n.prev, n.last);
        assert_eq!(n.next, NavTarget::None);
        assert_eq!(n.target(crate::api::NavAction::Last), n.last);
    }

    #[test]
    fn ends_are_kept_per_key_and_the_first_rap_once_found() {
        let s = FakeSource::closed_gops(4, 10, 2);
        let (_, e) = targets(&s, 7, true, None, NavMode::All, 5);
        assert_eq!(
            (e.first_rap, e.first, e.last),
            (Some(0), frame(0), frame(39))
        );
        // Même clé : repris tels quels, aucune marche.
        let planted = Ends {
            last: frame(12),
            ..e
        };
        let (n, again) = targets(&s, 7, true, Some(planted), NavMode::All, 5);
        assert_eq!((again, n.last), (planted, frame(12)));
        // Autre nombre d'images publiées : `last` recalculé, `first` repris.
        let older = Ends {
            published: 20,
            first: frame(3),
            ..e
        };
        let (_, e2) = targets(&s, 7, true, Some(older), NavMode::All, 5);
        assert_eq!((e2.first, e2.last, e2.published), (frame(3), frame(39), 40));
        // Autre piste : tout recalculé.
        let (_, e3) = targets(&s, 8, true, Some(older), NavMode::All, 5);
        assert_eq!(e3.first, frame(0));
    }

    #[test]
    fn open_gop_mpeg2_intra_is_a_rap() {
        let e = |rap| FrameEntry {
            decode_idx: 0,
            pres_idx: 0,
            pts: 0,
            picture: PictureType::I,
            rap,
            leading: ma_core::Leading::None,
            start_lost: false,
        };
        let open = e(RapKind::Intra { closed_gop: false });
        let closed = e(RapKind::Intra { closed_gop: true });
        assert!(in_mode(NavMode::Rap, &open) && in_mode(NavMode::Intra, &open));
        assert!(in_mode(NavMode::Rap, &closed));
        assert!(in_mode(NavMode::Rap, &e(RapKind::Cra)));
        assert!(!in_mode(NavMode::Rap, &e(RapKind::None)));
    }

    #[test]
    fn no_decodable_frame_gives_no_target() {
        let s = FakeSource::from_entries(Codec::H264, Vec::new());
        assert_eq!(nav(&s, true, NavMode::All, 0).first, NavTarget::None);
        assert_eq!(nav(&s, false, NavMode::Rap, 0).last, NavTarget::Unknown);
        assert_eq!(goto(&s, false, 0), NavTarget::Unknown);
        assert_eq!(goto(&s, true, 0), NavTarget::None);
        // Un début sans RAP : rien de décodable, ni avant ni après.
        let s = FakeSource::starting_mid_gop(0, 10, 2, 5);
        let n = nav(&s, true, NavMode::All, 2);
        assert_eq!(
            (n.first, n.prev, n.next, n.last),
            (
                NavTarget::None,
                NavTarget::None,
                NavTarget::None,
                NavTarget::None
            )
        );
    }

    /// Source qui compte les entrées lues (`entry`).
    struct Counting<'a> {
        inner: &'a FakeSource,
        reads: std::sync::atomic::AtomicUsize,
    }

    impl AuSource for Counting<'_> {
        fn codec(&self) -> Codec {
            self.inner.codec()
        }
        fn codec_at(&self, decode_idx: u32) -> Codec {
            self.inner.codec_at(decode_idx)
        }
        fn len(&self) -> u32 {
            self.inner.len()
        }
        fn entry(&self, decode_idx: u32) -> Option<FrameEntry> {
            self.reads
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.inner.entry(decode_idx)
        }
        fn decode_idx_of(&self, pres_idx: u32) -> Option<u32> {
            self.inner.decode_idx_of(pres_idx)
        }
        fn read_au(&self, decode_idx: u32, buf: &mut Vec<u8>) -> Result<(), ma_core::AuReadError> {
            self.inner.read_au(decode_idx, buf)
        }
    }

    #[ma_trace::covers("NAV.ORACLE.03")]
    #[test]
    fn raps_walk_stops_after_resolved_recovery() {
        let n = 1u32 << 18;
        let raps: Vec<(u32, RapKind)> = (0..n)
            .step_by(25)
            .map(|d| {
                let rap = if d == 0 {
                    RapKind::Idr
                } else {
                    RapKind::Recovery {
                        pres_span: 24,
                        broken_link: false,
                        exact: true,
                    }
                };
                (d, rap)
            })
            .collect();
        let inner = FakeSource::with_raps(n, &raps);
        let s = Counting {
            inner: &inner,
            reads: std::sync::atomic::AtomicUsize::new(0),
        };
        let r = Raps::new(&s, n / 2);
        let reads = s.reads.load(std::sync::atomic::Ordering::Relaxed);
        assert!(reads < 100, "{reads} entrées lues");
        assert!(r.known.len() >= 2);
    }

    /// `s` sans horodatage : les rangs de présentation suivent le décodage.
    fn decode_order(s: &FakeSource) -> FakeSource {
        let entries = (0..s.len()).filter_map(|d| s.entry(d)).map(|mut e| {
            e.pres_idx = e.decode_idx;
            e.pts = i64::from(e.decode_idx);
            e
        });
        FakeSource::from_entries(Codec::Hevc, entries.collect())
    }

    #[ma_trace::covers("NAV.ORACLE.03")]
    #[test]
    fn raps_decodable_matches_start_for_on_p_recovery() {
        let rec = |pres_span, broken_link| RapKind::Recovery {
            pres_span,
            broken_link,
            exact: true,
        };
        let s = FakeSource::with_raps(
            100,
            &[
                (0, RapKind::Idr),
                (20, rec(24, false)),
                (45, rec(24, true)),
                (70, rec(u32::MAX, false)),
                (80, rec(5, true)),
                (
                    90,
                    RapKind::Recovery {
                        pres_span: 0,
                        broken_link: false,
                        exact: false,
                    },
                ),
            ],
        );
        // Débuts perdus : une P, la 1re image, un point de reprise, et une IDR restée marquée point
        // d'accès (champ seul lu).
        let lost = s
            .clone()
            .with_start_lost(10)
            .with_start_lost(20)
            .with_start_lost(50);
        let marked = (0..s.len()).filter_map(|d| s.entry(d)).map(|mut e| {
            e.start_lost = [0, 45].contains(&e.decode_idx);
            e
        });
        let marked = FakeSource::from_entries(Codec::H264, marked.collect());
        for s in [s, lost, marked] {
            for from in 0..s.len() {
                let mut raps = Raps::new(&s, s.decode_idx_of(from).unwrap());
                for p in from..s.len() {
                    let e = entry_at(&s, p).unwrap();
                    assert_eq!(
                        raps.decodable(&e),
                        start_for(&s, e.decode_idx).is_ok(),
                        "depuis {from}, image {p}"
                    );
                }
            }
        }
    }

    fn in_all(s: &FakeSource, complete: bool, from: u32) -> (NavTarget, NavTarget) {
        let n = nav(s, complete, NavMode::All, from);
        (n.prev, n.next)
    }

    /// Une image au début perdu avant la première décodable, ou après la dernière, est atteinte pas à
    /// pas en mode « Toutes » ; les autres images indécodables des bouts restent sautées.
    #[ma_trace::covers("LOST.UI.01")]
    #[test]
    fn prev_reaches_the_lost_head() {
        // Tête perdue (0), 3 P sans point d'accès, puis des GOP fermés ; la dernière image est perdue.
        let s = FakeSource::starting_mid_gop(2, 10, 0, 4)
            .with_start_lost(0)
            .with_start_lost(23);
        let n = nav(&s, true, NavMode::All, 4);
        assert_eq!((n.first, n.last), (frame(4), frame(22)));
        assert_eq!((n.prev, n.next), (frame(0), frame(5)));
        assert_eq!(in_all(&s, true, 0), (NavTarget::None, frame(4)));
        assert_eq!(in_all(&s, true, 2), (frame(0), frame(4)));
        assert_eq!(in_all(&s, true, 22), (frame(21), frame(23)));
        assert_eq!(in_all(&s, true, 23), (frame(22), NavTarget::None));
        assert_eq!(in_all(&s, true, u32::MAX).0, frame(23));
        assert_eq!(in_all(&s, false, 23).1, NavTarget::Unknown);
        for mode in [NavMode::Rap, NavMode::Intra] {
            let n = nav(&s, true, mode, 4);
            assert_eq!((n.prev, n.prev_intra), (NavTarget::None, NavTarget::None));
            let n = nav(&s, true, mode, 22);
            assert_eq!((n.next, n.next_intra), (NavTarget::None, NavTarget::None));
        }
        // Les boutons I ne la prennent dans aucun mode.
        assert_eq!(n.prev_intra, NavTarget::None);
        // Deux images perdues en tête : l'une après l'autre.
        let s = FakeSource::starting_mid_gop(2, 10, 0, 4)
            .with_start_lost(0)
            .with_start_lost(1);
        assert_eq!(in_all(&s, true, 4).0, frame(1));
        assert_eq!(in_all(&s, true, 1), (frame(0), frame(4)));
        assert_eq!(in_all(&s, true, 0).1, frame(1));
        // Sans perte, les bouts ne changent pas.
        let s = FakeSource::starting_mid_gop(2, 10, 0, 4);
        assert_eq!(in_all(&s, true, 4).0, NavTarget::None);
        assert_eq!(in_all(&s, true, u32::MAX).0, frame(23));
    }

    #[ma_trace::covers("LOST.UI.01")]
    #[test]
    fn goto_reaches_it() {
        let s = FakeSource::starting_mid_gop(2, 10, 0, 4)
            .with_start_lost(0)
            .with_start_lost(12);
        for p in [0, 12] {
            assert_eq!(goto(&s, true, p), frame(p));
        }
        // Au milieu du flux, elle est entre deux images décodables.
        assert_eq!(in_all(&s, true, 11).1, frame(12));
        assert_eq!(in_all(&s, true, 13).0, frame(12));
    }

    #[test]
    fn window_decodability_matches_start_for() {
        let sources = [
            FakeSource::closed_gops(3, 10, 2),
            FakeSource::starting_mid_gop(3, 10, 2, 4),
            FakeSource::open_gops(4, 8, 2),
            FakeSource::open_gops(4, 8, 2).with_radl(),
            FakeSource::broken_link_gops(3, 8, 2),
            FakeSource::recovery(4, 10, 4),
            FakeSource::recovery(4, 10, 25),
            FakeSource::starting_mid_gop(0, 10, 2, 5),
            // Changement de codec au milieu d'un GOP : images sans départ jusqu'au suivant.
            FakeSource::open_gops(4, 8, 2).with_codec_change(12, Codec::H264),
            FakeSource::open_gops(4, 8, 2)
                .with_start_lost(0)
                .with_start_lost(9)
                .with_start_lost(16),
            // CRA perdues : après l'IDR ou la CRA d'avant, puis après un raccordement.
            FakeSource::open_gops(4, 8, 2).with_start_lost(8),
            FakeSource::open_gops(5, 8, 2)
                .with_start_lost(16)
                .with_start_lost(20)
                .with_start_lost(24),
            FakeSource::broken_link_gops(4, 8, 2).with_start_lost(16),
            decode_order(&FakeSource::open_gops(4, 8, 2)),
            decode_order(&FakeSource::open_gops(4, 8, 2).with_start_lost(8)),
        ];
        for s in &sources {
            for from in 0..s.len() {
                let mut raps = Raps::new(s, s.decode_idx_of(from).unwrap());
                for p in from..s.len() {
                    let e = entry_at(s, p).unwrap();
                    assert_eq!(
                        raps.decodable(&e),
                        start_for(s, e.decode_idx).is_ok(),
                        "{s:?} depuis {from}, image {p}"
                    );
                }
            }
        }
    }
}
