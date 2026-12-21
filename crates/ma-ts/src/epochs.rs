//! Époques PCR d'un programme (spec M8-0 §6.1) : intervalles du fichier où l'horloge du programme
//! est continue. Elles ne servent que de bornes en position (une piste ne reçoit jamais ce qui
//! précède ou suit une rupture), jamais de repère de temps.
//!
//! Une nouvelle époque commence au PCR qui porte `discontinuity_indicator`, qui recule, ou qui
//! avance de plus d'1 s au-delà de l'avance attendue au débit de l'époque en cours (un flux à
//! débit variable ou un paquetage par rafales avance moins que prévu sans rupture : seul un saut
//! en avant compte). Chaque PCR coûte O(1) : l'époque ne retient que son premier et son dernier
//! PCR. La première époque de chaque programme commence à l'offset 0 : les pistes y rattachent
//! leurs premiers paquets, qui précèdent le premier PCR.
//!
//! Une **discontinuité déclarée** hors bande (ressource segmentée : `EXT-X-DISCONTINUITY`,
//! segment perdu) ouvre une époque **à l'offset du paquet** qui l'atteint ([`Epochs::declare`]),
//! et non au PCR suivant : l'audio et les sections multiplexés avant ce PCR (cas courant en tête
//! de segment HLS) appartiennent à la nouvelle époque. Une rupture, une époque : le PCR suivant
//! du programme l'amorce sans en ouvrir une autre, même s'il porte `discontinuity_indicator`,
//! recule ou saute.
//!
//! Au plus [`MAX_EPOCHS_PER_PROGRAM`] époques par programme : au-delà (fichier hostile, ou plus
//! de 4 096 discontinuités déclarées) plus aucune n'est ouverte, la dernière s'étend jusqu'à la
//! fin.

use std::collections::{BTreeMap, BTreeSet};

use crate::index::MAX_EPOCHS_PER_PROGRAM;

/// Saut en avant du PCR au-delà de l'avance attendue qui ouvre une époque, en ticks de 27 MHz
/// (1 s, comme `SEGMENT_BACKSTEP` de l'index pour les PTS).
const JUMP_TICKS: i128 = 27_000_000;

/// Époques modifiées d'un programme depuis le dernier envoi : (programme, rang de la 1re
/// époque remplacée, époques à partir de ce rang).
pub(crate) type EpochDelta = Vec<(u16, usize, Vec<Epoch>)>;

/// Époque d'un programme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Epoch {
    pub program: u16,
    /// Rang de l'époque dans le programme (0, 1, …).
    pub n: u32,
    /// Offset du premier PCR de l'époque (0 pour la 1re) ; pour une époque ouverte par une
    /// discontinuité déclarée, offset du paquet qui l'atteint.
    pub first_offset: u64,
    /// `None` : époque ouverte (la dernière, pendant l'indexation).
    pub end_offset: Option<u64>,
    /// Offset du dernier PCR de l'époque, connu quand elle se termine (`None` tant qu'elle est
    /// ouverte) : ce qui suit ce PCR et précède la fin peut déjà appartenir à la base suivante.
    pub last_pcr_offset: Option<u64>,
    /// Ouverte par une discontinuité déclarée ([`Epochs::declare`]) : un segment de piste ouvert
    /// avant elle n'y est jamais reporté (voir `tracks`).
    pub declared: bool,
}

/// Dernier PCR vu et premier de l'époque ouverte d'un programme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Track {
    first: (u64, i64),
    last: (u64, i64),
}

/// Époques de tous les programmes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Epochs {
    by_program: BTreeMap<u16, Vec<Epoch>>,
    open: BTreeMap<u16, Track>,
    /// Programmes modifiés depuis le dernier envoi, et nombre d'époques déjà envoyées.
    dirty: BTreeSet<u16>,
    sent: BTreeMap<u16, usize>,
    /// Programmes dont l'époque a été ouverte par une discontinuité déclarée et attend son 1er
    /// PCR : il l'amorce sans en ouvrir une autre.
    armed: BTreeSet<u16>,
}

