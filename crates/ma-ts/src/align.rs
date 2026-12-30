//! Alignement des unités des autres pistes sur une image (spec M2b §3.2, §5, §10.5 ; spec M8-0
//! §6 ; DATA.ALIGN.01) : « une image et tout ce qui l'accompagne ».
//!
//! # Règle
//!
//! Chaque vidéo d'un programme est alignée **dans son propre repère** : aucune vidéo de
//! référence, aucune image jumelle (le compromis de M7 a disparu). Pour l'image de rang de
//! présentation N de la vidéo V :
//!
//! - **T** = PTS de l'index de l'image ; **D** = PTS de l'index de l'image N + 1 − T si elle est
//!   publiée, sinon T − PTS de l'image N − 1, sinon 3600 ; **s** = segment de V de l'image (le
//!   dernier dont la 1re image en décodage précède ou est l'image) ; **o** = position du paquet
//!   où l'image commence ;
//! - **programme** : celui de V **à la position o** (SEG.DISC.02) : le programme dont la PMT en
//!   vigueur à o déclare V, sinon le 1er qui l'a déclarée ; sans changement de PMT, c'est
//!   `TsIndex::program_of_video` (1er programme qui la déclare). Une vidéo indexée qu'aucun
//!   programme n'a déclarée : `AlignError::NotReferenceVideo` ;
//! - **pistes** : celles du programme de V (`TrackRow::program`, 1er programme qui déclare le
//!   PID : un PID partagé par deux programmes n'est aligné que dans le premier), par PID
//!   croissant ; jamais de partage entre programmes. Sont écartées les pistes **retirées** à
//!   o : absentes de la PMT en vigueur alors qu'une PMT antérieure les déclarait (jonction avec
//!   changement de PID, SEG.DISC.02). Une piste déclarée seulement plus tard reste candidate :
//!   la position la départage (une piste qui apparaît en cours de fichier n'a rien avant).
//!   Limite (sans déclaration comme avec) : une piste retirée par la PMT garde ses unités
//!   multiplexées juste avant le changement, dans l'écart de multiplexage ; une image d'après le
//!   changement ne les rend pas (piste écartée), une image d'avant les rend. Le changement de
//!   PMT n'étant pas un instant de présentation, quelques unités de bord peuvent manquer d'un
//!   côté ; jamais une unité d'une autre base de temps n'est rendue ;
//! - **écart de multiplexage** : [`MUX_SKEW_LIMIT_S`] (2 s) au débit TS médian du fichier
//!   d'après les PCR (`TsIndex::ts_rate_bps`, [`crate::ArrivalClock`]), le même pour toutes les
//!   vidéos ; tant que ce débit n'est pas connu (avant le 2e intervalle de PCR valide), toute
//!   piste est `Partial` ; un index complet sans débit (fichier sans PCR) ne borne pas la
//!   position : tous les segments de la piste sont candidats et seul le temps les départage ;
//! - pour chaque piste P (table de correspondance, `segmap`) :
//!   1. **candidats en position** : les segments k de P dont
//!      `[first_offset − écart, end_offset + écart]` contient o (segment ouvert : sans fin),
//!      chacun avec son décalage `delta` (`t_piste = t_vidéo + delta`) ;
//!   2. **départage par le temps**, s'il y en a plusieurs : seuls restent ceux dont la fenêtre
//!      traduite `[T + delta, T + D + delta)` recoupe `[lo − 2 s, hi + 2 s]` (s'il n'en reste
//!      aucun, tous restent). Un seul candidat en position est gardé sans ce départage : une
//!      piste clairsemée garde sa dernière unité (`LastAtOrBefore`) loin de son `hi` ;
//!   3. **aucun candidat** : la piste n'a rien pour cette image ;
//!   4. **un candidat k**, dont l'étendue est du même côté que o de toute rupture de PCR du
//!      programme (début d'une époque) : rendu par le cœur commun ([`ma_align::align`] :
//!      requêtes par règle sur `(pid, seg = k, time)`, fenêtre traduite) ;
//!   5. **plusieurs candidats** (près d'une jonction : fichiers mis bout à bout, PTS qui se
//!      recouvrent), ou un seul retenu grâce à l'écart **de l'autre côté d'une rupture de PCR**
//!      (son repère n'est peut-être pas celui de l'image : boucle courte dont les mêmes PTS
//!      reviennent, débit médian qui fait couvrir à l'écart toute une copie) : aucune unité
//!      n'est rendue ; celles de chaque candidat qui tombent dans sa fenêtre traduite (règle 4)
//!      sont comptées **non alignées** par le cœur, jamais rattachées au hasard (spec §6.2).
//!      *Choix du constructeur (Tâche 8)* : le brief rendait les unités du
//!      candidat qui contient o sans écart ; une image de la nouvelle copie dont les paquets
//!      précèdent la rupture de PCR (vidéo multiplexée avant le paquet qui porte le PCR) tombe
//!      dans le segment de l'ancienne copie et en recevrait les unités : c'est l'erreur que la
//!      spec interdit. Un départage par la position des unités (à moins de l'écart de l'image)
//!      échoue aussi : l'écart, 2 s au débit médian du fichier, peut couvrir toute une copie
//!      courte quand le débit varie d'une portion à l'autre ;
//!   - `LastAtOrBefore` ne rend ni ne compte jamais une unité dont le paquet de début est
//!     après o + écart (borne de position donnée au cœur, `Picked::position`) : elle n'est pas
//!     encore arrivée quand l'image l'est (un segment de piste clairsemée peut couvrir deux
//!     copies sans rupture de PCR ni recul de PTS d'1 s : la dernière unité d'instant ≤ T y
//!     est alors celle de la copie suivante) ;
//! - **piste couverte** (`Picked::covered`, statut 1 du cœur hors index complet) : débit médian
//!   connu, position de l'horizon validé de la piste (`Store::unit_horizon`) `> o + écart`
//!   (l'ensemble des candidats est alors connu), pour chaque candidat k, (segment, instant) de
//!   l'horizon au moins `(k, T + D + delta + MAX_UNIT_TICKS)`, et chaque candidat en position
//!   écarté par le temps **par le haut** (fenêtre traduite au-delà de `hi + 2 s`) refermé :
//!   horizon dans un segment suivant (encore ouvert, son `hi` peut monter et le faire entrer
//!   dans la fenêtre : une image d'une copie, près de la jonction, deviendrait ambiguë quand la
//!   copie suivante atteint ses PTS bruts ; revue finale de M8-0, I1) ;
//! - **borne en position** des unités sans instant comptées (`Picked::position`) :
//!   `[o − écart, o + écart]` ;
//! - **valeurs rendues, statuts, fenêtre des unités sans instant** : ceux du cœur commun
//!   ([`ma_align`], module `core`), avec **s** = segment de V de l'image ;
//! - `captions` = `AuInfo::captions` de l'image de V.
//!
//! # Limites
//!
//! Prudence large des pistes clairsemées : voir le cœur commun ([`ma_align`]).
//!
//! Le débit médian peut évoluer pendant l'indexation : l'écart change, ce qui ne change le
//! résultat que près d'une jonction.
//!
//! Une jonction **sans rupture de PCR** ne se voit que par un recul de PTS d'au moins 1 s des
//! pistes à instants PTS (`tracks.rs`) : les pistes datées par leur arrivée (sections, PES sans
//! PTS) n'y ouvrent aucun segment, leurs unités des deux côtés partagent un segment et un repère
//! (l'horloge d'arrivée continue), et la règle 5 ne peut pas les signaler ; seules la borne de
//! position de `LastAtOrBefore` et la fenêtre en temps de l'image les départagent. Même chose
//! pour un saut de PTS en avant (limite de `tracks.rs` : les unités de la nouvelle base lues
//! avant le 1er PCR de leur époque restent dans le segment précédent). En particulier, une
//! portion copiée **sans aucun PCR** (vidéo retirée avec le PID qui portait le PCR) n'ouvre
//! aucune époque : elle ne se distingue pas d'une suite du flux, et ses sections arrivées
//! pendant une image de la portion précédente lui sont rendues.
//!
//! # Lectures
//!
//! L'avancement (`complete`) est lu avant le débit, le débit avant l'horizon de chaque piste ;
//! le cœur lit ensuite, par piste, l'horizon avant ses segments ([`ma_align::FactsCache`] :
//! relus une fois par publication qui en écrit), et les segments avant les unités. Les ruptures
//! de PCR du programme ne sont lues que si un candidat unique doit être vérifié. Les pistes
//! viennent de la mémoire (C18) : une piste annoncée avant toute validation est rendue, vide et
//! `Partial`.

