//! VBV MPEG-2 (H.262 annexe C).
//!
//! `vbv_delay` date l'entrée du code de début de chaque image : entre deux codes, le débit est constant
//! et connu (§C.3.1). Il compte des périodes entières de 90 kHz : une faute doit dépasser une période, ce
//! que l'arrondi peut cacher. S'il vaut 0xFFFF, les données entrent au débit maximal et attendent quand
//! le buffer est plein (§C.3.2) : il ne déborde jamais. Le calcul est exact.

use std::collections::VecDeque;

use ma_core::{Mpeg2Cadence, Rational, TICKS_PER_SECOND, UnjudgedWhy};

use crate::messages::{VBV_OVERFLOW, VBV_RATE, VBV_UNDERFLOW};
use crate::wire::{Wire, open, seal, wire};
use crate::{Buf, MAX_WAITING, NoModel, Sink};

/// `vbv_delay` qui ne donne aucun délai.
const OPEN: u16 = 0xFFFF;
/// Bits d'une image au plus : au-delà de 128 Gio, ce n'est pas une taille.
const MAX_BITS: u64 = 1 << 40;

/// Paramètres d'une séquence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VbvParams {
    /// `vbv_buffer_size`, en bits.
    pub size_bits: u64,
    /// `bit_rate`, en bits par seconde.
    pub rate: u64,
    pub low_delay: bool,
    /// Durée d'une trame à la cadence de la séquence, en secondes.
    pub picture: Rational,
}
wire!(VbvParams {
    size_bits,
    rate,
    low_delay,
    picture
});

/// Image codée, dans l'ordre du flux ; une paire de champs en fait deux.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VbvPicture {
    pub decode_idx: u32,
    /// Instant de décodage, en ticks de 27 MHz : il ne sert qu'à dater les résultats.
    pub time: i64,
    /// Bits depuis la fin de l'image d'avant jusqu'à celle de son code de début, puis bits restants.
    pub header_bits: u64,
    pub body_bits: u64,
    /// Tel que codé.
    pub delay: u16,
    /// Temps jusqu'au retrait suivant, en demi-durées de trame ([`VbvIntervals`]) ; `None` s'il est
    /// inconnu.
    pub halves: Option<u8>,
}

/// Unités : temps en 1/`second` s, débits comparés par produits en croix.
#[derive(Debug, Clone, Copy)]
struct Scale {
    second: i128,
    /// Une période de 90 kHz, une demi-durée de trame.
    khz90: i128,
    half: i128,
}

/// Fin du code de début d'une image : instant, et bits entrés jusque-là depuis le départ.
#[derive(Debug, Clone, Copy)]
struct Entry {
    at: i128,
    bits: i128,
}
wire!(Entry { at, bits });

/// Image à retirer.
#[derive(Debug, Clone, Copy)]
struct Removal {
    decode_idx: u32,
    time: i64,
    at: i128,
    /// Bits retirés avant elle, et avec elle.
    before: i128,
    after: i128,
}
wire!(Removal {
    decode_idx,
    time,
    at,
    before,
    after
});

/// Délais écrits : suite d'images dont les retraits se suivent.
#[derive(Debug, Clone)]
struct Declared {
    entries: VecDeque<Entry>,
    waiting: VecDeque<Removal>,
    /// Dernière image : bits après son code de début, et retrait suivant.
    body: i128,
    last: Removal,
    next: i128,
}
wire!(Declared {
    entries,
    waiting,
    body,
    last,
    next
});

#[derive(Debug, Clone, Default)]
struct State {
    declared: Option<Declared>,
    /// 0xFFFF : contenu au prochain examen, en bits × `picture.den` × 2.
    open: Option<i128>,
    /// 0xFFFF : ce contenu est connu, et non supposé plein, son plus grand possible.
    known: bool,
    /// S'il ne l'est pas : le moins qu'il puisse être, dans la même unité.
    floor: i128,
    /// Images depuis le départ, ou la reprise ; plus d'une fois passé son bord.
    since: u8,
    /// Rien n'a encore interrompu la suite qui commence au début du flux.
    at_start: bool,
}
wire!(State {
    declared,
    open,
    known,
    floor,
    since,
    at_start
});

