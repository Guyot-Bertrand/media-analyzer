//! Plan d'accès aléatoire : choix de l'image de départ du décodage pour atteindre une image cible.

use crate::{AuSource, FrameEntry, Leading, RapKind};

/// Raison pour laquelle une image ne peut pas être décodée.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NotDecodable {
    #[error("l'image précède le premier point d'accès aléatoire")]
    BeforeFirstRap,
    #[error("l'image dépend d'images absentes avant le premier point d'accès aléatoire")]
    LeadingOfFirstRap,
    #[error("l'image dépend d'images remplacées par un raccordement (lien rompu)")]
    BrokenLink,
    #[error("numéro d'image hors du fichier")]
    OutOfRange,
}

/// Dernier RAP d'index de décodage au plus égal à `from` (recherche arrière linéaire : elle
/// s'arrête au premier RAP rencontré, donc au plus un GOP en arrière ; sans RAP avant `from`,
/// elle parcourt tout jusqu'à l'entrée 0).
fn rap_at_or_before(src: &dyn AuSource, from: u32) -> Option<FrameEntry> {
    (0..=from)
        .rev()
        .filter_map(|i| src.entry(i))
        .find(|e| e.rap != RapKind::None)
}

/// `decode_idx` à partir duquel décoder pour obtenir l'image `decode_idx`.
///
/// On part du dernier RAP au plus égal à la cible. Si la cible est une image `Skippable` de ce RAP
/// (RASL, B précédant un I de GOP ouvert), ou si elle précède la fin de l'intervalle de reprise
/// d'un `Recovery { pres_span }`, on part du RAP précédent. Exception : une cible `Skippable` dont le
/// RAP le plus proche est un `Bla` (lien rompu) n'est pas décodable : le RAP précédent a été
/// remplacé par un raccordement.
///
/// # Errors
/// `OutOfRange` si `decode_idx` n'est pas dans la source ; `BeforeFirstRap` si aucun RAP ne
/// précède la cible ; `LeadingOfFirstRap` si la cible a besoin d'un RAP antérieur au premier
/// (image `Skippable` ou en reprise du premier RAP) ; `BrokenLink` pour une image `Skippable`
/// d'un `Bla`.
pub fn start_for(src: &dyn AuSource, decode_idx: u32) -> Result<u32, NotDecodable> {
    let target = src.entry(decode_idx).ok_or(NotDecodable::OutOfRange)?;
    let mut from = decode_idx;
    let mut nearest = true;
    loop {
        let Some(rap) = rap_at_or_before(src, from) else {
            return Err(if nearest {
                NotDecodable::BeforeFirstRap
            } else {
                NotDecodable::LeadingOfFirstRap
            });
        };
        let skipped = nearest && target.leading == Leading::Skippable;
        if skipped && rap.rap == RapKind::Bla {
            return Err(NotDecodable::BrokenLink);
        }
        let recovering = matches!(
            rap.rap,
            RapKind::Recovery { pres_span }
                if target.pres_idx < rap.pres_idx.saturating_add(pres_span)
        );
        if !skipped && !recovering {
            return Ok(rap.decode_idx);
        }
        from = rap
            .decode_idx
            .checked_sub(1)
            .ok_or(NotDecodable::LeadingOfFirstRap)?;
        nearest = false;
    }
}

/// `decode_idx` du premier RAP (ordre de décodage) ; aucune image avant lui n'est décodable.
fn first_rap(src: &dyn AuSource) -> Option<u32> {
    (0..src.len()).find(|&d| src.entry(d).is_some_and(|e| e.rap != RapKind::None))
}

/// Image `pres_idx` décodable ([`start_for`] l'accepte), sachant le premier RAP `rap` : une image
/// décodée avant lui est rejetée sans recherche (pas de parcours quadratique d'une tête sans RAP).
fn decodable(src: &dyn AuSource, rap: u32, pres_idx: u32) -> bool {
    src.decode_idx_of(pres_idx)
        .is_some_and(|d| d >= rap && start_for(src, d).is_ok())
}

/// Première image décodable en ordre de présentation (`pres_idx`) : celle de plus petit numéro
/// que [`start_for`] accepte. Les images d'avant le premier RAP et ses images de tête sautables
/// ne le sont pas. `None` si aucune ne l'est.
#[must_use]
pub fn first_decodable(src: &dyn AuSource) -> Option<u32> {
    let rap = first_rap(src)?;
    (0..src.len()).find(|&p| decodable(src, rap, p))
}

