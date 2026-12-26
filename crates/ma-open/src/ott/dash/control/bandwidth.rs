//! Débit d'une Representation (`DASH.CHECK.09`) : [`check_bandwidth`] et débit moyen.

use ma_dash::Nanos;

use super::NS;

/// Segment d'une Representation, pour le débit : instants entiers dans l'unité de l'appelant.
pub(super) struct Timed {
    pub(super) segment: u64,
    pub(super) start: u64,
    pub(super) duration: u64,
    pub(super) size: Option<u64>,
}

/// Valeurs hors des entiers du calcul.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Overflow;

/// `@bandwidth` selon sa définition (ISO/IEC 23009-1 §5.3.5.2) : livrée à `bw` b/s à partir de
/// n'importe quel début de segment `i`, avec `buffer` d'avance, la Representation a reçu tout
/// segment `j ≥ i` avant sa fin. Avec `B(j)` les bits cumulés :
/// `B(j) − B(i−1) ≤ bw · (fin(j) − début(i) + buffer)` ; une passe, avec le minimum courant de
/// `B(i−1) − bw · début(i)`. Rend le 1er segment `j` en défaut, et le débit qu'il demande depuis
/// le début le plus défavorable. Un segment de taille inconnue coupe le calcul, qui reprend après
/// lui. Entiers vérifiés, dans une unité d'au moins 2^29 par seconde (`buffer` y est arrondi par
/// excès).
pub(super) fn check_bandwidth(
    timed: &[Timed],
    timescale: u32,
    bw: u64,
    buffer: Nanos,
) -> Result<Option<(u64, u64)>, Overflow> {
    let timescale = timescale.max(1);
    let factor = i128::from((NS / timescale).max(1));
    let unit = i128::from(timescale) * factor;
    let buffer = (i128::from(buffer.0) * unit + i128::from(NS) - 1) / i128::from(NS);
    // Instants du MPD arrondis à la nanoseconde : 2 ns d'incertitude.
    let slack = if timescale == NS { 2 } else { 0 };
    let bw = i128::from(bw);
    let mut bits = 0i128;
    // Plus petit `B(i−1)·unité − bw·début(i)`, avec ce `B(i−1)` et ce début.
    let mut low: Option<(i128, i128, i128)> = None;
    for s in timed {
        let Some(size) = s.size else {
            (bits, low) = (0, None);
            continue;
        };
        let start = i128::from(s.start) * factor;
        let end = start + i128::from(s.duration) * factor + buffer + slack;
        let level = |bits: i128, at: i128| {
            let paid = bw.checked_mul(at).ok_or(Overflow)?;
            bits.checked_mul(unit)
                .and_then(|b| b.checked_sub(paid))
                .ok_or(Overflow)
        };
        let here = level(bits, start)?;
        let (floor, before, from) = match low {
            Some(l) if l.0 <= here => l,
            _ => (here, bits, start),
        };
        low = Some((floor, before, from));
        bits += i128::from(size) * 8;
        if level(bits, end)? > floor {
            let span = (end - from).max(1);
            let asked = (bits - before).checked_mul(unit).ok_or(Overflow)?;
            let needed = u64::try_from((asked + span - 1) / span).unwrap_or(u64::MAX);
            return Ok(Some((s.segment, needed)));
        }
    }
    Ok(None)
}

/// Débit moyen (b/s) des segments de taille connue.
pub(super) fn average(timed: &[Timed], timescale: u32) -> Option<u64> {
    let (bits, ticks) = timed.iter().fold((0u128, 0u128), |(b, t), s| match s.size {
        Some(size) => (b + u128::from(size) * 8, t + u128::from(s.duration)),
        None => (b, t),
    });
    let per_second = bits.checked_mul(u128::from(timescale.max(1)))?;
    u64::try_from(per_second.checked_div(ticks)?).ok()
}

#[cfg(test)]
mod tests {
    use ma_trace::covers;

    use super::*;

    fn timed(all: &[(u64, Option<u64>)]) -> Vec<Timed> {
        let mut start = 0;
        (1u64..)
            .zip(all)
            .map(|(segment, &(duration, size))| {
                let s = Timed {
                    segment,
                    start,
                    duration,
                    size,
                };
                start += duration;
                s
            })
            .collect()
    }

    /// Définition appliquée depuis **tout** début de segment : comparée à l'énoncé, terme à terme.
    #[covers("DASH.CHECK.09")]
    #[test]
    fn bandwidth_matches_the_definition() {
        let mut x = 7u64;
        let mut next = |n: u64| {
            x = x
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695);
            (x >> 33) % n
        };
        let mut seen = [0u32; 2];
        for _ in 0..500 {
            let all: Vec<_> = (0..12).map(|_| (1 + next(4), Some(next(1000)))).collect();
            let t = timed(&all);
            let bw = 1500 + next(2000);
            let expected = (0..t.len()).find(|&j| {
                (0..=j).any(|i| {
                    let bits: u64 = t[i..=j].iter().map(|s| s.size.unwrap() * 8).sum();
                    // `minBufferTime` : 1 s ; instants en secondes.
                    bits > bw * (t[j].start + t[j].duration - t[i].start + 1)
                })
            });
            let got = check_bandwidth(&t, 1, bw, Nanos(1_000_000_000)).unwrap();
            assert_eq!(got.map(|g| g.0), expected.map(|j| t[j].segment));
            if let Some((_, needed)) = got {
                assert!(needed > bw);
            }
            seen[usize::from(got.is_some())] += 1;
        }
        assert!(seen.iter().all(|n| *n > 50), "{seen:?}");
    }

    /// Taille inconnue : le calcul reprend après elle ; valeurs extrêmes : dites, sans panique.
    #[covers("DASH.CHECK.09")]
    #[test]
    fn bandwidth_restarts_and_never_overflows() {
        let s = Nanos(0);
        // 100 octets par seconde pour 800 b/s, puis 101.
        let t = timed(&[(1, Some(100)), (1, None), (1, Some(100)), (1, Some(101))]);
        assert_eq!(check_bandwidth(&t, 1, 800, s), Ok(Some((4, 804))));
        let t = timed(&[(1, Some(101)), (1, None)]);
        assert_eq!(check_bandwidth(&t, 1, 800, s), Ok(Some((1, 808))));
        assert_eq!(average(&t, 1), Some(808));
        let huge = [Timed {
            segment: 0,
            start: u64::MAX,
            duration: u64::MAX,
            size: Some(u64::MAX),
        }];
        for scale in [0, 1, NS, u32::MAX] {
            assert_eq!(
                check_bandwidth(&huge, scale, u64::MAX, Nanos(u64::MAX)),
                Err(Overflow)
            );
        }
        assert_eq!(average(&timed(&[(0, Some(1))]), 1), None);
    }
}