/// Simulation d'une séquence ; après une fin de séquence ou un changement de taille ou de débit, un
/// nouveau modèle.
#[derive(Debug, Clone)]
pub struct Vbv {
    p: VbvParams,
    u: Scale,
    s: State,
}

const VERSION: u32 = u32::from_le_bytes(*b"vbv2");

/// Bord normal d'une capture (`stream`), ou coupure en son milieu.
fn edge(stream: bool) -> UnjudgedWhy {
    if stream {
        UnjudgedWhy::StreamEdge
    } else {
        UnjudgedWhy::SequenceEdge
    }
}

fn ceil(a: i128, b: i128) -> i128 {
    -(-a).div_euclid(b)
}

fn clamp(v: i128) -> i64 {
    i64::try_from(v).unwrap_or(if v < 0 { i64::MIN } else { i64::MAX })
}

/// Octets de `num` / `den` bits, vers le haut.
fn bytes(num: i128, den: i128) -> u64 {
    u64::try_from(ceil(num, 8 * den).max(0)).unwrap_or(u64::MAX)
}

impl Scale {
    fn new(p: &VbvParams) -> Result<Scale, NoModel> {
        if p.size_bits == 0 || p.rate == 0 {
            return Err(NoModel::NothingDeclared);
        }
        if p.picture.num == 0 || p.picture.den == 0 {
            return Err(NoModel::NoClock);
        }
        let most = u64::from(u32::MAX);
        if [p.size_bits, p.rate].iter().any(|&v| v > MAX_BITS)
            || p.picture.num > most
            || p.picture.den > most
        {
            return Err(NoModel::Extreme);
        }
        let den = i128::from(p.picture.den) * 2;
        Ok(Scale {
            second: 90_000 * den,
            khz90: den,
            half: i128::from(p.picture.num) * 90_000,
        })
    }
}

impl Vbv {
    /// `at_start` : la première image donnée est celle du flux, et non d'une séquence qui en suit une autre.
    ///
    /// # Errors
    /// Taille, débit ou cadence nuls ou démesurés : rien n'est simulé.
    pub fn new(p: VbvParams, at_start: bool) -> Result<Vbv, NoModel> {
        Ok(Vbv {
            u: Scale::new(&p)?,
            p,
            s: State {
                at_start,
                known: true,
                ..State::default()
            },
        })
    }

    /// La séquence a commencé avant la première image donnée : à 0xFFFF, son contenu est inconnu.
    #[must_use]
    pub fn joined(mut self) -> Vbv {
        self.s.known = false;
        self
    }

    /// Image suivante. Niveaux ([`Buf::Vbv`], en octets) : avant et après chaque retrait ; aucun tant que le contenu
    /// est inconnu.
    pub fn push(&mut self, x: &VbvPicture, out: &mut dyn Sink) {
        if x.header_bits.max(x.body_bits) > MAX_BITS {
            self.skip(UnjudgedWhy::Damaged, x.decode_idx, x.time, out);
            return;
        }
        let is_open = x.delay == OPEN;
        let changed = if is_open {
            self.s.declared.is_some()
        } else {
            self.s.open.is_some()
        };
        if changed {
            // Le mode est le même pour toute une séquence (§C.3).
            self.skip(UnjudgedWhy::MixedDelays, x.decode_idx, x.time, out);
        }
        // Sans intervalle, le retrait suivant n'a pas d'instant : la suite repart de l'image d'après.
        let halves = x.halves.filter(|&n| n > 0).map(i128::from);
        if is_open {
            self.fill(x, halves, out);
        } else {
            self.follow(x, halves.unwrap_or(0), out);
        }
        let since = self.s.since;
        self.s.since = since.saturating_add(1);
        if halves.is_none() {
            // Normal pour la première image, ou pour le second champ de la première.
            let why = if since < 2 {
                edge(self.s.at_start)
            } else {
                UnjudgedWhy::NoSchedule
            };
            let floor = self.s.floor;
            self.skip(why, x.decode_idx, x.time, out);
            self.s.since = 2;
            // Rien n'est perdu : le buffer n'a pu que se remplir.
            self.s.floor = floor.max(0);
        }
    }