impl Epochs {
    /// PCR (27 MHz, déroulé) du programme vu à `offset`.
    pub fn see_pcr(&mut self, program: u16, offset: u64, pcr: i64, discontinuity: bool) {
        if !self.armed.is_empty() && self.armed.remove(&program) {
            // 1er PCR de l'époque déclarée : il l'amorce (une rupture, une époque).
            self.open.insert(
                program,
                Track {
                    first: (offset, pcr),
                    last: (offset, pcr),
                },
            );
            return;
        }
        let new_epoch = match self.open.get(&program) {
            None => true,
            Some(t) => discontinuity || Self::breaks(t, offset, pcr),
        };
        if new_epoch {
            let list = self.by_program.entry(program).or_default();
            if list.len() >= MAX_EPOCHS_PER_PROGRAM {
                return;
            }
            if let Some(last) = list.last_mut() {
                last.end_offset = Some(offset);
                last.last_pcr_offset = self.open.get(&program).map(|t| t.last.0);
            }
            list.push(Epoch {
                program,
                n: u32::try_from(list.len()).unwrap_or(u32::MAX),
                first_offset: if list.is_empty() { 0 } else { offset },
                end_offset: None,
                last_pcr_offset: None,
                declared: false,
            });
            self.open.insert(
                program,
                Track {
                    first: (offset, pcr),
                    last: (offset, pcr),
                },
            );
            self.dirty.insert(program);
        } else if let Some(t) = self.open.get_mut(&program) {
            t.last = (offset, pcr);
        }
    }

    /// Discontinuité déclarée atteinte par le paquet d'offset `offset` : une époque du programme
    /// s'ouvre à cet offset ; l'époque close a pour `last_pcr_offset` son dernier PCR. Le PCR
    /// suivant du programme l'amorce sans en ouvrir une autre ([`Epochs::see_pcr`]). Un
    /// programme sans PCR encore vu reçoit sa 1re époque, `[0, offset)`, puis celle-ci.
    ///
    /// Plafond : au plus [`MAX_EPOCHS_PER_PROGRAM`] époques par programme. Au-delà (plus de
    /// 4 096 discontinuités déclarées dans un programme, contre 200 000 segments au plus dans une
    /// playlist), rien n'est ouvert : la dernière époque s'étend jusqu'à la fin. Les vidéos
    /// ouvrent encore un segment de PTS à chaque déclaration et les pistes sur un recul de plus
    /// d'1 s : aucune image n'est alors rendue complète avec des unités des deux côtés d'une
    /// jonction (une unité dont le segment est ambigu rend `NearDiscontinuity`).
    pub(crate) fn declare(&mut self, program: u16, offset: u64) {
        let list = self.by_program.entry(program).or_default();
        if list.is_empty() {
            if offset == 0 {
                return;
            }
            list.push(Epoch {
                program,
                n: 0,
                first_offset: 0,
                end_offset: None,
                last_pcr_offset: None,
                declared: false,
            });
        }
        if list.len() >= MAX_EPOCHS_PER_PROGRAM
            || list.last().is_some_and(|l| l.first_offset >= offset)
        {
            return;
        }
        let last_pcr = self.open.remove(&program).map(|t| t.last.0);
        if let Some(last) = list.last_mut() {
            last.end_offset = Some(offset);
            last.last_pcr_offset = last_pcr;
        }
        list.push(Epoch {
            program,
            n: u32::try_from(list.len()).unwrap_or(u32::MAX),
            first_offset: offset,
            end_offset: None,
            last_pcr_offset: None,
            declared: true,
        });
        self.armed.insert(program);
        self.dirty.insert(program);
    }

    /// Le PCR recule, ou avance de plus d'1 s au-delà de l'avance attendue au débit de l'époque
    /// (connu dès que l'époque compte deux PCR).
    fn breaks(t: &Track, offset: u64, pcr: i64) -> bool {
        let (o1, c1) = t.last;
        if pcr < c1 {
            return true;
        }
        let (o0, c0) = t.first;
        if o1 <= o0 || offset <= o1 || c1 <= c0 {
            return false;
        }
        let expected = i128::from(offset - o1) * i128::from(c1 - c0) / i128::from(o1 - o0);
        i128::from(pcr - c1) - expected > JUMP_TICKS
    }

