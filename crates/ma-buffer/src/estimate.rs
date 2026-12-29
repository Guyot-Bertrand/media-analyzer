//! CPB estimé (BUF.EST.01) : ce que le flux ne déclare pas est supposé, et dit comme tel.
//!
//! Les bits entrent au débit supposé tant que le buffer n'est pas plein : il ne déborde donc jamais, et
//! le seul constat possible, une information, est l'image qui n'est pas entière à son retrait.

use ma_core::facts::HrdRate;
use ma_core::{STAMP_TOLERANCE, TICKS_PER_SECOND, UnjudgedWhy};

use crate::wire::{Wire, open, seal, wire};
use crate::{Buf, NoModel, Sink, messages};

/// Hypothèses d'une estimation, à montrer avec elle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Assumptions {
    /// Débit d'entrée, en bits par seconde, et taille du buffer, en bits.
    pub rate: u64,
    pub size: u64,
    /// Tirés du HRD NAL ; sinon, valeurs par défaut du niveau.
    pub declared: bool,
    /// Attente avant le premier retrait, en ticks de 27 MHz : le remplissage, d'une seconde au plus.
    pub start_delay: i64,
}
wire!(Assumptions {
    rate,
    size,
    declared,
    start_delay
});

impl Assumptions {
    /// `declared` : tests du HRD NAL, dont le plus rapide sert. `level` : débit et taille par défaut du
    /// niveau, en bits (H.264 §E.2.2, H.265 §E.3.3). `dated` : les images ont un instant de décodage,
    /// porté ou déduit d'une cadence.
    pub fn new(
        declared: &[HrdRate],
        level: Option<(u64, u64)>,
        dated: bool,
    ) -> Result<Assumptions, NoModel> {
        if !dated {
            return Err(NoModel::UnknownRate);
        }
        let real = declared
            .iter()
            .map(|r| (r.bit_rate, r.cpb_size))
            .filter(|&(rate, size)| rate > 0 && size > 0)
            .max();
        let (rate, size) = real.or(level).ok_or(NoModel::UnknownLevel)?;
        if rate == 0 || size == 0 {
            return Err(NoModel::LevelLimit);
        }
        let full =
            u128::from(size) * u128::from(TICKS_PER_SECOND.unsigned_abs()) / u128::from(rate);
        Ok(Assumptions {
            rate,
            size,
            declared: real.is_some(),
            start_delay: i64::try_from(full).map_or(TICKS_PER_SECOND, |t| t.min(TICKS_PER_SECOND)),
        })
    }
}

/// Bits × ticks par seconde : le contenu s'y compte sans arrondi.
const BIT: i128 = TICKS_PER_SECOND as i128;

const VERSION: u32 = u32::from_le_bytes(*b"est1");

/// Simulation d'un CPB supposé.
#[derive(Debug, Clone)]
pub struct EstimatedCpb {
    a: Assumptions,
    s: State,
}

#[derive(Debug, Clone, Copy, Default)]
struct State {
    /// Dernier retrait.
    last: Option<i64>,
    /// Contenu après lui ; négatif : ce qu'une image en retard doit encore recevoir.
    fill: i128,
}
wire!(State { last, fill });

impl EstimatedCpb {
    #[must_use]
    pub fn new(a: Assumptions) -> EstimatedCpb {
        EstimatedCpb {
            a,
            s: State::default(),
        }
    }

    /// Image suivante, dans l'ordre de décodage, de `bits` bits et retirée à `removal` (27 MHz). Un
    /// instant qui recule fait repartir l'estimation.
    pub fn push(&mut self, bits: u64, removal: i64, decode_idx: u32, out: &mut dyn Sink) {
        let size = i128::from(self.a.size) * BIT;
        let rate = i128::from(self.a.rate);
        let step = self.s.last.map(|t| i128::from(removal) - i128::from(t));
        if step.is_some_and(|d| d < 0) {
            out.unjudged(UnjudgedWhy::ClockBreak, decode_idx, removal);
        }
        let (fill, step) = match step {
            Some(d) if d >= 0 => (self.s.fill, d),
            _ => {
                let start = removal.saturating_sub(self.a.start_delay);
                out.level(Buf::Estimated, start, 0);
                (0, self.a.start_delay.into())
            }
        };
        let fill = fill.saturating_add(rate.saturating_mul(step)).min(size);
        out.held(Buf::Estimated, decode_idx, Some(bytes(fill)));
        out.level(Buf::Estimated, removal, bytes(fill));
        let fill = fill.saturating_sub(i128::from(bits) * BIT);
        out.level(Buf::Estimated, removal, bytes(fill));
        // Le dernier bit entre quand le manque est comblé.
        let late = -fill.div_euclid(rate);
        if late > STAMP_TOLERANCE.into() {
            let late = i64::try_from(late).unwrap_or(i64::MAX);
            out.fault(&messages::ESTIMATED_UNDERFLOW, decode_idx, removal, late);
        }
        self.s = State {
            last: Some(removal),
            fill,
        };
    }

    #[must_use]
    pub fn save(&self) -> Vec<u8> {
        seal(VERSION, |out| {
            self.a.put(out);
            self.s.put(out);
        })
    }

    /// `None` : octets abîmés, ou écrits par une autre version.
    #[must_use]
    pub fn restore(b: &[u8]) -> Option<EstimatedCpb> {
        let mut from = open(VERSION, b)?;
        let a = Assumptions::get(&mut from)?;
        let s = State::get(&mut from)?;
        (from.is_empty() && a.rate > 0).then_some(EstimatedCpb { a, s })
    }
}

/// Octets, vers le haut ; 0 pour un manque.
fn bytes(fill: i128) -> u64 {
    let n = -(-fill.max(0)).div_euclid(8 * BIT);
    u64::try_from(n).unwrap_or(u64::MAX)
}
