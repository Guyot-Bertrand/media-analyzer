//! T-STD naïf : tout le flux est connu d'avance, chaque octet a sa ligne dans une table, et les
//! occupations se comptent en cherchant les octets encore présents. Écrit d'après H.222.0 §2.4.2,
//! §2.14.3.1 et §2.17.2, avant `src/` et sans rien en reprendre que les types d'entrée.
//!
//! Lecture du texte, la plus favorable au flux :
//! - un octet sort d'un buffer au plus tôt : dès son entrée si rien ne le précède, sinon la durée d'un
//!   octet après la sortie du précédent ; à l'instant de sa sortie, il occupe encore le buffer ;
//! - une faute doit rester vraie si les instants donnés, arrondis au tick, se trompent d'un tick : la
//!   marge d'un octet y suffit, sauf aux très hauts débits, où l'occupation se lit un peu plus tard ;
//! - la tolérance s'ajoute à ce tick ;
//! - une image non jugée n'a pas d'instant sûr : elle part dès que possible.

use ma_buffer::{Au, Entry, Transfer, TstdParams};

/// Bits d'un octet × ticks par seconde.
const BYTE: i128 = 8 * 27_000_000;
const SECOND: i128 = 27_000_000;
const NEVER: i128 = i128::MAX / 8;

#[derive(Debug, Clone, Default)]
pub struct Flow {
    pub packets: Vec<Entry>,
    /// Paquet après lequel l'image est annoncée, et l'image.
    pub aus: Vec<(usize, Au)>,
    /// (premier octet, dernier octet, t0, t1).
    pub schedule: Vec<(u64, u64, i64, i64)>,
}

/// (règle, image, valeur).
pub type Fault = (&'static str, u32, i64);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Result {
    /// (instant, octets).
    pub tb: Vec<(i64, u64)>,
    /// Triés.
    pub mb: Vec<(i64, u64)>,
    pub eb: Vec<(i64, u64)>,
    /// Triées.
    pub faults: Vec<Fault>,
    /// (image, octets de TB, MB et EB à son retrait), pour celles retirées à leur instant de décodage. TB : juste
    /// avant cet instant. MB et EB : cet instant compris ; l'octet qui attend une place dans EB est dans MB.
    pub held: Vec<(u32, [u64; 3])>,
}

fn i(v: usize) -> i128 {
    i128::try_from(v).unwrap()
}

fn u(v: usize) -> u64 {
    u64::try_from(v).unwrap()
}

/// Octets d'une liste (sorties croissantes) encore présents à l'instant `x`.
fn present(exits: &[i128], x: i128) -> usize {
    exits.len() - exits.partition_point(|&e| e < x)
}

