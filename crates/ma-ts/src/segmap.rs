//! Table de correspondance entre les segments d'une vidéo et ceux d'une piste de son programme
//! (spec M8-0 §6.2). Elle n'est pas stockée : [`candidates`] la calcule à la requête, à partir
//! des segments de la vidéo (index en mémoire) et de ceux de la piste
//! ([`ma_store::Store::track_segments`], gardés en cache par publication : [`SegCache`]).
//!
//! - **Décalage** entre les deux repères : les deux segments sont tirés de la même horloge de
//!   33 bits du programme ; pour un PTS brut `u`, `t_piste(u) − t_vidéo(u) = delta`, avec
//!   `delta = (k.anchor − v.anchor) + wrap_diff(v.anchor_raw33, k.anchor_raw33)` (à moins de
//!   2^32 ticks des ancres).
//! - **Recouvrement en position** : un segment k de la piste est candidat pour l'image de
//!   position `o` si `[first_offset − écart, end_offset + écart]` contient `o` (`end_offset`
//!   absent : segment ouvert, qui s'étend jusqu'à la position indexée courante puis jusqu'à la
//!   fin du fichier ; une image publiée ne la dépasse jamais, la borne est donc ouverte).
//! - **Écart de multiplexage** ([`skew_bytes`]) : [`MUX_SKEW_LIMIT_S`] secondes au débit TS
//!   médian du fichier.
//! - **Départage par le temps** ([`Candidate::in_time`]) : la fenêtre de l'image traduite dans
//!   le repère de k tombe dans `[lo − 2 s, hi + 2 s]`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use ma_core::TrackSegment;
use ma_store::{Store, StoreError, Untimed};

use crate::align::MUX_SKEW_LIMIT_S;
use crate::index::{Segment, wrap_diff};

/// Marge en temps du départage : 2 s (ticks de 90 kHz).
pub const TIME_SLACK_TICKS: i64 = 2 * 90_000;

/// Segment d'une piste candidat pour une image, et décalage entre les deux repères.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Candidate {
    pub track_seg: TrackSegment,
    /// `t_piste = t_vidéo + delta`
    pub delta: i64,
}

impl Candidate {
    /// Une rupture de PCR du programme (début d'une époque, `boundaries` croissants) sépare la
    /// position `o` de l'étendue du segment : candidat retenu grâce à l'écart seulement, de
    /// l'autre côté d'une rupture ; son repère n'est peut-être pas celui de l'image.
    #[must_use]
    pub fn across_epoch(&self, o: u64, boundaries: &[u64]) -> bool {
        let k = &self.track_seg;
        // Une rupture dans `(lo, hi]`.
        let between = |lo: u64, hi: u64| {
            let i = boundaries.partition_point(|&b| b <= lo);
            boundaries.get(i).is_some_and(|&b| b <= hi)
        };
        if o < k.first_offset {
            between(o, k.first_offset)
        } else {
            k.end_offset
                .is_some_and(|end| o >= end && between(end.saturating_sub(1), o))
        }
    }

    /// La fenêtre `[from, to)` (repère de la vidéo), traduite dans celui de la piste, recoupe
    /// `[lo − 2 s, hi + 2 s]`.
    #[must_use]
    pub fn in_time(&self, from: i64, to: i64) -> bool {
        let k = &self.track_seg;
        from.saturating_add(self.delta) <= k.hi.saturating_add(TIME_SLACK_TICKS)
            && to.saturating_add(self.delta) > k.lo.saturating_sub(TIME_SLACK_TICKS)
    }

    /// La fenêtre qui finit à `to` (repère de la vidéo), traduite dans celui de la piste, tombe
    /// sous `lo − 2 s` : écartée par le bas (définitif, `lo` ne bouge plus qu'à la marge près).
    #[must_use]
    pub fn below(&self, to: i64) -> bool {
        to.saturating_add(self.delta) <= self.track_seg.lo.saturating_sub(TIME_SLACK_TICKS)
    }
}

/// Décalage entre le repère du segment `video` et celui du segment `track` (voir le module).
#[must_use]
pub fn delta(video: &Segment, track: &TrackSegment) -> i64 {
    track
        .anchor
        .saturating_sub(video.anchor)
        .saturating_add(wrap_diff(video.anchor_raw33, track.anchor_raw33))
}