use std::cell::OnceCell;

use ma_align::{Candidate, FrameSpan, Picked, SegmentPicker, TrackFacts};
use ma_core::{Alignment, FrameEntry, Integrity, PtsOrder, StampSource, TrackHorizon};
use ma_store::{MAX_UNIT_TICKS, StoreError, TrackRow};

use crate::index::{Segment, TsIndex, VideoIndex};
use crate::segmap::{TsCandidate, candidates, in_position_order, skew_bytes};
use crate::tracks::ts_pid;

/// Écart de multiplexage entre une image et les unités qui l'accompagnent, en secondes de
/// paquets au débit TS médian : le T-STD MPEG-2 borne à 1 s le séjour d'une unité en tampon,
/// × 2 de marge (spec M8-0 §6.3).
pub const MUX_SKEW_LIMIT_S: u64 = 2;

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
    /// Vidéo indexée qu'aucun programme ne déclare (plus). Depuis M8-0, jamais rendu pour une
    /// vidéo d'un programme : chacune est alignée dans son propre repère.
    #[error("vidéo qu'aucun programme ne déclare")]
    NotReferenceVideo,
    /// Compromis de M7 (image jumelle dans la vidéo de référence), retiré en M8-0 : plus
    /// jamais rendu par [`TsIndex::aligned`] ; gardé pour le contrat.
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

