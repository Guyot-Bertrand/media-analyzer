//! Époques PCR d'un programme (spec M8-0 §6.1) : intervalles du fichier où l'horloge du programme
//! est continue. Elles ne servent que de bornes en position (une piste ne reçoit jamais ce qui
//! précède ou suit une rupture), jamais de repère de temps.
//!
//! Une nouvelle époque commence au PCR qui porte `discontinuity_indicator`, qui recule, ou qui
//! avance de plus de 100 ms (tolérance de 2.3 de TR 101 290) au-delà de l'avance attendue au
//! débit de l'époque en cours. Chaque PCR coûte O(1) : l'époque ne retient que son premier et
//! son dernier PCR.

use std::collections::BTreeMap;

/// Tolérance sur l'avance du PCR, en ticks de 27 MHz (100 ms).
const TOLERANCE_TICKS: i128 = 2_700_000;

/// Époque d'un programme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Epoch {
    pub program: u16,
    /// Rang de l'époque dans le programme (0, 1, …).
    pub n: u32,
    /// Offset du premier PCR de l'époque.
    pub first_offset: u64,
    /// `None` : époque ouverte (la dernière, pendant l'indexation).
    pub end_offset: Option<u64>,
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
    /// Avance à chaque changement (nouvelle époque), pour ne republier que si nécessaire.
    generation: u64,
}

impl Epochs {
    /// PCR (27 MHz, déroulé) du programme vu à `offset`.
    pub fn see_pcr(&mut self, program: u16, offset: u64, pcr: i64, discontinuity: bool) {
        let new_epoch = match self.open.get(&program) {
            None => true,
            Some(t) => discontinuity || Self::breaks(t, offset, pcr),
        };
        if new_epoch {
            let list = self.by_program.entry(program).or_default();
            if let Some(last) = list.last_mut() {
                last.end_offset = Some(offset);
            }
            list.push(Epoch {
                program,
                n: u32::try_from(list.len()).unwrap_or(u32::MAX),
                first_offset: offset,
                end_offset: None,
            });
            self.open.insert(
                program,
                Track {
                    first: (offset, pcr),
                    last: (offset, pcr),
                },
            );
            self.generation += 1;
        } else if let Some(t) = self.open.get_mut(&program) {
            t.last = (offset, pcr);
        }
    }

    /// Le PCR recule, ou avance de plus de la tolérance au-delà de l'avance attendue au débit
    /// de l'époque (connu dès que l'époque compte deux PCR).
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
        (i128::from(pcr - c1) - expected).abs() > TOLERANCE_TICKS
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

    pub(crate) fn generation(&self) -> u64 {
        self.generation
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

    #[test]
    fn pcr_discontinuity_opens_epoch() {
        let mut e = Epochs::default();
        run(&mut e, 5);
        e.see_pcr(P, 5000, 5 * STEP, true);
        let l = e.of_program(P);
        assert_eq!(l.len(), 2);
        assert_eq!((l[1].n, l[1].first_offset), (1, 5000));
        assert_eq!(l[0].end_offset, Some(5000));
    }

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

    #[test]
    fn pcr_small_jitter_keeps_epoch() {
        let mut e = Epochs::default();
        run(&mut e, 5);
        e.see_pcr(P, 5000, 5 * STEP + 1_080_000, false); // +40 ms
        assert_eq!(e.of_program(P).len(), 1);
        e.see_pcr(P, 6000, 6 * STEP + 1_080_000, false);
        assert_eq!(e.of_program(P).len(), 1);
    }

    #[test]
    fn pcr_jump_forward_opens_epoch() {
        let mut e = Epochs::default();
        run(&mut e, 5);
        e.see_pcr(P, 5000, 5 * STEP + 54_000_000, false); // +2 s
        assert_eq!(e.of_program(P).len(), 2);
    }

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
    }
}
