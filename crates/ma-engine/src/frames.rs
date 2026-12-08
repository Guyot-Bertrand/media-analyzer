//! Images d'une piste et navigation (NAV.BTN.01, NAV.MODE.01), sur la table d'images en mémoire
//! (`AuSource`) ; seule la fenêtre lit aussi le détail des images en base (`frame_info`).
//!
//! - **Modes** : `All` = toutes les images ; `Rap` = celles dont `rap != RapKind::None`, sauf
//!   en MPEG-2 une I de GOP ouvert (`Intra { closed_gop: false }`) : seules les I de GOP fermé
//!   sont des RAP ; `Intra` = les images I.
//! - **Cibles** (ordre de présentation) : `first` et `last` sont la première et la dernière image
//!   décodable de la partie publiée (`first_decodable`, `last_decodable`) ; `prev` et `next`
//!   cherchent l'image du mode la plus proche, `prev_intra` et `next_intra` l'image I la plus
//!   proche quel que soit le mode, toujours entre `first` et `last`. Rien avant (ou après) :
//!   `None` ; après `last` d'un index pas encore complet : `Unknown` (la suite n'est pas indexée).
//! - **Bornes** : chaque recherche lit au plus [`MAX_NAV_SCAN`] entrées, puis rend `Unknown` ;
//!   une fenêtre parcourt au plus `MAX_NAV_SCAN` images et rend au plus [`MAX_WINDOW`] images.
//!   `first_decodable` et `last_decodable` remontent chacune au RAP qui précède leur image (un
//!   GOP, ou tout le début d'un fichier sans autre RAP) ; de même `decodable` pour chaque image
//!   d'une fenêtre (`start_for`).

use std::cell::Cell;

use ma_core::{AuSource, FrameEntry, PictureType, RapKind};
use ma_decode::{first_decodable, last_decodable, start_for};
use ma_open::MediaFile;

use crate::api::{ApiError, FrameItem, FrameWindow, NavMode, NavTarget, NavTargets};
use crate::convert;
use crate::sched::CancelToken;

/// Images au plus d'une fenêtre (`Engine::frames_window`).
pub const MAX_WINDOW: u32 = 512;
/// Entrées lues au plus par une recherche de cible, dans chaque sens.
pub const MAX_NAV_SCAN: u32 = 1 << 20;

thread_local! {
    /// Entrées lues par la plus longue recherche du dernier calcul de cibles de ce fil.
    static SCAN_READS: Cell<u32> = const { Cell::new(0) };
}

/// Crochet de test : entrées lues par la plus longue recherche du dernier `nav_targets` du fil
/// appelant (le calcul se fait sur ce fil).
#[doc(hidden)]
#[must_use]
pub fn last_nav_scan() -> u32 {
    SCAN_READS.with(Cell::get)
}

