//! Ce que disent les instants du HRD : accord avec les horodatages, régularité des sorties.

use std::collections::VecDeque;

use ma_core::{Codec, Rational, STAMP_TOLERANCE, TICKS_PER_SECOND, UnjudgedWhy};

use crate::wire::{Wire, open, seal, wire};
use crate::{HRD_UNITS, HrdTimes, Sink, messages};

/// Dérive permise entre l'horloge du HRD et celle du programme, en millionièmes. H.222.0 §2.4.3.7 les
/// admet différentes, « within the accuracy of their respective clocks », et ne borne que la seconde (30).
pub const STAMP_DRIFT_PPM: i128 = 100;

/// Une période de 90 kHz.
const PERIOD: i128 = 300;

/// Valeurs possibles d'un décalage entre deux horloges, bornes comprises, en unités de [`HrdTimes`].
#[derive(Debug, Clone, Copy)]
struct Window {
    lo: i128,
    hi: i128,
}
wire!(Window { lo, hi });

impl Window {
    /// Décalage que donne un horodatage tronqué à 90 kHz, `loose` unités d'erreur en plus.
    fn of(offset: i128, loose: i128) -> Window {
        Window {
            lo: offset - PERIOD * HRD_UNITS - loose,
            hi: offset + i128::from(STAMP_TOLERANCE) * HRD_UNITS + loose,
        }
    }

    fn and(self, o: Window) -> Option<Window> {
        let (lo, hi) = (self.lo.max(o.lo), self.hi.min(o.hi));
        (lo <= hi).then_some(Window { lo, hi })
    }

    fn widen(self, by: i128) -> Window {
        Window {
            lo: self.lo - by,
            hi: self.hi + by,
        }
    }

    /// Écart de `offset` à cette fenêtre, qu'il manque, en ticks de 27 MHz.
    fn off(self, offset: i128) -> i64 {
        let units = if offset > self.hi {
            offset - self.lo - PERIOD * HRD_UNITS
        } else {
            offset - self.hi + i128::from(STAMP_TOLERANCE) * HRD_UNITS
        };
        nearest(units)
    }
}

/// Ticks de 27 MHz, au plus proche, jamais 0.
fn nearest(units: i128) -> i64 {
    let t = (units + HRD_UNITS / 2).div_euclid(HRD_UNITS);
    let t = if t == 0 { units.signum() } else { t };
    i64::try_from(t).unwrap_or(if t < 0 { i64::MIN } else { i64::MAX })
}

fn drift(units: i128) -> i128 {
    units.abs() * STAMP_DRIFT_PPM / 1_000_000
}

/// Accord des horodatages avec le HRD (H.222.0 §2.4.3.7) : le DTS désigne le retrait nominal, le PTS la
/// sortie nominale, à un décalage près entre les deux horloges.
///
/// Ce décalage n'est pas connu : chaque horodatage juste le borne, et une faute est un horodatage qui
/// n'est compatible avec aucune valeur encore possible.
#[derive(Debug, Clone, Default)]
pub struct StampAgreement {
    s: Agreement,
}

const AGREEMENT: u32 = u32::from_le_bytes(*b"agr2");

/// Un décalage de moins d'images est passager : l'écart était le sien, pas celui du retour à l'heure.
const PASSING: u32 = 32;

#[derive(Debug, Clone, Copy, Default)]
struct Agreement {
    /// Décalages possibles.
    window: Option<Window>,
    /// Ceux qu'indique le dernier horodatage en faute : s'il est confirmé, c'est tout le flux qui s'est
    /// décalé.
    moved: Option<Window>,
    /// Fenêtre d'avant le dernier décalage admis, et combien d'images peuvent encore y revenir.
    before: Option<Window>,
    returns: u32,
    /// Retrait nominal de la dernière image comparée.
    last: i128,
}
wire!(Agreement {
    window,
    moved,
    before,
    returns,
    last
});

