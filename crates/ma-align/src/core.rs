//! Alignement d'une image sur les pistes qui l'accompagnent, une fois les segments candidats
//! choisis par le conteneur ([`SegmentPicker`]).
//!
//! # Règle
//!
//! Pour l'image `frame` (instant **T**, durée **D**, segment **s** de sa vidéo) et chaque piste
//! P de `tracks` (dans l'ordre donné) :
//!
//! - le [`SegmentPicker`] rend les candidats retenus (chacun avec son décalage `delta`,
//!   `t_piste = t_vidéo + delta`), s'ils sont ambigus, si l'ensemble est définitif (`covered`) et
//!   la borne en position des unités ([`Picked`]) ;
//! - **aucun candidat** : la piste n'a rien pour cette image ;
//! - **un candidat k, non ambigu** : les requêtes de la piste sur `(pid, seg = k, time)`,
//!   fenêtre traduite :
//!   - `Overlap` (trames audio) : `units_overlapping_in_seg(pid, k, T + delta, T + D + delta)` ;
//!   - `LastAtOrBefore` (sous-titres, Teletext, audio en PES) : `last_unit_at_or_before(pid, k,
//!     T + delta)` ;
//!   - `StartsIn` (SCTE-35, données, sections) : `units_starting_in_seg(pid, k, T + delta,
//!     T + D + delta)` ;
//! - **plusieurs candidats**, ou un seul que le choix dit ambigu : aucune unité n'est rendue ;
//!   celles de chaque candidat qui tombent dans sa fenêtre traduite (requêtes ci-dessus) sont
//!   comptées **non alignées**, jamais rattachées au hasard (spec M8-0 §6.2) ;
//! - `LastAtOrBefore` ne rend ni ne compte jamais une unité dont le paquet de début est après la
//!   borne haute de position (`Picked::position`) : elle n'est pas encore arrivée quand l'image
//!   l'est ;
//! - **valeurs rendues** dans le repère de la vidéo : `time − delta` et `seg = s` ; `seg_hint`
//!   reste le segment de la piste qui contient le paquet de début de l'unité ;
//! - **statut** de chaque piste, dans cet ordre :
//!   1. `Partial` si l'indexation n'est pas `complete` et que la piste n'est pas couverte
//!      (`Picked::covered`, voir le choix) ; une indexation arrêtée (annulation, erreur de
//!      lecture ou de base) n'est jamais `complete` et son horizon reste figé : tout ce qui est
//!      au-delà reste `Partial` ;
//!   2. `Partial` si des unités **sans instant** (`pts33` absent, C20) peuvent tomber dans
//!      l'image : `unplaced` > 0 (fenêtre ci-dessous, dans le repère de la piste : celle du
//!      candidat rendu ; rien de rendu, la plus grande de celles des candidats ; sans candidat,
//!      la position seule, et rien n'est lu si la piste n'est pas couverte) ; avant
//!      `NearDiscontinuity` : une image ambiguë avec des unités sans instant est `Partial` ;
//!   3. `NearDiscontinuity { unaligned }` si des unités d'autres candidats sont comptées non
//!      alignées, ou si des unités non alignées (`pts33` présent, `time` absent) peuvent tomber
//!      dans l'image (filet de sécurité : le modèle par piste n'en produit plus) ;
//!   4. `Complete` sinon (une piste sans candidat et couverte : `Complete`, sans unité).
//! - **fenêtre des unités sans instant** (`Store::untimed_between`) : unités `time IS NULL` de
//!   rang strictement compris entre la dernière unité d'instant `< from` et la première
//!   d'instant `≥ to`, avec `[from, to) = [T + delta, T + D + delta)` (`Overlap`, `StartsIn`) ou
//!   `[instant de l'unité rendue + 1, T + delta + 1)` (`LastAtOrBefore` ; sans unité rendue,
//!   depuis le début de la piste) ; dans tous les cas, seules comptent les unités dont le
//!   paquet de début est dans la borne en position (`Picked::position`, TS : à moins de l'écart
//!   de multiplexage de l'image : une unité sans instant laissée en fin de piste ne rend pas
//!   `Partial` toutes les images qui suivent) ; une piste sans aucune unité sans `time`
//!   (décompte gardé par publication, [`crate::FactsCache`]) n'est pas lue ;
//! - `captions` = `FrameSpan::captions` ;
//! - **image au début perdu, à l'instant déduit ou inconnu** (`FrameSpan::start_lost`) : rien ne dit
//!   quelles unités elle recouvre ; aucune n'est rendue, chaque piste est `Partial` ;
//! - **plafonds** (sécurité : une période d'un MP4 couvre tout le fichier, jusqu'à 1 024
//!   pistes) : au plus [`MAX_TRACK_UNITS`] unités lues par piste et par candidat, au plus
//!   [`MAX_ALIGN_UNITS`] rendues par réponse (pistes dans l'ordre donné ; une piste qui atteint
//!   le plafond total n'a que le reste, les suivantes rien) ; une piste coupée par l'un ou
//!   l'autre est `Partial` (liste incomplète), jamais `Complete`. Un TS n'a que quelques unités
//!   par piste et par image (trames audio d'une image, PES, sections) : les plafonds ne mordent
//!   sur aucun fichier du corpus (gardes `align_golden`, `corpus_align`).
//!
//! # Limites (prudence large des pistes clairsemées)
//!
//! La fenêtre des unités sans instant va d'une unité alignée à la suivante : sur une piste
//! clairsemée (SCTE-35, données en sections, sous-titres), elle couvre plusieurs secondes. Une
//! section lue **avant le 2e PCR** d'un TS (arrivée non calculable, `pts33` absent) rend la
//! piste `Partial` pour toutes les images jusqu'à la section suivante. C'est voulu (« inconnu
//! plutôt que faux », spec M2b §5).
//!
//! # Lectures
//!
//! L'appelant lit l'avancement (`complete`) avant tout ce qui en dépend ; pour chaque piste, le
//! cœur lit son horizon (`Store::unit_horizon`), puis ses segments ([`crate::FactsCache`] :
//! relus une fois par publication qui en écrit), puis ses unités : une unité couverte par
//! l'horizon lu est déjà validée quand les requêtes la lisent, et ses segments aussi.