fn in_mode(mode: NavMode, e: &FrameEntry) -> bool {
    match mode {
        NavMode::All => true,
        NavMode::Rap => !matches!(e.rap, RapKind::None | RapKind::Intra { closed_gop: false }),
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
    SCAN_READS.with(|c| c.set(c.get().max(reads)));
    out
}

/// Cibles des six boutons depuis `from` ; `complete` : l'index de la piste est fini.
pub(crate) fn targets(src: &dyn AuSource, complete: bool, mode: NavMode, from: u32) -> NavTargets {
    SCAN_READS.with(|c| c.set(0));
    // Au-delà de la partie publiée : rien si l'index est fini, sinon pas encore connu.
    let beyond = if complete {
        NavTarget::None
    } else {
        NavTarget::Unknown
    };
    let (Some(first), Some(last)) = (first_decodable(src), last_decodable(src)) else {
        return NavTargets {
            from,
            mode,
            first: beyond,
            prev_intra: beyond,
            prev: beyond,
            next: beyond,
            next_intra: beyond,
            last: beyond,
        };
    };
    let back = |pred: &dyn Fn(&FrameEntry) -> bool| {
        let end = from.min(last.saturating_add(1));
        scan(src, (first..end).rev(), pred, NavTarget::None)
    };
    let forward = |pred: &dyn Fn(&FrameEntry) -> bool| {
        let start = from.saturating_add(1).max(first);
        scan(src, start..=last, pred, beyond)
    };
    let of_mode = |e: &FrameEntry| in_mode(mode, e);
    NavTargets {
        from,
        mode,
        first: NavTarget::Frame { pres_idx: first },
        prev_intra: back(&is_intra),
        prev: back(&of_mode),
        next: forward(&of_mode),
        next_intra: forward(&is_intra),
        last: NavTarget::Frame { pres_idx: last },
    }
}

/// « Aller à l'image `pres_idx` » : `Frame` si elle est publiée, `None` au-delà de la dernière
/// d'un index fini, `Unknown` si elle n'est pas encore indexée.
pub(crate) fn goto(src: &dyn AuSource, complete: bool, pres_idx: u32) -> NavTarget {
    if src.decode_idx_of(pres_idx).is_some() {
        NavTarget::Frame { pres_idx }
    } else if complete {
        NavTarget::None
    } else {
        NavTarget::Unknown
    }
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
) -> Result<FrameWindow, ApiError> {
    let mut items = Vec::new();
    let mut pres_idx = from;
    for _ in 0..MAX_NAV_SCAN {
        if items.len() >= count as usize {
            break;
        }
        if cancel.is_cancelled() {
            return Err(ApiError::Cancelled);
        }
        let Some(e) = entry_at(src, pres_idx) else {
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
                decodable: start_for(src, e.decode_idx).is_ok(),
            });
        }
        let Some(next) = pres_idx.checked_add(1) else {
            break;
        };
        pres_idx = next;
    }
    Ok(FrameWindow {
        video,
        mode,
        published: src.len(),
        items,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ma_decode::fake::FakeSource;

    fn frame(pres_idx: u32) -> NavTarget {
        NavTarget::Frame { pres_idx }
    }

    #[test]
    fn targets_stay_between_the_decodable_ends() {
        // GOP ouverts de 8 : les RASL du premier CRA ne sont pas décodables.
        let s = FakeSource::open_gops(3, 8, 2);
        let first = first_decodable(&s).unwrap();
        assert!(first > 0);
        let n = targets(&s, true, NavMode::All, 0);
        assert_eq!(n.prev, NavTarget::None);
        assert_eq!(n.next, frame(first));
        let n = targets(&s, false, NavMode::All, s.len() - 1);
        assert_eq!(
            (n.next, n.next_intra),
            (NavTarget::Unknown, NavTarget::Unknown)
        );
        let n = targets(&s, true, NavMode::All, u32::MAX);
        assert_eq!(n.prev, n.last);
        assert_eq!(n.next, NavTarget::None);
        assert_eq!(n.target(crate::api::NavAction::Last), n.last);
    }

    #[test]
    fn open_gop_mpeg2_intra_is_not_a_rap() {
        let e = |rap| FrameEntry {
            decode_idx: 0,
            pres_idx: 0,
            pts: 0,
            picture: PictureType::I,
            rap,
            leading: ma_core::Leading::None,
        };
        let open = e(RapKind::Intra { closed_gop: false });
        let closed = e(RapKind::Intra { closed_gop: true });
        assert!(!in_mode(NavMode::Rap, &open) && in_mode(NavMode::Intra, &open));
        assert!(in_mode(NavMode::Rap, &closed));
        assert!(in_mode(NavMode::Rap, &e(RapKind::Cra)));
        assert!(!in_mode(NavMode::Rap, &e(RapKind::None)));
    }

    #[test]
    fn no_decodable_frame_gives_no_target() {
        let s = FakeSource::from_entries(ma_core::Codec::H264, Vec::new());
        assert_eq!(targets(&s, true, NavMode::All, 0).first, NavTarget::None);
        assert_eq!(targets(&s, false, NavMode::Rap, 0).last, NavTarget::Unknown);
        assert_eq!(goto(&s, false, 0), NavTarget::Unknown);
        assert_eq!(goto(&s, true, 0), NavTarget::None);
    }
}
