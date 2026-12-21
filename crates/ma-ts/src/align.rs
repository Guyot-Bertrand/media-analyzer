//! Alignement des unités des autres pistes sur une image (spec M2b §3.2, §5, §10.5 ;
//! DATA.ALIGN.01) : « une image et tout ce qui l'accompagne ».
//!
//! # Règle
//!
//! Pour l'image de rang de présentation N de la vidéo V :
//!
//! - **T** = PTS de l'index de l'image ; **D** = PTS de l'index de l'image N + 1 − T si elle est
//!   publiée, sinon T − PTS de l'image N − 1, sinon 3600 ; **s** = segment de l'image (le
//!   dernier dont la 1re image en décodage précède ou est l'image) ;
//! - les instants des unités sont ramenés dans le repère de la **vidéo de référence** du
//!   programme (1re vidéo analysée et indexée dans l'ordre de la PMT) seulement. Compromis M7
//!   (spec M7 partie 3, § 4) : toutes les vidéos d'un programme sont supposées partager cadence,
//!   PTS et images clés. Pour une vidéo V2 qui n'est pas la vidéo de référence R de son
//!   programme (1er programme qui la déclare), l'alignement de l'image N de V2 est celui de
//!   l'image de R de **même PTS du flux** (vérifié sur l'AU de R : un PTS d'index relevé par
//!   R20 ne compte pas ; une image sans PTS, `pts_estimated`, d'un côté ou de l'autre, n'est
//!   jamais jumelle) et à au plus [`MUX_SKEW_LIMIT_S`] secondes de paquets (au débit moyen de R)
//!   de l'image de V2 dans le fichier (les numéros de segment sont propres à chaque PID : les
//!   segments de R examinés sont ceux qui peuvent porter une image dans cette borne). Rendu
//!   pour V2 (`video_pid`, `pres_idx` de V2) ; `captions` est lu dans l'image de V2. Deux
//!   jumelles dans la borne (ambigu) ou un PTS estimé : `AlignError::NoReferenceFrame`. Aucune
//!   jumelle dans la borne, débit de R pas encore connu, ou (pendant l'indexation) R pas encore
//!   publiée au-delà de la borne après l'image de V2 : `NotPublished` tant que l'indexation
//!   n'est pas complète (la jumelle peut encore venir), `NoReferenceFrame` ensuite ;
//!   jamais une image voisine ni d'un autre moment. Jamais de partage entre deux programmes.
//!   `NotReferenceVideo` : vidéo indexée qu'aucun programme ne déclare. Solution propre, plus
//!   tard (même § 4) : un repère par vidéo ;
//! - pistes : celles du programme de V (`TrackRow::program`, 1er programme qui déclare le PID :
//!   un PID partagé par deux programmes n'est aligné que dans le premier), par PID croissant ;
//! - unités, selon `TrackKind::rule` :
//!   - `Overlap` (trames audio) : `units_overlapping(pid, T, T + D)` ;
//!   - `LastAtOrBefore` (sous-titres, Teletext, audio en PES) : `last_unit_at_or_before(pid, s,
//!     T)` ;
//!   - `StartsIn` (SCTE-35, données, sections) : `units_starting_in(pid, T, T + D)` ;
//!
//!   pour `Overlap` et `StartsIn`, seules les unités du segment s sont gardées : une unité d'un
//!   autre segment dont l'instant tombe dans `[T, T + D)` (audio du segment suivant qui précède
//!   sa 1re image) n'accompagne pas cette image ;
//! - **statut** de chaque piste, dans cet ordre :
//!   1. `Partial` si l'indexation n'est pas `complete` et si l'instant de l'horizon validé de la
//!      piste (`Store::unit_horizon`, **transitoire (M8-0, Tâches 7 à 8)** : son instant seul,
//!      dans le repère de la piste, comparé tel quel) manque ou est `< T + D + MAX_UNIT_TICKS` ;
//!      une indexation arrêtée
//!      (annulation, erreur de lecture ou de base) n'est jamais `complete` et son horizon reste
//!      figé : tout ce qui est au-delà reste `Partial` ;
//!   2. `Partial` si des unités **sans instant** (`pts33` absent, C20) peuvent tomber dans
//!      l'image : `unplaced` > 0 (voir la fenêtre ci-dessous) ;
//!   3. `NearDiscontinuity { unaligned }` si l'image est près d'un changement de segment
//!      réellement présent (C19 : s a un précédent et T − lo(s) < `MARGIN_TICKS`, ou s a un
//!      suivant et hi(s) − T < `MARGIN_TICKS`) et si des unités voisines sont non alignées ;
//!      **transitoire (M8-0, Tâches 6 à 8)** : les unités sont datées dans le repère de leur
//!      piste (`tracks`) et ne sont plus jamais non alignées, ce cas ne se présente plus avant
//!      la nouvelle règle de la Tâche 8 ;
//!   4. `NearDiscontinuity { unaligned }` si des unités **non alignées** (segment ambigu)
//!      peuvent tomber dans l'image (même fenêtre) : filet de sécurité, une image loin d'une
//!      borne de segment n'est jamais dite `Complete` s'il lui manque une unité ;
//!   5. `Complete` sinon.
//! - **fenêtre des unités sans instant** (`Store::untimed_between`) : unités `time IS NULL` de
//!   rang strictement compris entre la dernière unité d'instant `< from` et la première
//!   d'instant `≥ to`, avec `[from, to) = [T, T + D)` (`Overlap`, `StartsIn`) ou
//!   `[instant de l'unité rendue + 1, T + 1)` (`LastAtOrBefore` ; sans unité rendue, depuis le
//!   début de la piste) ;
//! - `captions` = `AuInfo::captions` de l'image (CEA-608/708 dans la vidéo).
//!
//! # Limites (prudence large des pistes clairsemées)
//!
//! La fenêtre des unités sans instant va d'une unité alignée à la suivante : sur une piste
//! clairsemée (SCTE-35, données en sections, sous-titres), elle couvre plusieurs secondes.
//!
//! - Une section **non alignée** (segment ambigu près d'une épissure) met en
//!   `NearDiscontinuity` toutes les images jusqu'à la section datée suivante, même loin de
//!   l'épissure.
//! - Une section lue **avant le 2e PCR** (arrivée non calculable, `pts33` absent) rend la piste
//!   `Partial` pour toutes les images jusqu'à la section suivante.
//!
//! C'est voulu (« inconnu plutôt que faux », spec §5) : on ne sait pas dire où tombe une unité
//! sans instant, donc aucune image de la fenêtre n'est déclarée complète.
//!
//! # Lectures
//!
//! L'avancement (`complete`) est lu avant l'horizon, et l'horizon avant les unités : une unité
//! d'instant inférieur à l'horizon lu est déjà validée quand les requêtes la lisent. Les pistes
//! viennent de la mémoire (C18) : une piste annoncée avant toute validation est rendue, vide et
//! `Partial`.