use ma_core::{
    AlignRule, AlignStatus, Alignment, LostWhy, PtsOrder, TrackHorizon, TrackSegment, TrackUnits,
    Unit,
};
use ma_store::{Store, StoreError, TrackRow, Untimed};

use crate::facts::{FactsCache, TrackFacts};

/// Unités lues au plus par piste, par candidat et par image (voir le module).
pub const MAX_TRACK_UNITS: usize = 4096;
/// Unités rendues au plus par réponse, toutes pistes comprises (voir le module).
pub const MAX_ALIGN_UNITS: usize = 65_536;

/// Image à aligner, dans le repère de sa vidéo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameSpan {
    /// Identifiant de la piste vidéo : PID d'un TS, `track_ID` d'un MP4.
    pub video: u32,
    pub pres_idx: u32,
    pub order: PtsOrder,
    /// Instant T et durée D de l'image (ticks de 90 kHz).
    pub time: i64,
    pub duration: i64,
    /// Segment de PTS de la vidéo (TS) ou période (BMFF) de l'image : celui des unités rendues.
    pub seg: u32,
    /// Position où l'image commence (TS : paquet de début).
    pub offset: u64,
    /// L'image porte des sous-titres CEA-608/708.
    pub captions: bool,
    /// Voir [`Alignment::start_lost`] : `time` n'est pas lu, aucune unité n'est cherchée.
    pub start_lost: Option<LostWhy>,
}

/// Segment d'une piste candidat pour une image, et décalage entre les deux repères.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Candidate {
    pub track_seg: TrackSegment,
    /// `t_piste = t_vidéo + delta`
    pub delta: i64,
}