impl StampAgreement {
    /// Image suivante, dans l'ordre de décodage. `dts`, `pts` : horodatages portés, déroulés, en ticks de
    /// 27 MHz ; `pts` = `None` pour une image qui n'est pas montrée. Une rupture de l'horloge du
    /// programme se dit par un nouvel objet.
    pub fn push(
        &mut self,
        times: &HrdTimes,
        decode_idx: u32,
        dts: Option<i64>,
        pts: Option<i64>,
        out: &mut dyn Sink,
    ) {
        if times.restarted {
            self.s = Agreement::default();
        }
        let at = i64::try_from(times.nominal.div_euclid(HRD_UNITS)).unwrap_or(i64::MAX);
        let offset = |stamp: i64, of: i128| i128::from(stamp) * HRD_UNITS - of;
        let dts = dts.map(|d| offset(d, times.nominal));
        // Un délai de sortie arrondi en 90 kHz tient déjà dans la fenêtre ; reste la dérive pendant ce délai.
        let pts = pts.zip(times.nominal_output()).map(|(p, output)| {
            let loose = drift(output - times.nominal);
            (offset(p, output), loose)
        });
        // Sans DTS, le PTS en tient lieu.
        let lead = dts.map(|d| (d, Window::of(d, 0)));
        let Some((d, own)) = lead.or_else(|| pts.map(|(p, loose)| (p, Window::of(p, loose))))
        else {
            return;
        };
        let moved = drift(times.nominal - self.s.last);
        self.s.last = times.nominal;
        let Some(window) = self.s.window.map(|w| w.widen(moved)) else {
            self.s.window = Some(own);
            presentation(own, dts.and(pts), decode_idx, at, out);
            return;
        };
        let candidate = self.s.moved.take().map(|w| w.widen(moved));
        self.s.returns = self.s.returns.saturating_sub(1);
        let before = self.s.before.take().filter(|_| self.s.returns > 0);
        self.s.before = before.map(|w| w.widen(moved));
        // Le PTS est resté à l'heure : seul le DTS est faux.
        let on_time = dts
            .and(pts)
            .and_then(|(p, loose)| Window::of(p, loose).and(window));
        // Fenêtre qui juge le PTS.
        let mut by = own;
        if let Some(both) = window.and(own) {
            self.s.window = Some(both);
            by = both;
        } else if let (None, Some(both)) = (on_time, self.s.before.and_then(|w| w.and(own))) {
            // Retour à l'heure : le décalage est déjà dit, à sa première image.
            self.s.window = Some(both);
            self.s.before = None;
            by = both;
        } else if let Some(both) = candidate.and_then(|c| c.and(own)) {
            if self.s.before.is_none() {
                self.s.before = Some(window);
                self.s.returns = PASSING;
            }
            self.s.window = Some(both);
            by = both;
        } else {
            self.s.window = Some(window);
            let rule = if dts.is_some() {
                &messages::HRD_DTS
            } else {
                &messages::HRD_PTS
            };
            out.fault(rule, decode_idx, at, window.off(d));
            if let Some(both) = on_time {
                self.s.window = Some(both);
                return;
            }
            self.s.moved = Some(own);
        }
        presentation(by, dts.and(pts), decode_idx, at, out);
    }

    #[must_use]
    pub fn save(&self) -> Vec<u8> {
        seal(AGREEMENT, |out| self.s.put(out))
    }

    /// `None` : octets abîmés, ou écrits par une autre version.
    #[must_use]
    pub fn restore(b: &[u8]) -> Option<StampAgreement> {
        let mut from = open(AGREEMENT, b)?;
        let s = Agreement::get(&mut from)?;
        from.is_empty().then_some(StampAgreement { s })
    }
}

/// Juge le PTS d'une image qui a aussi un DTS.
fn presentation(
    by: Window,
    pts: Option<(i128, i128)>,
    decode_idx: u32,
    at: i64,
    out: &mut dyn Sink,
) {
    let Some((p, loose)) = pts else { return };
    if Window::of(p, loose).and(by).is_none() {
        out.fault(&messages::HRD_PTS, decode_idx, at, by.off(p));
    }
}