use ma_core::{AlignRule, AlignStatus, Alignment, PtsOrder, TrackUnits, Unit};
use ma_store::{MAX_UNIT_TICKS, StoreError, TrackRow, Untimed};

use crate::index::{Segment, TsIndex, VideoIndex, wrap_diff};
use crate::tracks::MARGIN_TICKS;

/// Borne de multiplexage entre deux vidéos d'un programme, en secondes de paquets au débit
/// moyen : le T-STD MPEG-2 borne à 1 s le séjour d'une unité vidéo en tampon, × 2 de marge.
/// Deux images de même instant plus éloignées dans le fichier ne sont pas jumelles.
pub const MUX_SKEW_LIMIT_S: u64 = 2;

/// Durée minimale d'une image prise pour le débit de la borne de multiplexage (120 images/s) :
/// au-delà, une cadence est supposée fausse (PTS bloqués).
const MIN_FRAME_TICKS: u64 = 750;

/// Durée d'une image sans voisine publiée (25 images/s).
const DEFAULT_DURATION: i64 = 3600;

/// Échec d'une requête d'alignement.
#[derive(Debug, thiserror::Error)]
pub enum AlignError {
    /// Le PID n'est pas une vidéo indexée.
    #[error("vidéo inconnue")]
    UnknownVideo,
    /// L'image n'est pas (encore) publiée.
    #[error("image non publiée")]
    NotPublished,
    /// La vidéo n'est la vidéo de référence d'aucun programme.
    #[error("vidéo qui n'est pas la vidéo de référence de son programme")]
    NotReferenceVideo,
    /// Vidéo secondaire d'un programme dont l'image n'a pas d'image de même PTS du flux, sans
    /// ambiguïté, dans la vidéo de référence du programme.
    #[error("pas d'image de même instant dans la vidéo de référence du programme")]
    NoReferenceFrame,
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Image publiée : rang de décodage, T et D.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Frame {
    decode_idx: u32,
    time: i64,
    duration: i64,
}

fn frame_of(v: &VideoIndex, pres: u32) -> Option<Frame> {
    let pts = |p: u32| v.decode_idx_of(p).and_then(|d| v.entry(d)).map(|e| e.pts);
    let decode_idx = v.decode_idx_of(pres)?;
    let time = v.entry(decode_idx)?.pts;
    let duration = pres
        .checked_add(1)
        .and_then(pts)
        .map(|next| next.saturating_sub(time))
        .or_else(|| {
            pres.checked_sub(1)
                .and_then(pts)
                .map(|prev| time.saturating_sub(prev))
        })
        .unwrap_or(DEFAULT_DURATION);
    Some(Frame {
        decode_idx,
        time,
        duration,
    })
}

/// Position dans `segs` du segment de l'image de rang de décodage `d`.
fn segment_index(segs: &[Segment], d: u32) -> Option<usize> {
    segs.partition_point(|s| s.first_decode_idx <= d)
        .checked_sub(1)
}

/// C19 : près d'un changement de segment réellement présent, du côté où il existe.
fn near_change(segs: &[Segment], i: usize, t: i64) -> bool {
    let s = &segs[i];
    (i > 0 && t.saturating_sub(s.lo) < MARGIN_TICKS)
        || (i + 1 < segs.len() && s.hi.saturating_sub(t) < MARGIN_TICKS)
}

/// Ce que le statut d'une piste prend en compte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Facts {
    complete: bool,
    horizon: Option<i64>,
    /// T + D.
    end: i64,
    /// Image près d'un changement de segment (C19).
    near: bool,
    /// `unaligned_count(pid, s−1..=s+1)` (calculé seulement près d'un changement).
    unaligned_near: u32,
    /// Unités sans instant ou non alignées qui peuvent tomber dans l'image.
    untimed: Untimed,
}