    /// Époque du programme qui contient `offset`.
    #[must_use]
    pub fn at(&self, program: u16, offset: u64) -> Option<&Epoch> {
        let list = self.by_program.get(&program)?;
        let i = list.partition_point(|e| e.first_offset <= offset);
        let e = list.get(i.checked_sub(1)?)?;
        e.end_offset.is_none_or(|end| offset < end).then_some(e)
    }

    /// Époques du programme, dans l'ordre du fichier.
    #[must_use]
    pub fn of_program(&self, program: u16) -> &[Epoch] {
        self.by_program.get(&program).map_or(&[], Vec::as_slice)
    }

    /// Époques à publier depuis le dernier appel : seules celles qui ont changé (la dernière déjà
    /// envoyée peut avoir reçu sa fin).
    pub(crate) fn take_delta(&mut self) -> EpochDelta {
        let mut out = Vec::new();
        for p in std::mem::take(&mut self.dirty) {
            let list = self.by_program.get(&p).map_or(&[][..], Vec::as_slice);
            let sent = self.sent.insert(p, list.len()).unwrap_or(0);
            let from = sent.saturating_sub(1);
            out.push((p, from, list[from..].to_vec()));
        }
        out
    }

    /// Applique un envoi de [`Epochs::take_delta`] à la copie publiée.
    pub(crate) fn apply(&mut self, delta: EpochDelta) {
        for (p, from, eps) in delta {
            let list = self.by_program.entry(p).or_default();
            list.truncate(from);
            list.extend(eps);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: u16 = 1;
    /// 100 ms de PCR, tous les 1000 octets (80 kbit/s).
    const STEP: i64 = 2_700_000;

    fn run(e: &mut Epochs, n: i64) {
        for i in 0..n {
            e.see_pcr(P, u64::try_from(i).unwrap() * 1000, i * STEP, false);
        }
    }

    #[ma_trace::covers("DATA.ALIGN.01")]
    #[test]
    fn pcr_discontinuity_opens_epoch() {
        let mut e = Epochs::default();
        run(&mut e, 5);
        e.see_pcr(P, 5000, 5 * STEP, true);
        let l = e.of_program(P);
        assert_eq!(l.len(), 2);
        assert_eq!((l[0].first_offset, l[1].n, l[1].first_offset), (0, 1, 5000));
        assert_eq!(l[0].end_offset, Some(5000));
        // Dernier PCR de l'époque close ; aucun pour l'époque ouverte.
        assert_eq!(
            (l[0].last_pcr_offset, l[1].last_pcr_offset),
            (Some(4000), None)
        );
    }

    #[ma_trace::covers("DATA.ALIGN.01")]
    #[test]
    fn pcr_backstep_opens_epoch() {
        let mut e = Epochs::default();
        run(&mut e, 5);
        e.see_pcr(P, 5000, 2 * STEP, false);
        assert_eq!(e.of_program(P).len(), 2);
        // Dès le deuxième PCR, sans débit connu.
        let mut e = Epochs::default();
        e.see_pcr(P, 0, 10 * STEP, false);
        e.see_pcr(P, 1000, 3 * STEP, false);
        assert_eq!(e.of_program(P).len(), 2);
    }

    #[ma_trace::covers("DATA.ALIGN.01")]
    #[test]
    fn pcr_burst_keeps_epoch() {
        let mut e = Epochs::default();
        run(&mut e, 5);
        // Débit variable : avance de 90 % de moins que prévu, puis rattrapage.
        e.see_pcr(P, 5000, 4 * STEP + 270_000, false);
        e.see_pcr(P, 6000, 6 * STEP, false);
        assert_eq!(e.of_program(P).len(), 1);
    }

    #[ma_trace::covers("DATA.ALIGN.01")]
    #[test]
    fn epochs_are_capped_and_published_by_delta() {
        let mut e = Epochs::default();
        let mut shared = Epochs::default();
        for i in 0..10_000u64 {
            e.see_pcr(P, i * 188, 0, true);
            if i % 1000 == 0 {
                shared.apply(e.take_delta());
            }
        }
        shared.apply(e.take_delta());
        assert_eq!(e.of_program(P).len(), MAX_EPOCHS_PER_PROGRAM);
        assert_eq!(shared.of_program(P), e.of_program(P));
        assert_eq!(e.of_program(P)[0].first_offset, 0);
        assert_eq!(e.take_delta().len(), 0);
    }

    #[ma_trace::covers("DATA.ALIGN.01")]
    #[test]
    fn pcr_small_jitter_keeps_epoch() {
        let mut e = Epochs::default();
        run(&mut e, 5);
        e.see_pcr(P, 5000, 5 * STEP + 1_080_000, false); // +40 ms
        assert_eq!(e.of_program(P).len(), 1);
        e.see_pcr(P, 6000, 6 * STEP + 1_080_000, false);
        assert_eq!(e.of_program(P).len(), 1);
    }

    #[ma_trace::covers("DATA.ALIGN.01")]
    #[test]
    fn pcr_jump_forward_opens_epoch() {
        let mut e = Epochs::default();
        run(&mut e, 5);
        e.see_pcr(P, 5000, 5 * STEP + 54_000_000, false); // +2 s
        assert_eq!(e.of_program(P).len(), 2);
    }

    #[ma_trace::covers("SEG.DISC.01")]
    #[test]
    fn declared_epoch_opens_at_offset_and_next_pcr_primes_it() {
        let mut e = Epochs::default();
        run(&mut e, 5);
        e.declare(P, 4500);
        // Le PCR suivant recule, saute et porte `discontinuity_indicator` : une seule époque.
        e.see_pcr(P, 5000, 0, true);
        e.see_pcr(P, 6000, STEP, false);
        let l = e.of_program(P);
        assert_eq!(l.len(), 2, "{l:?}");
        assert_eq!((l[1].first_offset, l[1].declared), (4500, true));
        assert_eq!(
            (l[0].end_offset, l[0].last_pcr_offset),
            (Some(4500), Some(4000))
        );
        // L'époque déclarée se comporte ensuite comme une autre (recul : nouvelle époque).
        e.see_pcr(P, 7000, 0, false);
        assert_eq!(e.of_program(P).len(), 3);
        assert!(!e.of_program(P)[2].declared);
        // Programme sans PCR encore vu : sa 1re époque, puis la déclarée.
        let mut e = Epochs::default();
        e.declare(P, 1000);
        e.see_pcr(P, 1200, 0, false);
        let l = e.of_program(P);
        assert_eq!(l.len(), 2, "{l:?}");
        assert_eq!((l[0].first_offset, l[1].first_offset), (0, 1000));
        e.declare(7, 0);
        assert_eq!(e.of_program(7).len(), 0);
    }

    #[ma_trace::covers("SEG.DISC.01")]
    #[test]
    fn declared_epochs_are_capped() {
        let mut e = Epochs::default();
        e.see_pcr(P, 0, 0, false);
        for i in 1..5000u64 {
            e.declare(P, i * 188);
            e.see_pcr(P, i * 188 + 1, 0, false);
        }
        let l = e.of_program(P);
        assert_eq!(l.len(), MAX_EPOCHS_PER_PROGRAM);
        assert_eq!(l.last().unwrap().end_offset, None);
    }

    #[ma_trace::covers("DATA.ALIGN.01")]
    #[test]
    fn last_epoch_stays_open() {
        let mut e = Epochs::default();
        run(&mut e, 5);
        e.see_pcr(P, 5000, 0, true);
        let l = e.of_program(P);
        assert!(l[0].end_offset.is_some());
        assert_eq!(l[1].end_offset, None);
        assert_eq!(e.at(P, 2500).map(|x| x.n), Some(0));
        assert_eq!(e.at(P, 9_999_999).map(|x| x.n), Some(1));
        assert!(e.at(P, 0).is_some() && e.at(7, 0).is_none());
        assert_eq!(e.of_program(P)[0].first_offset, 0);
    }
}