/// Image, pour la régularité des sorties.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputPicture {
    pub decode_idx: u32,
    /// Faux : l'image ne sort jamais (`pic_output_flag`, images RASL sautées).
    pub shown: bool,
    /// Sa durée, en ticks d'horloge ([`output_ticks`]) ; `None` si elle est inconnue.
    pub ticks: Option<u32>,
    /// Séquence vidéo codée.
    pub sequence: u32,
    /// `no_output_of_prior_pics_flag` : les images encore en attente ne sortent pas.
    pub drops_prior: bool,
}

/// Cadence fixe déclarée (H.264 §E.2.1, H.265 §E.3.2) : chaque image sort quand la précédente a duré.
#[derive(Debug, Clone)]
pub struct OutputRegularity {
    tick: Rational,
    /// La contrainte passe d'une séquence à la suivante.
    across: bool,
    s: Outputs,
}

const REGULARITY: u32 = u32::from_le_bytes(*b"out1");

/// Images en attente de sortie au plus. Le DPB en tient 16.
const MAX_PENDING: usize = 1024;
/// Images dont la place dans l'ordre de sortie est incertaine après une sortie inconnue : deux DPB, en
/// champs.
const BLIND: u32 = 32;

#[derive(Debug, Clone, Default)]
struct Outputs {
    /// Par instant de sortie.
    pending: VecDeque<Output>,
    last: Option<Output>,
    /// Images à venir encore incertaines.
    blind: u32,
}
wire!(Outputs {
    pending,
    last,
    blind
});

#[derive(Debug, Clone, Copy)]
struct Output {
    decode_idx: u32,
    at: i128,
    ticks: Option<u32>,
    sequence: u32,
    /// Une image à la sortie inconnue a pu la précéder ou la suivre.
    blind: bool,
}
wire!(Output {
    decode_idx,
    at,
    ticks,
    sequence,
    blind
});

impl OutputRegularity {
    /// `tick` : tick d'horloge. `across` : deux séquences qui se suivent déclarent la même cadence fixe.
    #[must_use]
    pub fn new(tick: Rational, across: bool) -> OutputRegularity {
        OutputRegularity {
            tick,
            across,
            s: Outputs::default(),
        }
    }

    /// Image suivante, dans l'ordre de décodage. Une image est jugée quand plus aucune ne peut sortir
    /// avant elle ; les dernières d'un flux, peut-être coupé, ne le sont donc pas.
    pub fn push(&mut self, times: &HrdTimes, p: &OutputPicture, out: &mut dyn Sink) {
        if times.restarted {
            // Origine neuve ; des images ont pu se perdre parmi celles en attente.
            self.abandon(UnjudgedWhy::SequenceEdge, out);
        }
        // Un retrait incertain n'est pas plus tôt que son instant nominal.
        let removal = if times.vague {
            times.nominal
        } else {
            times.removal
        };
        while let Some(&next) = self.s.pending.front() {
            if next.at > removal {
                break;
            }
            self.s.pending.pop_front();
            self.judge(next, out);
        }
        if p.drops_prior {
            self.s.pending.clear();
            self.s.last = None;
        }
        if !p.shown {
            return;
        }
        let blind = self.s.blind > 0;
        self.s.blind = self.s.blind.saturating_sub(1);
        let t = i64::try_from(times.removal.div_euclid(HRD_UNITS)).unwrap_or(i64::MAX);
        let Some(at) = times.output.filter(|_| !times.vague) else {
            let why = if times.output.is_some() {
                UnjudgedWhy::UnknownSize
            } else {
                UnjudgedWhy::NoSchedule
            };
            out.unjudged(why, p.decode_idx, t);
            self.s.pending.iter_mut().for_each(|o| o.blind = true);
            self.s.blind = BLIND;
            return;
        };
        if self.s.pending.len() >= MAX_PENDING {
            out.unjudged(UnjudgedWhy::Backlog, p.decode_idx, t);
            self.s = Outputs::default();
        }
        let rank = self.s.pending.partition_point(|o| o.at <= at);
        let new = Output {
            decode_idx: p.decode_idx,
            at,
            ticks: p.ticks,
            sequence: p.sequence,
            blind,
        };
        self.s.pending.insert(rank, new);
    }