    /// Image `decode_idx` perdue, abîmée ou sans délai lisible : ce qui est sûr est jugé, et la
    /// simulation repart de l'image suivante.
    pub fn skip(&mut self, why: UnjudgedWhy, decode_idx: u32, time: i64, out: &mut dyn Sink) {
        self.settle(out);
        self.s.open = None;
        (self.s.known, self.s.floor) = (false, 0);
        self.s.since = 0;
        self.s.at_start = false;
        out.unjudged(why, decode_idx, time);
    }

    /// Fin de la séquence : juge les retraits qui restent. L'entrée de la dernière image n'est pas datée ;
    /// `at_end` : c'est la dernière du flux.
    pub fn finish(mut self, at_end: bool, out: &mut dyn Sink) {
        let last = self.s.declared.as_ref().map(|d| d.last);
        self.settle(out);
        if let Some(r) = last {
            out.unjudged(edge(at_end), r.decode_idx, r.time);
        }
    }

    #[must_use]
    pub fn save(&self) -> Vec<u8> {
        seal(VERSION, |out| {
            self.p.put(out);
            self.s.put(out);
        })
    }

    /// `None` : octets abîmés, ou écrits par une autre version.
    #[must_use]
    pub fn restore(b: &[u8]) -> Option<Vbv> {
        let mut from = open(VERSION, b)?;
        let p = VbvParams::get(&mut from)?;
        let s = State::get(&mut from)?;
        let u = Scale::new(&p).ok()?;
        from.is_empty().then_some(Vbv { p, u, s })
    }

    /// 0xFFFF : le buffer est plein au premier retrait (§C.3.2).
    fn fill(&mut self, x: &VbvPicture, halves: Option<i128>, out: &mut dyn Sink) {
        // Une demi-durée de trame apporte `gain` : tout est entier.
        let den = self.u.khz90;
        let gain = i128::from(self.p.rate) * i128::from(self.p.picture.num);
        let size = i128::from(self.p.size_bits) * den;
        let own = i128::from(x.header_bits + x.body_bits) * den;
        let mut held = self.s.open.unwrap_or(size);
        // Plein au moins, plein au plus : le contenu est connu, et le reste.
        self.s.known |= self.s.floor >= size && held >= size;
        if self.s.known {
            self.s.floor = held;
        }
        // Ce qui dépend d'un contenu inconnu : le plus favorable suffit à l'image, le moins favorable non.
        let doubt = !self.s.known && held >= own && self.s.floor < own;
        let late = self.p.low_delay && held < own;
        let known = self.s.known && !late;
        let mut left = held - own;
        if self.p.low_delay && own > size {
            // Elle n'y sera jamais entière.
            out.fault(&VBV_OVERFLOW, x.decode_idx, x.time, clamp(own / den));
            left = 0;
        } else if held < own {
            if self.p.low_delay {
                // Grosse image : nouvel examen toutes les deux demi-durées (§C.7).
                held = (held + ceil(own - held, 2 * gain) * 2 * gain).min(size);
                left = held - own;
            } else {
                let late = ceil(
                    (own - held) * i128::from(TICKS_PER_SECOND),
                    i128::from(self.p.rate) * den,
                );
                out.fault(&VBV_UNDERFLOW, x.decode_idx, x.time, clamp(late));
            }
        }
        out.held(Buf::Vbv, x.decode_idx, known.then(|| bytes(held, den)));
        if doubt {
            out.unjudged(UnjudgedWhy::UnknownFill, x.decode_idx, x.time);
        }
        // Supposé plein pour ne rien accuser à tort ; ce n'est pas un niveau à montrer.
        if self.s.known {
            out.level(Buf::Vbv, x.time, bytes(held, den));
            out.level(Buf::Vbv, x.time, bytes(left, den));
        }
        let grown = |left: i128| halves.map_or(left, |n| (left + n * gain).min(size));
        self.s.open = halves.map(|_| grown(left));
        let least = self.s.floor - own;
        // En faible délai, l'examen peut attendre que l'image soit là : il n'en reste alors peut-être rien.
        let least = if self.p.low_delay {
            least.max(0)
        } else {
            least
        };
        self.s.floor = grown(least);
    }