/// Statut d'une piste (voir le module).
fn status(f: &Facts) -> AlignStatus {
    let reached = f
        .horizon
        .is_some_and(|h| h >= f.end.saturating_add(MAX_UNIT_TICKS));
    if (!f.complete && !reached) || f.untimed.unplaced > 0 {
        AlignStatus::Partial
    } else if f.near && f.unaligned_near > 0 {
        AlignStatus::NearDiscontinuity {
            unaligned: f.unaligned_near,
        }
    } else if f.untimed.unaligned > 0 {
        AlignStatus::NearDiscontinuity {
            unaligned: f.untimed.unaligned,
        }
    } else {
        AlignStatus::Complete
    }
}

impl TsIndex {
    /// Unités de chaque autre piste du programme de la vidéo `video_pid` rattachées à son image
    /// de rang de présentation `pres_idx`, avec leur statut (règle dans le module `align`).
    /// Une vidéo qui n'est pas la vidéo de référence de son programme reçoit l'alignement de
    /// l'image de même PTS du flux de la vidéo de référence, proche dans le fichier (compromis
    /// M7, règle dans le module).
    ///
    /// # Errors
    /// `UnknownVideo` (PID qui n'est pas une vidéo indexée), `NotPublished`, `NotReferenceVideo`
    /// (vidéo d'aucun programme), `NoReferenceFrame` (vidéo secondaire sans image de même PTS
    /// dans la vidéo de référence), `Store` (lecture en base).
    pub fn aligned(&self, video_pid: u16, pres_idx: u32) -> Result<Alignment, AlignError> {
        let frame = self
            .with_video(video_pid, |v| frame_of(v, pres_idx))
            .ok_or(AlignError::UnknownVideo)?
            .ok_or(AlignError::NotPublished)?;
        if let Some(program) = self.reference_program(video_pid) {
            return self.aligned_in(program, video_pid, pres_idx, frame);
        }
        // Vidéo secondaire : image de même PTS du flux de la vidéo de référence du programme, dans
        // la borne de multiplexage ; `captions` est lu dans l'image de la vidéo choisie.
        let program = self
            .program_of_video(video_pid)
            .ok_or(AlignError::NotReferenceVideo)?;
        let reference = self
            .reference_video(program)
            .ok_or(AlignError::NotReferenceVideo)?;
        let au = self
            .au(video_pid, frame.decode_idx)?
            .ok_or(AlignError::NotPublished)?;
        // Avancement lu avant l'index de la vidéo de référence : complet, ce qui manque à
        // celle-ci n'arrivera plus.
        let complete = self.progress().complete;
        // Une image sans PTS n'a pas d'instant à comparer : jamais de jumelle.
        if au.pts_estimated {
            return Err(AlignError::NoReferenceFrame);
        }
        let undecided = if complete {
            AlignError::NoReferenceFrame
        } else {
            AlignError::NotPublished
        };
        let Some(limit) = self.mux_skew_bytes(reference)? else {
            return Err(undecided);
        };
        let o = au.pes_packet;
        // Pendant l'indexation, R doit être publiée au-delà de la borne : sinon la vraie jumelle
        // peut encore venir, et une autre image déjà publiée dans la borne serait prise à tort.
        if !complete {
            let last = self
                .with_video(reference, |v| v.published().checked_sub(1))
                .flatten();
            let reached = match last {
                Some(d) => self
                    .au(reference, d)?
                    .is_some_and(|a| a.pes_packet >= o.saturating_add(limit)),
                None => false,
            };
            if !reached {
                return Err(AlignError::NotPublished);
            }
        }
        let ref_segs = self.segments(reference);
        let raw33 = u64::try_from(au.pts_raw.rem_euclid(1 << 33)).unwrap_or(0);
        // Segments de R qui peuvent porter une image à moins de `limit` octets de l'image de V2
        // (les numéros de segment sont propres à chaque PID).
        let first = ref_segs
            .partition_point(|s| s.start_offset <= o.saturating_sub(limit))
            .saturating_sub(1);
        let end = ref_segs.partition_point(|s| s.start_offset <= o.saturating_add(limit));
        let mut found: Vec<(u32, Frame)> = Vec::new();
        let mut estimated = false;
        for s in ref_segs.get(first..end).unwrap_or_default() {
            let t = s.anchor.saturating_add(wrap_diff(raw33, s.anchor_raw33));
            let hit = self
                .with_video(reference, |v| {
                    let pres = v.pres_idx_of_pts(t, s.seg)?;
                    Some((pres, frame_of(v, pres)?))
                })
                .flatten();
            let Some((pres, f)) = hit else { continue };
            let Some(ref_au) = self.au(reference, f.decode_idx)? else {
                continue;
            };
            // PTS du flux de l'image trouvée : un PTS d'index relevé (R20) n'est pas l'instant
            // de l'image de V2 ; hors de la borne de multiplexage, c'est un autre moment.
            if ref_au.pts_raw.rem_euclid(1 << 33) != au.pts_raw.rem_euclid(1 << 33)
                || ref_au.pes_packet.abs_diff(o) > limit
            {
                continue;
            }
            estimated |= ref_au.pts_estimated;
            found.push((pres, f));
        }
        let (ref_pres, ref_frame) = match found.as_slice() {
            // Aucune jumelle dans la borne : pendant l'indexation, elle peut encore venir.
            [] => return Err(undecided),
            [one] if !estimated => *one,
            // Deux jumelles (ambigu) ou un PTS estimé : refus.
            _ => return Err(AlignError::NoReferenceFrame),
        };
        let mut al = self.aligned_in(program, reference, ref_pres, ref_frame)?;
        al.video_pid = video_pid;
        al.pres_idx = pres_idx;
        al.captions = au.captions;
        Ok(al)
    }

