//! CPB naïf : tout le flux est connu d'avance, chaque image a sa ligne, et le contenu se compte en
//! additionnant ce que chacune y a encore. Écrit d'après H.264 §C.1 et §C.3, H.265 §C.2, §C.4 et
//! équations D-1 et D-2, avant `src/` et sans rien en reprendre.
//!
//! Aucune tolérance : l'annexe C calcule « avec des valeurs réelles ». Tout est compté en
//! 1 / (90 000 × `BitRate` × dénominateur du tick) s, où chaque instant est entier.

/// Un test : `BitRate`, `CpbSize`, `cbr_flag`, tick, longueur du délai de retrait.
#[derive(Debug, Clone, Copy)]
pub struct Test {
    pub rate: i128,
    pub size: i128,
    pub cbr: bool,
    pub tick: (i128, i128),
    pub delay_bits: u32,
    pub low_delay: bool,
}

/// `buffering_period` : délai et décalage en 90 kHz ; raccord : `au_cpb_removal_delay_delta_minus1` + 1
/// si `concatenation_flag` = 1.
#[derive(Debug, Clone, Copy)]
pub struct Period {
    pub delay: i128,
    pub offset: i128,
    pub splice: Option<i128>,
}

#[derive(Debug, Clone, Copy)]
pub struct Picture {
    pub bits: i128,
    pub period: Option<Period>,
    /// `cpb_removal_delay`, ou `au_cpb_removal_delay_minus1` + 1, tel que codé.
    pub removal: i128,
    pub output: i128,
    /// Ni `TemporalId` = 0, ni référence des délais (H.265 : `prevNonDiscardablePic`).
    pub discardable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Times {
    pub start: i128,
    pub end: i128,
    pub nominal: i128,
    pub removal: i128,
    pub output: i128,
}

/// (règle, image, valeur) : bits, ticks de 27 MHz ou périodes de 90 kHz, arrondis en s'éloignant de 0.
pub type Fault = (&'static str, u32, i64);

#[derive(Debug, Default)]
pub struct Result {
    /// Unités par seconde.
    pub unit: i128,
    pub times: Vec<Times>,
    pub faults: Vec<Fault>,
    /// Octets avant et après chaque retrait, arrondis vers le haut.
    pub levels: Vec<(u64, u64)>,
}

fn ceil(a: i128, b: i128) -> i128 {
    -(-a).div_euclid(b)
}

#[allow(clippy::too_many_lines)] // une étape du texte après l'autre
pub fn simulate(t: &Test, pictures: &[Picture]) -> Result {
    let unit = 90_000 * t.rate * t.tick.1;
    let (khz90, bit, tc) = (unit / 90_000, unit / t.rate, t.tick.0 * unit / t.tick.1);
    let mut out = Result {
        unit,
        ..Result::default()
    };
    let mut fault = |id, n: usize, value: i128| {
        out.faults
            .push((id, u32::try_from(n).unwrap(), i64::try_from(value).unwrap()));
    };

    // Délais déroulés (D-1, D-2 ; H.264 : reste d'un compteur modulo 2^longueur).
    let mut values = vec![0; pictures.len()];
    let mut msbs = vec![0; pictures.len()];
    for n in 1..pictures.len() {
        let prev = (0..n).rev().find(|&m| !pictures[m].discardable).unwrap();
        msbs[n] = if pictures[prev].period.is_some() {
            // Un délai nul ne peut pas suivre une mise en buffer : le compteur a bouclé.
            i128::from(pictures[n].removal == 0) << t.delay_bits
        } else if pictures[n].removal <= pictures[prev].removal {
            msbs[prev] + (1 << t.delay_bits)
        } else {
            msbs[prev]
        };
        values[n] = msbs[n] + pictures[n].removal;
    }

    let mut times: Vec<Times> = Vec::new();
    for (n, p) in pictures.iter().enumerate() {
        // Dernière mise en buffer : celle de l'image, et celle d'avant.
        let current = pictures[..=n].iter().rposition(|p| p.period.is_some());
        let period = pictures[current.unwrap()].period.unwrap();
        let anchor = pictures[..n].iter().rposition(|p| p.period.is_some());
        let nominal = match (anchor, p.period) {
            (None, _) => period.delay * khz90,
            (
                Some(_),
                Some(Period {
                    splice: Some(delta),
                    delay,
                    ..
                }),
            ) => {
                let kept = (0..n).rev().find(|&m| !pictures[m].discardable).unwrap();
                let last = times[n - 1];
                let one = times[kept].nominal + tc * delta;
                let ticks = ceil(delay * khz90 + last.end - last.nominal, tc);
                one.max(last.nominal + tc * ticks)
            }
            (Some(m), _) => times[m].nominal + tc * values[n],
        };
        let start = if n == 0 {
            0
        } else if t.cbr {
            times[n - 1].end
        } else {
            let lead = if p.period.is_some() {
                period.delay
            } else {
                period.delay + period.offset
            };
            times[n - 1].end.max(nominal - lead * khz90)
        };
        let end = start + p.bits * bit;
        let removal = if t.low_delay && nominal < end {
            nominal + tc * ceil(end - nominal, tc)
        } else {
            nominal
        };
        if !t.low_delay && nominal < end {
            fault(
                "buf-cpb-underflow",
                n,
                ceil((end - nominal) * 27_000_000, unit),
            );
        }
        if let Some(q) = p.period {
            if q.delay == 0 || q.delay * t.rate > 90_000 * t.size {
                fault("buf-cpb-initial-range", n, q.delay);
            }
            if n > 0 {
                // t_g,90
                let gap = nominal - times[n - 1].end;
                let (low, high) = (gap.div_euclid(khz90), ceil(gap, khz90));
                if q.delay > high {
                    fault("buf-cpb-initial-delay", n, q.delay - high);
                } else if t.cbr && q.delay < low {
                    fault("buf-cpb-initial-delay", n, q.delay - low);
                }
            }
        }
        times.push(Times {
            start,
            end,
            nominal,
            removal,
            output: removal + tc * p.output,
        });
    }

    for n in 0..times.len() {
        let at = times[n].removal;
        // Bits des images pas encore retirées, dans l'ordre de décodage.
        let content = |from: usize| -> i128 {
            times[from..]
                .iter()
                .map(|a| (at.min(a.end) - a.start).max(0))
                .sum()
        };
        // L'image `n` peut être incomplète à son retrait : la suite traverse le CPB sans l'occuper.
        let (before, after) = (content(n), content(n + 1));
        if before > t.size * bit {
            fault("buf-cpb-overflow", n, ceil(before, bit));
        }
        let bytes = |c| u64::try_from(ceil(c, 8 * bit)).unwrap();
        out.levels.push((bytes(before), bytes(after)));
    }
    out.times = times;
    out.faults.sort_unstable();
    out
}