/// Choix des segments d'une piste pour une image ([`SegmentPicker::pick`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picked {
    /// Candidats retenus, par numéro de segment croissant.
    pub candidates: Vec<Candidate>,
    /// Le candidat unique ne peut pas être rendu (TS : retenu par l'écart de l'autre côté d'une
    /// rupture de PCR, règle 5 de M8-0) : rien n'est rendu, ses unités sont comptées non
    /// alignées. Plusieurs candidats le sont toujours.
    pub ambiguous: bool,
    /// L'ensemble des candidats et leurs unités sont définitifs pour cette image (hors index
    /// complet, que le cœur voit seul).
    pub covered: bool,
    /// Bornes en position (incluses) des unités sans instant comptées et de l'unité rendue par
    /// `LastAtOrBefore` (TS : o ± écart) ; `None` : sans borne.
    pub position: Option<(u64, u64)>,
}

/// Choix, propre au conteneur, des segments d'une piste candidats pour une image.
pub trait SegmentPicker {
    /// `horizon` : horizon validé de la piste, lu avant `facts` ; `None` : aucun encore.
    fn pick(
        &self,
        track: &TrackRow,
        facts: &TrackFacts,
        horizon: Option<TrackHorizon>,
        frame: &FrameSpan,
    ) -> Picked;
}

/// Ce que le statut d'une piste prend en compte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Facts {
    /// Indexation complète, ou piste couverte par son horizon.
    covered: bool,
    /// Unités d'autres candidats qui tombent dans l'image.
    ambiguous: u32,
    /// Unités sans instant ou non alignées qui peuvent tomber dans l'image.
    untimed: Untimed,
    /// Unités coupées par un plafond.
    cut: bool,
}

/// Statut d'une piste (voir le module).
fn status(f: &Facts) -> AlignStatus {
    if !f.covered || f.untimed.unplaced > 0 || f.cut {
        AlignStatus::Partial
    } else if f.ambiguous > 0 {
        AlignStatus::NearDiscontinuity {
            unaligned: f.ambiguous,
        }
    } else if f.untimed.unaligned > 0 {
        AlignStatus::NearDiscontinuity {
            unaligned: f.untimed.unaligned,
        }
    } else {
        AlignStatus::Complete
    }
}

/// Unités d'une piste dans le segment `c` pour la fenêtre `[t, end)` de l'image (repère de la
/// vidéo), selon `rule`, dans le repère de la piste ; et la fenêtre des unités sans instant.
/// `LastAtOrBefore` : seules les unités envoyées au plus tard à `max_offset` comptent. Au plus
/// `limit` unités.
fn query(
    store: &Store,
    pid: u32,
    rule: AlignRule,
    c: &Candidate,
    (t, end): (i64, i64),
    (max_offset, limit): (u64, usize),
) -> Result<Found, StoreError> {
    let k = c.track_seg.seg;
    let (from, to) = (t.saturating_add(c.delta), end.saturating_add(c.delta));
    Ok(match rule {
        AlignRule::Overlap => (
            store.units_overlapping_in_seg(pid, k, (from, to), limit)?,
            from,
            to,
        ),
        AlignRule::StartsIn => (
            store.units_starting_in_seg(pid, k, (from, to), limit)?,
            from,
            to,
        ),
        AlignRule::LastAtOrBefore => {
            let last = store
                .last_unit_at_or_before(pid, k, from, max_offset)?
                .filter(|_| limit > 0);
            let lo = last
                .as_ref()
                .and_then(|u| u.time)
                .map_or(i64::MIN, |x| x.saturating_add(1));
            (last.into_iter().collect(), lo, from.saturating_add(1))
        }
    })
}

/// Unités sans instant de plusieurs fenêtres : le plus grand décompte de chaque sorte (une
/// unité peut tomber dans plusieurs fenêtres, elle n'est pas comptée deux fois).
fn merge(a: Untimed, b: Untimed) -> Untimed {
    Untimed {
        unplaced: a.unplaced.max(b.unplaced),
        unaligned: a.unaligned.max(b.unaligned),
    }
}

/// Unités d'un candidat et leur fenêtre des unités sans instant (repère de la piste).
type Found = (Vec<Unit>, i64, i64);

