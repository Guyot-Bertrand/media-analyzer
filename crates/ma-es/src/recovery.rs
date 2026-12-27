//! Image R d'un point de reprise : 1re image, en ordre de sortie, à partir de laquelle les images
//! décodées depuis le point sont correctes. Recherche commune aux index TS, ES brut et BMFF.

use crate::{AuMeta, Poc, RapClass};

/// `recovery_frame_cnt` ou `recovery_poc_cnt` pris en compte au plus : au-delà, la fenêtre est non
/// résolue ([`RecoverySearch::capped`]).
pub const MAX_RECOVERY_FRAMES: u32 = 256;

/// Images d'une même séquence qui peuvent, au plus, précéder une image en ordre de décodage et la
/// suivre en ordre de sortie : `sps_max_num_reorder_pics` ≤ `sps_max_dec_pic_buffering_minus1` ≤
/// `MaxDpbSize` − 1 = 15 (H.265 §7.4.3.2.1, §A.4.2).
const MAX_REORDER: u8 = 15;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rule {
    /// H.264 : images de référence qu'il reste à voir avant R (§D.2.8, `frame_num`).
    Frames { left: u32 },
    /// HEVC (§D.3.8) : image de POC `target` ; à défaut, la 1re en ordre de sortie de POC
    /// supérieur.
    Poc {
        cvs: u32,
        target: i64,
        /// Plus petit POC supérieur à `target` vu, et le rang de son image.
        best: Option<(i32, u32)>,
        /// Images vues de POC supérieur à `target`.
        later: u8,
    },
    /// POC du point inconnu : R ne peut être trouvée.
    Unknown,
}

/// Recherche de R, nourrie de chaque image à partir du point de reprise (lui compris), dans
/// l'ordre de décodage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecoverySearch {
    rule: Rule,
    capped: bool,
}

impl RecoverySearch {
    /// Recherche ouverte par l'image `meta` ; `None` si elle n'est pas un point de reprise.
    #[must_use]
    pub fn of(meta: &AuMeta) -> Option<RecoverySearch> {
        match meta.rap {
            RapClass::Recovery { frame_cnt, .. } => Some(RecoverySearch {
                rule: Rule::Frames {
                    left: frame_cnt.min(MAX_RECOVERY_FRAMES),
                },
                capped: frame_cnt > MAX_RECOVERY_FRAMES,
            }),
            RapClass::PocRecovery { poc_cnt, .. } => {
                let max = i32::try_from(MAX_RECOVERY_FRAMES).unwrap_or(i32::MAX);
                Some(match meta.poc {
                    Some(p) => RecoverySearch {
                        rule: Rule::Poc {
                            cvs: p.cvs,
                            target: i64::from(p.value) + i64::from(poc_cnt.min(max)),
                            best: None,
                            later: 0,
                        },
                        capped: poc_cnt > max,
                    },
                    None => RecoverySearch {
                        rule: Rule::Unknown,
                        capped: true,
                    },
                })
            }
            _ => None,
        }
    }

    /// Fenêtre non résolue, même une fois R rendue : compte au-delà de
    /// [`MAX_RECOVERY_FRAMES`], ou POC du point inconnu.
    #[must_use]
    pub fn capped(&self) -> bool {
        self.capped
    }

    /// Prend en compte l'image de rang `idx` (`reference` : l'un de ses champs sert de référence) ;
    /// rend le rang de R dès qu'il est certain. Ne plus appeler ensuite.
    ///
    /// HEVC : R absente (aucune image de ce POC) n'est sûre qu'à la séquence suivante (dont la 1re
    /// image est alors R, si rien n'a dépassé le POC cherché) ou quand trop d'images l'ont déjà
    /// dépassé pour qu'une plus proche puisse encore venir ([`MAX_REORDER`]). Une image de POC
    /// inconnu ne compte pas.
    pub fn see(&mut self, idx: u32, reference: bool, poc: Option<Poc>) -> Option<u32> {
        match &mut self.rule {
            Rule::Unknown | Rule::Frames { left: 0 } => Some(idx),
            Rule::Frames { left } => {
                *left -= u32::from(reference);
                None
            }
            Rule::Poc {
                cvs,
                target,
                best,
                later,
            } => {
                let p = poc?;
                let found = best.map(|b| b.1);
                if p.cvs != *cvs {
                    return Some(found.unwrap_or(idx));
                }
                let value = i64::from(p.value);
                if value == *target {
                    return Some(idx);
                }
                if value > *target {
                    if best.is_none_or(|(b, _)| p.value < b) {
                        *best = Some((p.value, idx));
                    }
                    *later += 1;
                    if *later > MAX_REORDER {
                        return best.map(|b| b.1);
                    }
                }
                None
            }
        }
    }
}

/// Images de POC compris entre celui du point et celui de R (exclu), vues dans l'ordre de décodage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Before {
    cvs: u32,
    point: i64,
    target: i64,
    /// Rang qui suit la dernière.
    end: u32,
    /// Images vues de POC au moins égal à `target`.
    later: u8,
    settled: bool,
}

/// Fenêtre d'un point de reprise pour un index rangé en ordre de décodage (ES brut) : R, ou, en
/// HEVC, la fin des images sorties avant R mais décodées après elle, que §D.3.8 ne garantit pas.
/// En H.264, sans POC, R seule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecodeOrderSearch {
    search: RecoverySearch,
    r: Option<u32>,
    before: Option<Before>,
}