/// Dernière image décodable en ordre de présentation (`pres_idx`) ; `None` si aucune ne l'est.
#[must_use]
pub fn last_decodable(src: &dyn AuSource) -> Option<u32> {
    let rap = first_rap(src)?;
    (0..src.len()).rev().find(|&p| decodable(src, rap, p))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::FakeSource;
    use crate::{Codec, PictureType};

    #[ma_trace::covers("NAV.ORACLE.02")]
    #[test]
    fn rasl_starts_from_previous_rap() {
        // GOP de 8 : CRA, 2 RASL, 5 images suivantes. CRA du GOP 1 en décodage 8.
        let s = FakeSource::open_gops(3, 8, 2);
        assert_eq!(s.entry(9).unwrap().leading, Leading::Skippable);
        assert_eq!(start_for(&s, 9), Ok(0));
        assert_eq!(start_for(&s, 10), Ok(0));
        assert_eq!(start_for(&s, 17), Ok(8));
        // Une image qui suit le CRA sans lui précéder part du CRA.
        assert_eq!(start_for(&s, 12), Ok(8));
        assert_eq!(start_for(&s, 8), Ok(8));
    }

    #[test]
    fn radl_starts_from_its_cra() {
        let s = FakeSource::open_gops(3, 8, 2).with_radl();
        assert_eq!(s.entry(10).unwrap().leading, Leading::Decodable);
        assert_eq!(start_for(&s, 10), Ok(8));
        // Le RASL du même CRA part toujours du RAP précédent.
        assert_eq!(start_for(&s, 9), Ok(0));
    }

    #[ma_trace::covers("NAV.ORACLE.02")]
    #[test]
    fn only_first_cra_rasl_not_decodable() {
        let s = FakeSource::open_gops(3, 8, 2);
        assert_eq!(start_for(&s, 0), Ok(0));
        assert_eq!(start_for(&s, 1), Err(NotDecodable::LeadingOfFirstRap));
        assert_eq!(start_for(&s, 2), Err(NotDecodable::LeadingOfFirstRap));
        assert_eq!(start_for(&s, 3), Ok(0));
    }

    #[ma_trace::covers("NAV.ORACLE.03")]
    #[test]
    fn recovery_span_is_in_presentation_order_decode_to_one_interval() {
        let (gop_len, pres_span) = (10, 3);
        let s = FakeSource::recovery(4, gop_len, pres_span);
        // Cible au milieu : recovery point le plus proche, jamais l'image 0.
        assert_eq!(start_for(&s, 25), Ok(20));
        assert_eq!(start_for(&s, 33), Ok(30));
        // Cible dans l'intervalle de reprise : RAP précédent.
        assert_eq!(start_for(&s, 21), Ok(10));
        assert_eq!(start_for(&s, 20), Ok(10));
        for t in 0..s.len() {
            let start = start_for(&s, t).unwrap();
            assert!(t - start < gop_len + pres_span, "{t} part de {start}");
            if t >= 2 * gop_len + pres_span {
                assert_ne!(start, 0, "{t} ne doit pas repartir de l'image 0");
            }
        }
    }

    #[ma_trace::covers("NAV.ORACLE.04")]
    #[test]
    fn bla_leading_frames_not_decodable() {
        let s = FakeSource::broken_link_gops(3, 8, 2);
        assert_eq!(s.entry(8).unwrap().rap, RapKind::Bla);
        assert_eq!(s.entry(9).unwrap().leading, Leading::Skippable);
        assert_eq!(start_for(&s, 9), Err(NotDecodable::BrokenLink));
        assert_eq!(start_for(&s, 10), Err(NotDecodable::BrokenLink));
        assert_eq!(start_for(&s, 17), Err(NotDecodable::BrokenLink));
        assert_eq!(start_for(&s, 12), Ok(8));
        assert_eq!(start_for(&s, 8), Ok(8));
        // Le premier CRA garde sa règle : ses images en tête manquent, sans raccordement.
        assert_eq!(start_for(&s, 1), Err(NotDecodable::LeadingOfFirstRap));
    }

    #[test]
    fn recovery_interval_longer_than_gop_walks_back() {
        let s = FakeSource::recovery(4, 10, 15);
        // 25 < 20 + 15 et 25 >= 10 + 15 : part du RAP 10.
        assert_eq!(start_for(&s, 25), Ok(10));
        // 15 < 10 + 15 et 15 < 0 + 0 faux : part du RAP 0 (IDR).
        assert_eq!(start_for(&s, 15), Ok(0));
        // Premier RAP lui-même de type recovery : rien avant.
        let first = FakeSource::from_entries(
            Codec::H264,
            vec![crate::FrameEntry {
                decode_idx: 0,
                pres_idx: 0,
                pts: 0,
                picture: PictureType::I,
                rap: RapKind::Recovery { pres_span: 2 },
                leading: Leading::None,
            }],
        );
        assert_eq!(start_for(&first, 0), Err(NotDecodable::LeadingOfFirstRap));
    }

    #[ma_trace::covers("NAV.ORACLE.04")]
    #[test]
    fn frames_before_first_rap_not_decodable() {
        let s = FakeSource::starting_mid_gop(2, 6, 2, 3);
        for t in 0..3 {
            assert_eq!(start_for(&s, t), Err(NotDecodable::BeforeFirstRap));
        }
        assert_eq!(start_for(&s, 3), Ok(3));
        assert_eq!(start_for(&s, 5), Ok(3));
        assert_eq!(start_for(&s, 9), Ok(9));
    }

    #[test]
    fn idr_target_starts_at_itself() {
        let s = FakeSource::closed_gops(3, 8, 2);
        assert_eq!(start_for(&s, 0), Ok(0));
        assert_eq!(start_for(&s, 8), Ok(8));
        assert_eq!(start_for(&s, 16), Ok(16));
        // Une B réordonnée du GOP 1 part de son IDR.
        assert_eq!(start_for(&s, 10), Ok(8));
    }

    #[test]
    fn mpeg2_open_gop_leading_b_skippable() {
        use crate::FrameEntry;
        let fe = |decode_idx, pres_idx, picture, rap, leading| FrameEntry {
            decode_idx,
            pres_idx,
            pts: 0,
            picture,
            rap,
            leading,
        };
        let intra = RapKind::Intra { closed_gop: false };
        let s = FakeSource::from_entries(
            Codec::Mpeg2,
            vec![
                fe(0, 2, PictureType::I, intra, Leading::None),
                fe(1, 0, PictureType::B, RapKind::None, Leading::Skippable),
                fe(2, 1, PictureType::B, RapKind::None, Leading::Skippable),
                fe(3, 5, PictureType::P, RapKind::None, Leading::None),
                fe(4, 3, PictureType::B, RapKind::None, Leading::None),
                fe(5, 4, PictureType::B, RapKind::None, Leading::None),
                fe(6, 8, PictureType::I, intra, Leading::None),
                fe(7, 6, PictureType::B, RapKind::None, Leading::Skippable),
                fe(8, 7, PictureType::B, RapKind::None, Leading::Skippable),
            ],
        );
        assert_eq!(start_for(&s, 1), Err(NotDecodable::LeadingOfFirstRap));
        assert_eq!(start_for(&s, 7), Ok(0));
        assert_eq!(start_for(&s, 4), Ok(0));
        assert_eq!(start_for(&s, 6), Ok(6));
    }

    /// Image décodable de plus petit (ou plus grand) `pres_idx`, par la définition : `start_for`
    /// l'accepte.
    fn decodable_by_definition(s: &FakeSource) -> Vec<u32> {
        (0..s.len())
            .filter(|&p| start_for(s, s.decode_idx_of(p).unwrap()).is_ok())
            .collect()
    }

    #[test]
    fn first_and_last_decodable() {
        let s = FakeSource::starting_mid_gop(3, 10, 2, 4);
        let ok = decodable_by_definition(&s);
        assert_eq!(first_decodable(&s), ok.first().copied());
        assert_eq!(first_decodable(&s), Some(4));
        assert_eq!(last_decodable(&s), ok.last().copied());
        assert_eq!(last_decodable(&s), Some(s.len() - 1));
        // GOP ouverts : les images de tête (RASL) du 1er CRA précèdent le CRA en présentation
        // mais ne sont pas décodables ; la première est le CRA.
        let s = FakeSource::open_gops(3, 8, 2);
        assert_eq!(s.entry(1).unwrap().leading, Leading::Skippable);
        assert_eq!(first_decodable(&s), Some(2));
        assert_eq!(
            first_decodable(&s),
            decodable_by_definition(&s).first().copied()
        );
        assert_eq!(last_decodable(&s), Some(s.len() - 1));
        // Lien rompu : les dernières images en tête d'un BLA ne comptent pas.
        let s = FakeSource::broken_link_gops(2, 8, 2);
        assert_eq!(
            last_decodable(&s),
            decodable_by_definition(&s).last().copied()
        );
        // Rien de décodable.
        let none = FakeSource::starting_mid_gop(0, 10, 2, 5);
        assert_eq!(
            (first_decodable(&none), last_decodable(&none)),
            (None, None)
        );
        let empty = FakeSource::closed_gops(0, 4, 0);
        assert_eq!(
            (first_decodable(&empty), last_decodable(&empty)),
            (None, None)
        );
    }

    #[test]
    fn out_of_range() {
        let s = FakeSource::closed_gops(1, 4, 0);
        assert_eq!(start_for(&s, 4), Err(NotDecodable::OutOfRange));
        let empty = FakeSource::closed_gops(0, 4, 0);
        assert_eq!(start_for(&empty, 0), Err(NotDecodable::OutOfRange));
    }
}
