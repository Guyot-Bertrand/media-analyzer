//! Plan d'accès aléatoire : choix de l'image de départ du décodage pour atteindre une image cible.

use crate::{AuSource, Codec, FrameEntry, RapKind};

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
    #[error("le début de l'image est perdu")]
    StartLost,
}

/// Dernier RAP d'index de décodage au plus égal à `from` (recherche arrière linéaire : elle
/// s'arrête au premier RAP rencontré, donc au plus un GOP en arrière ; sans RAP avant `from`,
/// elle parcourt tout jusqu'à l'entrée 0), et si le début d'une image est perdu après lui. Elle ne sort pas des images de codec `codec` : un
/// décodeur ne franchit pas un changement de codec.
fn rap_at_or_before(src: &dyn AuSource, from: u32, codec: Codec) -> Option<(FrameEntry, bool)> {
    let mut lost = false;
    (0..=from)
        .rev()
        .take_while(|&i| src.codec_at(i) == codec)
        .filter_map(|i| src.entry(i))
        .inspect(|e| lost |= e.start_lost)
        .find(FrameEntry::is_start)
        .map(|e| (e, lost))
}

/// `decode_idx` à partir duquel décoder pour obtenir l'image `decode_idx`.
///
/// On part du dernier RAP au plus égal à la cible. Si la cible est une image `Skippable` de ce RAP
/// (RASL, B précédant un I de GOP ouvert), ou si elle précède la fin de l'intervalle de reprise
/// d'un `Recovery { pres_span }`, on part du RAP précédent. Exception : une cible `Skippable` dont le
/// RAP le plus proche est un `Bla` (lien rompu) n'est pas décodable : le RAP précédent a été
/// remplacé par un raccordement. Une RASL dont la CRA est perdue n'est pas une image de tête du RAP
/// d'avant ([`FrameEntry::leads`]) : on part de lui. Un point de reprise HEVC approché ([`RapKind::is_start`] faux)
/// n'est pas un RAP ici, comme dans tout ce module. Un changement de codec
/// ([`AuSource::codec_at`]) vaut un début de source : aucun départ avant lui. Une image au début
/// perdu n'est jamais un départ ([`FrameEntry::is_start`]) ; celles qui en dépendent restent
/// essayées : c'est le décodeur qui dit s'il les rend.
///
/// # Errors
/// `OutOfRange` si `decode_idx` n'est pas dans la source ; `StartLost` si le début de la cible est
/// perdu ; `BeforeFirstRap` si aucun RAP ne
/// précède la cible ; `LeadingOfFirstRap` si la cible a besoin d'un RAP antérieur au premier
/// (image `Skippable` ou en reprise du premier RAP) ; `BrokenLink` pour une image `Skippable`
/// d'un `Bla`, ou de la fenêtre d'une reprise à `broken_link`. Une fenêtre non résolue
/// (`pres_span == u32::MAX`) n'est jamais un départ suffisant : on recule.
pub fn start_for(src: &dyn AuSource, decode_idx: u32) -> Result<u32, NotDecodable> {
    let target = src.entry(decode_idx).ok_or(NotDecodable::OutOfRange)?;
    if target.start_lost {
        return Err(NotDecodable::StartLost);
    }
    let codec = src.codec_at(decode_idx);
    let mut from = decode_idx;
    let mut nearest = true;
    loop {
        let Some((rap, lost)) = rap_at_or_before(src, from, codec) else {
            return Err(if nearest {
                NotDecodable::BeforeFirstRap
            } else {
                NotDecodable::LeadingOfFirstRap
            });
        };
        let skipped = nearest && target.leads(&rap, lost);
        if skipped && rap.rap == RapKind::Bla {
            return Err(NotDecodable::BrokenLink);
        }
        let recovering = matches!(
            rap.rap,
            RapKind::Recovery { pres_span, .. }
                if target.pres_idx < rap.pres_idx.saturating_add(pres_span)
        );
        // Liaison rompue : la fenêtre ne se répare pas depuis le RAP précédent (comme un `Bla`).
        if nearest
            && recovering
            && matches!(
                rap.rap,
                RapKind::Recovery {
                    broken_link: true,
                    ..
                }
            )
        {
            return Err(NotDecodable::BrokenLink);
        }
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
    (0..src.len()).find(|&d| src.entry(d).is_some_and(|e| e.is_start()))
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

/// Budget de lecture épuisé : une variante bornée (`…_within`) a abandonné sans réponse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Exhausted;

/// Lit l'entrée `decode_idx` en la comptant sur `budget` (entrées qu'il reste le droit de lire).
fn entry_within(
    src: &dyn AuSource,
    decode_idx: u32,
    budget: &mut u32,
) -> Result<Option<FrameEntry>, Exhausted> {
    *budget = budget.checked_sub(1).ok_or(Exhausted)?;
    Ok(src.entry(decode_idx))
}

/// [`rap_at_or_before`] bornée par `budget`.
fn rap_at_or_before_within(
    src: &dyn AuSource,
    from: u32,
    codec: Codec,
    budget: &mut u32,
) -> Result<Option<(FrameEntry, bool)>, Exhausted> {
    let mut lost = false;
    for i in (0..=from).rev() {
        if src.codec_at(i) != codec {
            break;
        }
        if let Some(e) = entry_within(src, i, budget)? {
            if e.is_start() {
                return Ok(Some((e, lost)));
            }
            lost |= e.start_lost;
        }
    }
    Ok(None)
}

fn start_for_bounded(
    src: &dyn AuSource,
    decode_idx: u32,
    budget: &mut u32,
) -> Result<Result<u32, NotDecodable>, Exhausted> {
    let Some(target) = entry_within(src, decode_idx, budget)? else {
        return Ok(Err(NotDecodable::OutOfRange));
    };
    if target.start_lost {
        return Ok(Err(NotDecodable::StartLost));
    }
    let codec = src.codec_at(decode_idx);
    let mut from = decode_idx;
    let mut nearest = true;
    loop {
        let Some((rap, lost)) = rap_at_or_before_within(src, from, codec, budget)? else {
            return Ok(Err(if nearest {
                NotDecodable::BeforeFirstRap
            } else {
                NotDecodable::LeadingOfFirstRap
            }));
        };
        let skipped = nearest && target.leads(&rap, lost);
        if skipped && rap.rap == RapKind::Bla {
            return Ok(Err(NotDecodable::BrokenLink));
        }
        let recovering = matches!(
            rap.rap,
            RapKind::Recovery { pres_span, .. }
                if target.pres_idx < rap.pres_idx.saturating_add(pres_span)
        );
        // Liaison rompue : la fenêtre ne se répare pas depuis le RAP précédent (comme un `Bla`).
        if nearest
            && recovering
            && matches!(
                rap.rap,
                RapKind::Recovery {
                    broken_link: true,
                    ..
                }
            )
        {
            return Ok(Err(NotDecodable::BrokenLink));
        }
        if !skipped && !recovering {
            return Ok(Ok(rap.decode_idx));
        }
        let Some(previous) = rap.decode_idx.checked_sub(1) else {
            return Ok(Err(NotDecodable::LeadingOfFirstRap));
        };
        from = previous;
        nearest = false;
    }
}

/// [`start_for`] qui lit au plus `budget` entrées (décomptées de `budget`) : `None` si elle
/// abandonne, budget épuisé (il vaut alors 0) ; sinon la réponse de [`start_for`].
pub fn start_for_within(
    src: &dyn AuSource,
    decode_idx: u32,
    budget: &mut u32,
) -> Option<Result<u32, NotDecodable>> {
    start_for_bounded(src, decode_idx, budget).ok()
}

/// `decode_idx` du premier RAP, en lisant au plus `budget` entrées ; `Ok(None)` si la source n'a
/// aucun RAP.
///
/// # Errors
/// `Exhausted` si le budget s'épuise avant la réponse.
pub fn first_rap_within(src: &dyn AuSource, budget: &mut u32) -> Result<Option<u32>, Exhausted> {
    for d in 0..src.len() {
        if entry_within(src, d, budget)?.is_some_and(|e| e.is_start()) {
            return Ok(Some(d));
        }
    }
    Ok(None)
}

/// [`decodable`] bornée : la recherche de l'entrée de `pres_idx` compte pour une lecture.
fn decodable_within(
    src: &dyn AuSource,
    rap: u32,
    pres_idx: u32,
    budget: &mut u32,
) -> Result<bool, Exhausted> {
    *budget = budget.checked_sub(1).ok_or(Exhausted)?;
    match src.decode_idx_of(pres_idx) {
        Some(d) if d >= rap => start_for_bounded(src, d, budget).map(|r| r.is_ok()),
        _ => Ok(false),
    }
}

/// [`first_decodable`] qui lit au plus `budget` entrées, `rap` étant le premier RAP
/// ([`first_rap_within`]).
///
/// # Errors
/// `Exhausted` si le budget s'épuise avant la réponse.
pub fn first_decodable_within(
    src: &dyn AuSource,
    rap: u32,
    budget: &mut u32,
) -> Result<Option<u32>, Exhausted> {
    for p in 0..src.len() {
        if decodable_within(src, rap, p, budget)? {
            return Ok(Some(p));
        }
    }
    Ok(None)
}

/// [`last_decodable`] qui lit au plus `budget` entrées, `rap` étant le premier RAP
/// ([`first_rap_within`]).
///
/// # Errors
/// `Exhausted` si le budget s'épuise avant la réponse (une fin de fichier loin de son dernier
/// RAP).
pub fn last_decodable_within(
    src: &dyn AuSource,
    rap: u32,
    budget: &mut u32,
) -> Result<Option<u32>, Exhausted> {
    for p in (0..src.len()).rev() {
        if decodable_within(src, rap, p, budget)? {
            return Ok(Some(p));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::FakeSource;
    use crate::{Leading, PictureType};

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

    /// Changement de codec : aucun départ dans l'autre codec (images de tête du 1er RAP de la
    /// nouvelle partie, images avant lui).
    #[test]
    fn start_never_crosses_a_codec_change() {
        let s = FakeSource::open_gops(3, 8, 2).with_codec_change(8, Codec::H264);
        let both = |d| {
            let r = start_for(&s, d);
            assert_eq!(start_for_within(&s, d, &mut 1_000), Some(r), "image {d}");
            r
        };
        assert_eq!(both(8), Ok(8));
        assert_eq!(both(9), Err(NotDecodable::LeadingOfFirstRap));
        assert_eq!(both(12), Ok(8));
        assert_eq!(both(17), Ok(8));
        assert_eq!(both(7), Ok(0));
        let s = FakeSource::with_raps(20, &[(0, RapKind::Idr), (13, RapKind::Idr)])
            .with_codec_change(10, Codec::Hevc);
        assert_eq!(start_for(&s, 11), Err(NotDecodable::BeforeFirstRap));
        assert_eq!(start_for(&s, 14), Ok(13));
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
                rap: RapKind::Recovery {
                    pres_span: 2,
                    broken_link: false,
                    exact: true,
                },
                leading: Leading::None,
                start_lost: false,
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
            start_lost: false,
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

    fn recovery_at_25(pres_span: u32, broken_link: bool) -> FakeSource {
        FakeSource::with_raps(
            100,
            &[
                (0, RapKind::Idr),
                (
                    25,
                    RapKind::Recovery {
                        pres_span,
                        broken_link,
                        exact: true,
                    },
                ),
            ],
        )
    }

    #[ma_trace::covers("NAV.ORACLE.03")]
    #[test]
    fn p_recovery_target_after_span_starts_at_recovery() {
        let s = recovery_at_25(24, false);
        assert_eq!(start_for(&s, 60), Ok(25));
    }

    #[ma_trace::covers("NAV.ORACLE.03")]
    #[test]
    fn p_recovery_target_in_span_starts_from_previous() {
        let s = recovery_at_25(24, false);
        assert_eq!(start_for(&s, 30), Ok(0));
    }

    #[ma_trace::covers("NAV.ORACLE.03")]
    #[test]
    fn broken_link_recovery_refuses_its_span() {
        let s = recovery_at_25(24, true);
        assert_eq!(start_for(&s, 30), Err(NotDecodable::BrokenLink));
        assert_eq!(start_for(&s, 60), Ok(25));
        let mut budget = u32::MAX;
        assert_eq!(
            start_for_within(&s, 30, &mut budget),
            Some(Err(NotDecodable::BrokenLink))
        );
    }

    #[ma_trace::covers("NAV.ORACLE.03")]
    #[test]
    fn unresolved_recovery_is_never_a_start() {
        let s = recovery_at_25(u32::MAX, false);
        assert_eq!(start_for(&s, 60), Ok(0));
    }

    /// Point approché : ni départ, ni refus de sa fenêtre à liaison rompue ; seul dans la source,
    /// aucune image n'est décodable et la recherche ne parcourt la source qu'une fois.
    #[ma_trace::covers("SYN.HEVC.RECOVERY.01")]
    #[test]
    fn approximate_recovery_is_never_a_start() {
        let approx = |broken_link| RapKind::Recovery {
            pres_span: 24,
            broken_link,
            exact: false,
        };
        let s = FakeSource::with_raps(
            100,
            &[(0, RapKind::Idr), (25, approx(false)), (50, approx(true))],
        );
        for d in 0..100 {
            assert_eq!(start_for(&s, d), Ok(0));
            assert_eq!(start_for_within(&s, d, &mut u32::MAX.clone()), Some(Ok(0)));
        }
        let s = FakeSource::with_raps(100, &[(25, approx(false))]);
        assert_eq!(start_for(&s, 60), Err(NotDecodable::BeforeFirstRap));
        assert_eq!((first_decodable(&s), last_decodable(&s)), (None, None));
        let mut budget = 100;
        assert_eq!(first_rap_within(&s, &mut budget), Ok(None));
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

    /// Sources de référence des variantes bornées.
    fn sources() -> Vec<FakeSource> {
        vec![
            FakeSource::closed_gops(3, 10, 2),
            FakeSource::starting_mid_gop(3, 10, 2, 4),
            FakeSource::open_gops(3, 8, 2),
            FakeSource::open_gops(3, 8, 2).with_radl(),
            FakeSource::broken_link_gops(2, 8, 2),
            FakeSource::recovery(3, 10, 4),
            FakeSource::starting_mid_gop(0, 10, 2, 5),
            FakeSource::closed_gops(0, 4, 0),
            FakeSource::open_gops(3, 8, 2)
                .with_start_lost(0)
                .with_start_lost(23),
            lost_access(&FakeSource::recovery(3, 10, 4), 10),
        ]
    }

    #[test]
    fn bounded_variants_agree_with_a_large_budget() {
        for s in sources() {
            let mut budget = u32::MAX;
            for d in 0..=s.len() {
                assert_eq!(start_for_within(&s, d, &mut budget), Some(start_for(&s, d)));
            }
            let rap = first_rap_within(&s, &mut budget).unwrap();
            assert_eq!(rap, first_rap(&s));
            let Some(rap) = rap else {
                assert_eq!(first_decodable(&s), None);
                continue;
            };
            assert_eq!(
                first_decodable_within(&s, rap, &mut budget),
                Ok(first_decodable(&s))
            );
            assert_eq!(
                last_decodable_within(&s, rap, &mut budget),
                Ok(last_decodable(&s))
            );
        }
    }

    #[test]
    fn bounded_variants_give_up_when_the_budget_runs_out() {
        // Une seule I, au début : la dernière image remonte 40 entrées jusqu'à elle.
        let mut s = FakeSource::closed_gops(1, 40, 0);
        let mut budget = 10;
        assert_eq!(start_for_within(&s, 39, &mut budget), None);
        assert_eq!(budget, 0);
        let mut budget = 41;
        assert_eq!(start_for_within(&s, 39, &mut budget), Some(Ok(0)));
        assert_eq!(budget, 0);
        let mut budget = 30;
        assert_eq!(last_decodable_within(&s, 0, &mut budget), Err(Exhausted));
        let mut budget = 30;
        assert_eq!(first_decodable_within(&s, 0, &mut budget), Ok(Some(0)));
        // Sans RAP dans le budget : abandon, pas « aucun RAP ».
        s = FakeSource::starting_mid_gop(1, 10, 0, 8);
        let mut budget = 5;
        assert_eq!(first_rap_within(&s, &mut budget), Err(Exhausted));
        let mut budget = 9;
        assert_eq!(first_rap_within(&s, &mut budget), Ok(Some(8)));
    }

    /// Une image au début perdu n'est pas décodable et n'est jamais un départ ; celles qui en
    /// dépendent restent essayées.
    #[ma_trace::covers("LOST.UI.02")]
    #[test]
    fn lost_picture_is_not_decodable() {
        let both = |s: &FakeSource, d| {
            let r = start_for(s, d);
            assert_eq!(start_for_within(s, d, &mut 1_000), Some(r), "image {d}");
            r
        };
        // P du 2e GOP perdue : elle seule est refusée.
        let s = FakeSource::closed_gops(3, 10, 2).with_start_lost(11);
        assert_eq!(both(&s, 11), Err(NotDecodable::StartLost));
        for d in (0..30).filter(|&d| d != 11) {
            assert_eq!(both(&s, d), Ok(d / 10 * 10), "image {d}");
        }
        // IDR du 2e GOP perdue : ses P partent de l'IDR d'avant.
        let s = FakeSource::closed_gops(3, 10, 2).with_start_lost(10);
        assert_eq!(both(&s, 10), Err(NotDecodable::StartLost));
        assert_eq!((both(&s, 11), both(&s, 21)), (Ok(0), Ok(20)));
        // En tête, avant tout point d'accès : c'est sa perte qui est dite.
        let s = FakeSource::starting_mid_gop(2, 10, 2, 4).with_start_lost(0);
        assert_eq!(both(&s, 0), Err(NotDecodable::StartLost));
        assert_eq!(both(&s, 1), Err(NotDecodable::BeforeFirstRap));
        assert_eq!(
            (first_decodable(&s), last_decodable(&s)),
            (Some(4), Some(23))
        );
        // Champ seul lu d'un point d'accès : marqué point d'accès, mais jamais un départ.
        let s = lost_access(&FakeSource::closed_gops(3, 10, 2), 0);
        assert_eq!(both(&s, 5), Err(NotDecodable::BeforeFirstRap));
        assert_eq!(first_rap_within(&s, &mut 1_000), Ok(Some(10)));
        assert_eq!(first_decodable(&s), Some(10));
        let s = lost_access(&FakeSource::closed_gops(3, 10, 2), 10);
        assert_eq!(both(&s, 15), Ok(0));
    }

    /// CRA perdue : ses RASL ne sont pas celles du point d'accès d'avant. Elles restent essayées depuis
    /// lui, au lieu d'être dites « avant le premier point d'accès » ou « lien rompu ».
    #[ma_trace::covers("LOST.UI.02")]
    #[test]
    fn heads_of_a_lost_access_are_tried() {
        let both = |s: &FakeSource, d| {
            let r = start_for(s, d);
            assert_eq!(start_for_within(s, d, &mut 1_000), Some(r), "image {d}");
            r
        };
        let s = FakeSource::open_gops(4, 8, 2).with_start_lost(8);
        assert_eq!((both(&s, 9), both(&s, 10)), (Ok(0), Ok(0)));
        assert_eq!(both(&s, 1), Err(NotDecodable::LeadingOfFirstRap));
        assert_eq!((both(&s, 17), both(&s, 18)), (Ok(0), Ok(0)));
        let s = FakeSource::broken_link_gops(4, 8, 2).with_start_lost(16);
        assert_eq!(both(&s, 9), Err(NotDecodable::BrokenLink));
        assert_eq!((both(&s, 17), both(&s, 18)), (Ok(8), Ok(8)));
    }

    /// ES brut : les rangs suivent le décodage, et une RASL y a un rang au-delà de sa CRA. Elle reste la
    /// sienne.
    #[test]
    fn heads_in_decode_order_stay_heads() {
        let open = FakeSource::open_gops(3, 8, 2);
        let entries = (0..open.len()).filter_map(|d| open.entry(d)).map(|mut e| {
            e.pres_idx = e.decode_idx;
            e.pts = i64::from(e.decode_idx);
            e
        });
        let s = FakeSource::from_entries(Codec::Hevc, entries.collect())
            .with_pts_order(crate::PtsOrder::Decode);
        assert_eq!(start_for(&s, 1), Err(NotDecodable::LeadingOfFirstRap));
        assert_eq!(start_for(&s, 9), Ok(0));
        assert_eq!(start_for_within(&s, 9, &mut 1_000), Some(Ok(0)));
    }

    /// `s` dont le point d'accès `d` a son début perdu et reste marqué point d'accès.
    fn lost_access(s: &FakeSource, d: u32) -> FakeSource {
        let entries = (0..s.len()).filter_map(|i| s.entry(i)).map(|mut e| {
            e.start_lost = e.decode_idx == d;
            e
        });
        FakeSource::from_entries(s.codec(), entries.collect())
    }

    #[test]
    fn out_of_range() {
        let s = FakeSource::closed_gops(1, 4, 0);
        assert_eq!(start_for(&s, 4), Err(NotDecodable::OutOfRange));
        let empty = FakeSource::closed_gops(0, 4, 0);
        assert_eq!(start_for(&empty, 0), Err(NotDecodable::OutOfRange));
    }
}