    /// Borne de multiplexage ([`MUX_SKEW_LIMIT_S`]) en octets, au débit moyen de la vidéo
    /// `video` publiée : écart d'offset entre sa 1re et sa dernière image en décodage, rapporté
    /// à sa durée. La durée est l'écart de PTS d'index entre sa 1re et sa dernière image en
    /// présentation, porté au moins à (images − 1) × [`MIN_FRAME_TICKS`] : des PTS bloqués,
    /// relevés de 1 par R20, ne la réduisent pas, donc ne gonflent pas la borne (sens
    /// dangereux). `None` tant que ce débit n'est pas connu : moins de deux images, octets nuls
    /// ou moins d'1 s de PTS publiée (début d'indexation, débit encore incertain).
    ///
    /// Limite : le débit est celui de la partie du fichier couverte par R ; si R manque sur une
    /// partie du fichier (vidéo qui s'arrête, qui démarre tard), le débit de cette partie n'est
    /// pas mesuré et la borne peut s'en écarter.
    fn mux_skew_bytes(&self, video: u16) -> Result<Option<u64>, AlignError> {
        let span = self
            .with_video(video, |v| {
                let n = v.published();
                let first = v.decode_idx_of(0).and_then(|d| v.entry(d))?.pts;
                Some((n, v.last_pts()?.saturating_sub(first)))
            })
            .flatten();
        let Some((n, span)) = span.filter(|&(n, t)| n >= 2 && t >= 90_000) else {
            return Ok(None);
        };
        let (Some(a), Some(b)) = (self.au(video, 0)?, self.au(video, n - 1)?) else {
            return Ok(None);
        };
        let bytes = a.pes_packet.abs_diff(b.pes_packet);
        if bytes == 0 {
            return Ok(None);
        }
        let floor = u128::from(n - 1) * u128::from(MIN_FRAME_TICKS);
        let ticks = u128::from(span.unsigned_abs()).max(floor);
        let limit = u128::from(bytes) * u128::from(MUX_SKEW_LIMIT_S) * 90_000 / ticks;
        Ok(Some(u64::try_from(limit).unwrap_or(u64::MAX)))
    }