/// Segments de `track` (ceux d'une piste, par numéro croissant) dont l'étendue en position,
/// élargie de `skew_bytes` de chaque côté, contient `frame_offset` ; avec leur décalage depuis
/// le segment `video` de l'image.
#[must_use]
pub fn candidates(
    video: &Segment,
    frame_offset: u64,
    track: &[TrackSegment],
    skew_bytes: u64,
) -> Vec<Candidate> {
    // Segments par position croissante (début et fin) : ceux qui commencent au plus tard à
    // o + écart, en remontant tant que leur fin (plus l'écart) atteint o. Suppose les débuts et
    // les fins croissants avec le numéro ([`in_position_order`], vérifié à la lecture en
    // `SegCache`).
    let upto = track.partition_point(|k| k.first_offset.saturating_sub(skew_bytes) <= frame_offset);
    let mut out: Vec<Candidate> = track[..upto]
        .iter()
        .rev()
        .take_while(|k| {
            k.end_offset
                .is_none_or(|end| frame_offset <= end.saturating_add(skew_bytes))
        })
        .map(|k| Candidate {
            track_seg: *k,
            delta: delta(video, k),
        })
        .collect();
    out.reverse();
    out
}

/// Débuts et fins des segments croissants avec leur numéro, seul le dernier sans fin : vrai par
/// construction (fin = min(début du suivant, fin de l'époque), `tracks.rs`), supposé par
/// [`candidates`].
fn in_position_order(track: &[TrackSegment]) -> bool {
    track.windows(2).all(|w| {
        w[0].first_offset <= w[1].first_offset
            && w[0]
                .end_offset
                .is_some_and(|a| w[1].end_offset.is_none_or(|b| a <= b))
    })
}

/// Écart de multiplexage : [`MUX_SKEW_LIMIT_S`] secondes au débit TS médian `median_rate_bps`
/// (bits par seconde).
#[must_use]
pub fn skew_bytes(median_rate_bps: u64) -> u64 {
    median_rate_bps.saturating_mul(MUX_SKEW_LIMIT_S) / 8
}

/// Segments et décompte des unités sans `time` de chaque piste lus en base, gardés tant que la
/// génération des unités validées ([`Store::track_units_generation`]) ne change pas : une
/// lecture par piste et par publication qui en écrit, jamais à chaque requête.
#[derive(Debug, Default)]
pub(crate) struct SegCache {
    /// Génération lue et pistes lues depuis.
    inner: Mutex<(u64, ByPid)>,
}

/// Ce qu'une requête d'alignement lit d'une piste en dehors de ses unités.
#[derive(Debug, Clone)]
pub(crate) struct TrackFacts {
    /// Segments validés, par numéro croissant.
    pub segs: Arc<Vec<TrackSegment>>,
    /// Toutes les unités sans `time` de la piste (`untimed_between` inutile s'il n'y en a
    /// aucune, cas courant).
    pub untimed: Untimed,
}

/// Pistes lues, par PID.
type ByPid = HashMap<u16, TrackFacts>;