impl DecodeOrderSearch {
    /// Comme [`RecoverySearch::of`].
    #[must_use]
    pub fn of(meta: &AuMeta) -> Option<DecodeOrderSearch> {
        let search = RecoverySearch::of(meta)?;
        let before = match (search.rule, meta.poc) {
            (Rule::Poc { cvs, target, .. }, Some(p)) if target > i64::from(p.value) => {
                Some(Before {
                    cvs,
                    point: i64::from(p.value),
                    target,
                    end: 0,
                    later: 0,
                    settled: false,
                })
            }
            _ => None,
        };
        Some(DecodeOrderSearch {
            search,
            r: None,
            before,
        })
    }

    /// Comme [`RecoverySearch::capped`].
    #[must_use]
    pub fn capped(&self) -> bool {
        self.search.capped()
    }

    /// Prend en compte l'image de rang `idx` ; rend le rang de la fin de la fenêtre dès qu'il est
    /// certain : R vue, et la séquence finie ou trop d'images sorties après R déjà décodées pour
    /// qu'une image sortie avant elle puisse encore venir. Ne plus appeler ensuite.
    pub fn see(&mut self, idx: u32, reference: bool, poc: Option<Poc>) -> Option<u32> {
        if self.r.is_none() {
            self.r = self.search.see(idx, reference, poc);
        }
        if let (Some(b), Some(p)) = (&mut self.before, poc) {
            let value = i64::from(p.value);
            if p.cvs != b.cvs {
                b.settled = true;
            } else if value >= b.target {
                b.later = b.later.saturating_add(1);
                b.settled |= b.later > MAX_REORDER;
            } else if value >= b.point {
                b.end = idx.saturating_add(1);
            }
        }
        self.before
            .is_none_or(|b| b.settled)
            .then(|| self.end())
            .flatten()
    }

    /// Fin de la fenêtre d'après les images vues ; `None` si R ne l'est pas. À la fin du flux, la
    /// bonne.
    #[must_use]
    pub fn end(&self) -> Option<u32> {
        self.r.map(|r| r.max(self.before.map_or(0, |b| b.end)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(clippy::unnecessary_wraps)] // valeur de `AuMeta::poc`
    fn poc(value: i32) -> Option<Poc> {
        Some(Poc { cvs: 1, value })
    }

    fn point(value: Option<Poc>, poc_cnt: i32) -> RecoverySearch {
        RecoverySearch::of(&AuMeta {
            rap: RapClass::PocRecovery {
                poc_cnt,
                broken_link: false,
                exact: true,
            },
            poc: value,
            ..AuMeta::default()
        })
        .unwrap()
    }

    /// Rang de R parmi les images `pocs` (la 1re est le point), et rang où elle est rendue.
    fn run(poc_cnt: i32, pocs: &[Option<Poc>]) -> Option<(u32, u32)> {
        let mut s = point(pocs[0], poc_cnt);
        (0..)
            .zip(pocs)
            .find_map(|(i, &p)| s.see(i, true, p).map(|r| (r, i)))
    }

    #[ma_trace::covers("SYN.HEVC.RECOVERY.01")]
    #[test]
    fn poc_recovery_finds_the_picture() {
        let p = |v: &[i32]| v.iter().map(|&v| poc(v)).collect::<Vec<_>>();
        assert_eq!(run(0, &p(&[10])), Some((0, 0)));
        // L'image de POC 13 suit une image de POC plus grand.
        assert_eq!(run(3, &p(&[10, 14, 12, 11, 13])), Some((4, 4)));
        // Compte négatif : R est une image de tête du point, ou lui-même à défaut.
        assert_eq!(run(-1, &p(&[10, 8, 9])), Some((2, 2)));
        // Aucune image de ce POC : la suivante en ordre de sortie, sûre à la séquence suivante…
        let mut v = p(&[10, 16, 14, 18]);
        assert_eq!(run(3, &v), None);
        v.push(Some(Poc { cvs: 2, value: 0 }));
        assert_eq!(run(3, &v), Some((2, 4)));
        // … ou quand 16 images l'ont dépassée.
        let far: Vec<i32> = [10].into_iter().chain((0..20).map(|k| 14 + k)).collect();
        assert_eq!(run(3, &p(&far)), Some((1, 16)));
        // Rien au-delà du POC cherché : la 1re image de la séquence suivante.
        let next = [poc(10), poc(11), Some(Poc { cvs: 2, value: 0 })];
        assert_eq!(run(5, &next), Some((2, 2)));
        // POC inconnus : passés ; celui du point : jamais résolu.
        assert_eq!(run(1, &[poc(10), None, poc(11)]), Some((2, 2)));
        assert_eq!(run(1, &[None, poc(11)]), Some((0, 0)));
        assert!(point(None, 1).capped());
        assert!(!point(poc(0), 256).capped());
        assert!(point(poc(0), 257).capped());
        // Extrêmes : aucune panique.
        assert_eq!(run(i32::MIN, &p(&[i32::MIN, i32::MAX])), None);
        assert_eq!(run(i32::MAX, &p(&[i32::MAX, i32::MIN])), None);
    }

    #[test]
    fn frame_recovery_counts_reference_pictures() {
        let mut s = RecoverySearch::of(&AuMeta {
            rap: RapClass::Recovery {
                frame_cnt: 2,
                broken_link: false,
            },
            ..AuMeta::default()
        })
        .unwrap();
        let refs = [true, false, true, false];
        let r = (0..).zip(refs).find_map(|(i, r)| s.see(i, r, None));
        assert_eq!(r, Some(3));
        assert_eq!(RecoverySearch::of(&AuMeta::default()), None);
    }
}