    /// Alignement de l'image `frame` (rang de présentation `pres_idx`) de la vidéo de référence
    /// `video_pid` du programme `program`.
    fn aligned_in(
        &self,
        program: u16,
        video_pid: u16,
        pres_idx: u32,
        frame: Frame,
    ) -> Result<Alignment, AlignError> {
        // Avancement, puis horizon, puis unités (voir le module).
        let complete = self.progress().complete;
        let store = self.store();
        let segs = self.segments(video_pid);
        let i = segment_index(&segs, frame.decode_idx).ok_or(AlignError::NotPublished)?;
        let seg = segs[i].seg;
        let near = near_change(&segs, i, frame.time);
        let (t, end) = (frame.time, frame.time.saturating_add(frame.duration));
        let captions = self
            .au(video_pid, frame.decode_idx)?
            .is_some_and(|a| a.captions);
        let mut tracks = Vec::new();
        for row in self.tracks()?.into_iter().filter(|r| r.program == program) {
            let horizon = store.unit_horizon(row.pid).map(|h| h.time);
            let rule = row.kind.rule(row.unit);
            let in_seg = |u: &Unit| u.seg == Some(seg);
            let (units, from, to) = match rule {
                AlignRule::Overlap => {
                    let mut v = store.units_overlapping(row.pid, t, end)?;
                    v.retain(in_seg);
                    (v, t, end)
                }
                AlignRule::StartsIn => {
                    let mut v = store.units_starting_in(row.pid, t, end)?;
                    v.retain(in_seg);
                    (v, t, end)
                }
                AlignRule::LastAtOrBefore => {
                    let last = store.last_unit_at_or_before(row.pid, seg, t)?;
                    let from = last
                        .as_ref()
                        .and_then(|u| u.time)
                        .map_or(i64::MIN, |x| x.saturating_add(1));
                    (last.into_iter().collect(), from, t.saturating_add(1))
                }
            };
            let untimed = store.untimed_between(row.pid, from, to)?;
            // Transitoire (M8-0, Tâches 6 à 8) : les unités sont datées dans le repère de leur
            // piste et plus jamais « non alignées » ; l'ambiguïté près d'une jonction sera
            // calculée à la requête (Tâche 8).
            let unaligned_near = 0;
            let facts = Facts {
                complete,
                horizon,
                end,
                near,
                unaligned_near,
                untimed,
            };
            tracks.push(track_units(&row, rule, status(&facts), units, untimed));
        }
        Ok(Alignment {
            video_pid,
            pres_idx,
            order: PtsOrder::Presentation,
            time: t,
            duration: frame.duration,
            captions,
            tracks,
        })
    }
}