/// Voisines au PTS inconnu sautées au plus de chaque côté d'une image pour en trouver la durée.
const MAX_SKIPPED: usize = 64;

/// Entrée de rang de présentation `pres`.
fn entry_at(v: &VideoIndex, pres: u32) -> Option<FrameEntry> {
    v.decode_idx_of(pres).and_then(|d| v.entry(d))
}

/// Position dans `segs` du segment de l'image de rang de décodage `d`.
fn segment_index(segs: &[Segment], d: u32) -> Option<usize> {
    segs.partition_point(|s| s.first_decode_idx <= d)
        .checked_sub(1)
}

/// Candidats retenus pour une image : en position, puis départagés par le temps s'il y en a
/// plusieurs (règles 1 et 2 du module) ; et les candidats écartés **par le haut** (fenêtre
/// traduite au-delà de `hi + 2 s`) : tant que l'un d'eux est encore ouvert, son `hi` peut monter
/// et le faire entrer dans la fenêtre, l'exclusion n'est pas définitive (voir [`covered`]). Une
/// exclusion par le bas (fenêtre sous `lo − 2 s`) l'est : `lo` ne bouge plus qu'à la marge près.
fn retained(pos: Vec<Candidate>, from: i64, to: i64) -> (Vec<Candidate>, Vec<Candidate>) {
    if pos.len() <= 1 {
        return (pos, Vec::new());
    }
    let (timed, out): (Vec<Candidate>, Vec<Candidate>) =
        pos.iter().copied().partition(|c| c.in_time(from, to));
    if timed.is_empty() {
        // Tous gardés : aucun n'est écarté.
        return (pos, Vec::new());
    }
    let above = out.into_iter().filter(|c| !c.below(to)).collect();
    (timed, above)
}

