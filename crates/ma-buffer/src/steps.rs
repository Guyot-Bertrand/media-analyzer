//! Suites d'octets : les octets d'un paquet entrent et sortent à intervalles égaux, ce qui évite de les
//! parcourir un à un.

/// Suite d'instants `t0 + i × step`, `step` ≥ 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Steps {
    pub t0: i128,
    pub step: i128,
}

impl Steps {
    pub(crate) fn at(self, i: u64) -> i128 {
        self.t0 + i128::from(i) * self.step
    }

    /// Nombre d'instants jusqu'à `x` compris.
    pub(crate) fn count(self, x: i128) -> u64 {
        if x < self.t0 {
            0
        } else if self.step == 0 {
            u64::MAX
        } else {
            u64::try_from(div(x - self.t0, self.step))
                .unwrap_or(u64::MAX)
                .saturating_add(1)
        }
    }
}

/// `a / b`, `a` ≥ 0 et `b` > 0. Presque toujours sur 64 bits, où la division est bien plus rapide.
pub(crate) fn div(a: i128, b: i128) -> i128 {
    match (u64::try_from(a), u64::try_from(b)) {
        (Ok(a), Ok(b)) => (a / b).into(),
        _ => a / b,
    }
}

fn div_ceil(a: i128, b: i128) -> i128 {
    div(a + b - 1, b)
}

/// Premier octet `i` pour lequel `b` rattrape `a` (`b.at(i) >= a.at(i)`), `n` au plus.
pub(crate) fn catch_up(a: Steps, b: Steps, n: u64) -> u64 {
    if b.t0 >= a.t0 && b.step >= a.step {
        0
    } else if b.step <= a.step {
        n
    } else {
        u64::try_from(div_ceil(a.t0 - b.t0, b.step - a.step)).map_or(n, |i| i.min(n))
    }
}

/// Durée sans que le buffer se vide, pour `n` octets qui entrent aux instants `arrive` et sortent aux
/// instants `max(leave, arrive)`.
///
/// `start` : début de la période en cours, mis à jour. `empty` : le buffer était vide à l'entrée du
/// premier octet. Un octet qui entre quand le précédent est sorti commence une période. Rend la plus
/// longue de celles qui touchent ces octets, exacte si elle dépasse `limit`, et sa fin.
pub(crate) fn busy(
    start: &mut i128,
    empty: bool,
    leave: Steps,
    arrive: Steps,
    n: u64,
    limit: i128,
) -> (i128, i128) {
    let exit = |i| leave.at(i).max(arrive.at(i));
    let end = exit(n - 1);
    // L'octet i ≥ 1 entre dans un buffer vide si `i × gain >= behind`.
    let gain = arrive.step - leave.step;
    let behind = leave.t0 - arrive.t0 - leave.step;
    let last = i128::from(n - 1);
    let newest = if gain >= 0 {
        if last * gain >= behind { last } else { 0 }
    } else if behind > 0 {
        0
    } else {
        div(-behind, -gain).min(last)
    };
    if newest == 0 {
        if empty {
            *start = arrive.t0;
        }
        return (end - *start, end);
    }
    let mut old = (i128::MIN, 0);
    if !empty && end - *start > limit {
        let first = if gain > 0 && behind > gain {
            div_ceil(behind, gain)
        } else {
            1
        };
        let gone = exit(u64::try_from(first - 1).unwrap_or(0));
        old = (gone - *start, gone);
    }
    *start = arrive.at(u64::try_from(newest).unwrap_or(0));
    old.max((end - *start, end))
}
