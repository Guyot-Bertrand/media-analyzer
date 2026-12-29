//! VBV naïf : tout le flux est connu d'avance, et chaque examen refait la somme de ce que chaque image y
//! a apporté. Écrit d'après H.262 annexe C, avant `src/` et sans rien en reprendre.
//!
//! Le temps se compte en 1 / (90 000 × dénominateur du demi-intervalle) s, où chaque instant d'examen et
//! chaque `vbv_delay` est entier. `vbv_delay` est un nombre entier de périodes de 90 kHz : un instant
//! d'arrivée ne vaut qu'à une période près, et une faute doit la dépasser (C.3.1, note).

/// Séquence : taille et débit en bits, demi-période d'image en secondes.
#[derive(Debug, Clone, Copy)]
pub struct Test {
    pub size: i128,
    pub rate: i128,
    pub half: (i128, i128),
    pub low_delay: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct Picture {
    /// Bits de ses en-têtes, code de début d'image compris, puis du reste.
    pub header: i128,
    pub body: i128,
    /// `vbv_delay` ; `None` pour toutes : 0xFFFF.
    pub delay: Option<i128>,
    /// Intervalle jusqu'à l'examen suivant, en demi-périodes.
    pub halves: i128,
}

/// (règle, image, valeur) : bits, ticks de 27 MHz ou bits par seconde, vers le haut.
pub type Fault = (&'static str, u32, i64);

#[derive(Debug, Default)]
pub struct Result {
    pub faults: Vec<Fault>,
    /// Octets avant et après chaque retrait jugé, vers le haut.
    pub levels: Vec<(u64, u64)>,
}

fn ceil(a: i128, b: i128) -> i128 {
    -(-a).div_euclid(b)
}

fn bytes(num: i128, den: i128) -> u64 {
    u64::try_from(ceil(num, 8 * den).max(0)).unwrap()
}

pub fn simulate(t: &Test, p: &[Picture]) -> Result {
    if p[0].delay.is_some() {
        declared(t, p)
    } else {
        at_most(t, p)
    }
}

/// C.3.1 : l'octet final du code de début d'image n entre `vbv_delay`(n) avant son retrait.
fn declared(t: &Test, p: &[Picture]) -> Result {
    let mut out = Result::default();
    let unit = 90_000 * t.half.1;
    let period = t.half.1;
    let half = t.half.0 * 90_000;
    // Retraits, et entrée de la fin de chaque code de début.
    let at: Vec<i128> = (0..p.len())
        .map(|n| p[..n].iter().map(|q| q.halves * half).sum())
        .collect();
    let entry = |n: usize| at[n] - p[n].delay.unwrap() * period;
    // d*(n), et durée de son entrée.
    let last = p.len() - 1;
    let sent = |n: usize| p[n].body + p[n + 1].header;
    let time = |n: usize| entry(n + 1) - entry(n);
    // Bits entrés à l'instant x, en fraction ; tout ce qui précède le premier code y est déjà.
    let arrived = |x: i128| -> (i128, i128) {
        let mut whole = p[0].header;
        for n in 0..last {
            if x >= entry(n + 1) {
                whole += sent(n);
            } else if x > entry(n) {
                return (whole * time(n) + sent(n) * (x - entry(n)), time(n));
            }
        }
        (whole, 1)
    };
    for n in 0..p.len() {
        let id = u32::try_from(n).unwrap();
        let before: i128 = p[..n].iter().map(|q| q.header + q.body).sum();
        let own = p[n].header + p[n].body;
        if n < last {
            if sent(n) * unit > t.rate * (time(n) + period) {
                let rate = ceil(sent(n) * unit, time(n).max(period));
                out.faults
                    .push(("buf-vbv-rate", id, i64::try_from(rate).unwrap()));
            }
            // Dernier bit de l'image : entry(n) + time(n) × body / sent(n).
            let late = (entry(n) - at[n]) * sent(n) + time(n) * p[n].body;
            if late > period * sent(n) {
                let ticks = ceil(late * 27_000_000, sent(n) * unit);
                out.faults
                    .push(("buf-vbv-underflow", id, i64::try_from(ticks).unwrap()));
            }
        }
        // Le débit d'entrée après le dernier code de début n'est pas connu.
        if entry(last) >= at[n] {
            let (num, den) = arrived(at[n]);
            out.levels.push((
                bytes(num - before * den, den),
                bytes(num - (before + own) * den, den),
            ));
        }
        let (num, den) = arrived((at[n] - period).min(entry(last)));
        if num - before * den > t.size * den {
            let (num, den) = arrived(at[n].min(entry(last)));
            let bits = ceil(num - before * den, den);
            out.faults
                .push(("buf-vbv-overflow", id, i64::try_from(bits).unwrap()));
        }
    }
    out
}

/// C.3.2 : le buffer se remplit au débit maximal, et attend quand il est plein. Une demi-période doit
/// apporter un nombre entier de bits.
fn at_most(t: &Test, p: &[Picture]) -> Result {
    let mut out = Result::default();
    let gain = t.rate * t.half.0 / t.half.1;
    assert_eq!(gain * t.half.1, t.rate * t.half.0);
    let mut held = t.size;
    for (n, q) in p.iter().enumerate() {
        let id = u32::try_from(n).unwrap();
        let own = q.header + q.body;
        if t.low_delay && own > t.size {
            // Elle ne sera jamais entière dans le buffer.
            out.faults
                .push(("buf-vbv-overflow", id, i64::try_from(own).unwrap()));
            out.levels.push((bytes(held, 1), 0));
            held = 0;
        } else {
            // Grosse image : nouvel examen toutes les deux demi-périodes (C.7).
            while t.low_delay && held < own {
                held = (held + 2 * gain).min(t.size);
            }
            if held < own {
                let ticks = ceil((own - held) * 27_000_000, t.rate);
                out.faults
                    .push(("buf-vbv-underflow", id, i64::try_from(ticks).unwrap()));
            }
            out.levels.push((bytes(held, 1), bytes(held - own, 1)));
            held -= own;
        }
        for _ in 0..q.halves {
            held = (held + gain).min(t.size);
        }
    }
    out
}