    /// Délai écrit.
    fn follow(&mut self, x: &VbvPicture, halves: i128, out: &mut dyn Sink) {
        let (header, body) = (i128::from(x.header_bits), i128::from(x.body_bits));
        let delay = i128::from(x.delay) * self.u.khz90;
        if self
            .s
            .declared
            .as_ref()
            .is_some_and(|d| d.waiting.len() >= MAX_WAITING)
        {
            self.skip(UnjudgedWhy::Backlog, x.decode_idx, x.time, out);
        }
        if let Some(d) = &mut self.s.declared {
            let from = d.entries.back().map_or(0, |e| e.at);
            let last = d.last;
            // Un code entré avant le précédent : ses bits n'auraient eu aucun temps.
            let exact = d.next - delay - from;
            let span = exact.max(0);
            let sent = d.body + header;
            if sent * self.u.second > i128::from(self.p.rate) * (exact + self.u.khz90).max(0) {
                let rate = ceil(sent * self.u.second, exact.max(self.u.khz90));
                out.fault(&VBV_RATE, last.decode_idx, last.time, clamp(rate));
            }
            // Dernier bit de l'image d'avant.
            let late = (from - last.at) * sent + span * d.body;
            let missed = late > self.u.khz90 * sent;
            if missed && !self.p.low_delay {
                let ticks = ceil(late * i128::from(TICKS_PER_SECOND), sent * self.u.second);
                out.fault(&VBV_UNDERFLOW, last.decode_idx, last.time, clamp(ticks));
            }
            let bits = d.entries.back().map_or(0, |e| e.bits) + sent;
            d.entries.push_back(Entry {
                at: from + span,
                bits,
            });
            let removal = Removal {
                decode_idx: x.decode_idx,
                time: x.time,
                at: d.next,
                before: last.after,
                after: last.after + header + body,
            };
            d.waiting.push_back(removal);
            d.last = removal;
            d.body = body;
            d.next += halves * self.u.half;
            self.judge(false, out);
            if missed && self.p.low_delay {
                // Retirée plus tard que prévu (§C.7) : les instants qui suivent ne sont plus sûrs.
                self.skip(UnjudgedWhy::RemovalLate, last.decode_idx, last.time, out);
            }
        }
        if self.s.declared.is_none() {
            let removal = Removal {
                decode_idx: x.decode_idx,
                time: x.time,
                at: 0,
                before: 0,
                after: header + body,
            };
            self.s.declared = Some(Declared {
                entries: VecDeque::from([Entry {
                    at: -delay,
                    bits: header,
                }]),
                waiting: VecDeque::from([removal]),
                body,
                last: removal,
                next: halves * self.u.half,
            });
        }
    }

    /// Fin d'une suite : le contenu est connu jusqu'au dernier code de début.
    fn settle(&mut self, out: &mut dyn Sink) {
        self.judge(true, out);
        self.s.declared = None;
    }