/// La piste est couverte par son horizon `h` pour l'image de position `o` (règle de statut 1,
/// hors index complet) : position dépassée (une unité ou un segment peut commencer à
/// `o + écart` même : il n'est pas encore écrit), chaque candidat retenu couvert en (segment,
/// instant) jusqu'à la fin de la fenêtre traduite plus `MAX_UNIT_TICKS`, et chaque candidat
/// écarté par le haut (`above`, voir [`retained`]) refermé : horizon dans un segment suivant.
/// `skew` : `None` si le débit médian n'est pas connu.
fn covered(
    h: Option<TrackHorizon>,
    skew: Option<u64>,
    o: u64,
    end: i64,
    (chosen, above): (&[Candidate], &[Candidate]),
) -> bool {
    let (Some(h), Some(skew)) = (h, skew) else {
        return false;
    };
    h.offset > o.saturating_add(skew)
        && chosen.iter().all(|c| {
            let k = c.track_seg.seg;
            let e = end.saturating_add(c.delta).saturating_add(MAX_UNIT_TICKS);
            h.seg > k || (h.seg == k && h.time >= e)
        })
        && above.iter().all(|c| h.seg > c.track_seg.seg)
}

/// Choix TS des segments d'une piste pour une image de la vidéo V (règles 1 à 3 et 5 du
/// module) : candidats en position, départage par le temps, couverture par l'horizon, rupture
/// de PCR.
struct TsPicker<'a> {
    index: &'a TsIndex,
    /// Programme de V à la position de l'image.
    program: u16,
    /// Segment de V de l'image.
    vseg: Segment,
    /// Écart de multiplexage ; `None` : débit médian inconnu.
    skew: Option<u64>,
    /// Ruptures de PCR du programme (début de chaque époque après la 1re), lues seulement si un
    /// candidat unique doit être vérifié.
    breaks: OnceCell<Vec<u64>>,
}

impl SegmentPicker for TsPicker<'_> {
    fn pick(
        &self,
        track: &TrackRow,
        facts: &TrackFacts,
        horizon: Option<TrackHorizon>,
        frame: &FrameSpan,
    ) -> Picked {
        debug_assert!(
            in_position_order(&facts.segs),
            "segments de la piste {:#x} non croissants en position : {:?}",
            track.pid,
            facts.segs
        );
        let o = frame.offset;
        let (t, end) = (frame.time, frame.time.saturating_add(frame.duration));
        let skew_or_all = self.skew.unwrap_or(u64::MAX);
        let pos = candidates(&self.vseg, o, &facts.segs, skew_or_all);
        let (chosen, above) = retained(pos, t, end);
        let covered = covered(horizon, self.skew, o, end, (&chosen, &above));
        // Règle 5 : un candidat unique de l'autre côté d'une rupture de PCR (plusieurs : le cœur
        // les compte toujours non alignés).
        let ambiguous = match chosen.as_slice() {
            [c] => c.across_epoch(
                o,
                self.breaks
                    .get_or_init(|| self.index.pcr_breaks(self.program)),
            ),
            _ => false,
        };
        Picked {
            candidates: chosen,
            ambiguous,
            covered,
            position: Some((o.saturating_sub(skew_or_all), o.saturating_add(skew_or_all))),
        }
    }
}

impl TsIndex {
    /// Image de rang de présentation `pres` ; sa durée va jusqu'à la suivante, à défaut depuis la
    /// précédente. Une voisine au PTS inconnu ne porte qu'une clé interne : elle est sautée.
    fn span_of(&self, video: u16, pres: u32) -> Result<Frame, AlignError> {
        let entry = |p: u32| {
            self.with_video(video, |v| entry_at(v, p))
                .ok_or(AlignError::UnknownVideo)
        };
        let own = entry(pres)?.ok_or(AlignError::NotPublished)?;
        let dated = |ranks: &mut dyn Iterator<Item = u32>| -> Result<Option<i64>, AlignError> {
            for p in ranks.take(MAX_SKIPPED) {
                let Some(e) = entry(p)? else {
                    return Ok(None);
                };
                let unknown = e.start_lost
                    && self
                        .au(video, e.decode_idx)?
                        .is_some_and(|au| au.pts_source == StampSource::Unknown);
                if !unknown {
                    return Ok(Some(e.pts));
                }
            }
            Ok(None)
        };
        let next = dated(&mut (pres.saturating_add(1)..=u32::MAX))?;
        let duration = match next {
            Some(next) => next.saturating_sub(own.pts),
            None => dated(&mut (0..pres).rev())?
                .map_or(DEFAULT_DURATION, |prev| own.pts.saturating_sub(prev)),
        };
        Ok(Frame {
            decode_idx: own.decode_idx,
            time: own.pts,
            duration,
        })
    }