/// Rang du candidat dont les unités sont rendues, et nombre d'unités comptées non alignées : un
/// seul candidat non ambigu est rendu tel quel ; sinon aucun n'est rendu et toutes les unités
/// des candidats (chacune dans sa fenêtre traduite) sont comptées non alignées.
fn shown(found: &[(Candidate, Found)], ambiguous: bool) -> (Option<usize>, u32) {
    if found.len() == 1 && !ambiguous {
        return (Some(0), 0);
    }
    let n: usize = found.iter().map(|(_, f)| f.0.len()).sum();
    (None, u32::try_from(n).unwrap_or(u32::MAX))
}

/// Unités des pistes `tracks` pour `frame` : règles, statuts (`Partial`, `NearDiscontinuity`,
/// `Complete`) et unités sans instant (voir le module). `complete` : indexation complète, lue
/// par l'appelant avant tout le reste.
///
/// # Errors
/// Lecture en base.
pub fn align(
    store: &Store,
    frame: &FrameSpan,
    tracks: &[TrackRow],
    picker: &dyn SegmentPicker,
    cache: &FactsCache,
    complete: bool,
) -> Result<Alignment, StoreError> {
    let (t, end) = (frame.time, frame.time.saturating_add(frame.duration));
    let mut out = Vec::with_capacity(tracks.len());
    // Unités rendues jusqu'ici (plafond total).
    let mut given = 0usize;
    for row in tracks {
        if frame.start_lost.is_some() {
            out.push(TrackUnits {
                pid: row.pid,
                kind: row.kind,
                unit: row.unit,
                rule: row.kind.rule(row.unit),
                status: AlignStatus::Partial,
                units: Vec::new(),
                unplaced: 0,
            });
            continue;
        }
        let cap = MAX_TRACK_UNITS.min(MAX_ALIGN_UNITS.saturating_sub(given));
        let horizon = store.unit_horizon(row.pid);
        let track = cache.get(store, row.pid)?;
        let rule = row.kind.rule(row.unit);
        let choice = picker.pick(row, &track, horizon, frame);
        let (min_offset, max_offset) = choice.position.unwrap_or((0, u64::MAX));
        let mut found = Vec::with_capacity(choice.candidates.len());
        let mut cut = false;
        for c in &choice.candidates {
            // Une unité de plus que le plafond : de quoi savoir qu'il est atteint.
            let mut f = query(store, row.pid, rule, c, (t, end), (max_offset, cap + 1))?;
            if f.0.len() > cap {
                cut = true;
                f.0.truncate(cap);
            }
            found.push((*c, f));
        }
        let covered = complete || choice.covered;
        // Unités sans instant dans la borne en position, dans une fenêtre en temps ; aucune
        // lecture si la piste n'en a aucune (cas courant).
        let offsets = min_offset..=max_offset;
        let untimed_in = |from: i64, to: i64| -> Result<Untimed, StoreError> {
            if track.untimed == Untimed::default() {
                Ok(Untimed::default())
            } else {
                store.untimed_between(row.pid, from, to, offsets.clone())
            }
        };
        let (shown, ambiguous) = shown(&found, choice.ambiguous);
        let (units, untimed) = if let Some(i) = shown {
            let (c, (mut units, from, to)) = found.swap_remove(i);
            // Repère de la vidéo (spec M8-0 §6.3, « Repère des valeurs rendues »).
            for u in &mut units {
                u.time = u.time.map(|x| x.saturating_sub(c.delta));
                u.seg = Some(frame.seg);
            }
            (units, untimed_in(from, to)?)
        } else if found.is_empty() {
            // Sans candidat : la position seule borne la fenêtre ; piste non couverte :
            // `Partial` de toute façon, rien à lire.
            let untimed = if covered {
                untimed_in(i64::MIN, i64::MAX)?
            } else {
                Untimed::default()
            };
            (Vec::new(), untimed)
        } else {
            // Rien de rendu : la fenêtre de chaque candidat.
            let mut untimed = Untimed::default();
            for (_, (_, from, to)) in &found {
                untimed = merge(untimed, untimed_in(*from, *to)?);
            }
            (Vec::new(), untimed)
        };
        given += units.len();
        let facts = Facts {
            covered,
            ambiguous,
            untimed,
            cut,
        };
        out.push(TrackUnits {
            pid: row.pid,
            kind: row.kind,
            unit: row.unit,
            rule,
            status: status(&facts),
            units,
            unplaced: untimed.unplaced,
        });
    }
    Ok(Alignment {
        video_pid: frame.video,
        pres_idx: frame.pres_idx,
        order: frame.order,
        time: t,
        duration: frame.duration,
        captions: frame.captions,
        start_lost: frame.start_lost,
        tracks: out,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[ma_trace::covers("DATA.ALIGN.01")]
    /// Fenêtres de plusieurs candidats : le plus grand décompte de chaque sorte.
    #[test]
    fn merged_untimed_keeps_the_largest_counts() {
        let u = |unplaced, unaligned| Untimed {
            unplaced,
            unaligned,
        };
        assert_eq!(merge(u(2, 0), u(1, 3)), u(2, 3));
        assert_eq!(merge(Untimed::default(), u(0, 0)), Untimed::default());
    }

    #[test]
    fn unplaced_units_are_never_complete() {
        // C20 : une unité sans instant possible rend `Partial`, même couverte et ambiguë ; zéro :
        // rien ne change.
        let f = Facts {
            covered: true,
            ambiguous: 3,
            untimed: Untimed {
                unplaced: 1,
                unaligned: 2,
            },
            cut: false,
        };
        assert_eq!(status(&f), AlignStatus::Partial);
        let f = Facts {
            covered: true,
            ambiguous: 0,
            untimed: Untimed::default(),
            cut: false,
        };
        assert_eq!(status(&f), AlignStatus::Complete);
        // Coupée par un plafond : jamais `Complete`.
        assert_eq!(status(&Facts { cut: true, ..f }), AlignStatus::Partial);
        let f = Facts {
            covered: false,
            ..f
        };
        assert_eq!(status(&f), AlignStatus::Partial);
    }

    #[ma_trace::covers("DATA.ALIGN.01")]
    #[test]
    fn ambiguous_units_make_a_near_discontinuity() {
        let f = Facts {
            covered: true,
            ambiguous: 3,
            untimed: Untimed::default(),
            cut: false,
        };
        assert_eq!(status(&f), AlignStatus::NearDiscontinuity { unaligned: 3 });
        // Filet de sécurité : une unité non alignée peut tomber dans l'image.
        let f = Facts {
            ambiguous: 0,
            untimed: Untimed {
                unplaced: 0,
                unaligned: 1,
            },
            ..f
        };
        assert_eq!(status(&f), AlignStatus::NearDiscontinuity { unaligned: 1 });
    }

    fn cand(seg: u32) -> Candidate {
        Candidate {
            track_seg: TrackSegment {
                pid: 0x101,
                seg,
                anchor_raw33: 0,
                anchor: 0,
                lo: 0,
                hi: 900_000,
                first_offset: 0,
                end_offset: None,
            },
            delta: 0,
        }
    }

    fn unit(seq: u64) -> Unit {
        Unit {
            pid: 0x101,
            seq,
            offset: 0,
            size: 1,
            kind: ma_core::UnitKind::Pes,
            time_kind: ma_core::TimeKind::Pts,
            pts33: Some(0),
            raw_time: None,
            samples: None,
            duration: None,
            time: Some(0),
            seg: Some(0),
            seg_hint: 0,
            damaged: false,
        }
    }

    /// Un candidat non ambigu est rendu ; ambigu, ou plusieurs : rien de rendu, toutes les
    /// unités comptées.
    #[ma_trace::covers("DATA.ALIGN.01")]
    #[test]
    fn single_unambiguous_candidate_is_shown() {
        let one = [(cand(0), (vec![unit(0), unit(1)], 0, 1))];
        assert_eq!(shown(&one, false), (Some(0), 0));
        assert_eq!(shown(&one, true), (None, 2));
        let two = [one[0].clone(), (cand(1), (vec![unit(2)], 0, 1))];
        assert_eq!(shown(&two, false), (None, 3));
        assert_eq!(shown(&[], false), (None, 0));
    }
}