    /// Juge les retraits dont tout le contenu est daté ; tous, à la fin.
    fn judge(&mut self, end: bool, out: &mut dyn Sink) {
        let Some(d) = &mut self.s.declared else {
            return;
        };
        let size = i128::from(self.p.size_bits);
        let known = d.entries.back().map_or(0, |e| e.at);
        while let Some(&r) = d.waiting.front() {
            if r.at > known && !end {
                break;
            }
            d.waiting.pop_front();
            // Contenu juste avant le retrait ; une période plus tôt, l'arrondi ne peut plus l'expliquer.
            let (num, den) = arrived(&d.entries, r.at.min(known));
            let held = num - r.before * den;
            // En faible délai, une image pas encore entière à cet instant part plus tard.
            let late = self.p.low_delay && {
                let (num, den) = arrived(&d.entries, (r.at + self.u.khz90).min(known));
                num < r.after * den
            };
            let level = (r.at <= known && !late).then(|| bytes(held, den));
            out.held(Buf::Vbv, r.decode_idx, level);
            if r.at <= known {
                out.level(Buf::Vbv, r.time, bytes(held, den));
                out.level(Buf::Vbv, r.time, bytes(num - r.after * den, den));
            }
            let (sure, part) = arrived(&d.entries, (r.at - self.u.khz90).min(known));
            if sure - r.before * part > size * part {
                out.fault(&VBV_OVERFLOW, r.decode_idx, r.time, clamp(ceil(held, den)));
            }
            // Ce qui est entré avant ne sert plus.
            let next = d.waiting.front().map_or(r.at, |n| n.at) - self.u.khz90;
            while d.entries.get(1).is_some_and(|e| e.at <= next) {
                d.entries.pop_front();
            }
        }
    }
}

/// Bits entrés à l'instant `at`, en fraction.
fn arrived(entries: &VecDeque<Entry>, at: i128) -> (i128, i128) {
    let i = entries.partition_point(|e| e.at <= at);
    match (
        i.checked_sub(1).and_then(|i| entries.get(i)),
        entries.get(i),
    ) {
        (Some(a), Some(b)) => {
            let span = b.at - a.at;
            (a.bits * span + (b.bits - a.bits) * (at - a.at), span)
        }
        // Avant le premier code : ses en-têtes sont déjà là.
        (Some(e), None) | (None, Some(e)) => (e.bits, 1),
        (None, None) => (0, 1),
    }
}

/// Intervalles entre deux examens du VBV (§C.9 à §C.12), d'après la cadence de chaque image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VbvIntervals {
    /// Durée d'affichage de l'image I ou P d'avant, en demi-durées de trame.
    anchor: Option<u8>,
    /// Premier champ reçu, sans son second : est-ce une image B, et son `temporal_reference`.
    half: Option<(bool, u16)>,
}
wire!(VbvIntervals { anchor, half });

impl VbvIntervals {
    /// Intervalle qui suit l'image, en demi-durées de trame. `None` : il dépend d'une image d'avant le
    /// départ.
    pub fn next(&mut self, c: &Mpeg2Cadence) -> Option<u8> {
        let key = (c.b_picture, c.temporal_reference);
        let second = c.field && self.half.take() == Some(key);
        self.half = (c.field && !second).then_some(key);
        if c.field && !second {
            return Some(1);
        }
        let own = match (c.progressive, c.repeat_first_field, c.top_field_first) {
            _ if c.field => 2,
            (true, true, true) => 6,
            (true, true, false) => 4,
            (false, true, _) => 3,
            (_, false, _) => 2,
        };
        // Une image I ou P est montrée après la suivante : elle attend la durée de celle d'avant.
        let shown = if c.low_delay || c.b_picture {
            Some(own)
        } else {
            self.anchor.replace(own)
        };
        shown.map(|n| n - u8::from(c.field))
    }

    /// Images perdues : l'image d'avant n'est plus connue.
    pub fn restart(&mut self) {
        *self = VbvIntervals::default();
    }

    #[must_use]
    pub fn save(&self) -> Vec<u8> {
        seal(VERSION, |out| self.put(out))
    }

    /// `None` : octets abîmés, ou écrits par une autre version.
    #[must_use]
    pub fn restore(b: &[u8]) -> Option<VbvIntervals> {
        let mut from = open(VERSION, b)?;
        let v = VbvIntervals::get(&mut from)?;
        from.is_empty().then_some(v)
    }
}