impl SegCache {
    /// Segments validés de la piste `pid` et son décompte d'unités sans `time`, au moins ceux de
    /// la génération lue à l'appel (à appeler **après** la lecture de l'horizon de la piste).
    pub(crate) fn get(&self, store: &Store, pid: u16) -> Result<TrackFacts, StoreError> {
        let g = store.track_units_generation();
        {
            let c = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            if c.0 == g
                && let Some(v) = c.1.get(&pid)
            {
                return Ok(v.clone());
            }
        }
        // Lu hors du verrou : les requêtes d'alignement ne s'attendent pas.
        let v = TrackFacts {
            segs: Arc::new(store.track_segments(pid)?),
            untimed: store.untimed_total(pid)?,
        };
        debug_assert!(
            in_position_order(&v.segs),
            "segments de la piste {pid:#x} non croissants en position : {:?}",
            v.segs
        );
        let mut c = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if g > c.0 {
            *c = (g, HashMap::new());
        }
        if c.0 == g {
            c.1.insert(pid, v.clone());
        }
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WRAP: u64 = 1 << 33;

    fn vseg(anchor_raw33: u64, anchor: i64) -> Segment {
        Segment {
            seg: 0,
            first_decode_idx: 0,
            start_offset: 0,
            anchor_raw33,
            anchor,
            lo: anchor,
            hi: anchor + 900_000,
            last_offset: 1_000_000,
        }
    }

    fn kseg(seg: u32, first: u64, end: Option<u64>, raw: u64, anchor: i64) -> TrackSegment {
        TrackSegment {
            pid: 0x101,
            seg,
            anchor_raw33: raw,
            anchor,
            lo: anchor,
            hi: anchor + 900_000,
            first_offset: first,
            end_offset: end,
        }
    }

    /// Instant d'un PTS brut dans un repère (ancre brute, ancre).
    fn time_in(raw: u64, anchor_raw33: u64, anchor: i64) -> i64 {
        anchor + wrap_diff(raw, anchor_raw33)
    }

    #[ma_trace::covers("DATA.ALIGN.01")]
    #[test]
    fn delta_maps_unit_times() {
        // Ancres quelconques, de part et d'autre du bouclage : la vidéo ancrée juste avant 2^33,
        // la piste juste après, dans un segment qui continue un précédent (ancre ≠ brut).
        let v = vseg(WRAP - 90_000, 5_000_000);
        let k = kseg(3, 0, None, 45_000, 77_000_000);
        let d = delta(&v, &k);
        for u in [WRAP - 90_000, WRAP - 1, 0, 45_000, 900_000, 3_000_000] {
            let tv = time_in(u, v.anchor_raw33, v.anchor);
            let tk = time_in(u, k.anchor_raw33, k.anchor);
            assert_eq!(tk - tv, d, "PTS brut {u}");
        }
        // Même ancre brute et même ancre : décalage nul.
        let k0 = kseg(0, 0, None, WRAP - 90_000, 5_000_000);
        assert_eq!(delta(&v, &k0), 0);
    }

    #[test]
    fn position_order_of_track_segments() {
        let a = kseg(0, 0, Some(1_000), 0, 0);
        let b = kseg(1, 1_000, Some(2_000), 0, 0);
        let open = kseg(2, 2_000, None, 0, 0);
        assert!(in_position_order(&[a, b, open]));
        assert!(in_position_order(&[]));
        // Fin qui recule, début qui recule, segment sans fin qui n'est pas le dernier.
        assert!(!in_position_order(&[kseg(0, 0, Some(3_000), 0, 0), b]));
        assert!(!in_position_order(&[b, kseg(2, 500, Some(2_500), 0, 0)]));
        assert!(!in_position_order(&[kseg(0, 0, None, 0, 0), b]));
    }

    #[ma_trace::covers("DATA.ALIGN.01")]
    #[test]
    fn candidates_respect_byte_span() {
        let v = vseg(0, 0);
        let track = [
            kseg(0, 10_000, Some(50_000), 0, 0),
            kseg(1, 50_000, None, 0, 1_000_000),
        ];
        let segs = |o, skew| -> Vec<u32> {
            candidates(&v, o, &track, skew)
                .iter()
                .map(|c| c.track_seg.seg)
                .collect()
        };
        // Sans écart : le segment qui contient la position, bornes comprises au début.
        assert_eq!(segs(9_999, 0), Vec::<u32>::new());
        assert_eq!(segs(10_000, 0), [0]);
        assert_eq!(segs(49_999, 0), [0]);
        // La fin elle-même est la limite incluse de l'étendue élargie (écart nul).
        assert_eq!(segs(50_000, 0), [0, 1]);
        assert_eq!(segs(50_001, 0), [1]);
        // Segment ouvert : sans fin.
        assert_eq!(segs(u64::MAX, 0), [1]);
        // Écart de 1 000 octets de chaque côté.
        assert_eq!(segs(9_000, 1_000), [0]);
        assert_eq!(segs(8_999, 1_000), Vec::<u32>::new());
        assert_eq!(segs(48_999, 1_000), [0]);
        assert_eq!(segs(49_000, 1_000), [0, 1]);
        assert_eq!(segs(51_000, 1_000), [0, 1]);
        assert_eq!(segs(51_001, 1_000), [1]);
        // Écart sans borne (débit inconnu, index complet) : tous.
        assert_eq!(segs(0, u64::MAX), [0, 1]);
    }

    /// La fin d'un segment de piste est celle de son époque PCR quand elle précède le segment
    /// suivant (copie mise bout à bout, piste muette ensuite) : au-delà de la fin et de l'écart,
    /// il n'est plus candidat, même si aucun autre segment ne suit.
    #[ma_trace::covers("DATA.ALIGN.01")]
    #[test]
    fn candidates_respect_epoch_end() {
        let v = vseg(0, 0);
        // Segment 0 fini à la fin de son époque (200 000) ; le segment 1 ne commence qu'à 900 000.
        let track = [
            kseg(0, 0, Some(200_000), 0, 0),
            kseg(1, 900_000, None, 0, 1_000_000),
        ];
        let segs = |o| -> Vec<u32> {
            candidates(&v, o, &track, 50_000)
                .iter()
                .map(|c| c.track_seg.seg)
                .collect()
        };
        assert_eq!(segs(250_000), [0]);
        assert_eq!(segs(250_001), Vec::<u32>::new());
        assert_eq!(segs(849_999), Vec::<u32>::new());
        assert_eq!(segs(850_000), [1]);
    }

    /// Près d'une jonction (copie mise bout à bout : mêmes PTS bruts, le PCR recule), deux
    /// segments sont candidats en position et en temps.
    #[ma_trace::covers("DATA.ALIGN.01")]
    #[test]
    fn two_candidates_near_join() {
        // Vidéo : segment 0, ancre brute 900 000. Piste : segment 0 sur la 1re copie, segment 1
        // sur la 2e (même ancre brute, repère continué : ancre 1 260 000).
        let video = vseg(900_000, 900_000);
        let track = [
            kseg(0, 0, Some(1_000_000), 900_000, 900_000),
            kseg(1, 1_000_000, None, 900_000, 1_260_000),
        ];
        // Image de la fin de la 1re copie : PTS brut 1 250 000, position 990 000.
        let o = 990_000;
        let t = time_in(1_250_000, video.anchor_raw33, video.anchor);
        let c = candidates(&video, o, &track, 20_000);
        assert_eq!(c.len(), 2);
        // Dans le repère de chaque segment, l'image tombe sur les unités de même PTS brut.
        assert_eq!(t + c[0].delta, 1_250_000);
        assert_eq!(t + c[1].delta, 1_260_000 + 350_000);
        assert!(c[0].in_time(t, t + 3600) && c[1].in_time(t, t + 3600));
        // Le temps départage quand un segment est loin : fenêtre à plus de 2 s de sa fin.
        let far = kseg(1, 1_000_000, None, 900_000 + 10 * 90_000, 1_260_000);
        let c = candidates(&video, o, &[track[0], far], 20_000);
        assert!(c[0].in_time(t, t + 3600) && !c[1].in_time(t, t + 3600));
        // Bornes du départage : exactement 2 s avant `lo` et 2 s après `hi`.
        let k = c[0];
        let lo = k.track_seg.lo - k.delta - TIME_SLACK_TICKS;
        let hi = k.track_seg.hi - k.delta + TIME_SLACK_TICKS;
        assert!(!k.in_time(lo - 10, lo) && k.in_time(lo - 10, lo + 1));
        assert!(k.in_time(hi, hi + 10) && !k.in_time(hi + 1, hi + 10));
    }

    /// Candidat retenu par l'écart de l'autre côté d'une rupture de PCR : avant le début du
    /// segment ou après sa fin, une rupture entre les deux ; dans le segment, jamais.
    #[ma_trace::covers("DATA.ALIGN.01")]
    #[test]
    fn across_epoch_needs_a_pcr_break_in_between() {
        let v = vseg(0, 0);
        let c = |first, end| candidates(&v, first, &[kseg(0, first, end, 0, 0)], 0)[0];
        let k = c(100_000, Some(200_000));
        let breaks = [200_000];
        // Dans le segment : non.
        assert!(!k.across_epoch(100_000, &breaks));
        assert!(!k.across_epoch(199_999, &breaks));
        // Après la fin, qui est la rupture : oui ; sans rupture : non.
        assert!(k.across_epoch(200_000, &breaks));
        assert!(k.across_epoch(250_000, &breaks));
        assert!(!k.across_epoch(250_000, &[]));
        // Rupture plus loin que la position : non.
        assert!(!k.across_epoch(250_000, &[260_000]));
        // Avant le début : rupture dans (o, first] seulement.
        assert!(k.across_epoch(50_000, &[100_000]));
        assert!(k.across_epoch(50_000, &[60_000]));
        assert!(!k.across_epoch(50_000, &[50_000]));
        assert!(!k.across_epoch(50_000, &[100_001]));
        // Segment ouvert : jamais du côté de la fin.
        assert!(!c(100_000, None).across_epoch(u64::MAX, &breaks));
    }

    /// Recherche dichotomique : seuls les segments voisins de la position sont rendus, dans
    /// l'ordre, parmi beaucoup.
    #[test]
    fn candidates_among_many_segments() {
        let v = vseg(0, 0);
        let track: Vec<TrackSegment> = (0..100u32)
            .map(|i| {
                let first = u64::from(i) * 10_000;
                let end = (i < 99).then_some(first + 10_000);
                kseg(i, first, end, 0, i64::from(i) * 900_000)
            })
            .collect();
        let segs = |o, skew| -> Vec<u32> {
            candidates(&v, o, &track, skew)
                .iter()
                .map(|c| c.track_seg.seg)
                .collect()
        };
        assert_eq!(segs(505_000, 0), [50]);
        assert_eq!(segs(500_000, 0), [49, 50]);
        assert_eq!(segs(505_000, 15_000), [48, 49, 50, 51, 52]);
        assert_eq!(segs(505_000, 14_999), [49, 50, 51]);
        assert_eq!(segs(5_000_000, 0), [99]);
        assert_eq!(segs(0, 0), [0]);
    }

    #[test]
    fn skew_is_two_seconds_of_median_rate() {
        assert_eq!(skew_bytes(4_000_000), 1_000_000);
        assert_eq!(skew_bytes(0), 0);
        assert_eq!(skew_bytes(u64::MAX), u64::MAX / 8);
    }
}