    /// Unités de chaque autre piste du programme de la vidéo `video_pid` rattachées à son image
    /// de rang de présentation `pres_idx`, dans le repère de cette vidéo, avec leur statut
    /// (règle dans le module `align`). Toute vidéo d'un programme est alignée dans son propre
    /// repère, sans vidéo de référence.
    ///
    /// # Errors
    /// `UnknownVideo` (PID qui n'est pas une vidéo indexée), `NotPublished`, `NotReferenceVideo`
    /// (vidéo indexée qu'aucun programme ne déclare), `Store` (lecture en base). Jamais
    /// `NoReferenceFrame` (compromis de M7, retiré).
    pub fn aligned(&self, video_pid: u16, pres_idx: u32) -> Result<Alignment, AlignError> {
        let frame = self.span_of(video_pid, pres_idx)?;
        // Avancement, débit, puis par piste horizon, segments et unités (voir le module).
        let complete = self.progress().complete;
        let skew = self.ts_rate_bps().map(skew_bytes);
        let segs = self.segments(video_pid);
        let vseg = segs[segment_index(&segs, frame.decode_idx).ok_or(AlignError::NotPublished)?];
        let au = self
            .au(video_pid, frame.decode_idx)?
            .ok_or(AlignError::NotPublished)?;
        let o = au.start.packet_offset;
        // Programme et pistes selon la position de l'image (SEG.DISC.02).
        let rows = self.tracks()?;
        let pids: Vec<u16> = rows.iter().map(|r| ts_pid(r.pid)).collect();
        let (program, retired) = self
            .program_at(video_pid, o, &pids)
            .ok_or(AlignError::NotReferenceVideo)?;
        let tracks: Vec<TrackRow> = rows
            .into_iter()
            .filter(|r| r.program == program && !retired.contains(&ts_pid(r.pid)))
            .collect();
        let span = FrameSpan {
            video: u32::from(video_pid),
            pres_idx,
            order: PtsOrder::Presentation,
            time: frame.time,
            duration: frame.duration,
            seg: vseg.seg,
            offset: o,
            captions: au.captions,
            start_lost: match au.integrity {
                Integrity::StartLost(l) if au.pts_source != StampSource::Read => Some(l.why),
                _ => None,
            },
        };
        let picker = TsPicker {
            index: self,
            program,
            vseg,
            skew,
            breaks: OnceCell::new(),
        };
        Ok(ma_align::align(
            self.store(),
            &span,
            &tracks,
            &picker,
            &self.facts_cache,
            complete,
        )?)
    }
}

#[cfg(test)]
mod tests {
    use ma_core::TrackSegment;

    use super::*;

    fn seg(seg: u32, first_decode_idx: u32, lo: i64, hi: i64) -> Segment {
        Segment {
            seg,
            first_decode_idx,
            start_offset: u64::from(first_decode_idx) * 10_000,
            anchor_raw33: 0,
            anchor: lo,
            lo,
            hi,
            last_offset: u64::from(first_decode_idx) * 10_000 + 9_999,
        }
    }