#[allow(clippy::too_many_lines, clippy::many_single_char_names)] // les lettres du texte
pub fn simulate(p: &TstdParams, flow: &Flow) -> Result {
    let rbx = match p.transfer {
        Transfer::Leak { rbx } => i128::from(rbx),
        Transfer::Schedule => 1,
    };
    let rx = i128::from(p.rx);
    // Tous les instants sont des entiers à cette échelle.
    let s = 187 * rx * rbx;
    let tick = |t: i128| i64::try_from(t.div_euclid(s)).unwrap();
    let (tau_x, tau_b) = (BYTE * s / rx, BYTE * s / rbx);
    let slack = p.tolerance;
    let (late_ok, stay_ok, span_ok) = (
        (i128::from(slack.late) + 1) * s,
        (i128::from(p.max_delay) + i128::from(slack.delay) + 1) * s,
        (i128::from(slack.span) + 1) * s,
    );
    let second = SECOND * s + span_ok;
    let tb_wait = (span_ok - tau_x).max(0);
    let mb_wait = match p.transfer {
        // Entre l'entrée du premier bit d'un octet et celle du dernier, MB se vide aussi.
        Transfer::Leak { .. } => (span_ok + tau_x - tau_b).max(0),
        // La sortie d'un octet est une date déclarée.
        Transfer::Schedule => span_ok.max(late_ok) + tau_x,
    };
    let mut out = Result::default();

    // TB : tous les octets ; MB : en-têtes PES et charge.
    let mut tb_exits: Vec<i128> = Vec::new();
    let mut tb_in: Vec<i128> = Vec::new();
    let mut tb_start = -NEVER;
    let mut payload_at = Vec::new(); // entrée dans TB
    let mut payload_in = Vec::new(); // entrée dans MB
    // (entrée dans MB, octet de charge qui l'emporte, paquet)
    let mut items: Vec<(i128, usize, usize)> = Vec::new();
    for (n, e) in flow.packets.iter().enumerate() {
        let (t0, t1) = (i128::from(e.t0), i128::from(e.t1));
        let before = present(&tb_exits, t0 * s + tb_wait);
        out.tb.push((e.t0, u(before)));
        let (mut peak, mut longest) = (0, 0);
        let useful = usize::from(e.bytes - e.pes_header - e.payload);
        for b in 0..usize::from(e.bytes) {
            let t = t0 * s + i(b) * (t1 - t0) * (s / 187);
            let last = tb_exits.last().copied().unwrap_or(-NEVER);
            if last <= t {
                tb_start = t;
            }
            let exit = t.max(last + tau_x);
            tb_exits.push(exit);
            tb_in.push(t);
            longest = longest.max(exit - tb_start);
            let held = present(&tb_exits, t + tb_wait);
            peak = peak.max(held);
            if b == 0 {
                out.tb.push((e.t0, u(held)));
            }
            if b + 1 == usize::from(e.bytes) {
                out.tb.push((e.t1, u(held)));
            }
            if e.duplicate || b < useful {
                continue;
            }
            items.push((exit, payload_in.len(), n));
            if b >= useful + usize::from(e.pes_header) {
                payload_at.push(t);
                payload_in.push(exit);
            }
        }
        if peak > usize::try_from(p.tb_bytes).unwrap() {
            let v = i64::try_from(peak).unwrap();
            out.faults.push(("buf-tb-overflow", e.decode_idx, v));
        }
        if longest > second {
            out.faults
                .push(("buf-tb-not-empty", e.decode_idx, tick(longest)));
        }
    }

    // Retraits : au DTS ; une image en retard ou non jugée, dès qu'elle est annoncée.
    let mut removals: Vec<(i128, usize)> = Vec::new(); // (instant, octets retirés en tout)
    for (after, au) in &flow.aus {
        let known = i128::from(flow.packets[*after].t0);
        let t = if au.judged {
            known.max(au.removal.into()) * s
        } else {
            known * s
        };
        let t = t.max(removals.last().map_or(-NEVER, |r| r.0));
        removals.push((t, usize::try_from(au.payload_end).unwrap() + 1));
    }

    // Sorties de MB, donc entrées dans EB.
    let eb = usize::try_from(p.eb_bytes).unwrap();
    let mb = usize::try_from(p.mb_bytes).unwrap();
    let mut exits: Vec<i128> = Vec::new();
    let mut planned = Vec::new();
    for (k, &at) in payload_in.iter().enumerate() {
        let last = exits.last().copied().unwrap_or(-NEVER);
        exits.push(match p.transfer {
            Transfer::Leak { .. } => {
                // Une place dans EB : assez d'octets retirés.
                let room = if k < eb {
                    -NEVER
                } else {
                    removals
                        .iter()
                        .find(|r| r.1 + eb > k)
                        .map_or(NEVER, |r| r.0)
                };
                at.max(last + tau_b).max(room).min(NEVER)
            }
            Transfer::Schedule => {
                let k = u(k);
                let (from, to, t0, t1) =
                    *flow.schedule.iter().find(|w| w.0 <= k && k <= w.1).unwrap();
                let (n, d) = (i128::from(to - from + 1), i128::from(t1 - t0));
                let rank = i128::from(k - from + 1);
                assert_eq!(rank * d * s % n, 0, "intervalle non divisible");
                let plan = i128::from(t0) * s + rank * d * s / n;
                planned.push(plan);
                at.max(plan).max(last)
            }
        });
    }

    // Occupation de MB après chaque octet entré, en-têtes compris.
    let mb_exits: Vec<i128> = items
        .iter()
        .map(|it| exits.get(it.1).copied().unwrap_or(NEVER))
        .collect();
    let mut from = 0;
    while let Some(first) = items.get(from) {
        let n = first.2;
        let to = from + items[from..].iter().take_while(|it| it.2 == n).count();
        out.mb
            .push((tick(first.0), u(present(&mb_exits[..from], first.0))));
        let mut peak = 0;
        for k in from..to {
            peak = peak.max(present(&mb_exits[..=k], items[k].0 + mb_wait));
        }
        let last = items[to - 1].0;
        out.mb
            .push((tick(last), u(present(&mb_exits[..to], last + mb_wait))));
        if peak > mb {
            let v = i64::try_from(peak).unwrap();
            out.faults
                .push(("buf-mb-overflow", flow.packets[n].decode_idx, v));
        }
        from = to;
    }
    if p.mb_must_empty {
        let (mut start, mut longest, mut last) = (-NEVER, 0, -NEVER);
        for (k, &exit) in mb_exits.iter().enumerate() {
            if last <= items[k].0 {
                if longest > second {
                    out.faults.push(("buf-mb-not-empty", 0, tick(longest)));
                }
                (start, longest) = (items[k].0, 0);
            }
            if exit == NEVER {
                break;
            }
            last = exit;
            longest = longest.max(exit - start);
        }
        if longest > second {
            out.faults.push(("buf-mb-not-empty", 0, tick(longest)));
        }
    }

    // EB à chaque retrait, et chaque image.
    let mut gone = 0;
    for (n, (after, au)) in flow.aus.iter().enumerate() {
        let (t, end) = removals[n];
        let entered = |x: i128| exits.partition_point(|&e| e <= x);
        let mut inside = entered(t).saturating_sub(gone);
        if let Transfer::Leak { .. } = p.transfer {
            // L'octet qui profite de ce retrait n'est pas encore entré.
            inside = inside.min(eb);
        } else {
            let sure = entered(t - late_ok).saturating_sub(gone);
            let announced = i128::from(flow.packets[*after].t0) * s;
            // En retard, l'image aurait déjà dû partir : rien de sûr. Annoncée trop tard, elle ne se
            // compte plus.
            if sure > eb && au.judged && au.on_time && announced <= t - late_ok {
                let v = i64::try_from(sure).unwrap();
                out.faults.push(("buf-eb-overflow", au.decode_idx, v));
            }
        }
        if au.judged && t == i128::from(au.removal) * s {
            let both = tb_in.iter().zip(&tb_exits);
            let tb = u(both.filter(|(e, x)| **e < t && t <= **x).count());
            let mut passed = entered(t);
            if let Transfer::Leak { .. } = p.transfer {
                passed = passed.min(gone + eb);
            }
            let mb = items.iter().filter(|it| it.0 <= t && it.1 >= passed);
            let mb = u(mb.count());
            out.held.push((au.decode_idx, [tb, mb, u(inside)]));
        }
        out.eb.push((tick(t), u(inside)));
        out.eb
            .push((tick(t), u((gone + inside).saturating_sub(end))));
        if au.judged {
            let r = i128::from(au.removal) * s;
            let stay = r - payload_at[gone];
            if stay >= stay_ok {
                out.faults.push(("buf-delay", au.decode_idx, tick(stay)));
            }
            let late = exits[end - 1] - r;
            if end - gone > eb {
                let v = i64::try_from(end - gone).unwrap();
                out.faults.push(("buf-au-too-large", au.decode_idx, v));
            } else if au.on_time && !p.low_delay && exits[end - 1] < NEVER {
                let behind = (gone..end)
                    .filter_map(|k| Some(payload_in[k] - planned.get(k)?))
                    .max()
                    .unwrap_or(0);
                if late >= late_ok {
                    out.faults
                        .push(("buf-eb-underflow", au.decode_idx, tick(late)));
                } else if behind >= late_ok {
                    out.faults
                        .push(("buf-mb-underflow", au.decode_idx, tick(behind)));
                }
            }
        }
        gone = end;
    }
    let sure = flow.aus.last().is_none_or(|(_, a)| a.judged && a.on_time);
    if p.transfer == Transfer::Schedule && sure && exits.len() - gone.min(exits.len()) > eb {
        let v = i64::try_from(exits.len() - gone).unwrap();
        let idx = flow.packets.last().unwrap().decode_idx;
        out.faults.push(("buf-eb-overflow", idx, v));
    }
    out.faults.sort_unstable();
    // L'ordre de deux points à un tick près ne compte pas.
    out.mb.sort_unstable();
    out
}