fn track_units(
    row: &TrackRow,
    rule: AlignRule,
    status: AlignStatus,
    units: Vec<Unit>,
    untimed: Untimed,
) -> TrackUnits {
    TrackUnits {
        pid: row.pid,
        kind: row.kind,
        rule,
        status,
        units,
        unplaced: untimed.unplaced,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(seg: u32, first_decode_idx: u32, lo: i64, hi: i64) -> Segment {
        Segment {
            seg,
            first_decode_idx,
            start_offset: 0,
            anchor_raw33: 0,
            anchor: lo,
            lo,
            hi,
            last_offset: u64::MAX,
        }
    }

    fn facts() -> Facts {
        Facts {
            complete: false,
            horizon: Some(1_000_000),
            end: 500_000,
            near: false,
            unaligned_near: 0,
            untimed: Untimed::default(),
        }
    }

    #[test]
    fn horizon_bound_with_its_neighbour() {
        // Horizon exactement à T + D + MAX_UNIT_TICKS : atteint ; un tick dessous : partiel.
        let f = Facts {
            horizon: Some(500_000 + MAX_UNIT_TICKS),
            ..facts()
        };
        assert_eq!(status(&f), AlignStatus::Complete);
        let f = Facts {
            horizon: Some(500_000 + MAX_UNIT_TICKS - 1),
            ..facts()
        };
        assert_eq!(status(&f), AlignStatus::Partial);
        // Sans horizon : partiel, sauf indexation complète.
        let f = Facts {
            horizon: None,
            ..facts()
        };
        assert_eq!(status(&f), AlignStatus::Partial);
        let f = Facts {
            complete: true,
            horizon: None,
            ..facts()
        };
        assert_eq!(status(&f), AlignStatus::Complete);
        // Fin d'image proche de i64::MAX : pas de débordement.
        let f = Facts {
            end: i64::MAX,
            horizon: Some(i64::MAX),
            ..facts()
        };
        assert_eq!(status(&f), AlignStatus::Complete);
    }

    #[test]
    fn unplaced_units_are_never_complete() {
        // C20 : une unité sans instant possible rend `Partial`, même index complet et près d'une
        // discontinuité ; zéro : rien ne change.
        let f = Facts {
            complete: true,
            near: true,
            unaligned_near: 3,
            untimed: Untimed {
                unplaced: 1,
                unaligned: 2,
            },
            ..facts()
        };
        assert_eq!(status(&f), AlignStatus::Partial);
        let f = Facts {
            untimed: Untimed {
                unplaced: 0,
                unaligned: 0,
            },
            complete: true,
            ..facts()
        };
        assert_eq!(status(&f), AlignStatus::Complete);
    }

    #[test]
    fn unaligned_units_make_a_near_discontinuity() {
        let near = Facts {
            complete: true,
            near: true,
            unaligned_near: 3,
            ..facts()
        };
        assert_eq!(
            status(&near),
            AlignStatus::NearDiscontinuity { unaligned: 3 }
        );
        // Près d'un changement sans unité non alignée : complet.
        let f = Facts {
            unaligned_near: 0,
            ..near
        };
        assert_eq!(status(&f), AlignStatus::Complete);
        // Loin d'un changement, mais une unité non alignée peut tomber dans l'image.
        let f = Facts {
            near: false,
            unaligned_near: 0,
            untimed: Untimed {
                unplaced: 0,
                unaligned: 1,
            },
            ..near
        };
        assert_eq!(status(&f), AlignStatus::NearDiscontinuity { unaligned: 1 });
    }

    #[test]
    fn near_change_bounds_with_their_neighbour() {
        // C19 : seul le côté où un segment voisin existe compte.
        let segs = [seg(0, 0, 90_000, 450_000), seg(1, 100, 453_600, 813_600)];
        // Segment 0 : pas de précédent ; suivant : hi − T < MARGIN_TICKS.
        assert!(!near_change(&segs, 0, 90_000));
        assert!(!near_change(&segs, 0, 450_000 - MARGIN_TICKS));
        assert!(near_change(&segs, 0, 450_000 - MARGIN_TICKS + 1));
        // Segment 1 : pas de suivant ; précédent : T − lo < MARGIN_TICKS.
        assert!(near_change(&segs, 1, 453_600 + MARGIN_TICKS - 1));
        assert!(!near_change(&segs, 1, 453_600 + MARGIN_TICKS));
        assert!(!near_change(&segs, 1, 813_600));
        // Un seul segment : jamais près d'un changement (début et fin du fichier).
        assert!(!near_change(&segs[..1], 0, 450_000));
        // Instants extrêmes : saturés.
        assert!(near_change(&segs, 1, i64::MIN));
        assert!(near_change(&segs, 0, i64::MAX));
    }

    #[test]
    fn segment_of_a_frame_and_neighbours() {
        let segs = [seg(0, 0, 0, 10), seg(1, 100, 20, 30), seg(2, 250, 40, 50)];
        assert_eq!(segment_index(&segs, 0), Some(0));
        assert_eq!(segment_index(&segs, 99), Some(0));
        assert_eq!(segment_index(&segs, 100), Some(1));
        assert_eq!(segment_index(&segs, 249), Some(1));
        assert_eq!(segment_index(&segs, 250), Some(2));
        assert_eq!(segment_index(&segs, u32::MAX), Some(2));
        assert_eq!(segment_index(&segs[1..], 99), None);
        assert_eq!(segment_index(&[], 0), None);
    }
}