    fn cand(seg: u32, delta: i64) -> Candidate {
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
            delta,
        }
    }

    fn h(seg: u32, time: i64, offset: u64) -> TrackHorizon {
        TrackHorizon { seg, time, offset }
    }

    #[ma_trace::covers("DATA.ALIGN.01")]
    #[test]
    fn horizon_bound_with_its_neighbour() {
        // Fin d'image 500 000, décalage 1 000 : couvert à 501 000 + MAX_UNIT_TICKS exactement.
        let c = [cand(2, 1_000)];
        let e = 501_000 + MAX_UNIT_TICKS;
        let skew = Some(5_000);
        assert!(covered(
            Some(h(2, e, 15_001)),
            skew,
            10_000,
            500_000,
            (&c, &[])
        ));
        assert!(!covered(
            Some(h(2, e - 1, 15_001)),
            skew,
            10_000,
            500_000,
            (&c, &[])
        ));
        // Horizon dans un segment postérieur : couvert, quel que soit l'instant ; antérieur : non.
        assert!(covered(
            Some(h(3, i64::MIN, 15_001)),
            skew,
            10_000,
            500_000,
            (&c, &[])
        ));
        assert!(!covered(
            Some(h(1, i64::MAX, 15_001)),
            skew,
            10_000,
            500_000,
            (&c, &[])
        ));
        // Position : o + écart dépassée ; à o + écart même, non (M1, revue finale : une unité ou
        // un segment peut y commencer, pas encore écrit).
        assert!(!covered(
            Some(h(2, e, 15_000)),
            skew,
            10_000,
            500_000,
            (&c, &[])
        ));
        // Sans candidat : la position seule (o + écart même : non).
        assert!(covered(
            Some(h(0, i64::MIN, 15_001)),
            skew,
            10_000,
            500_000,
            (&[], &[])
        ));
        assert!(!covered(
            Some(h(0, i64::MIN, 15_000)),
            skew,
            10_000,
            500_000,
            (&[], &[])
        ));
        // Sans horizon ou sans débit : jamais.
        assert!(!covered(None, skew, 10_000, 500_000, (&[], &[])));
        assert!(!covered(
            Some(h(9, i64::MAX, u64::MAX)),
            None,
            0,
            0,
            (&[], &[])
        ));
        // Deux candidats : les deux doivent être couverts.
        let two = [cand(2, 1_000), cand(3, -400_000)];
        assert!(!covered(
            Some(h(3, 0, 15_001)),
            skew,
            10_000,
            500_000,
            (&two, &[])
        ));
        assert!(covered(
            Some(h(3, 100_000 + MAX_UNIT_TICKS, 15_001)),
            skew,
            10_000,
            500_000,
            (&two, &[])
        ));
        // Candidat écarté par le haut (I1, revue finale) : tant que l'horizon est dans son
        // segment, encore ouvert (son `hi` peut monter), non couvert ; refermé, couvert.
        let above = [cand(3, 0)];
        assert!(!covered(
            Some(h(3, i64::MAX, 15_001)),
            skew,
            10_000,
            500_000,
            (&c, &above)
        ));
        assert!(covered(
            Some(h(4, i64::MIN, 15_001)),
            skew,
            10_000,
            500_000,
            (&c, &above)
        ));
        // Valeurs extrêmes : saturées, sans débordement (position saturée jamais dépassée).
        assert!(!covered(
            Some(h(2, i64::MAX, u64::MAX)),
            Some(u64::MAX),
            u64::MAX,
            i64::MAX,
            (&c, &[])
        ));
    }

    #[ma_trace::covers("DATA.ALIGN.01")]
    #[test]
    fn time_decides_only_between_several_candidates() {
        let none: Vec<Candidate> = Vec::new();
        // Un seul candidat : gardé même loin dans le temps (piste clairsemée).
        let far = cand(0, 10_000_000);
        assert_eq!(retained(vec![far], 0, 3600), (vec![far], none.clone()));
        // Deux : seul celui dont la fenêtre traduite tombe dans [lo − 2 s, hi + 2 s] reste ;
        // `far` est écarté par le haut (fenêtre au-delà de `hi + 2 s`) : rendu à part.
        let near = cand(1, 0);
        assert_eq!(retained(vec![far, near], 0, 3600), (vec![near], vec![far]));
        // Écarté par le bas : définitif, pas rendu.
        let low = cand(0, -10_000_000);
        assert_eq!(
            retained(vec![low, near], 0, 3600),
            (vec![near], none.clone())
        );
        // Aucun dans le temps : tous restent (ambiguïté comptée).
        let far2 = cand(1, -10_000_000);
        assert_eq!(
            retained(vec![far, far2], 0, 3600),
            (vec![far, far2], none.clone())
        );
        // Deux dans le temps : les deux restent.
        let near2 = cand(2, 1_000);
        assert_eq!(
            retained(vec![near, near2], 0, 3600),
            (vec![near, near2], none)
        );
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