    /// Fin de la séquence ou des données : les images en attente ne sont pas jugées, car une autre pourrait
    /// encore sortir avant elles. `at_end` : c'est la vraie fin du flux.
    pub fn finish(mut self, at_end: bool, out: &mut dyn Sink) {
        self.abandon(
            if at_end {
                UnjudgedWhy::StreamEdge
            } else {
                UnjudgedWhy::SequenceEdge
            },
            out,
        );
    }

    fn abandon(&mut self, why: UnjudgedWhy, out: &mut dyn Sink) {
        for o in std::mem::take(&mut self.s).pending {
            let t = i64::try_from(o.at.div_euclid(HRD_UNITS)).unwrap_or(i64::MAX);
            out.unjudged(why, o.decode_idx, t);
        }
    }

    /// Intervalle entre la dernière image sortie et `next`.
    fn judge(&mut self, next: Output, out: &mut dyn Sink) {
        let Some(last) = self.s.last.replace(next) else {
            return;
        };
        if last.blind || next.blind || (last.sequence != next.sequence && !self.across) {
            return;
        }
        let t = i64::try_from(next.at.div_euclid(HRD_UNITS)).unwrap_or(i64::MAX);
        let Some(due) = last.ticks.and_then(|n| self.duration(n)) else {
            out.unjudged(UnjudgedWhy::UnknownDuration, next.decode_idx, t);
            return;
        };
        let off = next.at - last.at - due;
        // Trois arrondis vers le bas, d'une unité chacun.
        if off.abs() > 2 {
            out.fault(&messages::HRD_OUTPUT, next.decode_idx, t, nearest(off));
        }
    }

    fn duration(&self, ticks: u32) -> Option<i128> {
        let per_second = i128::from(TICKS_PER_SECOND) * HRD_UNITS;
        (i128::from(ticks) * i128::from(self.tick.num))
            .checked_mul(per_second)?
            .checked_div(self.tick.den.into())
    }

    #[must_use]
    pub fn save(&self) -> Vec<u8> {
        seal(REGULARITY, |out| {
            self.tick.put(out);
            self.across.put(out);
            self.s.put(out);
        })
    }

    /// `None` : octets abîmés, ou écrits par une autre version.
    #[must_use]
    pub fn restore(b: &[u8]) -> Option<OutputRegularity> {
        let mut from = open(REGULARITY, b)?;
        let tick = Rational::get(&mut from)?;
        let across = bool::get(&mut from)?;
        let s = Outputs::get(&mut from)?;
        from.is_empty()
            .then_some(OutputRegularity { tick, across, s })
    }
}

/// Durée d'une image en ticks d'horloge, à cadence fixe : tableaux E-6 (H.264) et E.7 (HEVC). `field` :
/// H.264, champ seul. `elemental` : HEVC, `elemental_duration_in_tc_minus1` + 1. `None` : valeur réservée
/// ou codec sans HRD de ce genre.
#[must_use]
pub fn output_ticks(
    codec: Codec,
    pic_struct: Option<u8>,
    field: bool,
    elemental: u16,
) -> Option<u32> {
    match codec {
        Codec::H264 => Some(match pic_struct {
            None => 2 - u32::from(field),
            Some(1 | 2) => 1,
            Some(0 | 3 | 4) => 2,
            Some(5 | 6) => 3,
            Some(7) => 4,
            Some(8) => 6,
            Some(_) => return None,
        }),
        Codec::Hevc => {
            let units = match pic_struct {
                None | Some(0..=2 | 9..=12) => 1,
                Some(3 | 4 | 7) => 2,
                Some(5 | 6 | 8) => 3,
                Some(_) => return None,
            };
            Some(units * u32::from(elemental))
        }
        Codec::Mpeg2 => None,
    }
}
